//! A registration the library sent and holds without an outcome: it sends
//! the same bytes until Platform proves what became of them or the host gives
//! up on them, and refuses every other registration of the wallet meanwhile.
//!
//! Giving up never pays twice. The next one spends the same asset lock, which
//! makes one identity: of the two at most one executes, and it makes the same
//! identity.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use dash_sdk::platform::transition::asset_lock_submission::as_asset_lock_proof_cl_height_too_low;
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

/// Platform learns of a ChainLock only with its next block, up to three
/// minutes later on mainnet: how often, and for how long, one it refuses until
/// then goes again.
const BEHIND_PAUSE: Duration = Duration::from_secs(match cfg!(test) {
    true => 1,
    false => 15,
});
const BEHIND_FOR: Duration = Duration::from_secs(match cfg!(test) {
    true => 10,
    false => 210,
});

/// How many without an answer one call gives up on.
const MOST_EARLIER: u32 = 3;

/// The wallets with a [`register`] running: the library refuses a second one,
/// as if it had been asked for something wrong.
#[derive(Default)]
pub(crate) struct Registering(Mutex<HashSet<[u8; 32]>>);

struct Turn<'a>(&'a Registering, [u8; 32]);

impl Registering {
    fn turn(&self, wallet: [u8; 32]) -> Option<Turn<'_>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Made only where it is its turn: dropping one frees the wallet.
        all.insert(wallet).then(|| Turn(self, wallet))
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut all = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(&self.1);
    }
}

/// Registers the identity of the asset lock `lock` at `index` with `keys`. One
/// a node refuses, or that got no answer for long, is given up; if signing it
/// again helps, that is done here with the same keys ([`Again`]).
#[expect(clippy::result_large_err, reason = "the library's own error")]
pub(crate) async fn register<S, F>(
    (manager, wallet, turns): (&Manager, &PlatformWallet, &Registering),
    (lock, index): (OutPoint, u32),
    keys: &BTreeMap<KeyID, IdentityPublicKey>,
    (identity_signer, funding_signer): (&S, &F),
    seed: Seed<'_>,
) -> Result<Identity, PlatformWalletError>
where
    S: Signer<IdentityPublicKey> + Send + Sync,
    F: ExtendedPubKeySigner + Send + Sync,
{
    let _turn = turns.turn(wallet.wallet_id()).ok_or_else(|| {
        let operation = String::new();
        PlatformWalletError::PendingOperationInProgress { operation }
    })?;
    let mut tries = Tries::default();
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
        let again = give_up(manager, wallet, lock, &e);
        let Some(pause) = again.and_then(|again| tries.take(again, Instant::now())) else {
            return Err(e);
        };
        tokio::time::sleep(pause).await;
    }
}

/// Whether `error` only says that Platform had not seen the lock's ChainLock in
/// all that time: the registration goes on later.
pub(crate) fn still_behind(error: &PlatformWalletError) -> bool {
    match reason(error) {
        PlatformWalletError::AssetLockProofWait(_) => true,
        PlatformWalletError::Sdk(answer) => {
            as_asset_lock_proof_cl_height_too_low(refusal(answer)).is_some()
        }
        _ => false,
    }
}

/// `error` without the wrappers that say how much of a payment was sent.
fn reason(mut error: &PlatformWalletError) -> &PlatformWalletError {
    while let PlatformWalletError::PaymentAlreadyDispatched { source, .. }
    | PlatformWalletError::RefusedBeforeDispatch { source } = error
    {
        error = source;
    }
    error
}

/// What a node answered, on arrival or in the wait for the result.
fn refusal(mut answer: &dash_sdk::Error) -> &dash_sdk::Error {
    while let dash_sdk::Error::StateTransitionResultUnconfirmed(inner)
    | dash_sdk::Error::NoAvailableAddressesToRetry(inner) = answer
    {
        answer = inner;
    }
    answer
}

/// What makes signing it again help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Again {
    /// Its InstantSend proof was refused: it goes over a ChainLock.
    OverTheChainLock,
    /// Platform has not seen its ChainLock yet.
    Behind,
    /// One without an answer was in the way.
    Earlier,
}

/// What one [`register`] has tried, each reason counted by itself.
#[derive(Default)]
struct Tries {
    over_the_chain_lock: bool,
    behind_since: Option<Instant>,
    earlier: u32,
}

impl Tries {
    /// How long to wait before it goes again for `again`; `None` to tell its
    /// error.
    fn take(&mut self, again: Again, now: Instant) -> Option<Duration> {
        match again {
            Again::OverTheChainLock => {
                (!std::mem::replace(&mut self.over_the_chain_lock, true)).then_some(Duration::ZERO)
            }
            Again::Behind => {
                let since = *self.behind_since.get_or_insert(now);
                (now.duration_since(since) < BEHIND_FOR).then_some(BEHIND_PAUSE)
            }
            Again::Earlier => {
                self.earlier += 1;
                (self.earlier <= MOST_EARLIER).then_some(Duration::ZERO)
            }
        }
    }
}

