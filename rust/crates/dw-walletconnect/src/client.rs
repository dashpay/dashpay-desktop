//! Async WalletConnect v2 Sign wallet client managing pairings, proposals,
//! sessions, request inboxes, and relay transport.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::{Mutex, Semaphore, mpsc};
use zeroize::Zeroizing;

use crate::crypto::{
    RelayAuthKey, decode_hex_32, decrypt_envelope, derive_sym_key, encrypt_type0,
    generate_x25519_keypair, topic_from_sym_key,
};
use crate::persistence::{PersistedPairing, PersistedSession, PersistedState};
use crate::protocol::{
    DEFAULT_PAIRING_EXPIRY_SECS, DEFAULT_PROPOSAL_EXPIRY_SECS, DEFAULT_SESSION_EXPIRY_SECS,
    JsonRpcFailure, JsonRpcMessage, JsonRpcRequest, JsonRpcResult, Metadata, Proposer,
    RelayProtocol, SessionDeleteParams, SessionProposal, SessionProposeParams,
    SessionProposeResult, SessionRequest, SessionRequestParams, SessionSettleParams,
    SessionSummary, TAG_PAIRING_DELETE_RESP, TAG_PAIRING_PING_RESP, TAG_SESSION_DELETE,
    TAG_SESSION_DELETE_RESP, TAG_SESSION_PING_RESP, TAG_SESSION_PROPOSE_AUTO_REJECT,
    TAG_SESSION_PROPOSE_REJECT, TAG_SESSION_PROPOSE_RESP, TAG_SESSION_REQUEST_RESP,
    TAG_SESSION_SETTLE, TTL_PAIRING_DELETE, TTL_PAIRING_PING, TTL_PROPOSE, TTL_REQUEST,
    TTL_SESSION_DELETE, TTL_SESSION_PING, TTL_SETTLE, VerifyStatus, WC_ERR_EXPIRED,
    WC_ERR_USER_DISCONNECTED, WC_ERR_USER_REJECTED, build_approved_namespaces,
    validate_proposal_for, validate_session_request_for,
};
use crate::relay::{RelayClient, RelaySubscriptionData};
use crate::requests::{Reply, RequestKey, Requests, Route, Stage};
use crate::uri::PairingUri;
use crate::{DEFAULT_RELAY_URL, Error, PROJECT_ID_ENV, WalletConnectNetwork, wallet_metadata_for};

const MAX_PAIRINGS: usize = 32;
const MAX_SESSIONS: usize = 32;
const MAX_PROPOSALS: usize = 16;
const MAX_REQUESTS: usize = 32;
const MAX_SEEN_IDS_PER_TOPIC: usize = 128;
const WALLET_EVENT_QUEUE_CAP: usize = 256;
const WALLET_CRITICAL_EVENT_QUEUE_CAP: usize = MAX_SESSIONS * 2;
const MAX_INFLIGHT_REPLY_TASKS: usize = 32;
const PRUNE_INTERVAL: Duration = Duration::from_secs(60);
/// How long approval waits for the dapp to acknowledge `wc_sessionSettle`.
const SETTLE_ACK_TIMEOUT: Duration = Duration::from_secs(30);
const OUTBOX_RETRY_BASE: Duration = Duration::from_secs(2);
const OUTBOX_RETRY_MAX: Duration = Duration::from_secs(30);
const NOT_CONNECTED: &str = "not connected to the WalletConnect relay";

#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub enabled: bool,
    pub project_id: Option<String>,
    pub relay_url: String,
    pub metadata: Metadata,
}

fn resolve_project_id(runtime: Option<&str>, built_in: Option<&str>) -> Option<String> {
    [runtime, built_in]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}

impl ClientConfig {
    pub fn from_env(enabled: bool) -> Self {
        Self::from_env_for(enabled, WalletConnectNetwork::Testnet)
    }

    pub fn from_env_for(enabled: bool, network: WalletConnectNetwork) -> Self {
        Self {
            enabled,
            project_id: resolve_project_id(
                std::env::var(PROJECT_ID_ENV).ok().as_deref(),
                option_env!("DW_WALLETCONNECT_DEFAULT_PROJECT_ID"),
            ),
            relay_url: DEFAULT_RELAY_URL.into(),
            metadata: wallet_metadata_for(network),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.project_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    }
}

#[derive(Debug, Clone)]
pub enum WalletEvent {
    ProposalReceived(SessionProposal),
    ProposalAutoRejected { id: u64, reason: Error },
    SessionSettled(SessionSummary),
    SessionRequest(SessionRequest),
    SessionDeleted { topic: String },
    TamperedEnvelope { topic: String },
    StateChanged,
    RelayDisconnected,
}

/// Receiver for [`WalletEvent`]s that always drains critical lifecycle events
/// (such as [`WalletEvent::SessionDeleted`]) ahead of flooded regular events so
/// session cleanup cannot be lost under backpressure.
pub struct WalletEventReceiver {
    critical_rx: mpsc::Receiver<WalletEvent>,
    regular_rx: mpsc::Receiver<WalletEvent>,
}

impl WalletEventReceiver {
    pub async fn recv(&mut self) -> Option<WalletEvent> {
        let mut critical_open = true;
        let mut regular_open = true;
        loop {
            tokio::select! {
                biased;
                maybe = self.critical_rx.recv(), if critical_open => match maybe {
                    Some(ev) => return Some(ev),
                    None => {
                        critical_open = false;
                        if !regular_open {
                            return None;
                        }
                    }
                },
                maybe = self.regular_rx.recv(), if regular_open => match maybe {
                    Some(ev) => return Some(ev),
                    None => {
                        regular_open = false;
                        if !critical_open {
                            return None;
                        }
                    }
                },
            }
        }
    }
}

struct Inner {
    config: ClientConfig,
    network: WalletConnectNetwork,
    auth_key: RelayAuthKey,
    pairings: BTreeMap<String, PersistedPairing>,
    sessions: BTreeMap<String, PersistedSession>,
    pending_sessions: BTreeMap<String, PersistedSession>,
    settle_waiters: BTreeMap<String, (u64, tokio::sync::oneshot::Sender<bool>)>,
    proposals: BTreeMap<(String, u64), SessionProposal>,
    /// Every admitted request, from arrival to the delivery of its reply.
    requests: Requests,
    seen_ids: HashMap<String, VecDeque<u64>>,
    subscriptions: HashMap<String, String>,
    relay: Option<RelayClient>,
    relay_generation: u64,
    pump_abort: Option<tokio::task::AbortHandle>,
    /// Pairings still subscribing, by topic, with the latest attempt's
    /// keys; kept out of `pairings` until one commits.
    provisional_pairings: HashMap<String, ProvisionalPairing>,
    /// Bumped whenever the client is disabled or cleared, so a connect that
    /// started earlier never installs or keeps its relay.
    epoch: u64,
    outbox_retry: Option<tokio::task::AbortHandle>,
    /// Resends detached replies; unlike `outbox_retry` it outlives teardown.
    detached_retry: Option<tokio::task::AbortHandle>,
    /// Drops each detached request, with its session key, at its deadline;
    /// it outlives teardown too.
    detached_expiry: Option<tokio::task::AbortHandle>,
}

struct ProvisionalPairing {
    pairing: PersistedPairing,
    /// Attempts still subscribing; the entry goes with the last of them.
    attempts: usize,
    /// The dapp deleted the pairing while it was subscribing; every attempt
    /// still subscribing then fails, including one started after the delete.
    deleted: bool,
    /// Proposals that arrived before the pairing committed: offered for
    /// review once it commits, dropped if it never does.
    staged: BTreeMap<(String, u64), SessionProposal>,
}

/// A relay connection that is closed when dropped unless [`Self::keep`] takes
/// it, so a cancelled or failed `connect` never leaves its socket open.
struct ClosingRelay(Option<RelayClient>);

impl ClosingRelay {
    fn get(&self) -> &RelayClient {
        self.0
            .as_ref()
            .expect("relay is held until kept or dropped")
    }

    fn keep(mut self) -> RelayClient {
        self.0.take().expect("relay is held until kept or dropped")
    }
}

impl Drop for ClosingRelay {
    fn drop(&mut self) {
        if let Some(relay) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move { relay.close().await });
        }
    }
}

impl Inner {
    fn take_proposal(&mut self, handle: u64, now: u64) -> Result<SessionProposal, Error> {
        self.proposals.retain(|_, p| p.expiry_timestamp > now);
        let key = self
            .proposals
            .iter()
            .find(|(_, p)| p.handle == handle)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| Error::Protocol("unknown proposal".into()))?;
        self.proposals
            .remove(&key)
            .ok_or_else(|| Error::Protocol("unknown proposal".into()))
    }

    fn reply_slots_used(&self) -> usize {
        self.requests.len()
    }

    fn live_session_key(&self, topic: &str, now: u64) -> Option<Zeroizing<[u8; 32]>> {
        self.sessions
            .get(topic)
            .filter(|s| s.expiry > now)
            .map(|s| s.sym_key.clone())
    }

    fn disable(&mut self) {
        self.config.enabled = false;
        self.epoch += 1;
        if let Some(retry) = self.outbox_retry.take() {
            retry.abort();
        }
    }

    /// Drops replies waiting to be resent whose request or session is past
    /// its deadline.
    fn retain_live_outbox(&mut self, now: u64) {
        let Self {
            requests, sessions, ..
        } = self;
        requests.drop_undeliverable(now, |topic| {
            sessions.get(topic).is_some_and(|s| s.expiry > now)
        });
    }

    /// Drops `topic`'s session and everything that belongs to it.
    fn forget_session(&mut self, topic: &str) -> Option<String> {
        self.sessions.remove(topic);
        self.pending_sessions.remove(topic);
        self.settle_waiters.remove(topic);
        self.requests.drop_topic(topic);
        self.seen_ids.remove(topic);
        self.subscriptions.remove(topic)
    }

    fn ensure_ready(&self) -> Result<(), Error> {
        if !self.config.enabled {
            return Err(Error::Disabled);
        }
        if !self.config.is_configured() {
            return Err(Error::MissingProjectId);
        }
        Ok(())
    }

    fn snapshot(&self) -> PersistedState {
        PersistedState {
            sessions: self.sessions.values().cloned().collect(),
            ..PersistedState::empty()
        }
    }

    /// Records `id` on `topic`; returns `false` if already seen (replay).
    fn record_seen_id(&mut self, topic: &str, id: u64) -> bool {
        let entry = self.seen_ids.entry(topic.to_owned()).or_default();
        if entry.contains(&id) {
            return false;
        }
        if entry.len() >= MAX_SEEN_IDS_PER_TOPIC {
            entry.pop_front();
        }
        entry.push_back(id);
        true
    }
}

/// Cloneable handle to the WalletConnect v2 wallet client.
#[derive(Clone)]
pub struct WalletConnectClient {
    inner: Arc<Mutex<Inner>>,
    events_tx: mpsc::Sender<WalletEvent>,
    critical_events_tx: mpsc::Sender<WalletEvent>,
    reply_permits: Arc<Semaphore>,
    next_rpc_id: Arc<AtomicU64>,
    connect_lock: Arc<Mutex<()>>,
    next_relay_generation: Arc<AtomicU64>,
}

impl WalletConnectClient {
    pub fn new(
        config: ClientConfig,
        persisted: Option<PersistedState>,
    ) -> Result<(Self, WalletEventReceiver), Error> {
        Self::new_for_network(config, persisted, WalletConnectNetwork::Testnet)
    }

    pub fn new_for_network(
        config: ClientConfig,
        persisted: Option<PersistedState>,
        network: WalletConnectNetwork,
    ) -> Result<(Self, WalletEventReceiver), Error> {
        let auth_key = RelayAuthKey::generate()?;
        let sessions =
            persisted.map_or_else(BTreeMap::new, |state| live_sessions(state, unix_seconds()));

        let (events_tx, events_rx) = mpsc::channel(WALLET_EVENT_QUEUE_CAP);
        let (critical_events_tx, critical_rx) = mpsc::channel(WALLET_CRITICAL_EVENT_QUEUE_CAP);
        let inner = Inner {
            config,
            network,
            auth_key,
            pairings: BTreeMap::new(),
            sessions,
            pending_sessions: BTreeMap::new(),
            settle_waiters: BTreeMap::new(),
            proposals: BTreeMap::new(),
            requests: Requests::default(),
            seen_ids: HashMap::new(),
            subscriptions: HashMap::new(),
            relay: None,
            relay_generation: 0,
            pump_abort: None,
            provisional_pairings: HashMap::new(),
            epoch: 0,
            outbox_retry: None,
            detached_retry: None,
            detached_expiry: None,
        };
        Ok((
            Self {
                inner: Arc::new(Mutex::new(inner)),
                events_tx,
                critical_events_tx,
                reply_permits: Arc::new(Semaphore::new(MAX_INFLIGHT_REPLY_TASKS)),
                next_rpc_id: Arc::new(AtomicU64::new(crate::protocol::rpc_id_seed())),
                connect_lock: Arc::new(Mutex::new(())),
                next_relay_generation: Arc::new(AtomicU64::new(1)),
            },
            WalletEventReceiver {
                critical_rx,
                regular_rx: events_rx,
            },
        ))
    }

    fn new_proposal_handle(&self) -> u64 {
        crate::crypto::random_bytes::<8>()
            .map(|b| u64::from_le_bytes(*b))
            .ok()
            .filter(|h| *h != 0)
            .unwrap_or_else(|| self.next_rpc_id.fetch_add(1, Ordering::Relaxed))
    }

    fn emit_event(&self, event: WalletEvent) {
        if matches!(event, WalletEvent::SessionDeleted { .. }) {
            if let Err(err) = self.critical_events_tx.try_send(event) {
                tracing::warn!(
                    error = %err,
                    "dropping critical WalletConnect event (priority channel full)"
                );
            }
            return;
        }
        if let Err(err) = self.events_tx.try_send(event) {
            tracing::warn!(error = %err, "dropping WalletConnect event (channel full)");
        }
    }

    pub async fn is_configured(&self) -> bool {
        self.inner.lock().await.config.is_configured()
    }

    pub async fn is_enabled(&self) -> bool {
        self.inner.lock().await.config.enabled
    }

    pub async fn set_enabled(&self, enabled: bool) {
        let mut inner = self.inner.lock().await;
        if enabled {
            inner.config.enabled = true;
        } else {
            inner.disable();
            Self::stop_relay_locked(&mut inner).await;
            inner.proposals.clear();
            inner.requests.clear_unanswered();
            inner.pending_sessions.clear();
            inner.settle_waiters.clear();
        }
    }

    /// Replaces in-memory state with a restored `PersistedState` (e.g. after
    /// unlocking the vault).
    pub async fn load_state(&self, state: PersistedState) {
        self.inner.lock().await.sessions = live_sessions(state, unix_seconds());
    }

