//! Mode B's derived funding statuses (E0-04 §2a.5, H15) and its funding
//! gate (§2a.3).
//!
//! Without the platform PR a funding call has no registered journal entry,
//! so its status is derived from three sources:
//! - the library's tracked asset-lock rows ([`TrackedLocks`]), matched to a
//!   funding step by its marker's funding key and by the draft's own key,
//!   which `app.sqlite` keeps (so a lost journal still finds the row);
//! - the step's marker and the resolution written with it (the fence's
//!   [`CallStepInfo`]), with Repair's self-spends;
//! - how each call ended (its `Sent` bundle or its `NotSent` row).
//!
//! **Where it runs.** The rows are read outside J ([`LeaseTable::refresh_funding`])
//! and kept per wallet in J as a snapshot; every derivation is a pure
//! function ([`derive_funding`]) over that snapshot and the fence, so it
//! runs in any J step without I/O. It runs:
//! - at load: the session refreshes every loaded wallet once the journal is
//!   loaded, and `dispatch_status` refreshes a wallet it has no snapshot of;
//! - on every tracked-rows change: the changeset tap (E0-06) sees each
//!   `asset_locks` changeset once the persister accepted it, and requests a
//!   refresh. The tap is the cheapest reliable hook: every row write goes
//!   through `queue_asset_lock_changeset`, so through the tap, and the
//!   pump would only see them debounced and coalesced with other domains.
//!   The tap runs inside the library's store call, so the refresh is
//!   spawned, never awaited there;
//! - on a Core changeset of a wallet with one of Repair's self-spends not
//!   yet seen ChainLocked (the tap again), so the self-spend's ChainLock
//!   (§2a.5 row 1) is read when the wallet records it;
//! - at each funding call's end (in its permit's J step, then a refresh for
//!   the row the call may have left), at its permit's J step, and when a
//!   call step's `NotSent` row lands.
//!
//! Refreshes are serialized (one async mutex per table), so a slower read
//! never overwrites a newer snapshot, and a read that its wallet's removal
//! overtook is dropped. The last derived status of each funding step is
//! cached; a move to `Sent` or `NotSent` from an earlier derivation emits
//! `EngineEvent::DispatchResolved` (after J, through the table's effects).
//! A step's first derivation is its baseline and emits nothing (otherwise
//! every load would emit for every finished funding), unless its status
//! was reported before the wallet's first snapshot (`MaybeSent`, when
//! `dispatch_status` could not read the rows): that answer is the
//! baseline, so the first snapshot's resolution emits.
//!
//! The statuses read are as fresh as the last snapshot: `dispatch_status`
//! and [`LeaseTable::funding_status`] read the cached one (a changeset's
//! refresh is spawned, so a read right after it may precede it). A gate
//! that decides on them refreshes first, as [`NetworkSession::funding_call_permit`]
//! does.
//!
//! **Rows of earlier fundings.** The funding key (type, identity index,
//! account) is not unique per step: every top-up of an identity carries
//! the same one, and a `Consumed` row stays. A top-up's step (its marker
//! under an `IdentityTopUp` key) therefore matches only its own signed
//! locks ([`own_row`]; DP1-06, as §2a.6 foresaw), and so does a shield's
//! (0.1 E1: every shield funds under the one `AssetLockShieldedAddressTopUp`
//! key of account 0) and a Platform address fund's (0.2 X1b: every one
//! under the one `AssetLockAddressTopUp` key of account 0): every lock a call of it
//! signed has its durable record before it can be stored or sent (§2a.7),
//! so they are all of its rows, across restarts too. Any other step matches by
//! its draft's own key and its marker's: the J step that marks it records
//! the rows its marker's key matches then as foreign to it: they precede
//! its call, so they are not its lock (the gate admitted the step, so none
//! of them read as its own). That holds in its process; after a restart
//! such rows count again, so a marked step whose key an earlier funding
//! shares reads `Sent` or `WillBeSent` (fail closed: never `None` or
//! `NotSent`). A row matching the draft's own key is never foreign, so a
//! lost journal still finds the draft's row. A step's `NotSent` row drops
//! its funding key with its marker, so later rows match it only by the
//! draft's key.
//!
//! **Unattributed rows** (review H-1). The pin's reconstruction re-adds a
//! lost row at identity index 0 for every singleton funding family
//! ([`index_trusted`]), so such a row may be the lock of a step at any
//! index. The real source re-keys a registration row by the identity its
//! outpoint created when that identity is one of the wallet's
//! ([`attributed_row`]); a row whose index stays untrusted is
//! *unattributed*. A step it does not match by key (the marker's or the
//! draft's) still reads its matching rows as before, but while an
//! unattributed row of the step's funding type stands, the self-spend's
//! row (§2a.5 row 1) does not apply: the row may be the step's lock, on
//! the chain whatever the self-spend did. The step reads `MaybeSent`, and
//! Repair refuses it ([`StuckFundingRefusal::UnattributedLock`]). Fail
//! closed: such a step waits for the row's attribution.
//!
//! A registration step with no standing marker of its own (none, or one a
//! `NotSent` row superseded) reads `MaybeSent`, not `None` or `NotSent`,
//! while an unattributed `IdentityRegistration` row of its account stands
//! that it does not match by key ([`markerless_unattributed_row`]): after a
//! lost or rolled-back journal, that row may be the lock of the step's own
//! call, whose marker is gone. So the funding gate refuses a second funding
//! of it ([`FundingBlock::Step`]). Such a row is never attributed to another
//! step's standing marker instead: a rolled-back journal can keep one
//! draft's marker and lose another's. Liveness: a new registration waits
//! until the row is attributed: the identity it created is adopted, which
//! re-keys it, or the registration that holds the lock creates from it, which
//! tracks it at that registration's index first, whether or not the create
//! then succeeds (`RegistrationLib::take_index`; a draft the lock matches is
//! offered it before a new one). A step whose own marker stands keeps reading
//! `MaybeSent` either way.
//!
//! **The funding gate** (§2a.3, in the J step that would take a funding
//! call's permit): the wallet's rows must be known; the step must have no
//! standing marker and read `None` or `NotSent` (retry only on `NotSent`,
//! §16.6, so a possibly-sent funding blocks a second build of its step:
//! the withheld-T1 trace, and a markerless registration step while an
//! unattributed row may be its lock); and no tracked `Built` or `Broadcast` row of the
//! wallet may stand that the catch-up has not resumed this session
//! ([`LeaseTable::note_resumed`]), or the library's coin selection could
//! pick its inputs (F7). A row whose lock Platform's proved state showed
//! used up ([`TrackedLocks::consumed`]: a restore's lock, read back from
//! the chain before its ChainLock) does not block: it is final on Core,
//! nothing is left to send and its inputs are spent.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};

use async_trait::async_trait;
use dashcore::blockdata::script::Instruction;
use dashcore::sighash::SighashCache;
use dashcore::{OutPoint, PublicKey, ScriptBuf, Transaction, Txid};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
use dpp::prelude::Identifier;
use platform_wallet::{AssetLockFundingType, AssetLockStatus, TrackedAssetLock};
use secp256k1::{Message, ecdsa};

use super::call::{CallPermit, CallStep, FundingKey, FundingQuote};
use super::fence::{CallStepInfo, CallStepStatus, JournalState};
use super::resume::{Resumed, Resumer};
use super::table::{Effects, Entry, Inner, LeaseTable};
use super::{ArtifactId, FlowOutcome, Lease, LeaseError};
use crate::platform::credit_costs;
use crate::platform::errors::{CreditsError, PlatformError};
use crate::platform::flows::{DispatchResolution, DispatchState, is_funding_step};
use crate::platform::{own_address_end, registration_look};
use crate::{CoinFence, NetworkSession, WalletId};

/// A tracked row's status (platform-wallet `AssetLockStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackedStatus {
    Built,
    Broadcast,
    InstantSendLocked,
    ChainLocked,
    Consumed,
    RecoveredFromChain,
}

impl From<&AssetLockStatus> for TrackedStatus {
    fn from(s: &AssetLockStatus) -> Self {
        // Exhaustive: a new library status fails to build until it is read.
        match s {
            AssetLockStatus::Built => Self::Built,
            AssetLockStatus::Broadcast => Self::Broadcast,
            AssetLockStatus::InstantSendLocked => Self::InstantSendLocked,
            AssetLockStatus::ChainLocked => Self::ChainLocked,
            AssetLockStatus::Consumed => Self::Consumed,
            AssetLockStatus::RecoveredFromChain => Self::RecoveredFromChain,
            // Only the library's own wallet drain writes it: the lock is out and spent.
            AssetLockStatus::DrainCompleted => Self::Consumed,
            // Spent too: Platform credited the lock back to this wallet.
            AssetLockStatus::Refunded => Self::Consumed,
        }
    }
}

impl TrackedStatus {
    /// The wallet has seen the lock reach a proof, or adopted it from the
    /// chain: it is out (§2a.5 row 2).
    fn proved(self) -> bool {
        matches!(
            self,
            Self::InstantSendLocked | Self::ChainLocked | Self::Consumed | Self::RecoveredFromChain
        )
    }

    /// Signed, and resent by the catch-up and the deferred resume (§2a.5
    /// row 3); its inputs may still be selectable (F7).
    pub(crate) fn pending(self) -> bool {
        matches!(self, Self::Built | Self::Broadcast)
    }
}

/// One tracked asset-lock row, as the derivation reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedRow {
    pub txid: Txid,
    pub key: FundingKey,
    pub status: TrackedStatus,
    /// The lock transaction's inputs.
    pub inputs: Vec<OutPoint>,
    /// The key's identity index names the identity the lock funds
    /// ([`index_trusted`], [`attributed_row`]). A row that is not is
    /// *unattributed*: it may be the lock of any step of its funding type
    /// (the module doc's "Unattributed rows").
    pub trusted: bool,
    /// A pending row's verified input sighashes ([`StoredLock`]): the
    /// resume pass sends no lock a funding call of this process signed
    /// before its record is durable (§2a.7, [`unrecorded_signer`]).
    /// `None` for any other row.
    pub sighashes: Option<Vec<[u8; 32]>>,
}

impl TrackedRow {
    pub fn of(lock: &TrackedAssetLock) -> Self {
        let key = FundingKey::of_tracked(lock);
        let status = TrackedStatus::from(&lock.status);
        Self {
            txid: lock.out_point.txid,
            key,
            status,
            inputs: lock
                .transaction
                .input
                .iter()
                .map(|i| i.previous_output)
                .collect(),
            trusted: index_trusted(&key, status),
            sighashes: status
                .pending()
                .then(|| signed_sighashes(&lock.transaction))
                .flatten(),
        }
    }
}

/// An asset lock a changeset is about to store, as the provenance check
/// reads it (§2a.6, [`LeaseTable::record_signed_locks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredLock {
    pub(crate) txid: Txid,
    pub(crate) inputs: Vec<OutPoint>,
    /// Each input's `SIGHASH_ALL` sighash, recomputed from the transaction,
    /// that the input's signature validly signs; `None` when an input
    /// carries no such signature: no call can then be shown to have signed
    /// the lock.
    pub(crate) sighashes: Option<Vec<[u8; 32]>>,
    /// Its row is `Built`: only the library's builder stores one, before
    /// its send (§2a.7).
    pub(crate) built: bool,
}

impl StoredLock {
    /// `tx`, its row read as not `Built`.
    pub(crate) fn of(tx: &Transaction) -> Self {
        Self {
            txid: tx.txid(),
            inputs: tx.input.iter().map(|i| i.previous_output).collect(),
            sighashes: signed_sighashes(tx),
            built: false,
        }
    }
}

/// Per input of `tx`, the sighash its P2PKH scriptSig (`<DER signature +
/// SIGHASH_ALL> <public key>`, what key-wallet's builder assembles) signs:
/// the legacy `SIGHASH_ALL` sighash of the input over the P2PKH script of
/// that key, checked against the signature. `None` when any input's
/// scriptSig is anything else, or its signature does not verify.
fn signed_sighashes(tx: &Transaction) -> Option<Vec<[u8; 32]>> {
    let cache = SighashCache::new(tx);
    tx.input
        .iter()
        .enumerate()
        .map(|(n, input)| {
            let mut pushes = input.script_sig.instructions();
            let (
                Some(Ok(Instruction::PushBytes(sig))),
                Some(Ok(Instruction::PushBytes(key))),
                None,
            ) = (pushes.next(), pushes.next(), pushes.next())
            else {
                return None;
            };
            let (&hash_type, der) = sig.as_bytes().split_last()?;
            if hash_type != SIGHASH_ALL {
                return None;
            }
            let mut signature = ecdsa::Signature::from_der(der).ok()?;
            signature.normalize_s();
            let key = PublicKey::from_slice(key.as_bytes()).ok()?;
            let script = ScriptBuf::new_p2pkh(&key.pubkey_hash());
            let sighash = cache
                .legacy_signature_hash(n, &script, u32::from(SIGHASH_ALL))
                .ok()?
                .to_byte_array();
            ecdsa::verify(&signature, Message::from_digest(sighash), &key.inner.into()).ok()?;
            Some(sighash)
        })
        .collect()
}

/// `SIGHASH_ALL`, the hash type key-wallet's builder signs with.
const SIGHASH_ALL: u8 = 0x01;

/// An asset lock a call of a funding step signed (§2a.6): the step's own
/// lock, exactly. Recorded against the step's marker, durably when the
/// journal took it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignedLock {
    pub(crate) txid: Txid,
    pub(crate) inputs: Vec<OutPoint>,
    /// Its `signed_lock` row landed (or was loaded).
    pub(crate) durable: bool,
    /// Its place among the wallets' signed locks: a later one's is higher.
    pub(crate) seq: u64,
    /// When it was signed (UNIX seconds).
    pub(crate) at: u64,
}

/// A payment of the Dash wallet to a Shielded address: its funding step and
/// the lock that step signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShieldPaymentLock {
    pub(crate) step: String,
    pub(crate) txid: Txid,
    /// [`SignedLock::seq`].
    pub(crate) seq: u64,
    /// [`SignedLock::at`].
    pub(crate) at: u64,
}

/// One of Repair's self-spends of a funding step, standing against its
/// marker (§2a.6, review P2b r3 R3-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfSpend {
    pub txid: [u8; 32],
    /// Each signed lock of the step it was checked to spend an input of,
    /// with that input, when it was recorded; `None` for one recorded
    /// before the journal kept this (schema 5): a legacy self-spend, which
    /// an engine that did not require a signed lock may have admitted.
    pub conflicts: Option<Vec<(Txid, OutPoint)>>,
}

