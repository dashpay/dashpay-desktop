//! The registration state machine (DASHPAY §3.4, ROADMAP DP1-02): one
//! `dp_registration` row per flow, advanced one step at a time. Not part of
//! the facade; `registration.rs` calls it.
//!
//! **Idempotent steps.** Every step first asks what an earlier run (in this
//! process, before a kill, or on the machine a backup came from) already
//! did, and adopts it instead of acting again:
//! - an identity at the row's index, or the identity whose id the asset
//!   lock's outpoint derives (Platform derives it the same way);
//! - a tracked asset lock matching the draft's own funding key
//!   (`IdentityRegistration`, the identity index, account 0), whatever its
//!   status, so a lock is never funded twice for one index;
//! - the names: DP1-03's `register_name` asks Platform first.
//!
//! So a kill at any transition leaves a row that ends registered or
//! resumable, and funds are committed only from `FundingSent` on.
//!
//! **The library behind a seam.** [`RegistrationLib`] is what a flow asks of
//! platform-wallet; [`PwLib`] asks it, and the tests script a fake (the
//! DP1-03 `NameNet` pattern).
//!
//! **On E0-04.P2b (Mode B).** The funding call holds P2b's funding permit
//! (`funding_call_permit`): its marker (`registration/<draft>/funding`) is
//! durable before the library starts, the permit charges the funding cap,
//! keeps the wallet's coin fence until the library tracks the lock, and
//! refuses a step that may be out already. The call signs through the
//! permit's funding signer, so P2b records the lock it signed as the step's
//! own (`signed_lock`) before the persister takes it: the one exact
//! provenance a row adopts a lock by, besides its index and the call's own
//! return (Sol r6 R6-01, R6-03). A failed call is read from the tracked
//! rows: a tracked row of the row's is a committed lock; with none, the
//! step's status decides: a call that signed nothing is `NotSent` and the
//! row is retryable again, any other is `MaybeSent`, and the row waits (or
//! fails `platform.broadcast_unknown`) until the lock is tracked again or
//! positive evidence says `NotSent`. The identity step runs under its own
//! resumable step permit (its call in `create_identity`).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use dashcore::{OutPoint, Txid};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
use dpp::identity::{Identity, IdentityPublicKey, KeyID};
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::version::PlatformVersion;
use dw_appdb::{
    Adoption, AppDb, AppDbError, LockOutpoint, NewRegistration, RegistrationChange,
    RegistrationRow, RegistrationUpdate,
};
use dw_vault::LockState;
use tokio::time::Instant;

use super::contacts::Eligibility;
use super::credit_costs;
use super::credits::MaxHeldReason;
use super::errors::{
    ContactError, CreditsError, InvitationError, NameError, PlatformError, RegistrationError,
};
use super::flows::{BudgetPurpose, LeaseStateView};
use super::identity_writes::identity_locks;
use super::invitation_check::Voucher;
use super::invitations::{InvitationInvalidReason, InvitationStatus};
use super::lease::mode_b::{LockFee, ResumedOnce, TrackedRow};
use super::lease::{CallPermit, CallStep, CallStepStatus, DraftKey, FundingKey, Lease, LeaseTable};
use super::names::{self, Lookup, NameOutcome, UsernameCheck};
use super::platform_moves::{PlanFund, PlanWrite, PlanWriter, RegisterAsk, RegisterOutcome};
use super::registration::{RegistrationWait, ShieldedFacts};
use super::registration_ledger::{
    IndexOwner, Ledger, NoIndex, Owner, Reconcile, Standing, StepClaim, Taker, index_after,
};
use super::registration_look::{self, Look};
use super::registration_platform::{self, RegisterPlan};
use super::registration_rows::{Decoded, Funding, Phase, PlatformPlan, ProfileRecord};
use super::registration_shielded::{IndexMatch, ShieldedAsk, ShieldedOutcome};
use super::startup::StartupStatus;
use crate::coins::CoinFence;
use crate::{DashNetwork, NetworkSession, SyncPhase, WalletId};

/// The asset lock of a registration with a plain name: 0.03 DASH, as the
/// iOS wallet locks (`DWDashPayConstants.m`).
pub(crate) const LOCK_DUFFS: u64 = 3_000_000;
/// What a contested name's lock holds past the contest fund: iOS's 0.25
/// DASH (`DWDashPayConstants.m`) less the 0.2 DASH fund it was set for,
/// which pays the identity, the name's fees and leaves some credits.
const CONTESTED_LOCK_MARGIN_DUFFS: u64 = 5_000_000;

/// The least a registration with a contested name locks at the network's
/// protocol version: the contest's fund (rs-platform-version's
/// `contested_document_vote_resolution_fund_required_amount`, the fund to
/// join a contest under 250 contenders) and [`CONTESTED_LOCK_MARGIN_DUFFS`].
/// 0.25 DASH before protocol version 14, 0.15 DASH from it (its fund fell
/// from 0.2 to 0.1 DASH). A contest past 250 contenders asks more, and the
/// plan's credits (the name's own cost) then raise the lock above this.
pub(crate) fn contested_lock_duffs(version: &PlatformVersion) -> u64 {
    let fund = version
        .fee_version
        .vote_resolution_fund_fees
        .contested_document_vote_resolution_fund_required_amount;
    fund.div_ceil(CREDITS_PER_DUFF) + CONTESTED_LOCK_MARGIN_DUFFS
}
/// One duff locked is this many credits on Platform.
pub(crate) const CREDITS_PER_DUFF: u64 = 1_000;
/// What a Core-funded registration's grant asks past the lock and its fee:
/// the funding call charges both, and the identity step's proof signer
/// ([`Lease::uncounted_funding_signer`]) needs a Funding budget left, as
/// Finish transfers' one-duff grant does. Never charged (DP1-09 D30): a
/// lock whose fee rose into it is refused before anything is signed.
pub(crate) const PROOF_AUTHORITY_DUFFS: u64 = 1;
/// The IdentityCreate fee bound until DP1-06's cost table: the pin's base
/// cost (2 000 000 credits, rs-platform-version
/// `state_transition_min_fees/v1.rs`) plus the six keys stored, bounded
/// at 10 KiB like `flows.rs`'s documents (27 400 credits a byte).
pub(crate) const IDENTITY_CREATE_CREDITS: u64 = 300_000_000;
/// The profile document's bound (`flows.rs` `UpdateProfile`).
pub(crate) const PROFILE_CREDITS: u64 = 300_000_000;
/// The library's own InstantSend wait in `create_funded_asset_lock_proof`
/// (`build.rs:1265-1300`): the in-memory key window (§2.6).
pub(crate) const IS_WINDOW: Duration = Duration::from_secs(300);
/// One bounded proof wait of the ChainLock wait, which has no limit: the
/// library's unbounded wait gives up after 180 s with a do-not-retry error
/// (`resume_asset_lock`), a bounded one returns `FinalityTimeout` and the
/// flow waits again.
pub(crate) const CHAINLOCK_POLL: Duration = Duration::from_secs(120);
/// "Finish transfers" waits for no proof, but a `Built` lock is resumed
/// this long so the library broadcasts it again.
pub(crate) const REBROADCAST_WAIT: Duration = Duration::from_secs(5);
/// The pause before a run that waits for the sync or the bring-up, or for
/// the network, steps again (the run keeps its lease, §2.6's one prompt).
const SYNC_POLL: Duration = Duration::from_secs(5);
const NETWORK_RETRY_MIN: Duration = Duration::from_secs(2);
/// A lock's outpoint is written this many times before the run gives up
/// with the storage error, backing off by this much more each time.
const LOCK_WRITE_TRIES: u32 = 3;
const LOCK_WRITE_RETRY: Duration = Duration::from_millis(100);
const NETWORK_RETRY_MAX: Duration = Duration::from_secs(60);

/// The funding step id (E0-04 §7.6), which `dispatch_status` and
/// `DispatchResolved` name.
pub(crate) fn funding_step(draft: i64) -> String {
    format!("registration/{draft}/funding")
}

pub(crate) fn identity_step(draft: i64) -> String {
    format!("registration/{draft}/identity")
}

/// The identity an asset lock creates: Platform's id for a proof of
/// `outpoint` (rs-dpp `create_identifier`, the same for both proof kinds).
pub(crate) fn identity_for(outpoint: OutPoint) -> Identifier {
    ChainAssetLockProof::new(0, outpoint.into()).create_identifier()
}

/// A tracked asset lock's status, as platform-wallet's `AssetLockStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockStatus {
    Built,
    Broadcast,
    InstantSendLocked,
    ChainLocked,
    Consumed,
    RecoveredFromChain,
    /// A registration lock this app can make no identity from
    /// ([`credit_costs::makes_no_identity`]), and whether it has its proof.
    Unfit {
        proved: bool,
    },
}

impl LockStatus {
    /// The row holds a proof: step 2 (`FromExistingAssetLock`) resolves to
    /// it and waits for nothing (E0-04 §4.4).
    pub(crate) fn has_proof(self) -> bool {
        matches!(
            self,
            Self::InstantSendLocked
                | Self::ChainLocked
                | Self::RecoveredFromChain
                | Self::Unfit { proved: true }
        )
    }

    /// The status of a lock no identity can be made from; a used one's stands.
    pub(crate) fn unfit(self) -> Self {
        match self {
            Self::Consumed => self,
            _ => Self::Unfit {
                proved: self.has_proof(),
            },
        }
    }
}

/// A tracked asset lock as the flow reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockInfo {
    pub(crate) outpoint: OutPoint,
    /// Its funding type is `IdentityRegistration`.
    pub(crate) registration: bool,
    pub(crate) identity_index: u32,
    pub(crate) account: u32,
    pub(crate) amount: u64,
    pub(crate) status: LockStatus,
}

impl LockInfo {
    /// A registration lock of account 0: the kind a flow funds.
    pub(crate) fn funds_registration(&self) -> bool {
        self.registration && self.account == 0
    }

    /// The identity index the lock was funded for, when it is known
    /// ([`known_index`]).
    pub(crate) fn known_index(&self) -> Option<u32> {
        known_index(self.status, self.identity_index)
    }
}

/// A registration lock's identity index, when it is the one the lock was
/// funded for. The library's reconstruction from the chain (a restore, a
/// lost row) cannot recover a registration lock's index: it records
/// `UNKNOWN_REGISTRATION_SLOT`, and releases up to 1.0.3 recorded 0. Both
/// read 0 here, with a status past `Built`; only the live pipeline tracks a
/// `Built` row, with the index it was given. So a `Built` lock's index is
/// known, and so is a non-zero one; a 0 past `Built` may be either (Sol r1
/// R1-01).
pub(crate) fn known_index(status: LockStatus, identity_index: u32) -> Option<u32> {
    (status == LockStatus::Built || identity_index != 0).then_some(identity_index)
}

/// The coins of the library's pooled funding sources (BIP44, BIP32,
/// DashPay receiving).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Spendable {
    /// Confirmed and InstantSend-locked coins eligible for asset-lock funding.
    pub(crate) duffs: u64,
    /// How many coins `duffs` are.
    pub(crate) inputs: usize,
    /// A held coin of a collateral's size without its own lock refuses the funding.
    pub(crate) protected: usize,
    /// Funding-account duffs held back from the free amount.
    pub(crate) held_duffs: u64,
    /// The highest-priority reason among held funding-account coins.
    pub(crate) held_reason: Option<MaxHeldReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FundError {
    /// The engine refused before the library call started (a lease that
    /// no longer signs, the coin fence or a replay, the engine's input
    /// bound, the permit gate, a funding key it could not derive): nothing
    /// of this call was signed, so nothing of it can be out. An earlier
    /// call of the step may be.
    Refused(PlatformError),
    /// A proof wait that did not start: it would send an Add's lock again
    /// that Platform doesn't credit, or doesn't answer for. Nothing was sent.
    Held(Box<CreditsError>),
    /// A held coin of a collateral's size without its own lock refuses the funding.
    CoinsLocked,
    /// The proof wait ended without a proof (the 300 s InstantSend wait,
    /// or one bounded ChainLock wait); the lock is still tracked.
    IsTimeout,
    /// The library failed before anything reached the wire: no lock built
    /// at all (coin selection, the build, a key). Positive evidence of
    /// `NotSent` (H12).
    NotSent(PlatformError),
    Insufficient {
        needed: u64,
        available: u64,
    },
    /// The library refused to send the signed lock (no peer connected), and
    /// dropped it with its row: `NotSent` once the wallet is seen to track
    /// no such lock (`lease/unsent.rs`).
    Rejected(PlatformError),
    /// The funding signer's input cap refused the build (a shield's lock
    /// needing more than `max` coins): nothing tracked or sent, the inputs
    /// free, the call `Cancelled` (`CountingFundingSigner::with_input_cap`).
    TooManyInputs {
        max: u64,
    },
    /// A drain's signer refused a coin outside its plan or past its grant
    /// (`CountingFundingSigner::with_drain_cap`): nothing tracked or sent,
    /// the call `Cancelled`.
    CoinsChanged,
    /// A drain's signer refused a build whose credit is below the
    /// library's drain minimum: nothing signed, tracked or sent, the call
    /// `Cancelled`.
    BelowMinimum {
        min: u64,
    },
    /// Any other failure after the call started.
    Failed(PlatformError),
}

