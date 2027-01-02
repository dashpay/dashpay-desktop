//! Core → Platform address locks (funding type 4) as an unfinished-lock
//! kind ([`LockKind`]), over the fund flow's own library seam
//! ([`FundLib`]). `platform_fund`, `resume_platform_fund` and the
//! recovery's Finish all apply through it, under the same per-wallet lock
//! as a fund. A lock a `paddr/` step of this install signed is this
//! device's; any other the library tracks (a restore's, another device's)
//! is restored. Its records are the runner's, by outpoint
//! ([`locks::record`]), and the journal's `top_up_settled` by txid for a
//! lock alone in its transaction; it keeps no records by txid of unknown
//! consumption (no release wrote any).
//!
//! The apply pays the address the fund's activity record names, else the
//! receive address. While it runs that address is held out of the activity
//! reads; just before it releases a signature the fund's record is armed
//! (made then for a restored lock, paying that address), and disarmed
//! again if none was released. After a proved apply the settle records the
//! rise as the fund's, at most the lock's credits. Platform's "already
//! consumed" for the exact outpoint is unproved: any node can say it. It
//! counts only when Platform's proved state says the same
//! ([`locks::SpentRead::Consumed`], [`FundLib::spent`]); then it is kept
//! ([`Mark::Used`]) apart from an unknown outcome: the kind takes the lock as
//! finished elsewhere, so it leaves the lists
//! ([`locks::LockFinish::ReportedUsed`]), and the record ends as
//! `platform_moves::fund_used` says (completed with its estimate only for an
//! own fund whose apply released a signature; a restored lock's record is
//! removed). Neither settles the lock.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use dashcore::{OutPoint, ScriptBuf, Txid};
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::version::PlatformVersion;
use dw_appdb::dispatch::TopUpSettled;
use dw_vault::{SignerError, VaultError};
use key_wallet::bip32::{DerivationPath, ExtendedPubKey};
use platform_wallet::wallet::asset_lock::tracked::AssetLockStatus;
use platform_wallet::{AssetLockFundingType, PlatformWallet};

use super::errors::{CreditsError, PlatformError};
use super::flows::FlowKind;
use super::platform_fund::{self as fund, FundLib};
use super::platform_moves::{self, FundEvidence, FundHold};
use super::registration_flow::LockStatus;
use super::shielded::move_progress;
use super::unfinished_locks::{
    self as locks, ApplyReply, KindLock, LockKeySigner, LockKind, LockKindId, Mark, Marks, Minimum,
    Readiness, SpentRead, UnfinishedLock, reply_from,
};
use crate::{MoveStage, NetworkSession, PlatformChange, WalletId};

/// The wallet's fund locks as a [`LockKind`].
pub(crate) struct FundLocks<'a, L> {
    session: &'a NetworkSession,
    wallet: WalletId,
    lib: &'a L,
    /// The proved apply [`LockKind::settle`] records: the address it paid,
    /// held out of the activity reads until then, and what its proof shows
    /// that address gained.
    applied: Mutex<Option<Applied>>,
    /// The credits the last settle recorded.
    credited: Mutex<Option<u64>>,
    /// The last [`LockKind::unknown_locks`] could not read the fund records.
    unread: AtomicBool,
}

struct Applied {
    address: String,
    gained: Option<u64>,
    _hold: FundHold,
}

impl<'a, L: FundLib> FundLocks<'a, L> {
    pub(crate) fn new(session: &'a NetworkSession, wallet: WalletId, lib: &'a L) -> Self {
        Self {
            session,
            wallet,
            lib,
            applied: Mutex::default(),
            credited: Mutex::default(),
            unread: AtomicBool::new(false),
        }
    }

    /// Whether the last list was made without the fund records, which could not
    /// be read: what reads Checking there may be one that was never tried.
    pub(crate) fn unread(&self) -> bool {
        self.unread.load(Ordering::Relaxed)
    }

