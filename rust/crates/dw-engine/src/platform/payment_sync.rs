//! A payment that first moves Dash from the Shielded or the Platform balance
//! to the Dash wallet needs the sync for its second step: with SPV off the
//! wallet never sees that Dash come in, and no Platform proof confirms the
//! move. During a rescan the wallet's spends are refused
//! ([`NetworkSession::replay_guard`]), so the second step is too. Each such
//! move is refused before its grant is redeemed, unless it is the user's own,
//! and once more right before it leaves if a rescan began meanwhile.
//!
//! From then until it is sent such a payment waits for its Dash
//! ([`NetworkSession::payment_waits`]). A host that stops the sync by itself, for
//! the connection's cost, asks for it with [`NetworkSession::hold_sync`], which
//! never comes between a payment's two steps.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard as StdMutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::MutexGuard;

use super::errors::PlatformError;
use super::incoming::PurchaseIntent;
use super::startup_status::SpvState;
use crate::session::Manager;
use crate::{EngineError, NetworkSession, WalletId};
use dw_vault::LockState;

/// What a move to the wallet's own Dash wallet is for. Every caller says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovePurpose {
    /// A payment waits for this Dash.
    Payment,
    /// The user's own move, or a payment that is done with it: it may go while
    /// the sync is off, and the wallet shows it once the sync runs again.
    Own,
}

/// What a move from Shielded is for ([`super::DashPay::shielded_move`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveFor {
    /// This payment waits for the Dash, which is found
    /// by it again after a restart.
    Purchase(PurchaseIntent),
    Payment,
    /// The user's own move, with what its review showed.
    Own(Option<ReviewedMove>),
}

impl MoveFor {
    pub(super) fn split(self) -> (MovePurpose, Option<PurchaseIntent>, Option<ReviewedMove>) {
        match self {
            Self::Purchase(purchase) => (MovePurpose::Payment, Some(purchase), None),
            Self::Payment => (MovePurpose::Payment, None, None),
            Self::Own(reviewed) => (MovePurpose::Own, None, reviewed),
        }
    }
}

/// What the quote the user approved takes and brings, and in how many parts. A
/// move that would come to anything else by now, more or less, is refused
/// before its grant is spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewedMove {
    pub total_credits: u64,
    /// What reaches the Dash wallet; `None` for a move to Platform.
    pub expected_duffs: Option<u64>,
    /// In how many transitions.
    pub transitions: u32,
}

impl ReviewedMove {
    pub(super) fn check(self, now: &super::ShieldedSpendQuote) -> Result<(), super::ShieldedError> {
        let now = Self {
            total_credits: now.total_credits,
            expected_duffs: now.expected_duffs,
            transitions: now.transitions,
        };
        if self == now {
            Ok(())
        } else {
            Err(super::ShieldedError::CoinsChanged)
        }
    }
}

/// Whether a payment that waits for Dash on its way can start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentSync {
    /// The sync runs, with or without peers: the Dash shows once it is in.
    Ready,
    /// It starts, or starts again, and is there in a moment.
    Starting,
    /// It starts, or starts again, and looks through the stored blocks first:
    /// that can take minutes.
    Checking,
    /// It is off, and nothing starts it: its start or its run failed, or it was
    /// stopped.
    Stopped,
    /// It runs, and the wallet is scanned again: until that is done nothing of
    /// it is spent. It ends by itself, which can take hours.
    Rescanning,
    /// The user stopped a rescan part way: it has to run again first.
    RescanInterrupted,
    /// Coins a chain reorganization gave back are held until a rescan.
    RescanFirst,
    /// The host keeps it off, or is about to stop it, until the connection costs
    /// nothing ([`NetworkSession::hold_sync`]).
    OnHold,
}

impl PaymentSync {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Starting => "starting",
            Self::Checking => "checking",
            Self::Stopped => "stopped",
            Self::Rescanning => "rescanning",
            Self::RescanInterrupted => "rescanInterrupted",
            Self::RescanFirst => "rescanFirst",
            Self::OnHold => "onHold",
        }
    }
}

/// How long a payment may wait for its Dash, once that was moved, and keep a sync
/// that is to stop running: as long as the page waits at most, and a minute to
/// sign it.
const LONGEST_WAIT: Duration = Duration::from_secs(660);

/// A payment that waits for Dash on its way to the Dash wallet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// Signed from this draft ([`crate::TxDraft::id`]) once the Dash is in.
    Draft(u64),
    /// Send's payment in two steps ([`Self::route`]).
    Route([u8; 32]),
}

