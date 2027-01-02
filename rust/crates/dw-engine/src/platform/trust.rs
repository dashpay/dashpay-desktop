//! The layered quorum provider (DASHPAY §2.2 rules 1–4 and 6; E0-10b,
//! `docs/design/E0-10b-trust-provider.md`). Every Platform proof gets its
//! quorum key here: the SDK calls [`TrustProvider::quorum_public_key`]
//! synchronously from a tokio worker, and an `Err` fails the proof.
//!
//! Three ways to answer, by [`TrustMode`] and the developer toggle:
//! - `Enforcing` (R7, the default): SPV `Verified` keys only, never the
//!   trusted service. A quorum SPV has not verified waits a bounded time
//!   while SPV runs, then fails closed; with SPV not running it fails at
//!   once.
//! - `Degraded` (DEC-168, tests only): the trusted service supplies the key,
//!   and whenever SPV holds the quorum its key is compared. A `Verified` SPV
//!   key is served when the service is unreachable.
//! - trusted-only ([`TRUSTED_ONLY_KEY`], developer builds): the trusted
//!   service alone.
//!
//! Whenever both sources answer, a mismatch refuses
//! (`platform.trust_mismatch`, `Notice{PlatformTrustMismatch}`). A key SPV
//! did not verify is served only after the durable fallback latch
//! ([`Provenance::fallback_in_use`]): if the latch cannot be made durable,
//! nothing is served.
//!
//! The provider holds SPV and provenance weakly: the SPV runtime's event
//! handlers reach it through the session hub, and a strong handle would keep
//! the closed session's storage claimed.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use dash_context_provider::{ContextProvider, ContextProviderError};
use dashcore::sml::llmq_entry_verification::LLMQEntryVerificationStatus;
use platform_wallet::SpvRuntime;
use rs_sdk_trusted_context_provider::LocalContextResolver;
use tokio::sync::watch;

use super::provenance::Provenance;
use super::runtime::guard;
use super::startup::QuorumSource;
use crate::DashNetwork;
use crate::context::LazyTrustedContext;
use crate::events::{EngineEvent, EventSink, NoticeCode};

/// The developer toggle (global setting, `"1"` = on): quorum keys from the
/// trusted service only, SPV not consulted.
pub(crate) const TRUSTED_ONLY_KEY: &str = "trust.trusted_only";
/// Whether this build may turn the toggle on: developer builds only
/// (H-09; dw-app refuses the command in a release build too). Unit tests
/// take it in any profile and model a release build with
/// `in_release_build`.
const TRUSTED_ONLY_ALLOWED: bool = cfg!(any(debug_assertions, test));

/// How long a quorum SPV has not verified waits for it while SPV runs
/// (rule 3).
pub(crate) const UNKNOWN_QUORUM_WAIT: Duration = Duration::from_secs(120);
/// How long a quorum wait may last inside a read the user waits on
/// ([`WaitBound`]): well inside the read's own budget
/// (`bounded_read::READ_BUDGET`, 30 s), so the read ends with
/// `platform.timeout` and can be tried again while SPV catches up. Waits
/// outside such a read (the background passes) keep [`UNKNOWN_QUORUM_WAIT`];
/// a protocol-version refresh bounds its own by its deadline.
pub(crate) const INTERACTIVE_QUORUM_WAIT: Duration = Duration::from_secs(10);
/// A quorum that failed closed fails at once for this long: the SDK retries
/// a failed proof on other nodes, which cite the same quorum.
const FAILED_CLOSED_FOR: Duration = Duration::from_secs(30);
const SPV_POLL: Duration = Duration::from_secs(1);
/// Polls in a row that find SPV's run loop ended before a wait gives up.
const STOPPED_POLLS: u32 = 2;
/// One SPV lookup; a lookup that takes longer counts as `Unanswered`.
const SPV_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Cached `Verified` keys; the cache is cleared when it reaches this size.
/// A cached key is not re-checked within the session: a mined quorum's key
/// does not change.
const CACHE_CAP: usize = 256;
/// Starts the `InvalidQuorum` text of a mismatch refusal; see
/// [`is_trust_mismatch`].
const MISMATCH_MARKER: &str = "quorum key mismatch between SPV and the trusted service";

/// Which policy the provider applies (design §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrustMode {
    /// DASHPAY §2.2's degraded mode (DEC-168). No session opens in it; tests
    /// select it.
    Degraded,
    /// R7 in full, with no trusted fallback before masternode sync either.
    Enforcing,
}

/// The mode sessions open with.
pub(crate) const DEFAULT_MODE: TrustMode = TrustMode::Enforcing;

/// What rule 5 (money never moves on unverified data) is under the mode
/// and the toggle: DP3-04's money-move gate (`money_gate.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule5 {
    /// `Enforcing`: money waits until the data re-verifies against SPV.
    Enforce,
    /// `Degraded`: rule 5 is suspended, a mismatch still refuses. Not for
    /// contact payments or masternode withdrawals ([`TrustProvider::strict_rule_5`]).
    Probe,
    /// The trusted-only toggle: SPV is not consulted.
    Off,
}

/// What SPV holds for a quorum (design §3, status mapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpvAnswer {
    /// dash-spv checked the commitment against the members it derives.
    Verified([u8; 48]),
    /// A key dash-spv holds but has not verified (`Unknown`, `Skipped`).
    Held([u8; 48]),
    /// dash-spv judged the quorum invalid.
    Invalid,
    /// SPV's lists hold no such quorum at that height.
    Absent,
    /// SPV gave no answer: not started, the lookup failed, or it took too
    /// long.
    Unanswered,
}