impl SelfSpend {
    /// Whether this self-spend, once ChainLocked, shows the step's lock can
    /// no longer confirm: its record names at least one signed lock, and
    /// every signed lock of the step (`signed`) with one of that lock's
    /// inputs. A legacy self-spend, or one recorded with no signed lock,
    /// never does, whatever a later scan finds (review P2b r3 R3-01, r4
    /// R4-01): the step derives as if it were absent. A lock its record
    /// names that this process no longer knows (a signed lock whose write
    /// failed, before a restart) was the step's own all the same: at most
    /// one call of a step signs, as no call starts under its standing
    /// marker (`check_funding`), and that call builds one lock.
    fn shows_conflict(&self, signed: &[SignedLock]) -> bool {
        let Some(conflicts) = self.conflicts.as_deref() else {
            return false;
        };
        !conflicts.is_empty()
            && signed.iter().all(|l| {
                conflicts
                    .iter()
                    .any(|(lock, input)| *lock == l.txid && l.inputs.contains(input))
            })
    }
}

/// Whether a tracked row's identity index can be trusted as it stands
/// (review H-1). At the pin, `reconstruction.rs` re-adds a row the wallet
/// lost (a sweep's `remove_tracked_asset_locks_for_swept`, a restore) from
/// the chain, with status `RecoveredFromChain`, `InstantSendLocked` or
/// `Broadcast`, and `funding_family` gives every singleton family
/// (registration, unbound top-up, invitation, both address top-ups)
/// identity index 0 (a registration's reads 0, [`FundingKey::of_tracked`]):
/// the funding account does not encode it. A bound
/// top-up's account is the identity's registration index, so its index is
/// exact. Trusted, then: a `Built` row (only the live pipeline builds), a
/// non-zero index, or an `IdentityTopUp` row.
pub(crate) fn index_trusted(key: &FundingKey, status: TrackedStatus) -> bool {
    status == TrackedStatus::Built
        || key.identity_index != 0
        || key.funding_type == AssetLockFundingType::IdentityTopUp
}

/// The identity an asset lock of `out_point` creates: Platform's id for a
/// proof of it (rs-dpp `create_identifier`, the same for both proof kinds;
/// DP1-02's derivation).
pub(crate) fn identity_for(out_point: OutPoint) -> Identifier {
    ChainAssetLockProof::new(0, out_point.into()).create_identifier()
}

/// `lock`'s row, re-keyed by the identity it created (review H-1): an
/// untrusted registration row whose outpoint's identity
/// ([`identity_for`]) is one of the wallet's (`identities`: their ids and
/// identity indices) takes that identity's index, and is trusted.
pub(crate) fn attributed_row(
    lock: &TrackedAssetLock,
    identities: &HashMap<Identifier, u32>,
) -> TrackedRow {
    let mut row = TrackedRow::of(lock);
    if !row.trusted
        && row.key.funding_type == AssetLockFundingType::IdentityRegistration
        && let Some(&index) = identities.get(&identity_for(lock.out_point))
    {
        row.key.identity_index = index;
        row.trusted = true;
    }
    row
}

/// A draft's own funding key (§2a.5, review Opus r3 F-2), from
/// `app.sqlite`: the draft's type and identity index, at the account
/// DP1-02 funds every registration from (0; its draft stores none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftKey {
    /// The draft's funding step, `registration/<draft>/funding`.
    pub step: String,
    pub key: FundingKey,
}

impl DraftKey {
    /// A `dp_registration` row's key: an identity registration at its
    /// identity index.
    pub fn registration(draft: i64, identity_index: u32) -> Self {
        Self {
            step: format!("registration/{draft}/funding"),
            key: FundingKey {
                funding_type: AssetLockFundingType::IdentityRegistration,
                identity_index,
                account: 0,
            },
        }
    }

    fn matches(&self, key: &FundingKey) -> bool {
        self.key == *key
    }
}

/// Where Mode B reads its evidence (§2a.5): platform-wallet's tracked rows,
/// the drafts' own keys and the ChainLock of Repair's self-spends. The real
/// one is [`SessionTracked`]; tests use a fake.
#[async_trait]
pub(crate) trait TrackedLocks: Send + Sync + 'static {
    /// The wallet's tracked rows; `None` when the wallet is not loaded.
    async fn rows(&self, wallet: WalletId) -> Option<Vec<TrackedRow>>;
    /// The wallet's drafts' funding keys; `None` when they cannot be read
    /// (the snapshot is then not replaced: a missed draft key could read
    /// `None` for a funded draft).
    async fn drafts(&self, wallet: WalletId) -> Option<Vec<DraftKey>>;
    /// Whether the wallet holds `txid` (display order, as the journal keeps
    /// it) ChainLocked.
    async fn chain_locked(&self, wallet: WalletId, txid: &[u8; 32]) -> bool;
    /// The lock transactions of `wallet` with an output Platform's proved
    /// state showed used up (an unfinished-lock kind's `Mark::Used`): final
    /// on Core, so nothing is left to send and their inputs are spent.
    /// Empty when the records cannot be read, so the rows keep blocking.
    async fn consumed(&self, _wallet: WalletId) -> HashSet<Txid> {
        HashSet::new()
    }
    /// Whether the wallet's store holds a row of lock `txid` on disk,
    /// whatever its status; `None` when it cannot be read.
    async fn stored(&self, _wallet: WalletId, _txid: Txid) -> Option<bool> {
        None
    }
}

/// What the derivation knows of one wallet, read outside J.
#[derive(Debug, Default, Clone)]
pub(crate) struct Snapshot {
    pub(crate) rows: Vec<TrackedRow>,
    pub(crate) drafts: Vec<DraftKey>,
    /// Repair's self-spends (display order) found ChainLocked.
    pub(crate) locked_spends: HashSet<[u8; 32]>,
    /// [`TrackedLocks::consumed`].
    pub(crate) consumed: HashSet<Txid>,
}

/// Mode B's state in J.
#[derive(Debug, Default)]
pub(crate) struct ModeB {
    snapshots: HashMap<WalletId, Snapshot>,
    /// The last derived status of each funding step.
    derived: HashMap<(WalletId, String), Option<DispatchState>>,
    /// Tracked `Built`/`Broadcast` rows the catch-up resumed this session.
    resumed: HashSet<(WalletId, Txid)>,
    /// Per marked step, the rows its marker's key matched when it was
    /// marked in this process: earlier fundings', never its own.
    foreign: HashMap<(WalletId, String), HashSet<Txid>>,
    /// Per wallet, bumped by its removal: a refresh of it read before is
    /// dropped. Per wallet (review L-5), so one wallet's removal drops no
    /// other wallet's refresh; kept after the removal, so a read of the
    /// removed wallet still finds its epoch moved.
    epochs: HashMap<WalletId, u64>,
    /// The catch-up's resume passes (H6 part 2).
    pub(super) passes: super::resume::Passes,
}

impl ModeB {
    /// A removed wallet's rows and statuses.
    pub(super) fn forget(&mut self, wallet: &WalletId) {
        self.snapshots.remove(wallet);
        self.derived.retain(|(w, _), _| w != wallet);
        self.foreign.retain(|(w, _), _| w != wallet);
        self.wallet_closed(wallet);
        *self.epochs.entry(*wallet).or_default() += 1;
    }

    /// `wallet`'s removal epoch.
    fn epoch(&self, wallet: &WalletId) -> u64 {
        self.epochs.get(wallet).copied().unwrap_or_default()
    }

    /// Tracked row `txid` of `wallet` was resumed this session.
    pub(super) fn note_resumed(&mut self, wallet: WalletId, txid: Txid) {
        self.resumed.insert((wallet, txid));
    }

    /// A closed wallet (§8.6): its pass ends and its rows count as not
    /// resumed, until the pass that runs when it is opened again.
    pub(super) fn wallet_closed(&mut self, wallet: &WalletId) {
        self.resumed.retain(|(w, _)| w != wallet);
        self.passes.end(wallet);
    }
}

/// Why a funding call does not start (§2a.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FundingBlock {
    /// The wallet's tracked rows were never read this session.
    RowsUnknown,
    /// A tracked `Built` or `Broadcast` row the catch-up has not resumed
    /// and Platform has not proved used up: its lock will be sent, and its
    /// inputs may still be selectable.
    Row(ArtifactId),
    /// The step's own funding has committed: a marker stands, or its status
    /// is not `None`/`NotSent`. A new funding needs a new step.
    Step(Option<DispatchState>),
    /// Repair resolved the step (its tombstone, DP1-02 PA-3): it reads
    /// `NotSent` for good and is never called again (E0-04 H12). A new
    /// funding needs a new step.
    StepCancelled,
}

/// A registration funding step as DP1-02 reads it
/// ([`LeaseTable::registration_funding_steps`], PA-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FundingStepView {
    /// The draft it funds: `registration/<draft>/funding`.
    pub(crate) draft: i64,
    /// The funding key its marker carries.
    pub(crate) key: FundingKey,
    /// Its status ([`LeaseTable::funding_status`]).
    pub(crate) status: Option<DispatchState>,
    /// The locks its call signed that may be on the wire (one at most:
    /// O-1).
    pub(crate) signed: Vec<Txid>,
    /// The locks its call signed that Repair's ChainLocked self-spend made
    /// unsendable: the step is resolved (its tombstone, PA-3) and never
    /// called again, so they stay dead.
    pub(crate) dead: Vec<Txid>,
    /// Its marker carries the durable-record guarantee (§2a.7, OD-02).
    pub(crate) durable_record: bool,
    /// A signed lock's record is being written: the library's store of it
    /// waits, and its send follows only once the record is durable.
    pub(crate) recording: bool,
    /// When a call under its standing marker was about to release its
    /// first funding signature: its `funding_release` row's `at` (UNIX
    /// seconds), read with the rest of this view (DP1-02's DEC-197 and
    /// DEC-198 am.1). `None`: no signature was released under it.
    pub(crate) released_at: Option<u64>,
}

/// The dispatch journal is not read (not loaded, unopenable, a newer
/// schema): which steps are claimed is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FundingStepsUnavailable;

/// §2a.5's table for one funding step, first matching row wins:
/// - `status`: the step's journal state (its marker and resolution);
/// - `rows`: the statuses of the tracked rows matching the step (by the
///   marker's key or the draft's own); `None` when the wallet's rows are
///   unknown, which never reads `None` or `NotSent`;
/// - `self_spend_locked`: one of Repair's self-spends answering the step's
///   marker is ChainLocked and shows the conflict (its record covers every
///   signed lock of the step: [`SelfSpend`], reviews P2b r3 R3-01, r4
///   R4-01);
/// - `unattributed`: an unattributed row that may be the step's lock
///   stands (module doc): the self-spend's row, a definite resolution and
///   "never started" then read `MaybeSent`, not `NotSent` or `None`.
///
/// A call that returned Ok (`status` `Sent`) and a row with a proof come
/// first: the lock reached a proof, so a ChainLocked self-spend cannot have
/// consumed its inputs, and §2a.5's first row ("a self-spend of one of the
/// lock's inputs") does not apply. Repair's self-spend spends an input of
/// every tracked `Built` and `Broadcast` row of the step, and only while no other spend of the
/// wallet's coins is short of a ChainLock (`repair.rs`, which refuses
/// otherwise), so once ChainLocked it reads `NotSent` over such a row too.
/// A row that came after the self-spend cannot be the step's lock either:
/// the self-spend shows the conflict with every lock the step's one
/// signing call built ([`SelfSpend`]). A flagged step Repair resolved
/// never gets here: `derive_step` reads it `NotSent` first (DP1-02 C4),
/// since a proved row of it would be one of its dead locks.
pub(crate) fn derive_funding(
    status: CallStepStatus,
    rows: Option<&[TrackedStatus]>,
    self_spend_locked: bool,
    unattributed: bool,
) -> Option<DispatchState> {
    if status == CallStepStatus::Sent || rows.is_some_and(|r| r.iter().any(|s| s.proved())) {
        return Some(DispatchState::Sent);
    }
    let Some(rows) = rows else {
        return Some(DispatchState::MaybeSent);
    };
    if self_spend_locked {
        // An unattributed row may be the step's lock, which the self-spend
        // need not have conflicted with.
        return Some(if unattributed {
            DispatchState::MaybeSent
        } else {
            DispatchState::NotSent
        });
    }
    if rows.iter().any(|s| s.pending()) {
        return Some(DispatchState::WillBeSent);
    }
    match status {
        // An unattributed row may be the lock of a call whose marker a lost
        // or rolled-back journal dropped.
        CallStepStatus::NotSent | CallStepStatus::None if unattributed => {
            Some(DispatchState::MaybeSent)
        }
        // A definite resolution, written with the marker.
        CallStepStatus::NotSent => Some(DispatchState::NotSent),
        // The call never started: no lock was ever registered (§16.6).
        CallStepStatus::None => None,
        CallStepStatus::Marked { .. } | CallStepStatus::Sent => Some(DispatchState::MaybeSent),
    }
}

/// Whether tracked row `r` matches `step`: a top-up's, a shield's or a
/// Platform address fund's (its marker under a [`signed_lock_key`]) by
/// being one of its `signed` locks
/// (module doc); else by the draft's own key, or by the marker's unless the
/// row preceded the marker (`foreign`).
fn matches_step(
    s: &Snapshot,
    step: &str,
    info: &CallStepInfo,
    foreign: Option<&HashSet<Txid>>,
    signed: &[SignedLock],
    r: &TrackedRow,
) -> bool {
    if info.funding.is_some_and(|k| signed_lock_key(&k)) {
        return signed.iter().any(|l| l.txid == r.txid);
    }
    s.drafts.iter().any(|d| d.step == step && d.matches(&r.key))
        || (info.funding.as_ref() == Some(&r.key) && !foreign.is_some_and(|f| f.contains(&r.txid)))
}

/// A funding key many steps share, so a step's rows are its own signed
/// locks (module doc): a top-up's, a Platform address fund's, or a
/// shield's.
fn signed_lock_key(key: &FundingKey) -> bool {
    matches!(
        key.funding_type,
        AssetLockFundingType::IdentityTopUp
            | AssetLockFundingType::AssetLockAddressTopUp
            | AssetLockFundingType::AssetLockShieldedAddressTopUp
    )
}

