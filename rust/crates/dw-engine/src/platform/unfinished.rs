//! Unfinished transfers (0.2 recovery; m4-dashpay-engine §2.14): funding
//! asset locks whose credit output pays one of the wallet's funding keys
//! and whose Platform side is not known to have happened, Core → Shielded
//! (funding type 5, [`ShieldLocks`]) and Core → the wallet's own Platform
//! address (type 4, [`FundLocks`]), its own and those a restore read back
//! from the chain, and finishing one on the same outpoint. Only Platform's
//! proved execution finishes a lock; nothing here funds, builds a lock or
//! changes a balance.

use std::sync::Arc;
use std::time::Instant;

use dashcore::{OutPoint, Txid};
use serde::{Deserialize, Serialize};

use super::dashpay::DashPay;
use super::errors::{CreditsError, PlatformError, ShieldedError};
use super::flows::FlowKind;
use super::lease::Lease;
use super::platform_fund::{self, FundLib, PwFund};
use super::shielded_pool::{PwShielded, on_pool, on_pool_signing};
use super::unfinished_auto as auto;
use super::unfinished_funds::FundLocks;
use super::unfinished_locks::{self as locks, LockKind};
use super::unfinished_remainder as remainder;
use super::unfinished_shields::ShieldLocks;
use crate::{NetworkSession, PlatformChange, WalletId};

/// A kind of funding lock whose apply moves the lock's value to the
/// wallet's own Platform-side balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockKindId {
    /// `AssetLockShieldedAddressTopUp` (type 5): to the wallet's shielded
    /// account 0.
    Shielded,
    /// `AssetLockAddressTopUp` (type 4): to one of the wallet's own
    /// Platform payment addresses.
    PlatformAddress,
}

/// Where an unfinished lock came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockOrigin {
    /// One of the kind's funding steps on this install signed it.
    ThisDevice,
    /// No funding step here signed it: a restore read it back from the
    /// chain (an earlier install's, or another device's).
    Restored,
}

/// What an unfinished lock waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnfinishedState {
    /// No InstantSend or ChainLock proof yet: nothing to apply.
    Confirming,
    /// This device's, proved and not tried, or tried and refused before its
    /// signature; or a restored one Platform's proved state recently showed
    /// unused.
    Ready,
    /// An apply may have executed, unproved: it failed after its signature,
    /// Platform answered "already consumed" for it, this device's lock was
    /// read back from the chain, or it is a restored one, whatever its proof,
    /// that Platform may already have taken.
    Checking,
    /// Platform answered "already consumed" for this restored lock,
    /// unproved: listed apart, and checked again on request. Reserved: not
    /// set in this version.
    ReportedUsed,
    /// The kind is not active on this network's Platform yet.
    NotActive,
    /// Can't be finished in this version: a credit output other than its
    /// transaction's first (`vout` ≠ 0), whose key the pinned library's
    /// apply does not re-derive. Never offered a finish.
    Unsupported,
    /// Too small to finish: worth less than the Platform fee its apply
    /// pays, so the apply would leave nothing. Never offered a finish. A
    /// partly used lock (`remaining_credits`) whose remaining value is below
    /// Platform's fee for moving it reads this too, and is never offered a
    /// recover.
    TooSmall,
    /// Platform proved the lock partly used (a transfer to Shielded refused
    /// after a penalty): `remaining_credits` are left, at least Platform's
    /// fee for moving them. Never applied again as its kind; offered a
    /// recover to the wallet's own Platform address
    /// ([`DashPay::recover_transfer`]).
    Recoverable,
}

/// A funding lock paying one of the wallet's funding keys whose Platform
/// side is not known to have happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedLock {
    pub txid: String,
    /// The credit output's index in the lock's payload.
    pub vout: u32,
    pub kind: LockKindId,
    /// The credit output's value.
    pub duffs: u64,
    pub origin: LockOrigin,
    pub state: UnfinishedState,
    /// For a lock Platform proved partly used, the credits that proved read
    /// left; a recover reads them again before it signs.
    pub remaining_credits: Option<u64>,
}