impl SpvAnswer {
    pub(crate) fn of(public_key: [u8; 48], status: &LLMQEntryVerificationStatus) -> Self {
        match status {
            LLMQEntryVerificationStatus::Verified => Self::Verified(public_key),
            LLMQEntryVerificationStatus::Invalid(_) => Self::Invalid,
            LLMQEntryVerificationStatus::Unknown | LLMQEntryVerificationStatus::Skipped(_) => {
                Self::Held(public_key)
            }
        }
    }
}

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// SPV's quorum lookup (platform-wallet's `SpvRuntime` in a session).
pub(crate) trait SpvQuorums: Send + Sync + 'static {
    fn lookup(&self, quorum_type: u32, quorum_hash: [u8; 32], height: u32) -> BoxFuture<SpvAnswer>;

    /// SPV's run loop still runs: `false` once it failed on its own, or
    /// while a start or stop holds the client (never waits).
    fn running(&self) -> bool {
        true
    }
}

/// platform-wallet's SPV lookup (platform#5366). Weak: see the module doc.
pub(crate) struct RuntimeQuorums(pub(crate) Weak<SpvRuntime>);

impl SpvQuorums for RuntimeQuorums {
    fn running(&self) -> bool {
        self.0.upgrade().is_some_and(|spv| spv.is_running())
    }

    fn lookup(&self, quorum_type: u32, quorum_hash: [u8; 32], height: u32) -> BoxFuture<SpvAnswer> {
        let spv = self.0.upgrade();
        Box::pin(async move {
            let Some(spv) = spv else {
                return SpvAnswer::Unanswered;
            };
            match spv
                .get_quorum_public_key_with_status(quorum_type, quorum_hash, height)
                .await
            {
                Ok(q) => SpvAnswer::of(q.public_key, &q.status),
                // platform-wallet carries dash-spv's error as text only.
                Err(e) if e.to_string().contains("Quorum not found") => SpvAnswer::Absent,
                Err(e) => {
                    tracing::debug!(error = %e, "SPV quorum lookup missed");
                    SpvAnswer::Unanswered
                }
            }
        })
    }
}

/// The trusted HTTPS quorum service.
pub(crate) trait TrustedQuorums: Send + Sync + 'static {
    fn quorum_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Result<[u8; 48], ContextProviderError>;
}

impl TrustedQuorums for Arc<LazyTrustedContext> {
    fn quorum_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Result<[u8; 48], ContextProviderError> {
        self.provider()?
            .get_quorum_public_key(quorum_type, quorum_hash, height)
    }
}

/// A key and whether SPV verified it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Served {
    key: [u8; 48],
    verified: bool,
}

impl Served {
    fn by_spv(key: [u8; 48]) -> Self {
        Self {
            key,
            verified: true,
        }
    }

    fn by_service(key: [u8; 48]) -> Self {
        Self {
            key,
            verified: false,
        }
    }
}

type Quorum = (u32, [u8; 32]);

struct Attached {
    spv: Arc<dyn SpvQuorums>,
    /// Gone once the session closed; then nothing unverified is served.
    provenance: Weak<Provenance>,
}

/// The session's quorum provider. Shared by the SDK's `ContextProvider`
/// handle, the sync tracker (masternode sync) and the re-fetch task.
pub(crate) struct TrustProvider {
    /// The mode is `Enforcing` (else `Degraded`). Set at construction;
    /// tests switch it ([`Self::set_mode`]).
    enforcing: AtomicBool,
    trusted_only: AtomicBool,
    /// The toggle may be on: a developer build (tests may say otherwise).
    trusted_only_allowed: bool,
    trusted: Arc<dyn TrustedQuorums>,
    /// SPV and provenance, attached once the wallet manager exists. Until
    /// then no fallback can be served (the latch cannot be set).
    attached: OnceLock<Attached>,
    /// This SPV run's masternode state has synced (rule 2). Cleared when
    /// SPV starts or stops: a run's quorums are its own to verify.
    synced: watch::Sender<bool>,
    /// Tests: every run counts as synced (sessions opened past sync).
    #[cfg(test)]
    every_run_synced: AtomicBool,
    /// SPV runs now: a quorum it has not verified may still be verified.
    spv_running: Arc<AtomicBool>,
    /// The height this SPV run's synced masternode list reached; 0 before.
    list_height: Arc<AtomicU32>,
    unknown_quorum_wait: Duration,
    spv_poll: Duration,
    spv_lookup_timeout: Duration,
    cache: Mutex<HashMap<Quorum, [u8; 48]>>,
    failed_closed: Mutex<HashMap<Quorum, Instant>>,
    /// Quorums a mismatch notice was sent for.
    mismatched: Mutex<HashSet<Quorum>>,
    sink: Arc<dyn EventSink>,
    network: DashNetwork,
}

