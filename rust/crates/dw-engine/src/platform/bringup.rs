//! Engine-owned bring-up (DASHPAY §2.5, §3.2; ROADMAP E0-05). The runtime
//! state it works on, the status reads, the loops' cadence and the lock view
//! are in `runtime.rs`.
//!
//! [`NetworkSession::start_spv`] returns at once. One engine task per start,
//! the *supervisor*, then:
//!
//! 1. brings each wallet's DashPay state up with platform-wallet's
//!    `start_wallet_subsystems` (identity, contact requests, contact
//!    accounts), every wallet at once and each within its budget, so the
//!    first filter scan already watches every contact's DIP-15 addresses;
//! 2. starts SPV whatever the outcome, then the sync loops;
//! 3. until SPV stops, serves the vault's unlocks (the bring-up again where
//!    it left the identity unsettled, the contact-crypto drain,
//!    `reconcile_dashpay_rescan`), the wallets added while SPV runs, and the
//!    flows held on a bring-up that left the seed's identity indexes
//!    unanswered (the bring-up again, on a backoff:
//!    `PlatformRuntime::retry_startup`).
//!
//! `stop_spv` and close cancel the supervisor and wait for it. A lock drops a
//! running bring-up: the scan key it may have resolved is beyond the vault's
//! lock (`signers.rs`). Removing or closing a wallet ends its bring-up.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use dpp::platform_value::string_encoding::Encoding;
use dw_vault::{Credential, GrantKind, GrantPurpose};
use platform_wallet::PlatformWalletError;
use platform_wallet::manager::startup::{
    DEFAULT_STARTUP_BUDGET, ScanKeyError, WalletStartupOptions, WalletStartupOutcome,
    WalletStartupStatus,
};
use platform_wallet::wallet::identity::network::IdentityDiscoveryOptions;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use super::balances::BALANCE_PASS_EVERY;
use super::contest_watch;
use super::recovery::{open_indexes, scan_is_incomplete, wallet_identities};
use super::runtime::{PlatformSignal, RefreshAsk, Stamped, Supervisor, guard};
use super::startup::StartupStatus;
use super::startup_status::{DashPayStartup, SpvState};
use super::{VaultContactCrypto, VaultIdentitySigner, VaultScanKey};
use crate::events::unix_now;
use crate::session::Manager;
use crate::{EngineError, EngineEvent, NetworkSession, NoticeCode, WalletId};

/// Tests: `fut`, counting each poll at which it is still pending.
#[cfg(test)]
async fn counting_pending<F: std::future::Future>(
    fut: F,
    pending: &std::sync::atomic::AtomicU64,
) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(|cx| {
        let polled = std::future::Future::poll(fut.as_mut(), cx);
        if polled.is_pending() {
            pending.fetch_add(1, Ordering::SeqCst);
        }
        polled
    })
    .await
}

/// Outside tests nothing is counted.
#[cfg(not(test))]
struct Uncounted;

#[cfg(not(test))]
async fn counting_pending<F: std::future::Future>(fut: F, _: &Uncounted) -> F::Output {
    fut.await
}

/// Our budget for a wallet created here and never restored (DASHPAY §3.2):
/// its seed is new, so the only identities it can own were registered here
/// and are on file. Restored and imported wallets get the library's
/// `DEFAULT_STARTUP_BUDGET` (20 s).
pub const CREATED_HERE_BUDGET: Duration = Duration::from_secs(3);
/// How often [`Looks`] runs a bring-up again whose identity scan stayed
/// incomplete while contact work outranks that status: about a quarter of an
/// hour in all. Such a rerun holds fundings that nothing holds before it.
const LOOKS_BEHIND_CONTACTS: u32 = 5;
/// How long past the budget the engine waits before it stops waiting: the
/// library bounds its awaits by the budget, not its synchronous work (the
/// vault's derivations, a few milliseconds each).
const BUDGET_SLACK: Duration = Duration::from_millis(500);
/// How long a flow held on a bring-up waits for the rerun it asked for once
/// the rerun has started (`PlatformRuntime::await_bring_up`): a rerun's
/// budget and its slack.
pub(super) const FLOW_WAIT: Duration = DEFAULT_STARTUP_BUDGET.saturating_add(BUDGET_SLACK);
/// How long that flow waits for the rerun to start, queued behind other
/// wallets' bring-ups: the supervisor runs one job at a time.
pub(super) const FLOW_QUEUE_WAIT: Duration = Duration::from_secs(30);

/// The least a contact-request pass gets of the budget its drain left.
const CONTACT_PASS_MIN: Duration = Duration::from_secs(10);

/// How often a start retries starting the loops while a pass of an earlier
/// start is still in flight.
const LOOP_RETRY: Duration = Duration::from_secs(30);
/// How long Platform's proof that a seed owns no identity is trusted
/// (E0-05 r1 ruling): after that, discovery runs again.
pub(super) const NO_IDENTITY_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// `settings_kv` keys in the wallet's local scope (`dw_appdb::local_scope`):
/// they describe this installation, so a `.dwbackup` does not carry them.
pub(crate) const CREATED_HERE_KEY: &str = "dashpay.created_here";
/// The wallet's phrase was generated by this host and then imported. Only the
/// read of the Platform addresses asks for it: the user may have used the
/// phrase elsewhere since, so it says nothing about identities or mixing.
pub(crate) const GENERATED_HERE_KEY: &str = "wallet.generated_here";
/// Platform proved that the seed owns no identity: later starts skip the
/// bring-up until the wallet has one on file (§3.2).
pub(crate) const NO_IDENTITY_KEY: &str = "dashpay.no_identity";
/// The user searched for the seed's identities ("find") after that proof: the
/// next bring-up looks again, though the proof still says what is known. Each
/// request has its own value, so a bring-up answers only one it began after.
pub(crate) const LOOK_AGAIN_KEY: &str = "dashpay.look_again";

/// The keys of an unattended bring-up, built only while the vault is
/// prompt-free and dropped when it ends (§3.2 "Signers at startup").
struct BringUpKeys {
    crypto: VaultContactCrypto,
    scan: VaultScanKey,
}

/// What became of one wallet's `start_wallet_subsystems`.
enum Ended {
    Done(Result<WalletStartupOutcome, EngineError>),
    /// Past the budget and its slack.
    OverBudget,
    /// The vault locked while the bring-up held its keys.
    Locked,
}

/// What [`NetworkSession::drain_contact_crypto`] did with the queued builds.
#[derive(Debug, Clone, Copy)]
struct ContactDrain {
    answered: bool,
    /// Entries taken off the queue, the refreshes of contacts' private
    /// details among them, which every sweep queues again.
    drained: usize,
    /// Account builds queued before it, and after it.
    before: usize,
    left: usize,
}

impl ContactDrain {
    const REFUSED: Self = Self {
        answered: false,
        drained: 0,
        before: 0,
        left: 0,
    };

    /// Nothing is left queued.
    fn finished(self) -> bool {
        self.answered && self.left == 0
    }

    fn progressed(self) -> bool {
        self.drained > 0
    }

    /// It built an account.
    fn built(self) -> bool {
        self.left < self.before
    }
}

#[cfg(test)]
#[test]
fn a_drain_of_refreshes_alone_built_nothing() {
    let drain = |drained, before, left| ContactDrain {
        answered: true,
        drained,
        before,
        left,
    };
    assert!(drain(1, 2, 2).progressed() && !drain(1, 2, 2).built());
    assert!(drain(1, 2, 1).built() && !drain(1, 2, 1).finished());
    assert!(drain(2, 2, 0).built() && drain(2, 2, 0).finished());
    assert!(!ContactDrain::REFUSED.built() && !ContactDrain::REFUSED.finished());
}

/// What the contact-request pass after a drain gets: the two share one budget,
/// as a flow held on another wallet's bring-up waits behind them. `None`: too
/// little is left, so the pass gets a job of its own. Only a drain that did
/// something may put it off: one that spent its time on a Platform that does
/// not answer would do so again and again.
fn pass_budget(spent: Duration, progressed: bool) -> Option<Duration> {
    let left = DEFAULT_STARTUP_BUDGET.saturating_sub(spent);
    if left < CONTACT_PASS_MIN && progressed {
        return None;
    }
    Some(left.max(CONTACT_PASS_MIN))
}

#[cfg(test)]
#[test]
fn only_a_drain_with_work_done_puts_the_contact_pass_off() {
    let secs = Duration::from_secs;
    assert_eq!(pass_budget(secs(1), true), Some(secs(19)));
    assert_eq!(pass_budget(secs(1), false), Some(secs(19)));
    assert_eq!(pass_budget(secs(20), true), None);
    assert_eq!(pass_budget(secs(20), false), Some(CONTACT_PASS_MIN));
}

