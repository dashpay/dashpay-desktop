//! Core → Shielded locks (funding type 5) as an unfinished-lock kind
//! ([`LockKind`]), over the shield flows' own library seam
//! ([`ShieldedLib`]): the same rows, journal records, "consumption unknown"
//! marks and apply as `pending_shields` and `resume_shield`, and the same
//! per-wallet lock. A lock a shield step of this install signed is this
//! device's; any other the library tracks (a restore's, another device's)
//! is restored. The runner's records are by outpoint ([`locks::record`]);
//! 0.1's by txid are kept for a lock alone in its transaction, so 0.1's
//! pending shields agree. Platform's "already consumed" for a restored
//! lock's exact outpoint counts only when Platform's proved state says the
//! same ([`locks::SpentRead::Consumed`], [`ShieldedLib::spent`]); then it is
//! kept ([`Mark::Used`]): the kind takes it as finished elsewhere, as type 4
//! does, so it leaves the card. This device's own lock is settled by the same
//! proof (`shield_used.rs`). Otherwise the lock reads Checking.
//! After any signed apply Platform did not prove, the proved state is read:
//! a lock it shows partly used (a shield refused after a penalty) is kept
//! with what is left ([`Mark::Remaining`]); it lists Recoverable, or too
//! small, and is never applied as a shield again
//! (`unfinished_remainder` moves it).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dashcore::{OutPoint, ScriptBuf, Txid};
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::version::PlatformVersion;

use super::errors::{PlatformError, ShieldedError, ShieldedSyncWait};
use super::flows::FlowKind;
use super::shield_used::{self, Scan};
use super::shielded::SHIELDED_ACTIVATION_VERSION;
use super::shielded_pool::{self as pool, Applied, ShieldedLib};
use super::unfinished_locks::{
    self as locks, ApplyReply, KindLock, LockFinish, LockKeySigner, LockKind, LockKindId,
    LockOrigin, Mark, Marks, Minimum, Readiness, SpentRead, UnfinishedLock,
};
use crate::{NetworkSession, PlatformChange, WalletId};

/// The wallet's shield locks as a [`LockKind`].
pub(crate) struct ShieldLocks<'a, L> {
    deposits_only: bool,
    session: &'a NetworkSession,
    wallet: WalletId,
    lib: &'a L,
}

impl<'a, L: ShieldedLib> ShieldLocks<'a, L> {
    pub(crate) fn new(session: &'a NetworkSession, wallet: WalletId, lib: &'a L) -> Self {
        Self {
            deposits_only: false,
            session,
            wallet,
            lib,
        }
    }

    pub(crate) fn deposits_only(mut self) -> Self {
        self.deposits_only = true;
        self
    }
}