/// The first unattributed row (module doc) that may be `step`'s lock: of
/// the step's funding type (any type when the step has neither a marker
/// key nor a draft), and not matching the step by key, whether or not it
/// preceded the marker.
fn unattributed_row<'a>(
    s: &'a Snapshot,
    step: &str,
    info: &CallStepInfo,
) -> Option<&'a TrackedRow> {
    let draft = s.drafts.iter().find(|d| d.step == step);
    let step_type = info
        .funding
        .map(|k| k.funding_type)
        .or(draft.map(|d| d.key.funding_type));
    s.rows.iter().find(|r| {
        !r.trusted
            && step_type.is_none_or(|t| t == r.key.funding_type)
            && info.funding.as_ref() != Some(&r.key)
            && !draft.is_some_and(|d| d.matches(&r.key))
    })
}

/// The first unattributed registration row (module doc) that may be the
/// lock of registration `step` while no marker of the step stands (none,
/// or one a `NotSent` row superseded): of the step's account (any account
/// when its draft is unknown), and matching the step by neither the
/// marker's key nor the draft's. Never matched against another step's
/// marker: a rolled-back journal can keep one draft's marker and lose
/// another's.
fn markerless_unattributed_row<'a>(
    s: &'a Snapshot,
    step: &str,
    info: &CallStepInfo,
) -> Option<&'a TrackedRow> {
    if !step.starts_with("registration/")
        || !matches!(info.status, CallStepStatus::None | CallStepStatus::NotSent)
    {
        return None;
    }
    let draft = s.drafts.iter().find(|d| d.step == step);
    s.rows.iter().find(|r| {
        !r.trusted
            && r.key.funding_type == AssetLockFundingType::IdentityRegistration
            && draft.is_none_or(|d| d.key.account == r.key.account)
            && info.funding.as_ref() != Some(&r.key)
            && !draft.is_some_and(|d| d.matches(&r.key))
    })
}

/// `step`'s funding status now (J).
pub(super) fn funding_status(i: &Inner, wallet: WalletId, step: &str) -> Option<DispatchState> {
    derive_step(i, wallet, step, i.fence.call_step_info(&wallet, step))
}

/// [`funding_status`] from the step's journal state `info`.
fn derive_step(
    i: &Inner,
    wallet: WalletId,
    step: &str,
    info: CallStepInfo,
) -> Option<DispatchState> {
    let snap = i.mode_b.snapshots.get(&wallet);
    let foreign = i.mode_b.foreign.get(&(wallet, step.to_owned()));
    let signed = i.fence.signed_locks(&wallet, step);
    let rows: Option<Vec<TrackedStatus>> = snap.map(|s| {
        s.rows
            .iter()
            .filter(|r| matches_step(s, step, &info, foreign, signed, r))
            .map(|r| r.status)
            .collect()
    });
    let key = (wallet, step.to_owned());
    let tombstoned =
        i.fence.tombstones.contains_key(&key) || i.fence.owed_tombstones.contains_key(&key);
    let locked = tombstoned || resolving_spend(i, wallet, &info, signed).is_some();
    // Repair resolved a flagged step (DP1-02 C4, Q13): every lock its one
    // signing call built was recorded before it could be sent (§2a.7), and
    // the ChainLocked self-spend takes an input of each, so no row, however
    // keyed or attributed, is its lock; no call of it runs again
    // ([`FundingBlock::StepCancelled`]).
    if locked && info.durable_record && info.status != CallStepStatus::Sent {
        return Some(DispatchState::NotSent);
    }
    let unattributed = snap.is_some_and(|s| {
        (locked && unattributed_row(s, step, &info).is_some())
            || markerless_unattributed_row(s, step, &info).is_some()
    });
    // A flagged marker (§2a.7, review OD-02) no running call holds, under
    // which no signature was ever released (no `funding_release` row,
    // schema 7, review P2b r6 R6-01) and so no lock signed: it reads as its
    // `NotSent` row would. The marker still stands (a call of the step
    // stays vetoed).
    let status = if matches!(info.status, CallStepStatus::Marked { .. })
        && info.durable_record
        && info.released.is_none()
        && signed.is_empty()
        && !funding_call_of(i, wallet, step)
    {
        CallStepStatus::NotSent
    } else {
        info.status
    };
    let derived = derive_funding(status, rows.as_deref(), locked, unattributed);
    // A journal not read (unopenable, a newer schema, not loaded yet) shows
    // no marker, which says nothing: the step may have been called (review
    // Opus O-3). Like unknown rows, it never reads `None` or `NotSent`.
    match derived {
        None | Some(DispatchState::NotSent) if i.fence.journal != JournalState::Ready => {
            Some(DispatchState::MaybeSent)
        }
        derived => derived,
    }
}

/// The ChainLocked self-spend of Repair that resolves funding step `info`
/// of `wallet` in the wallet's snapshot: its record shows the conflict
/// with every signed lock of the step (`signed`; reviews P2b r3 R3-01, r4
/// R4-01).
pub(super) fn resolving_spend(
    i: &Inner,
    wallet: WalletId,
    info: &CallStepInfo,
    signed: &[SignedLock],
) -> Option<[u8; 32]> {
    let s = i.mode_b.snapshots.get(&wallet)?;
    (info.self_spends.iter())
        .find(|spend| s.locked_spends.contains(&spend.txid) && spend.shows_conflict(signed))
        .map(|spend| spend.txid)
}

/// Whether Repair resolved funding `step` of `wallet`: durably (its
/// tombstone), in this process with its tombstone owed, or by a
/// ChainLocked self-spend the snapshot shows that no derivation has
/// marked owed yet (J).
pub(super) fn repaired(i: &Inner, wallet: WalletId, step: &str) -> bool {
    let key = (wallet, step.to_owned());
    i.fence.tombstones.contains_key(&key) || i.fence.owed_tombstones.contains_key(&key) || {
        let info = i.fence.call_step_info(&wallet, step);
        resolving_spend(i, wallet, &info, i.fence.signed_locks(&wallet, step)).is_some()
    }
}

/// Whether a funding call of `step` of `wallet` runs (J).
fn funding_call_of(i: &Inner, wallet: WalletId, step: &str) -> bool {
    i.calls.values().any(|r| {
        r.funding
            .as_ref()
            .is_some_and(|f| f.wallet == wallet && f.step == step)
    })
}

/// The funding step whose call of this process (running, or ended after
/// signing) may have signed pending row `row`, while the row has no durable
/// record of that step (§2a.7, review OD-01): no resume may send it yet.
/// Only a `Built` row can be unsent and unrecorded (the builder stores it
/// before its send, and a store the record does not precede stops the
/// process); one whose signatures do not verify ([`TrackedRow::sighashes`]
/// `None`) is deferred while any such call of the wallet exists, as the
/// store refuses it (review P2b r5 validator).
pub(super) fn unrecorded_signer(i: &Inner, wallet: WalletId, row: &TrackedRow) -> Option<String> {
    if row.status != TrackedStatus::Built {
        return None;
    }
    let mut calls = (i.calls.values().filter_map(|r| r.funding.as_ref()))
        .chain(&i.fence.ended_funding)
        .filter(|f| f.wallet == wallet && f.signatures.released() > 0);
    match row.sighashes.as_deref() {
        None => calls.next(),
        Some(sighashes) => calls.find(|f| {
            f.signatures.signed_any(sighashes)
                && !i.fence.recorded_durably(&wallet, &f.step, row.txid)
        }),
    }
    .map(|f| f.step.clone())
}

/// Whether tracked row `r` of `wallet` is a lock a call of `step` signed
/// (§2a.6, review P2b r2 R2-01): its txid is one of the step's
/// [`SignedLock`]s. Only such a row is known to be the step's own; one
/// that matches the step's key may be another step's lock, whatever its
/// index, and one that appeared while the step's call ran may be too.
fn own_row(i: &Inner, wallet: WalletId, step: &str, r: &TrackedRow) -> bool {
    i.fence
        .signed_locks(&wallet, step)
        .iter()
        .any(|l| l.txid == r.txid)
}

/// The key of a tracked row with a proof that matches `step` and is
/// trusted ([`index_trusted`]) or its own ([`own_row`]) (J): the step's
/// lock was seen out, so it reads `Sent` (§2a.5 row 2), and that is
/// journaled. Any other matching proved row reads `Sent` while it stands,
/// and is never made durable. A `Sent` only ever stops Repair, so a row
/// that matches by a trusted index is evidence enough for it.
fn proving_key(i: &Inner, wallet: WalletId, step: &str) -> Option<FundingKey> {
    step_rows(i, wallet, step)
        .into_iter()
        .find(|r| r.status.proved() && (r.trusted || own_row(i, wallet, step, r)))
        .map(|r| r.key)
}

/// The tracked rows of `wallet` that match funding `step` (J): by the
/// draft's key, or by the marker's less the rows foreign to it.
fn step_rows<'a>(i: &'a Inner, wallet: WalletId, step: &str) -> Vec<&'a TrackedRow> {
    let Some(s) = i.mode_b.snapshots.get(&wallet) else {
        return Vec::new();
    };
    let info = i.fence.call_step_info(&wallet, step);
    let foreign = i.mode_b.foreign.get(&(wallet, step.to_owned()));
    let signed = i.fence.signed_locks(&wallet, step);
    s.rows
        .iter()
        .filter(|r| matches_step(s, step, &info, foreign, signed, r))
        .collect()
}

/// A funding step's outcome in a lock's report (§8.4, review R1-02): its
/// status now, from history (§2a.5). `NotSent` and never started are
/// `Cancelled`. A step whose calls here all ended definitely unsent reads
/// as it will once its `NotSent` row lands, not by the marker standing
/// until then (review P2b r1 F4).
pub(super) fn funding_outcome(i: &Inner, wallet: WalletId, step: &str) -> FlowOutcome {
    let mut info = i.fence.call_step_info(&wallet, step);
    if matches!(info.status, CallStepStatus::Marked { .. })
        && i.fence.call_ended_unsent(&(wallet, step.to_owned()))
    {
        info.status = CallStepStatus::NotSent;
    }
    match derive_step(i, wallet, step, info) {
        Some(DispatchState::Sent) => FlowOutcome::Sent,
        Some(DispatchState::WillBeSent) => FlowOutcome::WillBeSent,
        Some(DispatchState::MaybeSent) => FlowOutcome::MaybeSent,
        Some(DispatchState::NotSent) | None => FlowOutcome::Cancelled,
    }
}

/// §16.5's Mode B `funds_committed` of a lease: one of its funding steps
/// reads anything but `None` or `NotSent`.
pub(super) fn funds_committed(i: &Inner, e: &Entry) -> bool {
    e.funding_steps.iter().any(|s| {
        matches!(
            funding_status(i, e.wallet, s),
            Some(DispatchState::WillBeSent | DispatchState::MaybeSent | DispatchState::Sent)
        )
    })
}

/// The funding gate (§2a.3), in the J step that would take `step`'s permit.
pub(super) fn funding_gate(i: &Inner, wallet: WalletId, step: &str) -> Option<FundingBlock> {
    if repaired(i, wallet, step) {
        return Some(FundingBlock::StepCancelled);
    }
    let Some(snap) = i.mode_b.snapshots.get(&wallet) else {
        return Some(FundingBlock::RowsUnknown);
    };
    let marked = matches!(
        i.fence.call_step_status(&wallet, step),
        CallStepStatus::Marked { .. } | CallStepStatus::Sent
    );
    let status = funding_status(i, wallet, step);
    if marked || !matches!(status, None | Some(DispatchState::NotSent)) {
        return Some(FundingBlock::Step(status));
    }
    snap.rows
        .iter()
        .find(|r| {
            r.status.pending()
                && !i.mode_b.resumed.contains(&(wallet, r.txid))
                && !snap.consumed.contains(&r.txid)
        })
        .map(|r| FundingBlock::Row(ArtifactId::from_txid(&r.txid)))
}

/// A top-up step's `(identity index, k)` from `topup/<i>-<k>/funding`;
/// a step of another shape sorts last.
fn top_up_step_order(step: &str) -> (u32, u32) {
    (step.strip_prefix("topup/"))
        .and_then(|s| s.strip_suffix("/funding"))
        .and_then(|s| s.split_once('-'))
        .and_then(|(i, k)| Some((i.parse().ok()?, k.parse().ok()?)))
        .unwrap_or((u32::MAX, u32::MAX))
}

fn shield_step_order(step: &str) -> (u32, u32) {
    numbered_step_order(step, "shield/")
}

fn fund_step_order(step: &str) -> (u32, u32) {
    numbered_step_order(step, "paddr/")
}

fn numbered_step_order(step: &str, prefix: &str) -> (u32, u32) {
    let k = (step.strip_prefix(prefix))
        .and_then(|s| s.strip_suffix("/funding"))
        .and_then(|k| k.parse().ok());
    (k.unwrap_or(u32::MAX), 0)
}

