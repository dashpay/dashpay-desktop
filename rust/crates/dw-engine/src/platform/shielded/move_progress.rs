use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::watch;

use crate::{
    DashNetwork, EngineEvent, EventSink, MoveProgressStatus, MoveStage, NetworkSession, WalletId,
};

use super::{ShieldOutcome, ShieldState, ShieldedError, ShieldedSpendState};
use crate::boot_clock;
use crate::platform::{CreditsError, PlatformError};

tokio::task_local! {
    static MOVE_PROGRESS: Option<Arc<MoveProgress>>;
}

struct MoveProgress {
    sink: Arc<dyn EventSink>,
    network: DashNetwork,
    wallet: WalletId,
    id: u32,
    stage: Mutex<MoveStage>,
    check: watch::Sender<Check>,
    clock: Mutex<CheckClock>,
    /// Tests: how long the app stood still.
    #[cfg(test)]
    stood_still: Mutex<Duration>,
}

/// How long a move's check has taken, on the clock that counts sleep
/// ([`crate::boot_clock`]). Its limit is for answers that do not come, so the
/// time this device works on a proof is not counted. The time the app stood
/// still is, in a proof too: what comes after it is not what the user approved
/// a minute ago.
struct CheckClock {
    limit: Option<Duration>,
    taken: Duration,
    looked: Option<Duration>,
    proving: bool,
}

/// How often the clock of a running app is looked at within its limit
/// ([`limited`]), a proof or not: the proof runs in a task of its own.
const LOOKS: u32 = 60;

impl CheckClock {
    fn new(limit: Option<Duration>, now: Option<Duration>) -> Self {
        Self {
            limit,
            taken: Duration::ZERO,
            looked: now,
            proving: false,
        }
    }

    /// Counts the time since the last look; in a proof only what this look came
    /// later than the next one was due. A clock that can't be read leaves no
    /// time.
    fn look(&mut self, now: Option<Duration>) {
        let passed = match (self.looked, now) {
            (Some(looked), Some(now)) => now.saturating_sub(looked),
            _ => Duration::MAX,
        };
        self.looked = now;
        let counts = if self.proving {
            passed.saturating_sub(self.limit.map_or(Duration::ZERO, |limit| limit / LOOKS))
        } else {
            passed
        };
        self.taken = self.taken.saturating_add(counts);
    }

    fn late(&mut self, now: Option<Duration>) -> bool {
        self.look(now);
        self.limit.is_some_and(|limit| self.taken >= limit)
    }
}

/// Where a move's check against the wallet as it is now stands: the last
/// look at amount, fee and coins before its grant is spent and a key signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    Running,
    /// The grant is being spent: no cancel stops the move any more.
    Passed,
    /// Nothing was signed, and nothing will be.
    Cancelled,
}

/// How long that check may take before the move ends with nothing sent.
pub(in crate::platform) const CHECK_LIMIT: Duration = Duration::from_secs(60);

/// The moves whose check may still be cancelled, per session.
#[derive(Default)]
pub(in crate::platform) struct MoveChecks {
    running: Mutex<HashMap<(WalletId, u32), Weak<MoveProgress>>>,
    /// Tests: in place of [`CHECK_LIMIT`].
    #[cfg(test)]
    pub(in crate::platform) limit: Mutex<Option<Duration>>,
}

impl MoveChecks {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(WalletId, u32), Weak<MoveProgress>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn limit(&self) -> Duration {
        #[cfg(test)]
        if let Some(limit) = *self.limit.lock().unwrap() {
            return limit;
        }
        CHECK_LIMIT
    }

    /// Ends the move `id` of `wallet` while it is checked: `true` when nothing
    /// of it was signed, and nothing will be. `false` once its grant is spent,
    /// and for a move that does not run.
    pub(in crate::platform) fn cancel(&self, wallet: WalletId, id: u32) -> bool {
        let running = self.lock().get(&(wallet, id)).and_then(Weak::upgrade);
        running.is_some_and(|progress| progress.end_check(Check::Cancelled))
    }