impl Waiting {
    /// Send's payment `id` of `wallet` in two steps.
    pub fn route(wallet: WalletId, id: &str) -> Self {
        Self::Route(crate::send::route::route_key(wallet, id))
    }
}

pub(crate) struct Wait {
    what: Waiting,
    wallet: WalletId,
    began: Instant,
    /// Since when its time runs.
    since: Instant,
    /// The other clock stands still while a phone sleeps.
    at: SystemTime,
}

impl Wait {
    fn over(&self, now: Instant, at: SystemTime) -> bool {
        let slept = at.duration_since(self.at).unwrap_or_default();
        now.saturating_duration_since(self.since).max(slept) >= LONGEST_WAIT
    }
}

/// dash-spv's own loop, which ends by itself while its client stays started:
/// for good when it fails, which it reports (`SessionHub::on_error`), and for
/// a moment to follow a fork or to fetch damaged data again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncLoop {
    Runs,
    Failed,
    Recovers,
}

impl SyncLoop {
    fn of(running: bool, failed: bool) -> Self {
        match (running, failed) {
            (true, _) => Self::Runs,
            (false, true) => Self::Failed,
            (false, false) => Self::Recovers,
        }
    }
}

impl NetworkSession {
    /// [`PaymentSync`] of `wallet` now.
    pub async fn payment_sync(&self, wallet: WalletId) -> Result<PaymentSync, EngineError> {
        let _op = self.enter().await?;
        let held = self.platform.lifecycle.try_lock();
        let sync = match held {
            _ if self.on_hold_for(wallet) => PaymentSync::OnHold,
            Ok(_held) => self.payment_sync_held()?,
            Err(_) => self.starting(),
        };
        if sync != PaymentSync::Ready {
            return Ok(sync);
        }
        match self.scanned(wallet, 0).await {
            // The move says so itself (`platform.restored`).
            Err(EngineError::Restored) => Ok(PaymentSync::Ready),
            scanned => Ok(scanned?.err().unwrap_or(PaymentSync::Ready)),
        }
    }