impl TrustProvider {
    pub(crate) fn new(
        mode: TrustMode,
        trusted: Arc<dyn TrustedQuorums>,
        sink: Arc<dyn EventSink>,
        network: DashNetwork,
    ) -> Self {
        Self {
            enforcing: AtomicBool::new(mode == TrustMode::Enforcing),
            trusted_only: AtomicBool::new(false),
            trusted_only_allowed: TRUSTED_ONLY_ALLOWED,
            trusted,
            attached: OnceLock::new(),
            synced: watch::Sender::new(false),
            #[cfg(test)]
            every_run_synced: AtomicBool::new(false),
            spv_running: Arc::default(),
            list_height: Arc::default(),
            unknown_quorum_wait: UNKNOWN_QUORUM_WAIT,
            spv_poll: SPV_POLL,
            spv_lookup_timeout: SPV_LOOKUP_TIMEOUT,
            cache: Default::default(),
            failed_closed: Default::default(),
            mismatched: Default::default(),
            sink,
            network,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_waits(mut self, wait: Duration, poll: Duration) -> Self {
        self.unknown_quorum_wait = wait;
        self.spv_poll = poll;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_lookup_timeout(mut self, limit: Duration) -> Self {
        self.spv_lookup_timeout = limit;
        self
    }

    /// Tests: the provider as a release build makes it.
    #[cfg(test)]
    pub(crate) fn in_release_build(mut self) -> Self {
        self.trusted_only_allowed = false;
        self
    }

    #[cfg(test)]
    pub(crate) fn set_mode(&self, mode: TrustMode) {
        (self.enforcing).store(mode == TrustMode::Enforcing, Ordering::SeqCst);
    }

    fn mode(&self) -> TrustMode {
        if self.enforcing.load(Ordering::SeqCst) {
            TrustMode::Enforcing
        } else {
            TrustMode::Degraded
        }
    }

    /// Gives the provider SPV and provenance. Later calls are ignored.
    pub(crate) fn attach(&self, spv: Arc<dyn SpvQuorums>, provenance: &Arc<Provenance>) {
        let provenance = Arc::downgrade(provenance);
        if self.attached.set(Attached { spv, provenance }).is_err() {
            tracing::warn!("the quorum provider was already attached");
        }
    }

    /// Whether this build may turn the toggle on (developer builds only).
    pub(crate) fn trusted_only_allowed(&self) -> bool {
        self.trusted_only_allowed
    }

    /// `on` is ignored in a release build.
    pub(crate) fn set_trusted_only(&self, on: bool) {
        (self.trusted_only).store(on && self.trusted_only_allowed, Ordering::SeqCst);
    }

    pub(crate) fn trusted_only(&self) -> bool {
        self.trusted_only.load(Ordering::SeqCst)
    }

    /// This SPV run's masternode phase is done. Idempotent within the run.
    pub(crate) fn note_masternodes_synced(&self) {
        self.synced
            .send_if_modified(|s| !std::mem::replace(s, true));
    }

    /// Tests: the session opened past masternode sync, for every SPV run.
    #[cfg(test)]
    pub(crate) fn sync_every_run(&self) {
        self.every_run_synced.store(true, Ordering::SeqCst);
        self.note_masternodes_synced();
    }

    /// SPV runs, as the session last said.
    pub(crate) fn spv_running(&self) -> bool {
        self.spv_running.load(Ordering::SeqCst)
    }

    /// SPV started or stopped. A run's synced list height and masternode
    /// sync are its own.
    pub(crate) fn note_spv_running(&self, running: bool) {
        self.list_height.store(0, Ordering::SeqCst);
        self.spv_running.store(running, Ordering::SeqCst);
        #[cfg(test)]
        if self.every_run_synced.load(Ordering::SeqCst) {
            return;
        }
        self.synced
            .send_if_modified(|s| std::mem::replace(s, false));
    }

    /// SPV's synced masternode list reached `height`.
    pub(crate) fn note_masternode_list_height(&self, height: u32) {
        self.list_height.fetch_max(height, Ordering::SeqCst);
    }

    pub(crate) fn masternodes_synced(&self) -> bool {
        *self.synced.borrow()
    }

    /// Waits for this SPV run's masternode sync, up to `limit`: at once
    /// `SpvNotRunning` while SPV is not running or once it stops.
    pub(crate) async fn wait_synced(&self, limit: Duration) -> Result<(), crate::EngineError> {
        let mut synced = self.subscribe_synced();
        let deadline = tokio::time::Instant::now() + limit;
        let mut stopped_polls = 0;
        loop {
            let ended = self.attached.get().is_some_and(|a| !a.spv.running());
            stopped_polls = if ended { stopped_polls + 1 } else { 0 };
            if !self.spv_running() || stopped_polls >= STOPPED_POLLS {
                return Err(crate::EngineError::SpvNotRunning);
            }
            if *synced.borrow_and_update() {
                return Ok(());
            }
            let waited = tokio::time::timeout_at(
                deadline.min(tokio::time::Instant::now() + SPV_POLL),
                synced.changed(),
            )
            .await;
            if waited.is_err() && tokio::time::Instant::now() >= deadline {
                return Err(crate::EngineError::Sdk(format!(
                    "SPV's masternode sync did not finish within {} s",
                    limit.as_secs()
                )));
            }
        }
    }

    /// Watches this SPV run's masternode sync: `true` once done, `false`
    /// again when SPV stops or starts.
    pub(crate) fn subscribe_synced(&self) -> watch::Receiver<bool> {
        self.synced.subscribe()
    }

    /// Where proofs get their quorum keys now (`sync_status`).
    pub(crate) fn source(&self) -> QuorumSource {
        match self.mode() {
            _ if self.trusted_only() => QuorumSource::Trusted,
            TrustMode::Degraded => QuorumSource::Trusted,
            TrustMode::Enforcing => QuorumSource::Spv,
        }
    }

    /// Only keys SPV verified are served: `Enforcing`, the toggle off. Then
    /// nothing on Platform verifies before SPV runs.
    pub(crate) fn requires_spv(&self) -> bool {
        self.mode() == TrustMode::Enforcing && !self.trusted_only()
    }

    /// [`Self::requires_spv`] and masternode sync not done yet: Platform
    /// reads may not verify yet.
    pub(crate) fn awaits_spv(&self) -> bool {
        self.requires_spv() && !self.masternodes_synced()
    }

    /// Platform writes must wait for masternode sync (rule 2). Only in
    /// `Enforcing`: the degraded mode suspends rule 5, and the toggle is the
    /// developer's choice. Registration and top-up fundings hold on it, and
    /// DP2-02's send for a scan shown on the fallback's word.
    pub(crate) fn writes_wait(&self) -> bool {
        self.awaits_spv()
    }

    /// Rule 5 now (DP3-04): the toggle wins over the mode, as for keys.
    pub(crate) fn rule_5(&self) -> Rule5 {
        match self.mode() {
            _ if self.trusted_only() => Rule5::Off,
            TrustMode::Enforcing => Rule5::Enforce,
            TrustMode::Degraded => Rule5::Probe,
        }
    }

    /// Rule 5 where Platform data says where money goes or confirms it to
    /// the user (H-09, MG's 1.0 ruling): a payment to a DashPay contact and
    /// a masternode credit withdrawal. Enforced in every mode; only the
    /// toggle, which consults no SPV, turns it off.
    pub(crate) fn strict_rule_5(&self) -> Rule5 {
        if self.trusted_only() {
            Rule5::Off
        } else {
            Rule5::Enforce
        }
    }

    /// A Platform quorum's key only when SPV verified the quorum, in every
    /// mode and whatever the toggle: never the trusted service's answer, and
    /// no wait for SPV. For a signature that lets money move on it alone
    /// (`send::payout`).
    pub(crate) async fn spv_verified_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Option<[u8; 48]> {
        if !dash_context_provider::is_platform_quorum_type(self.network.core_network(), quorum_type)
        {
            return None;
        }
        let quorum = (quorum_type, quorum_hash);
        if let Some(key) = guard(&self.cache).get(&quorum) {
            return Some(*key);
        }
        let lookup = self
            .attached
            .get()?
            .spv
            .lookup(quorum_type, quorum_hash, height);
        match bounded(lookup, self.spv_lookup_timeout).await {
            SpvAnswer::Verified(key) => {
                self.remember(quorum, key);
                Some(key)
            }
            _ => None,
        }
    }

    /// Tests: SPV verified this quorum (`quorum_hash` in display order).
    #[cfg(test)]
    pub(crate) fn hold_verified(&self, quorum_type: u32, quorum_hash: [u8; 32], key: [u8; 48]) {
        self.remember((quorum_type, quorum_hash), key);
    }

    /// The `ContextProvider` lookup. Blocking: it may wait for SPV, the
    /// trusted service and app.sqlite.
    pub(crate) fn quorum_public_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Result<[u8; 48], ContextProviderError> {
        let served = self.resolve(quorum_type, quorum_hash, height);
        // BL-162: which source answered, for `DW_LOG`/`DWCLI_LOG` diagnosis.
        match &served {
            Ok(s) => tracing::debug!(
                quorum_type,
                quorum = %hex::encode(quorum_hash),
                verified = s.verified,
                "quorum key served"
            ),
            Err(e) => tracing::debug!(
                quorum_type,
                quorum = %hex::encode(quorum_hash),
                error = %e,
                "quorum key refused"
            ),
        }
        tally(served.as_ref().is_ok_and(|s| s.verified));
        served.map(|s| s.key)
    }

    fn resolve(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        height: u32,
    ) -> Result<Served, ContextProviderError> {
        // Only the Platform type signs Platform proofs: SPV verifies the
        // other types too, whose quorums a smaller share can sign for.
        if !dash_context_provider::is_platform_quorum_type(self.network.core_network(), quorum_type)
        {
            return Err(ContextProviderError::InvalidQuorum(format!(
                "quorum type {quorum_type} is not this network's Platform quorum type"
            )));
        }
        let quorum = (quorum_type, quorum_hash);
        let trusted = || self.trusted.quorum_key(quorum_type, quorum_hash, height);
        let Some(attached) = self.attached.get() else {
            return Err(ContextProviderError::Generic(
                "the quorum provider is not ready yet".into(),
            ));
        };
        if self.trusted_only() {
            // A read whose bound ended takes no key, in this mode too.
            if WaitBound::current().is_some_and(|b| b.over()) {
                return Err(read_ended(quorum_hash));
            }
            return self.unverified(attached, trusted()?);
        }
        let spv = self.spv_answer(attached, quorum, height);
        // A read whose bound ended takes no key, not even the trusted one.
        if !matches!(spv, SpvAnswer::Invalid)
            && WaitBound::current().is_some_and(|b| b.cut().is_some())
        {
            return Err(read_ended(quorum_hash));
        }
        let mode = self.mode();
        match (mode, spv) {
            (_, SpvAnswer::Invalid) => Err(ContextProviderError::InvalidQuorum(format!(
                "SPV marks quorum {} invalid",
                hex::encode(quorum_hash)
            ))),
            (TrustMode::Degraded, SpvAnswer::Verified(key)) => match trusted() {
                Ok(t) if t != key => Err(self.mismatch(quorum)),
                // The service is unreachable or agrees: SPV's verified key.
                _ => Ok(Served::by_spv(key)),
            },
            (TrustMode::Enforcing, SpvAnswer::Verified(key)) => Ok(Served::by_spv(key)),
            // SPV's synced list reaches the proof's height and has no such
            // quorum. A node behind or on another chain cites one (trust-spike
            // §2's stale evonodes), but dash-spv at our pin also misses a
            // quorum mined between the lists it kept (rust-dashcore#1557):
            // unavailable at once, which asks another node and bans none.
            (TrustMode::Enforcing, SpvAnswer::Absent)
                if self.spv_running.load(Ordering::SeqCst)
                    && height <= self.list_height.load(Ordering::SeqCst) =>
            {
                Err(not_listed(quorum_hash, height))
            }
            (TrustMode::Enforcing, _) => self.wait_for_verified(attached, quorum, height),
            // Degraded: the trusted key, compared with what SPV holds.
            (TrustMode::Degraded, held) => {
                let t = trusted()?;
                if matches!(held, SpvAnswer::Held(k) if k != t) {
                    return Err(self.mismatch(quorum));
                }
                self.unverified(attached, t)
            }
        }
    }

    /// SPV's answer, from the cache for a verified key.
    fn spv_answer(&self, attached: &Attached, quorum: Quorum, height: u32) -> SpvAnswer {
        if let Some(key) = guard(&self.cache).get(&quorum) {
            return SpvAnswer::Verified(*key);
        }
        let lookup = attached.spv.lookup(quorum.0, quorum.1, height);
        let answer = block_on(unless_cut(
            WaitBound::current(),
            bounded(lookup, self.spv_lookup_timeout),
        ))
        .flatten()
        .unwrap_or(SpvAnswer::Unanswered);
        if let SpvAnswer::Verified(key) = answer {
            self.remember(quorum, key);
        }
        answer
    }

    fn remember(&self, quorum: Quorum, key: [u8; 48]) {
        let mut cache = guard(&self.cache);
        if cache.len() >= CACHE_CAP {
            cache.clear();
        }
        cache.insert(quorum, key);
    }

    /// Rule 3 from the start: a quorum SPV has not verified never falls
    /// back. While SPV runs, waits for SPV to verify it, then fails closed.
    /// With SPV not running (the bring-up runs before SPV starts) it fails at
    /// once: nothing would verify it meanwhile. Each refusal is
    /// `QuorumSourceUnavailable`: our side has no answer, so the SDK bans no
    /// node for it and only steps over the one that answered (2 s) to ask
    /// another, and the read is `context_unavailable`. Inside a read's
    /// [`WaitBound`] the wait also ends at its deadline or its cancel, and
    /// then marks no quorum failed closed: the quorum stays exactly as
    /// unknown as it was. That refusal, and every later lookup in that read,
    /// is [`read_ended`], which the SDK does not take to another node. Under
    /// a pass's [`Preempt`] the wait also ends while a spend asks for the
    /// pass's turn, and at a close, with the same kind of refusal (`Config`, no
    /// quorum marked failed closed); later lookups are served as before.
    fn wait_for_verified(
        &self,
        attached: &Attached,
        quorum: Quorum,
        height: u32,
    ) -> Result<Served, ContextProviderError> {
        let unknown = || {
            ContextProviderError::QuorumSourceUnavailable(format!(
                "quorum {} is not verified by SPV",
                hex::encode(quorum.1)
            ))
        };
        let running = Arc::clone(&self.spv_running);
        let waits = move || running.load(Ordering::SeqCst);
        if !waits() {
            return Err(ContextProviderError::QuorumSourceUnavailable(format!(
                "quorum {} is not verified by SPV: SPV is not running",
                hex::encode(quorum.1)
            )));
        }
        if guard(&self.failed_closed)
            .get(&quorum)
            .is_some_and(|at| at.elapsed() < FAILED_CLOSED_FOR)
        {
            return Err(unknown());
        }
        let bound = WaitBound::current();
        if let Some(bound) = &bound
            && bound.over()
        {
            return Err(read_ended(quorum.1));
        }
        let preempt = Preempt::current();
        if let Some(preempt) = &preempt
            && preempt.is_asked()
        {
            return Err(preempt.cuts(quorum.1));
        }
        let spv = Arc::clone(&attached.spv);
        let listed = Arc::clone(&self.list_height);
        let (wait, poll) = (self.unknown_quorum_wait, self.spv_poll);
        let limit = self.spv_lookup_timeout;
        let cut = bound.clone();
        let asked = preempt.clone();
        let waited = block_on(async move {
            let wait = async move {
                let deadline = tokio::time::Instant::now() + wait;
                // The read's deadline, when it comes first.
                let read_deadline = (cut.as_ref())
                    .map(|b| tokio::time::Instant::from_std(b.deadline))
                    .filter(|d| *d < deadline);
                let deadline = read_deadline.unwrap_or(deadline);
                // A run loop that ended on its own verifies nothing more; one
                // reading is not enough, as a start or stop holds the client.
                let mut stopped_polls = 0;
                loop {
                    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                    // Read before the lookup, whose answer then reflects a list
                    // at least this high.
                    let covered = height <= listed.load(Ordering::SeqCst);
                    let lookup = spv.lookup(quorum.0, quorum.1, height);
                    let Some(answer) =
                        unless_cut(cut.clone(), bounded(lookup, limit.min(left))).await
                    else {
                        return Waited::Cut;
                    };
                    match answer {
                        SpvAnswer::Verified(key) => return Waited::Verified(key),
                        SpvAnswer::Absent if covered => return Waited::NotListed,
                        _ => {}
                    }
                    stopped_polls = if spv.running() { 0 } else { stopped_polls + 1 };
                    if !waits() || stopped_polls >= STOPPED_POLLS {
                        return Waited::Ended;
                    }
                    if tokio::time::Instant::now() + poll > deadline {
                        return if read_deadline.is_some() {
                            Waited::Cut
                        } else {
                            Waited::Ended
                        };
                    }
                    if unless_cut(cut.clone(), tokio::time::sleep(poll))
                        .await
                        .is_none()
                    {
                        return Waited::Cut;
                    }
                }
            };
            match asked {
                Some(asked) => tokio::select! {
                    biased;
                    waited = wait => waited,
                    () = asked.asked() => Waited::Preempted,
                },
                None => wait.await,
            }
        })
        .unwrap_or(Waited::Ended);
        match waited {
            Waited::Verified(key) => {
                self.remember(quorum, key);
                guard(&self.failed_closed).remove(&quorum);
                Ok(Served::by_spv(key))
            }
            // As `resolve` answers it once SPV's list reaches the height.
            Waited::NotListed => Err(not_listed(quorum.1, height)),
            Waited::Ended => {
                guard(&self.failed_closed).insert(quorum, Instant::now());
                Err(unknown())
            }
            Waited::Cut => {
                if let Some(bound) = &bound {
                    bound.end(Cut::Deadline);
                }
                Err(read_ended(quorum.1))
            }
            // Like a cut: no quorum is marked failed closed.
            Waited::Preempted => Err(match preempt {
                Some(preempt) => preempt.cuts(quorum.1),
                None => read_ended(quorum.1),
            }),
        }
    }

    /// Serves a key SPV did not verify, once the fallback latch is durable
    /// (DEC-135, DEC-139). Otherwise refuses: the key is not served.
    fn unverified(
        &self,
        attached: &Attached,
        key: [u8; 48],
    ) -> Result<Served, ContextProviderError> {
        let Some(provenance) = attached.provenance.upgrade() else {
            return Err(ContextProviderError::Generic(
                "the trusted quorum key is refused: the session is closed".into(),
            ));
        };
        blocking(|| provenance.fallback_in_use()).map_err(|e| {
            tracing::warn!(error = %e, "the trust latch is not durable: trusted quorum key refused");
            ContextProviderError::Generic(format!(
                "the trusted quorum key is refused: the fallback latch is not durable ({e})"
            ))
        })?;
        Ok(Served::by_service(key))
    }

    /// Rule 4. The notice goes out once per quorum and session.
    fn mismatch(&self, quorum: Quorum) -> ContextProviderError {
        let detail = format!("LLMQ type {} quorum {}", quorum.0, hex::encode(quorum.1));
        if guard(&self.mismatched).insert(quorum) {
            tracing::error!(%detail, "SPV and the trusted service disagree on a quorum key");
            self.sink.emit(EngineEvent::Notice {
                network: Some(self.network.clone()),
                code: NoticeCode::PlatformTrustMismatch,
                detail: detail.clone(),
            });
        }
        ContextProviderError::InvalidQuorum(format!("{MISMATCH_MARKER}: {detail}"))
    }
}

/// How a wait for SPV ended.
enum Waited {
    Verified([u8; 48]),
    /// SPV's list reached the proof's height without the quorum.
    NotListed,
    /// The deadline, a stop, or a run loop that ended.
    Ended,
    /// The read's [`WaitBound`] ended it first: its deadline or its cancel.
    Cut,
    /// A spend asked the pass's [`Preempt`] for its turn.
    Preempted,
}

/// Why a read's [`WaitBound`] ended its quorum waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cut {
    /// [`INTERACTIVE_QUORUM_WAIT`] passed while SPV had not verified the
    /// quorum: the read is `platform.timeout`.
    Deadline,
    /// The read was left or ran out of its own budget.
    Cancel,
}

/// The quorum waits of one read the user waits on, set on its task with
/// [`WaitBound::scope`]: their deadline, counted from the read's start, and
/// a cancel the read's owner sends. A wait it ends refuses as every wait
/// does (fail closed); nothing is served because a bound ended.
pub(crate) struct WaitBound {
    deadline: Instant,
    cut: Mutex<Option<Cut>>,
    ended: tokio::sync::Notify,
}

tokio::task_local! {
    static WAIT: Arc<WaitBound>;
}

impl WaitBound {
    /// Tests: when its waits end.
    #[cfg(test)]
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    /// A bound whose waits end `wait` from now.
    pub(crate) fn new(wait: Duration) -> Arc<Self> {
        Arc::new(Self {
            deadline: Instant::now() + wait,
            cut: Mutex::new(None),
            ended: tokio::sync::Notify::new(),
        })
    }

    /// Runs `fut` under `bound`: its quorum waits on this task end with it.
    pub(crate) async fn scope<F: Future>(bound: Arc<Self>, fut: F) -> F::Output {
        WAIT.scope(bound, fut).await
    }

    pub(crate) fn current() -> Option<Arc<Self>> {
        WAIT.try_with(Arc::clone).ok()
    }

    /// `fut` under the bound of the task that calls this, if any: for the
    /// runtime task the engine starts for a read, which would not inherit it.
    pub(crate) fn carry<F: Future>(fut: F) -> impl Future<Output = F::Output> {
        let bound = Self::current();
        let fut = Box::pin(fut);
        async move {
            match bound {
                Some(bound) => WAIT.scope(bound, fut).await,
                None => fut.await,
            }
        }
    }

    /// Ends the read's waits now: the read was left.
    pub(crate) fn cancel(&self) {
        self.end(Cut::Cancel);
    }

    /// Why the bound ended its waits, if it did.
    pub(crate) fn cut(&self) -> Option<Cut> {
        *guard(&self.cut)
    }

    fn end(&self, cut: Cut) {
        guard(&self.cut).get_or_insert(cut);
        self.ended.notify_waiters();
    }

    /// Ended, or past its deadline (which ends it now).
    fn over(&self) -> bool {
        if self.cut().is_none() && Instant::now() >= self.deadline {
            self.end(Cut::Deadline);
        }
        self.cut().is_some()
    }

    /// Resolves once the bound has ended.
    pub(crate) async fn ended(&self) -> Cut {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            if let Some(cut) = self.cut() {
                return cut;
            }
            ended.await;
        }
    }
}

/// The quorum waits of one shielded pass: a background one that a spend or a
/// quote waiting for the pass to end may take the turn of (#2295), or any
/// that settles no payment, which a close, or a read that waits for a scan
/// that reads nothing, ends ([`Preempt::end`], #3242, #3385).
/// Set on its task with [`Preempt::scope`]; the pass stops its library scan too
/// (`shielded_pool::PassTurn::scan`). Only a wait for a quorum SPV has not
/// verified ends, while a call asks: whether it was parked when the call
/// came or parks while the call waits. A verified key is served as without it, and each
/// wait keeps its own [`UNKNOWN_QUORUM_WAIT`]. An ended wait refuses with
/// `Config`, as a [`WaitBound`]'s cut does ([`read_ended`]): no quorum is
/// marked failed closed, and the SDK neither retries it nor bans a node for
/// it.
#[derive(Default)]
pub(crate) struct Preempt {
    asked: AtomicBool,
    /// Asked for good, whatever [`Self::withdraw`] says: the session closes,
    /// or a read waited out a scan that reads nothing.
    ended: AtomicBool,
    cut: AtomicBool,
    asked_now: tokio::sync::Notify,
}

tokio::task_local! {
    static PREEMPT: Arc<Preempt>;
}

impl Preempt {
    /// Runs `fut` under `preempt`: its quorum waits on this task end when a
    /// spend or a quote asks, or at a close.
    pub(crate) async fn scope<F: Future>(preempt: Arc<Self>, fut: F) -> F::Output {
        PREEMPT.scope(preempt, fut).await
    }