    /// Lists a move for as long as its call runs. Another that runs under the
    /// same number refuses it: a cancel could end the wrong one.
    fn list(&self, progress: &Arc<MoveProgress>) -> Result<Listed<'_>, PlatformError> {
        let key = (progress.wallet, progress.id);
        let mut running = self.lock();
        if running.get(&key).is_some_and(|p| p.strong_count() > 0) {
            return Err(PlatformError::InvalidArgument {
                detail: "a move with this progress id runs".into(),
            });
        }
        running.insert(key, Arc::downgrade(progress));
        Ok(Listed(self, key))
    }

    /// Tests: the app stood still for `gap` since the move's clock was last
    /// looked at.
    #[cfg(test)]
    pub(in crate::platform) fn stood_still(&self, wallet: WalletId, id: u32, gap: Duration) {
        let progress = self.lock()[&(wallet, id)].upgrade().unwrap();
        *progress.stood_still.lock().unwrap() += gap;
    }

    #[cfg(test)]
    pub(in crate::platform) fn proves(&self, wallet: WalletId, id: u32) -> bool {
        let progress = self.lock().get(&(wallet, id)).and_then(Weak::upgrade);
        progress.is_some_and(|progress| progress.clock().proving)
    }
}

/// Takes a move off [`MoveChecks`] however its call ends.
struct Listed<'a>(&'a MoveChecks, (WalletId, u32));

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        self.0.lock().remove(&self.1);
    }
}

impl MoveProgress {
    /// The running check ends as `how`; whether it stands at that now.
    fn end_check(&self, how: Check) -> bool {
        self.check.send_if_modified(|check| {
            let runs = *check == Check::Running;
            if runs {
                *check = how;
            }
            runs
        });
        *self.check.borrow() == how
    }

    /// The check is over and the grant is spent next: `false`, and nothing may
    /// be signed, once it was cancelled or has taken too long. One step decides
    /// between the three, so a cancel that says it stopped the move did. Tells
    /// the host, which takes its Cancel away.
    fn pass(&self) -> bool {
        let decided = self.check.send_if_modified(|check| {
            let runs = *check == Check::Running;
            if runs {
                *check = if self.late() {
                    Check::Cancelled
                } else {
                    Check::Passed
                };
            }
            runs
        });
        let passed = *self.check.borrow() == Check::Passed;
        if decided && passed {
            self.emit(self.stage(), MoveProgressStatus::Running);
        }
        passed
    }

    fn now(&self) -> Option<Duration> {
        let now = boot_clock::reading();
        #[cfg(test)]
        let now = now.map(|now| now + *self.stood_still.lock().unwrap());
        now
    }

    fn late(&self) -> bool {
        self.clock().late(self.now())
    }

    fn can_cancel(&self) -> bool {
        *self.check.borrow() == Check::Running
    }

    fn clock(&self) -> std::sync::MutexGuard<'_, CheckClock> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stage(&self) -> MoveStage {
        *self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn cancelled(&self) {
        let mut check = self.check.subscribe();
        // The sender lives in `self`.
        let _ = check.wait_for(|check| *check == Check::Cancelled).await;
    }

    fn emit(&self, stage: MoveStage, status: MoveProgressStatus) {
        self.sink.emit(EngineEvent::MoveProgress {
            network: self.network.clone(),
            wallet_id: self.wallet,
            progress_id: self.id,
            stage,
            can_cancel: status == MoveProgressStatus::Running && self.can_cancel(),
            status,
        });
    }
}

pub(in crate::platform) fn inherit<F: Future>(call: F) -> impl Future<Output = F::Output> {
    let progress = MOVE_PROGRESS.try_with(Option::clone).ok().flatten();
    MOVE_PROGRESS.scope(progress, call)
}

fn current() -> Option<Arc<MoveProgress>> {
    MOVE_PROGRESS.try_with(Option::clone).ok().flatten()
}

/// For the step that spends a move's grant, wherever it runs: asked there, after
/// every check and right before, it is `false` for a move whose check was
/// cancelled or has taken too long. From then on no cancel stops the move.
pub(in crate::platform) fn passes_check() -> impl FnOnce() -> bool + Send + 'static {
    let progress = current();
    move || progress.is_none_or(|progress| progress.pass())
}

/// `wait`, given up (`None`) once the move's check is cancelled: for the long
/// waits of a check, where nothing is half done.
pub(in crate::platform) async fn while_checked<F: Future>(wait: F) -> Option<F::Output> {
    let Some(progress) = current() else {
        return Some(wait.await);
    };
    tokio::select! {
        biased;
        () = progress.cancelled() => None,
        out = wait => Some(out),
    }
}