/// What a registration asks of platform-wallet.
pub(crate) trait RegistrationLib: Send + Sync {
    /// Every asset lock the wallet tracks.
    fn tracked_locks(&self) -> impl Future<Output = Vec<LockInfo>> + Send;
    /// The wallet's identities: (index, base58 id).
    fn identities(&self) -> impl Future<Output = Result<Vec<(u32, String)>, PlatformError>> + Send;
    fn spendable(&self) -> impl Future<Output = Result<Spendable, PlatformError>> + Send;
    /// The fee quote of a lock of `duffs`. One of too many coins is no error:
    /// the quote also sizes the grant that finishes a lock already sent.
    fn fee_bound(&self, duffs: u64) -> impl Future<Output = Result<LockFee, PlatformError>> + Send;
    /// A replay read live (0.1.x-bal §1), whose re-credits read held (no
    /// `CoinsLocked`): `ContextUnavailable` while one runs (a sync wait),
    /// `RescanInterrupted` while a rescan the user stopped must run again.
    fn replay_refusal(&self) -> impl Future<Output = Option<PlatformError>> + Send {
        async { None }
    }
    /// No peer is connected, so a lock signed now could not be sent. Read
    /// again right before the signature: a phone that left the app has lost
    /// its peers since the first check.
    fn no_peers(&self) -> bool {
        false
    }
    /// What holds a funding (§3.4 Restore rule 1, §2.2 rule 5's hold):
    /// `None` once SPV has synced and the wallet's DashPay bring-up (DP1-05's
    /// same-seed discovery; the library's asset-lock reconstruction runs
    /// with the sync) answered which identity indexes the seed uses. `Sync`
    /// until SPV has synced; `Unlock` for a bring-up that runs again at the
    /// first unlock; `Startup` while the bring-up runs or has not answered
    /// (a run waiting on it has it run again: [`startup_hold`]).
    fn funding_hold(&self) -> Option<RegistrationWait>;
    /// P2b's funding call permit for `step` under `key`, charging
    /// `lock_duffs` and the worst-case fee (E0-04 §2a.6,
    /// `funding_call_permit`): taken under the wallet's coin fence, which it
    /// keeps until the library tracks the lock the call signed. Refused
    /// (`CoinsLocked`) only when the funding policy cannot leave a held coin
    /// out.
    fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        lock_duffs: u64,
    ) -> impl Future<Output = Result<CallPermit, FundError>> + Send;
    /// `create_funded_asset_lock_proof` for `IdentityRegistration` at
    /// `identity_index`, signed by `permit`'s funding signer, so P2b records
    /// the lock it signs as the step's own before the persister takes it:
    /// builds, tracks, broadcasts, and waits up to 300 s for an InstantSend
    /// lock.
    fn fund(
        &self,
        lock_duffs: u64,
        identity_index: u32,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
    /// `resume_asset_lock`: waits for the tracked lock's proof, at most
    /// `timeout` (`IsTimeout` then), broadcasting a `Built` lock again
    /// first. Always bounded: the library's unbounded wait ends after
    /// 180 s with an error that says nothing about the lock. Needs no key.
    fn wait_proof(
        &self,
        outpoint: OutPoint,
        timeout: Duration,
    ) -> impl Future<Output = Result<(), FundError>> + Send;
    /// The tracked lock at `outpoint` as P2b reads it ([`TrackedRow::of`]),
    /// for the resume gate ([`LeaseTable::unrecorded_signer_of`]).
    fn tracked_row(&self, outpoint: OutPoint) -> impl Future<Output = Option<TrackedRow>> + Send;
    /// Whether SPV is caught up with the network (DEC-197: a start past an
    /// unknown funding needs the wallet's history current).
    fn spv_synced(&self) -> impl Future<Output = bool> + Send;
    /// The identity the lock created, if Platform (or the wallet) has it.
    fn find_identity(
        &self,
        outpoint: OutPoint,
    ) -> impl Future<Output = Result<Option<String>, PlatformError>> + Send;
    /// Searches Platform for the seed's identities from index 0, until `gap`
    /// indexes in a row are empty, and stores what it finds. `Err` when the
    /// search could not be done: the vault needs the user, or Platform left a
    /// read unanswered.
    fn search_identities(&self, gap: u32)
    -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// Tracks the registration lock at `outpoint`, which a row holds, at that
    /// row's `index`: the library refuses to register from a lock tracked at
    /// another (`asset_lock/orchestration.rs`
    /// `validate_existing_asset_lock_role`). The two differ for a lock the
    /// library read back from the chain, whose index it cannot know and
    /// reports as 0, and for one "Finish transfers" gave a row of its own.
    /// Only the identity's keys go by the index: the lock's key is found by
    /// its address.
    fn take_index(
        &self,
        outpoint: OutPoint,
        index: u32,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// IdentityCreate from the tracked lock (`FromExistingAssetLock`),
    /// with keys 0–5 of `identity_index`: the transition signed by
    /// `permit`'s counting identity signer (step 2's retries re-sign inside
    /// the one call, E0-04 §2a.3), the lock's proof by the lease's
    /// uncounted funding signer (no lock is built).
    fn register_identity(
        &self,
        outpoint: OutPoint,
        identity_index: u32,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<String, PlatformError>> + Send;
    /// DP1-03's `register_name` under the lease.
    fn register_name(
        &self,
        identity: &str,
        label: &str,
        lease: &Lease,
    ) -> impl Future<Output = Result<NameOutcome, NameError>> + Send;
    /// The identity's DashPay profile as Platform has it (its display name,
    /// public message and avatar URL), `None` if it has none.
    fn platform_profile(
        &self,
        identity: &str,
    ) -> impl Future<Output = Result<Option<ProfileRecord>, PlatformError>> + Send;
    /// Creates the identity's DashPay profile document. Platform refuses a
    /// second one (the profile's unique `$ownerId` index), so the step asks
    /// [`Self::platform_profile`] first.
    fn create_profile(
        &self,
        identity: &str,
        identity_index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// Revises the profile Platform has: the fields `profile` sets replace
    /// its own, the others stay (the library's read-modify-write update).
    fn update_profile(
        &self,
        identity: &str,
        identity_index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// What Platform says of a valid name now ([`names::lookup`]).
    fn name_lookup(
        &self,
        check: &UsernameCheck,
    ) -> impl Future<Output = Result<Lookup, PlatformError>> + Send;
    /// What `register_name`'s grant asks for `label`, in credits.
    fn name_credits(&self, label: &str) -> impl Future<Output = Result<u64, NameError>> + Send;
    /// What a contact request may cost ([`NetworkSession::contact_request_credits`]).
    fn contact_request_credits(&self) -> u64 {
        super::flows::CONTACT_REQUEST_CREDITS
    }
    /// The network's rules, after one proven read of its protocol version
    /// (`protocol.rs`): the contested lock follows them.
    fn platform_version(&self) -> impl Future<Output = &'static PlatformVersion> + Send;
    /// The identity's credits; `None` when Platform does not know it.
    fn credit_balance(
        &self,
        identity: &str,
    ) -> impl Future<Output = Result<Option<u64>, PlatformError>> + Send;
    /// What holds an invitation's claim (DP5-02 D9): [`Self::funding_hold`]
    /// without SPV's sync, since no Core funds move: DP3-04's trust gate
    /// and the bring-up's answer about the seed's identity indexes.
    fn claim_hold(&self) -> Option<RegistrationWait>;
    /// The session's network.
    fn network(&self) -> DashNetwork;
    /// Whether `feature` is enabled for this registration call.
    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        feature.default_for(&self.network())
    }
    /// `NetworkSession::invitation_status` of the stashed link `link_id`,
    /// with the identity a `Valid` link's claim creates (D26).
    fn invitation(
        &self,
        link_id: &str,
    ) -> impl Future<Output = Result<(InvitationStatus, Option<String>), InvitationError>> + Send;
    /// platform-wallet's `claim_invitation` of the link `link` (its text,
    /// read from the stash) for keys 0–5 of `identity_index`, their
    /// witnesses signed by `permit`'s counting identity signer; the
    /// transition's own signature is the voucher key's, in the library.
    /// Builds no Core transaction. The identity created, or adopted when it
    /// carries exactly these keys (the library's idempotent claim).
    fn claim_invitation(
        &self,
        link: &str,
        identity_index: u32,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<String, ClaimError>> + Send;
    /// What a Shielded-funded registration's readiness reads (C-funding
    /// F16, F17): the account's facts once Platform runs and the pool is
    /// active, the platform flag alone otherwise.
    fn shielded_facts(&self) -> impl Future<Output = Result<ShieldedFacts, PlatformError>> + Send;
    /// A Platform-funded registration's plan (C-funding F9): an identity
    /// receiving at least `funding` credits, from one proved read of the
    /// wallet's Platform addresses.
    fn platform_plan(
        &self,
        funding: u64,
    ) -> impl Future<Output = Result<RegisterPlan, CreditsError>> + Send;
    /// One funding pass of a Platform-funded row under its `lease`
    /// (C-funding F9, F10): `write_plan` writes a new plan into the row
    /// before anything is recorded or signed.
    fn platform_fund<'a>(
        &'a self,
        ask: RegisterAsk,
        lease: Option<&'a Lease>,
        write_plan: PlanWriter<'a>,
    ) -> PlanFund<'a>;
    /// DP2-02's contact request from `identity` to `inviter`, under the
    /// registration's `lease` (DP5-02 §4).
    fn request_inviter(
        &self,
        identity: &str,
        inviter: &str,
        lease: &Lease,
    ) -> impl Future<Output = Result<(), ContactError>> + Send;
    /// The wallet's own Platform receive address, bech32m: a Shielded-funded
    /// row's fallback, fixed at Draft (C-funding F13).
    fn fallback_address(&self) -> impl Future<Output = Result<String, PlatformError>> + Send;
    fn shielded_identity_matches_index(
        &self,
        draft_identity: (i64, &str),
        expected_index: u32,
        lease: Option<&Lease>,
    ) -> impl Future<Output = Result<bool, PlatformError>> + Send;

    /// One funding pass of a Shielded-funded row (C-funding F11, F12, F16):
    /// the evidence of a create the row named, else a create under `lease`.
    /// A registered outcome already proves the create's identity key index.
    fn shielded_fund(
        &self,
        ask: ShieldedAsk,
        lease: Option<&Lease>,
    ) -> impl Future<Output = Result<ShieldedOutcome, PlatformError>> + Send;
}

/// How an invitation's claim failed (DP5-02 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimError {
    /// The lock is spent and the identity at its id is not ours, or there
    /// is none (claimed elsewhere, or used another way).
    Claimed,
    /// The link cannot be claimed on this network, or does not parse.
    Invalid,
    /// A stale islock, and the funding block is not chain-locked yet.
    NotChainLocked,
    /// The claim's keys are another identity's (DP5-03 D13): another
    /// identity of this seed holds the claim's index. Platform refuses such
    /// a claim and charges the voucher, so it is never sent again, whether
    /// the library's lookup found the keys first or Platform refused them.
    DuplicateKeys,
    Failed(PlatformError),
}

/// The consensus error a refusal carries, as the broadcast, the wait stream
/// or CheckTx reports it, under any retry envelope.
fn consensus_of(e: &dash_sdk::Error) -> Option<&dpp::consensus::ConsensusError> {
    match e {
        dash_sdk::Error::StateTransitionBroadcastError(e) => e.cause.as_ref(),
        dash_sdk::Error::Protocol(dpp::ProtocolError::ConsensusError(e)) => Some(&**e),
        dash_sdk::Error::NoAvailableAddressesToRetry(last) => consensus_of(last),
        _ => None,
    }
}

/// Platform's refusal of an IdentityCreate whose keys are already in state
/// (DP5-03 D13): `DuplicatedIdentityPublicKeyIdStateError` since protocol
/// v7, `DuplicatedIdentityPublicKeyIdBasicError` before it (rs-drive-abci
/// `validate_unique_identity_public_key_hashes_in_state`).
pub(crate) fn is_duplicate_keys(e: &dash_sdk::Error) -> bool {
    use dpp::consensus::ConsensusError as C;
    use dpp::consensus::basic::BasicError;
    use dpp::consensus::state::state_error::StateError;
    matches!(
        consensus_of(e),
        Some(
            C::StateError(StateError::DuplicatedIdentityPublicKeyIdStateError(_))
                | C::BasicError(BasicError::DuplicatedIdentityPublicKeyIdBasicError(_))
        )
    )
}

/// Platform's refusal of a claim it refused before (DP5-03 D24):
/// `IdentityAssetLockStateTransitionReplayError` for `outpoint`. At the pin
/// (rs-drive-abci `verify_asset_lock_is_not_spent_and_has_enough_balance_v0`)
/// it comes only for a lock partially consumed whose used tags hold this
/// transition's signable bytes, after the fully consumed check. Only an
/// IdentityCreate Platform refused and charged writes a tag: its identifier,
/// its keys' structure or proof of possession (`advanced_structure` v0), its
/// keys already in state (`state` v0, v1), or, in `state` v1, a key's
/// contract bounds or one already expired. So the identical claim was
/// refused and did not land, and is refused again. Of those refusals only
/// the keys in state can meet a claim whose identifier, keys and signatures
/// the library builds: its keys carry no expiry, and their DashPay contract
/// bounds hold on a network with the DashPay contract (another network's
/// refusal is mislabelled, not stranded: it never passes).
pub(crate) fn is_claim_replay(e: &dash_sdk::Error, outpoint: &OutPoint) -> bool {
    use dpp::consensus::ConsensusError as C;
    use dpp::consensus::basic::BasicError;
    matches!(
        consensus_of(e),
        Some(C::BasicError(BasicError::IdentityAssetLockStateTransitionReplayError(r)))
            if r.transaction_id() == outpoint.txid && r.output_index() == outpoint.vout as usize
    )
}

/// Platform's refusal of the claim's keys (DP5-03 D13), or a replay of
/// that refusal for the claim's own lock (D24): [`ClaimError::DuplicateKeys`].
pub(crate) fn claim_refused_for_keys(e: &dash_sdk::Error, outpoint: &OutPoint) -> bool {
    is_duplicate_keys(e) || is_claim_replay(e, outpoint)
}

/// How the library's refusal of a claim reads (DP5-02 §3).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClaimRefusal {
    /// An identity is at the lock's id (`seen`: the library found it), or
    /// Platform refused the lock as consumed: only the engine's own lookup
    /// ([`consumed_lookup`]) says whether it is our claim's (D26). The
    /// library's pre-broadcast check reports our own earlier claim whose
    /// answer was lost the same way as another device's.
    Consumed {
        seen: bool,
    },
    Error(ClaimError),
}

/// The library's refusal of the claim of `outpoint`, as the flow reads it.
/// Platform's refusals the library does not read itself still arrive as
/// `Sdk`: a consumed lock whose identity its lookup did not find, and a
/// replay of a refusal (D24).
pub(crate) fn claim_refusal(
    e: platform_wallet::PlatformWalletError,
    outpoint: &OutPoint,
) -> ClaimRefusal {
    use platform_wallet::PlatformWalletError as E;
    use platform_wallet::error::is_asset_lock_already_consumed;
    ClaimRefusal::Error(match super::errors::library_reason(e) {
        E::InvitationAlreadyClaimed { .. } | E::InvitationClaimedByThisWallet { .. } => {
            return ClaimRefusal::Consumed { seen: true };
        }
        E::Sdk(e) if is_asset_lock_already_consumed(&e, outpoint) => {
            return ClaimRefusal::Consumed { seen: false };
        }
        E::InvitationNetworkMismatch { .. } => ClaimError::Invalid,
        E::AssetLockNotChainLocked { .. } => ClaimError::NotChainLocked,
        E::InvitationKeysAlreadyRegistered { .. } => ClaimError::DuplicateKeys,
        E::Sdk(e) if claim_refused_for_keys(&e, outpoint) => ClaimError::DuplicateKeys,
        // Nothing was broadcast: the trusted quorum source cannot vouch for
        // the lookups yet.
        E::InvitationNotReady(_) => ClaimError::Failed(PlatformError::ContextUnavailable),
        other => ClaimError::Failed(other.into()),
    })
}

/// The outpoint a claim spends, from its link's funding, or why the claim
/// cannot run now. A link without an islock waits for its funding's
/// ChainLock (D21): the library's claim would refuse its proof as invalid
/// data.
pub(crate) fn claim_outpoint(
    has_islock: bool,
    funding: Result<Result<Voucher, InvitationInvalidReason>, PlatformError>,
) -> Result<OutPoint, ClaimError> {
    match funding {
        Ok(Ok(voucher)) if !has_islock && !voucher.chain_locked => Err(ClaimError::NotChainLocked),
        Ok(Ok(voucher)) => Ok(voucher.outpoint),
        Ok(Err(InvitationInvalidReason::AssetLockNotFound)) => {
            Err(ClaimError::Failed(PlatformError::Unavailable))
        }
        Ok(Err(_)) => Err(ClaimError::Invalid),
        Err(e) => Err(ClaimError::Failed(e)),
    }
}

/// Lookups of the identity at a consumed lock's id while none is found,
/// before the claim counts as made elsewhere: a node behind the one that
/// refused may not have it yet.
const CONSUMED_LOOKUPS: u32 = 3;

/// A claim refused because its lock is consumed, read from the engine's
/// own lookup of the identity at the lock's id (the library reports a
/// failed lookup as that refusal too, which must not fail our own landed
/// claim for good). An identity carrying exactly `keys` is ours, adopted
/// as the claim's result (D26: a resent claim is the same bytes, which a
/// node's cache of the refused transition would never answer). A failed
/// lookup is retried. None, or someone else's, is claimed.
pub(crate) fn consumed_verdict(
    found: Result<Option<Identity>, PlatformError>,
    keys: &BTreeMap<KeyID, IdentityPublicKey>,
) -> Result<String, ClaimError> {
    match found {
        Ok(Some(identity)) if carries_keys(&identity, keys) => Ok(b58(&identity.id())),
        Ok(_) => Err(ClaimError::Claimed),
        Err(e) => Err(ClaimError::Failed(e)),
    }
}

/// The identity at a consumed lock's id by `fetch`, looked up again
/// [`NETWORK_RETRY_MIN`] apart while none is found (up to
/// [`CONSUMED_LOOKUPS`]), read by [`consumed_verdict`]. A failed lookup is
/// not repeated here: the row waits and claims again, as it does when none
/// is found at an id the library `seen` an identity at (a node behind the
/// library's answered).
pub(crate) async fn consumed_lookup<F, Fut>(
    mut fetch: F,
    keys: &BTreeMap<KeyID, IdentityPublicKey>,
    seen: bool,
) -> Result<String, ClaimError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Option<Identity>, PlatformError>>,
{
    let mut found = Ok(None);
    for attempt in 0..CONSUMED_LOOKUPS {
        if attempt > 0 {
            tokio::time::sleep(NETWORK_RETRY_MIN).await;
        }
        found = fetch().await;
        if !matches!(found, Ok(None)) {
            break;
        }
    }
    if seen && matches!(found, Ok(None)) {
        return Err(ClaimError::Failed(PlatformError::Unavailable));
    }
    consumed_verdict(found, keys)
}

/// `identity` holds exactly `keys`: the same ids, types and data. Only our
/// signer can prove those keys, so the identity is our claim's. The
/// library's adoption also compares each key's other creation fields.
fn carries_keys(identity: &Identity, keys: &BTreeMap<KeyID, IdentityPublicKey>) -> bool {
    let actual = identity.public_keys();
    actual.len() == keys.len()
        && keys.iter().all(|(id, key)| {
            actual.get(id).is_some_and(|found| {
                found.data() == key.data() && found.key_type() == key.key_type()
            })
        })
}

/// One flow's state in this process (the session's Platform runtime),
/// none of it persisted: the claim's generation lives in the row's
/// `owner`.
#[derive(Debug, Default, Clone)]
pub(crate) struct FlowState {
    /// The claim that drives or decides the flow now (DEC-171): one at a
    /// time, and only its run may call the library for the flow.
    holder: Option<Holder>,
    /// A library call of the holder's run runs: no decision takes the flow.
    pub(crate) in_call: bool,
    /// What the flow waits for, set when it parks or starts a wait.
    pub(crate) wait: Option<RegistrationWait>,
    /// The InstantSend window's end, from an in-memory instant taken at the
    /// funding call (never `updated_at`, §3.4).
    pub(crate) is_until: Option<Instant>,
    /// The lease the running flow signs with.
    pub(crate) lease: Option<Held>,
    /// A lease `resume_registration` handed to a run that has none (or one
    /// that no longer signs); the run takes it at its next keyed step.
    offered: Option<Held>,
    /// The automatic backup of `FundingSent` was scheduled.
    pub(crate) backed_up: bool,
    pub(crate) task: Option<tokio::task::AbortHandle>,
    /// The next this many lock records of the run fail (a test's storage
    /// fault).
    #[cfg(test)]
    lock_write_faults: u32,
    /// Storage faults a test set for the run's next writes.
    #[cfg(test)]
    write_faults: u32,
    /// Automatic backups scheduled for the flow (a test's count).
    #[cfg(test)]
    pub(crate) backups: u32,
}

impl FlowState {
    /// A driver runs the flow (a task's, or "Finish transfers"').
    pub(crate) fn running(&self) -> bool {
        self.holder.is_some_and(|h| h.kind == Kind::Run)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holder {
    /// Unique in the process, so a claim of a flow that was forgotten and
    /// claimed again is never taken for the new one.
    run: u64,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A driver: a decision may take the flow from it between its calls.
    Run,
    /// A discard deciding: nothing takes the flow from it.
    Decide,
}

#[derive(Clone)]
pub(crate) struct Held(pub(crate) Lease);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Held").field(&self.0.id()).finish()
    }
}

/// What a decision took from a run: the run's task (aborted) and lease,
/// which a refused decision hands to a new run.
pub(crate) struct Preempted {
    /// A run held the flow.
    pub(crate) ran: bool,
    pub(crate) lease: Option<Lease>,
}

/// A job of a wallet's registration actor.
type Job = Box<dyn FnOnce() + Send>;

/// Every flow's [`FlowState`], keyed by wallet and draft, and each wallet's
/// registration actor (DEC-173): one thread that runs, one at a time and in
/// the order sent, every claim of the wallet's flows, every read of its
/// `dp_registration` rows that leads to a write, and every write. A job
/// runs to its end whatever happens to the task that sent it, so no claim
/// or write of a task that was aborted lands after a newer one.
#[derive(Debug, Default)]
pub(crate) struct Flows {
    flows: Mutex<HashMap<(WalletId, i64), FlowState>>,
    /// The next claim's `run`.
    runs: AtomicU64,
    /// Each wallet's actor's queue.
    actors: Mutex<HashMap<WalletId, std::sync::mpsc::Sender<Job>>>,
    /// Storage faults a test set for the tap's next lock records.
    #[cfg(test)]
    tap_write_faults: std::sync::atomic::AtomicU32,
    #[cfg(test)]
    fail_actor_spawn: AtomicBool,
}

impl Flows {
    fn with<R>(&self, key: (WalletId, i64), f: impl FnOnce(&mut FlowState) -> R) -> R {
        let mut map = self.flows.lock().unwrap_or_else(PoisonError::into_inner);
        f(map.entry(key).or_default())
    }

    /// Like [`Self::with`], but leaves a forgotten flow forgotten.
    fn with_existing<R>(
        &self,
        key: (WalletId, i64),
        f: impl FnOnce(&mut FlowState) -> R,
    ) -> Option<R> {
        let mut map = self.flows.lock().unwrap_or_else(PoisonError::into_inner);
        map.get_mut(&key).map(f)
    }

    /// `f` on the flow's state while `claim` still holds it.
    fn with_held<R>(&self, claim: &Claim, f: impl FnOnce(&mut FlowState) -> R) -> Option<R> {
        self.with_run(claim.key, claim.run, f)
    }

    /// `f` on the flow's state while `run` still holds it.
    fn with_run<R>(
        &self,
        key: (WalletId, i64),
        run: u64,
        f: impl FnOnce(&mut FlowState) -> R,
    ) -> Option<R> {
        self.with_existing(key, |s| {
            (s.holder.map(|h| h.run) == Some(run)).then(|| f(s))
        })
        .flatten()
    }

    pub(crate) fn get(&self, key: (WalletId, i64)) -> FlowState {
        self.flows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    fn spawn_actor(
        &self,
        rx: std::sync::mpsc::Receiver<Job>,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        #[cfg(test)]
        if self.fail_actor_spawn.swap(false, Ordering::Relaxed) {
            return Err(std::io::Error::other(
                "injected registration actor start failure",
            ));
        }
        std::thread::Builder::new()
            .name("dw-registrations".into())
            .spawn(move || {
                // Ends with the session's `Flows`, the last sender.
                for job in rx {
                    // A job that panics fails its own sender only.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })
    }

    /// Sends `job` to `wallet`'s actor, starting one if none is cached.
    fn send(&self, wallet: WalletId, job: Job) -> Result<(), PlatformError> {
        let mut actors = self.actors.lock().unwrap_or_else(PoisonError::into_inner);
        let actor = match actors.entry(wallet) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let (tx, rx) = std::sync::mpsc::channel();
                self.spawn_actor(rx).map_err(|e| {
                    tracing::error!(error = %e, "could not start the registration actor");
                    PlatformError::Internal {
                        detail: format!("could not start the registration actor: {e}"),
                    }
                })?;
                entry.insert(tx)
            }
        };
        if actor.send(job).is_err() {
            actors.remove(&wallet);
            return Err(PlatformError::Internal {
                detail: "could not deliver the registration job".into(),
            });
        }
        Ok(())
    }

    /// Runs `f` on `wallet`'s actor, after every job sent before it.
    async fn act<R: Send + 'static>(
        &self,
        wallet: WalletId,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> Result<R, PlatformError> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.send(
            wallet,
            Box::new(move || {
                let _ = tx.send(f());
            }),
        )?;
        rx.await.map_err(|_| PlatformError::Internal {
            detail: "the registration job failed".into(),
        })
    }

    /// [`Self::act`] for the changeset tap, which runs inside the
    /// persister and cannot await. No job calls the library, so waiting
    /// for one there cannot wait for the library's own locks.
    fn act_blocking<R: Send + 'static>(
        &self,
        wallet: WalletId,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> Option<R> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(
            wallet,
            Box::new(move || {
                let _ = tx.send(f());
            }),
        )
        .ok()?;
        rx.recv().ok()
    }

    fn new_claim(self: &Arc<Self>, key: (WalletId, i64), s: &mut FlowState, kind: Kind) -> Claim {
        let run = self.runs.fetch_add(1, Ordering::Relaxed) + 1;
        s.holder = Some(Holder { run, kind });
        s.offered = None;
        s.wait = None;
        Claim {
            flows: Arc::clone(self),
            key,
            run,
            owner: 0,
        }
    }

    /// The in-memory half of a claim: a run's while no one holds the flow;
    /// a decision's (a discard) while no call runs and no other decision
    /// holds it, taken from a run between its calls, whose task ends.
    fn admit(self: &Arc<Self>, key: (WalletId, i64), kind: Kind) -> Option<(Claim, Preempted)> {
        let (claim, task, preempted) = self.with(key, |s| {
            let free = match kind {
                Kind::Run => s.holder.is_none(),
                Kind::Decide => !s.in_call && s.holder.is_none_or(|h| h.kind == Kind::Run),
            };
            if !free {
                return None;
            }
            let preempted = Preempted {
                ran: s.running(),
                // A lease offered to the run is the newer authority.
                lease: s.offered.take().or(s.lease.take()).map(|h| h.0),
            };
            let task = s.task.take();
            Some((self.new_claim(key, s, kind), task, preempted))
        })?;
        if let Some(task) = task {
            task.abort();
        }
        Some((claim, preempted))
    }

    /// A claim of the flow and its row, in one job of the actor: admitted,
    /// then the row's `owner` raised, so every write of an earlier claim is
    /// refused and no earlier claim's can follow it. `None` while another
    /// holds the flow (see [`Self::admit`]); a run's also once the row is
    /// gone (a decision's then finds it gone).
    async fn acquire(
        self: &Arc<Self>,
        session: &NetworkSession,
        key: (WalletId, i64),
        kind: Kind,
    ) -> Result<Option<(Claim, Preempted)>, PlatformError> {
        rows_op(session, key.0, move |db, flows| {
            let Some((mut claim, preempted)) = flows.admit(key, kind) else {
                return Ok(None);
            };
            let owner = db.claim_registration(&key.0.to_string(), key.1)?;
            if owner.is_none() && kind == Kind::Run {
                return Ok(None);
            }
            claim.owner = owner.unwrap_or(0);
            Ok(Some((claim, preempted)))
        })
        .await
    }

    /// A driver's claim of the flow and its row; `None` while another holds
    /// the flow, or once the row is gone.
    pub(crate) async fn claim(
        self: &Arc<Self>,
        session: &NetworkSession,
        key: (WalletId, i64),
    ) -> Result<Option<Claim>, PlatformError> {
        Ok(self
            .acquire(session, key, Kind::Run)
            .await?
            .map(|(claim, _)| claim))
    }

    /// A decision's claim (a discard); `None` while a call runs or another
    /// decision holds the flow.
    pub(crate) async fn take(
        self: &Arc<Self>,
        session: &NetworkSession,
        key: (WalletId, i64),
    ) -> Result<Option<(Claim, Preempted)>, PlatformError> {
        self.acquire(session, key, Kind::Decide).await
    }

    /// Marks a library call of `claim`'s run, atomic with a decision's
    /// [`Self::admit`]: `Err(Stop)` once the flow is no longer its.
    fn enter_call<'a>(&'a self, claim: &'a Claim) -> Result<InCall<'a>, Step> {
        self.with_held(claim, |s| s.in_call = true)
            .map(|()| InCall(self, claim))
            .ok_or(Step::Stop)
    }

    /// The flow is still `claim`'s.
    fn holds(&self, claim: &Claim) -> bool {
        self.with_held(claim, |_| ()).is_some()
    }

    /// Hands `lease` to the flow's running driver (see
    /// [`FlowState::offered`]); `Err` gives it back when no run is left to
    /// take it.
    pub(crate) fn offer(&self, key: (WalletId, i64), lease: Lease) -> Result<(), Lease> {
        let mut map = self.flows.lock().unwrap_or_else(PoisonError::into_inner);
        match map.get_mut(&key) {
            Some(s) if s.running() => {
                if let Some(task) = &s.task {
                    lease.register_task(task.clone());
                }
                s.offered = Some(Held(lease));
                Ok(())
            }
            _ => Err(lease),
        }
    }

    pub(crate) fn forget(&self, key: (WalletId, i64)) {
        let state = self
            .flows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        if let Some(task) = state.and_then(|s| s.task) {
            task.abort();
        }
    }

    pub(crate) fn abort_all(&self) {
        let mut map = self.flows.lock().unwrap_or_else(PoisonError::into_inner);
        for task in map.values_mut().filter_map(|s| s.task.take()) {
            task.abort();
        }
    }

    /// An unloaded wallet's flows: their tasks end now, and their states go
    /// in a job of the actor, so a claim sent before it is forgotten with
    /// them and none sent after it (the wallet loaded again) finds them.
    pub(crate) fn forget_wallet(self: &Arc<Self>, wallet: WalletId) {
        {
            let mut map = self.flows.lock().unwrap_or_else(PoisonError::into_inner);
            for (_, s) in map.iter_mut().filter(|((w, _), _)| *w == wallet) {
                if let Some(task) = s.task.take() {
                    task.abort();
                }
            }
        }
        let flows = Arc::clone(self);
        let clear = move || {
            let mut map = flows.flows.lock().unwrap_or_else(PoisonError::into_inner);
            map.retain(|(w, _), s| {
                if *w == wallet
                    && let Some(task) = s.task.take()
                {
                    task.abort();
                }
                *w != wallet
            });
        };
        let mut actors = self.actors.lock().unwrap_or_else(PoisonError::into_inner);
        match actors.get(&wallet) {
            Some(actor) => {
                if let Err(std::sync::mpsc::SendError(job)) = actor.send(Box::new(clear)) {
                    actors.remove(&wallet);
                    job();
                }
            }
            // No job is queued, and none can be while the queues are held.
            None => clear(),
        }
    }

    /// The drafts of `wallet` whose library call runs (the ledger's
    /// `calling`).
    pub(crate) fn in_call_drafts(&self, wallet: WalletId) -> Vec<i64> {
        self.flows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|((w, _), s)| *w == wallet && s.in_call)
            .map(|((_, d), _)| *d)
            .collect()
    }

    /// Fails the next `n` lock records of `key`'s run with a storage error.
    #[cfg(test)]
    pub(crate) fn fail_lock_writes(&self, key: (WalletId, i64), n: u32) {
        self.with(key, |s| s.lock_write_faults = n);
    }

    /// Fails the next `n` writes of `key`'s run with a storage error.
    #[cfg(test)]
    pub(crate) fn fail_writes(&self, key: (WalletId, i64), n: u32) {
        self.with(key, |s| s.write_faults = n);
    }

    /// Fails the tap's next `n` lock records with a storage error.
    #[cfg(test)]
    pub(crate) fn fail_tap_writes(&self, n: u32) {
        self.tap_write_faults
            .store(n, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    fn tap_write_fault(&self) -> bool {
        self.tap_write_faults
            .fetch_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |n| n.checked_sub(1),
            )
            .is_ok()
    }
}

/// Runs `f` with the app database and the flows on `wallet`'s registration
/// actor (DEC-173).
pub(crate) async fn rows_op<T: Send + 'static>(
    session: &NetworkSession,
    wallet: WalletId,
    f: impl FnOnce(&AppDb, &Arc<Flows>) -> Result<T, AppDbError> + Send + 'static,
) -> Result<T, PlatformError> {
    let db = session.live()?.appdb;
    let flows = Arc::clone(&session.platform.registrations);
    let actor = Arc::clone(&flows);
    actor
        .act(wallet, move || f(&db, &flows))
        .await?
        .map_err(|e| crate::EngineError::from(e).into())
}

/// [`rows_op`] for a job that reads a [`Ledger`], whose errors are
/// [`PlatformError`]s.
pub(crate) async fn ledger_op<T: Send + 'static>(
    session: &NetworkSession,
    wallet: WalletId,
    f: impl FnOnce(&AppDb, &Arc<Flows>) -> Result<T, PlatformError> + Send + 'static,
) -> Result<T, PlatformError> {
    rows_op(session, wallet, move |db, flows| Ok(f(db, flows))).await?
}