    /// The height `wallet` is scanned to, or what of its rescan refuses a spend,
    /// by the spends' own rule. `floor`: an earlier answer, below which a rescan
    /// began since.
    async fn scanned(
        &self,
        wallet: WalletId,
        floor: u32,
    ) -> Result<Result<u32, PaymentSync>, EngineError> {
        Ok(Err(match self.replay_guard(wallet, floor).await {
            Ok(height) => return Ok(Ok(height)),
            Err(EngineError::RescanInProgress) => PaymentSync::Rescanning,
            Err(EngineError::RescanInterrupted) => PaymentSync::RescanInterrupted,
            // Held until a rescan covers the fork: also while it does.
            Err(EngineError::RescanFirst(_)) => match self.replay_wait(wallet, floor).await {
                Err(EngineError::RescanInProgress) => PaymentSync::Rescanning,
                Ok(_) | Err(EngineError::RescanInterrupted) => PaymentSync::RescanFirst,
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        }))
    }

    /// Refuses a move of `wallet` for `purpose` that could not go now, before any work is
    /// done for it. No answer for later: [`Self::admit_move`] asks again.
    pub(super) async fn check_move(
        &self,
        wallet: WalletId,
        purpose: MovePurpose,
    ) -> Result<(), PlatformError> {
        self.admit_move(wallet, purpose).await.map(drop)
    }

    /// Lets a move of `wallet` for `purpose` go: with the height the wallet is scanned
    /// to, for [`Self::still_scanned`], and the guard under which SPV neither
    /// stops nor restarts, for its caller to hold until the grant is redeemed.
    /// Never waits for that guard: a stop holds it while it waits for the pass
    /// that the caller's own hold keeps out.
    pub(crate) async fn admit_move(
        &self,
        wallet: WalletId,
        purpose: MovePurpose,
    ) -> Result<Option<(u32, MutexGuard<'_, ()>)>, PlatformError> {
        if purpose == MovePurpose::Own {
            return Ok(None);
        }
        drop(self.admit_sync(wallet)?);
        // Not under that guard: this waits for the wallet.
        let scanned = self.still_scanned(wallet, 0).await?;
        Ok(Some((scanned, self.admit_sync(wallet)?)))
    }

    /// The payment `what` of `wallet` waits from here on for Dash that is on its
    /// way to the Dash wallet, or is about to be: refused as its move would be, and
    /// an earlier wait of it goes on then.
    /// It waits until its broadcast has answered, it can't be signed, its draft is
    /// gone, the vault locks, [`Self::payment_waits_no_more`] or [`LONGEST_WAIT`]
    /// has passed. No host's hold stops the sync meanwhile; while one waits for
    /// that, another payment is refused.
    pub async fn payment_waits(
        &self,
        wallet: WalletId,
        what: Waiting,
    ) -> Result<(), PlatformError> {
        let _op = self.enter().await?;
        let _held = self.admit_move(wallet, MovePurpose::Payment).await?;
        // Under that guard: a hold looks before or after, never in between.
        if self.sync_on_hold() && !self.waiting(|w| w.what == what) {
            return Err(PlatformError::SyncNotReady {
                state: PaymentSync::OnHold,
            });
        }
        self.payment_waits_no_more(what);
        let now = Instant::now();
        waits(self).push(Wait {
            what,
            wallet,
            began: now,
            since: now,
            at: SystemTime::now(),
        });
        Ok(())
    }

    /// A move of `wallet` for `purpose`, asked for at `asked`, went out: its
    /// payment's time begins now.
    pub(crate) fn payment_moved(&self, wallet: WalletId, purpose: MovePurpose, asked: Instant) {
        if purpose == MovePurpose::Payment {
            // The latest of the wallet's by then: it said so right before this move.
            let mut waits = waits(self);
            let own = |w: &&mut Wait| w.wallet == wallet && w.began <= asked;
            if let Some(wait) = waits.iter_mut().rfind(own) {
                (wait.since, wait.at) = (Instant::now(), SystemTime::now());
            }
        }
    }

    pub fn payment_waits_no_more(&self, what: Waiting) {
        waits(self).retain(|w| w.what != what);
    }

    /// The page went: nothing signs from its drafts any more.
    pub fn no_draft_waits(&self) {
        waits(self).retain(|w| !matches!(w.what, Waiting::Draft(_)));
    }

    /// Whether a payment is between its two steps now, or is being sent: that goes on
    /// through a lock. From memory.
    pub fn payment_is_waiting(&self) -> bool {
        self.payment_is_being_sent() || self.waiting(|_| true)
    }

    /// Whether a payment is handed to the network now, or one in two steps waits for
    /// its answer.
    fn payment_is_being_sent(&self) -> bool {
        self.platform.broadcasts.load(Ordering::SeqCst) > 0 || self.hand_over.answer_is_awaited()
    }

    /// Whether anything is on its way that a restart of the sync could cost its
    /// answer: a payment, also one sent again, a Shielded call that signs, or a
    /// call of a move, a top-up, a registration or a withdrawal.
    pub(crate) fn something_is_being_sent(&self) -> bool {
        self.payment_is_being_sent()
            || self.hand_over.runs_again()
            || self.shielded_call_runs()
            || self.leases().map_or(true, |leases| {
                (leases.iter()).any(|lease| lease.call_running || lease.in_flight > 0)
            })
    }

    /// A payment is handed to the network until this is dropped.
    pub(crate) fn payment_broadcasts(&self) -> Broadcasting<'_> {
        self.platform.broadcasts.fetch_add(1, Ordering::SeqCst);
        Broadcasting(&self.platform.broadcasts)
    }

    fn waiting(&self, of: impl Fn(&Wait) -> bool) -> bool {
        let (now, at) = (Instant::now(), SystemTime::now());
        // One that is over stays: its move may return yet ([`Self::payment_moved`]).
        waits(self).iter().any(|w| !w.over(now, at) && of(w))
    }

    /// A lock ends every wait: nobody signs the payment without the user.
    pub(crate) fn note_lock_for_payments(&self, state: LockState) {
        if !matches!(state, LockState::Unlocked | LockState::Unencrypted) {
            waits(self).clear();
        }
    }