    fn current() -> Option<Arc<Self>> {
        PREEMPT.try_with(Arc::clone).ok()
    }

    /// A spend or a quote waits for the pass: its waits for unverified
    /// quorums end.
    pub(crate) fn ask(&self) {
        self.asked.store(true, Ordering::SeqCst);
        self.asked_now.notify_waiters();
    }

    /// The pass's waits and its scan end, for good.
    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.asked_now.notify_waiters();
    }

    fn is_asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst) || self.ended.load(Ordering::SeqCst)
    }

    /// No call waits any more: later waits run their course.
    pub(crate) fn withdraw(&self) {
        self.asked.store(false, Ordering::SeqCst);
    }

    /// Whether it ended one of the pass's waits, or a scan that had made
    /// progress.
    pub(crate) fn cut_a_wait(&self) -> bool {
        self.cut.load(Ordering::SeqCst)
    }

    /// The pass stopped a scan that had committed a batch.
    pub(crate) fn cut_a_progressing_scan(&self) {
        self.cut.store(true, Ordering::SeqCst);
    }

    fn cuts(&self, quorum_hash: [u8; 32]) -> ContextProviderError {
        self.cut.store(true, Ordering::SeqCst);
        ContextProviderError::Config(format!(
            "quorum {} is not verified by SPV and a waiting call or a close ended the pass's wait",
            hex::encode(quorum_hash)
        ))
    }

    pub(crate) async fn asked(&self) {
        loop {
            let asked = self.asked_now.notified();
            tokio::pin!(asked);
            asked.as_mut().enable();
            if self.is_asked() {
                return;
            }
            asked.await;
        }
    }
}