/// An [`AppDbError`] as the [`PlatformError`] [`rows_op`] makes of it.
pub(crate) fn db_error(e: AppDbError) -> PlatformError {
    crate::EngineError::from(e).into()
}

/// One holder's claim of a flow (DEC-171); released when dropped. Its
/// cleanup and its writes act only while the flow and the row are still
/// its: a claim taken over, or one of a flow forgotten and claimed again,
/// changes nothing.
pub(crate) struct Claim {
    flows: Arc<Flows>,
    key: (WalletId, i64),
    run: u64,
    /// The row's `owner` this claim raised it to.
    owner: u64,
}

impl Claim {
    pub(crate) fn draft(&self) -> i64 {
        self.key.1
    }

    /// The row's generation this claim holds.
    pub(crate) fn owner(&self) -> u64 {
        self.owner
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.flows.with_held(self, |s| {
            s.holder = None;
            s.in_call = false;
            s.task = None;
            s.lease = None;
            s.offered = None;
            // A row no task drives reads its wait from the row and the
            // world (`idle_wait`), never from a run that ended.
            s.wait = None;
        });
    }
}

/// Marks a library call of a run; cleared when dropped, if the flow is
/// still the run's.
struct InCall<'a>(&'a Flows, &'a Claim);

impl Drop for InCall<'_> {
    fn drop(&mut self) {
        self.0.with_held(self.1, |s| s.in_call = false);
    }
}

/// Refuses a name that goes to a vote and that `identity` (`None`: one the
/// payment is to create) could no longer get by paying for it now
/// ([`names::contest_entry`]): `name.contest_open`, `name.locked`,
/// `name.taken`, or the platform error while Platform does not say. Any other
/// name passes unasked.
///
/// Asked only while nothing of the registration is paid: by its start, and
/// again by its paying step, since a row may wait days for the sync or an
/// approval in between. A row whose payment may be out never asks: it goes on
/// to its name step, which has until the deadline itself.
pub(crate) async fn check_vote_open<L: RegistrationLib>(
    lib: &L,
    label: &str,
    identity: Option<&Identifier>,
) -> Result<(), NameError> {
    let Some(check) = names::valid_label(label).ok().filter(|c| c.contested) else {
        return Ok(());
    };
    let found = lib.name_lookup(&check).await?;
    let version = lib.platform_version().await;
    let now = crate::events::unix_now();
    names::contest_entry(&found, identity, (&lib.network(), version), now)
}

/// What one step decided.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// The row changed; read it and step again.
    Again,
    /// A bounded wait ended without the proof: step again at once, still
    /// waiting for it.
    Rewait,
    /// Waits for `RegistrationWait` in the run, if it is a task's (it
    /// keeps its lease); otherwise as `Park`.
    Wait(RegistrationWait),
    /// Waits for `RegistrationWait` with the run ended (an authority it
    /// lacks, a bring-up outcome of the next start); the row keeps its
    /// phase.
    Park(RegistrationWait),
    /// Fails the flow with a code.
    Fail(&'static str, bool),
    /// Nothing left to do.
    Stop,
}

/// What a driver's write found ([`Driver::write`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
    Applied,
    /// The row moved since it was read (evidence written meanwhile, or a
    /// lock another flow took); the claim still holds it.
    Moved,
    /// A newer claim took the row, or it is gone: the run stops (DEC-173).
    Lost,
}

fn unsupported() -> &'static str {
    RegistrationError::Unsupported.code()
}

fn internal() -> &'static str {
    PlatformError::Internal {
        detail: String::new(),
    }
    .code()
}

pub(crate) fn broadcast_unknown() -> &'static str {
    PlatformError::BroadcastUnknown {
        artifact: String::new(),
    }
    .code()
}

/// Whether the row's name step succeeded: no name error, and a phase this
/// build knows that comes after the name was registered.
pub(crate) fn name_taken(row: &RegistrationRow) -> bool {
    row.name_error.is_none()
        && matches!(
            Phase::parse(&row.phase),
            Some(Phase::NameRegistered | Phase::ProfileCreated | Phase::Done)
        )
}

pub(crate) fn outpoint_of(row: &RegistrationRow) -> Option<OutPoint> {
    row.asset_lock_outpoint.as_deref()?.parse().ok()
}

pub(crate) fn canonical(outpoint: OutPoint) -> LockOutpoint {
    LockOutpoint::parse(&outpoint.to_string()).expect("OutPoint displays canonically")
}

/// The funding a Platform- or Shielded-paid row's identity holds when it is
/// created: the funding of the addresses or the denomination (#2276). It is
/// the run's whole budget: the grant covers it alone, and once the identity
/// exists the names and the profile it pays draw on it. `None` for a row
/// paid otherwise, whose grant counts those writes on their own.
pub(crate) fn draws_on_funding(funding: &Funding) -> Option<u64> {
    match funding {
        Funding::PlatformAddresses {
            funding_credits, ..
        } => Some(*funding_credits),
        Funding::Shielded { denomination, .. } => Some(*denomination),
        _ => None,
    }
}

/// What this build makes of a row (DEC-171 (3)): its phase and funding, or
/// the code it fails with when this build cannot run it. A phase, funding,
/// profile or outpoint this build does not know is
/// `registration.unsupported`: such a row is never funded, discarded or
/// advanced. A faucet row is `platform.feature_off` (developer builds only,
/// and this build has none).
pub(crate) fn interpret(row: &RegistrationRow) -> Result<(Phase, Funding), &'static str> {
    let profile_known = row
        .initial_profile
        .as_deref()
        .is_none_or(|p| matches!(ProfileRecord::decode(p), Decoded::Known(_)));
    let outpoint_known = row.asset_lock_outpoint.is_none() || outpoint_of(row).is_some();
    let (Some(phase), Decoded::Known(funding), true, true) = (
        Phase::parse(&row.phase),
        Funding::decode(&row.funding),
        profile_known,
        outpoint_known,
    ) else {
        return Err(unsupported());
    };
    match funding {
        Funding::FaucetAssetLock { .. } => Err(PlatformError::FeatureOff {
            feature: String::new(),
        }
        .code()),
        Funding::Shielded { .. }
        | Funding::CoreBalance { .. }
        | Funding::ExistingIdentity
        | Funding::Invitation { .. }
        | Funding::PlatformAddresses { .. } => Ok((phase, funding)),
    }
}

/// A row's failure: the code it cannot be run with, else its stored one;
/// with whether it is retryable.
pub(crate) fn failure_of(row: &RegistrationRow) -> Option<(&str, bool)> {
    match interpret(row) {
        Err(code) => Some((code, false)),
        Ok(_) => row.error.as_deref().map(|code| (code, row.retryable)),
    }
}

pub(crate) fn is_core_balance(row: &RegistrationRow) -> bool {
    matches!(interpret(row), Ok((_, Funding::CoreBalance { .. })))
}

/// Why an invitation row must not be discarded (DP5-03 D11, DP5-02 F5):
/// its identity exists and its name step has not ended, or its identity
/// step may have released signatures (`step`, the call step's marker:
/// standing or `Sent`) and no refusal proved the claim did not land.
/// Either way a discard could leave an identity on Platform that no step
/// finishes.
pub(crate) fn claim_discard_refused(
    row: &RegistrationRow,
    step: CallStepStatus,
) -> Option<&'static str> {
    let Ok((phase, Funding::Invitation { .. })) = interpret(row) else {
        return None;
    };
    if phase == Phase::Done && row.error.is_none() {
        return None;
    }
    if row.identity.is_some() {
        return Some("the claim's identity exists; its name is not registered yet");
    }
    let released = claim_released(step);
    // Only a refusal that proves the claim did not land frees it: Platform
    // refused its keys, or another claim consumed the lock. A link gone
    // from the stash proves nothing.
    let disproved = !row.retryable
        && row.error.as_deref().is_some_and(|code| {
            code == InvitationError::AlreadyHasIdentity.code()
                || code == InvitationError::Claimed.code()
        });
    (released && !disproved).then_some("the claim may have reached the network")
}

/// A claim's identity step, by its marker, may have released signatures.
fn claim_released(step: CallStepStatus) -> bool {
    matches!(step, CallStepStatus::Marked { .. } | CallStepStatus::Sent)
}

/// A Platform-funded row whose plan is written (C-funding F6): a signature
/// for its create may have been released, and only evidence that it never
/// executes clears the plan. The plan stays once the identity exists.
pub(crate) fn platform_committed(row: &RegistrationRow) -> bool {
    matches!(
        Funding::decode(&row.funding),
        Decoded::Known(Funding::PlatformAddresses { plan: Some(_), .. })
    )
}

/// How long searches must keep missing an identity Platform holds before its
/// row ends without it, in seconds. No start pays for another then
/// ([`Look::Elsewhere`]).
const ELSEWHERE_LASTS: u64 = 60 * 60;

/// How many searches must have missed it by then: two an app start apart may
/// both have asked a node behind.
const ELSEWHERE_SEARCHES: u32 = 10;

/// A Shielded-funded row whose create named its identity (C-funding F11):
/// the create may have been sent, and only evidence that it never executes,
/// or that Platform refunded it, clears the name. The name stays once the
/// identity exists.
pub(crate) fn shielded_committed(row: &RegistrationRow) -> bool {
    matches!(
        Funding::decode(&row.funding),
        Decoded::Known(Funding::Shielded {
            identity: Some(_),
            ..
        })
    )
}

/// Why a Platform- or Shielded-funded row must not be discarded
/// (C-funding F6, F12).
pub(crate) fn platform_discard_refused(row: &RegistrationRow) -> Option<&'static str> {
    let committed = platform_committed(row)
        || (shielded_committed(row) && Phase::parse(&row.phase) == Some(Phase::KeysPrepared));
    committed.then_some("the registration's payment may have reached the network")
}

/// A claim row stopped on `invitation.already_has_identity` (DP5-03 D24):
/// the seed has an identity the discovery has not recorded yet. While one is
/// on file a claim's start is refused, as DP5-02 D7 refuses it once that
/// identity is recorded (the next claim, at the next index, would make the
/// seed a second identity), and the row is not discarded until then.
pub(crate) fn claim_found_identity(row: &RegistrationRow) -> bool {
    !row.retryable && row.error.as_deref() == Some(InvitationError::AlreadyHasIdentity.code())
}

/// The link of an open claim row: an invitation's, neither `Done` nor
/// failed for good (DP5-03 D12: its stash entry is held). A row this build
/// cannot run (DEC-171 (3)) may be a newer build's open claim: it is open.
pub(crate) fn open_claim_link(row: &RegistrationRow) -> Option<String> {
    let Decoded::Known(Funding::Invitation { link_id, .. }) = Funding::decode(&row.funding) else {
        return None;
    };
    let done = Phase::parse(&row.phase) == Some(Phase::Done) && row.error.is_none();
    let ended = done || (row.error.is_some() && !row.retryable);
    (!ended).then_some(link_id)
}

/// A row this build cannot read (DEC-171 (3)).
pub(crate) fn is_unsupported(row: &RegistrationRow) -> bool {
    interpret(row) == Err(unsupported())
}

/// A row this build cannot read that may have funded a lock it records no
/// outpoint of (DEC-173 (2)): none it can parse, no identity, and a phase
/// past `Draft` as far as it reads.
pub(crate) fn may_own_an_unrecorded_lock(row: &RegistrationRow) -> bool {
    is_unsupported(row)
        && outpoint_of(row).is_none()
        && row.identity.is_none()
        && row.phase != Phase::Draft.as_str()
}

/// The changeset tap's report of a registration lock the library tracked,
/// from inside the persister, before the library broadcasts it. The lock
/// goes to the row the [`Ledger`] lets take it at its known index (§3.4
/// Restore rule 3, DP1-02 §6), in a job of the wallet's actor; a lock whose
/// index is not known is no row's by index. Returns the draft moved to
/// `FundingSent`. (The funding call's coin fence is P2b's: its permit
/// releases it when the library tracks the lock it signed, recorded in
/// `leases` before this runs.)
pub(crate) fn lock_tracked(
    flows: &Arc<Flows>,
    appdb: &Arc<AppDb>,
    leases: &Arc<LeaseTable>,
    wallet: WalletId,
    lock: LockInfo,
) -> Result<Option<i64>, AppDbError> {
    if lock.known_index().is_none() {
        return Ok(None);
    }
    let now = crate::events::unix_now();
    // A failed write is tried again (it reads the row afresh, so a retry
    // never writes twice). One that keeps failing leaves the lock to the
    // funding call, which attributes it when the call ends (MN-1).
    let mut tries = 1;
    loop {
        let (db, job_flows, leases, lock) = (
            Arc::clone(appdb),
            Arc::clone(flows),
            Arc::clone(leases),
            lock.clone(),
        );
        #[cfg(test)]
        let fault = flows.tap_write_fault();
        #[cfg(not(test))]
        let fault = false;
        let noted = match fault {
            true => Err(AppDbError::Corrupt("a test's fault".into())),
            false => flows
                .act_blocking(wallet, move || {
                    note_lock_tracked(&db, &job_flows, &leases, wallet, &lock, now)
                })
                .unwrap_or(Ok(None)),
        };
        match noted {
            Err(e) if tries < LOCK_WRITE_TRIES => {
                tracing::warn!(error = %e, "retrying a registration lock's record");
                // Inside the library's store: a short, blocking pause.
                std::thread::sleep(LOCK_WRITE_RETRY * tries);
                tries += 1;
            }
            noted => return noted,
        }
    }
}

/// [`lock_tracked`]'s write, on the actor: one [`Ledger`] read and the
/// write in the one job. The candidates are the rows at the lock's known
/// index holding no outpoint that [`Ledger::may_take`] lets take it; the
/// row whose funding call runs first, else the oldest.
fn note_lock_tracked(
    db: &AppDb,
    flows: &Flows,
    leases: &LeaseTable,
    wallet: WalletId,
    lock: &LockInfo,
    now: u64,
) -> Result<Option<i64>, AppDbError> {
    let Some(index) = lock.known_index() else {
        return Ok(None);
    };
    // Consumed value goes only through §5.2a (D4).
    if lock.status == LockStatus::Consumed {
        return Ok(None);
    }
    let w = wallet.to_string();
    let outpoint = canonical(lock.outpoint);
    if db.registration_for_lock(&w, outpoint.as_str())?.is_some() {
        return Ok(None);
    }
    // The library's other locks and identities cannot be read from inside
    // its store: this lock is the one the tap decides. A journal PA-1
    // cannot read fails closed: the lock is left to the funding call and
    // "Finish transfers".
    let Ok(ledger) = Ledger::read_in(db, flows, leases, wallet, vec![lock.clone()], Vec::new())?
    else {
        tracing::warn!("the dispatch journal is unavailable: a tracked lock waits");
        return Ok(None);
    };
    #[cfg(test)]
    note_pause(lock.outpoint);
    // OD-05 is `may_take`'s: a calling row takes only its own `Step` lock.
    let candidates = || {
        ledger.rows().iter().filter(|r| {
            r.identity_index == Some(index)
                && ledger.live(r).is_none()
                && ledger.may_take(Taker::Row(r.id), lock)
        })
    };
    let row = candidates()
        .find(|r| ledger.calling(r.id))
        .or_else(|| candidates().next());
    let Some(row) = row else {
        return Ok(None);
    };
    attach_lock(db, &w, row, &outpoint, now)
}

/// A pause of [`note_lock_tracked`] between its read and its write, for
/// the lock a test names: (that lock, "paused", "go on").
#[cfg(test)]
type NotePause = (
    OutPoint,
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);

#[cfg(test)]
pub(crate) static NOTE_PAUSE: Mutex<Option<NotePause>> = Mutex::new(None);

#[cfg(test)]
fn note_pause(outpoint: OutPoint) {
    let mut pause = NOTE_PAUSE.lock().unwrap_or_else(PoisonError::into_inner);
    if pause.as_ref().is_some_and(|(op, _, _)| *op == outpoint)
        && let Some((_, paused, go)) = pause.take()
    {
        drop(pause);
        let _ = paused.send(());
        let _ = go.recv();
    }
}

/// Moves `row` (as read on the actor, with no live outpoint) to
/// `FundingSent` with `lock`, clearing a failure; the draft if it moved.
fn attach_lock(
    db: &AppDb,
    wallet: &str,
    row: &RegistrationRow,
    lock: &LockOutpoint,
    now: u64,
) -> Result<Option<i64>, AppDbError> {
    let failed = row.error.is_some();
    let change = RegistrationChange {
        phase: Some(Phase::FundingSent.as_str().into()),
        outpoint: Some(lock.clone()),
        failure: failed.then_some(None),
        ..Default::default()
    };
    let written =
        db.update_registration(wallet, row.id, row.owner, &row.phase, failed, &change, now)?;
    Ok((written == RegistrationUpdate::Applied).then_some(row.id))
}

/// Applies one [`Reconcile`] to `row` (as read on the actor), as one
/// compare-and-set under `owner` (§5.2): whether it was written.
pub(crate) fn apply_reconcile(
    db: &AppDb,
    wallet: &str,
    row: &RegistrationRow,
    owner: u64,
    reconcile: &Reconcile,
    now: u64,
) -> Result<bool, AppDbError> {
    let failed = row.error.is_some();
    let change = match reconcile {
        // (a): the identity's own index replaces the row's (its keys are
        // there); no funding and no identity creation follow.
        Reconcile::Attach {
            lock,
            identity,
            index,
            ..
        } => RegistrationChange {
            phase: Some(Phase::IdentityRegistered.as_str().into()),
            identity_index: Some(*index),
            identity: Some(identity.clone()),
            outpoint: Some(canonical(*lock)),
            failure: failed.then_some(None),
            ..Default::default()
        },
        // (b)
        Reconcile::Close { clear, code, .. } => RegistrationChange {
            phase: clear.then(|| Phase::KeysPrepared.as_str().into()),
            clear_outpoint: *clear,
            failure: code.map(|c| Some((c.into(), false))),
            ..Default::default()
        },
    };
    let written =
        db.update_registration(wallet, row.id, owner, &row.phase, failed, &change, now)?;
    Ok(written == RegistrationUpdate::Applied)
}

/// A row §5.2b closed: the backup taken for its funding no longer holds
/// it, so it is taken again (MN-2) and a later restore carries the close.
pub(crate) fn backup_again(session: &Arc<NetworkSession>, wallet: WalletId, draft: i64) {
    session
        .platform
        .registrations
        .with((wallet, draft), |s| s.backed_up = false);
    backup_once(session, wallet, draft);
}

/// "Finish transfers"' import, on the actor (DEC-171 (2), DEC-173, DP1-02
/// §6): first every [`Reconcile`] of the ledger is written (§5.2); then, on
/// a fresh ledger, every unheld unconsumed registration lock goes where its
/// [`Owner`] and [`Ledger::may_take`] let it. A `Step` lock goes to its
/// step's open row, calling or not, else to a recovery row when
/// `may_take(Recovery)` lets it; a `Free` lock to the row at its known
/// index, else to the oldest row waiting for a lock whose amount it covers,
/// else to a recovery row (a new unnamed row at an unused index); a
/// `Contested` lock to a recovery row when only wedged steps contest it
/// (DEC-198). `Parked` and `Dead` locks go nowhere. `held`: the funding
/// hold is on, and until discovery has answered which indexes the seed
/// uses, a fresh index may be another device's identity's, so nothing is
/// written. Returns [`Ledger::pending`], read afresh after the writes, and
/// the drafts §5.2b closed (their backups are taken again).
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_stranded(
    db: &AppDb,
    flows: &Flows,
    leases: &LeaseTable,
    wallet: WalletId,
    locks: Vec<LockInfo>,
    identities: Vec<(u32, String)>,
    held: bool,
    now: u64,
) -> Result<(u32, Vec<i64>), PlatformError> {
    let w = wallet.to_string();
    let read = || Ledger::read(db, flows, leases, wallet, locks.clone(), identities.clone());
    let ledger = read()?;
    if held {
        return Ok((ledger.pending(), Vec::new()));
    }
    let mut closed = Vec::new();
    let mut wrote = false;
    for reconcile in ledger.reconcile() {
        let Some(row) = ledger.row(reconcile.row()) else {
            continue;
        };
        if apply_reconcile(db, &w, row, row.owner, &reconcile, now).map_err(db_error)? {
            wrote = true;
            if reconcile.closes() {
                closed.push(row.id);
            }
        }
    }
    let ledger = if wrote { read()? } else { ledger };
    let mut next = ledger.next_index();
    let mut given: Vec<i64> = Vec::new();
    for lock in ledger.locks() {
        let may = |r: &&RegistrationRow| {
            !given.contains(&r.id) && ledger.may_take(Taker::Row(r.id), lock)
        };
        let row = match ledger.owner(lock) {
            Some(Owner::Step(_)) => ledger.rows().iter().find(may),
            Some(Owner::Free) => match lock.known_index() {
                Some(index) => ledger
                    .rows()
                    .iter()
                    .filter(|r| r.identity_index == Some(index))
                    .find(may),
                // D3: a row waiting for a lock (no failure, or a retryable
                // one) whose amount the lock covers.
                None => ledger.rows().iter().filter(may).find(|r| {
                    r.identity_index.is_some()
                        && (r.error.is_none() || r.retryable)
                        && matches!(interpret(r), Ok((_, Funding::CoreBalance { lock_duffs }))
                            if lock_duffs <= lock.amount)
                }),
            },
            // A row never; Recovery when only wedged steps contest it.
            Some(Owner::Contested) => None,
            Some(Owner::Parked | Owner::Dead) | None => continue,
        };
        let outpoint = canonical(lock.outpoint);
        if let Some(row) = row {
            if attach_lock(db, &w, row, &outpoint, now)
                .map_err(db_error)?
                .is_some()
            {
                given.push(row.id);
            }
            continue;
        }
        if !ledger.may_take(Taker::Recovery, lock) {
            continue;
        }
        // No index is left, or one the ledger did not read is held: the
        // lock stays where it is, and `pending` counts it.
        let index = match next {
            Ok(index) => index,
            Err(no) => {
                tracing::warn!(?no, %outpoint, "no identity index for a recovered lock");
                continue;
            }
        };
        let row = NewRegistration {
            identity_index: Some(index),
            identity: None,
            // A recovered lock has no name to register.
            label: String::new(),
            temp_label: None,
            funding: Funding::CoreBalance {
                lock_duffs: lock.amount,
            }
            .encode(),
            initial_profile: None,
            phase: if lock.status.has_proof() {
                Phase::ProofWaiting
            } else {
                Phase::FundingSent
            }
            .as_str()
            .into(),
        };
        match db
            .adopt_registration_lock(&w, &outpoint, &row, now)
            .map_err(db_error)?
        {
            Adoption::Inserted(_) => next = index_after(index),
            Adoption::Existing(_) => {}
            Adoption::IndexHeld => next = Err(NoIndex::Held(index)),
        }
    }
    Ok((read()?.pending(), closed))
}

/// One run of one flow: steps the row until it parks, fails or is done.
/// It writes only while its claim holds the flow (DEC-171).
pub(crate) struct Driver<'a, L> {
    session: &'a Arc<NetworkSession>,
    wallet: WalletId,
    lib: &'a L,
    claim: &'a Claim,
    /// The authority the run signs with; `None` runs only the steps that
    /// need no key (the proof wait) and parks at the first that does,
    /// unless `resume_registration` offers one meanwhile.
    lease: Mutex<Option<Lease>>,
    /// A task's run: it waits for a missing proof, for the sync and for
    /// the network itself, keeping its lease (one prompt, §2.6). `false`
    /// parks at each, as "Finish transfers" does.
    waits: bool,
    /// A Platform-funded create was signed in this run: a held one is not
    /// signed again until the next (C-funding F22).
    signed: AtomicBool,
}