    /// The credits the last settle recorded as the fund's.
    pub(crate) fn credited(&self) -> Option<u64> {
        *self.credited.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn marks(&self, mark: Mark) -> HashSet<OutPoint> {
        locks::marks_of(self.session, self.wallet, LockKindId::PlatformAddress, mark).await
    }

    async fn record(&self, mark: Mark, lock: &KindLock) {
        let at = lock.info.outpoint;
        locks::record(
            self.session,
            self.wallet,
            LockKindId::PlatformAddress,
            mark,
            at,
        )
        .await;
    }

    /// Keeps that Platform proved the lock at `outpoint` used, and ends its
    /// activity record.
    async fn record_used(&self, outpoint: OutPoint, estimate: u64) {
        // Kept first: a failed record write is retried from it.
        let kind = LockKindId::PlatformAddress;
        locks::record(self.session, self.wallet, kind, Mark::Used, outpoint).await;
        let txid = outpoint.txid.to_string();
        if let Err(e) = platform_moves::fund_used(self.session, self.wallet, &txid, estimate).await
        {
            tracing::warn!(%outpoint, error = %e, "could not record a used fund lock in the Platform activity");
        }
    }

    async fn settled_txids(&self) -> HashSet<Txid> {
        (self.session.leases.top_ups_settled(self.wallet).await).unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %self.wallet, error = %e, "could not read the settled funds");
            HashSet::new()
        })
    }

    /// The address the fund paying `recorded` (its record's address, if
    /// any) pays: that one, else the receive address.
    async fn destination(
        &self,
        recorded: Option<&str>,
    ) -> Result<(dpp::address_funds::PlatformAddress, String), PlatformError> {
        if let Some(to) = recorded.and_then(platform_moves::parse) {
            return Ok((to, recorded.unwrap_or_default().to_owned()));
        }
        let to = self.lib.receive_address().await?;
        let address = platform_moves::bech32m(&to, self.lib.network());
        Ok((to, address))
    }
}

