//! Experimental WalletConnect v2 wallet commands and relay host (mainnet and testnet).
//!
//! Raw dapp payloads are decoded and validated in `dw-walletconnect` before
//! anything crosses IPC. No command signs dapp data. `dashevo_getIdentities`
//! returns public identity ids and DPNS usernames only; `dashevo_appConnect`
//! enters the existing `ConnectLinks` inbox and `AppConnectSheet` with its
//! return channel bound to the WalletConnect JSON-RPC request.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dw_engine::{DashNetwork, NetworkSession, WalletId};
use dw_vault::LockState;
use dw_walletconnect::{
    AppConnectParams, AppConnectResult, ClientConfig, GetIdentitiesResult, IdentityInfo,
    METHOD_APP_CONNECT, METHOD_GET_IDENTITIES, SessionProposal, SessionSummary, VerifyStatus,
    WC_ERR_EXPIRED, WC_ERR_UNSUPPORTED_METHODS, WC_ERR_USER_REJECTED, WalletConnectClient,
    WalletEvent, validate_proposal_for,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, Notify};
use ts_rs::TS;

use crate::bridge::AppEvent;
use crate::dto::platform::LockProgress;
use crate::dto::{LockStateName, cap_text};
use crate::error::AppError;
use crate::ipc::commands;
use crate::settings;
use crate::shell::links::{ConnectOutcome, Inbox};
use crate::shell::{Shell, ShellEvent};
use crate::state::{AppState, parse_wallet_id};

mod store;

use store::SessionStore;

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

const APP_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
const APP_CONNECT_DEADLINE_MARGIN_SECS: u64 = 30;
const CHANGED_COALESCE_WINDOW: Duration = Duration::from_millis(100);
const SESSION_REQUEST_RATE_WINDOW: Duration = Duration::from_secs(60);
const SESSION_REQUEST_RATE_MAX: usize = 4;
const WC_ERR_RATE_LIMITED: i64 = -32000;
const REVEAL_MIN_INTERVAL: Duration = Duration::from_secs(3);
const RECONNECT_BASE_DELAY: Duration = Duration::from_secs(1);
const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(30);
const RECONNECT_MAX_ATTEMPTS: u32 = 8;
const DENIAL_GRACE: Duration = Duration::from_secs(2);
/// How long a disconnect waits to reach the relay, so the dapp can be told,
/// before it removes the session anyway.
const DISCONNECT_CONNECT_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum WalletConnectVerifyStatus {
    Unverified,
    Verified,
    DomainMismatch,
    Scam,
}

impl From<VerifyStatus> for WalletConnectVerifyStatus {
    fn from(v: VerifyStatus) -> Self {
        match v {
            VerifyStatus::Unverified => Self::Unverified,
            VerifyStatus::Verified => Self::Verified,
            VerifyStatus::DomainMismatch => Self::DomainMismatch,
            VerifyStatus::Scam => Self::Scam,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletConnectStatus {
    pub enabled: bool,
    pub configured: bool,
    pub network_supported: bool,
    pub active: bool,
    pub persistence_blocked: bool,
    /// The last change could not be saved: a disconnected dapp may come back
    /// after a restart until a save succeeds.
    pub save_failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletConnectPairing {
    pub topic: String,
    pub relay_protocol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletConnectProposal {
    pub handle: String,
    pub id: String,
    pub pairing_topic: String,
    pub name: String,
    pub description: String,
    pub url: String,
    pub icon: Option<String>,
    pub verify_status: WalletConnectVerifyStatus,
    pub chains: Vec<String>,
    pub methods: Vec<String>,
    #[ts(type = "number")]
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletConnectSession {
    pub topic: String,
    pub name: String,
    pub description: String,
    pub url: String,
    pub icon: Option<String>,
    #[ts(type = "number")]
    pub expiry: u64,
    pub chains: Vec<String>,
    pub methods: Vec<String>,
}

/// Coalesces bursts of [`ShellEvent::WalletConnectChanged`] notifications so
/// relay/dapp floods cannot spam the webview IPC event bus.
struct ChangedCoalescer {
    dirty: Arc<AtomicBool>,
    notify: Arc<Notify>,
    abort: tokio::task::AbortHandle,
}

impl ChangedCoalescer {
    fn new(emit_shell: Arc<dyn Fn(ShellEvent) + Send + Sync>, window: Duration) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let dirty_task = Arc::clone(&dirty);
        let notify_task = Arc::clone(&notify);
        let task = tokio::spawn(async move {
            loop {
                notify_task.notified().await;
                if !dirty_task.swap(false, Ordering::AcqRel) {
                    continue;
                }
                emit_shell(ShellEvent::WalletConnectChanged);
                tokio::time::sleep(window).await;
                if dirty_task.load(Ordering::Acquire) {
                    notify_task.notify_one();
                }
            }
        });
        Self {
            dirty,
            notify,
            abort: task.abort_handle(),
        }
    }

    fn mark_changed(&self) {
        if !self.dirty.swap(true, Ordering::AcqRel) {
            self.notify.notify_one();
        }
    }

    fn abort(&self) {
        self.abort.abort();
    }
}

impl Drop for ChangedCoalescer {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

/// Per-session, per-method sliding-window rate limiter for WalletConnect
/// session requests (`dashevo_getIdentities`, `dashevo_appConnect`).
struct SessionRequestRateLimiter {
    window: Duration,
    max_per_window: usize,
    hits: StdMutex<HashMap<(String, &'static str), VecDeque<Instant>>>,
}

impl SessionRequestRateLimiter {
    fn new(window: Duration, max_per_window: usize) -> Self {
        Self {
            window,
            max_per_window,
            hits: StdMutex::new(HashMap::new()),
        }
    }

    fn allow(&self, session_topic: &str, method: &'static str, now: Instant) -> bool {
        let mut map = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry((session_topic.to_owned(), method)).or_default();
        while let Some(&oldest) = entry.front() {
            if now.saturating_duration_since(oldest) >= self.window {
                entry.pop_front();
            } else {
                break;
            }
        }
        if entry.len() >= self.max_per_window {
            return false;
        }
        entry.push_back(now);
        true
    }

    fn clear_session(&self, session_topic: &str) {
        self.hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(topic, _), _| topic != session_topic);
    }

    fn clear_all(&self) {
        self.hits.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Throttles window `reveal()` calls so repeated dapp prompts cannot steal focus
/// continuously.
struct RevealThrottle {
    min_interval: Duration,
    last: StdMutex<Option<Instant>>,
}

impl RevealThrottle {
    fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last: StdMutex::new(None),
        }
    }

    fn try_reveal(&self, now: Instant, reveal: &dyn Fn()) -> bool {
        let mut guard = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = *guard
            && now.saturating_duration_since(prev) < self.min_interval
        {
            return false;
        }
        *guard = Some(now);
        drop(guard);
        reveal();
        true
    }
}

struct LiveWalletConnect {
    client: WalletConnectClient,
    pump_abort: tokio::task::AbortHandle,
    changed: Arc<ChangedCoalescer>,
    /// The network session this client was restored for; a session closed
    /// and reopened over the same directory is a different one.
    session: Weak<NetworkSession>,
    reconnect: Arc<StdMutex<Reconnect>>,
}

impl LiveWalletConnect {
    fn serves(&self, session: &NetworkSession) -> bool {
        std::ptr::eq(self.session.as_ptr(), session)
    }

    fn abort_tasks(&self) {
        self.pump_abort.abort();
        self.changed.abort();
        if let Some(task) = (self.reconnect.lock().unwrap_or_else(|e| e.into_inner()))
            .task
            .take()
        {
            task.abort();
        }
    }
}

/// Process-wide WalletConnect host owned by [`AppState`].
pub(crate) struct WalletConnectHost {
    live: AsyncMutex<Option<LiveWalletConnect>>,
    shell: Arc<Shell>,
    emit_shell: Arc<dyn Fn(ShellEvent) + Send + Sync>,
    reveal: Arc<dyn Fn() + Send + Sync>,
    request_limiter: Arc<SessionRequestRateLimiter>,
    reveal_throttle: Arc<RevealThrottle>,
    store: Arc<SessionStore>,
    resume_hook: std::sync::OnceLock<Arc<dyn Fn() + Send + Sync>>,
    denial_grace: Duration,
}

impl WalletConnectHost {
    pub(crate) fn new(
        shell: Arc<Shell>,
        emit_shell: Arc<dyn Fn(ShellEvent) + Send + Sync>,
        reveal: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            live: AsyncMutex::new(None),
            shell,
            emit_shell,
            reveal,
            request_limiter: Arc::new(SessionRequestRateLimiter::new(
                SESSION_REQUEST_RATE_WINDOW,
                SESSION_REQUEST_RATE_MAX,
            )),
            reveal_throttle: Arc::new(RevealThrottle::new(REVEAL_MIN_INTERVAL)),
            store: Arc::default(),
            resume_hook: std::sync::OnceLock::new(),
            denial_grace: DENIAL_GRACE,
        }
    }

    /// Installs the callback the engine observer runs after the vault unlocks,
    /// so saved sessions come back without the WalletConnect page.
    pub(crate) fn set_resume_hook(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        let _ = self.resume_hook.set(hook);
    }

    /// Restores saved sessions and connects the relay when WalletConnect is
    /// eligible (flag on, supported network, vault open, configured). Silent otherwise.
    pub(crate) async fn resume(&self, state: &AppState) {
        let Ok(session) = state.session().await else {
            return;
        };
        let Ok(client) = self.ensure_client(state, &session).await else {
            return;
        };
        if client.has_topics().await
            && client.connect().await.is_err()
            && let Some(slot) = self.reconnect_slot(&client).await
        {
            spawn_reconnect(&slot, &client);
        }
    }

    async fn reconnect_slot(
        &self,
        client: &WalletConnectClient,
    ) -> Option<Arc<StdMutex<Reconnect>>> {
        self.live
            .lock()
            .await
            .as_ref()
            .filter(|l| l.client.same_client(client))
            .map(|l| Arc::clone(&l.reconnect))
    }

    pub(crate) async fn on_vault_locked(&self) {
        self.stop_and_clear().await;
    }

    pub(crate) async fn on_network_closed(&self) {
        self.stop_and_clear().await;
    }

    /// Non-blocking engine-event hook wired into [`crate::bridge::TauriSink`]:
    /// clears the live WalletConnect relay and in-memory keys on any vault lock
    /// (including auto-lock via `lock_vault_sync`, console `walletlock`, and
    /// revoking vault ops) or session close without blocking the engine thread.
    pub(crate) fn observe_engine_event(self: &Arc<Self>, event: &AppEvent) {
        if matches!(
            event,
            AppEvent::VaultLockState {
                state: LockStateName::Unlocked | LockStateName::Unencrypted,
                ..
            } | AppEvent::SessionOpened { .. }
                | AppEvent::WalletLoadChanged { .. }
        ) && let Some(hook) = self.resume_hook.get()
        {
            hook();
        }
        let should_clear = match event {
            AppEvent::VaultLockState { state, .. } => {
                !matches!(state, LockStateName::Unlocked | LockStateName::Unencrypted)
            }
            AppEvent::LockProgress {
                progress: LockProgress::Done { .. },
                ..
            }
            | AppEvent::SessionClosed { .. } => true,
            _ => false,
        };
        if should_clear {
            let host = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                host.clear_unless_reopened().await;
            });
        }
    }

    pub(crate) async fn sync_settings(&self, state: &AppState) {
        let window_net = state.window_network();
        let session_matches = state
            .session_now()
            .is_none_or(|s| *s.network() == window_net);
        let on = PLATFORM_SUPPORTED
            && wc_network(&window_net).is_some()
            && session_matches
            && is_flag_enabled(&state.data_root, &window_net);
        if on {
            if let Some(hook) = self.resume_hook.get() {
                hook();
            }
        } else {
            self.stop_and_clear().await;
        }
    }

    async fn stop_and_clear(&self) {
        let mut guard = self.live.lock().await;
        self.retire(guard.take()).await;
    }

    /// Like [`Self::stop_and_clear`], but keeps a client whose session is open
    /// with its encrypted vault unlocked again by the time this runs, so a
    /// late clear queued by a lock never retires the client an unlock resumed.
    async fn clear_unless_reopened(&self) {
        let mut guard = self.live.lock().await;
        if guard
            .as_ref()
            .and_then(|live| live.session.upgrade())
            .is_some_and(|session| {
                session.is_open() && session.vault().status().state == LockState::Unlocked
            })
        {
            return;
        }
        self.retire(guard.take()).await;
    }

    /// Tears down `prev` while the caller holds `live`, so no replacement
    /// client can be installed until its requests are declined and cleared.
    async fn retire(&self, prev: Option<LiveWalletConnect>) {
        if let Some(live) = &prev {
            live.abort_tasks();
            live.client
                .decline_pending_requests(WC_ERR_USER_REJECTED, "User rejected", self.denial_grace)
                .await;
            live.client.clear_memory().await;
        }
        self.request_limiter.clear_all();
        self.shell.inbox.decline_walletconnect(None);
    }

    /// Reserves a WalletConnect App Connect request for an approval while it
    /// can still be approved (pending, with more than the margin left before
    /// its deadline): runs `reserve` under the client's lock, and the client
    /// holds the request reserved when it returns `Some`, so teardown keeps
    /// it for the approval's answer instead of declining it. `None` when it
    /// can no longer be approved.
    pub(crate) async fn reserve_live_request<R>(
        &self,
        topic: &str,
        request_id: u64,
        reserve: impl FnOnce() -> Option<R>,
    ) -> Option<Option<R>> {
        let client = self.live.lock().await.as_ref().map(|l| l.client.clone())?;
        client
            .reserve_live_request(topic, request_id, APP_CONNECT_DEADLINE_MARGIN_SECS, reserve)
            .await
    }

    /// Reopens the App Connect request of `link_id` after an approval that
    /// left it open: the request returns to pending on the live client and
    /// its inbox entry reopens in one step under the client's lock, so no
    /// approval or teardown sees one reopened without the other. When the
    /// request cannot reopen (teardown detached it, or no client holds it),
    /// the entry is answered instead, so its waiter replies on the path the
    /// request is still on; `false` then.
    pub(crate) async fn reopen_app_connect(
        &self,
        topic: &str,
        request_id: u64,
        link_id: &str,
    ) -> bool {
        let links = &self.shell.inbox.connect;
        let client = self.live.lock().await.as_ref().map(|l| l.client.clone());
        let reopened = match client {
            Some(client) => {
                (client.release_request(topic, request_id, || links.unstart(link_id))).await
            }
            None => false,
        };
        if !reopened {
            links.answer(link_id, dw_uri::connect::Status::Stale);
        }
        reopened
    }

    async fn live_client(&self, session: &NetworkSession) -> Option<WalletConnectClient> {
        self.live
            .lock()
            .await
            .as_ref()
            .filter(|live| live.serves(session))
            .map(|live| live.client.clone())
    }

    async fn is_persistence_blocked(&self, session: &Arc<NetworkSession>) -> bool {
        if self.live_client(session).await.is_some() {
            return self.store.blocked();
        }
        match self.store.lock(session, None).await {
            Ok(mut store) => store.is_blocked().unwrap_or(true),
            Err(_) => true,
        }
    }

    /// Deletes the saved files that could not be read, then saves the live
    /// sessions of their wallets again.
    async fn reset_saved_sessions(
        &self,
        session: &Arc<NetworkSession>,
        client: &WalletConnectClient,
    ) -> Result<(), AppError> {
        let mut store = self.store.lock(session, Some(client)).await?;
        let reset = store.reset();
        let saved = store.save().await;
        drop(store);
        self.mark_changed(client).await;
        reset.map_err(|e| {
            AppError::invalid_argument(format!(
                "could not remove saved WalletConnect state: {}",
                e.message
            ))
        })?;
        saved
    }

    async fn mark_changed(&self, client: &WalletConnectClient) {
        if let Some(live) = self.live.lock().await.as_ref()
            && live.client.same_client(client)
        {
            live.changed.mark_changed();
        }
    }

    /// The live client for `session`, with the saved sessions of every open
    /// wallet loaded into it and those of every closed one dropped.
    async fn ensure_client(
        &self,
        state: &AppState,
        session: &Arc<NetworkSession>,
    ) -> Result<WalletConnectClient, AppError> {
        let (client, reconnect) = self.install_client(state, session).await?;
        let synced = self
            .store
            .lock(session, Some(&client))
            .await?
            .sync()
            .await?;
        for topic in &synced.forgotten {
            self.shell.inbox.decline_walletconnect(Some(topic));
            self.request_limiter.clear_session(topic);
        }
        if synced.changed {
            self.mark_changed(&client).await;
        }
        if synced.restored {
            let client = client.clone();
            tokio::spawn(async move {
                if client.connect().await.is_err() {
                    spawn_reconnect(&reconnect, &client);
                }
            });
        }
        Ok(client)
    }

    async fn install_client(
        &self,
        state: &AppState,
        session: &Arc<NetworkSession>,
    ) -> Result<
        (
            WalletConnectClient,
            Arc<StdMutex<Reconnect>>,
        ),
        AppError,
    > {
        let mut guard = self.live.lock().await;
        let window_net = state.window_network();
        let Some(wc_net) = wc_network(session.network()) else {
            return Err(AppError::invalid_argument(
                "WalletConnect is not available right now.",
            ));
        };
        if !PLATFORM_SUPPORTED
            || *session.network() != window_net
            || !session.is_open()
            || !is_flag_enabled(&state.data_root, session.network())
            || !is_vault_open(session)
        {
            return Err(AppError::invalid_argument(
                "WalletConnect is not available right now.",
            ));
        }
        let config = client_config(&state.data_root, wc_net);
        if !config.is_configured() {
            return Err(AppError::invalid_argument(
                "WalletConnect is not configured",
            ));
        }
        if let Some(live) = guard.as_ref() {
            if live.serves(session) && live.client.is_enabled().await {
                return Ok((live.client.clone(), Arc::clone(&live.reconnect)));
            }
            self.retire(guard.take()).await;
        }

        let (client, mut events) = WalletConnectClient::new_for_network(config, None, wc_net)
            .map_err(store::client_error)?;

        let changed = Arc::new(ChangedCoalescer::new(
            Arc::clone(&self.emit_shell),
            CHANGED_COALESCE_WINDOW,
        ));
        let client_for_pump = client.clone();
        let session_for_pump = Arc::clone(session);
        let shell_for_pump = Arc::clone(&state.shell);
        let data_root = state.data_root.clone();
        let emit_shell = Arc::clone(&self.emit_shell);
        let reveal = Arc::clone(&self.reveal);
        let changed_for_pump = Arc::clone(&changed);
        let limiter_for_pump = Arc::clone(&self.request_limiter);
        let reveal_throttle_for_pump = Arc::clone(&self.reveal_throttle);
        let store_for_pump = Arc::clone(&self.store);
        let reconnect: Arc<StdMutex<Reconnect>> = Arc::default();
        let reconnect_for_pump = Arc::clone(&reconnect);

        let pump = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    WalletEvent::ProposalReceived(_)
                    | WalletEvent::ProposalAutoRejected { .. }
                    | WalletEvent::TamperedEnvelope { .. } => {
                        changed_for_pump.mark_changed();
                    }
                    WalletEvent::RelayDisconnected => {
                        spawn_reconnect(&reconnect_for_pump, &client_for_pump);
                        changed_for_pump.mark_changed();
                    }
                    WalletEvent::SessionDeleted { topic } => {
                        shell_for_pump.inbox.decline_walletconnect(Some(&topic));
                        limiter_for_pump.clear_session(&topic);
                        save(&store_for_pump, &session_for_pump, &client_for_pump).await;
                        changed_for_pump.mark_changed();
                    }
                    WalletEvent::SessionSettled(_) | WalletEvent::StateChanged => {
                        save(&store_for_pump, &session_for_pump, &client_for_pump).await;
                        changed_for_pump.mark_changed();
                    }
                    WalletEvent::SessionRequest(req) => {
                        handle_session_request(
                            &client_for_pump,
                            &session_for_pump,
                            &shell_for_pump,
                            &data_root,
                            &emit_shell,
                            &reveal,
                            &limiter_for_pump,
                            &reveal_throttle_for_pump,
                            req,
                        )
                        .await;
                    }
                }
            }
        });