    /// Adds the live sessions of `state` this client does not hold yet and
    /// subscribes them on the connected relay. A failed subscription drops
    /// the relay, so the next [`Self::connect`] subscribes every topic;
    /// `Err` only when the client is disabled or not configured.
    pub async fn restore_sessions(&self, state: PersistedState) -> Result<(), Error> {
        let _connecting = self.connect_lock.lock().await;
        let (relay, generation, added) = {
            let mut inner = self.inner.lock().await;
            inner.ensure_ready()?;
            let mut added = Vec::new();
            for (topic, session) in live_sessions(state, unix_seconds()) {
                if !inner.sessions.contains_key(&topic) {
                    inner.sessions.insert(topic.clone(), session);
                    added.push(topic);
                }
            }
            (inner.relay.clone(), inner.relay_generation, added)
        };
        let Some(relay) = relay else {
            return Ok(());
        };
        for topic in added {
            let subscribed = relay.subscribe(&topic).await;
            let mut inner = self.inner.lock().await;
            if inner.relay.is_none() || inner.relay_generation != generation {
                return Ok(());
            }
            match subscribed {
                Ok(sub_id) => {
                    inner.subscriptions.insert(topic, sub_id);
                }
                Err(e) => {
                    tracing::debug!(error = %e, "a restored WalletConnect session could not subscribe");
                    Self::stop_relay_locked(&mut inner).await;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Saves then drops every session approved for `wallet_id`, with its
    /// pending requests, without telling the dapps, in one step under the
    /// client's lock: `save` gets the state to save, and only when it
    /// returns `true` are the sessions dropped, so none can settle between
    /// the save and the drop. The topics dropped; `None` when the client is
    /// disabled or the save failed, which drops nothing. A request an
    /// approval holds or a reply not sent yet is detached as teardown does,
    /// so its one answer still reaches the dapp.
    pub async fn forget_wallet_sessions(
        &self,
        wallet_id: &str,
        save: impl FnOnce(&PersistedState) -> bool,
    ) -> Option<Vec<String>> {
        let _connecting = self.connect_lock.lock().await;
        let (relay, dropped) = {
            let mut inner = self.inner.lock().await;
            if !inner.config.enabled || !save(&inner.snapshot()) {
                return None;
            }
            let owned = |s: &PersistedSession| s.wallet_id.as_deref() == Some(wallet_id);
            let topics: Vec<String> = (inner.sessions.values())
                .chain(inner.pending_sessions.values())
                .filter(|s| owned(s))
                .map(|s| s.topic.clone())
                .collect();
            let now = unix_seconds();
            let Inner {
                requests, sessions, ..
            } = &mut *inner;
            requests.detach_topics(&topics, |topic| {
                (sessions.get(topic))
                    .filter(|s| s.expiry > now)
                    .map(|s| s.sym_key.clone())
            });
            if inner.requests.has_queued(Route::Detached) {
                self.schedule_detached_retry(&mut inner, Duration::ZERO);
            }
            self.schedule_detached_expiry(&mut inner);
            let dropped: Vec<_> = (topics.iter())
                .map(|topic| (topic.clone(), inner.forget_session(topic)))
                .collect();
            (inner.relay.clone(), dropped)
        };
        if let Some(relay) = relay {
            for (topic, sub_id) in &dropped {
                if let Some(sub_id) = sub_id {
                    let _ = relay.unsubscribe(topic, sub_id).await;
                }
            }
        }
        Some(dropped.into_iter().map(|(topic, _)| topic).collect())
    }

    /// Erases all in-memory keys, sessions, pairings, disables the client, and
    /// closes the relay connection (e.g. on vault lock). Requests that
    /// [`Self::decline_pending_requests`] detached keep their session key
    /// until their one reply is delivered or their deadline passes.
    pub async fn clear_memory(&self) {
        let mut inner = self.inner.lock().await;
        inner.disable();
        Self::stop_relay_locked(&mut inner).await;
        inner.auth_key =
            RelayAuthKey::generate().unwrap_or_else(|_| RelayAuthKey::from_seed([0; 32]));
        inner.pairings.clear();
        inner.provisional_pairings.clear();
        inner.sessions.clear();
        inner.pending_sessions.clear();
        inner.settle_waiters.clear();
        inner.proposals.clear();
        inner.requests.clear_attached();
        inner.seen_ids.clear();
    }

    /// Whether any pairing or session topic needs a relay connection.
    pub async fn has_topics(&self) -> bool {
        let inner = self.inner.lock().await;
        !inner.pairings.is_empty() || !inner.sessions.is_empty()
    }

    /// Whether `other` is a handle to this same client.
    pub fn same_client(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Stops taking new requests and answers every one still pending with
    /// `code`, waiting at most `within` for the relay to take the replies,
    /// so a teardown that follows does not leave the dapp waiting for its
    /// timeout. Every request is detached: a denial the relay did not take
    /// in time, or that found no relay, and the one reply of a request whose
    /// approval was reserved or that was answered but not delivered yet,
    /// still go out after [`Self::clear_memory`], over a relay connection of
    /// their own, until their deadline.
    pub async fn decline_pending_requests(&self, code: i64, message: &str, within: Duration) {
        let decline = Reply::Err {
            code,
            message: message.to_owned(),
        };
        let (relay, batch) = {
            let mut inner = self.inner.lock().await;
            inner.disable();
            let now = unix_seconds();
            let Inner {
                requests, sessions, ..
            } = &mut *inner;
            let declined = requests.detach(&decline, |topic| {
                (sessions.get(topic))
                    .filter(|s| s.expiry > now)
                    .map(|s| s.sym_key.clone())
            });
            let relay = inner.relay.clone();
            let batch: Vec<_> = (declined.into_iter())
                .filter(|_| relay.is_some())
                .filter_map(|key| {
                    let envelope = Self::start_detached_send(&mut inner.requests, &key)?;
                    Some((key, envelope))
                })
                .collect();
            if inner.requests.has_queued(Route::Detached) {
                self.schedule_detached_retry(&mut inner, Duration::ZERO);
            }
            self.schedule_detached_expiry(&mut inner);
            (relay, batch)
        };
        let Some(relay) = relay else {
            return;
        };
        let sends = (batch.into_iter())
            .map(|(key, envelope)| self.spawn_send(relay.clone(), key, envelope));
        let _ = tokio::time::timeout(within, futures_util::future::join_all(sends)).await;
    }

    pub async fn snapshot_state(&self) -> PersistedState {
        self.inner.lock().await.snapshot()
    }

    /// The state to save, or `None` once the client was disabled or cleared,
    /// so a save queued before teardown cannot overwrite the saved sessions.
    pub async fn snapshot_if_enabled(&self) -> Option<PersistedState> {
        let inner = self.inner.lock().await;
        inner.config.enabled.then(|| inner.snapshot())
    }

    async fn stop_relay_locked(inner: &mut Inner) {
        if let Some(abort) = inner.pump_abort.take() {
            abort.abort();
        }
        if let Some(relay) = inner.relay.take() {
            relay.close().await;
        }
        inner.subscriptions.clear();
    }

    /// Connects to the configured WalletConnect relay and subscribes to all
    /// active pairing and session topics. Refuses when disabled or missing
    /// project id without opening any socket.
    pub async fn connect(&self) -> Result<(), Error> {
        let _connecting = self.connect_lock.lock().await;
        self.prune_expired().await;
        let (relay_url, project_id, auth_key, topics, epoch) = {
            let inner = self.inner.lock().await;
            inner.ensure_ready()?;
            if inner.relay.is_some() {
                drop(inner);
                self.flush_outbox().await;
                return Ok(());
            }
            let topics: Vec<String> = inner
                .pairings
                .keys()
                .chain(
                    (inner.provisional_pairings.iter())
                        .filter(|(_, p)| !p.deleted)
                        .map(|(t, _)| t),
                )
                .chain(inner.sessions.keys())
                .chain(inner.pending_sessions.keys())
                .cloned()
                .collect();
            (
                inner.config.relay_url.clone(),
                inner.config.project_id.clone().unwrap_or_default(),
                inner.auth_key.clone(),
                topics,
                inner.epoch,
            )
        };

        let (relay, mut rx) =
            RelayClient::connect(&relay_url, &project_id, &auth_key, unix_seconds()).await?;
        let relay = ClosingRelay(Some(relay));

        let mut subs = HashMap::new();
        for topic in topics {
            self.ensure_epoch(epoch).await?;
            subs.insert(topic.clone(), relay.get().subscribe(&topic).await?);
        }

        {
            let mut inner = self.inner.lock().await;
            if !inner.config.enabled || inner.epoch != epoch {
                return Err(Error::Disabled);
            }
            if inner.relay.is_some() {
                return Ok(());
            }
            let generation = self.next_relay_generation.fetch_add(1, Ordering::Relaxed);
            inner.relay = Some(relay.keep());
            inner.relay_generation = generation;
            inner.subscriptions = subs;
            let this = self.clone();
            let pump = tokio::spawn(async move {
                let mut prune_tick = tokio::time::interval(PRUNE_INTERVAL);
                prune_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                prune_tick.tick().await;
                loop {
                    tokio::select! {
                        maybe_data = rx.recv() => {
                            let Some(data) = maybe_data else {
                                break;
                            };
                            this.handle_relay_data(data).await;
                        }
                        _ = prune_tick.tick() => {
                            this.prune_expired().await;
                        }
                    }
                }
                {
                    let mut inner = this.inner.lock().await;
                    if inner.relay_generation == generation {
                        inner.relay = None;
                        inner.subscriptions.clear();
                    }
                }
                this.emit_event(WalletEvent::RelayDisconnected);
            });
            inner.pump_abort = Some(pump.abort_handle());
        }
        self.flush_outbox().await;
        Ok(())
    }

    async fn ensure_epoch(&self, epoch: u64) -> Result<(), Error> {
        let inner = self.inner.lock().await;
        if inner.config.enabled && inner.epoch == epoch {
            Ok(())
        } else {
            Err(Error::Disabled)
        }
    }

    /// Sends replies that could not leave earlier, one at a time, while their
    /// request and session are still live; drops the rest.
    async fn flush_outbox(&self) {
        loop {
            let (relay, key, envelope) = {
                let mut inner = self.inner.lock().await;
                let Some(relay) = inner.relay.clone() else {
                    return;
                };
                let now = unix_seconds();
                inner.retain_live_outbox(now);
                let Some(key) = inner.requests.first_queued(Route::Attached) else {
                    return;
                };
                let Some(sym_key) = inner.live_session_key(&key.0, now) else {
                    inner.requests.remove(&key);
                    continue;
                };
                let Some(envelope) = (inner.requests).start_send(&key, |reply| {
                    Self::encode_reply(&sym_key, key.1, reply).ok()
                }) else {
                    continue;
                };
                (relay, key, envelope)
            };
            let Ok((sent, requeued)) = self.spawn_send(relay, key, envelope).await else {
                return;
            };
            if requeued.is_some() || matches!(&sent, Err(err) if Self::may_resend(err)) {
                return;
            }
        }
    }

    /// Publishes `envelope`, the reply of `key` a send started, and ends
    /// that send, in a task of its own: cancelling whoever waits for it,
    /// as teardown does, never leaves the reply marked as sending.
    fn spawn_send(
        &self,
        relay: RelayClient,
        key: RequestKey,
        envelope: String,
    ) -> tokio::task::JoinHandle<(Result<(), Error>, Option<Route>)> {
        let this = self.clone();
        tokio::spawn(async move {
            let sent = Self::publish_reply(&relay, &key.0, &envelope).await;
            let requeued = this.finish_send(&key, &sent).await;
            (sent, requeued)
        })
    }

    /// Starts a send of the detached reply of `key`, encoded with its own
    /// session key.
    fn start_detached_send(requests: &mut Requests, key: &RequestKey) -> Option<String> {
        let sym_key = requests.entry(key).and_then(|e| e.detached.clone());
        requests.start_send(key, |reply| {
            Self::encode_reply(sym_key.as_ref()?, key.1, reply).ok()
        })
    }

    /// Ends a send of `key` that returned `sent`: the reply is gone, or
    /// queued again on the route that resends it, which is then armed.
    async fn finish_send(&self, key: &RequestKey, sent: &Result<(), Error>) -> Option<Route> {
        let mut inner = self.inner.lock().await;
        let resend = matches!(sent, Err(err) if Self::may_resend(err));
        let attached_live = inner.config.enabled && inner.sessions.contains_key(&key.0);
        let route = inner.requests.finish_send(key, resend, attached_live)?;
        match route {
            Route::Attached => self.schedule_outbox_retry(&mut inner),
            Route::Detached => self.schedule_detached_retry(&mut inner, OUTBOX_RETRY_BASE),
        }
        Some(route)
    }

    /// Starts the client's one retry loop for queued replies unless it runs.
    fn schedule_outbox_retry(&self, inner: &mut Inner) {
        if inner
            .outbox_retry
            .as_ref()
            .is_some_and(|t| !t.is_finished())
        {
            return;
        }
        let this = self.clone();
        let task = tokio::spawn(async move { this.retry_outbox().await });
        inner.outbox_retry = Some(task.abort_handle());
    }

    /// Resends queued replies with backoff, reconnecting when no relay is
    /// installed, until none is left to send or the client is disabled or
    /// cleared.
    async fn retry_outbox(&self) {
        let mut delay = OUTBOX_RETRY_BASE;
        loop {
            tokio::time::sleep(delay).await;
            if !self.outbox_pending().await {
                return;
            }
            let _ = self.connect().await;
            if !self.outbox_pending().await {
                return;
            }
            delay = delay.saturating_mul(2).min(OUTBOX_RETRY_MAX);
        }
    }

    /// Whether the retry task should go on; when not, it gives up its slot
    /// under the same lock so a reply queued right after starts a new one.
    async fn outbox_pending(&self) -> bool {
        let mut inner = self.inner.lock().await;
        inner.retain_live_outbox(unix_seconds());
        let pending = inner.config.enabled && inner.requests.has_queued(Route::Attached);
        if !pending {
            inner.outbox_retry = None;
        }
        pending
    }

    /// Starts the one retry loop for detached replies, first sending after
    /// `first`, unless it runs. It is not stopped by teardown, only by
    /// delivery or the replies' deadlines.
    fn schedule_detached_retry(&self, inner: &mut Inner, first: Duration) {
        if inner
            .detached_retry
            .as_ref()
            .is_some_and(|t| !t.is_finished())
        {
            return;
        }
        let this = self.clone();
        let task = tokio::spawn(async move { this.retry_detached(first).await });
        inner.detached_retry = Some(task.abort_handle());
    }

    /// (Re)starts the one task that drops each detached request at its
    /// deadline, so it wakes for the earliest one, also one just detached;
    /// none when none is detached. Like the detached retry it outlives
    /// teardown, so a request whose reply never comes, as when its approval
    /// failed, still gives up its session key on time. The task changes
    /// state only under `inner`, which the caller holds, so aborting it
    /// loses nothing.
    fn schedule_detached_expiry(&self, inner: &mut Inner) {
        if let Some(task) = inner.detached_expiry.take() {
            task.abort();
        }
        if inner.requests.next_detached_deadline().is_none() {
            return;
        }
        let this = self.clone();
        let task = tokio::spawn(async move { this.expire_detached().await });
        inner.detached_expiry = Some(task.abort_handle());
    }

    /// Drops detached requests as their deadlines pass, until none is left;
    /// it gives up its slot under the same lock it finds none under.
    async fn expire_detached(&self) {
        loop {
            let wait = {
                let mut inner = self.inner.lock().await;
                let now = unix_seconds();
                inner.requests.expire_detached(now);
                let Some(deadline) = inner.requests.next_detached_deadline() else {
                    inner.detached_expiry = None;
                    return;
                };
                Duration::from_secs(deadline.saturating_sub(now).max(1))
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Resends detached replies with backoff, each round over one relay
    /// connection of its own, until every one landed or passed its deadline.
    async fn retry_detached(&self, first: Duration) {
        let mut wait = first;
        let mut delay = OUTBOX_RETRY_BASE;
        loop {
            tokio::time::sleep(wait).await;
            let (target, batch) = {
                let mut inner = self.inner.lock().await;
                inner.retain_live_outbox(unix_seconds());
                let mut batch = Vec::new();
                while let Some(key) = inner.requests.first_queued(Route::Detached) {
                    let expires_at = inner.requests.entry(&key).map(|e| e.request.expires_at);
                    if let Some(envelope) = Self::start_detached_send(&mut inner.requests, &key) {
                        batch.push((key, envelope, expires_at.unwrap_or_default()));
                    }
                }
                if batch.is_empty() {
                    inner.detached_retry = None;
                    return;
                }
                (Self::relay_target(&inner), batch)
            };
            let sent = Self::publish_detached(target, &batch).await;
            let mut inner = self.inner.lock().await;
            for ((key, _, _), sent) in batch.iter().zip(sent) {
                let resend = matches!(&sent, Err(err) if Self::may_resend(err));
                inner.requests.finish_send(key, resend, false);
            }
            drop(inner);
            wait = delay;
            delay = delay.saturating_mul(2).min(OUTBOX_RETRY_MAX);
        }
    }

    fn relay_target(inner: &Inner) -> (String, String) {
        (
            inner.config.relay_url.clone(),
            inner.config.project_id.clone().unwrap_or_default(),
        )
    }

    /// Publishes each `(key, envelope, deadline)` over one new relay
    /// connection, unless its deadline passed by its turn; a connection
    /// that cannot be opened leaves every reply unsent.
    async fn publish_detached(
        (relay_url, project_id): (String, String),
        batch: &[(RequestKey, String, u64)],
    ) -> Vec<Result<(), Error>> {
        let opened = async {
            let auth_key = RelayAuthKey::generate()?;
            let (relay, _rx) =
                RelayClient::connect(&relay_url, &project_id, &auth_key, unix_seconds()).await?;
            Ok::<_, Error>(ClosingRelay(Some(relay)))
        }
        .await;
        let relay = match opened {
            Ok(relay) => relay,
            Err(err) => {
                tracing::warn!(error = %err, "could not reach the relay to answer a WalletConnect request after teardown");
                return batch
                    .iter()
                    .map(|_| Err(Error::Relay(NOT_CONNECTED.into())))
                    .collect();
            }
        };
        let mut sent = Vec::with_capacity(batch.len());
        for ((topic, _), envelope, expires_at) in batch {
            sent.push(if *expires_at <= unix_seconds() {
                Err(Error::Protocol(
                    "the request expired before its reply".into(),
                ))
            } else {
                Self::publish_reply(relay.get(), topic, envelope).await
            });
        }
        sent
    }

    fn encode_reply(
        sym_key: &Zeroizing<[u8; 32]>,
        id: u64,
        reply: &Reply,
    ) -> Result<String, Error> {
        let plain = match reply {
            Reply::Ok(result) => serde_json::to_vec(&JsonRpcResult::new(id, result.clone())),
            Reply::Err { code, message } => {
                serde_json::to_vec(&JsonRpcFailure::new(id, *code, message))
            }
        }
        .map_err(|e| Error::Protocol(e.to_string()))?;
        encrypt_type0(sym_key, &plain)
    }

    async fn publish_reply(relay: &RelayClient, topic: &str, envelope: &str) -> Result<(), Error> {
        relay
            .publish(
                topic,
                envelope,
                TTL_REQUEST,
                TAG_SESSION_REQUEST_RESP,
                false,
            )
            .await
    }

    /// Whether a reply that failed with `err` may be sent again: it never
    /// left, or it left without an acknowledgement (resent as the same bytes).
    fn may_resend(err: &Error) -> bool {
        Self::never_left(err) || crate::relay::is_unacknowledged(err)
    }

    fn never_left(err: &Error) -> bool {
        crate::relay::is_unsent(err)
            || matches!(err, Error::Relay(reason) if reason == NOT_CONNECTED)
    }

    pub async fn disconnect_relay(&self) {
        let mut inner = self.inner.lock().await;
        Self::stop_relay_locked(&mut inner).await;
    }

    /// Pairs from a `wc:` v2 URI, connecting to the relay if needed and
    /// subscribing to the pairing topic.
    pub async fn pair(&self, uri: &str) -> Result<PairingUri, Error> {
        let now = unix_seconds();
        {
            let inner = self.inner.lock().await;
            inner.ensure_ready()?;
        }
        let parsed = PairingUri::parse(uri, now)?;
        self.connect().await?;

        let expiry = parsed
            .expiry_timestamp
            .unwrap_or_else(|| now.saturating_add(DEFAULT_PAIRING_EXPIRY_SECS));
        let pairing = PersistedPairing {
            topic: parsed.topic.clone(),
            sym_key: parsed.sym_key.clone(),
            expiry,
            peer_metadata: None,
        };
        let (relay, generation) = {
            let mut inner = self.inner.lock().await;
            inner.ensure_ready()?;
            let Some(relay) = inner.relay.clone() else {
                return Err(Error::Relay(NOT_CONNECTED.into()));
            };
            let provisional = (inner.provisional_pairings)
                .entry(parsed.topic.clone())
                .or_insert_with(|| ProvisionalPairing {
                    pairing: pairing.clone(),
                    attempts: 0,
                    deleted: false,
                    staged: BTreeMap::new(),
                });
            provisional.pairing = pairing.clone();
            provisional.attempts += 1;
            (relay, inner.relay_generation)
        };

        let subscribed = relay.subscribe(&parsed.topic).await;
        let (committed, staged) = {
            let mut inner = self.inner.lock().await;
            let mut deleted = false;
            let mut last = false;
            if let Some(provisional) = inner.provisional_pairings.get_mut(&parsed.topic) {
                deleted = provisional.deleted;
                provisional.attempts = provisional.attempts.saturating_sub(1);
                last = provisional.attempts == 0;
            }
            let committed = subscribed
                .and_then(|id| inner.ensure_ready().map(|()| id))
                .and_then(|sub_id| {
                    if deleted {
                        if inner.relay_generation == generation && inner.relay.is_some() {
                            let relay = relay.clone();
                            let topic = parsed.topic.clone();
                            self.spawn_reply(async move {
                                let _ = relay.unsubscribe(&topic, &sub_id).await;
                            });
                        }
                        return Err(Error::Protocol("the dapp deleted the pairing".into()));
                    }
                    Ok(sub_id)
                })
                .and_then(|sub_id| {
                    if inner.relay_generation == generation && inner.relay.is_some() {
                        inner.subscriptions.insert(parsed.topic.clone(), sub_id);
                    }
                    if inner.subscriptions.contains_key(&parsed.topic) {
                        Ok(())
                    } else {
                        Err(Error::Relay(NOT_CONNECTED.into()))
                    }
                });
            let staged = match inner.provisional_pairings.get_mut(&parsed.topic) {
                Some(provisional) if committed.is_ok() || last => {
                    std::mem::take(&mut provisional.staged)
                }
                _ => BTreeMap::new(),
            };
            if last {
                inner.provisional_pairings.remove(&parsed.topic);
            }
            let mut offered = Vec::new();
            if committed.is_ok() {
                Self::commit_pairing(&mut inner, pairing);
                for (key, proposal) in staged {
                    if add_proposal(&mut inner.proposals, key, proposal.clone()) {
                        offered.push(proposal);
                    }
                }
            }
            (committed.map(|()| parsed), offered)
        };
        for proposal in staged {
            self.emit_event(WalletEvent::ProposalReceived(proposal));
        }
        self.emit_event(WalletEvent::StateChanged);
        committed
    }

    /// Records `pairing`, subscribed on the current relay, evicting the
    /// oldest other pairing past the cap.
    fn commit_pairing(inner: &mut Inner, pairing: PersistedPairing) {
        let topic = pairing.topic.clone();
        inner.pairings.insert(topic.clone(), pairing);
        if inner.pairings.len() > MAX_PAIRINGS
            && let Some(oldest_key) = inner
                .pairings
                .iter()
                .filter(|(t, _)| **t != topic)
                .min_by_key(|(_, p)| p.expiry)
                .map(|(k, _)| k.clone())
        {
            inner.pairings.remove(&oldest_key);
            inner.seen_ids.remove(&oldest_key);
        }
    }

    pub async fn pending_proposals(&self) -> Result<Vec<SessionProposal>, Error> {
        let now = unix_seconds();
        let mut inner = self.inner.lock().await;
        inner.ensure_ready()?;
        inner.proposals.retain(|_, p| p.expiry_timestamp > now);
        Ok(inner.proposals.values().cloned().collect())
    }

    pub async fn proposal(
        &self,
        pairing_topic: &str,
        id: u64,
    ) -> Result<Option<SessionProposal>, Error> {
        let now = unix_seconds();
        let mut inner = self.inner.lock().await;
        inner.ensure_ready()?;
        inner.proposals.retain(|_, p| p.expiry_timestamp > now);
        Ok(inner
            .proposals
            .get(&(pairing_topic.to_owned(), id))
            .cloned())
    }

    pub async fn sessions(&self) -> Result<Vec<SessionSummary>, Error> {
        let now = unix_seconds();
        let mut inner = self.inner.lock().await;
        inner.ensure_ready()?;
        inner.sessions.retain(|_, s| s.expiry > now);
        Ok(inner
            .sessions
            .values()
            .map(|s| SessionSummary {
                topic: s.topic.clone(),
                peer: s.peer.clone(),
                namespaces: s.namespaces.clone(),
                expiry: s.expiry,
                wallet_id: s.wallet_id.clone(),
            })
            .collect())
    }

    pub async fn session_wallet_id(&self, topic: &str) -> Option<String> {
        self.inner
            .lock()
            .await
            .sessions
            .get(topic)
            .and_then(|s| s.wallet_id.clone())
    }

    /// Approves the pending proposal the wallet issued `handle` for: derives
    /// the X25519 session key & topic, subscribes to the session topic, replies
    /// to `wc_sessionPropose`, and sends `wc_sessionSettle`.
    pub async fn approve_proposal(
        &self,
        handle: u64,
        wallet_id: Option<String>,
        identity_ids: &[String],
        core_addresses: &[String],
    ) -> Result<SessionSummary, Error> {
        self.connect().await?;
        let (now, proposal, pairing_sym_key, metadata, relay) = {
            let mut inner = self.inner.lock().await;
            inner.ensure_ready()?;
            let now = unix_seconds();
            let proposal = inner.take_proposal(handle, now)?;
            let pairing_sym_key = inner
                .pairings
                .get(&proposal.pairing_topic)
                .map(|p| p.sym_key.clone())
                .ok_or_else(|| Error::Protocol("unknown pairing topic".into()))?;
            (
                now,
                proposal,
                pairing_sym_key,
                inner.config.metadata.clone(),
                inner.relay.clone(),
            )
        };
        let Some(relay) = relay else {
            self.restore_proposal(proposal).await;
            return Err(Error::Relay(NOT_CONNECTED.into()));
        };

        let network = self.inner.lock().await.network;
        let plan = match validate_proposal_for(&proposal, now, network) {
            Ok(plan) => plan,
            Err(err) => {
                let _ = Self::publish_error(
                    &relay,
                    &proposal.pairing_topic,
                    &pairing_sym_key,
                    proposal.id,
                    err.wc_code(),
                    &err.to_string(),
                    TAG_SESSION_PROPOSE_AUTO_REJECT,
                    TTL_PROPOSE,
                )
                .await;
                return Err(err);
            }
        };

        let peer_pub = decode_hex_32(&proposal.proposer.public_key)?;
        let (self_secret, self_pub) = generate_x25519_keypair()?;
        let session_sym_key = derive_sym_key(&self_secret, &peer_pub)?;
        let session_topic = topic_from_sym_key(&session_sym_key);
        let namespaces = build_approved_namespaces(&plan, identity_ids, core_addresses);
        let expiry = now.saturating_add(DEFAULT_SESSION_EXPIRY_SECS);
        let self_pub_hex = hex::encode(self_pub);

        let session = PersistedSession {
            topic: session_topic.clone(),
            pairing_topic: proposal.pairing_topic.clone(),
            sym_key: session_sym_key.clone(),
            peer_public_key: proposal.proposer.public_key.clone(),
            peer: proposal.proposer.metadata.clone(),
            namespaces: namespaces.clone(),
            expiry,
            wallet_id,
        };

        let summary = SessionSummary {
            topic: session.topic.clone(),
            peer: session.peer.clone(),
            namespaces: session.namespaces.clone(),
            expiry: session.expiry,
            wallet_id: session.wallet_id.clone(),
        };

        {
            let mut inner = self.inner.lock().await;
            if let Some(pairing) = inner.pairings.get_mut(&proposal.pairing_topic) {
                pairing.peer_metadata = Some(proposal.proposer.metadata.clone());
            }
            inner
                .pending_sessions
                .insert(session_topic.clone(), session);
        }

        let sub_id = match relay.subscribe(&session_topic).await {
            Ok(sub_id) => sub_id,
            Err(err) => {
                self.abandon_session(&relay, &session_topic, None).await;
                self.restore_proposal(proposal).await;
                return Err(err);
            }
        };
        self.inner
            .lock()
            .await
            .subscriptions
            .insert(session_topic.clone(), sub_id.clone());

        let propose_resp = JsonRpcResult::new(
            proposal.id,
            SessionProposeResult {
                relay: RelayProtocol::irn(),
                responder_public_key: self_pub_hex.clone(),
            },
        );
        let propose_sent = match serde_json::to_vec(&propose_resp)
            .map_err(|e| Error::Protocol(e.to_string()))
            .and_then(|plain| encrypt_type0(&pairing_sym_key, &plain))
        {
            Ok(env) => {
                relay
                    .publish(
                        &proposal.pairing_topic,
                        &env,
                        TTL_PROPOSE,
                        TAG_SESSION_PROPOSE_RESP,
                        false,
                    )
                    .await
            }
            Err(err) => Err(err),
        };
        if let Err(err) = propose_sent {
            self.abandon_session(&relay, &session_topic, Some(&sub_id))
                .await;
            if crate::relay::is_unsent(&err) {
                self.restore_proposal(proposal).await;
            }
            return Err(err);
        }

        let settle_id = self.next_rpc_id.fetch_add(1, Ordering::Relaxed);
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        self.inner
            .lock()
            .await
            .settle_waiters
            .insert(session_topic.clone(), (settle_id, ack_tx));
        let settle_req = JsonRpcRequest::new(
            settle_id,
            "wc_sessionSettle",
            SessionSettleParams {
                relay: RelayProtocol::irn(),
                controller: Proposer {
                    public_key: self_pub_hex,
                    metadata,
                },
                namespaces,
                expiry,
            },
        );
        let settle_sent = match serde_json::to_vec(&settle_req)
            .map_err(|e| Error::Protocol(e.to_string()))
            .and_then(|plain| encrypt_type0(&session_sym_key, &plain))
        {
            Ok(env) => {
                relay
                    .publish(&session_topic, &env, TTL_SETTLE, TAG_SESSION_SETTLE, false)
                    .await
            }
            Err(err) => Err(err),
        };
        if let Err(err) = settle_sent
            && !self.withdraw_settle(&session_topic).await
        {
            self.abandon_session(&relay, &session_topic, Some(&sub_id))
                .await;
            return Err(err);
        }
        let answer = match tokio::time::timeout(SETTLE_ACK_TIMEOUT, ack_rx).await {
            Ok(Ok(accepted)) => Some(accepted),
            Ok(Err(_)) | Err(_) => self.withdraw_settle(&session_topic).await.then_some(true),
        };
        match answer {
            Some(true) => {}
            Some(false) => {
                self.abandon_session(&relay, &session_topic, Some(&sub_id))
                    .await;
                return Err(Error::Protocol("the dapp refused the session".into()));
            }
            None => {
                Self::publish_session_delete(
                    &relay,
                    &session_topic,
                    &session_sym_key,
                    self.next_rpc_id.fetch_add(1, Ordering::Relaxed),
                    WC_ERR_EXPIRED,
                    "Session settlement was not acknowledged.",
                )
                .await;
                self.abandon_session(&relay, &session_topic, Some(&sub_id))
                    .await;
                return Err(Error::Protocol(
                    "the dapp did not acknowledge the session".into(),
                ));
            }
        }
        if !self
            .inner
            .lock()
            .await
            .sessions
            .contains_key(&session_topic)
        {
            self.abandon_session(&relay, &session_topic, Some(&sub_id))
                .await;
            return Err(Error::Protocol(
                "session was removed during approval".into(),
            ));
        }
        Ok(summary)
    }

    /// Stops waiting for the settle answer on `topic`; whether the dapp's
    /// acceptance already committed the session.
    async fn withdraw_settle(&self, topic: &str) -> bool {
        let mut inner = self.inner.lock().await;
        inner.settle_waiters.remove(topic);
        inner.sessions.contains_key(topic)
    }

    /// Commits the pending session on `topic` once the dapp accepts its
    /// settlement, before any later frame for the topic is handled.
    async fn settle_answered(&self, topic: &str, id: u64, accepted: bool) {
        let (settled, evicted, relay) = {
            let mut inner = self.inner.lock().await;
            if !inner.config.enabled
                || !inner
                    .settle_waiters
                    .get(topic)
                    .is_some_and(|(settle_id, _)| *settle_id == id)
            {
                return;
            }
            let Some((_, tx)) = inner.settle_waiters.remove(topic) else {
                return;
            };
            let promoted = if accepted {
                Self::promote_session(&mut inner, topic)
            } else {
                None
            };
            let _ = tx.send(accepted);
            let Some((settled, evicted)) = promoted else {
                return;
            };
            (settled, evicted, inner.relay.clone())
        };
        if let Some((topic, sub_id)) = evicted {
            if let (Some(relay), Some(sub_id)) = (relay, sub_id) {
                let unsubscribed = topic.clone();
                self.spawn_reply(async move {
                    let _ = relay.unsubscribe(&unsubscribed, &sub_id).await;
                });
            }
            self.emit_event(WalletEvent::SessionDeleted { topic });
        }
        self.emit_event(WalletEvent::SessionSettled(settled));
        self.emit_event(WalletEvent::StateChanged);
    }

    /// Moves the pending session on `topic` into `sessions`, evicting the
    /// oldest one past the cap; the settled summary and the evicted topic
    /// with its subscription.
    #[allow(clippy::type_complexity)]
    fn promote_session(
        inner: &mut Inner,
        topic: &str,
    ) -> Option<(SessionSummary, Option<(String, Option<String>)>)> {
        let session = inner.pending_sessions.remove(topic)?;
        let summary = SessionSummary {
            topic: session.topic.clone(),
            peer: session.peer.clone(),
            namespaces: session.namespaces.clone(),
            expiry: session.expiry,
            wallet_id: session.wallet_id.clone(),
        };
        inner.sessions.insert(topic.to_owned(), session);
        let oldest = (inner.sessions.len() > MAX_SESSIONS)
            .then(|| {
                inner
                    .sessions
                    .iter()
                    .filter(|(t, _)| t.as_str() != topic)
                    .min_by_key(|(_, s)| s.expiry)
                    .map(|(k, _)| k.clone())
            })
            .flatten();
        let evicted = oldest.map(|oldest| {
            let sub_id = inner.forget_session(&oldest);
            (oldest, sub_id)
        });
        Some((summary, evicted))
    }

    async fn publish_session_delete(
        relay: &RelayClient,
        topic: &str,
        sym_key: &Zeroizing<[u8; 32]>,
        id: u64,
        code: i64,
        message: &str,
    ) {
        let req = JsonRpcRequest::new(
            id,
            "wc_sessionDelete",
            SessionDeleteParams {
                code,
                message: message.into(),
            },
        );
        if let Ok(plain) = serde_json::to_vec(&req)
            && let Ok(env) = encrypt_type0(sym_key, &plain)
        {
            let _ = relay
                .publish(topic, &env, TTL_SESSION_DELETE, TAG_SESSION_DELETE, false)
                .await;
        }
    }

    async fn restore_proposal(&self, proposal: SessionProposal) {
        let mut inner = self.inner.lock().await;
        if inner.config.enabled && inner.pairings.contains_key(&proposal.pairing_topic) {
            inner
                .proposals
                .entry((proposal.pairing_topic.clone(), proposal.id))
                .or_insert(proposal);
        }
    }

    async fn abandon_session(&self, relay: &RelayClient, topic: &str, sub_id: Option<&str>) {
        {
            self.inner.lock().await.forget_session(topic);
        }
        self.emit_event(WalletEvent::StateChanged);
        if let Some(sub_id) = sub_id {
            let _ = relay.unsubscribe(topic, sub_id).await;
        }
    }

    /// Rejects the pending proposal the wallet issued `handle` for, with
    /// WalletConnect error 5000 (`User rejected`).
    pub async fn reject_proposal(&self, handle: u64) -> Result<(), Error> {
        self.connect().await?;
        let (proposal, pairing_sym_key, relay) = {
            let mut inner = self.inner.lock().await;
            inner.ensure_ready()?;
            let proposal = inner.take_proposal(handle, unix_seconds())?;
            let sym_key = inner
                .pairings
                .get(&proposal.pairing_topic)
                .map(|p| p.sym_key.clone());
            (proposal, sym_key, inner.relay.clone())
        };
        let Some(sym_key) = pairing_sym_key else {
            return Ok(());
        };
        let sent = match relay {
            Some(relay) => {
                Self::publish_error(
                    &relay,
                    &proposal.pairing_topic,
                    &sym_key,
                    proposal.id,
                    WC_ERR_USER_REJECTED,
                    "User rejected",
                    TAG_SESSION_PROPOSE_REJECT,
                    TTL_PROPOSE,
                )
                .await
            }
            None => Err(Error::Relay(NOT_CONNECTED.into())),
        };
        if let Err(err) = &sent
            && Self::never_left(err)
        {
            self.restore_proposal(proposal).await;
        }
        sent
    }

    /// Sends a JSON-RPC result for a pending `wc_sessionRequest`.
    /// No-op if the request was already answered or pruned. A request or
    /// session past its deadline is dropped without a reply. A reply that
    /// never left is queued and sent after the next successful `connect`.
    pub async fn respond_request_ok(
        &self,
        topic: &str,
        request_id: u64,
        result: Value,
    ) -> Result<(), Error> {
        self.respond(topic, request_id, Reply::Ok(result), true)
            .await
    }

    /// Sends a JSON-RPC error for a pending `wc_sessionRequest`.
    /// No-op if the request was already answered or pruned. A reply that never
    /// left is queued and sent after the next successful `connect`.
    pub async fn respond_request_err(
        &self,
        topic: &str,
        request_id: u64,
        code: i64,
        message: &str,
    ) -> Result<(), Error> {
        self.respond(
            topic,
            request_id,
            Reply::Err {
                code,
                message: message.to_owned(),
            },
            false,
        )
        .await
    }

    /// Whether `(topic, request_id)` is still waiting for a reply with at
    /// least `margin_secs` left before its request and session deadlines.
    pub async fn request_is_live(&self, topic: &str, request_id: u64, margin_secs: u64) -> bool {
        let inner = self.inner.lock().await;
        let cutoff = unix_seconds().saturating_add(margin_secs);
        inner.config.enabled
            && inner
                .requests
                .is_waiting(&(topic.to_owned(), request_id), cutoff)
            && inner.sessions.get(topic).is_some_and(|s| s.expiry > cutoff)
    }

    /// Reserves `(topic, request_id)` for an approval while it is pending
    /// with at least `margin_secs` left before its request and session
    /// deadlines: runs `reserve` under the lock every transition of the
    /// request takes, and moves it to reserved only when `reserve` returns
    /// `Some`. A reserved request is never declined by teardown; its answer
    /// is still delivered after it. `Some(None)` without running `reserve`
    /// while another approval holds it; `None` when it is no longer live.
    pub async fn reserve_live_request<R>(
        &self,
        topic: &str,
        request_id: u64,
        margin_secs: u64,
        reserve: impl FnOnce() -> Option<R>,
    ) -> Option<Option<R>> {
        let mut inner = self.inner.lock().await;
        let key = (topic.to_owned(), request_id);
        let cutoff = unix_seconds().saturating_add(margin_secs);
        let live = inner.config.enabled
            && inner.requests.is_waiting(&key, cutoff)
            && inner.sessions.get(topic).is_some_and(|s| s.expiry > cutoff);
        if !live {
            return None;
        }
        if inner
            .requests
            .entry(&key)
            .is_some_and(|e| e.stage != Stage::Pending)
        {
            return Some(None);
        }
        let reserved = reserve();
        if reserved.is_some() {
            inner.requests.reserve(&key, cutoff);
        }
        Some(reserved)
    }

    /// Returns a reserved `(topic, request_id)` to pending after an approval
    /// that ended without answering it, and only then runs `release` under
    /// the same lock, so the request reopens in one step with whatever
    /// `release` does. `false`, without running `release`, when the request
    /// cannot reopen here: teardown detached it, or it is gone.
    pub async fn release_request(
        &self,
        topic: &str,
        request_id: u64,
        release: impl FnOnce(),
    ) -> bool {
        let mut inner = self.inner.lock().await;
        let released = inner.requests.release(&(topic.to_owned(), request_id));
        if released {
            release();
        }
        released
    }

    async fn respond(
        &self,
        topic: &str,
        request_id: u64,
        reply: Reply,
        require_ready: bool,
    ) -> Result<(), Error> {
        let key = (topic.to_owned(), request_id);
        let (envelope, relay) = {
            let mut inner = self.inner.lock().await;
            let now = unix_seconds();
            let Some(entry) = inner.requests.entry(&key) else {
                return Ok(());
            };
            if !matches!(entry.stage, Stage::Pending | Stage::Reserved) {
                return Ok(());
            }
            let expires_at = entry.request.expires_at;
            let sym_key = match entry.detached.clone() {
                Some(sym_key) => {
                    if expires_at <= now {
                        inner.requests.remove(&key);
                        return Ok(());
                    }
                    Some(sym_key)
                }
                None => {
                    if require_ready {
                        inner.ensure_ready()?;
                    }
                    let session = inner
                        .sessions
                        .get(topic)
                        .map(|s| (s.sym_key.clone(), s.expiry));
                    match session {
                        Some((_, expiry))
                            if matches!(reply, Reply::Ok(_))
                                && (expires_at <= now || expiry <= now) =>
                        {
                            None
                        }
                        Some((sym_key, _)) => Some(sym_key),
                        None => None,
                    }
                }
            };
            let Some(sym_key) = sym_key else {
                inner.requests.remove(&key);
                return Ok(());
            };
            let envelope = match Self::encode_reply(&sym_key, request_id, &reply) {
                Ok(envelope) => envelope,
                Err(err) => {
                    inner.requests.remove(&key);
                    return Err(err);
                }
            };
            let detached = inner
                .requests
                .entry(&key)
                .is_some_and(|e| e.detached.is_some());
            let answered = inner.requests.answer(&key, reply, envelope.clone());
            debug_assert!(answered, "a waiting request takes its first answer");
            let relay = if detached {
                Err((Self::relay_target(&inner), expires_at))
            } else {
                Ok(inner.relay.clone())
            };
            (envelope, relay)
        };
        let this = self.clone();
        let sending = tokio::spawn(async move {
            let sent = match relay {
                Ok(Some(relay)) => Self::publish_reply(&relay, &key.0, &envelope).await,
                Ok(None) => Err(Error::Relay(NOT_CONNECTED.into())),
                Err((target, expires_at)) => {
                    let batch = [(key.clone(), envelope, expires_at)];
                    let sent = Self::publish_detached(target, &batch).await;
                    sent.into_iter()
                        .next()
                        .unwrap_or_else(|| Err(Error::Relay(NOT_CONNECTED.into())))
                }
            };
            if this.finish_send(&key, &sent).await == Some(Route::Attached) {
                tokio::spawn(async move {
                    let _ = this.connect().await;
                });
            }
            sent
        });
        sending
            .await
            .unwrap_or_else(|_| Err(Error::Relay(NOT_CONNECTED.into())))
    }

    /// Disconnects an active session by sending `wc_sessionDelete` (6000),
    /// unsubscribing from its topic, and dropping its pending requests.
    pub async fn disconnect_session(&self, topic: &str) -> Result<(), Error> {
        if self.inner.lock().await.relay.is_none() {
            let _ = self.connect().await;
        }
        self.disconnect_session_saved(topic, |_| Ok(())).await
    }

    /// Like [`Self::disconnect_session`], without connecting first, and
    /// handing `save` the state
    /// without the session, under the lock that teardown also takes. The
    /// session is removed only once `save` succeeds, so a lock or teardown
    /// while the relay is told cannot leave a saved copy that restores it.
    pub async fn disconnect_session_saved(
        &self,
        topic: &str,
        save: impl FnOnce(&PersistedState) -> Result<(), String>,
    ) -> Result<(), Error> {
        let (session, sub_id, relay) = {
            let mut inner = self.inner.lock().await;
            inner.ensure_ready()?;
            if !inner.sessions.contains_key(topic) {
                return Err(Error::Protocol("unknown session".into()));
            }
            let mut after = inner.snapshot();
            after.sessions.retain(|s| s.topic != topic);
            save(&after).map_err(Error::Storage)?;
            let session = inner
                .sessions
                .get(topic)
                .cloned()
                .ok_or_else(|| Error::Protocol("unknown session".into()))?;
            let sub_id = inner.forget_session(topic);
            (session, sub_id, inner.relay.clone())
        };
        if let Some(relay) = relay {
            Self::publish_session_delete(
                &relay,
                topic,
                &session.sym_key,
                self.next_rpc_id.fetch_add(1, Ordering::Relaxed),
                WC_ERR_USER_DISCONNECTED,
                "User disconnected.",
            )
            .await;
            if let Some(sub_id) = sub_id {
                let _ = relay.unsubscribe(topic, &sub_id).await;
            }
        }
        self.emit_event(WalletEvent::SessionDeleted {
            topic: topic.to_owned(),
        });
        self.emit_event(WalletEvent::StateChanged);
        Ok(())
    }

    /// Expires stale proposals, requests, and sessions.
    pub async fn prune_expired(&self) {
        let now = unix_seconds();
        let (expired_proposals, expired_requests, expired_sessions, pruned_any, relay) = {
            let mut inner = self.inner.lock().await;
            let Inner {
                proposals,
                pairings,
                requests,
                sessions,
                seen_ids,
                relay,
                ..
            } = &mut *inner;
            let mut expired_proposals = Vec::new();
            proposals.retain(|_, p| {
                if p.expiry_timestamp <= now {
                    if let Some(pairing) = pairings.get(&p.pairing_topic) {
                        expired_proposals.push((
                            p.pairing_topic.clone(),
                            pairing.sym_key.clone(),
                            p.id,
                        ));
                    }
                    false
                } else {
                    true
                }
            });
            let expired_requests: Vec<_> = (requests.expire(now).into_iter())
                .filter_map(|(topic, id)| {
                    let sym_key = sessions.get(&topic)?.sym_key.clone();
                    Some((topic, sym_key, id))
                })
                .collect();
            let mut expired_sessions = Vec::new();
            sessions.retain(|topic, s| {
                if s.expiry > now {
                    true
                } else {
                    seen_ids.remove(topic);
                    expired_sessions.push(topic.clone());
                    false
                }
            });
            for topic in &expired_sessions {
                requests.drop_topic(topic);
            }
            requests.drop_undeliverable(now, |topic| sessions.contains_key(topic));
            let prev_pairings = pairings.len();
            pairings.retain(|topic, p| {
                if p.expiry > now {
                    true
                } else {
                    seen_ids.remove(topic);
                    false
                }
            });
            let pruned_any = !expired_proposals.is_empty()
                || !expired_requests.is_empty()
                || !expired_sessions.is_empty()
                || pairings.len() != prev_pairings;
            (
                expired_proposals,
                expired_requests,
                expired_sessions,
                pruned_any,
                relay.clone(),
            )
        };
        if let Some(relay) = relay
            && (!expired_proposals.is_empty() || !expired_requests.is_empty())
        {
            self.spawn_reply(async move {
                for (topic, sym_key, id) in expired_proposals {
                    let _ = Self::publish_error(
                        &relay,
                        &topic,
                        &sym_key,
                        id,
                        WC_ERR_EXPIRED,
                        "Proposal expired",
                        TAG_SESSION_PROPOSE_AUTO_REJECT,
                        TTL_PROPOSE,
                    )
                    .await;
                }
                for (topic, sym_key, id) in expired_requests {
                    let _ = Self::publish_error(
                        &relay,
                        &topic,
                        &sym_key,
                        id,
                        WC_ERR_EXPIRED,
                        "Request expired",
                        TAG_SESSION_REQUEST_RESP,
                        TTL_REQUEST,
                    )
                    .await;
                }
            });
        }
        for topic in expired_sessions {
            self.emit_event(WalletEvent::SessionDeleted { topic });
        }
        if pruned_any {
            self.emit_event(WalletEvent::StateChanged);
        }
    }

    async fn handle_relay_data(&self, data: RelaySubscriptionData) {
        let now = unix_seconds();
        enum TopicKind {
            Pairing {
                sym_key: Zeroizing<[u8; 32]>,
                expiry: u64,
            },
            Session {
                sym_key: Zeroizing<[u8; 32]>,
                peer: Metadata,
                namespaces: BTreeMap<String, crate::protocol::ApprovedNamespace>,
                expiry: u64,
            },
        }

        let (kind, relay) = {
            let inner = self.inner.lock().await;
            if !inner.config.enabled {
                return;
            }
            let kind = if let Some(s) = inner
                .sessions
                .get(&data.topic)
                .or_else(|| inner.pending_sessions.get(&data.topic))
            {
                Some(TopicKind::Session {
                    sym_key: s.sym_key.clone(),
                    peer: s.peer.clone(),
                    namespaces: s.namespaces.clone(),
                    expiry: s.expiry,
                })
            } else {
                inner
                    .provisional_pairings
                    .get(&data.topic)
                    .filter(|p| !p.deleted)
                    .map(|p| &p.pairing)
                    .or_else(|| inner.pairings.get(&data.topic))
                    .map(|p| TopicKind::Pairing {
                        sym_key: p.sym_key.clone(),
                        expiry: p.expiry,
                    })
            };
            (kind, inner.relay.clone())
        };

        let Some(kind) = kind else {
            return;
        };

        let sym_key = match &kind {
            TopicKind::Pairing { sym_key, .. } | TopicKind::Session { sym_key, .. } => sym_key,
        };

        let plain = match decrypt_envelope(sym_key, &data.message) {
            Ok(p) => p,
            Err(_) => {
                tracing::warn!(topic = %data.topic, "dropping tampered WalletConnect envelope");
                self.emit_event(WalletEvent::TamperedEnvelope { topic: data.topic });
                return;
            }
        };

        let msg = match JsonRpcMessage::parse(&plain) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!(error = %e, "ignoring malformed WalletConnect JSON-RPC");
                return;
            }
        };

        match (kind, msg) {
            (
                TopicKind::Pairing { sym_key, expiry },
                JsonRpcMessage::Request { id, method, params },
            ) => {
                if expiry <= now {
                    let mut inner = self.inner.lock().await;
                    inner.pairings.remove(&data.topic);
                    inner.seen_ids.remove(&data.topic);
                    return;
                }
                if !self.inner.lock().await.record_seen_id(&data.topic, id) {
                    tracing::debug!(topic = %data.topic, id, "dropping replayed pairing request");
                    return;
                }
                match method.as_str() {
                    "wc_sessionPropose" => {
                        let parsed: SessionProposeParams = match serde_json::from_value(params) {
                            Ok(p) => p,
                            Err(e) => {
                                if let Some(relay) = relay {
                                    self.spawn_publish_error(
                                        relay,
                                        data.topic,
                                        sym_key,
                                        id,
                                        WC_ERR_USER_REJECTED,
                                        format!("Invalid session proposal: {e}"),
                                        TAG_SESSION_PROPOSE_AUTO_REJECT,
                                        TTL_PROPOSE,
                                    );
                                }
                                return;
                            }
                        };
                        let proposal = SessionProposal {
                            handle: self.new_proposal_handle(),
                            id,
                            pairing_topic: data.topic.clone(),
                            required_namespaces: parsed.required_namespaces,
                            optional_namespaces: parsed.optional_namespaces,
                            relays: parsed.relays,
                            proposer: Proposer {
                                metadata: parsed.proposer.metadata.bounded(),
                                ..parsed.proposer
                            },
                            expiry_timestamp: parsed.expiry_timestamp.unwrap_or_else(|| {
                                now.saturating_add(DEFAULT_PROPOSAL_EXPIRY_SECS)
                            }),
                            verify_status: VerifyStatus::Unverified,
                        };
                        let network = self.inner.lock().await.network;
                        if let Err(err) = validate_proposal_for(&proposal, now, network) {
                            if let Some(relay) = relay {
                                self.spawn_publish_error(
                                    relay,
                                    data.topic,
                                    sym_key,
                                    id,
                                    err.wc_code(),
                                    err.to_string(),
                                    TAG_SESSION_PROPOSE_AUTO_REJECT,
                                    TTL_PROPOSE,
                                );
                            }
                            self.emit_event(WalletEvent::ProposalAutoRejected { id, reason: err });
                            return;
                        }
                        let offered = {
                            let mut inner = self.inner.lock().await;
                            let key = (data.topic.clone(), id);
                            let committed = inner.pairings.contains_key(&data.topic);
                            match inner.provisional_pairings.get_mut(&data.topic) {
                                Some(provisional) if !committed => {
                                    if !provisional.deleted {
                                        add_proposal(
                                            &mut provisional.staged,
                                            key,
                                            proposal.clone(),
                                        );
                                    }
                                    false
                                }
                                _ => add_proposal(&mut inner.proposals, key, proposal.clone()),
                            }
                        };
                        if offered {
                            self.emit_event(WalletEvent::ProposalReceived(proposal));
                        }
                    }
                    "wc_pairingPing" => {
                        if let Some(relay) = relay {
                            self.spawn_publish_true(
                                relay,
                                data.topic,
                                sym_key,
                                id,
                                TAG_PAIRING_PING_RESP,
                                TTL_PAIRING_PING,
                            );
                        }
                    }
                    "wc_pairingDelete" => {
                        let sub_id = {
                            let mut inner = self.inner.lock().await;
                            inner.pairings.remove(&data.topic);
                            if let Some(provisional) =
                                inner.provisional_pairings.get_mut(&data.topic)
                            {
                                provisional.deleted = true;
                                provisional.staged.clear();
                            }
                            inner.proposals.retain(|(t, _), _| *t != data.topic);
                            inner.seen_ids.remove(&data.topic);
                            inner.subscriptions.remove(&data.topic)
                        };
                        if let Some(relay) = relay {
                            let topic = data.topic.clone();
                            self.spawn_reply(async move {
                                let _ = Self::publish_true(
                                    &relay,
                                    &topic,
                                    &sym_key,
                                    id,
                                    TAG_PAIRING_DELETE_RESP,
                                    TTL_PAIRING_DELETE,
                                )
                                .await;
                                if let Some(sub_id) = sub_id {
                                    let _ = relay.unsubscribe(&topic, &sub_id).await;
                                }
                            });
                        }
                        self.emit_event(WalletEvent::StateChanged);
                    }
                    _ => {}
                }
            }
            (
                TopicKind::Session {
                    sym_key,
                    peer,
                    namespaces,
                    expiry,
                    ..
                },
                JsonRpcMessage::Request { id, method, params },
            ) => {
                if expiry <= now {
                    let sub_id = self.inner.lock().await.forget_session(&data.topic);
                    if let (Some(relay), Some(sub_id)) = (relay.clone(), sub_id) {
                        let topic = data.topic.clone();
                        self.spawn_reply(async move {
                            let _ = relay.unsubscribe(&topic, &sub_id).await;
                        });
                    }
                    if let Some(relay) = relay {
                        self.spawn_publish_error(
                            relay,
                            data.topic.clone(),
                            sym_key,
                            id,
                            WC_ERR_EXPIRED,
                            "Session expired".to_owned(),
                            TAG_SESSION_REQUEST_RESP,
                            TTL_REQUEST,
                        );
                    }
                    self.emit_event(WalletEvent::SessionDeleted { topic: data.topic });
                    return;
                }
                if !self.inner.lock().await.record_seen_id(&data.topic, id) {
                    tracing::debug!(topic = %data.topic, id, "dropping replayed session request");
                    return;
                }
                match method.as_str() {
                    "wc_sessionRequest" => {
                        let req_params: SessionRequestParams = match serde_json::from_value(params)
                        {
                            Ok(p) => p,
                            Err(e) => {
                                if let Some(relay) = relay {
                                    self.spawn_publish_error(
                                        relay,
                                        data.topic,
                                        sym_key,
                                        id,
                                        WC_ERR_USER_REJECTED,
                                        format!("Invalid session request: {e}"),
                                        TAG_SESSION_REQUEST_RESP,
                                        TTL_REQUEST,
                                    );
                                }
                                return;
                            }
                        };
                        let network = self.inner.lock().await.network;
                        if let Err(err) = validate_session_request_for(
                            &namespaces,
                            &req_params.chain_id,
                            &req_params.request.method,
                            network,
                        ) {
                            if let Some(relay) = relay {
                                self.spawn_publish_error(
                                    relay,
                                    data.topic,
                                    sym_key,
                                    id,
                                    err.wc_code(),
                                    err.to_string(),
                                    TAG_SESSION_REQUEST_RESP,
                                    TTL_REQUEST,
                                );
                            }
                            return;
                        }
                        let local_deadline = now.saturating_add(TTL_REQUEST);
                        let expires_at = match req_params.request.expiry_timestamp {
                            Some(deadline) if deadline <= now => {
                                if let Some(relay) = relay {
                                    self.spawn_publish_error(
                                        relay,
                                        data.topic,
                                        sym_key,
                                        id,
                                        WC_ERR_EXPIRED,
                                        "Request expired".to_owned(),
                                        TAG_SESSION_REQUEST_RESP,
                                        TTL_REQUEST,
                                    );
                                }
                                return;
                            }
                            Some(deadline) => deadline.min(local_deadline).min(expiry),
                            None => local_deadline.min(expiry),
                        };
                        let req = SessionRequest {
                            id,
                            topic: data.topic.clone(),
                            chain_id: req_params.chain_id,
                            method: req_params.request.method,
                            params: req_params.request.params,
                            peer,
                            expires_at,
                        };
                        let refusal = {
                            let mut inner = self.inner.lock().await;
                            if !inner.config.enabled {
                                Some((WC_ERR_USER_REJECTED, "User rejected"))
                            } else if inner.reply_slots_used() >= MAX_REQUESTS
                                || !inner.sessions.contains_key(&data.topic)
                            {
                                Some((-32000, "Too many pending requests"))
                            } else {
                                match self.events_tx.try_reserve() {
                                    Err(err) => {
                                        tracing::warn!(error = %err, "refusing a WalletConnect request the host cannot be told about");
                                        Some((-32000, "Too many pending requests"))
                                    }
                                    Ok(host) if inner.requests.admit(req.clone()) => {
                                        host.send(WalletEvent::SessionRequest(req));
                                        None
                                    }
                                    Ok(_) => return,
                                }
                            }
                        };
                        if let Some((code, message)) = refusal
                            && let Some(relay) = relay
                        {
                            self.spawn_publish_error(
                                relay,
                                data.topic,
                                sym_key,
                                id,
                                code,
                                message.to_owned(),
                                TAG_SESSION_REQUEST_RESP,
                                TTL_REQUEST,
                            );
                        }
                    }
                    "wc_sessionPing" => {
                        if let Some(relay) = relay {
                            self.spawn_publish_true(
                                relay,
                                data.topic,
                                sym_key,
                                id,
                                TAG_SESSION_PING_RESP,
                                TTL_SESSION_PING,
                            );
                        }
                    }
                    "wc_sessionDelete" => {
                        let sub_id = self.inner.lock().await.forget_session(&data.topic);
                        if let Some(relay) = relay {
                            let topic = data.topic.clone();
                            self.spawn_reply(async move {
                                let _ = Self::publish_true(
                                    &relay,
                                    &topic,
                                    &sym_key,
                                    id,
                                    TAG_SESSION_DELETE_RESP,
                                    TTL_SESSION_DELETE,
                                )
                                .await;
                                if let Some(sub_id) = sub_id {
                                    let _ = relay.unsubscribe(&topic, &sub_id).await;
                                }
                            });
                        }
                        self.emit_event(WalletEvent::SessionDeleted { topic: data.topic });
                        self.emit_event(WalletEvent::StateChanged);
                    }
                    _ => {}
                }
            }
            (TopicKind::Session { .. }, JsonRpcMessage::Result { id, result }) => {
                self.settle_answered(&data.topic, id, result == serde_json::Value::Bool(true))
                    .await;
            }
            (TopicKind::Session { .. }, JsonRpcMessage::Error { id, .. }) => {
                self.settle_answered(&data.topic, id, false).await;
            }
            (TopicKind::Pairing { .. }, _) => {}
        }
    }

    fn spawn_reply<F>(&self, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let Ok(permit) = Arc::clone(&self.reply_permits).try_acquire_owned() else {
            tracing::warn!("dropping WalletConnect outbound reply (reply task limit reached)");
            return;
        };
        tokio::spawn(async move {
            let _permit = permit;
            fut.await;
        });
    }

    fn spawn_publish_true(
        &self,
        relay: RelayClient,
        topic: String,
        sym_key: Zeroizing<[u8; 32]>,
        id: u64,
        tag: u32,
        ttl: u64,
    ) {
        self.spawn_reply(async move {
            let _ = Self::publish_true(&relay, &topic, &sym_key, id, tag, ttl).await;
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_publish_error(
        &self,
        relay: RelayClient,
        topic: String,
        sym_key: Zeroizing<[u8; 32]>,
        id: u64,
        code: i64,
        message: String,
        tag: u32,
        ttl: u64,
    ) {
        self.spawn_reply(async move {
            let _ =
                Self::publish_error(&relay, &topic, &sym_key, id, code, &message, tag, ttl).await;
        });
    }

    async fn publish_true(
        relay: &RelayClient,
        topic: &str,
        sym_key: &[u8; 32],
        id: u64,
        tag: u32,
        ttl: u64,
    ) -> Result<(), Error> {
        let resp = JsonRpcResult::new(id, true);
        let plain = serde_json::to_vec(&resp).map_err(|e| Error::Protocol(e.to_string()))?;
        let env = encrypt_type0(sym_key, &plain)?;
        relay.publish(topic, &env, ttl, tag, false).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn publish_error(
        relay: &RelayClient,
        topic: &str,
        sym_key: &[u8; 32],
        id: u64,
        code: i64,
        message: &str,
        tag: u32,
        ttl: u64,
    ) -> Result<(), Error> {
        let resp = JsonRpcFailure::new(id, code, message);
        let plain = serde_json::to_vec(&resp).map_err(|e| Error::Protocol(e.to_string()))?;
        let env = encrypt_type0(sym_key, &plain)?;
        relay.publish(topic, &env, ttl, tag, false).await
    }
}

/// Adds `proposal` under `key` unless one is there, evicting the one that
/// expires first past the cap; whether it was added.
fn add_proposal(
    proposals: &mut BTreeMap<(String, u64), SessionProposal>,
    key: (String, u64),
    proposal: SessionProposal,
) -> bool {
    if proposals.contains_key(&key) {
        return false;
    }
    if proposals.len() >= MAX_PROPOSALS
        && let Some(oldest) = (proposals.iter())
            .min_by_key(|(_, p)| p.expiry_timestamp)
            .map(|(k, _)| k.clone())
    {
        proposals.remove(&oldest);
    }
    proposals.insert(key, proposal);
    true
}

fn live_sessions(state: PersistedState, now: u64) -> BTreeMap<String, PersistedSession> {
    state
        .sessions
        .into_iter()
        .filter(|s| s.expiry > now)
        .map(|s| (s.topic.clone(), s))
        .collect()
}

pub fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ApprovedNamespace, TAG_SESSION_SETTLE_RESP};
    use crate::{DASHEVO_NAMESPACE, DASHEVO_TESTNET_CHAIN, METHOD_APP_CONNECT, wallet_metadata};
    use futures_util::{SinkExt, StreamExt};
    use serde::Serialize;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;

    fn test_client_config(relay_url: String) -> ClientConfig {
        ClientConfig {
            enabled: true,
            project_id: Some("test-project".into()),
            relay_url,
            metadata: wallet_metadata(),
        }
    }

    #[test]
    fn runtime_project_id_overrides_the_built_in_one() {
        assert_eq!(resolve_project_id(None, None), None);
        assert_eq!(resolve_project_id(Some("  "), Some("")), None);
        assert_eq!(
            resolve_project_id(None, Some(" built ")).as_deref(),
            Some("built")
        );
        assert_eq!(
            resolve_project_id(Some(""), Some("built")).as_deref(),
            Some("built")
        );
        assert_eq!(
            resolve_project_id(Some(" run "), Some("built")).as_deref(),
            Some("run")
        );
    }

    #[tokio::test]
    async fn reply_task_cap_drops_excess_spawns_and_recovers() {
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();

        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let started = Arc::new(AtomicUsize::new(0));

        // Exhaust all MAX_INFLIGHT_REPLY_TASKS permits.
        for _ in 0..MAX_INFLIGHT_REPLY_TASKS {
            let mut rx = release_rx.clone();
            let started = Arc::clone(&started);
            client.spawn_reply(async move {
                started.fetch_add(1, Ordering::SeqCst);
                let _ = rx.wait_for(|v| *v).await;
            });
        }
        assert_eq!(client.reply_permits.available_permits(), 0);

        // Excess spawns beyond the cap must be dropped immediately without running.
        let excess_ran = Arc::new(AtomicUsize::new(0));
        for _ in 0..16 {
            let excess_ran = Arc::clone(&excess_ran);
            client.spawn_reply(async move {
                excess_ran.fetch_add(1, Ordering::SeqCst);
            });
        }
        tokio::task::yield_now().await;
        assert_eq!(excess_ran.load(Ordering::SeqCst), 0);

        // Releasing held tasks restores permits for future replies.
        let _ = release_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), async {
            while client.reply_permits.available_permits() < MAX_INFLIGHT_REPLY_TASKS {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("permits were not released");
        assert_eq!(started.load(Ordering::SeqCst), MAX_INFLIGHT_REPLY_TASKS);

        let after_ran = Arc::new(AtomicUsize::new(0));
        let after_ran_task = Arc::clone(&after_ran);
        client.spawn_reply(async move {
            after_ran_task.fetch_add(1, Ordering::SeqCst);
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while after_ran.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("post-recovery reply did not run");
    }

    #[tokio::test]
    async fn session_deleted_is_never_dropped_when_events_queue_is_full() {
        let (client, mut events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();

        // Completely fill the regular event queue (256 slots) + overflow it.
        for i in 0..(WALLET_EVENT_QUEUE_CAP + 64) {
            client.emit_event(WalletEvent::TamperedEnvelope {
                topic: format!("flood-{i}"),
            });
        }

        // Emit SessionDeleted under full-queue backpressure.
        client.emit_event(WalletEvent::SessionDeleted {
            topic: "critical-session".into(),
        });

        // Priority receiver must deliver SessionDeleted FIRST ahead of flooded events.
        let first = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(first, WalletEvent::SessionDeleted { ref topic } if topic == "critical-session"),
            "expected SessionDeleted first, got {first:?}"
        );
    }

    #[tokio::test]
    async fn respond_request_ok_is_noop_after_prune_or_expiry_or_first_reply() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let published = Arc::new(Mutex::new(Vec::<(String, u64, bool)>::new()));
        let sym_key = Zeroizing::new([0x42u8; 32]);
        let sym_key_server = sym_key.clone();
        let published_server = Arc::clone(&published);

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = accept_async(stream).await.unwrap();
            let (mut sink, mut rx) = ws.split();
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let Ok(JsonRpcMessage::Request { id, method, params }) =
                    JsonRpcMessage::parse(text.as_bytes())
                else {
                    continue;
                };
                match method.as_str() {
                    "irn_subscribe" => {
                        let reply = JsonRpcResult::new(id, "sub-1");
                        let _ = sink
                            .send(Message::Text(serde_json::to_string(&reply).unwrap().into()))
                            .await;
                    }
                    "irn_publish" => {
                        let topic = params["topic"].as_str().unwrap_or_default().to_owned();
                        let msg = params["message"].as_str().unwrap_or_default();
                        if let Ok(plain) = decrypt_envelope(&sym_key_server, msg)
                            && let Ok(parsed) = JsonRpcMessage::parse(&plain)
                        {
                            match parsed {
                                JsonRpcMessage::Result { id: req_id, .. } => {
                                    published_server.lock().await.push((topic, req_id, true));
                                }
                                JsonRpcMessage::Error { id: req_id, .. } => {
                                    published_server.lock().await.push((topic, req_id, false));
                                }
                                _ => {}
                            }
                        }
                        let reply = JsonRpcResult::new(id, true);
                        let _ = sink
                            .send(Message::Text(serde_json::to_string(&reply).unwrap().into()))
                            .await;
                    }
                    _ => {}
                }
            }
        });

        let topic = "aa".repeat(32);
        let mut namespaces = BTreeMap::new();
        namespaces.insert(
            DASHEVO_NAMESPACE.into(),
            ApprovedNamespace {
                chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                accounts: vec![],
                methods: vec![METHOD_APP_CONNECT.into()],
                events: vec![],
            },
        );
        let persisted = PersistedState {
            version: 1,
            sessions: vec![PersistedSession {
                topic: topic.clone(),
                pairing_topic: "bb".repeat(32),
                sym_key: sym_key.clone(),
                peer_public_key: "cc".repeat(32),
                peer: Metadata {
                    name: "Dapp".into(),
                    description: String::new(),
                    url: "https://dapp.example".into(),
                    icons: vec![],
                },
                namespaces,
                expiry: unix_seconds() + 3600,
                wallet_id: None,
            }],
        };

        let (client, _events) = WalletConnectClient::new(
            test_client_config(format!("ws://127.0.0.1:{}", addr.port())),
            Some(persisted),
        )
        .unwrap();
        client.connect().await.unwrap();

        let now = unix_seconds();
        let make_req = |id: u64, expires_at: u64| SessionRequest {
            id,
            topic: topic.clone(),
            chain_id: DASHEVO_TESTNET_CHAIN.into(),
            method: METHOD_APP_CONNECT.into(),
            params: Value::Null,
            peer: Metadata {
                name: "Dapp".into(),
                description: String::new(),
                url: "https://dapp.example".into(),
                icons: vec![],
            },
            expires_at,
        };

        // 1. Expired request pruned -> prune sends error; late respond_request_ok is a no-op.
        {
            let mut inner = client.inner.lock().await;
            inner.requests.admit(make_req(101, now.saturating_sub(5)));
        }
        client.prune_expired().await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while published.lock().await.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("prune_expired did not publish rejection");
        client
            .respond_request_ok(&topic, 101, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();

        // 2. Request expired before prune ran -> respond_request_ok is a no-op.
        {
            let mut inner = client.inner.lock().await;
            inner.requests.admit(make_req(102, now.saturating_sub(1)));
        }
        client
            .respond_request_ok(&topic, 102, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();

        // 3. Unexpired request answered OK twice -> only one OK reply published.
        {
            let mut inner = client.inner.lock().await;
            inner.requests.admit(make_req(103, now + 300));
        }
        client
            .respond_request_ok(&topic, 103, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();
        client
            .respond_request_ok(&topic, 103, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;
        let log = published.lock().await.clone();
        assert_eq!(
            log,
            vec![
                (topic.clone(), 101, false), // single prune rejection, no late OK
                (topic.clone(), 103, true),  // single OK, no duplicate
            ]
        );

        client.disconnect_relay().await;
        server.abort();
    }

    fn one_session_state(
        topic: &str,
        sym_key: &Zeroizing<[u8; 32]>,
        expiry: u64,
    ) -> PersistedState {
        let mut namespaces = BTreeMap::new();
        namespaces.insert(
            DASHEVO_NAMESPACE.into(),
            ApprovedNamespace {
                chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                accounts: vec![],
                methods: vec![METHOD_APP_CONNECT.into()],
                events: vec![],
            },
        );
        PersistedState {
            version: 1,
            sessions: vec![PersistedSession {
                topic: topic.to_owned(),
                pairing_topic: "bb".repeat(32),
                sym_key: sym_key.clone(),
                peer_public_key: "cc".repeat(32),
                peer: test_peer(),
                namespaces,
                expiry,
                wallet_id: None,
            }],
        }
    }

    fn test_peer() -> Metadata {
        Metadata {
            name: "Dapp".into(),
            description: String::new(),
            url: "https://dapp.example".into(),
            icons: vec![],
        }
    }

    async fn spawn_relay(fail_subscribe: bool) -> (String, Arc<AtomicUsize>) {
        spawn_relay_refusing(move |_| fail_subscribe).await
    }

    async fn spawn_relay_refusing(
        refuse: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let refuse = Arc::new(refuse);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_server = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                accepted_server.fetch_add(1, Ordering::SeqCst);
                let refuse = Arc::clone(&refuse);
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut sink, mut rx) = ws.split();
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, params }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        let refused = refuse(params["topic"].as_str().unwrap_or_default());
                        let reply = if method == "irn_subscribe" && refused {
                            serde_json::json!({
                                "id": id,
                                "jsonrpc": "2.0",
                                "error": { "code": -32000, "message": "subscribe refused" }
                            })
                        } else if method == "irn_subscribe" {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                        } else {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                        };
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        (format!("ws://127.0.0.1:{}", addr.port()), accepted)
    }

    #[tokio::test]
    async fn connect_installs_no_relay_when_a_restored_subscription_fails() {
        let (url, _) = spawn_relay(true).await;
        let topic = "aa".repeat(32);
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        assert!(client.connect().await.is_err());
        let inner = client.inner.lock().await;
        assert!(inner.relay.is_none());
        assert!(inner.subscriptions.is_empty());
        assert!(inner.pump_abort.is_none());
    }

    fn owned_session_state(topic: &str, wallet: &str) -> PersistedState {
        let mut state = one_session_state(topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        state.sessions[0].wallet_id = Some(wallet.into());
        state
    }

    #[tokio::test]
    async fn one_wallets_sessions_are_restored_and_forgotten_on_the_live_relay() {
        let (url, _) = spawn_relay(false).await;
        let (a, b) = ("aa".repeat(32), "bb".repeat(32));
        let (client, _events) = WalletConnectClient::new(
            test_client_config(url),
            Some(owned_session_state(&a, "wallet-a")),
        )
        .unwrap();
        client.connect().await.unwrap();

        let mut expired = owned_session_state(&"cc".repeat(32), "wallet-b");
        expired.sessions[0].expiry = unix_seconds() - 1;
        let mut restored = owned_session_state(&b, "wallet-b");
        restored.sessions.extend(expired.sessions);
        restored
            .sessions
            .extend(owned_session_state(&a, "wallet-b").sessions);
        client.restore_sessions(restored).await.unwrap();
        {
            let inner = client.inner.lock().await;
            assert_eq!(inner.sessions.keys().collect::<Vec<_>>(), [&a, &b]);
            assert_eq!(inner.sessions[&a].wallet_id.as_deref(), Some("wallet-a"));
            assert!(inner.subscriptions.contains_key(&b));
        }

        let mut saved = None;
        assert_eq!(
            client
                .forget_wallet_sessions("wallet-b", |state| {
                    saved = Some(state.clone());
                    true
                })
                .await,
            Some(vec![b.clone()])
        );
        assert!(saved.unwrap().sessions.iter().any(|s| s.topic == b));
        let inner = client.inner.lock().await;
        assert_eq!(inner.sessions.keys().collect::<Vec<_>>(), [&a]);
        assert!(!inner.subscriptions.contains_key(&b));
        assert!(inner.subscriptions.contains_key(&a));
    }

    #[tokio::test]
    async fn a_wallets_sessions_are_kept_when_their_save_fails() {
        let a = "aa".repeat(32);
        let (client, _events) = WalletConnectClient::new(
            test_client_config("ws://127.0.0.1:1".into()),
            Some(owned_session_state(&a, "wallet-a")),
        )
        .unwrap();
        assert_eq!(
            client.forget_wallet_sessions("wallet-a", |_| false).await,
            None
        );
        assert_eq!(live_topic_keys(&client).await, std::slice::from_ref(&a));
        assert_eq!(
            client.forget_wallet_sessions("wallet-a", |_| true).await,
            Some(vec![a])
        );
        assert!(live_topic_keys(&client).await.is_empty());
    }

    async fn live_topic_keys(client: &WalletConnectClient) -> Vec<String> {
        client.inner.lock().await.sessions.keys().cloned().collect()
    }

    #[tokio::test]
    async fn a_failed_restored_subscription_drops_the_relay_for_a_full_resubscribe() {
        let b = "bb".repeat(32);
        let refused = b.clone();
        let (url, _) = spawn_relay_refusing(move |topic| topic == refused).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        client
            .restore_sessions(owned_session_state(&b, "w"))
            .await
            .unwrap();
        let inner = client.inner.lock().await;
        assert!(inner.relay.is_none());
        assert!(inner.sessions.contains_key(&b));
    }

    #[tokio::test]
    async fn a_disabled_client_restores_nothing() {
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();
        client.clear_memory().await;
        assert!(matches!(
            client
                .restore_sessions(owned_session_state(&"bb".repeat(32), "w"))
                .await,
            Err(Error::Disabled)
        ));
        assert!(client.inner.lock().await.sessions.is_empty());
    }

    #[tokio::test]
    async fn overlapping_connects_open_one_relay() {
        let (url, accepted) = spawn_relay(false).await;
        let topic = "aa".repeat(32);
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        let (a, b) = tokio::join!(client.connect(), client.connect());
        a.unwrap();
        b.unwrap();
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
        let generation = client.inner.lock().await.relay_generation;
        client.disconnect_relay().await;
        client.connect().await.unwrap();
        let inner = client.inner.lock().await;
        assert!(inner.relay.is_some());
        assert_ne!(inner.relay_generation, generation);
        assert_eq!(accepted.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_stale_proposal_handle_never_selects_a_later_proposal_with_the_same_key() {
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();
        let first = client.new_proposal_handle();
        let second = client.new_proposal_handle();
        assert_ne!(first, second);
        let key = ("dd".repeat(32), 9);
        let proposal = |handle| SessionProposal {
            handle,
            id: 9,
            pairing_topic: key.0.clone(),
            required_namespaces: BTreeMap::new(),
            optional_namespaces: BTreeMap::new(),
            relays: vec![],
            proposer: Proposer {
                public_key: "ee".repeat(32),
                metadata: test_peer(),
            },
            expiry_timestamp: unix_seconds() + 300,
            verify_status: VerifyStatus::Unverified,
        };
        let mut inner = client.inner.lock().await;
        let now = unix_seconds();
        inner.proposals.insert(key.clone(), proposal(first));
        assert_eq!(inner.take_proposal(first, now).unwrap().handle, first);
        inner.proposals.insert(key.clone(), proposal(second));
        assert!(inner.take_proposal(first, now).is_err());
        assert!(inner.proposals.contains_key(&key));
        assert_eq!(inner.take_proposal(second, now).unwrap().handle, second);
    }

    #[tokio::test]
    async fn approve_without_a_relay_keeps_the_proposal_and_adds_no_session() {
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();
        let pairing_topic = "dd".repeat(32);
        let proposal = SessionProposal {
            handle: 77,
            id: 9,
            pairing_topic: pairing_topic.clone(),
            required_namespaces: BTreeMap::new(),
            optional_namespaces: BTreeMap::new(),
            relays: vec![],
            proposer: Proposer {
                public_key: "ee".repeat(32),
                metadata: test_peer(),
            },
            expiry_timestamp: unix_seconds() + 300,
            verify_status: VerifyStatus::Unverified,
        };
        {
            let mut inner = client.inner.lock().await;
            inner.pairings.insert(
                pairing_topic.clone(),
                PersistedPairing {
                    topic: pairing_topic.clone(),
                    sym_key: Zeroizing::new([3u8; 32]),
                    expiry: unix_seconds() + 3600,
                    peer_metadata: None,
                },
            );
            inner.proposals.insert((pairing_topic.clone(), 9), proposal);
        }
        assert!(client.approve_proposal(77, None, &[], &[]).await.is_err());
        let inner = client.inner.lock().await;
        assert!(inner.proposals.contains_key(&(pairing_topic, 9)));
        assert!(inner.sessions.is_empty());
    }

    async fn spawn_settle_holding_relay(release: tokio::sync::watch::Receiver<bool>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let release = release.clone();
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut sink, mut rx) = ws.split();
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, params }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        if method == "irn_publish" && params["tag"] == TAG_SESSION_SETTLE {
                            let _ = release.clone().wait_for(|v| *v).await;
                        }
                        let reply = if method == "irn_subscribe" {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                        } else {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                        };
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        format!("ws://127.0.0.1:{}", addr.port())
    }

    async fn insert_approvable_proposal(client: &WalletConnectClient) {
        let pairing_topic = "dd".repeat(32);
        let (_, peer_pub) = generate_x25519_keypair().unwrap();
        let mut required = BTreeMap::new();
        required.insert(
            DASHEVO_TESTNET_CHAIN.to_owned(),
            crate::protocol::NamespaceProposal {
                chains: vec![],
                methods: vec![METHOD_APP_CONNECT.to_owned()],
                events: vec![],
            },
        );
        {
            let mut inner = client.inner.lock().await;
            inner.pairings.insert(
                pairing_topic.clone(),
                PersistedPairing {
                    topic: pairing_topic.clone(),
                    sym_key: Zeroizing::new([3u8; 32]),
                    expiry: unix_seconds() + 3600,
                    peer_metadata: None,
                },
            );
            inner.proposals.insert(
                (pairing_topic.clone(), 9),
                SessionProposal {
                    handle: 77,
                    id: 9,
                    pairing_topic: pairing_topic.clone(),
                    required_namespaces: required,
                    optional_namespaces: BTreeMap::new(),
                    relays: vec![],
                    proposer: Proposer {
                        public_key: hex::encode(peer_pub),
                        metadata: test_peer(),
                    },
                    expiry_timestamp: unix_seconds() + 300,
                    verify_status: VerifyStatus::Unverified,
                },
            );
        }
    }

    async fn start_approval(
        client: &WalletConnectClient,
    ) -> tokio::task::JoinHandle<Result<SessionSummary, Error>> {
        insert_approvable_proposal(client).await;
        let approving = client.clone();
        tokio::spawn(async move {
            approving
                .approve_proposal(77, Some("wallet-a".into()), &[], &[])
                .await
        })
    }

    async fn awaiting_settle_answer(client: &WalletConnectClient) -> (String, u64) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some((topic, (id, _))) =
                    client.inner.lock().await.settle_waiters.iter().next()
                {
                    break (topic.clone(), *id);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }

    async fn answer_settle(client: &WalletConnectClient, topic: &str, reply: &impl Serialize) {
        let sym_key = client.inner.lock().await.pending_sessions[topic]
            .sym_key
            .clone();
        let message = encrypt_type0(&sym_key, &serde_json::to_vec(reply).unwrap()).unwrap();
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.to_owned(),
                message,
                published_at: 0,
                tag: TAG_SESSION_SETTLE_RESP,
            })
            .await;
    }

    #[tokio::test]
    async fn an_unsettled_session_stays_out_of_listings_and_saved_state() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_settle_holding_relay(release_rx).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let approval = start_approval(&client).await;

        tokio::time::timeout(Duration::from_secs(10), async {
            while client.inner.lock().await.pending_sessions.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!approval.is_finished());
        assert!(client.sessions().await.unwrap().is_empty());
        assert!(client.snapshot_state().await.sessions.is_empty());

        release_tx.send(true).unwrap();
        let (topic, settle_id) = awaiting_settle_answer(&client).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!approval.is_finished());
        assert!(client.sessions().await.unwrap().is_empty());

        answer_settle(&client, &topic, &JsonRpcResult::new(settle_id, true)).await;
        let summary = approval.await.unwrap().unwrap();
        let listed = client.sessions().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].topic, summary.topic);
        let saved = client.snapshot_state().await;
        assert_eq!(saved.sessions.len(), 1);
        assert_eq!(saved.sessions[0].topic, summary.topic);
        let inner = client.inner.lock().await;
        assert!(inner.pending_sessions.is_empty());
        assert!(inner.settle_waiters.is_empty());
    }

    #[tokio::test]
    async fn a_refused_settle_never_activates_the_session() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(true);
        let url = spawn_settle_holding_relay(release_rx).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let approval = start_approval(&client).await;
        let (topic, settle_id) = awaiting_settle_answer(&client).await;

        answer_settle(&client, &topic, &JsonRpcResult::new(settle_id + 1, true)).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!approval.is_finished());

        let refusal = serde_json::json!({
            "id": settle_id,
            "jsonrpc": "2.0",
            "error": { "code": 5000, "message": "User rejected." }
        });
        answer_settle(&client, &topic, &refusal).await;
        assert!(approval.await.unwrap().is_err());
        assert!(client.sessions().await.unwrap().is_empty());
        let inner = client.inner.lock().await;
        assert!(inner.pending_sessions.is_empty());
        assert!(inner.settle_waiters.is_empty());
        assert!(!inner.subscriptions.contains_key(&topic));
        drop(release_tx);
    }

    #[tokio::test]
    async fn a_request_sent_right_after_the_settle_ack_is_admitted() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_settle_holding_relay(release_rx).await;
        let (client, mut events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let approval = start_approval(&client).await;
        let (topic, settle_id) = awaiting_settle_answer(&client).await;
        let sym_key = client.inner.lock().await.pending_sessions[&topic]
            .sym_key
            .clone();

        answer_settle(&client, &topic, &JsonRpcResult::new(settle_id, true)).await;
        let request = JsonRpcRequest::new(
            41,
            "wc_sessionRequest",
            SessionRequestParams {
                request: crate::protocol::SessionRequestPayload {
                    method: METHOD_APP_CONNECT.into(),
                    params: Value::Null,
                    expiry_timestamp: None,
                },
                chain_id: DASHEVO_TESTNET_CHAIN.into(),
            },
        );
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.clone(),
                message: encrypt_type0(&sym_key, &serde_json::to_vec(&request).unwrap()).unwrap(),
                published_at: 0,
                tag: 1108,
            })
            .await;
        assert!(!approval.is_finished());
        assert!(
            client
                .inner
                .lock()
                .await
                .requests
                .contains_key(&(topic.clone(), 41))
        );

        release_tx.send(true).unwrap();
        assert_eq!(approval.await.unwrap().unwrap().topic, topic);
        let (mut settled, mut requested) = (0, 0);
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(100), events.recv()).await
        {
            match event {
                WalletEvent::SessionSettled(s) if s.topic == topic => settled += 1,
                WalletEvent::SessionRequest(r) if r.id == 41 => requested += 1,
                _ => {}
            }
        }
        assert_eq!((settled, requested), (1, 1));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reservation_is_ordered_against_removal_of_its_request() {
        let topic = "aa".repeat(32);
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, unix_seconds() + 600));

