//! Identity top-up (DP1-06, DASHPAY F8): an asset lock funded from the
//! Core balance, then Platform's IdentityTopUp from it.
//!
//! No table of its own: a top-up's state is platform-wallet's tracked
//! `IdentityTopUp` lock and P2b's dispatch journal (the funding step's
//! marker and its signed locks, E0-04 §2a). Platform takes a lock once, so
//! the lock is the idempotency key past the funding, and the funding is
//! held to at most once by its step:
//!
//! - **The step.** Identity `i`'s top-ups fund under `topup/<i>-<k>/funding`,
//!   `k` the first of its steps the journal does not read `Sent` (one that
//!   funded a lock). A step read `MaybeSent` or `WillBeSent` refuses the
//!   top-up (`platform.broadcast_unknown`, `platform.will_be_sent`), so a
//!   funding whose outcome is unknown is never repeated; one read `NotSent`
//!   is retried under the same step, which the funding gate admits only so.
//! - **The lock.** While a top-up lock of the identity is [`Standing::Open`]
//!   or [`Standing::ConsumptionUnknown`], a new top-up is refused
//!   `credits.top_up_pending{txid}`: the host applies that one
//!   (`resume_top_up`) rather than funding again. A lock is tracked before
//!   it is broadcast (H12), so a lock that may be out is always found.
//! - **The apply** builds nothing: `FromExistingAssetLock` signs only the
//!   transition's proof with the lock's credit key, so it runs under a
//!   plain call permit with the lease's uncounted funding signer, taken
//!   before the funding call charges the budget.
//!
//! Only a proof settles a lock: of its apply, or of its use, which
//! `restored_locks.rs` reads from Platform's proved state for a pending
//! one. The library marks an applied one `Consumed`, and the journal
//! records either settled (`top_up_settled`, schema 8). Platform's "already consumed" proves nothing (any node can
//! say it), so it reads [`TopUpState::ConsumptionUnknown`] and settles
//! nothing; the library keeps such a lock, and one a restore read back
//! from the chain, `RecoveredFromChain` (final, consumption unknown). A
//! lock a dw top-up funded is known by its funding step's signed-lock
//! record, which the journal keeps for good: such a lock stays pending
//! and blocking until such a proof, which the user can ask for with
//! `resolve_top_up`. The journal's records outlive a wallet's removal
//! like the signed locks do, while the library's `Consumed` mark goes with
//! `wallet.sqlite`: a wallet removed and imported again reads its applied
//! top-ups back settled (review). Any other recovered lock is one an
//! earlier install sent. Most were applied then, so it neither pends nor
//! blocks until Platform's proved state shows it unused
//! (`restored_locks.rs`): it is then a top-up cut off before its Platform
//! step, which pends and blocks as this install's own does. One proved used
//! is left alone for good, and one no apply can take (too small, or not its
//! transaction's first credit output) is never listed nor in the way.
//! "Finish transfers" offers Platform any other.
//! Until the journal is read nothing can be told apart, so every call but
//! Finish answers `platform.unavailable` (review L5).
//!
//! A lock paying the key family no identity owns (`IdentityTopUpNotBound`,
//! which older mobile apps used) tops up the wallet's identity when it has
//! exactly one and its discovery is complete; otherwise nothing says whose
//! it was, and it is left.
//!
//! The identity's write lock (`identity_writes.rs`) is held throughout,
//! from before the grant is redeemed, so a balance read before and after
//! the apply measures it alone.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use dashcore::{OutPoint, Txid};
use dpp::prelude::Identifier;
use dw_appdb::dispatch::TopUpSettled;
use dw_vault::VaultSigner;
use platform_wallet::{AssetLockFundingType, TrackedAssetLock};

use super::credits::{PendingTopUp, StuckTopUpFunding, TopUpOutcome, TopUpQuote, TopUpState};
use super::errors::{CreditsError, IdentityError, PlatformError};
use super::flows::{BudgetPurpose, FlowKind, GrantRequest};
use super::identity_writes::identity_locks;
use super::lease::mode_b::TrackedRow;
use super::lease::{CallPermit, FundingKey, Lease, LeaseError};
use super::money_gate::Subject;
use super::registration::{FinishReport, RegistrationWait, funding_cap};
use super::registration_flow::{
    FundError, LockInfo, LockStatus, PwLib, RegistrationLib as Reg, Spendable, parse_identity,
};
use super::restored_locks::{self, Restored};
use super::startup::StartupStatus;
use super::unfinished_locks::SpentRead;
use crate::{EngineError, NetworkSession, WalletId};

/// How long `resume_top_up` waits for a lock's proof (a `Built` lock is
/// broadcast again first).
const RESUME_PROOF_WAIT: Duration = Duration::from_secs(30);

/// What the apply returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    /// Platform's new balance, proved.
    Balance(u64),
    /// Platform reported the lock taken already, unproved.
    Taken,
}