#[derive(Debug, Clone, Copy)]
enum Job {
    BringUp,
    /// The bring-up again, which a flow held on its outcome asked for
    /// ([`PlatformSignal::RetryStartup`]).
    Retry,
    /// The bring-up again, a while after it stayed unanswered ([`Looks`]).
    Look,
    Unlock,
    /// The contact-crypto drain after a sync queued an account build
    /// ([`PlatformSignal::ContactAccountsQueued`]).
    Drain,
    /// The names pass after a bring-up that discovered identities
    /// (`recovery.rs`), with the supervisor's names-check epoch (D32).
    Names(u64),
    /// A contest watch pass (`contest_watch.rs`).
    Contests,
}

/// The wallets whose bring-up Platform left unanswered: each runs again on
/// the held-flow backoff, from 30 s to at most every ten minutes, until it
/// is answered.
#[derive(Default)]
pub(super) struct Looks(HashMap<WalletId, Look>);

struct Look {
    /// The number of the next rerun.
    nth: u32,
    at: tokio::time::Instant,
    /// Added after the bring-up masternode sync ran.
    at_sync: bool,
}

impl Look {
    fn new(platform: &super::runtime::PlatformRuntime, nth: u32, at_sync: bool) -> Self {
        let at = tokio::time::Instant::now() + platform.look_pause(nth);
        Self { nth, at, at_sync }
    }

    /// Whether a bring-up that ended as `s` runs again. A scan incomplete
    /// behind contact work does only after masternode sync, and
    /// [`LOOKS_BEHIND_CONTACTS`] times.
    fn wanted(&self, s: &DashPayStartup) -> bool {
        let unanswered = s.startup.awaits_rerun() && s.startup != StartupStatus::NotRun;
        let behind_contacts = self.at_sync && self.nth <= LOOKS_BEHIND_CONTACTS;
        !s.read_only && (unanswered || s.identity_scan_incomplete && behind_contacts)
    }
}

impl Looks {
    /// Adds those of `ids` left unanswered and takes out the others.
    pub(super) fn note(
        &mut self,
        platform: &super::runtime::PlatformRuntime,
        ids: impl IntoIterator<Item = WalletId>,
        at_sync: bool,
    ) {
        for id in ids {
            let look = self
                .0
                .remove(&id)
                .unwrap_or_else(|| Look::new(platform, 1, at_sync));
            if platform.startup_of(&id).is_some_and(|s| look.wanted(&s)) {
                self.0.insert(id, look);
            }
        }
    }

    /// Wallet `id` is brought up anew: from the first pause again, not the
    /// one it had before it was closed.
    pub(super) fn restart(&mut self, platform: &super::runtime::PlatformRuntime, id: &WalletId) {
        if let Some(look) = self.0.get_mut(id) {
            *look = Look::new(platform, 1, look.at_sync);
        }
    }

    pub(super) async fn next(&self) {
        match self.0.values().map(|look| look.at).min() {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending().await,
        }
    }

    /// Those due now, each with its next rerun a longer pause away; without
    /// the wallets no longer `open` and those settled since.
    pub(super) fn take_due(
        &mut self,
        platform: &super::runtime::PlatformRuntime,
        open: &[WalletId],
    ) -> Vec<WalletId> {
        self.0.retain(|id, look| {
            open.contains(id) && platform.startup_of(id).is_some_and(|s| look.wanted(&s))
        });
        let now = tokio::time::Instant::now();
        let due = self.0.iter_mut().filter(|(_, look)| look.at <= now);
        due.map(|(id, look)| {
            *look = Look::new(platform, look.nth + 1, look.at_sync);
            *id
        })
        .collect()
    }
}

impl NetworkSession {
    /// Starts SPV (DASHPAY §2.5). Returns once the start is scheduled: an
    /// engine task brings the wallets' DashPay state up first and then
    /// starts SPV and the Platform sync loops; `spv_state` is `Starting`
    /// meanwhile, and `SpvStateChanged{running: true}` reports the start.
    /// A dash-spv failure at that point is `Notice{SpvError}`. Idempotent
    /// while starting or running. Configuration errors are returned here.
    /// Until [`Self::stop_spv`] it is started again should it fail or end
    /// (`spv_watch`).
    pub async fn start_spv(self: &Arc<Self>) -> Result<(), EngineError> {
        self.schedule_spv(false).await
    }