impl<L: FundLib> LockKind for FundLocks<'_, L> {
    fn id(&self) -> LockKindId {
        LockKindId::PlatformAddress
    }

    fn flow(&self) -> FlowKind {
        FlowKind::PlatformAddressFund
    }

    async fn locks(&self) -> Vec<KindLock> {
        self.lib.fund_lock_rows().await
    }

    /// The fund steps' signed locks (`paddr/<k>/funding`).
    fn own_locks(&self) -> Option<HashSet<Txid>> {
        self.session.leases.fund_lock_txids(self.wallet)
    }

    async fn settled_locks(&self) -> Marks {
        Marks {
            outpoints: self.marks(Mark::Settled).await,
            txids: self.settled_txids().await,
        }
    }

    /// A lock the app may have ended for before the answer to its apply was
    /// recorded too ([`platform_moves::may_be_applied`]).
    async fn unknown_locks(&self) -> Marks {
        let mut outpoints = self.marks(Mark::Unknown).await;
        let rows = self.lib.fund_lock_rows().await;
        let locks = rows.iter().map(|l| l.info.outpoint);
        let (may_be, read) = platform_moves::may_be_applied(self.session, self.wallet, locks).await;
        self.unread.store(!read, Ordering::Relaxed);
        outpoints.extend(may_be);
        Marks {
            outpoints,
            txids: HashSet::new(),
        }
    }

    async fn reported_locks(&self) -> HashSet<OutPoint> {
        self.marks(Mark::Used).await
    }

    async fn mark_unknown(&self, lock: &KindLock) {
        self.record(Mark::Unknown, lock).await;
    }

    async fn await_start_up(&self) {
        (self.session.platform)
            .settle_startup_hold(self.wallet, || self.lib.funding_hold())
            .await;
    }

    async fn readiness(&self) -> Readiness {
        let hold = || {
            let hold = self.lib.funding_hold();
            self.session.platform.ask_on_startup_hold(self.wallet, hold)
        };
        // A network's version never goes down: what is known to end it does,
        // whether Platform answers or not. The SDK keeps the last version this
        // build knows when Platform runs a newer.
        if let Err(e) = self.session.rules_known() {
            return Readiness::Ended(e.code().into());
        }
        let ended = || {
            let known = PlatformVersion::get(self.lib.protocol_version()).ok()?;
            super::own_address_end::for_lock(known).err()
        };
        if let Some(code) = ended() {
            return Readiness::Ended(code);
        }
        let rules = match fund::answered_gate(self.lib).await {
            Ok(rules) => rules,
            Err(e @ PlatformError::RulesUnsupported) => return Readiness::Ended(e.code().into()),
            Err(e @ PlatformError::FeatureOff { .. }) => {
                return Readiness::NotActive(e.code().into());
            }
            Err(e) => {
                let why = hold().map_or(e, super::topup::held);
                return Readiness::Unread(why.code().into());
            }
        };
        if let Err(code) = super::own_address_end::for_lock(rules) {
            return Readiness::Ended(code);
        }
        match hold() {
            Some(wait) => Readiness::Unread(super::topup::held(wait).code().into()),
            None => Readiness::Ready,
        }
    }

    fn not_active(&self) -> Option<String> {
        let rules = PlatformVersion::get(self.lib.protocol_version()).ok()?;
        platform_moves::sends_active(rules)
            .err()
            .map(|e| e.code().into())
    }

    /// The fund's own minimum (the fee estimate plus one duff), which the
    /// quote refuses below: a lock under it would add nothing.
    fn minimum(&self) -> Option<Minimum> {
        let rules = PlatformVersion::get(self.lib.protocol_version()).ok()?;
        let duffs = fund::minimum_duffs(rules);
        Some(Minimum {
            duffs,
            code: CreditsError::BelowMinimum {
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
        fund::fund_lock(self.wallet)
    }

    async fn before_apply(
        &self,
        _outpoint: OutPoint,
        _lock: &UnfinishedLock,
    ) -> Option<locks::LockFinish> {
        move_progress::advance(MoveStage::PlatformSubmission);
        None
    }

    async fn credit_script(&self, outpoint: OutPoint) -> Option<ScriptBuf> {
        self.lib.credit_script(outpoint).await
    }

    /// Platform's proved state of a restored fund lock, with no apply:
    /// proved used up is kept [`Mark::Used`], as a proved "already
    /// consumed" is after an apply. A fund keeps no remainder: a partly
    /// used one stays Checking. No proved answer is kept for a lock with an
    /// activity record (an earlier finish here armed it, and may have
    /// signed), or whose record can't be read: it reads as unread, so it
    /// stays Checking and is never listed Ready, and its Check again
    /// settles the record.
    async fn check(&self, outpoint: OutPoint) -> SpentRead {
        let spent = self.lib.spent(outpoint).await;
        if spent == SpentRead::Unread {
            return spent;
        }
        let txid = outpoint.txid.to_string();
        match platform_moves::fund_record(self.session, self.wallet, &txid).await {
            Ok(None) => {}
            Ok(Some(_)) => {
                tracing::warn!(%outpoint, ?spent, "a restored fund lock with an activity record: left to Check again");
                return SpentRead::Unread;
            }
            Err(e) => {
                tracing::warn!(%outpoint, ?spent, error = %e, "a restored fund lock's record can't be read: left to Check again");
                return SpentRead::Unread;
            }
        }
        if spent != SpentRead::Consumed {
            return spent;
        }
        let kind = LockKindId::PlatformAddress;
        locks::record(self.session, self.wallet, kind, Mark::Used, outpoint).await;
        spent
    }

    fn checked_unspent(&self) -> HashSet<OutPoint> {
        (self.session.platform.auto_checks)
            .of(self.wallet, self.id())
            .unspent()
    }

    async fn wait_proof(&self, outpoint: OutPoint) -> Option<locks::LockFinish> {
        let wait = self.lib.wait_proof(outpoint, locks::PROOF_WAIT);
        let held = fund::proof_wait(self.session, wait).await.err()?;
        Some(match held {
            Some(why) => locks::LockFinish::NotApplied {
                error: why.code().into(),
            },
            None => locks::LockFinish::ProofWaiting,
        })
    }

    async fn used(&self, outpoint: OutPoint) -> SpentRead {
        let rows = self.lib.fund_lock_rows().await;
        let Some(lock) = rows.iter().find(|l| l.info.outpoint == outpoint) else {
            return SpentRead::Unread;
        };
        let spent = self.lib.spent(outpoint).await;
        if spent != SpentRead::Consumed {
            return spent;
        }
        let estimate = fund::estimate(self.lib, lock.info.amount);
        self.record_used(outpoint, estimate).await;
        (self.session.hub.pump).mark_platform(self.wallet, [PlatformChange::PlatformAddresses]);
        spent
    }

    async fn apply(
        &self,
        outpoint: OutPoint,
        signer: &LockKeySigner<'_>,
    ) -> Result<ApplyReply, PlatformError> {
        let duffs = (self.lib.fund_lock_rows().await.into_iter())
            .find(|l| l.info.outpoint == outpoint)
            .map(|l| l.info.amount)
            .ok_or_else(|| PlatformError::InvalidArgument {
                detail: "no tracked fund lock has that outpoint".into(),
            })?;
        let txid = outpoint.txid.to_string();
        let before = platform_moves::fund_record(self.session, self.wallet, &txid).await?;
        let (to, address) = (self.destination(before.as_ref().map(|r| r.address.as_str()))).await?;
        let estimate = fund::estimate(self.lib, duffs);
        // Until the settle says what the rise is (module doc).
        let first = (!before.is_some_and(|r| r.signed_for())).then_some(outpoint);
        let hold =
            platform_moves::hold_fund(self.session, self.wallet, address.clone(), first).await;
        let signer = ArmingSigner::new(
            signer,
            self.session,
            self.wallet,
            (outpoint, duffs),
            (&address, estimate),
        );
        let applied = self.lib.apply(outpoint, to, &signer).await;
        (self.session.hub.pump).mark_platform(self.wallet, [PlatformChange::PlatformAddresses]);
        let gained = applied.as_ref().ok().copied().flatten();
        let reply = reply_from(applied.map(drop), outpoint, signer.inner.signed());
        let arming = signer.arming.get().copied();
        if !signer.inner.signed()
            && let Some(arming) = arming
            && let Err(e) =
                platform_moves::disarm_fund(self.session, self.wallet, &txid, arming).await
        {
            tracing::warn!(%outpoint, error = %e, "could not disarm a fund that signed nothing");
        }
        match reply {
            Ok(ApplyReply::Done) => {
                *self.applied.lock().unwrap_or_else(PoisonError::into_inner) = Some(Applied {
                    address,
                    gained,
                    _hold: hold,
                });
            }
            Ok(ApplyReply::AlreadyConsumed) => {
                // After the signature the answer is Platform's, unproved;
                // before it, the library's own row, which only a proved
                // apply makes `Consumed`.
                let spent = match signer.inner.signed() {
                    true => self.lib.spent(outpoint).await,
                    false => SpentRead::Consumed,
                };
                if spent != SpentRead::Consumed {
                    tracing::warn!(%outpoint, ?spent, "Platform's unproved \"already consumed\" for a fund lock: Checking");
                    return reply;
                }
                self.record_used(outpoint, estimate).await;
            }
            _ => {}
        }
        reply
    }

    async fn settle(&self, lock: &KindLock) {
        move_progress::advance(MoveStage::CreditPlatform);
        let at = lock.info.outpoint;
        self.record(Mark::Settled, lock).await;
        if lock.alone()
            && let Err(e) = (self.session.leases)
                .settle_top_up(self.wallet, at.txid, TopUpSettled::Applied)
                .await
        {
            tracing::warn!(%at, error = %e, "could not record a fund's lock settled");
        }
        let applied = self
            .applied
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // At most the lock's credits: a rise the cached balance before did
        // not show is not the fund's beyond them.
        let lock_credits = lock.info.amount.saturating_mul(CREDITS_PER_DUFF);
        let credits = (applied.as_ref().and_then(|a| a.gained)).map_or_else(
            || (fund::estimate(self.lib, lock.info.amount), true),
            |g| (g.min(lock_credits), false),
        );
        let address = match &applied {
            Some(a) => Some(a.address.clone()),
            None => (platform_moves::fund_address(self.session, self.wallet, &at.txid.to_string()))
                .await
                .ok()
                .flatten(),
        };
        if let Some(address) = address {
            let row = (at, lock.info.amount);
            if let Err(e) =
                platform_moves::fund_applied(self.session, self.wallet, row, address, credits).await
            {
                tracing::warn!(%at, error = %e, "could not record a fund applied in the Platform activity");
            }
        }
        *self.credited.lock().unwrap_or_else(PoisonError::into_inner) = Some(credits.0);
        drop(applied);
        self.lib.sync_now().await;
        (self.session.hub.pump).mark_platform(self.wallet, [PlatformChange::PlatformAddresses]);
    }
}

/// What the wallet's fund locks' evidence says, by outpoint
/// ([`FundEvidence`]): the library's proved `Consumed` (live, or persisted
/// for a `pending` fund's lock a reopen no longer loads) and the settled
/// records (applied), the reported-used records, the tracked locks, and
/// whether SPV and the wallet's scan caught up. The journal's settled txid
/// counts for a lock alone in its transaction only.
pub(crate) async fn fund_evidence(
    session: &NetworkSession,
    wallet: WalletId,
    pw: &PlatformWallet,
    pending: impl IntoIterator<Item = OutPoint>,
) -> FundEvidence {
    let locks = pw.asset_locks().list_tracked_locks().await;
    let rows = fund::fund_rows(&locks);
    let consumed = (rows.iter())
        .filter(|l| l.info.status == LockStatus::Consumed)
        .map(|l| l.info.outpoint);
    let (persisted, unread_lock_status) = persisted_consumed(session, wallet, pending);
    let settled =
        locks::marks_of(session, wallet, LockKindId::PlatformAddress, Mark::Settled).await;
    let shielded_settled =
        locks::try_marks_of(session, wallet, LockKindId::Shielded, Mark::Settled).await;
    let shielded_remaining = locks::remaining_of(session, wallet, LockKindId::Shielded).await;
    let shielded_proofs_read = shielded_settled.is_ok() && shielded_remaining.is_ok();
    for error in [
        shielded_settled.as_ref().err(),
        shielded_remaining.as_ref().err(),
    ]
    .into_iter()
    .flatten()
    {
        tracing::warn!(wallet_id = %wallet, %error, "could not read shielded completion evidence");
    }
    let by_txid = (session.leases.top_ups_settled(wallet).await).unwrap_or_else(|e| {
        tracing::warn!(wallet_id = %wallet, error = %e, "could not read the settled funds");
        HashSet::new()
    });
    let alone = (rows.iter())
        .filter(|l| l.alone() && by_txid.contains(&l.info.outpoint.txid))
        .map(|l| l.info.outpoint);
    FundEvidence {
        done: consumed
            .chain(persisted)
            .chain(settled)
            .chain(shielded_settled.unwrap_or_default())
            .chain(alone)
            .collect(),
        used_up_shields: shielded_remaining
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(at, credits)| (credits == 0).then_some(at))
            .collect(),
        shielded_proofs_read,
        unread_lock_status,
        reported: locks::marks_of(session, wallet, LockKindId::PlatformAddress, Mark::Used).await,
        tracked: rows.iter().map(|l| l.info.outpoint).collect(),
        tracked_shields: locks
            .iter()
            .filter(|l| l.funding_type == AssetLockFundingType::AssetLockShieldedAddressTopUp)
            .map(|l| l.out_point)
            .collect(),
        sent: rows
            .iter()
            .filter(|l| l.info.status.has_proof())
            .map(|l| l.info.outpoint)
            .collect(),
        caught_up: super::registration_flow::wallet_synced(session, wallet),
    }
}

/// The outpoints among `pending` whose persisted lock row is `Consumed`, or
/// `DrainCompleted`, which `lock_status` also reads as consumed. A failed
/// read is no evidence: those funds stay as they are.
fn persisted_consumed(
    session: &NetworkSession,
    wallet: WalletId,
    pending: impl IntoIterator<Item = OutPoint>,
) -> (Vec<OutPoint>, HashSet<OutPoint>) {
    let Ok(live) = session.live() else {
        return (Vec::new(), pending.into_iter().collect());
    };
    let mut consumed = Vec::new();
    let mut unread = HashSet::new();
    for at in pending {
        match live.persister.asset_lock_status(&wallet.0, &at) {
            Ok(Some(AssetLockStatus::Consumed | AssetLockStatus::DrainCompleted)) => {
                consumed.push(at)
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(%at, error = %e, "reading a fund lock's stored status");
                unread.insert(at);
            }
        }
    }
    (consumed, unread)
}

/// The apply's signer: [`LockKeySigner`], arming the fund's record
/// ([`platform_moves::arm_fund`]) durably before the first signature it asks for, and refusing
/// to sign when that write fails.
pub(crate) struct ArmingSigner<'s, 'a> {
    inner: &'s LockKeySigner<'a>,
    session: &'s NetworkSession,
    wallet: WalletId,
    lock: (OutPoint, u64),
    /// The address the apply pays and the fund's estimate.
    fund: (&'s str, u64),
    /// A recover's record, not a fund's.
    remainder_credits: Option<u64>,
    /// What arming did, once it ran.
    pub(crate) arming: tokio::sync::OnceCell<platform_moves::Arming>,
}

impl<'s, 'a> ArmingSigner<'s, 'a> {
    /// The record of the apply of `lock` pays `fund`: an address, about so
    /// many credits.
    pub(crate) fn new(
        inner: &'s LockKeySigner<'a>,
        session: &'s NetworkSession,
        wallet: WalletId,
        lock: (OutPoint, u64),
        fund: (&'s str, u64),
    ) -> Self {
        Self {
            inner,
            session,
            wallet,
            lock,
            fund,
            remainder_credits: None,
            arming: tokio::sync::OnceCell::new(),
        }
    }

    /// The record is a recover's (`unfinished_remainder`).
    pub(crate) fn recovering(self, credits: u64) -> Self {
        Self {
            remainder_credits: Some(credits),
            ..self
        }
    }
}

#[async_trait::async_trait]
impl key_wallet::Signer for ArmingSigner<'_, '_> {
    type Error = SignerError;

    fn supported_methods(&self) -> &[key_wallet::SignerMethod] {
        key_wallet::Signer::supported_methods(self.inner)
    }

    async fn sign_ecdsa(
        &self,
        path: &DerivationPath,
        sighash: [u8; 32],
    ) -> Result<
        (
            dashcore::ecdsa::EcdsaSignature,
            dashcore::ecdsa::EcdsaPublicKey,
        ),
        SignerError,
    > {
        // Another key is refused below with nothing released: not armed.
        let key = key_wallet::Signer::public_key(self.inner, path).await?;
        if self.inner.is_the_lock_key(&key) {
            let (address, credits) = self.fund;
            let arm = || async {
                let (session, wallet, lock) = (self.session, self.wallet, self.lock);
                platform_moves::arm_fund(
                    session,
                    wallet,
                    lock,
                    address.into(),
                    credits,
                    self.remainder_credits,
                )
                .await
                .map_err(|e| SignerError::Vault(VaultError::Storage(e.to_string())))
            };
            self.arming.get_or_try_init(arm).await?;
        }
        key_wallet::Signer::sign_ecdsa(self.inner, path, sighash).await
    }

    async fn public_key(
        &self,
        path: &DerivationPath,
    ) -> Result<dashcore::ecdsa::EcdsaPublicKey, SignerError> {
        key_wallet::Signer::public_key(self.inner, path).await
    }
}

#[async_trait::async_trait]
impl key_wallet::ExtendedPubKeySigner for ArmingSigner<'_, '_> {
    async fn extended_public_key(
        &self,
        path: &DerivationPath,
    ) -> Result<ExtendedPubKey, SignerError> {
        key_wallet::ExtendedPubKeySigner::extended_public_key(self.inner, path).await
    }
}