fn recovery_plan(txid: &str, vout: u32) -> [u8; 32] {
    use dashcore::hashes::sha256;
    sha256::Hash::hash(format!("recover-shield:{txid}:{vout}").as_bytes()).to_byte_array()
}

impl UnfinishedLock {
    pub fn shield_recovery_plan(&self) -> Option<[u8; 32]> {
        (self.kind == LockKindId::Shielded && self.origin == LockOrigin::Restored)
            .then(|| recovery_plan(&self.txid, self.vout))
    }
}

/// How finishing one lock ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LockFinish {
    /// Platform's proved execution: the lock is settled.
    Applied,
    /// The lock was used before: Platform proves it (type 4), or answered
    /// "already consumed" for its outpoint, unproved, and its kind takes that
    /// as finished elsewhere (a restored type-5 lock). It leaves the lists,
    /// and nothing is settled or counted as this wallet's but an own fund
    /// that had signed. This device's own shield locks read `Checking`
    /// instead.
    ReportedUsed,
    /// The apply may have executed, unproved.
    Checking,
    /// The lock has no proof yet.
    ProofWaiting,
    /// Refused before the lock's credit key signed anything: nothing reached
    /// Platform. `error` is the refusal's code.
    NotApplied { error: String },
}

/// What a recover of a partly used transfer to Shielded would move
/// ([`DashPay::recover_transfer_quote`]), from Platform's proved state when
/// asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RecoverQuote {
    /// `credits` are left, at least `fee_credits`, Platform's fee for moving
    /// them: a recover's grant carries exactly `credits`.
    Ready { credits: u64, fee_credits: u64 },
    /// `credits` are left, less than `fee_credits`: never recovered.
    TooSmall { credits: u64, fee_credits: u64 },
    /// Nothing left to move: recovered, or Platform proved it used up.
    Finished,
    /// Not recoverable now (the network gate, no proved read, not partly
    /// used): the refusal's code.
    NotApplied { error: String },
}

/// What Repair's "Finish transfers" did with one kind's unfinished
/// transfers ([`super::FinishReport::by_kind`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransfersReport {
    pub kind: LockKindId,
    /// Locks tried: applied, used before, or left checking.
    pub resumed: u32,
    /// Proved applied.
    pub completed: u32,
    /// Still unfinished: confirming, not active, not finishable in this
    /// version, too small, refused, or checking.
    pub still_pending: u32,
}

/// The wallet's unfinished transfers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedTransfers {
    /// By txid, then output.
    pub locks: Vec<UnfinishedLock>,
    /// SPV and the wallet's bring-up (with it a restore's scan) have caught
    /// up: until then a restored lock may be missing.
    pub complete: bool,
    /// The kinds whose locks could not be read (their side not open, the
    /// dispatch journal unread): none of theirs is listed, and the host says
    /// they couldn't be checked. The other kinds' are listed all the same.
    pub unread: Vec<LockKindId>,
    /// The background check of restored transfers runs, or starts with
    /// this read: a restored lock listed Checking may not have been read
    /// yet. Once it is false, a restored lock still Checking is one whose
    /// check got no proved answer (or whose apply may have executed), and
    /// Check again is its way out.
    pub checking: bool,
}

impl DashPay {
    /// The wallet's unfinished transfers ([`UnfinishedTransfers`]), each
    /// kind read on its own side: one that can't be read (the shielded side
    /// not open, the dispatch journal unread) is `unread`, the others listed
    /// all the same. With no kind read, the first one's refusal
    /// (`platform.unavailable` until the journal is read).
    pub async fn unfinished_transfers(&self) -> Result<UnfinishedTransfers, PlatformError> {
        let wallet = self.wallet_id;
        let shields = on_pool(&self.session, wallet, move |session, lib| async move {
            let kind = ShieldLocks::new(&session, wallet, &lib);
            let listed = kind_transfers(&kind).await?;
            Ok((listed, checking(&session, wallet, &kind).await))
        })
        .await
        .map_err(platform);
        let funds = platform_fund::on_lib(
            &self.session,
            wallet,
            false,
            move |session, lib| async move {
                let kind = FundLocks::new(&session, wallet, &lib);
                let listed = kind_transfers(&kind).await?;
                Ok((listed, checking(&session, wallet, &kind).await))
            },
        )
        .await
        .map_err(credits);
        let running = [&shields, &funds]
            .into_iter()
            .any(|kind| matches!(kind, Ok((_, true))));
        let mut out = transfers([
            (LockKindId::Shielded, shields.map(|(listed, _)| listed)),
            (LockKindId::PlatformAddress, funds.map(|(listed, _)| listed)),
        ])?;
        out.checking = running;
        Ok(out)
    }