/// What a tracked top-up lock is to the gates (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Out with no proof yet, or proved and not applied (one read back
    /// from the chain: proved unused): it pends and blocks the identity's
    /// top-ups.
    Open,
    /// A lock a dw top-up funded, final, its consumption unknown: it pends
    /// and blocks until Platform's proof says which.
    ConsumptionUnknown,
    /// Applied with proof or resolved by the user (recorded in the
    /// journal), or an earlier install's not known to be unused.
    Settled,
}

/// What the gates know of the wallet's locks beyond their status.
struct Known {
    /// The locks a dw top-up funded; `None` until the journal is read, when
    /// every recovered lock counts as one (fail closed).
    ours: Option<HashSet<Txid>>,
    /// The locks the journal records settled (a proved apply or the
    /// user's word); none when they cannot be read (they pend, fail
    /// closed).
    settled: HashSet<Txid>,
    /// The earlier installs' locks Platform proved used, for good.
    used: HashSet<OutPoint>,
    /// The locks it proved unused, this install's too.
    unused: HashSet<OutPoint>,
    /// The least a lock must hold for Platform to take it as a top-up;
    /// `None` when it cannot be read.
    least: Option<u64>,
}

impl Known {
    /// Also records settled each lock of ours among `locks` the library
    /// holds `Consumed` and the journal does not yet (one applied before
    /// the record existed, or whose record failed), so a wallet removed
    /// and imported again still reads it settled.
    async fn of(session: &NetworkSession, wallet: WalletId, locks: &[LockInfo]) -> Self {
        let settled = (session.leases.top_ups_settled(wallet).await).unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %wallet, error = %e, "could not read the settled top-ups");
            HashSet::new()
        });
        let known = Self {
            ours: session.leases.top_up_lock_txids(wallet),
            settled,
            used: restored_locks::used(session, wallet).await,
            unused: session.platform.identity_checks.unused(wallet),
            // Platform's own floor, not the larger least this app offers.
            least: (session.cost_table().ok()).map(|t| t.top_up_fee.div_ceil(t.credits_per_duff)),
        };
        for lock in locks {
            let txid = lock.outpoint.txid;
            if lock.status == LockStatus::Consumed
                && !known.settled.contains(&txid)
                && known.ours.as_ref().is_some_and(|o| o.contains(&txid))
            {
                settle(session, wallet, txid, TopUpSettled::Applied).await;
            }
        }
        known
    }

    fn standing(&self, lock: &LockInfo) -> Standing {
        match lock.status {
            _ if self.done(lock) => Standing::Settled,
            _ if self.restored(lock) => {
                match self.finishable(lock) && self.unused.contains(&lock.outpoint) {
                    true => Standing::Open,
                    false => Standing::Settled,
                }
            }
            LockStatus::RecoveredFromChain if !self.unused.contains(&lock.outpoint) => {
                Standing::ConsumptionUnknown
            }
            _ => Standing::Open,
        }
    }

    /// Applied, resolved, or proved used.
    fn done(&self, lock: &LockInfo) -> bool {
        lock.status == LockStatus::Consumed
            || self.settled.contains(&lock.outpoint.txid)
            || self.used.contains(&lock.outpoint)
    }

    /// No top-up of this install sent it, whatever its status: the catch-up
    /// waits for the proof of every lock the library tracks, a restore's too.
    /// The library tracks its own just before the journal has it (`Built`).
    fn restored(&self, lock: &LockInfo) -> bool {
        lock.status != LockStatus::Built
            && (self.ours.as_ref()).is_some_and(|o| !o.contains(&lock.outpoint.txid))
    }

    /// An apply can take it: Platform refuses one below its minimum, and the
    /// library signs with the key of a transaction's first credit output.
    fn finishable(&self, lock: &LockInfo) -> bool {
        lock.outpoint.vout == 0 && self.least.is_none_or(|least| lock.amount >= least)
    }
}

/// Records the lock `txid` settled in the journal; a failed write is
/// logged (the lock then reads from the library's mark, or pends).
async fn settle(session: &NetworkSession, wallet: WalletId, txid: Txid, how: TopUpSettled) {
    if let Err(e) = session.leases.settle_top_up(wallet, txid, how).await {
        tracing::warn!(%txid, ?how, error = %e, "could not record a top-up's lock settled");
    }
}

/// Records the lock `txid`, which Platform proved used, applied when a
/// top-up of this install sent it.
pub(super) async fn settle_own(session: &NetworkSession, wallet: WalletId, txid: Txid) {
    if (session.leases.top_up_lock_txids(wallet)).is_some_and(|ours| ours.contains(&txid)) {
        settle(session, wallet, txid, TopUpSettled::Applied).await;
    }
}

