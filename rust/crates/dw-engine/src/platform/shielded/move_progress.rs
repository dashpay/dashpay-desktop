use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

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
}

impl MoveProgress {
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
) -> Result<T, E> {
    let Some(id) = id else { return call.await };
    let progress = Arc::new(MoveProgress {
        sink: Arc::clone(&session.sink),
        network: session.network().clone(),
        wallet,
        id,
        stage: Mutex::new(MoveStage::CheckTransfer),
    });
    progress.emit(MoveStage::CheckTransfer, MoveProgressStatus::Running);
    let result = MOVE_PROGRESS.scope(Some(Arc::clone(&progress)), call).await;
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