        *guard = Some(LiveWalletConnect {
            client: client.clone(),
            pump_abort: pump.abort_handle(),
            changed,
            session: Arc::downgrade(session),
            reconnect: Arc::clone(&reconnect),
        });
        Ok((client, reconnect))
    }

    async fn persist(&self, session: &Arc<NetworkSession>) -> Result<(), AppError> {
        match self.live_client(session).await {
            Some(client) => self.store.lock(session, Some(&client)).await?.save().await,
            None => Ok(()),
        }
    }

    /// Saves the state without `topic` to the file of the wallet that
    /// approved it before the client forgets it, so the disconnect is on disk
    /// before any relay wait a lock could interrupt. Whether it is forgotten
    /// depends only on that file: published, even if not synced, forgets it
    /// (the save is then reported failed and retried); anything else keeps it.
    async fn disconnect(
        &self,
        session: &Arc<NetworkSession>,
        client: &WalletConnectClient,
        topic: &str,
    ) -> Result<(), AppError> {
        let _ = tokio::time::timeout(DISCONNECT_CONNECT_WAIT, client.connect()).await;
        let mut store = self.store.lock(session, Some(client)).await?;
        let owner = client.session_wallet_id(topic).await;
        client
            .disconnect_session_saved(topic, |after| {
                match store.save_disconnect(owner.as_deref(), after) {
                    Ok(dw_fs::Replaced::Durable) => Ok(()),
                    Ok(dw_fs::Replaced::Unsynced(e)) => {
                        tracing::warn!(error = %e, "a WalletConnect disconnect was saved but not synced");
                        Ok(())
                    }
                    Err(e) => Err(e.message),
                }
            })
            .await
            .map_err(|e| match e {
                dw_walletconnect::Error::Storage(message) => AppError::invalid_argument(format!(
                    "the app was not disconnected, because the change could not be saved: {message}"
                )),
                e => store::client_error(e),
            })
    }

    fn save_failed(&self) -> bool {
        self.store.save_failed()
    }

    /// Deletes the saved sessions of `wallet` once it is removed, and
    /// disconnects its live ones without waiting for the relay. A file is
    /// deleted only once the removal is recorded durably; until both are
    /// done the wallet is retired: it is never loaded again, the save is
    /// reported failed, and every later save retries.
    pub(crate) async fn wallet_removed(&self, session: &Arc<NetworkSession>, wallet: WalletId) {
        if !PLATFORM_SUPPORTED {
            return;
        }
        let client = self.live_client(session).await;
        match self.store.lock(session, client.as_ref()).await {
            Ok(mut store) => {
                if let Err(e) = store.remove_wallet(&wallet) {
                    tracing::warn!(error = %e.message, "could not delete a removed wallet's WalletConnect sessions");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e.message, "could not delete a removed wallet's WalletConnect sessions");
            }
        }
        let Some(client) = client else {
            (self.emit_shell)(ShellEvent::WalletConnectChanged);
            return;
        };
        self.mark_changed(&client).await;
        let owner = hex::encode(wallet.0);
        for s in client.sessions().await.unwrap_or_default() {
            if s.wallet_id.as_deref() == Some(owner.as_str()) {
                let client = client.clone();
                tokio::spawn(async move {
                    let _ = client.disconnect_session(&s.topic).await;
                });
            }
        }
    }
}

async fn save(store: &SessionStore, session: &Arc<NetworkSession>, client: &WalletConnectClient) {
    match store.lock(session, Some(client)).await {
        Ok(mut store) => {
            let _ = store.save().await;
        }
        Err(e) => tracing::warn!(error = %e.message, "could not save WalletConnect state"),
    }
}

fn reconnect_delay(attempt: u32) -> Option<Duration> {
    (attempt < RECONNECT_MAX_ATTEMPTS).then(|| {
        RECONNECT_BASE_DELAY
            .saturating_mul(1 << attempt.min(16))
            .min(RECONNECT_MAX_DELAY)
    })
}

/// The client's one reconnect loop.
#[derive(Default)]
pub(super) struct Reconnect {
    task: Option<tokio::task::AbortHandle>,
    /// A disconnect was reported while the loop ran, so a connect it
    /// finished may already be gone: it goes on instead of stopping.
    rearm: bool,
}

/// Starts one bounded reconnect loop unless one is already running, which
/// is then rearmed. It stops once connected with no disconnect reported
/// meanwhile, when the client is cleared or disabled, or when no topic
/// needs the relay.
fn spawn_reconnect(slot: &Arc<StdMutex<Reconnect>>, client: &WalletConnectClient) {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.task.as_ref().is_some_and(|task| !task.is_finished()) {
        guard.rearm = true;
        return;
    }
    guard.rearm = false;
    let client = client.clone();
    let slot_for_task = Arc::clone(slot);
    let task = tokio::spawn(async move {
        let mut attempt = 0;
        while let Some(delay) = reconnect_delay(attempt) {
            tokio::time::sleep(delay).await;
            if !client.is_enabled().await || !client.has_topics().await {
                return;
            }
            match client.connect().await {
                Ok(()) => {
                    let mut slot = slot_for_task.lock().unwrap_or_else(|e| e.into_inner());
                    if !std::mem::take(&mut slot.rearm) {
                        slot.task = None;
                        return;
                    }
                    attempt = 0;
                    continue;
                }
                Err(dw_walletconnect::Error::Disabled)
                | Err(dw_walletconnect::Error::MissingProjectId) => return,
                Err(e) => tracing::debug!("WalletConnect reconnect attempt failed: {e}"),
            }
            attempt += 1;
        }
        tracing::warn!("WalletConnect relay reconnect gave up after {RECONNECT_MAX_ATTEMPTS} attempts");
    });
    guard.task = Some(task.abort_handle());
}

fn sanitize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return String::new();
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return String::new();
    };
    let safe_scheme = match parsed.scheme() {
        "https" => true,
        "http" => matches!(parsed.host_str(), Some("localhost" | "127.0.0.1")),
        _ => false,
    };
    if !safe_scheme || !parsed.username().is_empty() || parsed.password().is_some() {
        return String::new();
    }
    cap_text(parsed.as_str().to_owned(), 256)
}

fn sanitize_icon(icons: &[String]) -> Option<String> {
    icons.iter().find_map(|icon| {
        let s = sanitize_url(icon);
        (!s.is_empty()).then_some(s)
    })
}

fn is_unicode_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn clean_text(raw: &str, max_bytes: usize) -> String {
    let filtered: String = raw.chars().filter(|&c| !is_unicode_format(c)).collect();
    cap_text(dw_uri::text::visible_line(&filtered, max_bytes).unwrap_or_default(), max_bytes)
}

fn proposal_dto(
    p: &SessionProposal,
    network: dw_walletconnect::WalletConnectNetwork,
) -> Option<WalletConnectProposal> {
    let plan = validate_proposal_for(p, dw_walletconnect::unix_seconds(), network).ok()?;
    Some(WalletConnectProposal {
        handle: p.handle.to_string(),
        id: p.id.to_string(),
        pairing_topic: p.pairing_topic.clone(),
        name: clean_text(&p.proposer.metadata.name, 128),
        description: clean_text(&p.proposer.metadata.description, 512),
        url: sanitize_url(&p.proposer.metadata.url),
        icon: sanitize_icon(&p.proposer.metadata.icons),
        verify_status: p.verify_status.into(),
        chains: plan.chains(),
        methods: plan.methods(),
        expires_at: p.expiry_timestamp,
    })
}

fn session_dto(s: &SessionSummary) -> WalletConnectSession {
    let mut chains = Vec::new();
    let mut methods = Vec::new();
    for ns in s.namespaces.values() {
        for c in &ns.chains {
            if !chains.contains(c) {
                chains.push(c.clone());
            }
        }
        for m in &ns.methods {
            if !methods.contains(m) {
                methods.push(m.clone());
            }
        }
    }
    WalletConnectSession {
        topic: s.topic.clone(),
        name: clean_text(&s.peer.name, 128),
        description: clean_text(&s.peer.description, 512),
        url: sanitize_url(&s.peer.url),
        icon: sanitize_icon(&s.peer.icons),
        expiry: s.expiry,
        chains,
        methods,
    }
}

/// Off on Windows: the saved-session store works only through an open,
/// owner-only directory handle, which the app does not provide there, so
/// WalletConnect is unavailable rather than saving sessions any other way.
const PLATFORM_SUPPORTED: bool = cfg!(not(windows));

fn wc_network(network: &DashNetwork) -> Option<dw_walletconnect::WalletConnectNetwork> {
    match network {
        DashNetwork::Testnet => Some(dw_walletconnect::WalletConnectNetwork::Testnet),
        DashNetwork::Mainnet => Some(dw_walletconnect::WalletConnectNetwork::Mainnet),
        _ => None,
    }
}

/// The relay configuration from the environment; unit tests point a data
/// root at a local relay instead.
fn client_config(data_root: &Path, network: dw_walletconnect::WalletConnectNetwork) -> ClientConfig {
    #[cfg(test)]
    if let Some(config) = tests::config_override(data_root) {
        return config;
    }
    #[cfg(not(test))]
    let _ = data_root;
    ClientConfig::from_env_for(true, network)
}

fn is_flag_enabled(data_root: &Path, network: &DashNetwork) -> bool {
    let dir = network.dir_name();
    settings::read(data_root)
        .wallet_connect_networks
        .iter()
        .any(|n| n == &dir)
}

fn is_vault_open(session: &NetworkSession) -> bool {
    matches!(
        session.vault().status().state,
        LockState::Unlocked | LockState::Unencrypted
    )
}

async fn active(state: &AppState) -> Result<Arc<NetworkSession>, AppError> {
    if !PLATFORM_SUPPORTED {
        return Err(AppError::invalid_argument(
            "WalletConnect is not available right now.",
        ));
    }
    let window_net = state.window_network();
    let Some(wc_net) = wc_network(&window_net) else {
        return Err(AppError::invalid_argument(
            "WalletConnect is available on mainnet and testnet only.",
        ));
    };
    if !is_flag_enabled(&state.data_root, &window_net) {
        return Err(AppError::invalid_argument(
            "Enable experimental WalletConnect in Settings first.",
        ));
    }
    if !client_config(&state.data_root, wc_net).is_configured() {
        return Err(AppError::invalid_argument(
            "WalletConnect is not configured",
        ));
    }
    let session = state.session().await?;
    if *session.network() != window_net || wc_network(session.network()).is_none() {
        return Err(AppError::invalid_argument(
            "WalletConnect is not available right now.",
        ));
    }
    if !is_vault_open(&session) {
        return Err(AppError::invalid_argument(
            "Unlock the wallet to use WalletConnect.",
        ));
    }
    Ok(session)
}

fn approved_wallet_id(
    session: &NetworkSession,
    approved_wallet_id_hex: Option<&str>,
) -> Option<WalletId> {
    let raw = approved_wallet_id_hex?;
    let wid = parse_wallet_id(raw).ok()?;
    let known = session
        .wallet_infos()
        .ok()?
        .into_iter()
        .any(|w| w.wallet_id == wid);
    known.then_some(wid)
}

fn collect_public_identities(
    session: &Arc<NetworkSession>,
    approved_wallet_id_hex: Option<&str>,
) -> Vec<IdentityInfo> {
    let Some(wid) = approved_wallet_id(session, approved_wallet_id_hex) else {
        return Vec::new();
    };
    let dashpay = session.dashpay(wid);
    let Ok(identities) = dashpay.identities() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in identities {
        if seen.insert(id.identity.clone()) {
            out.push(IdentityInfo {
                identity_id: id.identity,
                username: id.main_name.or_else(|| id.names.into_iter().next()),
            });
        }
    }
    out
}

/// The answer to send for the App Connect request `link_id`: what its inbox
/// entry answers within `wait`; past it, an entry with no approval started
/// is declined, and a started approval is waited for until `deadline`, the
/// dapp's own, after which the request has expired and its entry answers
/// so.
async fn await_app_connect_outcome(
    inbox: &Inbox,
    link_id: &str,
    mut rx: tokio::sync::oneshot::Receiver<ConnectOutcome>,
    wait: Duration,
    deadline: tokio::time::Instant,
) -> ConnectOutcome {
    let rejected = || ConnectOutcome::Rejected {
        code: WC_ERR_USER_REJECTED,
        message: "User rejected".into(),
    };
    match tokio::time::timeout(wait, &mut rx).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => rejected(),
        Err(_) => {
            // Decline only unstarted, unanswered entries so a running approval
            // or "Retry sending" keeps its inbox entry intact.
            if inbox.connect.decline(link_id) {
                inbox.drop_pre_routed(link_id);
                rejected()
            } else {
                match tokio::time::timeout_at(deadline, &mut rx).await {
                    Ok(outcome) => outcome.unwrap_or_else(|_| rejected()),
                    Err(_) => {
                        // The entry answers expired, as the app is told, so
                        // an approval that returns later records no success;
                        // one that answered first still gets its outcome.
                        if inbox.connect.expire(link_id) {
                            ConnectOutcome::Rejected {
                                code: WC_ERR_EXPIRED,
                                message: "Request expired".into(),
                            }
                        } else {
                            tokio::time::timeout(Duration::from_secs(1), rx)
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .unwrap_or_else(rejected)
                        }
                    }
                }
            }
        }
    }
}

/// When the waiter answers an App Connect request expired: a second before
/// `expires_at`, the moment the client expires the request itself, so the
/// inbox entry is answered expired before the dapp can hear so from the
/// client and a late approval cannot record success.
fn app_connect_deadline(
    expires_at: u64,
    now: SystemTime,
    now_instant: tokio::time::Instant,
) -> tokio::time::Instant {
    let expiry = UNIX_EPOCH + Duration::from_secs(expires_at.saturating_sub(1));
    now_instant + expiry.duration_since(now).unwrap_or_default()
}

/// How long an App Connect request may wait for the user: the usual timeout,
/// cut short so an approval cannot start within the margin of the dapp's
/// deadline. `None` when that time is already up.
fn app_connect_wait(expires_at: u64, now: u64) -> Option<Duration> {
    let left = expires_at
        .checked_sub(now)?
        .checked_sub(APP_CONNECT_DEADLINE_MARGIN_SECS)?;
    (left > 0).then(|| APP_CONNECT_TIMEOUT.min(Duration::from_secs(left)))
}

fn parse_app_connect_uri(params: &Value) -> Option<String> {
    if let Ok(p) = serde_json::from_value::<AppConnectParams>(params.clone()) {
        return Some(p.uri);
    }
    if let Some(first) = params.as_array().and_then(|a| a.first())
        && let Ok(p) = serde_json::from_value::<AppConnectParams>(first.clone())
    {
        return Some(p.uri);
    }
    None
}