    /// Finishes the unfinished transfer of `kind` at `txid`:`vout`: the
    /// lock's `FromExistingAssetLock` to the wallet's own destination of the
    /// kind, under a lease of the kind's flow begun from `grant` (or named
    /// by it), signed with the lock's credit key and no other key. Never a
    /// new lock, new funding or other coins; only a proved apply settles it.
    pub async fn finish_transfer(
        &self,
        kind: LockKindId,
        txid: String,
        vout: u32,
        grant: String,
    ) -> Result<LockFinish, PlatformError> {
        let wallet = self.wallet_id;
        let outpoint = move || lock_outpoint(&txid, vout);
        match kind {
            LockKindId::Shielded => {
                on_pool_signing(&self.session, wallet, move |session, lib| async move {
                    let outpoint = outpoint()?;
                    let kind = ShieldLocks::new(&session, wallet, &lib);
                    let lease = || async {
                        let own = kind.own_locks().ok_or(PlatformError::Unavailable)?;
                        let rows = kind.locks().await;
                        let row = rows
                            .iter()
                            .find(|row| row.info.outpoint == outpoint)
                            .ok_or(PlatformError::Unavailable)?;
                        if locks::origin(row, &own) == LockOrigin::Restored {
                            let plan = recovery_plan(&outpoint.txid.to_string(), outpoint.vout);
                            Ok(session
                                .shield_payment_lease(wallet, &grant, 1, plan)
                                .await?)
                        } else {
                            authority(&session, wallet, &grant, kind.flow()).await
                        }
                    };
                    Ok(locks::finish(&kind, outpoint, lease).await?)
                })
                .await
                .map_err(platform)
            }
            LockKindId::PlatformAddress => platform_fund::on_lib(
                &self.session,
                wallet,
                true,
                move |session, lib| async move {
                    let outpoint = outpoint()?;
                    Ok(finish_fund(&session, wallet, &lib, outpoint, &grant).await?)
                },
            )
            .await
            .map_err(credits),
        }
    }

    /// What a recover of the partly used transfer to Shielded at
    /// `txid`:`vout` would move ([`RecoverQuote`]), read from Platform's
    /// proved state now; size the recover's grant from it.
    pub async fn recover_transfer_quote(
        &self,
        txid: String,
        vout: u32,
    ) -> Result<RecoverQuote, PlatformError> {
        let wallet = self.wallet_id;
        platform_fund::on_lib(
            &self.session,
            wallet,
            false,
            move |session, lib| async move {
                let outpoint = lock_outpoint(&txid, vout)?;
                Ok(remainder::quote(&session, wallet, &lib, outpoint).await?)
            },
        )
        .await
        .map_err(credits)
    }

    /// Recovers what is left on the partly used transfer to Shielded at
    /// `txid`:`vout` to the wallet's own Platform receive address (no other
    /// destination), under a `PlatformAddressFund` lease redeemed from
    /// `grant`, whose credits cap must be the credits Platform's proved
    /// state shows left now. Behind the shield flow's network gate; signed
    /// with the lock's credit key and no other; only a proved apply settles
    /// it.
    pub async fn recover_transfer(
        &self,
        txid: String,
        vout: u32,
        grant: String,
    ) -> Result<LockFinish, PlatformError> {
        let wallet = self.wallet_id;
        platform_fund::on_lib(
            &self.session,
            wallet,
            true,
            move |session, lib| async move {
                let outpoint = lock_outpoint(&txid, vout)?;
                Ok(remainder::recover(&session, wallet, &lib, outpoint, &grant).await?)
            },
        )
        .await
        .map_err(credits)
    }
}