/// platform-wallet as a top-up uses it; [`PwLib`] is the real one, tests
/// script a fake.
pub(crate) trait TopUpLib: Send + Sync {
    /// The wallet's identities: index and base58 id.
    fn identities(&self) -> impl Future<Output = Result<Vec<(u32, String)>, PlatformError>> + Send;
    /// The wallet's tracked `IdentityTopUp` locks.
    fn top_up_locks(&self) -> impl Future<Output = Vec<LockInfo>> + Send;
    fn spendable(&self) -> impl Future<Output = Result<Spendable, PlatformError>> + Send;
    /// E0-04's `fee_bound_worst`: the funding permit's fee quote for `duffs`.
    fn fee_bound(&self, duffs: u64) -> impl Future<Output = Result<u64, PlatformError>> + Send;
    /// What holds a funding back (SPV behind, the identities unknown), as
    /// for a registration.
    fn funding_hold(&self) -> Option<RegistrationWait>;
    /// No peer is connected (`RegistrationLib::no_peers`).
    fn no_peers(&self) -> bool {
        false
    }
    fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        duffs: u64,
    ) -> impl Future<Output = Result<CallPermit, FundError>> + Send;
    /// Builds, tracks and broadcasts the lock with `permit`'s counting
    /// funding signer, and waits for its InstantSend lock.
    fn fund(
        &self,
        duffs: u64,
        identity_index: u32,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
    fn wait_proof(
        &self,
        outpoint: OutPoint,
        timeout: Duration,
    ) -> impl Future<Output = Result<(), FundError>> + Send;
    /// The tracked lock at `outpoint` as P2b reads it, for the resume gate.
    fn tracked_row(&self, outpoint: OutPoint) -> impl Future<Output = Option<TrackedRow>> + Send;
    /// Platform's balance of `identity`, proved and stored; `None` when
    /// Platform has none.
    fn refresh_balance(
        &self,
        identity: Identifier,
    ) -> impl Future<Output = Result<Option<u64>, PlatformError>> + Send;
    /// Platform's proved state of the lock at `outpoint`, read with no
    /// signature.
    fn spent(&self, _outpoint: OutPoint) -> impl Future<Output = SpentRead> + Send {
        std::future::ready(SpentRead::Unread)
    }
    /// IdentityTopUp of `identity` from the proved lock at `outpoint`.
    fn apply(
        &self,
        identity: Identifier,
        outpoint: OutPoint,
        signer: &VaultSigner,
    ) -> impl Future<Output = Result<Applied, PlatformError>> + Send;
}

/// Runs `body` on the engine runtime with the wallet's library.
pub(crate) async fn on_lib<T, E, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<PlatformError> + Send + 'static,
    F: FnOnce(Arc<NetworkSession>, Arc<PwLib>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, E>> + Send + 'static,
{
    let session = Arc::clone(session);
    let rt = session.rt.clone();
    rt.spawn(super::trust::WaitBound::carry(async move {
        let _op = session.enter().await.map_err(PlatformError::from)?;
        session
            .require_wallet(&wallet_id)
            .map_err(PlatformError::from)?;
        let (_, lib) = PwLib::open(&session, wallet_id).await?;
        body(Arc::clone(&session), Arc::new(lib)).await
    }))
    .await
    .map_err(|e| PlatformError::from(EngineError::from(e)))?
}

/// What a top-up of `duffs` to `identity` needs, checked by the quote and
/// by the top-up under the identity's write lock.
struct Plan {
    identity: Identifier,
    index: u32,
    fee_duffs: u64,
    total_duffs: u64,
    credits: u64,
}

async fn check<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    identity: &str,
    duffs: u64,
) -> Result<Plan, CreditsError> {
    let id = parse_identity(identity)?;
    let index = (lib.identities().await?.into_iter())
        .find(|(_, i)| *i == identity)
        .map(|(index, _)| index)
        .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    let table = session.cost_table()?;
    if duffs < table.top_up_min_duffs {
        return Err(CreditsError::BelowMinimum {
            min: table.top_up_min_duffs,
            max: None,
        });
    }
    if let Some((lock, _)) = (open_locks(session, wallet, lib).await?.into_iter())
        .find(|(l, _)| l.identity_index == index)
    {
        return Err(CreditsError::TopUpPending {
            txid: lock.outpoint.txid.to_string(),
        });
    }
    let fee_duffs = lib.fee_bound(duffs).await?;
    let spendable = lib.spendable().await?;
    let total_duffs = duffs.saturating_add(fee_duffs);
    if spendable.duffs < total_duffs {
        return Err(CreditsError::FundingInsufficient {
            needed: total_duffs,
            available: spendable.duffs,
            held: Some(spendable.held_duffs),
            held_reason: spendable.held_reason,
        });
    }
    if spendable.protected > 0 {
        return Err(CreditsError::CoinsLocked);
    }
    Ok(Plan {
        identity: id,
        index,
        fee_duffs,
        total_duffs,
        credits: duffs
            .saturating_mul(table.credits_per_duff)
            .saturating_sub(table.top_up_fee),
    })
}

/// The wallet's top-up locks that pend and block (not [`Standing::Settled`]):
/// a new top-up of their identity would fund twice. `platform.unavailable`
/// until the dispatch journal is read: no recovered lock can be told
/// apart before (review L5).
async fn open_locks<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Result<Vec<(LockInfo, Standing)>, PlatformError> {
    if !session.leases.journal_ready() {
        return Err(PlatformError::Unavailable);
    }
    let locks = lib.top_up_locks().await;
    let known = Known::of(session, wallet, &locks).await;
    Ok((locks.into_iter())
        .filter_map(|l| {
            let standing = known.standing(&l);
            (standing != Standing::Settled).then_some((l, standing))
        })
        .collect())
}