impl<'a, L: RegistrationLib> Driver<'a, L> {
    /// `claim` from [`Flows::claim`].
    pub(crate) fn new(
        session: &'a Arc<NetworkSession>,
        lib: &'a L,
        claim: &'a Claim,
        lease: Option<Lease>,
        waits: bool,
    ) -> Self {
        Self {
            session,
            wallet: claim.key.0,
            lib,
            claim,
            lease: Mutex::new(lease),
            waits,
            signed: AtomicBool::new(false),
        }
    }

    fn flows(&self) -> &Flows {
        &self.session.platform.registrations
    }

    fn draft(&self) -> i64 {
        self.claim.draft()
    }

    /// A Platform- or Shielded-paid row's identity exists: what its create
    /// charged for the identity's funding goes back to the run's lease, so
    /// the names and the profile draw on that funding ([`draws_on_funding`])
    /// and the grant's cap stays the funding. A lease that charged no
    /// create gives back nothing.
    fn draw_on_funding(&self, row: &RegistrationRow) {
        let Some(funding) = interpret(row).ok().and_then(|(_, f)| draws_on_funding(&f)) else {
            return;
        };
        if let Some(lease) = self.lease() {
            lease.release(BudgetPurpose::Credits, funding);
        }
    }

    /// The run's lease; one offered meanwhile replaces it.
    fn lease(&self) -> Option<Lease> {
        let mut lease = self.lease.lock().unwrap_or_else(PoisonError::into_inner);
        let offered = self
            .flows()
            .with_held(self.claim, |s| {
                let offered = s.offered.take()?;
                s.lease = Some(offered.clone());
                Some(offered.0)
            })
            .flatten();
        if offered.is_some() {
            *lease = offered;
        }
        lease.clone()
    }

    /// Steps the flow until it parks, fails or ends. An error is a storage
    /// failure: the row keeps the phase it had, and the flow is resumable.
    pub(crate) async fn run(&self) -> Result<(), PlatformError> {
        let lease = self
            .lease
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.flows()
            .with_held(self.claim, |s| s.lease = lease.map(Held));
        // The caller drops the claim after the run, which clears its wait.
        self.steps().await
    }

    async fn steps(&self) -> Result<(), PlatformError> {
        let draft = self.draft();
        let mut retry = NETWORK_RETRY_MIN;
        loop {
            // A decision took the flow (a discard), or it was forgotten.
            if !self.flows().holds(self.claim) {
                return Ok(());
            }
            let Some(row) = self.row().await? else {
                return Ok(());
            };
            if row.error.is_some() {
                // Whichever write failed it (DP5-03 D12).
                if !row.retryable {
                    self.settle_link(&row).await;
                }
                return Ok(());
            }
            match self.step(&row).await? {
                Step::Again => {
                    retry = NETWORK_RETRY_MIN;
                    self.flows().with_held(self.claim, |s| s.wait = None);
                }
                Step::Rewait => {}
                Step::Wait(wait) if self.waits => {
                    self.flows().with_held(self.claim, |s| s.wait = Some(wait));
                    if wait == RegistrationWait::Startup {
                        // Ask for a run now: the session's own next one can be minutes away.
                        self.session.platform.retry_startup(self.wallet);
                    }
                    let pause = match wait {
                        RegistrationWait::Sync | RegistrationWait::Startup => SYNC_POLL,
                        RegistrationWait::ChainLock => CHAINLOCK_POLL,
                        _ => {
                            tracing::info!(draft, phase = %row.phase, "registration retries");
                            let pause = retry;
                            retry = (retry * 2).min(NETWORK_RETRY_MAX);
                            pause
                        }
                    };
                    tokio::time::sleep(pause).await;
                }
                Step::Wait(wait) | Step::Park(wait) => {
                    tracing::info!(draft, phase = %row.phase, ?wait, "registration parked");
                    self.flows().with_held(self.claim, |s| s.wait = Some(wait));
                    return Ok(());
                }
                Step::Fail(code, retryable) => {
                    tracing::info!(draft, phase = %row.phase, code, retryable, "registration failed");
                    self.fail(&row, code, retryable).await?;
                    return Ok(());
                }
                Step::Stop => return Ok(()),
            }
        }
    }

    async fn fail(
        &self,
        row: &RegistrationRow,
        code: &str,
        retryable: bool,
    ) -> Result<(), PlatformError> {
        let change = RegistrationChange {
            failure: Some(Some((code.into(), retryable))),
            ..Default::default()
        };
        let written = self.write(row, change).await?;
        if !retryable && written == Written::Applied {
            self.settle_link(row).await;
        }
        Ok(())
    }

    /// A claim failed for good lets its link go, unless another open claim
    /// names it (DP5-03 D12).
    async fn settle_link(&self, row: &RegistrationRow) {
        if let Ok((_, Funding::Invitation { link_id, .. })) = interpret(row) {
            self.session.settle_invitation_hold(link_id).await;
        }
    }

    async fn ledger(&self) -> Result<Ledger, PlatformError> {
        Ledger::load(self.session, self.wallet, self.lib).await
    }

    async fn row(&self) -> Result<Option<RegistrationRow>, PlatformError> {
        let (wallet, draft) = (self.wallet.to_string(), self.draft());
        rows_op(self.session, self.wallet, move |db, _| {
            db.registration_row(&wallet, draft)
        })
        .await
    }

    async fn write(
        &self,
        row: &RegistrationRow,
        change: RegistrationChange,
    ) -> Result<Written, PlatformError> {
        self.write_from(row, move |_, _| Ok(change)).await
    }

    /// Compare-and-set from the row as read, under the run's claim, of the
    /// change `change` makes on the actor (DEC-173).
    async fn write_from(
        &self,
        row: &RegistrationRow,
        change: impl FnOnce(&AppDb, &Flows) -> Result<RegistrationChange, PlatformError>
        + Send
        + 'static,
    ) -> Result<Written, PlatformError> {
        let (wallet, id, owner, phase, failed) = (
            self.wallet.to_string(),
            row.id,
            self.claim.owner,
            row.phase.clone(),
            row.error.is_some(),
        );
        let now = crate::events::unix_now();
        let written = ledger_op(self.session, self.wallet, move |db, flows| {
            let change = change(db, flows)?;
            let update = db.update_registration(&wallet, id, owner, &phase, failed, &change, now);
            Ok(match update.map_err(db_error)? {
                RegistrationUpdate::Applied => Written::Applied,
                RegistrationUpdate::LockTaken => Written::Moved,
                RegistrationUpdate::Stale => match db.registration_row(&wallet, id) {
                    Ok(Some(r)) if r.owner == owner => Written::Moved,
                    Ok(_) => Written::Lost,
                    Err(e) => return Err(db_error(e)),
                },
            })
        })
        .await?;
        match written {
            Written::Applied => signal(self.session, self.wallet, id),
            Written::Moved => {}
            Written::Lost => tracing::info!(draft = id, "a newer claim took the registration"),
        }
        Ok(written)
    }

    /// Writes `change`, then steps again; a run whose row a newer claim
    /// took stops.
    async fn advance(
        &self,
        row: &RegistrationRow,
        change: RegistrationChange,
    ) -> Result<Step, PlatformError> {
        self.advance_from(row, move |_, _| Ok(change)).await
    }

    /// [`Self::advance`] with the change [`Self::write_from`] makes.
    async fn advance_from(
        &self,
        row: &RegistrationRow,
        change: impl FnOnce(&AppDb, &Flows) -> Result<RegistrationChange, PlatformError>
        + Send
        + 'static,
    ) -> Result<Step, PlatformError> {
        #[cfg(test)]
        if self
            .flows()
            .with_held(self.claim, |s| {
                s.write_faults = s.write_faults.checked_sub(1)?;
                Some(())
            })
            .flatten()
            .is_some()
        {
            return Err(PlatformError::Storage {
                detail: "a test's fault".into(),
            });
        }
        Ok(match self.write_from(row, change).await? {
            Written::Lost => Step::Stop,
            Written::Applied | Written::Moved => Step::Again,
        })
    }

    async fn to_phase(&self, row: &RegistrationRow, phase: Phase) -> Result<Step, PlatformError> {
        self.advance(
            row,
            RegistrationChange {
                phase: Some(phase.as_str().into()),
                ..Default::default()
            },
        )
        .await
    }

    async fn step(&self, row: &RegistrationRow) -> Result<Step, PlatformError> {
        // DEC-171 (3): a row this build cannot run is left as it is; its
        // status reads the failure.
        let Ok((phase, funding)) = interpret(row) else {
            return Ok(Step::Stop);
        };
        // Off on mainnet: a Platform-funded row runs no step there but the
        // funding step's own refusal.
        if matches!(funding, Funding::PlatformAddresses { .. })
            && phase != Phase::KeysPrepared
            && registration_platform::require_enabled_lib(self.lib).is_err()
        {
            return Ok(Step::Stop);
        }
        // §5.2: terminal evidence for the row first; a write steps again.
        if matches!(
            phase,
            Phase::KeysPrepared | Phase::FundingSent | Phase::ProofWaiting
        ) && matches!(funding, Funding::CoreBalance { .. })
            && self.reconcile().await?
        {
            return Ok(Step::Again);
        }
        // DEC-171 (4): a lock's outpoint makes the row funded, whatever
        // phase an import or a restore left it in.
        if phase == Phase::KeysPrepared
            && matches!(funding, Funding::CoreBalance { .. })
            && outpoint_of(row).is_some()
        {
            return self.to_phase(row, Phase::FundingSent).await;
        }
        // DP5-02 D13: once the identity is recorded the link has done its
        // work; it is wiped, and again at every later step until that holds.
        if let Funding::Invitation { link_id, .. } = &funding
            && phase >= Phase::IdentityRegistered
        {
            self.forget_link(link_id).await;
        }
        match phase {
            Phase::Draft => self.prepare_keys(row, &funding).await,
            Phase::KeysPrepared => match funding {
                Funding::CoreBalance { lock_duffs } => self.fund(row, lock_duffs).await,
                Funding::Invitation {
                    link_id, identity, ..
                } => self.claim_invitation(row, &link_id, &identity).await,
                Funding::PlatformAddresses {
                    funding_credits,
                    fee_reserve_credits,
                    plan,
                } => {
                    if plan.is_none()
                        && let Some(step) = self.look_first(row).await?
                    {
                        return Ok(step);
                    }
                    let numbers = (funding_credits, fee_reserve_credits);
                    self.platform_fund(row, numbers, plan).await
                }
                Funding::Shielded {
                    denomination,
                    fallback,
                    identity,
                } => {
                    if identity.is_none()
                        && let Some(step) = self.look_first(row).await?
                    {
                        return Ok(step);
                    }
                    self.shielded_fund(row, (denomination, fallback), identity)
                        .await
                }
                _ => Ok(Step::Fail(internal(), false)),
            },
            Phase::FundingSent | Phase::ProofWaiting => self.create_identity(row, phase).await,
            Phase::IdentityRegistered if row.label.is_empty() => self.profile(row).await,
            Phase::IdentityRegistered => self.to_phase(row, Phase::NameRequested).await,
            // The name step settled without the name (MJ-1): the profile next.
            Phase::NameRequested if row.name_error.is_some() => self.profile(row).await,
            Phase::NameRequested => self.names(row).await,
            Phase::NameRegistered | Phase::Contested => self.profile(row).await,
            Phase::ProfileCreated => match funding {
                Funding::Invitation {
                    inviter: Some(inviter),
                    ..
                } => self.request_inviter(row, &inviter).await,
                _ => self.to_phase(row, Phase::Done).await,
            },
            Phase::Done => Ok(Step::Stop),
        }
    }

    /// "Unlock to finish" on a vault without its full key, otherwise
    /// "Confirm to finish".
    fn authority_wait(&self) -> RegistrationWait {
        authority_wait(self.session)
    }

    /// What a failed library call means for the flow (not the funding call:
    /// see [`Self::fund`]). Identity creation and names are idempotent by
    /// construction (the lock creates one identity; names ask Platform
    /// first), so their other failures may be retried.
    fn failed(&self, e: &PlatformError) -> Step {
        match e {
            PlatformError::NeedsGrant { .. }
            | PlatformError::Cancelled
            | PlatformError::LeaseRevoked { .. }
            | PlatformError::LeaseExpired
            | PlatformError::GrantInvalid
            | PlatformError::SignerUnavailable => Step::Park(self.authority_wait()),
            PlatformError::Unavailable
            | PlatformError::SessionOff
            | PlatformError::Timeout
            | PlatformError::ContextUnavailable => Step::Wait(RegistrationWait::Network),
            other => Step::Fail(other.code(), true),
        }
    }

    /// Whether an identity of the seed that the wallet did not know stops the
    /// flow before it pays for another ([`registration_look`]): the step that
    /// does.
    async fn look_first(&self, row: &RegistrationRow) -> Result<Option<Step>, PlatformError> {
        let (session, wallet) = (self.session, self.wallet);
        let look = match registration_look::overtaken(session, wallet, self.lib, row.id).await? {
            true => Ok(Look::Found),
            false => registration_look::unknown_identity(session, wallet, self.lib).await,
        };
        Ok(match look {
            Ok(Look::Clear) => None,
            Ok(Look::OutOfReach) => Some(Step::Fail(
                RegistrationError::IdentityOutOfReach.code(),
                true,
            )),
            Ok(look @ (Look::Found | Look::Elsewhere)) => {
                let claim = matches!(interpret(row), Ok((_, Funding::Invitation { .. })));
                let code = match claim {
                    true => InvitationError::AlreadyHasIdentity.code(),
                    false if look == Look::Elsewhere => {
                        RegistrationError::RegisteredElsewhere.code()
                    }
                    false => RegistrationError::IdentityFound.code(),
                };
                Some(Step::Fail(code, false))
            }
            Err(e @ PlatformError::Storage { .. }) => return Err(e),
            Err(e) => Some(self.failed(&e)),
        })
    }

    /// The step that stops a row before it pays for a name whose vote it could
    /// no longer join ([`check_vote_open`]). Never called for a row whose
    /// payment may be out.
    async fn vote_first(&self, row: &RegistrationRow) -> Option<Step> {
        match check_vote_open(self.lib, &row.label, None).await {
            Ok(()) => None,
            Err(NameError::Platform(e)) => Some(self.failed(&e)),
            Err(e) => Some(Step::Fail(e.code(), false)),
        }
    }

    /// The funding hold as a step ([`hold_step`]).
    fn funding_hold(&self) -> Option<Step> {
        self.lib.funding_hold().map(hold_step)
    }

    /// The claim's identity `own` among the seed's at `index` (`Some(true)`),
    /// only others there (`Some(false)`), or none (D26).
    async fn holds_claim(&self, index: u32, own: &str) -> Result<Option<bool>, PlatformError> {
        let at: Vec<_> = (self.lib.identities().await?.into_iter())
            .filter(|(i, _)| *i == index)
            .map(|(_, id)| id)
            .collect();
        Ok((!at.is_empty()).then(|| at.iter().any(|id| id == own)))
    }

    /// Has the wallet hold `id`, the identity Platform made for a registration
    /// that was told as failed: the next steps sign with it. Or the step to end
    /// this run with.
    async fn bring_in(&self, index: u32, id: &str) -> Result<Option<Step>, PlatformError> {
        let searched = self.lib.search_identities(registration_look::FAR_GAP).await;
        match searched {
            Err(e) if self.identity_at(index).await?.as_deref() != Some(id) => {
                self.after_read(&e).map(Some)
            }
            _ => Ok(None),
        }
    }

    async fn identity_at(&self, index: u32) -> Result<Option<String>, PlatformError> {
        Ok((self.lib.identities().await?.into_iter())
            .find(|(i, _)| *i == index)
            .map(|(_, id)| id))
    }

    /// Draft → KeysPrepared: the identity index, chosen only after the
    /// sync hold, so DP1-05's discovery has found every index the seed
    /// used. An existing identity skips the funding.
    async fn prepare_keys(
        &self,
        row: &RegistrationRow,
        funding: &Funding,
    ) -> Result<Step, PlatformError> {
        if let Funding::ExistingIdentity = funding {
            let identity = row.identity.as_deref().unwrap_or_default();
            let found = self
                .lib
                .identities()
                .await?
                .into_iter()
                .find(|(_, id)| id == identity);
            let Some((index, id)) = found else {
                return Ok(Step::Fail(
                    PlatformError::Identity(super::errors::IdentityError::NotFound).code(),
                    false,
                ));
            };
            return self
                .advance(
                    row,
                    RegistrationChange {
                        phase: Some(Phase::IdentityRegistered.as_str().into()),
                        identity_index: Some(index),
                        identity: Some(id),
                        ..Default::default()
                    },
                )
                .await;
        }
        let hold = match funding {
            Funding::Invitation { .. } => self.lib.claim_hold(),
            _ => self.lib.funding_hold(),
        };
        if let Some(wait) = hold {
            return Ok(hold_step(wait));
        }
        // DP5-02 D7, again once the bring-up has found the seed's identities.
        if (matches!(funding, Funding::Invitation { .. }) || row.label.is_empty())
            && !self.lib.identities().await?.is_empty()
        {
            return Ok(Step::Fail(
                InvitationError::AlreadyHasIdentity.code(),
                false,
            ));
        }
        if let Some(step) = self.look_first(row).await? {
            return Ok(step);
        }
        self.assign_index(row).await
    }

    /// Writes the run's own row's [`Reconcile`] (§5.2), under the run's
    /// claim, in one job with the ledger it reads: whether it wrote.
    async fn reconcile(&self) -> Result<bool, PlatformError> {
        let (locks, identities) = (self.lib.tracked_locks().await, self.lib.identities().await?);
        let (wallet, draft, owner) = (self.wallet, self.draft(), self.claim.owner);
        let leases = Arc::clone(&self.session.leases);
        let now = crate::events::unix_now();
        let (wrote, closes) = ledger_op(self.session, wallet, move |db, flows| {
            let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
            let Some(row) = ledger.row(draft) else {
                return Ok((false, false));
            };
            let Some(reconcile) = ledger.reconcile().into_iter().find(|r| r.row() == draft) else {
                return Ok((false, false));
            };
            let wrote = apply_reconcile(db, &wallet.to_string(), row, owner, &reconcile, now)
                .map_err(db_error)?;
            Ok((wrote, wrote && reconcile.closes()))
        })
        .await?;
        if closes {
            backup_again(self.session, wallet, draft);
        }
        if wrote {
            signal(self.session, wallet, draft);
        }
        Ok(wrote)
    }

    /// Writes `KeysPrepared` with a new identity index, one past every used
    /// one, chosen from the rows read in the write's own job: no two flows
    /// take one index.
    async fn assign_index(&self, row: &RegistrationRow) -> Result<Step, PlatformError> {
        let (locks, identities) = (self.lib.tracked_locks().await, self.lib.identities().await?);
        let (wallet, leases) = (self.wallet, Arc::clone(&self.session.leases));
        self.advance_from(row, move |db, flows| {
            // The steps too: no new index lands on a step's slot (I12).
            let ledger = Ledger::read(db, flows, &leases, wallet, locks, identities)?;
            Ok(match ledger.next_index() {
                Ok(index) => RegistrationChange {
                    phase: Some(Phase::KeysPrepared.as_str().into()),
                    identity_index: Some(index),
                    ..Default::default()
                },
                // Never an index in use: the row fails for good.
                Err(no) => {
                    tracing::warn!(?no, "no identity index for a registration");
                    RegistrationChange {
                        failure: Some(Some((internal().to_owned(), false))),
                        ..Default::default()
                    }
                }
            })
        })
        .await
    }

    /// A storage fault a test set for the next lock record.
    #[cfg(test)]
    fn lock_write_fault(&self) -> Option<PlatformError> {
        self.flows()
            .with_held(self.claim, |s| {
                s.lock_write_faults = s.lock_write_faults.checked_sub(1)?;
                Some(PlatformError::Storage {
                    detail: "a test's fault".into(),
                })
            })
            .flatten()
    }

    /// Records the flow's lock: the outpoint and `phase`, then the
    /// automatic backup of §3.4 Restore rule 4. A failed write is retried;
    /// one that keeps failing ends the run as a storage error, the row
    /// unfailed at its index, where resume and "Finish transfers" find the
    /// lock again (MN-1).
    async fn record_lock(
        &self,
        row: &RegistrationRow,
        outpoint: OutPoint,
        phase: Phase,
    ) -> Result<Step, PlatformError> {
        let change = RegistrationChange {
            phase: Some(phase.as_str().into()),
            outpoint: Some(canonical(outpoint)),
            ..Default::default()
        };
        let mut tries = 1;
        let step = loop {
            #[cfg(test)]
            let written = match self.lock_write_fault() {
                Some(e) => Err(e),
                None => self.advance(row, change.clone()).await,
            };
            #[cfg(not(test))]
            let written = self.advance(row, change.clone()).await;
            match written {
                Ok(step) => break step,
                Err(e) if tries < LOCK_WRITE_TRIES => {
                    tracing::warn!(draft = row.id, error = %e, "retrying the lock's record");
                    tokio::time::sleep(LOCK_WRITE_RETRY * tries).await;
                    tries += 1;
                }
                Err(e) => return Err(e),
            }
        };
        backup_once(self.session, self.wallet, row.id);
        Ok(step)
    }