    /// Stops the sync for its host, which waits for a connection that costs
    /// nothing, unless a payment is between its two steps or `busy` says that
    /// something else is on its way: `false`, and it runs on. Either way no other
    /// payment that waits for Dash begins until [`Self::set_sync_on_hold`] ends it.
    pub async fn hold_sync(
        self: &Arc<Self>,
        busy: impl Fn() -> bool + Send + 'static,
    ) -> Result<bool, EngineError> {
        self.set_sync_on_hold(true);
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            // Asked without that guard first: a payment's own move only tries it,
            // and a restart of the sync can keep it for minutes.
            if this.payment_is_waiting() || busy() {
                return Ok(false);
            }
            let _lifecycle = this.platform.lifecycle.lock().await;
            if this.payment_is_waiting() || busy() {
                return Ok(false);
            }
            this.stop_spv_held(&manager).await?;
            Ok(true)
        })
        .await
    }

    /// Whether the host keeps the sync off for the connection's cost, or is about
    /// to. It starts and stops nothing.
    pub fn set_sync_on_hold(&self, on: bool) {
        self.platform.sync_on_hold.store(on, Ordering::SeqCst);
    }

    pub(crate) fn sync_on_hold(&self) -> bool {
        self.platform.sync_on_hold.load(Ordering::SeqCst)
    }

    /// Whether the hold keeps a payment of `wallet` back: not the one it waits for.
    fn on_hold_for(&self, wallet: WalletId) -> bool {
        self.sync_on_hold() && !self.waiting(|w| w.wallet == wallet)
    }

    /// Asked again of a move let go with `wallet` scanned to `scanned`, right before
    /// its transition leaves: redeeming the grant and proving the move take their
    /// time, and a rescan can begin meanwhile. The grant is spent by then.
    pub(super) async fn still_scanned(
        &self,
        wallet: WalletId,
        scanned: u32,
    ) -> Result<u32, PlatformError> {
        (self.scanned(wallet, scanned).await?)
            .map_err(|state| PlatformError::SyncNotReady { state })
    }

    fn admit_sync(&self, wallet: WalletId) -> Result<MutexGuard<'_, ()>, PlatformError> {
        if self.on_hold_for(wallet) {
            return Err(PlatformError::SyncNotReady {
                state: PaymentSync::OnHold,
            });
        }
        let Ok(held) = self.platform.lifecycle.try_lock() else {
            return Err(PlatformError::SyncNotReady {
                state: self.starting(),
            });
        };
        match self.payment_sync_held().map_err(PlatformError::from)? {
            PaymentSync::Ready => Ok(held),
            state => Err(PlatformError::SyncNotReady { state }),
        }
    }

    fn payment_sync_held(&self) -> Result<PaymentSync, EngineError> {
        let manager = self.manager()?;
        Ok(match self.platform_spv_state(&manager) {
            SpvState::Running => match self.sync_loop(&manager) {
                SyncLoop::Runs => PaymentSync::Ready,
                SyncLoop::Failed => PaymentSync::Stopped,
                SyncLoop::Recovers => self.starting(),
            },
            SpvState::Stopped if self.sync_on_hold() => PaymentSync::OnHold,
            SpvState::Stopped => PaymentSync::Stopped,
            SpvState::Starting => self.starting(),
        })
    }

    /// [`SyncLoop`] now. With no peer it runs.
    fn sync_loop(&self, manager: &Manager) -> SyncLoop {
        #[cfg(test)]
        if (self.platform.spv_state_in_tests.lock().unwrap()).is_some() {
            return SyncLoop::Runs;
        }
        SyncLoop::of(manager.spv().is_running(), self.hub.tracker().failed())
    }

    /// What a start says, or a restart, which holds the guard while it looks
    /// through the stored blocks.
    fn starting(&self) -> PaymentSync {
        match self.hub.tracker().snapshot().checking {
            Some(_) => PaymentSync::Checking,
            None => PaymentSync::Starting,
        }
    }
}

/// A payment's withdrawal from Shielded about to sign: the height its wallet was
/// scanned to as it was let go, and why the dispatch hook refused it.
pub(crate) struct MoveIntent {
    scanned: u32,
    refused: Option<PaymentSync>,
}

/// The [`MoveIntent`] of a wallet's next withdrawal, standing while this lives. Set
/// under the wallet's shielded lock, so that withdrawal is the one it is of.
pub(super) struct MoveSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> MoveSlot<'a> {
    pub(super) fn set(session: &'a NetworkSession, wallet: WalletId, scanned: u32) -> Self {
        let refused = None;
        intents(session).insert(wallet, MoveIntent { scanned, refused });
        Self { session, wallet }
    }

    /// The refusal of [`hand_over`].
    pub(super) fn refused(&self) -> Option<PaymentSync> {
        intents(self.session).get(&self.wallet)?.refused
    }
}

impl Drop for MoveSlot<'_> {
    fn drop(&mut self) {
        intents(self.session).remove(&self.wallet);
    }
}

/// [`NetworkSession::payment_broadcasts`].
pub(crate) struct Broadcasting<'a>(&'a AtomicUsize);

impl Drop for Broadcasting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn waits(session: &NetworkSession) -> StdMutexGuard<'_, Vec<Wait>> {
    (session.platform.payment_waits.lock()).unwrap_or_else(PoisonError::into_inner)
}

fn intents(session: &NetworkSession) -> StdMutexGuard<'_, HashMap<WalletId, MoveIntent>> {
    (session.platform.move_intents.lock()).unwrap_or_else(PoisonError::into_inner)
}