/// The top-up locks `restored_locks` asks Platform about once they have
/// their proof: those an earlier install of the seed sent that an apply could
/// take and Platform is not known to have taken, and this install's own that
/// still pend with their proof, since a top-up cut off before it recorded its
/// Platform step may have worked. None until the journal is read.
pub(super) async fn to_check<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Restored {
    if !session.leases.journal_ready() {
        return Restored::default();
    }
    let locks = lib.top_up_locks().await;
    let known = Known::of(session, wallet, &locks).await;
    (locks.iter())
        .filter(|l| {
            !known.done(l)
                && match known.restored(l) {
                    true => known.finishable(l),
                    false => l.status.has_proof(),
                }
        })
        .collect()
}

/// The base58 id of the wallet's identity at `index`.
fn identity_at(identities: &[(u32, String)], index: u32) -> Option<&String> {
    (identities.iter())
        .find(|(i, _)| *i == index)
        .map(|(_, id)| id)
}

pub(crate) async fn quote<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    identity: &str,
    duffs: u64,
) -> Result<TopUpQuote, CreditsError> {
    session.settle_unsent_fundings(wallet).await;
    let plan = check(session, wallet, lib, identity, duffs).await?;
    refreshed_step(session, wallet, plan.index).await?;
    Ok(TopUpQuote {
        fee_duffs: plan.fee_duffs,
        total_duffs: plan.total_duffs,
        credits: plan.credits,
        grant: GrantRequest {
            max_duffs: plan.total_duffs,
            max_credits: 0,
        },
    })
}

/// The lease `grant` names (a `TopUp` lease of this wallet), or a new one
/// redeemed from it.
async fn authority(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
) -> Result<Lease, PlatformError> {
    match session.lease_for(&wallet, grant) {
        Some(lease) => {
            let lease = lease?;
            if lease.flow() != FlowKind::TopUp {
                return Err(PlatformError::GrantInvalid);
            }
            Ok(lease)
        }
        None => Ok(session
            .begin_lease(wallet, FlowKind::TopUp, &[grant.to_owned()])
            .await?),
    }
}

/// What holds a funding back, as the code the host sees: SPV behind,
/// the identities not unlocked yet, or not known (the bring-up running or
/// not answered; the call has it run again).
pub(super) fn held(wait: RegistrationWait) -> PlatformError {
    match wait {
        RegistrationWait::Unlock => PlatformError::SignerUnavailable,
        RegistrationWait::Network | RegistrationWait::Startup => PlatformError::Unavailable,
        _ => PlatformError::ContextUnavailable,
    }
}

/// Identity `index`'s top-up step `k` (module doc).
pub(super) fn top_up_step(index: u32, k: u32) -> String {
    format!("topup/{index}-{k}/funding")
}

/// The step the next top-up of identity `index` funds under: the first
/// the funding gate admits. A step that funded a lock (`Sent`), whose
/// marker stands over nothing sent (a crash before its signature) or that
/// Repair resolved is passed; one that may be out (`MaybeSent`,
/// `WillBeSent`) refuses the top-up.
pub(super) fn next_step(
    session: &NetworkSession,
    wallet: WalletId,
    index: u32,
) -> Result<String, PlatformError> {
    use super::flows::DispatchState as D;
    use super::lease::FundingBlock as B;
    for k in 0.. {
        let step = top_up_step(index, k);
        match session.leases.funding_block(wallet, &step) {
            None => return Ok(step),
            Some(B::Step(Some(D::MaybeSent))) => {
                return Err(PlatformError::BroadcastUnknown { artifact: step });
            }
            Some(B::Step(Some(D::WillBeSent))) => {
                return Err(PlatformError::WillBeSent { artifact: step });
            }
            Some(B::Step(_) | B::StepCancelled) => {}
            Some(block) => return Err(LeaseError::FundingBlocked(block).into()),
        }
    }
    unreachable!("the steps are unbounded")
}

async fn refreshed_step(
    session: &NetworkSession,
    wallet: WalletId,
    index: u32,
) -> Result<String, PlatformError> {
    if !session.leases.refresh_funding(wallet).await {
        return Err(PlatformError::Unavailable);
    }
    next_step(session, wallet, index)
}