/// Why Repair's "Resolve stuck funding" (§6.5, §16.10 C9) refuses a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StuckFundingRefusal {
    /// The wallet's tracked rows were never read this session, or whether the
    /// payment's coins were spent can't be told now.
    #[error("the wallet's tracked asset locks are not known yet")]
    RowsUnknown,
    /// Only a `MaybeSent` or `WillBeSent` funding is stuck: the others
    /// need nothing (`Sent`, `NotSent`) or never started (`None`).
    #[error("the funding is not stuck (its status is {0:?})")]
    NotStuck(Option<DispatchState>),
    /// No marker of the step stands to record the self-spend against: a
    /// row found only by the draft's own key, or a marker a `NotSent` row
    /// superseded.
    #[error("no marker of the funding step stands")]
    NoMarker,
    /// A call runs under the step's marker, or its `NotSent` row is being
    /// written: its outcome is not known yet.
    #[error("a call of the funding step is running")]
    CallRunning,
    #[error("the dispatch journal is unavailable")]
    JournalUnavailable,
    /// A transaction spending coins of the funding accounts is not
    /// ChainLocked yet (an earlier self-spend or a payment): a lock that
    /// conflicts only with it could still confirm over a self-spend of the
    /// other coins. Wait for its ChainLock. The
    /// step's own lock, while only in the mempool, is not this refusal on
    /// Resolve: Resolve abandons it itself (`LockAbandoned`).
    #[error("transaction {0} spends the wallet's coins and is not ChainLocked yet")]
    SpendUnsettled(Txid),
    /// [`Self::SpendUnsettled`] of a transaction that is in no block and not
    /// InstantSend-locked, and whose Abandon Activity offers.
    #[error("transaction {0} spends the wallet's coins and is not confirmed yet")]
    SpendAbandonable(Txid),
    #[error("the move's own asset lock {0} is mined and not ChainLocked yet")]
    OwnLockUnfinalized(Txid),
    /// The preview's refusal while only the step's own lock is in the way,
    /// recorded by the wallet and in no block: Resolve abandons it
    /// (`LockAbandoned`), and signs nothing.
    #[error("the move's own asset lock {0} is recorded and in no block yet")]
    OwnLockUnconfirmed(Txid),
    /// A lock a call of the step signed, or a tracked `Built` or
    /// `Broadcast` lock of the step, spends no coin the self-spend can
    /// take, so the self-spend would not conflict with it (review Opus O-5:
    /// the signed lock's row may be gone).
    #[error("asset lock {0}: every coin it spends is already spent")]
    LockInputsSpent(Txid),
    /// This lock of the step was stopped, and the wallet doesn't count its coins
    /// yet though nothing spent them: key-wallet credits a coin a rescan finds
    /// again only at the next load where its own payment became final this
    /// session.
    #[error("asset lock {0}: the wallet does not count its coins yet")]
    LockCoinsUncounted(Txid),
    /// The step's own lock, which the wallet recorded as a payment that is
    /// not ChainLocked, was abandoned by Repair (its rebroadcast stopped):
    /// the coins it spent come back after the rescan every abandon runs
    /// (`crate::rescan_hold`). Resolve again then.
    #[error("asset lock {0} was abandoned: its coins come back after the rescan")]
    LockAbandoned(Txid),
    /// The self-spend to record spends no input of a lock a call of the step
    /// signed, so it would show nothing about that lock (review P2b r3).
    #[error("the self-spend spends no input of signed asset lock {0}")]
    MissesSignedLock(Txid),
    /// A tracked lock of the step's funding type whose identity index is
    /// not known (the module doc's "Unattributed rows") may be the step's
    /// own, already on the chain: a ChainLocked self-spend would prove
    /// nothing. Repair waits until the row is attributed.
    #[error("tracked asset lock {0} may be this funding's: its identity is not known yet")]
    UnattributedLock(Txid),
    /// No lock a call of the step signed is recorded ([`SignedLock`]; a
    /// call before schema 4, or one whose write failed, before a restart):
    /// nothing names the inputs the self-spend must take (reviews R1-01,
    /// P2b r2 R2-01, r4 R4-01). The step's lock may be on the chain
    /// already, its row lost and its inputs spent, or held by a peer over
    /// an input no scan of the chain shows (an unconfirmed parent's
    /// output), so a self-spend of the wallet's coins would prove nothing.
    /// A tracked row that only matches the step's key may be another
    /// step's lock. The step stays as it reads until its lock is found.
    #[error("no asset lock this funding signed is known")]
    NoKnownLock,
}

impl StuckFundingRefusal {
    /// A stable code per refusal (review Opus O-5), for DP1-02's Repair
    /// facade to map to its copy: retry later, unlock a coin, finish the
    /// other registration, or (`no_known_lock`, `lock_inputs_spent`) "this
    /// cannot be cancelled; it resolves if its lock appears".
    pub fn code(&self) -> &'static str {
        match self {
            Self::RowsUnknown => "rows_unknown",
            Self::NotStuck(_) => "not_stuck",
            Self::NoMarker => "no_marker",
            Self::CallRunning => "call_running",
            Self::JournalUnavailable => "journal_unavailable",
            Self::SpendUnsettled(_)
            | Self::SpendAbandonable(_)
            | Self::OwnLockUnfinalized(_)
            | Self::OwnLockUnconfirmed(_) => "spend_unsettled",
            Self::LockInputsSpent(_) => "lock_inputs_spent",
            Self::LockCoinsUncounted(_) => "lock_coins_uncounted",
            Self::LockAbandoned(_) => "lock_abandoned",
            Self::MissesSignedLock(_) => "misses_signed_lock",
            Self::UnattributedLock(_) => "unattributed_lock",
            Self::NoKnownLock => "no_known_lock",
        }
    }

    /// Whether the same Repair may succeed later with nothing done by the
    /// user (review Opus O-13b): the rows are read, the call ends, the
    /// spend is ChainLocked, the journal comes back, the app starts again.
    pub fn retry_later(&self) -> bool {
        matches!(
            self,
            Self::RowsUnknown
                | Self::CallRunning
                | Self::SpendUnsettled(_)
                | Self::SpendAbandonable(_)
                | Self::OwnLockUnfinalized(_)
                | Self::OwnLockUnconfirmed(_)
                | Self::LockAbandoned(_)
                | Self::LockCoinsUncounted(_)
                | Self::JournalUnavailable
        )
    }
}

/// Result of [`LeaseTable::check_stuck_funding_for_repair`].
pub(crate) struct StuckFundingCheck {
    pub(crate) locks: Vec<(Txid, Vec<OutPoint>)>,
    /// The coins earlier self-spends of the step took of its locks.
    pub(crate) paid_back: HashSet<OutPoint>,
    pub(crate) other_lock_inputs: HashSet<OutPoint>,
}

/// The locks Repair's self-spend of funding `step` must conflict with (J):
/// each one a call of the step signed ([`SignedLock`], with its row or
/// without: a lost row's lock may still confirm), then the tracked
/// `Built` and `Broadcast` rows of the step besides; their txids and
/// inputs.
pub(super) fn conflict_locks(
    i: &Inner,
    wallet: WalletId,
    step: &str,
) -> Vec<(Txid, Vec<OutPoint>)> {
    let mut locks: Vec<(Txid, Vec<OutPoint>)> = i
        .fence
        .signed_locks(&wallet, step)
        .iter()
        .map(|l| (l.txid, l.inputs.clone()))
        .collect();
    for r in step_rows(i, wallet, step) {
        if r.status.pending() && !locks.iter().any(|(t, _)| *t == r.txid) {
            locks.push((r.txid, r.inputs.clone()));
        }
    }
    locks
}

/// What a lock of an amount costs at most ([`NetworkSession::lock_fee`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LockFee {
    pub(crate) duffs: u64,
    /// How many coins it needs, when that is more than a lock may spend.
    pub(crate) too_many: Option<usize>,
}

/// [`LeaseTable::locks_taken_back`] (J).
fn locks_taken_back(i: &Inner, wallet: WalletId) -> HashSet<Txid> {
    (i.fence.funding_steps_of(&wallet).into_iter())
        .filter(|step| repaired(i, wallet, step))
        .flat_map(|step| i.fence.signed_locks(&wallet, &step).iter().map(|l| l.txid))
        .collect()
}

/// Inputs held by pending tracked locks or unresolved funding steps of
/// `wallet` other than `step`'s own locks (`own`).
fn other_pending_lock_inputs(
    i: &Inner,
    wallet: WalletId,
    step: &str,
    own: &HashSet<Txid>,
) -> HashSet<OutPoint> {
    let mut out = HashSet::new();
    if let Some(snap) = i.mode_b.snapshots.get(&wallet) {
        let taken_back = locks_taken_back(i, wallet);
        for r in &snap.rows {
            if r.status.pending() && !own.contains(&r.txid) && !taken_back.contains(&r.txid) {
                out.extend(r.inputs.iter().copied());
            }
        }
    }
    for other_step in i.fence.funding_steps_of(&wallet) {
        if other_step != step
            && !matches!(
                funding_status(i, wallet, &other_step),
                Some(DispatchState::Sent | DispatchState::NotSent)
            )
        {
            for l in i.fence.signed_locks(&wallet, &other_step) {
                if !own.contains(&l.txid) {
                    out.extend(l.inputs.iter().copied());
                }
            }
        }
    }
    out
}

/// The input a self-spend spending `inputs` takes of each lock a call of
/// funding `step` signed (J), its record's provenance (§2a.6, review P2b
/// r3 R3-01); refused when it takes none of one.
pub(super) fn self_spend_conflicts(
    i: &Inner,
    wallet: WalletId,
    step: &str,
    inputs: &[OutPoint],
) -> Result<Vec<(Txid, OutPoint)>, StuckFundingRefusal> {
    i.fence
        .signed_locks(&wallet, step)
        .iter()
        .map(|l| {
            l.inputs
                .iter()
                .find(|o| inputs.contains(o))
                .map(|o| (l.txid, *o))
                .ok_or(StuckFundingRefusal::MissesSignedLock(l.txid))
        })
        .collect()
}

/// Whether Repair may resolve funding `step` with a self-spend now (J):
/// the wallet's rows are known, the step reads `MaybeSent` or
/// `WillBeSent` (a proof-less tracked row), its marker stands, no call
/// runs under it, no unattributed row may be its lock, and the self-spend
/// can be shown to conflict with the step's lock: a lock a call of the
/// step signed is recorded ([`SignedLock`]; Repair spends an input of each,
/// [`conflict_locks`], and records them, [`SelfSpend`]; reviews R1-01, P2b
/// r2 R2-01, r4 R4-01, fail closed).
pub(super) fn stuck_funding(
    i: &Inner,
    wallet: WalletId,
    step: &str,
) -> Result<(), StuckFundingRefusal> {
    if !i.mode_b.snapshots.contains_key(&wallet) {
        return Err(StuckFundingRefusal::RowsUnknown);
    }
    match funding_status(i, wallet, step) {
        Some(DispatchState::MaybeSent | DispatchState::WillBeSent) => {}
        other => return Err(StuckFundingRefusal::NotStuck(other)),
    }
    if !matches!(
        i.fence.call_step_status(&wallet, step),
        CallStepStatus::Marked { .. }
    ) {
        return Err(StuckFundingRefusal::NoMarker);
    }
    if i.fence.call_busy(&(wallet, step.to_owned())) {
        return Err(StuckFundingRefusal::CallRunning);
    }
    let info = i.fence.call_step_info(&wallet, step);
    if let Some(r) = i
        .mode_b
        .snapshots
        .get(&wallet)
        .and_then(|s| unattributed_row(s, step, &info))
    {
        return Err(StuckFundingRefusal::UnattributedLock(r.txid));
    }
    if i.fence.signed_locks(&wallet, step).is_empty() {
        return Err(StuckFundingRefusal::NoKnownLock);
    }
    Ok(())
}

/// The J step that marks `step` under `key` records the wallet's rows
/// `key` matches now as foreign to it: an earlier funding's (the module
/// doc's "Rows of earlier fundings"). A new mark replaces the set.
pub(super) fn note_marked(i: &mut Inner, wallet: WalletId, step: &str, key: FundingKey) {
    let rows = i.mode_b.snapshots.get(&wallet).map(|s| {
        s.rows
            .iter()
            .filter(|r| r.key == key)
            .map(|r| r.txid)
            .collect::<HashSet<_>>()
    });
    i.mode_b
        .foreign
        .insert((wallet, step.to_owned()), rows.unwrap_or_default());
}

/// Re-derives every funding step of `wallet` (J): those with a marker, its
/// drafts', those derived before and those its leases took permits for.
/// A move to `Sent` or `NotSent` from an earlier derivation emits
/// `DispatchResolved`; a lease whose step moved emits `LeaseChanged`
/// (`funds_committed`). Nothing before the wallet's first snapshot.
///
/// A step its own proved row reads `Sent` (trusted, or one of its signed
/// locks: [`proving_key`]) is journaled (review R1-01): the
/// step's `Sent` row with its marker and funding key, one DEC-163 bundle,
/// begun after J and owed until it lands
/// ([`FenceState::note_proved_funding`](super::fence::FenceState::note_proved_funding)).
/// So the `Sent` stands once the row is gone (a restore, a sweep), across
/// restarts too, and Repair's self-spend can never turn it `NotSent`.
pub(super) fn rederive(t: &LeaseTable, i: &mut Inner, fx: &mut Effects, wallet: WalletId) {
    let Some(snap) = i.mode_b.snapshots.get(&wallet) else {
        return;
    };
    let mut steps: BTreeSet<String> = snap.drafts.iter().map(|d| d.step.clone()).collect();
    steps.extend(i.fence.funding_steps_of(&wallet));
    steps.extend(
        i.mode_b
            .derived
            .keys()
            .filter(|(w, _)| *w == wallet)
            .map(|(_, s)| s.clone()),
    );
    for e in i.leases.values().filter(|e| e.wallet == wallet) {
        steps.extend(e.funding_steps.iter().cloned());
    }
    let mut moved = Vec::new();
    for step in steps {
        let key = (wallet, step.clone());
        if !i.fence.tombstones.contains_key(&key) {
            if !i.fence.owed_tombstones.contains_key(&key) {
                let info = i.fence.call_step_info(&wallet, &step);
                let signed = i.fence.signed_locks(&wallet, &step);
                if let Some(spend) = resolving_spend(i, wallet, &info, signed) {
                    i.fence.owed_tombstones.insert(key.clone(), spend);
                }
            }
            if i.fence.owed_tombstones.contains_key(&key) && !i.fence.tombstoning.contains(&key) {
                fx.owe_tombstone(wallet);
            }
        }
        let now = funding_status(i, wallet, &step);
        if now == Some(DispatchState::Sent)
            && let Some(key) = proving_key(i, wallet, &step)
            && i.fence.note_proved_funding(wallet, &step, key)
        {
            fx.owe_sent(wallet);
        }
        let before = i.mode_b.derived.insert((wallet, step.clone()), now);
        if before == Some(now) {
            continue;
        }
        let resolution = match now {
            Some(DispatchState::Sent) => Some(DispatchResolution::Sent),
            Some(DispatchState::NotSent) => Some(DispatchResolution::NotSent),
            _ => None,
        };
        if let (Some(_), Some(resolution)) = (before, resolution) {
            fx.emit(t.resolved_event(&wallet, &step, resolution));
        }
        moved.push(step);
    }
    // A call whose step Repair resolved stores nothing that could still
    // confirm (its locks' inputs are spent ChainLocked, O-1): its signer's
    // locks stop being checked at the store (review P2b r5 validator).
    let fence = &mut i.fence;
    fence.ended_funding.retain(|f| {
        let key = (f.wallet, f.step.clone());
        f.wallet != wallet
            || !(fence.tombstones.contains_key(&key) || fence.owed_tombstones.contains_key(&key))
    });
    if moved.is_empty() {
        return;
    }
    for (id, e) in &i.leases {
        if e.wallet == wallet && e.funding_steps.iter().any(|s| moved.contains(s)) {
            fx.changed(*id);
        }
    }
}