    /// [`Self::start_spv`]; with `only_wanted`, not once SPV was stopped.
    pub(crate) async fn schedule_spv(
        self: &Arc<Self>,
        only_wanted: bool,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            let _lifecycle = this.platform.lifecycle.lock().await;
            if !only_wanted {
                // Before the check, which fails on a full or read-only disk too.
                this.spv_wanted.store(true, Ordering::SeqCst);
            } else if !this.spv_is_wanted() {
                return Ok(());
            }
            this.spv_config()?;
            if this.platform_spv_state(&manager) != SpvState::Stopped {
                return Ok(());
            }
            // A supervisor left behind by SPV stopping underneath it. Its
            // loops are drained by the new start task, not here: a pass
            // still in flight would hold this call (review r1 M1).
            this.platform.deactivate(false).await;
            let since = Instant::now();
            // The slot first, so a wallet registered from here on is
            // signalled; one registered before is in the list below, admitted
            // after its signal's stamp, and the supervisor skips the signal.
            let (cancel, cancel_rx) = watch::channel(false);
            let (signals, signals_rx) = mpsc::unbounded_channel();
            *guard(&this.platform.supervisor) = Some(Supervisor {
                cancel,
                signals,
                task: None,
                running: false,
            });
            this.platform.contact_drains_reset();
            let listed = this.platform.stamp();
            let wallets: Vec<WalletId> = if this.platform.enabled {
                let ids = manager.wallet_ids().await.into_iter().map(WalletId);
                ids.filter(|id| {
                    this.platform
                        .admit(id, || this.vault.has_wallet_secret(&id.0))
                        == Some(true)
                })
                .collect()
            } else {
                Vec::new()
            };
            for id in &wallets {
                this.platform.set_status(*id, StartupStatus::Starting);
            }
            let task = tokio::spawn(Arc::clone(&this).supervise(
                manager,
                wallets,
                (since, listed),
                cancel_rx,
                signals_rx,
            ));
            let orphan = match guard(&this.platform.supervisor).as_mut() {
                Some(s) => {
                    s.task = Some(task);
                    None
                }
                // Close took the slot before the task was in it, and sent
                // the cancel: wait for the task here, while this call still
                // holds close at its gate. Not an abort: it may be inside
                // dash-spv's start.
                None => Some(task),
            };
            if let Some(task) = orphan {
                let _ = task.await;
            }
            Ok(())
        })
        .await
    }

    /// Stops SPV: cancels a bring-up still running and waits for its key
    /// work, quiesces the Platform loops, then stops dash-spv. Idempotent.
    /// SPV is stopped even when Platform work did not end in time; the error
    /// then names that work (`sdk`). It ends on its own, and the next start
    /// drains it again before its loops start.
    pub async fn stop_spv(self: &Arc<Self>) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            let _lifecycle = this.platform.lifecycle.lock().await;
            this.stop_spv_held(&manager).await
        })
        .await
    }

    /// [`Self::stop_spv`] for a caller that holds `platform.lifecycle`.
    pub(super) async fn stop_spv_held(&self, manager: &Manager) -> Result<(), EngineError> {
        self.spv_wanted.store(false, Ordering::SeqCst);
        let drained = self.stop_platform(manager).await;
        self.stop_spv_inner(manager).await?;
        drained
    }

    /// Cancels the supervisor (and with it a running bring-up), waits for its
    /// key work and quiesces the loops, before SPV stops (review r1 M1, M2).
    /// Close cancels only and leaves the drain to the manager's shutdown,
    /// which seals it: draining twice would wait twice for a pass stuck on
    /// the network.
    async fn stop_platform(&self, manager: &Manager) -> Result<(), EngineError> {
        // A lookup waiting for SPV ends now, not at its deadline: the drain
        // below waits for the work blocked in it.
        self.trust.note_spv_running(false);
        self.platform.deactivate(false).await;
        let keys_idle = self.platform.key_work.wait_idle().await;
        let mut stuck = undrained_loops(manager).await;
        if !keys_idle {
            stuck.push("a vault key read");
        }
        if stuck.is_empty() {
            Ok(())
        } else {
            Err(EngineError::Sdk(format!(
                "SPV stopped, but this Platform work did not end: {}",
                stuck.join(", ")
            )))
        }
    }

    /// Settles the invitation holds unless `cancel` comes first: the settle
    /// waits out a switch's pause, which a quit during that switch never
    /// ends. Its own task: a cancel ends only the wait, never a settle
    /// already admitted, whose guard keeps the close waiting for it.
    pub(super) async fn settle_holds_unless(
        self: &Arc<Self>,
        cancel: &mut watch::Receiver<bool>,
    ) -> bool {
        let this = Arc::clone(self);
        let settle = tokio::spawn(async move { this.settle_invitation_holds().await });
        tokio::select! {
            biased;
            () = until(cancel, |c| *c) => false,
            _ = settle => true,
        }
    }

    pub(super) async fn supervise(
        self: Arc<Self>,
        manager: Arc<Manager>,
        wallets: Vec<WalletId>,
        (since, listed): (Instant, u64),
        mut cancel: watch::Receiver<bool>,
        mut signals: mpsc::UnboundedReceiver<Stamped>,
    ) {
        // When each wallet's latest bring-up was admitted. A signal of an
        // event before that is skipped: the pass saw it. Signals arriving
        // while a pass runs make one follow-up pass (review r4 M4-R4).
        let mut admitted: HashMap<WalletId, u64> = wallets.iter().map(|id| (*id, listed)).collect();
        // Its names checks start only while it runs (D32).
        let epoch = self.platform.recovery.names_runs.arm();
        // Holds of claims that ended while the process was gone (DP5-03 D12).
        if !self.settle_holds_unless(&mut cancel).await {
            return;
        }
        if !self
            .for_wallets(&manager, wallets.clone(), Job::BringUp, since, &mut cancel)
            .await
            || *cancel.borrow()
        {
            return;
        }
        if let Err(e) = self.start_spv_inner(&manager, Some(&cancel)).await {
            if *cancel.borrow() {
                tracing::warn!(error = %e, "SPV was stopped before it had started");
                return;
            }
            guard(&self.platform.supervisor).take();
            // No supervisor takes a refresh asked for meanwhile.
            self.platform.shielded_refreshes.drop_all();
            self.sink.emit(EngineEvent::Notice {
                network: Some(self.network.clone()),
                code: NoticeCode::SpvError,
                detail: format!("SPV did not start: {e}"),
            });
            return;
        }
        #[cfg(test)]
        {
            let pause = guard(&self.platform.pause_before_running).take();
            if let Some(pause) = pause {
                pause.reached.store(true, Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
        let marked = self.platform.mark_running();
        // A stop or close that came meanwhile ends SPV at once: nothing is told.
        if marked {
            self.spv_runs().await;
        } else {
            self.emit_spv_running();
        }
        if !marked || !self.platform.enabled {
            return;
        }
        self.apply_cadence(&manager);
        super::shielded_pool::start(&self, &manager, &wallets, &cancel).await;
        let mut loops_pending = !self.start_loops(&manager).await;
        // The shielded passes (0.1 E1, on an active network only,
        // `shielded_pool::start`): the first with the loops, ahead of the
        // names passes, then one every interval from the loop below.
        let shielded = super::shielded_pool::runs_sync(&manager).await;
        if !loops_pending {
            self.kick_protocol_refresh();
            if shielded {
                self.kick_shielded_pass(&manager, epoch);
            }
        }
        let mut shielded_due = tokio::time::Instant::now() + manager.shielded_sync().interval();
        if !self
            .names_passes(&manager, wallets.clone(), epoch, &mut cancel)
            .await
        {
            return;
        }
        self.start_names_retry(epoch);
        // A contest that ended while the app was closed shows at once.
        let mut contests_at = Some(Instant::now());
        // No pass before this, whatever asks for one: one a second at most.
        let mut contests_floor = Instant::now();

        // Strict trust: the bring-up ran before SPV, when nothing on Platform
        // could verify. Masternode sync runs it again for each wallet it left
        // unanswered.
        let mut synced = self.trust.subscribe_synced();
        let mut look_at_sync = self.trust.requires_spv();
        // One that still finds Platform unanswered runs again later, while a
        // window is visible.
        let mut visible = self.platform.visible.subscribe();
        let mut looks = Looks::default();
        if !look_at_sync {
            looks.note(&self.platform, wallets, false);
        }
        // The session must not be kept open by a task only close ends.
        let session: Weak<Self> = Arc::downgrade(&self);
        #[cfg(test)]
        let (awaits_sync, looks_ended) = (
            Arc::clone(&self.platform.look_awaits_sync),
            Arc::clone(&self.platform.looks_ended),
        );
        #[cfg(not(test))]
        let awaits_sync = Uncounted;
        drop(self);
        let mut balances_due = tokio::time::Instant::now() + BALANCE_PASS_EVERY;
        loop {
            let retry = async {
                if loops_pending {
                    tokio::time::sleep(LOOP_RETRY).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let contests = async {
                match contests_at {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending::<()>().await,
                }
            };
            let signal = tokio::select! {
                biased;
                () = until(&mut cancel, |c| *c) => return,
                () = retry => {
                    let Some(this) = session.upgrade() else { return };
                    loops_pending = !this.start_loops(&manager).await;
                    if !loops_pending {
                        this.kick_protocol_refresh();
                        if shielded {
                            this.kick_shielded_pass(&manager, epoch);
                            shielded_due = tokio::time::Instant::now() + manager.shielded_sync().interval();
                        }
                    }
                    continue;
                }
                // The shielded pass (0.1 E1), in the background.
                () = tokio::time::sleep_until(shielded_due), if shielded => {
                    let Some(this) = session.upgrade() else { return };
                    this.kick_shielded_pass(&manager, epoch);
                    shielded_due = tokio::time::Instant::now() + manager.shielded_sync().interval();
                    continue;
                }
                () = counting_pending(until(&mut synced, |s| *s), &awaits_sync), if look_at_sync => {
                    let Some(this) = session.upgrade() else { return };
                    look_at_sync = false;
                    this.kick_protocol_refresh();
                    let unverifiable =
                        std::mem::take(&mut *guard(&this.platform.looked_unverifiable));
                    let all: Vec<_> =
                        manager.wallet_ids().await.into_iter().map(WalletId).collect();
                    let mut ids = all.clone();
                    ids.retain(|id| {
                        unverifiable.contains(id)
                            && (this.platform.startup_of(id))
                                .is_none_or(|s| !s.read_only && s.startup.is_incomplete())
                    });
                    let stamp = this.platform.stamp();
                    admitted.extend(ids.iter().map(|id| (*id, stamp)));
                    if !this.look(&manager, ids, Job::BringUp, epoch, &mut cancel).await {
                        return;
                    }
                    looks.note(&this.platform, all, true);
                    #[cfg(test)]
                    looks_ended.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                () = async {
                    looks.next().await;
                    until(&mut visible, |v| *v).await;
                } => {
                    let Some(this) = session.upgrade() else { return };
                    let open: Vec<_> =
                        manager.wallet_ids().await.into_iter().map(WalletId).collect();
                    let ids = looks.take_due(&this.platform, &open);
                    let stamp = this.platform.stamp();
                    admitted.extend(ids.iter().map(|id| (*id, stamp)));
                    if !this.look(&manager, ids.clone(), Job::Look, epoch, &mut cancel).await {
                        return;
                    }
                    looks.note(&this.platform, ids, false);
                    #[cfg(test)]
                    looks_ended.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                // The balance pass (DP1-06, `balances.rs`), in the
                // background.
                () = tokio::time::sleep_until(balances_due) => {
                    let Some(this) = session.upgrade() else { return };
                    this.kick_balance_pass();
                    this.kick_protocol_refresh();
                    this.ask_for_contact_pass(&manager).await;
                    balances_due = tokio::time::Instant::now() + BALANCE_PASS_EVERY;
                    continue;
                }
                signal = signals.recv() => match signal {
                    Some(signal) => signal,
                    None => return,
                },
                () = contests => {
                    let Some(this) = session.upgrade() else { return };
                    let ids = manager.wallet_ids().await.into_iter().map(WalletId).collect();
                    if !this
                        .for_wallets(&manager, ids, Job::Contests, Instant::now(), &mut cancel)
                        .await
                    {
                        return;
                    }
                    contests_floor = Instant::now() + Duration::from_secs(1);
                    let next = this.next_contest_pass(&manager).await;
                    contests_at = next.map(|at| at.max(contests_floor));
                    continue;
                }
            };
            let (at, signal) = signal;
            let Some(this) = session.upgrade() else {
                return;
            };
            let (wallets, job) = match signal {
                PlatformSignal::Contests => {
                    contests_at = Some(contests_floor.max(Instant::now()));
                    continue;
                }
                PlatformSignal::ShieldedRefresh(ask) => {
                    if shielded && !loops_pending {
                        this.kick_shielded_refresh(&manager, epoch, ask);
                    } else {
                        this.platform.shielded_refreshes.end(ask);
                    }
                    continue;
                }
                PlatformSignal::Unlocked => {
                    this.platform.contact_drains_unlocked();
                    let ids = manager.wallet_ids().await.into_iter().map(WalletId);
                    (ids.collect(), Job::Unlock)
                }
                PlatformSignal::WalletAdded(id) | PlatformSignal::Readmit(id)
                    if admitted.get(&id).is_some_and(|&pass| at < pass) =>
                {
                    continue;
                }
                // Not after a rollback removed it.
                PlatformSignal::Readmit(id) if manager.get_wallet(&id.0).await.is_none() => {
                    continue;
                }
                // Not once a bring-up since has answered; one that has not
                // (a 3 s budget, the marker) is no rerun, whenever admitted.
                PlatformSignal::RetryStartup(id)
                    if !this.platform.awaits_rerun(&id)
                        || manager.get_wallet(&id.0).await.is_none() =>
                {
                    this.platform.rerun_ended(id);
                    continue;
                }
                PlatformSignal::RetryStartup(id) => {
                    admitted.insert(id, this.platform.stamp());
                    (vec![id], Job::Retry)
                }
                PlatformSignal::ContactAccountsQueued(id) => (vec![id], Job::Drain),
                PlatformSignal::WalletAdded(id) | PlatformSignal::Readmit(id) => {
                    admitted.insert(id, this.platform.stamp());
                    looks.restart(&this.platform, &id);
                    // Its open contests are adopted at once.
                    contests_at = Some(contests_floor.max(Instant::now()));
                    (vec![id], Job::BringUp)
                }
            };
            let done = this
                .for_wallets(&manager, wallets.clone(), job, Instant::now(), &mut cancel)
                .await;
            if matches!(job, Job::Unlock) {
                this.kick_dashpay_sync(&manager);
            }
            if !look_at_sync {
                looks.note(&this.platform, wallets.iter().copied(), false);
            }
            // A drain discovers no identities.
            if !done
                || (!matches!(job, Job::Drain)
                    && !this
                        .names_passes(&manager, wallets, epoch, &mut cancel)
                        .await)
            {
                return;
            }
        }
    }

    /// Runs `job`, a bring-up again, for `ids`, with what follows one after
    /// SPV's first filter scan. `false` when cancelled.
    async fn look(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        ids: Vec<WalletId>,
        job: Job,
        epoch: u64,
        cancel: &mut watch::Receiver<bool>,
    ) -> bool {
        if !self
            .for_wallets(manager, ids.clone(), job, Instant::now(), cancel)
            .await
        {
            return false;
        }
        for id in &ids {
            self.reconcile_rescan(manager, *id).await;
        }
        self.names_passes(manager, ids, epoch, cancel).await
    }

    /// Runs the names pass (recovery pass 2) of every wallet whose identities
    /// a bring-up or `discover_identities` has just discovered, and has
    /// Platform asked, in the background, about the names of `checked`'s
    /// identities that show none (D23, D27; a wallet still owing a pass is
    /// skipped). `false` when cancelled.
    async fn names_passes(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        checked: Vec<WalletId>,
        epoch: u64,
        cancel: &mut watch::Receiver<bool>,
    ) -> bool {
        let due = self.platform.recovery.take_names_due();
        // A names pass asks when it ends.
        let checked: Vec<_> = checked.into_iter().filter(|id| !due.contains(id)).collect();
        if !due.is_empty()
            && !self
                .for_wallets(
                    manager,
                    due.clone(),
                    Job::Names(epoch),
                    Instant::now(),
                    cancel,
                )
                .await
        {
            // Cut off: the next start runs them, the identities on file then.
            for id in due {
                self.platform.recovery.names_due(id);
            }
            return false;
        }
        for id in checked {
            self.kick_names_check(id, epoch);
        }
        true
    }

    /// [`Self::start_spv`] for a test whose DAPI address answers nothing: the
    /// library's identity discovery fails at once, then waits 3 s and 8 s to
    /// ask again, before SPV starts. A bring-up cut short ends as that one
    /// does, `PartialNoIdentity`. The cap holds for every later bring-up of
    /// the session, so this is not for a test whose Platform answers later.
    #[cfg(test)]
    pub(crate) async fn start_spv_unreachable(self: &Arc<Self>) -> Result<(), EngineError> {
        *guard(&self.platform.platform_budget) = Some(Duration::from_millis(200));
        self.start_spv().await
    }

    /// One shielded sync pass while the loops run
    /// (`shielded_pool::guarded_pass`), started only while the session is
    /// open. It runs past the operation guard, so a pass stuck on the
    /// network cannot hold the close: the stop drains it with the other
    /// loops (`undrained_loops`) and the close's `Manager::shutdown` drains
    /// it and seals the coordinator, so no pass starts after the close; one
    /// that outlives their budget is reported (`UncleanShutdown`). Nothing
    /// drops it partway. Its count read holds neither the session nor the
    /// manager, and the pass starts only if the loops of `epoch` still run
    /// (`shielded_pool::periodic_pass`). Notes that the session's first scan
    /// has not found of an operation from before the start are looked for again
    /// (`shielded_pool::look_for_own_notes`).
    pub(super) fn kick_shielded_pass(self: &Arc<Self>, manager: &Arc<Manager>, epoch: u64) {
        let (this, manager) = (Arc::clone(self), Arc::clone(manager));
        let session = Arc::downgrade(self);
        self.rt.spawn(async move {
            if !this.platform.loops_run(epoch) || this.enter().await.is_err() {
                return;
            }
            let runs = move |s: &Self| s.platform.loops_run(epoch);
            let first = !this.platform.shielded_scanned.load(Ordering::Acquire);
            if super::shielded_pool::periodic_pass(this, manager, runs).await && first {
                super::shielded_pool::look_for_own_notes(session, epoch).await;
            }
        });
    }

    /// [`Self::kick_shielded_pass`] for a confirmed move's background
    /// refresh (`PlatformSignal::ShieldedRefresh`): forced, and it ends
    /// the session's refreshing mark however it ends. Notes of the move it
    /// has not found are looked for again (`shielded_pool::look_for_own_notes`).
    pub(super) fn kick_shielded_refresh(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        epoch: u64,
        ask: RefreshAsk,
    ) {
        let (this, manager) = (Arc::clone(self), Arc::clone(manager));
        let session = Arc::downgrade(self);
        let refreshing = EndsRefreshing(Weak::clone(&session), ask);
        self.rt.spawn(async move {
            let refreshing = refreshing;
            if !this.platform.loops_run(epoch) || this.enter().await.is_err() {
                return;
            }
            let runs = move |s: &Self| s.platform.loops_run(epoch);
            let started = Instant::now();
            let scanned = super::shielded_pool::refresh_pass(this, manager, runs).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            tracing::info!(
                scanned,
                elapsed_ms,
                "a move's background shielded refresh ended"
            );
            drop(refreshing);
            super::shielded_pool::look_for_own_notes(session, epoch).await;
        });
    }

    /// Starts the loops once no pass of an earlier start is in flight: a pass
    /// that outlived the last stop keeps its loop's admission shut until a
    /// quiesce succeeds (the library's rule). `false` while one still runs;
    /// the supervisor tries again every [`LOOP_RETRY`].
    async fn start_loops(&self, manager: &Manager) -> bool {
        let stuck = undrained_loops(manager).await;
        if !stuck.is_empty() {
            tracing::warn!(
                ?stuck,
                "a Platform sync pass of an earlier start is still running; the loops start later"
            );
            return false;
        }
        let loops = (
            manager.identity_sync_arc(),
            manager.dashpay_sync_arc(),
            manager.dpns_sync_arc(),
            manager.platform_address_sync_arc(),
        );
        // `start` reaps a previous loop thread for up to a second and needs
        // the runtime's context; the blocking pool has both.
        match tokio::task::spawn_blocking(move || {
            loops.0.start();
            loops.1.start();
            loops.2.start();
            loops.3.start();
            // Not the shielded loop: the supervisor runs its passes
            // (`kick_shielded_pass`, E0-04 Q15 / DEC-1032).
        })
        .await
        {
            Ok(()) => self.platform.loops_on.store(true, Ordering::Release),
            Err(e) => tracing::warn!(error = %e, "the Platform sync loops did not start"),
        }
        true
    }

    /// Runs `job` for every wallet at once; `since` starts the bring-up
    /// budgets. `false` when cancelled; the wallets' tasks have ended either
    /// way.
    async fn for_wallets(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
        wallets: Vec<WalletId>,
        job: Job,
        since: Instant,
        cancel: &mut watch::Receiver<bool>,
    ) -> bool {
        let mut set = JoinSet::new();
        let mut owners = HashMap::new();
        for id in wallets {
            let (this, manager) = (Arc::clone(self), Arc::clone(manager));
            let task = set.spawn(async move {
                match job {
                    Job::BringUp => this.bring_up_wallet(&manager, id, since, false).await,
                    Job::Retry | Job::Look => {
                        this.bring_up_wallet(&manager, id, since, true).await;
                    }
                    Job::Unlock => this.after_unlock(&manager, id).await,
                    Job::Drain => this.after_contact_accounts_queued(&manager, id).await,
                    Job::Names(epoch) => this.names_pass(&manager, id, epoch).await,
                    Job::Contests => {
                        let pass = this.contest_pass(&manager, id);
                        if tokio::time::timeout(contest_watch::PASS_BUDGET, pass)
                            .await
                            .is_err()
                        {
                            tracing::info!(wallet_id = %id, "contest watch pass over its budget");
                        }
                    }
                }
            });
            owners.insert(task.id(), id);
            guard(&self.platform.tasks).insert(id, task);
        }
        let done = loop {
            tokio::select! {
                biased;
                () = until(cancel, |c| *c) => {
                    set.shutdown().await;
                    break false;
                }
                next = set.join_next_with_id() => {
                    let (task, failed) = match next {
                        None => break true,
                        Some(Ok((task, ()))) => (task, None),
                        Some(Err(e)) => (e.id(), Some(e)),
                    };
                    let Some(id) = owners.remove(&task) else { continue };
                    self.platform.untrack(id, task);
                    if matches!(job, Job::Retry) {
                        self.platform.rerun_ended(id);
                    }
                    if let Some(e) = failed
                        && e.is_panic()
                    {
                        tracing::warn!(wallet_id = %id, error = %e, "a wallet's Platform task panicked");
                        // A names or contest pass leaves the bring-up's
                        // answer standing.
                        if matches!(job, Job::BringUp | Job::Retry | Job::Look | Job::Unlock)
                            && let Some(entry) = self.platform.write_startup().get_mut(&id)
                        {
                            entry.startup = StartupStatus::NotRun;
                        }
                    }
                }
            }
        };
        for (task, id) in owners {
            self.platform.untrack(id, task);
            if matches!(job, Job::Retry) {
                self.platform.rerun_ended(id);
            }
        }
        done
    }

    /// One wallet's bring-up (§3.2): skipped for a watch-only wallet and for
    /// one that Platform proved recently has no identity and has none on
    /// file. Its budget, counted from `since`, bounds all of it, the reads
    /// and the key acquisition included (review r1 M3).
    ///
    /// `rerun`: a flow held on the last outcome asked for it, or a later look
    /// ([`Looks`]). Nothing waits for SPV then, so it gets the library's
    /// budget even for a wallet created here, and it runs whatever Platform
    /// proved before: the flow needs this session's answer.
    async fn bring_up_wallet(
        self: &Arc<Self>,
        manager: &Manager,
        id: WalletId,
        since: Instant,
        rerun: bool,
    ) {
        match self
            .platform
            .admit(&id, || self.vault.has_wallet_secret(&id.0))
        {
            // A restore of it has not committed; it is readmitted when the
            // last one ends.
            None => return,
            Some(false) => {
                self.platform
                    .record(id, DashPayStartup::new(StartupStatus::NotRun, true));
                return;
            }
            Some(true) => {}
        }
        // Begun before SPV could verify Platform (strict trust): masternode
        // sync runs it again if it ends unanswered, whenever it ends.
        if self.trust.awaits_spv() {
            guard(&self.platform.looked_unverifiable).insert(id);
        }
        // A rerun repeats no notice of an outcome it only confirms.
        let last = rerun
            .then(|| self.platform.startup_of(&id).map(|s| s.startup))
            .flatten();
        self.note_first_bring_up(id).await;
        // The budget is known once the markers are read (a rerun's at
        // once); until then the shorter one bounds reading them.
        let prelude = async {
            (
                local_identity(manager, id).await,
                self.bring_up_markers(id).await,
            )
        };
        let first_budget = if rerun {
            DEFAULT_STARTUP_BUDGET
        } else {
            CREATED_HERE_BUDGET
        };
        let Ok((identity, (created_here, proven, asked))) =
            tokio::time::timeout_at((since + first_budget).into(), prelude).await
        else {
            let startup = DashPayStartup::new(StartupStatus::PartialNoIdentity, false);
            self.finish_bring_up(id, startup, since, first_budget, last, None)
                .await;
            return;
        };
        if identity.is_none() && proven && asked.is_none() && !rerun {
            self.platform
                .record(id, DashPayStartup::new(StartupStatus::NotRun, false));
            super::restored_locks::start(self, id);
            return;
        }
        // The update of a takeover under way may land after this looks: the
        // search it asked for stands for the next start.
        let searching = self.platform.identity_checks.searching(id);
        let answers = asked.filter(|_| searching.try_lock().is_ok());
        // A seed not created here with no identity on file: a restore,
        // whose first pass finds what happened before.
        let restore = identity.is_none() && !created_here;
        self.platform.set_status(id, StartupStatus::Starting);
        let budget = if created_here && !rerun {
            CREATED_HERE_BUDGET
        } else {
            DEFAULT_STARTUP_BUDGET
        };
        let deadline = since + budget;
        let lock = *self.platform.lock.borrow();
        // Past the deadline the key work keeps running on the blocking pool,
        // counted, and what it builds is dropped there.
        let keys = tokio::time::timeout_at(deadline.into(), self.bring_up_keys(id)).await;
        #[cfg(test)]
        {
            let pause = guard(&self.platform.pause_after_keys).take();
            if let Some(pause) = pause {
                pause.reached.store(true, Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
        let ended = match &keys {
            Err(_) => Ended::OverBudget,
            Ok(keys) => {
                self.start_recovery_phase(id, restore).await;
                let left = deadline.saturating_duration_since(Instant::now());
                #[cfg(test)]
                let left = guard(&self.platform.platform_budget).map_or(left, |b| left.min(b));
                self.run_subsystems(manager, id, left, keys.as_ref(), lock.locks)
                    .await
            }
        };
        // The vault refused the keys (as opposed to not answering in time).
        let refused = matches!(keys, Ok(None));
        drop(keys);
        // Removed or closed meanwhile: nothing to record.
        if manager.get_wallet(&id.0).await.is_none() {
            self.platform.write_startup().remove(&id);
            return;
        }

        self.watch_given_addresses(manager, id).await;
        let mut startup = DashPayStartup::new(StartupStatus::NotRun, false);
        startup.startup = match ended {
            Ended::Done(Ok(outcome)) => {
                startup.identity = outcome.identity_id.map(|i| i.to_string(Encoding::Base58));
                startup.contact_accounts_pending =
                    u32::try_from(outcome.contact_accounts_pending).unwrap_or(u32::MAX);
                startup.identity_scan_incomplete = outcome.identity_scan_incomplete;
                outcome.status.into()
            }
            Ended::Done(Err(e)) => {
                tracing::warn!(wallet_id = %id, error = %e, "DashPay bring-up refused");
                if self.trust.awaits_spv() {
                    guard(&self.platform.looked_unverifiable).insert(id);
                }
                self.platform.write_startup().remove(&id);
                return;
            }
            // Cut off: what the run left on file is all there is to know.
            Ended::OverBudget | Ended::Locked => {
                startup.identity = local_identity(manager, id).await;
                match (ended, &startup.identity) {
                    (Ended::Locked, _) => StartupStatus::IdentityUnsettled,
                    (_, Some(_)) => StartupStatus::PartialAccountsPending,
                    (_, None) => StartupStatus::PartialNoIdentity,
                }
            }
        };
        // A lock since the keys were sampled, or keys the vault refused,
        // leaves anything short of a settled answer for the first unlock to
        // run again: the library may have answered from a key the lock had
        // already ended (review r1 M5).
        let locked_since = self.platform.lock.borrow().locks != lock.locks;
        let settled = matches!(
            startup.startup,
            StartupStatus::Ready | StartupStatus::NoIdentity
        );
        if !settled && (refused || locked_since) {
            startup.startup = if refused && lock.prompt_free && !locked_since {
                // The vault served no key although it needs no prompt:
                // nothing an unlock would change.
                StartupStatus::DiscoveryFailed
            } else {
                StartupStatus::IdentityUnsettled
            };
        }
        // Identities found where none were on file: a restore or a seed used
        // elsewhere. Their names get a full pass right after (DP1-05).
        if identity.is_none() && startup.identity.is_some() {
            self.platform.recovery.names_due(id);
        }
        let has_identity = startup.identity.is_some();
        self.finish_bring_up(id, startup, since, budget, last, answers)
            .await;
        self.load_identity_choices(id).await;
        self.load_payment_locks(id).await;
        self.refresh_identities(manager, id).await;
        // A restore's private details, and their state, come back here
        // (DP2-04), after the bring-up; the settle checks the seed binding.
        if has_identity && let Some(crypto) = self.prompt_free_crypto(id).await {
            self.settle_later(id, crypto);
        }
        super::restored_locks::start(self, id);
    }

    /// At the Platform pass's admission: a recovery phase starts (catch-up
    /// silence, DASHPAY §2.7; DEC-125, DEC-139, DEC-143) for a restore's
    /// bring-up, and for one of a wallet with identities a discovery stored
    /// that no bring-up has replayed yet, whichever path brought it up (the
    /// bring-up the discovery queued, or the one replacing it after an SPV
    /// restart dropped the queued signal). The discovery marker is consumed
    /// only once the advance has completed: an attempt cancelled before it
    /// (by `stop_spv` during key acquisition, say) leaves the marker for the
    /// next. A plain warm start is no recovery: what arrived while the app
    /// was closed is news.
    async fn start_recovery_phase(&self, id: WalletId, restore: bool) {
        // A failed advance keeps the marker: the next bring-up tries again.
        if (restore || self.platform.recovery.is_discovered(&id)) && self.advance_catch_up(id).await
        {
            self.platform.recovery.consume_discovered(&id);
        }
    }

    /// Records a bring-up's outcome: the proven-absence marker, which answers
    /// the search `asked` for before it began, the notice (not again for a
    /// rerun that ended as the `last` one did) and the status.
    async fn finish_bring_up(
        &self,
        id: WalletId,
        mut startup: DashPayStartup,
        since: Instant,
        budget: Duration,
        last: Option<StartupStatus>,
        answers: Option<String>,
    ) {
        startup.finished_at = Some(unix_now());
        tracing::info!(
            wallet_id = %id,
            status = startup.startup.as_str(),
            elapsed_ms = since.elapsed().as_millis() as u64,
            budget_ms = budget.as_millis() as u64,
            "DashPay bring-up finished"
        );
        if startup.startup == StartupStatus::NoIdentity {
            self.set_bring_up_marker(id, NO_IDENTITY_KEY).await;
            if let Some(asked) = answers {
                self.settle_look_again(id, asked).await;
            }
        }
        if startup.startup.is_incomplete() && last != Some(startup.startup) {
            self.notice_incomplete(id, startup.startup);
        }
        if self.trust.awaits_spv() {
            guard(&self.platform.looked_unverifiable).insert(id);
        }
        self.platform.record(id, startup);
    }

    /// `Notice{DashPayStartupIncomplete}` (DASHPAY §3.7).
    pub(super) fn notice_incomplete(&self, id: WalletId, status: StartupStatus) {
        self.sink.emit(EngineEvent::Notice {
            network: Some(self.network.clone()),
            code: NoticeCode::DashPayStartupIncomplete,
            detail: format!("wallet {id}: {}", status.as_str()),
        });
    }

    /// `start_wallet_subsystems` within `budget`, dropped if the vault locks
    /// (its lock count passes `locks`) while it holds `keys`. Without keys
    /// the scan key is unavailable, which the library reports as retryable,
    /// not as a local failure.
    async fn run_subsystems(
        &self,
        manager: &Manager,
        id: WalletId,
        budget: Duration,
        keys: Option<&BringUpKeys>,
        locks: u64,
    ) -> Ended {
        #[cfg(test)]
        if let Some(mock) = self.platform.recovery.mock() {
            let Ok(manager) = self.manager() else {
                return Ended::OverBudget;
            };
            return Ended::Done(mock.bring_up(manager, id).await);
        }
        let resolve = || match keys {
            Some(keys) => keys.scan.resolve(),
            None => Err(ScanKeyError::Unavailable("the vault is locked".into())),
        };
        let call = manager.start_wallet_subsystems(
            &id.0,
            Some(&resolve),
            keys.map(|k| &k.crypto),
            // No identity signer: the DIP-15 auto-accept pass submits state
            // transitions, which an unattended bring-up never does (§2.6).
            None::<&VaultIdentitySigner>,
            WalletStartupOptions {
                budget,
                gap_limit: None,
            },
        );
        let mut before = None;
        let call = async {
            // The indexes the scan does not reach on its own.
            let from = IdentityDiscoveryOptions::default().gap_limit;
            let open = (open_indexes(manager, id).await.iter()).any(|index| *index >= from);
            if open {
                before = Some(wallet_identities(manager, id).await);
            }
            // The key is built only for these reads, as the library does.
            match keys.filter(|_| open).map(|k| k.scan.resolve()) {
                Some(Ok(master)) => {
                    self.beside_open_indexes(manager, id, from, &master, call)
                        .await
                }
                _ => call.await,
            }
        };
        let mut lock = self.platform.lock.subscribe();
        let locked = async {
            match keys {
                Some(_) => until(&mut lock, |v| v.locks != locks).await,
                None => std::future::pending().await,
            }
        };
        // The lock first: a key the lock ended can make the call answer at
        // once, and both are then ready (review r1 M5).
        let mut ended = tokio::select! {
            biased;
            () = locked => Ended::Locked,
            ended = tokio::time::timeout(budget + BUDGET_SLACK, call) => match ended {
                Ok(result) => Ended::Done(result.map_err(EngineError::from)),
                Err(_) => Ended::OverBudget,
            },
        };
        let Some(before) = before else {
            return ended;
        };
        // The first identity gets the rest of a recovery from this bring-up;
        // another one, or one this bring-up missed, from the next, as one
        // that a search finds.
        let first = before.is_empty()
            && matches!(&ended, Ended::Done(Ok(outcome)) if outcome.identity_id.is_some());
        let queued = !first && self.queue_discovered(manager, id, &before).await > 0;
        if let Ended::Done(Ok(outcome)) = &mut ended
            && !queued
            && !scan_is_incomplete(manager, id).await
        {
            settle_scan(outcome);
        }
        ended
    }

    /// The bring-up's providers, or `None` unless the vault is prompt-free.
    async fn bring_up_keys(&self, id: WalletId) -> Option<BringUpKeys> {
        self.platform
            .key_work
            .run(self.vault.clone(), move |vault| {
                Ok(BringUpKeys {
                    crypto: background_contact_crypto(vault, id)?,
                    scan: unattended_scan_key(vault, id)?,
                })
            })
            .await
    }

    /// The unlock drain for one wallet (§3.2): the bring-up again if it left
    /// the identity unsettled, otherwise the seed-gated contact-crypto drain;
    /// then `reconcile_dashpay_rescan`, so payments to contacts whose
    /// accounts appear only now are found by a rescan.
    pub(super) async fn after_unlock(self: &Arc<Self>, manager: &Manager, id: WalletId) {
        // No seed, a restore not committed yet, or a signal from an unlock
        // the vault has since locked again.
        let admitted = self
            .platform
            .admit(&id, || self.vault.has_wallet_secret(&id.0));
        let lock = *self.platform.lock.borrow();
        if admitted != Some(true) || !lock.prompt_free {
            return;
        }
        let unsettled = self
            .platform
            .startup_of(&id)
            .is_some_and(|s| s.startup == StartupStatus::IdentityUnsettled);
        if unsettled {
            self.bring_up_wallet(manager, id, Instant::now(), false)
                .await;
        } else {
            let since = Instant::now();
            let drain = self.drain_contact_crypto(manager, id, true).await;
            super::restored_locks::start(self, id);
            if drain.finished() {
                let budget = pass_budget(since.elapsed(), drain.progressed());
                self.settle_contact_accounts(manager, id, budget).await;
            }
        }
        self.reconcile_rescan(manager, id).await;
    }

    /// A sync queued a contact's account build: drained now, as an unlock
    /// drains it, while the vault is prompt-free; otherwise, or when the
    /// drain fails, it stays queued for the next unlock, and a failed one
    /// holds back the next for [`super::runtime::CONTACT_DRAIN_BACKOFF`].
    /// Unlike an unlock, it never runs an unsettled bring-up again: only a
    /// lock leaves a bring-up unsettled, and the unlock after it reruns it.
    async fn after_contact_accounts_queued(self: &Arc<Self>, manager: &Manager, id: WalletId) {
        #[cfg(test)]
        let pause = guard(&self.platform.pause_contact_drain).take();
        #[cfg(test)]
        if let Some(pause) = pause {
            pause.reached.store(true, Ordering::SeqCst);
            pause.release.notified().await;
        }
        self.platform.contact_drain_started(id);
        let admitted = self
            .platform
            .admit(&id, || self.vault.has_wallet_secret(&id.0));
        if admitted != Some(true) || !self.platform.lock.borrow().prompt_free {
            return;
        }
        let since = Instant::now();
        let drain = self.drain_contact_crypto(manager, id, false).await;
        self.platform
            .contact_drain_ended(id, drain.finished(), drain.built());
        if drain.finished() {
            let budget = pass_budget(since.elapsed(), drain.progressed());
            self.settle_contact_accounts(manager, id, budget).await;
        }
        self.reconcile_rescan(manager, id).await;
    }

    /// Every contact account is built: a bring-up that ended before that is
    /// [`StartupStatus::Ready`] after all, once a contact-request pass
    /// completes and queues nothing more (the library's own rule for it).
    /// `budget` is the pass's ([`pass_budget`]).
    async fn settle_contact_accounts(
        &self,
        manager: &Manager,
        id: WalletId,
        budget: Option<Duration>,
    ) {
        let pending = |s: &DashPayStartup| s.startup == StartupStatus::PartialAccountsPending;
        if !self.platform.startup_of(&id).is_some_and(|s| pending(&s)) {
            return;
        }
        let Some(wallet) = manager.get_wallet(&id.0).await else {
            return;
        };
        let identity = wallet.identity();
        let dashpay = identity.dashpay();
        let Some(budget) = budget else {
            self.platform.contact_accounts_queued(id);
            return;
        };
        let pass = tokio::time::timeout(budget, dashpay.sync_contact_requests_reporting());
        let complete = matches!(&pass.await, Ok(Ok(report)) if report.is_complete());
        #[cfg(test)]
        let complete = complete || self.platform.contact_pass_completes.load(Ordering::SeqCst);
        self.platform.contact_pass_ended(id, complete);
        if !complete || dashpay.pending_contact_crypto_count().await > 0 {
            return;
        }
        let scan_incomplete = {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            wm.get_wallet_info(&id.0)
                .is_some_and(|i| i.identity_manager.identity_scan_is_incomplete(&id.0))
        };
        if let Some(entry) = self.platform.write_startup().get_mut(&id)
            && pending(entry)
        {
            entry.identity_scan_incomplete = scan_incomplete;
            entry.startup = if scan_incomplete {
                StartupStatus::IdentityScanIncomplete
            } else {
                StartupStatus::Ready
            };
            tracing::info!(wallet_id = %id, status = entry.startup.as_str(), "the contact accounts are built");
        }
    }

    /// Asks again for the contact pass that settles a bring-up whose accounts
    /// are all built. Accounts still queued are the sweeps' to ask for.
    pub(super) async fn ask_for_contact_pass(&self, manager: &Manager) {
        if self.trust.awaits_spv() || !self.platform.lock.borrow().prompt_free {
            return;
        }
        for id in manager.wallet_ids().await.into_iter().map(WalletId) {
            let open = (self.platform.startup_of(&id))
                .is_some_and(|s| s.startup == StartupStatus::PartialAccountsPending);
            if !open || self.platform.contact_pass_waits(&id) {
                continue;
            }
            let Some(wallet) = manager.get_wallet(&id.0).await else {
                continue;
            };
            let queued = (wallet.identity().dashpay())
                .pending_contact_crypto_count()
                .await;
            if queued == 0 {
                self.platform.contact_accounts_queued(id);
            }
        }
    }

    pub(crate) async fn reconcile_rescan(&self, manager: &Manager, id: WalletId) {
        self.watch_given_addresses(manager, id).await;
        let Some(wallet) = manager.get_wallet(&id.0).await else {
            return;
        };
        match wallet.identity().dashpay().reconcile_dashpay_rescan().await {
            Ok(Some(floor)) => {
                tracing::info!(wallet_id = %id, floor, "DIP-15 rescan scheduled for new contact accounts");
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(wallet_id = %id, error = %e, "DIP-15 rescan reconcile failed"),
        }
    }

    /// The seed-gated contact-crypto drain. `notice_again`: a seed mismatch
    /// already reported is reported again.
    async fn drain_contact_crypto(
        self: &Arc<Self>,
        manager: &Manager,
        id: WalletId,
        notice_again: bool,
    ) -> ContactDrain {
        #[cfg(test)]
        self.platform
            .contact_drains_run
            .fetch_add(1, Ordering::SeqCst);
        let Some(wallet) = manager.get_wallet(&id.0).await else {
            return ContactDrain::REFUSED;
        };
        let locks = self.platform.lock.borrow().locks;
        let Some(crypto) = self.contact_crypto(id).await else {
            return ContactDrain::REFUSED;
        };
        let before = wallet
            .identity()
            .dashpay()
            .pending_contact_crypto_count()
            .await;
        let deadline = Instant::now() + DEFAULT_STARTUP_BUDGET;
        let mut lock = self.platform.lock.subscribe();
        let drained = tokio::select! {
            drained = wallet.drain_pending_contact_crypto_verified(
                &crypto,
                None::<&VaultIdentitySigner>,
                Some(deadline),
            ) => match drained {
                Ok(drained) => {
                    // It built something, so the seed is this wallet's: the
                    // bring-up's check had only run out of time.
                    if drained > 0
                        && let Some(entry) = self.platform.write_startup().get_mut(&id)
                        && entry.startup == StartupStatus::SeedBindingUnverified
                    {
                        entry.startup = StartupStatus::PartialAccountsPending;
                    }
                    Some(drained)
                }
                Err(e @ PlatformWalletError::SeedMismatch { .. }) => {
                    let known = !notice_again
                        && (self.platform.startup_of(&id))
                            .is_some_and(|s| s.startup == StartupStatus::SeedBindingUnverified);
                    tracing::error!(wallet_id = %id, error = %e, "the vault's seed does not bind this wallet");
                    self.platform.set_status(id, StartupStatus::SeedBindingUnverified);
                    if !known {
                        self.notice_incomplete(id, StartupStatus::SeedBindingUnverified);
                    }
                    None
                }
                // Unanswered in time, or the vault locked: still queued for
                // the next drain.
                Err(e) => {
                    tracing::warn!(wallet_id = %id, error = %e, "contact-crypto drain refused");
                    None
                }
            },
            () = until(&mut lock, |v| v.locks != locks) => return ContactDrain::REFUSED,
        };
        let pending = wallet
            .identity()
            .dashpay()
            .pending_contact_crypto_count()
            .await;
        if let Some(entry) = self.platform.write_startup().get_mut(&id) {
            entry.contact_accounts_pending = u32::try_from(pending).unwrap_or(u32::MAX);
        }
        // The settle checks the seed binding itself: a drain of an empty
        // queue checks nothing.
        self.settle_later(id, crypto);
        ContactDrain {
            answered: drained.is_some(),
            drained: drained.unwrap_or(0),
            before,
            left: pending,
        }
    }

    /// The vault's DashPay crypto for wallet `id`
    /// ([`background_contact_crypto`]), off the runtime.
    async fn contact_crypto(&self, id: WalletId) -> Option<VaultContactCrypto> {
        self.platform
            .key_work
            .run(self.vault.clone(), move |vault| {
                background_contact_crypto(vault, id)
            })
            .await
    }

    /// [`Self::contact_crypto`]; `None` while it would need a prompt.
    pub(super) async fn prompt_free_crypto(&self, id: WalletId) -> Option<VaultContactCrypto> {
        if !self.platform.lock.borrow().prompt_free {
            return None;
        }
        self.contact_crypto(id).await
    }

    /// (created here, Platform proved no identity within
    /// [`NO_IDENTITY_TTL`], the search asked for since) from the wallet's
    /// local settings. A read error counts as none of them: the longer
    /// budget, and a bring-up that runs.
    async fn bring_up_markers(&self, id: WalletId) -> (bool, bool, Option<String>) {
        let read = self.appdb_op(move |db| {
            let (created_here, until) = read_bring_up_markers(db, id)?;
            let scope = dw_appdb::local_scope(&id.to_string());
            let asked = db.setting(&scope, LOOK_AGAIN_KEY)?;
            Ok((created_here, until.is_some(), asked))
        });
        read.await.unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %id, error = %e, "could not read the bring-up markers");
            (false, false, None)
        })
    }

    async fn set_bring_up_marker(&self, id: WalletId, key: &'static str) {
        let scope = dw_appdb::local_scope(&id.to_string());
        let now = unix_now().to_string();
        if let Err(e) = self
            .appdb_op(move |db| db.set_setting(&scope, key, Some(&now)))
            .await
        {
            tracing::warn!(wallet_id = %id, key, error = %e, "could not store a bring-up marker");
        }
    }

    /// Records that `id` was created here: its bring-up gets
    /// [`CREATED_HERE_BUDGET`]. Not carried by a `.dwbackup`, so a restore
    /// elsewhere gets the full budget.
    pub(crate) async fn mark_created_here(&self, id: WalletId) {
        self.set_bring_up_marker(id, CREATED_HERE_KEY).await;
    }

    /// Records that `id`'s phrase was generated here ([`GENERATED_HERE_KEY`]).
    pub(crate) async fn mark_generated_here(&self, id: WalletId) {
        self.set_bring_up_marker(id, GENERATED_HERE_KEY).await;
    }

    /// Whether this device made `id`'s phrase.
    pub(crate) async fn made_here(&self, id: WalletId) -> Result<bool, EngineError> {
        let scope = dw_appdb::local_scope(&id.to_string());
        self.appdb_op(move |db| {
            Ok(db.setting(&scope, CREATED_HERE_KEY)?.is_some()
                || db.setting(&scope, GENERATED_HERE_KEY)?.is_some())
        })
        .await
    }

    /// Before wallet `id` is added: forgets what was only true with the wallet
    /// store it had before, if that was lost. That this device made it, what was
    /// proven of it since, and how far and for whom its blocks were scanned. Its
    /// contacts' payment locks are older than the wallet then, and the network's
    /// answers to its payments are over, as in a restore.
    pub(crate) async fn forget_lost_store(&self, id: WalletId) -> Result<(), EngineError> {
        let wallet = id.to_string();
        self.appdb_op(move |db| {
            let local = dw_appdb::local_scope(&wallet);
            let holds: Vec<_> =
                db.settings_with_prefix_lossy(&wallet, crate::rescan_hold::RESCAN_HOLD_PREFIX)?;
            let writes: Vec<_> = [
                CREATED_HERE_KEY,
                GENERATED_HERE_KEY,
                NO_IDENTITY_KEY,
                crate::contact_coverage::KEY,
                crate::scanned_block::KEY,
                crate::scanned_before::KEY,
                crate::keys::UPGRADE_REPLAY_SETTING,
            ]
            .into_iter()
            .map(|key| (local.as_str(), key, None))
            .chain([(wallet.as_str(), crate::replay_record::KEY, None)])
            .chain((holds.iter()).map(|(key, _)| (wallet.as_str(), key.as_str(), None)))
            .collect();
            db.age_dp_payment_locks(&wallet)?;
            let text = dw_appdb::SqlValue::Text;
            let rows = (db.settings_with_prefix_lossy(&wallet, "")?.into_iter())
                .filter_map(|(key, value)| Some(vec![text(key), text(value?)]))
                .collect();
            let mut kept = [dw_appdb::TableRows {
                table: "settings_kv".into(),
                columns: vec!["key".into(), "value".into()],
                rows,
            }];
            crate::backup::answers_are_over(&mut kept);
            let answers: Vec<_> = (kept[0].rows.iter())
                .filter_map(|row| match &row[..] {
                    [
                        dw_appdb::SqlValue::Text(key),
                        dw_appdb::SqlValue::Text(value),
                    ] if key.starts_with(super::abandoned_payment::ANSWERED_PREFIX) => {
                        Some((wallet.as_str(), key.as_str(), Some(value.as_str())))
                    }
                    _ => None,
                })
                .collect();
            let writes: Vec<_> = writes.into_iter().chain(answers).collect();
            db.set_scoped_settings_durable(&writes)
        })
        .await
    }

    /// Forgets that Platform proved `id` owns no identity: a search found one.
    pub(crate) async fn forget_proven_absence(&self, id: WalletId) -> Result<(), EngineError> {
        let scope = dw_appdb::local_scope(&id.to_string());
        self.appdb_op(move |db| db.set_setting(&scope, NO_IDENTITY_KEY, None))
            .await
    }

    /// The next bring-up of `id` runs discovery again: `discover_identities`,
    /// DP6-01's "find" (E0-05 r1 ruling), and a takeover about to be sent, so
    /// durable against power loss once this returns. The proof stays until
    /// something is found, or a find that finds nothing would take the offer
    /// to register away.
    pub(crate) async fn look_again(&self, id: WalletId) -> Result<(), EngineError> {
        let scope = dw_appdb::local_scope(&id.to_string());
        let ask = hex::encode(rand::random::<[u8; 16]>());
        self.appdb_op(move |db| db.set_setting_durable(&scope, LOOK_AGAIN_KEY, Some(&ask)))
            .await
    }

    /// A bring-up answered the [`Self::look_again`] that wrote `asked`; one
    /// made since stands.
    async fn settle_look_again(&self, id: WalletId, asked: String) {
        let scope = dw_appdb::local_scope(&id.to_string());
        let settled = self.appdb_op(move |db| {
            db.set_scoped_settings_if_durable(
                Some((&scope, LOOK_AGAIN_KEY, Some(&asked))),
                &[(&scope, LOOK_AGAIN_KEY, None)],
            )
        });
        if let Err(e) = settled.await {
            tracing::warn!(wallet_id = %id, error = %e, "could not settle the search to run again");
        }
    }
}

/// The last open identity index was answered after the library looked: what it
/// would have said since. It ranks an open index last, so nothing else is
/// left where it names that.
pub(super) fn settle_scan(outcome: &mut WalletStartupOutcome) {
    outcome.identity_scan_incomplete = false;
    if outcome.status == WalletStartupStatus::IdentityScanIncomplete {
        outcome.status = WalletStartupStatus::Ready;
    }
}

/// (created here, until when Platform's proof of no identity holds: `None`
/// without one or past [`NO_IDENTITY_TTL`], unix seconds), as the bring-up
/// and `DashPay::status` read them.
pub(super) fn read_bring_up_markers(
    db: &dw_appdb::AppDb,
    id: WalletId,
) -> Result<(bool, Option<u64>), dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&id.to_string());
    let proven_at = db.setting(&scope, NO_IDENTITY_KEY)?;
    Ok((
        db.setting(&scope, CREATED_HERE_KEY)?.is_some(),
        proven_at
            .and_then(|at| at.parse::<u64>().ok())
            .map(|at| at.saturating_add(NO_IDENTITY_TTL.as_secs()))
            .filter(|&until| unix_now() < until),
    ))
}

/// Quiesces the five loops (the shielded one runs on an active network
/// only, and quiesces at once otherwise); the names of those whose pass did
/// not drain within the library's budget (review r1 M1: the library asks
/// its caller to fail closed then).
async fn undrained_loops(manager: &Manager) -> Vec<&'static str> {
    let (identity, dashpay, dpns, addresses, shielded) = tokio::join!(
        manager.identity_sync().quiesce(),
        manager.dashpay_sync().quiesce(),
        manager.dpns_sync().quiesce(),
        manager.platform_address_sync().quiesce(),
        manager.shielded_sync().quiesce(),
    );
    [
        ("identity_sync", identity),
        ("dashpay_sync", dashpay),
        ("dpns_sync", dpns),
        ("platform_address_sync", addresses),
        ("shielded_sync", shielded),
    ]
    .into_iter()
    .filter_map(|(name, drained)| (!drained).then_some(name))
    .collect()
}

/// The DashPay crypto provider of unattended work: the bring-up and the
/// unlock drain. Built from the vault's prompt-free signer, so it exists only
/// while the vault is unlocked with scope Full or unencrypted. E0-04 replaces
/// the body with the background lease's signer (E0-04 design §4.5); the
/// callers stay as they are.
fn background_contact_crypto(
    vault: &dw_vault::Vault,
    id: WalletId,
) -> Result<VaultContactCrypto, EngineError> {
    VaultContactCrypto::new(vault.dashpay_crypto_signer(&id.0)?)
}

/// The identity-scan key of an unattended bring-up, under an `IdentityScan`
/// grant the engine authorizes itself (E0-04 design §3.2); that works only
/// while the vault is prompt-free (dw-vault `Vault::scan_key`), and its token
/// carries the vault's key, so it needs no hold.
pub(super) fn unattended_scan_key(
    vault: &dw_vault::Vault,
    id: WalletId,
) -> Result<VaultScanKey, EngineError> {
    let grant = vault.authorize(GrantPurpose::IdentityScan, Some(&id.0), Credential::None)?;
    let token = vault.redeem_grant(&grant.id, GrantKind::IdentityScan, Some(&id.0))?;
    Ok(VaultScanKey::new(vault.scan_key(&id.0, &token)?))
}

/// Waits until `rx`'s value satisfies `f`, or its sender is gone. The guard
/// `wait_for` returns stays in here: it must not live across an await.
pub(super) async fn until<T>(rx: &mut watch::Receiver<T>, f: impl FnMut(&T) -> bool) {
    let _ = rx.wait_for(f).await;
}

/// Base58 id of the first identity the wallet has on file.
async fn local_identity(manager: &Manager, id: WalletId) -> Option<String> {
    let wm = manager.wallet_manager_arc();
    let wm = wm.read().await;
    let info = wm.get_wallet_info(&id.0)?;
    info.identity_manager
        .wallet_identity_ids(&id.0)
        .into_iter()
        .next()
        .map(|identity| identity.to_string(Encoding::Base58))
}

/// Ends its refresh ask when dropped: a refresh's task ends it however it
/// ends, a panic included.
struct EndsRefreshing(std::sync::Weak<NetworkSession>, RefreshAsk);

impl Drop for EndsRefreshing {
    fn drop(&mut self) {
        if let Some(session) = self.0.upgrade() {
            session.platform.shielded_refreshes.end(self.1);
        }
    }
}