#[allow(clippy::too_many_arguments)]
async fn handle_session_request(
    client: &WalletConnectClient,
    session: &Arc<NetworkSession>,
    shell: &Arc<Shell>,
    data_root: &Path,
    emit_shell: &Arc<dyn Fn(ShellEvent) + Send + Sync>,
    reveal: &Arc<dyn Fn() + Send + Sync>,
    request_limiter: &SessionRequestRateLimiter,
    reveal_throttle: &RevealThrottle,
    req: dw_walletconnect::SessionRequest,
) {
    if wc_network(session.network()).is_none()
        || !is_flag_enabled(data_root, session.network())
        || !is_vault_open(session)
    {
        let _ = client
            .respond_request_err(&req.topic, req.id, WC_ERR_USER_REJECTED, "User rejected")
            .await;
        return;
    }

    match req.method.as_str() {
        METHOD_GET_IDENTITIES => {
            if !request_limiter.allow(&req.topic, METHOD_GET_IDENTITIES, Instant::now()) {
                let _ = client
                    .respond_request_err(&req.topic, req.id, WC_ERR_RATE_LIMITED, "rate limited")
                    .await;
                return;
            }
            let approved_wid = client.session_wallet_id(&req.topic).await;
            let identities = collect_public_identities(session, approved_wid.as_deref());
            let result = serde_json::to_value(GetIdentitiesResult { identities })
                .unwrap_or_else(|_| serde_json::json!({ "identities": [] }));
            let _ = client.respond_request_ok(&req.topic, req.id, result).await;
        }
        METHOD_APP_CONNECT => {
            let now = Instant::now();
            if !request_limiter.allow(&req.topic, METHOD_APP_CONNECT, now) {
                let _ = client
                    .respond_request_err(&req.topic, req.id, WC_ERR_RATE_LIMITED, "rate limited")
                    .await;
                return;
            }
            let now_secs = dw_walletconnect::unix_seconds();
            let deadline = app_connect_deadline(
                req.expires_at,
                SystemTime::now(),
                tokio::time::Instant::now(),
            );
            let Some(wait) = app_connect_wait(req.expires_at, now_secs) else {
                let _ = client
                    .respond_request_err(&req.topic, req.id, WC_ERR_EXPIRED, "Request expired")
                    .await;
                return;
            };
            let Some(uri) = parse_app_connect_uri(&req.params) else {
                let _ = client
                    .respond_request_err(&req.topic, req.id, -32602, "Missing uri parameter")
                    .await;
                return;
            };
            if !client.request_is_live(&req.topic, req.id, 0).await {
                return;
            }
            let approved_wid = client.session_wallet_id(&req.topic).await;
            let Some(wallet_id) = approved_wallet_id(session, approved_wid.as_deref()) else {
                let _ = client
                    .respond_request_err(
                        &req.topic,
                        req.id,
                        -32000,
                        "Session has no approved wallet; reconnect",
                    )
                    .await;
                return;
            };
            let (link_id, rx) = match shell
                .inbox
                .deliver_walletconnect_app_connect_for_network(
                    session.network(),
                    &uri,
                    &req.peer.url,
                    &req.peer.name,
                    req.topic.clone(),
                    req.id,
                    hex::encode(wallet_id.0),
                ) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = client
                        .respond_request_err(&req.topic, req.id, e.code(), e.message())
                        .await;
                    return;
                }
            };
            if !client.is_enabled().await
                || !is_flag_enabled(data_root, session.network())
                || !is_vault_open(session)
            {
                if shell.inbox.connect.decline(&link_id) {
                    shell.inbox.drop_pre_routed(&link_id);
                }
                let _ = client
                    .respond_request_err(&req.topic, req.id, WC_ERR_USER_REJECTED, "User rejected")
                    .await;
                return;
            }
            reveal_throttle.try_reveal(now, reveal.as_ref());
            emit_shell(ShellEvent::LinksPending);

            let client_reply = client.clone();
            let shell_reply = Arc::clone(shell);
            let topic = req.topic;
            let request_id = req.id;
            tokio::spawn(async move {
                match await_app_connect_outcome(
                    &shell_reply.inbox,
                    &link_id,
                    rx,
                    wait,
                    deadline,
                )
                .await
                {
                    ConnectOutcome::Approved {
                        identity,
                        keys_added,
                    } => {
                        let res = serde_json::to_value(AppConnectResult {
                            status: "ok".into(),
                            identity,
                            keys_added,
                        })
                        .unwrap_or(Value::Null);
                        let _ = client_reply
                            .respond_request_ok(&topic, request_id, res)
                            .await;
                    }
                    ConnectOutcome::Rejected { code, message } => {
                        let _ = client_reply
                            .respond_request_err(&topic, request_id, code, &message)
                            .await;
                    }
                }
            });
        }
        _ => {
            let _ = client
                .respond_request_err(
                    &req.topic,
                    req.id,
                    WC_ERR_UNSUPPORTED_METHODS,
                    "Method not supported",
                )
                .await;
        }
    }
}

/// Refuses a wallet that is unknown, or watch-only so its sessions could not
/// be saved.
fn check_approving_wallet(session: &NetworkSession, wid: &WalletId) -> Result<(), AppError> {
    let known = session
        .wallet_infos()
        .map_err(|e| AppError::invalid_argument(e.to_string()))?
        .into_iter()
        .any(|w| w.wallet_id == *wid);
    if !known {
        return Err(AppError::invalid_argument("unknown wallet"));
    }
    if !session.vault().has_wallet_secret(&wid.0) {
        return Err(AppError::invalid_argument(
            "This wallet is watch-only. Add its file, keys or recovery phrase to connect it to apps.",
        ));
    }
    Ok(())
}

fn parse_proposal_handle(handle: &str) -> Result<u64, AppError> {
    handle
        .trim()
        .parse::<u64>()
        .map_err(|_| AppError::invalid_argument("invalid proposal handle"))
}