impl LeaseTable {
    /// Installs the session's evidence source (once).
    pub(crate) fn install_tracked(&self, source: Arc<dyn TrackedLocks>) {
        let _ = self.tracked.set(source);
    }

    /// Spawns [`Self::refresh_funding`] for `wallet`: the changeset tap and
    /// a funding call's end, neither of which may wait for it. Tracked, so
    /// close waits for it to let go of the wallet; none starts after close
    /// (BL-544).
    pub(crate) fn request_refresh(self: &Arc<Self>, wallet: WalletId) {
        if self.tracked.get().is_none() {
            return;
        }
        let table = Arc::clone(self);
        self.background.spawn(&self.rt, async move {
            table.refresh_funding(wallet).await;
        });
    }

    /// Reads `wallet`'s tracked rows, drafts and self-spend ChainLocks
    /// outside J, then stores them and re-derives the wallet's funding
    /// steps in one J step. Serialized per table, so a snapshot never goes
    /// back. `false` when nothing could be read (no source, the wallet is
    /// not loaded, its drafts are unreadable): the old snapshot stays.
    pub(crate) async fn refresh_funding(self: &Arc<Self>, wallet: WalletId) -> bool {
        let Some(source) = self.tracked.get().cloned() else {
            return false;
        };
        let _serial = self.refresh.lock().await;
        let epoch = self.with_j(|i, _| i.mode_b.epoch(&wallet));
        let Some(rows) = source.rows(wallet).await else {
            return false;
        };
        let Some(drafts) = source.drafts(wallet).await else {
            tracing::warn!(wallet_id = %wallet, "could not read the registration drafts");
            return false;
        };
        let spends = self.with_j(|i, _| i.fence.self_spends_of(&wallet));
        let mut locked_spends = HashSet::new();
        for txid in spends {
            if source.chain_locked(wallet, &txid).await {
                locked_spends.insert(txid);
            }
        }
        let consumed = source.consumed(wallet).await;
        self.commit_read(
            wallet,
            Snapshot {
                rows,
                drafts,
                locked_spends,
                consumed,
            },
            Some(epoch),
        )
    }

    /// Stores `wallet`'s snapshot and re-derives (J).
    #[cfg(test)]
    pub(crate) fn commit_snapshot(&self, wallet: WalletId, snapshot: Snapshot) {
        self.commit_read(wallet, snapshot, None);
    }

    /// Stores `wallet`'s snapshot and re-derives (J), unless `wallet` was
    /// removed since `epoch` (the read may be of the removed wallet).
    fn commit_read(&self, wallet: WalletId, snapshot: Snapshot, epoch: Option<u64>) -> bool {
        self.with_j(|i, fx| {
            if epoch.is_some_and(|e| e != i.mode_b.epoch(&wallet)) {
                return false;
            }
            i.mode_b.snapshots.insert(wallet, snapshot);
            fx.notify();
            rederive(self, i, fx, wallet);
            true
        })
    }

    /// Whether a Core change of `wallet` may be the ChainLock of one of
    /// Repair's self-spends: one stands that its snapshot has not seen
    /// ChainLocked (no snapshot yet: the load's refresh reads them).
    pub(crate) fn awaits_self_spend_lock(&self, wallet: WalletId) -> bool {
        self.with_j(|i, _| {
            let Some(snap) = i.mode_b.snapshots.get(&wallet) else {
                return false;
            };
            i.fence
                .self_spends_of(&wallet)
                .iter()
                .any(|t| !snap.locked_spends.contains(t))
        })
    }

    /// The locks Repair's self-spend of funding `step` must conflict with
    /// ([`conflict_locks`]) when Repair may resolve it with a self-spend
    /// now, else the refusal ([`stuck_funding`]).
    #[cfg(test)]
    pub(crate) fn check_stuck_funding(
        &self,
        wallet: WalletId,
        step: &str,
    ) -> Result<Vec<(Txid, Vec<OutPoint>)>, StuckFundingRefusal> {
        self.check_stuck_funding_for_repair(wallet, step)
            .map(|c| c.locks)
    }

    /// [`conflict_locks`] for `step` together with the inputs held by any
    /// other pending funding step or pending tracked lock of `wallet`, read
    /// under the same journal lock so Repair does not spend another pending
    /// funding's input.
    pub(crate) fn check_stuck_funding_for_repair(
        &self,
        wallet: WalletId,
        step: &str,
    ) -> Result<StuckFundingCheck, StuckFundingRefusal> {
        self.with_j(|i, _| {
            stuck_funding(i, wallet, step)?;
            let locks = conflict_locks(i, wallet, step);
            let own: HashSet<Txid> = locks.iter().map(|(t, _)| *t).collect();
            let other_lock_inputs = other_pending_lock_inputs(i, wallet, step, &own);
            let spends = i.fence.call_step_info(&wallet, step).self_spends;
            let paid_back = (spends.into_iter())
                .filter_map(|s| s.conflicts)
                .flatten()
                .map(|(_, coin)| coin)
                .collect();
            Ok(StuckFundingCheck {
                locks,
                paid_back,
                other_lock_inputs,
            })
        })
    }

    /// The own key of `step`'s draft in `wallet`'s snapshot, if any.
    pub(crate) fn draft_key(&self, wallet: WalletId, step: &str) -> Option<DraftKey> {
        self.with_j(|i, _| {
            i.mode_b
                .snapshots
                .get(&wallet)?
                .drafts
                .iter()
                .find(|d| d.step == step)
                .cloned()
        })
    }

    /// What the funding gate would answer a call of `step` now (§2a.3),
    /// as the permit's J step decides it: `None` admits it. DP1-06 picks
    /// a top-up's step by it (`topup.rs`).
    pub(crate) fn funding_block(&self, wallet: WalletId, step: &str) -> Option<FundingBlock> {
        self.with_j(|i, _| funding_gate(i, wallet, step))
    }

    /// The steps of `wallet`'s ended calls whose signers' locks the fence
    /// still recognises.
    #[cfg(test)]
    pub(crate) fn ended_funding_steps(&self, wallet: WalletId) -> Vec<String> {
        self.with_j(|i, _| {
            (i.fence.ended_funding.iter())
                .filter(|f| f.wallet == wallet)
                .map(|f| f.step.clone())
                .collect()
        })
    }

    /// Whether the wallet's last read rows hold one of `locks`, or were
    /// never read.
    pub(super) fn tracks_any(&self, wallet: WalletId, locks: &[Txid]) -> bool {
        self.with_j(|i, _| {
            (i.mode_b.snapshots.get(&wallet))
                .is_none_or(|s| s.rows.iter().any(|r| locks.contains(&r.txid)))
        })
    }

    /// Whether `wallet`'s tracked rows were read this session.
    pub(crate) fn has_tracked_snapshot(&self, wallet: WalletId) -> bool {
        self.with_j(|i, _| i.mode_b.snapshots.contains_key(&wallet))
    }

    /// A Mode B funding step's status (§2a.5, §16.6): `registration/<draft>/funding`
    /// or `topup/<id>/funding`. Before the wallet's rows are known it reads
    /// `MaybeSent` (or `Sent`), never `None` or `NotSent`.
    /// A status reported before the wallet's first snapshot is the
    /// baseline that snapshot's resolution moves from (`DispatchResolved`).
    pub fn funding_status(&self, wallet: WalletId, step: &str) -> Option<DispatchState> {
        self.with_j(|i, _| {
            let now = funding_status(i, wallet, step);
            if !i.mode_b.snapshots.contains_key(&wallet) {
                i.mode_b
                    .derived
                    .entry((wallet, step.to_owned()))
                    .or_insert(now);
            }
            now
        })
    }

    /// The changeset tap stored tracked rows of `wallet`, of any status
    /// (`tracked`: their txids and keys). A row is a running funding call's
    /// when the call released a signature, the row carries its key, and it
    /// is not foreign to the call's step (it was not standing when the step
    /// was marked): the call has signed its lock and the library tracks
    /// it, so its inputs read reserved from now on, and the call's coin
    /// fence is released, outside J ([`super::call::CallFunding`]). That is
    /// no evidence of whose lock the row is: only
    /// [`Self::record_signed_locks`] attributes a lock to a step. Takes no
    /// lock but J and awaits nothing: it runs inside the library's store
    /// call.
    pub(crate) fn note_tracked(&self, wallet: WalletId, tracked: &[(Txid, FundingKey)]) {
        if tracked.is_empty() {
            return;
        }
        self.with_j(|i, fx| {
            for (txid, key) in tracked {
                let calls: Vec<u64> = i
                    .calls
                    .iter()
                    .filter_map(|(id, run)| {
                        let f = run.funding.as_ref()?;
                        let signed = f.wallet == wallet
                            && f.signatures.released() > 0
                            && f.key == *key
                            && !i
                                .mode_b
                                .foreign
                                .get(&(wallet, f.step.clone()))
                                .is_some_and(|rows| rows.contains(txid));
                        signed.then_some(*id)
                    })
                    .collect();
                for id in calls {
                    if let Some(fence) = i.calls.get_mut(&id).and_then(|r| r.fence.take()) {
                        fx.drop_later(fence);
                    }
                }
            }
        });
    }

    /// The txids of the asset locks the calls of funding `step` signed
    /// ([`SignedLock`], §2a.6): exactly the step's own locks. One whose
    /// `signed_lock` write runs is here already: the library's store waits
    /// for that write, and the process stops if it fails (§2a.7). A
    /// rejected broadcast leaves its txid here.
    pub(crate) fn signed_lock_txids(&self, wallet: WalletId, step: &str) -> Vec<Txid> {
        self.with_j(|i, _| {
            i.fence
                .signed_locks(&wallet, step)
                .iter()
                .map(|l| l.txid)
                .collect()
        })
    }

    /// The txids of the asset locks `wallet`'s top-up funding steps
    /// (`topup/<i>-<k>/funding`) signed: every lock a dw top-up funded
    /// (DP1-06). `None` until the dispatch journal is read.
    pub(crate) fn top_up_lock_txids(&self, wallet: WalletId) -> Option<HashSet<Txid>> {
        self.with_j(|i, _| {
            (i.fence.journal == JournalState::Ready).then(|| {
                i.fence
                    .signed_lock_txids_where(&wallet, |s| s.starts_with("topup/"))
            })
        })
    }

    pub(crate) fn shield_payment_step(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Result<Option<String>, PlatformError> {
        self.with_j(|inner, _| {
            if inner.fence.journal != JournalState::Ready {
                return Err(PlatformError::Unavailable);
            }
            Ok(inner.fence.payment_step(wallet, txid))
        })
    }

    /// The wallet's payments to Shielded addresses, oldest first; none until
    /// the journal is read.
    pub(crate) fn shield_payments(&self, wallet: WalletId) -> Vec<ShieldPaymentLock> {
        self.with_j(|inner, _| inner.fence.shield_payments(wallet))
    }

    pub(crate) fn shield_payment_txids(&self, wallet: WalletId) -> Option<HashSet<Txid>> {
        self.with_j(|inner, _| {
            (inner.fence.journal == JournalState::Ready).then(|| {
                inner
                    .fence
                    .signed_lock_txids_where(&wallet, |step| step.starts_with("shield/pay-"))
            })
        })
    }

    /// The order in which the wallet's payments to Shielded addresses were
    /// signed, by their locks: a later one's number is higher. `None` until
    /// the dispatch journal is read.
    pub(crate) fn shield_payment_order(&self, wallet: WalletId) -> Option<HashMap<Txid, u64>> {
        self.with_j(|inner, _| {
            let order = |p: ShieldPaymentLock| (p.txid, p.seq);
            (inner.fence.journal == JournalState::Ready).then(|| {
                inner
                    .fence
                    .shield_payments(wallet)
                    .into_iter()
                    .map(order)
                    .collect()
            })
        })
    }

    /// The txids of the asset locks `wallet`'s shield funding steps
    /// (`shield/<k>/funding`) signed: every lock a dw shield funded (0.1
    /// E1). `None` until the dispatch journal is read.
    pub(crate) fn shield_lock_txids(&self, wallet: WalletId) -> Option<HashSet<Txid>> {
        self.with_j(|i, _| {
            (i.fence.journal == JournalState::Ready).then(|| {
                i.fence
                    .signed_lock_txids_where(&wallet, |s| s.starts_with("shield/"))
            })
        })
    }

    /// The txids of the asset locks `wallet`'s Platform address fund steps
    /// (`paddr/<k>/funding`) signed: every lock a dw "Add from Dash wallet"
    /// funded (0.2). `None` until the dispatch journal is read.
    pub(crate) fn fund_lock_txids(&self, wallet: WalletId) -> Option<HashSet<Txid>> {
        self.with_j(|i, _| {
            (i.fence.journal == JournalState::Ready).then(|| {
                i.fence
                    .signed_lock_txids_where(&wallet, |s| s.starts_with("paddr/"))
            })
        })
    }

    /// The top-up locks of `wallet` the journal records settled (schema 8,
    /// DP1-06): a proved apply or the user's word, kept as long as the
    /// journal keeps those locks' `signed_lock` rows (a wallet's removal
    /// erases neither). On the blocking pool.
    pub(crate) async fn top_ups_settled(&self, wallet: WalletId) -> Result<HashSet<Txid>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        let rows = (self.rt)
            .spawn_blocking(move || backend.top_ups_settled(&wallet.0))
            .await
            .map_err(|e| e.to_string())??;
        Ok(rows.into_iter().map(Txid::from_byte_array).collect())
    }