/// `fut`, or `None` once `bound` ends first.
async fn unless_cut<F: Future>(bound: Option<Arc<WaitBound>>, fut: F) -> Option<F::Output> {
    let Some(bound) = bound else {
        return Some(fut.await);
    };
    tokio::select! {
        biased;
        _ = bound.ended() => None,
        out = fut => Some(out),
    }
}

/// A lookup of a read whose [`WaitBound`] ended. `Config`: no node can
/// answer this read any more, so the SDK neither retries it on another node
/// nor bans the one that answered, and the read ends at once
/// (`context_unavailable`, which the read's bound reports as its cut).
fn read_ended(quorum_hash: [u8; 32]) -> ContextProviderError {
    ContextProviderError::Config(format!(
        "quorum {} is not verified by SPV and the read that waited for it ended",
        hex::encode(quorum_hash)
    ))
}

/// The quorum is not in SPV's masternode lists, which reach `height`. Our
/// pin's dash-spv also misses a quorum mined between the lists it kept
/// (rust-dashcore#1557), so it is unavailable, not the node's fault.
fn not_listed(quorum_hash: [u8; 32], height: u32) -> ContextProviderError {
    ContextProviderError::QuorumSourceUnavailable(format!(
        "quorum {} cited at height {height} is not in SPV's masternode lists",
        hex::encode(quorum_hash)
    ))
}