    /// Marks the funding call of the run, on the actor with the row read
    /// there (DEC-173): unchanged since the funding gate read it, so no
    /// evidence written meanwhile ("Finish transfers" giving it a lock) is
    /// funded over, and none is written to it while the call runs
    /// ([`import_stranded`]). Otherwise the step: `Again` for a changed
    /// row of the run's generation, `Stop` once the generation is lost.
    async fn enter_funding(
        &self,
        row: &RegistrationRow,
    ) -> Result<Result<InCall<'_>, Step>, PlatformError> {
        let (wallet, key, run, owner, phase) = (
            self.wallet.to_string(),
            self.claim.key,
            self.claim.run,
            self.claim.owner,
            row.phase.clone(),
        );
        let entered = rows_op(self.session, self.wallet, move |db, flows| {
            let Some(r) = db
                .registration_row(&wallet, key.1)?
                .filter(|r| r.owner == owner)
            else {
                return Ok(Err(Step::Stop));
            };
            if r.phase != phase || r.asset_lock_outpoint.is_some() || r.error.is_some() {
                return Ok(Err(Step::Again));
            }
            Ok(flows
                .with_run(key, run, |s| s.in_call = true)
                .ok_or(Step::Stop))
        })
        .await?;
        Ok(entered.map(|()| InCall(self.flows(), self.claim)))
    }

    /// KeysPrepared → FundingSent: the one step that commits funds.
    async fn fund(&self, row: &RegistrationRow, lock_duffs: u64) -> Result<Step, PlatformError> {
        if let Some(step) = self.funding_hold() {
            return Ok(step);
        }
        let Some(index) = row.identity_index else {
            return Ok(Step::Fail(internal(), false));
        };
        let ledger = self.ledger().await?;
        match ledger.standing(row) {
            Standing::Unfunded => {}
            // The lock of a step of the row's (its own, or one it
            // inherited), whatever its status or index says (DP1-02 §6);
            // else it is away or not known: the row waits for it and never
            // funds again (I1, I4).
            Standing::Awaiting => {
                return match ledger.own_lock(row) {
                    Some(lock) => {
                        self.record_lock(row, lock.outpoint, Phase::FundingSent)
                            .await
                    }
                    // §5.2a: its consumed lock waits for discovery; the
                    // reconcile at the top of the step attaches it.
                    None if ledger.awaits_discovery(row) => {
                        Ok(Step::Wait(RegistrationWait::Network))
                    }
                    None => self.maybe_sent().await,
                };
            }
            Standing::Closed => return self.maybe_sent().await,
            // `step` records an outpoint first, and §5.2b closes a cancelled
            // row; nothing else funds.
            Standing::Funded(_)
            | Standing::Settled
            | Standing::Cancelled(_)
            | Standing::Unreadable { .. } => {
                return Ok(Step::Stop);
            }
        }
        match ledger.index_owner(row, index) {
            IndexOwner::Free => {}
            // §3.4 Restore rule 2: what an earlier run left.
            IndexOwner::Lock(outpoint) => {
                return self.record_lock(row, outpoint, Phase::FundingSent).await;
            }
            // Another flow funded this index (a restored row behind
            // reality whose lock "Finish transfers" adopted): this one
            // takes a new index rather than a second lock for it.
            IndexOwner::Taken => return self.assign_index(row).await,
            // What is at the index cannot be attributed yet: it waits for
            // "Finish transfers", unless its identity exists.
            IndexOwner::Unknown => {
                let stop = self.look_first(row).await?;
                return Ok(stop.unwrap_or(Step::Wait(ledger.unattributed_wait(row))));
            }
        }
        if let Some(step) = self.look_first(row).await? {
            return Ok(step);
        }
        if let Some(step) = self.vote_first(row).await {
            return Ok(step);
        }
        // P2b's permit refuses a step its marker says may be out: the
        // backstop of the standing above.
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        // The funding cap (E0-04 §2a.3): the lock plus the worst-case fee
        // must fit the Funding budget, which the call permit charges, and
        // leave the identity step its [`PROOF_AUTHORITY_DUFFS`].
        // Checked first, so a lock past the cap fails retryable with its
        // figures.
        let spendable = match self.lib.spendable().await {
            Ok(spendable) => spendable,
            Err(e) => return Ok(self.failed(&e)),
        };
        let fee = match self.lib.fee_bound(lock_duffs).await {
            Ok(fee) => fee,
            Err(e) => return Ok(self.failed(&e)),
        };
        let needed = lock_duffs.saturating_add(fee.duffs);
        let remaining = match lease.available(BudgetPurpose::Funding) {
            Ok(remaining) => remaining,
            Err(e) => return Ok(self.failed(&e.into())),
        };
        let asked = needed.saturating_add(PROOF_AUTHORITY_DUFFS);
        if asked > remaining {
            return Ok(Step::Fail(
                PlatformError::GrantExceeded {
                    purpose: BudgetPurpose::Funding,
                    needed: asked,
                    remaining,
                }
                .code(),
                true,
            ));
        }
        if let Some(e) = self.lib.replay_refusal().await {
            return Ok(match e {
                PlatformError::ContextUnavailable => Step::Wait(RegistrationWait::Sync),
                e => self.failed(&e),
            });
        }
        if spendable.protected > 0 {
            return Ok(Step::Fail(RegistrationError::CoinsLocked.code(), true));
        }
        if spendable.duffs < needed {
            return Ok(Step::Fail(
                RegistrationError::FundingInsufficient {
                    needed,
                    available: spendable.duffs,
                    held: Some(spendable.held_duffs),
                    held_reason: spendable.held_reason,
                }
                .code(),
                true,
            ));
        }
        if let Some(n) = fee.too_many {
            return Ok(self.failed(&super::lock_inputs::too_many(Some(n))));
        }
        if self.lib.no_peers() {
            return Ok(Step::Wait(RegistrationWait::Sync));
        }
        // Held until the outcome is written: a discard deciding meanwhile
        // would read an unfunded row whose lock may be out.
        let _in_call = match self.enter_funding(row).await? {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        self.flows().with_held(self.claim, |s| {
            s.is_until = Some(Instant::now() + IS_WINDOW);
            s.wait = Some(RegistrationWait::InstantSend);
        });
        // The call holds P2b's funding permit (E0-04 §2a.6): its marker is
        // durable before the library starts, and the lock its funding
        // signer signs is recorded as the step's own before the persister
        // takes it.
        let step = funding_step(row.id);
        let funded = lease
            .scope_step(Some(step.clone()), async {
                let key = DraftKey::registration(row.id, index).key;
                let permit = self
                    .lib
                    .funding_permit(&lease, step.clone(), key, lock_duffs)
                    .await?;
                let funded = self.lib.fund(lock_duffs, index, &permit).await;
                // The row forgets the lock before the step reads unsent, so
                // a stop in between leaves no row naming a lock that is gone.
                if let Some(locks) = permit.refused_locks(&funded).await
                    && self.forget_lock(&locks).await
                {
                    permit.abort_unsent();
                }
                permit.finish(funded.is_ok());
                funded
            })
            .await;
        // platform-wallet tracks the lock (`Built`, stored through the tap)
        // before it hands it to the broadcaster, and untracks it only on a
        // rejection (`build.rs` `broadcast_funded_asset_lock_with_funding`).
        // After the call a fresh ledger decides (DP1-02 §6, the post-call
        // rule), the row still calling: its live outpoint (the tap or
        // "Finish transfers" wrote it), else its own lock, else its step's
        // claim, and only for a `None` claim the call's error. Never the
        // call's result alone (I3).
        let Some(current) = self.row().await? else {
            return Ok(Step::Stop);
        };
        let ledger = self.ledger().await?;
        let signed = ledger.signed_of(row.id);
        if let Ok(returned) = &funded
            && !signed.contains(&returned.txid)
        {
            // I3: a lock the row's step did not sign is never recorded.
            tracing::error!(
                draft = row.id,
                %returned,
                "the funding call returned a lock its step did not sign"
            );
        }
        let phase = || match funded {
            Err(FundError::IsTimeout) => {
                // The window is over. A call that ended sooner (an unknown
                // broadcast outcome) keeps the rest of it for the proof
                // wait.
                self.flows().with_held(self.claim, |s| s.is_until = None);
                self.drop_own_key(&lease);
                Phase::ProofWaiting
            }
            _ => Phase::FundingSent,
        };
        if let Some(live) = ledger.live(&current) {
            if signed.contains(&live.txid) {
                return self.record_lock(row, live, phase()).await;
            }
            // D13: a live outpoint the row's step did not sign was written
            // before the call by a `may_take` path (trusted by induction,
            // I3): the run goes on with it.
            tracing::warn!(draft = row.id, %live, "the row holds a lock its call did not sign");
            return Ok(Step::Again);
        }
        if let Some(own) = ledger.own_lock(&current) {
            let own = own.outpoint;
            return self.record_lock(row, own, phase()).await;
        }
        if ledger.claim_of(row.id) != StepClaim::None {
            return self.maybe_sent().await;
        }
        // `cancelled(S)` (§3.2): Repair resolved the step once its call's
        // permit ended (Repair refuses while it runs), or P2b refused the
        // call `StepCancelled`. It is never called again whatever the call
        // returned (a rejection alone would make the row retryable, H12);
        // the next step, the call over, closes the row (§3.3 row 8).
        if ledger.step_cancelled(row.id) {
            return Ok(Step::Again);
        }
        match funded {
            // Refused before the call: nothing was signed. A step that may
            // be out already (an earlier call of the draft) waits.
            Err(FundError::Refused(
                PlatformError::BroadcastUnknown { artifact }
                | PlatformError::WillBeSent { artifact },
            )) if artifact == step => self.maybe_sent().await,
            // P2b's gate named another tracked lock the catch-up has not
            // resent yet (`FundingBlock::Row`, by its txid): nothing of the
            // step's is out, and the funding waits for the catch-up. A
            // replay (`fence`) waits as well.
            Err(FundError::Refused(
                PlatformError::WillBeSent { .. } | PlatformError::ContextUnavailable,
            )) => Ok(Step::Wait(RegistrationWait::Sync)),
            Err(FundError::Refused(e)) => Ok(self.failed(&e)),
            Err(FundError::CoinsLocked) => {
                Ok(Step::Fail(RegistrationError::CoinsLocked.code(), true))
            }
            Err(FundError::CoinsChanged) => {
                Ok(Step::Fail(RegistrationError::CoinsChanged.code(), true))
            }
            // H12: P2b's `NotSent` row superseded the marker and nothing was
            // signed, so the same step may retry.
            Err(FundError::Insufficient { needed, available }) => {
                self.unfund(
                    RegistrationError::FundingInsufficient {
                        needed,
                        available,
                        held: None,
                        held_reason: None,
                    }
                    .code(),
                )
                .await
            }
            Err(FundError::NotSent(e)) => {
                tracing::info!(draft = row.id, "the funding never reached the wire: {e}");
                self.unfund(e.code()).await
            }
            // The same, for want of the network: it funds once that is back.
            Err(FundError::Rejected(PlatformError::ContextUnavailable)) => {
                Ok(Step::Wait(RegistrationWait::Sync))
            }
            Err(FundError::Rejected(e)) => self.unfund(e.code()).await,
            // An `Ok` the step cannot back, or another failure: fail closed.
            other => {
                tracing::warn!(
                    draft = row.id,
                    "the funding call ended untracked: {other:?}"
                );
                self.maybe_sent().await
            }
        }
    }

    /// Clears one of `locks` from the row, which the tap wrote there while
    /// the library tracked it; `false` when the row may still name one.
    async fn forget_lock(&self, locks: &[Txid]) -> bool {
        let forgotten = async {
            let Some(row) = self.row().await? else {
                return Ok(true);
            };
            if !outpoint_of(&row).is_some_and(|o| locks.contains(&o.txid)) {
                return Ok(true);
            }
            let change = RegistrationChange {
                phase: Some(Phase::KeysPrepared.as_str().into()),
                clear_outpoint: true,
                ..Default::default()
            };
            let cleared = self.write(&row, change).await? == Written::Applied;
            if cleared {
                self.flows().with_held(self.claim, |s| s.backed_up = false);
            }
            Ok::<_, PlatformError>(cleared)
        };
        forgotten.await.unwrap_or_else(|e| {
            tracing::warn!("a refused lock stays on its registration: {e}");
            false
        })
    }

    /// Moves a flow whose lock never reached the wire back to
    /// `KeysPrepared`, retryable, clearing the outpoint the tap may have
    /// recorded while the lock was tracked. The automatic backup taken for
    /// that lock no longer holds the flow's funding: the next lock's is
    /// scheduled again (MN-2).
    async fn unfund(&self, code: &'static str) -> Result<Step, PlatformError> {
        let Some(row) = self.row().await? else {
            return Ok(Step::Stop);
        };
        if row.error.is_some() {
            return Ok(Step::Stop);
        }
        let change = RegistrationChange {
            phase: Some(Phase::KeysPrepared.as_str().into()),
            clear_outpoint: true,
            failure: Some(Some((code.into(), true))),
            ..Default::default()
        };
        if self.write(&row, change).await? == Written::Applied {
            self.flows().with_held(self.claim, |s| s.backed_up = false);
        }
        Ok(Step::Stop)
    }

    /// A funding that may be out with no tracked row behind it: a row with
    /// the outpoint waits for the lock to be tracked again (its outpoint
    /// reads `MaybeSent`); one without fails `platform.broadcast_unknown`,
    /// not retryable, until the lock is tracked (the tap adopts it) or
    /// positive evidence says `NotSent`.
    async fn maybe_sent(&self) -> Result<Step, PlatformError> {
        let Some(row) = self.row().await? else {
            return Ok(Step::Stop);
        };
        if row.error.is_some() {
            return Ok(Step::Stop);
        }
        if row.asset_lock_outpoint.is_some() {
            return Ok(Step::Again);
        }
        self.fail(&row, broadcast_unknown(), false).await?;
        Ok(Step::Stop)
    }

    /// An own-key lease drops its key when the InstantSend window ends
    /// (§2.6): the flow parks keyless and asks again at identity creation.
    fn drop_own_key(&self, lease: &Lease) {
        if holds_own_key(lease) {
            lease.park();
        }
    }

    /// FundingSent / ProofWaiting → IdentityRegistered.
    async fn create_identity(
        &self,
        row: &RegistrationRow,
        phase: Phase,
    ) -> Result<Step, PlatformError> {
        let (Some(index), Some(outpoint)) = (row.identity_index, outpoint_of(row)) else {
            return Ok(Step::Fail(internal(), false));
        };
        let registered = |id: String| RegistrationChange {
            phase: Some(Phase::IdentityRegistered.as_str().into()),
            identity: Some(id),
            ..Default::default()
        };
        // Only the identity this lock makes: another at the index is not
        // this flow's.
        let own = b58(&identity_for(outpoint));
        if self.identity_at(index).await?.as_ref() == Some(&own) {
            return self.advance(row, registered(own)).await;
        }
        match self.lib.find_identity(outpoint).await {
            Ok(Some(id)) => {
                return match self.bring_in(index, &id).await? {
                    Some(step) => Ok(step),
                    None => self.advance(row, registered(id)).await,
                };
            }
            Ok(None) => {}
            Err(e) => return Ok(self.failed(&e)),
        }
        let locks = self.lib.tracked_locks().await;
        let Some(lock) = locks.iter().find(|l| l.outpoint == outpoint) else {
            // Its row was lost, or untracked as swept (Mode B residual):
            // DP1-05's reconstruction tracks it again once it is on the
            // chain, and the run looks again.
            return Ok(Step::Wait(RegistrationWait::ChainLock));
        };
        if lock.status == LockStatus::Consumed {
            // Platform took the lock; its identity is not visible yet.
            return Ok(Step::Wait(RegistrationWait::Network));
        }
        if !lock.status.has_proof() {
            if phase == Phase::FundingSent {
                return self.to_phase(row, Phase::ProofWaiting).await;
            }
            return Ok(self.wait_proof(outpoint, lock.status).await);
        }
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        // The call holds P2b's step permit (E0-04 §2a.3): the step's marker
        // is durable before the library starts, and the permit's identity
        // signer counts what it releases. A registration a node refused is
        // signed again inside the one call, so an earlier attempt
        // may execute: a call that released a signature and then failed
        // reads `MaybeSent`, and one whose signer met the lock parks the
        // flow. Either way the identity is looked for first (it is the
        // lock's: Platform creates it once), so the next run never pays
        // twice.
        let in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let step = identity_step(row.id);
        let (created, locked) = lease
            .scope_step(Some(step.clone()), async {
                let call = (lease.call_permit_step(&step, None, CallStep::Resumable(step.clone())))
                    .await
                    .map_err(PlatformError::from)?;
                let created = match self.lib.take_index(outpoint, index).await {
                    Ok(()) => self.lib.register_identity(outpoint, index, &call).await,
                    Err(e) => Err(e),
                };
                let locked = call.signatures().locked();
                call.finish(created.is_ok());
                Ok::<_, PlatformError>((created, locked))
            })
            .await
            .unwrap_or_else(|e| (Err(e), false));
        drop(in_call);
        match created {
            Ok(id) => self.advance(row, registered(id)).await,
            Err(e) => {
                if let Ok(Some(id)) = self.lib.find_identity(outpoint).await {
                    return match self.bring_in(index, &id).await? {
                        Some(step) => Ok(step),
                        None => self.advance(row, registered(id)).await,
                    };
                }
                // A signer that met the lock parks the flow: the permit's
                // counted signers say so, the proof's uncounted one only
                // by the vault's state.
                if locked || self.authority_wait() == RegistrationWait::Unlock {
                    return Ok(Step::Park(self.authority_wait()));
                }
                Ok(self.failed(&e))
            }
        }
    }

    /// [`Self::claim_step`] with the stash entry held while the claim is
    /// open (DP5-03 D12), a row started before holds included; [`Self::fail`]
    /// lets it go.
    async fn claim_invitation(
        &self,
        row: &RegistrationRow,
        link_id: &str,
        own: &str,
    ) -> Result<Step, PlatformError> {
        self.session.hold_invitation(link_id.to_owned(), true).await;
        self.claim_step(row, link_id, own).await
    }

    /// KeysPrepared → IdentityRegistered for an invitation (DP5-02 §3): the
    /// library's claim with the link from the stash, under the identity
    /// step's permit as [`Self::create_identity`]. No Core funds: the step
    /// never funds, and the lease has no funding signer (D8). `own`: the
    /// identity the claim creates (D26), the only one adopted.
    async fn claim_step(
        &self,
        row: &RegistrationRow,
        link_id: &str,
        own: &str,
    ) -> Result<Step, PlatformError> {
        let Some(index) = row.identity_index else {
            return Ok(Step::Fail(internal(), false));
        };
        let registered = |id: String| RegistrationChange {
            phase: Some(Phase::IdentityRegistered.as_str().into()),
            identity: Some(id),
            ..Default::default()
        };
        // The bring-up's discovery first, as at `Draft`: after a restart
        // D11 must see an identity a lost answer left on Platform before a
        // gone link fails the row.
        if let Some(wait) = self.lib.claim_hold() {
            return Ok(hold_step(wait));
        }
        // D11: the claim's identity at the row's index is this flow's (a
        // restored row, or a claim whose record was lost). Another one the
        // seed made there is not (D26), and holds the claim's keys, which
        // Platform refuses twice: the row fails before the call, link kept.
        match self.holds_claim(index, own).await? {
            Some(true) => return self.advance(row, registered(own.to_owned())).await,
            Some(false) => {
                tracing::warn!(
                    draft = self.draft(),
                    index,
                    "another identity of the seed holds the claim's index"
                );
                return Ok(Step::Fail(
                    InvitationError::AlreadyHasIdentity.code(),
                    false,
                ));
            }
            None => {}
        }
        // A journal that is not read shows no marker either: the claim's permit
        // then refuses, and the row waits for it.
        let unsent = {
            let leases = &self.session.leases;
            let step = identity_step(row.id);
            leases.journal_ready() && !claim_released(leases.call_step(self.wallet, &step).status)
        };
        if unsent && let Some(step) = self.vote_first(row).await {
            return Ok(step);
        }
        let link = match self.session.read_invitation(link_id.to_owned()).await {
            Ok(Some((link, _))) => link,
            // D12: nothing else can make the identity.
            Ok(None) => return Ok(Step::Fail(InvitationError::Expired.code(), false)),
            Err(InvitationError::Platform(PlatformError::SignerUnavailable)) => {
                return Ok(Step::Park(RegistrationWait::Unlock));
            }
            Err(InvitationError::Platform(e)) => return Ok(self.failed(&e)),
            Err(e) => return Ok(Step::Fail(e.code(), false)),
        };
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        let in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let step = identity_step(row.id);
        let (claimed, locked) = lease
            .scope_step(Some(step.clone()), async {
                let call = (lease.call_permit_step(&step, None, CallStep::Resumable(step.clone())))
                    .await
                    .map_err(PlatformError::from)?;
                let claimed = self.lib.claim_invitation(&link, index, &call).await;
                let locked = call.signatures().locked();
                call.finish(claimed.is_ok());
                Ok::<_, PlatformError>((claimed, locked))
            })
            .await
            .unwrap_or_else(|e| (Err(ClaimError::Failed(e)), false));
        drop((in_call, link));
        let e = match claimed {
            Ok(id) if id == own => return self.advance(row, registered(id)).await,
            // D26: never an identity but the stored one.
            Ok(id) => {
                tracing::error!(
                    draft = self.draft(),
                    answered = %id,
                    own,
                    "the claim answered another identity than its own"
                );
                return Ok(Step::Fail(internal(), false));
            }
            Err(e) => e,
        };
        if self.holds_claim(index, own).await? == Some(true) {
            return self.advance(row, registered(own.to_owned())).await;
        }
        Ok(match e {
            ClaimError::Claimed => Step::Fail(InvitationError::Claimed.code(), false),
            ClaimError::Invalid => Step::Fail(InvitationError::Invalid.code(), false),
            ClaimError::NotChainLocked => Step::Wait(RegistrationWait::ChainLock),
            // D26's verdict, found by the library's lookup or by Platform
            // after the discovery missed the other identity (DP5-02 F11):
            // Platform charges the voucher per refusal, so the row stops,
            // its link kept.
            ClaimError::DuplicateKeys => {
                tracing::warn!(
                    draft = self.draft(),
                    index,
                    "the claim's keys are taken: another identity of the seed holds them"
                );
                Step::Fail(InvitationError::AlreadyHasIdentity.code(), false)
            }
            ClaimError::Failed(e) => {
                if locked || self.authority_wait() == RegistrationWait::Unlock {
                    Step::Park(self.authority_wait())
                } else {
                    self.failed(&e)
                }
            }
        })
    }

    /// KeysPrepared → IdentityRegistered for a row paid from the Platform
    /// addresses (C-funding F9, F10, F22): one pass of the create under the
    /// move lock, its plan written into the row before anything is signed.
    async fn platform_fund(
        &self,
        row: &RegistrationRow,
        (funding_credits, fee_reserve_credits): (u64, u64),
        plan: Option<PlatformPlan>,
    ) -> Result<Step, PlatformError> {
        if let Err(off) = registration_platform::require_enabled_lib(self.lib) {
            // This build signs nothing there; a plan stored elsewhere holds.
            return Ok(match plan {
                None => Step::Fail(off.code(), true),
                Some(_) => Step::Park(RegistrationWait::PaymentUnknown),
            });
        }
        let Some(index) = row.identity_index else {
            return Ok(Step::Fail(internal(), false));
        };
        if let Some(wait) = self.lib.claim_hold() {
            return Ok(hold_step(wait));
        }
        // An identity the seed already holds at the row's index (a row from a
        // backup older than its create) is the row's: planning again would
        // pay Platform's duplicate-key penalty.
        if plan.is_none()
            && let Some(identity) = self.identity_at(index).await?
        {
            let change = RegistrationChange {
                phase: Some(Phase::IdentityRegistered.as_str().into()),
                identity: Some(identity),
                ..Default::default()
            };
            self.draw_on_funding(row);
            return self.advance(row, change).await;
        }
        // A stored plan is settled by reads alone; a new one or a signature
        // needs the run's lease.
        let lease = self.lease();
        if lease.is_none() && plan.is_none() {
            return Ok(Step::Park(self.authority_wait()));
        }
        if plan.is_none()
            && let Some(step) = self.vote_first(row).await
        {
            return Ok(step);
        }
        let in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let funding = move |plan| {
            Funding::PlatformAddresses {
                funding_credits,
                fee_reserve_credits,
                plan,
            }
            .encode()
        };
        let resign = !self.signed.swap(true, Ordering::SeqCst);
        let ask = RegisterAsk {
            draft: row.id,
            index,
            funding_credits,
            fee_reserve_credits,
            plan,
            resign,
        };
        let write_plan: PlanWriter<'_> = Box::new(move |plan: PlatformPlan| {
            let change = RegistrationChange {
                funding: Some(funding(Some(plan))),
                ..Default::default()
            };
            let write: PlanWrite<'_> = Box::pin(async move {
                match self.write(row, change).await? {
                    Written::Applied => Ok(()),
                    // Not written: nothing may be signed.
                    Written::Moved | Written::Lost => Err(PlatformError::Storage {
                        detail: "the registration changed before its plan was written".into(),
                    }),
                }
            });
            write
        });
        let outcome = (self.lib)
            .platform_fund(ask, lease.as_ref(), write_plan)
            .await;
        drop(in_call);
        if resign && outcome.is_err() {
            // Refused before or around a signature: signing the same plan
            // again is the same transition, so the run keeps its try.
            self.signed.store(false, Ordering::SeqCst);
        }
        let cleared = |failure: Option<(&str, bool)>| RegistrationChange {
            funding: Some(funding(None)),
            failure: failure.map(|(code, retryable)| Some((code.to_owned(), retryable))),
            ..Default::default()
        };
        let registered = |identity: String| {
            self.draw_on_funding(row);
            RegistrationChange {
                phase: Some(Phase::IdentityRegistered.as_str().into()),
                identity: Some(identity),
                ..Default::default()
            }
        };
        match outcome {
            Ok(RegisterOutcome::Registered(identity)) => {
                self.advance(row, registered(identity)).await
            }
            Ok(RegisterOutcome::Unknown) => Ok(Step::Wait(RegistrationWait::PaymentUnknown)),
            Ok(RegisterOutcome::Held) => Ok(Step::Park(RegistrationWait::PaymentHeld)),
            // F22: back to Confirm, with a new quote.
            Ok(RegisterOutcome::Exited) => {
                let quote = RegistrationError::QuoteChanged.code();
                self.advance(row, cleared(Some((quote, false)))).await
            }
            // F10, F12: an identity of the seed at the row's index is the
            // create's; else the penalty was taken and nothing retries.
            Ok(RegisterOutcome::PaidFailure) => match self.identity_at(index).await? {
                Some(identity) => self.advance(row, registered(identity)).await,
                None => {
                    tracing::warn!(draft = row.id, "a Platform-funded create failed in a block");
                    let refunded = RegistrationError::Refunded.code();
                    self.advance(row, cleared(Some((refunded, false)))).await
                }
            },
            Ok(RegisterOutcome::Adopt) => match self.identity_at(index).await? {
                Some(identity) => self.advance(row, registered(identity)).await,
                None => self.advance(row, cleared(None)).await,
            },
            Ok(RegisterOutcome::Replan(refusal)) => {
                let step = self.advance(row, cleared(None)).await?;
                Ok(match refusal {
                    Some(e) if step == Step::Again => self.failed(&e),
                    _ => step,
                })
            }
            Err(CreditsError::Platform(e @ PlatformError::Storage { .. })) => Err(e),
            Err(CreditsError::Platform(e)) => Ok(self.failed(&e)),
            Err(CreditsError::QuoteChanged) => {
                Ok(Step::Fail(RegistrationError::QuoteChanged.code(), false))
            }
            Err(CreditsError::MovePending { id }) => {
                tracing::info!(draft = row.id, %id, "a Platform-funded registration waits for a move");
                Ok(Step::Wait(RegistrationWait::Network))
            }
            Err(e) => Ok(Step::Fail(e.code(), true)),
        }
    }

    async fn record_shielded_identity(
        &self,
        row: &RegistrationRow,
        identity: String,
    ) -> Result<Step, PlatformError> {
        self.draw_on_funding(row);
        self.advance(
            row,
            RegistrationChange {
                phase: Some(Phase::IdentityRegistered.as_str().into()),
                identity: Some(identity),
                ..Default::default()
            },
        )
        .await
    }

    async fn adopt_shielded_identity(
        &self,
        row: &RegistrationRow,
        index: u32,
        identity: String,
        lease: Option<&Lease>,
    ) -> Result<Step, PlatformError> {
        match self
            .lib
            .shielded_identity_matches_index((row.id, &identity), index, lease)
            .await
        {
            Ok(true) => self.record_shielded_identity(row, identity).await,
            Err(error @ PlatformError::Storage { .. }) => Err(error),
            Ok(false) | Err(_) => Ok(Step::Wait(RegistrationWait::PaymentUnknown)),
        }
    }

    /// Whether the search for `named`, the identity another device registered
    /// with row `draft`'s notes, is over: the wallet holds it, or searches have
    /// not found it for [`ELSEWHERE_LASTS`], [`ELSEWHERE_SEARCHES`] times, so
    /// it is out of their reach and not merely missing from a node behind.
    async fn brought_from_elsewhere(&self, draft: i64, named: &str) -> Result<bool, PlatformError> {
        let searched = self.lib.search_identities(registration_look::FAR_GAP).await;
        if (self.lib.identities().await?.iter()).any(|(_, id)| id == named) {
            return Ok(true);
        }
        if let Err(error) = searched {
            tracing::info!(draft, %error, "the identity another device registered was not searched for");
            return Ok(false);
        }
        let now = crate::events::unix_now();
        let (since, searches) =
            registration_look::missed(self.session, self.wallet, named, now).await?;
        let over = now.saturating_sub(since) >= ELSEWHERE_LASTS && searches >= ELSEWHERE_SEARCHES;
        tracing::info!(
            draft,
            over,
            "the identity another device registered was not found"
        );
        Ok(over)
    }

    /// KeysPrepared → IdentityRegistered for a row funded from the Shielded
    /// balance (C-funding F11–F13, F16): one pass under the wallet's
    /// shielded lock. A row whose create named its identity is settled by
    /// evidence alone; a new create needs the run's lease.
    async fn shielded_fund(
        &self,
        row: &RegistrationRow,
        (denomination, fallback): (u64, String),
        identity: Option<String>,
    ) -> Result<Step, PlatformError> {
        let Some(index) = row.identity_index else {
            return Ok(Step::Fail(internal(), false));
        };
        let lease = self.lease();
        if identity.is_none() {
            if let Err(error) = super::registration_shielded::require_offered(self.lib).await {
                return Ok(self.failed(&error));
            }
            if let Some(wait) = self.lib.claim_hold() {
                return Ok(hold_step(wait));
            }
            // An identity the seed already holds at the row's index is the
            // row's: creating again would pay Platform's penalty.
            if let Some(identity) = self.identity_at(index).await? {
                return self
                    .adopt_shielded_identity(row, index, identity, lease.as_ref())
                    .await;
            }
        }
        if lease.is_none() && identity.is_none() {
            return Ok(Step::Park(self.authority_wait()));
        }
        if identity.is_none()
            && super::registration_shielded::given_elsewhere(self.session, self.wallet, &fallback)
                .await?
        {
            let fresh = Funding::Shielded {
                denomination,
                fallback: self.lib.fallback_address().await?,
                identity: None,
            };
            let change = RegistrationChange {
                funding: Some(fresh.encode()),
                ..Default::default()
            };
            return self.advance(row, change).await;
        }
        if identity.is_none()
            && let Some(step) = self.vote_first(row).await
        {
            return Ok(step);
        }
        let in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let ask = ShieldedAsk {
            draft: row.id,
            owner: self.claim.owner,
            index,
            denomination,
            fallback: fallback.clone(),
            identity,
            named_by: row.updated_at,
        };
        let outcome = self.lib.shielded_fund(ask, lease.as_ref()).await;
        drop(in_call);
        let unnamed = move |failure: Option<(&str, bool)>| RegistrationChange {
            funding: Some(
                Funding::Shielded {
                    denomination,
                    fallback,
                    identity: None,
                }
                .encode(),
            ),
            failure: failure.map(|(code, retryable)| Some((code.to_owned(), retryable))),
            ..Default::default()
        };
        match outcome {
            Ok(ShieldedOutcome::Registered(identity)) => {
                self.record_shielded_identity(row, identity).await
            }
            Ok(ShieldedOutcome::Unknown) => Ok(Step::Wait(RegistrationWait::PaymentUnknown)),
            // F12, F13: Platform refused the keys and refunded the payment;
            // an identity of the seed at the row's index is the row's, else
            // the penalty was taken and nothing retries. The one the create
            // named was just proved absent, whatever the library recorded.
            // Consumed: its notes are spent with no identity, by its fallback
            // or by another spend of them, so it adopts as a fallback does
            // and otherwise claims no refund. Elsewhere: another install
            // registered with the same notes, at an index of its own; the
            // search brings that identity into this wallet.
            Ok(
                ref spent @ (ShieldedOutcome::Fallback(ref named)
                | ShieldedOutcome::Consumed(ref named)
                | ShieldedOutcome::Elsewhere(ref named)),
            ) => {
                // Its proof stands, so the next pass comes back here.
                if matches!(spent, ShieldedOutcome::Elsewhere(_))
                    && !self.brought_from_elsewhere(row.id, named).await?
                {
                    return Ok(Step::Wait(RegistrationWait::PaymentUnknown));
                }
                match (self.lib.identities().await?)
                    .into_iter()
                    .find(|(i, id)| *i == index && id != named)
                {
                    Some((_, identity)) => {
                        self.adopt_shielded_identity(row, index, identity, lease.as_ref())
                            .await
                    }
                    None => {
                        let failure = match spent {
                            ShieldedOutcome::Fallback(_) => RegistrationError::Refunded,
                            ShieldedOutcome::Elsewhere(_) => RegistrationError::RegisteredElsewhere,
                            _ => RegistrationError::PaymentConsumed,
                        };
                        let code = failure.code();
                        tracing::warn!(
                            draft = row.id,
                            code,
                            "a Shielded-funded create made no identity"
                        );
                        self.advance(row, unnamed(Some((code, false)))).await
                    }
                }
            }
            Ok(ShieldedOutcome::Cleared) => self.advance(row, unnamed(None)).await,
            Ok(ShieldedOutcome::Unsent) => {
                let code = super::errors::ShieldedError::SpendRefused.code();
                self.advance(row, unnamed(Some((code, true)))).await
            }
            Ok(ShieldedOutcome::NotReady(reason, ready_at)) => {
                let not_ready = RegistrationError::ShieldedNotReady { reason, ready_at };
                Ok(Step::Fail(not_ready.code(), true))
            }
            Ok(ShieldedOutcome::Refused(super::errors::ShieldedError::Platform(e))) => {
                Ok(self.failed(&e))
            }
            Ok(ShieldedOutcome::Refused(e)) => Ok(Step::Fail(e.code(), true)),
            Ok(ShieldedOutcome::Unaccepted) => Ok(Step::Fail(internal(), false)),
            Err(e @ PlatformError::Storage { .. }) => Err(e),
            Err(e) => Ok(self.failed(&e)),
        }
    }

    /// Wipes the claimed link from the stash (D13); a failure is logged and
    /// the next step tries again.
    async fn forget_link(&self, link_id: &str) {
        // Spent: the claim lets go of it first (DP5-03 D12).
        self.session
            .hold_invitation(link_id.to_owned(), false)
            .await;
        if let Err(e) = self.session.forget_invitation(link_id.to_owned()).await {
            tracing::warn!(
                draft = self.draft(),
                code = e.code(),
                "the claimed invitation stays stashed"
            );
        }
    }

    /// ProfileCreated → Done for an invitation naming an inviter: DP2-02's
    /// request to them (DP5-02 §4). Our request on Platform already, or a
    /// contact already, counts as sent; a refusal known to repeat is logged
    /// and the row ends `Done` (D15); the network waits and an authority
    /// the run lacks parks it, as at every step after the identity.
    async fn request_inviter(
        &self,
        row: &RegistrationRow,
        inviter: &str,
    ) -> Result<Step, PlatformError> {
        let Some(identity) = row.identity.as_deref() else {
            return Ok(Step::Fail(internal(), false));
        };
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        let in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let sent = self.lib.request_inviter(identity, inviter, &lease).await;
        drop(in_call);
        let refused = match sent {
            Ok(())
            | Err(
                ContactError::AlreadyContact
                | ContactError::RequestPending
                | ContactError::Ineligible {
                    reason: Eligibility::PendingOutgoing | Eligibility::AlreadyContact,
                },
            ) => return self.to_phase(row, Phase::Done).await,
            Err(e) => match e.platform() {
                Some(e) => match self.after_identity(e)? {
                    Step::Fail(code, _) => code,
                    step => return Ok(step),
                },
                None => e.code(),
            },
        };
        tracing::info!(
            draft = row.id,
            code = refused,
            "the request to the inviter was refused"
        );
        // Kept for the host's note on the done row (DP5-03 D8).
        let funding = match Funding::decode(&row.funding) {
            Decoded::Known(Funding::Invitation {
                link_id,
                inviter,
                identity,
                ..
            }) => Funding::Invitation {
                link_id,
                inviter,
                identity,
                request_error: Some(refused.to_owned()),
            }
            .encode(),
            _ => return Ok(Step::Fail(internal(), false)),
        };
        self.advance(
            row,
            RegistrationChange {
                phase: Some(Phase::Done.as_str().into()),
                funding: Some(funding),
                ..Default::default()
            },
        )
        .await
    }

    /// A funding call of this process signed the tracked lock at `outpoint`
    /// and its record is not durable yet (P2b's resume gate).
    async fn unrecorded(&self, outpoint: OutPoint) -> bool {
        let Some(row) = self.lib.tracked_row(outpoint).await else {
            return false;
        };
        (self.session.leases)
            .unrecorded_signer_of(self.wallet, &row)
            .is_some()
    }

    /// The proof wait: InstantSend while the in-memory window lasts, then
    /// the ChainLock with no limit, in bounded waits. No key is needed; an
    /// own key is dropped when the window ends (§2.6), and a key given
    /// later lasts its own hold.
    async fn wait_proof(&self, outpoint: OutPoint, status: LockStatus) -> Step {
        let (key, draft) = (self.claim.key, self.draft());
        // `wait_proof` broadcasts a `Built` lock again: never one a funding
        // call of this process signed before its record is durable (E0-04
        // §2a.7). The record lands, or the call ends, and the run looks
        // again.
        if status == LockStatus::Built && self.unrecorded(outpoint).await {
            return Step::Wait(RegistrationWait::FundingUnknown);
        }
        let now = Instant::now();
        let window = self
            .flows()
            .get(key)
            .is_until
            .filter(|until| *until > now)
            .map(|until| until - now);
        let wait = match window {
            Some(_) => RegistrationWait::InstantSend,
            None => RegistrationWait::ChainLock,
        };
        if !self.waits {
            // A `Built` lock is broadcast again, the proof not waited for.
            if status == LockStatus::Built {
                match self.lib.wait_proof(outpoint, REBROADCAST_WAIT).await {
                    Ok(()) => return Step::Again,
                    Err(FundError::IsTimeout) => {}
                    Err(e) => tracing::info!(draft, "the lock's re-broadcast failed: {e:?}"),
                }
            }
            return Step::Park(wait);
        }
        self.flows().with_held(self.claim, |s| s.wait = Some(wait));
        match self
            .lib
            .wait_proof(outpoint, window.unwrap_or(CHAINLOCK_POLL))
            .await
        {
            Ok(()) => Step::Again,
            Err(FundError::IsTimeout) => {
                if window.is_some() {
                    self.flows().with_held(self.claim, |s| s.is_until = None);
                    if let Some(lease) = self.lease() {
                        self.drop_own_key(&lease);
                    }
                }
                Step::Rewait
            }
            Err(
                FundError::Refused(e)
                | FundError::NotSent(e)
                | FundError::Rejected(e)
                | FundError::Failed(e),
            ) => self.failed(&e),
            Err(FundError::CoinsLocked) => Step::Fail(RegistrationError::CoinsLocked.code(), true),
            // No proof wait returns a build refusal.
            Err(
                e @ (FundError::Insufficient { .. }
                | FundError::TooManyInputs { .. }
                | FundError::CoinsChanged
                | FundError::BelowMinimum { .. }
                // An Add's alone.
                | FundError::Held(_)),
            ) => self.failed(&PlatformError::Internal {
                detail: format!("{e:?}"),
            }),
        }
    }

    /// NameRequested → NameRegistered | Contested, then the temporary name.
    /// The identity exists, so a name Platform refuses for good settles the
    /// step (MJ-1, [`Self::after_identity`]): its code goes to `name_error`
    /// and the flow goes on to the profile; the identity claims a name
    /// through DP1-03's `register_name`. Any other failure waits.
    async fn names(&self, row: &RegistrationRow) -> Result<Step, PlatformError> {
        let Some(identity) = row.identity.as_deref() else {
            return Ok(Step::Fail(internal(), false));
        };
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        let _in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let failed = match self.lib.register_name(identity, &row.label, &lease).await {
            Ok(NameOutcome::Registered) => return self.to_phase(row, Phase::NameRegistered).await,
            Ok(NameOutcome::ContestStarted { .. }) => {
                let temporary_name_outcome = match row.temp_label.as_deref() {
                    Some(temp) => {
                        Some(match self.lib.register_name(identity, temp, &lease).await {
                            Ok(NameOutcome::Registered) => "registered".to_owned(),
                            Ok(NameOutcome::ContestStarted { .. }) => {
                                NameError::ContestOpen.code().to_owned()
                            }
                            Err(NameError::Platform(e)) => {
                                let step = self.after_identity(&e)?;
                                if !matches!(step, Step::Fail(..)) {
                                    return Ok(step);
                                }
                                e.code().to_owned()
                            }
                            Err(e) => e.code().to_owned(),
                        })
                    }
                    None => None,
                };
                return self
                    .advance(
                        row,
                        RegistrationChange {
                            phase: Some(Phase::Contested.as_str().into()),
                            temporary_name_outcome,
                            ..Default::default()
                        },
                    )
                    .await;
            }
            Err(NameError::Platform(e)) => self.after_identity(&e)?,
            // DP1-03's typed refusals: a retry meets them again.
            Err(
                e @ (NameError::Taken
                | NameError::ContestOpen
                | NameError::Locked
                | NameError::Invalid { .. }
                | NameError::UnavailableForInvite),
            ) => Step::Fail(e.code(), false),
        };
        self.settle(row, failed, |code| RegistrationChange {
            name_error: Some(code.into()),
            ..Default::default()
        })
        .await
    }

    /// The initial profile, if any, then Done. Idempotent against Platform
    /// (MN-3), which refuses a second profile document: one Platform has
    /// that already says what the row's does counts as published, a
    /// different one is revised under the update rules. A refusal positively
    /// known to repeat settles the step (MJ-1, [`Self::after_identity`]):
    /// the flow ends `Done` with its code in `profile_error`. A failed read
    /// never settles it.
    async fn profile(&self, row: &RegistrationRow) -> Result<Step, PlatformError> {
        let Some(text) = row.initial_profile.as_deref() else {
            return self.to_phase(row, after_profile(row)).await;
        };
        let Decoded::Known(profile) = ProfileRecord::decode(text) else {
            return Ok(Step::Fail(unsupported(), false));
        };
        let (Some(identity), Some(index)) = (row.identity.as_deref(), row.identity_index) else {
            return Ok(Step::Fail(internal(), false));
        };
        let settled = |code: &'static str| RegistrationChange {
            phase: Some(after_profile(row).as_str().into()),
            profile_error: Some(code.into()),
            ..Default::default()
        };
        let existing = match self.lib.platform_profile(identity).await {
            Ok(existing) => existing,
            Err(e) => return self.after_read(&e),
        };
        if existing.as_ref().is_some_and(|p| profile_says(p, &profile)) {
            return self.profile_created(row).await;
        }
        let Some(lease) = self.lease() else {
            return Ok(Step::Park(self.authority_wait()));
        };
        let _in_call = match self.flows().enter_call(self.claim) {
            Ok(in_call) => in_call,
            Err(step) => return Ok(step),
        };
        let put = match existing {
            None => {
                self.lib
                    .create_profile(identity, index, &profile, &lease)
                    .await
            }
            Some(_) => {
                self.lib
                    .update_profile(identity, index, &profile, &lease)
                    .await
            }
        };
        match put {
            Ok(()) => self.profile_created(row).await,
            Err(e) => {
                // An earlier put may have landed meanwhile (one whose
                // outcome was unknown): Platform's answer decides, and a
                // failed read decides nothing (Sol r6 R6-04).
                match self.lib.platform_profile(identity).await {
                    Ok(Some(p)) if profile_says(&p, &profile) => {
                        return self.profile_created(row).await;
                    }
                    Ok(_) => {}
                    Err(read) => return self.after_read(&read),
                }
                // Only a refusal positively known to repeat settles: a
                // duplicate or a revision race (an absence read before the
                // put landed) is no such refusal, so it waits for a read
                // that reconciles it.
                self.settle(row, self.after_identity(&e)?, settled).await
            }
        }
    }

    async fn profile_created(&self, row: &RegistrationRow) -> Result<Step, PlatformError> {
        self.advance(
            row,
            RegistrationChange {
                phase: Some(Phase::ProfileCreated.as_str().into()),
                clear_initial_profile: true,
                ..Default::default()
            },
        )
        .await
    }

    /// A library error at a step after the identity exists (MJ-1). Only a
    /// refusal positively known to repeat ([`refused_for_good`]) fails the
    /// step, which `settle` settles. A closed session stops the run and a
    /// storage error ends it, the row as it was; an authority the run lacks
    /// parks it. Anything else waits for the network (both steps read
    /// Platform before they write, so a retry finds what landed): a write
    /// whose outcome is unknown, a proof or trust failure, the network, and
    /// any error the engine cannot classify (`internal`: an execution the
    /// SDK could not prove, a nonce a lagging node lacks, the library's
    /// flattened DPNS error, Sol r6 R6-02).
    fn after_identity(&self, e: &PlatformError) -> Result<Step, PlatformError> {
        Ok(match e {
            PlatformError::NetworkNotOpen | PlatformError::WalletNotFound => Step::Stop,
            PlatformError::Storage { .. } => return Err(e.clone()),
            e if refused_for_good(e) => Step::Fail(e.code(), false),
            e => match self.failed(e) {
                Step::Fail(..) => Step::Wait(RegistrationWait::Network),
                step => step,
            },
        })
    }

    /// A failed read of Platform at a step after the identity exists: as
    /// [`Self::after_identity`], except that it never settles the step
    /// (Sol r6 R6-04): what the read would have said is unknown, so the step
    /// waits to read again.
    fn after_read(&self, e: &PlatformError) -> Result<Step, PlatformError> {
        Ok(match self.after_identity(e)? {
            Step::Fail(..) => Step::Wait(RegistrationWait::Network),
            step => step,
        })
    }

    /// A step after the identity exists ended with `step`. A failure
    /// settles it (MJ-1): the identity's funds are spent, so nothing holds
    /// the flow; `settle` records the code and the flow goes on. A wait or
    /// a park is the step's own.
    async fn settle(
        &self,
        row: &RegistrationRow,
        step: Step,
        settle: impl FnOnce(&'static str) -> RegistrationChange,
    ) -> Result<Step, PlatformError> {
        match step {
            Step::Fail(code, _) => {
                tracing::info!(draft = row.id, phase = %row.phase, code, "registration step settled");
                self.advance(row, settle(code)).await
            }
            step => Ok(step),
        }
    }
}