pub(crate) async fn top_up<L: TopUpLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    identity: &str,
    duffs: u64,
    grant: &str,
) -> Result<TopUpOutcome, CreditsError> {
    (session.platform)
        .settle_startup_hold(wallet, || lib.funding_hold())
        .await;
    if let Some(wait) = lib.funding_hold() {
        if wait == RegistrationWait::Startup {
            // Ask for a run now: the session's own next one can be minutes away.
            session.platform.retry_startup(wallet);
        }
        return Err(held(wait).into());
    }
    // Until the dispatch journal is read, every step would read `MaybeSent`
    // and the recovered locks could not be told apart: a retry after the
    // load funds (review L5).
    if !session.leases.journal_ready() {
        return Err(PlatformError::Unavailable.into());
    }
    let id = parse_identity(identity)?;
    if !(lib.identities().await?.iter()).any(|(_, i)| i == identity) {
        return Err(PlatformError::Identity(IdentityError::NotFound).into());
    }
    // Rule 5 (DP3-04): the identity the credits go to verified, before its
    // write lock (not held across the wait) and before the grant.
    (session.money_gate(Subject::Identity(wallet, id)).await)
        .map_err(|refusal| CreditsError::from(refusal.platform()))?;
    let locks = identity_locks(wallet, id);
    let _write = locks.write.lock().await;
    // Under the write lock, so no concurrent top-up of the identity funds
    // in between, and before the grant is redeemed, so a refusal keeps it.
    session.settle_unsent_fundings(wallet).await;
    let plan = check(session, wallet, lib, identity, duffs).await?;
    let step = refreshed_step(session, wallet, plan.index).await?;
    // The cap is read without redeeming the grant, so a grant too small
    // for the quote is left for a smaller top-up.
    let remaining = funding_cap(session, wallet, grant).await?;
    if plan.total_duffs > remaining {
        return Err(PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Funding,
            needed: plan.total_duffs,
            remaining,
        }
        .into());
    }
    let lease = authority(session, wallet, grant).await?;
    // Before the funding charges the budget (module doc).
    let signer = lease
        .uncounted_funding_signer()
        .map_err(PlatformError::from)?;
    let key = FundingKey {
        funding_type: AssetLockFundingType::IdentityTopUp,
        identity_index: plan.index,
        account: 0,
    };
    let funded = lease
        .scope_step(Some(step.clone()), async {
            if lib.no_peers() {
                return Err(FundError::Refused(PlatformError::ContextUnavailable));
            }
            let permit = lib.funding_permit(&lease, step.clone(), key, duffs).await?;
            let funded = lib.fund(duffs, plan.index, &permit).await;
            permit.finish_funded(&funded).await;
            funded
        })
        .await;
    // The step's own lock decides, never the call's result alone: a lock
    // the step did not sign is not this top-up's.
    let signed = session.leases.signed_lock_txids(wallet, &step);
    let own = (lib.top_up_locks().await.into_iter()).find(|l| signed.contains(&l.outpoint.txid));
    let Some(lock) = own else {
        return Err(match funded {
            // Refused, and the step unsent (`platform_fund.rs`).
            Err(FundError::Refused(e) | FundError::NotSent(e) | FundError::Rejected(e))
                if signed.is_empty() =>
            {
                e.into()
            }
            Err(FundError::Insufficient { needed, available }) if signed.is_empty() => {
                let balance = lib.spendable().await.ok();
                CreditsError::FundingInsufficient {
                    needed,
                    available,
                    held: balance.map(|b| b.held_duffs),
                    held_reason: balance.and_then(|b| b.held_reason),
                }
            }
            Err(FundError::CoinsLocked) => CreditsError::CoinsLocked,
            Err(FundError::CoinsChanged) => CreditsError::CoinsChanged,
            // Signed and not tracked (or tracked and gone): its outcome is
            // the step's to tell.
            _ => PlatformError::BroadcastUnknown { artifact: step }.into(),
        });
    };
    let txid = lock.outpoint.txid.to_string();
    if !lock.status.has_proof() {
        tracing::info!(%txid, ?funded, "a top-up's lock waits for its proof");
        return Ok(TopUpOutcome {
            txid,
            state: TopUpState::ProofWaiting,
        });
    }
    let state = apply(
        session,
        wallet,
        lib,
        &lease,
        &signer,
        plan.identity,
        lock.outpoint,
    )
    .await;
    Ok(TopUpOutcome { txid, state })
}

/// Applies the proved lock at `outpoint` to `identity` under a call
/// permit of `lease`, the identity's write lock held by the caller; a
/// proved apply is recorded settled in the journal.
async fn apply<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    lease: &Lease,
    signer: &VaultSigner,
    identity: Identifier,
    outpoint: OutPoint,
) -> TopUpState {
    let before = balance_of(lib, identity).await;
    let applied = lease
        .scope(async {
            let permit = lease.call_permit("top-up", None)?;
            let applied = lib.apply(identity, outpoint, signer).await;
            permit.finish(applied.is_ok());
            applied
        })
        .await;
    match applied {
        Ok(Applied::Balance(balance)) => {
            settle(session, wallet, outpoint.txid, TopUpSettled::Applied).await;
            TopUpState::Applied {
                credits_added: before.map(|b| balance.saturating_sub(b)),
                balance: Some(balance),
            }
        }
        Ok(Applied::Taken) if lib.spent(outpoint).await == SpentRead::Consumed => {
            tracing::info!(%outpoint, "Platform proved a top-up's lock used before");
            settle(session, wallet, outpoint.txid, TopUpSettled::Applied).await;
            restored_locks::record_used(session, wallet, outpoint).await;
            TopUpState::AlreadyApplied {
                balance: balance_of(lib, identity).await,
            }
        }
        Ok(Applied::Taken) => {
            tracing::warn!(%outpoint, "Platform reports a top-up's lock taken, unproved; it stays pending");
            restored_locks::forget_unused(session, wallet, outpoint);
            TopUpState::ConsumptionUnknown {
                balance: balance_of(lib, identity).await,
            }
        }
        Err(e) => {
            tracing::warn!(%outpoint, error = %e, "a top-up's apply failed; the lock stays tracked");
            TopUpState::NotApplied {
                error: e.code().to_owned(),
            }
        }
    }
}