/// Whether `e` is a rule-4 refusal from [`TrustProvider`].
pub(crate) fn is_trust_mismatch(e: &ContextProviderError) -> bool {
    matches!(e, ContextProviderError::InvalidQuorum(m) if m.starts_with(MISMATCH_MARKER))
}

/// The quorum lookups of one scoped fetch (design §4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    lookups: u32,
    unverified: u32,
}

impl Tally {
    /// Every quorum key the fetch used was SPV-verified, and it used one.
    pub(crate) fn verified(self) -> bool {
        self.lookups > 0 && self.unverified == 0
    }
}

tokio::task_local! {
    static SCOPE: RefCell<Tally>;
}

/// Runs `fut`, counting the quorum lookups its proofs make on this task.
/// A nested scope's lookups count in the enclosing one too. A lookup on
/// another task (one the SDK spawned) is not counted, so a fetch whose
/// proofs run elsewhere records nothing: it fails closed.
pub(crate) async fn scoped<F: Future>(fut: F) -> (F::Output, Tally) {
    let (out, inner) = SCOPE
        .scope(RefCell::new(Tally::default()), async move {
            let out = fut.await;
            (out, SCOPE.with(|t| *t.borrow()))
        })
        .await;
    let _ = SCOPE.try_with(|outer| {
        let mut outer = outer.borrow_mut();
        outer.lookups += inner.lookups;
        outer.unverified += inner.unverified;
    });
    (out, inner)
}