impl<L: ShieldedLib> LockKind for ShieldLocks<'_, L> {
    fn id(&self) -> LockKindId {
        LockKindId::Shielded
    }

    fn flow(&self) -> FlowKind {
        FlowKind::Shield
    }

    async fn locks(&self) -> Vec<KindLock> {
        let mut rows = self.lib.shield_lock_rows().await;
        let Some(payments) = self.session.leases.shield_payment_txids(self.wallet) else {
            return Vec::new();
        };
        let remaining = if self.deposits_only || payments.is_empty() {
            HashSet::new()
        } else {
            self.marks(Mark::Remaining).await
        };
        let own = self.lib.own_locks();
        rows.retain(|row| {
            if payments.contains(&row.info.outpoint.txid) {
                return remaining.contains(&row.info.outpoint);
            }
            !self.deposits_only
                || own
                    .as_ref()
                    .is_some_and(|signed| locks::origin(row, signed) == LockOrigin::ThisDevice)
        });
        rows
    }

    /// The shield funding steps' signed locks (`shield/<k>/funding`).
    /// MIX-SHIELD's drain of the CoinJoin account funds under the same
    /// steps (its lease is `ShieldDrain`, which the row does not keep), so
    /// a drain lock is this device's and lists once, as a shield lock.
    fn own_locks(&self) -> Option<HashSet<Txid>> {
        self.lib.own_locks()
    }

    async fn settled_locks(&self) -> Marks {
        Marks {
            outpoints: self.marks(Mark::Settled).await,
            txids: self.lib.settled_locks().await,
        }
    }

    async fn unknown_locks(&self) -> Marks {
        Marks {
            outpoints: self.marks(Mark::Unknown).await,
            txids: self.lib.unknown_locks().await,
        }
    }

    async fn reported_locks(&self) -> HashSet<OutPoint> {
        self.marks(Mark::Used).await
    }

    async fn remaining_locks(&self) -> Result<HashMap<OutPoint, u64>, PlatformError> {
        locks::remaining_of(self.session, self.wallet, LockKindId::Shielded).await
    }

    /// A recover's fee: an address funding of no input and one output, at
    /// the version the SDK holds.
    fn remainder_floor(&self) -> Option<u64> {
        let rules = PlatformVersion::get(self.lib.protocol_version()).ok()?;
        Some(super::platform_fund::fee_credits(rules))
    }

    async fn mark_unknown(&self, lock: &KindLock) {
        self.record(Mark::Unknown, lock).await;
        if lock.alone() {
            self.lib.mark_unknown(lock.info.outpoint.txid).await;
        }
    }

    async fn readiness(&self) -> Readiness {
        match pool::gate(self.lib).await {
            Ok(_) => {}
            Err(e @ ShieldedError::NotActive { .. }) => {
                return Readiness::NotActive(e.code().into());
            }
            Err(e) => return Readiness::Held(e.code().into()),
        }
        match self.lib.bind().await {
            Ok(a) if a.is_bound() => Readiness::Ready,
            Ok(_) => Readiness::Held(
                ShieldedError::not_synced(ShieldedSyncWait::Account)
                    .code()
                    .into(),
            ),
            Err(e) => Readiness::Held(e.code().into()),
        }
    }

    fn not_active(&self) -> Option<String> {
        let protocol_version = self.lib.protocol_version();
        (protocol_version < SHIELDED_ACTIVATION_VERSION).then(|| {
            let e = ShieldedError::NotActive {
                protocol_version,
                activation_version: SHIELDED_ACTIVATION_VERSION,
            };
            e.code().into()
        })
    }

    /// The shield's own check before its signature
    /// (`fund_from_asset_lock.rs:290-302`): the lock's value must clear
    /// Platform's pool fee, as 0.1's shield quote reads it.
    fn minimum(&self) -> Option<Minimum> {
        let version = PlatformVersion::get(self.lib.protocol_version()).ok()?;
        let fee = pool::shield_pool_fee(version).ok()?;
        let duffs = fee / CREDITS_PER_DUFF + 1;
        Some(Minimum {
            duffs,
            code: ShieldedError::BelowMinimum {
                min: duffs,
                max: None,
            }
            .code(),
        })
    }

    fn caught_up(&self) -> bool {
        let hold = self.lib.funding_hold();
        (self.session.platform)
            .ask_on_startup_hold(self.wallet, hold)
            .is_none()
    }

    fn wallet_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        pool::wallet_lock(self.session, self.wallet)
    }

    async fn before_apply(&self, outpoint: OutPoint, lock: &UnfinishedLock) -> Option<LockFinish> {
        if lock.origin != LockOrigin::Restored {
            return None;
        }
        match self.check(outpoint).await {
            SpentRead::Consumed => Some(LockFinish::ReportedUsed),
            SpentRead::Remaining { .. } => Some(LockFinish::NotApplied {
                error: locks::PARTLY_USED.into(),
            }),
            SpentRead::Unspent => None,
            SpentRead::Unread => Some(LockFinish::Checking),
        }
    }

    /// A restored lock's read before its apply: proved used up is kept
    /// [`Mark::Used`], a remainder [`Mark::Remaining`].
    async fn keep(&self, outpoint: OutPoint, spent: SpentRead) -> SpentRead {
        keep_remaining(self.session, self.wallet, outpoint, spent).await;
        if spent == SpentRead::Consumed {
            locks::record(self.session, self.wallet, self.id(), Mark::Used, outpoint).await;
        }
        spent
    }

    async fn read(&self, outpoint: OutPoint) -> SpentRead {
        self.lib.spent(outpoint).await
    }

    fn checked_unspent(&self) -> HashSet<OutPoint> {
        (self.session.hub.auto_checks)
            .of(self.wallet, self.id())
            .unspent()
    }

    async fn wait_proof(&self, outpoint: OutPoint) -> Option<LockFinish> {
        let proved = (self.session)
            .proved_unless_closed(self.lib.wait_proof(outpoint, locks::PROOF_WAIT))
            .await;
        (!proved).then_some(LockFinish::ProofWaiting)
    }

    async fn credit_script(&self, outpoint: OutPoint) -> Option<ScriptBuf> {
        self.lib.credit_script(outpoint).await
    }

    async fn apply(
        &self,
        outpoint: OutPoint,
        signer: &LockKeySigner<'_>,
    ) -> Result<ApplyReply, PlatformError> {
        if self
            .session
            .leases
            .shield_payment_step(self.wallet, outpoint.txid)?
            .is_some()
        {
            return Err(PlatformError::GrantInvalid);
        }
        let applied = self.lib.apply(outpoint, None, signer).await;
        (self.session.hub.pump).mark_platform(self.wallet, [PlatformChange::Shielded]);
        let taken = matches!(applied, Ok(Applied::Taken));
        let own = (self.lib.own_locks()).is_some_and(|own| own.contains(&outpoint.txid));
        let (session, wallet, kind) = (self.session, self.wallet, LockKindId::Shielded);
        if signer.signed() && !matches!(applied, Ok(Applied::Done)) {
            // Platform's answer after the signature is unproved; its proved
            // state says whether the lock is used, or partly used (#402).
            let read = match own {
                true => match shield_used::check(session, wallet, self.lib, outpoint, Scan::Later)
                    .await
                {
                    (_, true) => return Ok(ApplyReply::Done),
                    (read, false) => read,
                },
                false => read_spent(session, wallet, self.lib, outpoint).await,
            };
            match read {
                SpentRead::Remaining { .. } => {}
                SpentRead::Consumed if taken && self.restored(outpoint).await => {
                    locks::record(session, wallet, kind, Mark::Used, outpoint).await;
                }
                spent => {
                    tracing::warn!(%outpoint, ?spent, ?taken, "a shield lock's apply unproved: Checking");
                }
            }
        } else if taken && self.restored(outpoint).await {
            // Before the signature, the library's own row, which only a
            // proved apply makes `Consumed`.
            locks::record(session, wallet, kind, Mark::Used, outpoint).await;
        }
        Ok(match applied? {
            Applied::Done => ApplyReply::Done,
            Applied::Taken => ApplyReply::AlreadyConsumed,
            Applied::Unknown => ApplyReply::Unknown,
        })
    }

    async fn settle(&self, lock: &KindLock) {
        self.record(Mark::Settled, lock).await;
        let txid = lock.info.outpoint.txid;
        if lock.alone()
            && let Err(e) = self.lib.settle(txid).await
        {
            tracing::warn!(%txid, error = %e, "could not record a finished shield lock settled");
        }
        // The shielded note is the library's once a pass finds it.
        self.lib.sync_now().await;
    }
}