/// A refusal at a step after the identity exists that a retry would meet
/// again, positively identified by its kind (Sol r6 R6-02): the allow-list
/// that settles a step. A budget or credits short of the step, an argument
/// the library or Platform refuses as invalid, a seed that does not match,
/// a feature off or not built, an identity without the key the step signs
/// with. Nothing flattened into `internal` is among them.
pub(crate) fn refused_for_good(e: &PlatformError) -> bool {
    matches!(
        e,
        PlatformError::GrantExceeded { .. }
            | PlatformError::InsufficientCredits { .. }
            | PlatformError::InvalidArgument { .. }
            | PlatformError::SeedMismatch
            | PlatformError::FeatureOff { .. }
            | PlatformError::NotImplemented { .. }
            | PlatformError::Identity(super::errors::IdentityError::KeysMissing { .. })
    )
}

/// A hold as a step: the sync and the bring-up are waited for in the run,
/// an authority parks it.
fn hold_step(wait: RegistrationWait) -> Step {
    match wait {
        RegistrationWait::Sync | RegistrationWait::Startup => Step::Wait(wait),
        other => Step::Park(other),
    }
}

/// The phase after the profile step: `ProfileCreated` for an invitation
/// whose inviter is still to be asked (DP5-02 §4), else `Done`.
fn after_profile(row: &RegistrationRow) -> Phase {
    match interpret(row) {
        Ok((
            _,
            Funding::Invitation {
                inviter: Some(_), ..
            },
        )) => Phase::ProfileCreated,
        _ => Phase::Done,
    }
}

/// Platform's profile already says what `wanted` sets; the fields `wanted`
/// leaves out are not compared (an update would leave them as they are).
fn profile_says(platform: &ProfileRecord, wanted: &ProfileRecord) -> bool {
    let says =
        |wanted: &Option<String>, platform: &Option<String>| wanted.is_none() || wanted == platform;
    says(&wanted.display_name, &platform.display_name)
        && says(&wanted.public_message, &platform.public_message)
        && says(&wanted.avatar_url, &platform.avatar_url)
}