/// A quorum lookup, as a proof would make one, for a test's scripted fetch.
#[cfg(test)]
pub(crate) fn note_lookup(verified: bool) {
    tally(verified);
}

fn tally(verified: bool) {
    let _ = SCOPE.try_with(|t| {
        let mut t = t.borrow_mut();
        t.lookups += 1;
        if !verified {
            t.unverified += 1;
        }
    });
}

/// `fut`, or `Unanswered` once `limit` passes.
async fn bounded(fut: BoxFuture<SpvAnswer>, limit: Duration) -> SpvAnswer {
    tokio::time::timeout(limit, fut)
        .await
        .unwrap_or(SpvAnswer::Unanswered)
}

/// Drives `fut` to completion from synchronous code on a tokio worker (the
/// SDK's `ContextProvider` calls): `block_in_place` on a multi-thread
/// runtime, a thread of its own otherwise. `None` if that thread failed.
fn block_on<F>(fut: F) -> Option<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    match multi_thread_handle() {
        Some(h) => Some(tokio::task::block_in_place(|| h.block_on(fut))),
        None => std::thread::scope(|s| {
            s.spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()
                    .map(|rt| rt.block_on(fut))
            })
            .join()
            .ok()
            .flatten()
        }),
    }
}

/// Runs blocking work (app.sqlite) from a tokio worker.
fn blocking<T>(f: impl FnOnce() -> T) -> T {
    match multi_thread_handle() {
        Some(_) => tokio::task::block_in_place(f),
        None => f(),
    }
}