/// The dispatch hook's last question before it lets a withdrawal of `wallet` go: a
/// payment's ([`MoveSlot`]) is refused once a rescan has begun, and nothing of it
/// leaves the wallet.
pub(super) async fn hand_over(session: &NetworkSession, wallet: WalletId) -> Result<(), String> {
    let Some(scanned) = intents(session).get(&wallet).map(|i| i.scanned) else {
        return Ok(());
    };
    let Err(e) = session.still_scanned(wallet, scanned).await else {
        return Ok(());
    };
    if let (PlatformError::SyncNotReady { state }, Some(intent)) =
        (&e, intents(session).get_mut(&wallet))
    {
        intent.refused = Some(*state);
    }
    Err(e.to_string())
}

#[cfg(test)]
impl NetworkSession {
    /// Tests: every payment that waits began `ago`, by the clock that stands still
    /// while a phone sleeps or, `slept`, by the other one alone.
    pub(crate) fn payments_waited_in_tests(&self, ago: Duration, slept: bool) {
        for wait in waits(self).iter_mut() {
            wait.at = SystemTime::now() - ago;
            if !slept {
                wait.since = Instant::now().checked_sub(ago).unwrap();
                wait.at = SystemTime::now() + ago;
            }
        }
    }

    /// Tests: the height `wallet` is scanned to by the engine's copy, and
    /// in the library but for a rewind a test makes.
    pub(crate) const SCANNED: u32 = 1_000;

    /// Tests: a rescan of `wallet` stands as `state` says; `Ready`: it is
    /// done, or none was needed.
    pub(crate) fn rescan_in_tests(&self, wallet: WalletId, state: PaymentSync) {
        self.scan_height_in_tests(wallet, Self::SCANNED);
        let held = (state == PaymentSync::RescanFirst).then_some(Self::SCANNED);
        (self.hub.history).with_wallet(wallet, |h| h.fork_restores.hold_unknown(held));
        self.hub.update_wallet_state(wallet, |s| {
            s.synced_height = Self::SCANNED;
            s.scan_target = Self::SCANNED + u32::from(state == PaymentSync::Rescanning);
            s.replay_cancelled =
                (state == PaymentSync::RescanInterrupted).then_some(Self::SCANNED - 1);
        });
    }

    pub(super) async fn redeeming_in_tests<T: std::fmt::Debug + Send + 'static>(
        &self,
        moving: impl std::future::Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        let (signal, waiting) = tokio::sync::oneshot::channel();
        let previous = self
            .leases
            .test_begin_waiting
            .lock()
            .unwrap()
            .replace(signal);
        assert!(previous.is_none(), "already watching for lease redemption");

        let mut task = tokio::spawn(moving);
        tokio::select! {
            biased;
            result = &mut task => panic!("move ended before waiting for lease redemption: {result:?}"),
            reached = tokio::time::timeout(Duration::from_secs(60), waiting) => {
                reached
                    .expect("move still running after 60 s without reaching the frozen lease barrier")
                    .expect("lease began without waiting at the frozen barrier");
            }
        }
        assert!(
            self.platform.lifecycle.try_lock().is_err(),
            "`platform.lifecycle` was not held at the frozen lease barrier"
        );
        task
    }

    /// Tests: the library's own checkpoint of `wallet` is at `height`, and
    /// nothing tells the engine.
    pub(super) fn scan_height_in_tests(&self, wallet: WalletId, height: u32) {
        let wm = self.manager().unwrap().wallet_manager_arc();
        // Also called from a call's own hook, where nothing can be awaited.
        let started = std::time::Instant::now();
        let mut wm = loop {
            match wm.try_write() {
                Ok(wm) => break wm,
                Err(_) => {
                    let waited = started.elapsed();
                    assert!(waited < std::time::Duration::from_secs(5), "never let go");
                    std::thread::yield_now();
                }
            }
        };
        let info = wm.get_wallet_info_mut(&wallet.0).unwrap();
        crate::events::set_checkpoint(&mut info.core_wallet, height);
    }
}

#[cfg(test)]
mod tests {
    use super::SyncLoop;

    /// Only a reported error ends the loop for good: a client that stays
    /// started without one is about to run again.
    #[test]
    fn a_loop_that_ended_without_an_error_recovers() {
        assert_eq!(SyncLoop::of(true, false), SyncLoop::Runs);
        assert_eq!(SyncLoop::of(true, true), SyncLoop::Runs);
        assert_eq!(SyncLoop::of(false, true), SyncLoop::Failed);
        assert_eq!(SyncLoop::of(false, false), SyncLoop::Recovers);
    }
}