/// `Registration{draft}` for hosts that show the row (DASHPAY §3.5).
pub(crate) fn signal(session: &NetworkSession, wallet: WalletId, draft: i64) {
    session.hub.pump.mark_platform(
        wallet,
        [crate::PlatformChange::Registration {
            draft: Some(draft.to_string()),
        }],
    );
}

/// What a wallet's bring-up outcome holds a funding for once SPV has synced
/// (Restore rule 1: the same-seed discovery answered which identity indexes
/// the seed uses). `Unlock` when it runs again at the first unlock (no
/// signers); `Startup` while it runs, and when it never reached Platform,
/// failed locally or left indexes unanswered, which only a run again
/// changes: a run waiting on it asks for one
/// ([`PlatformRuntime::retry_startup`](super::runtime::PlatformRuntime::retry_startup)).
pub(crate) fn startup_hold(startup: StartupStatus) -> Option<RegistrationWait> {
    use StartupStatus as S;
    match startup {
        S::Ready | S::NoIdentity | S::PartialAccountsPending | S::SeedBindingUnverified => None,
        S::IdentityUnsettled => Some(RegistrationWait::Unlock),
        S::NotRun
        | S::Starting
        | S::WaitingForNetwork
        | S::PartialNoIdentity
        | S::DiscoveryFailed
        | S::IdentityScanIncomplete => Some(RegistrationWait::Startup),
    }
}

/// "Unlock to finish" on a vault without its full key, otherwise
/// "Confirm to finish".
pub(crate) fn authority_wait(session: &NetworkSession) -> RegistrationWait {
    match session.vault.lock_state() {
        LockState::Locked | LockState::UnlockedMixingOnly => RegistrationWait::Unlock,
        _ => RegistrationWait::Authorize,
    }
}

/// Claims `draft` and runs it in a task; nothing while another holds the
/// flow, or once the row is gone.
pub(crate) async fn start_run<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: Arc<L>,
    draft: i64,
    lease: Option<Lease>,
) -> Result<(), PlatformError> {
    let flows = &session.platform.registrations;
    if let Some(claim) = flows.claim(session, (wallet, draft)).await? {
        spawn(session, lib, claim, lease);
    }
    Ok(())
}

/// Runs `claim`'s flow (from [`Flows::claim`]) in a task.
pub(crate) fn spawn<L: RegistrationLib + 'static>(
    session: &Arc<NetworkSession>,
    lib: Arc<L>,
    claim: Claim,
    lease: Option<Lease>,
) {
    let (key, run) = (claim.key, claim.run);
    let task = {
        let session = Arc::clone(session);
        let lease = lease.clone();
        session.rt.clone().spawn(async move {
            let driver = Driver::new(&session, &*lib, &claim, lease, true);
            if let Err(e) = driver.run().await {
                tracing::warn!(draft = key.1, error = %e, "registration stopped");
            }
        })
    };
    let handle = task.abort_handle();
    session.platform.registrations.with_existing(key, |s| {
        if s.holder.map(|h| h.run) == Some(run) {
            s.task = Some(handle.clone());
        }
    });
    if let Some(lease) = &lease {
        lease.register_task(handle);
    }
}

/// Schedules the automatic backup of a flow that reached `FundingSent`
/// (§3.4 Restore rule 4), once per flow and process.
pub(crate) fn backup_once(session: &Arc<NetworkSession>, wallet: WalletId, draft: i64) {
    let first = session.platform.registrations.with((wallet, draft), |s| {
        let first = !std::mem::replace(&mut s.backed_up, true);
        #[cfg(test)]
        if first {
            s.backups += 1;
        }
        first
    });
    if first {
        session.schedule_automatic_backup(wallet, true);
    }
}

/// The lease holds its own vault key now (§2.6).
pub(crate) fn holds_own_key(lease: &Lease) -> bool {
    lease.view().is_some_and(|v| {
        v.own_key
            && matches!(
                v.state,
                LeaseStateView::Active | LeaseStateView::AwaitingProof
            )
    })
}

pub(crate) fn parse_identity(identity: &str) -> Result<Identifier, PlatformError> {
    Identifier::from_string(identity, Encoding::Base58).map_err(|_| {
        PlatformError::InvalidArgument {
            detail: "identity is not a base58 identifier".into(),
        }
    })
}

/// The base58 text of an identity id.
pub(crate) fn b58(id: &Identifier) -> String {
    id.to_string(Encoding::Base58)
}

/// `RegistrationLib` over platform-wallet and the SDK.
pub(crate) struct PwLib {
    pub(crate) session: Arc<NetworkSession>,
    pub(crate) wallet_id: WalletId,
    pub(crate) wallet: Arc<platform_wallet::PlatformWallet>,
    pub(crate) sdk: Arc<dash_sdk::Sdk>,
}

impl PwLib {
    /// [`consumed_lookup`] on Platform, at the lock's identity id. Our
    /// claim found there is recorded at `identity_index`
    /// ([`Self::record_claimed`]).
    async fn consumed_claim(
        &self,
        outpoint: OutPoint,
        keys: &BTreeMap<KeyID, IdentityPublicKey>,
        seen: bool,
        identity_index: u32,
    ) -> Result<String, ClaimError> {
        use dash_sdk::platform::Fetch;
        let id = identity_for(outpoint);
        let last = Mutex::new(None);
        let fetch = || async {
            let found = Identity::fetch(&self.sdk, id)
                .await
                .map_err(PlatformError::from)?;
            *last.lock().unwrap_or_else(PoisonError::into_inner) = found.clone();
            Ok(found)
        };
        let ours = consumed_lookup(fetch, keys, seen).await?;
        let found = last.into_inner().unwrap_or_else(PoisonError::into_inner);
        if let Some(identity) = found {
            self.record_claimed(identity, identity_index).await;
        }
        Ok(ours)
    }

    /// Records our claim's identity, found at its consumed lock after the
    /// claim's answer was lost, in this wallet at `identity_index`, keys
    /// with their derivation breadcrumbs, as the library records a claim it
    /// answers. The library's pre-broadcast lookup reports such a claim as
    /// claimed and records nothing, and the name step needs the identity in
    /// the wallet. Best effort, as the library's: a wallet removed or
    /// re-created since this handle was taken, as seen just before the
    /// write, receives nothing, and another identity at the index is kept.
    pub(crate) async fn record_claimed(&self, identity: Identity, identity_index: u32) {
        let id = identity.id();
        if !self.wallet.core().is_current_generation().await {
            tracing::warn!(%id, "a recovered claim's wallet was replaced; not recorded");
            return;
        }
        let wallet_id = self.wallet_id.0;
        let persister = self.wallet.persister();
        let mut state = match crate::wallet_read::info_mut_of(&self.wallet).await {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!(%id, "recording a recovered claim's identity: {e}");
                return;
            }
        };
        let manager = &mut state.identity_manager;
        let taken = (manager.wallet_managed_identities(&wallet_id))
            .any(|m| m.identity_index == Some(identity_index) && m.identity.id() != id);
        if taken {
            tracing::warn!(%id, identity_index, "another identity holds a recovered claim's index");
            return;
        }
        if let Err(e) = manager.add_identity(identity, identity_index, wallet_id, persister) {
            if manager.identity_index(&id) != Some(identity_index) {
                tracing::warn!(%id, identity_index, "recording a recovered claim's identity: {e}");
            }
            return;
        }
        let Some(managed) = manager.managed_identity_mut(&id) else {
            return;
        };
        let keys: Vec<IdentityPublicKey> =
            managed.identity.public_keys().values().cloned().collect();
        for key in keys {
            let breadcrumb = Some((wallet_id, identity_index, key.id()));
            if let Err(e) = managed.add_key(key, breadcrumb, persister) {
                tracing::warn!(%id, "a recovered claim's key breadcrumb was not stored: {e}");
            }
        }
    }

    /// The identity Platform has at `lock` with `keys`, now held at `index`: a
    /// registration sent before went through after all.
    async fn adopt(
        &self,
        lock: OutPoint,
        keys: &BTreeMap<KeyID, IdentityPublicKey>,
        index: u32,
    ) -> Option<String> {
        use dash_sdk::platform::Fetch;
        let found = Identity::fetch(&self.sdk, identity_for(lock)).await;
        let identity = found.ok()?.filter(|found| carries_keys(found, keys))?;
        let id = b58(&identity.id());
        self.record_claimed(identity, index).await;
        let held = self.identities().await.ok()?;
        held.contains(&(index, id.clone())).then_some(id)
    }

    /// The library of wallet `wallet_id`, with the manager holding it.
    pub(crate) async fn open(
        session: &Arc<NetworkSession>,
        wallet_id: WalletId,
    ) -> Result<(Arc<crate::session::Manager>, Self), PlatformError> {
        let manager = session.manager()?;
        let wallet = manager
            .get_wallet(&wallet_id.0)
            .await
            .ok_or(PlatformError::WalletNotFound)?;
        let lib = Self {
            session: Arc::clone(session),
            wallet_id,
            wallet,
            sdk: manager.sdk_arc(),
        };
        Ok((manager, lib))
    }
}

pub(crate) fn lock_status(
    s: &platform_wallet::wallet::asset_lock::tracked::AssetLockStatus,
) -> LockStatus {
    use platform_wallet::wallet::asset_lock::tracked::AssetLockStatus as S;
    match s {
        S::Built => LockStatus::Built,
        S::Broadcast => LockStatus::Broadcast,
        S::InstantSendLocked => LockStatus::InstantSendLocked,
        S::ChainLocked => LockStatus::ChainLocked,
        S::Consumed => LockStatus::Consumed,
        S::RecoveredFromChain => LockStatus::RecoveredFromChain,
        // Only the library's own wallet drain writes it: the lock is out and spent.
        S::DrainCompleted => LockStatus::Consumed,
        // Spent too: Platform credited the lock back to this wallet.
        S::Refunded => LockStatus::Consumed,
    }
}

/// [`fund_error`] of a call signed by `signer`: a build the vault locked
/// under asks to unlock.
fn call_error(
    e: platform_wallet::PlatformWalletError,
    signer: &super::signers::CountingFundingSigner,
    amount_permit: Option<&CallPermit>,
) -> FundError {
    let check = amount_permit.and_then(|p| p.funding.as_ref());
    if let Some(input) = signer.refused_input() {
        return if check.is_some_and(|c| c.tracked.contains(input)) {
            FundError::CoinsLocked
        } else {
            FundError::CoinsChanged
        };
    }
    if signer.over_quote() {
        return FundError::CoinsChanged;
    }
    if signer.locked_midway() {
        return FundError::NotSent(PlatformError::SignerUnavailable);
    }
    match (e, amount_permit) {
        (
            platform_wallet::PlatformWalletError::AssetLockInsufficientFunds {
                available,
                required,
            },
            Some(permit),
        ) => FundError::Insufficient {
            needed: required.max(permit.funding_charge()),
            available,
        },
        (
            platform_wallet::PlatformWalletError::AssetLockFundsAwaitingFinality { .. },
            Some(permit),
        ) if let Some(check) = check => FundError::Insufficient {
            needed: permit.funding_charge(),
            available: check.available,
        },
        (other, _) => fund_error(other),
    }
}

pub(super) fn fund_error(e: platform_wallet::PlatformWalletError) -> FundError {
    use platform_wallet::PlatformWalletError as E;
    match e {
        e if e.instant_lock_timeout().is_some() => FundError::IsTimeout,
        // The definite-rejection contract (`build.rs`: the row is gone, the
        // inputs are free). The wallet's broadcaster refuses only while SPV
        // is not started or has no peer: a wait for the network.
        E::TransactionBroadcast(reason) => {
            tracing::info!(reason, "a signed lock was not sent");
            FundError::Rejected(PlatformError::ContextUnavailable)
        }
        // The failures before the lock is built and tracked.
        e @ (E::AssetLockTransaction(_)
        | E::AssetLockInsufficientFunds { .. }
        | E::AssetLockFundsAwaitingFinality { .. }
        | E::InputMidBroadcast { .. }
        | E::RefusedBeforeDispatch { .. }
        | E::TransactionBuild(_)) => FundError::NotSent(e.into()),
        // Signed, then dropped with its row and its inputs freed, as a lock
        // the broadcaster refused.
        E::AssetLockAbandonedBeforeSend { reason, .. } => {
            FundError::Rejected(PlatformError::Storage { detail: reason })
        }
        // Raised once the lock is signed (its wallet left before tracking,
        // or over the asset lock's input cap): the step stays `MaybeSent`,
        // which Repair settles, so neither reads as not sent. The input cap
        // is also raised by the proof wait's resume of a tracked lock over
        // it, which leaves the lock tracked: a failure there too, never a
        // timeout to wait out again.
        e @ (E::WalletRemovedBeforeSend(_) | E::AssetLockTooManyInputs { .. }) => {
            FundError::Failed(e.into())
        }
        e => FundError::Failed(e.into()),
    }
}

/// The fields of `profile` the library publishes. Avatar bytes are DP4-02's;
/// a registration's profile names its avatar by URL only.
fn profile_update(profile: &ProfileRecord) -> platform_wallet::wallet::identity::ProfileUpdate {
    use platform_wallet::wallet::identity::PaymentAddressUpdate;
    platform_wallet::wallet::identity::ProfileUpdate {
        display_name: profile.display_name.clone(),
        public_message: profile.public_message.clone(),
        avatar_url: profile.avatar_url.clone(),
        avatar_bytes: None,
        core_payment_address: PaymentAddressUpdate::Keep,
        platform_payment_address: PaymentAddressUpdate::Keep,
        shielded_address: PaymentAddressUpdate::Keep,
    }
}

/// The DashPay system contract, parsed once, at the version platform-wallet
/// loads it (`PlatformVersion::latest()`).
pub(super) fn dashpay_contract() -> Result<Arc<dpp::prelude::DataContract>, PlatformError> {
    static CONTRACT: std::sync::OnceLock<Arc<dpp::prelude::DataContract>> =
        std::sync::OnceLock::new();
    if let Some(contract) = CONTRACT.get() {
        return Ok(Arc::clone(contract));
    }
    let contract = dpp::system_data_contracts::load_system_data_contract(
        dpp::system_data_contracts::SystemDataContract::Dashpay,
        dpp::version::PlatformVersion::latest(),
    )
    .map_err(|e| PlatformError::Internal {
        detail: format!("the DashPay contract: {e}"),
    })?;
    Ok(Arc::clone(CONTRACT.get_or_init(|| Arc::new(contract))))
}

/// What a funding may spend of the engine's coin view. A coin that dust
/// protection keeps out is no part of it: neither free nor held.
fn spendable_of(snapshot: &crate::coins::CoinSnapshot) -> Spendable {
    let policy = snapshot.funding_policy();
    let dust: HashSet<OutPoint> = (snapshot.coins.iter())
        .filter(|c| c.dust_locked)
        .map(|c| c.utxo.outpoint)
        .collect();
    let held = || policy.held.iter().filter(|c| !dust.contains(&c.outpoint));
    let held_reason = held()
        .map(|c| MaxHeldReason::of(c.hold))
        .min_by_key(|reason| reason.priority());
    Spendable {
        protected: policy.refused.len(),
        held_duffs: held().map(|c| c.value).sum(),
        held_reason,
        inputs: policy.free.len(),
        duffs: policy.free_duffs(),
    }
}

impl PwLib {
    /// The wallet's coin fence for a funding (E0-04 §2a.6, DEC-173 (3)).
    pub(crate) async fn fence(&self) -> Result<CoinFence, FundError> {
        let refused = |e: crate::EngineError| FundError::Refused(e.into());
        let mut fence = self
            .session
            .coin_fence(self.wallet_id)
            .await
            .map_err(refused)?;
        // The builder would select a coin a replay re-credited (0.1.x-bal §1).
        self.replay_permit().await?;
        let snapshot = self.session.fenced_coins(&fence).await.map_err(refused)?;
        let policy = snapshot.funding_policy();
        if !policy.refused.is_empty() {
            return Err(FundError::CoinsLocked);
        }
        fence.funding = Some(crate::coins::FundingCheck {
            available: policy.free_duffs(),
            tracked: policy.tracked,
        });
        self.session
            .exclude_funding_under_fence(&fence, &snapshot)
            .await
            .map_err(refused)?;
        Ok(fence)
    }

    /// A lock of `duffs` of `funding_type` for identity `identity_index`,
    /// funded from account 0 and signed by `permit`'s counting funding
    /// signer: built, tracked, broadcast, and waited for its InstantSend
    /// lock (DP1-02's registrations, DP1-06's top-ups).
    pub(crate) async fn fund_lock(
        &self,
        funding_type: platform_wallet::AssetLockFundingType,
        duffs: u64,
        identity_index: u32,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        // The input bound (`lock_inputs`): refused with nothing selected,
        // or past it at the signer, before the first signature.
        super::lock_inputs::check(&self.wallet, duffs)
            .await
            .map_err(FundError::Refused)?;
        let signer = super::lock_inputs::Capped::new(
            permit
                .funding_signer()
                .map_err(|e| FundError::Refused(e.into()))?,
        );
        // Again at the call: the builder selects under the wallet manager's
        // write lock, where nothing can be read (the signer runs under it),
        // so a rewind between this read and that lock is not seen.
        self.replay_permit().await?;
        let funded = self
            .wallet
            .asset_locks()
            .create_funded_asset_lock_proof(duffs, 0, funding_type, identity_index, &signer)
            .await;
        match funded {
            Ok((_, _, outpoint)) => Ok(outpoint),
            // The signer refused before the transaction was complete: the
            // builder released its selection and nothing can be out, so the
            // step ends `NotSent`, not possibly sent (review r3 R3-m1).
            Err(e) if signer.inner().coins_changed() => {
                permit.abort_unsent();
                Err(call_error(e, signer.inner(), Some(permit)))
            }
            Err(_) if signer.refused() => {
                permit.abort_unsent();
                Err(FundError::NotSent(signer.refusal()))
            }
            Err(e) => Err(call_error(e, signer.inner(), Some(permit))),
        }
    }

    /// A lock of `key`'s type that drains `account` (every final coin of
    /// it, the fee out of the lock), signed by `signer`, a drain signer of
    /// the call's permit; one below `minimum_lock_duffs` is dropped before
    /// it is tracked or sent.
    pub(crate) async fn fund_drain_with(
        &self,
        account: key_wallet::wallet::managed_wallet_info::asset_lock_builder::AssetLockFundingAccount,
        key: super::lease::FundingKey,
        minimum_lock_duffs: u64,
        signer: &super::signers::CountingFundingSigner,
    ) -> Result<OutPoint, FundError> {
        use platform_wallet::wallet::asset_lock::AssetLockBuildAmount;
        self.replay_permit().await?;
        self.wallet
            .asset_locks()
            .create_funded_asset_lock_proof_with_funding(
                AssetLockBuildAmount::DrainAll {
                    minimum_lock_duffs: Some(minimum_lock_duffs),
                },
                account,
                key.funding_type,
                key.identity_index,
                signer,
            )
            .await
            .map(|(_, _, outpoint)| outpoint)
            .map_err(|e| call_error(e, signer, None))
    }

    /// [`RegistrationLib::replay_refusal`] as a funding refusal.
    async fn replay_permit(&self) -> Result<(), FundError> {
        self.replay_refusal()
            .await
            .map_or(Ok(()), |e| Err(FundError::Refused(e)))
    }

    pub(crate) async fn fund_capped(
        &self,
        funding_type: platform_wallet::AssetLockFundingType,
        duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        use super::shielded_pool::MAX_LOCK_INPUTS;
        let signer = permit
            .funding_signer()
            .map_err(|e| FundError::Refused(e.into()))?
            .with_input_cap(MAX_LOCK_INPUTS);
        let funded = self
            .build_lock(funding_type, duffs, 0, &signer, Some(permit))
            .await;
        if signer.capped() {
            return Err(FundError::TooManyInputs {
                max: MAX_LOCK_INPUTS as u64,
            });
        }
        funded
    }

    pub(crate) async fn fund_lock_with(
        &self,
        funding_type: platform_wallet::AssetLockFundingType,
        duffs: u64,
        identity_index: u32,
        signer: &super::signers::CountingFundingSigner,
    ) -> Result<OutPoint, FundError> {
        self.build_lock(funding_type, duffs, identity_index, signer, None)
            .await
    }

    async fn build_lock(
        &self,
        funding_type: platform_wallet::AssetLockFundingType,
        duffs: u64,
        identity_index: u32,
        signer: &super::signers::CountingFundingSigner,
        amount_permit: Option<&CallPermit>,
    ) -> Result<OutPoint, FundError> {
        self.replay_permit().await?;
        self.wallet
            .asset_locks()
            .create_funded_asset_lock_proof(duffs, 0, funding_type, identity_index, signer)
            .await
            .map(|(_, _, outpoint)| outpoint)
            .map_err(|e| call_error(e, signer, amount_permit))
    }
}

impl RegistrationLib for PwLib {
    /// A restored registration lock Platform proved used
    /// (`restored_locks.rs`) reads `Consumed`: its identity may be one this
    /// wallet never found, and it holds nothing up. One the scan saw
    /// InstantSend-locked is filed so without the proof, as another device's
    /// under way is: it reads `Broadcast`, with nothing to apply yet.
    async fn tracked_locks(&self) -> Vec<LockInfo> {
        use platform_wallet::AssetLockFundingType;
        let locks = self.wallet.asset_locks().list_tracked_locks().await;
        let restored = |l: &platform_wallet::TrackedAssetLock| {
            l.funding_type == AssetLockFundingType::IdentityRegistration
                && lock_status(&l.status).has_proof()
        };
        let least = credit_costs::registration_least(&self.session);
        let used = match locks.iter().any(restored) {
            true => super::restored_locks::used(&self.session, self.wallet_id).await,
            false => HashSet::new(),
        };
        (locks.into_iter())
            .map(|l| {
                let status = match lock_status(&l.status) {
                    _ if restored(&l) && used.contains(&l.out_point) => LockStatus::Consumed,
                    LockStatus::InstantSendLocked if restored(&l) && l.proof.is_none() => {
                        LockStatus::Broadcast
                    }
                    status => status,
                };
                LockInfo {
                    outpoint: l.out_point,
                    registration: l.funding_type == AssetLockFundingType::IdentityRegistration,
                    identity_index: FundingKey::of_tracked(&l).identity_index,
                    account: l.account_index,
                    amount: l.amount,
                    status: match credit_costs::makes_no_identity(&l, least) {
                        true => status.unfit(),
                        false => status,
                    },
                }
            })
            .collect()
    }

    async fn identities(&self) -> Result<Vec<(u32, String)>, PlatformError> {
        let state = crate::wallet_read::info_of(&self.wallet).await?;
        Ok(state
            .identity_manager
            .wallet_managed_identities(&self.wallet_id.0)
            .filter_map(|m| Some((m.identity_index?, b58(&m.identity.id()))))
            .collect())
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        let fence = self.session.coin_fence(self.wallet_id).await?;
        let snapshot = self.session.fenced_coins(&fence).await?;
        Ok(spendable_of(&snapshot))
    }

    async fn fee_bound(&self, duffs: u64) -> Result<LockFee, PlatformError> {
        self.session.lock_fee(self.wallet_id, duffs).await
    }

    async fn replay_refusal(&self) -> Option<PlatformError> {
        match self.session.replay_guard(self.wallet_id, 0).await {
            Err(crate::EngineError::RescanInProgress) => Some(PlatformError::ContextUnavailable),
            Err(crate::EngineError::RescanInterrupted) => Some(PlatformError::RescanInterrupted),
            Err(crate::EngineError::Restored) => Some(PlatformError::Restored),
            Err(e @ crate::EngineError::Storage(_)) => Some(e.into()),
            _ => None,
        }
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        if !wallet_synced(&self.session, self.wallet_id) {
            return Some(RegistrationWait::Sync);
        }
        self.claim_hold()
    }