    /// Records the top-up lock `txid` of `wallet` settled; the first record
    /// stands. On the blocking pool.
    pub(crate) async fn settle_top_up(
        &self,
        wallet: WalletId,
        txid: Txid,
        how: dw_appdb::dispatch::TopUpSettled,
    ) -> Result<(), String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.settle_top_up(&wallet.0, &txid.to_byte_array(), how))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Records the shielded spends `redrives` of `wallet` the library holds
    /// to re-send, `(activity, transition)` (schema 9, 0.1 E1, DEC-1032);
    /// each first record stands. On the blocking pool.
    #[allow(
        dead_code,
        reason = "admit gates every re-send, so the engine no longer re-records pre-hook spends"
    )]
    pub(crate) async fn record_shielded_redrives(
        &self,
        wallet: WalletId,
        redrives: Vec<super::fence::ShieldedRedrive>,
    ) -> Result<(), String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || {
                (redrives.iter()).try_for_each(|(activity, transition)| {
                    backend.record_shielded_redrive(&wallet.0, activity, transition)
                })
            })
            .await
            .map_err(|e| e.to_string())?
    }

    /// Records the shielded spend `artifact` of `wallet` the engine accepted
    /// before the library sends it (schema 11), in dispatch.sqlite
    /// (`synchronous=FULL`): written when this returns `Ok`. `false` when
    /// its activity already had a row, which stands. On the blocking pool.
    pub(crate) async fn record_shielded_artifact(
        &self,
        wallet: WalletId,
        artifact: dw_appdb::dispatch::NewShieldedArtifact,
    ) -> Result<bool, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        #[cfg(test)]
        {
            crate::coins::pause_at(&self.hold_artifact_write).await;
            if (self.fail_artifact_write).load(std::sync::atomic::Ordering::SeqCst) {
                return Err("a test failed the write".into());
            }
        }
        (self.rt)
            .spawn_blocking(move || backend.record_shielded_artifact(&wallet.0, &artifact))
            .await
            .map_err(|e| e.to_string())?
    }

    /// The notes `wallet`'s drained fork dispositions hold, by account
    /// (schema 12); an error while the journal is not open or cannot be
    /// read. On the blocking pool.
    pub(crate) async fn shielded_drained_holds(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<(u32, [u8; 32])>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.shielded_drained_holds(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    /// The drained spends a completed pass may release (Q110 110-3); an
    /// error while the journal is not open or cannot be read. On the
    /// blocking pool.
    pub(crate) async fn shielded_drained_release_candidates(
        &self,
    ) -> Result<Vec<dw_appdb::dispatch::DrainedReleaseCandidate>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || {
                backend.shielded_drained_release_candidates(dw_shielded_drain::SHIELDED_STORE_FILE)
            })
            .await
            .map_err(|e| e.to_string())?
    }

    /// Keeps the height a completed pass recorded `wallet`'s drained spend
    /// `st_hash`'s anchor at. On the blocking pool.
    pub(crate) async fn record_drained_anchor_height(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
        height: u64,
    ) -> Result<(), String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || {
                backend.record_drained_anchor_height(&wallet.0, &st_hash, height)
            })
            .await
            .map_err(|e| e.to_string())?
    }

    /// Releases `wallet`'s drained spend `st_hash`, which `pass` proved can
    /// never execute; `false` when the journal flags it. On the blocking
    /// pool.
    pub(crate) async fn release_drained_spend(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
        pass: u64,
    ) -> Result<bool, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.release_drained_spend(&wallet.0, &st_hash, pass))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Whether a drained hold or an unreadable drained disposition names
    /// `wallet`'s transition `st_hash` (schema 12); an error while the
    /// journal is not open or cannot be read. On the blocking pool.
    pub(crate) async fn shielded_drain_names(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
    ) -> Result<bool, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.shielded_drain_names(&wallet.0, &st_hash))
            .await
            .map_err(|e| e.to_string())?
    }

    /// The shielded artifact of `wallet`'s spend `activity` (schema 11),
    /// archived or not; an error while the journal is not open or cannot
    /// be read. On the blocking pool.
    pub(crate) async fn shielded_artifact(
        &self,
        wallet: WalletId,
        activity: [u8; 32],
    ) -> Result<Option<dw_appdb::dispatch::ShieldedArtifact>, String> {
        let artifacts = self.shielded_artifacts(wallet).await?;
        Ok(artifacts.into_iter().find(|a| a.activity == activity))
    }

    pub(crate) async fn open_shielded_import_activity(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<[u8; 32]>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        self.rt
            .spawn_blocking(move || backend.open_shielded_import_activity(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    pub(crate) async fn shielded_dispatch_holds(
        &self,
        wallet: WalletId,
    ) -> Result<BTreeMap<u32, BTreeSet<[u8; 32]>>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        self.rt
            .spawn_blocking(move || backend.shielded_dispatch_holds(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    pub(crate) async fn shielded_refusal_activity(
        &self,
        wallet: WalletId,
        activities: Vec<[u8; 32]>,
    ) -> Result<BTreeMap<[u8; 32], dw_appdb::dispatch::ShieldedHistoryRefusal>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        self.rt
            .spawn_blocking(move || backend.shielded_refusal_activity(&wallet.0, &activities))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Every shielded artifact of `wallet` (schema 11), archived ones
    /// included. On the blocking pool.
    pub(crate) async fn shielded_artifacts(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<dw_appdb::dispatch::ShieldedArtifact>, String> {
        self.read_shielded_artifacts(wallet, true).await
    }

    pub(crate) async fn shielded_spend_pending(&self, wallet: WalletId) -> Result<bool, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        self.rt
            .spawn_blocking(move || backend.shielded_spend_pending(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    pub(crate) async fn unarchived_shielded_artifacts(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<dw_appdb::dispatch::ShieldedArtifact>, String> {
        self.read_shielded_artifacts(wallet, false).await
    }

    async fn read_shielded_artifacts(
        &self,
        wallet: WalletId,
        include_archived: bool,
    ) -> Result<Vec<dw_appdb::dispatch::ShieldedArtifact>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.shielded_artifacts(&wallet.0, include_archived))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Settles `wallet`'s artifacts of transition `st_hash` from the outcome
    /// the library reports of it (`disposition`: its stored strings), in
    /// dispatch.sqlite (`synchronous=FULL`): written when this returns
    /// `Ok`. On the blocking pool.
    pub(crate) async fn settle_shielded_artifact(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
        status: dw_appdb::dispatch::ArtifactStatus,
        disposition: Option<(&'static str, Option<&'static str>)>,
        acked: bool,
    ) -> Result<dw_appdb::dispatch::ArtifactSettled, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || {
                backend.settle_shielded_artifact(&wallet.0, &st_hash, status, disposition, acked)
            })
            .await
            .map_err(|e| e.to_string())?
    }

    /// Marks `wallet`'s Shielded create `st_hash` consumed in
    /// dispatch.sqlite (`synchronous=FULL`): written when this returns
    /// `Ok(true)`; `Ok(false)` when no unresolved create of the wallet has
    /// that transition. On the blocking pool.
    pub(crate) async fn mark_create_consumed(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
    ) -> Result<bool, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.mark_create_consumed(&wallet.0, &st_hash))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Which of `wallet`'s creates `st_hashes` are marked consumed; an
    /// error while the journal is not open or cannot be read. On the
    /// blocking pool.
    pub(crate) async fn consumed_creates(
        &self,
        wallet: WalletId,
        st_hashes: Vec<[u8; 32]>,
    ) -> Result<std::collections::BTreeSet<[u8; 32]>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.consumed_creates(&wallet.0, &st_hashes))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Whether `wallet` has a shielded artifact, archived or not, for the
    /// transition `st_hash`; an error as [`Self::shielded_artifact`]'s.
    #[cfg(test)]
    pub(crate) async fn has_shielded_artifact(
        &self,
        wallet: WalletId,
        st_hash: [u8; 32],
    ) -> Result<bool, String> {
        let artifacts = self.shielded_artifacts(wallet).await?;
        Ok(artifacts.iter().any(|a| a.st_hash == Some(st_hash)))
    }

    /// Marks the shielded spend `activity` of `wallet`, of unknown result
    /// and with no record of the library's, built on `anchor` and spending
    /// `nullifiers` (schema 10, DEC-1057), in dispatch.sqlite
    /// (`synchronous=FULL`). On the blocking pool.
    pub(crate) async fn record_unrecorded_spend(
        &self,
        wallet: WalletId,
        activity: [u8; 32],
        anchor: [u8; 32],
        nullifiers: Vec<[u8; 32]>,
    ) -> Result<(), String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || {
                backend.record_unrecorded_spend(&wallet.0, &activity, &anchor, &nullifiers)
            })
            .await
            .map_err(|e| e.to_string())?
    }

    /// Marks the fork's held spends `holds` (DEC-1057), each once. A wallet
    /// of one not marked is held for the session instead
    /// ([`Self::marks_unrecorded`]). On the blocking pool.
    pub(crate) async fn import_fork_holds(&self, holds: Vec<dw_appdb::dispatch::ForkHold>) {
        if holds.is_empty() {
            return;
        }
        let wallets: BTreeSet<WalletId> = holds.iter().map(|h| WalletId(h.wallet)).collect();
        let imported: Result<usize, String> = async {
            let backend = self.journal.get().ok_or("the journal is closed")?;
            (self.rt)
                .spawn_blocking(move || backend.import_fork_holds(&holds))
                .await
                .map_err(|e| e.to_string())?
        }
        .await;
        match imported {
            Ok(n) => tracing::info!(marked = n, "the fork's held shielded spends are marked"),
            Err(e) => {
                tracing::error!(error = %e, "the fork's held shielded spends were not marked; their wallets are held");
                self.hold_fork_wallets(Some(wallets));
            }
        }
    }

    /// Holds `wallets` for the session as marked ([`Self::marks_unrecorded`]);
    /// `None` holds every wallet.
    pub(crate) fn hold_fork_wallets(&self, wallets: Option<BTreeSet<WalletId>>) {
        let mut held = (self.fork_held.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        match (wallets, held.as_mut()) {
            (Some(wallets), Some(held)) => held.extend(wallets),
            (Some(_), None) => {}
            (None, _) => *held = None,
        }
    }

    /// The marked shielded spends of `wallet` (schema 10); none while the
    /// journal is not open (nothing can be marked then). On the blocking
    /// pool.
    pub(crate) async fn unrecorded_spends(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<dw_appdb::dispatch::UnrecordedSpend>, String> {
        let Some(backend) = self.journal.get() else {
            return Ok(Vec::new());
        };
        (self.rt)
            .spawn_blocking(move || backend.unrecorded_spends(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Whether `wallet` has a marked shielded spend; `true` when the
    /// markers cannot be read (fail closed).
    pub(crate) async fn marks_unrecorded(&self, wallet: WalletId) -> bool {
        if (self.fork_held.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_none_or(|held| held.contains(&wallet))
        {
            return true;
        }
        match self.unrecorded_spends(wallet).await {
            Ok(markers) => !markers.is_empty(),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend markers could not be read");
                true
            }
        }
    }

    /// Flags `nullifiers` of `wallet` seen spent, from a proved scan or a
    /// proved result as the persister accepted it, and clears each marker
    /// all of whose are (DEC-1057). Synchronous: the persister's tap calls
    /// it inline.
    pub(crate) fn note_spent_nullifiers(&self, wallet: WalletId, nullifiers: &[[u8; 32]]) {
        let Some(backend) = self.journal.get() else {
            return;
        };
        log_spent_noted(wallet, backend.note_spent_nullifiers(&wallet.0, nullifiers));
    }

    /// [`Self::note_spent_nullifiers`] on the blocking pool, for an async
    /// caller.
    pub(crate) async fn note_spent_nullifiers_off_thread(
        &self,
        wallet: WalletId,
        nullifiers: Vec<[u8; 32]>,
    ) {
        let Some(backend) = self.journal.get() else {
            return;
        };
        let noted = (self.rt)
            .spawn_blocking(move || backend.note_spent_nullifiers(&wallet.0, &nullifiers))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        log_spent_noted(wallet, noted);
    }

    /// The open journal's `synchronous` pragma (2 = FULL), which the
    /// markers are written under.
    #[cfg(test)]
    pub(crate) fn journal_synchronous(&self) -> Option<i64> {
        self.journal.get().and_then(|j| j.synchronous())
    }

    /// The shielded spends of `wallet` on record (schema 9),
    /// `(activity, transition)`. On the blocking pool.
    #[cfg(test)]
    pub(crate) async fn shielded_redrives(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<super::fence::ShieldedRedrive>, String> {
        let backend = self.journal.get().ok_or("the journal is closed")?;
        (self.rt)
            .spawn_blocking(move || backend.shielded_redrives(&wallet.0))
            .await
            .map_err(|e| e.to_string())?
    }

    /// The funding step whose call of this process may have signed tracked
    /// row `row` of `wallet` while its record is not durable yet (§2a.7):
    /// a caller that resumes a row itself (DP1-02's outpoint calls) must
    /// not resume it while this is `Some`, as P2b's own pass does not
    /// ([`unrecorded_signer`]).
    pub(crate) fn unrecorded_signer_of(
        &self,
        wallet: WalletId,
        row: &TrackedRow,
    ) -> Option<String> {
        self.with_j(|i, _| unrecorded_signer(i, wallet, row))
    }

    /// The inputs of the asset locks the calls of `wallet`'s funding steps
    /// signed ([`SignedLock`]) whose step reads neither `Sent` nor
    /// `NotSent` (review Opus O-2). A lock whose row is gone (a rejected
    /// broadcast, a sweep, a restore) is reserved by no one, and a payment,
    /// CoinJoin pass or another funding that spends one of its inputs
    /// leaves Repair's self-spend no input of it to take: the step would
    /// read `MaybeSent` for good. The coin snapshot holds them from every
    /// build but Repair's until the step resolves. J is a leaf, so this is
    /// read like the tracked rows' inputs.
    pub(crate) fn unresolved_lock_inputs(&self, wallet: WalletId) -> HashSet<OutPoint> {
        self.with_j(|i, _| {
            let mut out = HashSet::new();
            for step in i.fence.funding_steps_of(&wallet) {
                if !matches!(
                    funding_status(i, wallet, &step),
                    Some(DispatchState::Sent | DispatchState::NotSent)
                ) {
                    (i.fence.signed_locks(&wallet, &step).iter())
                        .for_each(|l| out.extend(l.inputs.iter().copied()));
                }
            }
            out
        })
    }

    /// The locks of `wallet` that can't confirm any more: a payment of Repair
    /// in a ChainLocked block spent a coin of each ([`repaired`]), which a
    /// restart still knows. Nothing holds their other coins.
    pub(crate) fn locks_taken_back(&self, wallet: WalletId) -> HashSet<Txid> {
        self.with_j(|i, _| locks_taken_back(i, wallet))
    }

    /// Whether the dispatch journal is read: until it is,
    /// [`Self::unresolved_lock_inputs`] knows no hold (review Opus closure
    /// C-1), so the unattended spenders spend nothing.
    pub(crate) fn journal_ready(&self) -> bool {
        self.with_j(|i, _| i.fence.journal == JournalState::Ready)
    }

    /// Whether the dispatch journal is not read (before the session opens,
    /// or after it closes), as opposed to read, or found unopenable or of a
    /// newer schema (which does not clear).
    pub(crate) fn journal_loading(&self) -> bool {
        self.with_j(|i, _| i.fence.journal == JournalState::NotLoaded)
    }

    /// Tests: the journal is still being read, or can't be.
    #[cfg(test)]
    pub(crate) fn unread_journal(&self, loading: bool) {
        self.with_j(|i, _| {
            i.fence.journal = match loading {
                true => JournalState::NotLoaded,
                false => JournalState::Unavailable,
            }
        });
    }

    /// [`Self::unresolved_lock_inputs`] of every wallet with a funding
    /// marker: what `broadcast_psbt`, which names no wallet, refuses.
    pub(crate) fn unresolved_lock_inputs_of_any(&self) -> HashSet<OutPoint> {
        let wallets = self.with_j(|i, _| i.fence.funding_wallets());
        (wallets.into_iter())
            .flat_map(|w| self.unresolved_lock_inputs(w))
            .collect()
    }

    /// `wallet`'s top-up funding steps (`topup/<i>-<k>/funding`) that the
    /// funding gate holds as possibly sent (`MaybeSent`, `WillBeSent`):
    /// each refuses its identity's next top-up (`topup.rs` `next_step`)
    /// until it settles or Repair resolves it (DP1-10 D3). In step order.
    /// `Err` while the dispatch journal is not read, or while a top-up
    /// step's marker cannot be read: the gate still refuses for it, so a
    /// list without it would hide why (as `registration_funding_steps`).
    pub(crate) fn stuck_top_up_steps(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<(String, DispatchState)>, FundingStepsUnavailable> {
        // While its call runs, or writes down that it sent nothing, there is nothing to
        // tell of without a tracked lock.
        self.stuck_steps(wallet, "topup/", top_up_step_order, |i, wallet, step| {
            !i.fence.call_busy(&(wallet, step.to_owned())) || !step_rows(i, wallet, step).is_empty()
        })
    }

    /// The tracked lock of funding `step` while the call that signed it runs.
    /// `None` once it ended, however it did, and where the step's lock isn't
    /// known.
    pub(crate) fn lock_worked_on(&self, wallet: WalletId, step: &str) -> Option<Txid> {
        self.with_j(|i, _| {
            let [lock] = i.fence.signed_locks(&wallet, step) else {
                return None;
            };
            let tracked =
                (i.mode_b.snapshots.get(&wallet)?.rows.iter()).any(|r| r.txid == lock.txid);
            (tracked && funding_call_of(i, wallet, step)).then_some(lock.txid)
        })
    }

    /// `wallet`'s shield funding steps (`shield/<k>/funding`, a shield's or
    /// a drain's) that the funding gate holds as possibly sent, as
    /// [`Self::stuck_top_up_steps`]: each refuses every later shield and
    /// drain (`shielded_pool.rs` `next_step`) until it settles or Repair
    /// resolves it. In step order. A step whose lock was broadcast and
    /// waits for its proof or its apply is not stuck: `pending_shields`
    /// lists that lock and `resume_shield` applies it.
    pub(crate) fn stuck_shield_steps(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<(String, DispatchState)>, FundingStepsUnavailable> {
        self.stuck_steps(wallet, "shield/", shield_step_order, |i, wallet, step| {
            !(step_rows(i, wallet, step).iter()).any(|r| r.status == TrackedStatus::Broadcast)
        })
    }

    /// `wallet`'s "Add from Dash wallet" steps (`paddr/<k>/funding`) that
    /// the funding gate holds as possibly sent, as
    /// [`Self::stuck_shield_steps`]: each refuses every later add
    /// (`platform_fund.rs` `next_step`).
    pub(crate) fn stuck_fund_steps(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<(String, DispatchState)>, FundingStepsUnavailable> {
        self.stuck_steps(wallet, "paddr/", fund_step_order, |i, wallet, step| {
            !(step_rows(i, wallet, step).iter()).any(|r| r.status == TrackedStatus::Broadcast)
        })
    }

    fn stuck_steps(
        &self,
        wallet: WalletId,
        prefix: &str,
        order: fn(&str) -> (u32, u32),
        stuck: fn(&Inner, WalletId, &str) -> bool,
    ) -> Result<Vec<(String, DispatchState)>, FundingStepsUnavailable> {
        self.with_j(|i, _| {
            if i.fence.journal != JournalState::Ready
                || (i.fence.unreadable_funding.iter())
                    .any(|(w, s)| *w == wallet && s.starts_with(prefix))
            {
                return Err(FundingStepsUnavailable);
            }
            let mut out: Vec<(String, DispatchState)> = (i.fence.funding_steps_of(&wallet))
                .into_iter()
                .filter(|s| s.starts_with(prefix))
                .filter_map(|s| match funding_gate(i, wallet, &s) {
                    Some(FundingBlock::Step(Some(
                        state @ (DispatchState::MaybeSent | DispatchState::WillBeSent),
                    ))) if stuck(i, wallet, &s) => Some((s, state)),
                    _ => None,
                })
                .collect();
            out.sort_by(|(a, _), (b, _)| (order(a), a).cmp(&(order(b), b)));
            Ok(out)
        })
    }

    /// Every registration funding step of `wallet` (`registration/<draft>/
    /// funding`) with a standing marker, as DP1-02 reads them (PA-1; its
    /// ownership model §3.1), in one J step, by draft: standing, `Sent`, or
    /// resolved by Repair with its dead locks. `Err` while the dispatch
    /// journal is not read, or while a registration step's marker cannot
    /// be read (a funding type or a draft id this build does not know): an
    /// empty or partial list would read a claimed step unclaimed (review
    /// Opus O-3, P2b r5 validator).
    pub(crate) fn registration_funding_steps(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<FundingStepView>, FundingStepsUnavailable> {
        self.with_j(|i, _| {
            if i.fence.journal != JournalState::Ready
                || (i.fence.unreadable_funding.iter())
                    .any(|(w, s)| *w == wallet && s.starts_with("registration/"))
            {
                return Err(FundingStepsUnavailable);
            }
            let mut out = Vec::new();
            for step in i.fence.funding_steps_of(&wallet) {
                let draft = (step.strip_prefix("registration/"))
                    .and_then(|r| r.strip_suffix("/funding"))
                    .and_then(|d| d.parse::<i64>().ok());
                if !step.starts_with("registration/") {
                    continue;
                }
                let info = i.fence.call_step_info(&wallet, &step);
                let (Some(draft), Some(key)) = (draft, info.funding) else {
                    return Err(FundingStepsUnavailable);
                };
                let locks = i.fence.signed_locks(&wallet, &step);
                let txids: Vec<Txid> = locks.iter().map(|l| l.txid).collect();
                let (signed, dead) = if repaired(i, wallet, &step) {
                    (Vec::new(), txids)
                } else {
                    (txids, Vec::new())
                };
                out.push(FundingStepView {
                    draft,
                    key,
                    status: funding_status(i, wallet, &step),
                    signed,
                    dead,
                    durable_record: info.durable_record,
                    recording: locks.iter().any(|l| !l.durable),
                    released_at: info.released,
                });
            }
            out.sort_by_key(|v| v.draft);
            Ok(out)
        })
    }

    /// Whether a lock `wallet` stores now may carry a funding call's
    /// signature: one of its funding calls runs, or one that released a
    /// signature ended in this process (its library call may outlive the
    /// permit; §2a.7).
    pub(crate) fn funding_signatures_out(&self, wallet: WalletId) -> bool {
        self.with_j(|i, _| {
            (i.calls.values().filter_map(|r| r.funding.as_ref()))
                .chain(&i.fence.ended_funding)
                .any(|f| f.wallet == wallet)
        })
    }

    /// Whether a running call of `wallet` holds a coin fence (tests).
    #[cfg(test)]
    pub(crate) fn call_holds_fence(&self, wallet: WalletId) -> bool {
        self.with_j(|i, _| {
            i.calls
                .values()
                .any(|r| r.fence.as_ref().is_some_and(|f| f.wallet_id() == wallet))
        })
    }

    /// Whether tracked row `txid` of `wallet` was resumed this session.
    #[cfg(test)]
    pub(crate) fn resumed(&self, wallet: WalletId, txid: Txid) -> bool {
        self.with_j(|i, _| i.mode_b.resumed.contains(&(wallet, txid)))
    }

    /// The catch-up's resume pass (H6 part 2) resumed tracked row `txid`
    /// this session: it no longer blocks the wallet's funding calls.
    pub fn note_resumed(&self, wallet: WalletId, txid: Txid) {
        self.with_j(|i, fx| {
            i.mode_b.note_resumed(wallet, txid);
            fx.notify();
        });
    }
}

/// The real evidence source: the session's platform wallets and its
/// `app.sqlite`. Holds the session weakly (the session owns the table).
pub(crate) struct SessionTracked {
    pub(crate) session: Weak<NetworkSession>,
}

#[async_trait]
impl TrackedLocks for SessionTracked {
    async fn rows(&self, wallet: WalletId) -> Option<Vec<TrackedRow>> {
        let session = self.session.upgrade()?;
        let w = session.wallet(&wallet).await.ok()?;
        #[cfg(test)]
        {
            let hold = session.leases.test_hold_rows.lock().unwrap().take();
            if let Some(held) = hold {
                let _ = held.send(());
                std::future::pending::<()>().await;
            }
        }
        let least = credit_costs::registration_least(&session);
        let cleared = registration_look::cleared(&session, wallet);
        // Not `list_tracked_locks`: it reads a wallet whose info is gone
        // (a removal in flight) as no rows, which would read `None` for a
        // funded step. Here that is unknown: the snapshot stays.
        let wm = w.wallet_manager().read().await;
        let info = wm.get_wallet_info(&w.wallet_id())?;
        // The wallet's own identities (never observed contacts), by id.
        let identities: HashMap<Identifier, u32> = info
            .identity_manager
            .wallet_managed_identities(&w.wallet_id())
            .filter_map(|m| Some((m.identity.id(), m.identity_index?)))
            .collect();
        #[cfg_attr(not(test), expect(unused_mut, reason = "tests add rows"))]
        let mut rows: Vec<TrackedRow> = info
            .tracked_asset_locks
            .values()
            .map(|lock| (lock, attributed_row(lock, &identities)))
            // Final, of no step's index and of no use to any, or used and
            // looked into (`registration_look`): a step that lost its marker
            // may fund past it.
            .filter(|(lock, row)| {
                row.trusted
                    || !row.status.proved()
                    || !(credit_costs::makes_no_identity(lock, least)
                        || cleared.contains(&lock.out_point))
            })
            .map(|(_, row)| row)
            .collect();
        #[cfg(test)]
        rows.extend(
            (session.leases.test_rows.lock().unwrap().get(&wallet))
                .into_iter()
                .flatten()
                .cloned(),
        );
        Some(rows)
    }

    async fn drafts(&self, wallet: WalletId) -> Option<Vec<DraftKey>> {
        let session = self.session.upgrade()?;
        let id = wallet.to_string();
        let drafts = session
            .appdb_op(move |db| db.registration_identity_indices(&id))
            .await
            .ok()?;
        Some(
            drafts
                .into_iter()
                .map(|(draft, index)| DraftKey::registration(draft, index))
                .collect(),
        )
    }

    async fn chain_locked(&self, wallet: WalletId, txid: &[u8; 32]) -> bool {
        let Some(session) = self.session.upgrade() else {
            return false;
        };
        let Ok(w) = session.wallet(&wallet).await else {
            return false;
        };
        let mut bytes = *txid;
        bytes.reverse();
        let txid = Txid::from_byte_array(bytes);
        // Not `state()`, which panics on a wallet whose info is gone.
        let wm = w.wallet_manager().read().await;
        wm.get_wallet_info(&w.wallet_id())
            .is_some_and(|info| crate::coins::tx_chain_locked(&info.core_wallet, &txid))
    }

    async fn stored(&self, wallet: WalletId, txid: Txid) -> Option<bool> {
        let live = self.session.upgrade()?.live().ok()?;
        // Every lock the engine funds has one credit output.
        match live
            .persister
            .asset_lock_status(&wallet.0, &OutPoint::new(txid, 0))
        {
            Ok(status) => Some(status.is_some()),
            Err(e) => {
                tracing::warn!(%txid, error = %e, "reading a lock's stored row");
                None
            }
        }
    }

    async fn consumed(&self, wallet: WalletId) -> HashSet<Txid> {
        use crate::platform::unfinished::LockKindId;
        use crate::platform::unfinished_locks::{Mark, marks_of};
        let Some(session) = self.session.upgrade() else {
            return HashSet::new();
        };
        let mut consumed = HashSet::new();
        for kind in [LockKindId::Shielded, LockKindId::PlatformAddress] {
            let used = marks_of(&session, wallet, kind, Mark::Used).await;
            consumed.extend(used.into_iter().map(|at| at.txid));
        }
        consumed
    }
}

/// The pin can spawn a readiness retry after its attempt returns. A private
/// current-thread runtime ties that retry to the attempt and the abandon gate.
pub(super) async fn await_asset_lock_resume<T: Send + 'static>(
    gate: tokio::sync::OwnedRwLockReadGuard<()>,
    resume: impl std::future::Future<Output = T> + Send + 'static,
) -> Result<T, crate::EngineError> {
    let (_cancel, mut cancelled) = tokio::sync::oneshot::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _gate = gate;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancelled => Err(crate::EngineError::Internal("asset-lock resume cancelled".into())),
                result = resume => Ok(result),
            }
        })
    })
    .await?
}

#[async_trait]
impl Resumer for SessionTracked {
    async fn wallets(&self) -> Vec<WalletId> {
        let Some(session) = self.session.upgrade() else {
            return Vec::new();
        };
        let Ok(manager) = session.manager() else {
            return Vec::new();
        };
        manager
            .wallet_ids()
            .await
            .into_iter()
            .map(WalletId)
            .collect()
    }

    async fn resume(&self, wallet: WalletId, txid: Txid) -> Resumed {
        use platform_wallet::PlatformWalletError as E;
        let Some(session) = self.session.upgrade() else {
            return Resumed::NotRun;
        };
        if session.wallet_platform_held(wallet) {
            return Resumed::NotRun;
        }
        #[cfg(test)]
        session.leases.stops.at_pass().await;
        let Ok(w) = session.wallet(&wallet).await else {
            return Resumed::NotRun;
        };
        let out_point = {
            let wm = w.wallet_manager().read().await;
            let Some(info) = wm.get_wallet_info(&w.wallet_id()) else {
                return Resumed::NotRun;
            };
            info.tracked_asset_locks
                .keys()
                .find(|op| op.txid == txid)
                .copied()
        };
        // No longer tracked: nothing to resume, and nothing to wait for.
        let Some(out_point) = out_point else {
            return Resumed::Ran;
        };
        let gate = match session.asset_lock_resume_gate(&w, txid).await {
            Ok(Some(gate)) => gate,
            Ok(None) => return Resumed::Suppressed,
            Err(_) => return Resumed::NotRun,
        };
        match own_address_end::for_sending(&session, &w, txid).await {
            Ok(()) => {}
            Err(
                CreditsError::PreflightRefused
                | CreditsError::Platform(PlatformError::RulesUnsupported),
            ) => {
                tracing::debug!(wallet_id = %wallet, %txid, "an Add's lock is not sent: Platform credits what it pays no more, or runs rules this build does not know");
                return Resumed::Suppressed;
            }
            Err(CreditsError::Platform(PlatformError::Unavailable)) => {
                return Resumed::PlatformSilent;
            }
            Err(_) => return Resumed::NotRun,
        }
        #[cfg(not(test))]
        let wait = None;
        #[cfg(test)]
        let wait = *session.platform.resume_wait.lock().unwrap();
        #[cfg(test)]
        let await_asset_lock_resume = {
            let stops = Arc::clone(&session.leases.stops);
            let state = Arc::clone(w.wallet_manager());
            move |gate, resume| await_asset_lock_resume(gate, stops.watched(txid, state, resume))
        };
        drop(session);
        match await_asset_lock_resume(gate, async move {
            w.asset_locks().resume_asset_lock(&out_point, wait).await
        })
        .await
        {
            Ok(Ok(_) | Err(E::AssetLockNotTracked(_))) => Resumed::Ran,
            Ok(Err(E::WalletNotFound(_))) | Err(_) => Resumed::NotRun,
            Ok(Err(e)) => {
                // The attempt ran (pin semantics); the row stays tracked and
                // the next pass resumes it again.
                tracing::info!(wallet_id = %wallet, %txid, error = %e, "the catch-up's resume of a tracked asset lock did not settle it");
                match crate::platform::errors::library_reason(e) {
                    E::Sdk(_) => Resumed::PlatformSilent,
                    _ => Resumed::Ran,
                }
            }
        }
    }
}

/// What [`NetworkSession::resume_asset_lock_once`] did.
#[derive(Debug)]
pub(crate) enum ResumedOnce {
    /// The lock was abandoned.
    Stopped,
    /// An Add's lock that Platform doesn't credit, or doesn't answer for
    /// ([`own_address_end::for_sending`]).
    Held(CreditsError),
    Ran(Result<(), Box<platform_wallet::PlatformWalletError>>),
}

impl NetworkSession {
    /// A saved abandon leaves the row tracked for Repair and SPV events. It
    /// stands no longer once the network has settled the lock all the same
    /// (`crate::settled`): key-wallet, which tells the ChainLock of a record it
    /// has, gets its record back first, and never beside an abandon, which holds
    /// the gate. An abandoned one whose record does not read is asked about again later
    /// and holds up no other funding meanwhile.
    pub(crate) async fn asset_lock_resume_gate(
        &self,
        wallet: &platform_wallet::PlatformWallet,
        txid: Txid,
    ) -> Result<Option<tokio::sync::OwnedRwLockReadGuard<()>>, crate::EngineError> {
        let id = WalletId(wallet.wallet_id());
        let gate = self.asset_lock_gate(id, txid).read_owned().await;
        let recalled = self.recall(wallet, txid).await;
        if let Err(e) = &recalled {
            tracing::warn!(wallet_id = %id, %txid, error = %e, "a tracked asset lock is resumed later: its record does not read");
        }
        if self.read_abandon_mark(id, txid).await? {
            // Settled or not: a resume without its record could send it.
            if recalled.is_err() {
                self.hub.awaits_evidence.note(id);
                return Ok(None);
            }
            if !self.network_settled(id, txid).await {
                return Ok(None);
            }
        }
        recalled?;
        Ok(Some(gate))
    }

    /// One resume of the lock at `outpoint`, unless it is not to be sent.
    pub(crate) async fn resume_asset_lock_once(
        self: &Arc<Self>,
        wallet: Arc<platform_wallet::PlatformWallet>,
        outpoint: dashcore::OutPoint,
        timeout: std::time::Duration,
    ) -> Result<ResumedOnce, crate::EngineError> {
        let Some(gate) = self.asset_lock_resume_gate(&wallet, outpoint.txid).await? else {
            return Ok(ResumedOnce::Stopped);
        };
        if let Err(held) = own_address_end::for_sending(self, &wallet, outpoint.txid).await {
            tracing::info!(%outpoint, error = %held, "an Add's lock is not sent");
            return Ok(ResumedOnce::Held(held));
        }
        await_asset_lock_resume(gate, async move {
            wallet
                .asset_locks()
                .resume_asset_lock(&outpoint, Some(timeout))
                .await
                .map(drop)
        })
        .await
        .map(|ran| ResumedOnce::Ran(ran.map_err(Box::new)))
    }

    /// E0-04 §2a.3's `fee_bound_worst` for a lock of `duffs`: the most it
    /// costs from the coins it takes ([`CoinSnapshot::lock_coins`]).
    /// The permit refuses a build that costs more
    /// ([`super::CallPermit::funding_signer`]). Computed outside J; the
    /// funding gate only compares.
    ///
    /// [`CoinSnapshot::lock_coins`]: crate::coins::CoinSnapshot::lock_coins
    pub(crate) async fn fee_bound_worst(
        &self,
        wallet_id: WalletId,
        duffs: u64,
    ) -> Result<u64, PlatformError> {
        let fence = self.coin_fence(wallet_id).await?;
        Ok(self.fenced_coins(&fence).await?.lock_coins(duffs).1)
    }

    /// [`Self::fee_bound_worst`] with whether the lock needs more coins than
    /// it may spend.
    pub(crate) async fn lock_fee(
        &self,
        wallet_id: WalletId,
        duffs: u64,
    ) -> Result<LockFee, PlatformError> {
        let fence = self.coin_fence(wallet_id).await?;
        let policy = self.fenced_coins(&fence).await?.funding_policy();
        let lock = crate::fees::asset_lock_coins(&policy.free, duffs);
        Ok(LockFee {
            duffs: lock.fee,
            too_many: lock.too_many(),
        })
    }

    /// Takes a Mode B funding call's permit (§2a.3): the quote is `amount`
    /// plus its `fee_bound_worst`, the wallet's tracked rows are
    /// read first, so the gate decides on fresh rows, and the step's marker
    /// is durable when it returns. DP1-02's registration and top-up
    /// funding take their permits here.
    ///
    /// `fence` is the wallet's coin fence ([`Self::coin_fence`]) the
    /// caller's coin policy check ran under ([`Self::fenced_coins`]): the
    /// permit keeps it until the library has tracked the lock it signed
    /// (`Built`, whose inputs then read reserved) or the call ends
    /// ([`super::call::CallFunding`]), so no coin locked after the check
    /// is signed by the call: "Lock unspent" waits for it. Refused, the
    /// fence is released with the refusal. While the permit holds it, the
    /// caller asks for no coin fence of the wallet (it would wait for
    /// itself) and reads no coins through one.
    ///
    /// Of a refused step, the code names the step: `broadcast_unknown`
    /// (`MaybeSent`), `will_be_sent` (`WillBeSent`), or `invalid_argument`
    /// (a funded step, or a marker a self-spend resolved: a new funding
    /// needs a new draft).
    ///
    /// Refused `invalid_argument` before anything is charged or marked
    /// (review M-3, M-4): a step that is no funding step; a top-up step
    /// whose `key` is no `IdentityTopUp` key, a shield step (0.1 E1)
    /// whose `key` is no `AssetLockShieldedAddressTopUp` key, or a Platform
    /// address fund step (0.2) whose `key` is no `AssetLockAddressTopUp`
    /// key; a registration step whose
    /// `key` is not its draft's own (`DraftKey`, from `app.sqlite`), or
    /// whose draft has no known key: a row under another key would be
    /// found by neither the marker nor the draft; and a `fence` of another
    /// wallet. A top-up, shield or fund step needs no draft: its rows are
    /// its own signed locks (module doc), and none of those flows calls a
    /// step again unless it reads `None` or `NotSent` (`topup.rs`,
    /// `shielded_pool.rs`, `platform_fund.rs`).
    pub async fn funding_call_permit(
        &self,
        lease: &Lease,
        label: impl Into<String>,
        amount: u64,
        step: String,
        key: FundingKey,
        fence: CoinFence,
    ) -> Result<CallPermit, PlatformError> {
        self.quoted_funding_call_permit(lease, label, amount, None, step, key, fence)
            .await
    }

    /// [`Self::funding_call_permit`] for a drain of the CoinJoin account or
    /// a Core Max: the lock's fee comes out of its inputs, so the
    /// quote is `inputs_duffs`, their sum, with no fee bound added. The coins
    /// that stay are locked for the build.
    pub(crate) async fn drain_call_permit(
        &self,
        lease: &Lease,
        label: impl Into<String>,
        inputs_duffs: u64,
        step: String,
        key: FundingKey,
        fence: CoinFence,
    ) -> Result<CallPermit, PlatformError> {
        check_funding_call(lease, &step, key, &fence)?;
        let snapshot = self.fenced_coins(&fence).await?;
        self.exclude_funding_under_fence(&fence, &snapshot).await?;
        self.quoted_funding_call_permit(lease, label, inputs_duffs, Some(0), step, key, fence)
            .await
    }

    /// [`Self::funding_call_permit`] for a lock of coins the user chose
    /// (`coin_choice.rs`): the quote is `amount` plus `fee_bound`, the fee
    /// bound of `coins`, those of them it takes. The others stay locked until
    /// `fence` drops (`None`, for tests: they don't).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn chosen_call_permit(
        &self,
        lease: &Lease,
        label: impl Into<String>,
        (amount, fee_bound): (u64, u64),
        coins: Option<&[OutPoint]>,
        step: String,
        key: FundingKey,
        fence: CoinFence,
    ) -> Result<CallPermit, PlatformError> {
        if let Some(coins) = coins {
            let snapshot = self.fenced_coins(&fence).await?;
            self.exclude_unchosen_under_fence(&fence, &snapshot, &coins.iter().copied().collect())
                .await?;
        }
        self.quoted_funding_call_permit(lease, label, amount, Some(fee_bound), step, key, fence)
            .await
    }

    /// The permit of all three. `fee_bound_worst` the amount's when `None`:
    /// the wallet's other coins then stay locked until `fence` drops.
    #[allow(clippy::too_many_arguments)]
    async fn quoted_funding_call_permit(
        &self,
        lease: &Lease,
        label: impl Into<String>,
        amount: u64,
        fee_bound_worst: Option<u64>,
        step: String,
        key: FundingKey,
        fence: CoinFence,
    ) -> Result<CallPermit, PlatformError> {
        let own_key = check_funding_call(lease, &step, key, &fence)?;
        let refuse = |detail: String| Err(PlatformError::InvalidArgument { detail });
        let wallet = lease.wallet();
        let fee_bound_worst = match fee_bound_worst {
            Some(bound) => bound,
            None => {
                let snapshot = self.fenced_coins(&fence).await?;
                let (coins, fee) = snapshot.lock_coins(amount);
                self.exclude_unchosen_under_fence(&fence, &snapshot, &coins)
                    .await?;
                fee
            }
        };
        if !self.leases.refresh_funding(wallet).await {
            return Err(LeaseError::FundingBlocked(FundingBlock::RowsUnknown).into());
        }
        match self.leases.draft_key(wallet, &step) {
            _ if own_key => {}
            Some(d) if d.matches(&key) => {}
            Some(_) => return refuse(format!("{key:?} is not the funding key of {step}'s draft")),
            None => return refuse(format!("{step}'s draft has no funding key")),
        }
        let quote = FundingQuote {
            amount,
            fee_bound_worst,
        };
        lease
            .call_permit_step_fenced(
                label,
                Some(quote.into()),
                CallStep::Funding {
                    step: step.clone(),
                    key,
                },
                Some(fence),
            )
            .await
            .map_err(|e| match e {
                LeaseError::FundingBlocked(FundingBlock::Step(Some(DispatchState::MaybeSent))) => {
                    PlatformError::BroadcastUnknown { artifact: step }
                }
                LeaseError::FundingBlocked(FundingBlock::Step(Some(DispatchState::WillBeSent))) => {
                    PlatformError::WillBeSent { artifact: step }
                }
                e => e.into(),
            })
    }
}

/// Refuses a funding call whose fence, step or key is another's; whether the
/// step has a funding key of its own, so that it needs no draft's.
fn check_funding_call(
    lease: &Lease,
    step: &str,
    key: FundingKey,
    fence: &CoinFence,
) -> Result<bool, PlatformError> {
    let refuse = |detail: String| Err(PlatformError::InvalidArgument { detail });
    if fence.wallet_id() != lease.wallet() {
        return refuse("the coin fence is another wallet's".into());
    }
    if !is_funding_step(step) {
        return refuse(format!("{step} is not a funding step"));
    }
    let own_key = if step.starts_with("topup/") {
        Some((AssetLockFundingType::IdentityTopUp, "top-up"))
    } else if step.starts_with("shield/") {
        Some((
            AssetLockFundingType::AssetLockShieldedAddressTopUp,
            "shield",
        ))
    } else if step.starts_with("paddr/") {
        Some((
            AssetLockFundingType::AssetLockAddressTopUp,
            "Platform address fund",
        ))
    } else {
        None
    };
    if let Some((funding_type, flow)) = own_key
        && key.funding_type != funding_type
    {
        return refuse(format!("{key:?} is no {flow}'s funding key"));
    }
    Ok(own_key.is_some())
}

/// Logs what [`LeaseTable::note_spent_nullifiers`] did: each marker cleared,
/// or the failure.
fn log_spent_noted(wallet: WalletId, noted: Result<Vec<[u8; 32]>, String>) {
    match noted {
        Ok(cleared) => {
            for activity in cleared {
                tracing::info!(
                    wallet_id = %wallet,
                    activity = %hex::encode(activity),
                    "a marked shielded spend's notes are all spent"
                );
            }
        }
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend markers were not updated");
        }
    }
}