/// The current runtime, if it is multi-threaded (`block_in_place` panics on
/// any other flavor).
fn multi_thread_handle() -> Option<tokio::runtime::Handle> {
    tokio::runtime::Handle::try_current()
        .ok()
        .filter(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
}

/// Handle given to `SdkBuilder::with_context_provider`: quorum keys from the
/// layered provider; contracts, token configurations and the activation
/// height from what this build holds (rule 6), plus the contracts a
/// `dashpay://sign` approval fetched with proof, with no network: a strict
/// session never contacts the trusted service.
pub(crate) struct SharedContext {
    pub(crate) local: Arc<LocalContextResolver>,
    pub(crate) network: dashcore::Network,
    pub(crate) trust: Arc<TrustProvider>,
}

impl ContextProvider for SharedContext {
    fn get_data_contract(
        &self,
        id: &dpp::prelude::Identifier,
        platform_version: &dpp::version::PlatformVersion,
    ) -> Result<Option<Arc<dpp::prelude::DataContract>>, ContextProviderError> {
        self.local.data_contract(id, platform_version)
    }

    fn register_data_contract(&self, contract: Arc<dpp::prelude::DataContract>) {
        self.local.add_known_data_contract(contract);
    }

    fn get_token_configuration(
        &self,
        token_id: &dpp::prelude::Identifier,
    ) -> Result<Option<dpp::data_contract::TokenConfiguration>, ContextProviderError> {
        Ok(self.local.token_configuration(token_id))
    }

    fn get_quorum_public_key(
        &self,
        quorum_type: u32,
        quorum_hash: [u8; 32],
        core_chain_locked_height: u32,
    ) -> Result<[u8; 48], ContextProviderError> {
        self.trust
            .quorum_public_key(quorum_type, quorum_hash, core_chain_locked_height)
    }

    fn get_platform_activation_height(
        &self,
    ) -> Result<dpp::prelude::CoreBlockHeight, ContextProviderError> {
        Ok(dash_context_provider::platform_activation_height(
            self.network,
        ))
    }
}

impl crate::NetworkSession {
    /// Where Platform proofs get their quorum keys now (DASHPAY §2.2,
    /// Tools ▸ Information). In-memory read.
    pub fn quorum_source(&self) -> Result<QuorumSource, crate::EngineError> {
        let _op = self.try_enter()?;
        Ok(self.trust.source())
    }

    /// The developer toggle: quorum keys from the trusted service only.
    pub fn trusted_quorums_only(&self) -> Result<bool, crate::EngineError> {
        let _op = self.try_enter()?;
        Ok(self.trust.trusted_only())
    }

    /// Sets the developer toggle, stored in app.sqlite (global) and applied
    /// to this session at once; other open sessions take it when reopened.
    /// A release build refuses to turn it on (`invalid_argument`).
    pub async fn set_trusted_quorums_only(&self, on: bool) -> Result<(), crate::EngineError> {
        let _op = self.enter().await?;
        if on && !self.trust.trusted_only_allowed() {
            return Err(crate::EngineError::InvalidArgument(
                "trusted-only quorum keys are a developer-build setting".into(),
            ));
        }
        let value = on.then(|| "1".to_string());
        self.appdb_op(move |db| {
            db.set_setting(dw_appdb::GLOBAL_SCOPE, TRUSTED_ONLY_KEY, value.as_deref())
        })
        .await?;
        self.trust.set_trusted_only(on);
        if self.trust.trusted_only() {
            self.warm_trusted_context();
        }
        Ok(())
    }
}