/// The call of a move between the wallet's own balances that the user has just
/// approved: its check ends by itself after [`CHECK_LIMIT`], as a cancel ends
/// it ([`MoveChecks::cancel`]). [`passes_check`] asks the same clock: an app
/// that stood still goes on with whatever is ready first.
pub(in crate::platform) async fn limited<T, E>(
    session: &NetworkSession,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let Some(progress) = current() else {
        return call.await;
    };
    let limit = session.platform.move_checks.limit();
    *progress.clock() = CheckClock::new(Some(limit), progress.now());
    let late = async {
        while !progress.late() {
            tokio::time::sleep(limit / LOOKS).await;
        }
        progress.end_check(Check::Cancelled);
        std::future::pending::<std::convert::Infallible>().await
    };
    tokio::select! {
        biased;
        out = call => out,
        never = late => match never {},
    }
}

/// `proof`, which this device makes inside a move's check, however long it
/// takes: the check's limit is for answers that do not come.
pub(in crate::platform) async fn proving<F: Future>(proof: F) -> F::Output {
    let progress = current();
    let set = |on: bool| {
        if let Some(progress) = &progress {
            let mut clock = progress.clock();
            clock.look(progress.now());
            clock.proving = on;
        }
    };
    set(true);
    let proved = proof.await;
    set(false);
    proved
}

pub(in crate::platform) fn advance(stage: MoveStage) {
    let _ = MOVE_PROGRESS.try_with(|progress| {
        if let Some(progress) = progress {
            let mut current = progress
                .stage
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if stage > *current {
                *current = stage;
                drop(current);
                progress.emit(stage, MoveProgressStatus::Running);
            }
        }
    });
}

pub(in crate::platform) async fn report<T>(
    session: &NetworkSession,
    wallet: WalletId,
    id: Option<u32>,
    call: impl Future<Output = Result<T, ShieldedError>>,
    outcome: impl FnOnce(&T) -> MoveProgressStatus,
) -> Result<T, ShieldedError> {
    report_move(session, wallet, id, call, |value| Some(outcome(value))).await
}

/// [`report`], for a move whose outcome may have no status of its own: then
/// no closing event is sent (a finish of a move already stopped by the
/// user ran nothing and was refused nothing).
pub(in crate::platform) async fn report_move<T>(
    session: &NetworkSession,
    wallet: WalletId,
    id: Option<u32>,
    call: impl Future<Output = Result<T, ShieldedError>>,
    outcome: impl FnOnce(&T) -> Option<MoveProgressStatus>,
) -> Result<T, ShieldedError> {
    report_scoped(session, wallet, id, call, |result| match result {
        Ok(value) => outcome(value),
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { .. })) => {
            Some(MoveProgressStatus::Pending)
        }
        Err(error) => Some(MoveProgressStatus::Failed {
            code: error.code().into(),
        }),
    })
    .await
}

pub(in crate::platform) async fn report_credits<T>(
    session: &NetworkSession,
    wallet: WalletId,
    id: Option<u32>,
    call: impl Future<Output = Result<T, CreditsError>>,
    outcome: impl FnOnce(&T) -> MoveProgressStatus,
) -> Result<T, CreditsError> {
    report_scoped(session, wallet, id, call, |result| {
        Some(match result {
            Ok(value) => outcome(value),
            Err(CreditsError::Platform(
                PlatformError::BroadcastUnknown { .. } | PlatformError::WillBeSent { .. },
            )) => MoveProgressStatus::Pending,
            Err(error) => MoveProgressStatus::Failed {
                code: error.code().into(),
            },
        })
    })
    .await
}

