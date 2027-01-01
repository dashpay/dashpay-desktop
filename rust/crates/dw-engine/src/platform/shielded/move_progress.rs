use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::watch;

use crate::{
    DashNetwork, EngineEvent, EventSink, MoveProgressStatus, MoveStage, NetworkSession, WalletId,
};

use super::{ShieldOutcome, ShieldState, ShieldedError, ShieldedSpendState};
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
    /// This device works on a proof: no wait for an answer, so its time is not
    /// the check's.
    proving: AtomicBool,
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

/// Asked right before a move's grant is spent, after every check: `false` for
/// one whose check was cancelled. From here on no cancel stops it.
pub(in crate::platform) fn passes_check() -> bool {
    current().is_none_or(|progress| progress.end_check(Check::Passed))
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
/// it ([`MoveChecks::cancel`]).
pub(in crate::platform) async fn limited<T, E>(
    session: &NetworkSession,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let Some(progress) = current() else {
        return call.await;
    };
    let late = async {
        let step = session.platform.move_checks.limit() / 60;
        let mut waited = 0;
        while waited < 60 {
            tokio::time::sleep(step).await;
            waited += u32::from(!progress.proving.load(Ordering::Acquire));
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
            progress.proving.store(on, Ordering::Release);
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
        proving: AtomicBool::new(false),
    });
    let checks = &session.platform.move_checks;
    checks
        .lock()
        .insert((wallet, id), Arc::downgrade(&progress));
    let _listed = Listed(checks, (wallet, id));
    progress.emit(MoveStage::CheckTransfer, MoveProgressStatus::Running);
    // The call may go on in its own task after a cancel: it ends before its
    // grant is spent (`passes_check`).
    let call = MOVE_PROGRESS.scope(Some(Arc::clone(&progress)), call);
    let result = tokio::select! {
        biased;
        out = call => out,
        () = progress.cancelled() => Err(PlatformError::Cancelled.into()),
    };
    let stage = *progress
        .stage
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(status) = status(&result) {
        progress.emit(stage, status);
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