/// The outpoint `txid`:`vout` a call names.
fn lock_outpoint(txid: &str, vout: u32) -> Result<OutPoint, PlatformError> {
    let txid: Txid = (txid.trim().parse()).map_err(|_| PlatformError::InvalidArgument {
        detail: "txid is not a hex txid".into(),
    })?;
    Ok(OutPoint { txid, vout })
}

/// Whether `kind`'s background check runs; one starts when a restored lock
/// is due ([`auto::due`]).
async fn checking(session: &Arc<NetworkSession>, wallet: WalletId, kind: &impl LockKind) -> bool {
    let checks = session.hub.auto_checks.of(wallet, kind.id());
    if checks.running() {
        return true;
    }
    if auto::due(kind, &checks).await.is_empty() {
        return false;
    }
    start_checks(session, wallet, kind.id());
    true
}

/// Starts `kind`'s background check of the wallet's restored locks, unless
/// one runs: one lock per step, each step on the kind's side as a list read
/// is (so a close waits for one read at most), [`auto::PACE`] apart. When it
/// ends, the kind's Platform change makes the hosts read the list again.
pub(crate) fn start_checks(session: &Arc<NetworkSession>, wallet: WalletId, kind: LockKindId) {
    let checks = session.hub.auto_checks.of(wallet, kind);
    let Some(running) = checks.begin() else {
        return;
    };
    let weak = Arc::downgrade(session);
    session.rt.spawn(async move {
        loop {
            let Some(session) = weak.upgrade() else {
                return;
            };
            let step = Arc::clone(&checks);
            let read = match kind {
                LockKindId::Shielded => on_pool(&session, wallet, move |s, lib| async move {
                    Ok(auto::check_next(&ShieldLocks::new(&s, wallet, &lib), &step).await)
                })
                .await
                .map_err(|e| e.code().to_owned()),
                LockKindId::PlatformAddress => {
                    platform_fund::on_lib(&session, wallet, false, move |s, lib| async move {
                        Ok(auto::check_next(&FundLocks::new(&s, wallet, &lib), &step).await)
                    })
                    .await
                    .map_err(|e| e.code().to_owned())
                }
            };
            let wake = match read {
                Ok(Some(_)) => None,
                Ok(None) => Some(checks.next_wakeup()),
                Err(code) => {
                    tracing::warn!(%wallet, ?kind, %code, "the check of restored transfers stopped");
                    Some(auto::RECHECK_AFTER)
                }
            };
            if let Some(delay) = wake {
                drop(running);
                let change = match kind {
                    LockKindId::Shielded => PlatformChange::Shielded,
                    LockKindId::PlatformAddress => PlatformChange::PlatformAddresses,
                };
                session.hub.pump.mark_platform(wallet, [change]);
                let at = Instant::now() + delay;
                if checks.wakes_at(at) {
                    let weak = Arc::downgrade(&session);
                    session.rt.spawn(async move {
                        tokio::time::sleep(delay).await;
                        if let Some(session) = weak.upgrade()
                            && checks.woke(at)
                        {
                            start_checks(&session, wallet, kind);
                        }
                    });
                }
                return;
            }
            drop(session);
            tokio::time::sleep(auto::PACE).await;
        }
    });
}

/// One kind's unfinished locks, and whether its side has caught up.
pub(crate) async fn kind_transfers(
    kind: &impl LockKind,
) -> Result<(Vec<UnfinishedLock>, bool), PlatformError> {
    Ok((locks::detect(kind).await?, kind.caught_up()))
}

/// The kinds' unfinished transfers together, by txid, then output: a kind
/// that could not be read is `unread`, the others listed all the same;
/// with none read, the first kind's refusal.
pub(crate) fn transfers(
    kinds: impl IntoIterator<
        Item = (
            LockKindId,
            Result<(Vec<UnfinishedLock>, bool), PlatformError>,
        ),
    >,
) -> Result<UnfinishedTransfers, PlatformError> {
    let (mut listed, mut complete, mut unread, mut refused) = (Vec::new(), true, Vec::new(), None);
    let mut read = false;
    for (kind, got) in kinds {
        match got {
            Ok((locks, caught_up)) => {
                read = true;
                listed.extend(locks);
                complete &= caught_up;
            }
            Err(e) => {
                tracing::warn!(?kind, error = %e, "could not read a kind's unfinished transfers");
                unread.push(kind);
                refused.get_or_insert(e);
            }
        }
    }
    if let (false, Some(e)) = (read, refused) {
        return Err(e);
    }
    listed.sort_by(|a, b| (a.txid.as_str(), a.vout).cmp(&(b.txid.as_str(), b.vout)));
    Ok(UnfinishedTransfers {
        locks: listed,
        complete,
        unread,
        checking: false,
    })
}