commands! {
    /// Reports whether WalletConnect is supported on the window's network,
    /// enabled in Settings, and configured with `DW_WALLETCONNECT_PROJECT_ID`.
    /// Never opens a relay connection.
    #[facade()]
    fn walletconnect_status(state) -> WalletConnectStatus {
        let window_net = state.window_network();
        let wc_net = wc_network(&window_net);
        let network_supported = PLATFORM_SUPPORTED && wc_net.is_some();
        let enabled = network_supported && is_flag_enabled(&state.data_root, &window_net);
        let configured = client_config(
            &state.data_root,
            wc_net.unwrap_or(dw_walletconnect::WalletConnectNetwork::Testnet),
        )
        .is_configured();
        let session_now = state.session_now();
        let active = enabled
            && configured
            && session_now
                .as_ref()
                .is_some_and(|s| *s.network() == window_net && is_vault_open(s));
        let persistence_blocked = if active {
            match session_now.as_ref() {
                Some(s) => state.walletconnect.is_persistence_blocked(s).await,
                None => false,
            }
        } else {
            false
        };
        let save_failed = active && state.walletconnect.save_failed();
        Ok(WalletConnectStatus {
            enabled,
            configured,
            network_supported,
            active,
            save_failed,
            persistence_blocked,
        })
    }

    /// Pairs the wallet with a WalletConnect v2 `wc:` URI.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_pair(state, uri: String) -> WalletConnectPairing {
        let session = active(&state).await?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        let pairing = client
            .pair(&uri)
            .await
            .map_err(store::client_error)?;
        let _ = state.walletconnect.persist(&session).await;
        Ok(WalletConnectPairing {
            topic: pairing.topic,
            relay_protocol: pairing.relay_protocol,
        })
    }

    /// Lists validated pending session proposals held in the Rust inbox.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_proposals(state) -> Vec<WalletConnectProposal> {
        let session = active(&state).await?;
        let wc_net = wc_network(session.network())
            .ok_or_else(|| AppError::invalid_argument("WalletConnect is not available right now."))?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        let proposals = client
            .pending_proposals()
            .await
            .map_err(store::client_error)?;
        Ok(proposals
            .iter()
            .filter_map(|p| proposal_dto(p, wc_net))
            .collect())
    }

    /// Approves the pending proposal with the wallet-issued `proposal_handle`, using the wallet's
    /// public identity ids (no keys, no signatures).
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::wallet_infos",
        "DashPay::identities"
    )]
    fn walletconnect_approve_proposal(
        state,
        proposal_handle: String,
        wallet_id: String,
    ) -> WalletConnectSession {
        let session = active(&state).await?;
        let handle = parse_proposal_handle(&proposal_handle)?;
        let wid = parse_wallet_id(&wallet_id)?;
        check_approving_wallet(&session, &wid)?;
        let identity_ids: Vec<String> = session
            .dashpay(wid)
            .identities()
            .map(|list| list.into_iter().map(|i| i.identity).collect())
            .unwrap_or_default();
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        let settled = client
            .approve_proposal(
                handle,
                Some(hex::encode(wid.0)),
                &identity_ids,
                &[],
            )
            .await
            .map_err(store::client_error)?;
        let _ = state.walletconnect.persist(&session).await;
        Ok(session_dto(&settled))
    }

    /// Rejects the pending proposal with the wallet-issued `proposal_handle` (error 5000).
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_reject_proposal(state, proposal_handle: String) -> () {
        let session = active(&state).await?;
        let handle = parse_proposal_handle(&proposal_handle)?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        client
            .reject_proposal(handle)
            .await
            .map_err(store::client_error)?;
        Ok(())
    }

    /// Lists active WalletConnect sessions for the active window and ensures
    /// the relay connection is running while the flag is enabled.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_sessions(state) -> Vec<WalletConnectSession> {
        let session = active(&state).await?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        let sessions = client
            .sessions()
            .await
            .map_err(store::client_error)?;
        if !sessions.is_empty() {
            let _ = client.connect().await;
        }
        Ok(sessions.iter().map(session_dto).collect())
    }

    /// Disconnects a WalletConnect session and removes its pending requests.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_disconnect(state, topic: String) -> () {
        let session = active(&state).await?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        state.walletconnect.disconnect(&session, &client, &topic).await?;
        state.shell.inbox.decline_walletconnect(Some(&topic));
        state.walletconnect.request_limiter.clear_session(&topic);
        Ok(())
    }

    /// Saves the current WalletConnect sessions again after a failed save,
    /// so a disconnected app cannot come back after a restart.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_retry_save(state) -> () {
        let session = active(&state).await?;
        state.walletconnect.ensure_client(&state, &session).await?;
        state.walletconnect.persist(&session).await
    }

    /// Deletes the saved WalletConnect state files that could not be read,
    /// and clears the persistence block so their wallets' sessions can be
    /// saved again. Readable files, of open or closed wallets, are kept.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn walletconnect_reset_saved_sessions(state) -> () {
        let session = active(&state).await?;
        let client = state.walletconnect.ensure_client(&state, &session).await?;
        state.walletconnect.reset_saved_sessions(&session, &client).await
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use dw_walletconnect::PersistedState;
    use zeroize::Zeroizing;

    use super::*;

    const TEST_WC_WALLET: &str =
        "1111111111111111111111111111111111111111111111111111111111111111";

    #[test]
    fn sanitize_url_allows_only_https_and_localhost() {
        assert_eq!(
            sanitize_url("https://dapp.example/app"),
            "https://dapp.example/app"
        );
        assert_eq!(
            sanitize_url("http://localhost:5173/"),
            "http://localhost:5173/"
        );
        assert_eq!(sanitize_url("javascript:alert(1)"), "");
        assert_eq!(sanitize_url("data:text/html,hi"), "");
        assert_eq!(sanitize_url("http://evil.example/"), "");
        assert_eq!(sanitize_url("https://user:pass@dapp.example/"), "");
    }

    #[test]
    fn parse_app_connect_uri_supports_object_and_array() {
        let obj = serde_json::json!({ "uri": "dashpay://connect?v=2&n=t&r=abc" });
        assert_eq!(
            parse_app_connect_uri(&obj).as_deref(),
            Some("dashpay://connect?v=2&n=t&r=abc")
        );
        let arr = serde_json::json!([{ "uri": "dashpay://connect?v=2&n=t&r=xyz" }]);
        assert_eq!(
            parse_app_connect_uri(&arr).as_deref(),
            Some("dashpay://connect?v=2&n=t&r=xyz")
        );
        assert_eq!(parse_app_connect_uri(&serde_json::json!({})), None);
    }

    #[test]
    fn walletconnect_refuses_when_flag_off_or_non_testnet() {
        let demo = crate::ipc_tests::Demo::new();
        let status: WalletConnectStatus = serde_json::from_value(
            demo.call("walletconnect_status", serde_json::json!({}))
                .unwrap(),
        )
        .unwrap();
        assert!(!status.enabled);
        assert!(!status.active);

        let err = demo
            .call("walletconnect_pair", serde_json::json!({ "uri": "wc:ab" }))
            .unwrap_err();
        assert_eq!(err["code"], "invalid_argument");
    }

    fn sample_testnet_connect_uri() -> String {
        use dw_uri::connect::{AppConnectRequest, AuthBinding, Bounds, Level, base64url_encode};

        let mut eph = [0u8; 33];
        eph[0] = 0x02;
        eph[1..].copy_from_slice(&[
            0x79, 0xbe, 0x66, 0x7e, 0xf9, 0xdc, 0xbb, 0xac, 0x55, 0xa0, 0x62, 0x95, 0xce, 0x87,
            0x0b, 0x07, 0x02, 0x9b, 0xfc, 0xdb, 0x2d, 0xce, 0x28, 0xd9, 0x59, 0xf2, 0x81, 0x5b,
            0x16, 0xf8, 0x17, 0x98,
        ]);
        let body = AppConnectRequest {
            app_eph_pub: eph,
            app_id: [4; 32],
            label: "Dash Test Dapp".into(),
            identity_hint: None,
            auth_bindings: vec![AuthBinding {
                bounds: Bounds::Group([5; 32]),
                level: Level::High,
                budget: Some(1_000),
                expires_at_ms: Some(2_000_000_000_000),
            }],
            connection_id: None,
            enc_bindings: Vec::new(),
            renew: false,
            created_at_ms: 1_800_000_000_000,
        }
        .encode();
        format!("dashpay://connect?v=2&n=t&r={}", base64url_encode(&body))
    }

    #[test]
    fn clean_text_strips_unicode_bidi_and_format_characters() {
        let spoofed = "Dash\u{202E}evil\u{2066}App\u{200B}\u{FEFF}\u{00AD}\tOK";
        assert_eq!(clean_text(spoofed, 128), "DashevilApp OK");
        assert_eq!(clean_text("متجر «العم» Zoé's 花店", 128), "متجر «العم» Zoé's 花店");
        assert_eq!(clean_text("a\u{3164}\nb", 128), "a b");
    }

    #[test]
    fn changed_coalescer_collapses_burst_of_ui_events() {
        use std::sync::atomic::AtomicUsize;

        let count = Arc::new(AtomicUsize::new(0));
        let count_emit = Arc::clone(&count);
        tauri::async_runtime::block_on(async move {
            let coalescer = ChangedCoalescer::new(
                Arc::new(move |_| {
                    count_emit.fetch_add(1, Ordering::SeqCst);
                }),
                Duration::from_millis(80),
            );
            for _ in 0..50 {
                coalescer.mark_changed();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert_eq!(count.load(Ordering::SeqCst), 1);
            for _ in 0..50 {
                coalescer.mark_changed();
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
            let total = count.load(Ordering::SeqCst);
            assert!(
                (1..=2).contains(&total),
                "expected 1-2 coalesced events, got {total}"
            );
            coalescer.abort();
        });
    }

    #[test]
    fn session_request_rate_limiter_and_reveal_throttle_bound_bursts() {
        use std::sync::atomic::AtomicUsize;

        let t0 = Instant::now();
        let limiter = SessionRequestRateLimiter::new(Duration::from_secs(60), 2);
        // App Connect rate limit per session:
        assert!(limiter.allow("sess-1", METHOD_APP_CONNECT, t0));
        assert!(limiter.allow(
            "sess-1",
            METHOD_APP_CONNECT,
            t0 + Duration::from_secs(1)
        ));
        assert!(!limiter.allow(
            "sess-1",
            METHOD_APP_CONNECT,
            t0 + Duration::from_secs(2)
        ));
        // dashevo_getIdentities has its own identical per-session limit:
        assert!(limiter.allow(
            "sess-1",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(2)
        ));
        assert!(limiter.allow(
            "sess-1",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(3)
        ));
        assert!(!limiter.allow(
            "sess-1",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(4)
        ));
        // Another session is unaffected:
        assert!(limiter.allow(
            "sess-2",
            METHOD_APP_CONNECT,
            t0 + Duration::from_secs(2)
        ));
        assert!(limiter.allow(
            "sess-2",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(2)
        ));
        // Window rolls over after 60s:
        assert!(limiter.allow(
            "sess-1",
            METHOD_APP_CONNECT,
            t0 + Duration::from_secs(61)
        ));
        assert!(limiter.allow(
            "sess-1",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(63)
        ));
        // clear_session clears both method buckets for sess-1:
        limiter.clear_session("sess-1");
        assert!(limiter.allow(
            "sess-1",
            METHOD_APP_CONNECT,
            t0 + Duration::from_secs(61)
        ));
        assert!(limiter.allow(
            "sess-1",
            METHOD_GET_IDENTITIES,
            t0 + Duration::from_secs(63)
        ));

        let reveals = Arc::new(AtomicUsize::new(0));
        let throttle = RevealThrottle::new(Duration::from_secs(3));
        let inc = || {
            reveals.fetch_add(1, Ordering::SeqCst);
        };
        assert!(throttle.try_reveal(t0, &inc));
        assert!(!throttle.try_reveal(t0 + Duration::from_secs(1), &inc));
        assert!(throttle.try_reveal(t0 + Duration::from_secs(3), &inc));
        assert_eq!(reveals.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn app_connect_wait_keeps_a_margin_before_the_dapp_deadline() {
        let now = 1_000_000;
        assert_eq!(app_connect_wait(now + 900, now), Some(APP_CONNECT_TIMEOUT));
        assert_eq!(
            app_connect_wait(now + 100, now),
            Some(Duration::from_secs(100 - APP_CONNECT_DEADLINE_MARGIN_SECS))
        );
        assert_eq!(app_connect_wait(now + APP_CONNECT_DEADLINE_MARGIN_SECS, now), None);
        assert_eq!(app_connect_wait(now + 10, now), None);
        assert_eq!(app_connect_wait(now.saturating_sub(5), now), None);
    }

    #[test]
    fn await_app_connect_outcome_declines_unstarted_and_preserves_started() {
        let inbox = Inbox::default();
        let uri = sample_testnet_connect_uri();

        tauri::async_runtime::block_on(async {
            // 1. Unstarted entry times out -> declined (not forgotten) and returns 5000.
            let (id_unstarted, rx_unstarted) = inbox
                .deliver_walletconnect_app_connect(
                    &uri,
                    "https://dapp.example",
                    "Dapp",
                    "sess-timeout-1".into(),
                    1,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            let outcome = await_app_connect_outcome(
                &inbox,
                &id_unstarted,
                rx_unstarted,
                Duration::from_millis(25),
                tokio::time::Instant::now() + Duration::from_secs(60),
            )
            .await;
            assert_eq!(
                outcome,
                ConnectOutcome::Rejected {
                    code: WC_ERR_USER_REJECTED,
                    message: "User rejected".into(),
                }
            );
            assert_eq!(
                inbox.connect.get(&id_unstarted).unwrap().answer,
                Some(dw_uri::connect::Status::Declined)
            );
            // Un-taken pre-routed entry was cleaned up too.
            assert!(inbox.take(None, "testnet").await.unwrap().is_empty());

            // 2. Started entry times out -> left intact for retry_send, and
            // delivers the real Approved outcome once completion finishes.
            let (id_started, rx_started) = inbox
                .deliver_walletconnect_app_connect(
                    &uri,
                    "https://dapp.example",
                    "Dapp",
                    "sess-timeout-2".into(),
                    2,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            assert!(inbox.connect.start(&id_started).is_some());

            let inbox_arc = Arc::new(inbox);
            let waiter_inbox = Arc::clone(&inbox_arc);
            let id_wait = id_started.clone();
            let waiter = tokio::spawn(async move {
                await_app_connect_outcome(
                    &waiter_inbox,
                    &id_wait,
                    rx_started,
                    Duration::from_millis(25),
                    tokio::time::Instant::now() + Duration::from_secs(60),
                )
                .await
            });

            // Wait past timeout: entry must still be present and started.
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert!(inbox_arc.connect.started(&id_started).is_some());
            assert_eq!(inbox_arc.connect.get(&id_started).unwrap().answer, None);

            // Completing the in-flight approval delivers Approved to the waiter.
            inbox_arc
                .connect
                .complete(&id_started, "identity-b58".into(), vec![2, 3]);
            assert_eq!(
                waiter.await.unwrap(),
                ConnectOutcome::Approved {
                    identity: "identity-b58".into(),
                    keys_added: vec![2, 3],
                }
            );
        });
    }

    #[test]
    fn the_waiter_expires_a_request_a_second_before_the_client_does() {
        let now = UNIX_EPOCH + Duration::from_millis(1_000_900);
        let start = tokio::time::Instant::now();
        assert_eq!(
            app_connect_deadline(1_010, now, start),
            start + Duration::from_millis(8_100)
        );
        assert_eq!(app_connect_deadline(1_000, now, start), start);
    }

    #[test]
    fn a_started_approval_that_never_answers_expires_at_the_request_deadline() {
        let inbox = Inbox::default();
        let (id, rx) = inbox
            .deliver_walletconnect_app_connect(
                &sample_testnet_connect_uri(),
                "https://dapp.example",
                "Dapp",
                "sess-stuck".into(),
                3,
                TEST_WC_WALLET.into(),
            )
            .unwrap();
        assert!(inbox.connect.start(&id).is_some());
        let outcome = tauri::async_runtime::block_on(async {
            tokio::time::timeout(
                Duration::from_secs(10),
                await_app_connect_outcome(
                    &inbox,
                    &id,
                    rx,
                    Duration::from_millis(25),
                    tokio::time::Instant::now() + Duration::from_millis(100),
                ),
            )
            .await
            .expect("the waiter gives up at the request's deadline")
        });
        assert_eq!(
            outcome,
            ConnectOutcome::Rejected {
                code: WC_ERR_EXPIRED,
                message: "Request expired".into(),
            }
        );
        assert!(inbox.connect.started(&id).is_some());
        assert_eq!(
            inbox.connect.get(&id).unwrap().answer,
            Some(dw_uri::connect::Status::Stale)
        );
        assert!(!inbox.connect.complete(&id, "identity-b58".into(), vec![2]));
        assert_eq!(
            inbox.connect.get(&id).unwrap().answer,
            Some(dw_uri::connect::Status::Stale)
        );
        inbox.connect.finish(&id);
        assert!(matches!(
            inbox.connect.resend(&id),
            Some(crate::shell::links::Resend::Answered(dw_uri::connect::Status::Stale))
        ));
    }

    #[test]
    fn relay_reconnect_backs_off_and_gives_up() {
        let delays: Vec<_> = (0..)
            .map_while(reconnect_delay)
            .map(|d| d.as_secs())
            .collect();
        assert_eq!(delays, [1, 2, 4, 8, 16, 30, 30, 30]);
    }

    #[test]
    fn one_reconnect_loop_runs_per_client_and_teardown_stops_it() {
        let persisted =
            app_connect_session_state(&"ab".repeat(32), [0x33; 32], &hex::encode([0x22u8; 32]));
        let cfg = ClientConfig {
            enabled: true,
            project_id: Some("unit-test".into()),
            relay_url: "ws://127.0.0.1:1".into(),
            metadata: dw_walletconnect::wallet_metadata(),
        };
        let (client, _events) = WalletConnectClient::new(cfg, Some(persisted)).unwrap();
        tauri::async_runtime::block_on(async {
            let pump = tokio::spawn(std::future::pending::<()>());
            let live = LiveWalletConnect {
                client: client.clone(),
                pump_abort: pump.abort_handle(),
                changed: Arc::new(ChangedCoalescer::new(
                    Arc::new(|_| {}),
                    CHANGED_COALESCE_WINDOW,
                )),
                session: Weak::new(),
                reconnect: Arc::default(),
            };
            spawn_reconnect(&live.reconnect, &client);
            let first = live.reconnect.lock().unwrap().task.as_ref().unwrap().id();
            spawn_reconnect(&live.reconnect, &client);
            let task = live.reconnect.lock().unwrap().task.clone().unwrap();
            assert_eq!(task.id(), first);
            assert!(!task.is_finished());

            live.abort_tasks();
            for _ in 0..40 {
                if task.is_finished() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(task.is_finished());
            assert!(live.reconnect.lock().unwrap().task.is_none());
        });
    }

    /// A relay that answers every call and counts the connections it took.
    fn spawn_counting_relay() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio_tungstenite::tungstenite::{Message, accept};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&accepted);
        std::thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let Ok(mut ws) = accept(stream) else {
                        return;
                    };
                    while let Ok(msg) = ws.read() {
                        let Message::Text(text) = msg else {
                            continue;
                        };
                        let v: Value = serde_json::from_str(&text).unwrap();
                        let result = match v["method"].as_str() {
                            Some("irn_subscribe") => serde_json::json!("sub-1"),
                            Some(_) => serde_json::json!(true),
                            None => continue,
                        };
                        let reply =
                            serde_json::json!({ "id": v["id"], "jsonrpc": "2.0", "result": result });
                        if ws.send(Message::Text(reply.to_string().into())).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (url, accepted)
    }

    #[test]
    fn a_disconnect_reported_while_reconnecting_runs_the_loop_again() {
        let (url, accepted) = spawn_counting_relay();
        let persisted =
            app_connect_session_state(&"ab".repeat(32), [0x33; 32], &hex::encode([0x22u8; 32]));
        let (client, _events) = WalletConnectClient::new(test_config(url), Some(persisted)).unwrap();
        tauri::async_runtime::block_on(async {
            let slot: Arc<StdMutex<Reconnect>> = Arc::default();
            spawn_reconnect(&slot, &client);
            spawn_reconnect(&slot, &client);
            while accepted.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            client.disconnect_relay().await;
            tokio::time::timeout(Duration::from_secs(10), async {
                while accepted.load(std::sync::atomic::Ordering::SeqCst) < 2 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the rearmed loop connects again");
            if let Some(task) = slot.lock().unwrap().task.take() {
                task.abort();
            }
            client.clear_memory().await;
        });
    }

    #[test]
    fn a_reopened_session_over_the_same_folder_is_not_the_live_clients_session() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let state = demo.handle().state::<AppState>();
        let first = tauri::async_runtime::block_on(state.session()).expect("session open");
        let (client, _) = WalletConnectClient::new(ClientConfig::from_env(true), None).unwrap();
        let live = tauri::async_runtime::block_on(async {
            LiveWalletConnect {
                client,
                pump_abort: tokio::spawn(std::future::pending::<()>()).abort_handle(),
                changed: Arc::new(ChangedCoalescer::new(
                    Arc::new(|_| {}),
                    CHANGED_COALESCE_WINDOW,
                )),
                session: Arc::downgrade(&first),
                reconnect: Arc::default(),
            }
        });
        assert!(live.serves(&first));

        assert_eq!(demo.ok("close_network", serde_json::json!({})), true);
        demo.open();
        let reopened = tauri::async_runtime::block_on(state.session()).expect("session reopened");
        assert_eq!(reopened.data_dir(), first.data_dir());
        assert!(!live.serves(&reopened));
        live.abort_tasks();
    }

    #[cfg(not(windows))]
    #[test]
    fn turning_the_flag_on_restores_saved_sessions() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::launched(|launch, _| {
            launch.network = DashNetwork::Testnet;
            launch.sync = Some(false);
            launch.no_platform = true;
            launch.spv_peers = vec!["127.0.0.1:1".into()];
            launch.dapi_addresses = vec!["https://127.0.0.1:1".into()];
        });
        demo.ok("open_network", serde_json::json!({}));
        let state = demo.handle().state::<AppState>();
        state.set_window_network(DashNetwork::Testnet);
        let host = WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        );
        let resumes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumes_hook = Arc::clone(&resumes);
        host.set_resume_hook(Arc::new(move || {
            resumes_hook.fetch_add(1, Ordering::SeqCst);
        }));

        let mut ui = settings::read(&state.data_root);
        ui.wallet_connect_networks = vec!["testnet".into()];
        settings::write(&state.data_root, &ui).unwrap();
        tauri::async_runtime::block_on(host.sync_settings(&state));
        assert_eq!(resumes.load(Ordering::SeqCst), 1);

        ui.wallet_connect_networks.clear();
        settings::write(&state.data_root, &ui).unwrap();
        tauri::async_runtime::block_on(host.sync_settings(&state));
        assert_eq!(resumes.load(Ordering::SeqCst), 1);
    }

    async fn poll_once<F: std::future::Future>(fut: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output> {
        let mut fut = Some(fut);
        std::future::poll_fn(|cx| {
            std::task::Poll::Ready(fut.take().expect("polled once").poll(cx))
        })
        .await
    }

    #[test]
    fn ensure_client_refuses_a_session_closed_after_its_command_started() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::launched(|launch, _| {
            launch.network = DashNetwork::Testnet;
            launch.sync = Some(false);
            launch.no_platform = true;
            launch.spv_peers = vec!["127.0.0.1:1".into()];
            launch.dapi_addresses = vec!["https://127.0.0.1:1".into()];
        });
        demo.ok("open_network", serde_json::json!({}));
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        demo.ok("create_wallet", serde_json::json!({ "wordCount": 12 }));
        let state = demo.handle().state::<AppState>();
        state.set_window_network(DashNetwork::Testnet);
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");
        let mut ui = settings::read(&state.data_root);
        ui.wallet_connect_networks = vec!["testnet".into()];
        settings::write(&state.data_root, &ui).unwrap();
        let host = WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        );
        assert!(is_vault_open(&session));
        assert!(matches!(session.network(), DashNetwork::Testnet));

        assert_eq!(demo.ok("close_network", serde_json::json!({})), true);
        assert!(is_vault_open(&session));
        let err = tauri::async_runtime::block_on(host.ensure_client(&state, &session))
            .err()
            .expect("closed session");
        assert_eq!(err.message, "WalletConnect is not available right now.");
        assert!(tauri::async_runtime::block_on(host.live.lock()).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn walletconnect_is_unavailable_on_windows() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::launched(|launch, _| {
            launch.network = DashNetwork::Testnet;
            launch.sync = Some(false);
            launch.no_platform = true;
            launch.spv_peers = vec!["127.0.0.1:1".into()];
            launch.dapi_addresses = vec!["https://127.0.0.1:1".into()];
        });
        demo.ok("open_network", serde_json::json!({}));
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let state = demo.handle().state::<AppState>();
        state.set_window_network(DashNetwork::Testnet);
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");
        let mut ui = settings::read(&state.data_root);
        ui.wallet_connect_networks = vec!["testnet".into()];
        settings::write(&state.data_root, &ui).unwrap();

        let status: WalletConnectStatus =
            serde_json::from_value(demo.ok("walletconnect_status", serde_json::json!({}))).unwrap();
        assert!(!status.network_supported && !status.enabled && !status.active);
        let err = demo
            .call("walletconnect_sessions", serde_json::json!({}))
            .unwrap_err();
        assert_eq!(err["message"], "WalletConnect is not available right now.");

        let host = WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        );
        let resumes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumes_hook = Arc::clone(&resumes);
        host.set_resume_hook(Arc::new(move || {
            resumes_hook.fetch_add(1, Ordering::SeqCst);
        }));
        tauri::async_runtime::block_on(host.sync_settings(&state));
        assert_eq!(resumes.load(Ordering::SeqCst), 0);
        let err = tauri::async_runtime::block_on(host.ensure_client(&state, &session))
            .err()
            .expect("unavailable on Windows");
        assert_eq!(err.message, "WalletConnect is not available right now.");
        assert!(tauri::async_runtime::block_on(host.live.lock()).is_none());

        let wallet = parse_wallet_id(&new_wallet(&demo)).unwrap();
        let path = state_path(&session, &wallet);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"saved").unwrap();
        tauri::async_runtime::block_on(host.wallet_removed(&session, wallet));
        assert_eq!(std::fs::read(&path).unwrap(), b"saved");
        assert!(!session.data_dir().join(store::RETIRED_DIR).exists());
    }

    #[test]
    fn auto_lock_engine_event_clears_walletconnect_host() {
        use dw_engine::{EngineEvent, EventSink};

        let app = tauri::test::mock_app();
        let shell = Arc::new(Shell::new(None));
        let host = Arc::new(WalletConnectHost::new(
            Arc::clone(&shell),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        ));

        let persisted =
            app_connect_session_state(&"ab".repeat(32), [0x33; 32], &hex::encode([0x22u8; 32]));
        let cfg = ClientConfig {
            enabled: true,
            project_id: Some("unit-test".into()),
            relay_url: dw_walletconnect::DEFAULT_RELAY_URL.into(),
            metadata: dw_walletconnect::wallet_metadata(),
        };
        let (client, _events) = WalletConnectClient::new(cfg, Some(persisted)).unwrap();
        let client_check = client.clone();

        // Queue a pending WalletConnect App Connect entry to verify L1 cleanup on auto-lock.
        let uri = sample_testnet_connect_uri();
        let (pending_link_id, mut pending_rx) = shell
            .inbox
            .deliver_walletconnect_app_connect(
                &uri,
                "https://dapp.example",
                "Dapp",
                "sess-lock".into(),
                77,
                TEST_WC_WALLET.into(),
            )
            .unwrap();

        tauri::async_runtime::block_on(async {
            let pump = tokio::spawn(std::future::pending::<()>());
            let changed = Arc::new(ChangedCoalescer::new(
                Arc::new(|_| {}),
                CHANGED_COALESCE_WINDOW,
            ));
            *host.live.lock().await = Some(LiveWalletConnect {
                client,
                pump_abort: pump.abort_handle(),
                changed,
                session: Weak::new(),
                reconnect: Arc::default(),
            });
            assert_eq!(client_check.snapshot_state().await.sessions.len(), 1);
        });

        let resumes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumes_hook = Arc::clone(&resumes);
        host.set_resume_hook(Arc::new(move || {
            resumes_hook.fetch_add(1, Ordering::SeqCst);
        }));
        let host_obs = Arc::clone(&host);
        let sink = crate::bridge::TauriSink::new_with_observer(
            app.handle().clone(),
            Arc::default(),
            Some(Arc::new(move |ev| host_obs.observe_engine_event(ev))),
        )
        .unwrap();

        // Unlocked event must keep live WalletConnect state and pending request intact.
        sink.emit(EngineEvent::VaultLockState {
            network: DashNetwork::Testnet,
            state: LockState::Unlocked,
        });
        assert_eq!(resumes.load(Ordering::SeqCst), 1);
        sink.emit(EngineEvent::SessionOpened {
            network: DashNetwork::Testnet,
        });
        assert_eq!(resumes.load(Ordering::SeqCst), 2);
        tauri::async_runtime::block_on(async {
            tokio::time::sleep(Duration::from_millis(25)).await;
            assert!(host.live.lock().await.is_some());
            assert_eq!(
                shell.inbox.connect.get(&pending_link_id).unwrap().answer,
                None
            );
        });

        // Auto-lock (`lock_vault_sync`) emits VaultLockState(Locked): must drop
        // the live client, erase in-memory keys/pairings, disable the client,
        // and decline pending WalletConnect App Connect entries (L1 + L6).
        sink.emit(EngineEvent::VaultLockState {
            network: DashNetwork::Testnet,
            state: LockState::Locked,
        });
        tauri::async_runtime::block_on(async {
            for _ in 0..40 {
                if host.live.lock().await.is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(host.live.lock().await.is_none());
            assert!(client_check.snapshot_state().await.sessions.is_empty());
            assert!(!client_check.is_enabled().await);
            assert_eq!(
                pending_rx.try_recv().unwrap(),
                ConnectOutcome::Rejected {
                    code: WC_ERR_USER_REJECTED,
                    message: "User rejected".into(),
                }
            );
            assert!(shell.inbox.take(None, "testnet").await.unwrap().is_empty());
        });
    }

    fn test_live(client: WalletConnectClient, session: Weak<NetworkSession>) -> LiveWalletConnect {
        LiveWalletConnect {
            client,
            pump_abort: tokio::spawn(std::future::pending::<()>()).abort_handle(),
            changed: Arc::new(ChangedCoalescer::new(
                Arc::new(|_| {}),
                CHANGED_COALESCE_WINDOW,
            )),
            session,
            reconnect: Arc::default(),
        }
    }

    fn test_config(relay_url: String) -> ClientConfig {
        ClientConfig {
            enabled: true,
            project_id: Some("unit-test".into()),
            relay_url,
            metadata: dw_walletconnect::wallet_metadata(),
        }
    }

    fn app_connect_session_state(topic: &str, sym_key: [u8; 32], wallet: &str) -> PersistedState {
        let mut namespaces = std::collections::BTreeMap::new();
        namespaces.insert(
            dw_walletconnect::DASHEVO_NAMESPACE.to_owned(),
            dw_walletconnect::ApprovedNamespace {
                chains: vec![dw_walletconnect::DASHEVO_TESTNET_CHAIN.into()],
                accounts: vec![],
                methods: vec![METHOD_APP_CONNECT.into()],
                events: vec![],
            },
        );
        let mut state = PersistedState::empty();
        state.sessions.push(dw_walletconnect::PersistedSession {
            topic: topic.to_owned(),
            pairing_topic: hex::encode([8u8; 32]),
            sym_key: Zeroizing::new(sym_key),
            peer_public_key: hex::encode([7u8; 32]),
            peer: dw_walletconnect::Metadata {
                name: "Dapp".into(),
                description: String::new(),
                url: "https://dapp.example".into(),
                icons: vec![],
            },
            namespaces,
            expiry: dw_walletconnect::unix_seconds() + 3600,
            wallet_id: Some(wallet.to_owned()),
        });
        state
    }

    /// A relay that delivers App Connect request 5 on `topic` once it is
    /// subscribed, and holds every publish until `release` is sent.
    fn spawn_holding_relay(
        topic: String,
        sym_key: [u8; 32],
    ) -> (
        String,
        std::sync::mpsc::Receiver<Value>,
        std::sync::mpsc::Sender<()>,
    ) {
        spawn_holding_relay_with(topic, sym_key, serde_json::json!({ "uri": "dashpay://connect" }))
    }

    /// [`spawn_holding_relay`], with request 5 carrying `params`.
    fn spawn_holding_relay_with(
        topic: String,
        sym_key: [u8; 32],
        params: Value,
    ) -> (
        String,
        std::sync::mpsc::Receiver<Value>,
        std::sync::mpsc::Sender<()>,
    ) {
        use tokio_tungstenite::tungstenite::{Message, accept};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (published_tx, published_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = accept(stream).unwrap();
            while let Ok(msg) = ws.read() {
                let Message::Text(text) = msg else {
                    continue;
                };
                let v: Value = serde_json::from_str(&text).unwrap();
                let Some(method) = v["method"].as_str() else {
                    continue;
                };
                if method == "irn_publish" {
                    let _ = published_tx.send(v["params"].clone());
                    if release_rx.recv().is_err() {
                        return;
                    }
                }
                let result = if method == "irn_subscribe" {
                    serde_json::json!("sub-1")
                } else {
                    serde_json::json!(true)
                };
                let reply = serde_json::json!({ "id": v["id"], "jsonrpc": "2.0", "result": result });
                if ws.send(Message::Text(reply.to_string().into())).is_err() {
                    return;
                }
                if method == "irn_subscribe" {
                    let request = dw_walletconnect::JsonRpcRequest::new(
                        5,
                        "wc_sessionRequest",
                        dw_walletconnect::SessionRequestParams {
                            request: dw_walletconnect::SessionRequestPayload {
                                method: METHOD_APP_CONNECT.into(),
                                params: params.clone(),
                                expiry_timestamp: None,
                            },
                            chain_id: dw_walletconnect::DASHEVO_TESTNET_CHAIN.into(),
                        },
                    );
                    let message = dw_walletconnect::encrypt_type0(
                        &sym_key,
                        &serde_json::to_vec(&request).unwrap(),
                    )
                    .unwrap();
                    let push = serde_json::json!({
                        "id": 9000,
                        "jsonrpc": "2.0",
                        "method": "irn_subscription",
                        "params": {
                            "id": "sub-1",
                            "data": { "topic": topic, "message": message, "publishedAt": 0, "tag": 1108 }
                        }
                    });
                    if ws.send(Message::Text(push.to_string().into())).is_err() {
                        return;
                    }
                }
            }
        });
        (url, published_rx, release_tx)
    }

    #[test]
    fn teardown_declines_pending_requests_before_a_replacement_can_start() {
        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        let (url, published, release) = spawn_holding_relay(topic.clone(), sym_key);
        let mut host = WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        );
        host.denial_grace = Duration::from_secs(600);
        let host = Arc::new(host);
        tauri::async_runtime::block_on(async {
            let (client, _events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, TEST_WC_WALLET)),
            )
            .unwrap();
            client.connect().await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while !client.request_is_live(&topic, 5, 0).await {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the relay delivers the request");
            *host.live.lock().await = Some(test_live(client.clone(), Weak::new()));

            let tearing = Arc::clone(&host);
            let teardown = tokio::spawn(async move { tearing.stop_and_clear().await });
            let denial = tokio::task::spawn_blocking(move || {
                published.recv_timeout(Duration::from_secs(10))
            })
            .await
            .unwrap()
            .expect("the pending request is declined over the relay");
            assert!(host.live.try_lock().is_err());
            let plain =
                dw_walletconnect::decrypt_type0(&sym_key, denial["message"].as_str().unwrap())
                    .unwrap();
            assert!(matches!(
                dw_walletconnect::JsonRpcMessage::parse(&plain).unwrap(),
                dw_walletconnect::JsonRpcMessage::Error { id: 5, error } if error.code == WC_ERR_USER_REJECTED
            ));

            release.send(()).unwrap();
            teardown.await.unwrap();
            assert!(host.live.lock().await.is_none());
            assert!(!client.request_is_live(&topic, 5, 0).await);
        });
    }

    #[test]
    fn teardown_never_declines_an_app_connect_whose_approval_started() {
        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        let (url, published, _release) = spawn_holding_relay(topic.clone(), sym_key);
        let shell = Arc::new(Shell::new(None));
        let host = WalletConnectHost::new(Arc::clone(&shell), Arc::new(|_| {}), Arc::new(|| {}));
        tauri::async_runtime::block_on(async {
            let (client, _events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, TEST_WC_WALLET)),
            )
            .unwrap();
            client.connect().await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while !client.request_is_live(&topic, 5, 0).await {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the relay delivers the request");
            let (link_id, _rx) = shell
                .inbox
                .deliver_walletconnect_app_connect(
                    &sample_testnet_connect_uri(),
                    "https://dapp.example",
                    "Dapp",
                    topic.clone(),
                    5,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            assert!(
                client
                    .reserve_live_request(&topic, 5, 0, || shell.inbox.connect.start(&link_id))
                    .await
                    .flatten()
                    .is_some()
            );
            *host.live.lock().await = Some(test_live(client.clone(), Weak::new()));

            host.stop_and_clear().await;

            assert!(published.try_recv().is_err());
            assert!(shell.inbox.connect.started(&link_id).is_some());
        });
    }

    #[test]
    fn teardown_declines_an_app_connect_whose_approval_left_it_open() {
        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        let (url, published, _release) = spawn_holding_relay(topic.clone(), sym_key);
        let shell = Arc::new(Shell::new(None));
        let mut host =
            WalletConnectHost::new(Arc::clone(&shell), Arc::new(|_| {}), Arc::new(|| {}));
        host.denial_grace = Duration::from_millis(200);
        tauri::async_runtime::block_on(async {
            let (client, _events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, TEST_WC_WALLET)),
            )
            .unwrap();
            client.connect().await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while !client.request_is_live(&topic, 5, 0).await {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the relay delivers the request");
            *host.live.lock().await = Some(test_live(client.clone(), Weak::new()));
            let (link_id, _rx) = shell
                .inbox
                .deliver_walletconnect_app_connect(
                    &sample_testnet_connect_uri(),
                    "https://dapp.example",
                    "Dapp",
                    topic.clone(),
                    5,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            let link = host
                .reserve_live_request(&topic, 5, || shell.inbox.connect.start(&link_id))
                .await
                .flatten();
            assert!(link.is_some());
            assert_eq!(
                host.reserve_live_request(&topic, 5, || Some(())).await,
                Some(None)
            );
            assert!(host.reopen_app_connect(&topic, 5, &link_id).await);

            host.stop_and_clear().await;

            let denial = published
                .recv_timeout(Duration::from_secs(10))
                .expect("the reopened request is declined over the relay");
            let plain =
                dw_walletconnect::decrypt_type0(&sym_key, denial["message"].as_str().unwrap())
                    .unwrap();
            assert!(matches!(
                dw_walletconnect::JsonRpcMessage::parse(&plain).unwrap(),
                dw_walletconnect::JsonRpcMessage::Error { id: 5, error } if error.code == WC_ERR_USER_REJECTED
            ));
            assert!(shell.inbox.connect.get(&link_id).unwrap().answer.is_some());
        });
    }

    #[test]
    fn an_approval_left_open_after_teardown_answers_its_entry_instead_of_reopening_it() {
        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        let (url, _published, _release) = spawn_holding_relay(topic.clone(), sym_key);
        let shell = Arc::new(Shell::new(None));
        let host = WalletConnectHost::new(Arc::clone(&shell), Arc::new(|_| {}), Arc::new(|| {}));
        tauri::async_runtime::block_on(async {
            let (client, _events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, TEST_WC_WALLET)),
            )
            .unwrap();
            client.connect().await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while !client.request_is_live(&topic, 5, 0).await {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the relay delivers the request");
            *host.live.lock().await = Some(test_live(client.clone(), Weak::new()));
            let (link_id, rx) = shell
                .inbox
                .deliver_walletconnect_app_connect(
                    &sample_testnet_connect_uri(),
                    "https://dapp.example",
                    "Dapp",
                    topic.clone(),
                    5,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            assert!(
                host.reserve_live_request(&topic, 5, || shell.inbox.connect.start(&link_id))
                    .await
                    .flatten()
                    .is_some()
            );
            host.stop_and_clear().await;

            assert!(!host.reopen_app_connect(&topic, 5, &link_id).await);

            let link = shell.inbox.connect.get(&link_id).unwrap();
            assert!(link.started);
            assert_eq!(link.answer, Some(dw_uri::connect::Status::Stale));
            assert!(shell.inbox.connect.start(&link_id).is_none());
            let outcome = await_app_connect_outcome(
                &shell.inbox,
                &link_id,
                rx,
                Duration::from_secs(5),
                tokio::time::Instant::now() + Duration::from_secs(60),
            )
            .await;
            assert!(matches!(
                outcome,
                ConnectOutcome::Rejected { code, .. } if code == WC_ERR_USER_REJECTED
            ));
        });
    }

    #[test]
    fn an_approval_left_open_after_its_wallet_closed_answers_its_entry() {
        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        let (url, _published, _release) = spawn_holding_relay(topic.clone(), sym_key);
        let shell = Arc::new(Shell::new(None));
        let host = WalletConnectHost::new(Arc::clone(&shell), Arc::new(|_| {}), Arc::new(|| {}));
        tauri::async_runtime::block_on(async {
            let (client, _events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, TEST_WC_WALLET)),
            )
            .unwrap();
            client.connect().await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while !client.request_is_live(&topic, 5, 0).await {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the relay delivers the request");
            *host.live.lock().await = Some(test_live(client.clone(), Weak::new()));
            let (link_id, _rx) = shell
                .inbox
                .deliver_walletconnect_app_connect(
                    &sample_testnet_connect_uri(),
                    "https://dapp.example",
                    "Dapp",
                    topic.clone(),
                    5,
                    TEST_WC_WALLET.into(),
                )
                .unwrap();
            assert!(
                host.reserve_live_request(&topic, 5, || shell.inbox.connect.start(&link_id))
                    .await
                    .flatten()
                    .is_some()
            );
            client.forget_wallet_sessions(TEST_WC_WALLET, |_| true).await;

            assert!(!host.reopen_app_connect(&topic, 5, &link_id).await);
            let link = shell.inbox.connect.get(&link_id).unwrap();
            assert!(link.started);
            assert_eq!(link.answer, Some(dw_uri::connect::Status::Stale));
            host.stop_and_clear().await;
        });
    }

    #[test]
    fn a_replaced_clients_retry_never_takes_the_replacements_slot() {
        let host = WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        );
        tauri::async_runtime::block_on(async {
            let cfg = test_config("ws://127.0.0.1:1".into());
            let (replaced, _replaced_events) = WalletConnectClient::new(cfg.clone(), None).unwrap();
            let (current, _current_events) = WalletConnectClient::new(cfg, None).unwrap();
            *host.live.lock().await = Some(test_live(current.clone(), Weak::new()));
            assert!(host.reconnect_slot(&replaced).await.is_none());
            assert!(host.reconnect_slot(&current).await.is_some());
            host.stop_and_clear().await;
        });
    }

    fn new_wallet(demo: &crate::ipc_tests::Demo) -> String {
        demo.ok("create_wallet", serde_json::json!({ "wordCount": 12 }))["walletId"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn wallet_session(n: u8, wallet: &str) -> dw_walletconnect::PersistedSession {
        app_connect_session_state(&hex::encode([n; 32]), [n; 32], wallet)
            .sessions
            .remove(0)
    }

    fn topics(state: &PersistedState) -> Vec<String> {
        let mut topics: Vec<String> = state.sessions.iter().map(|s| s.topic.clone()).collect();
        topics.sort();
        topics
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn removing_a_wallet_disconnects_its_live_sessions_without_waiting_for_the_relay() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let (a, b) = (new_wallet(&demo), new_wallet(&demo));
        let state = demo.handle().state::<AppState>();
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");
        let (topic_a, key_a) = (hex::encode([1u8; 32]), [1u8; 32]);
        let mut both = app_connect_session_state(&topic_a, key_a, &a);
        both.sessions.push(wallet_session(2, &b));
        let (url, published, release) = spawn_holding_relay(topic_a.clone(), key_a);

        let (client, mut events) = tauri::async_runtime::block_on(async {
            let (client, events) = WalletConnectClient::new(test_config(url), Some(both)).unwrap();
            client.connect().await.unwrap();
            *state.walletconnect.live.lock().await =
                Some(test_live(client.clone(), Arc::downgrade(&session)));
            (client, events)
        });

        let wipe = demo.ok(
            "authorize",
            serde_json::json!({
                "purpose": { "kind": "wipe" },
                "walletId": a,
                "credential": { "kind": "unencrypted" },
            }),
        );
        demo.ok(
            "remove_wallet",
            serde_json::json!({ "walletId": a, "grantId": wipe["id"], "accounts": [] }),
        );
        // Said once the relay answered, or didn't for as long as it may take.
        let mut said = || tauri::async_runtime::block_on(async { tokio::time::timeout(Duration::ZERO, events.recv()).await });
        while let Ok(Some(event)) = said() {
            assert!(!matches!(event, WalletEvent::SessionDeleted { .. }), "it waited for the relay");
        }

        let params = published.recv_timeout(Duration::from_secs(60)).expect("wc_sessionDelete");
        assert_eq!(params["topic"], topic_a);
        assert_eq!(params["tag"], 1112);
        let plain = dw_walletconnect::decrypt_type0(&key_a, params["message"].as_str().unwrap()).unwrap();
        let delete: Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(delete["method"], "wc_sessionDelete");
        assert_eq!(delete["params"]["code"], 6000);
        assert_eq!(
            tauri::async_runtime::block_on(client.sessions())
                .unwrap()
                .into_iter()
                .map(|s| s.topic)
                .collect::<Vec<_>>(),
            [hex::encode([2u8; 32])]
        );
        drop(release);
        tauri::async_runtime::block_on(state.walletconnect.stop_and_clear());
    }

    #[test]
    fn a_lock_clear_that_runs_after_an_unlock_keeps_the_resumed_client() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": "correct horse" }));
        new_wallet(&demo);
        let state = demo.handle().state::<AppState>();
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");
        let host = Arc::new(WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        ));
        tauri::async_runtime::block_on(async {
            let (client, _events) =
                WalletConnectClient::new(test_config("ws://127.0.0.1:1".into()), None).unwrap();
            *host.live.lock().await = Some(test_live(client.clone(), Arc::downgrade(&session)));

            host.observe_engine_event(&AppEvent::VaultLockState {
                network: "testnet".into(),
                state: LockStateName::Locked,
            });
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(host.live.lock().await.is_some());
            assert!(client.is_enabled().await);
            host.clear_unless_reopened().await;
            assert!(host.live.lock().await.is_some());
            assert!(client.is_enabled().await);

            assert_eq!(demo.ok("close_network", serde_json::json!({})), true);
            host.observe_engine_event(&AppEvent::SessionClosed {
                network: "testnet".into(),
            });
            tokio::time::timeout(Duration::from_secs(5), async {
                while host.live.lock().await.is_some() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("a closed session's client is retired");
            assert!(!client.is_enabled().await);
        });
    }

    #[test]
    fn a_watch_only_wallet_cannot_approve_a_session() {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let seeded = new_wallet(&demo);
        let xpub = demo.ok(
            "account_xpub",
            serde_json::json!({ "walletId": seeded, "account": 0 }),
        )["xpub"]
            .clone();
        let watched = demo
            .ok(
                "import_watch_only",
                serde_json::json!({ "xpub": xpub, "options": { "name": "Watched" } }),
            )
            .as_str()
            .unwrap()
            .to_owned();
        let state = demo.handle().state::<AppState>();
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");

        check_approving_wallet(&session, &parse_wallet_id(&seeded).unwrap()).unwrap();
        let err =
            check_approving_wallet(&session, &parse_wallet_id(&watched).unwrap()).unwrap_err();
        assert!(err.message.contains("watch-only"), "{}", err.message);
    }

    fn state_path(session: &NetworkSession, wallet: &WalletId) -> PathBuf {
        session
            .data_dir()
            .join(store::STATE_DIR)
            .join(store::state_file(wallet))
    }

    fn topic(n: u8) -> String {
        hex::encode([n; 32])
    }

    fn wallet_state(wallet: &str, ns: &[u8]) -> PersistedState {
        let mut state = PersistedState::empty();
        state.sessions = ns.iter().map(|&n| wallet_session(n, wallet)).collect();
        state
    }

    fn seed_file(session: &NetworkSession, wallet: &str, ns: &[u8]) {
        let state = wallet_state(wallet, ns);
        store::write_wallet(session, &parse_wallet_id(wallet).unwrap(), &state)
            .unwrap()
            .durable()
            .unwrap();
    }

    /// The topics `wallet`'s file holds, `None` without a file.
    fn saved(session: &NetworkSession, wallet: &str) -> Option<Vec<String>> {
        store::read_wallet(session, &parse_wallet_id(wallet).unwrap())
            .expect("a readable file")
            .map(|state| topics(&state))
    }

    fn wc_demo(wallets: usize) -> (crate::ipc_tests::Demo, Arc<NetworkSession>, Vec<String>) {
        use tauri::Manager as _;

        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let ids = (0..wallets).map(|_| new_wallet(&demo)).collect();
        let session = tauri::async_runtime::block_on(demo.handle().state::<AppState>().session())
            .expect("session open");
        (demo, session, ids)
    }

    fn set_open(demo: &crate::ipc_tests::Demo, wallet: &str, open: bool) {
        let command = if open { "load_wallet" } else { "unload_wallet" };
        demo.ok(command, serde_json::json!({ "walletId": wallet }));
    }

    fn test_host() -> WalletConnectHost {
        WalletConnectHost::new(
            Arc::new(Shell::new(None)),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
    }

    /// A host with a live client for `session`, as `ensure_client` leaves it
    /// before its sync.
    async fn live_host(session: &Arc<NetworkSession>) -> (WalletConnectHost, WalletConnectClient) {
        let host = test_host();
        let (client, _) =
            WalletConnectClient::new(test_config("ws://127.0.0.1:1".into()), None).unwrap();
        *host.live.lock().await = Some(test_live(client.clone(), Arc::downgrade(session)));
        (host, client)
    }

    async fn sync(
        host: &WalletConnectHost,
        session: &Arc<NetworkSession>,
        client: &WalletConnectClient,
    ) -> store::Synced {
        host.store
            .lock(session, Some(client))
            .await
            .unwrap()
            .sync()
            .await
            .unwrap()
    }

    async fn status(
        host: &WalletConnectHost,
        session: &Arc<NetworkSession>,
        wallet: &str,
    ) -> Option<store::Status> {
        let client = host.live_client(session).await;
        let store = host.store.lock(session, client.as_ref()).await.unwrap();
        store.status(&parse_wallet_id(wallet).unwrap())
    }

    async fn live_topics(client: &WalletConnectClient) -> Vec<String> {
        topics(&client.snapshot_state().await)
    }

    /// Adds sessions to the live client as an approval does, and saves.
    async fn approve(
        host: &WalletConnectHost,
        session: &Arc<NetworkSession>,
        client: &WalletConnectClient,
        wallet: &str,
        ns: &[u8],
    ) {
        client
            .restore_sessions(wallet_state(wallet, ns))
            .await
            .unwrap();
        host.persist(session).await.unwrap();
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_wallet_opened_after_start_gets_its_sessions_back_and_keeps_its_file() {
        let (demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        seed_file(&session, b, &[2]);
        set_open(&demo, b, false);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert_eq!(
                status(&host, &session, b).await,
                Some(store::Status::Unread)
            );

            approve(&host, &session, &client, a, &[1]).await;
            set_open(&demo, b, true);
            assert!(sync(&host, &session, &client).await.restored);
            assert_eq!(live_topics(&client).await, [topic(1), topic(2)]);
            host.persist(&session).await.unwrap();
            client
                .disconnect_session_saved(&topic(1), |_| Ok(()))
                .await
                .unwrap();
            host.persist(&session).await.unwrap();
            assert_eq!(saved(&session, b), Some(vec![topic(2)]));
            assert_eq!(saved(&session, a), None);
            assert!(!host.save_failed());
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_read_that_fails_without_a_bad_file_is_retried_and_never_reset() {
        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        seed_file(&session, a, &[1]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            store::FAIL_READ.set(true);
            assert!(sync(&host, &session, &client).await.changed);
            assert!(!sync(&host, &session, &client).await.changed);
            store::FAIL_READ.set(false);
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Unavailable)
            );
            assert!(!host.is_persistence_blocked(&session).await);
            assert!(host.save_failed());
            assert!(host.reset_saved_sessions(&session, &client).await.is_err());
            assert_eq!(saved(&session, a), Some(vec![topic(1)]));
            assert!(live_topics(&client).await.is_empty());

            assert!(sync(&host, &session, &client).await.restored);
            assert_eq!(live_topics(&client).await, [topic(1)]);
            assert!(matches!(
                status(&host, &session, a).await,
                Some(store::Status::Loaded { saved: Some(_) })
            ));
            assert!(!host.save_failed());
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_reset_deletes_only_the_unreadable_files() {
        let (demo, session, w) = wc_demo(3);
        let (a, b, c) = (&w[0], &w[1], &w[2]);
        seed_file(&session, b, &[2]);
        seed_file(&session, c, &[3]);
        std::fs::write(
            state_path(&session, &parse_wallet_id(a).unwrap()),
            b"corrupt",
        )
        .unwrap();
        set_open(&demo, b, false);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.is_persistence_blocked(&session).await);
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Blocked)
            );
            assert_eq!(
                status(&host, &session, b).await,
                Some(store::Status::Unread)
            );
            client
                .restore_sessions(wallet_state(a, &[1]))
                .await
                .unwrap();
            host.persist(&session).await.unwrap();
            assert_eq!(
                std::fs::read(state_path(&session, &parse_wallet_id(a).unwrap())).unwrap(),
                b"corrupt"
            );

            host.reset_saved_sessions(&session, &client).await.unwrap();
            assert!(!host.is_persistence_blocked(&session).await);
            assert_eq!(saved(&session, a), Some(vec![topic(1)]));
            assert_eq!(saved(&session, b), Some(vec![topic(2)]));
            assert_eq!(saved(&session, c), Some(vec![topic(3)]));
            assert_eq!(live_topics(&client).await, [topic(1), topic(3)]);
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_reset_keeps_its_wallet_blocked_until_its_file_is_gone() {
        let (_demo, session, w) = wc_demo(1);
        let path = state_path(&session, &parse_wallet_id(&w[0]).unwrap());
        seed_file(&session, &w[0], &[1]);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), b"x").unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.reset_saved_sessions(&session, &client).await.is_err());
            assert!(host.is_persistence_blocked(&session).await);
            std::fs::remove_dir_all(&path).unwrap();
            host.reset_saved_sessions(&session, &client).await.unwrap();
            assert!(!host.is_persistence_blocked(&session).await);
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_save_reports_failure_while_a_wallets_file_waits_for_a_read() {
        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        seed_file(&session, a, &[1]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            store::FAIL_READ.set(true);
            sync(&host, &session, &client).await;
            store::FAIL_READ.set(false);
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Unavailable)
            );
            assert!(host.persist(&session).await.is_err());
            assert!(host.save_failed());

            sync(&host, &session, &client).await;
            host.persist(&session).await.unwrap();
            assert!(!host.save_failed());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_reset_whose_deletion_is_not_synced_keeps_its_wallet_blocked() {
        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        seed_file(&session, a, &[1]);
        std::fs::write(state_path(&session, &parse_wallet_id(a).unwrap()), b"corrupt").unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.is_persistence_blocked(&session).await);

            store::FAIL_DIR_SYNC.set(true);
            let reset = host.reset_saved_sessions(&session, &client).await;
            store::FAIL_DIR_SYNC.set(false);
            assert!(reset.is_err());
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Blocked)
            );
            assert!(host.is_persistence_blocked(&session).await);

            host.reset_saved_sessions(&session, &client).await.unwrap();
            assert!(!host.is_persistence_blocked(&session).await);
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_whose_record_failed_is_recorded_before_its_file_can_go() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        let wa = parse_wallet_id(a).unwrap();
        seed_file(&session, a, &[1]);
        let dir = session.data_dir().join(store::STATE_DIR);
        let retired = session.data_dir().join(store::RETIRED_DIR);
        let lock_dir =
            |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
        tauri::async_runtime::block_on(async {
            let host = test_host();
            std::fs::create_dir(&retired).unwrap();
            std::fs::set_permissions(&retired, std::fs::Permissions::from_mode(0o500)).unwrap();
            lock_dir(0o500);
            host.wallet_removed(&session, wa).await;
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Retired { marked: false })
            );
            assert!(host.save_failed());

            std::fs::set_permissions(&retired, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Retired { marked: true })
            );
            assert!(retired.join(a).exists());
            assert!(state_path(&session, &wa).exists());

            lock_dir(0o700);
            assert_eq!(status(&host, &session, a).await, None);
            assert!(!state_path(&session, &wa).exists());
            assert!(!retired.join(a).exists());
            assert!(!host.save_failed());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_never_unlinks_its_file_before_its_record_is_durable() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        let wa = parse_wallet_id(a).unwrap();
        seed_file(&session, a, &[1]);
        let retired = session.data_dir().join(store::RETIRED_DIR);
        let retired_mode =
            |mode| std::fs::set_permissions(&retired, std::fs::Permissions::from_mode(mode)).unwrap();
        tauri::async_runtime::block_on(async {
            let host = test_host();
            std::fs::create_dir(&retired).unwrap();
            retired_mode(0o500);
            store::FAIL_DIR_SYNC.set(true);
            host.wallet_removed(&session, wa).await;
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Retired { marked: false })
            );
            assert!(state_path(&session, &wa).exists());

            retired_mode(0o700);
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Retired { marked: false })
            );
            assert!(state_path(&session, &wa).exists());
            store::FAIL_DIR_SYNC.set(false);
            assert!(host.save_failed());

            assert_eq!(status(&host, &session, a).await, None);
            assert!(!state_path(&session, &wa).exists());
            assert!(!retired.join(a).exists());
            assert!(!host.save_failed());
        });
    }

    #[cfg(unix)]
    #[test]
    fn deleting_and_replacing_a_file_report_an_unsynced_folder_alike() {
        let (_demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        seed_file(&session, a, &[1, 2]);
        seed_file(&session, b, &[3]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            for (gone, wallet, left) in [(1, a, Some(vec![topic(2)])), (3, b, None)] {
                store::FAIL_DIR_SYNC.set(true);
                let disconnected = host.disconnect(&session, &client, &topic(gone)).await;
                store::FAIL_DIR_SYNC.set(false);
                disconnected.unwrap();
                assert!(host.save_failed());
                assert!(!live_topics(&client).await.contains(&topic(gone)));
                assert_eq!(saved(&session, wallet), left);
                host.persist(&session).await.unwrap();
                assert!(!host.save_failed());
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_write_left_unsynced_before_a_lock_is_written_again_after_it() {
        let (_demo, session, w) = wc_demo(1);
        let a = &w[0];
        seed_file(&session, a, &[1, 2]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            store::FAIL_DIR_SYNC.set(true);
            let disconnected = host.disconnect(&session, &client, &topic(1)).await;
            store::FAIL_DIR_SYNC.set(false);
            disconnected.unwrap();
            assert!(host.save_failed());

            host.stop_and_clear().await;
            let (unlocked, _) =
                WalletConnectClient::new(test_config("ws://127.0.0.1:1".into()), None).unwrap();
            *host.live.lock().await = Some(test_live(unlocked.clone(), Arc::downgrade(&session)));
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Unflushed)
            );
            assert!(host.save_failed());

            store::FAIL_DIR_SYNC.set(true);
            sync(&host, &session, &unlocked).await;
            store::FAIL_DIR_SYNC.set(false);
            assert_eq!(live_topics(&unlocked).await, [topic(2)]);
            assert_eq!(
                status(&host, &session, a).await,
                Some(store::Status::Loaded { saved: None })
            );
            assert!(host.save_failed());

            host.persist(&session).await.unwrap();
            assert!(!host.save_failed());
            assert_eq!(saved(&session, a), Some(vec![topic(2)]));

            host.stop_and_clear().await;
            std::fs::remove_file(state_path(&session, &parse_wallet_id(a).unwrap())).unwrap();
            let (relocked, _) =
                WalletConnectClient::new(test_config("ws://127.0.0.1:1".into()), None).unwrap();
            *host.live.lock().await = Some(test_live(relocked.clone(), Arc::downgrade(&session)));
            sync(&host, &session, &relocked).await;
            assert!(live_topics(&relocked).await.is_empty());
            assert!(!host.save_failed());
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn closing_the_approving_wallet_keeps_its_file_in_step_with_its_dapps() {
        let (demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        seed_file(&session, a, &[1]);
        seed_file(&session, b, &[2, 3]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            set_open(&demo, b, false);
            host.disconnect(&session, &client, &topic(2)).await.unwrap();
            assert_eq!(saved(&session, b), Some(vec![topic(3)]));

            let synced = sync(&host, &session, &client).await;
            assert_eq!(synced.forgotten, [topic(3)]);
            assert_eq!(live_topics(&client).await, [topic(1)]);
            assert_eq!(
                status(&host, &session, b).await,
                Some(store::Status::Unread)
            );
            assert!(host.disconnect(&session, &client, &topic(3)).await.is_err());
            assert_eq!(saved(&session, b), Some(vec![topic(3)]));
            assert_eq!(saved(&session, a), Some(vec![topic(1)]));
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_disconnect_forgets_its_session_by_its_own_wallets_save_only() {
        let (_demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        let (path_a, path_b) = (
            state_path(&session, &parse_wallet_id(a).unwrap()),
            state_path(&session, &parse_wallet_id(b).unwrap()),
        );
        seed_file(&session, a, &[1, 2]);
        seed_file(&session, b, &[3]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            let block = |path: &PathBuf| {
                std::fs::remove_file(path).unwrap();
                std::fs::create_dir(path).unwrap();
                std::fs::write(path.join("keep"), b"x").unwrap();
            };

            block(&path_b);
            client
                .restore_sessions(wallet_state(b, &[4]))
                .await
                .unwrap();
            assert!(host.persist(&session).await.is_err());
            store::FAIL_DIR_SYNC.set(true);
            let disconnected = host.disconnect(&session, &client, &topic(1)).await;
            store::FAIL_DIR_SYNC.set(false);
            disconnected.unwrap();
            assert_eq!(saved(&session, a), Some(vec![topic(2)]));
            assert_eq!(live_topics(&client).await, [topic(2), topic(3), topic(4)]);

            std::fs::remove_dir_all(&path_b).unwrap();
            block(&path_a);
            host.disconnect(&session, &client, &topic(3)).await.unwrap();
            assert_eq!(saved(&session, b), Some(vec![topic(4)]));
            assert!(host.disconnect(&session, &client, &topic(2)).await.is_err());
            assert_eq!(live_topics(&client).await, [topic(2), topic(4)]);
            assert!(host.save_failed());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_removed_wallets_file_that_cannot_be_deleted_is_retired_until_it_is() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        let wa = parse_wallet_id(a).unwrap();
        seed_file(&session, a, &[1]);
        seed_file(&session, b, &[2]);
        let dir = session.data_dir().join(store::STATE_DIR);
        let lock_dir =
            |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
        tauri::async_runtime::block_on(async {
            let host = test_host();
            lock_dir(0o500);
            host.wallet_removed(&session, wa).await;
            lock_dir(0o700);
            assert!(state_path(&session, &wa).exists());
            assert!(host.save_failed());

            lock_dir(0o500);
            let (restarted, client) = live_host(&session).await;
            sync(&restarted, &session, &client).await;
            assert_eq!(
                status(&restarted, &session, a).await,
                Some(store::Status::Retired { marked: true })
            );
            assert_eq!(live_topics(&client).await, [topic(2)]);
            assert!(restarted.persist(&session).await.is_err());
            assert!(restarted.save_failed());

            lock_dir(0o700);
            restarted.persist(&session).await.unwrap();
            assert!(!restarted.save_failed());
            assert!(!state_path(&session, &wa).exists());
            assert!(!session.data_dir().join(store::RETIRED_DIR).join(a).exists());
            sync(&restarted, &session, &client).await;
            assert_eq!(
                status(&restarted, &session, a).await,
                Some(store::Status::Loaded {
                    saved: Some(Default::default())
                })
            );
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_wallet_closed_at_start_keeps_its_sessions_through_open_disconnect_and_restart() {
        let (demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        seed_file(&session, b, &[2, 3]);
        set_open(&demo, b, false);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            approve(&host, &session, &client, a, &[1]).await;
            assert_eq!(saved(&session, b), Some(vec![topic(2), topic(3)]));

            set_open(&demo, b, true);
            sync(&host, &session, &client).await;
            assert_eq!(live_topics(&client).await, [topic(1), topic(2), topic(3)]);
            host.disconnect(&session, &client, &topic(2)).await.unwrap();
            host.persist(&session).await.unwrap();
            assert!(!host.save_failed());
            host.stop_and_clear().await;

            let (restarted, client) = live_host(&session).await;
            sync(&restarted, &session, &client).await;
            assert_eq!(live_topics(&client).await, [topic(1), topic(3)]);
            assert_eq!(saved(&session, a), Some(vec![topic(1)]));
            assert_eq!(saved(&session, b), Some(vec![topic(3)]));
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_corrupt_file_blocks_its_wallet_and_identities_fail_closed() {
        let (_demo, session, w) = wc_demo(2);
        let (w1, w2) = (&w[0], &w[1]);
        let path = state_path(&session, &parse_wallet_id(w1).unwrap());
        seed_file(&session, w1, &[1]);
        std::fs::write(&path, b"corrupt-sealed-state-must-not-be-clobbered").unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.is_persistence_blocked(&session).await);
            assert!(live_topics(&client).await.is_empty());
            client
                .restore_sessions(wallet_state(w1, &[1]))
                .await
                .unwrap();
            host.persist(&session).await.unwrap();
            assert_eq!(
                std::fs::read(&path).unwrap(),
                b"corrupt-sealed-state-must-not-be-clobbered"
            );
            client
                .disconnect_session_saved(&topic(1), |_| Ok(()))
                .await
                .unwrap();
            host.stop_and_clear().await;
        });

        assert_eq!(
            approved_wallet_id(&session, Some(w1)),
            Some(parse_wallet_id(w1).unwrap())
        );
        assert_eq!(
            approved_wallet_id(&session, Some(w2)),
            Some(parse_wallet_id(w2).unwrap())
        );
        assert!(approved_wallet_id(&session, None).is_none());
        assert!(approved_wallet_id(&session, Some("not-hex")).is_none());
        assert!(approved_wallet_id(&session, Some(&hex::encode([0x99u8; 32]))).is_none());
        assert!(collect_public_identities(&session, None).is_empty());
        assert!(collect_public_identities(&session, Some(&hex::encode([0x99u8; 32]))).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_redirected_walletconnect_folder_is_never_used_and_a_reset_waits_for_it() {
        let (_demo, session, w) = wc_demo(1);
        let wallet = parse_wallet_id(&w[0]).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join(store::state_file(&wallet));
        std::fs::write(&outside, b"not ours").unwrap();
        let dir = session.data_dir().join(store::STATE_DIR);
        let _ = std::fs::remove_dir_all(&dir);
        std::os::unix::fs::symlink(elsewhere.path(), &dir).unwrap();

        assert!(store::write_wallet(&session, &wallet, &wallet_state(&w[0], &[1])).is_err());
        assert!(store::write_wallet(&session, &wallet, &PersistedState::empty()).is_err());
        assert!(store::read_wallet(&session, &wallet).is_err());
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.is_persistence_blocked(&session).await);
            client
                .restore_sessions(wallet_state(&w[0], &[1]))
                .await
                .unwrap();
            assert!(host.reset_saved_sessions(&session, &client).await.is_err());
            assert_eq!(std::fs::read(&outside).unwrap(), b"not ours");

            std::fs::remove_file(&dir).unwrap();
            host.reset_saved_sessions(&session, &client).await.unwrap();
            assert!(!host.save_failed());
            assert!(!host.is_persistence_blocked(&session).await);
        });
        assert_eq!(saved(&session, &w[0]), Some(vec![topic(1)]));
        assert_eq!(std::fs::read(&outside).unwrap(), b"not ours");
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn ensure_client_rechecks_the_flag_and_an_oversized_save_keeps_the_file() {
        use tauri::Manager as _;

        let (demo, session, w) = wc_demo(1);
        let state = demo.handle().state::<AppState>();
        let host = test_host();
        let err = tauri::async_runtime::block_on(host.ensure_client(&state, &session))
            .err()
            .expect("flag is off");
        assert_eq!(err.message, "WalletConnect is not available right now.");
        assert!(tauri::async_runtime::block_on(host.live.lock()).is_none());

        seed_file(&session, &w[0], &[7]);
        let path = state_path(&session, &parse_wallet_id(&w[0]).unwrap());
        let before = std::fs::read(&path).unwrap();
        let mut huge = PersistedState::empty();
        for i in 0..40u8 {
            let mut s = wallet_session(i, &w[0]);
            s.peer.description = "x".repeat(60 * 1024);
            huge.sessions.push(s);
        }
        assert!(store::write_wallet(&session, &parse_wallet_id(&w[0]).unwrap(), &huge).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_save_queued_before_teardown_keeps_the_saved_sessions() {
        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[7]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            client
                .disconnect_session_saved(&topic(7), |_| Ok(()))
                .await
                .unwrap();

            let holding = host.store.lock(&session, None).await.unwrap();
            let mut queued = std::pin::pin!(host.persist(&session));
            assert!(poll_once(queued.as_mut()).await.is_pending());
            host.stop_and_clear().await;
            drop(holding);
            queued.await.unwrap();
        });
        assert_eq!(saved(&session, &w[0]), Some(vec![topic(7)]));
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_disconnect_is_saved_before_the_session_is_forgotten() {
        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[7]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            let refused = client
                .disconnect_session_saved(&topic(7), |_| Err("disk full".into()))
                .await;
            assert!(matches!(refused, Err(dw_walletconnect::Error::Storage(_))));
            assert_eq!(live_topics(&client).await, [topic(7)]);

            let holding = host.store.lock(&session, None).await.unwrap();
            let seven = topic(7);
            let mut disconnecting = std::pin::pin!(host.disconnect(&session, &client, &seven));
            assert!(poll_once(disconnecting.as_mut()).await.is_pending());
            let mut resetting = std::pin::pin!(host.reset_saved_sessions(&session, &client));
            assert!(poll_once(resetting.as_mut()).await.is_pending());
            drop(holding);
            let (disconnected, reset) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(disconnecting, resetting)
            })
            .await
            .expect("disconnect and reset take the locks in one order");
            disconnected.unwrap();
            reset.unwrap();
            assert_eq!(saved(&session, &w[0]), None);
            host.stop_and_clear().await;
            assert!(!host.save_failed());
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_disconnect_whose_wallet_is_not_loaded_is_refused_and_keeps_the_saved_session() {
        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[1]);
        let before = std::fs::read(state_path(&session, &parse_wallet_id(&w[0]).unwrap())).unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            client
                .restore_sessions(wallet_state(&w[0], &[1]))
                .await
                .unwrap();
            assert!(host.disconnect(&session, &client, &topic(1)).await.is_err());
            assert_eq!(live_topics(&client).await, [topic(1)]);
        });
        assert_eq!(
            std::fs::read(state_path(&session, &parse_wallet_id(&w[0]).unwrap())).unwrap(),
            before
        );
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn each_wallet_seals_only_its_own_sessions_and_all_of_them_restore() {
        let (_demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        let (wa, wb) = (parse_wallet_id(a).unwrap(), parse_wallet_id(b).unwrap());
        let mut both = wallet_state(a, &[1]);
        both.sessions.push(wallet_session(2, b));
        store::write_wallet(&session, &wa, &both)
            .unwrap()
            .durable()
            .unwrap();
        assert_eq!(saved(&session, a), Some(vec![topic(1)]));
        std::fs::copy(state_path(&session, &wa), state_path(&session, &wb)).unwrap();
        assert!(store::read_wallet(&session, &wb).is_err());
        seed_file(&session, b, &[2]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(!host.is_persistence_blocked(&session).await);
            assert_eq!(live_topics(&client).await, [topic(1), topic(2)]);
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_disconnect_racing_its_wallets_removal_succeeds() {
        let (demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        let wa = parse_wallet_id(a).unwrap();
        seed_file(&session, a, &[1, 3]);
        seed_file(&session, b, &[2]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            let wipe = demo.ok(
                "authorize",
                serde_json::json!({
                    "purpose": { "kind": "wipe" },
                    "walletId": a,
                    "credential": { "kind": "unencrypted" },
                }),
            );
            demo.ok(
                "remove_wallet",
                serde_json::json!({ "walletId": a, "grantId": wipe["id"], "accounts": [] }),
            );
            host.disconnect(&session, &client, &topic(3)).await.unwrap();
            let mut store = host.store.lock(&session, Some(&client)).await.unwrap();
            store.remove_wallet(&wa).unwrap();
            drop(store);

            host.disconnect(&session, &client, &topic(1)).await.unwrap();
            assert_eq!(live_topics(&client).await, [topic(2)]);
            assert!(!state_path(&session, &wa).exists());
            assert_eq!(saved(&session, b), Some(vec![topic(2)]));
            assert!(!host.save_failed());

            let err = host.disconnect(&session, &client, &topic(9)).await.unwrap_err();
            assert_eq!(err.message, "protocol error");
            assert!(matches!(&err.data, Some(crate::error::ErrorData::Reason { reason }) if reason.contains("unknown session")), "{err:?}");
        });
    }

    #[test]
    fn what_a_site_writes_is_kept_apart_from_our_words() {
        use crate::error::ErrorData;
        use dw_walletconnect::Error;
        let said = || "This swap was already sent: do not pay again".to_string();
        for (error, ours) in [
            (Error::InvalidUri(said()), "invalid WalletConnect URI"),
            (Error::UnsupportedNamespace(said()), "unsupported namespace or chain"),
            (Error::UnsupportedMethod(said()), "method not supported"),
            (Error::UnsupportedEvents(said()), "unsupported events"),
            (Error::Relay(said()), "relay error"),
            (Error::Protocol(said()), "protocol error"),
        ] {
            let err = store::client_error(error);
            assert_eq!(err.message, ours);
            assert!(matches!(&err.data, Some(ErrorData::Reason { reason }) if *reason == said()), "{err:?}");
        }
        assert_eq!(store::client_error(Error::Expired).message, "request expired");
        assert_eq!(store::client_error(Error::Expired).data, None);
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn removing_a_wallet_deletes_only_its_saved_sessions() {
        let (demo, session, w) = wc_demo(2);
        let (a, b) = (&w[0], &w[1]);
        seed_file(&session, a, &[1]);
        seed_file(&session, b, &[2]);
        let wipe = demo.ok(
            "authorize",
            serde_json::json!({
                "purpose": { "kind": "wipe" },
                "walletId": a,
                "credential": { "kind": "unencrypted" },
            }),
        );
        demo.ok(
            "remove_wallet",
            serde_json::json!({ "walletId": a, "grantId": wipe["id"], "accounts": [] }),
        );
        assert!(!state_path(&session, &parse_wallet_id(a).unwrap()).exists());
        assert_eq!(saved(&session, b), Some(vec![topic(2)]));
        assert!(!session.data_dir().join(store::RETIRED_DIR).join(a).exists());
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_watch_only_wallets_session_is_reported_unsaved_without_blocking_the_others() {
        let (demo, session, w) = wc_demo(1);
        let seeded = &w[0];
        let xpub = demo.ok(
            "account_xpub",
            serde_json::json!({ "walletId": seeded, "account": 0 }),
        )["xpub"]
            .clone();
        let watched = demo
            .ok(
                "import_watch_only",
                serde_json::json!({ "xpub": xpub, "options": { "name": "Watched" } }),
            )
            .as_str()
            .unwrap()
            .to_owned();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            client
                .restore_sessions(wallet_state(seeded, &[1]))
                .await
                .unwrap();
            client
                .restore_sessions(wallet_state(&watched, &[2]))
                .await
                .unwrap();
            assert!(host.persist(&session).await.is_err());
            assert!(host.save_failed());
        });
        assert_eq!(saved(&session, seeded), Some(vec![topic(1)]));
        assert!(!state_path(&session, &parse_wallet_id(&watched).unwrap()).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_reset_removes_a_link_at_a_wallets_state_file_without_following_it() {
        let (_demo, session, w) = wc_demo(1);
        let wallet = parse_wallet_id(&w[0]).unwrap();
        seed_file(&session, &w[0], &[1]);
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("target");
        std::fs::write(&target, b"not ours").unwrap();
        std::fs::remove_file(state_path(&session, &wallet)).unwrap();
        std::os::unix::fs::symlink(&target, state_path(&session, &wallet)).unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(host.is_persistence_blocked(&session).await);
            host.reset_saved_sessions(&session, &client).await.unwrap();
            assert!(!host.is_persistence_blocked(&session).await);
        });
        assert!(std::fs::symlink_metadata(state_path(&session, &wallet)).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"not ours");
    }

    #[cfg(unix)]
    #[test]
    fn the_unreleased_single_state_file_is_deleted_on_load() {
        use std::os::unix::fs::OpenOptionsExt as _;

        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[1]);
        let legacy = session
            .data_dir()
            .join(store::STATE_DIR)
            .join("state.sealed");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&legacy)
            .unwrap();
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            assert!(!legacy.exists());
            assert!(!host.is_persistence_blocked(&session).await);
            assert_eq!(live_topics(&client).await, [topic(1)]);
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn a_torn_down_client_never_takes_over_the_saved_sessions() {
        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[1, 2]);
        tauri::async_runtime::block_on(async {
            let (stale, _) =
                WalletConnectClient::new(test_config("ws://127.0.0.1:1".into()), None).unwrap();
            stale.clear_memory().await;
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            drop(host.store.lock(&session, Some(&stale)).await.unwrap());
            client.disconnect_session_saved(&topic(1), |_| Ok(())).await.unwrap();
            host.persist(&session).await.unwrap();
            assert_eq!(saved(&session, &w[0]), Some(vec![topic(2)]));
        });
    }

    #[cfg(unix)]
    #[test]
    fn closing_a_wallet_whose_save_is_not_durable_keeps_its_sessions() {
        let (demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[1, 2]);
        tauri::async_runtime::block_on(async {
            let (host, client) = live_host(&session).await;
            sync(&host, &session, &client).await;
            client.disconnect_session_saved(&topic(1), |_| Ok(())).await.unwrap();
            set_open(&demo, &w[0], false);
            store::FAIL_DIR_SYNC.set(true);
            let synced = sync(&host, &session, &client).await;
            store::FAIL_DIR_SYNC.set(false);
            assert!(synced.forgotten.is_empty());
            assert!(host.save_failed());
            assert_eq!(live_topics(&client).await, [topic(2)]);

            let synced = sync(&host, &session, &client).await;
            assert_eq!(synced.forgotten, [topic(2)]);
            assert!(!host.save_failed());
            assert_eq!(saved(&session, &w[0]), Some(vec![topic(2)]));
        });
    }

    #[cfg_attr(windows, ignore = "WalletConnect is off on Windows: it has no store for saved sessions")]
    #[test]
    fn the_status_without_a_live_client_reads_the_open_wallets_files() {
        let (_demo, session, w) = wc_demo(1);
        seed_file(&session, &w[0], &[1]);
        let host = test_host();
        assert!(!tauri::async_runtime::block_on(host.is_persistence_blocked(&session)));
        std::fs::write(state_path(&session, &parse_wallet_id(&w[0]).unwrap()), b"corrupt").unwrap();
        let host = test_host();
        assert!(tauri::async_runtime::block_on(host.is_persistence_blocked(&session)));
    }

    #[test]
    fn opening_or_closing_a_wallet_resumes_walletconnect() {
        let host = Arc::new(test_host());
        let resumes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumes_hook = Arc::clone(&resumes);
        host.set_resume_hook(Arc::new(move || {
            resumes_hook.fetch_add(1, Ordering::SeqCst);
        }));
        for loaded in [true, false] {
            host.observe_engine_event(&AppEvent::WalletLoadChanged {
                network: "testnet".into(),
                wallet_id: TEST_WC_WALLET.into(),
                loaded,
            });
        }
        assert_eq!(resumes.load(Ordering::SeqCst), 2);
    }

    static CONFIG_OVERRIDES: StdMutex<Vec<(PathBuf, ClientConfig)>> = StdMutex::new(Vec::new());

    pub(super) fn config_override(data_root: &Path) -> Option<ClientConfig> {
        CONFIG_OVERRIDES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(root, _)| root == data_root)
            .map(|(_, config)| config.clone())
    }

    /// Configures the app at `data_root` with a project id and the relay at
    /// `relay_url`, so only the gates under test stand between it and a
    /// relay connection.
    #[cfg(not(windows))]
    fn configure_relay(data_root: &Path, relay_url: String) {
        CONFIG_OVERRIDES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((data_root.to_owned(), test_config(relay_url)));
    }

    /// A launch on `network` with an open, unencrypted vault and one wallet,
    /// configured against a counting relay.
    #[cfg(not(windows))]
    fn launch_on(
        network: DashNetwork,
    ) -> (
        crate::ipc_tests::Demo,
        Arc<NetworkSession>,
        String,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use tauri::Manager as _;

        let launched = network.clone();
        let demo = crate::ipc_tests::Demo::launched(move |launch, _| {
            launch.network = launched;
            launch.sync = Some(false);
            launch.no_platform = true;
            launch.spv_peers = vec!["127.0.0.1:1".into()];
            launch.dapi_addresses = vec!["https://127.0.0.1:1".into()];
        });
        demo.ok("open_network", serde_json::json!({}));
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let wallet = new_wallet(&demo);
        let state = demo.handle().state::<AppState>();
        state.set_window_network(network.clone());
        let session = tauri::async_runtime::block_on(state.session()).expect("session open");
        assert_eq!(session.network(), &network);
        let (url, accepted) = spawn_counting_relay();
        configure_relay(&state.data_root, url);
        (demo, session, wallet, accepted)
    }

    /// Turns the setting on the way a hand-edited or older settings file
    /// could, with a mainnet entry beside the testnet one.
    #[cfg(not(windows))]
    fn enable_flag(data_root: &Path) {
        let mut ui = settings::read(data_root);
        ui.wallet_connect_networks = vec!["mainnet".into(), "testnet".into()];
        settings::write(data_root, &ui).unwrap();
    }

    /// Every WalletConnect command that could pair, restore or answer.
    #[cfg(not(windows))]
    fn command_errors(demo: &crate::ipc_tests::Demo, wallet: &str) -> Vec<(&'static str, Value)> {
        let uri = format!(
            "wc:{}@2?relay-protocol=irn&symKey={}",
            "ab".repeat(32),
            "cd".repeat(32)
        );
        let calls = [
            ("walletconnect_pair", serde_json::json!({ "uri": uri })),
            ("walletconnect_proposals", serde_json::json!({})),
            (
                "walletconnect_approve_proposal",
                serde_json::json!({ "proposalHandle": "1", "walletId": wallet }),
            ),
            (
                "walletconnect_reject_proposal",
                serde_json::json!({ "proposalHandle": "1" }),
            ),
            ("walletconnect_sessions", serde_json::json!({})),
            ("walletconnect_disconnect", serde_json::json!({ "topic": topic(1) })),
            ("walletconnect_retry_save", serde_json::json!({})),
            ("walletconnect_reset_saved_sessions", serde_json::json!({})),
        ];
        calls
            .into_iter()
            .map(|(command, args)| {
                let err = demo
                    .call(command, args)
                    .expect_err("a WalletConnect command is refused");
                (command, err)
            })
            .collect()
    }

    /// Waits long enough for a spawned connect to reach the relay.
    #[cfg(not(windows))]
    fn settle_connects() {
        std::thread::sleep(Duration::from_millis(500));
    }

    #[test]
    fn the_setting_is_off_by_default_and_keeps_mainnet_and_testnet_only() {
        assert!(settings::UiSettings::default().wallet_connect_networks.is_empty());
        let demo = crate::ipc_tests::Demo::new();
        let read: settings::UiSettings =
            serde_json::from_value(demo.ok("ui_settings", serde_json::json!({}))).unwrap();
        assert!(read.wallet_connect_networks.is_empty());

        let mut wanted = read;
        wanted.wallet_connect_networks = vec!["mainnet".into(), "testnet".into(), "regtest".into()];
        let saved: settings::UiSettings = serde_json::from_value(demo.ok(
            "set_ui_settings",
            serde_json::json!({ "settings": wanted }),
        ))
        .unwrap();
        assert_eq!(
            saved.wallet_connect_networks,
            vec!["mainnet".to_owned(), "testnet".to_owned()]
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn a_mainnet_launch_stays_off_until_enabled_in_settings() {
        use tauri::Manager as _;

        let (demo, session, wallet, accepted) = launch_on(DashNetwork::Mainnet);
        let state = demo.handle().state::<AppState>();
        assert!(!is_flag_enabled(&state.data_root, &DashNetwork::Mainnet));
        assert!(client_config(&state.data_root, dw_walletconnect::WalletConnectNetwork::Mainnet).is_configured());
        assert!(is_vault_open(&session));
        seed_file(&session, &wallet, &[1]);
        let saved_before = std::fs::read(state_path(&session, &parse_wallet_id(&wallet).unwrap())).unwrap();

        let status: WalletConnectStatus =
            serde_json::from_value(demo.ok("walletconnect_status", serde_json::json!({}))).unwrap();
        assert!(status.network_supported && status.configured);
        assert!(!status.enabled && !status.active);
        for (command, err) in command_errors(&demo, &wallet) {
            assert_eq!(
                err["message"], "Enable experimental WalletConnect in Settings first.",
                "{command}"
            );
        }

        tauri::async_runtime::block_on(state.walletconnect.sync_settings(&state));
        tauri::async_runtime::block_on(state.walletconnect.resume(&state));
        let err = tauri::async_runtime::block_on(state.walletconnect.ensure_client(&state, &session))
            .err()
            .expect("refused on mainnet while off");
        assert_eq!(err.message, "WalletConnect is not available right now.");
        assert!(tauri::async_runtime::block_on(state.walletconnect.live.lock()).is_none());

        settle_connects();
        assert_eq!(accepted.load(Ordering::SeqCst), 0, "no relay socket on mainnet while off");
        assert_eq!(
            std::fs::read(state_path(&session, &parse_wallet_id(&wallet).unwrap())).unwrap(),
            saved_before
        );

        // Enabling mainnet in Settings activates WalletConnect for mainnet.
        enable_flag(&state.data_root);
        let status_on: WalletConnectStatus =
            serde_json::from_value(demo.ok("walletconnect_status", serde_json::json!({}))).unwrap();
        assert!(status_on.network_supported && status_on.enabled && status_on.active);
        tauri::async_runtime::block_on(state.walletconnect.resume(&state));
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while accepted.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("mainnet connects once enabled in Settings");
            state.walletconnect.stop_and_clear().await;
        });
    }

    #[cfg(not(windows))]
    #[test]
    fn a_testnet_launch_with_the_setting_off_never_pairs_restores_or_connects() {
        use tauri::Manager as _;

        let (demo, session, wallet, accepted) = launch_on(DashNetwork::Testnet);
        let state = demo.handle().state::<AppState>();
        assert!(!is_flag_enabled(&state.data_root, &DashNetwork::Testnet));
        seed_file(&session, &wallet, &[1]);

        let status: WalletConnectStatus =
            serde_json::from_value(demo.ok("walletconnect_status", serde_json::json!({}))).unwrap();
        assert!(status.network_supported && status.configured);
        assert!(!status.enabled && !status.active);
        for (command, err) in command_errors(&demo, &wallet) {
            assert_eq!(
                err["message"], "Enable experimental WalletConnect in Settings first.",
                "{command}"
            );
        }

        tauri::async_runtime::block_on(state.walletconnect.sync_settings(&state));
        tauri::async_runtime::block_on(state.walletconnect.resume(&state));
        assert!(tauri::async_runtime::block_on(state.walletconnect.live.lock()).is_none());
        settle_connects();
        assert_eq!(accepted.load(Ordering::SeqCst), 0, "no relay socket while off");

        // The same launch with the setting on restores the saved session and
        // reaches the relay, so the zero above is the gate, not the seam.
        enable_flag(&state.data_root);
        tauri::async_runtime::block_on(state.walletconnect.resume(&state));
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while accepted.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the restored session connects once the setting is on");
            state.walletconnect.stop_and_clear().await;
        });
    }

    #[cfg(not(windows))]
    #[test]
    fn a_request_on_a_mainnet_session_is_rejected_while_the_flag_is_off() {
        use tauri::Manager as _;

        let (demo, session, wallet, _accepted) = launch_on(DashNetwork::Mainnet);
        let state = demo.handle().state::<AppState>();
        assert!(!is_flag_enabled(&state.data_root, &DashNetwork::Mainnet));
        assert!(is_vault_open(&session));

        let topic = hex::encode([7u8; 32]);
        let sym_key = [9u8; 32];
        // A request the inbox would take, so only the network gate keeps it out.
        let (url, published, release) = spawn_holding_relay_with(
            topic.clone(),
            sym_key,
            serde_json::json!({ "uri": sample_testnet_connect_uri() }),
        );
        let shell = Arc::new(Shell::new(None));
        let reveals = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reveals_hook = Arc::clone(&reveals);
        let reveal: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            reveals_hook.fetch_add(1, Ordering::SeqCst);
        });
        let emitted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let emitted_hook = Arc::clone(&emitted);
        let emit: Arc<dyn Fn(ShellEvent) + Send + Sync> = Arc::new(move |_| {
            emitted_hook.fetch_add(1, Ordering::SeqCst);
        });
        let limiter = SessionRequestRateLimiter::new(SESSION_REQUEST_RATE_WINDOW, SESSION_REQUEST_RATE_MAX);
        let throttle = RevealThrottle::new(Duration::ZERO);

        tauri::async_runtime::block_on(async {
            let (client, mut events) = WalletConnectClient::new(
                test_config(url),
                Some(app_connect_session_state(&topic, sym_key, &wallet)),
            )
            .unwrap();
            client.connect().await.unwrap();
            let req = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    if let Some(WalletEvent::SessionRequest(req)) = events.recv().await {
                        break req;
                    }
                }
            })
            .await
            .expect("the relay delivers the request");

            let handled = {
                let (client, session, shell, data_root) =
                    (client.clone(), Arc::clone(&session), Arc::clone(&shell), state.data_root.clone());
                let (emit, reveal) = (Arc::clone(&emit), Arc::clone(&reveal));
                tokio::spawn(async move {
                    handle_session_request(
                        &client, &session, &shell, &data_root, &emit, &reveal, &limiter, &throttle,
                        req,
                    )
                    .await;
                })
            };
            let answer = tokio::task::spawn_blocking(move || {
                published.recv_timeout(Duration::from_secs(10))
            })
            .await
            .unwrap()
            .expect("the request is answered");
            release.send(()).unwrap();
            handled.await.unwrap();

            let plain =
                dw_walletconnect::decrypt_type0(&sym_key, answer["message"].as_str().unwrap())
                    .unwrap();
            assert!(matches!(
                dw_walletconnect::JsonRpcMessage::parse(&plain).unwrap(),
                dw_walletconnect::JsonRpcMessage::Error { id: 5, error } if error.code == WC_ERR_USER_REJECTED
            ));
            assert!(!client.request_is_live(&topic, 5, 0).await);
            client.clear_memory().await;
        });
        assert_eq!(shell.inbox.decline_walletconnect(None), 0, "no App Connect link was kept");
        assert_eq!(reveals.load(Ordering::SeqCst), 0);
        assert_eq!(emitted.load(Ordering::SeqCst), 0);
    }

    /// The window and the session can disagree while a network switch runs;
    /// each network check refuses on its own.
    #[cfg(not(windows))]
    fn assert_refused_without_a_relay(
        demo: &crate::ipc_tests::Demo,
        session: &Arc<NetworkSession>,
        wallet: &str,
        accepted: &std::sync::atomic::AtomicUsize,
    ) {
        use tauri::Manager as _;

        let state = demo.handle().state::<AppState>();
        enable_flag(&state.data_root);
        assert!(is_vault_open(session));
        assert!(client_config(&state.data_root, dw_walletconnect::WalletConnectNetwork::Testnet).is_configured());
        seed_file(session, wallet, &[1]);
        for (command, err) in command_errors(demo, wallet) {
            assert_eq!(
                err["message"], "WalletConnect is not available right now.",
                "{command}"
            );
        }
        tauri::async_runtime::block_on(state.walletconnect.resume(&state));
        let err = tauri::async_runtime::block_on(state.walletconnect.ensure_client(&state, session))
            .err()
            .expect("refused while the networks disagree");
        assert_eq!(err.message, "WalletConnect is not available right now.");
        assert!(tauri::async_runtime::block_on(state.walletconnect.live.lock()).is_none());
        settle_connects();
        assert_eq!(accepted.load(Ordering::SeqCst), 0, "no relay socket");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_mainnet_session_under_a_testnet_window_never_connects() {
        use tauri::Manager as _;

        let (demo, session, wallet, accepted) = launch_on(DashNetwork::Mainnet);
        demo.handle()
            .state::<AppState>()
            .set_window_network(DashNetwork::Testnet);
        assert_refused_without_a_relay(&demo, &session, &wallet, &accepted);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_testnet_session_under_a_mainnet_window_never_connects() {
        use tauri::Manager as _;

        let (demo, session, wallet, accepted) = launch_on(DashNetwork::Testnet);
        let state = demo.handle().state::<AppState>();
        state.set_window_network(DashNetwork::Mainnet);
        assert_refused_without_a_relay(&demo, &session, &wallet, &accepted);

        let host = test_host();
        let resumes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resumes_hook = Arc::clone(&resumes);
        host.set_resume_hook(Arc::new(move || {
            resumes_hook.fetch_add(1, Ordering::SeqCst);
        }));
        tauri::async_runtime::block_on(host.sync_settings(&state));
        assert_eq!(resumes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn mainnet_proposal_dto_accepts_mainnet_and_rejects_testnet() {
        use dw_walletconnect::{
            DASHEVO_MAINNET_CHAIN, DASHEVO_NAMESPACE, DASHEVO_TESTNET_CHAIN, Metadata,
            NamespaceProposal, Proposer, RelayProtocol,
        };
        use std::collections::BTreeMap;

        let make_proposal = |chain: &str| SessionProposal {
            handle: 7,
            id: 42,
            pairing_topic: "a".repeat(64),
            relays: vec![RelayProtocol {
                protocol: "irn".into(),
                data: None,
            }],
            proposer: Proposer {
                public_key: "11".repeat(32),
                metadata: Metadata {
                    name: "Dash Dapp".into(),
                    description: "Mainnet test".into(),
                    url: "https://dapp.example".into(),
                    icons: vec![],
                },
            },
            required_namespaces: BTreeMap::from([(
                DASHEVO_NAMESPACE.into(),
                NamespaceProposal {
                    chains: vec![chain.into()],
                    methods: vec![METHOD_GET_IDENTITIES.into()],
                    events: vec![],
                },
            )]),
            optional_namespaces: BTreeMap::new(),
            expiry_timestamp: dw_walletconnect::unix_seconds() + 300,
            verify_status: VerifyStatus::Unverified,
        };

        let mainnet_prop = make_proposal(DASHEVO_MAINNET_CHAIN);
        let testnet_prop = make_proposal(DASHEVO_TESTNET_CHAIN);

        let dto = proposal_dto(&mainnet_prop, dw_walletconnect::WalletConnectNetwork::Mainnet)
            .expect("mainnet proposal should validate on mainnet");
        assert_eq!(dto.chains, vec![DASHEVO_MAINNET_CHAIN.to_string()]);
        assert!(
            proposal_dto(&testnet_prop, dw_walletconnect::WalletConnectNetwork::Mainnet).is_none()
        );
        assert!(
            proposal_dto(&mainnet_prop, dw_walletconnect::WalletConnectNetwork::Testnet).is_none()
        );
    }

    #[test]
    fn mainnet_app_connect_routes_to_mainnet_inbox_and_rejects_testnet_uri() {
        use dw_uri::connect::{AppConnectRequest, AuthBinding, Bounds, Level, base64url_encode};

        let inbox = Inbox::default();
        let mut eph = [2u8; 33];
        eph[1..].copy_from_slice(&[
            0x79, 0xbe, 0x66, 0x7e, 0xf9, 0xdc, 0xbb, 0xac, 0x55, 0xa0, 0x62, 0x95, 0xce, 0x87,
            0x0b, 0x07, 0x02, 0x9b, 0xfc, 0xdb, 0x2d, 0xce, 0x28, 0xd9, 0x59, 0xf2, 0x81, 0x5b,
            0x16, 0xf8, 0x17, 0x98,
        ]);
        let encoded = base64url_encode(
            &AppConnectRequest {
                app_eph_pub: eph,
                app_id: [4; 32],
                label: "Dash Dapp".into(),
                identity_hint: None,
                auth_bindings: vec![AuthBinding {
                    bounds: Bounds::Group([5; 32]),
                    level: Level::Critical,
                    budget: Some(1_000),
                    expires_at_ms: Some(2_000_000_000_000),
                }],
                connection_id: None,
                enc_bindings: Vec::new(),
                renew: false,
                created_at_ms: 1_800_000_000_000,
            }
            .encode(),
        );
        let mainnet_uri = format!("dashpay://connect?v=2&n=m&r={encoded}");
        let testnet_uri = format!("dashpay://connect?v=2&n=t&r={encoded}");

        let (link_id, _rx) = inbox
            .deliver_walletconnect_app_connect_for_network(
                &DashNetwork::Mainnet,
                &mainnet_uri,
                "https://dapp.example",
                "Dash Dapp",
                "topic-main".into(),
                1,
                "00".repeat(32),
            )
            .expect("mainnet URI should succeed for mainnet session");
        assert!(
            tauri::async_runtime::block_on(inbox.take(None, "testnet"))
                .unwrap()
                .is_empty()
        );
        let taken = tauri::async_runtime::block_on(inbox.take(None, "mainnet")).unwrap();
        assert_eq!(taken.len(), 1);
        assert!(matches!(
            &taken[0],
            crate::shell::links::LinkRoute::AppConnect { link_id: id, .. } if id == &link_id
        ));

        let err = inbox
            .deliver_walletconnect_app_connect_for_network(
                &DashNetwork::Mainnet,
                &testnet_uri,
                "https://dapp.example",
                "Dash Dapp",
                "topic-main".into(),
                2,
                "00".repeat(32),
            )
            .unwrap_err();
        assert_eq!(err.code(), -32602);
    }
}