fn invalid(detail: &str) -> PlatformError {
    PlatformError::InvalidArgument {
        detail: detail.into(),
    }
}

fn parse_txid(txid: &str) -> Result<Txid, PlatformError> {
    txid.parse().map_err(|_| invalid("txid is not a hex txid"))
}

/// `identity`'s balance, read again; `None` when it cannot be.
async fn balance_of<L: TopUpLib>(lib: &L, identity: Identifier) -> Option<u64> {
    lib.refresh_balance(identity).await.ok().flatten()
}

/// The wallet's top-up locks that pend ([`open_locks`]), oldest identity
/// index first.
pub(crate) async fn pending<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
) -> Result<Vec<PendingTopUp>, PlatformError> {
    let identities = lib.identities().await?;
    let unused = session.platform.identity_checks.unused(wallet);
    let mut out: Vec<PendingTopUp> = (open_locks(session, wallet, lib).await?.into_iter())
        .map(|(l, standing)| PendingTopUp {
            txid: l.outpoint.txid.to_string(),
            identity: identity_at(&identities, l.identity_index).cloned(),
            identity_index: l.identity_index,
            duffs: l.amount,
            proved: l.status.has_proof(),
            consumption_unknown: standing == Standing::ConsumptionUnknown,
            proved_unused: unused.contains(&l.outpoint),
        })
        .collect();
    out.sort_by(|a, b| (a.identity_index, &a.txid).cmp(&(b.identity_index, &b.txid)));
    Ok(out)
}

/// The wallet's top-up fundings whose outcome is unknown: the steps that
/// refuse the identities' next top-ups, read on fresh tracked rows as
/// `next_step` reads them (DP1-10 D3). Until the dispatch journal is read,
/// or the rows cannot be, `platform.unavailable`.
pub(crate) async fn stuck<L: TopUpLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
) -> Result<Vec<StuckTopUpFunding>, PlatformError> {
    if !session.leases.journal_ready() || !session.leases.refresh_funding(wallet).await {
        return Err(PlatformError::Unavailable);
    }
    let steps =
        (session.leases.stuck_top_up_steps(wallet)).map_err(|_| PlatformError::Unavailable)?;
    let identities = lib.identities().await?;
    Ok((steps.into_iter())
        .map(|(step, state)| {
            let identity_index = step_index(&step);
            StuckTopUpFunding {
                identity: identity_index
                    .and_then(|i| identity_at(&identities, i))
                    .cloned(),
                identity_index: identity_index.unwrap_or(u32::MAX),
                worked_on: (session.leases.lock_worked_on(wallet, &step)).map(|t| t.to_string()),
                step,
                state,
            }
        })
        .collect())
}

/// The identity index of a top-up step (`topup/<i>-<k>/funding`).
fn step_index(step: &str) -> Option<u32> {
    (step.strip_prefix("topup/"))
        .and_then(|s| s.split_once('-'))
        .and_then(|(i, _)| i.parse().ok())
}

pub(crate) async fn resume<L: TopUpLib>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &L,
    txid: &str,
    grant: &str,
) -> Result<TopUpOutcome, CreditsError> {
    let txid = parse_txid(txid)?;
    let lock_of = async || {
        (lib.top_up_locks().await.into_iter())
            .find(|l| l.outpoint.txid == txid && l.outpoint.vout == 0)
            .ok_or_else(|| invalid("no top-up lock has that txid"))
    };
    let index = lock_of().await?.identity_index;
    let identity = identity_at(&lib.identities().await?, index)
        .and_then(|id| parse_identity(id).ok())
        .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    let locks = identity_locks(wallet, identity);
    let _write = locks.write.lock().await;
    let txid_hex = txid.to_string();
    let outcome = |state| TopUpOutcome {
        txid: txid_hex.clone(),
        state,
    };
    // Read again under the write lock: a concurrent apply may have taken
    // it. Only the library's proved mark is taken: a lock Platform said
    // was taken, unproved, a resolved or a historical one, is asked again.
    let lock = lock_of().await?;
    if lock.status == LockStatus::Consumed {
        return Ok(outcome(TopUpState::AlreadyApplied {
            balance: balance_of(lib, identity).await,
        }));
    }
    if !lock.status.has_proof() {
        // The wait broadcasts a `Built` lock again: never one a funding
        // call of this process signed before its record is durable (E0-04
        // §2a.7).
        if let Some(row) = lib.tracked_row(lock.outpoint).await
            && let Some(step) = session.leases.unrecorded_signer_of(wallet, &row)
        {
            return Err(PlatformError::WillBeSent { artifact: step }.into());
        }
        if !session
            .proved_unless_closed(lib.wait_proof(lock.outpoint, RESUME_PROOF_WAIT))
            .await
        {
            return Ok(outcome(TopUpState::ProofWaiting));
        }
    }
    // Only the apply needs the grant: every refusal above keeps it.
    let lease = authority(session, wallet, grant).await?;
    let signer = lease
        .uncounted_funding_signer()
        .map_err(PlatformError::from)?;
    let state = apply(
        session,
        wallet,
        lib,
        &lease,
        &signer,
        identity,
        lock.outpoint,
    )
    .await;
    Ok(outcome(state))
}