/// `finish_transfer` of the type-4 lock at `outpoint` over `lib`.
pub(crate) async fn finish_fund(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl FundLib,
    outpoint: OutPoint,
    grant: &str,
) -> Result<LockFinish, PlatformError> {
    let kind = FundLocks::new(session, wallet, lib);
    let lease = || authority(session, wallet, grant, kind.flow());
    locks::finish(&kind, outpoint, lease).await
}

/// Repair's "Finish transfers" over the unfinished transfers, after the
/// registrations and top-ups and under their `lease`: every kind's
/// unfinished locks, one at a time ([`locks::finish_kind`]).
pub(crate) async fn finish_all(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lease: &Lease,
    report: &mut super::FinishReport,
) {
    match PwShielded::open(session, wallet).await {
        Ok(lib) => {
            locks::finish_kind(
                &ShieldLocks::new(session, wallet, &lib).deposits_only(),
                lease,
                report,
            )
            .await
        }
        Err(e) => {
            tracing::warn!(error = %e, "Finish transfers could not open the shielded side");
            report.unread.push(LockKindId::Shielded);
        }
    }
    match PwFund::open(session, wallet).await {
        Ok(lib) => locks::finish_kind(&FundLocks::new(session, wallet, &lib), lease, report).await,
        Err(e) => {
            tracing::warn!(error = %e, "Finish transfers could not open the Platform address side");
            report.unread.push(LockKindId::PlatformAddress);
        }
    }
}

/// The lease `grant` names (a `flow` lease of this wallet), or a new one
/// redeemed from it. A grant with no funding budget is refused before it is
/// redeemed (the funding signer needs one), so it is kept.
pub(super) async fn authority(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
    flow: FlowKind,
) -> Result<Lease, PlatformError> {
    let funding = super::flows::BudgetPurpose::Funding;
    if super::registration::grant_cap(session, wallet, grant, funding).await? == 0 {
        return Err(PlatformError::NeedsGrant { purpose: funding });
    }
    match session.lease_for(&wallet, grant) {
        Some(lease) => {
            let lease = lease?;
            if lease.flow() != flow {
                return Err(PlatformError::GrantInvalid);
            }
            Ok(lease)
        }
        None => Ok(session
            .begin_lease(wallet, flow, &[grant.to_owned()])
            .await?),
    }
}

/// The fund side's refusals here are all Platform's.
fn credits(e: CreditsError) -> PlatformError {
    match e {
        CreditsError::Platform(e) => e,
        e => PlatformError::Internal {
            detail: e.to_string(),
        },
    }
}

/// The pool's refusals here are all Platform's: the bodies return only
/// [`PlatformError`].
fn platform(e: ShieldedError) -> PlatformError {
    match e {
        ShieldedError::Platform(e) => e,
        e => PlatformError::Internal {
            detail: e.to_string(),
        },
    }
}

/// Tests make one kind's opener fail for one session.
#[cfg(test)]
pub(crate) mod open_fails {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};

    use super::LockKindId;
    use crate::NetworkSession;

    static FAILING: LazyLock<Mutex<HashSet<(usize, LockKindId)>>> = LazyLock::new(Mutex::default);

    fn key(session: &NetworkSession, kind: LockKindId) -> (usize, LockKindId) {
        (std::ptr::from_ref(session) as usize, kind)
    }

    pub(crate) fn set(session: &NetworkSession, kind: LockKindId, fails: bool) {
        let mut failing = FAILING.lock().unwrap();
        match fails {
            true => failing.insert(key(session, kind)),
            false => failing.remove(&key(session, kind)),
        };
    }

    pub(crate) fn get(session: &NetworkSession, kind: LockKindId) -> bool {
        FAILING.lock().unwrap().contains(&key(session, kind))
    }
}