    fn no_peers(&self) -> bool {
        self.session.hub.tracker().snapshot().connected_peers == 0
    }

    fn network(&self) -> DashNetwork {
        self.session.network().clone()
    }

    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        self.session.feature_enabled(feature)
    }

    fn claim_hold(&self) -> Option<RegistrationWait> {
        // DP3-04: no funding or claim while Platform writes wait for
        // masternode sync (`Enforcing`); SPV caught up is another reading
        // (§3).
        if self.session.trust.writes_wait() {
            return Some(RegistrationWait::Sync);
        }
        match self.session.dashpay_startup(&self.wallet_id) {
            Ok(s) => startup_hold(s.startup),
            Err(_) => Some(RegistrationWait::Sync),
        }
    }

    async fn invitation(
        &self,
        link_id: &str,
    ) -> Result<(InvitationStatus, Option<String>), InvitationError> {
        let (status, identity) = self.session.invitation_claim(link_id.to_owned()).await?;
        Ok((status, identity.as_ref().map(b58)))
    }

    async fn claim_invitation(
        &self,
        link: &str,
        identity_index: u32,
        permit: &CallPermit,
    ) -> Result<String, ClaimError> {
        let Some(parsed) = super::invitation_check::parse(link) else {
            return Err(ClaimError::Invalid);
        };
        // The outpoint the claim spends, to read a "consumed" refusal as
        // this lock's (the library refetches the same transaction).
        let net = self.session.invitation_net().map_err(ClaimError::Failed)?;
        let funding = super::invitation_check::funding(&*net, &parsed).await;
        let outpoint = claim_outpoint(parsed.islock_hex.is_some(), funding)?;
        let identity_signer = (permit.identity_signer(&[identity_index]))
            .map_err(|e| ClaimError::Failed(e.into()))?;
        let keys = identity_signer
            .derive_public_keys(identity_index, &super::keys_policy::registration_specs())
            .await
            .map_err(|e| ClaimError::Failed(e.into()))?;
        let claimed = self
            .wallet
            .identity()
            .claim_invitation(parsed, identity_index, keys.clone(), &identity_signer, None)
            .await;
        match claimed.map_err(|e| claim_refusal(e, &outpoint)) {
            Ok(identity) => Ok(b58(&identity.id())),
            Err(ClaimRefusal::Consumed { seen }) => {
                self.consumed_claim(outpoint, &keys, seen, identity_index)
                    .await
            }
            Err(ClaimRefusal::Error(e)) => Err(e),
        }
    }

    async fn shielded_facts(&self) -> Result<ShieldedFacts, PlatformError> {
        let mut facts = ShieldedFacts {
            platform_enabled: self.session.platform.enabled(),
            ..ShieldedFacts::default()
        };
        if !facts.platform_enabled
            || self.sdk.protocol_version_number() < super::shielded::SHIELDED_ACTIVATION_VERSION
        {
            return Ok(facts);
        }
        if !super::shielded_pool::session_keyset_spends(&self.session) {
            return Err(PlatformError::Unavailable);
        }
        let pool = super::shielded_pool::PwShielded::open(&self.session, self.wallet_id).await?;
        super::shielded_pool::registration_facts(&self.session, self.wallet_id, &pool, &mut facts)
            .await?;
        Ok(facts)
    }

    async fn platform_plan(&self, funding: u64) -> Result<RegisterPlan, CreditsError> {
        if !self.session.platform.enabled() {
            return Err(PlatformError::FeatureOff {
                feature: "platform".into(),
            }
            .into());
        }
        let net = super::platform_moves::SdkMoves {
            sdk: Arc::clone(&self.sdk),
            wallet: Arc::clone(&self.wallet),
        };
        super::registration_platform::register_quote(
            &net,
            &self.session,
            &self.wallet,
            self.wallet_id,
            funding,
        )
        .await
    }

    fn platform_fund<'a>(
        &'a self,
        ask: RegisterAsk,
        lease: Option<&'a Lease>,
        write_plan: PlanWriter<'a>,
    ) -> PlanFund<'a> {
        Box::pin(async move {
            let net = super::platform_moves::SdkMoves {
                sdk: Arc::clone(&self.sdk),
                wallet: Arc::clone(&self.wallet),
            };
            super::platform_moves::register_fund(
                &net,
                &self.session,
                &self.wallet,
                self.wallet_id,
                (ask, lease),
                write_plan,
            )
            .await
        })
    }

    async fn request_inviter(
        &self,
        identity: &str,
        inviter: &str,
        lease: &Lease,
    ) -> Result<(), ContactError> {
        let net = super::requests::SdkRequests(Arc::clone(&self.sdk));
        super::requests::send(
            &net,
            &self.session,
            &self.wallet,
            self.wallet_id,
            (identity.to_owned(), inviter.to_owned(), None),
            super::lease::lease_string(&lease.id()),
            &[super::flows::FlowKind::Registration],
        )
        .await
        .map(drop)
    }

    async fn fallback_address(&self) -> Result<String, PlatformError> {
        let network = self.session.vault.network();
        super::platform_moves::fallback_address(&self.session, &self.wallet, network).await
    }

    async fn shielded_identity_matches_index(
        &self,
        (draft, identity): (i64, &str),
        expected_index: u32,
        lease: Option<&Lease>,
    ) -> Result<bool, PlatformError> {
        super::registration_shielded::identity_matches_index(
            &self.session,
            self.wallet_id,
            &self.sdk,
            (draft, identity),
            expected_index,
            lease,
        )
        .await
        .map(|found| found == IndexMatch::Ours)
    }

    async fn shielded_fund(
        &self,
        ask: ShieldedAsk,
        lease: Option<&Lease>,
    ) -> Result<ShieldedOutcome, PlatformError> {
        let shielded_reg = self
            .session
            .feature_enabled(crate::ExperimentalFeature::ShieldedRegistration);
        let spends = super::shielded_pool::session_keyset_spends(&self.session);
        if ask.identity.is_none() && shielded_reg && lease.is_some() && !spends {
            return Err(PlatformError::Unavailable);
        }
        let pool = super::shielded_pool::PwShielded::open(&self.session, self.wallet_id).await?;
        let net = super::registration_shielded::SdkEvidence(Arc::clone(&self.sdk));
        let version = self.platform_version().await;
        let libs = (&pool, &net, version);
        super::registration_shielded::fund(&self.session, self.wallet_id, libs, ask, lease).await
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        lock_duffs: u64,
    ) -> Result<CallPermit, FundError> {
        let fence = self.fence().await?;
        self.session
            .funding_call_permit(lease, step.clone(), lock_duffs, step, key, fence)
            .await
            .map_err(FundError::Refused)
    }

    async fn fund(
        &self,
        lock_duffs: u64,
        identity_index: u32,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        let registration = platform_wallet::AssetLockFundingType::IdentityRegistration;
        let (session, wallet) = (&self.session, self.wallet_id);
        super::restored_locks::add_keys(session, wallet, registration, identity_index)
            .await
            .map_err(FundError::Refused)?;
        self.fund_lock(registration, lock_duffs, identity_index, permit)
            .await
    }

    async fn wait_proof(&self, outpoint: OutPoint, timeout: Duration) -> Result<(), FundError> {
        let resumed = (self.session)
            .resume_asset_lock_once(Arc::clone(&self.wallet), outpoint, timeout)
            .await
            .map_err(|e| FundError::Failed(e.into()))?;
        let ran = match resumed {
            ResumedOnce::Ran(ran) => ran,
            ResumedOnce::Stopped => return Err(FundError::Failed(PlatformError::Unavailable)),
            ResumedOnce::Held(why) => return Err(FundError::Held(Box::new(why))),
        };
        ran.map_err(|e| match *e {
            // A `Built` lock's re-broadcast that reached no peer: the
            // lock stays tracked; the network is waited for.
            platform_wallet::PlatformWalletError::TransactionBroadcastUnconfirmed(_) => {
                FundError::Failed(PlatformError::Unavailable)
            }
            // Says nothing of the lock's earlier sends.
            e @ platform_wallet::PlatformWalletError::RefusedBeforeDispatch { .. } => {
                FundError::Failed(e.into())
            }
            e => fund_error(e),
        })
    }

    async fn tracked_row(&self, outpoint: OutPoint) -> Option<TrackedRow> {
        (self.wallet.asset_locks().list_tracked_locks().await.iter())
            .find(|l| l.out_point == outpoint)
            .map(TrackedRow::of)
    }

    async fn spv_synced(&self) -> bool {
        self.session.hub.tracker().caught_up()
    }

    async fn find_identity(&self, outpoint: OutPoint) -> Result<Option<String>, PlatformError> {
        use dash_sdk::platform::Fetch;
        let id = identity_for(outpoint);
        let fetched = dpp::identity::Identity::fetch(&self.sdk, id).await?;
        Ok(fetched.map(|i| b58(&i.id())))
    }

    async fn search_identities(&self, gap: u32) -> Result<(), PlatformError> {
        let searched = self.session.search_identities_of(self.wallet_id, gap);
        searched.await.map(|_| ())
    }

    async fn take_index(&self, outpoint: OutPoint, index: u32) -> Result<(), PlatformError> {
        use platform_wallet::AssetLockFundingType;
        let mut info = crate::wallet_read::info_mut_of(&self.wallet).await?;
        if let Some(lock) = info.tracked_asset_locks.get_mut(&outpoint)
            && lock.funding_type == AssetLockFundingType::IdentityRegistration
            && lock_status(&lock.status).has_proof()
        {
            lock.identity_index = index;
        }
        Ok(())
    }

    async fn register_identity(
        &self,
        outpoint: OutPoint,
        identity_index: u32,
        permit: &CallPermit,
    ) -> Result<String, PlatformError> {
        let identity_signer = permit.identity_signer(&[identity_index])?;
        // Uncounted, and no funding release recorded (E0-04 §2a.7): this
        // call builds no lock. The library resumes the tracked one, which
        // `create_identity` passes only with a proof, so nothing is sent,
        // and the funding key signs only the transition's asset lock proof
        // (the credit output's key). The step's status rests on that lock's
        // own signed record, which no signature here can contradict.
        let funding_signer = permit.lease().uncounted_funding_signer()?;
        let keys = identity_signer
            .derive_public_keys(identity_index, &super::keys_policy::registration_specs())
            .await
            .map_err(PlatformError::from)?;
        let seed = permit.lease().call_registration_seed()?;
        #[allow(clippy::result_large_err)]
        let key_seed = move || {
            seed.seed().map_err(|e| match e {
                dw_vault::SignerError::Locked => platform_wallet::PlatformWalletError::WalletLocked,
                e => platform_wallet::PlatformWalletError::InvalidIdentityData(e.to_string()),
            })
        };
        let manager = self.session.manager()?;
        let signers = (&identity_signer, &funding_signer);
        let registered = Box::pin(super::registration_sent::register(
            (&manager, &self.wallet, &self.session.platform.registering),
            (outpoint, identity_index),
            &keys,
            signers,
            &key_seed,
        ));
        // It can wait minutes for a ChainLock, and the session closes meanwhile.
        match self.session.while_open(registered).await? {
            Ok(identity) => Ok(b58(&identity.id())),
            Err(e) => match self.adopt(outpoint, &keys, identity_index).await {
                Some(id) => Ok(id),
                None if super::registration_sent::still_behind(&e) => Err(PlatformError::Timeout),
                None => Err(e.into()),
            },
        }
    }

    async fn register_name(
        &self,
        identity: &str,
        label: &str,
        lease: &Lease,
    ) -> Result<NameOutcome, NameError> {
        let identity = parse_identity(identity)?;
        super::dashpay::DashPay::register_name_for_flow(
            &self.session,
            self.wallet_id,
            identity,
            label,
            lease.clone(),
        )
        .await
    }

    async fn platform_profile(
        &self,
        identity: &str,
    ) -> Result<Option<ProfileRecord>, PlatformError> {
        use dash_sdk::drive::query::{WhereClause, WhereOperator};
        use dash_sdk::platform::{DocumentQuery, FetchMany};
        use dpp::document::{Document, DocumentV0Getters};
        let id = parse_identity(identity)?;
        let query = DocumentQuery::new(dashpay_contract()?, "profile")
            .map_err(|e| PlatformError::Internal {
                detail: format!("the profile query: {e}"),
            })?
            .with_where(WhereClause {
                field: "$ownerId".into(),
                operator: WhereOperator::Equal,
                value: dpp::platform_value::platform_value!(id),
            })
            .with_limit(1);
        let documents = Document::fetch_many(&self.sdk, query).await?;
        let Some(document) = documents.into_values().flatten().next() else {
            return Ok(None);
        };
        let text = |key: &str| {
            document
                .properties()
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Ok(Some(ProfileRecord {
            display_name: text("displayName"),
            public_message: text("publicMessage"),
            avatar_url: text("avatarUrl"),
            ..ProfileRecord::default()
        }))
    }

    async fn create_profile(
        &self,
        identity: &str,
        identity_index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        let id = parse_identity(identity)?;
        let signer = lease.identity_signer(&[identity_index])?;
        // One write of the identity at a time (identity_writes.rs); the
        // spent balance is refreshed once it is released.
        let _refresh = self.session.after_spend(self.wallet_id, id);
        let locks = identity_locks(self.wallet_id, id);
        let _write = locks.write.lock().await;
        self.wallet
            .write_dashpay_profile(&id, profile_update(profile), &signer, true)
            .await?;
        Ok(())
    }

    async fn update_profile(
        &self,
        identity: &str,
        identity_index: u32,
        profile: &ProfileRecord,
        lease: &Lease,
    ) -> Result<(), PlatformError> {
        let id = parse_identity(identity)?;
        let signer = lease.identity_signer(&[identity_index])?;
        // One write of the identity at a time (identity_writes.rs); the
        // spent balance is refreshed once it is released.
        let _refresh = self.session.after_spend(self.wallet_id, id);
        let locks = identity_locks(self.wallet_id, id);
        let _write = locks.write.lock().await;
        self.wallet
            .write_dashpay_profile(&id, profile_update(profile), &signer, false)
            .await?;
        Ok(())
    }

    async fn name_lookup(&self, check: &UsernameCheck) -> Result<Lookup, PlatformError> {
        names::lookup(&self.sdk, check).await
    }

    fn contact_request_credits(&self) -> u64 {
        self.session.contact_request_credits()
    }

    async fn name_credits(&self, label: &str) -> Result<u64, NameError> {
        super::dashpay::DashPay::name_credits_for_flow(Arc::clone(&self.sdk), label).await
    }

    async fn platform_version(&self) -> &'static PlatformVersion {
        super::protocol::refreshed(&self.sdk).await;
        self.sdk.version()
    }

    async fn credit_balance(&self, identity: &str) -> Result<Option<u64>, PlatformError> {
        use dash_sdk::platform::Fetch;
        use dash_sdk::query_types::IdentityBalance;
        let id = parse_identity(identity)?;
        Ok(IdentityBalance::fetch(&self.sdk, id).await?)
    }
}

impl NetworkSession {
    /// The blocks still to scan for the chain, or for the loaded wallet that is
    /// furthest behind it. `None` until the headers are synced. Measured
    /// against the chain, as a wallet just imported is its own target until
    /// dash-spv has noticed it (`WalletState::scan_target`).
    pub fn blocks_to_scan(&self) -> Option<u32> {
        let sync = self.sync_snapshot().ok()?;
        let of = |phase| sync.phases.iter().find(move |p| p.phase == phase);
        of(SyncPhase::Headers).filter(|p| sync.running && p.done)?;
        let filters = of(SyncPhase::Filters)?;
        let states = self.wallet_load_states().ok()?;
        let loaded = states.iter().filter(|w| w.loaded);
        // One whose state is not read yet has everything before it.
        let scanned =
            loaded.map(|w| (self.hub.wallet_state(&w.wallet_id)).map_or(0, |s| s.synced_height));
        Some(furthest_behind(
            filters.target_height?,
            filters.current_height?,
            scanned,
        ))
    }
}

/// How far the chain's scan, at `current`, or a wallet's of `scanned` is below
/// `target`.
fn furthest_behind(target: u32, current: u32, scanned: impl Iterator<Item = u32>) -> u32 {
    target.saturating_sub(scanned.fold(current, u32::min))
}

/// SPV and `wallet`'s scan have caught up, as the session's hub saw them
/// (a replay; `fence` reads it live, 0.1.x-bal §1).
pub(crate) fn wallet_synced(session: &NetworkSession, wallet: WalletId) -> bool {
    let synced = (session.hub.tracker.lock())
        .unwrap_or_else(PoisonError::into_inner)
        .caught_up();
    let state = session.hub.wallet_state(&wallet);
    synced && !state.is_some_and(|s| s.synced_height < s.scan_target)
}

#[cfg(test)]
mod flows_tests {
    use super::*;

    #[test]
    fn a_wallet_just_imported_is_behind_though_the_chain_is_caught_up() {
        let behind =
            |wallets: &[u32]| furthest_behind(2_580_000, 2_580_000, wallets.iter().copied());
        assert_eq!(behind(&[]), 0);
        assert_eq!(behind(&[2_580_000]), 0);
        assert_eq!(behind(&[2_580_000, 900_000]), 1_680_000);
        assert_eq!(
            furthest_behind(2_580_000, 100, [2_580_000].into_iter()),
            2_579_900
        );
    }

    const KEY: (WalletId, i64) = (WalletId([3; 32]), 1);

    fn hold(flows: &Arc<Flows>) -> Option<Claim> {
        flows.admit(KEY, Kind::Run).map(|(claim, _)| claim)
    }

    fn take(flows: &Arc<Flows>) -> Option<Claim> {
        flows.admit(KEY, Kind::Decide).map(|(claim, _)| claim)
    }

    #[tokio::test]
    async fn a_panicking_registration_job_fails_without_stopping_the_actor() {
        let flows = Flows::default();
        let error = flows.act(KEY.0, || panic!("test job")).await.unwrap_err();
        assert!(
            matches!(error, PlatformError::Internal { detail } if detail == "the registration job failed")
        );
        assert_eq!(flows.act(KEY.0, || 42).await.unwrap(), 42);
    }

    /// A decision takes the flow from a run between its calls: the run's
    /// calls are refused from then on, whatever the decision ends with. A
    /// call running refuses a decision.
    #[test]
    fn a_decision_takes_the_flow_between_calls() {
        let flows = Arc::new(Flows::default());
        let run = hold(&flows).unwrap();
        let call = flows.enter_call(&run).ok().unwrap();
        assert!(take(&flows).is_none(), "a call runs");
        drop(call);
        let decision = take(&flows).unwrap();
        assert!(!flows.get(KEY).running());
        assert_eq!(flows.enter_call(&run).err(), Some(Step::Stop));
        drop(decision);
        assert_eq!(flows.enter_call(&run).err(), Some(Step::Stop));
        // The taken run's end does not release the next holder.
        let next = hold(&flows).unwrap();
        drop(run);
        assert!(flows.get(KEY).running());
        assert!(flows.enter_call(&next).is_ok());
    }

    /// Sol r1 R1-02: a second discard cannot decide while the first does,
    /// so the first one's end cannot let a call start under the second.
    #[test]
    fn two_discard_guards_keep_calls_excluded() {
        let flows = Arc::new(Flows::default());
        let run = hold(&flows).unwrap();
        let first = take(&flows).unwrap();
        assert!(take(&flows).is_none(), "one decision at a time");
        drop(first);
        assert_eq!(
            flows.enter_call(&run).err(),
            Some(Step::Stop),
            "a call entered after a discard decided"
        );
    }

    /// Sol r1 R1-08: a claim of a forgotten flow (its wallet closed) that
    /// ends after the flow was claimed again leaves the new claim alone.
    #[tokio::test]
    async fn a_retired_claim_cannot_clear_a_reopened_flow() {
        let flows = Arc::new(Flows::default());
        let retired = hold(&flows).unwrap();
        flows.forget_wallet(KEY.0);
        flows.act(KEY.0, || ()).await.unwrap();
        let reopened = hold(&flows).unwrap();
        drop(retired);
        assert!(flows.get(KEY).running(), "the reopened run was cleared");
        assert!(hold(&flows).is_none(), "a second driver was admitted");
        assert!(flows.enter_call(&reopened).is_ok());
    }

    /// DEC-173: a claim sent before an unload but run after it is
    /// forgotten with the wallet's flows, so the wallet loaded again admits
    /// its own claim.
    #[tokio::test]
    async fn a_claim_sent_before_an_unload_is_forgotten_with_it() {
        let flows = Arc::new(Flows::default());
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        flows
            .send(
                KEY.0,
                Box::new(move || {
                    let _ = wait.recv();
                }),
            )
            .unwrap();
        let early = {
            let flows = Arc::clone(&flows);
            tokio::spawn(async move {
                let job = Arc::clone(&flows);
                flows.act(KEY.0, move || hold(&job)).await.unwrap()
            })
        };
        // The current-thread runtime polls the early claim, which queues
        // it behind the gate, before the unload's job.
        tokio::task::yield_now().await;
        flows.forget_wallet(KEY.0);
        let job = Arc::clone(&flows);
        let reopened = flows.act(KEY.0, move || hold(&job));
        gate.send(()).unwrap();
        let early = early.await.unwrap();
        let reopened = reopened.await.unwrap();
        assert!(early.is_some(), "the early claim ran before the unload");
        let reopened = reopened.expect("the reloaded wallet admits its claim");
        assert!(flows.enter_call(&reopened).is_ok());
        assert_eq!(
            flows.enter_call(early.as_ref().unwrap()).err(),
            Some(Step::Stop)
        );
    }

    #[tokio::test]
    async fn actor_startup_failure_allows_the_next_job() {
        let flows = Flows::default();
        flows.fail_actor_spawn.store(true, Ordering::Relaxed);
        let ran = Arc::new(AtomicU64::new(0));
        let first = Arc::clone(&ran);
        let err = flows
            .act(KEY.0, move || first.fetch_add(1, Ordering::SeqCst))
            .await
            .unwrap_err();
        assert!(
            matches!(err, PlatformError::Internal { detail } if detail.contains("could not start"))
        );
        assert_eq!(ran.load(Ordering::SeqCst), 0);

        let second = Arc::clone(&ran);
        assert_eq!(
            flows
                .act(KEY.0, move || second.fetch_add(1, Ordering::SeqCst))
                .await
                .unwrap(),
            0
        );
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn blocking_actor_startup_failure_allows_the_next_job() {
        let flows = Flows::default();
        flows.fail_actor_spawn.store(true, Ordering::Relaxed);
        assert_eq!(
            flows.act_blocking(KEY.0, || panic!("job should not run")),
            None::<()>
        );
        assert_eq!(flows.act_blocking(KEY.0, || 42), Some(42));
    }

    #[tokio::test]
    async fn a_disconnected_actor_allows_the_next_job() {
        let flows = Flows::default();
        let (sender, receiver) = std::sync::mpsc::channel();
        drop(receiver);
        flows.actors.lock().unwrap().insert(KEY.0, sender);

        let err = flows
            .act::<()>(KEY.0, || panic!("job should not run"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, PlatformError::Internal { detail } if detail == "could not deliver the registration job")
        );
        assert_eq!(flows.act(KEY.0, || 42).await.unwrap(), 42);
    }

    #[test]
    fn unloading_a_wallet_clears_its_flow_when_the_actor_disconnected() {
        let flows = Arc::new(Flows::default());
        let _run = hold(&flows).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        drop(receiver);
        flows.actors.lock().unwrap().insert(KEY.0, sender);

        flows.forget_wallet(KEY.0);

        assert!(!flows.get(KEY).running());
        assert!(!flows.actors.lock().unwrap().contains_key(&KEY.0));
    }
}