/// Records the user's resolution of the pending, proved top-up lock `txid`
/// (`resolve_top_up`) in the journal: a `consumption_unknown` one, or one
/// a resume answered `ConsumptionUnknown` while its ChainLock was still to
/// come. Under its identity's write lock, so no apply of it runs
/// meanwhile; a lock without a proof was never applied and is refused.
/// Platform's proved state decides: a lock it shows unused has added nothing
/// yet and keeps pending (`credits.top_up_pending`), as does one it does not
/// answer for (`platform.unavailable`), so the user's word alone never lets a
/// second top-up be paid while the first can still be finished.
pub(crate) async fn resolve<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    txid: &str,
) -> Result<(), CreditsError> {
    let txid = parse_txid(txid)?;
    let lock_of = async || {
        (open_locks(session, wallet, lib).await?.into_iter())
            .find(|(l, _)| l.outpoint.txid == txid && l.status.has_proof())
            .ok_or_else(|| invalid("no pending top-up of that txid is proved"))
    };
    let index = lock_of().await?.0.identity_index;
    let identity = identity_at(&lib.identities().await?, index)
        .cloned()
        .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
    let locks = identity_locks(wallet, parse_identity(&identity)?);
    let _write = locks.write.lock().await;
    let (lock, _) = lock_of().await?;
    match lib.spent(lock.outpoint).await {
        SpentRead::Consumed => {}
        SpentRead::Unread => return Err(PlatformError::Unavailable.into()),
        read @ (SpentRead::Unspent | SpentRead::Remaining { .. }) => {
            if read == SpentRead::Unspent {
                restored_locks::note_unused(session, wallet, lock.outpoint);
            }
            return Err(CreditsError::TopUpPending {
                txid: txid.to_string(),
            });
        }
    }
    (session.leases)
        .settle_top_up(wallet, txid, TopUpSettled::Applied)
        .await
        .map_err(|e| {
            tracing::warn!(%txid, error = %e, "could not record a top-up's resolution");
            PlatformError::Unavailable
        })?;
    tracing::info!(%txid, "the user resolved a top-up lock");
    Ok(())
}

/// "Finish transfers" for top-ups: every proved top-up lock of a known
/// identity that the library does not hold applied is applied under
/// `lease`, a settled one too (a historical or resolved lock Platform had
/// not taken credits the identity). Builds no lock and waits for no proof:
/// a lock without one stays pending (E0-04's catch-up sends it again). An
/// unproved "already consumed" leaves a pending lock pending. A settled
/// lock is counted only when Platform applies it: any other answer
/// (already consumed, a cached refusal of the same transition, an error)
/// counts nothing, as `pending_top_ups` lists nothing for it.
/// Fails when it cannot read the wallet's identities (the wallet left the
/// manager): it counts nothing then, not "nothing pending".
pub(crate) async fn finish<L: TopUpLib>(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &L,
    lease: &Lease,
    report: &mut FinishReport,
) -> Result<(), PlatformError> {
    let identities = lib.identities().await?;
    let signer = match lease.uncounted_funding_signer() {
        Ok(signer) => Some(signer),
        Err(e) => {
            tracing::warn!(error = %e, "Finish transfers has no funding signer for top-ups");
            None
        }
    };
    let all = lib.top_up_locks().await;
    let known = Known::of(session, wallet, &all).await;
    let applied = |l: &LockInfo| l.status == LockStatus::Consumed;
    for lock in all {
        if applied(&lock)
            || known.used.contains(&lock.outpoint)
            || (known.restored(&lock) && !known.finishable(&lock))
        {
            continue;
        }
        let settled = known.standing(&lock) == Standing::Settled;
        let identity =
            identity_at(&identities, lock.identity_index).and_then(|id| parse_identity(id).ok());
        let (Some(identity), Some(signer), true) = (identity, &signer, lock.status.has_proof())
        else {
            report.still_pending += u32::from(!settled);
            continue;
        };
        let locks = identity_locks(wallet, identity);
        let _write = locks.write.lock().await;
        // Read again under the write lock: a concurrent apply may have
        // taken it.
        let now = (lib.top_up_locks().await.into_iter()).find(|l| l.outpoint == lock.outpoint);
        if now.as_ref().is_none_or(applied) {
            continue;
        }
        match apply(session, wallet, lib, lease, signer, identity, lock.outpoint).await {
            TopUpState::Applied { .. } => {
                report.resumed += 1;
                report.completed += 1;
            }
            // Used before, proved: nothing is left of it to finish.
            TopUpState::AlreadyApplied { .. } => {}
            // A settled lock Platform did not apply: nothing was resumed.
            _ if settled => {}
            _ => {
                report.resumed += 1;
                report.still_pending += 1;
            }
        }
    }
    Ok(())
}