        let removing = client.clone();
        let removal_topic = topic.clone();
        let reserved = client
            .reserve_live_request(&topic, 5, 60, || {
                assert!(removing.inner.try_lock().is_err());
                let removal = std::thread::spawn(move || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(removing.respond_request_err(&removal_topic, 5, 5000, "gone"))
                });
                std::thread::sleep(Duration::from_millis(50));
                assert!(!removal.is_finished());
                Some(removal)
            })
            .await
            .flatten()
            .expect("live request is reserved");
        let _ = reserved.join().unwrap();

        assert!(!client.request_is_live(&topic, 5, 60).await);
        assert!(
            client
                .reserve_live_request(&topic, 5, 60, || Some(()))
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_disconnect_saves_under_the_teardown_lock_before_forgetting_the_session() {
        let topic = "aa".repeat(32);
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();

        let refused = client
            .disconnect_session_saved(&topic, |_| Err("disk full".into()))
            .await;
        assert!(matches!(refused, Err(Error::Storage(_))));
        assert_eq!(client.snapshot_state().await.sessions.len(), 1);

        let mut written = None;
        client
            .disconnect_session_saved(&topic, |after| {
                assert!(client.inner.try_lock().is_err());
                written = Some(after.sessions.len());
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(written, Some(0));
        assert!(client.snapshot_state().await.sessions.is_empty());
    }

    #[tokio::test]
    async fn a_cancelled_connect_closes_its_relay_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (subscribing_tx, subscribing_rx) = tokio::sync::oneshot::channel::<()>();
        let (closed_tx, closed_rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = accept_async(stream).await.unwrap();
            let (_sink, mut rx) = ws.split();
            let mut subscribing = Some(subscribing_tx);
            while let Some(Ok(message)) = rx.next().await {
                if matches!(message, Message::Close(_)) {
                    break;
                }
                if let Some(tx) = subscribing.take() {
                    let _ = tx.send(());
                }
            }
            let _ = closed_tx.send(());
        });

        let topic = "aa".repeat(32);
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        let connecting = client.clone();
        let task = tokio::spawn(async move { connecting.connect().await });
        tokio::time::timeout(Duration::from_secs(5), subscribing_rx)
            .await
            .unwrap()
            .unwrap();
        task.abort();
        client.clear_memory().await;
        tokio::time::timeout(Duration::from_secs(5), closed_rx)
            .await
            .expect("the socket of the cancelled connect is closed")
            .unwrap();
        assert!(client.inner.lock().await.relay.is_none());
    }

    #[tokio::test]
    async fn clearing_during_a_connect_closes_its_relay_and_stops_subscribing() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let subscribes = Arc::new(AtomicUsize::new(0));
        let subscribes_server = Arc::clone(&subscribes);
        let (subscribing_tx, subscribing_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let (closed_tx, closed_rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (mut sink, mut rx) = accept_async(stream).await.unwrap().split();
            let mut subscribing = Some(subscribing_tx);
            let mut release = Some(release_rx);
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let Ok(JsonRpcMessage::Request { id, method, .. }) =
                    JsonRpcMessage::parse(text.as_bytes())
                else {
                    continue;
                };
                if method == "irn_subscribe" {
                    subscribes_server.fetch_add(1, Ordering::SeqCst);
                    if let Some(tx) = subscribing.take() {
                        let _ = tx.send(());
                    }
                    if let Some(release) = release.take() {
                        let _ = release.await;
                    }
                }
                let reply = serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" });
                if sink
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            let _ = closed_tx.send(());
        });

        let mut state = one_session_state(
            &"aa".repeat(32),
            &Zeroizing::new([1u8; 32]),
            unix_seconds() + 3600,
        );
        let mut second = state.sessions[0].clone();
        second.topic = "ab".repeat(32);
        state.sessions.push(second);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        let connecting = client.clone();
        let connect = tokio::spawn(async move { connecting.connect().await });
        tokio::time::timeout(Duration::from_secs(5), subscribing_rx)
            .await
            .unwrap()
            .unwrap();

        client.clear_memory().await;
        release_tx.send(()).unwrap();
        assert!(matches!(connect.await.unwrap(), Err(Error::Disabled)));
        tokio::time::timeout(Duration::from_secs(5), closed_rx)
            .await
            .expect("the socket of the cleared connect is closed")
            .unwrap();
        assert_eq!(subscribes.load(Ordering::SeqCst), 1);
        assert!(client.inner.lock().await.relay.is_none());
    }

    fn pending_request(topic: &str, id: u64, expires_at: u64) -> SessionRequest {
        SessionRequest {
            id,
            topic: topic.to_owned(),
            chain_id: DASHEVO_TESTNET_CHAIN.into(),
            method: METHOD_APP_CONNECT.into(),
            params: Value::Null,
            peer: test_peer(),
            expires_at,
        }
    }

    async fn spawn_recording_relay(
        close_after_handshake: bool,
    ) -> (String, Arc<AtomicUsize>, Arc<std::sync::Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let published = Arc::new(std::sync::Mutex::new(Vec::new()));
        let accepted_server = Arc::clone(&accepted);
        let published_server = Arc::clone(&published);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let n = accepted_server.fetch_add(1, Ordering::SeqCst);
                let published = Arc::clone(&published_server);
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    if close_after_handshake && n == 0 {
                        let _ = ws.close(None).await;
                        return;
                    }
                    let (mut sink, mut rx) = ws.split();
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, params }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        let reply = if method == "irn_subscribe" {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                        } else {
                            if method == "irn_publish" {
                                published.lock().unwrap().push(params);
                            }
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                        };
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        (
            format!("ws://127.0.0.1:{}", addr.port()),
            accepted,
            published,
        )
    }

    fn published_replies(
        published: &std::sync::Mutex<Vec<Value>>,
        sym_key: &[u8; 32],
        request_id: u64,
    ) -> Vec<JsonRpcMessage> {
        published
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p["tag"] == TAG_SESSION_REQUEST_RESP)
            .filter_map(|p| crate::crypto::decrypt_type0(sym_key, p["message"].as_str()?).ok())
            .filter_map(|plain| JsonRpcMessage::parse(&plain).ok())
            .filter(|m| match m {
                JsonRpcMessage::Result { id, .. } | JsonRpcMessage::Error { id, .. } => {
                    id == &request_id
                }
                JsonRpcMessage::Request { .. } => false,
            })
            .collect()
    }

    #[tokio::test]
    async fn an_unsent_reply_is_queued_and_never_turns_into_a_rejection() {
        let topic = "aa".repeat(32);
        let now = unix_seconds();
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, now + 300));

        assert!(
            client
                .respond_request_ok(&topic, 5, serde_json::json!({"status": "ok"}))
                .await
                .is_err()
        );
        client
            .respond_request_err(&topic, 5, WC_ERR_USER_REJECTED, "User rejected")
            .await
            .unwrap();
        {
            let inner = client.inner.lock().await;
            assert!(inner.requests.is_queued(&(topic.clone(), 5)));
            assert!(matches!(
                inner.requests.entry(&(topic.clone(), 5)).map(|e| &e.stage),
                Some(Stage::Answered {
                    reply: Reply::Ok(_),
                    ..
                })
            ));
        }

        client
            .inner
            .lock()
            .await
            .requests
            .set_expiry(&(topic.clone(), 5), now.saturating_sub(1));
        client.prune_expired().await;
        let inner = client.inner.lock().await;
        assert!(inner.requests.is_empty());
    }

    #[tokio::test]
    async fn an_expired_request_or_session_gets_no_success_and_no_rejection() {
        let topic = "aa".repeat(32);
        let now = unix_seconds();
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        {
            let mut inner = client.inner.lock().await;
            inner
                .requests
                .admit(pending_request(&topic, 5, now.saturating_sub(1)));
            inner.requests.admit(pending_request(&topic, 6, now + 300));
            inner.sessions.get_mut(&topic).unwrap().expiry = now + 3600;
        }
        assert!(!client.request_is_live(&topic, 5, 0).await);
        assert!(client.request_is_live(&topic, 6, 0).await);
        assert!(!client.request_is_live(&topic, 6, 300).await);
        client
            .respond_request_ok(&topic, 5, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();
        {
            let inner = client.inner.lock().await;
            assert!(!inner.requests.contains_key(&(topic.clone(), 5)));
            assert_eq!(inner.requests.queued_len(), 0);
        }

        client
            .inner
            .lock()
            .await
            .sessions
            .get_mut(&topic)
            .unwrap()
            .expiry = now.saturating_sub(1);
        assert!(!client.request_is_live(&topic, 6, 0).await);
        client
            .respond_request_ok(&topic, 6, serde_json::json!({"status": "ok"}))
            .await
            .unwrap();
        let inner = client.inner.lock().await;
        assert!(inner.requests.is_empty());
    }

    async fn spawn_first_reply_holding_relay(
        release: tokio::sync::watch::Receiver<bool>,
    ) -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let published = Arc::new(std::sync::Mutex::new(Vec::new()));
        let published_server = Arc::clone(&published);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let release = release.clone();
                let published = Arc::clone(&published_server);
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut sink, mut rx) = ws.split();
                    let mut held = false;
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, params }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        let reply = if method == "irn_subscribe" {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                        } else {
                            if method == "irn_publish" {
                                let is_reply = params["tag"] == TAG_SESSION_REQUEST_RESP;
                                published.lock().unwrap().push(params);
                                if is_reply && !held {
                                    held = true;
                                    let _ = release.clone().wait_for(|v| *v).await;
                                }
                            }
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                        };
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        (format!("ws://127.0.0.1:{}", addr.port()), published)
    }

    #[tokio::test]
    async fn a_queued_reply_whose_deadline_passes_behind_a_slow_send_is_not_sent() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        {
            let mut inner = client.inner.lock().await;
            inner.requests.queue(
                pending_request(&topic, 5, now + 300),
                Reply::Ok(serde_json::json!({"status": "ok"})),
            );
            inner.requests.queue(
                pending_request(&topic, 6, now + 2),
                Reply::Ok(serde_json::json!({"status": "ok"})),
            );
        }

        let connecting = client.clone();
        let connect = tokio::spawn(async move { connecting.connect().await });
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        while unix_seconds() <= now + 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        release_tx.send(true).unwrap();
        connect.await.unwrap().unwrap();

        assert_eq!(published_replies(&published, &sym_key, 5).len(), 1);
        assert!(published_replies(&published, &sym_key, 6).is_empty());
        assert!(client.inner.lock().await.requests.is_empty());
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn a_reply_cut_off_before_its_ack_is_resent_as_the_same_envelope() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let published = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let published_server = Arc::clone(&published);
        tokio::spawn(async move {
            let mut connection = 0;
            while let Ok((stream, _)) = listener.accept().await {
                connection += 1;
                let cut_off = connection == 1;
                let published = Arc::clone(&published_server);
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut sink, mut rx) = ws.split();
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, params }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        let is_reply =
                            method == "irn_publish" && params["tag"] == TAG_SESSION_REQUEST_RESP;
                        if is_reply {
                            published.lock().unwrap().push(params);
                            if cut_off {
                                return;
                            }
                        }
                        let result = if method == "irn_subscribe" {
                            serde_json::json!("sub-1")
                        } else {
                            serde_json::json!(true)
                        };
                        let reply =
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": result });
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });

        let topic = "aa".repeat(32);
        let now = unix_seconds();
        let state = one_session_state(&topic, &Zeroizing::new([1u8; 32]), now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, now + 300));

        assert!(
            client
                .respond_request_ok(&topic, 5, serde_json::json!({"status": "ok"}))
                .await
                .is_err()
        );
        assert!(
            client
                .inner
                .lock()
                .await
                .requests
                .is_queued(&(topic.clone(), 5))
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while client.inner.lock().await.relay.is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        client.connect().await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while published.lock().unwrap().len() < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the reply is sent again after reconnecting");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !client.inner.lock().await.requests.is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        let published = published.lock().unwrap().clone();
        assert_eq!(published.len(), 2);
        assert_eq!(published[0]["message"], published[1]["message"]);
        assert!(client.inner.lock().await.requests.is_empty());
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn a_reply_the_open_relay_dropped_twice_is_retried_until_it_lands() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let published = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let published_server = Arc::clone(&published);
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (mut sink, mut rx) = accept_async(stream).await.unwrap().split();
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let Ok(JsonRpcMessage::Request { id, method, params }) =
                    JsonRpcMessage::parse(text.as_bytes())
                else {
                    continue;
                };
                if method == "irn_publish" && params["tag"] == TAG_SESSION_REQUEST_RESP {
                    let mut published = published_server.lock().unwrap();
                    published.push(params);
                    if published.len() <= 2 {
                        continue;
                    }
                }
                let result = if method == "irn_subscribe" {
                    serde_json::json!("sub-1")
                } else {
                    serde_json::json!(true)
                };
                let reply = serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": result });
                if sink
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });

        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, now + 300));

        assert!(
            client
                .respond_request_ok(&topic, 5, serde_json::json!({"status": "ok"}))
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            while published.lock().unwrap().len() < 3 || {
                !client.inner.lock().await.requests.is_empty()
            } {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the reply is delivered once the relay recovers");

        let published = published.lock().unwrap().clone();
        assert_eq!(published.len(), 3);
        assert!(
            published
                .iter()
                .all(|p| p["message"] == published[0]["message"])
        );
        let inner = client.inner.lock().await;
        assert!(inner.relay.is_some());
        assert!(inner.requests.is_empty());
        drop(inner);
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn queued_replies_hold_request_slots_so_every_admitted_request_can_queue() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        let half = MAX_REQUESTS as u64 / 2;
        {
            let mut inner = client.inner.lock().await;
            for id in 1..=half {
                (inner.requests).queue(
                    pending_request(&topic, id, now + 300),
                    Reply::Ok(Value::Null),
                );
            }
        }
        let send = |id: u64| {
            let req = JsonRpcRequest::new(
                id,
                "wc_sessionRequest",
                SessionRequestParams {
                    request: crate::protocol::SessionRequestPayload {
                        method: METHOD_APP_CONNECT.into(),
                        params: Value::Null,
                        expiry_timestamp: None,
                    },
                    chain_id: DASHEVO_TESTNET_CHAIN.into(),
                },
            );
            let message = encrypt_type0(&sym_key, &serde_json::to_vec(&req).unwrap()).unwrap();
            RelaySubscriptionData {
                topic: topic.clone(),
                message,
                published_at: 0,
                tag: 1108,
            }
        };
        for id in (half + 1)..=(MAX_REQUESTS as u64 + 1) {
            client.handle_relay_data(send(id)).await;
        }
        {
            let inner = client.inner.lock().await;
            assert_eq!(inner.requests.len(), MAX_REQUESTS);
            assert_eq!(inner.requests.queued_len(), half as usize);
            assert!(
                !inner
                    .requests
                    .contains_key(&(topic.clone(), MAX_REQUESTS as u64 + 1))
            );
        }

        let admitted: Vec<u64> = client
            .inner
            .lock()
            .await
            .requests
            .keys()
            .map(|(_, id)| *id)
            .filter(|id| *id > half)
            .collect();
        for id in admitted {
            assert!(
                client
                    .respond_request_ok(&topic, id, serde_json::json!({"status": "ok"}))
                    .await
                    .is_err()
            );
        }
        let inner = client.inner.lock().await;
        assert_eq!(inner.requests.len(), MAX_REQUESTS);
        assert_eq!(inner.requests.queued_len(), MAX_REQUESTS);
    }

    #[tokio::test]
    async fn an_ok_sent_while_disconnected_reaches_the_dapp_once_after_reconnect() {
        let (url, _accepted, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, now + 300));
        client.disconnect_relay().await;

        let ok = serde_json::json!({"status": "ok", "identity": "id-1"});
        assert!(
            client
                .respond_request_ok(&topic, 5, ok.clone())
                .await
                .is_err()
        );
        client.prune_expired().await;
        client.connect().await.unwrap();
        client.connect().await.unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while published_replies(&published, &sym_key, 5).is_empty()
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let replies = published_replies(&published, &sym_key, 5);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
        assert!(client.inner.lock().await.requests.is_empty());
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn a_relay_that_drops_right_after_connect_is_not_left_installed() {
        let (url, accepted, _published) = spawn_recording_relay(true).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let _ = client.connect().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while client.inner.lock().await.relay.is_some() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(client.inner.lock().await.relay.is_none());
        client.connect().await.unwrap();
        assert!(client.inner.lock().await.relay.is_some());
        assert_eq!(accepted.load(Ordering::SeqCst), 2);
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn session_request_keeps_the_dapp_deadline_and_drops_a_past_one() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        let send = |id: u64, deadline: Option<u64>| {
            let req = JsonRpcRequest::new(
                id,
                "wc_sessionRequest",
                SessionRequestParams {
                    request: crate::protocol::SessionRequestPayload {
                        method: METHOD_APP_CONNECT.into(),
                        params: Value::Null,
                        expiry_timestamp: deadline,
                    },
                    chain_id: DASHEVO_TESTNET_CHAIN.into(),
                },
            );
            let message = encrypt_type0(&sym_key, &serde_json::to_vec(&req).unwrap()).unwrap();
            RelaySubscriptionData {
                topic: topic.clone(),
                message,
                published_at: 0,
                tag: 1108,
            }
        };
        client.handle_relay_data(send(1, Some(now + 60))).await;
        client
            .handle_relay_data(send(2, Some(now.saturating_sub(1))))
            .await;
        client.handle_relay_data(send(3, None)).await;
        let inner = client.inner.lock().await;
        let first = inner.requests.get(&(topic.clone(), 1)).unwrap();
        assert!(first.expires_at <= now + 60 && first.expires_at >= now + 59);
        assert!(!inner.requests.contains_key(&(topic.clone(), 2)));
        let third = inner.requests.get(&(topic.clone(), 3)).unwrap();
        assert!(third.expires_at >= now + TTL_REQUEST - 1);
    }

    #[tokio::test]
    async fn clear_memory_drops_the_relay_auth_key_and_all_topics() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let state = one_session_state(&topic, &sym_key, unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        let seed = *client.inner.lock().await.auth_key.seed();
        assert!(client.has_topics().await);
        client.clear_memory().await;
        assert!(!client.has_topics().await);
        assert_ne!(*client.inner.lock().await.auth_key.seed(), seed);
        assert!(matches!(client.connect().await, Err(Error::Disabled)));
    }

    #[tokio::test]
    async fn a_full_request_queue_refuses_new_requests_and_keeps_admitted_ones() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        let send = |id: u64| {
            let req = JsonRpcRequest::new(
                id,
                "wc_sessionRequest",
                SessionRequestParams {
                    request: crate::protocol::SessionRequestPayload {
                        method: METHOD_APP_CONNECT.into(),
                        params: Value::Null,
                        expiry_timestamp: None,
                    },
                    chain_id: DASHEVO_TESTNET_CHAIN.into(),
                },
            );
            let message = encrypt_type0(&sym_key, &serde_json::to_vec(&req).unwrap()).unwrap();
            RelaySubscriptionData {
                topic: topic.clone(),
                message,
                published_at: 0,
                tag: 1108,
            }
        };
        for id in 1..=(MAX_REQUESTS as u64 + 1) {
            client.handle_relay_data(send(id)).await;
        }
        let inner = client.inner.lock().await;
        assert_eq!(inner.requests.len(), MAX_REQUESTS);
        assert!(inner.requests.contains_key(&(topic.clone(), 1)));
        assert!(
            !inner
                .requests
                .contains_key(&(topic.clone(), MAX_REQUESTS as u64 + 1))
        );
    }

    fn pairing_uri(topic: &str) -> String {
        let sym = "cd".repeat(32);
        format!(
            "wc:{topic}@2?relay-protocol=irn&symKey={sym}&expiryTimestamp={}",
            unix_seconds() + 3600
        )
    }

    #[tokio::test]
    async fn a_refused_pairing_subscription_keeps_the_existing_pairings() {
        let refused_topic = "ef".repeat(32);
        let refused = refused_topic.clone();
        let (url, _) = spawn_relay_refusing(move |topic| topic == refused).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let now = unix_seconds();
        let existing: Vec<String> = (0..MAX_PAIRINGS).map(|i| format!("{i:064x}")).collect();
        {
            let mut inner = client.inner.lock().await;
            for (i, topic) in existing.iter().enumerate() {
                inner.pairings.insert(
                    topic.clone(),
                    PersistedPairing {
                        topic: topic.clone(),
                        sym_key: Zeroizing::new([3u8; 32]),
                        expiry: now + 600 + i as u64,
                        peer_metadata: None,
                    },
                );
            }
        }

        assert!(client.pair(&pairing_uri(&refused_topic)).await.is_err());
        {
            let inner = client.inner.lock().await;
            assert!(!inner.pairings.contains_key(&refused_topic));
            assert_eq!(inner.pairings.keys().cloned().collect::<Vec<_>>(), existing);
        }

        let accepted = "ab".repeat(32);
        client.pair(&pairing_uri(&accepted)).await.unwrap();
        let inner = client.inner.lock().await;
        assert!(inner.pairings.contains_key(&accepted));
        assert!(inner.subscriptions.contains_key(&accepted));
        assert!(!inner.pairings.contains_key(&existing[0]));
        assert_eq!(inner.pairings.len(), MAX_PAIRINGS);
    }

    async fn spawn_first_subscribe_holding_relay(
        release: tokio::sync::watch::Receiver<bool>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = accept_async(stream).await.unwrap();
            let (sink, mut rx) = ws.split();
            let sink = Arc::new(tokio::sync::Mutex::new(sink));
            let mut held = false;
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let Ok(JsonRpcMessage::Request { id, method, .. }) =
                    JsonRpcMessage::parse(text.as_bytes())
                else {
                    continue;
                };
                let hold = method == "irn_subscribe" && !held;
                held |= hold;
                let sink = Arc::clone(&sink);
                let mut release = release.clone();
                tokio::spawn(async move {
                    let reply = if hold {
                        let _ = release.wait_for(|v| *v).await;
                        serde_json::json!({
                            "id": id,
                            "jsonrpc": "2.0",
                            "error": { "code": -32000, "message": "subscribe refused" }
                        })
                    } else if method == "irn_subscribe" {
                        serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                    } else {
                        serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                    };
                    let _ = sink
                        .lock()
                        .await
                        .send(Message::Text(reply.to_string().into()))
                        .await;
                });
            }
        });
        format!("ws://127.0.0.1:{}", addr.port())
    }

    async fn wait_for_pairing_key(client: &WalletConnectClient, topic: &str, key: [u8; 32]) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while client
                .inner
                .lock()
                .await
                .provisional_pairings
                .get(topic)
                .is_none_or(|p| *p.pairing.sym_key != key)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the pairing is recorded");
    }

    #[tokio::test]
    async fn a_failed_pairing_never_restores_keys_into_a_cleared_client() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_first_subscribe_holding_relay(release_rx).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        let topic = "ef".repeat(32);
        client.inner.lock().await.pairings.insert(
            topic.clone(),
            PersistedPairing {
                topic: topic.clone(),
                sym_key: Zeroizing::new([3u8; 32]),
                expiry: unix_seconds() + 600,
                peer_metadata: None,
            },
        );
        let pairing = tokio::spawn({
            let client = client.clone();
            let uri = pairing_uri(&topic);
            async move { client.pair(&uri).await }
        });
        wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
        {
            let mut inner = client.inner.lock().await;
            inner.config.enabled = false;
            inner.pairings.clear();
        }
        release_tx.send(true).unwrap();

        assert!(pairing.await.unwrap().is_err());
        assert!(client.inner.lock().await.pairings.is_empty());
    }

    #[tokio::test]
    async fn a_failed_pairing_keeps_a_later_pairing_of_the_same_topic() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_first_subscribe_holding_relay(release_rx).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        let topic = "ef".repeat(32);
        let first = tokio::spawn({
            let client = client.clone();
            let uri = pairing_uri(&topic);
            async move { client.pair(&uri).await }
        });
        wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
        client.pair(&pairing_uri(&topic)).await.unwrap();
        release_tx.send(true).unwrap();

        assert!(first.await.unwrap().is_err());
        let inner = client.inner.lock().await;
        assert!(inner.pairings.contains_key(&topic));
        assert!(inner.subscriptions.contains_key(&topic));
    }

    fn rejectable_proposal(client_inner: &mut Inner, pairing_topic: &str) {
        client_inner.pairings.insert(
            pairing_topic.to_owned(),
            PersistedPairing {
                topic: pairing_topic.to_owned(),
                sym_key: Zeroizing::new([3u8; 32]),
                expiry: unix_seconds() + 3600,
                peer_metadata: None,
            },
        );
        client_inner.proposals.insert(
            (pairing_topic.to_owned(), 9),
            SessionProposal {
                handle: 77,
                id: 9,
                pairing_topic: pairing_topic.to_owned(),
                required_namespaces: BTreeMap::new(),
                optional_namespaces: BTreeMap::new(),
                relays: vec![],
                proposer: Proposer {
                    public_key: "ee".repeat(32),
                    metadata: test_peer(),
                },
                expiry_timestamp: unix_seconds() + 300,
                verify_status: VerifyStatus::Unverified,
            },
        );
    }

    async fn spawn_publish_dropping_relay() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut sink, mut rx) = ws.split();
                    while let Some(Ok(Message::Text(text))) = rx.next().await {
                        let Ok(JsonRpcMessage::Request { id, method, .. }) =
                            JsonRpcMessage::parse(text.as_bytes())
                        else {
                            continue;
                        };
                        if method == "irn_publish" {
                            return;
                        }
                        let reply =
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" });
                        if sink
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        format!("ws://127.0.0.1:{}", addr.port())
    }

    #[tokio::test]
    async fn a_rejection_that_cannot_reach_the_relay_keeps_the_proposal() {
        let pairing_topic = "dd".repeat(32);
        let url = spawn_publish_dropping_relay().await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        rejectable_proposal(&mut *client.inner.lock().await, &pairing_topic);
        client.connect().await.unwrap();
        let relay = {
            let mut inner = client.inner.lock().await;
            inner.pump_abort.take().unwrap().abort();
            inner.relay.clone().unwrap()
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while !relay
                .publish("probe", "probe", 1, 1, false)
                .await
                .is_err_and(|e| crate::relay::is_unsent(&e))
            {}
        })
        .await
        .expect("the relay connection drops");

        let err = client.reject_proposal(77).await.unwrap_err();
        assert!(crate::relay::is_unsent(&err));
        assert!(
            client
                .inner
                .lock()
                .await
                .proposals
                .contains_key(&(pairing_topic.clone(), 9))
        );

        let (url, _, published) = spawn_recording_relay(false).await;
        {
            let mut inner = client.inner.lock().await;
            inner.config.relay_url = url;
            inner.relay = None;
        }
        client.reject_proposal(77).await.unwrap();
        assert!(client.inner.lock().await.proposals.is_empty());
        let sent = published.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["tag"], TAG_SESSION_PROPOSE_REJECT);
        assert_eq!(sent[0]["topic"], pairing_topic);
    }

    #[tokio::test]
    async fn an_acknowledgement_after_disabling_never_activates_the_session() {
        let (_release_tx, release_rx) = tokio::sync::watch::channel(true);
        let url = spawn_settle_holding_relay(release_rx).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        let approval = start_approval(&client).await;
        let (topic, settle_id) = awaiting_settle_answer(&client).await;
        let sym_key = client.inner.lock().await.pending_sessions[&topic]
            .sym_key
            .clone();

        client.set_enabled(false).await;
        client.set_enabled(true).await;
        let ack = serde_json::to_vec(&JsonRpcResult::new(settle_id, true)).unwrap();
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.clone(),
                message: encrypt_type0(&sym_key, &ack).unwrap(),
                published_at: 0,
                tag: TAG_SESSION_SETTLE_RESP,
            })
            .await;

        assert!(approval.await.unwrap().is_err());
        let inner = client.inner.lock().await;
        assert!(inner.sessions.is_empty());
        assert!(inner.pending_sessions.is_empty());
        assert!(inner.settle_waiters.is_empty());
    }

    #[tokio::test]
    async fn pending_requests_are_declined_before_teardown() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (url, _, published) = spawn_recording_relay(false).await;
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        {
            let mut inner = client.inner.lock().await;
            inner.requests.admit(pending_request(&topic, 5, now + 300));
            inner.requests.admit(pending_request(&topic, 6, now + 300));
        }
        assert!(
            client
                .reserve_live_request(&topic, 6, 0, || Some(()))
                .await
                .is_some_and(|r| r.is_some())
        );

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        assert!(
            client
                .inner
                .lock()
                .await
                .requests
                .contains_key(&(topic.clone(), 6))
        );
        client.clear_memory().await;
        client
            .respond_request_err(&topic, 5, WC_ERR_USER_REJECTED, "User rejected")
            .await
            .unwrap();

        let replies = published_replies(&published, &sym_key, 5);
        assert_eq!(replies.len(), 1);
        assert!(matches!(
            &replies[0],
            JsonRpcMessage::Error { error, .. } if error.code == WC_ERR_USER_REJECTED
        ));
        assert!(published_replies(&published, &sym_key, 6).is_empty());
    }

    #[tokio::test]
    async fn a_spared_request_is_answered_once_after_teardown() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (url, accepted, published) = spawn_recording_relay(false).await;
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 6, now + 300));
        assert!(
            client
                .reserve_live_request(&topic, 6, 0, || Some(()))
                .await
                .is_some_and(|r| r.is_some())
        );

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;
        let ok = serde_json::json!({"status": "ok"});
        client
            .respond_request_ok(&topic, 6, ok.clone())
            .await
            .unwrap();
        client
            .respond_request_err(&topic, 6, WC_ERR_USER_REJECTED, "User rejected")
            .await
            .unwrap();

        let replies = published_replies(&published, &sym_key, 6);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
        assert_eq!(accepted.load(Ordering::SeqCst), 2);
        let inner = client.inner.lock().await;
        assert!(inner.requests.is_empty());
        assert!(inner.relay.is_none());
    }

    #[tokio::test]
    async fn a_queued_reply_is_retried_after_the_first_reconnect_fails() {
        let (url, accepted, published) = spawn_recording_relay(true).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(&topic, 5, now + 300));

        let ok = serde_json::json!({"status": "ok"});
        assert!(
            client
                .respond_request_ok(&topic, 5, ok.clone())
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(20), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the queued reply is sent once the relay accepts a connection");
        assert!(accepted.load(Ordering::SeqCst) >= 2);
        let replies = published_replies(&published, &sym_key, 5);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
        client.disconnect_relay().await;
    }

    async fn spawn_subscribe_holding_relay(
        release: tokio::sync::watch::Receiver<bool>,
        refuse: bool,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (sink, mut rx) = accept_async(stream).await.unwrap().split();
            let sink = Arc::new(tokio::sync::Mutex::new(sink));
            while let Some(Ok(Message::Text(text))) = rx.next().await {
                let Ok(JsonRpcMessage::Request { id, method, .. }) =
                    JsonRpcMessage::parse(text.as_bytes())
                else {
                    continue;
                };
                let sink = Arc::clone(&sink);
                let mut release = release.clone();
                tokio::spawn(async move {
                    let reply = if method != "irn_subscribe" {
                        serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": true })
                    } else {
                        let _ = release.wait_for(|v| *v).await;
                        if refuse {
                            serde_json::json!({
                                "id": id,
                                "jsonrpc": "2.0",
                                "error": { "code": -32000, "message": "subscribe refused" }
                            })
                        } else {
                            serde_json::json!({ "id": id, "jsonrpc": "2.0", "result": "sub-1" })
                        }
                    };
                    let _ = sink
                        .lock()
                        .await
                        .send(Message::Text(reply.to_string().into()))
                        .await;
                });
            }
        });
        format!("ws://127.0.0.1:{}", addr.port())
    }

    #[tokio::test]
    async fn a_pairing_whose_relay_dropped_during_its_subscribe_is_not_committed() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_subscribe_holding_relay(release_rx, false).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        let topic = "ef".repeat(32);
        let pairing = tokio::spawn({
            let client = client.clone();
            let uri = pairing_uri(&topic);
            async move { client.pair(&uri).await }
        });
        wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
        {
            let mut inner = client.inner.lock().await;
            inner.pump_abort.take().unwrap().abort();
            inner.relay = None;
            inner.subscriptions.clear();
        }
        release_tx.send(true).unwrap();

        assert!(pairing.await.unwrap().is_err());
        let inner = client.inner.lock().await;
        assert!(inner.pairings.is_empty());
        assert!(inner.provisional_pairings.is_empty());
    }

    #[tokio::test]
    async fn two_overlapping_failed_pairings_leave_no_pairing_behind() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_subscribe_holding_relay(release_rx, true).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        let topic = "ef".repeat(32);
        let pair = || {
            let client = client.clone();
            let uri = pairing_uri(&topic);
            tokio::spawn(async move { client.pair(&uri).await })
        };
        let first = pair();
        wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
        let second = pair();
        tokio::time::timeout(Duration::from_secs(10), async {
            while (client.inner.lock().await.provisional_pairings.get(&topic))
                .is_none_or(|p| p.attempts < 2)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        release_tx.send(true).unwrap();

        assert!(first.await.unwrap().is_err());
        assert!(second.await.unwrap().is_err());
        let inner = client.inner.lock().await;
        assert!(inner.pairings.is_empty());
        assert!(inner.provisional_pairings.is_empty());
    }

    #[tokio::test]
    async fn a_proposal_that_expires_while_connecting_is_not_approved() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        insert_approvable_proposal(&client).await;
        let expiry = {
            let mut inner = client.inner.lock().await;
            (inner.requests).queue(
                pending_request(&topic, 5, now + 300),
                Reply::Ok(Value::Null),
            );
            let expiry = unix_seconds() + 1;
            for proposal in inner.proposals.values_mut() {
                proposal.expiry_timestamp = expiry;
            }
            expiry
        };
        let approval = {
            let approving = client.clone();
            tokio::spawn(async move {
                approving
                    .approve_proposal(77, Some("wallet-a".into()), &[], &[])
                    .await
            })
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        while unix_seconds() <= expiry {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        release_tx.send(true).unwrap();

        let err = approval.await.unwrap().unwrap_err();
        assert!(err.to_string().contains("unknown proposal"), "{err}");
        assert!(
            !published
                .lock()
                .unwrap()
                .iter()
                .any(|p| p["tag"] == TAG_SESSION_PROPOSE_RESP)
        );
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn disconnecting_without_a_relay_connects_to_tell_the_dapp() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let state = one_session_state(&topic, &sym_key, unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();

        client.disconnect_session(&topic).await.unwrap();
        let deletes: Vec<Value> = published
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p["tag"] == TAG_SESSION_DELETE && p["topic"] == topic.as_str())
            .cloned()
            .collect();
        assert_eq!(deletes.len(), 1);
        assert!(client.sessions().await.unwrap().is_empty());
        client.disconnect_relay().await;
    }

    #[tokio::test]
    async fn a_request_admitted_while_the_client_is_disabled_is_refused() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let state = one_session_state(&topic, &sym_key, unix_seconds() + 3600);
        let (url, _, published) = spawn_recording_relay(false).await;
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        let request = JsonRpcRequest::new(
            41,
            "wc_sessionRequest",
            SessionRequestParams {
                request: crate::protocol::SessionRequestPayload {
                    method: METHOD_APP_CONNECT.into(),
                    params: Value::Null,
                    expiry_timestamp: None,
                },
                chain_id: DASHEVO_TESTNET_CHAIN.into(),
            },
        );
        let data = RelaySubscriptionData {
            topic: topic.clone(),
            message: encrypt_type0(&sym_key, &serde_json::to_vec(&request).unwrap()).unwrap(),
            published_at: 0,
            tag: 1108,
        };

        let holding = client.inner.lock().await;
        let receiving = tokio::spawn({
            let client = client.clone();
            async move { client.handle_relay_data(data).await }
        });
        tokio::task::yield_now().await;
        let declining = tokio::spawn({
            let client = client.clone();
            async move {
                client
                    .decline_pending_requests(
                        WC_ERR_USER_REJECTED,
                        "User rejected",
                        Duration::from_secs(5),
                    )
                    .await
            }
        });
        tokio::task::yield_now().await;
        drop(holding);
        receiving.await.unwrap();
        declining.await.unwrap();

        assert!(client.inner.lock().await.requests.is_empty());
        tokio::time::timeout(Duration::from_secs(5), async {
            while published_replies(&published, &sym_key, 41).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the request is refused");
        assert!(matches!(
            &published_replies(&published, &sym_key, 41)[0],
            JsonRpcMessage::Error { error, .. } if error.code == WC_ERR_USER_REJECTED
        ));
    }

    async fn reserved_after_teardown(client: &WalletConnectClient, topic: &str, id: u64) {
        let now = unix_seconds();
        client
            .inner
            .lock()
            .await
            .requests
            .admit(pending_request(topic, id, now + 300));
        assert!(
            client
                .reserve_live_request(topic, id, 0, || Some(()))
                .await
                .is_some_and(|r| r.is_some())
        );
        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;
    }

    async fn wait_until_delivered(
        client: &WalletConnectClient,
        published: &std::sync::Mutex<Vec<Value>>,
        sym_key: &[u8; 32],
        id: u64,
    ) -> Vec<JsonRpcMessage> {
        tokio::time::timeout(Duration::from_secs(20), async {
            while published_replies(published, sym_key, id).is_empty()
                || !client.inner.lock().await.requests.is_empty()
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the reply is delivered");
        published_replies(published, sym_key, id)
    }

    #[tokio::test]
    async fn a_detached_reservation_never_answered_goes_with_its_key_at_its_deadline() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 7, now + 2));
        assert!(
            client
                .reserve_live_request(&topic, 7, 0, || Some(()))
                .await
                .is_some_and(|r| r.is_some())
        );
        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(1),
            )
            .await;
        client.clear_memory().await;
        assert!(
            (client
                .inner
                .lock()
                .await
                .requests
                .entry(&(topic.clone(), 7)))
            .is_some_and(|e| e.detached.is_some())
        );
        tokio::time::timeout(Duration::from_secs(10), async {
            while !client.inner.lock().await.requests.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the detached request is dropped at its deadline");
        assert!(unix_seconds() >= now + 2);
    }

    #[tokio::test]
    async fn a_request_detached_later_with_an_earlier_deadline_goes_at_its_own() {
        let topic = "aa".repeat(32);
        let now = unix_seconds();
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();
        let detach = |inner: &mut Inner, id: u64, expires_at: u64| {
            assert!(
                inner
                    .requests
                    .admit(pending_request(&topic, id, expires_at))
            );
            assert!(inner.requests.reserve(&(topic.clone(), id), 0));
            inner.requests.detach(
                &Reply::Err {
                    code: WC_ERR_USER_REJECTED,
                    message: "User rejected".into(),
                },
                |_| Some(Zeroizing::new([1u8; 32])),
            );
        };
        {
            let mut inner = client.inner.lock().await;
            detach(&mut inner, 1, now + 300);
            client.schedule_detached_expiry(&mut inner);
        }
        tokio::task::yield_now().await;
        {
            let mut inner = client.inner.lock().await;
            detach(&mut inner, 2, now + 2);
            client.schedule_detached_expiry(&mut inner);
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            while client.inner.lock().await.requests.len() > 1 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the earlier deadline is kept");
        assert!(
            client
                .inner
                .lock()
                .await
                .requests
                .entry(&(topic.clone(), 1))
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_detached_reply_is_retried_until_the_relay_takes_it() {
        let (url, accepted, published) = spawn_recording_relay(true).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let state = one_session_state(&topic, &sym_key, unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        reserved_after_teardown(&client, &topic, 6).await;

        let ok = serde_json::json!({"status": "ok"});
        assert!(
            client
                .respond_request_ok(&topic, 6, ok.clone())
                .await
                .is_err()
        );
        let replies = wait_until_delivered(&client, &published, &sym_key, 6).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
        assert!(accepted.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn a_reply_queued_before_teardown_is_still_delivered_after_it() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        let ok = serde_json::json!({"status": "ok"});
        client
            .inner
            .lock()
            .await
            .requests
            .queue(pending_request(&topic, 5, now + 300), Reply::Ok(ok.clone()));

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
    }

    #[tokio::test]
    async fn a_reply_cut_off_by_teardown_is_resent_as_the_same_envelope() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 5, now + 300));
        let answering = tokio::spawn({
            let client = client.clone();
            let topic = topic.clone();
            async move {
                client
                    .respond_request_ok(&topic, 5, serde_json::json!({"status": "ok"}))
                    .await
            }
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;
        assert!(answering.await.unwrap().is_err());
        release_tx.send(true).unwrap();
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert_eq!(replies.len(), 2, "{replies:?}");
        let sent: Vec<Value> = (published.lock().unwrap().iter())
            .filter(|p| p["tag"] == TAG_SESSION_REQUEST_RESP)
            .map(|p| p["message"].clone())
            .collect();
        assert_eq!(sent[0], sent[1]);
    }

    #[tokio::test]
    async fn a_request_detached_during_its_approval_is_not_reopened_and_its_refusal_is_delivered() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 5, now + 300));
        assert_eq!(
            client.reserve_live_request(&topic, 5, 0, || Some(())).await,
            Some(Some(()))
        );
        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;

        let mut reopened = false;
        assert!(!client.release_request(&topic, 5, || reopened = true).await);
        assert!(!reopened);
        assert!(published_replies(&published, &sym_key, 5).is_empty());

        client
            .respond_request_err(&topic, 5, WC_ERR_USER_REJECTED, "User rejected")
            .await
            .unwrap();
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(
            &replies[0],
            JsonRpcMessage::Error { error, .. } if error.code == WC_ERR_USER_REJECTED
        ));
    }

    #[tokio::test]
    async fn an_approval_running_when_its_wallet_closes_still_answers_the_dapp() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let (client, _events) = WalletConnectClient::new(
            test_client_config(url),
            Some(owned_session_state(&topic, "wallet-a")),
        )
        .unwrap();
        client.connect().await.unwrap();
        {
            let requests = &mut client.inner.lock().await.requests;
            requests.admit(pending_request(&topic, 5, now + 300));
            requests.admit(pending_request(&topic, 6, now + 300));
        }
        assert_eq!(
            client.reserve_live_request(&topic, 5, 0, || Some(())).await,
            Some(Some(()))
        );

        assert_eq!(
            client.forget_wallet_sessions("wallet-a", |_| true).await,
            Some(vec![topic.clone()])
        );
        {
            let inner = client.inner.lock().await;
            assert!(inner.sessions.is_empty());
            assert!(!inner.requests.contains_key(&(topic.clone(), 6)));
            assert!(!inner.requests.is_waiting(&(topic.clone(), 5), 0));
        }
        assert!(!client.release_request(&topic, 5, || {}).await);

        let ok = serde_json::json!({"status": "ok"});
        client
            .respond_request_ok(&topic, 5, ok.clone())
            .await
            .unwrap();
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(&replies[0], JsonRpcMessage::Result { result, .. } if *result == ok));
        assert!(published_replies(&published, &sym_key, 6).is_empty());
    }

    #[tokio::test]
    async fn a_released_request_is_declined_by_teardown_and_reservable_again() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 5, now + 300));

        assert_eq!(
            client
                .reserve_live_request(&topic, 5, 0, || None::<()>)
                .await,
            Some(None)
        );
        assert_eq!(
            client.reserve_live_request(&topic, 5, 0, || Some(1)).await,
            Some(Some(1))
        );
        assert_eq!(
            client.reserve_live_request(&topic, 5, 0, || Some(2)).await,
            Some(None)
        );
        assert!(client.release_request(&topic, 5, || {}).await);
        assert!(!client.release_request(&topic, 5, || {}).await);
        assert_eq!(
            client.reserve_live_request(&topic, 5, 0, || Some(3)).await,
            Some(Some(3))
        );
        assert!(client.release_request(&topic, 5, || {}).await);

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(5),
            )
            .await;
        client.clear_memory().await;
        assert!(client.inner.lock().await.requests.is_empty());
        let replies = published_replies(&published, &sym_key, 5);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(
            &replies[0],
            JsonRpcMessage::Error { error, .. } if error.code == WC_ERR_USER_REJECTED
        ));
    }

    #[tokio::test]
    async fn a_pairing_the_dapp_deletes_while_it_subscribes_is_not_committed() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let url = spawn_subscribe_holding_relay(release_rx, false).await;
        let (client, _events) = WalletConnectClient::new(test_client_config(url), None).unwrap();
        client.connect().await.unwrap();
        let topic = "ef".repeat(32);
        let pair = || {
            let client = client.clone();
            let uri = pairing_uri(&topic);
            tokio::spawn(async move { client.pair(&uri).await })
        };
        let first = pair();
        wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
        let second = pair();
        tokio::time::timeout(Duration::from_secs(10), async {
            while (client.inner.lock().await.provisional_pairings.get(&topic))
                .is_none_or(|p| p.attempts < 2)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let delete = JsonRpcRequest::new(
            9,
            "wc_pairingDelete",
            serde_json::json!({ "code": 6000, "message": "User disconnected." }),
        );
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.clone(),
                message: encrypt_type0(&[0xcd; 32], &serde_json::to_vec(&delete).unwrap()).unwrap(),
                published_at: 0,
                tag: 1000,
            })
            .await;
        release_tx.send(true).unwrap();

        assert!(first.await.unwrap().is_err());
        assert!(second.await.unwrap().is_err());
        let inner = client.inner.lock().await;
        assert!(inner.pairings.is_empty());
        assert!(inner.provisional_pairings.is_empty());
        assert!(!inner.subscriptions.contains_key(&topic));
    }

    #[tokio::test]
    async fn a_deleted_pairing_takes_its_pending_proposals_with_it() {
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), None).unwrap();
        let topic = "ab".repeat(32);
        rejectable_proposal(&mut *client.inner.lock().await, &topic);
        let delete = JsonRpcRequest::new(
            9,
            "wc_pairingDelete",
            serde_json::json!({ "code": 6000, "message": "User disconnected." }),
        );
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.clone(),
                message: encrypt_type0(&[3; 32], &serde_json::to_vec(&delete).unwrap()).unwrap(),
                published_at: 0,
                tag: 1000,
            })
            .await;
        let inner = client.inner.lock().await;
        assert!(inner.pairings.is_empty());
        assert!(inner.proposals.is_empty());
    }

    fn proposal_data(topic: &str, key: [u8; 32], id: u64) -> RelaySubscriptionData {
        let mut required = BTreeMap::new();
        required.insert(
            DASHEVO_TESTNET_CHAIN.to_owned(),
            crate::protocol::NamespaceProposal {
                chains: vec![],
                methods: vec![METHOD_APP_CONNECT.to_owned()],
                events: vec![],
            },
        );
        let params = SessionProposeParams {
            required_namespaces: required,
            optional_namespaces: BTreeMap::new(),
            relays: vec![],
            proposer: Proposer {
                public_key: "ee".repeat(32),
                metadata: test_peer(),
            },
            expiry_timestamp: Some(unix_seconds() + 300),
        };
        let propose = JsonRpcRequest::new(id, "wc_sessionPropose", params);
        RelaySubscriptionData {
            topic: topic.to_owned(),
            message: encrypt_type0(&key, &serde_json::to_vec(&propose).unwrap()).unwrap(),
            published_at: 0,
            tag: 1100,
        }
    }

    #[tokio::test]
    async fn a_proposal_is_offered_only_once_its_pairing_commits() {
        for refuse in [false, true] {
            let (release_tx, release_rx) = tokio::sync::watch::channel(false);
            let url = spawn_subscribe_holding_relay(release_rx, refuse).await;
            let (client, _events) =
                WalletConnectClient::new(test_client_config(url), None).unwrap();
            client.connect().await.unwrap();
            let topic = "ef".repeat(32);
            let pairing = tokio::spawn({
                let client = client.clone();
                let uri = pairing_uri(&topic);
                async move { client.pair(&uri).await }
            });
            wait_for_pairing_key(&client, &topic, [0xcd; 32]).await;
            client
                .handle_relay_data(proposal_data(&topic, [0xcd; 32], 9))
                .await;
            assert!(client.pending_proposals().await.unwrap().is_empty());
            release_tx.send(true).unwrap();

            let paired = pairing.await.unwrap();
            let offered = client.pending_proposals().await.unwrap();
            if refuse {
                assert!(paired.is_err());
                assert!(offered.is_empty());
            } else {
                paired.unwrap();
                assert_eq!(offered.len(), 1);
                assert_eq!(offered[0].pairing_topic, topic);
            }
            client.disconnect_relay().await;
        }
    }

    #[tokio::test]
    async fn a_request_the_host_cannot_be_told_about_is_not_admitted() {
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let state = one_session_state(&topic, &sym_key, unix_seconds() + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config("ws://127.0.0.1:1".into()), Some(state))
                .unwrap();
        for i in 0..WALLET_EVENT_QUEUE_CAP {
            client.emit_event(WalletEvent::TamperedEnvelope {
                topic: format!("flood-{i}"),
            });
        }
        let req = JsonRpcRequest::new(
            5,
            "wc_sessionRequest",
            SessionRequestParams {
                request: crate::protocol::SessionRequestPayload {
                    method: METHOD_APP_CONNECT.into(),
                    params: Value::Null,
                    expiry_timestamp: None,
                },
                chain_id: DASHEVO_TESTNET_CHAIN.into(),
            },
        );
        client
            .handle_relay_data(RelaySubscriptionData {
                topic: topic.clone(),
                message: encrypt_type0(&sym_key, &serde_json::to_vec(&req).unwrap()).unwrap(),
                published_at: 0,
                tag: 1108,
            })
            .await;
        assert!(client.inner.lock().await.requests.is_empty());
    }

    #[tokio::test]
    async fn a_flush_cancelled_mid_send_still_delivers_its_reply_after_teardown() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        let ok = serde_json::json!({"status": "ok"});
        (client.inner.lock().await.requests)
            .queue(pending_request(&topic, 5, now + 300), Reply::Ok(ok.clone()));
        let connecting = tokio::spawn({
            let client = client.clone();
            async move { client.connect().await }
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        connecting.abort();

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(1),
            )
            .await;
        client.clear_memory().await;
        release_tx.send(true).unwrap();
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert!(replies.len() >= 2, "{replies:?}");
        assert!(matches!(&replies[1], JsonRpcMessage::Result { result, .. } if *result == ok));
    }

    #[tokio::test]
    async fn a_denial_that_found_no_relay_at_teardown_is_delivered_after_it() {
        let (url, _, published) = spawn_recording_relay(false).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 5, now + 300));

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(1),
            )
            .await;
        client.clear_memory().await;
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert!(matches!(
            &replies[0],
            JsonRpcMessage::Error { error, .. } if error.code == WC_ERR_USER_REJECTED
        ));
    }

    #[tokio::test]
    async fn a_detached_reply_whose_deadline_passes_behind_a_slow_send_is_not_sent() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        {
            let mut inner = client.inner.lock().await;
            let ok = || Reply::Ok(serde_json::json!({"status": "ok"}));
            inner
                .requests
                .queue(pending_request(&topic, 5, now + 300), ok());
            inner
                .requests
                .queue(pending_request(&topic, 6, now + 2), ok());
        }
        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(1),
            )
            .await;
        client.clear_memory().await;
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        while unix_seconds() <= now + 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        release_tx.send(true).unwrap();
        wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert!(published_replies(&published, &sym_key, 6).is_empty());
    }

    #[tokio::test]
    async fn an_answer_cancelled_mid_send_still_delivers_its_reply_after_teardown() {
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (url, published) = spawn_first_reply_holding_relay(release_rx).await;
        let topic = "aa".repeat(32);
        let sym_key = Zeroizing::new([1u8; 32]);
        let now = unix_seconds();
        let state = one_session_state(&topic, &sym_key, now + 3600);
        let (client, _events) =
            WalletConnectClient::new(test_client_config(url), Some(state)).unwrap();
        client.connect().await.unwrap();
        (client.inner.lock().await.requests).admit(pending_request(&topic, 5, now + 300));
        let ok = serde_json::json!({"status": "ok"});
        let answering = tokio::spawn({
            let client = client.clone();
            let topic = topic.clone();
            let ok = ok.clone();
            async move { client.respond_request_ok(&topic, 5, ok).await }
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            while published_replies(&published, &sym_key, 5).is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        answering.abort();

        client
            .decline_pending_requests(
                WC_ERR_USER_REJECTED,
                "User rejected",
                Duration::from_secs(1),
            )
            .await;
        client.clear_memory().await;
        release_tx.send(true).unwrap();
        let replies = wait_until_delivered(&client, &published, &sym_key, 5).await;
        assert!(replies.len() >= 2, "{replies:?}");
        assert!(matches!(&replies[1], JsonRpcMessage::Result { result, .. } if *result == ok));
    }
}
