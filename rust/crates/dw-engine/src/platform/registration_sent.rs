//! A registration the library sent and holds without an outcome: it sends
//! the same bytes until Platform proves what became of them or the host gives
//! up on them, and refuses every other registration of the wallet meanwhile.
//!
//! Giving up never pays twice. The next one spends the same asset lock, which
//! makes one identity: of the two at most one executes, and it makes the same
//! identity.

use std::collections::BTreeMap;

use dashcore::OutPoint;
use dpp::identity::signer::Signer;
use dpp::identity::{Identity, IdentityPublicKey, KeyID};
use key_wallet::ExtendedPubKeySigner;
use platform_wallet::error::{is_asset_lock_already_consumed, is_instant_lock_proof_invalid};
use platform_wallet::wallet::asset_lock::AssetLockFunding;
use platform_wallet::{
    PendingOperationInfo, PendingOperationKind, PlatformWallet, PlatformWalletError,
};
use zeroize::Zeroizing;

use super::registration_flow::identity_for;
use crate::session::Manager;

type Seed<'a> = &'a (dyn Fn() -> Result<Zeroizing<[u8; 64]>, PlatformWalletError> + Send + Sync);

/// How long one without an answer is waited for, in seconds.
pub(crate) const ANSWER: u64 = match cfg!(test) {
    true => 2,
    false => 120,
};

/// Registers the identity of the asset lock `lock` at `index` with `keys`. One
/// a node refuses, or that got no answer for long, is given up; if signing it
/// again helps, that is done here, once and with the same keys.
pub(crate) async fn register<S, F>(
    (manager, wallet): (&Manager, &PlatformWallet),
    (lock, index): (OutPoint, u32),
    keys: &BTreeMap<KeyID, IdentityPublicKey>,
    (identity_signer, funding_signer): (&S, &F),
    seed: Seed<'_>,
) -> Result<Identity, PlatformWalletError>
where
    S: Signer<IdentityPublicKey> + Send + Sync,
    F: ExtendedPubKeySigner + Send + Sync,
{
    let mut again = false;
    loop {
        let funding = AssetLockFunding::FromExistingAssetLock {
            out_point: lock,
            consume_invitation_voucher: false,
        };
        let sent = wallet.register_identity_with_funding(
            funding,
            index,
            keys.clone(),
            identity_signer,
            funding_signer,
            Some(seed),
            None,
        );
        let e = match sent.await {
            Ok(written) => return Ok(written.value),
            Err(e) => e,
        };
        if !give_up(manager, wallet, lock, &e) || again {
            return Err(e);
        }
        again = true;
    }
}

/// Gives up on what `e` leaves behind, and says whether to sign again now.
fn give_up(
    manager: &Manager,
    wallet: &PlatformWallet,
    lock: OutPoint,
    e: &PlatformWalletError,
) -> bool {
    let id = wallet.wallet_id();
    let ended = manager.pending_operations(&id).and_then(|sent| {
        let Some(ended) = given_up(e, lock, &sent, crate::events::unix_now()) else {
            return Ok(false);
        };
        manager.abandon_pending_operation(&id, ended.operation, true)?;
        tracing::info!(%lock, error = %e, "a registration sent before is given up");
        Ok(ended.again)
    });
    ended.unwrap_or_else(|e| {
        // It ended meanwhile: the next run reads how.
        tracing::info!(%lock, error = %e, "a registration sent before was not given up");
        false
    })
}

/// A sent registration to give up on.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct GivenUp {
    pub operation: [u8; 16],
    /// Whether the call goes again at once, over a ChainLock if this one had
    /// an InstantSend proof. Otherwise its error is told first.
    pub again: bool,
}