/// Gives up on what `e` leaves behind, and says whether to sign again.
#[expect(clippy::result_large_err, reason = "the library's own error")]
fn give_up(
    manager: &Manager,
    wallet: &PlatformWallet,
    lock: OutPoint,
    e: &PlatformWalletError,
) -> Option<Again> {
    let id = wallet.wallet_id();
    let ended = manager.pending_operations(&id).and_then(|sent| {
        let Some(ended) = given_up(e, lock, &sent, crate::events::unix_now()) else {
            return Ok(None);
        };
        manager.abandon_pending_operation(&id, ended.operation, true)?;
        tracing::info!(%lock, error = %e, "a registration sent before is given up");
        Ok(ended.again)
    });
    ended.unwrap_or_else(|e| {
        // It ended meanwhile: the next run reads how.
        tracing::info!(%lock, error = %e, "a registration sent before was not given up");
        None
    })
}

/// A sent registration to give up on.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct GivenUp {
    pub operation: [u8; 16],
    /// Why the call goes again, or its error is told.
    pub again: Option<Again>,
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
    let mut open = sent.iter().filter_map(|o| match o.kind {
        PendingOperationKind::IdentityCreateFromAssetLock { identity_id } if o.can_abandon => {
            Some((o, identity_id))
        }
        _ => None,
    });
    match reason(error) {
        Pw::Sdk(answer) => {
            let answer = refusal(answer);
            // A used lock may have been used by this one: its outcome is read.
            if answer.consensus_error().is_none() || is_asset_lock_already_consumed(answer, &lock) {
                return None;
            }
            let (refused, _) = open.find(|(_, identity)| *identity == identity_for(lock))?;
            Some(GivenUp {
                operation: refused.id,
                again: if is_instant_lock_proof_invalid(answer) {
                    Some(Again::OverTheChainLock)
                } else {
                    as_asset_lock_proof_cl_height_too_low(answer).map(|_| Again::Behind)
                },
            })
        }
        Pw::PendingOperationInProgress { operation } => {
            let (earlier, _) = open.find(|(o, _)| hex::encode(o.id) == *operation)?;
            (now >= earlier.created_at.saturating_add(ANSWER)).then_some(GivenUp {
                operation: earlier.id,
                again: Some(Again::Earlier),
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
        IdentityAssetLockTransactionIsNotFoundError,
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

    fn after(e: PlatformWalletError, waited: u64) -> Option<([u8; 16], Option<Again>)> {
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
                Error::NoAvailableAddressesToRetry(Box::new(
                    Error::StateTransitionResultUnconfirmed(Box::new(proof_refused())),
                )),
            ]
        };
        for e in told() {
            assert_eq!(
                after(e.into(), 0),
                Some(([2; 16], Some(Again::OverTheChainLock)))
            );
        }
        for e in told() {
            let named = PlatformWalletError::RefusedBeforeDispatch {
                source: Box::new(e.into()),
            };
            assert_eq!(
                after(named, 0),
                Some(([2; 16], Some(Again::OverTheChainLock)))
            );
        }
    }

    /// Platform has not seen the ChainLock yet: nothing is wrong with it.
    #[test]
    fn a_chain_lock_platform_does_not_know_yet_goes_again() {
        let behind = refusal(InvalidAssetLockProofCoreChainHeightError::new(9, 8));
        assert_eq!(
            after(behind.into(), 0),
            Some(([2; 16], Some(Again::Behind)))
        );
    }

    #[test]
    fn another_refusal_is_told_and_its_registration_given_up() {
        let other = refusal(IdentityAssetLockTransactionIsNotFoundError::new([2; 32]));
        let other: PlatformWalletError = other.into();
        assert!(!still_behind(&other));
        assert_eq!(after(other, 0), Some(([2; 16], None)));
    }

    /// Each reason has its own tries: one never uses up another's.
    #[test]
    fn each_reason_has_its_own_tries() {
        let (mut tries, start) = (Tries::default(), Instant::now());
        for _ in 0..MOST_EARLIER {
            assert_eq!(tries.take(Again::Earlier, start), Some(Duration::ZERO));
        }
        assert_eq!(tries.take(Again::Earlier, start), None);
        assert_eq!(
            tries.take(Again::OverTheChainLock, start),
            Some(Duration::ZERO)
        );
        assert_eq!(tries.take(Again::OverTheChainLock, start), None);
        let last = BEHIND_FOR - Duration::from_secs(1);
        for waited in [Duration::ZERO, last] {
            assert_eq!(
                tries.take(Again::Behind, start + waited),
                Some(BEHIND_PAUSE)
            );
        }
        assert_eq!(tries.take(Again::Behind, start + BEHIND_FOR), None);
    }

    #[test]
    fn a_wallet_has_one_registration_at_a_time() {
        let all = Registering::default();
        let first = all.turn([1; 32]);
        assert!(first.is_some() && all.turn([1; 32]).is_none());
        assert!(all.turn([2; 32]).is_some());
        drop(first);
        assert!(all.turn([1; 32]).is_some());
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
            assert_eq!(after(busy(), ANSWER), Some(([n; 16], Some(Again::Earlier))));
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