async fn report_scoped<T, E>(
    session: &NetworkSession,
    wallet: WalletId,
    id: Option<u32>,
    call: impl Future<Output = Result<T, E>>,
    status: impl FnOnce(&Result<T, E>) -> Option<MoveProgressStatus>,
) -> Result<T, E>
where
    E: From<PlatformError>,
{
    let Some(id) = id else { return call.await };
    let progress = Arc::new(MoveProgress {
        sink: Arc::clone(&session.sink),
        network: session.network().clone(),
        wallet,
        id,
        stage: Mutex::new(MoveStage::CheckTransfer),
        check: watch::Sender::new(Check::Running),
        clock: Mutex::new(CheckClock::new(None, boot_clock::reading())),
        #[cfg(test)]
        stood_still: Mutex::default(),
    });
    let _listed = session.platform.move_checks.list(&progress)?;
    progress.emit(MoveStage::CheckTransfer, MoveProgressStatus::Running);
    // The call may go on in its own task after a cancel: it ends before its
    // grant is spent (`passes_check`).
    let call = MOVE_PROGRESS.scope(Some(Arc::clone(&progress)), call);
    let result = tokio::select! {
        biased;
        out = call => out,
        () = progress.cancelled() => Err(PlatformError::Cancelled.into()),
    };
    // Its own refusal may come first: of a lease it was not given, say.
    let result = match result {
        Err(_) if *progress.check.borrow() == Check::Cancelled => {
            Err(PlatformError::Cancelled.into())
        }
        result => result,
    };
    if let Some(status) = status(&result) {
        progress.emit(progress.stage(), status);
    }
    result
}

pub(in crate::platform) fn shield_outcome(outcome: &ShieldOutcome) -> MoveProgressStatus {
    match &outcome.state {
        ShieldState::Applied { .. } => MoveProgressStatus::Done,
        ShieldState::ProofWaiting | ShieldState::ConsumptionUnknown => MoveProgressStatus::Pending,
        ShieldState::NotApplied { error } => MoveProgressStatus::Failed {
            code: error.clone(),
        },
    }
}

/// A move's closing status: `None` for a stop that nothing refused (the
/// user stopped the move before; nothing ran), never a refusal it did not
/// meet.
pub(in crate::platform) fn move_outcome(
    outcome: &crate::platform::ShieldedMoveOutcome,
) -> Option<MoveProgressStatus> {
    use crate::platform::ShieldedMoveState as S;
    match outcome.view.state {
        S::Done => Some(MoveProgressStatus::Done),
        S::Pending | S::Unfinished => Some(MoveProgressStatus::Pending),
        S::Stopped | S::Unreadable => {
            (outcome.stopped.clone()).map(|code| MoveProgressStatus::Failed { code })
        }
    }
}

pub(in crate::platform) fn spend_outcome(state: ShieldedSpendState) -> MoveProgressStatus {
    match state {
        ShieldedSpendState::Done => MoveProgressStatus::Done,
        ShieldedSpendState::Pending => MoveProgressStatus::Pending,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> Option<Duration> {
        Some(Duration::from_secs(1_000 + secs))
    }

    fn clock(proving: bool) -> CheckClock {
        CheckClock {
            proving,
            ..CheckClock::new(Some(CHECK_LIMIT), at(0))
        }
    }

    #[test]
    fn a_check_ends_after_its_limit_however_often_it_is_looked_at() {
        assert!(!clock(false).late(at(59)));
        assert!(clock(false).late(at(60)));
        let mut looked_at = clock(false);
        assert!((1..60).all(|secs| !looked_at.late(at(secs))));
        assert!(looked_at.late(at(60)));
    }

    /// The time a proof takes is not the check's.
    #[test]
    fn a_proof_takes_none_of_a_checks_time() {
        let mut clock = clock(true);
        assert!((1..600).all(|secs| !clock.late(at(secs))));
        clock.proving = false;
        assert!(!clock.late(at(600 + 50)));
        assert!(clock.late(at(600 + 61)));
    }

    /// The time the app stood still in a proof is.
    #[test]
    fn a_pause_in_a_proof_counts_against_its_check() {
        let mut long = clock(true);
        assert!(!long.late(at(1)));
        assert!(long.late(at(1 + 61)));
        let mut short = clock(false);
        assert!(!short.late(at(55)));
        short.proving = true;
        assert!(!short.late(at(56)));
        assert!(short.late(at(56 + 7)));
        let mut often = clock(true);
        assert!((1..20).all(|n| !often.late(at(n * 4))));
        assert!(often.late(at(20 * 4)));
    }

    /// A clock that could not be read once leaves no time, whatever it says
    /// later, and without a limit nothing is ever late.
    #[test]
    fn a_clock_that_cant_be_read_ends_the_check() {
        for proving in [false, true] {
            let mut clock = clock(proving);
            assert!(clock.late(None));
            assert!(clock.late(at(1)));
            assert!(CheckClock::new(Some(CHECK_LIMIT), None).late(at(0)));
        }
        assert!(!CheckClock::new(None, None).late(None));
    }
}