/// Which of the wallet's `sent` operations to give up on, after the
/// registration paid by `lock` ended with `error`.
pub(super) fn given_up(
    error: &PlatformWalletError,
    lock: OutPoint,
    sent: &[PendingOperationInfo],
    now: u64,
) -> Option<GivenUp> {
    use PlatformWalletError as Pw;
    let mut error = error;
    while let Pw::PaymentAlreadyDispatched { source, .. } | Pw::RefusedBeforeDispatch { source } =
        error
    {
        error = source;
    }
    let mut open = sent.iter().filter_map(|o| match o.kind {
        PendingOperationKind::IdentityCreateFromAssetLock { identity_id } if o.can_abandon => {
            Some((o, identity_id))
        }
        _ => None,
    });
    match error {
        Pw::Sdk(answer) => {
            let mut answer = answer;
            while let dash_sdk::Error::StateTransitionResultUnconfirmed(inner) = answer {
                answer = inner;
            }
            // A used lock may have been used by this one: its outcome is read.
            if answer.consensus_error().is_none() || is_asset_lock_already_consumed(answer, &lock) {
                return None;
            }
            let (refused, _) = open.find(|(_, identity)| *identity == identity_for(lock))?;
            Some(GivenUp {
                operation: refused.id,
                again: is_instant_lock_proof_invalid(answer),
            })
        }
        Pw::PendingOperationInProgress { operation } => {
            let (earlier, _) = open.find(|(o, _)| hex::encode(o.id) == *operation)?;
            (now >= earlier.created_at.saturating_add(ANSWER)).then_some(GivenUp {
                operation: earlier.id,
                again: true,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use dash_sdk::Error;
    use dashcore::Txid;
    use dpp::ProtocolError;
    use dpp::consensus::ConsensusError;
    use dpp::consensus::basic::identity::{
        IdentityAssetLockTransactionOutPointAlreadyConsumedError,
        InvalidAssetLockProofCoreChainHeightError, InvalidInstantAssetLockProofSignatureError,
    };
    use platform_wallet::PendingOperationStatus;

    use super::*;

    const SENT_AT: u64 = 1_000;

    fn lock(n: u8) -> OutPoint {
        OutPoint::new(Txid::from_byte_array([n; 32]), 0)
    }

    fn sent(n: u8) -> PendingOperationInfo {
        PendingOperationInfo {
            id: [n; 16],
            wallet_id: [1; 32],
            kind: PendingOperationKind::IdentityCreateFromAssetLock {
                identity_id: identity_for(lock(n)),
            },
            status: PendingOperationStatus::Dispatched,
            failed_attempt: None,
            is_open: true,
            outcome_applied: false,
            is_stalled: false,
            can_abandon: true,
            created_at: SENT_AT,
            last_attempt_at: Some(SENT_AT),
            closed_at: None,
            rebroadcasts: 0,
        }
    }

    fn refusal(e: impl Into<ConsensusError>) -> Error {
        Error::Protocol(ProtocolError::ConsensusError(Box::new(e.into())))
    }

    fn proof_refused() -> Error {
        refusal(InvalidInstantAssetLockProofSignatureError::new())
    }

    fn after(e: PlatformWalletError, waited: u64) -> Option<([u8; 16], bool)> {
        let all = [sent(1), sent(2)];
        given_up(&e, lock(2), &all, SENT_AT + waited).map(|g| (g.operation, g.again))
    }

    /// A node refused the InstantSend proof, on arrival or in the wait for the
    /// result: the call goes again at once, however recent it is. The library
    /// signs over the ChainLock after that.
    #[test]
    fn a_refused_instant_send_proof_is_given_up_and_signed_again() {
        let told = || {
            [
                proof_refused(),
                Error::StateTransitionResultUnconfirmed(Box::new(proof_refused())),
            ]
        };
        for e in told() {
            assert_eq!(after(e.into(), 0), Some(([2; 16], true)));
        }
        for e in told() {
            let named = PlatformWalletError::RefusedBeforeDispatch {
                source: Box::new(e.into()),
            };
            assert_eq!(after(named, 0), Some(([2; 16], true)));
        }
    }

    #[test]
    fn another_refusal_is_told_and_its_registration_given_up() {
        let behind = refusal(InvalidAssetLockProofCoreChainHeightError::new(9, 8));
        assert_eq!(after(behind.into(), 0), Some(([2; 16], false)));
    }

    /// The registration may be what used the lock.
    #[test]
    fn a_used_lock_gives_nothing_up() {
        let used = IdentityAssetLockTransactionOutPointAlreadyConsumedError::new(lock(2).txid, 0);
        assert_eq!(after(refusal(used).into(), 10_000), None);
    }

    #[test]
    fn no_answer_gives_nothing_up() {
        let silent = Error::TimeoutReached(std::time::Duration::from_secs(1), "wait".into());
        assert_eq!(after(silent.into(), 10_000), None);
        assert_eq!(after(PlatformWalletError::WalletLocked, 10_000), None);
    }

    /// One in progress, of this lock or of another registration that is in the
    /// way, is waited for, then given up.
    #[test]
    fn an_unanswered_registration_is_given_up_after_a_while() {
        for n in [1, 2] {
            let busy = || PlatformWalletError::PendingOperationInProgress {
                operation: hex::encode([n; 16]),
            };
            assert_eq!(after(busy(), ANSWER - 1), None);
            assert_eq!(after(busy(), ANSWER), Some(([n; 16], true)));
        }
    }

    /// Only registrations, and only while the library takes it.
    #[test]
    fn nothing_else_is_given_up() {
        let busy = PlatformWalletError::PendingOperationInProgress {
            operation: hex::encode([2; 16]),
        };
        let mut signed_now = sent(2);
        signed_now.can_abandon = false;
        let mut payment = sent(2);
        payment.kind = PendingOperationKind::IdentityCreditTransfer {
            identity_id: identity_for(lock(2)),
            recipient_id: identity_for(lock(1)),
        };
        for other in [signed_now, payment] {
            let all = [other];
            assert_eq!(given_up(&busy, lock(2), &all, SENT_AT + 10_000), None);
            let refused = proof_refused().into();
            assert_eq!(given_up(&refused, lock(2), &all, SENT_AT + 10_000), None);
        }
    }
}