/// Read the shield lock's proved state and keep any proved remainder.
pub(crate) async fn read_spent(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    outpoint: OutPoint,
) -> SpentRead {
    let spent = lib.spent(outpoint).await;
    keep_remaining(session, wallet, outpoint, spent).await;
    spent
}

async fn keep_remaining(
    session: &NetworkSession,
    wallet: WalletId,
    outpoint: OutPoint,
    spent: SpentRead,
) {
    if let SpentRead::Remaining { credits } = spent {
        tracing::warn!(%outpoint, credits, "a shield lock Platform proved partly used");
        let kind = LockKindId::Shielded;
        locks::record_remaining(session, wallet, kind, outpoint, credits).await;
    }
}

impl<L: ShieldedLib> ShieldLocks<'_, L> {
    /// Whether the tracked lock at `outpoint` is a restored one; not while
    /// the journal is unread.
    async fn restored(&self, outpoint: OutPoint) -> bool {
        let Some(own) = self.lib.own_locks() else {
            return false;
        };
        (self.lib.shield_lock_rows().await.iter())
            .find(|l| l.info.outpoint == outpoint)
            .is_some_and(|l| locks::origin(l, &own) == LockOrigin::Restored)
    }
}

impl<L> ShieldLocks<'_, L> {
    async fn marks(&self, mark: Mark) -> HashSet<OutPoint> {
        locks::marks_of(self.session, self.wallet, LockKindId::Shielded, mark).await
    }

    async fn record(&self, mark: Mark, lock: &KindLock) {
        let at = lock.info.outpoint;
        locks::record(self.session, self.wallet, LockKindId::Shielded, mark, at).await;
    }
}