impl TopUpLib for PwLib {
    async fn identities(&self) -> Result<Vec<(u32, String)>, PlatformError> {
        Reg::identities(self).await
    }

    async fn top_up_locks(&self) -> Vec<LockInfo> {
        let locks = self.wallet.asset_locks().list_tracked_locks().await;
        let unbound =
            |l: &TrackedAssetLock| l.funding_type == AssetLockFundingType::IdentityTopUpNotBound;
        let discovered = || {
            (self.session.dashpay_startup(&self.wallet_id))
                .is_ok_and(|s| s.startup == StartupStatus::Ready && !s.identity_scan_incomplete)
        };
        let only = match locks.iter().any(unbound) && discovered() {
            true => match Reg::identities(self).await.as_deref() {
                Ok([(index, _)]) => Some(*index),
                _ => None,
            },
            false => None,
        };
        let ours = (self.session.leases.top_up_lock_txids(self.wallet_id)).unwrap_or_default();
        (locks.into_iter())
            .filter_map(|l| {
                let identity_index = match l.funding_type {
                    AssetLockFundingType::IdentityTopUp => l.identity_index,
                    AssetLockFundingType::IdentityTopUpNotBound => only?,
                    _ => return None,
                };
                // The scan files another device's lock it saw
                // InstantSend-locked so, without the proof: there is
                // nothing to apply yet.
                let status = match super::registration_flow::lock_status(&l.status) {
                    LockStatus::InstantSendLocked
                        if l.proof.is_none() && !ours.contains(&l.out_point.txid) =>
                    {
                        LockStatus::Broadcast
                    }
                    status => status,
                };
                Some(LockInfo {
                    outpoint: l.out_point,
                    registration: false,
                    identity_index,
                    account: l.account_index,
                    amount: l.amount,
                    status,
                })
            })
            .collect()
    }

    async fn spent(&self, outpoint: OutPoint) -> SpentRead {
        super::unfinished_locks::proved_spent(&self.sdk, outpoint).await
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        Reg::spendable(self).await
    }

    async fn fee_bound(&self, duffs: u64) -> Result<u64, PlatformError> {
        // Refused here, before anything is approved.
        let fee = self.session.lock_fee(self.wallet_id, duffs).await?;
        match fee.too_many {
            Some(n) => Err(super::lock_inputs::too_many(Some(n))),
            None => Ok(fee.duffs),
        }
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        Reg::funding_hold(self)
    }

    fn no_peers(&self) -> bool {
        Reg::no_peers(self)
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        duffs: u64,
    ) -> Result<CallPermit, FundError> {
        Reg::funding_permit(self, lease, step, key, duffs).await
    }

    async fn fund(
        &self,
        duffs: u64,
        identity_index: u32,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        restored_locks::add_keys(&self.session, self.wallet_id, identity_index)
            .await
            .map_err(FundError::Refused)?;
        self.fund_lock(
            AssetLockFundingType::IdentityTopUp,
            duffs,
            identity_index,
            permit,
        )
        .await
    }

    async fn wait_proof(&self, outpoint: OutPoint, timeout: Duration) -> Result<(), FundError> {
        Reg::wait_proof(self, outpoint, timeout).await
    }

    async fn tracked_row(&self, outpoint: OutPoint) -> Option<TrackedRow> {
        Reg::tracked_row(self, outpoint).await
    }

    async fn refresh_balance(&self, identity: Identifier) -> Result<Option<u64>, PlatformError> {
        match self
            .wallet
            .identity()
            .refresh_identity_balance(&identity)
            .await
        {
            Ok(balance) => Ok(Some(balance)),
            Err(platform_wallet::PlatformWalletError::IdentityBalanceUnavailable(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    async fn apply(
        &self,
        identity: Identifier,
        outpoint: OutPoint,
        signer: &VaultSigner,
    ) -> Result<Applied, PlatformError> {
        use platform_wallet::wallet::asset_lock::AssetLockFunding;
        let funding = AssetLockFunding::FromExistingAssetLock {
            out_point: outpoint,
            consume_invitation_voucher: false,
        };
        match (self.wallet.identity())
            .top_up_identity_with_funding(&identity, funding, signer, None)
            .await
        {
            Ok(written) => Ok(Applied::Balance(written.value)),
            // The library keeps the lock "consumption unknown" with its
            // ChainLock proof (it cannot authenticate the report).
            Err(platform_wallet::PlatformWalletError::AssetLockAlreadyConsumed(_)) => {
                Ok(Applied::Taken)
            }
            Err(e) => Err(e.into()),
        }
    }
}
