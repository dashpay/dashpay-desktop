//! Shielded funds (0.1 E1; m4-dashpay-engine §2.13, §7 item 72) over
//! platform-wallet's `wallet::shielded`, behind the facade calls of
//! `shielded.rs`. Not part of the facade.
//!
//! - **Keys.** The wallet's Orchard account 0 (`dw_vault::SHIELDED_ACCOUNT`,
//!   platform-wallet's ZIP-32 `m_orchard/32'/coin'/0'`). Its full viewing
//!   key is bound to the library's network coordinator (configured over
//!   `shielded.sqlite` in the network directory) the first time a call or
//!   the Platform start finds the wallet unbound: from the row the library
//!   persisted, else from the vault ([`dw_vault::Vault::shielded_viewing_keys`],
//!   prompt-free only), which is persisted through the session's store
//!   first so a restart rebinds without the vault. The library's bind also
//!   takes each identity's tip account (`SHIELDED_IDENTITY_ACCOUNT_BASE`
//!   plus its index), so their viewing keys are persisted beside account 0's.
//!   The spend authority is derived per spend under a `ShieldedSpend` lease
//!   ([`CallPermit::shielded_keys`]).
//! - **The gate.** Every call but the status reads the network's protocol
//!   version (the SDK's, refreshed by one proved read only while it is
//!   below [`SHIELDED_ACTIVATION_VERSION`]) and refuses below it.
//! - **Spends.** While the library's key set spends are off
//!   ([`ShieldedLib::keyset_spends`]) every spend is `platform.unavailable`
//!   before anything else ([`unhooked`]); the rest of this item is the
//!   spend once they are on. A shielded send
//!   (`shielded_transfer_to_with_keyset`), an unshield to Core
//!   (`shielded_withdraw_to_with_keyset`, Core fee rate 1) and an unshield
//!   to a Platform address (`shielded_unshield_to_with_keyset`) run
//!   one at a time per wallet under the wallet's shielded lock, charged
//!   their quote (credits plus Platform's fee for the notes they take) from
//!   the lease's Credits budget; the key set's release counts as the
//!   permit's signature, so once it is out the quote is kept whatever the
//!   library returns. The library takes the key set the lease released,
//!   never the seed, and refuses one that is not the account's before it
//!   builds or stores anything. Every spend goes through the engine's
//!   dispatch hook ([`EngineDispatch`], set on the coordinator each time
//!   [`coordinator`] configures it): the library stores the signed
//!   transition, unsent, then asks the hook, which lets it be sent only
//!   after the dispatch journal holds its artifact (schema 11: the
//!   activity, Platform's hash of the transition, the kind, the anchor,
//!   the nullifiers of the notes it takes and those it publishes), and
//!   only when those notes are the wallet's and the ones the library
//!   reserved for it. A refusal sends nothing. Without the hook no spend
//!   starts and no pass runs. A first send that fails after the library
//!   stored it is not known to have stayed unsent, nor to be let go of:
//!   while the library still holds its signed transition (it could not
//!   write the spend's end, and a later pass may send it) or holds its
//!   notes with no proof of either outcome, the spend is pending, never
//!   failed; an error only when the library holds neither. A
//!   broadcast whose execution the library could not confirm is
//!   pending, never failed (E0-04 Q15, ruling (c) for 0.1): the library
//!   keeps its notes reserved, its activity row pending and its signed
//!   transition (`shielded_pending_spends` in `shielded.sqlite`), which the
//!   coordinator's sync pass re-sends byte for byte, at most 3 times
//!   (`redrive_pending_spends`), until the scan sees the notes spent (the
//!   row confirms: done) or the prune backstop ends it. Under the hook a
//!   rejection alone settles nothing: a node's answer to a re-send cannot
//!   prove an earlier send never executed, so the library counts the
//!   attempt and keeps the record and its reservations, and the scan or
//!   the prune decides. The prune releases the notes only when they are
//!   all known unspent (the row fails: not executed); otherwise it ends
//!   the spend unresolved and keeps holding them. The spend's outcome and the status name that
//!   transition by Platform's hash of it; a spend stored before any hook was
//!   set is recorded in the 0.1 dispatch journal, while a spend stored under
//!   the hook has its artifact written before its first send. Nothing here
//!   resends. Every pass goes through [`pass`]: admitted only while
//!   the session is open (the supervisor's kick, or [`on_pool`]), only with
//!   the hook set, only while each wallet holding a spend stored before any
//!   hook was set holds its background lease, and only once each such spend
//!   is on record (a spend holds the passes off from its library call
//!   until its call has returned and its outcome is read, so none can find a
//!   spend stored mid-pass). A spend stored under the hook is checked by the
//!   hook at each re-send, lease included; a locked wallet's pass still scans,
//!   and its hooked re-sends wait for the lease at `admit`. Inside the pass
//!   the library asks the hook before each
//!   re-send of a spend stored under it, and the hook allows only one whose
//!   artifact it wrote (same wallet, activity and hash, not settled or
//!   archived), while its wallet holds its background lease and the
//!   session is open; a spend imported from the 0.1 journal, one the
//!   journal does not know and one it cannot read are refused. The
//!   library does not ask about a spend stored before any hook was set (a
//!   0.1 one): the checks before the pass are what holds those. The library's
//!   own loop never runs. A pass admitted before a lock or a close may
//!   still run when the leases drop, as a leased call admitted before a
//!   freeze finishes in its drain: the lock, async or synchronous (the
//!   relock timer's, the console's), a revocation that drops background
//!   leases (a vault operation's, a wallet's removal or unload) and the
//!   close wait for its end ([`drain_passes`], which states the bound), so
//!   no redrive runs after a lock completes or a close returns. A lock
//!   completes at its `LockProgress::Done`, which the async lock's return
//!   also waits for; the synchronous lock (`lock_vault_sync`: dw-ffi's,
//!   the console's, the relock timer's) returns after its own vault gate,
//!   before the drain, so a pass admitted before it may still re-send
//!   until `Done`. The close then seals the coordinator
//!   (`Manager::shutdown`).
//! - **Shields.** Core → Shielded is a top-up's two steps (`topup.rs`): an
//!   asset lock of the Core balance (funding type
//!   `AssetLockShieldedAddressTopUp`, step `shield/<k>/funding`, held at
//!   most once by the dispatch journal as a top-up's), then the library's
//!   `shielded_fund_from_asset_lock` of the proved lock to the account's own
//!   address, signed with the lock's credit key by the lease's uncounted
//!   funding signer. A lock not applied pends (`pending_shields`) and
//!   blocks a new shield until `resume_shield` applies it. An apply whose
//!   transition was signed and then failed may have executed, and
//!   Platform's "already consumed" proves nothing (any node can say it):
//!   such a lock, and one of ours a restore read back from the chain, reads
//!   `consumption_unknown` ("Checking", recorded in `app.sqlite`) and pends
//!   until Platform's proof, of its use where that says enough
//!   (`shield_used.rs`) or of an apply (`resume_shield` again: the same
//!   outpoint, with any proof the library derives for it, never a new lock;
//!   see [`resume`] for those proofs and why Platform executes it at most
//!   once),
//!   but blocks no new shield, since it may never settle (DEC-1045, SR1);
//!   only a refusal before the signature is `NotApplied`. A recovered lock
//!   no shield step signed is history.
//!   Until the dispatch journal is read none of this can be told, so the
//!   shield calls answer `platform.unavailable`. The lock spends at most
//!   [`MAX_LOCK_INPUTS`] coins. Nothing stops a shield partway: the call
//!   runs in [`on_pool`]'s task, which the close waits for and never
//!   aborts, under no engine timeout; the library's own waits are bounded
//!   by its arguments.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, Weak};
use std::time::Duration;

use dash_sdk::platform::Fetch;
use dash_sdk::query_types::{NoParamQuery, ShieldedNotesCount};
use dashcore::{Address, Network, OutPoint, Txid};
use dpp::address_funds::{OrchardAddress, PlatformAddress};
use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::shielded::{ShieldedMemo, compute_minimum_shielded_fee};
use dpp::version::PlatformVersion;
use dw_appdb::dispatch::{
    ArtifactKind, ArtifactOrigin, ArtifactSettled, ArtifactStatus, NewShieldedArtifact,
    TopUpSettled,
};
use dw_vault::{SHIELDED_ACCOUNT, VaultError, VaultSigner};
use key_wallet::wallet::managed_wallet_info::asset_lock_builder::AssetLockFundingAccount;
use platform_wallet::changeset::{
    PlatformWalletChangeSet, PlatformWalletPersistence, ShieldedChangeSet,
};
use platform_wallet::manager::shielded_sync::{
    HostHeightlessSpend, ShieldedPassEvidence, ShieldedSyncPassSummary, WalletShieldedOutcome,
};
use platform_wallet::wallet::asset_lock::AssetLockFunding;
use platform_wallet::wallet::shielded::note_selection::ShieldedFeeKind;
use platform_wallet::wallet::shielded::store::StalePendingSpend;
use platform_wallet::wallet::shielded::{
    CachedOrchardProver, DispatchRefused, NetworkShieldedCoordinator, ShieldedActivityEntry,
    ShieldedActivityKind as Kind, ShieldedActivityStatus as Status, ShieldedBalanceSource,
    ShieldedDirection as Direction, ShieldedDispatch, ShieldedDispatchKind,
    ShieldedDispatchPayload, ShieldedLocalBalanceState, ShieldedNote, ShieldedOutgoingNote,
    ShieldedStore, SubwalletId, compute_activity_id, is_shielded_identity_account,
    sort_activity_for_display,
};
use platform_wallet::{AssetLockFundingType, PlatformWalletError};
use sha2::{Digest, Sha256};

use super::coin_choice::{self, ChoicePlan, ChosenCoins};
use super::core_max::{self, CoreCoins, MaxPlan};
use super::credits::FundAmount;
use super::errors::{PlatformError, ShieldedError, ShieldedStoreClosed, ShieldedSyncWait as Wait};
use super::flows::{BudgetPurpose, FlowKind, GrantRequest};
use super::incoming::{self, MovePurchase, PurchaseSlot};
use super::lease::{CallPermit, FundingKey, Lease, LeaseError};
use super::payments::PaymentSource;
use super::platform_addresses::TopUpIntent;
use super::registration::{RegistrationWait, ShieldedFacts, funding_cap, grant_cap};
use super::registration_flow::{
    FundError, LockInfo, LockStatus, PwLib, RegistrationLib as Reg, Spendable,
};
use super::requests::{leased, write_permit};
use super::restore_hold::JournalHolds;
use super::runtime::guard;
use super::shield_drain::DrainCoin;
use super::shielded::{
    FinishReview, HeldSpend, PendingShield, SHIELDED_ACTIVATION_VERSION, ShieldOutcome,
    ShieldPayee, ShieldQuote, ShieldState, ShieldedAccount, ShieldedActivity, ShieldedActivityKind,
    ShieldedActivityStatus, ShieldedAddress, ShieldedDirection, ShieldedPendingReason,
    ShieldedRefusal, ShieldedScanProgress, ShieldedSpendOutcome, ShieldedSpendQuote,
    ShieldedSpendState, ShieldedStatus, ShieldedSyncInfo, UnrecordedSpend, UnresolvedSpend,
    UnshieldToPlatformOutcome, move_progress,
};
use super::shielded_bound as bound;
use super::shielded_restored::{
    CoreLeg, CoreLegs, Fees, Restored, bounds_of, lock_leg, may_be_paid_from_core, paid_from_core,
    restore, scanned,
};
use super::withdrawal::{Rules, expected_duffs};
use crate::session::Manager;
use crate::{EngineError, MoveStage, NetworkSession, PlatformChange, WalletId};

/// The coordinator's commitment tree, in the network directory.
pub(crate) const SHIELDED_DB_FILE: &str = "shielded.sqlite";
const SHIELDED_STORE_SEEN: &str = "shielded_store_seen";

pub(crate) fn refuse_missing_store(dir: &std::path::Path, wrote: bool) -> Result<(), EngineError> {
    let app_db = dir.join(dw_appdb::APP_DB_FILE);
    if dir.join(SHIELDED_DB_FILE).try_exists()? {
        return Ok(());
    }
    let metadata = match app_db.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if let Some(why) = dw_fs::not_sole(&metadata) {
        return Err(EngineError::Storage(format!(
            "read Shielded store marker: app.sqlite {why}"
        )));
    }
    #[cfg(unix)]
    let app_db = dir.canonicalize()?.join(dw_appdb::APP_DB_FILE);
    let seen = dw_store_upgrade::inspect_live_store(&app_db, |conn| {
        let settings: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'settings_kv')",
            [],
            |r| r.get(0),
        )?;
        if !settings {
            return Ok(false);
        }
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM settings_kv WHERE scope = ?1 AND key = ?2)",
            [dw_appdb::GLOBAL_SCOPE, SHIELDED_STORE_SEEN],
            |r| r.get(0),
        )
    })
    .map_err(|e| {
        if crate::store_upgrade::is_damaged(&e) {
            damaged_store(dir, dw_appdb::APP_DB_FILE, e.to_string(), wrote)
        } else {
            EngineError::RetryableIo(format!("read Shielded store marker: {e}"))
        }
    })?;
    if seen {
        return Err(missing_store(dir, wrote));
    }
    Ok(())
}

fn missing_store(dir: &std::path::Path, wrote: bool) -> EngineError {
    damaged_store(
        dir,
        SHIELDED_DB_FILE,
        "the previously opened Shielded store is missing".into(),
        wrote,
    )
}

fn damaged_store(dir: &std::path::Path, store: &str, detail: String, wrote: bool) -> EngineError {
    crate::store_upgrade::map_error(
        dir,
        crate::store_upgrade::StoreUpgradeStage::Prepare,
        dw_store_upgrade::StoreUpgradeError::SnapshotSourceDamaged {
            store: store.into(),
            detail,
        },
        wrote,
    )
}

pub(crate) fn check_store_presence(
    dir: &std::path::Path,
    appdb: &dw_appdb::AppDb,
) -> Result<(), EngineError> {
    let seen = appdb
        .setting(dw_appdb::GLOBAL_SCOPE, SHIELDED_STORE_SEEN)
        .map_err(|e| EngineError::Storage(format!("read Shielded store marker: {e}")))?
        .is_some();
    match (seen, dir.join(SHIELDED_DB_FILE).try_exists()?) {
        (true, false) => Err(missing_store(dir, false)),
        (false, true) => mark_store_seen(appdb)
            .map_err(|e| EngineError::Storage(format!("write Shielded store marker: {e}"))),
        _ => Ok(()),
    }
}

fn mark_store_seen(appdb: &dw_appdb::AppDb) -> Result<(), dw_appdb::AppDbError> {
    appdb.set_setting_durable(dw_appdb::GLOBAL_SCOPE, SHIELDED_STORE_SEEN, Some("1"))
}

/// The most rows one history page returns.
const MAX_HISTORY: u32 = 500;
/// Orchard's memo field.
pub(super) const MEMO_BYTES: usize = 36;
/// The fewest actions a spend's bundle carries (Orchard pads a one-note
/// spend to two), which the library's selection and fee assume.
pub(crate) const MIN_ACTIONS: usize = 2;
/// The Core fee rate an unshield asks for, Platform's minimum.
pub(super) const CORE_FEE_PER_BYTE: u32 =
    dpp::state_transition::identity_credit_withdrawal_transition::MIN_CORE_FEE_PER_BYTE;
/// How long `resume_shield` waits for a lock's proof.
const RESUME_PROOF_WAIT: Duration = Duration::from_secs(30);
pub(crate) use super::lock_inputs::MAX_INPUTS as MAX_LOCK_INPUTS;
/// How long an apply waits for a ChainLock proof when Platform refuses the
/// lock's InstantSend one (the library's `cl_wait`, `None` being for ever):
/// past it the library answers a timeout, nothing is dropped mid-call, and
/// the lock pends for `resume_shield`.
const APPLY_CHAIN_LOCK_WAIT: Duration = Duration::from_secs(300);

/// One of [`ShieldedLib::held_spends`], with the notes it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hold {
    /// Platform's hash of its transition.
    pub(crate) transition: [u8; 32],
    pub(crate) activity: [u8; 32],
    /// The nullifiers of the notes it spent or may have spent.
    pub(crate) nullifiers: Vec<[u8; 32]>,
}

/// The account's ledger as the library holds it locally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ledger {
    /// Unspent credits less the notes pending spends reserve.
    pub(crate) spendable: u64,
    /// The note-tree position scanned to (exclusive), once a scan completed.
    pub(crate) synced_index: Option<u64>,
}

/// The library's shielded sync loop, as the status reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SyncState {
    pub(crate) syncing: bool,
    pub(crate) last_sync_at: Option<u64>,
    /// The running pass's tree progress, while it runs.
    pub(crate) scan: Option<ShieldedScanProgress>,
    /// The wallet's last pass this session failed.
    pub(crate) last_pass_failed: bool,
    pub(crate) last_pass_failure_reason: Option<&'static str>,
}

/// The rows of a wallet this device recorded ([`super::shielded_kept`]).
#[derive(Default)]
pub(crate) struct KeptRows {
    pub(super) rows: Vec<ShieldedActivityEntry>,
    /// The activity ids of the spends the journal settled executed, read only
    /// while a kept row is pending.
    pub(super) executed: HashSet<[u8; 32]>,
    /// Some of it couldn't be read.
    pub(super) unread: bool,
}

/// platform-wallet's shielded side as these flows use it; [`PwShielded`] is
/// the real one, `shielded_tests.rs` scripts a fake.
pub(crate) trait ShieldedLib: Send + Sync {
    fn network(&self) -> Network;
    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        feature.default_for_core(self.network())
    }
    /// The session runs with Platform: without it no pass runs.
    fn platform_enabled(&self) -> bool {
        true
    }
    /// The network's protocol version as the SDK last proved it; no read.
    fn protocol_version(&self) -> u32;
    /// The version after one proved read of Platform's (the one held when
    /// the read fails).
    fn refresh_protocol_version(&self) -> impl Future<Output = u32> + Send;
    /// [`Self::refresh_protocol_version`], refused while Platform does not answer.
    fn asked_protocol_version(&self) -> impl Future<Output = Result<u32, PlatformError>> + Send;
    /// Binds the account's viewing key when it is not bound (module doc):
    /// not [`ShieldedAccount::Bound`] while neither a persisted key nor a
    /// prompt-free vault has it, which says why.
    fn bind(&self) -> impl Future<Output = Result<ShieldedAccount, PlatformError>> + Send;
    /// The account's default payment address, once bound.
    fn address(&self) -> impl Future<Output = Option<[u8; 43]>> + Send;
    fn owns_address(&self, address: [u8; 43]) -> impl Future<Output = Option<bool>> + Send;
    /// `None` until the ledger is established (bound and restored or
    /// scanned).
    fn ledger(&self) -> impl Future<Output = Result<Option<Ledger>, PlatformError>> + Send;
    /// The notes a spend may select (unspent, not reserved).
    fn unspent(&self) -> impl Future<Output = Result<Vec<ShieldedNote>, PlatformError>> + Send;
    fn accounts(&self) -> impl Future<Output = Vec<u32>> + Send {
        async { vec![SHIELDED_ACCOUNT] }
    }
    fn spend_sources(
        &self,
    ) -> impl Future<Output = Result<BTreeMap<u32, Vec<ShieldedNote>>, PlatformError>> + Send {
        async { Ok(BTreeMap::from([(SHIELDED_ACCOUNT, self.unspent().await?)])) }
    }
    /// The block time, in Unix seconds, up to which the account has scanned the
    /// pool: the newest that Platform had proved as the last whole scan began,
    /// or as the pool was last proved unchanged. A scan can miss the last
    /// blocks before it, where its node is behind. `0` before any.
    fn scanned_until(&self) -> u64 {
        0
    }
    /// Remembers when `rows` were first seen without their notes, by the newest
    /// block time Platform has proved: nothing before it has proved one.
    fn note_missed(&self, _rows: Vec<[u8; 32]>) {}
    /// [`Self::note_missed`]'s times.
    fn missed(&self) -> HashMap<[u8; 32], u64> {
        HashMap::new()
    }
    /// A page of the account's activity, sorted for display.
    fn activity(
        &self,
        offset: u32,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<ShieldedActivityEntry>, PlatformError>> + Send;
    /// The wallet's shield locks and asset-unlock outputs in its Core
    /// history, the legs [`history`] dates restored rows by.
    fn core_legs(&self) -> impl Future<Output = CoreLegs> + Send {
        async { CoreLegs::default() }
    }
    /// The wallet's settled shield locks in its Core history that may have
    /// paid someone else's shielded address: those whose credit output
    /// pays the wallet's shielded funding account, less those the dispatch
    /// journal or its marks name a shield to the wallet itself. The locks
    /// [`history`] ties payments from Core by ([`paid_from_core`]).
    fn paying_locks(&self) -> impl Future<Output = Vec<CoreLeg>> + Send {
        async { Vec::new() }
    }
    /// The rows of the account this device recorded, as the engine keeps
    /// them; what cannot be read is left out.
    fn kept_rows(&self) -> impl Future<Output = KeptRows> + Send {
        async { Default::default() }
    }
    /// Keeps `rows` ([`super::shielded_kept::write`]), best effort.
    fn keep_rows(&self, rows: Vec<ShieldedActivityEntry>) -> impl Future<Output = ()> + Send {
        async move { drop(rows) }
    }
    /// A sync pass of every bound wallet now, past the caught-up cooldown,
    /// Returns the pass outcome, including a local history hold.
    /// `PassOutcome::Ran` means this pass scanned this wallet.
    fn sync_now(&self) -> impl Future<Output = PassOutcome> + Send;
    /// [`Self::sync_now`], waited for no longer than `limit`: it goes on by
    /// itself then, and is no answer yet.
    fn sync_within(&self, limit: std::time::Duration) -> impl Future<Output = PassOutcome> + Send;
    /// The same, ended early for a spend that waits.
    fn sync_yielding(&self) -> impl Future<Output = PassOutcome> + Send {
        self.sync_now()
    }
    /// Asks for a pass like [`Self::sync_now`]'s in the background, and
    /// returns at once; the sync reads say syncing until it ends.
    fn refresh_later(&self);
    fn sync_state(&self) -> SyncState;
    fn prover_ready(&self) -> bool;
    fn token_fee(
        &self,
        _payment: &TokenPayment,
    ) -> impl Future<Output = Result<u64, ShieldedError>> + Send {
        async { Err(PlatformError::Unavailable.into()) }
    }
    fn transfer_token(
        &self,
        _permit: &CallPermit,
        _to: &OrchardAddress,
        _payment: &TokenPayment,
    ) -> impl Future<Output = Result<(), SpendError>> + Send {
        async {
            Err(SpendError::Lease(LeaseError::Vault(
                "token transfers unavailable",
            )))
        }
    }
    fn transfer(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &OrchardAddress,
        credits: u64,
        memo: [u8; MEMO_BYTES],
    ) -> impl Future<Output = Result<(), SpendError>> + Send;
    fn withdraw(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &Address,
        credits: u64,
    ) -> impl Future<Output = Result<(), SpendError>> + Send;
    /// A fresh Core receive address of the wallet, for an unshield to self.
    fn receive_address(&self) -> impl Future<Output = Result<String, PlatformError>> + Send;
    /// Whether `address` is one the wallet derives in an account that holds
    /// funds ([`crate::coins::wallet_funds_address`]), read from the
    /// wallet's keys in memory, not from `app.sqlite`.
    fn owns_core_address(
        &self,
        address: &Address,
    ) -> impl Future<Output = Result<bool, PlatformError>> + Send;
    /// The ids of the account's activity rows.
    fn activity_ids(&self)
    -> impl Future<Output = Result<HashSet<[u8; 32]>, PlatformError>> + Send;
    /// Whether `address` is one the wallet's Platform payment account
    /// derives: a pure read, unlike [`Self::platform_pool`], which hands its
    /// receive address out.
    fn owns_platform_address(
        &self,
        address: &PlatformAddress,
    ) -> impl Future<Output = Result<bool, PlatformError>> + Send;
    /// The protocol fee of a transition of `notes` notes of `kind` that takes
    /// `gross` credits at `version`, as a move reads it before each transition.
    fn transition_fee(
        &self,
        kind: ShieldedFeeKind,
        notes: usize,
        gross: u64,
        version: &PlatformVersion,
    ) -> Result<u64, ShieldedError> {
        bound::fee(kind, notes, gross, version)
    }
    /// Shielded → Platform: the library's keyset unshield
    /// (`shielded_unshield_to_with_keyset`) to the Platform address `to`,
    /// never its seed path.
    fn unshield(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &PlatformAddress,
        credits: u64,
    ) -> impl Future<Output = Result<(), SpendError>> + Send;
    /// Shielded → a new identity (C-funding F11): the library's keyset
    /// create through the dispatch hook, never its seed path, with the
    /// registration keys of `create.index` signed by `permit`'s identity
    /// signer. The id the library returns is not evidence (it may build one
    /// from an unexpected proof): the flow step proves it (F12).
    fn identity_create(
        &self,
        permit: &CallPermit,
        create: &ShieldedCreate,
    ) -> impl Future<Output = Result<(), SpendError>> + Send;
    /// Platform's shielded note count, proved and at most a few minutes
    /// old; `None` when it cannot be read in time (C-funding F16: an
    /// unknown count does not hold a registration back).
    fn pool_notes(&self) -> impl Future<Output = Option<u64>> + Send;
    /// The wallet's Platform payment account, as an unshield to it reads it.
    fn platform_pool(&self) -> impl Future<Output = Result<PlatformPool, PlatformError>> + Send;

    /// The wallet's tracked `AssetLockShieldedAddressTopUp` locks.
    fn shield_locks(&self) -> impl Future<Output = Vec<LockInfo>> + Send;
    /// [`Self::shield_locks`] with what a finish of one reads of its row
    /// and transaction (`unfinished_locks::KindLock`).
    fn shield_lock_rows(
        &self,
    ) -> impl Future<Output = Vec<super::unfinished_locks::KindLock>> + Send;
    /// The locks the wallet's shield steps signed (the dispatch journal's
    /// records); `None` until the journal is read.
    fn own_locks(&self) -> Option<HashSet<Txid>>;
    /// The shield locks whose apply may have executed, unproved: Platform
    /// answered "already consumed", or an apply failed after the lock's
    /// credit key signed its transition ([`Applied::Unknown`]). Kept in
    /// `app.sqlite` across restarts.
    fn unknown_locks(&self) -> impl Future<Output = HashSet<Txid>> + Send;
    /// Records `txid` among [`Self::unknown_locks`].
    fn mark_unknown(&self, txid: Txid) -> impl Future<Output = ()> + Send;
    /// The wallet's locks the dispatch journal records settled.
    fn recorded_settled(&self)
    -> impl Future<Output = Result<HashSet<Txid>, PlatformError>> + Send;
    /// [`Self::recorded_settled`]; none when they cannot be read (the locks
    /// then pend, fail closed).
    fn settled_locks(&self) -> impl Future<Output = HashSet<Txid>> + Send {
        async { self.recorded_settled().await.unwrap_or_default() }
    }
    /// Records the shield lock `txid` settled by a proved apply.
    fn settle(&self, txid: Txid) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// The shield locks Platform proved partly used (a shield refused after
    /// a penalty, `unfinished_shields`): no longer pending shields; only a
    /// recover moves what is left (`unfinished_remainder`).
    fn partly_used(&self) -> impl Future<Output = Result<HashSet<OutPoint>, PlatformError>> + Send;
    /// Platform's proved answer whether the lock at `outpoint` is spent
    /// ([`super::unfinished_locks::proved_spent`]).
    fn spent(
        &self,
        outpoint: OutPoint,
    ) -> impl Future<Output = super::unfinished_locks::SpentRead> + Send;
    /// Whether the engine's dispatch hook is set on the network's
    /// coordinator ([`EngineDispatch`]). Without it the library would send
    /// a spend the engine never accepted.
    fn hooked(&self) -> impl Future<Output = bool> + Send;
    /// Whether the library can spend from the pool's key set with the key
    /// set a lease releases ([`keyset_spends`]): on testnet only; mainnet
    /// stays off until a mainnet funds ruling. While false every spend from
    /// Shielded ([`unhooked`]), its quote and every way into it ([`keyset_closed`]: a
    /// new shield from Core, CoinJoin or the Platform addresses, and the
    /// receive address) refuses `platform.unavailable` first, and the status
    /// says so; finishing a shield already sent, sync and the balance are
    /// unaffected.
    fn keyset_spends(&self) -> bool;
    /// The account's spends whose notes the library holds with no record to
    /// re-send and no proof of either outcome, each by its activity id.
    fn held_spends(&self) -> impl Future<Output = Result<HashSet<[u8; 32]>, PlatformError>> + Send;
    /// Acknowledges the library's outcome of the account's transition
    /// `st_hash`, which lifts its hold on the notes; `false` when there was
    /// none. Only once the journal holds the spend's settlement. Upstream
    /// keeps no such outcome: the library's answer is always `false`.
    fn ack_spend(
        &self,
        st_hash: [u8; 32],
    ) -> impl Future<Output = Result<bool, PlatformError>> + Send;
    /// [`Self::held_spends`] with their activity and held notes, for the
    /// status only.
    fn holds(&self) -> impl Future<Output = Result<Vec<Hold>, PlatformError>> + Send;
    /// Every note of the account, spent ones too.
    fn all_notes(&self) -> impl Future<Output = Result<Vec<ShieldedNote>, PlatformError>> + Send;
    /// [`Self::all_notes`] of account 0 alone, without the tip accounts'.
    fn main_notes(&self) -> impl Future<Output = Result<Vec<ShieldedNote>, PlatformError>> + Send {
        self.all_notes()
    }
    /// The notes the account sent, which its viewing key recovered.
    fn sent_notes(
        &self,
    ) -> impl Future<Output = Result<Vec<ShieldedOutgoingNote>, PlatformError>> + Send;
    /// The history as this install knows it, kept rows included, and what the
    /// pool holds of each spend its journal has, by the spend's activity id:
    /// whatever became of the spend's row.
    fn known_history(&self) -> impl Future<Output = Result<KnownHistory, PlatformError>> + Send;
    /// The payments from the Dash wallet whose row in the history is known,
    /// by lock, with the row's id.
    fn linked_payments(
        &self,
    ) -> impl Future<Output = Result<Vec<(Txid, [u8; 32])>, PlatformError>> + Send;
    /// Keeps `row` as the payment by lock `txid`, durably.
    fn link_payment(
        &self,
        txid: Txid,
        row: ShieldedActivityEntry,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// The pool's fee on a shield, in credits.
    fn shield_fee(&self) -> Result<u64, PlatformError> {
        let rules = rules_at(self.protocol_version()).map_err(|_| PlatformError::Unavailable)?;
        shield_pool_fee(rules).map_err(|_| PlatformError::Unavailable)
    }
    /// The wallet's [`RestClock`], kept in `app.sqlite`.
    fn rest_clock(&self) -> impl Future<Output = Result<RestClock, PlatformError>> + Send;
    /// [`write_rest_clock`] on the wallet's `app.sqlite`.
    fn record_rest(
        &self,
        seen: Vec<[u8; 32]>,
        at: (u64, u64),
        scanned: bool,
    ) -> impl Future<Output = Result<(), PlatformError>> + Send;
    /// The account's spends the library could not confirm and keeps to
    /// re-send.
    fn unresolved(
        &self,
    ) -> impl Future<Output = Result<Vec<UnresolvedSpend>, PlatformError>> + Send;
    /// The account's notes reserved by a spend built on a recorded anchor,
    /// as the library holds them in memory: `(nullifier, anchor,
    /// activity_id, anchor_height)` (`stale_pending_spends`, store.rs:286-293). A spend
    /// reserves them before its broadcast (operations.rs:1840, :2009,
    /// :1661 → :2890-2910) and keeps them on an unknown result.
    fn reservations(
        &self,
    ) -> impl Future<Output = Result<Vec<StalePendingSpend>, PlatformError>> + Send;
    /// The values of the coins a funding may select (those
    /// [`Spendable::duffs`] counts).
    fn coin_values(&self) -> impl Future<Output = Result<Vec<u64>, PlatformError>> + Send;
    fn spendable(&self) -> impl Future<Output = Result<Spendable, PlatformError>> + Send;
    /// E0-04's `fee_bound_worst`: the fee quote of a lock of `duffs`.
    fn fee_bound(&self, duffs: u64) -> impl Future<Output = Result<u64, PlatformError>> + Send;
    /// What holds a funding back (SPV behind, the bring-up not answered).
    fn funding_hold(&self) -> Option<RegistrationWait>;
    /// No peer is connected (`RegistrationLib::no_peers`).
    fn no_peers(&self) -> bool {
        false
    }
    /// Whether the wallet's DashPay bring-up is running (not run yet,
    /// starting, or waiting for the network): a `Startup` hold that clears on
    /// its own.
    fn startup_running(&self) -> bool {
        false
    }
    /// Whether SPV runs: a `Sync` hold of a stopped SPV does not clear on
    /// its own.
    fn spv_running(&self) -> bool {
        true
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
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
    fn wait_proof(
        &self,
        outpoint: OutPoint,
        timeout: Duration,
    ) -> impl Future<Output = Result<(), FundError>> + Send;
    /// ShieldFromAssetLock of the proved lock at `outpoint` to the account's
    /// own address, its proof signed with the lock's credit key.
    fn apply<S>(
        &self,
        outpoint: OutPoint,
        recipient: Option<ShieldRecipient>,
        signer: &S,
    ) -> impl Future<Output = Result<Applied, PlatformError>> + Send
    where
        S: key_wallet::ExtendedPubKeySigner
            + key_wallet::Signer<Error = dw_vault::SignerError>
            + Send
            + Sync;
    /// The script of the tracked lock's credit output at `outpoint`.
    fn credit_script(
        &self,
        _outpoint: OutPoint,
    ) -> impl Future<Output = Option<dashcore::ScriptBuf>> + Send {
        async { None }
    }
    /// "Move mixed coins": the coins of CoinJoin account
    /// 0, read under `fence` (`shield_drain.rs`).
    fn drain_coins(
        &self,
        fence: &crate::coins::CoinFence,
    ) -> impl Future<Output = Result<Vec<DrainCoin>, ShieldedError>> + Send;
    /// Drains CoinJoin account 0 into one shield lock, signed by
    /// `permit`'s funding signer limited to `coins` worth `total_duffs`
    /// ([`super::shield_drain::drain_signer`]): built, tracked, broadcast,
    /// and waited for its proof. A built lock below `minimum_lock_duffs`
    /// is dropped before it is tracked or sent.
    fn fund_drain(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
    /// A Core Max: the funding accounts read under `fence` (`core_max.rs`).
    fn core_coins(
        &self,
        fence: &crate::coins::CoinFence,
    ) -> impl Future<Output = Result<CoreCoins, PlatformError>> + Send;
    /// One shield lock of `coins` worth `total_duffs`, signed under
    /// `permit` (`core_max::fund`).
    fn fund_core_max(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
    /// Coin control: `chosen` as the funding accounts hold them, read under
    /// `fence` (`coin_choice.rs`). With `hold`, every other funding coin
    /// stays out of the library's selection until the fence drops.
    fn chosen_coins(
        &self,
        fence: &crate::coins::CoinFence,
        chosen: &[OutPoint],
        hold: bool,
    ) -> impl Future<Output = Result<ChosenCoins, PlatformError>> + Send;
    /// One shield lock of `duffs` from `coins` alone, signed under `permit`
    /// (`coin_choice::fund`).
    fn fund_chosen(
        &self,
        coins: &[OutPoint],
        duffs: u64,
        permit: &CallPermit,
    ) -> impl Future<Output = Result<OutPoint, FundError>> + Send;
}

/// The wallet's Platform payment account (C-routes C1-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlatformPool {
    /// Its lowest unused address, which an unshield pays when given no `to`.
    pub(crate) receive: PlatformAddress,
    /// Every address of the account the wallet derived.
    pub(crate) addresses: BTreeSet<PlatformAddress>,
}

/// How an apply ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    /// Platform's proved execution.
    Done,
    /// Platform answered that the lock is already consumed: unproved.
    Taken,
    /// The apply failed after the lock's credit key signed its transition:
    /// it may have reached Platform and executed.
    Unknown,
}

/// What a Shielded-funded registration's create spends and makes
/// (C-funding F11, F13): `denomination` of the version's set, the
/// registration keys of the identity slot `index`, and `fallback`, the
/// wallet's own Platform address Platform pays back if it cannot create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShieldedCreate {
    pub(crate) index: u32,
    pub(crate) denomination: u64,
    pub(crate) fallback: PlatformAddress,
}

/// How a library spend failed.
#[derive(Debug)]
pub(crate) enum SpendError {
    /// Before the library ran: the lease's key set (nothing left the vault
    /// for a refusal; a release keeps the quote).
    Lease(LeaseError),
    Library(Box<PlatformWalletError>),
}

impl From<LeaseError> for SpendError {
    fn from(e: LeaseError) -> Self {
        Self::Lease(e)
    }
}

/// The lock serializing the wallet's shielded spends and shields in
/// `session`, shared by every caller while any holds it; Close Wallet and
/// the network close read it as "a shielded call is in flight".
pub(crate) fn wallet_lock(
    session: &NetworkSession,
    wallet: WalletId,
) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks =
        (session.platform.shielded_calls.lock()).unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&wallet).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(wallet, Arc::downgrade(&lock));
    lock
}

// MARK: the gate

/// The network's protocol version, refreshed only while below the
/// activation (the SDK's version only rises).
async fn network_version(lib: &impl ShieldedLib) -> u32 {
    let held = lib.protocol_version();
    if held >= SHIELDED_ACTIVATION_VERSION {
        return held;
    }
    lib.refresh_protocol_version().await
}

/// `shielded.not_active` below the activation; the version otherwise.
pub(crate) async fn gate(lib: &impl ShieldedLib) -> Result<u32, ShieldedError> {
    active(network_version(lib).await)
}

/// [`gate`] for a price: the rules at the version after one proved read.
/// The SDK can start below what the network runs until a proof raises it, and
/// the library builds at the version it holds by then, so a quote before one
/// would price another version's fee (13's above 14's on testnet).
pub(super) async fn priced_gate(
    lib: &impl ShieldedLib,
) -> Result<&'static PlatformVersion, ShieldedError> {
    rules_at(active(lib.refresh_protocol_version().await)?)
}

/// [`priced_gate`] for a lock of all there is, refused while Platform does not
/// answer: the library asks it before it builds the lock, which would be after
/// Confirm.
pub(super) async fn drain_gate(
    lib: &impl ShieldedLib,
) -> Result<&'static PlatformVersion, ShieldedError> {
    rules_at(active(lib.asked_protocol_version().await?)?)
}

/// The pool's gates for a shield from the Platform addresses (C-routes
/// C1-6), before anything else is read: [`keyset_closed`], [`priced_gate`],
/// then the account's viewing keys bound (`shielded.not_synced{account}`).
pub(super) async fn platform_shield_gate(
    lib: &impl ShieldedLib,
) -> Result<&'static PlatformVersion, ShieldedError> {
    keyset_closed(lib)?;
    let version = priced_gate(lib).await?;
    if !lib.bind().await?.is_bound() {
        return Err(ShieldedError::not_synced(Wait::Account));
    }
    Ok(version)
}

/// The account's own payment address (raw Orchard bytes), once its keys
/// are bound: what a shield from the Platform addresses pays.
pub(super) async fn own_payment_address(lib: &impl ShieldedLib) -> Result<[u8; 43], ShieldedError> {
    (lib.address().await).ok_or(ShieldedError::not_synced(Wait::Account))
}

/// The flat fee a shield from the Platform addresses claims on input 0
/// besides its share: the minimum shielded fee of a one-output bundle,
/// which Orchard pads to two actions.
pub(super) fn platform_shield_fee(version: &PlatformVersion) -> Result<u64, PlatformError> {
    compute_minimum_shielded_fee(MIN_ACTIONS, version)
        .map_err(|e| PlatformError::from(PlatformWalletError::Sdk(e.into())))
}

pub(crate) fn active(protocol_version: u32) -> Result<u32, ShieldedError> {
    if protocol_version < SHIELDED_ACTIVATION_VERSION {
        return Err(ShieldedError::NotActive {
            protocol_version,
            activation_version: SHIELDED_ACTIVATION_VERSION,
        });
    }
    Ok(protocol_version)
}

/// The rules at `protocol_version`.
fn rules_at(protocol_version: u32) -> Result<&'static PlatformVersion, ShieldedError> {
    Ok(super::protocol::platform_version(protocol_version)?)
}

/// The account's ledger, bound first; `shielded.not_synced{account}` until
/// it is established.
pub(super) async fn ready_ledger(lib: &impl ShieldedLib) -> Result<Ledger, ShieldedError> {
    if !lib.bind().await?.is_bound() {
        return Err(ShieldedError::not_synced(Wait::Account));
    }
    lib.ledger()
        .await?
        .ok_or(ShieldedError::not_synced(Wait::Account))
}

/// The refusal while the dispatch journal is not ready: `journal` while it
/// is not read (only a closing session's: one reads it before it opens);
/// `platform.unavailable` once it was found unopenable or of a newer
/// schema, which does not clear.
pub(super) fn journal_unread(session: &NetworkSession) -> ShieldedError {
    if session.leases.journal_loading() {
        ShieldedError::not_synced(Wait::Journal)
    } else {
        PlatformError::Unavailable.into()
    }
}

// MARK: reads

pub(crate) async fn status(lib: &impl ShieldedLib) -> Result<ShieldedStatus, ShieldedError> {
    let protocol_version = lib.protocol_version();
    let mut status = ShieldedStatus {
        active: lib.platform_enabled() && protocol_version >= SHIELDED_ACTIVATION_VERSION,
        protocol_version,
        activation_version: SHIELDED_ACTIVATION_VERSION,
        ready: false,
        balance: 0,
        unseen: Some(0),
        pending: 0,
        pending_shields: Vec::new(),
        unresolved_spends: Vec::new(),
        held_spends: Vec::new(),
        held: 0,
        unrecorded_spends: Vec::new(),
        synced_index: None,
        last_sync_at: None,
        syncing: false,
        prover_ready: false,
        spends_available: lib.keyset_spends(),
        account: None,
        scan: None,
        last_pass_failed: false,
        last_pass_failure_reason: None,
    };
    if !status.active {
        return Ok(status);
    }
    let sync = lib.sync_state();
    status.syncing = sync.syncing;
    status.last_sync_at = sync.last_sync_at;
    status.scan = sync.scan.filter(|_| sync.syncing);
    status.last_pass_failed = sync.last_pass_failed;
    status.last_pass_failure_reason = sync.last_pass_failure_reason.map(str::to_owned);
    status.prover_ready = lib.prover_ready();
    // Empty until the journal is read (the shield calls say so).
    status.pending_shields = pending_shields(lib).await.unwrap_or_default();
    let account = lib.bind().await?;
    status.account = Some(account);
    if !account.is_bound() {
        return Ok(status);
    }
    status.unresolved_spends = lib.unresolved().await?;
    // Shown only: a read that fails shows no hold.
    match shown_holds(lib).await {
        Ok((spends, held)) => (status.held_spends, status.held) = (spends, held),
        Err(error) => tracing::warn!(?error, "the shielded holds are unreadable"),
    }
    // The notes before the ledger, the activity after it: a note found in
    // between counts twice, never not at all.
    let scanned_until = lib.scanned_until();
    let own = lib.activity(0, MAX_HISTORY).await?;
    // The library forgets its rows when the app ends: those of an operation
    // whose notes may still be missing are the kept ones.
    let KeptRows {
        rows: kept,
        executed,
        unread,
    } = lib.kept_rows().await;
    let mut notes = Ok(None);
    if !kept.is_empty() || own.iter().any(|e| !scanned(e)) {
        notes = lib.all_notes().await.map(Some);
    }
    if let Some(ledger) = lib.ledger().await? {
        status.ready = true;
        status.balance = ledger.spendable;
        status.synced_index = ledger.synced_index;
        // A held spend is in `held`, not pending.
        let held: HashSet<String> = (status.held_spends.iter())
            .map(|h| h.activity_id.clone())
            .collect();
        let activity = lib.activity(0, MAX_HISTORY).await?;
        let pending = activity
            .iter()
            .take_while(|e| e.status == Status::Pending)
            .filter(|e| !held.contains(&hex::encode(e.id)));
        // A row rebuilt while locked may only have its amount in kept Activity.
        let amounts: HashMap<[u8; 32], u64> = (kept.iter())
            .map(|row| (row.id, principal_credits(row)))
            .collect();
        let principal = |row: &ShieldedActivityEntry| match amounts.get(&row.id) {
            Some(&amount) if row.amount == 0 => amount,
            _ => principal_credits(row),
        };
        status.pending = pending.map(principal).fold(0u64, u64::saturating_add);
        // A first operation can come after the notes were not worth a read.
        if matches!(notes, Ok(None)) && activity.iter().any(|e| !scanned(e)) {
            notes = lib.all_notes().await.map(Some);
        }
        status.unseen = match notes {
            Ok(_) if unread => None,
            Ok(notes) => {
                let notes = notes.unwrap_or_default();
                let found: HashSet<[u8; 32]> = notes.iter().map(|n| n.cmx).collect();
                let kept = kept.into_iter().filter(|e| unfound(e, &found)).collect();
                let this_run: HashSet<[u8; 32]> = activity.iter().map(|e| e.id).collect();
                let rows = super::shielded_kept::merge(activity, kept, &executed);
                let payees = own_payees(lib, &rows).await;
                let missing: Vec<_> = (rows.iter())
                    .filter(|e| !scanned(e) && !held.contains(&hex::encode(e.id)))
                    .filter(|e| unfound(e, &found))
                    .collect();
                let through = (missing.iter()).filter(|e| e.status == Status::Confirmed);
                lib.note_missed(through.map(|e| e.id).collect());
                let missed = lib.missed();
                let waited_for = (missing.into_iter())
                    .filter(|e| this_run.contains(&e.id) || !long_gone(e, &missed))
                    .filter(|e| given_up_at(e, &missed).is_none_or(|end| end > scanned_until));
                unseen_credits(waited_for, principal, &payees, &notes)
            }
            Err(error) => {
                tracing::warn!(
                    ?error,
                    "the notes of the wallet's own operations are unread"
                );
                None
            }
        };
    }
    Ok(status)
}

/// Whether none of the notes of the operation `e` is one of `found`, the
/// wallet's. One operation's notes come into the pool together, so one of them
/// found, spent again or not, means that all were.
fn unfound(e: &ShieldedActivityEntry, found: &HashSet<[u8; 32]>) -> bool {
    e.status != Status::Failed
        && !e.note_cmxs.is_empty()
        && !e.note_cmxs.iter().any(|c| found.contains(c))
}

/// How long the wallet looks for the notes of an operation that went through,
/// in block time from when they were first missed. The library doesn't say in
/// which block it went through, and a node is never an hour behind.
const NOTES_COME_WITHIN_SECS: u64 = 3_600;

/// When the notes of the operation `e`, which went through, stop being waited
/// for: the block time the scan has to reach. `None` while its result is open,
/// or they were not `missed` yet.
fn given_up_at(e: &ShieldedActivityEntry, missed: &HashMap<[u8; 32], u64>) -> Option<u64> {
    let missed = *(missed.get(&e.id)).filter(|_| e.status == Status::Confirmed)?;
    Some(missed.saturating_add(NOTES_COME_WITHIN_SECS))
}

/// How old an operation from before the app's start may be for its notes to be
/// waited for: without a limit, one whose notes never come starts the wait
/// again at each start.
const NOTES_COME_LATE_SECS: u64 = 3 * 86_400;

/// Whether the operation `e` was recorded more than
/// [`NOTES_COME_LATE_SECS`] before the block time its notes were first
/// `missed` at. Not while no block time is proved.
fn long_gone(e: &ShieldedActivityEntry, missed: &HashMap<[u8; 32], u64>) -> bool {
    let end = (e.created_at_ms / 1_000).saturating_add(NOTES_COME_LATE_SECS);
    missed.get(&e.id).is_some_and(|&at| at > end)
}

/// What the operations `rows`, whose notes no pass has found, left or brought
/// the wallet ([`ShieldedStatus::unseen`]). A spend whose result is not known
/// counts too: its change comes, or the notes it spends are free again. `None`
/// where what one spent is not among `notes`.
fn unseen_credits<'a>(
    rows: impl Iterator<Item = &'a ShieldedActivityEntry>,
    principal: impl Fn(&ShieldedActivityEntry) -> u64,
    own_payees: &HashSet<[u8; 43]>,
    notes: &[ShieldedNote],
) -> Option<u64> {
    let values: HashMap<&[u8; 32], u64> = notes.iter().map(|n| (&n.nullifier, n.value)).collect();
    rows.map(|e| {
        if e.spent_nullifiers.is_empty() {
            let own = e.direction != Direction::Out && e.status == Status::Confirmed;
            return Some(if own { e.amount } else { 0 });
        }
        let spent = (e.spent_nullifiers.iter())
            .map(|n| values.get(n).copied())
            .try_fold(0u64, |sum, value| Some(sum.saturating_add(value?)))?;
        let to_own = e.kind == Kind::Sent
            && (e.counterparty.as_deref())
                .and_then(|to| to.try_into().ok())
                .is_some_and(|to: [u8; 43]| own_payees.contains(&to));
        let left = if to_own { 0 } else { principal(e) };
        Some(
            spent
                .saturating_sub(left)
                .saturating_sub(e.fee.unwrap_or(0)),
        )
    })
    .try_fold(0u64, |sum, credits| Some(sum.saturating_add(credits?)))
}

/// Once the scan has reached the block time `to`, past `from`: names the
/// wallet's own operations whose notes it gave up on in between
/// ([`given_up_at`]). Whether there are any.
pub(super) async fn note_unfound(
    lib: &impl ShieldedLib,
    from: u64,
    to: u64,
) -> Result<bool, PlatformError> {
    let missed: HashMap<[u8; 32], u64> = (lib.missed().into_iter())
        .filter(|(_, at)| {
            let end = at.saturating_add(NOTES_COME_WITHIN_SECS);
            end > from && end <= to
        })
        .collect();
    if missed.is_empty() {
        return Ok(false);
    }
    let found: HashSet<[u8; 32]> = lib.all_notes().await?.iter().map(|n| n.cmx).collect();
    let kept = lib.kept_rows().await;
    let activity = lib.activity(0, MAX_HISTORY).await?;
    let rows = super::shielded_kept::merge(activity, kept.rows, &kept.executed);
    let mut any = false;
    for e in (rows.iter()).filter(|e| missed.contains_key(&e.id) && unfound(e, &found)) {
        any = true;
        tracing::warn!(
            activity = %hex::encode(e.id),
            missed_at = missed[&e.id],
            scanned_until = to,
            "a shielded operation's notes were not found"
        );
    }
    Ok(any)
}

/// The account's holds as the status shows them, each with the credits of
/// the unspent notes it holds, and those of all of them, each note once.
async fn shown_holds(lib: &impl ShieldedLib) -> Result<(Vec<HeldSpend>, u64), PlatformError> {
    let holds = lib.holds().await?;
    if holds.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let notes = lib.all_notes().await?;
    let spends = (holds.iter())
        .map(|h| HeldSpend {
            activity_id: hex::encode(h.activity),
            transition: hex::encode(h.transition),
            credits: held_credits(std::slice::from_ref(h), &notes),
        })
        .collect();
    Ok((spends, held_credits(&holds, &notes)))
}

/// Credits of the unspent `notes` that `holds` hold, each note once.
pub(crate) fn held_credits(holds: &[Hold], notes: &[ShieldedNote]) -> u64 {
    let held: HashSet<&[u8; 32]> = holds.iter().flat_map(|h| &h.nullifiers).collect();
    (notes.iter())
        .filter(|n| !n.is_spent && held.contains(&n.nullifier))
        .map(|n| n.value)
        .fold(0, u64::saturating_add)
}

pub(crate) async fn sync(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
) -> Result<ShieldedStatus, ShieldedError> {
    gate(lib).await?;
    if !session.platform.is_running() {
        return Err(PlatformError::Unavailable.into());
    }
    lib.bind().await?;
    if lib.sync_now().await == PassOutcome::HeldImports {
        return Err(PlatformError::Storage {
            detail: IMPORT_HISTORY_UNAVAILABLE.into(),
        }
        .into());
    }
    status(lib).await
}

/// Before a balance is shown: marks the wallet's notes as found
/// ([`had_notes`]), which the pass that found them does only as it ends.
/// Writes only where the wallet has no mark. One that can't be written is
/// remembered for this session.
async fn keep_found(session: &NetworkSession, wallet: WalletId, lib: &impl ShieldedLib) {
    let kept = match lib.rest_clock().await {
        Ok(clock) if !clock.seen.is_empty() => return,
        Ok(_) => (observe_rest(lib, false, crate::events::unix_now()).await).map(drop),
        Err(error) => Err(error),
    };
    if let Err(error) = kept {
        session.hub.note_shielded_unmarked(wallet);
        tracing::warn!(%wallet, %error, "the shielded notes found were not marked");
    }
}

/// `status` with the wallet's marked spends (DEC-1057), active network or
/// not: they gate its sends either way.
pub(crate) async fn marked_status(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    mut status: ShieldedStatus,
) -> Result<ShieldedStatus, ShieldedError> {
    use super::earlier_payment::{Doubt, GLANCE, note_doubt, payments};
    if status.ready && status.balance > 0 {
        keep_found(session, wallet, lib).await;
    }
    // Unread here, a finish reads them itself, and refuses. Only a payment to
    // someone has any.
    let to_someone = (session.leases.shield_payment_txids(wallet)).is_some_and(|txids| {
        let open = status.pending_shields.iter();
        open.filter_map(|p| p.txid.parse::<Txid>().ok())
            .any(|txid| txids.contains(&txid))
    });
    let paid = match to_someone {
        true => payments(session, wallet, lib, GLANCE).await,
        false => None,
    };
    for pending in &mut status.pending_shields {
        let txid = pending.txid.parse::<Txid>().map_err(internal)?;
        match payment_recipient(session, wallet, txid).await {
            Ok(Some(address)) => {
                let to = address.to_bech32m_string(session.vault.network());
                let since = paid.as_ref().and_then(|paid| paid.since(txid)?);
                let plan = resume_plan(session, wallet, txid, pending.duffs, &to, since.as_ref());
                pending.payment_plan = Some(plan);
                pending.paid_since = since.map(|s| s.shown);
                pending.recipient = Some(to);
                pending.recipient_user = payment_payee(session, wallet, txid).await;
                pending.used = super::shield_used::is_used(session, wallet, txid).await;
                pending.said = super::earlier_payment::said_of(session, wallet, txid).await;
                // What Home says of it: "Not confirmed", or "Can't confirm".
                if pending.used {
                    note_doubt(session, wallet, txid, Doubt::Unconfirmed).await;
                } else if pending.consumption_unknown {
                    note_doubt(session, wallet, txid, Doubt::Open).await;
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%txid, %error, "shield payment recipient unavailable");
                pending.recipient_unavailable = true;
                pending.recipient_user = payment_payee(session, wallet, txid).await;
                pending.used = super::shield_used::is_used(session, wallet, txid).await;
                pending.said = super::earlier_payment::said_of(session, wallet, txid).await;
                if pending.used {
                    note_doubt(session, wallet, txid, Doubt::Unconfirmed).await;
                } else if pending.consumption_unknown {
                    note_doubt(session, wallet, txid, Doubt::Open).await;
                }
            }
        }
    }
    let markers = (session.leases.unrecorded_spends(wallet).await)
        .map_err(|detail| PlatformError::Storage { detail })?;
    status.unrecorded_spends = (markers.into_iter())
        .map(|m| UnrecordedSpend {
            activity_id: hex::encode(m.activity),
            since: m.at,
        })
        .collect();
    Ok(status)
}

/// DEC-1057: while `wallet` has a marked spend (one of unknown result whose
/// record the library lost, so its notes read unspent), a send or unshield
/// runs only when the user confirmed it may still go through. Refused here,
/// before any note is selected or a key leaves the vault. Until the
/// dispatch journal is read no marker can be (a relaunch's), so every
/// spend waits then, as a shield does ([`journal_unread`]); read failures
/// refuse too.
pub(super) async fn confirm_unrecorded(
    session: &NetworkSession,
    wallet: WalletId,
    confirmed: bool,
) -> Result<(), ShieldedError> {
    if !session.leases.journal_ready() {
        return Err(journal_unread(session));
    }
    if confirmed {
        return Ok(());
    }
    let markers = (session.leases.unrecorded_spends(wallet).await)
        .map_err(|detail| PlatformError::Storage { detail })?;
    if markers.is_empty() {
        Ok(())
    } else {
        Err(ShieldedError::UnrecordedSpend)
    }
}

/// What a Shielded-funded registration's readiness reads of the account
/// (C-funding F16, F17), into `facts`. A held spend counts as unsettled:
/// only a scan or the library's prune releases its notes. A rest clock that
/// cannot be read leaves the rest unknown (not rested).
pub(crate) async fn registration_facts(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    facts: &mut ShieldedFacts,
) -> Result<(), PlatformError> {
    // A registration's quote and start (and its funding step) refuse first
    // while the library cannot spend from the key set, as every other spend
    // from Shielded does (`keyset_closed`): before any read, and so before
    // the start takes a fallback.
    if !lib.keyset_spends() {
        return Err(PlatformError::Unavailable);
    }
    facts.pool_notes = lib.pool_notes().await;
    facts.unsettled = !session.leases.journal_ready()
        || !(session.leases.unrecorded_spends(wallet).await)
            .map_err(|detail| PlatformError::Storage { detail })?
            .is_empty();
    if !lib.bind().await?.is_bound() {
        return Ok(());
    }
    facts.synced = (lib.ledger().await?).is_some_and(|l| l.synced_index.is_some());
    facts.notes = lib.unspent().await?;
    facts.unsettled = facts.unsettled
        || !lib.unresolved().await?.is_empty()
        || !lib.held_spends().await?.is_empty();
    match observe_rest(lib, false, crate::events::unix_now()).await {
        Ok(latest) => {
            (facts.rest_known, facts.latest_incoming) = (latest.is_some(), latest.flatten())
        }
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded rest clock is unreadable")
        }
    }
    Ok(())
}

/// C-funding F17's clock (ruling M2a), in the wallet's local scope of
/// `app.sqlite`: whether its first shielded scan in this install has
/// completed, and when the engine first saw each incoming note, by its
/// commitment (`0`: in that first scan, restored).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RestClock {
    pub(crate) scanned: bool,
    pub(crate) seen: HashMap<[u8; 32], u64>,
}

const REST_PREFIX: &str = "shielded.rest.";
const REST_SCANNED: &str = "shielded.rest.scanned";

/// `wallet`'s [`RestClock`]; a row that does not read is corrupt.
pub(crate) fn read_rest_clock(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
) -> Result<RestClock, dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let mut clock = RestClock::default();
    for (key, value) in db.settings_with_prefix(&scope, REST_PREFIX)? {
        let seen = (hex::decode(&key[REST_PREFIX.len()..]).ok())
            .and_then(|cmx| <[u8; 32]>::try_from(cmx).ok())
            .zip(value.parse().ok());
        match seen {
            _ if key == REST_SCANNED => clock.scanned = true,
            Some((cmx, at)) => _ = clock.seen.insert(cmx, at),
            None => return Err(dw_appdb::AppDbError::Corrupt(key)),
        }
    }
    Ok(clock)
}

/// Whether a pass on this device ever found a note of `wallet`: each is in
/// its [`RestClock`]. Reads no time, so a corrupt one counts too.
pub(crate) fn had_notes(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
) -> Result<bool, dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let rows = db.settings_with_prefix(&scope, REST_PREFIX)?;
    Ok(rows.iter().any(|(key, _)| key != REST_SCANNED))
}

/// Whether a pass on this device ever scanned all of `wallet`'s account.
/// Reads no note's time, so a corrupt one changes nothing.
pub(crate) fn had_first_scan(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
) -> Result<bool, dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    Ok(db.setting(&scope, REST_SCANNED)?.is_some())
}

/// Adds each of `seen` the clock lacks to `wallet`'s [`RestClock`] at `at`
/// (at `now` once the first scan is marked), and with `scanned` marks that
/// scan complete: durably in one transaction, never moving a recorded time.
pub(crate) fn write_rest_clock(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
    seen: &[[u8; 32]],
    (at, now): (u64, u64),
    scanned: bool,
) -> Result<(), dw_appdb::AppDbError> {
    let keys: Vec<String> = (seen.iter())
        .map(|cmx| format!("{REST_PREFIX}{}", hex::encode(cmx)))
        .collect();
    let (at, now) = (at.to_string(), now.to_string());
    let writes: Vec<_> = (keys.iter())
        .map(|k| (k.as_str(), at.as_str(), now.as_str()))
        .chain(scanned.then_some((REST_SCANNED, "1", "1")))
        .collect();
    db.add_settings_durable(
        &dw_appdb::local_scope(&wallet.to_string()),
        REST_SCANNED,
        &writes,
    )
}

/// When a spent note can have arrived at the latest: the earliest time the
/// clock holds for a note after it in the commitment tree, which is in chain
/// order. A row a scan derives late (a library upgrade that splits an old
/// receipt out of another row) is first seen long after its note arrived.
/// Only a spent note is bounded: one the engine saw unspent was recorded in
/// the pass that found it, so the bound has nothing to add once it is spent.
/// A note of a row this device recorded (`recorded`) is no bound: its time
/// may be from before it reached the chain.
pub(crate) struct ChainOrder {
    spent: HashMap<[u8; 32], u64>,
    after: Vec<(u64, u64)>,
}

impl ChainOrder {
    pub(crate) fn new(
        clock: &RestClock,
        notes: &[ShieldedNote],
        recorded: &HashSet<[u8; 32]>,
    ) -> Self {
        let mut after: Vec<(u64, u64)> = (notes.iter())
            .filter(|n| !recorded.contains(&n.cmx))
            .filter_map(|n| Some((n.position, *clock.seen.get(&n.cmx)?)))
            .collect();
        after.sort_unstable();
        let mut earliest = u64::MAX;
        for (_, at) in after.iter_mut().rev() {
            earliest = earliest.min(*at);
            *at = earliest;
        }
        let spent = (notes.iter().filter(|n| n.is_spent))
            .map(|n| (n.cmx, n.position))
            .collect();
        Self { spent, after }
    }

    /// `seen`, or the earlier time chain order proves for the note `cmx`.
    pub(crate) fn at(&self, cmx: &[u8; 32], seen: u64) -> u64 {
        let Some(&position) = self.spent.get(cmx) else {
            return seen;
        };
        let next = self.after.partition_point(|&(p, _)| p <= position);
        (self.after.get(next)).map_or(seen, |&(_, at)| seen.min(at))
    }
}

/// Records each unspent own note, and each incoming row's note, the clock
/// has not seen, at `now` (restored until the first scan completes; ruling
/// M2b), and with `scanned` marks that scan complete. The newest time of
/// those notes, the earliest of its first sight, any row's `created_at` and
/// what [`ChainOrder`] proves; `None` until the first scan has completed.
pub(crate) async fn observe_rest(
    lib: &impl ShieldedLib,
    scanned: bool,
    now: u64,
) -> Result<Option<Option<u64>>, PlatformError> {
    let mut clock = lib.rest_clock().await?;
    let kept = lib.kept_rows().await.rows;
    let sent: HashSet<_> = (kept.iter())
        .filter(|row| row.kind == Kind::Sent && row.direction == Direction::Out)
        .map(|row| row.id)
        .collect();
    let mut keys: HashSet<[u8; 32]> = lib
        .spend_sources()
        .await?
        .into_values()
        .flatten()
        .map(|n| n.cmx)
        .collect();
    let mut created: HashMap<[u8; 32], u64> = HashMap::new();
    let mut offset = 0;
    loop {
        let page = lib.activity(offset, MAX_HISTORY).await?;
        for row in &page {
            if row.kind == Kind::ShieldFromAssetLock && sent.contains(&row.id) {
                continue;
            }
            let cmxs = if row.note_cmxs.is_empty() {
                vec![row.id]
            } else {
                row.note_cmxs.clone()
            };
            if row.created_at_ms / 1000 != 0 {
                for cmx in &cmxs {
                    let at = created.entry(*cmx).or_insert(u64::MAX);
                    *at = (*at).min(row.created_at_ms / 1000);
                }
            }
            if matches!(row.direction, Direction::In) {
                keys.extend(cmxs);
            }
        }
        if page.len() < MAX_HISTORY as usize {
            break;
        }
        offset += MAX_HISTORY;
    }
    let new: Vec<_> = (keys.iter())
        .filter(|k| !clock.seen.contains_key(*k))
        .copied()
        .collect();
    if !new.is_empty() || (scanned && !clock.scanned) {
        let at = if clock.scanned { now } else { 0 };
        lib.record_rest(new, (at, now), scanned).await?;
        clock = lib.rest_clock().await?;
    }
    let recorded: HashSet<[u8; 32]> = (kept.iter())
        .flat_map(|row| row.note_cmxs.iter().copied())
        .chain(created.keys().copied())
        .collect();
    let notes = lib.all_notes().await.unwrap_or_default();
    let order = ChainOrder::new(&clock, &notes, &recorded);
    let time = |k: &[u8; 32]| {
        let seen = order.at(k, clock.seen.get(k).copied().unwrap_or(now));
        let times = [created.get(k).copied(), Some(seen)].into_iter().flatten();
        times.filter(|&t| t != 0).min()
    };
    Ok(clock.scanned.then(|| keys.iter().filter_map(time).max()))
}

pub(crate) async fn receive_address(
    lib: &impl ShieldedLib,
) -> Result<ShieldedAddress, ShieldedError> {
    keyset_closed(lib)?;
    gate(lib).await?;
    if !lib.bind().await?.is_bound() {
        return Err(ShieldedError::not_synced(Wait::Account));
    }
    let raw = (lib.address().await).ok_or(ShieldedError::not_synced(Wait::Account))?;
    let address = OrchardAddress::from_raw_bytes(&raw).map_err(internal)?;
    Ok(ShieldedAddress {
        address: address.to_bech32m_string(lib.network()),
        account: SHIELDED_ACCOUNT,
    })
}

pub(crate) async fn history(
    lib: &impl ShieldedLib,
    offset: u32,
    limit: u32,
) -> Result<Vec<ShieldedActivity>, ShieldedError> {
    gate(lib).await?;
    if limit > MAX_HISTORY {
        return Err(invalid("limit is above 500").into());
    }
    if !lib.bind().await?.is_bound() {
        return Ok(Vec::new());
    }
    let network = lib.network();
    let clock = lib.rest_clock().await.ok();
    let now = crate::events::unix_now();
    let mut entries = with_kept_rows(lib, lib.activity(0, u32::MAX).await?).await;
    let fees = (PlatformVersion::get(lib.protocol_version()).ok()).and_then(|version| {
        Some(PlatformFees {
            version,
            shield: shield_pool_fee(version).ok()?,
        })
    });
    let sends = entries.iter().any(|e| e.kind == Kind::Sent);
    let scans = entries.iter().any(scanned);
    let notes = if sends || scans {
        lib.all_notes().await.ok()
    } else {
        None
    };
    if sends {
        let own = own_payees(lib, &entries).await;
        mark_sends_to_self(&mut entries, &own, notes.as_deref());
    }
    let recorded: HashSet<[u8; 32]> = (entries.iter())
        .filter(|e| !scanned(e))
        .flat_map(|e| {
            let id = e.note_cmxs.is_empty().then_some(e.id);
            e.note_cmxs.iter().copied().chain(id)
        })
        .collect();
    let restored = match (&fees, &notes) {
        // Rows the notes cannot be read against show as the library has them.
        (Some(fees), Some(notes)) if scans => restore(entries, notes, &lib.core_legs().await, fees),
        (None, Some(notes)) if scans => {
            let legs = HashMap::new();
            let bounds = bounds_of(&entries, notes, &legs);
            Restored {
                rows: entries,
                legs,
                bounds,
            }
        }
        _ => Restored::as_they_are(entries),
    };
    let paid = match (&fees, &notes) {
        (Some(fees), Some(notes)) if restored.rows.iter().any(may_be_paid_from_core) => {
            paid_from_core(
                &restored.rows,
                &lib.paying_locks().await,
                &restored.legs,
                notes,
                fees.shield,
            )
        }
        _ => HashMap::new(),
    };
    let clock = clock.map(|c| {
        let order = ChainOrder::new(&c, notes.as_deref().unwrap_or_default(), &recorded);
        (c, order)
    });
    Ok((restored.rows.into_iter())
        .skip(offset as usize)
        .take(limit as usize)
        .map(|e| {
            let seen = (clock.as_ref()).and_then(|(c, order)| first_seen(c, order, &e, now));
            let from_core = paid.get(&e.id);
            let core = (restored.legs.get(&e.id).or(from_core)).map(Txid::to_string);
            let bound = restored.bounds.get(&e.id).copied();
            let mut row = activity(e, network);
            row.paid_from_core = from_core.is_some();
            row.created_at = row.created_at.or(seen);
            if row.created_at.is_none()
                && let Some(bound) = bound
            {
                row.not_before = bound.not_before;
                row.not_after = bound.not_after;
            }
            row.core_txid = core;
            row
        })
        .collect())
}

/// `entries` as [`super::shielded_kept::merge`] shows them, with the rows
/// this device recorded that the library no longer holds; then keeps what
/// the engine has not kept of them yet (a confirmation included). Display
/// only.
async fn with_kept_rows(
    lib: &impl ShieldedLib,
    entries: Vec<ShieldedActivityEntry>,
) -> Vec<ShieldedActivityEntry> {
    let KeptRows {
        rows: kept,
        executed,
        ..
    } = lib.kept_rows().await;
    let rows = super::shielded_kept::merge(entries, kept.clone(), &executed);
    let new = super::shielded_kept::to_keep(&rows, &kept);
    if !new.is_empty() {
        lib.keep_rows(new).await;
    }
    rows
}

/// The addresses this device's `entries` were sent to that are the wallet's
/// own, at any diversifier.
async fn own_payees(
    lib: &impl ShieldedLib,
    entries: &[ShieldedActivityEntry],
) -> HashSet<[u8; 43]> {
    let payees: HashSet<[u8; 43]> = (entries.iter())
        .filter(|e| e.kind == Kind::Sent && !scanned(e))
        .filter_map(|e| e.counterparty.as_deref()?.try_into().ok())
        .collect();
    let mut own = HashSet::new();
    for payee in payees {
        if lib.owns_address(payee).await == Some(true) {
            own.insert(payee);
        }
    }
    own
}

/// Marks each send to the wallet's own shielded address a self-transfer:
/// one to an address of `own_payees`, or one whose outputs are all notes of
/// the wallet (`notes`). Only the fee left the balance. A scan's row may
/// hold several payments and name the first one's payee only, so its
/// outputs alone decide. Display only.
pub(super) fn mark_sends_to_self(
    entries: &mut [ShieldedActivityEntry],
    own_payees: &HashSet<[u8; 43]>,
    notes: Option<&[ShieldedNote]>,
) {
    let own: HashSet<[u8; 32]> = notes.unwrap_or_default().iter().map(|n| n.cmx).collect();
    for e in entries.iter_mut().filter(|e| e.kind == Kind::Sent) {
        let to_own = !scanned(e)
            && (e.counterparty.as_deref())
                .and_then(|to| to.try_into().ok())
                .is_some_and(|to: [u8; 43]| own_payees.contains(&to));
        let all_own = !e.note_cmxs.is_empty() && e.note_cmxs.iter().all(|c| own.contains(c));
        if to_own || all_own {
            e.direction = Direction::SelfTransfer;
        }
    }
}

pub(super) fn mark_shield_payments(
    entries: &mut [ShieldedActivityEntry],
    own: &[ShieldedNote],
    outgoing: Vec<ShieldedOutgoingNote>,
) {
    let own: HashSet<_> = own.iter().map(|note| note.cmx).collect();
    let sent: HashMap<_, _> = outgoing
        .into_iter()
        .filter(|note| !own.contains(&note.cmx))
        .map(|note| (note.cmx, note))
        .collect();
    for row in entries {
        if row.kind == Kind::ShieldFromAssetLock
            && let [cmx] = row.note_cmxs.as_slice()
            && let Some(note) = sent.get(cmx)
            && note.value == row.amount
        {
            row.kind = Kind::Sent;
            row.direction = Direction::Out;
            row.counterparty = Some(note.recipient.clone());
        }
    }
}

/// The row a Shielded payment of `amount` credits to `to` added, among
/// `added` (the rows that appeared while it applied), labelled Sent to `to`:
/// the one `ShieldFromAssetLock` row of `amount` whose single note is not
/// the wallet's own and, once a pass has recovered it as an outgoing note,
/// pays `to` that value. Right after the payment applies its note is in
/// neither set: the library records the row from the bundle it built, and
/// a pass stores a row's notes before the row. `None` unless exactly one
/// row matches.
pub(super) fn payment_row(
    added: Vec<ShieldedActivityEntry>,
    own: &[ShieldedNote],
    outgoing: &[ShieldedOutgoingNote],
    to: &[u8; 43],
    amount: u64,
) -> Option<ShieldedActivityEntry> {
    let mut paid = added.into_iter().filter(|row| {
        let [cmx] = row.note_cmxs.as_slice() else {
            return false;
        };
        row.kind == Kind::ShieldFromAssetLock
            && row.amount == amount
            && !own.iter().any(|note| note.cmx == *cmx)
            && (outgoing.iter())
                .filter(|note| note.cmx == *cmx)
                .all(|note| note.recipient == to[..] && note.value == amount)
    });
    let mut row = paid.next()?;
    if paid.next().is_some() {
        return None;
    }
    row.kind = Kind::Sent;
    row.direction = Direction::Out;
    row.counterparty = Some(to.to_vec());
    Some(row)
}

/// Platform's fees at `version`, as a scan's rows are matched against the
/// Core legs.
struct PlatformFees<'a> {
    version: &'a PlatformVersion,
    shield: u64,
}

impl Fees for PlatformFees<'_> {
    fn shield(&self) -> u64 {
        self.shield
    }

    fn withdrawal(&self, out: u64, spends: usize) -> Option<(u64, u64)> {
        let fee = bound::fee(ShieldedFeeKind::Withdrawal, spends, out, self.version).ok()?;
        let duffs = super::withdrawal::expected_duffs(out.checked_sub(fee)?, self.version).ok()?;
        Some((fee, duffs.saturating_mul(CREDITS_PER_DUFF)))
    }

    fn transfer(&self, spends: usize) -> Option<u64> {
        bound::fee(ShieldedFeeKind::Base, spends, 0, self.version).ok()
    }
}

/// When the engine first saw an incoming row's notes, from the rest clock,
/// for a row a scan derived (the library dates none): `now` for a note
/// found after the first scan and not recorded yet, as `observe_rest` will
/// record it; `None` for a note of the first scan (restored) or before it,
/// and for a spent note `order` puts before one of those.
fn first_seen(
    clock: &RestClock,
    order: &ChainOrder,
    e: &ShieldedActivityEntry,
    now: u64,
) -> Option<u64> {
    if !matches!(e.direction, Direction::In) {
        return None;
    }
    let keys = if e.note_cmxs.is_empty() {
        std::slice::from_ref(&e.id)
    } else {
        e.note_cmxs.as_slice()
    };
    (keys.iter())
        .filter_map(|k| {
            let seen = (clock.seen.get(k).copied()).or(clock.scanned.then_some(now))?;
            Some(order.at(k, seen))
        })
        .filter(|&t| t != 0)
        .min()
}

fn principal_credits(e: &ShieldedActivityEntry) -> u64 {
    // A token spend's amount counts tokens, and a private document's is its
    // fee: either way the credits it moved are its fee alone.
    match e.kind {
        Kind::TokenShieldedTransfer
        | Kind::TokenUnshield { .. }
        | Kind::PrivateDocumentCreate
        | Kind::PrivateContactRequest => 0,
        _ => e.amount,
    }
}

/// One library activity row as the facade shows it.
pub(crate) fn activity(e: ShieldedActivityEntry, network: Network) -> ShieldedActivity {
    let kind = match e.kind {
        // From a Platform balance into the pool: an identity's is one too.
        Kind::Shield | Kind::ShieldFromIdentity { .. } => ShieldedActivityKind::Shield,
        Kind::ShieldFromAssetLock => ShieldedActivityKind::ShieldFromCore,
        Kind::Received => ShieldedActivityKind::Received,
        Kind::Sent => ShieldedActivityKind::Sent,
        Kind::Unshield => ShieldedActivityKind::Unshield,
        Kind::Withdrawal => ShieldedActivityKind::Withdrawal,
        Kind::IdentityCreate { .. } => ShieldedActivityKind::IdentityCreate,
        Kind::IdentityTopUp { .. } => ShieldedActivityKind::IdentityTopUp,
        // Only the fee of a token transfer is denominated in credits.
        Kind::ShieldedSpend
        | Kind::TokenPurchase
        | Kind::TokenShieldedTransfer
        | Kind::TokenUnshield { .. }
        | Kind::PrivateDocumentCreate
        | Kind::PrivateContactRequest => ShieldedActivityKind::Spend,
    };
    let credits = principal_credits(&e);
    let counterparty = (e.counterparty.as_deref()).and_then(|bytes| match e.kind {
        Kind::Sent => <[u8; 43]>::try_from(bytes)
            .ok()
            .and_then(|raw| OrchardAddress::from_raw_bytes(&raw).ok())
            .map(|a| a.to_bech32m_string(network)),
        Kind::Unshield => PlatformAddress::from_bytes(bytes)
            .ok()
            .map(|a| a.to_bech32m_string(network)),
        Kind::Withdrawal => {
            Address::from_script(&dashcore::ScriptBuf::from(bytes.to_vec()), network)
                .ok()
                .map(|a| a.to_string())
        }
        _ => None,
    });
    let memo = e.memo.as_deref().and_then(memo_text);
    ShieldedActivity {
        id: hex::encode(e.id),
        kind,
        direction: match e.direction {
            Direction::In => ShieldedDirection::In,
            Direction::Out => ShieldedDirection::Out,
            Direction::SelfTransfer => ShieldedDirection::SelfTransfer,
        },
        credits,
        fee_credits: e.fee,
        counterparty,
        memo,
        block_height: e.block_height,
        status: match e.status {
            Status::Pending => ShieldedActivityStatus::Pending,
            Status::Confirmed => ShieldedActivityStatus::Confirmed,
            Status::Failed => ShieldedActivityStatus::Failed,
            Status::Unknown => ShieldedActivityStatus::Unknown,
        },
        created_at: (e.created_at_ms != 0).then_some(e.created_at_ms / 1000),
        contact: None,
        refusal: None,
        core_txid: None,
        not_before: None,
        not_after: None,
        paid_from_core: false,
    }
}

// MARK: spends

pub(crate) struct TokenPayment {
    pub(super) token: dpp::prelude::Identifier,
    pub(super) contract: dpp::prelude::Identifier,
    pub(super) position: u16,
    pub(super) amount: u64,
}

/// Where a spend goes.
pub(super) enum To {
    Shielded(OrchardAddress, String),
    Token(OrchardAddress, TokenPayment),
    /// The wallet's own Dash wallet, for that purpose, or (`None`) a contact's
    /// address; with the gift card payment the move is for, if any.
    Core(Address, Option<super::MovePurpose>, Option<MovePurchase>),
    /// With the identity top-up the move is for, if any.
    Platform(PlatformAddress, Option<TopUpIntent>),
}

impl To {
    /// What a spend to it is quoted as.
    pub(super) fn quoting(&self) -> Quoting<'_> {
        match self {
            Self::Shielded(_, text) => Quoting::Send(text),
            Self::Token(_, payment) => Quoting::Token(payment),
            Self::Core(_, purpose, _) => Quoting::Withdraw(*purpose),
            Self::Platform(..) => Quoting::Unshield,
        }
    }
}

/// `to` as a Platform address of `network`.
pub(super) fn platform_address(
    network: Network,
    to: &str,
) -> Result<PlatformAddress, ShieldedError> {
    let to = to.trim();
    let invalid = |detail: &str| ShieldedError::InvalidAddress {
        detail: detail.into(),
    };
    let hrp = PlatformAddress::hrp_for_network(network);
    let prefix = to.split_once('1').map(|(h, _)| h.to_ascii_lowercase());
    if prefix.as_deref() != Some(hrp) {
        return Err(invalid("not a Platform address of this network"));
    }
    PlatformAddress::from_bech32m_string(to).map_err(|_| invalid("not a Platform address"))
}

/// C-routes C1-1: an unshield pays only the wallet's own Platform payment
/// account: `to`, or its receive address when `None`.
pub(super) async fn own_platform_address(
    lib: &impl ShieldedLib,
    to: Option<&str>,
) -> Result<PlatformAddress, ShieldedError> {
    let to = to
        .map(|to| platform_address(lib.network(), to))
        .transpose()?;
    let pool = lib.platform_pool().await?;
    match to {
        None => Ok(pool.receive),
        Some(to) if pool.addresses.contains(&to) => Ok(to),
        Some(_) => Err(ShieldedError::InvalidAddress {
            detail: "not this wallet's Platform address".into(),
        }),
    }
}

/// `to` as a shielded payment address of `network`.
pub(crate) fn shielded_address(
    network: Network,
    to: &str,
) -> Result<OrchardAddress, ShieldedError> {
    let to = to.trim();
    let invalid = |detail: &str| ShieldedError::InvalidAddress {
        detail: detail.into(),
    };
    let hrp = PlatformAddress::hrp_for_network(network);
    let prefix = to.split_once('1').map(|(h, _)| h.to_ascii_lowercase());
    if prefix.as_deref() != Some(hrp) {
        return Err(invalid("not a shielded address of this network"));
    }
    OrchardAddress::from_bech32m_string(to).map_err(|_| invalid("not a shielded address"))
}

/// `to` as a P2PKH or P2SH address of `network`.
pub(super) fn core_address(network: Network, to: &str) -> Result<Address, ShieldedError> {
    let invalid = |detail: &str| ShieldedError::InvalidAddress {
        detail: detail.into(),
    };
    let address = Address::from_str(to.trim()).map_err(|_| invalid("not a Dash address"))?;
    let address = (address.require_network(network))
        .map_err(|_| invalid("the address is of another network"))?;
    let script = address.script_pubkey();
    if !script.is_p2pkh() && !script.is_p2sh() {
        return Err(invalid("only P2PKH and P2SH addresses take withdrawals"));
    }
    Ok(address)
}

/// The memo field of `memo`, as every Dash wallet writes a text memo
/// ([`ShieldedMemo`]): at most 32 bytes of UTF-8.
fn memo_field(memo: Option<&str>) -> Result<[u8; MEMO_BYTES], ShieldedError> {
    let memo = match memo.filter(|m| !m.is_empty()) {
        None => ShieldedMemo::Empty,
        Some(text) => ShieldedMemo::text(text).map_err(|_| invalid("the memo is over 32 bytes"))?,
    };
    Ok(memo.to_bytes())
}

/// The text of a memo field, if it holds one. Builds before the memo's kind
/// was written put the text at byte 0, so a field of no known kind reads as
/// that when it is printable text.
fn memo_text(memo: &[u8]) -> Option<String> {
    let known = <&[u8; MEMO_BYTES]>::try_from(memo).map(ShieldedMemo::from_bytes);
    let text = match &known {
        Ok(ShieldedMemo::Empty) => return None,
        Ok(ShieldedMemo::Text(text)) => text,
        Ok(ShieldedMemo::PaymentRef(reference)) => ShieldedMemo::payment_ref_text(reference)?,
        Ok(ShieldedMemo::Other { .. }) | Err(_) => {
            let text = memo.split(|b| *b == 0).next().unwrap_or_default();
            (std::str::from_utf8(text).ok()).filter(|t| !t.chars().any(char::is_control))?
        }
    };
    (!text.is_empty()).then(|| text.to_owned())
}

/// What a spend of `credits` takes: Platform's fee for the notes the
/// library would select now. More notes than one transition carries
/// ([`bound::max_notes`]) is `shielded.too_many_notes`, before any grant is
/// redeemed or note reserved: the library would sign a transition the SDK
/// refuses to send, and hold its notes as a spend that may still go through.
/// With `source`, that account alone: never another.
async fn spend_fee(
    lib: &impl ShieldedLib,
    version: &PlatformVersion,
    credits: u64,
    kind: ShieldedFeeKind,
    source: Option<u32>,
) -> Result<(u32, u64), ShieldedError> {
    ready_ledger(lib).await?;
    let sources = lib.spend_sources().await?;
    let mut refusal = None;
    let sources = (sources.into_iter()).filter(|(account, _)| source.is_none_or(|s| s == *account));
    for (account, notes) in sources {
        match account_fee(&notes, version, credits, kind) {
            Ok(fee) => return Ok((account, fee)),
            Err(e @ ShieldedError::TooManyNotes { .. }) => refusal = Some(e),
            Err(e @ ShieldedError::InsufficientFunds { available, .. }) => {
                if refusal.as_ref().is_none_or(|r| matches!(r, ShieldedError::InsufficientFunds { available: old, .. } if *old < available)) {
                    refusal = Some(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(refusal.unwrap_or_else(|| ShieldedError::not_synced(Wait::Account)))
}

fn account_fee(
    notes: &[ShieldedNote],
    version: &PlatformVersion,
    credits: u64,
    kind: ShieldedFeeKind,
) -> Result<u64, ShieldedError> {
    match bound::select(notes, credits, kind, version) {
        Ok((_, _, fee)) => Ok(fee),
        Err(PlatformWalletError::ShieldedSpendTooManyNotes { needed, max }) => {
            Err(ShieldedError::TooManyNotes {
                notes: needed as u64,
                max: max as u64,
                most: bound::most_in_one_move(notes, max, kind, version)?,
            })
        }
        Err(PlatformWalletError::ShieldedInsufficientBalance { required, .. }) => {
            Err(ShieldedError::InsufficientFunds {
                needed: required,
                available: notes.iter().map(|n| n.value).fold(0, u64::saturating_add),
            })
        }
        Err(PlatformWalletError::ShieldedNoUnspentNotes) => Err(ShieldedError::InsufficientFunds {
            needed: credits,
            available: notes.iter().map(|n| n.value).fold(0, u64::saturating_add),
        }),
        Err(e) => Err(PlatformError::from(e).into()),
    }
}

/// The quote of a send of `credits` to `to`: refused first, as the send
/// is, while the library cannot spend from the key set ([`keyset_closed`]).
pub(crate) async fn send_quote(
    lib: &impl ShieldedLib,
    to: &str,
    credits: u64,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    Ok(send_quote_source(lib, to, credits, None).await?.1)
}

async fn send_quote_source(
    lib: &impl ShieldedLib,
    to: &str,
    credits: u64,
    source: Option<u32>,
) -> Result<(u32, ShieldedSpendQuote), ShieldedError> {
    keyset_closed(lib)?;
    let version = priced_gate(lib).await?;
    shielded_address(lib.network(), to)?;
    if credits == 0 {
        return Err(ShieldedError::BelowMinimum { min: 1, max: None });
    }
    let (account, fee) = spend_fee(lib, version, credits, ShieldedFeeKind::Base, source).await?;
    Ok((account, spend_quote(credits, fee, None)))
}

pub(super) fn spend_quote(
    credits: u64,
    fee: u64,
    expected_duffs: Option<u64>,
) -> ShieldedSpendQuote {
    let total = credits.saturating_add(fee);
    ShieldedSpendQuote {
        credits,
        fee_credits: fee,
        total_credits: total,
        expected_duffs,
        grant: GrantRequest {
            max_duffs: 0,
            max_credits: total,
        },
        transitions: 1,
    }
}

/// The quote of an unshield of `credits`: Platform's withdrawal range
/// (`withdrawal::Rules`, the range a payout clears dust in) and its fee.
pub(super) async fn unshield_plan(
    lib: &impl ShieldedLib,
    credits: u64,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    Ok(unshield_plan_source(lib, credits, None).await?.1)
}

async fn unshield_plan_source(
    lib: &impl ShieldedLib,
    credits: u64,
    source: Option<u32>,
) -> Result<(u32, ShieldedSpendQuote), ShieldedError> {
    let version = priced_gate(lib).await?;
    let rules = Rules::at(version)?;
    if credits < rules.min {
        return Err(ShieldedError::BelowMinimum {
            min: rules.min,
            max: None,
        });
    }
    if credits > rules.max {
        return Err(invalid("the amount is above Platform's largest withdrawal").into());
    }
    let (account, fee) =
        spend_fee(lib, version, credits, ShieldedFeeKind::Withdrawal, source).await?;
    let duffs = expected_duffs(credits, version)?;
    Ok((account, spend_quote(credits, fee, Some(duffs))))
}

/// Whether an unshield to the Core address `to` stays in the wallet.
pub(crate) async fn pays_itself(lib: &impl ShieldedLib, to: &str) -> Result<bool, ShieldedError> {
    let Ok(address) = core_address(lib.network(), to) else {
        return Ok(false);
    };
    Ok(lib.owns_core_address(&address).await?)
}

pub(crate) async fn unshield_quote(
    lib: &impl ShieldedLib,
    credits: u64,
    to: Option<&str>,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    keyset_closed(lib)?;
    if let Some(to) = to {
        gate(lib).await?;
        core_address(lib.network(), to)?;
    }
    unshield_plan(lib, credits).await
}

/// The quote of an unshield of `credits` to a Platform address: Platform's
/// range for it (more than nothing, at most `i64::MAX`) and its fee, the
/// flat cost of the address's credit included.
async fn unshield_to_platform_plan(
    lib: &impl ShieldedLib,
    credits: u64,
    source: Option<u32>,
) -> Result<(u32, ShieldedSpendQuote), ShieldedError> {
    let version = priced_gate(lib).await?;
    super::own_address_end::for_shielded(version)?;
    if credits == 0 {
        return Err(ShieldedError::BelowMinimum { min: 1, max: None });
    }
    if credits > i64::MAX as u64 {
        return Err(invalid("the amount is above Platform's largest unshield").into());
    }
    let (account, fee) =
        spend_fee(lib, version, credits, ShieldedFeeKind::Unshield, source).await?;
    Ok((account, spend_quote(credits, fee, None)))
}

pub(crate) async fn unshield_to_platform_quote(
    lib: &impl ShieldedLib,
    credits: u64,
    to: Option<&str>,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    keyset_closed(lib)?;
    if let Some(to) = to {
        gate(lib).await?;
        own_platform_address(lib, Some(to)).await?;
    }
    Ok(unshield_to_platform_plan(lib, credits, None).await?.1)
}

/// The lease `grant` names (a `flow` lease of this wallet), or a new one
/// redeemed from it.
pub(super) async fn authority(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    grant: &str,
    flow: FlowKind,
) -> Result<Lease, PlatformError> {
    match session.lease_for(&wallet, grant) {
        Some(lease) => {
            let lease = lease?;
            if lease.flow() != flow {
                return Err(PlatformError::GrantInvalid);
            }
            Ok(lease)
        }
        // A pool spend's payout is the Shielded source's (C-funding P15).
        None if flow == FlowKind::ContactPayFromBalance => Ok(session
            .begin_payout_lease(wallet, PaymentSource::Shielded, &[grant.to_owned()])
            .await?),
        None => Ok(session
            .begin_lease(wallet, flow, &[grant.to_owned()])
            .await?),
    }
}

/// The library's refusal of a spend as the facade's error: the pool's note
/// floor (Platform's `InsufficientPoolNotesError`, which the library hands
/// on as text) is its own kind, and so is a spend refused before anything
/// was sent. An unconfirmed result is no refusal, nor is a failed send
/// whose notes the library holds: `spend` keeps both pending.
pub(crate) fn spend_error(e: PlatformWalletError) -> ShieldedError {
    let e = super::errors::library_reason(e);
    match e {
        PlatformWalletError::ShieldedInsufficientBalance {
            available,
            required,
        } => ShieldedError::InsufficientFunds {
            needed: required,
            available,
        },
        PlatformWalletError::ShieldedBalanceHeld {
            available,
            required: Some(required),
            ..
        } => ShieldedError::InsufficientFunds {
            needed: required,
            available,
        },
        PlatformWalletError::ShieldedTooManyNotes {
            required_notes,
            max_notes,
        }
        | PlatformWalletError::ShieldedSpendTooManyNotes {
            needed: required_notes,
            max: max_notes,
        } => ShieldedError::TooManyNotes {
            notes: required_notes as u64,
            max: max_notes as u64,
            // The library reports counts only. Zero selects the message without an amount.
            most: 0,
        },
        // Retryable: the next sync moves the tree onto a recorded anchor
        // (operations.rs:2736, "wait for the next shielded sync").
        PlatformWalletError::ShieldedNoRecordedAnchor(_) => ShieldedError::not_synced(Wait::Tree),
        // Refused by the dispatch hook before anything was sent.
        PlatformWalletError::ShieldedDispatchRefused { .. } => ShieldedError::SpendRefused,
        // Refused before anything is read: the key set the seed derives is
        // not the bound account's, so the store and the vault disagree,
        // which no user action causes.
        PlatformWalletError::ShieldedKeysetMismatch { account } => {
            tracing::error!(account, "the spend's key set is not the bound account's");
            ShieldedError::SpendRefused
        }
        PlatformWalletError::ShieldedBroadcastFailed(ref text) => match pool_notes(text) {
            Some((notes, required)) => ShieldedError::PoolTooSmall { notes, required },
            None => PlatformError::from(e).into(),
        },
        e => PlatformError::from(e).into(),
    }
}

/// The counts in Platform's `InsufficientPoolNotesError` text ("Shielded
/// pool has insufficient notes …: pool has {current} notes but minimum
/// {required} required"), from its last "pool has".
fn pool_notes(text: &str) -> Option<(u64, u64)> {
    let (_, rest) = text.rsplit_once("pool has ")?;
    let (notes, rest) = rest.split_once(" notes but minimum ")?;
    let (required, _) = rest.split_once(" required")?;
    Some((notes.trim().parse().ok()?, required.trim().parse().ok()?))
}

/// The known broadcast refusal carried on a pending spend outcome when the
/// library kept its signed transition or note hold in place.
fn pending_reason(e: &PlatformWalletError) -> Option<ShieldedPendingReason> {
    let text = match e {
        PlatformWalletError::ShieldedBroadcastFailed(text) => text.as_str(),
        PlatformWalletError::ShieldedSpendUnconfirmed { reason, .. } => reason.as_str(),
        _ => return None,
    };
    pool_notes(text)
        .map(|(notes, required)| ShieldedPendingReason::PoolTooSmall { notes, required })
}

/// What a spend that went out left.
pub(super) struct Spent {
    pub(super) balance: u64,
    /// Platform's fee for the transition as it was armed (quoted again
    /// under the hold), which may differ from an earlier quote's.
    pub(super) fee: u64,
    pub(super) state: ShieldedSpendState,
    pub(super) unresolved: Option<UnresolvedSpend>,
    pub(super) pending_reason: Option<ShieldedPendingReason>,
    /// An unshield to a Platform address: its `FromShielded` record's row,
    /// once the hook armed it.
    record: Option<String>,
}

/// An unshield to a Platform address the wallet is about to sign (C-routes
/// C1-9): set by `spend` under the wallet's shielded lock for the
/// library's call. The hook's accept checks the signed transition against
/// it, arms its `FromShielded` record and notes the record's row here.
#[derive(Debug, Clone)]
pub(crate) struct UnshieldIntent {
    pub(crate) to: PlatformAddress,
    pub(crate) credits: u64,
    /// What the quote charges the grant: `credits` and the fee, the
    /// transition's whole amount.
    pub(crate) total: u64,
    pub(crate) top_up: Option<TopUpIntent>,
    pub(crate) record: Option<String>,
}

/// The wallet's [`UnshieldIntent`], standing while this lives.
struct IntentSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> IntentSlot<'a> {
    fn set(
        session: &'a NetworkSession,
        wallet: WalletId,
        (to, top_up): (PlatformAddress, Option<TopUpIntent>),
        (credits, total): (u64, u64),
    ) -> Self {
        let intent = UnshieldIntent {
            to,
            credits,
            total,
            top_up,
            record: None,
        };
        (session.platform.unshield_intents.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .insert(wallet, intent);
        Self { session, wallet }
    }

    fn record(&self) -> Option<String> {
        (self.session.platform.unshield_intents.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .get(&self.wallet)
            .and_then(|i| i.record.clone())
    }
}

impl Drop for IntentSlot<'_> {
    fn drop(&mut self) {
        (self.session.platform.unshield_intents.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.wallet);
    }
}

/// Who the wallet's next Shielded send pays, standing while this lives: the
/// hook's accept keeps it beside the send's activity ([`keep_payee`]).
pub(super) struct PayeeSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> PayeeSlot<'a> {
    pub(super) fn set(session: &'a NetworkSession, wallet: WalletId, payee: ShieldPayee) -> Self {
        guard(&session.platform.shielded_payees).insert(wallet, payee);
        Self { session, wallet }
    }
}

impl Drop for PayeeSlot<'_> {
    fn drop(&mut self) {
        guard(&self.session.platform.shielded_payees).remove(&self.wallet);
    }
}

const PAYEE_PREFIX: &str = dw_appdb::SHIELDED_PAYEE_PREFIX;

/// Keeps who the send of `activity` pays, sealed as its recipient is, beside
/// the wallet's dispatch marks: like the journal's record of the send it is
/// there again when a removed wallet is added back. A failure never refuses the
/// send.
pub(super) async fn keep_payee(session: &NetworkSession, wallet: WalletId, activity: [u8; 32]) {
    let Some(payee) = guard(&session.platform.shielded_payees)
        .get(&wallet)
        .cloned()
    else {
        return;
    };
    let vault = session.vault().clone();
    let id = wallet.to_string();
    let kept = session
        .appdb_op(move |db| {
            let key = format!("{PAYEE_PREFIX}{}", hex::encode(activity));
            let value = super::shielded_metadata::seal(&vault, &id, &key, &payee)?;
            db.set_setting_durable(&dw_appdb::dispatch_scope(&id), &key, Some(&value))
        })
        .await;
    if let Err(e) = kept {
        tracing::warn!(wallet_id = %wallet, error = %e, "who a shielded send pays was not kept");
    }
}

/// Whom the wallet's sends from the pool paid by username ([`keep_payee`]), by
/// activity id.
#[derive(Default)]
pub(super) struct KeptPayees {
    pub(super) named: HashMap<String, super::payments::Counterparty>,
    /// Those that paid one, but whose record never opens again.
    pub(super) lost: HashSet<String>,
    /// Whether every other one could be opened now.
    pub(super) all_opened: bool,
}

/// [`KeptPayees`]. An error while the wallet may not show private details.
pub(super) async fn kept_payees(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<KeptPayees, PlatformError> {
    if !super::shielded_metadata::can_show(session.vault()) {
        return Err(PlatformError::Unavailable);
    }
    let vault = session.vault().clone();
    let id = wallet.to_string();
    session
        .appdb_op(move |db| {
            // Up to 1.0.2 they were kept in the wallet's own settings.
            let read = |scope: &str| db.settings_with_prefix_lossy(scope, PAYEE_PREFIX);
            let mut kept = read(&dw_appdb::local_scope(&id))?;
            kept.extend(read(&dw_appdb::dispatch_scope(&id))?);
            let mut payees = KeptPayees {
                all_opened: true,
                ..KeptPayees::default()
            };
            for (key, value) in kept {
                let activity = key[PAYEE_PREFIX.len()..].to_owned();
                // One that is no text is there, and names nobody.
                let value = value.unwrap_or_default();
                match super::shielded_metadata::try_open::<ShieldPayee>(&vault, &id, &key, &value) {
                    Ok(Some(payee)) if payee.valid() => {
                        payees.named.insert(activity, payee.counterparty());
                    }
                    Ok(_) => {
                        payees.lost.insert(activity);
                    }
                    Err(_) => payees.all_opened = false,
                }
            }
            Ok(payees)
        })
        .await
        .map_err(PlatformError::from)
}

/// Whom one send from the pool paid by username, as [`keep_payee`] kept it.
pub(super) enum KeptPayee {
    None,
    Named(super::payments::Counterparty),
    /// It paid one, but the record of whom never opens again.
    Lost,
    /// The same, but it may open later: the wallet is locked, or the system's
    /// key store doesn't answer.
    Unread,
}

/// [`KeptPayee`] of the send `activity`.
pub(super) fn kept_payee_of(
    db: &dw_appdb::AppDb,
    vault: &dw_vault::Vault,
    wallet: WalletId,
    activity: [u8; 32],
) -> Result<KeptPayee, dw_appdb::AppDbError> {
    let (wallet, key) = (
        wallet.to_string(),
        format!("{PAYEE_PREFIX}{}", hex::encode(activity)),
    );
    // Up to 1.0.2 they were kept in the wallet's own settings.
    for scope in [
        dw_appdb::dispatch_scope(&wallet),
        dw_appdb::local_scope(&wallet),
    ] {
        let Some((_, value)) = (db.settings_with_prefix_lossy(&scope, &key)?.into_iter()).next()
        else {
            continue;
        };
        let value = value.unwrap_or_default();
        let kept = super::shielded_metadata::try_open::<ShieldPayee>(vault, &wallet, &key, &value);
        return Ok(match kept {
            Ok(Some(payee)) if payee.valid() => KeptPayee::Named(payee.counterparty()),
            Ok(_) => KeptPayee::Lost,
            Err(_) => KeptPayee::Unread,
        });
    }
    Ok(KeptPayee::None)
}

/// Names the username each send of `rows` from the pool paid, where
/// [`keep_payee`] kept one. None while the wallet may not show private details.
pub(super) async fn name_sends(
    session: &NetworkSession,
    wallet: WalletId,
    rows: &mut [ShieldedActivity],
) {
    let unnamed =
        |r: &ShieldedActivity| r.kind == ShieldedActivityKind::Sent && r.contact.is_none();
    if !super::shielded_metadata::can_show(session.vault()) || !rows.iter().any(unnamed) {
        return;
    }
    let kept = kept_payees(session, wallet).await.unwrap_or_else(|e| {
        tracing::warn!(wallet_id = %wallet, error = %e, "could not read who shielded sends paid");
        Default::default()
    });
    for row in rows.iter_mut().filter(|r| unnamed(r)) {
        row.contact = kept.named.get(&row.id).cloned();
    }
}

/// The `FromShielded` record of the unshield `payload` hands the hook: what
/// its signed transition credits, checked against the wallet's
/// [`UnshieldIntent`] (the address the engine accepted, and exactly the
/// total it quoted and charged the grant: the credits and the fee). None
/// stands, or another transition: refused before anything is written.
fn unshield_record(
    session: &NetworkSession,
    payload: &ShieldedDispatchPayload,
) -> Result<super::platform_moves::FromShieldedRecord, DispatchRefused> {
    use dpp::serialization::PlatformDeserializableTrusted;
    use dpp::state_transition::StateTransition;
    use dpp::state_transition::unshield_transition::accessors::UnshieldTransitionAccessorsV0;
    let intent = (session.platform.unshield_intents.lock())
        .unwrap_or_else(PoisonError::into_inner)
        .get(&WalletId(payload.wallet_id))
        .cloned()
        .ok_or_else(|| refused("an unshield the engine did not start"))?;
    let st = StateTransition::deserialize_from_bytes_trusted(&payload.st_bytes)
        .map_err(|e| refused(format!("the unshield does not decode: {e}")))?;
    let StateTransition::Unshield(unshield) = st else {
        return Err(refused("the unshield's transition is not an unshield"));
    };
    if *unshield.output_address() != intent.to
        || unshield.unshielding_amount() != intent.total
        || intent.total <= intent.credits
    {
        return Err(refused("the unshield is not the one the engine accepted"));
    }
    let to = intent.to.to_bech32m_string(session.vault.network());
    let mut record = super::platform_moves::FromShieldedRecord::staged(
        super::platform_moves::FromShieldedSource::Unshield,
        (payload.activity_id, payload.st_hash),
        to,
        intent.credits,
    );
    record.top_up = intent.top_up;
    Ok(record)
}

/// The spendable balance as the library holds it now; 0 when it cannot be
/// read (the spend went out either way).
async fn balance(lib: &impl ShieldedLib) -> u64 {
    (lib.ledger().await.ok().flatten()).map_or(0, |l| l.spendable)
}

/// The spendable balance right after Platform confirmed a move, read with
/// no scan: the library marked the spent notes spent on the confirmation,
/// and a change or new note is the library's only once a pass finds it, so
/// this never reads more than is spendable. That pass runs in the
/// background ([`ShieldedLib::refresh_later`]); the move does not wait for
/// it.
async fn refresh_balance(lib: &impl ShieldedLib) -> u64 {
    lib.refresh_later();
    balance(lib).await
}

/// Writes the engine's marker of the spend the library just could not
/// confirm and kept no record of (DEC-1057): the reservations it made for
/// it before its broadcast, those of an activity not reserved before, give
/// its activity id, anchor and nullifiers (one spend's by construction:
/// one `pending_entry`, operations.rs:1822-1840). Exactly one such spend,
/// or an error.
async fn mark_unrecorded(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    reserved_before: &HashSet<[u8; 32]>,
) -> Result<(), String> {
    let reserved = lib.reservations().await.map_err(|e| e.to_string())?;
    // Activity → (anchor, nullifiers).
    type Reserved = ([u8; 32], Vec<[u8; 32]>);
    let mut spends: BTreeMap<[u8; 32], Reserved> = BTreeMap::new();
    for (nullifier, anchor, activity, _) in reserved {
        let Some(activity) = activity.filter(|a| !reserved_before.contains(a)) else {
            continue;
        };
        spends
            .entry(activity)
            .or_insert((anchor, Vec::new()))
            .1
            .push(nullifier);
    }
    let mut spends = spends.into_iter();
    let (Some((activity, (anchor, nullifiers))), None) = (spends.next(), spends.next()) else {
        return Err("the library holds no single new reservation of the spend".into());
    };
    (session.leases)
        .record_unrecorded_spend(wallet, activity, anchor, nullifiers)
        .await
}

/// What a spend is quoted as before anything is signed: a send to a
/// shielded address, a withdrawal to Core, or an unshield to Platform.
pub(super) enum Quoting<'a> {
    Send(&'a str),
    Token(&'a TokenPayment),
    /// To the wallet's own Dash wallet for that purpose, or (`None`) to a
    /// contact's address in one step.
    Withdraw(Option<super::MovePurpose>),
    Unshield,
}

/// A spend past its gates under the wallet's lock: the passes held, its
/// quote under the hold, the lease that signs it.
pub(super) struct Armed<'s> {
    pub(super) account: u32,
    hold: tokio::sync::RwLockWriteGuard<'s, ()>,
    pub(super) quote: ShieldedSpendQuote,
    pub(super) lease: Lease,
    /// For a payment that waits for it: the height the wallet was scanned to.
    scanned: Option<u32>,
}

/// A spend of `credits` to `to` under a `ShieldedSpend` lease from `grant`,
/// charged the total of its quote under the hold, so what the lease is
/// charged is what the library builds (Opus r1 m1). One the library could
/// not confirm is `Pending` with the record the library keeps of it
/// (module doc), never an error: the host must not offer to send it again.
async fn spend(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (credits, reviewed): (u64, Option<super::ReviewedMove>),
    grant: &str,
    to: &To,
    memo: [u8; MEMO_BYTES],
) -> Result<Spent, ShieldedError> {
    let flow = FlowKind::ShieldedSpend;
    let redeems = session.lease_for(&wallet, grant).is_none();
    let of = (credits, to.quoting());
    let as_reviewed = |quote: &ShieldedSpendQuote, _: &[ShieldedNote]| {
        reviewed.map_or(Ok(()), |reviewed| reviewed.check(quote))
    };
    let check = (None, as_reviewed);
    let armed = arm_checked(session, wallet, lib, of, grant, flow, check).await?;
    let lease = armed.lease.clone();
    let sent = send_armed(session, wallet, lib, armed, to, memo).await;
    if redeems && sent.as_ref().is_err_and(super::shielded_move::held_back) {
        session.give_back_unused(&lease, grant);
    }
    sent
}

/// A spend's steps up to its signature, under the wallet's lock: the hook
/// again, the passes held, the quote again under the hold, the grant's
/// cap, then the `flow` lease redeemed from `grant`. Every refusal keeps
/// the grant.
pub(super) async fn arm<'s>(
    session: &'s Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    spend: (u64, Quoting<'_>),
    grant: &str,
    flow: FlowKind,
) -> Result<Armed<'s>, ShieldedError> {
    let any = (None, |_: &ShieldedSpendQuote, _: &[ShieldedNote]| Ok(()));
    arm_checked(session, wallet, lib, spend, grant, flow, any).await
}

/// [`arm`], with the spend's account forced if one is named, and `check` asked
/// of the quote and its account's notes under the hold, before the grant's cap
/// is read or the grant redeemed, so its refusal keeps the grant. A forced account
/// that cannot fund the spend refuses it: another account is never
/// quoted.
pub(super) async fn arm_checked<'s>(
    session: &'s Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (credits, quoting): (u64, Quoting<'_>),
    grant: &str,
    flow: FlowKind,
    (source, check): (
        Option<u32>,
        impl FnOnce(&ShieldedSpendQuote, &[ShieldedNote]) -> Result<(), ShieldedError>,
    ),
) -> Result<Armed<'s>, ShieldedError> {
    // Again under the wallet's lock, before the quote, the grant or a key.
    unhooked(lib).await?;
    // No pass runs from here until the library's call has returned and its
    // outcome is read: one admitted meanwhile could find what the library
    // stores on an unknown result and re-send it before `admit_pass` saw it.
    let hold = hold_passes(session).await?;
    // Quoted again under the hold and the wallet's lock: nothing changes
    // the notes the library selects from now (a pass could, up to the
    // hold), so its fee is the one the library builds, at the version
    // `priced_gate` reads now. Checked against the grant before it is
    // redeemed, so every refusal keeps it: a fee above what the grant
    // confirmed is `platform.grant_exceeded`, nothing signed (Opus r1 m1).
    super::shielded_move::settle_for_spend(session, wallet, lib).await?;
    let (account, quote) = match quoting {
        Quoting::Send(text) => send_quote_source(lib, text, credits, source).await?,
        Quoting::Token(payment) => (SHIELDED_ACCOUNT, token_plan(lib, payment).await?),
        Quoting::Withdraw(_) => unshield_plan_source(lib, credits, source).await?,
        Quoting::Unshield => unshield_to_platform_plan(lib, credits, source).await?,
    };
    if source.is_some_and(|forced| account != forced) {
        return Err(ShieldedError::CoinsChanged);
    }
    let notes = match source {
        Some(forced) => lib.spend_sources().await?.remove(&forced),
        None => None,
    };
    check(&quote, &notes.unwrap_or_default())?;
    let remaining = grant_cap(session, wallet, grant, BudgetPurpose::Credits).await?;
    if quote.total_credits > remaining {
        return Err(PlatformError::GrantExceeded {
            purpose: BudgetPurpose::Credits,
            needed: quote.total_credits,
            remaining,
        }
        .into());
    }
    // Held until the grant is redeemed: no stop of the sync comes between.
    let admitted = match quoting {
        Quoting::Withdraw(Some(purpose)) => session.admit_move(wallet, purpose).await?,
        _ => None,
    };
    let lease = authority(session, wallet, grant, flow).await?;
    let scanned = admitted.map(|(scanned, _)| scanned);
    Ok(Armed {
        account,
        hold,
        quote,
        lease,
        scanned,
    })
}

/// Signs and sends the spend `armed` holds to `to`; see [`spend`].
pub(super) async fn send_armed(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    armed: Armed<'_>,
    to: &To,
    memo: [u8; MEMO_BYTES],
) -> Result<Spent, ShieldedError> {
    let operation = match to {
        To::Shielded(..) => "transfer",
        To::Token(..) => "token_transfer",
        To::Core(..) => "withdraw",
        To::Platform(..) => "unshield",
    };
    let Armed {
        account,
        hold,
        quote,
        lease,
        scanned,
    } = armed;
    let fee = quote.fee_credits;
    let permit = write_permit(&lease, operation, quote.total_credits)?;
    // A pending spend's change is no note of the library's until a pass
    // finds it: its balance after is the one before less what it spends.
    let after = balance(lib).await.saturating_sub(quote.total_credits);
    // The records and reservations before, to tell this spend's (spends of
    // the wallet run one at a time, under its lock, and no pass runs
    // under the hold).
    let before: HashSet<String> = (lib.unresolved().await?.into_iter())
        .map(|u| u.activity_id)
        .collect();
    let reserved_before: HashSet<[u8; 32]> = (lib.reservations().await?.into_iter())
        .filter_map(|(_, _, activity, _)| activity)
        .collect();
    let held_before = lib.held_spends().await?;
    let intent = match to {
        To::Platform(address, top_up) => Some(IntentSlot::set(
            session,
            wallet,
            (*address, top_up.clone()),
            (quote.credits, quote.total_credits),
        )),
        _ => None,
    };
    let purchase = match to {
        To::Core(address, _, Some(purchase)) => {
            let pays = (address, quote.credits);
            Some(PurchaseSlot::set(session, wallet, purchase, pays)?)
        }
        _ => None,
    };
    let standing =
        scanned.map(|scanned| super::payment_sync::MoveSlot::set(session, wallet, scanned));
    let sent = leased(&lease, async {
        move_progress::advance(MoveStage::ShieldedProof);
        match to {
            To::Shielded(address, _) => {
                lib.transfer(&permit, account, address, quote.credits, memo)
                    .await
            }
            To::Token(address, payment) => lib.transfer_token(&permit, address, payment).await,
            To::Core(address, ..) => lib.withdraw(&permit, account, address, quote.credits).await,
            To::Platform(address, _) => {
                lib.unshield(&permit, account, address, quote.credits).await
            }
        }
    })
    .await;
    let record = intent.as_ref().and_then(IntentSlot::record);
    let held_back = standing.as_ref().and_then(|s| s.refused());
    drop((intent, purchase, standing));
    permit.finish(sent.is_ok());
    session
        .hub
        .pump
        .mark_platform(wallet, [PlatformChange::Shielded]);
    match sent {
        Ok(()) if matches!(to, To::Token(..)) => {
            let unresolved = lib
                .unresolved()
                .await
                .unwrap_or_default()
                .into_iter()
                .find(|u| !before.contains(&u.activity_id));
            drop(hold);
            lib.refresh_later();
            Ok(Spent {
                fee,
                balance: after,
                state: ShieldedSpendState::Pending,
                unresolved,
                pending_reason: None,
                record,
            })
        }
        Ok(()) => {
            drop(hold);
            // The change note is the library's once a pass finds it.
            Ok(Spent {
                fee,
                balance: refresh_balance(lib).await,
                state: ShieldedSpendState::Done,
                unresolved: None,
                pending_reason: None,
                record,
            })
        }
        Err(SpendError::Library(e))
            if matches!(*e, PlatformWalletError::ShieldedSpendUnconfirmed { .. }) =>
        {
            let pending_reason = pending_reason(&e);
            let unresolved = (lib.unresolved().await.unwrap_or_default().into_iter())
                .find(|u| !before.contains(&u.activity_id));
            match &unresolved {
                Some(u) => {
                    tracing::warn!(
                        operation,
                        activity_id = %u.activity_id,
                        transition = %u.transition,
                        "a shielded spend's result is unconfirmed; it stays pending and the \
                         library re-sends its signed transition during sync passes"
                    );
                    drop(hold);
                }
                None => {
                    // The library lists no record of the spend (it writes
                    // one before the first broadcast,
                    // `arm_redrive_before_broadcast`, operations.rs:4445-4515):
                    // nothing of its keeps the spend past the session. The
                    // engine's own marker does (DEC-1057), before the send
                    // returns; without it the send is an error saying the
                    // payment may still go through, never a silent success.
                    tracing::warn!(
                        operation,
                        error = %e,
                        "a shielded spend's result is unconfirmed and the library kept no \
                         transition to re-send; it is marked until a scan finds its notes spent"
                    );
                    if let Err(detail) =
                        mark_unrecorded(session, wallet, lib, &reserved_before).await
                    {
                        tracing::error!(
                            operation,
                            %detail,
                            "an unrecorded shielded spend could not be marked"
                        );
                        return Err(PlatformError::BroadcastUnknown {
                            artifact: format!("shielded {operation}"),
                        }
                        .into());
                    }
                }
            }
            Ok(Spent {
                fee,
                balance: after,
                state: ShieldedSpendState::Pending,
                unresolved,
                pending_reason,
                record,
            })
        }
        Err(SpendError::Lease(e)) => Err(PlatformError::from(e).into()),
        Err(SpendError::Library(e)) => {
            // A send that failed after the library stored the spend proves
            // nothing about an earlier one, and does not say the library
            // let go of it. It may still hold the signed transition to
            // send in a later pass (it could not write the spend's end),
            // or hold its notes with no proof of either outcome: both are
            // pending, not failed. An error only when both reads show
            // nothing new of the spend; one that cannot be told may still
            // go through.
            let (held, stored) = match (lib.held_spends().await, lib.unresolved().await) {
                (Ok(held), Ok(stored)) => (held, stored),
                (held, stored) => {
                    let read = held.err().or(stored.err());
                    tracing::error!(
                        operation,
                        error = %e,
                        ?read,
                        "a shielded spend failed and what the library holds of it could not \
                         be read"
                    );
                    return Err(PlatformError::BroadcastUnknown {
                        artifact: format!("shielded {operation}"),
                    }
                    .into());
                }
            };
            let armed = (stored.into_iter()).find(|u| !before.contains(&u.activity_id));
            if let Some(u) = &armed {
                tracing::warn!(
                    operation,
                    error = %e,
                    activity_id = %u.activity_id,
                    transition = %u.transition,
                    "a shielded spend failed and the library still holds its signed \
                     transition; it stays pending and a sync pass may send it"
                );
            } else if held.is_subset(&held_before) {
                return Err(match held_back {
                    Some(state) => PlatformError::SyncNotReady { state }.into(),
                    None => spend_error(*e),
                });
            } else {
                tracing::warn!(
                    operation,
                    error = %e,
                    "a shielded spend failed after it was stored; the library holds its \
                     notes and it stays pending"
                );
            }
            let pending_reason = pending_reason(&e);
            drop(hold);
            Ok(Spent {
                fee,
                balance: after,
                state: ShieldedSpendState::Pending,
                unresolved: armed,
                pending_reason,
                record,
            })
        }
    }
}

/// Refuses a new way into the pool, and the quote of a spend from it, while
/// the library cannot spend from the key set: what goes in could not come
/// out in this build. Asked before any read, after only the mainnet and
/// payee refusals that come first, so nothing is quoted, locked or granted
/// and no receive address is issued. Finishing a shield
/// already sent (`resume`, Repair's `ShieldLocks`) is not refused.
pub(crate) fn keyset_closed(lib: &impl ShieldedLib) -> Result<(), ShieldedError> {
    if lib.keyset_spends() {
        Ok(())
    } else {
        Err(PlatformError::Unavailable.into())
    }
}

/// Refuses a spend while the library cannot spend from the key set
/// ([`ShieldedLib::keyset_spends`]), or while the coordinator has no dispatch
/// hook, when the library would send what the engine never accepted. `send`
/// and `unshield` ask before anything else, and a registration's funding step
/// before its lease, so the refusal quotes nothing, issues no address and
/// keeps the grant.
pub(super) async fn unhooked(lib: &impl ShieldedLib) -> Result<(), ShieldedError> {
    if !lib.keyset_spends() || !lib.hooked().await {
        return Err(PlatformError::Unavailable.into());
    }
    Ok(())
}

pub(super) async fn journal_pending(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<bool, PlatformError> {
    session
        .leases
        .shielded_spend_pending(wallet)
        .await
        .map_err(store_error)
}

/// Whether an earlier Shielded spend of `wallet`, from any of its accounts,
/// may still go through.
pub(super) async fn spend_pending(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<bool, ShieldedError> {
    Ok(!lib.reservations().await?.is_empty()
        || !lib.unresolved().await?.is_empty()
        || journal_pending(session, wallet).await?)
}

async fn token_plan(
    lib: &impl ShieldedLib,
    payment: &TokenPayment,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    unhooked(lib).await?;
    priced_gate(lib).await?;
    ready_ledger(lib).await?;
    let fee = lib.token_fee(payment).await?;
    Ok(spend_quote(0, fee, None))
}

pub(super) async fn token_quote(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    payment: &TokenPayment,
    to: &str,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    shielded_address(lib.network(), to)?;
    token_settled(session, wallet, lib).await?;
    token_plan(lib, payment).await
}

/// `shielded.spend_pending` while an earlier Shielded spend of the wallet
/// has not settled: every token transfer the library accepts stays pending
/// until a pass proves it, and one of unknown result may still go through,
/// so a second would spend other notes. A read that fails refuses too.
async fn token_settled(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<(), ShieldedError> {
    if spend_pending(session, wallet, lib).await? {
        return Err(ShieldedError::SpendPending);
    }
    Ok(())
}

pub(super) async fn send_token(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    payment: TokenPayment,
    to: &str,
    grant: &str,
) -> Result<(), ShieldedError> {
    let to = To::Token(shielded_address(lib.network(), to)?, payment);
    let lock = wallet_lock(session, wallet);
    let _spending = lock.lock().await;
    confirm_unrecorded(session, wallet, false).await?;
    token_settled(session, wallet, lib).await?;
    // The signing window's limit counts DASH, not tokens.
    session.require_asked(grant).map_err(PlatformError::from)?;
    session.grant_pays(wallet, grant, None)?;
    spend(session, wallet, lib, (0, None), grant, &to, [0; MEMO_BYTES]).await?;
    Ok(())
}

pub(crate) async fn send(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (to, credits): (&str, u64),
    memo: Option<&str>,
    grant: &str,
    options: super::ShieldedSendOptions,
) -> Result<ShieldedSpendOutcome, ShieldedError> {
    unhooked(lib).await?;
    let memo = memo_field(memo)?;
    let address = shielded_address(lib.network(), to)?;
    let recipient = super::abandoned_payment::To {
        identity: options.tip.as_ref().map(|payee| payee.identity.clone()),
        shielded: Some(address),
        ..Default::default()
    };
    // Before it waits for anything: one to the same person waits for this one.
    let _sends = super::open_sends::Sends::to(session, wallet, recipient.clone());
    let _spending = super::earlier_payment::turn_to(session, wallet, &recipient).await?;
    confirm_unrecorded(session, wallet, options.confirm_unrecorded).await?;
    // Recovery deliberately stores no recipient. A previous transfer could pay
    // this identity even if it has since changed its published address.
    if options.tip.is_some() && spend_pending(session, wallet, lib).await? {
        return Err(ShieldedError::TipPending);
    }
    // Before the grant, so a refusal keeps it; `spend` quotes again under
    // the hold.
    send_quote(lib, to, credits).await?;
    let mut accepted = super::abandoned_payment::accepted(&options.accept_earlier)?;
    let lost =
        super::open_sends::confirmed(session, wallet, &recipient, options.confirm_unrecorded)
            .await?;
    accepted.extend(lost);
    let payee = options.tip.as_ref();
    let admitted =
        super::earlier_payment::admit(session, wallet, lib, to, payee, &accepted, false).await?;
    let _paying = match options.invoice {
        Some(invoice) => {
            if let Err(why) = super::shielded_invoice::payable(session, invoice).await {
                tracing::warn!(wallet_id = %wallet, %why, "a shielded invoice payment was not started");
                return Err(ShieldedError::SpendRefused);
            }
            Some(super::shielded_invoice::InvoiceSlot::set(
                session, wallet, invoice,
            ))
        }
        None => None,
    };
    let to = To::Shielded(address, to.trim().to_owned());
    let payee = (options.tip).map(|payee| PayeeSlot::set(session, wallet, payee));
    let spent = spend(session, wallet, lib, (credits, None), grant, &to, memo).await?;
    drop(payee);
    if spent.state == ShieldedSpendState::Done {
        super::payee_paid(
            session,
            wallet,
            &recipient,
            &accepted,
            &admitted.on_record(),
        )
        .await;
    }
    let To::Shielded(_, to) = to else {
        unreachable!("a send pays a shielded address")
    };
    Ok(outcome(credits, to, spent))
}

pub(crate) async fn unshield(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    credits: u64,
    to: Option<&str>,
    grant: &str,
    (confirmed, purpose): (bool, super::MovePurpose),
) -> Result<ShieldedSpendOutcome, ShieldedError> {
    let (outcome, _) = unshield_fee(
        session,
        wallet,
        lib,
        (credits, None),
        (to, None),
        grant,
        (confirmed, purpose),
    )
    .await?;
    Ok(outcome)
}

/// [`unshield`], for the gift card payment `purchase` (its link is kept
/// before the send), with Platform's fee for the transition as it was
/// armed.
pub(crate) async fn unshield_fee(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (credits, reviewed): (u64, Option<super::ReviewedMove>),
    (to, purchase): (Option<&str>, Option<MovePurchase>),
    grant: &str,
    (confirmed, purpose): (bool, super::MovePurpose),
) -> Result<(ShieldedSpendOutcome, u64), ShieldedError> {
    session.check_move(wallet, purpose).await?;
    unhooked(lib).await?;
    let recipient = to.and_then(|to| core_address(lib.network(), to).ok());
    let _sends = recipient.map(|address| {
        let to = super::abandoned_payment::To {
            addresses: vec![address],
            ..Default::default()
        };
        super::open_sends::Sends::to(session, wallet, to)
    });
    let lock = wallet_lock(session, wallet);
    let _spending = lock.lock().await;
    confirm_unrecorded(session, wallet, confirmed).await?;
    planned(session, unshield_quote(lib, credits, to)).await?;
    let to = match to {
        Some(to) => to.to_owned(),
        None => lib.receive_address().await?,
    };
    let address = core_address(lib.network(), &to)?;
    let to_core = To::Core(address, Some(purpose), purchase);
    let spent = spend(
        session,
        wallet,
        lib,
        (credits, reviewed),
        grant,
        &to_core,
        [0; MEMO_BYTES],
    )
    .await?;
    let fee = spent.fee;
    Ok((outcome(credits, to.trim().to_owned(), spent), fee))
}

/// **Test only**: [`unshield_to_platform_fee`] of no top-up, its outcome.
#[cfg(test)]
pub(crate) async fn unshield_to_platform(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    credits: u64,
    to: Option<&str>,
    grant: &str,
    confirmed: bool,
) -> Result<UnshieldToPlatformOutcome, ShieldedError> {
    let to = (to, None);
    let (outcome, _) =
        unshield_to_platform_fee(session, wallet, lib, (credits, None), to, grant, confirmed)
            .await?;
    Ok(outcome)
}

/// Shielded → Platform (C-routes D-C1, C1b): `unshield`'s gates, then the
/// own-address rule (C1-1) before the quote and the grant, then the spend
/// to that address, for the identity top-up `top_up` (its record keeps
/// it). With Platform's fee for the transition as it was armed.
pub(crate) async fn unshield_to_platform_fee(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    (credits, reviewed): (u64, Option<super::ReviewedMove>),
    (to, top_up): (Option<&str>, Option<TopUpIntent>),
    grant: &str,
    confirmed: bool,
) -> Result<(UnshieldToPlatformOutcome, u64), ShieldedError> {
    unhooked(lib).await?;
    let lock = wallet_lock(session, wallet);
    let _spending = lock.lock().await;
    confirm_unrecorded(session, wallet, confirmed).await?;
    let address = own_platform_address(lib, to).await?;
    unshield_to_platform_plan(lib, credits, None).await?;
    let to = To::Platform(address, top_up);
    let of = (credits, reviewed);
    let spent = spend(session, wallet, lib, of, grant, &to, [0; MEMO_BYTES]).await?;
    let outcome = UnshieldToPlatformOutcome {
        credits,
        balance: spent.balance,
        to: address.to_bech32m_string(lib.network()),
        state: spent.state,
        unresolved: spent.unresolved,
        pending_reason: spent.pending_reason,
        record: spent.record,
    };
    Ok((outcome, spent.fee))
}

fn outcome(credits: u64, to: String, spent: Spent) -> ShieldedSpendOutcome {
    ShieldedSpendOutcome {
        credits,
        balance: spent.balance,
        to,
        state: spent.state,
        unresolved: spent.unresolved,
        pending_reason: spent.pending_reason,
    }
}

// MARK: shields

/// Platform's flat fee for a ShieldFromAssetLock of one output, taken from
/// the lock's credits (platform-wallet's `shield_from_asset_lock_pool_fee`):
/// the minimum shielded fee of its two actions plus the asset lock's base
/// cost.
pub(crate) fn shield_pool_fee(version: &PlatformVersion) -> Result<u64, ShieldedError> {
    let base = (version.dpp.state_transitions.identities.asset_locks)
        .required_asset_lock_duff_balance_for_processing_start_for_address_funding
        .saturating_mul(CREDITS_PER_DUFF);
    let fee = compute_minimum_shielded_fee(MIN_ACTIONS, version).map_err(internal)?;
    Ok(fee.saturating_add(base))
}

/// A shield lock Platform has not been seen to take.
pub(super) struct OpenShield {
    pub(super) lock: LockInfo,
    /// It may be taken: Platform said so unproved, or a restore read this
    /// device's lock back from the chain (`RecoveredFromChain`).
    pub(super) consumption_unknown: bool,
}

/// The wallet's shield locks Platform has not been seen to take (module
/// doc), `platform.unavailable` until the journal is read. The library's
/// `Consumed` mark does not survive SPV seeing the lock transaction again
/// in a later session (the row comes back `Broadcast`, then proved), so a
/// proved apply is also recorded in the dispatch journal (`top_up_settled`,
/// as `topup.rs` records its own). A lock Platform proved partly used is
/// not one ([`ShieldedLib::partly_used`]): a shield of it fails every time.
pub(super) async fn open_shields(lib: &impl ShieldedLib) -> Result<Vec<OpenShield>, ShieldedError> {
    let ours = lib.own_locks().ok_or(PlatformError::Unavailable)?;
    let settled = lib.settled_locks().await;
    let unknown = lib.unknown_locks().await;
    let partly_used = lib.partly_used().await?;
    Ok((lib.shield_locks().await.into_iter())
        .filter(|l| !settled.contains(&l.outpoint.txid))
        .filter(|l| !partly_used.contains(&l.outpoint))
        .filter_map(|lock| {
            // Another wallet's or an earlier install's, whatever its status:
            // the recovery's (`unfinished_shields`), which reads Platform's
            // proved state of it. A restore reads one back
            // `RecoveredFromChain`, or with no proof when it saw the block
            // before its ChainLock, which a later resume can turn
            // `ChainLocked` (#1717).
            if !ours.contains(&lock.outpoint.txid) {
                return None;
            }
            let consumption_unknown = match lock.status {
                LockStatus::Consumed => return None,
                LockStatus::RecoveredFromChain => true,
                _ => unknown.contains(&lock.outpoint.txid),
            };
            Some(OpenShield {
                lock,
                consumption_unknown,
            })
        })
        .collect())
}

async fn pending_shields(lib: &impl ShieldedLib) -> Result<Vec<PendingShield>, ShieldedError> {
    let mut out: Vec<_> = (open_shields(lib).await?.into_iter())
        .map(|o| PendingShield {
            payment_plan: None,
            recipient_unavailable: false,
            recipient: None,
            recipient_user: None,
            said: None,
            paid_since: None,
            txid: o.lock.outpoint.txid.to_string(),
            duffs: o.lock.amount,
            delivers: super::shield_used::delivers(lib, o.lock.amount),
            proved: o.lock.status.has_proof(),
            pending_dispatch: super::flows::PendingDispatch::from_broadcast_evidence(
                o.lock.status.has_proof(),
            ),
            consumption_unknown: o.consumption_unknown,
            used: false,
        })
        .collect();
    out.sort_by(|a, b| a.txid.cmp(&b.txid));
    Ok(out)
}

/// What a shield of `duffs` needs, checked by the quote and by the shield
/// under the wallet's shielded lock.
async fn shield_plan(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    duffs: u64,
) -> Result<ShieldQuote, ShieldedError> {
    let pool_fee = shield_plan_gate(session, lib, duffs).await?;
    let fee_duffs = lib.fee_bound(duffs).await?;
    let spendable = lib.spendable().await?;
    let total_duffs = duffs.saturating_add(fee_duffs);
    if spendable.duffs < total_duffs {
        return Err(ShieldedError::FundingInsufficient {
            needed: total_duffs,
            available: spendable.duffs,
            held: Some(spendable.held_duffs),
            held_reason: spendable.held_reason,
        });
    }
    if spendable.protected > 0 {
        return Err(ShieldedError::CoinsLocked);
    }
    let inputs = crate::fees::asset_lock_count(&lib.coin_values().await?, duffs);
    if inputs > MAX_LOCK_INPUTS {
        return Err(ShieldedError::TooManyInputs {
            inputs: inputs as u64,
            max: MAX_LOCK_INPUTS as u64,
        });
    }
    Ok(plan_quote(duffs, fee_duffs, pool_fee))
}

/// A shield's checks before its coins are read: the pool's gate, the
/// journal, the pool's minimum, an open shield. The pool's fee.
async fn shield_plan_gate(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    duffs: u64,
) -> Result<u64, ShieldedError> {
    let version = priced_gate(lib).await?;
    if !session.leases.journal_ready() {
        return Err(journal_unread(session));
    }
    let pool_fee = shield_pool_fee(version)?;
    let min = pool_fee / CREDITS_PER_DUFF + 1;
    if duffs < min {
        return Err(ShieldedError::BelowMinimum { min, max: None });
    }
    no_open_shield(lib).await?;
    Ok(pool_fee)
}

/// The quote of a lock of `duffs` with a fee of at most `fee_duffs`.
fn plan_quote(duffs: u64, fee_duffs: u64, pool_fee: u64) -> ShieldQuote {
    let total_duffs = duffs.saturating_add(fee_duffs);
    ShieldQuote {
        payment_plan: None,
        duffs,
        fee_duffs,
        total_duffs,
        pool_fee_credits: pool_fee,
        credits: duffs
            .saturating_mul(CREDITS_PER_DUFF)
            .saturating_sub(pool_fee),
        grant: GrantRequest {
            max_duffs: total_duffs,
            max_credits: 0,
        },
        max: None,
    }
}

/// Refused while a shield lock that can still settle is open.
async fn no_open_shield(lib: &impl ShieldedLib) -> Result<(), ShieldedError> {
    // A lock whose consumption is unknown may never settle (a payment whose
    // lock is used and whose arrival nothing shows): it stays listed and
    // blocks nothing. The new shield funds a new lock from the wallet's
    // coins; that outpoint is no coin of the wallet's.
    match (open_shields(lib).await?.iter()).find(|o| !o.consumption_unknown) {
        Some(open) => Err(ShieldedError::ShieldPending {
            txid: open.lock.outpoint.txid.to_string(),
        }),
        None => Ok(()),
    }
}

/// A Core Max's checks before it takes the wallet's CoinJoin claim and coin
/// fence, as the CoinJoin drain's (`shield_drain::quote`): the pool's gate,
/// the journal, an open shield. The pool's fee.
async fn shield_max_gate(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
) -> Result<u64, ShieldedError> {
    let version = drain_gate(lib).await?;
    if !session.leases.journal_ready() {
        return Err(journal_unread(session));
    }
    let pool_fee = shield_pool_fee(version)?;
    no_open_shield(lib).await?;
    Ok(pool_fee)
}

/// What a Core Max into the pool of `pool_fee` takes and buys, the funding
/// accounts read under `fence` (`core_max.rs`). With `include_mixed`, the
/// mixed leg is what "Move mixed coins" to Shielded drains, refused as that
/// drain refuses (a held or unconfirmed CoinJoin coin) except for too many
/// coins, which that move combines first, and for a leg below the floor, which
/// stays where it is; each leg is its own shield, so each pays the pool fee.
async fn shield_max_plan(
    lib: &impl ShieldedLib,
    pool_fee: u64,
    expected: Option<[u8; 32]>,
    fence: &crate::coins::CoinFence,
    include_mixed: bool,
) -> Result<(ShieldQuote, MaxPlan), ShieldedError> {
    let floor = super::shield_drain::drain_floor(pool_fee);
    let mut read = lib.core_coins(fence).await?;
    let mut drain = match include_mixed {
        true => lib.drain_coins(fence).await?,
        false => Vec::new(),
    };
    if !drain.is_empty() {
        match super::shield_drain::plan_of_max(&drain, pool_fee) {
            Ok(_) | Err(ShieldedError::TooManyInputs { .. }) => {}
            // Too little to pay for its move: it stays, and the rest goes.
            Err(ShieldedError::BelowMinimum { .. }) if !read.coins.is_empty() => drain.clear(),
            Err(refused) => return Err(refused),
        }
        let drained: u64 = drain.iter().map(|c| c.value).sum();
        read.left_duffs = read.left_duffs.saturating_sub(drained);
        let mixed = drain.into_iter().map(|c| DrainCoin {
            fully_mixed: true,
            ..c
        });
        read.coins.extend(mixed);
    }
    let plan = core_max::plan(read, floor, expected)?;
    let both =
        plan.coins.iter().any(|c| c.fully_mixed) && plan.coins.iter().any(|c| !c.fully_mixed);
    let shields = if both { 2 } else { 1 };
    let pool_fees = pool_fee.saturating_mul(shields);
    let quote = ShieldQuote {
        payment_plan: None,
        duffs: plan.duffs,
        fee_duffs: plan.fee_duffs,
        total_duffs: plan.total_duffs,
        pool_fee_credits: pool_fees,
        credits: (plan.duffs.saturating_mul(CREDITS_PER_DUFF)).saturating_sub(pool_fees),
        grant: GrantRequest {
            max_duffs: plan.total_duffs,
            max_credits: 0,
        },
        max: Some(plan.max),
    };
    Ok((quote, plan))
}

pub(crate) async fn shield_quote(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    duffs: u64,
) -> Result<ShieldQuote, ShieldedError> {
    keyset_closed(lib)?;
    let quote = shield_plan(session, lib, duffs).await?;
    refreshed_step(session, wallet).await?;
    Ok(quote)
}

/// The quote of a Core Max into the pool: the wallet's claim and its coin
/// fence held for the read only.
pub(crate) async fn shield_max_quote(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    include_mixed: bool,
) -> Result<ShieldQuote, ShieldedError> {
    keyset_closed(lib)?;
    let pool_fee = shield_max_gate(session, lib).await?;
    let quote = {
        let _claim = core_max::claim(session, wallet)?;
        let fence = (session.coin_fence(wallet).await).map_err(PlatformError::from)?;
        shield_max_plan(lib, pool_fee, None, &fence, include_mixed)
            .await?
            .0
    };
    refreshed_step(session, wallet).await?;
    Ok(quote)
}

/// What holds a shield's funding back, as the code the host sees: as a
/// top-up's (`topup.rs`), except that the waits which clear on their own
/// are Shielded still syncing (DEC-1058 #4): Core catching up or Platform
/// writes waiting for masternode sync while SPV runs (`Sync`, which a
/// top-up reports `platform.context_unavailable`), and a DashPay bring-up
/// that is running (`Startup`, `platform.unavailable` for a top-up). A
/// bring-up that ended without Platform's answers (none, partial, or
/// discovery failed locally) stays `platform.unavailable`: only a run again
/// changes it, which the call asks for. Read before that run starts.
pub(super) fn held(lib: &impl ShieldedLib, wait: RegistrationWait) -> ShieldedError {
    match wait {
        RegistrationWait::Unlock => PlatformError::SignerUnavailable.into(),
        RegistrationWait::Sync if lib.spv_running() => ShieldedError::not_synced(Wait::Core),
        RegistrationWait::Startup if lib.startup_running() => {
            ShieldedError::not_synced(Wait::Startup)
        }
        RegistrationWait::Network | RegistrationWait::Startup => PlatformError::Unavailable.into(),
        _ => PlatformError::ContextUnavailable.into(),
    }
}

/// `refused`, or, where it says that the coins do not do, [`next_step`]'s
/// refusal: an earlier shield that may have been sent holds the coins
/// missing here, and the user can settle it.
pub(super) async fn or_stuck(
    session: &NetworkSession,
    wallet: WalletId,
    refused: ShieldedError,
) -> ShieldedError {
    if !of_coins(&refused) || !session.leases.refresh_funding(wallet).await {
        return refused;
    }
    match next_step(session, wallet) {
        Err(
            stuck @ (PlatformError::BroadcastUnknown { .. } | PlatformError::WillBeSent { .. }),
        ) => stuck.into(),
        _ => refused,
    }
}

fn of_coins(refused: &ShieldedError) -> bool {
    matches!(
        refused,
        ShieldedError::FundingInsufficient { .. }
            | ShieldedError::CoinsLocked
            | ShieldedError::MaxHeld { .. }
            | ShieldedError::BelowMinimum { max: Some(_), .. }
    )
}

/// The wallet's shield step `k`.
pub(super) fn shield_step(k: u32) -> String {
    format!("shield/{k}/funding")
}

/// The step the next shield funds under: the first the funding gate
/// admits (`topup.rs`'s `next_step`).
pub(crate) fn next_step(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<String, PlatformError> {
    use super::flows::DispatchState as D;
    use super::lease::FundingBlock as B;
    if let Some((artifact, status)) = session
        .leases
        .stuck_shield_steps(wallet)
        .map_err(|_| PlatformError::Unavailable)?
        .into_iter()
        .find(|(step, _)| step.starts_with("shield/pay-"))
    {
        return Err(if status == D::WillBeSent {
            PlatformError::WillBeSent { artifact }
        } else {
            PlatformError::BroadcastUnknown { artifact }
        });
    }
    for k in 0.. {
        let step = shield_step(k);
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

/// `refused`, a payment's to a Shielded address of which nothing is signed,
/// where an earlier step is why (also where the coins it leaves are too many
/// small ones): that one's, by name, as its own code would say that this
/// payment may have been sent. `own`: this payment's step, which says just
/// that. Whether a step is open has to be known before the coins are blamed.
async fn or_earlier(
    session: &NetworkSession,
    wallet: WalletId,
    own: Option<&str>,
    refused: ShieldedError,
) -> ShieldedError {
    use PlatformError::{BroadcastUnknown, Unavailable, WillBeSent};
    let of_coins = of_coins(&refused) || matches!(refused, ShieldedError::TooManyInputs { .. });
    let refused = match refused {
        ShieldedError::Platform(refused) => refused,
        refused if !of_coins => return refused,
        refused => match refreshed_step(session, wallet).await {
            Err(stuck @ (BroadcastUnknown { .. } | WillBeSent { .. } | Unavailable)) => stuck,
            _ => return refused,
        },
    };
    match &refused {
        BroadcastUnknown { artifact } | WillBeSent { artifact }
            if Some(artifact.as_str()) == own =>
        {
            let artifact = artifact.clone();
            BroadcastUnknown { artifact }.into()
        }
        _ => earlier_step(refused),
    }
}

fn earlier_step(refused: PlatformError) -> ShieldedError {
    let (artifact, sending) = match refused {
        PlatformError::BroadcastUnknown { artifact } => (artifact, false),
        PlatformError::WillBeSent { artifact } => (artifact, true),
        refused => return refused.into(),
    };
    ShieldedError::EarlierStep { artifact, sending }
}

/// Refuses a payment whose own `step` an earlier call under its approval
/// recorded and did not prove unsent, before anything can refuse it for
/// another step: that answer would say that nothing of it was sent.
async fn own_step_unsent(
    session: &NetworkSession,
    wallet: WalletId,
    step: &str,
) -> Result<(), PlatformError> {
    use super::flows::DispatchState as D;
    let (scope, key) = (format!("shield-dispatch:{wallet}"), step.to_owned());
    let recorded = (session.appdb_op(move |db| db.setting_kept(&scope, &key))).await?;
    let status = session.leases.funding_status(wallet, step);
    if recorded.is_none() || matches!(status, None | Some(D::NotSent)) {
        return Ok(());
    }
    let artifact = step.to_owned();
    Err(PlatformError::BroadcastUnknown { artifact })
}

async fn refreshed_step(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<String, PlatformError> {
    if !session.leases.refresh_funding(wallet).await {
        return Err(PlatformError::Unavailable);
    }
    next_step(session, wallet)
}

pub(crate) struct ShieldRecipient {
    pub(super) address: OrchardAddress,
    own: bool,
}

#[derive(PartialEq)]
pub(super) struct PaymentScan {
    missing: HashSet<Txid>,
    note_index: u64,
}

/// What a payment to `to` under `grant` records for its step. An approval pays
/// once, so the step is that payment's alone, and each call under it names it.
pub(super) fn payment_value(grant: &str, to: &str) -> String {
    use dashcore::hashes::sha256;
    let id = sha256::Hash::hash(format!("shield payment {grant}").as_bytes()).to_string();
    format!("{}:{}", &id[..32], to.trim())
}

pub(super) fn payment_step(value: &str) -> String {
    use dashcore::hashes::sha256;
    format!(
        "shield/pay-{}/funding",
        sha256::Hash::hash(value.as_bytes())
    )
}

pub(super) async fn payment_recipient(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<Option<OrchardAddress>, PlatformError> {
    match lock_recipient(session, wallet, txid).await? {
        Recipient::Own => Ok(None),
        Recipient::Other(address) => Ok(Some(address)),
        Recipient::Lost => Err(PlatformError::Unavailable),
    }
}

/// Whom a lock of this install pays, as its record says.
pub(super) enum Recipient {
    /// The wallet itself.
    Own,
    Other(OrchardAddress),
    /// The record of the payment's recipient is gone or does not read.
    Lost,
}

/// Whom the lock `txid` pays; an error where the records could not be read
/// now.
pub(super) async fn lock_recipient(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<Recipient, PlatformError> {
    let Some(step) = session.leases.shield_payment_step(wallet, txid)? else {
        return Ok(Recipient::Own);
    };
    let key = step.clone();
    let value = session
        .appdb_op(move |db| db.setting_lossy(&format!("shield-dispatch:{wallet}"), &key))
        .await
        .map_err(PlatformError::from)?
        .filter(|value| payment_step(value) == step);
    let address = (value.as_deref())
        .and_then(|value| value.split_once(':'))
        .and_then(|(_, address)| shielded_address(session.vault.network(), address).ok());
    Ok(address.map_or(Recipient::Lost, Recipient::Other))
}

pub(super) fn payee_key(step: &str) -> String {
    format!("payee:{step}")
}

/// A kept payee's stored value as the counterparty it names; `None` when it
/// does not read as a valid [`super::shielded::ShieldPayee`].
pub(super) fn read_payee(value: &str) -> Option<super::payments::Counterparty> {
    (serde_json::from_str::<super::shielded::ShieldPayee>(value).ok())
        .filter(super::shielded::ShieldPayee::valid)
        .map(super::shielded::ShieldPayee::counterparty)
}

/// The payee kept beside the payment step `step` of `wallet`
/// ([`super::shielded::ShieldPayee`]); `None` when none was kept or it does
/// not read as one.
pub(crate) fn kept_payee(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
    step: &str,
) -> Result<Option<super::payments::Counterparty>, dw_appdb::AppDbError> {
    let value = db.setting(&format!("shield-dispatch:{wallet}"), &payee_key(step))?;
    Ok(value.as_deref().and_then(read_payee))
}

/// The username the Core balance's payment by lock `txid` paid, as Send
/// named it ([`kept_payee`]); `None` for a payment to an address alone, one
/// made before payees were kept, or one whose mark can't be read (the
/// address names it then, as before).
pub(super) async fn payment_payee(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Option<super::payments::Counterparty> {
    let step = session.leases.shield_payment_step(wallet, txid).ok()??;
    match session
        .appdb_op(move |db| kept_payee(db, wallet, &step))
        .await
    {
        Ok(payee) => payee,
        Err(error) => {
            tracing::warn!(%txid, %error, "shield payment payee unavailable");
            None
        }
    }
}

/// What an approval to finish a payment covers: the payment, and all its review
/// says of what was paid to its recipient after it (`since`).
fn resume_plan(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    duffs: u64,
    to: &str,
    since: Option<&super::earlier_payment::Since>,
) -> [u8; 32] {
    let network = session.vault.network();
    let mut plan = format!("resume-shield:{network}:{wallet}:{txid}:{duffs}:{to}");
    if let Some(since) = since {
        plan.push_str(":since:");
        plan.push_str(&since.review);
    }
    dashcore::hashes::sha256::Hash::hash(plan.as_bytes()).to_byte_array()
}

pub(crate) async fn checked_payment_quote(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    to: &str,
    amount_duffs: u64,
) -> Result<ShieldQuote, ShieldedError> {
    let quoted = async {
        let quote = payment_quote(session, lib, to, amount_duffs).await?;
        refreshed_step(session, wallet).await?;
        Ok(quote)
    };
    match quoted.await {
        Err(refused) => Err(or_earlier(session, wallet, None, refused).await),
        quote => quote,
    }
}

pub(crate) async fn payment_quote(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    to: &str,
    amount_duffs: u64,
) -> Result<ShieldQuote, ShieldedError> {
    let lock = payment_lock(lib, to, amount_duffs).await?;
    let mut quote = shield_plan(session, lib, lock.duffs).await?;
    bind_payment(session, &mut quote, to, &lock, None)?;
    Ok(quote)
}

/// The lock that delivers a payment's amount: its value, and the pool's
/// fee it carries on top.
#[derive(Clone, Copy)]
struct PaymentLock {
    amount_duffs: u64,
    duffs: u64,
    pool_fee: u64,
}

/// A payment's checks before any coin is read: the recipient, the amount,
/// and the lock that delivers it.
async fn payment_lock(
    lib: &impl ShieldedLib,
    to: &str,
    amount_duffs: u64,
) -> Result<PaymentLock, ShieldedError> {
    keyset_closed(lib)?;
    shielded_address(lib.network(), to)?;
    if amount_duffs == 0 {
        return Err(ShieldedError::BelowMinimum { min: 1, max: None });
    }
    let pool_fee = shield_pool_fee(priced_gate(lib).await?)?;
    let duffs = amount_duffs
        .checked_add(pool_fee.div_ceil(CREDITS_PER_DUFF))
        .ok_or(ShieldedError::CoinsChanged)?;
    Ok(PaymentLock {
        amount_duffs,
        duffs,
        pool_fee,
    })
}

/// Binds `quote` to its payment: the network, recipient, amount and fees,
/// and with coin control the chosen coins too.
fn bind_payment(
    session: &NetworkSession,
    quote: &mut ShieldQuote,
    to: &str,
    lock: &PaymentLock,
    choice: Option<&ChoicePlan>,
) -> Result<(), ShieldedError> {
    let PaymentLock {
        amount_duffs,
        duffs,
        pool_fee,
    } = *lock;
    if quote.credits / CREDITS_PER_DUFF != amount_duffs {
        return Err(ShieldedError::CoinsChanged);
    }
    let network = session.vault.network();
    let mut binding = format!(
        "shield-payment:{network}:{}:{amount_duffs}:{duffs}:{pool_fee}:{}",
        to.trim(),
        quote.total_duffs
    );
    if let Some(choice) = choice {
        let coins = dashcore::hashes::sha256::Hash::from_byte_array(choice.coin_set);
        binding.push_str(&format!(":coins:{coins}"));
    }
    quote.payment_plan =
        Some(dashcore::hashes::sha256::Hash::hash(binding.as_bytes()).to_byte_array());
    Ok(())
}

/// [`payment_quote`] paid from `coins` alone (coin control,
/// `coin_choice.rs`): the wallet's coin fence held for the read only.
pub(crate) async fn chosen_payment_quote(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    to: &str,
    amount_duffs: u64,
    coins: &[OutPoint],
) -> Result<ShieldQuote, ShieldedError> {
    let quoted = async {
        let lock = chosen_payment_lock(session, lib, to, amount_duffs).await?;
        let fence = (session.coin_fence(wallet).await).map_err(PlatformError::from)?;
        let chosen = Chosen {
            coins,
            fence: &fence,
            hold: false,
        };
        let (quote, _) = chosen_payment_plan(session, lib, to, &lock, &chosen).await?;
        drop(fence);
        refreshed_step(session, wallet).await?;
        Ok(quote)
    };
    match quoted.await {
        Err(refused) => Err(or_earlier(session, wallet, None, refused).await),
        quote => quote,
    }
}

/// A chosen payment's checks before it takes the wallet's coin fence: the
/// payment's, and a shield's ([`shield_plan_gate`]).
async fn chosen_payment_lock(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    to: &str,
    amount_duffs: u64,
) -> Result<PaymentLock, ShieldedError> {
    let lock = payment_lock(lib, to, amount_duffs).await?;
    shield_plan_gate(session, lib, lock.duffs).await?;
    Ok(lock)
}

/// A payment's coin control: the chosen coins and the fence they are read
/// under, `hold` keeping every other coin out of the build that follows.
struct Chosen<'a> {
    coins: &'a [OutPoint],
    fence: &'a crate::coins::CoinFence,
    hold: bool,
}

/// The quote of `lock` funded from the chosen coins alone, read under their
/// fence, and their plan: the other coins' holds do not count, the fee
/// bound is that of the chosen coins the lock takes, and the quote is bound
/// to the choice.
async fn chosen_payment_plan(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    to: &str,
    lock: &PaymentLock,
    chosen: &Chosen<'_>,
) -> Result<(ShieldQuote, ChoicePlan), ShieldedError> {
    let read = (lib.chosen_coins(chosen.fence, chosen.coins, chosen.hold)).await?;
    let choice = coin_choice::plan(&read, lock.duffs)?;
    let mut quote = plan_quote(lock.duffs, choice.fee_duffs, lock.pool_fee);
    bind_payment(session, &mut quote, to, lock, Some(&choice))?;
    Ok((quote, choice))
}

pub(crate) async fn shield(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    amount: FundAmount,
    grant: &str,
) -> Result<ShieldOutcome, ShieldedError> {
    shield_to(session, wallet, lib, amount, grant, None).await
}

pub(crate) async fn shield_to(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    amount: FundAmount,
    grant: &str,
    recipient: Option<&str>,
) -> Result<ShieldOutcome, ShieldedError> {
    shield_from(
        session,
        wallet,
        lib,
        amount,
        grant,
        recipient,
        None,
        None,
        &[],
    )
    .await
}

/// What a shield's lock is planned from once its step is known.
enum Planned<'a> {
    Quoted(ShieldQuote),
    /// A Core Max of `coin_set` at the pool's fee.
    Max(u64, [u8; 32]),
    /// A payment to the address, by this lock, from the chosen coins alone.
    Chosen(&'a str, PaymentLock, &'a [OutPoint]),
}

/// What a planned lock holds from its coin read to its permit.
enum Held {
    Nothing,
    Max(MaxPlan, crate::coins::CoinFence),
    Chosen(ChoicePlan, crate::coins::CoinFence),
}

/// [`shield_to`], a payment's lock funded from `coins` alone when given
/// (coin control). `accepted`: the earlier payments to its recipient the user
/// was warned of (`earlier_payment.rs`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn shield_from(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    amount: FundAmount,
    grant: &str,
    recipient: Option<&str>,
    coins: Option<&[OutPoint]>,
    payee: Option<&super::shielded::ShieldPayee>,
    accepted: &[Txid],
) -> Result<ShieldOutcome, ShieldedError> {
    keyset_closed(lib)?;
    // Before it waits for anything: one to the same person waits for this one.
    let _makes = recipient.map(|to| super::earlier_payment::Makes::to(session, wallet, to, payee));
    let own = recipient.map(|to| payment_step(&payment_value(grant, to)));
    if let Some(own) = &own {
        own_step_unsent(session, wallet, own).await?;
    }
    open_for_funding(session, wallet, lib).await?;
    let lock = wallet_lock(session, wallet);
    let _shielding = lock.lock().await;
    // Again, once an earlier call that still ran has ended.
    if let Some(own) = &own {
        own_step_unsent(session, wallet, own).await?;
    }
    // The amount's plan, or a Core Max's pool fee: it holds the wallet's
    // CoinJoin claim through its funding.
    let (claim, quoted) = match amount {
        FundAmount::All | FundAmount::AllWithMixed => return Err(ShieldedError::CoinsChanged),
        FundAmount::QuotedAll { coin_set } => {
            let pool_fee = shield_max_gate(session, lib).await?;
            (
                Some(core_max::claim(session, wallet)?),
                Planned::Max(pool_fee, coin_set),
            )
        }
        FundAmount::Duffs { duffs } => (
            None,
            match (recipient, coins) {
                (Some(to), Some(coins)) => {
                    let lock = chosen_payment_lock(session, lib, to, duffs).await?;
                    Planned::Chosen(to, lock, coins)
                }
                (Some(to), None) => match payment_quote(session, lib, to, duffs).await {
                    Ok(plan) => Planned::Quoted(plan),
                    Err(refused) => {
                        return Err(or_earlier(session, wallet, own.as_deref(), refused).await);
                    }
                },
                (None, None) => Planned::Quoted(shield_plan(session, lib, duffs).await?),
                (None, Some(_)) => {
                    return Err(
                        invalid("coin control pays an address, not the wallet's own pool").into(),
                    );
                }
            },
        ),
    };
    let step = match refreshed_step(session, wallet).await {
        Ok(step) => step,
        Err(earlier) if recipient.is_some() => {
            return Err(or_earlier(session, wallet, own.as_deref(), earlier.into()).await);
        }
        Err(earlier) => return Err(earlier.into()),
    };
    // Before the coins are held, as it may take a while.
    let admitted = match recipient {
        Some(to) => {
            super::earlier_payment::admit(session, wallet, lib, to, payee, accepted, true).await?
        }
        None => Default::default(),
    };
    // Held from the coin read to the permit, which keeps it until the
    // library tracks the lock.
    let (plan, held) = match quoted {
        Planned::Quoted(plan) => (plan, Held::Nothing),
        Planned::Max(pool_fee, coin_set) => {
            let fence = (session.coin_fence(wallet).await).map_err(PlatformError::from)?;
            let (plan, max) = shield_max_plan(lib, pool_fee, Some(coin_set), &fence, false).await?;
            (plan, Held::Max(max, fence))
        }
        Planned::Chosen(to, lock, coins) => {
            let fence = (session.coin_fence(wallet).await).map_err(PlatformError::from)?;
            let chosen = Chosen {
                coins,
                fence: &fence,
                hold: true,
            };
            match chosen_payment_plan(session, lib, to, &lock, &chosen).await {
                Ok((plan, choice)) => (plan, Held::Chosen(choice, fence)),
                Err(refused) => {
                    drop(fence);
                    return Err(or_earlier(session, wallet, own.as_deref(), refused).await);
                }
            }
        }
    };
    let (lease, step) = if let Some(to) = recipient {
        let binding = plan.payment_plan.ok_or(PlatformError::GrantInvalid)?;
        let lease = session
            .shield_payment_lease(wallet, grant, plan.total_duffs, binding)
            .await
            .map_err(PlatformError::from)?;
        let value = payment_value(grant, to);
        let step = payment_step(&value);
        let key = step.clone();
        let payee = payee
            .map(serde_json::to_string)
            .transpose()
            .map_err(internal)?;
        let before = match shielded_address(session.vault.network(), to) {
            Ok(to) => super::shield_used::sent_before(lib, &to.to_raw_bytes()).await,
            Err(_) => None,
        };
        session
            .appdb_op(move |db| {
                let scope = format!("shield-dispatch:{wallet}");
                let (payee_key, before_key) =
                    (payee_key(&key), super::shield_used::before_key(&key));
                let marked_key = super::earlier_payment::marked_key(&key);
                let mut marks = vec![
                    (scope.as_str(), key.as_str(), Some(value.as_str())),
                    (scope.as_str(), marked_key.as_str(), Some("1")),
                ];
                if let Some(payee) = &payee {
                    marks.push((scope.as_str(), payee_key.as_str(), Some(payee.as_str())));
                }
                if let Some(before) = &before {
                    marks.push((scope.as_str(), before_key.as_str(), Some(before.as_str())));
                }
                db.set_scoped_settings_durable(&marks)
            })
            .await
            .map_err(PlatformError::from)?;
        (lease, step)
    } else {
        let remaining = funding_cap(session, wallet, grant).await?;
        if plan.total_duffs > remaining {
            return Err(PlatformError::GrantExceeded {
                purpose: BudgetPurpose::Funding,
                needed: plan.total_duffs,
                remaining,
            }
            .into());
        }
        if matches!(held, Held::Max(..)) && plan.total_duffs != remaining {
            return Err(ShieldedError::CoinsChanged);
        }
        (
            authority(session, wallet, grant, FlowKind::Shield).await?,
            step,
        )
    };
    // Its record names whom it pays; its funding can wait for minutes.
    let past = admitted.on_record();
    // Before the funding charges the budget (`topup.rs`).
    let signer = lease
        .uncounted_funding_signer()
        .map_err(PlatformError::from)?;
    move_progress::advance(MoveStage::CoreAssetLock);
    let funded = lease
        .scope_step(Some(step.clone()), async {
            if lib.no_peers() {
                return Err(FundError::Refused(PlatformError::ContextUnavailable));
            }
            let (permit, funded) = match held {
                Held::Nothing => {
                    let permit =
                        (lib.funding_permit(&lease, step.clone(), SHIELD_KEY, plan.duffs)).await?;
                    let funded = lib.fund(plan.duffs, &permit).await;
                    (permit, funded)
                }
                Held::Chosen(choice, fence) => {
                    let permit = (session.chosen_call_permit(
                        &lease,
                        step.clone(),
                        (plan.duffs, choice.fee_duffs),
                        Some(&choice.coins),
                        step.clone(),
                        SHIELD_KEY,
                        fence,
                    ))
                    .await
                    .map_err(FundError::Refused)?;
                    let funded = (lib.fund_chosen(&choice.coins, plan.duffs, &permit)).await;
                    (permit, funded)
                }
                Held::Max(max, fence) => {
                    let total = max.total_duffs;
                    let permit = (session.drain_call_permit(
                        &lease,
                        step.clone(),
                        total,
                        step.clone(),
                        SHIELD_KEY,
                        fence,
                    ))
                    .await
                    .map_err(FundError::Refused)?;
                    let floor = super::shield_drain::drain_floor(plan.pool_fee_credits);
                    let funded = lib.fund_core_max(&max.coins, total, floor, &permit).await;
                    (permit, funded)
                }
            };
            permit.finish_funded(&funded).await;
            funded
        })
        .await;
    drop(claim);
    let shielded = finish_lock(session, wallet, lib, &lease, &signer, step, funded).await?;
    if matches!(shielded.state, ShieldState::Applied { .. })
        && let Some(to) = recipient
    {
        let to = super::abandoned_payment::To {
            identity: payee.map(|payee| payee.identity.clone()),
            shielded: shielded_address(session.vault.network(), to).ok(),
            ..Default::default()
        };
        super::payee_paid(session, wallet, &to, accepted, &past).await;
    }
    Ok(shielded)
}

/// The shield's funding key: a drain's lock is a shield's too.
pub(super) const SHIELD_KEY: FundingKey = FundingKey {
    funding_type: AssetLockFundingType::AssetLockShieldedAddressTopUp,
    identity_index: 0,
    account: 0,
};

/// The checks before a shield's or a drain's funding takes the wallet's
/// lock: the pool's gate, what holds a funding back, the bound keys.
pub(super) async fn open_for_funding(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<(), ShieldedError> {
    gate(lib).await?;
    (session.platform)
        .settle_startup_hold(wallet, || lib.funding_hold())
        .await;
    if let Some(wait) = lib.funding_hold() {
        let refusal = held(lib, wait);
        if wait == RegistrationWait::Startup {
            session.platform.retry_startup(wallet);
        }
        return Err(refusal);
    }
    if !lib.bind().await?.is_bound() {
        return Err(ShieldedError::not_synced(Wait::Account));
    }
    session.settle_unsent_fundings(wallet).await;
    Ok(())
}

/// After a shield's or a drain's funding call of `step`: the step's own
/// lock decides, never the call's result alone. Its lock applied, or
/// waiting for its proof; without one, why.
pub(super) async fn finish_lock(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    lease: &Lease,
    signer: &VaultSigner,
    step: String,
    funded: Result<OutPoint, FundError>,
) -> Result<ShieldOutcome, ShieldedError> {
    let signed = session.leases.signed_lock_txids(wallet, &step);
    let own = (lib.shield_locks().await.into_iter()).find(|l| signed.contains(&l.outpoint.txid));
    let Some(lock) = own else {
        // A lock of the step was signed (recorded, or a released signature
        // left the step possibly sent) and the library holds none: it may
        // be out whatever the call answered (Tools ▸ Repair settles it).
        let maybe_sent = session.leases.funding_status(wallet, &step)
            == Some(super::flows::DispatchState::MaybeSent);
        if !signed.is_empty() || maybe_sent {
            return Err(PlatformError::BroadcastUnknown { artifact: step }.into());
        }
        return Err(match funded {
            // Another step that came since this payment's checks.
            Err(FundError::Refused(e)) if step.starts_with("shield/pay-") => earlier_step(e),
            Err(FundError::Refused(e) | FundError::NotSent(e) | FundError::Rejected(e)) => e.into(),
            Err(FundError::Insufficient { needed, available }) => {
                let balance = lib.spendable().await.ok();
                ShieldedError::FundingInsufficient {
                    needed,
                    available,
                    held: balance.map(|b| b.held_duffs),
                    held_reason: balance.and_then(|b| b.held_reason),
                }
            }
            Err(FundError::CoinsLocked) => ShieldedError::CoinsLocked,
            Err(FundError::CoinsChanged) => ShieldedError::CoinsChanged,
            Err(FundError::BelowMinimum { min }) => ShieldedError::BelowMinimum { min, max: None },
            // "Combine coins first": at least one coin past the cap.
            Err(FundError::TooManyInputs { max }) => ShieldedError::TooManyInputs {
                inputs: max + 1,
                max,
            },
            _ => PlatformError::BroadcastUnknown { artifact: step }.into(),
        });
    };
    let txid = lock.outpoint.txid.to_string();
    if !lock.status.has_proof() {
        tracing::info!(%txid, ?funded, "a shield's lock waits for its proof");
        return Ok(ShieldOutcome {
            txid,
            state: ShieldState::ProofWaiting,
            pending_dispatch: Some(super::flows::PendingDispatch::from_broadcast_evidence(
                funded.as_ref().is_ok_and(|at| *at == lock.outpoint),
            )),
            used_before: false,
        });
    }
    let state = apply(session, wallet, lib, lease, signer, lock.outpoint).await;
    Ok(ShieldOutcome {
        txid,
        pending_dispatch: matches!(state, ShieldState::ProofWaiting)
            .then_some(super::flows::PendingDispatch::Broadcast),
        state,
        used_before: false,
    })
}

/// Applies the proved lock at `outpoint` under a call permit of `lease`.
pub(super) async fn apply(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    lease: &Lease,
    signer: &VaultSigner,
    outpoint: OutPoint,
) -> ShieldState {
    move_progress::advance(MoveStage::ShieldedProof);
    let applied = lease
        .scope(async {
            let permit = lease.call_permit("shield", None)?;
            if !lib
                .own_locks()
                .is_some_and(|signed| signed.contains(&outpoint.txid))
            {
                return Err(PlatformError::Unavailable);
            }
            let txid = outpoint.txid;
            let recipient = if let Some(address) = payment_recipient(session, wallet, txid).await? {
                let own = lib
                    .owns_address(address.to_raw_bytes())
                    .await
                    .ok_or(PlatformError::Unavailable)?;
                if own {
                    session
                        .appdb_op(move |db| {
                            db.set_setting_durable(
                                &format!("shield-dispatch:{wallet}"),
                                &format!("own:{txid}"),
                                Some("1"),
                            )
                        })
                        .await
                        .map_err(PlatformError::from)?;
                }
                Some(ShieldRecipient { address, own })
            } else {
                None
            };
            // To someone else: known as possibly sent, should the app end now.
            use super::earlier_payment::{note_sending, note_sent};
            let paid = recipient.as_ref().is_some_and(|to| !to.own);
            let tried = paid && note_sending(session, wallet, txid).await?;
            let applied = lib.apply(outpoint, recipient, signer).await;
            permit.finish(applied.is_ok());
            if paid && !tried && applied.is_err() {
                note_sent(session, wallet, txid).await;
            }
            applied.map(|how| (how, paid))
        })
        .await;
    session
        .hub
        .pump
        .mark_platform(wallet, [PlatformChange::Shielded]);
    match applied {
        Ok((Applied::Done, paid)) => {
            match lib.settle(outpoint.txid).await {
                Ok(()) if paid => {
                    super::earlier_payment::note_sent(session, wallet, outpoint.txid).await;
                }
                Ok(()) => {}
                Err(e) => {
                    tracing::warn!(%outpoint, error = %e, "could not record a shield's lock settled");
                }
            }
            // The shielded note is the library's once a pass finds it.
            ShieldState::Applied {
                balance: refresh_balance(lib).await,
            }
        }
        // Neither settles (SR1): Platform's proved state does, when it shows
        // the lock used and that says enough (`shield_used.rs`).
        Ok((how @ (Applied::Taken | Applied::Unknown), _)) => {
            tracing::warn!(
                %outpoint,
                ?how,
                "a shield's apply may have executed, unproved; its lock stays pending"
            );
            lib.mark_unknown(outpoint.txid).await;
            // A shield refused after a penalty leaves the lock partly used:
            // only a recover moves what is left (#402).
            use super::earlier_payment::{Doubt, note_doubt};
            use super::shield_used::{Scan, check};
            use super::unfinished_locks::SpentRead;
            match check(session, wallet, lib, outpoint, Scan::Later).await {
                (_, true) => ShieldState::Applied {
                    balance: refresh_balance(lib).await,
                },
                (read, false) => {
                    // The user is told that it may have arrived, also of one
                    // that went past a warning before. A refused one did not.
                    let to = payment_recipient(session, wallet, outpoint.txid).await;
                    if !matches!(read, SpentRead::Remaining { .. }) && !matches!(to, Ok(None)) {
                        note_doubt(session, wallet, outpoint.txid, Doubt::Unconfirmed).await;
                    }
                    ShieldState::ConsumptionUnknown
                }
            }
        }
        // Refused before the lock's key signed a transition: nothing
        // reached Platform.
        Err(e) => {
            tracing::warn!(%outpoint, error = %e, "a shield's apply failed; the lock stays tracked");
            ShieldState::NotApplied {
                error: e.code().to_owned(),
            }
        }
    }
}

/// Applies the pending shield lock `txid` again ("Check again"), whatever
/// its consumption: the library's `FromExistingAssetLock` of the same
/// outpoint ([`shield_funding`]), never a new lock, new funding or other
/// coins.
///
/// The pin cannot re-send a shield's signed bytes (it keeps none), so
/// this signs a new bundle (DEC-1045's exception for Core → Shielded).
/// Platform executes at most one shield of an outpoint: the transition's
/// `transform_into_action` validates the asset-lock proof
/// (rs-drive-abci `state_transitions/shield_from_asset_lock/transform_into_action/v1/mod.rs:126-138`),
/// whose `verify_is_not_spent` refuses an outpoint already fully consumed
/// (`common/asset_lock/proof/verify_is_not_spent/v0/mod.rs:30-55`; pin
/// test `should_return_already_consumed_error_when_fully_consumed`,
/// `:181`), and an executed shield records the outpoint used with nothing
/// remaining (rs-drive `action_convert_to_operations/shielded/shield_from_asset_lock_transition.rs:39-53`).
///
/// The proof is any the library derives for that outpoint (DEC-1051), not
/// necessarily the one the first apply carried. In platform-wallet at the
/// pin: the tracked row's proof, upgraded to the outpoint's ChainLock proof
/// once the lock is chain-locked locally (`asset_lock/orchestration.rs:701`
/// → `sync/recovery.rs:1693` → `sync/proof.rs:443-455`); a ChainLock proof
/// after the InstantSend wait timed out (`shielded/fund_from_asset_lock.rs:245-262`)
/// or after Platform refused the InstantSend one (`:396-433`); the
/// ChainLock proof persisted on an "already consumed" report, the row then
/// `RecoveredFromChain` (`asset_lock/orchestration.rs:345-411`,
/// `sync/tracking.rs:386`); after Platform refused a ChainLock proof, the
/// record's InstantSend proof, another ChainLock proof, or none until the
/// next resume derives one (`fund_from_asset_lock.rs:441-445` →
/// `sync/tracking.rs:564-620`). Within one call the ChainLock-height
/// retries sign fresh bundles of the same outpoint and proof (`:378`,
/// `:416`).
///
/// Platform's proved state is read first: a used lock is settled when that
/// says enough (`shield_used.rs`), and is never signed for again. Platform's
/// "already consumed" and a failure after signing prove nothing and leave it
/// pending, `consumption_unknown` (SR1).
///
/// A Finish that failed says so, and nothing of an earlier try that may have
/// been sent: that doubt is noted here, for every way it can fail. One that is
/// only to be reviewed again (`PaidSince`) did not.
pub(crate) async fn resume(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    txid: &str,
    grant: &str,
) -> Result<ShieldOutcome, ShieldedError> {
    use super::earlier_payment::{Doubt, note_doubt, was_sent};
    let ended = resume_lock(session, wallet, lib, txid, grant).await;
    let failed = match &ended {
        Ok(outcome) => matches!(outcome.state, ShieldState::NotApplied { .. }),
        Err(error) => !matches!(error, ShieldedError::PaidSince(_)),
    };
    if failed
        && let Ok(txid) = txid.trim().parse()
        && was_sent(session, wallet, txid).await
    {
        note_doubt(session, wallet, txid, Doubt::Unconfirmed).await;
    }
    ended
}

/// [`resume`], without that note.
async fn resume_lock(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    txid: &str,
    grant: &str,
) -> Result<ShieldOutcome, ShieldedError> {
    gate(lib).await?;
    let txid: Txid = txid
        .trim()
        .parse()
        .map_err(|_| invalid("txid is not a hex txid"))?;
    if !lib.bind().await?.is_bound() {
        return Err(ShieldedError::not_synced(Wait::Account));
    }
    if !session.leases.journal_ready() {
        return Err(journal_unread(session));
    }
    let lock = wallet_lock(session, wallet);
    let _shielding = lock.lock().await;
    let open = open_shields(lib).await?.into_iter().map(|o| o.lock);
    let Some(pending) = open.into_iter().find(|l| l.outpoint.txid == txid) else {
        return closed_meanwhile(lib, txid).await;
    };
    let outcome = |state| ShieldOutcome {
        txid: txid.to_string(),
        pending_dispatch: matches!(state, ShieldState::ProofWaiting).then(|| {
            super::flows::PendingDispatch::from_broadcast_evidence(pending.status.has_proof())
        }),
        state,
        used_before: false,
    };
    let used_before = |state| ShieldOutcome {
        used_before: true,
        ..outcome(state)
    };
    if !pending.status.has_proof()
        && !session
            .proved_unless_closed(lib.wait_proof(pending.outpoint, RESUME_PROOF_WAIT))
            .await
    {
        return Ok(outcome(ShieldState::ProofWaiting));
    }
    // Used up, or partly: no apply of it can succeed, so none is signed.
    use super::earlier_payment::{Doubt, forget, note_doubt};
    use super::shield_used::{Scan, check};
    use super::unfinished_locks::SpentRead;
    match check(session, wallet, lib, pending.outpoint, Scan::Now).await {
        (_, true) => {
            return Ok(used_before(ShieldState::Applied {
                balance: refresh_balance(lib).await,
            }));
        }
        (read @ (SpentRead::Consumed | SpentRead::Remaining { .. }), false) => {
            // One whose record can't be read now is a payment all the same.
            if !matches!(payment_recipient(session, wallet, txid).await, Ok(None)) {
                match read {
                    // The user is told that it isn't confirmed, whatever the
                    // check could read.
                    SpentRead::Consumed => {
                        note_doubt(session, wallet, txid, Doubt::Unconfirmed).await;
                    }
                    _ => forget(session, wallet, txid).await,
                }
            }
            lib.mark_unknown(txid).await;
            return Ok(used_before(ShieldState::ConsumptionUnknown));
        }
        // The user said that it didn't arrive, and may have paid again.
        (SpentRead::Unspent | SpentRead::Unread, false)
            if super::earlier_payment::is_answered(session, wallet, txid).await? =>
        {
            return Err(PlatformError::Unavailable.into());
        }
        (SpentRead::Unspent | SpentRead::Unread, false) => {}
    }
    let lease = match payment_recipient(session, wallet, txid).await? {
        Some(address) => {
            let to = address.to_bech32m_string(session.vault.network());
            // Under the lock that every payment to a Shielded address holds
            // from before its first record: none can come in between here and
            // the hand-over.
            use super::earlier_payment::{LOOK, payments};
            let paid = payments(session, wallet, lib, LOOK).await;
            let since = (paid.and_then(|paid| paid.since(txid))).ok_or_else(|| {
                let txid = txid.to_string();
                ShieldedError::PaidSinceUnread { txid }
            })?;
            let plan = resume_plan(session, wallet, txid, pending.amount, &to, since.as_ref());
            use dw_vault::{GrantKind, GrantPurpose};
            let given =
                (session.vault).grant_purpose(grant, GrantKind::ShieldPayment, Some(&wallet.0));
            if let Ok(GrantPurpose::ShieldPayment { plan: given, .. }) = given
                && given != plan
            {
                return Err(ShieldedError::PaidSince(Box::new(FinishReview {
                    txid: txid.to_string(),
                    delivers: super::shield_used::delivers(lib, pending.amount),
                    paid_since: since.map(|s| s.shown),
                    payment_plan: plan,
                })));
            }
            if since.is_some() {
                session.require_asked(grant).map_err(PlatformError::from)?;
            }
            session
                .shield_payment_lease(wallet, grant, 1, plan)
                .await
                .map_err(PlatformError::from)?
        }
        None => authority(session, wallet, grant, FlowKind::Shield).await?,
    };
    let signer = lease
        .uncounted_funding_signer()
        .map_err(PlatformError::from)?;
    let state = apply(session, wallet, lib, &lease, &signer, pending.outpoint).await;
    // Recorded as arrived, it is never listed again.
    if matches!(state, ShieldState::Applied { .. })
        && (lib.recorded_settled().await).is_ok_and(|settled| settled.contains(&txid))
    {
        super::earlier_payment::seen(session, wallet, txid).await;
    }
    Ok(outcome(state))
}

/// What a [`resume`] of this install's lock `txid` says once it is no longer
/// open: a look, or the background check, closed it since it was listed. One
/// with a rest delivered nothing, also where that was recovered and the lock
/// is settled for it.
async fn closed_meanwhile(
    lib: &impl ShieldedLib,
    txid: Txid,
) -> Result<ShieldOutcome, ShieldedError> {
    let ours = lib.own_locks().is_some_and(|own| own.contains(&txid));
    let state = if ours && lib.partly_used().await?.iter().any(|at| at.txid == txid) {
        ShieldState::ConsumptionUnknown
    } else if ours && lib.recorded_settled().await?.contains(&txid) {
        ShieldState::Applied {
            balance: refresh_balance(lib).await,
        }
    } else {
        return Err(invalid("no pending shield has that txid").into());
    };
    Ok(ShieldOutcome {
        txid: txid.to_string(),
        pending_dispatch: None,
        state,
        used_before: true,
    })
}

pub(super) fn invalid(detail: &str) -> PlatformError {
    PlatformError::InvalidArgument {
        detail: detail.into(),
    }
}

fn internal(e: impl std::fmt::Display) -> ShieldedError {
    PlatformError::Internal {
        detail: e.to_string(),
    }
    .into()
}

/// The key prefix, in a wallet's local scope of `app.sqlite`, of its shield
/// locks of unknown consumption (`ShieldedLib::unknown_locks`).
const UNKNOWN_SHIELD_PREFIX: &str = "shielded.shield_unknown.";

/// `wallet`'s shield locks recorded of unknown consumption.
pub(crate) fn read_unknown_shields(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
) -> Result<HashSet<Txid>, dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let rows = db.settings_with_prefix(&scope, UNKNOWN_SHIELD_PREFIX)?;
    Ok((rows.into_iter())
        .filter_map(|(key, _)| key[UNKNOWN_SHIELD_PREFIX.len()..].parse().ok())
        .collect())
}

/// Records `wallet`'s shield lock `txid` of unknown consumption, durably.
pub(crate) fn mark_unknown_shield(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
    txid: Txid,
) -> Result<(), dw_appdb::AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    db.set_setting_durable(&scope, &format!("{UNKNOWN_SHIELD_PREFIX}{txid}"), Some("1"))
}

// MARK: the library

/// Between two passes of a scan someone waits for.
const SCAN_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

fn pass_outcome(run: PassRun, wallet: WalletId) -> PassOutcome {
    match run {
        PassRun::Ran(Some(summary)) if wallet_scanned(&summary, wallet) => PassOutcome::Ran,
        PassRun::Ran(_) => PassOutcome::RanUnscanned,
        PassRun::HeldImports => PassOutcome::HeldImports,
        PassRun::Stopped => PassOutcome::Stopped,
    }
}

/// The real [`ShieldedLib`]: the wallet's library handles and the network's
/// coordinator.
pub(crate) struct PwShielded {
    account: u32,
    pw: PwLib,
    manager: Arc<Manager>,
    coordinator: Arc<NetworkShieldedCoordinator>,
}

impl PwShielded {
    pub(super) async fn is_bound(&self) -> bool {
        self.pw.wallet.is_shielded_bound().await
    }

    async fn scan(&self, trigger: PassTrigger) -> PassOutcome {
        let run = pass(&self.pw.session, &self.manager, trigger, &|_| true).await;
        pass_outcome(run, self.pw.wallet_id)
    }

    pub(super) async fn token_pools(
        &self,
        watches: impl Iterator<Item = (dpp::prelude::Identifier, dpp::prelude::Identifier, u16)> + Send,
    ) -> Result<Vec<platform_wallet::wallet::shielded::ShieldedTokenPoolBalance>, ShieldedError>
    {
        if !self.bind().await?.is_bound() {
            return Err(ShieldedError::not_synced(Wait::Account));
        }
        let wallet = self.pw.wallet_id.0;
        let pools = self
            .coordinator
            .token_pool_balances(wallet)
            .await
            .map_err(spend_error)?;
        let mut added = false;
        for (id, contract, position) in watches {
            if !pools.iter().any(|p| p.watch.token_id == id) {
                added |= self
                    .coordinator
                    .watch_token_pool(wallet, contract, position)
                    .await
                    .is_ok();
            }
        }
        if added {
            self.refresh_later();
        }
        Ok(pools)
    }

    pub(super) async fn forget_token_pool(
        &self,
        token: dpp::prelude::Identifier,
    ) -> Result<(), ShieldedError> {
        self.coordinator
            .unwatch_token_pool(self.pw.wallet_id.0, token)
            .await
            .map_err(spend_error)
    }

    pub(super) async fn tip_address(&mut self, identity: &str) -> Result<String, ShieldedError> {
        let id = super::contacts_model::identifier(identity).map_err(super::profiles::platform)?;
        let (index, me) = {
            let info = crate::wallet_read::info_of(&self.pw.wallet)
                .await
                .map_err(PlatformError::from)?;
            let m = info
                .identity_manager
                .managed_identity(&id)
                .filter(|m| m.wallet_id == Some(self.pw.wallet_id.0))
                .ok_or_else(|| invalid("unknown tip identity"))?;
            (
                m.identity_index
                    .ok_or_else(|| invalid("identity has no wallet index"))?,
                m.identity.clone(),
            )
        };
        let raw = super::tips::tip_key(&self.pw.session, self.pw.wallet_id, index, &me)?;
        let account =
            platform_wallet::shielded_identity_account_index(index).map_err(PlatformError::from)?;
        if !self.bind().await?.is_bound()
            || self.pw.wallet.shielded_default_address(account).await != Some(raw)
        {
            return Err(ShieldedError::not_synced(Wait::Account));
        }
        let fvk = self
            .pw
            .session
            .vault
            .shielded_viewing_key(&self.pw.wallet_id.0)
            .map_err(PlatformError::from)?;
        let main = platform_wallet::wallet::shielded::AccountViewingKeys::from_fvk_bytes(&fvk)
            .map_err(internal)?
            .default_address
            .to_raw_address_bytes();
        if self.address().await != Some(main) {
            return Err(PlatformError::SeedMismatch.into());
        }
        self.account = account;
        gate(self).await?;
        Ok(OrchardAddress::from_raw_bytes(&raw)
            .map_err(internal)?
            .to_bech32m_string(self.network()))
    }

    pub(super) async fn activity_is_unheld(&self, activity: &[u8; 32]) -> bool {
        let store = self.coordinator.store().read().await;
        holds_activity(&*store, self.subwallet(), activity).is_ok_and(|held| !held)
    }

    /// [`sync_drained_holds`] for this wallet, once its account is bound:
    /// every read of its notes binds first, so a held note is held before
    /// any is read. A sync that fails fails the bind, so nothing reads or
    /// spends the account until its holds are in place.
    async fn hold_drained(&self) -> Result<(), PlatformError> {
        let wallets = [self.pw.wallet_id.0];
        (sync_drained_holds(&self.pw.session, &self.coordinator, &wallets).await).map_err(|e| {
            tracing::warn!(wallet_id = %self.pw.wallet_id, error = %e, "the account stays unbound");
            PlatformError::Unavailable
        })
    }

    /// Runs `f` on the session's `app.sqlite` off the async threads.
    async fn on_appdb<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dw_appdb::AppDb) -> Result<T, dw_appdb::AppDbError> + Send + 'static,
    ) -> Result<T, PlatformError> {
        let appdb = self.pw.session.live()?.appdb;
        tokio::task::spawn_blocking(move || f(&appdb))
            .await
            .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
            .map_err(|e| PlatformError::Storage {
                detail: e.to_string(),
            })
    }

    pub(crate) async fn open(
        session: &Arc<NetworkSession>,
        wallet_id: WalletId,
    ) -> Result<Self, PlatformError> {
        #[cfg(test)]
        if super::unfinished::open_fails::get(session, super::unfinished::LockKindId::Shielded) {
            return Err(store_error("injected"));
        }
        let (manager, pw) = PwLib::open(session, wallet_id).await?;
        let coordinator = coordinator(session, &manager, None).await?;
        Ok(Self {
            account: SHIELDED_ACCOUNT,
            pw,
            manager,
            coordinator,
        })
    }

    async fn wallet_accounts(&self) -> Vec<SubwalletId> {
        self.accounts()
            .await
            .into_iter()
            .map(|account| SubwalletId::new(self.pw.wallet_id.0, account))
            .collect()
    }

    fn require_main_account(&self) -> Result<(), SpendError> {
        if self.account != SHIELDED_ACCOUNT {
            return Err(SpendError::Lease(LeaseError::Vault(
                "expected main shielded account",
            )));
        }
        Ok(())
    }

    fn subwallet(&self) -> SubwalletId {
        SubwalletId::new(self.pw.wallet_id.0, self.account)
    }

    /// The tracked lock's credit output at `outpoint`.
    async fn credit_output(&self, outpoint: OutPoint) -> Option<dashcore::TxOut> {
        use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
        let locks = self.pw.wallet.asset_locks().list_tracked_locks().await;
        let lock = locks.into_iter().find(|l| l.out_point == outpoint)?;
        let Some(TransactionPayload::AssetLockPayloadType(payload)) =
            lock.transaction.special_transaction_payload
        else {
            return None;
        };
        payload.credit_outputs.get(outpoint.vout as usize).cloned()
    }

    /// What a shield of the tracked lock at `outpoint` puts in its note: the
    /// lock's credits less the pool fee at the protocol version the SDK
    /// holds, as the library computes it.
    async fn shield_credits(&self, outpoint: OutPoint) -> Option<u64> {
        let duffs = self.credit_output(outpoint).await?.value;
        let fee = shield_pool_fee(rules_at(self.protocol_version()).ok()?).ok()?;
        duffs.checked_mul(CREDITS_PER_DUFF)?.checked_sub(fee)
    }

    /// Labels the row the payment of `amount` credits to `to` added as Sent
    /// to `to` ([`payment_row`]), among the rows added since `before`. With
    /// none, or more than one, that matches, nothing is labelled here: the
    /// recovery of payment rows labels it once a pass recovers its note.
    async fn keep_payment(
        &self,
        txid: Txid,
        to: [u8; 43],
        amount: u64,
        before: BTreeSet<[u8; 32]>,
    ) -> Result<(), PlatformError> {
        let account = self.subwallet();
        let row = {
            let store = self.coordinator.store().read().await;
            let ids = store.get_activity_ids(account).map_err(store_error)?;
            let mut added = Vec::new();
            for id in ids.difference(&before) {
                if let Some(row) = store
                    .get_activity_by_entry_id(account, id)
                    .map_err(store_error)?
                {
                    added.push(row);
                }
            }
            let own = store.get_all_notes(account).map_err(store_error)?;
            let outgoing = store.get_outgoing_notes(account).map_err(store_error)?;
            payment_row(added, &own, &outgoing, &to, amount)
        };
        let Some(row) = row else {
            return Ok(());
        };
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        self.on_appdb(move |db| super::shielded_kept::write_payment(db, &vault, wallet, txid, &row))
            .await
    }

    pub(super) async fn recover_payment_rows(&self) -> Result<(), PlatformError> {
        let wallet = self.pw.wallet_id;
        let Some(payments) = self.pw.session.leases.shield_payment_txids(wallet) else {
            return Ok(());
        };
        if payments.is_empty() {
            return Ok(());
        }
        let mut settled = self.settled_locks().await;
        let missing = self
            .on_appdb(move |db| {
                use super::unfinished_locks::{LockKindId, Mark, read_marks};
                settled.extend(
                    read_marks(db, wallet, LockKindId::Shielded, Mark::Settled)?
                        .into_iter()
                        .map(|outpoint| outpoint.txid),
                );
                let scope = format!("shield-dispatch:{wallet}");
                let mut missing = HashSet::new();
                for txid in payments.intersection(&settled) {
                    if db.setting(&scope, &format!("activity:{txid}"))?.is_none()
                        && db.setting(&scope, &format!("own:{txid}"))?.as_deref() != Some("1")
                        && db.setting(&scope, &format!("remainder:{txid}"))?.is_none()
                    {
                        missing.insert(*txid);
                    }
                }
                Ok(missing)
            })
            .await?;
        if missing.is_empty() {
            return Ok(());
        }
        let note_index = self
            .coordinator
            .store()
            .read()
            .await
            .last_synced_note_index(self.subwallet())
            .map_err(store_error)?;
        let scan = PaymentScan {
            missing,
            note_index,
        };
        let scans = &self.pw.session.platform.payment_scans;
        if scans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&wallet)
            == Some(&scan)
        {
            return Ok(());
        }
        self.recover_unlinked_rows().await?;
        scans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(wallet, scan);
        Ok(())
    }

    async fn recover_unlinked_rows(&self) -> Result<(), PlatformError> {
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        let kept = self
            .on_appdb(move |db| super::shielded_kept::read(db, &vault, wallet))
            .await?;
        let live = self.activity(0, u32::MAX).await?;
        let mut rows: Vec<_> = super::shielded_kept::merge(live, kept, &HashSet::new())
            .into_iter()
            .filter(|row| row.kind == Kind::ShieldFromAssetLock)
            .collect();
        if rows.is_empty() {
            return Ok(());
        }
        {
            let store = self.coordinator.store().read().await;
            let account = self.subwallet();
            let outgoing = store.get_outgoing_notes(account).map_err(store_error)?;
            if outgoing.is_empty() {
                return Ok(());
            }
            let own = store.get_all_notes(account).map_err(store_error)?;
            mark_shield_payments(&mut rows, &own, outgoing);
        }
        rows.retain(|row| row.kind == Kind::Sent);
        let vault = self.pw.session.vault().clone();
        self.on_appdb(move |db| super::shielded_kept::write(db, &vault, wallet, &rows))
            .await
    }

    /// The tip account of each of the wallet's identities with an index,
    /// selected as the library's bind selects them (`discovered_tip_accounts`).
    async fn tip_accounts(&self) -> BTreeSet<u32> {
        let wallet = self.pw.wallet_id.0;
        let wm = self.manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(info) = wm.get_wallet_info(&wallet) else {
            return BTreeSet::new();
        };
        (info.identity_manager.managed_identities())
            .filter(|m| m.wallet_id == Some(wallet))
            .filter_map(|m| m.identity_index)
            .filter_map(|index| platform_wallet::shielded_identity_account_index(index).ok())
            .collect()
    }

    /// [`Self::tip_accounts`] not registered on the coordinator.
    async fn unbound_tip_accounts(&self) -> Vec<u32> {
        let mut tips = self.tip_accounts().await;
        for registered in self.coordinator.registered_subwallets().await {
            if registered.wallet_id == self.pw.wallet_id.0 {
                tips.remove(&registered.account_index);
            }
        }
        tips.into_iter().collect()
    }

    /// Account 0's full viewing key as the wallet's store keeps it once
    /// bound: `shielded.not_synced{account}` while it has none.
    pub(super) async fn bound_viewing_key(&self) -> Result<[u8; 96], ShieldedError> {
        let store = Arc::clone(&self.pw.session.live().map_err(PlatformError::from)?.store);
        let id = self.subwallet();
        let key = tokio::task::spawn_blocking(move || {
            let mut keys = store.load().map_err(store_error)?.shielded.viewing_keys;
            Ok::<_, PlatformError>(keys.remove(&id))
        })
        .await
        .map_err(store_error)??;
        (key.and_then(|k| <[u8; 96]>::try_from(k.as_slice()).ok()))
            .ok_or(ShieldedError::not_synced(Wait::Account))
    }

    /// Whether the raw Orchard address `raw` is account 0's under the key
    /// the live wallet bound, at any diversifier index; `None` while unbound.
    pub(super) async fn owns_address(&self, raw: &[u8; 43]) -> Option<bool> {
        (self.pw.wallet)
            .is_own_shielded_address(SHIELDED_ACCOUNT, raw)
            .await
    }

    /// Persists the vault's viewing keys of `accounts` through the session's
    /// store, before a bind reads them (the library's own seed bind's order),
    /// so a restart binds them without the vault. `Some` with what the
    /// vault's refusal says (it gives them prompt-free only).
    async fn persist_viewing_keys(
        &self,
        accounts: Vec<u32>,
    ) -> Result<Option<ShieldedAccount>, PlatformError> {
        let (vault, id) = (self.pw.session.vault.clone(), self.pw.wallet_id);
        let fvks =
            tokio::task::spawn_blocking(move || vault.shielded_viewing_keys(&id.0, &accounts))
                .await
                .map_err(|e| PlatformError::Internal {
                    detail: e.to_string(),
                })?;
        let fvks = match fvks {
            Ok(fvks) => fvks,
            Err(e) => return vault_blocked(e).map(Some),
        };
        let store = Arc::clone(&self.pw.session.live().map_err(PlatformError::from)?.store);
        tokio::task::spawn_blocking(move || {
            let persisted = store.load().map_err(store_error)?.shielded.viewing_keys;
            let mut shielded = ShieldedChangeSet::default();
            for (account, fvk) in fvks {
                let subwallet = SubwalletId::new(id.0, account);
                if let Some(key) = persisted.get(&subwallet) {
                    if key.as_slice() != fvk {
                        return Err(store_error(format!(
                            "the stored shielded viewing key for account {account} differs from the vault's"
                        )));
                    }
                } else {
                    shielded.record_viewing_key(subwallet, fvk);
                }
            }
            if !shielded.viewing_keys.is_empty() {
                let changeset = PlatformWalletChangeSet {
                    shielded: Some(shielded),
                    ..Default::default()
                };
                store.store(id.0, changeset).map_err(store_error)?;
            }
            Ok(())
        })
        .await
        .map_err(store_error)??;
        Ok(None)
    }

    async fn bind_new_tip_accounts(&self, periodic: bool) -> Result<(), PlatformError> {
        if self.unbound_tip_accounts().await.is_empty() {
            return Ok(());
        }
        let passes = &self.pw.session.platform.shielded_passes;
        let _passes = if periodic {
            let Ok(guard) = tokio::time::timeout(BIND_PASS_WAIT, passes.write()).await else {
                return Ok(());
            };
            guard
        } else {
            let Ok(guard) = passes.try_write() else {
                return Ok(());
            };
            guard
        };
        let missing = self.unbound_tip_accounts().await;
        if missing.is_empty() {
            return Ok(());
        }
        let accounts = [SHIELDED_ACCOUNT];
        let wallet = &self.pw.wallet;
        if wallet
            .bind_shielded_from_persisted(&accounts, &self.coordinator)
            .await?
        {
            return Ok(());
        }
        if unbindable(&self.pw.session.vault, self.pw.wallet_id).is_some()
            || self.persist_viewing_keys(missing).await?.is_some()
        {
            return Ok(());
        }
        if !wallet
            .bind_shielded_from_persisted(&accounts, &self.coordinator)
            .await?
        {
            return Err(PlatformError::Unavailable);
        }
        Ok(())
    }

    pub(crate) async fn keep_history(&self) {
        keep_spend_rows(&self.pw.session, &self.coordinator, self.pw.wallet_id).await;
    }

    pub(crate) async fn show_refusals(
        &self,
        rows: &mut [ShieldedActivity],
    ) -> Result<(), PlatformError> {
        let outstanding: Vec<_> = rows
            .iter_mut()
            .filter(|row| {
                matches!(
                    row.status,
                    ShieldedActivityStatus::Pending | ShieldedActivityStatus::Failed
                )
            })
            .filter_map(|row| {
                let mut id = [0; 32];
                hex::decode_to_slice(&row.id, &mut id).ok()?;
                Some((row, id))
            })
            .collect();
        if outstanding.is_empty() {
            return Ok(());
        }
        let eligible = self
            .pw
            .session
            .leases
            .shielded_refusal_activity(
                self.pw.wallet_id,
                outstanding.iter().map(|(_, id)| *id).collect(),
            )
            .await
            .map_err(store_error)?;
        // A spend the library saved and the engine never sent has no
        // artifact: held while its record stands (#1716).
        let unsent: HashSet<[u8; 32]> = if outstanding
            .iter()
            .any(|(_, id)| !eligible.contains_key(id))
        {
            (super::shielded_unsent::holds(&self.pw.session, &self.coordinator, self.pw.wallet_id)
                .await
                .into_iter())
            .map(|h| h.activity)
            .collect()
        } else {
            HashSet::new()
        };
        let store = self.coordinator.store().read().await;
        let subwallet = self.subwallet();
        use dw_appdb::dispatch::ShieldedHistoryRefusal as Evidence;
        for (row, id) in outstanding {
            let Some(evidence) = eligible.get(&id) else {
                if unsent.contains(&id) {
                    row.refusal = Some(ShieldedRefusal::Held);
                    row.status = ShieldedActivityStatus::Pending;
                }
                continue;
            };
            if *evidence == Evidence::DrainedHold
                || holds_activity(&*store, subwallet, &id).map_err(store_error)?
            {
                row.refusal = Some(ShieldedRefusal::Held);
                row.status = ShieldedActivityStatus::Pending;
            } else if *evidence == Evidence::Released {
                row.refusal = Some(ShieldedRefusal::Released);
                row.status = ShieldedActivityStatus::Failed;
            }
        }
        Ok(())
    }

    /// The script the library's next shield lock credits: the next unused
    /// address of the wallet's shielded top-up funding account, as
    /// platform-wallet's `peek_next_funding_address` picks it. Read before
    /// the build, which holds the wallet's lock while it signs; the
    /// shielding lock the drain holds keeps any other shield lock out.
    pub(super) async fn shield_credit_script(&self) -> Result<dashcore::ScriptBuf, FundError> {
        super::core_max::credit_script(
            &self.pw,
            AssetLockFundingType::AssetLockShieldedAddressTopUp,
        )
        .await
    }
}

/// The manager's shielded coordinator, configured over the network
/// directory's [`SHIELDED_DB_FILE`] the first time (the library opens it
/// once per manager), with the engine's dispatch hook set
/// ([`EngineDispatch`]) before it is handed out: the library keeps no hook
/// across an open, and a pass or a spend without it would send what the
/// engine never accepted. A coordinator whose hook did not set is never
/// returned: the next call sets it or fails again. `cancel`: the Platform
/// start's cancellation, for the supervisor's open.
pub(crate) async fn coordinator(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    mut cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<Arc<NetworkShieldedCoordinator>, PlatformError> {
    drain_verdict(session).map_err(|_| PlatformError::Unavailable)?;
    if let Some(coordinator) = manager.shielded_coordinator().await {
        if !hooked(session, &coordinator) {
            // Not under a pass, as the configuration below.
            let _passes = session.platform.shielded_passes.write().await;
            session.appdb_op(mark_store_seen).await?;
            set_dispatch(session, &coordinator)?;
        }
        return Ok(coordinator);
    }
    // The store's open rehydrates every stored spend, so it is admitted as
    // a wallet load is (E1 r3 m1): an in-app close waits for one in flight
    // before its check, and none starts from its check to its commit,
    // where it would bring in a spend the check did not see. Not
    // `read().await`: the close holds the write side while the session's
    // close awaits the supervisor, which may be here. A close not decided
    // yet may still be refused: that is waited out, but not past the
    // start's cancellation, which a quit sends while it holds what that
    // close waits for (the engine's sessions).
    let _admitted = loop {
        if let Ok(admitted) = session.platform.wallet_loads.try_read() {
            break admitted;
        }
        #[cfg(test)]
        crate::coins::pause_at(&session.platform.hold_between_fence_reads).await;
        if !session.gate.is_held() {
            // A refusal frees the fence before it lets the gate go: read
            // again, in case it came between the two reads.
            break session
                .platform
                .wallet_loads
                .try_read()
                .map_err(|_| PlatformError::NetworkNotOpen)?;
        }
        let poll = tokio::time::sleep(Duration::from_millis(20));
        match cancel.as_mut() {
            Some(cancel) => tokio::select! {
                () = poll => {}
                _ = cancel.wait_for(|c| *c) => return Err(PlatformError::NetworkNotOpen),
            },
            None => poll.await,
        }
    };
    // Not under a pass (R1-3, `PlatformRuntime::shielded_passes`).
    let _passes = session.platform.shielded_passes.write().await;
    let dir = session.data_dir().to_path_buf();
    let appdb = session.live()?.appdb;
    tokio::task::spawn_blocking(move || check_store_presence(&dir, &appdb))
        .await
        .map_err(EngineError::from)??;
    (manager
        .configure_shielded(session.data_dir().join(SHIELDED_DB_FILE))
        .await)?;
    session.appdb_op(mark_store_seen).await?;
    let coordinator =
        (manager.shielded_coordinator().await).ok_or_else(|| PlatformError::Internal {
            detail: "the shielded coordinator is not configured".into(),
        })?;
    // Still under the pass lock: no pass starts between the store's open
    // and the hook.
    set_dispatch(session, &coordinator)?;
    want_drained_evidence(session, &coordinator).await;
    for wallet in manager.list_wallet_ids_blocking() {
        keep_spend_rows(session, &coordinator, WalletId(wallet)).await;
        settle_outcomes(session, &coordinator, WalletId(wallet)).await;
    }
    Ok(coordinator)
}

/// Whether upstream's shielded store may open this session (Q110 110-2):
/// only once this start's drain left no fork rows in it. Before the
/// session's journal open ran the drain, and after it refused, the store
/// stays closed.
pub(crate) fn drain_verdict(session: &NetworkSession) -> Result<(), ShieldedStoreClosed> {
    match session.platform.shielded_drain.get() {
        Some(verdict) => *verdict,
        None => Err(ShieldedStoreClosed::Failed),
    }
}

/// The reservation the engine holds a drained note under in upstream's
/// store: no spend attempt of the library takes it (its ids count up from
/// 1).
pub(crate) const ENGINE_HOLD: u64 = u64::MAX;

/// Holds each note of `wallets` that a drained fork disposition holds
/// (DRAIN rev 4, "The hold rule after the switch") as a reservation of
/// upstream's store, so no spend selects it and the spendable balance
/// leaves it out, and lifts the engine's hold of each the journal no longer
/// holds (its note read spent). A note upstream already holds keeps that
/// hold. A wallet whose holds cannot be read keeps the engine's holds as
/// they are, and the sync answers the first failure; a wallet with no
/// holds takes no lock. Safe beside a spend: a hold never takes a note a
/// spend reserved, and a lift frees only a note the journal reads spent.
pub(crate) async fn sync_drained_holds(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallets: &[[u8; 32]],
) -> Result<(), String> {
    let mut failed = None;
    'wallets: for &wallet in wallets {
        let mut want: HashSet<(u32, [u8; 32])> = match session
            .leases
            .shielded_drained_holds(WalletId(wallet))
            .await
        {
            Ok(holds) => holds.into_iter().collect(),
            Err(e) => {
                failed = Some(format!("the drained shielded holds were not read: {e}"));
                continue;
            }
        };
        let dispatched = match session
            .leases
            .shielded_dispatch_holds(WalletId(wallet))
            .await
        {
            Ok(holds) => holds,
            Err(e) => {
                failed = Some(format!("the dispatched shielded holds were not read: {e}"));
                continue;
            }
        };
        let unheld = |session: &NetworkSession| {
            (session.platform.drained_held.lock())
                .unwrap_or_else(PoisonError::into_inner)
                .get(&wallet)
                .is_none_or(HashSet::is_empty)
        };
        if want.is_empty() && dispatched.is_empty() && unheld(session) {
            continue;
        }
        let mut store = coordinator.store().write().await;
        for (account, nullifiers) in dispatched {
            let notes = match store.get_all_notes(SubwalletId::new(wallet, account)) {
                Ok(notes) => notes,
                Err(e) => {
                    failed = Some(format!("the dispatched shielded notes were not read: {e}"));
                    continue 'wallets;
                }
            };
            want.extend(notes.into_iter().filter_map(|n| {
                (!n.is_spent && nullifiers.contains(&n.nullifier)).then_some((account, n.nullifier))
            }));
        }
        let mut held =
            (session.platform.drained_held.lock()).unwrap_or_else(PoisonError::into_inner);
        let held = held.entry(wallet).or_default();
        let lifted: Vec<(u32, [u8; 32])> = held.difference(&want).copied().collect();
        for (account, nullifier) in lifted {
            let subwallet = SubwalletId::new(wallet, account);
            match store.clear_pending_reserved_by(subwallet, &nullifier, ENGINE_HOLD) {
                Ok(_) => {
                    held.remove(&(account, nullifier));
                }
                Err(e) => tracing::warn!(
                    wallet_id = %WalletId(wallet),
                    error = %e,
                    "a drained shielded hold was not lifted"
                ),
            }
        }
        for &(account, nullifier) in &want {
            let subwallet = SubwalletId::new(wallet, account);
            match store.mark_pending_by(subwallet, &nullifier, ENGINE_HOLD) {
                Ok(true) => {
                    held.insert((account, nullifier));
                }
                Ok(false) => {}
                Err(e) => failed = Some(format!("a drained shielded note was not held: {e}")),
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

/// The drained spends a completed pass may prove can never execute (Q110
/// 110-3): the journal's unresolved and unreadable drained spends with one
/// anchor, which no note of theirs it reads spent flags. Only the drain
/// writes them, before upstream's store first opens, so none is a spend of
/// this build (E2). An unreadable journal offers none.
pub(crate) async fn drained_release_candidates(
    session: &NetworkSession,
) -> Vec<dw_appdb::dispatch::DrainedReleaseCandidate> {
    match session.leases.shielded_drained_release_candidates().await {
        Ok(candidates) => (candidates.into_iter())
            .filter(|c| !c.flagged && c.anchor.is_some())
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "the drained shielded spends were not read");
            Vec::new()
        }
    }
}

/// Asks every pass for its anchor evidence while a drained spend may be
/// released, and stops asking once none may (Q110 110-3, E4): at the
/// store's open, and before each pass ([`prepare_drained_pass`]). An
/// unreadable journal keeps it asked: evidence costs one query per pass,
/// and without it every drained spend stays held.
async fn want_drained_evidence(session: &NetworkSession, coordinator: &NetworkShieldedCoordinator) {
    let wanted = match session.leases.shielded_drained_release_candidates().await {
        Ok(candidates) => candidates.iter().any(|c| !c.flagged && c.anchor.is_some()),
        Err(_) => true,
    };
    coordinator.set_pass_evidence_wanted(wanted);
    #[cfg(test)]
    (session.platform.evidence_wanted).store(wanted, Ordering::SeqCst);
}

/// Before a pass: asks it for its evidence ([`want_drained_evidence`]),
/// and feeds it the drained spends whose anchor no completed pass recorded
/// a height for (Q110 110-3, E2, P17b H1), each spend whole, by the
/// account that held its notes. The pass bounds their anchors from the
/// store's own notes and tree, and judges only what it was fed.
async fn prepare_drained_pass(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    has_orphaned_dispatches: bool,
) {
    if has_orphaned_dispatches {
        coordinator.set_pass_evidence_wanted(true);
    } else {
        want_drained_evidence(session, coordinator).await;
    }
    let spends = drained_release_candidates(session)
        .await
        .into_iter()
        .filter(|c| c.recorded_at.is_none())
        .filter_map(|c| {
            Some(HostHeightlessSpend {
                subwallet: SubwalletId::new(c.wallet, c.account),
                anchor: c.anchor?,
                nullifiers: c.nullifiers,
            })
        })
        .collect();
    coordinator.set_host_heightless_spends(spends);
}

/// Releases each drained spend the completed pass behind `evidence` proves
/// can never execute (Q110 110-3), then lifts its holds. The caller holds
/// `shielded_passes` to write, so the reading below is taken under that
/// pass or none, and the library judges it (E3):
/// - an anchor the pass's set still records keeps its height, durably,
///   the first one kept standing (E1), and the spend stays held;
/// - with a kept height, `proves_spend_cannot_execute` judges it; without
///   one, `proves_heightless_spend_cannot_execute`, on what this pass was
///   fed;
/// - a proven spend is released in the journal, which first checks it
///   flags none of its notes, and only then are its holds lifted.
///
/// Every nullifier must read `Unspent`: an unknown one holds.
async fn release_drained_spends(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    evidence: &ShieldedPassEvidence,
) -> Result<(), String> {
    let (pass, _, _) = evidence.heights();
    if coordinator.last_completed_pass() != Some(pass) {
        return Ok(());
    }
    let candidates = drained_release_candidates(session).await;
    if candidates.is_empty() {
        return Ok(());
    }
    let nullifiers: Vec<[u8; 32]> = (candidates.iter())
        .flat_map(|c| c.nullifiers.iter().copied())
        .collect();
    let reading = coordinator.read_held_nullifiers(&nullifiers).await;
    let mut released = BTreeSet::new();
    let mut failed = None;
    for c in &candidates {
        let Some(anchor) = c.anchor else { continue };
        let wallet = WalletId(c.wallet);
        if let Some(height) = evidence.anchor_recorded_at(&anchor) {
            if c.recorded_at.is_none()
                && let Err(e) = (session.leases)
                    .record_drained_anchor_height(wallet, c.st_hash, height)
                    .await
            {
                failed = Some(e);
            }
            continue;
        }
        let proven = match c.recorded_at {
            Some(height) => {
                evidence.proves_spend_cannot_execute(&reading, &anchor, height, &c.nullifiers)
            }
            None => {
                evidence.proves_heightless_spend_cannot_execute(&reading, &anchor, &c.nullifiers)
            }
        };
        if !proven {
            continue;
        }
        match (session.leases)
            .release_drained_spend(wallet, c.st_hash, pass.get())
            .await
        {
            Ok(true) => {
                tracing::info!(wallet_id = %wallet, pass = pass.get(),
                    "a drained shielded spend was proven never to execute; its notes are free");
                released.insert(c.wallet);
            }
            Ok(false) => {}
            Err(e) => failed = Some(e),
        }
    }
    if !released.is_empty() {
        let wallets: Vec<[u8; 32]> = released.into_iter().collect();
        sync_drained_holds(session, coordinator, &wallets).await?;
    }
    failed.map_or(Ok(()), Err)
}

struct OrphanedDispatch {
    subwallet: SubwalletId,
    wallet: WalletId,
    activity: [u8; 32],
    st_hash: [u8; 32],
    anchor: [u8; 32],
    recorded_at: Option<u64>,
    nullifiers: Vec<[u8; 32]>,
}

/// The dispatched spends of `wallets` that the library has lost, and whether
/// something failed to read, so that some may be missing.
async fn orphaned_dispatches(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallets: &BTreeSet<[u8; 32]>,
) -> (Vec<OrphanedDispatch>, bool) {
    let mut candidates = Vec::new();
    let mut unread = false;
    for &id in wallets {
        let wallet = WalletId(id);
        let Ok(artifacts) = session.leases.unarchived_shielded_artifacts(wallet).await else {
            unread = true;
            continue;
        };
        for artifact in artifacts {
            let subwallet = SubwalletId::new(id, artifact.source_account);
            if artifact.origin != ArtifactOrigin::Dispatched
                || !open_artifact(&artifact)
                || artifact.selected.iter().all(|(_, spent)| *spent)
            {
                continue;
            }
            let (Some(st_hash), Some(anchor)) = (artifact.st_hash, artifact.anchor) else {
                continue;
            };
            let held = holds_activity(
                &*coordinator.store().read().await,
                subwallet,
                &artifact.activity,
            );
            if !matches!(held, Ok(false)) {
                unread |= held.is_err();
                continue;
            }
            let named = session.leases.shielded_drain_names(wallet, st_hash).await;
            if !matches!(named, Ok(false)) {
                unread |= named.is_err();
                continue;
            }
            let Some(recorded_at) =
                super::shielded_release::presence(session, wallet, st_hash).await
            else {
                unread = true;
                continue;
            };
            candidates.push(OrphanedDispatch {
                subwallet,
                wallet,
                activity: artifact.activity,
                st_hash,
                anchor,
                recorded_at,
                nullifiers: artifact
                    .selected
                    .into_iter()
                    .filter_map(|(n, spent)| (!spent).then_some(n))
                    .collect(),
            });
        }
    }
    (candidates, unread)
}

/// The dispatched spends of `wallet` that wait for a pass, but that
/// [`release_orphaned_dispatches`] can't judge; `None` where they can't be read.
pub(super) async fn undated_orphans(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) -> Option<HashSet<[u8; 32]>> {
    let wallets = BTreeSet::from([wallet.0]);
    let (orphaned, unread) = orphaned_dispatches(session, coordinator, &wallets).await;
    let undated = orphaned.into_iter().filter(|o| o.recorded_at.is_none());
    (!unread).then(|| undated.map(|o| o.activity).collect())
}

async fn release_orphaned_dispatches(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    evidence: &ShieldedPassEvidence,
    candidates: Vec<OrphanedDispatch>,
) -> Result<(), String> {
    if candidates.is_empty() || coordinator.last_completed_pass() != Some(evidence.heights().0) {
        return Ok(());
    }
    let nullifiers = candidates
        .iter()
        .flat_map(|c| c.nullifiers.iter().copied())
        .collect::<Vec<_>>();
    let reading = coordinator.read_held_nullifiers(&nullifiers).await;
    let mut released = BTreeSet::new();
    let mut failure = None;
    for c in candidates {
        let subwallet = c.subwallet;
        let Some(recorded_at) = c.recorded_at else {
            continue;
        };
        // Already-spent inputs retain their journal holds. One unspent input
        // in this covering scan rules out execution of the atomic transition.
        if !evidence.proves_spend_cannot_execute(&reading, &c.anchor, recorded_at, &c.nullifiers)
            || !matches!(
                holds_activity(&*coordinator.store().read().await, subwallet, &c.activity),
                Ok(false)
            )
        {
            continue;
        }
        match session
            .leases
            .settle_shielded_artifact(
                c.wallet,
                c.st_hash,
                ArtifactStatus::NotExecuted,
                Some(("not_executed", Some("pruned"))),
                false,
            )
            .await
        {
            Ok(ArtifactSettled::Settled) => {
                released.insert(c.wallet.0);
            }
            Ok(ArtifactSettled::Absent | ArtifactSettled::Unclassified) => {}
            Err(e) => failure = Some(e),
        }
    }
    if !released.is_empty() {
        sync_drained_holds(
            session,
            coordinator,
            &released.into_iter().collect::<Vec<_>>(),
        )
        .await?;
    }
    failure.map_or(Ok(()), Err)
}

/// Whether the engine set its dispatch hook on `coordinator`: the library
/// keeps the hook in memory only and does not say whether one is set, so
/// the session records the coordinator it set it on.
pub(crate) fn hooked(
    session: &NetworkSession,
    coordinator: &Arc<NetworkShieldedCoordinator>,
) -> bool {
    let set = (session.platform.shielded_hooked.lock()).unwrap_or_else(PoisonError::into_inner);
    std::ptr::eq(set.as_ptr(), Arc::as_ptr(coordinator))
}

/// Sets the engine's dispatch hook on `coordinator` unless it has one (the
/// library takes one only), and keeps the library from failing a pending
/// spend at the end of a pass because it finds nothing of it: it would take
/// the notes its host stored for the proof, and this host stores none. A
/// spend read as failed frees its notes and asks for a second payment. The
/// caller holds `shielded_passes` to write.
fn set_dispatch(
    session: &Arc<NetworkSession>,
    coordinator: &Arc<NetworkShieldedCoordinator>,
) -> Result<(), PlatformError> {
    let mut set = (session.platform.shielded_hooked.lock()).unwrap_or_else(PoisonError::into_inner);
    if std::ptr::eq(set.as_ptr(), Arc::as_ptr(coordinator)) {
        return Ok(());
    }
    coordinator.set_host_judges_pending_spends(true);
    let hook = Arc::new(EngineDispatch::new(session, coordinator));
    coordinator.set_shielded_dispatch(hook).map_err(|e| {
        tracing::error!(error = %e, "the shielded dispatch hook was not set");
        PlatformError::Internal {
            detail: format!("the shielded dispatch hook: {e}"),
        }
    })?;
    *set = Arc::downgrade(coordinator);
    Ok(())
}

// MARK: the dispatch hook

/// The engine's hook on the library's shielded note spends, one per
/// coordinator ([`coordinator`]). The library calls [`Self::dispatch`]
/// after it stored a spend's signed transition, unsent, and before it
/// sends it for the first time; it calls [`Self::admit`] before a sync
/// pass re-sends a spend stored under a hook. Both refuse unless every
/// check passes, and a refusal sends nothing: from the start of the
/// session's close (a quit's too) and while a drain of the passes runs
/// ([`HookFence`]) they refuse whatever they are asked.
pub(crate) struct EngineDispatch {
    session: Weak<NetworkSession>,
    /// Weak: the coordinator owns the hook.
    coordinator: Weak<NetworkShieldedCoordinator>,
    /// Transitions refused after their artifact was written whose artifact
    /// could not be settled ([`Self::refuse_written`]).
    refused: std::sync::Mutex<HashSet<[u8; 32]>>,
}

fn refused(reason: impl Into<String>) -> DispatchRefused {
    DispatchRefused::new(reason)
}

/// When the session's dispatch hook refuses: once its close has begun
/// (`NetworkSession::close`, before anything of it is torn down), and while
/// a lock, a revocation or the close waits for the shielded passes
/// ([`drain_passes`]). A spend between its store and its first broadcast is
/// then refused, so the library retires its record, frees its notes and
/// fails its history row, and a pass in flight re-sends nothing more.
/// `dispatch` checks again right before it writes the artifact; one already
/// past that check completes, and the close's gate waits for its call.
#[derive(Default)]
pub(crate) struct HookFence {
    closing: AtomicBool,
    draining: AtomicUsize,
    drains: AtomicU64,
}

impl HookFence {
    pub(crate) fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    pub(crate) fn refusal(&self) -> Option<&'static str> {
        if self.closing.load(Ordering::SeqCst) {
            Some("the network session is closing")
        } else if self.draining.load(Ordering::SeqCst) > 0 {
            Some("a drain of the shielded passes is running")
        } else {
            None
        }
    }

    /// How many drains of the shielded passes have begun.
    pub(crate) fn drains(&self) -> u64 {
        self.drains.load(Ordering::SeqCst)
    }
}

struct Draining<'a>(&'a AtomicUsize);

impl Drop for Draining<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl EngineDispatch {
    pub(crate) fn new(
        session: &Arc<NetworkSession>,
        coordinator: &Arc<NetworkShieldedCoordinator>,
    ) -> Self {
        Self {
            session: Arc::downgrade(session),
            coordinator: Arc::downgrade(coordinator),
            refused: Default::default(),
        }
    }

    /// The session and its coordinator while the session is open and its
    /// [`HookFence`] lets the hook answer: not once its close has begun, nor
    /// while a drain of the passes runs, nor after it is gone.
    fn open(
        &self,
    ) -> Result<(Arc<NetworkSession>, Arc<NetworkShieldedCoordinator>), DispatchRefused> {
        let session = self.session.upgrade().filter(|s| s.is_open());
        let (session, coordinator) = match (session, self.coordinator.upgrade()) {
            (Some(session), Some(coordinator)) => (session, coordinator),
            _ => return Err(refused("the network session is closing")),
        };
        if let Some(why) = session.platform.hook_fence.refusal() {
            return Err(refused(why));
        }
        Ok((session, coordinator))
    }

    /// Settles the artifact of a spend this hook refused after writing it
    /// `not_executed`, before the refusal returns: the library sends nothing
    /// on a refusal and retires its record, and `admit` refuses the
    /// transition from then on. One that cannot be settled is refused by
    /// `admit` for as long as the hook lives.
    async fn refuse_written(&self, session: &NetworkSession, wallet: WalletId, st_hash: [u8; 32]) {
        let settled = (session.leases)
            .settle_shielded_artifact(
                wallet,
                st_hash,
                ArtifactStatus::NotExecuted,
                Some(("not_executed", Some("refused"))),
                false,
            )
            .await;
        if !matches!(settled, Ok(ArtifactSettled::Settled)) {
            tracing::error!(
                wallet_id = %wallet,
                transition = %hex::encode(st_hash),
                ?settled,
                "a refused shielded spend's artifact was not settled; its re-sends stay refused"
            );
            (self.refused.lock())
                .unwrap_or_else(PoisonError::into_inner)
                .insert(st_hash);
        }
    }

    fn account(wallet: [u8; 32], account: u32) -> Result<SubwalletId, DispatchRefused> {
        if account != SHIELDED_ACCOUNT
            && !platform_wallet::wallet::shielded::is_shielded_identity_account(account)
        {
            return Err(refused(format!(
                "shielded account {account} is not the engine's"
            )));
        }
        Ok(SubwalletId::new(wallet, account))
    }
}

#[async_trait::async_trait]
impl ShieldedDispatch for EngineDispatch {
    /// Accepts a spend before its first broadcast: the session is open,
    /// each note it selected is a note of the account (a padding action's
    /// nullifier is not one) and they are exactly the notes the library
    /// reserved for it, none of them is named by an imported spend whose
    /// outcome the journal has not recorded yet ([`undecided_import_note`]),
    /// and its artifact is in the dispatch journal when this returns `Ok`.
    ///
    /// The spend is marked started and its row details are staged first,
    /// before any other read (#1716): the library saved the spend's record
    /// (its notes' hold) before it asked, so a kill from here on finds them
    /// after a restart ([`super::shielded_unsent`]). The mark goes, durably,
    /// only once the artifact is written and before `Ok`; a refusal before
    /// the artifact drops both.
    async fn dispatch(&self, payload: ShieldedDispatchPayload) -> Result<(), DispatchRefused> {
        move_progress::advance(MoveStage::PlatformSubmission);
        let (wallet, activity) = (WalletId(payload.wallet_id), payload.activity_id);
        let _answering = self.session.upgrade().map(|s| Answering::new(s, activity));
        let staged = self.stage_activity(&payload).await;
        let accepted = self.accept(payload).await;
        if accepted.is_err()
            && let Some((session, st_hash)) = staged
            && matches!(
                session.leases.shielded_artifact(wallet, activity).await,
                Ok(None)
            )
        {
            clear_dispatch_activity(&session, wallet, st_hash).await;
            super::shielded_invoice::unbind(&session, wallet, st_hash).await;
            if let Err(e) = super::shielded_unsent::clear_started(&session, wallet, st_hash).await {
                tracing::warn!(wallet_id = %wallet, error = %e, "a refused shielded spend's start mark was not removed");
            }
        }
        accepted
    }

    /// Allows a pass's re-send only of a spend [`Self::dispatch`] accepted:
    /// its artifact is in the journal under the wallet and the activity
    /// with this hash, written by `dispatch` (not imported), and neither
    /// settled nor archived; the wallet holds its background lease; the
    /// session is open; a contact payout's dispatch is recorded beside its
    /// row, as `dispatch` records it before the first send; an unshield's
    /// pending `FromShielded` record is armed; its history row, when there
    /// is one, does not read confirmed. An artifact or a record that is
    /// missing, or a row that cannot be read, is refused.
    async fn admit(
        &self,
        wallet_id: [u8; 32],
        account_index: u32,
        activity_id: [u8; 32],
        st_hash: [u8; 32],
    ) -> Result<(), DispatchRefused> {
        let (session, coordinator) = self.open()?;
        let subwallet = Self::account(wallet_id, account_index)?;
        if (self.refused.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&st_hash)
        {
            return Err(refused("the hook refused the spend"));
        }
        let wallet = WalletId(wallet_id);
        if session.leases.background(&wallet).is_none() {
            return Err(refused("the wallet does not hold its background lease"));
        }
        let artifact = (session.leases.shielded_artifact(wallet, activity_id).await)
            .map_err(|e| refused(format!("the artifact could not be read: {e}")))?
            .ok_or_else(|| refused("the spend has no artifact"))?;
        let accepted = artifact.source_account == account_index
            && artifact.origin == ArtifactOrigin::Dispatched
            && artifact.st_hash == Some(st_hash)
            && artifact.disposition.is_none()
            && !artifact.acked
            && matches!(
                artifact.status,
                ArtifactStatus::Registered | ArtifactStatus::Unresolved { unrecorded: false }
            );
        if !accepted {
            return Err(refused("the spend's artifact does not allow a send"));
        }
        // A confirmed row is done, also before a pass reads it into the
        // journal (its mark-spent failed and its record is kept).
        let row = (coordinator.store().read().await)
            .get_activity_by_entry_id(subwallet, &activity_id)
            .map_err(|e| refused(format!("the spend's history row could not be read: {e}")))?;
        if row.is_some_and(|e| e.status == Status::Confirmed) {
            return Err(refused("the spend's history row reads confirmed"));
        }
        // A drained fork disposition's transition is held, never re-sent
        // (DRAIN rev 4, "admit after the drain").
        let drained = (session.leases.shielded_drain_names(wallet, st_hash).await)
            .map_err(|e| refused(format!("the drained holds could not be read: {e}")))?;
        if drained {
            return Err(refused("a drained fork disposition names the spend"));
        }
        (session.payout_dispatch_recorded(wallet, st_hash).await).map_err(refused)?;
        // A registration's create is recorded dispatched before it leaves,
        // also when a stop cut off its record in `dispatch`.
        if let (Some(ArtifactKind::IdentityCreate), Some(identity)) =
            (artifact.kind, artifact.identity_id)
        {
            (super::registration_shielded::record_dispatch(&session, wallet, identity).await)
                .map_err(|e| refused(format!("the create's dispatch was not recorded: {e}")))?;
        }
        // An unshield's record, written before its artifact, is armed before
        // it leaves, also when a stop cut off its arming in `dispatch`.
        if artifact.kind == Some(ArtifactKind::Unshield) {
            let armed = (super::platform_moves::arm_from_shielded(
                &session,
                wallet,
                (activity_id, st_hash),
            )
            .await)
                .map_err(|e| refused(format!("the FromShielded record was not armed: {e}")))?;
            if !armed {
                return Err(refused(
                    "the FromShielded record was not armed: it is gone or settled",
                ));
            }
        }
        // A start mark a stop left after the artifact goes before the
        // re-send, as `dispatch` removes it before the first: while one
        // stands, the spend was never let go of (#1716).
        (super::shielded_unsent::clear_started(&session, wallet, st_hash))
            .await
            .map_err(|e| refused(format!("the spend's start mark was not removed: {e}")))
    }
}

impl EngineDispatch {
    /// Marks the spend `payload` hands the hook started
    /// ([`super::shielded_unsent::mark_started`]) when the library holds its
    /// record, and stages its row details ([`record_dispatch_activity`]) when
    /// it holds its pending row; the session and the transition's hash once
    /// marked. Best effort: [`Self::accept`] stages the details again before
    /// the artifact, and refuses the spend if it cannot.
    async fn stage_activity(
        &self,
        payload: &ShieldedDispatchPayload,
    ) -> Option<(Arc<NetworkSession>, [u8; 32])> {
        let (session, coordinator) = self.open().ok()?;
        let subwallet = Self::account(payload.wallet_id, payload.account_index).ok()?;
        let st_hash = transition_hash(&payload.st_bytes);
        if st_hash != payload.st_hash {
            return None;
        }
        let row = {
            let store = coordinator.store().read().await;
            let saved = (store.pending_redrives(subwallet).ok()?.iter()).any(|r| {
                r.activity_id == payload.activity_id && transition_hash(&r.st_bytes) == st_hash
            });
            if !saved {
                return None;
            }
            store
                .get_activity_by_entry_id(subwallet, &payload.activity_id)
                .ok()
                .flatten()
        };
        let wallet = WalletId(payload.wallet_id);
        if let Err(e) = super::shielded_unsent::mark_started(&session, wallet, st_hash).await {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend was not marked started");
            return None;
        }
        if let Some(row) = row.clone()
            && let Err(e) = keep_row(&session, wallet, row).await
        {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend's row was not kept early");
        }
        if let Some(row) = row
            && let Err(e) = record_dispatch_activity(&session, wallet, st_hash, row).await
        {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend's details were not staged early");
        }
        Some((session, st_hash))
    }

    /// [`ShieldedDispatch::dispatch`]'s checks and writes, after the early stage.
    async fn accept(&self, payload: ShieldedDispatchPayload) -> Result<(), DispatchRefused> {
        let (session, coordinator) = self.open()?;
        let subwallet = Self::account(payload.wallet_id, payload.account_index)?;
        if transition_hash(&payload.st_bytes) != payload.st_hash {
            return Err(refused("the transition's hash is not that of its bytes"));
        }
        if !super::shielded_release::bundle_matches(&payload) {
            return Err(refused(
                "the transition's bundle is not the anchor and the nullifiers it came with",
            ));
        }
        let kind = match payload.kind {
            ShieldedDispatchKind::TokenTransfer { .. }
                if payload.account_index != SHIELDED_ACCOUNT =>
            {
                return Err(refused("only the main account can transfer tokens"));
            }
            ShieldedDispatchKind::TokenTransfer { .. } | ShieldedDispatchKind::Transfer => {
                ArtifactKind::Transfer
            }
            ShieldedDispatchKind::Unshield => ArtifactKind::Unshield,
            ShieldedDispatchKind::Withdraw => ArtifactKind::Withdraw,
            ShieldedDispatchKind::IdentityTopUp { .. } => ArtifactKind::IdentityTopUp,
            ShieldedDispatchKind::IdentityCreate { .. } => ArtifactKind::IdentityCreate,
            ShieldedDispatchKind::PrivateDocumentCreate => {
                return Err(refused(
                    "a private document create is no spend of the engine's",
                ));
            }
            ShieldedDispatchKind::TokenPurchase { .. }
            | ShieldedDispatchKind::TokenUnshield { .. }
            | ShieldedDispatchKind::TokenBurn { .. } => {
                return Err(refused("no such token spend is the engine's"));
            }
        };
        if payload.account_index != SHIELDED_ACCOUNT
            && !matches!(
                kind,
                ArtifactKind::Transfer | ArtifactKind::Withdraw | ArtifactKind::Unshield
            )
        {
            return Err(refused("a tip account cannot fund an identity"));
        }
        let (notes, stored, activity) = {
            let store = coordinator.store().read().await;
            let notes: HashSet<[u8; 32]> = (store.get_all_notes(subwallet))
                .map_err(|e| refused(format!("the account's notes could not be read: {e}")))?
                .into_iter()
                .map(|n| n.nullifier)
                .collect();
            let stored = (store.pending_redrives(subwallet))
                .map_err(|e| refused(format!("the stored spends could not be read: {e}")))?
                .into_iter()
                .find(|r| r.activity_id == payload.activity_id);
            let activity = store
                .get_activity_by_entry_id(subwallet, &payload.activity_id)
                .map_err(|e| refused(format!("the spend's activity could not be read: {e}")))?;
            (notes, stored, activity)
        };
        let selected: BTreeSet<[u8; 32]> = (payload.selected_notes.iter())
            .map(|n| n.nullifier)
            .collect();
        if selected.is_empty() || selected.len() != payload.selected_notes.len() {
            return Err(refused("the spend names no notes, or one twice"));
        }
        if !selected.iter().all(|n| notes.contains(n)) {
            return Err(refused("the spend takes a note the account does not hold"));
        }
        // A note a drained fork disposition holds may still be spent by the
        // fork's transition: never selected, whatever the store's holds say.
        let drained = (session.leases)
            .shielded_drained_holds(WalletId(payload.wallet_id))
            .await
            .map_err(|e| refused(format!("the drained holds could not be read: {e}")))?;
        if (drained.iter()).any(|(a, n)| *a == payload.account_index && selected.contains(n)) {
            return Err(refused(
                "the spend takes a note a drained fork disposition holds",
            ));
        }
        let dispatched = session
            .leases
            .shielded_dispatch_holds(WalletId(payload.wallet_id))
            .await
            .map_err(|e| refused(format!("the dispatched holds could not be read: {e}")))?;
        if dispatched.values().any(|held| !held.is_disjoint(&selected)) {
            return Err(refused(
                "the spend takes a note held by an earlier dispatch",
            ));
        }
        let stored =
            stored.ok_or_else(|| refused("the library stored no spend for the activity"))?;
        let reserved: BTreeSet<[u8; 32]> = stored.nullifiers.iter().copied().collect();
        if reserved != selected
            || reserved.len() != stored.nullifiers.len()
            || transition_hash(&stored.st_bytes) != payload.st_hash
        {
            return Err(refused(
                "the spend is not the one the library stored for the activity",
            ));
        }
        let wallet = WalletId(payload.wallet_id);
        if undecided_import_note(&session, &coordinator, wallet, subwallet, &selected).await? {
            return Err(refused(
                "the spend takes a note of an imported spend whose outcome is not recorded yet",
            ));
        }
        // Chain order for a release after a refusal (#444): the anchor
        // proved recorded, at a height kept for the spend, before anything
        // of it is written or sent.
        super::shielded_release::anchor_recorded_at_dispatch(&session, &payload)
            .await
            .map_err(refused)?;
        let from_shielded = match payload.kind {
            ShieldedDispatchKind::Unshield => Some(unshield_record(&session, &payload)?),
            _ => None,
        };
        // A Shielded-funded registration's row names the identity its
        // create makes before the artifact exists (C-funding F11).
        let created = (super::registration_shielded::accept_create(&session, &payload).await)
            .map_err(refused)?;
        let artifact = NewShieldedArtifact {
            source_account: payload.account_index,
            activity: payload.activity_id,
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some(payload.st_hash),
            kind: Some(kind),
            anchor: Some(payload.anchor),
            identity_id: match payload.kind {
                ShieldedDispatchKind::IdentityTopUp { identity_id }
                | ShieldedDispatchKind::IdentityCreate { identity_id } => Some(identity_id),
                _ => None,
            },
            selected: selected.into_iter().collect(),
            published: payload.published_nullifiers,
        };
        // A contact payout's row names the transition before its artifact
        // exists (C-funding P6).
        let named = (session
            .accept_payout_spend(wallet, &payload.kind, payload.st_hash)
            .await)
            .map_err(refused)?;
        if let Some(why) = session.platform.hook_fence.refusal() {
            return Err(refused(why));
        }
        // Written before the artifact, so no artifact (and no send, which
        // needs one) is without its record. A record that cannot be written
        // refuses the send.
        let record = match from_shielded {
            Some(record) => {
                let id = record.id();
                (super::platform_moves::stage_from_shielded(&session, wallet, record).await)
                    .map_err(|e| {
                        refused(format!("the FromShielded record was not written: {e}"))
                    })?;
                Some(id)
            }
            None => None,
        };
        // A move made for a gift card payment names it before the artifact,
        // so no such move is sent that a restart could not match (#2688).
        if matches!(payload.kind, ShieldedDispatchKind::Withdraw) {
            (incoming::note_purchase(&session, wallet, payload.activity_id).await)
                .map_err(|e| refused(format!("the move's purchase was not written: {e}")))?;
        }
        // Its Activity row too, which the library saved before it asked:
        // nothing is sent that a restart cannot show.
        if let Some(activity) = activity {
            record_dispatch_activity(&session, wallet, payload.st_hash, activity.clone())
                .await
                .map_err(refused)?;
            (keep_row(&session, wallet, activity).await)
                .map_err(|e| refused(format!("the spend's Activity row was not kept: {e}")))?;
        }
        // Before the artifact, so no payment of an invoice leaves without its
        // binding.
        if kind == ArtifactKind::Transfer {
            (super::shielded_invoice::bind(&session, wallet, payload.st_hash).await)
                .map_err(refused)?;
        }
        if matches!(payload.kind, ShieldedDispatchKind::Transfer) {
            keep_payee(&session, wallet, payload.activity_id).await;
        }
        match (session.leases.record_shielded_artifact(wallet, artifact)).await {
            Ok(true) => {}
            Ok(false) => return Err(refused("the activity already has an artifact")),
            Err(e) => return Err(refused(format!("the artifact was not written: {e}"))),
        }
        // The start mark goes once the artifact stands, before anything
        // records the spend as leaving: while it stands, the spend was never
        // let go of ([`super::shielded_unsent`]).
        if let Err(e) =
            super::shielded_unsent::clear_started(&session, wallet, payload.st_hash).await
        {
            self.refuse_written(&session, wallet, payload.st_hash).await;
            return Err(refused(format!(
                "the spend's start mark was not removed: {e}"
            )));
        }
        let accepted = async {
            // A contact payout's dispatch is recorded beside its row before the
            // library may send it (C-funding P6); refused unsent if not.
            (session.confirm_payout_dispatch(wallet, named, payload.st_hash))
                .await
                .map_err(refused)?;
            (super::registration_shielded::confirm_create(
                &session,
                wallet,
                created,
                payload.st_hash,
            ))
            .await
            .map_err(refused)?;
            // Armed here, after the artifact and before the send: the one moment
            // the transition can leave (C-routes C1-9). Not armed, the send is
            // refused; a re-send is admitted only once armed (`admit`).
            if let Some(id) = record {
                let armed = (super::platform_moves::arm_from_shielded(
                    &session,
                    wallet,
                    (payload.activity_id, payload.st_hash),
                )
                .await)
                    .map_err(|e| refused(format!("the FromShielded record was not armed: {e}")))?;
                if !armed {
                    return Err(refused(
                        "the FromShielded record was not armed: it is gone or settled",
                    ));
                }
                if let Some(intent) = (session.platform.unshield_intents.lock())
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_mut(&wallet)
                {
                    intent.record = Some(id);
                }
            }
            // Last of all: nothing is waited for between its answer and the send.
            if kind == ArtifactKind::Withdraw {
                (super::payment_sync::hand_over(&session, wallet).await).map_err(refused)?;
            }
            Ok(())
        }
        .await;
        if accepted.is_err() {
            self.refuse_written(&session, wallet, payload.st_hash).await;
        }
        accepted
    }
}

/// An activity in [`super::runtime`]'s `shielded_dispatching` while this
/// lives.
struct Answering {
    session: Arc<NetworkSession>,
    activity: [u8; 32],
}

impl Answering {
    fn new(session: Arc<NetworkSession>, activity: [u8; 32]) -> Self {
        (session.platform.shielded_dispatching.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .insert(activity);
        Self { session, activity }
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        (self.session.platform.shielded_dispatching.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.activity);
    }
}

/// Runs `body` on the engine runtime with the wallet's [`PwShielded`].
pub(crate) async fn on_pool<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let gates = PoolGates {
        signing: false,
        keyset: false,
        asks: false,
    };
    run_on_pool(session, wallet_id, gates, body).await
}

/// [`on_pool`] for a quote of a move into the pool (a shield), a tip address,
/// Max or an unshield to Platform: `platform.unavailable` while the library cannot spend from the key set
/// ([`session_keyset_spends`]), after the wallet's check and before the
/// coordinator opens, so the refusal waits for no pass.
pub(crate) async fn on_pool_keyset<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let gates = PoolGates {
        signing: false,
        keyset: true,
        asks: false,
    };
    run_on_pool(session, wallet_id, gates, body).await
}

/// [`on_pool_keyset`] for a quote the user waits on that reads the notes (a
/// send, an unshield, a move, a token transfer, a contact payout): it takes
/// a background pass's turn as a spend does ([`SpendWaits`]), as a pass holds
/// the note store through its scan. Not at once for Max, nor for the reads the
/// renderer refetches on every Shielded event (a pass's first batch sends
/// one): they would stop the passes that event came from. Those end only a
/// scan that has stalled ([`past_a_stalled_scan`]).
pub(crate) async fn on_pool_notes<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let gates = PoolGates {
        signing: false,
        keyset: true,
        asks: true,
    };
    run_on_pool(session, wallet_id, gates, body).await
}

/// [`on_pool`] for a call that signs (a send, an unshield, a shield or its
/// "Check again"), admitted under the session's
/// [`close_preflight`](super::runtime::PlatformRuntime::close_preflight):
/// it waits out an in-app close's check, and finds the session closed if
/// that close went ahead (E1 r2 R2-3). While it runs, that close is
/// refused.
pub(crate) async fn on_pool_signing<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let gates = PoolGates {
        signing: true,
        keyset: false,
        asks: false,
    };
    run_on_pool(session, wallet_id, gates, body).await
}

/// [`on_pool_signing`] for a spend or a move into the pool, refused as
/// [`on_pool_keyset`] refuses.
pub(crate) async fn on_pool_signing_keyset<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let gates = PoolGates {
        signing: true,
        keyset: true,
        asks: false,
    };
    run_on_pool(session, wallet_id, gates, body).await
}

/// What [`run_on_pool`] admits a call under: `signing`, the session's
/// close preflight; `keyset`, the spends-off refusal before the open;
/// `asks`, a background pass's turn ([`SpendWaits`]).
#[derive(Clone, Copy)]
struct PoolGates {
    signing: bool,
    keyset: bool,
    asks: bool,
}

async fn run_on_pool<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    PoolGates {
        signing,
        keyset,
        asks,
    }: PoolGates,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwShielded) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let session = Arc::clone(session);
    let rt = session.rt.clone();
    rt.spawn(move_progress::inherit(async move {
        if signing {
            session.refuse_platform_funds(wallet_id)?;
        }
        // Before the session's gate: a close holding it to write waits for
        // the calls that entered, never for this one.
        let _admitted = session
            .signing_preflight(signing)
            .await
            .map_err(PlatformError::from)?;
        let _op = session.enter().await.map_err(PlatformError::from)?;
        session
            .require_wallet(&wallet_id)
            .map_err(PlatformError::from)?;
        drain_verdict(&session).map_err(|reason| ShieldedError::StoreClosed { reason })?;
        if keyset {
            session_keyset_closed(&session)?;
        }
        let work = async {
            let lib = PwShielded::open(&session, wallet_id).await?;
            body(Arc::clone(&session), lib).await
        };
        if asks {
            let _asks = SpendWaits::enter(&session);
            return work.await;
        }
        past_a_stalled_scan(&session, work).await
    }))
    .await
    .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
}

/// Runs a call that waits out a pass's scan as long as the scan gets on, and
/// ends one that has read nothing for [`SCAN_STALLS`]: a node that does not
/// answer, or a quorum SPV has not verified, holds the note store for minutes.
/// Ended is that one scan, once for all the calls that wait for it. It keeps
/// none of the notes it read, which the next scan reads again, so that one runs
/// to its end, whether it succeeds or fails and whatever waits for it
/// ([`PassPreempt::cut_for_a_read`], kept with the session: a lock or a return
/// to the app changes nothing about it).
async fn past_a_stalled_scan<F: Future>(session: &NetworkSession, call: F) -> F::Output {
    let mut call = std::pin::pin!(call);
    loop {
        let looks = scan_stalls_at(session)
            .unwrap_or_else(|| tokio::time::Instant::now() + session.platform.scan_stalls());
        tokio::select! {
            biased;
            out = &mut call => return out,
            () = tokio::time::sleep_until(looks) => end_a_stalled_scan(session),
        }
    }
}

/// Tests: makes [`keyset_spends`] answer `on` in `session`, whatever this
/// build answers ([`session_keyset_spends`]).
#[cfg(test)]
pub(crate) fn force_keyset_spends(session: &NetworkSession, on: bool) {
    *(session.platform.keyset_spends.lock()).unwrap_or_else(PoisonError::into_inner) = Some(on);
}

/// The activities whose notes the library holds for a spend it keeps no
/// record of, so with no proof of either outcome and nothing to re-send.
fn held_without_record<S: ShieldedStore>(
    store: &S,
    subwallet: SubwalletId,
) -> Result<HashSet<[u8; 32]>, S::Error> {
    let recorded: HashSet<[u8; 32]> = (store.pending_redrives(subwallet)?.into_iter())
        .map(|r| r.activity_id)
        .collect();
    Ok((store.stale_pending_spends(subwallet)?.into_iter())
        .filter_map(|(_, _, activity, _)| activity)
        .filter(|a| !recorded.contains(a))
        .collect())
}

/// [`on_pool`] without the pool: `body` gets the wallet's Platform handle
/// and never the coordinator, whose open reads the note store a pass holds
/// (a first scan holds it to the end).
pub(crate) async fn on_wallet<T, F, Fut>(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    body: F,
) -> Result<T, ShieldedError>
where
    T: Send + 'static,
    F: FnOnce(Arc<NetworkSession>, PwLib) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, ShieldedError>> + Send + 'static,
{
    let session = Arc::clone(session);
    let rt = session.rt.clone();
    rt.spawn(async move {
        let _admitted = session
            .signing_preflight(false)
            .await
            .map_err(PlatformError::from)?;
        let _op = session.enter().await.map_err(PlatformError::from)?;
        session
            .require_wallet(&wallet_id)
            .map_err(PlatformError::from)?;
        let (_, pw) = PwLib::open(&session, wallet_id).await?;
        body(Arc::clone(&session), pw).await
    })
    .await
    .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
}

/// The network takes shielded transitions and the session runs Platform,
/// whose loops run the passes.
fn pool_active(pw: &PwLib) -> bool {
    pw.session.platform.enabled() && pw.sdk.protocol_version_number() >= SHIELDED_ACTIVATION_VERSION
}

/// Why an unbound account cannot bind now, read with no prompt and no
/// derivation: a wallet without a seed is watch-only whatever the vault's
/// state; a seed behind a lock needs the unlock. `None`: a bind may succeed.
pub(crate) fn unbindable(vault: &dw_vault::Vault, wallet: WalletId) -> Option<ShieldedAccount> {
    if !vault.has_wallet_secret(&wallet.0) {
        return Some(ShieldedAccount::WatchOnly);
    }
    match vault.lock_state() {
        dw_vault::LockState::Locked => Some(ShieldedAccount::Locked),
        dw_vault::LockState::UnlockedMixingOnly => Some(ShieldedAccount::MixingOnly),
        _ => None,
    }
}

/// [`ShieldedSyncInfo`]: the account from the wallet's bound keys or
/// [`unbindable`], the pass from the session hub.
pub(crate) async fn sync_info(pw: &PwLib) -> ShieldedSyncInfo {
    let session = &pw.session;
    let mut info = ShieldedSyncInfo {
        active: pool_active(pw),
        account: None,
        established: false,
        used: Some(false),
        looked_before: Some(false),
        syncing: false,
        scan: None,
        last_pass_failed: false,
        last_pass_failure_reason: None,
        spends_available: keyset_spends(pw),
    };
    if !info.active {
        return info;
    }
    let bound = pw.wallet.is_shielded_bound().await;
    info.account = Some(if bound {
        ShieldedAccount::Bound
    } else {
        unbindable(&session.vault, pw.wallet_id).unwrap_or(ShieldedAccount::Binding)
    });
    let hub = &session.hub;
    info.established = bound && hub.shielded_established(pw.wallet_id);
    (info.looked_before, info.used) = looked_and_used(session, pw.wallet_id, async {}).await;
    let pass_runs = session
        .manager()
        .is_ok_and(|m| m.shielded_sync().is_syncing());
    info.syncing = pass_runs || session.platform.shielded_sync_due();
    // Progress is the running pass's own: a refresh ask alone shows none.
    info.scan = hub.shielded_scan().filter(|_| pass_runs);
    info.last_pass_failed = hub.shielded_pass_failed(pw.wallet_id);
    info.last_pass_failure_reason = hub
        .shielded_pass_failure_reason(pw.wallet_id)
        .map(str::to_owned);
    info
}

/// `looked_before` and `used` of [`ShieldedSyncInfo`], in that order: a pass
/// marks that it scanned all together with what it found, so one that ends
/// `between` the two reads never looks like one that found nothing.
pub(super) async fn looked_and_used(
    session: &NetworkSession,
    wallet: WalletId,
    between: impl Future<Output = ()>,
) -> (Option<bool>, Option<bool>) {
    let looked = looked_before(session, wallet).await;
    between.await;
    (looked, used(session, wallet).await)
}

/// [`ShieldedSyncInfo::looked_before`]: the mark [`observe_rest`] leaves as a
/// pass that went through ends.
async fn looked_before(session: &NetworkSession, wallet: WalletId) -> Option<bool> {
    (session.appdb_op(move |db| had_first_scan(db, wallet)).await)
        .inspect_err(|error| tracing::warn!(%wallet, %error, "the mark of the first shielded scan could not be read"))
        .ok()
}

/// [`ShieldedSyncInfo::used`]: a kept row, a note a pass found, or a
/// dispatched spend whose row no read of the history has kept yet.
async fn used(session: &NetworkSession, wallet: WalletId) -> Option<bool> {
    if session.hub.shielded_unmarked(wallet) {
        return Some(true);
    }
    let recorded = move |db: &dw_appdb::AppDb| {
        Ok::<_, dw_appdb::AppDbError>(
            super::shielded_kept::any(db, wallet)? || had_notes(db, wallet)?,
        )
    };
    let kept = session.appdb_op(recorded).await;
    match kept {
        Ok(true) => return Some(true),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(%wallet, %error, "the kept shielded rows could not be read");
            return None;
        }
    }
    let spends = super::shielded_kept::artifacts(session, &wallet.to_string()).await?;
    let sent = |a: &dw_appdb::dispatch::ShieldedArtifact| {
        !matches!(
            a.status,
            ArtifactStatus::NotExecuted | ArtifactStatus::Archived
        )
    };
    Some(spends.iter().any(sent))
}

/// Whether this build spends from the pool's key set on `network`.
/// Mainnet and testnet use the reviewed pool implementation. Devnet and
/// regtest remain disabled in shipped builds.
pub(crate) fn release_keyset_spends(network: Network) -> bool {
    matches!(network, Network::Mainnet | Network::Testnet)
}

/// [`session_keyset_spends`] for the wallet's Platform handle: the
/// library's answer for [`ShieldedLib::keyset_spends`],
/// [`ShieldedSyncInfo`] and the receive address
/// (`DashPay::shielded_receive_address`).
pub(crate) fn keyset_spends(pw: &PwLib) -> bool {
    session_keyset_spends(&pw.session)
}

/// The one switch for spends from the pool's key set. Every reading goes
/// through it, including the refusals [`on_pool_keyset`] makes before any
/// pool opens. A shipped build answers [`release_keyset_spends`] for the
/// session's network: on for mainnet and testnet. A test's session answers on
/// unless it turns them off ([`force_keyset_spends`], `keyset_spends_off`).
pub(crate) fn session_keyset_spends(session: &NetworkSession) -> bool {
    if let Some(override_on) =
        session.experimental_override(crate::ExperimentalFeature::ShieldedSpends)
    {
        return override_on;
    }
    #[cfg(test)]
    {
        if (session.keyset_spends_off).load(Ordering::SeqCst) {
            return false;
        }
        let forced =
            *(session.platform.keyset_spends.lock()).unwrap_or_else(PoisonError::into_inner);
        forced.unwrap_or(true)
    }
    #[cfg(not(test))]
    {
        release_keyset_spends(session.vault.network())
    }
}

/// Whether the 43 bytes `raw` are a Shielded address of the wallet: its
/// account's or the tip account's of one of `identities` (wallet indices), at
/// any diversifier. `None` while the vault does not give the viewing keys.
pub(super) async fn owns_shielded_address(
    session: &NetworkSession,
    wallet: WalletId,
    identities: &[u32],
    raw: Vec<u8>,
) -> Result<Option<bool>, PlatformError> {
    let internal = |detail: String| PlatformError::Internal { detail };
    let Ok(raw) = <[u8; 43]>::try_from(raw) else {
        return Ok(Some(false));
    };
    let address = OrchardAddress::from_raw_bytes(&raw).map_err(|e| internal(e.to_string()))?;
    let mut accounts = vec![SHIELDED_ACCOUNT];
    accounts.extend(
        (identities.iter())
            .filter_map(|i| platform_wallet::shielded_identity_account_index(*i).ok()),
    );
    let vault = session.vault.clone();
    let keys =
        tokio::task::spawn_blocking(move || vault.shielded_viewing_keys(&wallet.0, &accounts))
            .await
            .map_err(|e| internal(e.to_string()))?;
    let keys = match keys {
        Ok(keys) => keys,
        Err(e) => return vault_blocked(e).map(|_| None),
    };
    for (_, fvk) in keys {
        let account = platform_wallet::wallet::shielded::AccountViewingKeys::from_fvk_bytes(&fvk)
            .map_err(|e| internal(e.to_string()))?;
        if (account.incoming_viewing_key)
            .diversifier_index(address.inner())
            .is_some()
        {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// [`keyset_closed`] from the session alone: `platform.unavailable` while
/// the library cannot spend from the key set.
pub(crate) fn session_keyset_closed(session: &NetworkSession) -> Result<(), ShieldedError> {
    if session_keyset_spends(session) {
        Ok(())
    } else {
        Err(PlatformError::Unavailable.into())
    }
}

/// The address of an account whose key is bound, read from the wallet's
/// keys alone; `None` when not bound, or the pool not active, for the
/// pool's path to answer.
pub(crate) async fn bound_address(pw: &PwLib) -> Option<ShieldedAddress> {
    if !pool_active(pw) {
        return None;
    }
    let raw = pw.wallet.shielded_default_address(SHIELDED_ACCOUNT).await?;
    shown_address(pw, &raw).ok()
}

/// A fresh address of the bound account, at a random diversifier.
pub(crate) async fn new_address(pw: &PwLib) -> Result<ShieldedAddress, ShieldedError> {
    let raw = (pw.wallet.shielded_fresh_address(SHIELDED_ACCOUNT).await)
        .map_err(PlatformError::from)?
        .ok_or_else(|| ShieldedError::not_synced(Wait::Account))?;
    shown_address(pw, &raw)
}

fn shown_address(pw: &PwLib, raw: &[u8; 43]) -> Result<ShieldedAddress, ShieldedError> {
    let address = OrchardAddress::from_raw_bytes(raw).map_err(|e| PlatformError::Internal {
        detail: e.to_string(),
    })?;
    Ok(ShieldedAddress {
        address: address.to_bech32m_string(pw.session.vault.network()),
        account: SHIELDED_ACCOUNT,
    })
}

/// What a first bind the vault refused says: an unlock, a full unlock, or
/// (watch-only) nothing; any other vault error is the call's.
pub(crate) fn vault_blocked(e: VaultError) -> Result<ShieldedAccount, PlatformError> {
    match e {
        VaultError::Locked => Ok(ShieldedAccount::Locked),
        VaultError::MixingOnly => Ok(ShieldedAccount::MixingOnly),
        VaultError::NoSecret => Ok(ShieldedAccount::WatchOnly),
        e => Err(e.into()),
    }
}

fn store_error(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Internal {
        detail: format!("shielded store: {e}"),
    }
}

impl ShieldedLib for PwShielded {
    fn network(&self) -> Network {
        self.pw.session.vault.network()
    }

    fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        self.pw.session.feature_enabled(feature)
    }

    fn platform_enabled(&self) -> bool {
        self.pw.session.platform.enabled()
    }

    fn protocol_version(&self) -> u32 {
        self.pw.sdk.protocol_version_number()
    }

    async fn refresh_protocol_version(&self) -> u32 {
        (self.pw.session.refresh_protocol_version().await)
            .unwrap_or_else(|_| self.protocol_version())
    }

    async fn asked_protocol_version(&self) -> Result<u32, PlatformError> {
        self.pw.session.asked_protocol_version().await
    }

    async fn bind(&self) -> Result<ShieldedAccount, PlatformError> {
        let wallet = &self.pw.wallet;
        let accounts = [SHIELDED_ACCOUNT];
        if wallet.is_shielded_bound().await {
            if let Err(e) = self.bind_new_tip_accounts(false).await {
                log_tip_bind_error(&self.pw.session, self.pw.wallet_id, &e);
            }
            self.hold_drained().await?;
            return Ok(ShieldedAccount::Bound);
        }
        // A bind adds the wallet to the coordinator's passes: never while
        // one is in flight (R1-3, `PlatformRuntime::shielded_passes`). A
        // read waits for it a little, then answers "not bound yet", so a
        // wallet that cannot bind (watch-only, the vault locked) does not
        // hold its status behind every pass.
        let passes = self.pw.session.platform.shielded_passes.write();
        let Ok(_passes) = tokio::time::timeout(BIND_PASS_WAIT, passes).await else {
            // Held back by a pass: what the user can act on still shows.
            return Ok(unbindable(&self.pw.session.vault, self.pw.wallet_id)
                .unwrap_or(ShieldedAccount::Binding));
        };
        if (wallet.bind_shielded_from_persisted(&accounts, &self.coordinator)).await? {
            self.hold_drained().await?;
            return Ok(ShieldedAccount::Bound);
        }
        if !self
            .pw
            .session
            .vault
            .has_wallet_secret(&self.pw.wallet_id.0)
        {
            // No seed to derive from, whatever the vault's state.
            return Ok(ShieldedAccount::WatchOnly);
        }
        // First bind: account 0's viewing key, and each identity's tip
        // account's, which the library's seedless bind also requires.
        let mut keys = vec![SHIELDED_ACCOUNT];
        keys.extend(self.tip_accounts().await);
        if let Some(held) = self.persist_viewing_keys(keys).await? {
            return Ok(held);
        }
        let bound = (wallet.bind_shielded_from_persisted(&accounts, &self.coordinator)).await?;
        if !bound {
            return Ok(ShieldedAccount::Binding);
        }
        self.hold_drained().await?;
        Ok(ShieldedAccount::Bound)
    }

    async fn address(&self) -> Option<[u8; 43]> {
        self.pw.wallet.shielded_default_address(self.account).await
    }

    async fn owns_address(&self, address: [u8; 43]) -> Option<bool> {
        let wallet = &self.pw.wallet;
        if wallet
            .is_own_shielded_address(SHIELDED_ACCOUNT, &address)
            .await?
        {
            return Some(true);
        }
        for account in wallet.shielded_default_addresses().await.into_keys() {
            if account != SHIELDED_ACCOUNT
                && wallet.is_own_shielded_address(account, &address).await?
            {
                return Some(true);
            }
        }
        Some(false)
    }

    async fn accounts(&self) -> Vec<u32> {
        let mut accounts = vec![SHIELDED_ACCOUNT];
        accounts.extend(
            self.pw
                .wallet
                .shielded_default_addresses()
                .await
                .into_keys()
                .filter(|account| is_shielded_identity_account(*account)),
        );
        accounts
    }

    async fn ledger(&self) -> Result<Option<Ledger>, PlatformError> {
        let state = (self.coordinator)
            .local_balance_snapshot(self.pw.wallet_id.0)
            .await?;
        let ledger = match state {
            // At the pin the wallet's store keeps the viewing key only, not
            // the notes (rs-platform-wallet-storage), so a restore leaves
            // the account empty and "Ready": established once a pass has
            // scanned it this session.
            ShieldedLocalBalanceState::Ready(snapshot) => {
                let Some(mut index) = snapshot
                    .accounts
                    .get(&SHIELDED_ACCOUNT)
                    .and_then(|a| a.last_scanned_index)
                else {
                    return Ok(None);
                };
                let mut spendable = 0u64;
                for (account, notes) in self.spend_sources().await? {
                    let Some(balance) = snapshot.accounts.get(&account) else {
                        continue;
                    };
                    let Some(scanned) = balance.last_scanned_index else {
                        continue;
                    };
                    index = index.min(scanned);
                    let selectable = notes.iter().map(|n| n.value).sum::<u64>();
                    spendable = spendable
                        .checked_add(balance.spendable_credits.min(selectable))
                        .ok_or_else(|| store_error("shielded balance overflow"))?;
                }
                Some(Ledger {
                    spendable,
                    synced_index: Some(index),
                })
            }
            _ => None,
        };
        Ok(ledger)
    }

    async fn unspent(&self) -> Result<Vec<ShieldedNote>, PlatformError> {
        Ok(self
            .spend_sources()
            .await?
            .remove(&SHIELDED_ACCOUNT)
            .unwrap_or_default())
    }

    async fn spend_sources(&self) -> Result<BTreeMap<u32, Vec<ShieldedNote>>, PlatformError> {
        let mut sources = BTreeMap::new();
        let store = self.coordinator.store().read().await;
        for account in self.accounts().await {
            let subwallet = SubwalletId::new(self.pw.wallet_id.0, account);
            if account == SHIELDED_ACCOUNT
                || store
                    .last_synced_note_index(subwallet)
                    .map_err(store_error)?
                    > 0
            {
                sources.insert(
                    account,
                    store.get_unspent_notes(subwallet).map_err(store_error)?,
                );
            }
        }
        drop(store);
        let blocked = self
            .pw
            .session
            .leases
            .shielded_dispatch_holds(self.pw.wallet_id)
            .await
            .map_err(store_error)?;
        for notes in sources.values_mut() {
            notes.retain(|n| !blocked.values().any(|held| held.contains(&n.nullifier)));
        }
        Ok(sources)
    }

    async fn activity(
        &self,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<ShieldedActivityEntry>, PlatformError> {
        let store = self.coordinator.store().read().await;
        let mut rows = Vec::new();
        for account in self.wallet_accounts().await {
            rows.extend(
                store
                    .get_activity(account, 0, offset.saturating_add(limit) as usize)
                    .map_err(store_error)?,
            );
        }
        sort_activity_for_display(&mut rows);
        Ok(rows
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect())
    }

    fn scanned_until(&self) -> u64 {
        (self.pw.session.platform.shielded_scan_began).load(Ordering::Acquire)
    }

    fn note_missed(&self, rows: Vec<[u8; 32]>) {
        let platform = &self.pw.session.platform;
        let at = platform.shielded_proved_at.load(Ordering::Acquire);
        if at > 0 {
            let mut missed = super::runtime::guard(&platform.shielded_missed);
            for id in rows {
                missed.entry((self.pw.wallet_id, id)).or_insert(at);
            }
        }
    }

    fn missed(&self) -> HashMap<[u8; 32], u64> {
        let missed = super::runtime::guard(&self.pw.session.platform.shielded_missed);
        (missed.iter())
            .filter(|((wallet, _), _)| *wallet == self.pw.wallet_id)
            .map(|((_, id), at)| (*id, *at))
            .collect()
    }

    async fn kept_rows(&self) -> KeptRows {
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        let mut kept = KeptRows::default();
        match self
            .on_appdb(move |db| super::shielded_kept::read(db, &vault, wallet))
            .await
        {
            Ok(rows) => kept.rows = rows,
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the kept shielded rows could not be read");
                kept.unread = true;
            }
        }
        if kept.rows.iter().any(|k| k.status == Status::Pending) {
            match self.pw.session.leases.shielded_artifacts(wallet).await {
                Ok(artifacts) => kept.executed = super::shielded_kept::executed(&artifacts),
                Err(_) => kept.unread = true,
            }
        }
        kept
    }

    async fn keep_rows(&self, rows: Vec<ShieldedActivityEntry>) {
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        if let Err(e) = self
            .on_appdb(move |db| super::shielded_kept::write(db, &vault, wallet, &rows))
            .await
        {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded rows were not kept");
        }
    }

    async fn core_legs(&self) -> CoreLegs {
        use dashcore::blockdata::transaction::special_transaction::{
            TransactionPayload, TransactionType,
        };
        // Every lock the wallet funded, not only the tracked ones: the
        // library stops tracking a lock its shield consumed.
        let mut legs = (self.pw.session.hub.history).read(&self.pw.wallet_id, |txs| {
            let timed = || {
                (txs.iter())
                    .filter_map(|(txid, e)| Some((*txid, e, crate::history::timestamp_of(e)?)))
            };
            let shields = timed()
                .filter_map(|(txid, e, at)| match &e.tx.special_transaction_payload {
                    Some(TransactionPayload::AssetLockPayloadType(p)) => {
                        Some(lock_leg(txid, at, &p.credit_outputs))
                    }
                    _ => None,
                })
                .collect();
            let unlocks = timed()
                .filter(|(_, e, _)| matches!(e.tx.tx_type(), TransactionType::AssetUnlock))
                .flat_map(|(txid, e, at)| {
                    (e.tx.output.iter()).map(move |o| CoreLeg {
                        txid,
                        credits: o.value.saturating_mul(CREDITS_PER_DUFF),
                        at,
                        script: o.script_pubkey.to_bytes(),
                    })
                })
                .collect();
            CoreLegs { shields, unlocks }
        });
        legs.shields.sort_by_key(|l| l.txid);
        legs.unlocks
            .sort_by(|a, b| (a.txid, &a.script).cmp(&(b.txid, &b.script)));
        legs
    }

    async fn paying_locks(&self) -> Vec<CoreLeg> {
        let wallet = self.pw.wallet_id;
        let funding = {
            let wm = self.manager.wallet_manager_arc();
            let wm = wm.read().await;
            let Some(info) = wm.get_wallet_info(&wallet.0) else {
                return Vec::new();
            };
            crate::history_ops::funding_scripts(info)
        };
        let leases = &self.pw.session.leases;
        let mut own: HashSet<Txid> = match (
            leases.shield_lock_txids(wallet),
            leases.shield_payment_txids(wallet),
        ) {
            (Some(locks), Some(payments)) => locks.difference(&payments).copied().collect(),
            _ => HashSet::new(),
        };
        let marks = self
            .on_appdb(move |db| {
                let scope = format!("shield-dispatch:{wallet}");
                let own = (db.settings_with_prefix(&scope, "own:")?.into_iter())
                    .filter(|(_, value)| value == "1");
                let remainders = db.settings_with_prefix(&scope, "remainder:")?;
                Ok((own.chain(remainders))
                    .filter_map(|(key, _)| key.split_once(':')?.1.parse::<Txid>().ok())
                    .collect::<Vec<_>>())
            })
            .await;
        match marks {
            Ok(marks) => own.extend(marks),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the shield dispatch marks could not be read");
                return Vec::new();
            }
        }
        (self.pw.session.hub.history).read(&wallet, |txs| {
            super::shielded_restored::paying_locks(txs, &funding, &own)
        })
    }

    async fn sync_now(&self) -> PassOutcome {
        self.scan(PassTrigger::Forced).await
    }

    async fn sync_within(&self, limit: std::time::Duration) -> PassOutcome {
        let wallet = self.pw.wallet_id;
        let scanned = async {
            loop {
                let (session, manager) = (Arc::clone(&self.pw.session), Arc::clone(&self.manager));
                // Its own task: a pass keeps what it read only by running to
                // its end. Left running, it still ends early for a spend.
                let run = (self.pw.session.rt).spawn(async move {
                    pass(&session, &manager, PassTrigger::Yielding, &|_| true).await
                });
                match run.await {
                    // Another pass had the turn, or a quote cut this one short.
                    Ok(PassRun::Ran(Some(summary))) if summary.is_empty() => {
                        tokio::time::sleep(SCAN_AGAIN).await;
                    }
                    Ok(run) => return pass_outcome(run, wallet),
                    Err(error) => {
                        tracing::warn!(%wallet, %error, "a pass over the pool ended without a result");
                        return PassOutcome::Stopped;
                    }
                }
            }
        };
        (tokio::time::timeout(limit, scanned).await).unwrap_or(PassOutcome::Stopped)
    }

    async fn sync_yielding(&self) -> PassOutcome {
        self.scan(PassTrigger::Yielding).await
    }

    fn refresh_later(&self) {
        self.pw.session.platform.refresh_shielded();
    }

    /// `last_sync_at`: the last pass's end, or a later skip's proof that
    /// the pool is unchanged ([`periodic_pass`]). `syncing` from a move's
    /// ask for a refresh on ([`Self::refresh_later`]), and after a scan that was
    /// cut short until one has ended by itself: what it holds may be old. That
    /// one's failure is `last_pass_failed`.
    fn sync_state(&self) -> SyncState {
        let sync = self.manager.shielded_sync();
        let platform = &self.pw.session.platform;
        let checked = (platform.shielded_checked_at).load(Ordering::Acquire);
        let pass_runs = sync.is_syncing();
        SyncState {
            syncing: pass_runs || platform.shielded_sync_due(),
            last_sync_at: (sync.last_sync_unix_seconds()).max((checked != 0).then_some(checked)),
            scan: self.pw.session.hub.shielded_scan().filter(|_| pass_runs),
            last_pass_failed: self.pw.session.hub.shielded_pass_failed(self.pw.wallet_id),
            last_pass_failure_reason: self
                .pw
                .session
                .hub
                .shielded_pass_failure_reason(self.pw.wallet_id),
        }
    }

    fn prover_ready(&self) -> bool {
        CachedOrchardProver::new().is_ready()
    }

    async fn token_fee(&self, payment: &TokenPayment) -> Result<u64, ShieldedError> {
        use platform_wallet::wallet::shielded::{
            TokenPoolSpendKind, operations::token_pool_spend_preview_for,
        };
        let pools = self
            .coordinator
            .token_pool_balances(self.pw.wallet_id.0)
            .await
            .map_err(spend_error)?;
        let pool = pools
            .iter()
            .find(|p| {
                p.account_index == SHIELDED_ACCOUNT
                    && p.watch.token_id == payment.token
                    && super::tokens::scanned(p)
            })
            .ok_or_else(|| ShieldedError::not_synced(Wait::Tree))?;
        if payment.amount > pool.balance {
            return Err(invalid("insufficient shielded token balance").into());
        }
        token_pool_spend_preview_for(
            &self.pw.sdk,
            self.coordinator.store(),
            self.subwallet(),
            payment.token,
            payment.position,
            TokenPoolSpendKind::ShieldedTransfer,
            payment.amount,
        )
        .await
        .map(|preview| preview.fee)
        .map_err(spend_error)
    }

    async fn transfer_token(
        &self,
        permit: &CallPermit,
        to: &OrchardAddress,
        payment: &TokenPayment,
    ) -> Result<(), SpendError> {
        self.require_main_account()?;
        let keys = permit.shielded_keys()?;
        self.pw
            .wallet
            .shielded_token_transfer_with_keyset(
                &self.coordinator,
                &keys,
                SHIELDED_ACCOUNT,
                &payment.contract,
                payment.position,
                to,
                payment.amount,
                &CachedOrchardProver::new(),
            )
            .await
            .map(drop)
            .map_err(|e| SpendError::Library(Box::new(e)))
    }

    /// The account's key set is derived in the vault from the wallet's seed
    /// for this one call (`OrchardKeySet::from_seed`), lent to the library,
    /// and dropped when the call returns; so for every spend.
    async fn transfer(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &OrchardAddress,
        credits: u64,
        memo: [u8; MEMO_BYTES],
    ) -> Result<(), SpendError> {
        let keys = permit.shielded_account_keys(account)?;
        (self.pw.wallet)
            .shielded_transfer_to_with_keyset(
                &self.coordinator,
                &keys,
                account,
                &to.to_raw_bytes(),
                credits,
                memo,
                &CachedOrchardProver::new(),
            )
            .await
            .map(drop)
            .map_err(|e| SpendError::Library(Box::new(e)))
    }

    async fn withdraw(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &Address,
        credits: u64,
    ) -> Result<(), SpendError> {
        let keys = permit.shielded_account_keys(account)?;
        (self.pw.wallet)
            .shielded_withdraw_to_with_keyset(
                &self.coordinator,
                &keys,
                account,
                &to.to_string(),
                credits,
                CORE_FEE_PER_BYTE,
                &CachedOrchardProver::new(),
            )
            .await
            .map(drop)
            .map_err(|e| SpendError::Library(Box::new(e)))
    }

    async fn receive_address(&self) -> Result<String, PlatformError> {
        let session = &self.pw.session;
        let issued = session
            .issue_address(self.pw.wallet_id, Some("Unshield".into()))
            .await?;
        Ok(issued.address)
    }

    async fn owns_core_address(&self, address: &Address) -> Result<bool, PlatformError> {
        let state = crate::wallet_read::info_of(&self.pw.wallet)
            .await
            .map_err(|e| PlatformError::Storage {
                detail: e.to_string(),
            })?;
        Ok(crate::coins::wallet_funds_address(
            &state.core_wallet,
            address,
        ))
    }

    async fn owns_platform_address(
        &self,
        address: &PlatformAddress,
    ) -> Result<bool, PlatformError> {
        Ok(super::platform_moves::pool(&self.pw.wallet)
            .await?
            .contains_key(address))
    }

    async fn activity_ids(&self) -> Result<HashSet<[u8; 32]>, PlatformError> {
        let accounts = self.wallet_accounts().await;
        let store = self.coordinator.store().read().await;
        let mut ids = HashSet::new();
        for subwallet in accounts {
            ids.extend(store.get_activity_ids(subwallet).map_err(store_error)?);
        }
        Ok(ids)
    }

    async fn unshield(
        &self,
        permit: &CallPermit,
        account: u32,
        to: &PlatformAddress,
        credits: u64,
    ) -> Result<(), SpendError> {
        let keys = permit.shielded_account_keys(account)?;
        (self.pw.wallet)
            .shielded_unshield_to_with_keyset(
                &self.coordinator,
                &keys,
                account,
                &to.to_bech32m_string(self.network()),
                credits,
                &CachedOrchardProver::new(),
            )
            .await
            .map(drop)
            .map_err(|e| SpendError::Library(Box::new(e)))
    }

    /// The one call of the library's pool-funded identity create in the
    /// engine (keep it the only one: the upstream port changes this body).
    async fn identity_create(
        &self,
        permit: &CallPermit,
        create: &ShieldedCreate,
    ) -> Result<(), SpendError> {
        use dpp::state_transition::public_key_in_creation::IdentityPublicKeyInCreation;
        self.require_main_account()?;
        let signer = permit.identity_signer(&[create.index])?;
        let public = (signer
            .derive_public_keys(create.index, &super::keys_policy::registration_specs()))
        .await
        .map_err(|e| match e {
            // As `shielded_keys` reads a locked vault: the row parks for
            // authority, not failed.
            crate::EngineError::Signer(dw_vault::SignerError::Locked) => {
                permit.signatures().note_locked();
                SpendError::Lease(LeaseError::Locked)
            }
            _ => SpendError::Lease(LeaseError::Vault("registration keys")),
        })?;
        let public_keys = (public.into_values())
            .map(|key| {
                let in_creation = IdentityPublicKeyInCreation::from(&key);
                (key, in_creation)
            })
            .collect();
        // Released last: a failure above ends the call with nothing released,
        // so its outcome is Cancelled, not MaybeSent.
        let keys = permit.shielded_keys()?;
        let prover = CachedOrchardProver::new();
        (self.pw.wallet)
            .shielded_identity_create_from_pool_with_keyset(
                &self.coordinator,
                &keys,
                SHIELDED_ACCOUNT,
                create.index,
                public_keys,
                create.denomination,
                create.fallback,
                &signer,
                &prover,
            )
            .await
            .map(drop)
            .map_err(|e| SpendError::Library(Box::new(e)))
    }

    async fn pool_notes(&self) -> Option<u64> {
        let cache = &self.pw.session.platform.pool_notes;
        let now = crate::events::unix_now();
        if let Some((notes, at)) = *super::runtime::guard(cache)
            && now.saturating_sub(at) < POOL_NOTES_FRESH_SECS
        {
            return Some(notes);
        }
        let sdk = self.manager.sdk_arc();
        // Its own task: verification can block its thread past any timer.
        let read = tokio::spawn(async move { notes_count(&sdk).await });
        let count = tokio::time::timeout(NOTES_COUNT_TIMEOUT, read)
            .await
            .ok()?
            .ok()??;
        Some(keep_pool_count(&self.pw.session, count).0)
    }

    async fn platform_pool(&self) -> Result<PlatformPool, PlatformError> {
        let wallet = &self.pw.wallet;
        let (receive, _) = super::platform_moves::next_receive(&self.pw.session, wallet).await?;
        let addresses = super::platform_moves::pool(wallet)
            .await?
            .into_keys()
            .collect();
        Ok(PlatformPool { receive, addresses })
    }

    fn own_locks(&self) -> Option<HashSet<Txid>> {
        (self.pw.session.leases).shield_lock_txids(self.pw.wallet_id)
    }

    async fn unknown_locks(&self) -> HashSet<Txid> {
        let mut out = (self.pw.session.platform.shield_unknown.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let wallet = self.pw.wallet_id;
        match self
            .on_appdb(move |db| read_unknown_shields(db, wallet))
            .await
        {
            Ok(stored) => out.extend(stored),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "could not read the shields of unknown consumption");
            }
        }
        out
    }

    async fn mark_unknown(&self, txid: Txid) {
        // In memory first: a failed write still shows it this session.
        (self.pw.session.platform.shield_unknown.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .insert(txid);
        let wallet = self.pw.wallet_id;
        if let Err(e) = self
            .on_appdb(move |db| mark_unknown_shield(db, wallet, txid))
            .await
        {
            tracing::warn!(%txid, error = %e, "could not record a shield of unknown consumption");
        }
    }

    async fn partly_used(&self) -> Result<HashSet<OutPoint>, PlatformError> {
        let (session, wallet) = (&self.pw.session, self.pw.wallet_id);
        let kind = super::unfinished_locks::LockKindId::Shielded;
        Ok(
            (super::unfinished_locks::remaining_of(session, wallet, kind).await?)
                .into_keys()
                .collect(),
        )
    }

    async fn recorded_settled(&self) -> Result<HashSet<Txid>, PlatformError> {
        let wallet = self.pw.wallet_id;
        (self.pw.session.leases.top_ups_settled(wallet).await).map_err(|e| {
            tracing::warn!(wallet_id = %wallet, error = %e, "could not read the settled shields");
            PlatformError::Unavailable
        })
    }

    async fn settle(&self, txid: Txid) -> Result<(), PlatformError> {
        let (leases, wallet) = (&self.pw.session.leases, self.pw.wallet_id);
        (leases
            .settle_top_up(wallet, txid, TopUpSettled::Applied)
            .await)
            .map_err(|e| {
                tracing::warn!(%txid, error = %e, "could not record a shield's lock settled");
                PlatformError::Unavailable
            })
    }

    async fn hooked(&self) -> bool {
        hooked(&self.pw.session, &self.coordinator)
    }

    fn keyset_spends(&self) -> bool {
        keyset_spends(&self.pw)
    }

    async fn rest_clock(&self) -> Result<RestClock, PlatformError> {
        let wallet = self.pw.wallet_id;
        self.on_appdb(move |db| read_rest_clock(db, wallet)).await
    }

    async fn record_rest(
        &self,
        seen: Vec<[u8; 32]>,
        at: (u64, u64),
        scanned: bool,
    ) -> Result<(), PlatformError> {
        let wallet = self.pw.wallet_id;
        (self.on_appdb(move |db| write_rest_clock(db, wallet, &seen, at, scanned))).await
    }

    async fn held_spends(&self) -> Result<HashSet<[u8; 32]>, PlatformError> {
        let accounts = self.wallet_accounts().await;
        let store = self.coordinator.store().read().await;
        let mut held = HashSet::new();
        for subwallet in accounts {
            held.extend(held_without_record(&*store, subwallet).map_err(store_error)?);
        }
        Ok(held)
    }

    /// Upstream keeps no outcome to acknowledge: the library lifts its own
    /// reservation of a spend's notes (refused before delivery, or its anchor
    /// proven pruned), so the engine frees nothing here.
    async fn ack_spend(&self, _: [u8; 32]) -> Result<bool, PlatformError> {
        Ok(false)
    }

    async fn holds(&self) -> Result<Vec<Hold>, PlatformError> {
        let mut held: BTreeMap<[u8; 32], Vec<[u8; 32]>> = BTreeMap::new();
        {
            let store = self.coordinator.store().read().await;
            for subwallet in self.wallet_accounts().await {
                let unrecorded = held_without_record(&*store, subwallet).map_err(store_error)?;
                for (nullifier, _, activity, _) in
                    (store.stale_pending_spends(subwallet)).map_err(store_error)?
                {
                    if let Some(activity) = activity.filter(|a| unrecorded.contains(a)) {
                        held.entry(activity).or_default().push(nullifier);
                    }
                }
            }
        }
        let mut holds = Vec::with_capacity(held.len());
        for (activity, nullifiers) in held {
            let artifact = (self.pw.session.leases)
                .shielded_artifact(self.pw.wallet_id, activity)
                .await;
            let transition = (artifact.ok().flatten())
                .and_then(|a| a.st_hash)
                .unwrap_or_default();
            holds.push(Hold {
                transition,
                activity,
                nullifiers,
            });
        }
        holds.extend(
            super::shielded_unsent::holds(&self.pw.session, &self.coordinator, self.pw.wallet_id)
                .await,
        );
        Ok(holds)
    }

    async fn all_notes(&self) -> Result<Vec<ShieldedNote>, PlatformError> {
        let accounts = self.wallet_accounts().await;
        let store = self.coordinator.store().read().await;
        let mut rows = Vec::new();
        for account in accounts {
            rows.extend(store.get_all_notes(account).map_err(store_error)?);
        }
        Ok(rows)
    }

    async fn main_notes(&self) -> Result<Vec<ShieldedNote>, PlatformError> {
        let main = SubwalletId::new(self.pw.wallet_id.0, SHIELDED_ACCOUNT);
        let store = self.coordinator.store().read().await;
        store.get_all_notes(main).map_err(store_error)
    }

    async fn sent_notes(&self) -> Result<Vec<ShieldedOutgoingNote>, PlatformError> {
        let store = self.coordinator.store().read().await;
        (store.get_outgoing_notes(self.subwallet())).map_err(store_error)
    }

    async fn known_history(&self) -> Result<KnownHistory, PlatformError> {
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        let kept = self
            .on_appdb(move |db| super::shielded_kept::read(db, &vault, wallet))
            .await?;
        let artifacts = (self.pw.session.leases.shielded_artifacts(wallet).await)
            .map_err(|detail| PlatformError::Storage { detail })?;
        let executed = super::shielded_kept::executed(&artifacts);
        let live = self.activity(0, u32::MAX).await?;
        let rows = super::shielded_kept::merge(live, kept, &executed);
        let mut spends = Vec::new();
        let store = self.coordinator.store().read().await;
        for artifact in &artifacts {
            let account = SubwalletId::new(wallet.0, artifact.source_account);
            let outputs = scanned_outputs(&*store, account, artifact).map_err(store_error)?;
            spends.extend(outputs.map(|outputs| (artifact.activity, outputs)));
        }
        Ok((rows, spends))
    }

    async fn linked_payments(&self) -> Result<Vec<(Txid, [u8; 32])>, PlatformError> {
        let wallet = self.pw.wallet_id;
        let marks = self
            .on_appdb(move |db| {
                db.settings_with_prefix(&format!("shield-dispatch:{wallet}"), "activity:")
            })
            .await?;
        Ok((marks.into_iter())
            .filter_map(|(key, id)| {
                let txid = key.strip_prefix("activity:")?.parse().ok()?;
                Some((txid, hex::decode(id).ok()?.try_into().ok()?))
            })
            .collect())
    }

    async fn link_payment(
        &self,
        txid: Txid,
        row: ShieldedActivityEntry,
    ) -> Result<(), PlatformError> {
        let wallet = self.pw.wallet_id;
        let vault = self.pw.session.vault().clone();
        self.on_appdb(move |db| super::shielded_kept::write_payment(db, &vault, wallet, txid, &row))
            .await
    }

    async fn unresolved(&self) -> Result<Vec<UnresolvedSpend>, PlatformError> {
        let store = self.coordinator.store().read().await;
        let redrives = store
            .pending_redrives_for_wallet(self.pw.wallet_id.0)
            .map_err(store_error)?;
        Ok((redrives.into_iter())
            .filter(|(id, _)| {
                id.account_index == SHIELDED_ACCOUNT
                    || is_shielded_identity_account(id.account_index)
            })
            .map(|(_, r)| UnresolvedSpend {
                activity_id: hex::encode(r.activity_id),
                // Platform's state transition hash: SHA-256 of the
                // serialized transition, the bytes the library re-sends.
                transition: hex::encode(transition_hash(&r.st_bytes)),
                attempts: r.attempts,
            })
            .collect())
    }

    async fn reservations(&self) -> Result<Vec<StalePendingSpend>, PlatformError> {
        let accounts = self.wallet_accounts().await;
        let store = self.coordinator.store().read().await;
        let mut rows = Vec::new();
        for account in accounts {
            rows.extend(store.stale_pending_spends(account).map_err(store_error)?);
        }
        Ok(rows)
    }

    async fn coin_values(&self) -> Result<Vec<u64>, PlatformError> {
        let session = &self.pw.session;
        let fence = session.coin_fence(self.pw.wallet_id).await?;
        let snapshot = session.fenced_coins(&fence).await?;
        Ok(snapshot.funding_policy().free_values())
    }

    async fn shield_locks(&self) -> Vec<LockInfo> {
        (self.shield_lock_rows().await.into_iter())
            .map(|l| l.info)
            .collect()
    }

    async fn shield_lock_rows(&self) -> Vec<super::unfinished_locks::KindLock> {
        (self
            .pw
            .wallet
            .asset_locks()
            .list_tracked_locks()
            .await
            .iter())
        .filter(|l| l.funding_type == AssetLockFundingType::AssetLockShieldedAddressTopUp)
        .map(super::unfinished_locks::KindLock::of_row)
        .collect()
    }

    async fn spendable(&self) -> Result<Spendable, PlatformError> {
        Reg::spendable(&self.pw).await
    }

    async fn fee_bound(&self, duffs: u64) -> Result<u64, PlatformError> {
        let pw = &self.pw;
        pw.session.fee_bound_worst(pw.wallet_id, duffs).await
    }

    fn funding_hold(&self) -> Option<RegistrationWait> {
        Reg::funding_hold(&self.pw)
    }

    fn no_peers(&self) -> bool {
        Reg::no_peers(&self.pw)
    }

    fn startup_running(&self) -> bool {
        use super::startup::StartupStatus as S;
        let startup = self.pw.session.dashpay_startup(&self.pw.wallet_id);
        matches!(
            startup.map(|s| s.startup),
            Ok(S::NotRun | S::Starting | S::WaitingForNetwork)
        )
    }

    fn spv_running(&self) -> bool {
        self.pw.session.hub.tracker().snapshot().running
    }

    async fn funding_permit(
        &self,
        lease: &Lease,
        step: String,
        key: FundingKey,
        duffs: u64,
    ) -> Result<CallPermit, FundError> {
        Reg::funding_permit(&self.pw, lease, step, key, duffs).await
    }

    async fn fund(&self, duffs: u64, permit: &CallPermit) -> Result<OutPoint, FundError> {
        self.pw
            .fund_capped(
                AssetLockFundingType::AssetLockShieldedAddressTopUp,
                duffs,
                permit,
            )
            .await
    }

    async fn wait_proof(&self, outpoint: OutPoint, timeout: Duration) -> Result<(), FundError> {
        Reg::wait_proof(&self.pw, outpoint, timeout).await
    }

    async fn spent(&self, outpoint: OutPoint) -> super::unfinished_locks::SpentRead {
        super::unfinished_locks::proved_spent(&self.pw.sdk, outpoint).await
    }

    async fn credit_script(&self, outpoint: OutPoint) -> Option<dashcore::ScriptBuf> {
        Some(self.credit_output(outpoint).await?.script_pubkey)
    }

    async fn apply<S>(
        &self,
        outpoint: OutPoint,
        recipient: Option<ShieldRecipient>,
        signer: &S,
    ) -> Result<Applied, PlatformError>
    where
        S: key_wallet::ExtendedPubKeySigner
            + key_wallet::Signer<Error = dw_vault::SignerError>
            + Send
            + Sync,
    {
        let before = if recipient.as_ref().is_some_and(|to| !to.own) {
            let ids = (self.coordinator.store().read().await)
                .get_activity_ids(self.subwallet())
                .ok();
            match (ids, self.shield_credits(outpoint).await) {
                (Some(ids), Some(credits)) => Some((ids, credits)),
                _ => None,
            }
        } else {
            None
        };
        let to = match recipient {
            Some(to) => to.address,
            None => {
                let raw = self.address().await.ok_or(PlatformError::Unavailable)?;
                OrchardAddress::from_raw_bytes(&raw).map_err(|error| PlatformError::Internal {
                    detail: error.to_string(),
                })?
            }
        };
        let funding = shield_funding(outpoint);
        let raw = to.to_raw_bytes();
        let signer = Witnessed::new(signer);
        let applied = (self.pw.wallet)
            .shielded_fund_from_asset_lock(
                &self.coordinator,
                funding,
                vec![(to, None)],
                &signer,
                &CachedOrchardProver,
                None,
                0,
                None,
                Some(APPLY_CHAIN_LOCK_WAIT),
                None,
            )
            .await
            .map(drop);
        if applied.is_ok()
            && let Some((before, credits)) = before
            && let Err(error) = self.keep_payment(outpoint.txid, raw, credits, before).await
        {
            tracing::warn!(%outpoint, %error, "could not link Shielded payment history");
        }
        applied_from(applied, outpoint, signer.signed())
    }

    async fn drain_coins(
        &self,
        fence: &crate::coins::CoinFence,
    ) -> Result<Vec<DrainCoin>, ShieldedError> {
        super::shield_drain::read_drain_coins(&self.pw.session, fence).await
    }

    async fn fund_drain(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        let credit_script = self.shield_credit_script().await?;
        let signer = super::shield_drain::drain_signer(
            permit,
            coins,
            total_duffs,
            minimum_lock_duffs,
            credit_script,
            false,
        )?;
        let account = AssetLockFundingAccount::CoinJoin {
            account_index: key_wallet::ChildIndex::ZERO,
        };
        let funded = (self.pw)
            .fund_drain_with(account, SHIELD_KEY, minimum_lock_duffs, &signer)
            .await;
        // A build that is not the plan's, a coin outside it or past the
        // grant: the signer refused before the transaction was complete, so
        // nothing can be out.
        if funded.is_err()
            && let Some(refusal) = signer.drain_refusal()
        {
            return Err(super::shield_drain::drain_refused(permit, refusal));
        }
        match funded {
            Ok(outpoint) => Ok(outpoint),
            Err(_) if signer.capped() => Err(FundError::TooManyInputs {
                max: MAX_LOCK_INPUTS as u64,
            }),
            Err(e) => Err(e),
        }
    }

    async fn core_coins(
        &self,
        fence: &crate::coins::CoinFence,
    ) -> Result<CoreCoins, PlatformError> {
        core_max::read(&self.pw.session, fence, false).await
    }

    async fn fund_core_max(
        &self,
        coins: &[DrainCoin],
        total_duffs: u64,
        minimum_lock_duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        let credit_script = self.shield_credit_script().await?;
        let plan = (coins, total_duffs);
        core_max::fund(
            &self.pw,
            permit,
            plan,
            minimum_lock_duffs,
            SHIELD_KEY,
            credit_script,
        )
        .await
    }

    async fn chosen_coins(
        &self,
        fence: &crate::coins::CoinFence,
        chosen: &[OutPoint],
        hold: bool,
    ) -> Result<ChosenCoins, PlatformError> {
        coin_choice::read(&self.pw.session, fence, chosen, hold).await
    }

    async fn fund_chosen(
        &self,
        coins: &[OutPoint],
        duffs: u64,
        permit: &CallPermit,
    ) -> Result<OutPoint, FundError> {
        coin_choice::fund(&self.pw, permit, coins, duffs, SHIELD_KEY).await
    }
}

/// The library funding of a shield's apply: the tracked lock at `outpoint`
/// as it is, whatever proof the library then derives for it; never a new
/// lock (`FromWalletBalance`) nor an invitation's (DEC-1045 (b), DEC-1051).
pub(crate) fn shield_funding(outpoint: OutPoint) -> AssetLockFunding {
    AssetLockFunding::FromExistingAssetLock {
        out_point: outpoint,
        consume_invitation_voucher: false,
    }
}

/// How the library's shield call of the lock at `outpoint` ended, given
/// whether the lock's credit key signed a transition in it. Only "already
/// consumed" naming `outpoint` is [`Applied::Taken`], the library's refusal
/// to record it included
/// ([`consumed_unrecorded`](super::unfinished_locks::consumed_unrecorded)).
pub(crate) fn applied_from(
    result: Result<(), PlatformWalletError>,
    outpoint: OutPoint,
    signed: bool,
) -> Result<Applied, PlatformError> {
    match result {
        Ok(()) => Ok(Applied::Done),
        // The library keeps the lock "consumption unknown" with its
        // ChainLock proof (it cannot authenticate the report).
        Err(PlatformWalletError::AssetLockAlreadyConsumed(o)) if o == outpoint => {
            Ok(Applied::Taken)
        }
        Err(e) if super::unfinished_locks::consumed_unrecorded(&e) => Ok(Applied::Taken),
        // The library signs the transition and then broadcasts it
        // (`build_and_broadcast_shielded`, `fund_from_asset_lock.rs:707-757`):
        // a failure after a signature may follow its submission.
        Err(e) if signed => {
            tracing::warn!(error = %e, "a shield's apply failed after its transition was signed");
            Ok(Applied::Unknown)
        }
        Err(e) => Err(e.into()),
    }
}

/// A shield's credit-key signer that notes whether it signed: nothing can
/// reach Platform before it has (R1-2).
pub(crate) struct Witnessed<'a, S> {
    inner: &'a S,
    signed: AtomicBool,
}

impl<'a, S> Witnessed<'a, S> {
    pub(crate) fn new(inner: &'a S) -> Self {
        Self {
            inner,
            signed: AtomicBool::new(false),
        }
    }

    /// Whether `inner` returned a signature.
    pub(crate) fn signed(&self) -> bool {
        self.signed.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl<S: key_wallet::Signer<Error = dw_vault::SignerError>> key_wallet::Signer for Witnessed<'_, S> {
    type Error = dw_vault::SignerError;

    fn supported_methods(&self) -> &[key_wallet::SignerMethod] {
        self.inner.supported_methods()
    }

    async fn sign_ecdsa(
        &self,
        path: &key_wallet::bip32::DerivationPath,
        sighash: [u8; 32],
    ) -> Result<
        (
            dashcore::ecdsa::EcdsaSignature,
            dashcore::ecdsa::EcdsaPublicKey,
        ),
        Self::Error,
    > {
        move_progress::advance(MoveStage::PlatformSubmission);
        let signature = self.inner.sign_ecdsa(path, sighash).await?;
        self.signed.store(true, Ordering::SeqCst);
        Ok(signature)
    }

    async fn public_key(
        &self,
        path: &key_wallet::bip32::DerivationPath,
    ) -> Result<dashcore::ecdsa::EcdsaPublicKey, Self::Error> {
        self.inner.public_key(path).await
    }
}

#[async_trait::async_trait]
impl<S: key_wallet::ExtendedPubKeySigner + key_wallet::Signer<Error = dw_vault::SignerError>>
    key_wallet::ExtendedPubKeySigner for Witnessed<'_, S>
{
    async fn extended_public_key(
        &self,
        path: &key_wallet::bip32::DerivationPath,
    ) -> Result<key_wallet::bip32::ExtendedPubKey, Self::Error> {
        self.inner.extended_public_key(path).await
    }
}

// MARK: sync passes

/// Why the engine held a shielded sync pass back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PassHeld {
    /// The network's coordinator is not configured (an inactive network).
    NoCoordinator,
    /// The coordinator has no dispatch hook: its pass would re-send without
    /// asking the engine.
    NoHook,
}

/// A test's pause of an in-app close's check after its first wallet
/// (`PlatformRuntime::close_check_pause`).
#[cfg(test)]
pub(crate) struct CheckPause {
    pub(crate) reached: tokio::sync::oneshot::Sender<WalletId>,
    pub(crate) resume: tokio::sync::oneshot::Receiver<()>,
}

/// A test's pause of a pass after its admission (`PlatformRuntime::pass_pause`).
#[cfg(test)]
pub(crate) struct PassPause {
    pub(crate) reached: tokio::sync::oneshot::Sender<()>,
    pub(crate) resume: tokio::sync::oneshot::Receiver<()>,
}

/// Platform's hash of a state transition: SHA-256 of its serialized bytes.
pub(super) fn transition_hash(st_bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(st_bytes).into()
}

/// The checks before each shielded sync pass the engine runs (E0-04 Q15,
/// ruling (c), DEC-1032). The pass is where the library re-sends a spend it
/// could not confirm, byte for byte (`redrive_pending_spends`), and it asks
/// the dispatch hook ([`EngineDispatch::admit`]) before each re-send of every
/// stored spend, the wallet's background lease included. Not without the
/// hook: the library's pass would then re-send without asking.
pub(crate) async fn admit_pass(
    session: &NetworkSession,
    manager: &Manager,
) -> Result<Arc<NetworkShieldedCoordinator>, PassHeld> {
    let coordinator = (manager.shielded_coordinator().await).ok_or(PassHeld::NoCoordinator)?;
    if !hooked(session, &coordinator) {
        return Err(PassHeld::NoHook);
    }
    Ok(coordinator)
}

/// Every wallet the library's pass covers: the manager's and the
/// coordinator's registered ones (the pass syncs and re-sends for the
/// latter, `coordinator.rs:1342-1348`, `:1423-1439`). Neither set changes
/// until the pass ends: loads, binds, removals and the configuration wait
/// for `shielded_passes` (R1-3).
async fn pass_wallets(
    manager: &Manager,
    coordinator: &NetworkShieldedCoordinator,
) -> BTreeSet<[u8; 32]> {
    let mut wallets: BTreeSet<[u8; 32]> = manager.list_wallet_ids_blocking().into_iter().collect();
    wallets.extend(
        (coordinator.registered_subwallets().await)
            .into_iter()
            .map(|s| s.wallet_id),
    );
    wallets
}

/// Reads the outcomes the library reports for `wallet`'s spends into the
/// dispatch journal by transition hash ([`spend_outcome`]). Nothing while
/// the journal is not open, or while the artifacts cannot be read.
pub(crate) async fn settle_outcomes(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) {
    if !session.leases.journal_ready() {
        return;
    }
    // Archived rows are terminal and cannot affect a live spend. Reading them
    // here made one corrupt archive abort settlement for every other artifact.
    let artifacts = match session.leases.unarchived_shielded_artifacts(wallet).await {
        Ok(artifacts) => artifacts,
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded artifacts could not be read");
            return;
        }
    };
    let artifacts: Vec<_> = artifacts.into_iter().filter(open_artifact).collect();
    // Not a create that waits on its registration's evidence.
    let dispatched = |a: &dw_appdb::dispatch::ShieldedArtifact| {
        a.origin == ArtifactOrigin::Dispatched && !spent_create(a)
    };
    let mut kept = None;
    if artifacts.iter().any(dispatched) {
        match kept_rows(session, wallet).await {
            Ok(rows) => kept = Some(rows),
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the kept shielded rows could not be read");
            }
        }
    }
    for artifact in artifacts {
        let subwallet = SubwalletId::new(wallet.0, artifact.source_account);
        let Some(st_hash) = artifact.st_hash else {
            continue;
        };
        let recorded = match &mut kept {
            Some(kept) if dispatched(&artifact) => {
                let saved = kept.remove(&artifact.activity);
                recorded_row(session, wallet, &artifact, st_hash, saved).await
            }
            _ => None,
        };
        let outcome = if imported(&artifact) {
            let mut store = coordinator.store().write().await;
            spend_outcome(&mut *store, subwallet, &artifact)
        } else {
            let mut store = coordinator.store().write().await;
            confirm_by_outputs(&mut *store, subwallet, &artifact, recorded.as_ref())
                .and_then(|()| read_outcome(&*store, subwallet, &artifact))
        };
        let (status, disposition) = match outcome {
            Ok(Some(outcome)) => outcome,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "a shielded spend's history row could not be read");
                continue;
            }
        };
        // A Shielded-funded identity create is settled executed only by its
        // registration's own evidence (`registration_shielded`): its notes
        // read spent prove nothing of it (an unpadded create read executed
        // there would read as Platform's fallback), so a confirmed row leaves
        // it unresolved.
        let (status, disposition) = if artifact.kind == Some(ArtifactKind::IdentityCreate)
            && status == ArtifactStatus::Executed
        {
            if artifact.status == CREATE_SPENT.0 {
                continue;
            }
            CREATE_SPENT
        } else {
            (status, disposition)
        };
        // The journal keeps no reason of the library's for a failed create,
        // and its registration pays again only on a proof.
        if artifact.kind == Some(ArtifactKind::IdentityCreate)
            && status == ArtifactStatus::NotExecuted
        {
            let taken = {
                let store = coordinator.store().read().await;
                store.get_all_notes(subwallet).map(|notes| {
                    (notes.iter()).any(|note| {
                        note.is_spent
                            && (artifact.selected.iter()).any(|(n, _)| *n == note.nullifier)
                    })
                })
            };
            let recorded = match taken {
                Ok(taken) => {
                    super::registration_shielded::record_failed(session, wallet, st_hash, taken)
                        .await
                }
                Err(e) => {
                    tracing::warn!(wallet_id = %wallet, error = %e, "a failed create's notes could not be read");
                    false
                }
            };
            if !recorded {
                continue;
            }
        }
        // The library's row goes with the process: what it proved is kept
        // before the journal has nothing open to rebuild it from.
        if dispatched(&artifact) && status != ArtifactStatus::NotExecuted {
            // What is recorded of it cannot be read yet, and the settlement
            // drops some.
            if recorded.is_none() {
                continue;
            }
            let row = (coordinator.store().read().await)
                .get_activity_by_entry_id(subwallet, &artifact.activity);
            if let Ok(Some(row)) = row
                && let Err(e) = keep_row(session, wallet, row).await
            {
                tracing::warn!(wallet_id = %wallet, error = %e, "a proved shielded spend's row was not kept");
                continue;
            }
        }
        let settled = (session.leases)
            .settle_shielded_artifact(wallet, st_hash, status, disposition, false)
            .await;
        match settled {
            Ok(dw_appdb::dispatch::ArtifactSettled::Settled)
                if status == ArtifactStatus::Executed =>
            {
                clear_dispatch_activity(session, wallet, st_hash).await;
                (session.hub.pump).mark_platform(
                    wallet,
                    [PlatformChange::Shielded, PlatformChange::PlatformAddresses],
                );
            }
            Err(e) => tracing::warn!(
                wallet_id = %wallet,
                transition = %hex::encode(st_hash),
                error = %e,
                "a shielded spend's outcome was not written to the journal"
            ),
            Ok(_) => {}
        }
    }
}

/// A spend's settlement in the journal: its status and disposition strings.
pub(super) type SpendOutcome = (ArtifactStatus, Option<(&'static str, Option<&'static str>)>);

/// The journal's settlement of a Shielded-funded identity create whose
/// history row reads confirmed ([`settle_outcomes`]): unresolved, under the
/// library's `Unattributable` disposition strings, for its registration's
/// evidence to settle.
const CREATE_SPENT: SpendOutcome = (
    ArtifactStatus::Unresolved { unrecorded: false },
    Some(("unresolved", Some("unattributable"))),
);

/// The library's outcome of the spend of open `artifact`, as its history
/// row reports it (upstream keeps no disposition of its own):
/// - `Confirmed` (the scan found its notes spent): `executed`;
/// - `Failed` (refused before delivery, the hook's refusal included, or
///   released by the prune once its anchor is proven pruned, so it can never
///   execute), with no record or reserved note of it left: `not_executed`;
/// - `Pending`, `Unknown`, no row, or a row that cannot be read: `None`, it
///   waits.
///
/// A spend the 0.1 build stored reports on the pending row
/// [`keep_import_row`] saved, which the release fails as any other. The
/// scan can confirm it through its signed output commitments. If the
/// library releases the notes without confirming or failing the row, its
/// outcome is unknown. The journal's mark lets the wallet close.
pub(super) fn spend_outcome<S: ShieldedStore>(
    store: &mut S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<Option<SpendOutcome>, S::Error> {
    if freed_unknown(artifact) {
        return Ok(None);
    }
    let held = holds_activity(&*store, subwallet, &artifact.activity);
    let row = match store.get_activity_by_entry_id(subwallet, &artifact.activity)? {
        Some(entry)
            if imported(artifact)
                && entry.status == Status::Pending
                && matches!(held, Ok(false)) =>
        {
            let read = ShieldedActivityEntry {
                status: Status::Unknown,
                ..entry
            };
            store.save_activity(subwallet, &read)?;
            Some(read)
        }
        row => row,
    };
    if imported(artifact) && row.as_ref().is_some_and(|e| e.status == Status::Unknown) {
        return Ok(Some(FREED_UNKNOWN));
    }
    Ok(outcome_of(row.as_ref(), &held))
}

/// Whether a spend selecting `selected` takes a note named by the history
/// row the library's store holds of an open imported spend of `wallet` that
/// the journal has not settled or marked [`FREED_UNKNOWN`] yet (#931). The
/// row lives in memory only, and its notes are those [`spend_outcome`]
/// reads: until the journal holds the spend's settlement, a restart can
/// bring its record back from disk over notes the new spend spent, and read
/// it executed. So the new spend waits for the pass that writes the
/// settlement. With no row (a restart with no record left), nothing reads
/// the import again and its notes are free. A journal or store that cannot
/// be read refuses the spend.
async fn undecided_import_note(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
    subwallet: SubwalletId,
    selected: &BTreeSet<[u8; 32]>,
) -> Result<bool, DispatchRefused> {
    let candidates = session
        .leases
        .open_shielded_import_activity(wallet)
        .await
        .map_err(|e| {
            refused(format!(
                "the imported spend activities could not be read: {e}"
            ))
        })?;
    if candidates.is_empty() {
        return Ok(false);
    }
    let store = coordinator.store().read().await;
    for activity in candidates {
        let row = (store.get_activity_by_entry_id(subwallet, &activity)).map_err(|e| {
            refused(format!(
                "an imported spend's history row could not be read: {e}"
            ))
        })?;
        if row.is_some_and(|row| row.spent_nullifiers.iter().any(|n| selected.contains(n))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The journal's settlement of an imported spend whose notes came free with
/// nothing proving its outcome ([`spend_outcome`]): still unresolved, under
/// the library's `Unattributable` disposition strings. It stays open and is
/// never settled after: never read executed or not executed, nor re-sent.
const FREED_UNKNOWN: SpendOutcome = (
    ArtifactStatus::Unresolved { unrecorded: false },
    Some(("unresolved", Some("unattributable"))),
);

/// Whether open imported `artifact` carries a disposition: [`FREED_UNKNOWN`],
/// or an unresolved one the 0.1 build wrote (its record dropped with no
/// proof of the outcome). Its outcome is unknown for good.
pub(super) fn freed_unknown(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    imported(artifact) && artifact.disposition.is_some()
}

/// [`spend_outcome`] of a spend the engine dispatched, which reads its row
/// and writes nothing.
pub(super) fn read_outcome<S: ShieldedStore>(
    store: &S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<Option<SpendOutcome>, S::Error> {
    let held = holds_activity(store, subwallet, &artifact.activity);
    let row = store.get_activity_by_entry_id(subwallet, &artifact.activity)?;
    Ok(outcome_of(row.as_ref(), &held))
}

/// Confirms the pending row of a dispatched spend the library's scan did not
/// confirm, once the store holds the spend's outputs ([`scanned_outputs`]):
/// a row rebuilt with none of them ([`keep_dispatched_row`]), or only after
/// a scan. What is `recorded` of the spend ([`recorded_row`]) goes into a row
/// that lacks its amount or recipient, and in place of the row a scan that found the
/// spend alone wrote. What no record tells of it, its notes do.
fn confirm_by_outputs<S: ShieldedStore>(
    store: &mut S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    recorded: Option<&ShieldedActivityEntry>,
) -> Result<(), S::Error> {
    let row = store.get_activity_by_entry_id(subwallet, &artifact.activity)?;
    let Some(row) = row.filter(|r| matches!(r.status, Status::Pending | Status::Confirmed)) else {
        return Ok(());
    };
    let proves =
        row.status == Status::Pending && !holds_activity(&*store, subwallet, &artifact.activity)?;
    let (mut row, filled) = match recorded {
        Some(recorded) if scanned(&row) => {
            let row = ShieldedActivityEntry {
                status: row.status,
                block_height: row.block_height,
                note_cmxs: row.note_cmxs,
                ..recorded.clone()
            };
            (row, true)
        }
        Some(recorded)
            if row.amount == 0
                || (row.counterparty.is_none() && recorded.counterparty.is_some()) =>
        {
            (super::shielded_kept::refine(recorded, &row), true)
        }
        _ => (row, false),
    };
    if !proves && !filled {
        return Ok(());
    }
    match scanned_outputs(&*store, subwallet, artifact)? {
        Some((note_cmxs, sent)) => {
            row.note_cmxs = note_cmxs;
            if proves {
                row.status = Status::Confirmed;
            }
            if filled && row.amount == 0 {
                let out = left_pool(&*store, subwallet, artifact, &row.note_cmxs)?;
                row.amount = sent.as_ref().map_or(out.unwrap_or(0), |s| s.value);
                row.fee = sent.as_ref().and_then(|s| out?.checked_sub(s.value));
            }
            if let Some(sent) = sent {
                row.counterparty.get_or_insert(sent.recipient);
                if row.memo.is_none() {
                    row.memo = Some(sent.memo).filter(|m| m.iter().any(|&b| b != 0));
                }
            }
        }
        None if !filled => return Ok(()),
        None => {}
    }
    store.save_activity(subwallet, &row)
}

/// What the spend of `artifact` took from the pool, its fee included: the
/// notes it selected less its change, the wallet's notes among its `outputs`.
/// `None` when the store lacks one it selected.
fn left_pool<S: ShieldedStore>(
    store: &S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    outputs: &[[u8; 32]],
) -> Result<Option<u64>, S::Error> {
    let notes = store.get_all_notes(subwallet)?;
    let spent = (artifact.selected.iter())
        .map(|(n, _)| Some(notes.iter().find(|note| note.nullifier == *n)?.value))
        .sum::<Option<u64>>();
    let change = (notes.iter())
        .filter(|note| outputs.contains(&note.cmx))
        .map(|note| note.value)
        .sum();
    Ok(spent.and_then(|spent| spent.checked_sub(change)))
}

/// The commitments of a spend's outputs, and the note it sent, if any.
pub(super) type ScannedOutputs = (Vec<[u8; 32]>, Option<ShieldedOutgoingNote>);

/// What [`ShieldedLib::known_history`] reads.
pub(super) type KnownHistory = (Vec<ShieldedActivityEntry>, Vec<([u8; 32], ScannedOutputs)>);

/// The outputs of the spend of `artifact` among the store's notes, which
/// only a proved scan adds: its activity id is the hash of the commitments
/// of the outputs the wallet can read, its change (made by one of its own
/// actions) and the note it sent, if any. No other transition can make
/// them, while another device's spend of the same notes shows those spent
/// too. With the note it sent; `None` when they are not all there.
fn scanned_outputs<S: ShieldedStore>(
    store: &S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<Option<ScannedOutputs>, S::Error> {
    let ours = |outputs: &[[u8; 32]]| compute_activity_id(outputs) == artifact.activity;
    let change: Vec<[u8; 32]> = (store.get_all_notes(subwallet)?.iter())
        .filter(|n| {
            super::shielded_restored::rho(n).is_some_and(|r| artifact.published.contains(&r))
        })
        .map(|n| n.cmx)
        .collect();
    if ours(&change) {
        return Ok(Some((change, None)));
    }
    Ok((store.get_outgoing_notes(subwallet)?.into_iter())
        .map(|sent| ([&change[..], &[sent.cmx]].concat(), Some(sent)))
        .find(|(outputs, _)| ours(outputs)))
}

/// The outcome a spend's history `row` reports, `held` whether the library
/// still holds a record or a note of it.
fn outcome_of<E>(
    row: Option<&ShieldedActivityEntry>,
    held: &Result<bool, E>,
) -> Option<SpendOutcome> {
    match row {
        Some(entry) if entry.status == Status::Confirmed => {
            Some((ArtifactStatus::Executed, Some(("executed", None))))
        }
        // The row does not say which way the spend failed. Not while the
        // library still holds a record or a note of it.
        Some(entry) if entry.status == Status::Failed && matches!(held, Ok(false)) => {
            Some((ArtifactStatus::NotExecuted, None))
        }
        _ => None,
    }
}

/// Whether `artifact` is an open spend the 0.1 build stored with its
/// transition, which the engine never re-sends.
fn imported(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    artifact.origin == ArtifactOrigin::ImportedRedrive && open_artifact(artifact)
}

/// The history rows of `wallet`'s imported and dispatched spends, at the
/// store's open and before each pass's library pass, so a release or a scan
/// in the pass finds them: [`keep_import_row`] for each open artifact, and
/// [`keep_settled_import_row`] for each settled one, for those the store
/// has no row of, and [`keep_dispatched_row`] also for a row with no amount
/// or of a spend proved never to execute. `false` when the artifacts cannot be read or a row was
/// not kept while the library holds a spend with no row
/// ([`holds_rowless`]): a release or a scan of it in the pass would leave
/// no row to read its outcome by ([`spend_outcome`]), nor to hold its freed
/// notes from a new spend ([`undecided_import_note`]), so the pass holds
/// back (#931). A spend with a row keeps it for the session. `true` while
/// the journal is not open: no spend is accepted then, every artifact
/// write refusing.
pub(crate) async fn keep_spend_rows(
    session: &NetworkSession,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) -> bool {
    super::shielded_unsent::keep_rows(session, coordinator, wallet).await;
    if !session.leases.journal_ready() {
        return true;
    }
    let registered = coordinator.registered_subwallets().await;
    let rowless_holds = |store: &_| {
        std::iter::once(SubwalletId::new(wallet.0, SHIELDED_ACCOUNT))
            .chain(registered.iter().copied().filter(|s| {
                s.wallet_id == wallet.0
                    && platform_wallet::wallet::shielded::is_shielded_identity_account(
                        s.account_index,
                    )
            }))
            .any(|id| holds_rowless(store, id))
    };
    let artifacts = match session.leases.unarchived_shielded_artifacts(wallet).await {
        Ok(artifacts) => artifacts,
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded artifacts could not be read");
            return !rowless_holds(&*coordinator.store().read().await);
        }
    };
    let can_show = super::shielded_metadata::can_show(session.vault());
    let rowless: Vec<_> = {
        let store = coordinator.store().read().await;
        (artifacts.iter())
            .filter(|a| {
                imported(a) || settled_import_status(a).is_some() || dispatched_history_candidate(a)
            })
            .filter(|a| {
                match store.get_activity_by_entry_id(
                    SubwalletId::new(wallet.0, a.source_account),
                    &a.activity,
                ) {
                    Ok(Some(row)) => {
                        dispatched_history_candidate(a)
                            && ((can_show && row.amount == 0)
                                || (a.status == ArtifactStatus::NotExecuted
                                    && row.status == Status::Pending))
                    }
                    _ => true,
                }
            })
            .collect()
    };
    if rowless.is_empty() {
        return true;
    }
    let ids = rowless
        .iter()
        .filter(|a| a.origin == ArtifactOrigin::Dispatched)
        .map(|a| a.activity)
        .collect::<Vec<_>>();
    let dispatched = if ids.is_empty() {
        BTreeMap::new()
    } else {
        match session.leases.shielded_refusal_activity(wallet, ids).await {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the shielded activity evidence could not be read");
                return !rowless_holds(&*coordinator.store().read().await);
            }
        }
    };
    let mut details = dispatch_activity(
        session,
        wallet,
        rowless
            .iter()
            .filter(|a| a.origin == ArtifactOrigin::Dispatched)
            .filter_map(|a| a.st_hash)
            .collect(),
    )
    .await;
    let (mut kept, mut recipients) = (HashMap::new(), HashMap::new());
    if rowless
        .iter()
        .any(|a| a.origin == ArtifactOrigin::Dispatched)
    {
        kept = match kept_rows(session, wallet).await {
            Ok(kept) => kept,
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "the kept shielded rows could not be read");
                return !rowless_holds(&*coordinator.store().read().await);
            }
        };
        for artifact in (rowless.iter())
            .filter(|a| a.origin == ArtifactOrigin::Dispatched)
            .filter(|a| (kept.get(&a.activity)).is_none_or(|k| k.counterparty.is_none()))
        {
            match recorded_recipient(session, wallet, artifact).await {
                Ok(Some(to)) => {
                    recipients.insert(artifact.activity, to);
                }
                Ok(None) => {}
                // Its settlement looks again ([`recorded_row`]).
                Err(e) => {
                    tracing::warn!(wallet_id = %wallet, error = %e, "whom a shielded spend pays could not be read");
                }
            }
        }
    }
    let mut rebuilt = Vec::new();
    let mut kept_all = true;
    let mut store = coordinator.store().write().await;
    for artifact in rowless {
        let subwallet = SubwalletId::new(wallet.0, artifact.source_account);
        let saved = if imported(artifact) {
            keep_import_row(&mut *store, subwallet, artifact)
        } else if dispatched_history_candidate(artifact) {
            keep_dispatched_row(
                &mut *store,
                subwallet,
                artifact,
                dispatched.get(&artifact.activity).copied(),
                artifact.st_hash.and_then(|hash| details.remove(&hash)),
                (
                    kept.get(&artifact.activity),
                    recipients.remove(&artifact.activity),
                ),
            )
        } else {
            keep_settled_import_row(&mut *store, subwallet, artifact)
        };
        if let Err(e) = saved {
            tracing::warn!(
                wallet_id = %wallet,
                activity = %hex::encode(artifact.activity),
                error = %e,
                "a shielded spend's history row was not kept"
            );
            kept_all = false;
        }
        // One an earlier build kept no row of may be named only by the
        // library's record, which goes once the spend is proved.
        if left_open(artifact)
            && !kept.contains_key(&artifact.activity)
            && let Ok(Some(row)) = store.get_activity_by_entry_id(subwallet, &artifact.activity)
        {
            rebuilt.push(row);
        }
    }
    let ready = kept_all || !rowless_holds(&*store);
    drop(store);
    for row in rebuilt {
        if let Err(e) = keep_row(session, wallet, row).await {
            tracing::warn!(wallet_id = %wallet, error = %e, "a rebuilt shielded spend's row was not kept");
        }
    }
    ready
}

/// `wallet`'s kept rows ([`super::shielded_kept::read`]) by activity.
async fn kept_rows(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<HashMap<[u8; 32], ShieldedActivityEntry>, crate::EngineError> {
    let vault = session.vault().clone();
    let kept = session
        .appdb_op(move |db| super::shielded_kept::read(db, &vault, wallet))
        .await?;
    Ok(kept.into_iter().map(|k| (k.id, k)).collect())
}

/// What is recorded of the dispatched spend of `artifact`, as its history
/// row: the row `saved` of it when it was sent. An earlier build saved none
/// (and a read of the history since then may have saved one with no amount or
/// recipient), so what lacks comes from the spend's sealed details and
/// [`recorded_recipient`]. `None` while those may still be read: a settlement
/// drops the details, and nothing looks for the recipient after it.
async fn recorded_row(
    session: &NetworkSession,
    wallet: WalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    st_hash: [u8; 32],
    saved: Option<ShieldedActivityEntry>,
) -> Option<ShieldedActivityEntry> {
    let has_amount = saved.as_ref().is_some_and(|saved| saved.amount != 0);
    let may_name = matches!(
        artifact.kind,
        Some(ArtifactKind::Unshield | ArtifactKind::Withdraw)
    ) && (saved.as_ref()).is_none_or(|saved| saved.counterparty.is_none());
    if has_amount && !may_name {
        return saved;
    }
    let read = async {
        let details = match has_amount {
            true => None,
            false => staged_details(session, wallet, st_hash).await?,
        };
        let recipient = recorded_recipient(session, wallet, artifact).await?;
        Ok::<_, String>((details, recipient))
    };
    let (details, recipient) = match read.await {
        Ok(read) => read,
        Err(e) => {
            tracing::debug!(wallet_id = %wallet, error = %e, "what is recorded of a shielded spend cannot be read yet");
            return None;
        }
    };
    let mut row = dispatched_row(artifact, Status::Pending, recipient);
    if let Some(details) = details {
        apply_dispatch_details(&mut row, details);
    }
    Some(match saved {
        Some(saved) => super::shielded_kept::refine(&saved, &row),
        None => row,
    })
}

/// Whom the spend of `artifact` pays, as a history row names them, by the
/// record another part of the engine wrote before it was sent: a move's to
/// the Platform balance, or a contact payout's. `None` when none tells.
async fn recorded_recipient(
    session: &NetworkSession,
    wallet: WalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<Option<Vec<u8>>, String> {
    let network = session.vault.network();
    match artifact.kind {
        Some(ArtifactKind::Unshield) => {
            let to = super::platform_moves::from_shielded_to(session, wallet, artifact.activity)
                .await
                .map_err(|e| e.to_string())?;
            Ok(to
                .and_then(|to| platform_address(network, &to).ok())
                .map(|to| to.to_bytes()))
        }
        Some(ArtifactKind::Withdraw) => {
            let (id, named) = (wallet.to_string(), artifact.st_hash.map(hex::encode));
            let rows = (session.appdb_op(move |db| db.dp_contact_payouts(&id)).await)
                .map_err(|e| e.to_string())?;
            Ok((rows.into_iter())
                .find(|r| r.st_hash.is_some() && r.st_hash == named)
                .and_then(|r| core_address(network, &r.address).ok())
                .map(|to| to.script_pubkey().to_bytes()))
        }
        _ => Ok(None),
    }
}

/// Keeps `row` of a spend in `app.sqlite`, durably
/// ([`super::shielded_kept::stage`]).
async fn keep_row(
    session: &NetworkSession,
    wallet: WalletId,
    row: ShieldedActivityEntry,
) -> Result<(), crate::EngineError> {
    let vault = session.vault().clone();
    session
        .appdb_op(move |db| super::shielded_kept::stage(db, &vault, wallet, row))
        .await
}

/// Whether the hook let the spend of `artifact` go and nothing settled it.
fn left_open(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    artifact.origin == ArtifactOrigin::Dispatched && artifact.status == ArtifactStatus::Registered
}

/// Whether the library holds a record or a reserved note whose activity
/// has no history row, or what it holds cannot be read: the spends a pass
/// could release or drop with no row to read their outcome by.
fn holds_rowless<S: ShieldedStore>(store: &S, subwallet: SubwalletId) -> bool {
    let rowless =
        |a: &[u8; 32]| !matches!(store.get_activity_by_entry_id(subwallet, a), Ok(Some(_)));
    match (
        store.pending_redrives(subwallet),
        store.stale_pending_spends(subwallet),
    ) {
        (Ok(records), Ok(reserved)) => {
            records.iter().any(|r| rowless(&r.activity_id))
                || (reserved.iter()).any(|(_, _, a, _)| a.as_ref().is_some_and(rowless))
        }
        _ => true,
    }
}

fn dispatched_history_candidate(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    artifact.origin == ArtifactOrigin::Dispatched
        && (artifact.status == ArtifactStatus::NotExecuted
            || (!artifact.acked
                && (artifact.status == ArtifactStatus::Registered
                    || (open_artifact(artifact)
                        && super::shielded_release::disposition_is_cancelled(artifact)))))
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct DispatchActivity {
    pub(super) amount: u64,
    pub(super) fee: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) counterparty: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) memo: Option<Vec<u8>>,
}

pub(super) const DISPATCH_ACTIVITY_PREFIX: &str = "shielded_dispatch_activity/";

pub(super) fn dispatch_activity_key(st_hash: [u8; 32]) -> String {
    format!("{DISPATCH_ACTIVITY_PREFIX}{}", hex::encode(st_hash))
}

async fn record_dispatch_activity(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
    entry: ShieldedActivityEntry,
) -> Result<(), String> {
    let details = DispatchActivity {
        amount: entry.amount,
        fee: entry.fee,
        token: (entry.kind == Kind::TokenShieldedTransfer)
            .then_some(entry.counterparty)
            .flatten(),
        // The kept Activity row already holds these details under encryption.
        counterparty: None,
        memo: None,
    };
    let vault = session.vault().clone();
    let key = dispatch_activity_key(st_hash);
    let wallet = wallet.to_string();
    let scope = dw_appdb::local_scope(&wallet);
    session
        .appdb_op(move |db| {
            let value = super::shielded_metadata::seal(&vault, &wallet, &key, &details)?;
            db.set_setting_durable(&scope, &key, Some(&value))
        })
        .await
        .map_err(|e| format!("the shielded activity could not be recorded: {e}"))
}

pub(super) fn migrate_dispatch_activity(
    vault: &dw_vault::Vault,
    wallet: &str,
    key: &str,
    value: &str,
) -> Result<Option<String>, dw_appdb::AppDbError> {
    let Ok(details) = serde_json::from_str::<DispatchActivity>(value) else {
        return Ok(None);
    };
    super::shielded_metadata::seal(vault, wallet, key, &details).map(Some)
}

/// Removes the staging record of `st_hash`. The library keeps Activity rows in
/// memory only, so a dispatched spend's pending or failed row is rebuilt from
/// this record after each restart ([`keep_dispatched_row`]); an executed one
/// never is. Called once the journal settles the spend executed.
pub(super) async fn clear_dispatch_activity(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
) {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = dispatch_activity_key(st_hash);
    if let Err(e) = session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, None))
        .await
    {
        tracing::warn!(wallet_id = %wallet, transition = %hex::encode(st_hash), error = %e,
            "the settled shielded activity staging record could not be removed");
    }
}

pub(super) async fn dispatch_activity(
    session: &NetworkSession,
    wallet: WalletId,
    hashes: Vec<[u8; 32]>,
) -> BTreeMap<[u8; 32], DispatchActivity> {
    if hashes.is_empty() {
        return BTreeMap::new();
    }
    let vault = session.vault().clone();
    let wallet = wallet.to_string();
    let scope = dw_appdb::local_scope(&wallet);
    session
        .appdb_op(move |db| {
            let mut rows = BTreeMap::new();
            for hash in hashes {
                let key = dispatch_activity_key(hash);
                if let Some(value) = db.setting(&scope, &key)?
                    && let Some(row) = super::shielded_metadata::open(&vault, &wallet, &key, &value)
                {
                    rows.insert(hash, row);
                }
            }
            Ok(rows)
        })
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not read the shielded activities");
            BTreeMap::new()
        })
}

/// What [`record_dispatch_activity`] staged of `st_hash`. `None` when it
/// staged nothing or that never opens, an error while it may still be read.
async fn staged_details(
    session: &NetworkSession,
    wallet: WalletId,
    st_hash: [u8; 32],
) -> Result<Option<DispatchActivity>, String> {
    use super::shielded_metadata::{can_show, try_open};

    let vault = session.vault().clone();
    let (wallet, key) = (wallet.to_string(), dispatch_activity_key(st_hash));
    let read = move |db: &dw_appdb::AppDb| {
        let Some(value) = db.setting(&dw_appdb::local_scope(&wallet), &key)? else {
            return Ok(Ok(None));
        };
        // An earlier build's, not sealed: read only where a sealed one opens.
        if let Ok(details) = serde_json::from_str(&value) {
            return Ok(match can_show(&vault) {
                true => Ok(Some(details)),
                false => Err(dw_vault::VaultError::Locked),
            });
        }
        Ok(try_open(&vault, &wallet, &key, &value))
    };
    (session.appdb_op(read).await)
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// The history row of the dispatched spend of `artifact` as the journal
/// tells it, paying `counterparty`.
fn dispatched_row(
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    status: Status,
    counterparty: Option<Vec<u8>>,
) -> ShieldedActivityEntry {
    let identity_id = artifact.identity_id.unwrap_or_default();
    let kind = match artifact.kind {
        Some(ArtifactKind::Transfer) => Kind::Sent,
        Some(ArtifactKind::Unshield) => Kind::Unshield,
        // One of no known address would read as a move to the wallet.
        Some(ArtifactKind::Withdraw) if counterparty.is_none() => Kind::ShieldedSpend,
        Some(ArtifactKind::Withdraw) => Kind::Withdrawal,
        Some(ArtifactKind::IdentityTopUp) => Kind::IdentityTopUp { identity_id },
        Some(ArtifactKind::IdentityCreate) => Kind::IdentityCreate { identity_id },
        None => Kind::ShieldedSpend,
    };
    let nullifiers = artifact.selected.iter().map(|(n, _)| *n).collect();
    ShieldedActivityEntry {
        kind,
        counterparty,
        ..import_row(artifact, status, nullifiers)
    }
}

/// Rebuilds the history row of a dispatched spend the store has none of:
/// pending while the library holds it or nothing settled it yet, failed once
/// proved never to execute. The library drops its record of a spend as soon
/// as it proved it, and confirms the row in memory only, so a process that
/// ended before a pass read that row left the spend open with nothing held:
/// its row comes back pending with the outputs `kept` of it, by which the
/// next scan confirms it. With no row kept of it (an earlier build's), whom
/// it paid is `recipient`, or what the library's record says.
fn keep_dispatched_row<S: ShieldedStore>(
    store: &mut S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    evidence: Option<dw_appdb::dispatch::ShieldedHistoryRefusal>,
    details: Option<DispatchActivity>,
    (kept, recipient): (Option<&ShieldedActivityEntry>, Option<Vec<u8>>),
) -> Result<bool, S::Error> {
    use dw_appdb::dispatch::ShieldedHistoryRefusal as Evidence;
    let mut row = match store.get_activity_by_entry_id(subwallet, &artifact.activity)? {
        Some(row)
            if row.status == Status::Pending
                && evidence == Some(Evidence::Released)
                && !holds_activity(&*store, subwallet, &artifact.activity)? =>
        {
            ShieldedActivityEntry {
                status: Status::Failed,
                ..row
            }
        }
        Some(row) if row.amount == 0 && details.is_some() => row,
        Some(_) => return Ok(false),
        None => {
            let held = evidence == Some(Evidence::DrainedHold)
                || holds_activity(&*store, subwallet, &artifact.activity)?;
            let status = if held || left_open(artifact) {
                Status::Pending
            } else if evidence == Some(Evidence::Released) {
                Status::Failed
            } else {
                return Ok(false);
            };
            let counterparty = match recipient {
                Some(recipient) => Some(recipient),
                None => (store.pending_redrives(subwallet)?.iter())
                    .find(|r| r.activity_id == artifact.activity)
                    .and_then(|r| super::shielded_unsent::summary(&r.st_bytes).2),
            };
            let row = dispatched_row(artifact, status, counterparty);
            match kept {
                Some(kept) => ShieldedActivityEntry {
                    note_cmxs: Vec::new(),
                    ..super::shielded_kept::refine(kept, &row)
                },
                None => row,
            }
        }
    };
    if let Some(details) = details {
        apply_dispatch_details(&mut row, details);
    }
    if row.note_cmxs.is_empty()
        && let Some(kept) = kept
        && compute_activity_id(&kept.note_cmxs) == artifact.activity
    {
        row.note_cmxs.clone_from(&kept.note_cmxs);
    }
    if row.note_cmxs.is_empty()
        && let Some(record) = store.pending_redrives(subwallet)?.into_iter().find(|r| {
            r.activity_id == artifact.activity
                && Some(transition_hash(&r.st_bytes)) == artifact.st_hash
        })
    {
        row.note_cmxs = super::shielded_release::spend_output_commitments(&record.st_bytes);
    }
    store.save_activity(subwallet, &row)?;
    Ok(true)
}

pub(super) fn apply_dispatch_details(row: &mut ShieldedActivityEntry, details: DispatchActivity) {
    if let Some(token) = details.token {
        row.kind = Kind::TokenShieldedTransfer;
        row.counterparty = Some(token);
    } else if details.counterparty.is_some() {
        row.counterparty = details.counterparty;
    }
    if details.memo.is_some() {
        row.memo = details.memo;
    }
    row.amount = details.amount;
    row.fee = details.fee;
}

/// Saves a pending history row for the spend of `artifact` the 0.1 build
/// stored, under its activity, while the journal has it open and the
/// library holds its record of a note spend (the same transition), if the
/// store has no row of it. The library keeps its rows in memory only, so
/// after the upgrade and after each restart the spend has none: its release
/// would fail nothing ([`spend_outcome`] reads none) and its payment would
/// leave the history. A spend the journal settled or marked
/// [`FREED_UNKNOWN`], or whose record the library no longer holds, gets
/// none. `true` when one was saved.
pub(super) fn keep_import_row<S: ShieldedStore>(
    store: &mut S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<bool, S::Error> {
    if !imported(artifact) || freed_unknown(artifact) {
        return Ok(false);
    }
    let record = (store.pending_redrives(subwallet)?.into_iter()).find(|r| {
        r.activity_id == artifact.activity && Some(transition_hash(&r.st_bytes)) == artifact.st_hash
    });
    let Some(record) = record.filter(|r| !r.nullifiers.is_empty()) else {
        return Ok(false);
    };
    if store
        .get_activity_by_entry_id(subwallet, &artifact.activity)?
        .is_some()
    {
        return Ok(false);
    }
    let mut entry = import_row(artifact, Status::Pending, record.nullifiers);
    entry.note_cmxs = super::shielded_release::spend_output_commitments(&record.st_bytes);
    store.save_activity(subwallet, &entry)?;
    Ok(true)
}

/// The status of the history row of `artifact`, a spend the 0.1 build
/// stored with its transition, that the journal settled: failed for
/// `not_executed`, confirmed for `executed`. `None` for any other artifact,
/// an open or archived one (never shown) included.
fn settled_import_status(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> Option<Status> {
    if artifact.origin != ArtifactOrigin::ImportedRedrive || artifact.st_hash.is_none() {
        return None;
    }
    match artifact.status {
        ArtifactStatus::NotExecuted => Some(Status::Failed),
        ArtifactStatus::Executed => Some(Status::Confirmed),
        _ => None,
    }
}

/// Saves the history row of the spend of `artifact` the 0.1 build stored
/// and the journal settled, under its activity: failed for `not_executed`,
/// confirmed for `executed` ([`settled_import_status`]), never pending,
/// while the library holds nothing of it, if the store has no row of it.
/// The library keeps its rows in memory only, so after each restart the
/// settled spend has none and would leave the history. The row settles
/// nothing again: the journal reads the outcomes of open artifacts only
/// ([`settle_outcomes`]). `true` when one was saved.
pub(super) fn keep_settled_import_row<S: ShieldedStore>(
    store: &mut S,
    subwallet: SubwalletId,
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
) -> Result<bool, S::Error> {
    let Some(status) = settled_import_status(artifact) else {
        return Ok(false);
    };
    if holds_activity(&*store, subwallet, &artifact.activity)? {
        return Ok(false);
    }
    if store
        .get_activity_by_entry_id(subwallet, &artifact.activity)?
        .is_some()
    {
        return Ok(false);
    }
    let nullifiers = artifact.selected.iter().map(|(n, _)| *n).collect();
    store.save_activity(subwallet, &import_row(artifact, status, nullifiers))?;
    Ok(true)
}

/// The history row the engine keeps for the spend of imported `artifact`,
/// reading `status`, `nullifiers` the notes it took.
fn import_row(
    artifact: &dw_appdb::dispatch::ShieldedArtifact,
    status: Status,
    nullifiers: Vec<[u8; 32]>,
) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: artifact.activity,
        kind: Kind::ShieldedSpend,
        direction: Direction::Out,
        amount: 0,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status,
        created_at_ms: artifact.at.saturating_mul(1000),
        min_note_position: None,
        note_cmxs: Vec::new(),
        spent_nullifiers: nullifiers,
    }
}

/// Flags spent each nullifier of `wallet`'s marked spends (DEC-1057) whose
/// note the library's store reads spent, in any of the wallet's bound
/// accounts, and clears each marker all of whose are; at each pass's end.
/// The store reads a note spent only on a proved scan, a spend's proved
/// result, or a restore of what those persisted, the evidence the
/// persister's tap feeds. This covers a spent note whose changeset the tap
/// did not turn into a flag: the persister refused it, the tap's journal
/// write failed, or the note was restored spent (a restore queues no
/// changeset). A nullifier the store reads unspent, or does not hold, stays
/// as it is.
pub(crate) async fn note_store_spent_marks(
    leases: &super::lease::LeaseTable,
    coordinator: &NetworkShieldedCoordinator,
    wallet: WalletId,
) {
    let markers = match leases.unrecorded_spends(wallet).await {
        Ok(markers) => markers,
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded spend markers could not be read");
            return;
        }
    };
    let marked: BTreeSet<[u8; 32]> = (markers.iter())
        .flat_map(|m| m.nullifiers.iter())
        .filter(|(_, spent)| !spent)
        .map(|(nullifier, _)| *nullifier)
        .collect();
    if marked.is_empty() {
        return;
    }
    let mut subwallets: BTreeSet<SubwalletId> = (coordinator.registered_subwallets().await)
        .into_iter()
        .filter(|s| s.wallet_id == wallet.0)
        .collect();
    subwallets.insert(SubwalletId::new(wallet.0, SHIELDED_ACCOUNT));
    let spent: Vec<[u8; 32]> = {
        let store = coordinator.store().read().await;
        (subwallets.into_iter())
            .filter_map(|s| match store.get_all_notes(s) {
                Ok(notes) => Some(notes),
                Err(e) => {
                    tracing::warn!(wallet_id = %wallet, error = %e, "the shielded notes could not be read");
                    None
                }
            })
            .flatten()
            .filter(|note| note.is_spent && marked.contains(&note.nullifier))
            .map(|note| note.nullifier)
            .collect()
    };
    if !spent.is_empty() {
        leases.note_spent_nullifiers_off_thread(wallet, spent).await;
    }
}

/// Whether the library holds a record or a reserved note of `activity`.
fn holds_activity<S: ShieldedStore>(
    store: &S,
    subwallet: SubwalletId,
    activity: &[u8; 32],
) -> Result<bool, S::Error> {
    Ok(
        (store.pending_redrives(subwallet)?.iter()).any(|r| r.activity_id == *activity)
            || (store.stale_pending_spends(subwallet)?.iter())
                .any(|(_, _, a, _)| a.as_ref() == Some(activity)),
    )
}

/// Whether the library reports an outcome of one of `wallet`'s open
/// artifacts that [`settle_outcomes`] has not read into the journal yet,
/// a pending row of an imported spend the library holds nothing of and an
/// unknown one not yet marked [`FREED_UNKNOWN`] included ([`spend_outcome`]
/// reads both), and a pending row of a dispatched one whose outputs a scan
/// found ([`confirm_by_outputs`]); never one so marked, which reads nothing. A create
/// [`settle_outcomes`] left unresolved ([`CREATE_SPENT`]) whose row reads
/// confirmed is read once the journal marks it consumed or its
/// registration's proof in `appdb` reads consumed
/// ([`spent_create_consumed`]); until then a padded create's refund may
/// still be owed. The mark outlives the wallet's app rows, so it reads for
/// a wallet whose removal stopped before the journal archived it. `None`
/// when the journal is not ready, or the artifacts, a history row, what the
/// library holds, the marks or such a proof cannot be read.
pub(super) async fn reported_outcome(
    leases: &super::lease::LeaseTable,
    coordinator: &NetworkShieldedCoordinator,
    appdb: &Arc<dw_appdb::AppDb>,
    wallet: WalletId,
) -> Option<bool> {
    if !leases.journal_ready() {
        return None;
    }
    let artifacts = leases.shielded_artifacts(wallet).await.ok()?;
    let mut spent_creates = Vec::new();
    {
        let store = coordinator.store().read().await;
        for artifact in artifacts.iter().filter(|a| open_artifact(a)) {
            let subwallet = SubwalletId::new(wallet.0, artifact.source_account);
            let row = store
                .get_activity_by_entry_id(subwallet, &artifact.activity)
                .ok()?;
            let reported = match row.map(|e| e.status) {
                _ if freed_unknown(artifact) => false,
                Some(Status::Confirmed) if spent_create(artifact) => {
                    spent_creates.extend(artifact.st_hash);
                    false
                }
                Some(Status::Confirmed | Status::Failed) => true,
                Some(Status::Pending) => {
                    !holds_activity(&*store, subwallet, &artifact.activity).ok()?
                        && (imported(artifact)
                            || scanned_outputs(&*store, subwallet, artifact)
                                .ok()?
                                .is_some())
                }
                Some(Status::Unknown) => imported(artifact),
                _ => false,
            };
            if reported {
                return Some(true);
            }
        }
    }
    if spent_creates.is_empty() {
        return Some(false);
    }
    let marked = (leases.consumed_creates(wallet, spent_creates.clone()).await).ok()?;
    spent_creates.retain(|st_hash| !marked.contains(st_hash));
    if spent_creates.is_empty() {
        return Some(false);
    }
    let consumed = spent_create_consumed(appdb, wallet, spent_creates).await?;
    Some(!consumed)
}

/// Whether `artifact` is a create [`settle_outcomes`] settled
/// [`CREATE_SPENT`], left to its registration's evidence.
fn spent_create(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    artifact.kind == Some(ArtifactKind::IdentityCreate) && artifact.status == CREATE_SPENT.0
}

/// Whether the registration proof ([`dw_appdb::dp_registration_proved`]) of
/// every create in `st_hashes` reads consumed: its notes are spent, and
/// its execution is unattributed. No proof, or any other, is `false`; a proof that
/// cannot be read is `None`.
async fn spent_create_consumed(
    appdb: &Arc<dw_appdb::AppDb>,
    wallet: WalletId,
    st_hashes: Vec<[u8; 32]>,
) -> Option<bool> {
    let appdb = Arc::clone(appdb);
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let read = tokio::task::spawn_blocking(move || {
        st_hashes.iter().try_fold(true, |all, st_hash| {
            let key = dw_appdb::dp_registration_proved(&hex::encode(st_hash));
            Ok::<_, dw_appdb::AppDbError>(
                all && appdb.setting(&scope, &key)?.as_deref() == Some("consumed"),
            )
        })
    });
    read.await.ok()?.ok()
}

/// Whether an artifact waits for the library's outcome: registered, or
/// unresolved and recorded, with the transition it names.
fn open_artifact(artifact: &dw_appdb::dispatch::ShieldedArtifact) -> bool {
    artifact.st_hash.is_some()
        && matches!(
            artifact.status,
            ArtifactStatus::Registered | ArtifactStatus::Unresolved { unrecorded: false }
        )
}

/// Marks the fork's held spends (`shielded_spend_dispositions`, unread by
/// upstream) as spends of unknown result before the session is handed out
/// (DEC-1057). An unreadable row holds its wallet for the session; an
/// unreadable wallet id or table holds every wallet.
pub(crate) async fn import_fork_holds(session: &NetworkSession) {
    let path = session.data_dir().join(SHIELDED_DB_FILE);
    let read = (session.rt)
        .spawn_blocking(move || read_fork_holds(&path))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    match read {
        Ok((holds, unreadable)) => {
            if !unreadable.is_empty() {
                tracing::error!(
                    wallets = unreadable.len(),
                    "a fork-held shielded spend could not be read; its wallet is held"
                );
                session.leases.hold_fork_wallets(Some(unreadable));
            }
            session.leases.import_fork_holds(holds).await;
        }
        Err(e) => {
            tracing::error!(error = %e, "the fork's held shielded spends could not be read; every wallet is held");
            session.leases.hold_fork_wallets(None);
        }
    }
}

/// Every row of the fork's dispositions that holds notes, and the wallets of
/// those that do not read. None with no store or no table. Read only. A row
/// with no nullifiers holds nothing (`not_executed`, or acknowledged), nor
/// does one `released_by_scan`: a purge left it to the next completed scan,
/// and upstream's purge leaves it as it is.
fn read_fork_holds(
    path: &std::path::Path,
) -> Result<(Vec<dw_appdb::dispatch::ForkHold>, BTreeSet<WalletId>), String> {
    use rusqlite::OpenFlags;
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(Default::default());
    }
    let db = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    fork_holds_in(&db)
}

/// [`read_fork_holds`] on an open connection to the store.
pub(super) fn fork_holds_in(
    db: &rusqlite::Connection,
) -> Result<(Vec<dw_appdb::dispatch::ForkHold>, BTreeSet<WalletId>), String> {
    use rusqlite::types::Value;
    let columns: Vec<String> = db
        .prepare("SELECT name FROM pragma_table_info('shielded_spend_dispositions')")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())?;
    if columns.is_empty() {
        return Ok(Default::default());
    }
    let released = if columns.iter().any(|c| c == "released_by_scan") {
        " AND released_by_scan IS NOT 1"
    } else {
        ""
    };
    let mut stmt = db
        .prepare(&format!(
            "SELECT wallet_id, st_hash, activity_id, nullifiers FROM shielded_spend_dispositions \
             WHERE (nullifiers IS NULL OR length(nullifiers) > 0){released}"
        ))
        .map_err(|e| e.to_string())?;
    let rows: Vec<[Value; 4]> = stmt
        .query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))
        .and_then(|rows| rows.collect())
        .map_err(|e| e.to_string())?;
    let key = |v: &Value| match v {
        Value::Blob(b) => <[u8; 32]>::try_from(b.as_slice()).ok(),
        _ => None,
    };
    let (mut holds, mut unreadable) = (Vec::new(), BTreeSet::new());
    for [wallet, st_hash, activity, nullifiers] in &rows {
        let wallet = key(wallet).ok_or("a fork-held spend's wallet is malformed")?;
        let nullifiers = match nullifiers {
            Value::Blob(b) => match b.as_chunks::<32>() {
                (chunks, []) => Some(chunks.to_vec()),
                _ => None,
            },
            _ => None,
        };
        match (key(st_hash), key(activity), nullifiers) {
            (Some(st_hash), Some(activity), Some(nullifiers)) => {
                holds.push(dw_appdb::dispatch::ForkHold {
                    wallet,
                    st_hash,
                    activity,
                    nullifiers,
                });
            }
            _ => {
                unreadable.insert(WalletId(wallet));
            }
        }
    }
    Ok((holds, unreadable))
}

/// Whether wallet `id` holds a spend whose result is not known, stored by
/// the library: a record for its identical-bytes redrive (every row of the
/// wallet in `shielded_pending_spends`, rehydrated at the store's open), or
/// a note reserved by a built spend (`stale_pending_spends`), which the
/// library holds until a scan finds it spent or the prune proves its anchor
/// pruned. Removing the wallet from the manager would delete both (DEC-1046,
/// `PlatformRuntime::remove_from_manager`). No coordinator: nothing is
/// purged, so nothing is held. A store that cannot be read holds.
pub(crate) async fn holds_stored_spends(manager: &Manager, id: WalletId) -> bool {
    let Some(coordinator) = manager.shielded_coordinator().await else {
        return false;
    };
    let mut subwallets: BTreeSet<SubwalletId> = (coordinator.registered_subwallets().await)
        .into_iter()
        .filter(|s| s.wallet_id == id.0)
        .collect();
    subwallets.insert(SubwalletId::new(id.0, SHIELDED_ACCOUNT));
    let store = coordinator.store().read().await;
    let Ok(stored) = store.pending_redrives_for_wallet(id.0) else {
        return true;
    };
    if !stored.is_empty() {
        return true;
    }
    (subwallets.into_iter()).any(|s| {
        store
            .stale_pending_spends(s)
            .map_or(true, |r| !r.is_empty())
    })
}

/// Whether wallet `id` holds a spend whose result is not known: one the
/// library stored ([`holds_stored_spends`]), one the engine marked because
/// the library kept no record of it (DEC-1057, read fail closed; the fork's
/// held spends among them, [`import_fork_holds`]), or one whose outcome the
/// library reports and the journal has not read yet ([`reported_outcome`];
/// an unread journal or a read that fails holds): the library keeps that
/// outcome in memory only, so a removal would lose it before a pass reads
/// it. Close Wallet, an in-app network close and a restore's rollback
/// refuse such a wallet (`shielded_spend_unresolved`). `appdb` keeps the
/// registrations' proofs [`reported_outcome`] reads.
pub(crate) async fn holds_unresolved(
    leases: &super::lease::LeaseTable,
    manager: &Manager,
    appdb: &Arc<dw_appdb::AppDb>,
    id: WalletId,
) -> bool {
    if holds_stored_spends(manager, id).await || leases.marks_unrecorded(id).await {
        return true;
    }
    match manager.shielded_coordinator().await {
        Some(coordinator) => reported_outcome(leases, &coordinator, appdb, id).await != Some(false),
        None => false,
    }
}

/// Why the user's removal of wallet `id` is refused, if it is (Q86 Q-PURGE
/// C2): whenever [`holds_unresolved`] holds, as for Close Wallet, and
/// whenever `shielded.sqlite` has a `shielded_pending_spends` row of the
/// wallet. The disk read covers a store not opened this session (no
/// coordinator: [`holds_unresolved`] sees no stored spend there, and the
/// store's next open would rehydrate the row for a re-import) and a row the
/// open did not load; the library's purge deletes exactly these rows
/// (`file_store.rs` `purge_wallet`). A store that cannot be read holds.
///
/// A fork disposition the open's drain moved into the journal
/// (`shielded_drained_hold`) does not hold: the removal leaves those rows
/// (`erase_wallet`), a later bind of the wallet holds its notes again
/// ([`sync_drained_holds`]), and the dispatch hook refuses any spend of them.
///
/// `CarriedOver` when a confirmation alone does not clear it: a DEC-1057 or
/// fork-held mark, a marker, journal, outcome or store that does not read,
/// or a row on disk the open store did not load (a damaged record the
/// library keeps but never re-sends) ([`ShieldedHold`]). `InFlight`
/// otherwise.
///
/// With no coordinator the journal on disk is read too (#925): an artifact
/// the dispatch registered after the library stored its record holds once
/// the library has resolved and dropped that record, until a pass settles
/// it. An open artifact is `InFlight`; any other unsettled one, a marker,
/// or a journal that does not read is `CarriedOver`.
pub(crate) async fn removal_hold(
    session: &NetworkSession,
    manager: &Manager,
    appdb: &Arc<dw_appdb::AppDb>,
    id: WalletId,
) -> Option<crate::ShieldedHold> {
    let path = session.data_dir().join(SHIELDED_DB_FILE);
    let on_disk = (session.rt)
        .spawn_blocking(move || stored_on_disk(&path, id))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    if let Err(e) = &on_disk {
        tracing::warn!(wallet_id = %id, error = %e, "the stored shielded spends could not be read; the removal is refused");
    }
    let coordinator = manager.shielded_coordinator().await;
    let journal = match coordinator {
        Some(_) => Ok(JournalHolds::default()),
        None => {
            let dir = session.data_dir().to_path_buf();
            (session.rt)
                .spawn_blocking(move || super::restore_hold::journal_holds(&dir, id))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r)
        }
    };
    if let Err(e) = &journal {
        tracing::warn!(wallet_id = %id, error = %e, "the dispatch journal could not be read; the removal is refused");
    }
    let leases = &session.leases;
    if !holds_unresolved(leases, manager, appdb, id).await
        && on_disk == Ok(false)
        && journal == Ok(JournalHolds::default())
    {
        return None;
    }
    let (unread, unloaded) = match coordinator {
        Some(coordinator) => (
            reported_outcome(leases, &coordinator, appdb, id)
                .await
                .is_none(),
            on_disk == Ok(true) && !holds_stored_spends(manager, id).await,
        ),
        None => (false, false),
    };
    let carried = journal.as_ref().map_or(true, |j| j.marked || j.unsettled);
    Some(
        if on_disk.is_err() || carried || unread || unloaded || leases.marks_unrecorded(id).await {
            crate::ShieldedHold::CarriedOver
        } else {
            crate::ShieldedHold::InFlight
        },
    )
}

/// Tests: the data directories whose next [`stored_on_disk`] read fails.
#[cfg(test)]
pub(crate) static FAIL_DISK_READ_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Whether `shielded.sqlite` at `path` has a `shielded_pending_spends` row of
/// `wallet`. None with no store or no table. Read only.
fn stored_on_disk(path: &std::path::Path, wallet: WalletId) -> Result<bool, String> {
    use rusqlite::OpenFlags;
    #[cfg(test)]
    if (path.parent()).is_some_and(|dir| crate::keys::take_test_failure(&FAIL_DISK_READ_IN, dir)) {
        return Err("test: the shielded store does not read".into());
    }
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    let db = rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    pending_rows_in(&db, Some(wallet))
}

/// Whether the store open on `db` has a `shielded_pending_spends` row of
/// `wallet`, or of any wallet. None with no table.
pub(super) fn pending_rows_in(
    db: &rusqlite::Connection,
    wallet: Option<WalletId>,
) -> Result<bool, String> {
    let table: bool = db
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master \
             WHERE type = 'table' AND name = 'shielded_pending_spends')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !table {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM shielded_pending_spends \
         WHERE ?1 IS NULL OR wallet_id = ?1)",
        [wallet.map(|w| w.0.to_vec())],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// After this long a drain logs that a shielded pass in flight is still
/// running ([`drain_passes`]), and keeps waiting.
pub(crate) const SHIELDED_PASS_DRAIN: Duration = Duration::from_secs(10);

/// Waits until no shielded pass is in flight (the drain of a lock, of a
/// revocation and of the close, `drain_shielded_pass`); a spend's network
/// call is not waited for (`shielded_spends`). A pass ends on its own,
/// every wait in it bounded at the pin:
/// - each SDK call (the anchors' fetch, the note sync's chunk fetches, a
///   redrive's `st.broadcast(sdk, None)`) under the SDK's default request
///   settings: every attempt cut at 10 s over the whole attempt
///   (rs-dapi-client `request_settings.rs:9`, `dapi_client.rs:1198`), at
///   most `retries` + 1 = 4 attempts (rs-sdk `sdk.rs:89`,
///   `dapi_client.rs:1086`);
/// - a proof's unknown quorum: the engine's context provider waits for SPV
///   up to `UNKNOWN_QUORUM_WAIT` (120 s, `trust.rs`), and the trusted
///   provider's HTTP lookup is cut at 30 s
///   (rs-sdk-trusted-context-provider `provider.rs:230`);
/// - the number of calls: the note sync's chunks (the pool's size), at
///   most 3 broadcasts per stored spend, and per wallet holding a refused
///   first send, one anchors read and one nullifier read per batch of
///   whole spends, at most 100 nullifiers each unless one spend alone has
///   more (`shielded_release`).
///
/// A close stops the scan of a pass that can settle no payment instead
/// ([`end_scans_at_close`]).
///
/// The worst case is therefore a pass's call count times about 160 s; on
/// a reachable network a pass takes seconds (testnet, 6,430 notes: about 1
/// s).
///
/// The dispatch hook refuses meanwhile ([`HookFence`]).
pub(crate) async fn drain_passes(passes: &tokio::sync::RwLock<()>, fence: &HookFence) {
    fence.draining.fetch_add(1, Ordering::SeqCst);
    fence.drains.fetch_add(1, Ordering::SeqCst);
    let _draining = Draining(&fence.draining);
    // One acquire, kept across the log: its place in the lock's queue too.
    let write = passes.write();
    tokio::pin!(write);
    tokio::select! {
        _ = &mut write => return,
        () = tokio::time::sleep(SHIELDED_PASS_DRAIN) => {}
    }
    // Also on stderr, as the phone shell's lock lines are: a device log then explains a long
    // "lock finished".
    tracing::warn!("a shielded sync pass is still running; the drain waits for its end");
    eprintln!("dw-engine: a shielded sync pass is still running; the drain waits for its end");
    let waited = std::time::Instant::now();
    drop(write.await);
    tracing::info!("the shielded sync pass ended; the drain is done");
    eprintln!(
        "dw-engine: the shielded sync pass ended {} ms later; the drain is done",
        waited.elapsed().as_millis()
    );
}

/// How long a spend waits for a pass in flight before it holds the passes
/// off ([`hold_passes`]); a pass scanning a large pool takes seconds.
const SPEND_PASS_WAIT: Duration = Duration::from_secs(60);

/// How long a pass's scan may read nothing before a read that waits for the
/// note store ends it ([`past_a_stalled_scan`]). Past the longest a
/// node gets for one answer: its connection's limit and then the request's.
pub(crate) const SCAN_STALLS: Duration = Duration::from_secs(15);

/// How long a first bind waits for a pass in flight before it answers
/// "not bound yet" (`PwShielded::bind`).
const BIND_PASS_WAIT: Duration = Duration::from_secs(5);

/// How long in all a spend waits for passes in flight while a move's
/// background refresh is asked for and not ended: that refresh is the
/// earlier move's own pass, which the spend waits out.
const REFRESH_PASS_WAIT: Duration = Duration::from_secs(300);

/// The background passes a waiting spend or quote may take the turn of
/// (#2295), per session ([`super::runtime::PlatformRuntime::shielded_pass_preempt`]).
#[derive(Default)]
pub(crate) struct PassPreempt {
    /// The preemptible passes in flight: more than one while passes overlap
    /// before the library's slot.
    active: Vec<Arc<super::trust::Preempt>>,
    /// The passes in the library's scan that may end for a read that waits,
    /// and since when: of those that yield to a spend, the ones that can settle
    /// no payment ([`settles_nothing`]), over accounts looked through before in
    /// this session. Before that a read has nothing to say of the balance, and
    /// who asks would take "not ready" for an answer.
    scanning: Vec<(Arc<super::trust::Preempt>, tokio::time::Instant)>,
    /// A scan ended for a read, and no background pass has run its course
    /// since: the next one does. Reads that come every few seconds, on a
    /// network that answers slowly, so never keep the sync from ending. It may
    /// still end for a spend or a quote, as ever.
    cut_for_a_read: bool,
    /// Spends waiting in [`hold_passes`] and quotes in [`on_pool_notes`],
    /// and how many of them ask the passes for their turn (none while a
    /// move's refresh is asked for).
    waiting: usize,
    asking: usize,
    /// The passes in flight a close may stop ([`end_scans_at_close`]), and
    /// whether it did: no such pass starts any more.
    closable: Vec<Arc<super::trust::Preempt>>,
    closing: bool,
    /// A spend or a quote ended a quorum wait of a preemptible pass, or a
    /// scan that had committed a batch (a stop throws its notes away):
    /// background passes run to their end until one of them takes the
    /// library's slot, so a run of spends or quotes cannot starve the sync.
    /// A scan stopped before its first batch owes none: it lost nothing, and
    /// the next pass that meets the same stalled node is stopped too.
    owed_a_full_pass: bool,
}

/// A spend waiting in [`hold_passes`], or a quote in [`on_pool_notes`] for
/// as long as it runs: meanwhile, a preemptible pass's wait for a quorum SPV has not
/// verified ends ([`super::trust::Preempt`]), and so does its library scan
/// ([`PassTurn::scan`]). Not while a move's background refresh is asked
/// for (#1877): the call waits that out as before.
struct SpendWaits<'a> {
    session: &'a NetworkSession,
    asks: bool,
}

impl<'a> SpendWaits<'a> {
    fn enter(session: &'a NetworkSession) -> Self {
        let asks = !session.platform.shielded_refreshes.active();
        let mut state = super::runtime::guard(&session.platform.shielded_pass_preempt);
        state.waiting += 1;
        if asks {
            state.asking += 1;
            state.active.iter().for_each(|p| p.ask());
        }
        Self { session, asks }
    }
}

impl Drop for SpendWaits<'_> {
    fn drop(&mut self) {
        let mut state = super::runtime::guard(&self.session.platform.shielded_pass_preempt);
        state.waiting -= 1;
        if self.asks {
            state.asking -= 1;
            if state.asking == 0 {
                state.active.iter().for_each(|p| p.withdraw());
            }
        }
    }
}

/// The close (#3242): stops the library's scan of each pass in flight that
/// can settle no payment ([`settles_nothing`]), and starts no other. What
/// the cut scan read is not published: the next start scans it again. A pass
/// over a payment of unknown result is waited for as before
/// ([`drain_passes`]), and so is the request in flight of a watched token's
/// pool.
pub(crate) fn end_scans_at_close(session: &NetworkSession) {
    let mut state = super::runtime::guard(&session.platform.shielded_pass_preempt);
    state.closing = true;
    state.closable.iter().for_each(|p| p.end());
}

/// Whether a pass over `wallets` can settle no spend of the Shielded
/// balance: none has a result that is not known ([`holds_unresolved`]) or
/// not settled in the journal (one Platform proved before the app ended
/// settles on the next whole scan), and none is `orphaned`. What cannot be
/// read counts as one. It stays so while the caller holds `shielded_spends`:
/// a spend is dispatched and recorded only under its own hold of it
/// ([`hold_passes`]).
async fn settles_nothing(
    session: &NetworkSession,
    manager: &Manager,
    wallets: &BTreeSet<[u8; 32]>,
    orphaned: &[OrphanedDispatch],
) -> bool {
    let Ok(live) = session.live() else {
        return false;
    };
    if !orphaned.is_empty() {
        return false;
    }
    for wallet in wallets.iter().copied().map(WalletId) {
        if holds_unresolved(&session.leases, manager, &live.appdb, wallet).await {
            return false;
        }
        let Ok(artifacts) = session.leases.unarchived_shielded_artifacts(wallet).await else {
            return false;
        };
        // No pass settles an imported spend of unknown result, or a create
        // its registration's evidence does.
        let settles = |a| open_artifact(a) && !freed_unknown(a) && !spent_create(a);
        if artifacts.iter().any(settles) {
            return false;
        }
    }
    true
}

/// When the library's scan that runs now counts as stalled: [`SCAN_STALLS`]
/// after it began, or after its last batch. `None` while no scan runs that
/// ends for a read.
fn scan_stalls_at(session: &NetworkSession) -> Option<tokio::time::Instant> {
    let scans = super::runtime::guard(&session.platform.shielded_pass_preempt);
    stalls_at(session, &scans)
}

fn stalls_at(session: &NetworkSession, scans: &PassPreempt) -> Option<tokio::time::Instant> {
    let began = scans.scanning.iter().map(|(_, since)| *since).min()?;
    let last = session.hub.last_shielded_batch().max(Some(began))?;
    Some(last + session.platform.scan_stalls())
}

/// Ends the library's scan for the reads that wait for it, if it has stalled.
fn end_a_stalled_scan(session: &NetworkSession) {
    let mut state = super::runtime::guard(&session.platform.shielded_pass_preempt);
    if stalls_at(session, &state).is_none_or(|at| at > tokio::time::Instant::now()) {
        return;
    }
    let scans = std::mem::take(&mut state.scanning);
    state.cut_for_a_read = true;
    scans.iter().for_each(|(pass, _)| pass.end());
    tracing::info!("a shielded scan that read nothing ended for a read that waits");
}

/// Tests: the spends waiting in [`hold_passes`] and the quotes in
/// [`on_pool_notes`].
#[cfg(test)]
pub(crate) fn spends_waiting(session: &NetworkSession) -> usize {
    super::runtime::guard(&session.platform.shielded_pass_preempt).waiting
}

/// Tests: the preemptible passes in flight.
#[cfg(test)]
pub(crate) fn preemptible_passes(session: &NetworkSession) -> usize {
    super::runtime::guard(&session.platform.shielded_pass_preempt)
        .active
        .len()
}

/// Tests: what the end of a pass with a result does, after a scan that was
/// `stopped` or one that ended by itself.
#[cfg(test)]
pub(crate) fn a_pass_ends(session: &NetworkSession, stopped: bool) {
    let turn = PassTurn {
        session,
        preempt: None,
        reads: false,
        owed: false,
        stopped: AtomicBool::new(stopped),
    };
    turn.ran_its_course();
}

/// Tests: [`PassPreempt::cut_for_a_read`], set to `to` from what it was; a
/// stand-in scan reports nothing, so no pass over one runs its course.
#[cfg(test)]
pub(crate) fn set_cut_for_a_read(session: &NetworkSession, to: bool) -> bool {
    let mut state = super::runtime::guard(&session.platform.shielded_pass_preempt);
    std::mem::replace(&mut state.cut_for_a_read, to)
}

/// A pass's preemptible read phases (#2295). Only a background pass
/// (periodic, on a receive, or a check's) with no stored spend to redrive, while no
/// move's refresh is asked for, and not owed a full pass, is preemptible.
/// Any pass that [`settles_nothing`] ends at a close. Only one that is both
/// ends for a read ([`end_a_stalled_scan`]).
struct PassTurn<'a> {
    session: &'a NetworkSession,
    preempt: Option<Arc<super::trust::Preempt>>,
    /// Its scan may end for a read.
    reads: bool,
    owed: bool,
    /// Its scan was stopped.
    stopped: AtomicBool,
}

impl<'a> PassTurn<'a> {
    /// `None` for a `closable` pass once the session closes.
    fn enter(
        session: &'a NetworkSession,
        preemptible: bool,
        closable: bool,
        established: bool,
    ) -> Option<Self> {
        let preemptible = preemptible && !session.platform.shielded_refreshes.active();
        let mut state = super::runtime::guard(&session.platform.shielded_pass_preempt);
        if closable && state.closing {
            return None;
        }
        let owed = preemptible && state.owed_a_full_pass;
        let yields = preemptible && !owed;
        let reads = yields && closable && established && !state.cut_for_a_read;
        let preempt = (yields || closable).then(|| {
            let preempt = Arc::new(super::trust::Preempt::default());
            if yields {
                if state.asking > 0 {
                    preempt.ask();
                }
                state.active.push(Arc::clone(&preempt));
            }
            if closable {
                state.closable.push(Arc::clone(&preempt));
            }
            preempt
        });
        Some(Self {
            session,
            preempt,
            reads,
            owed,
            stopped: AtomicBool::new(false),
        })
    }

    /// Right before the library's call, with no await until its slot: an
    /// owed pass that takes the slot (none holds it) pays the debt. One that
    /// will lose it to another pass, or never reaches it, leaves the debt.
    fn takes_the_slot(&self, manager: &Manager) {
        if self.owed && !manager.shielded_sync().is_syncing() {
            super::runtime::guard(&self.session.platform.shielded_pass_preempt).owed_a_full_pass =
                false;
        }
    }

    async fn scope<F: Future>(&self, fut: F) -> F::Output {
        match &self.preempt {
            Some(preempt) => super::trust::Preempt::scope(Arc::clone(preempt), fut).await,
            None => fut.await,
        }
    }

    /// The library's scan, which holds the note store from its start to its
    /// end, network reads included (a node that does not answer holds it for
    /// minutes): stopped once a call asks for the turn, or a close, as the
    /// pass's quorum waits end. Upstream's stop ends the scan at its next batch; one that
    /// had committed a batch owes a full pass (`owed_a_full_pass`).
    async fn scan<F: Future + Unpin>(&self, mut scan: F, stop: impl FnOnce()) -> F::Output {
        let Some(preempt) = &self.preempt else {
            return scan.await;
        };
        let batches = self.session.hub.shielded_batches();
        if self.reads {
            (super::runtime::guard(&self.session.platform.shielded_pass_preempt).scanning)
                .push((Arc::clone(preempt), tokio::time::Instant::now()));
        }
        tokio::select! {
            biased;
            out = &mut scan => out,
            () = preempt.asked() => {
                if self.session.hub.shielded_batches() != batches {
                    preempt.cut_a_progressing_scan();
                }
                self.stopped.store(true, Ordering::Release);
                (self.session.platform.shielded_behind).store(true, Ordering::Release);
                stop();
                scan.await
            }
        }
    }

    /// The pass's scan ran to its end, or failed by itself: reads may end a
    /// later one again, and the account is no longer behind for a cut. After a
    /// failure the status says that instead, as without one before: a device
    /// that is offline shows a balance that may be old, never an endless sync.
    fn ran_its_course(&self) {
        if !self.stopped.load(Ordering::Acquire) {
            super::runtime::guard(&self.session.platform.shielded_pass_preempt).cut_for_a_read =
                false;
            (self.session.platform.shielded_behind).store(false, Ordering::Release);
        }
    }
}

impl Drop for PassTurn<'_> {
    fn drop(&mut self) {
        let Some(preempt) = &self.preempt else {
            return;
        };
        let mut state = super::runtime::guard(&self.session.platform.shielded_pass_preempt);
        state.active.retain(|p| !Arc::ptr_eq(p, preempt));
        state.scanning.retain(|(p, _)| !Arc::ptr_eq(p, preempt));
        state.closable.retain(|p| !Arc::ptr_eq(p, preempt));
        state.owed_a_full_pass |= preempt.cut_a_wait();
    }
}

/// Tests: run at each preemptible phase of [`pass`], inside its scope.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassPhase {
    Anchors,
    Sync,
}

#[cfg(test)]
pub(crate) type PassProbe =
    Box<dyn FnOnce() -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

#[cfg(test)]
async fn run_probe(session: &NetworkSession, phase: PassPhase) {
    let probe = {
        let mut probes = super::runtime::guard(&session.platform.pass_probes);
        let next = probes.iter().position(|(p, _)| *p == phase);
        next.and_then(|i| probes.remove(i)).map(|(_, probe)| probe)
    };
    if let Some(probe) = probe {
        probe().await;
    }
}

/// Holds the shielded passes off, from a spend's library call until the
/// library's call has returned and its outcome is read; `platform.unavailable`
/// (retry) when a pass in flight does not end within [`SPEND_PASS_WAIT`], or
/// [`REFRESH_PASS_WAIT`] while a move's background refresh is asked for.
pub(super) async fn hold_passes(
    session: &NetworkSession,
) -> Result<tokio::sync::RwLockWriteGuard<'_, ()>, ShieldedError> {
    let _waits = SpendWaits::enter(session);
    let held = async {
        let spends = session.platform.shielded_spends.write();
        tokio::pin!(spends);
        if let Ok(held) = tokio::time::timeout(SPEND_PASS_WAIT, &mut spends).await {
            return Ok(held);
        }
        if !session.platform.shielded_refreshes.active() {
            return Err(PlatformError::Unavailable.into());
        }
        (tokio::time::timeout(REFRESH_PASS_WAIT - SPEND_PASS_WAIT, spends).await)
            .map_err(|_| PlatformError::Unavailable.into())
    };
    (move_progress::while_checked(held).await).unwrap_or(Err(PlatformError::Cancelled.into()))
}

/// A spend's plan, read from the notes before it holds the passes off: it takes
/// a stalled pass's turn as the spend does ([`hold_passes`]), and ends with the
/// move's check.
pub(super) async fn planned<T>(
    session: &NetworkSession,
    plan: impl Future<Output = Result<T, ShieldedError>>,
) -> Result<T, ShieldedError> {
    let _waits = SpendWaits::enter(session);
    (move_progress::while_checked(plan).await).unwrap_or(Err(PlatformError::Cancelled.into()))
}

pub(super) const IMPORT_HISTORY_UNAVAILABLE: &str =
    "Shielded sync is paused because imported spend history could not be read or saved.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassOutcome {
    Ran,
    RanUnscanned,
    HeldImports,
    Stopped,
}

enum PassTrigger {
    Forced,
    /// Runs as a forced one, and ends early for a spend, as a background one.
    Yielding,
    Periodic(Option<(u64, u64)>),
    Receive(u64),
}

pub(crate) enum PassRun {
    Ran(Option<ShieldedSyncPassSummary>),
    HeldImports,
    Stopped,
}

/// What a refresh does after one of its passes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RefreshNext {
    /// The library scanned: the refresh is done.
    Scanned,
    /// The library scanned nothing (another pass held its slot): once more
    /// after that pass ends.
    Retry,
    /// Held back or stopped: no more.
    Stop,
}

pub(crate) fn refresh_next(run: &PassRun) -> RefreshNext {
    match run {
        PassRun::Ran(Some(summary)) if !summary.wallet_results.is_empty() => RefreshNext::Scanned,
        PassRun::Ran(_) => RefreshNext::Retry,
        PassRun::HeldImports | PassRun::Stopped => RefreshNext::Stop,
    }
}

/// One shielded sync pass, the only way the engine runs one: after
/// [`admit_pass`], started only while the session is open (the facade's
/// calls in [`on_pool`], the supervisor's [`periodic_pass`]), and
/// holding the session's pass lock from the admission to its end, so a
/// lock's drain (`drain_shielded_pass`) waits for it and no pass admitted
/// before the lock outlives it. Its tail reads the library's spend
/// outcomes into the journal ([`settle_outcomes`]). `false` when it
/// was held back.
#[cfg(test)]
pub(crate) async fn guarded_pass(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    force: bool,
) -> bool {
    let trigger = if force {
        PassTrigger::Forced
    } else {
        PassTrigger::Periodic(None)
    };
    matches!(
        pass(session, manager, trigger, &|_| true).await,
        PassRun::Ran(_)
    )
}

/// The supervisor's periodic pass (#178): Platform's note count is read
/// first, by a task holding only the SDK, so neither a close nor a stop
/// waits for it. Then, while the session is open and `runs` says the loops
/// that kicked it still do (checked again under the pass's locks),
/// [`pass`], which skips the library's pass while
/// [`pool_is_idle`]. `false` when it did not run or was held back.
pub(crate) async fn periodic_pass(
    session: Arc<NetworkSession>,
    manager: Arc<Manager>,
    runs: impl Fn(&NetworkSession) -> bool + Sync,
) -> bool {
    poll_pass(session, manager, runs, false).await
}

pub(super) async fn poll_pass(
    session: Arc<NetworkSession>,
    manager: Arc<Manager>,
    runs: impl Fn(&NetworkSession) -> bool + Sync,
    receive: bool,
) -> bool {
    #[cfg(test)]
    let (injected, pause, block) = (
        *session.platform.notes_count.lock().unwrap(),
        session.platform.probe_pause.lock().unwrap().take(),
        session.platform.probe_block.lock().unwrap().take(),
    );
    let sdk = manager.sdk_arc();
    let (weak_session, weak_manager) = (Arc::downgrade(&session), Arc::downgrade(&manager));
    drop((session, manager));
    // Its own task: verification can block its thread past any timer.
    let probe = tokio::spawn(async move {
        #[cfg(test)]
        if let Some(block) = block {
            tokio::task::block_in_place(|| block.recv().ok());
        }
        #[cfg(test)]
        if let Some(count) = injected {
            return count.map(|c| (c, crate::events::unix_now()));
        }
        notes_count(&sdk).await
    });
    let count = if receive {
        probe.await.ok().flatten()
    } else {
        tokio::time::timeout(NOTES_COUNT_BUDGET, probe)
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
    };
    #[cfg(test)]
    if let Some(pause) = pause {
        let _ = pause.reached.send(());
        let _ = pause.resume.await;
    }
    let (Some(session), Some(manager)) = (weak_session.upgrade(), weak_manager.upgrade()) else {
        return false;
    };
    let count = count.map(|count| keep_pool_count(&session, count));
    if !runs(&session) || session.enter().await.is_err() {
        return false;
    }
    let trigger = if receive {
        let Some((notes, _)) = count else {
            return false;
        };
        PassTrigger::Receive(notes)
    } else {
        bind_new_tip_accounts(&session, &manager).await;
        PassTrigger::Periodic(count)
    };
    let runs = |s: &NetworkSession| runs(s) && s.try_enter().is_ok();
    matches!(
        pass(&session, &manager, trigger, &runs).await,
        PassRun::Ran(_)
    )
}

/// A pass like [`periodic_pass`]'s for a confirmed move's background
/// refresh ([`super::runtime::PlatformRuntime::refresh_shielded`]), which
/// finds the move's change note and reads its nullifiers spent: forced past
/// the library's caught-up cooldown and with no note-count skip. When the
/// library scanned nothing because another pass held its slot, once more
/// after that pass ends. Whether a scan ran.
pub(crate) async fn refresh_pass(
    session: Arc<NetworkSession>,
    manager: Arc<Manager>,
    runs: impl Fn(&NetworkSession) -> bool + Sync,
) -> bool {
    let (weak_session, weak_manager) = (Arc::downgrade(&session), Arc::downgrade(&manager));
    drop((session, manager));
    for attempt in 0..2 {
        let (Some(session), Some(manager)) = (weak_session.upgrade(), weak_manager.upgrade())
        else {
            return false;
        };
        if !runs(&session) || session.enter().await.is_err() {
            return false;
        }
        if attempt == 0 {
            bind_new_tip_accounts(&session, &manager).await;
        }
        let runs = |s: &NetworkSession| runs(s) && s.try_enter().is_ok();
        match refresh_next(&pass(&session, &manager, PassTrigger::Forced, &runs).await) {
            RefreshNext::Scanned => return true,
            RefreshNext::Retry => {}
            RefreshNext::Stop => return false,
        }
        drop((session, manager));
        wait_for_running_pass(&weak_manager).await;
    }
    false
}

/// Records the scan of `summary`, which `began` at that proved block time;
/// whether it scanned every bound account.
pub(super) fn scan_ended(
    platform: &super::runtime::PlatformRuntime,
    began: u64,
    summary: &ShieldedSyncPassSummary,
) -> bool {
    let mut ids = summary.wallet_results.keys();
    if !(ids.clone()).any(|&id| wallet_scanned(summary, WalletId(id))) {
        return false;
    }
    platform.shielded_scanned.store(true, Ordering::Release);
    let all = ids.all(|&id| wallet_scanned(summary, WalletId(id)));
    if all {
        (platform.shielded_scan_began).fetch_max(began, Ordering::AcqRel);
    }
    all
}

/// Tells the log and the pages where the scan, past `before` now, gave up on
/// an operation's notes ([`note_unfound`]); the pages also once the scan first
/// has a block time, which ends the wait for old ones ([`long_gone`]).
async fn note_given_up(session: &Arc<NetworkSession>, wallets: &BTreeSet<[u8; 32]>, before: u64) {
    let now = (session.platform.shielded_scan_began).load(Ordering::Acquire);
    for &wallet in wallets {
        let wallet = WalletId(wallet);
        let unfound = async {
            let lib = PwShielded::open(session, wallet).await?;
            note_unfound(&lib, before, now).await
        };
        match unfound.await {
            Ok(false) if before > 0 || now == 0 => {}
            Ok(_) => (session.hub.pump).mark_platform(wallet, [PlatformChange::Shielded]),
            Err(error) => tracing::warn!(%wallet, %error, "own notes were not checked"),
        }
    }
}

/// The seconds before each further look for a move's notes, once its refresh
/// or the first pass after a start has not found them: the node it asked may
/// not have had their block yet. The periodic pass follows as ever.
const NOTES_LOOKS: [u64; 3] = [3, 5, 10];

/// After a move's refresh, or the first pass of a start: looks for the notes
/// of the wallets' own operations again while no pass has found them
/// ([`ShieldedStatus::unseen`]). A look reads Platform's proved note count and
/// scans only where it has grown, one look at a time
/// ([`NetworkSession::shielded_receive_check`]).
pub(super) async fn look_for_own_notes(session: std::sync::Weak<NetworkSession>, epoch: u64) {
    #[cfg(test)]
    if let Some(session) = session.upgrade() {
        (session.platform.own_note_looks).fetch_add(1, Ordering::SeqCst);
    }
    look_while(
        || async {
            match session.upgrade() {
                Some(session) if session.platform.loops_run(epoch) => notes_missing(&session).await,
                _ => false,
            }
        },
        || {
            if let Some(session) = session.upgrade() {
                let _ = session.shielded_receive_check();
            }
        },
    )
    .await;
}

pub(super) async fn look_while<F: Future<Output = bool>>(missing: impl Fn() -> F, look: impl Fn()) {
    for secs in NOTES_LOOKS {
        tokio::time::sleep(Duration::from_secs(secs)).await;
        if !missing().await {
            return;
        }
        look();
    }
}

/// Whether an own operation of a bound wallet still waits for its notes, or
/// that isn't known. Not once a close has started.
pub(super) async fn notes_missing(session: &Arc<NetworkSession>) -> bool {
    let Ok(_op) = session.enter().await else {
        return false;
    };
    let Ok(manager) = session.manager() else {
        return false;
    };
    for id in manager.wallet_ids().await {
        let unseen = async {
            let lib = PwShielded::open(session, WalletId(id)).await?;
            if !lib.is_bound().await {
                return Ok(Some(0));
            }
            Ok::<_, ShieldedError>(status(&lib).await?.unseen)
        };
        if unseen.await.is_ok_and(|unseen| unseen != Some(0)) {
            return true;
        }
    }
    false
}

/// Ends the scan progress of a pass the library never reported complete.
/// Only its completion event clears the progress, and a pass cut short, or
/// stopped at a gap between fetched ranges, ends without one: its last
/// progress, near the tree's end, would show on every later syncing read
/// (a refresh ask, the next pass's locks) as "Syncing Shielded… 99.9%".
/// A pass still holding the library's slot keeps its progress.
pub(crate) fn end_unreported_scan(session: &NetworkSession, manager: &Manager) {
    if !manager.shielded_sync().is_syncing() {
        session.hub.end_shielded_scan();
    }
}

/// Until the library's pass in flight ends, or [`SPEND_PASS_WAIT`].
pub(crate) async fn wait_for_running_pass(manager: &std::sync::Weak<Manager>) {
    let deadline = tokio::time::Instant::now() + SPEND_PASS_WAIT;
    while tokio::time::Instant::now() < deadline {
        match manager.upgrade() {
            Some(m) if m.shielded_sync().is_syncing() => {}
            _ => return,
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn bind_new_tip_accounts(session: &Arc<NetworkSession>, manager: &Manager) {
    for raw_id in manager.list_wallet_ids_blocking() {
        let wallet = WalletId(raw_id);
        let bound = async {
            let lib = PwShielded::open(session, wallet).await?;
            if lib.pw.wallet.is_shielded_bound().await {
                lib.bind_new_tip_accounts(true).await?;
            } else if unbindable(&session.vault, wallet).is_none() {
                lib.bind().await?;
            }
            Ok(())
        }
        .await;
        if let Err(e) = bound {
            log_tip_bind_error(session, wallet, &e);
        }
    }
}

fn log_tip_bind_error(session: &NetworkSession, wallet: WalletId, error: &PlatformError) {
    if super::runtime::guard(&session.platform.shielded_bind_warnings).insert(error.code()) {
        tracing::warn!(wallet_id = %wallet, %error, "shielded account binding did not complete");
    }
}

/// [`guarded_pass`]'s pass, held back unless it still `runs` once its locks
/// are taken and again as the library's pass starts, and while imported
/// spends' history rows cannot be kept and the library holds a spend with
/// no row ([`keep_spend_rows`]); a periodic one's proved note `count`,
/// with the time it was proved at, may skip it.
/// The milliseconds a pass that reached the library's pass spent in each
/// of its phases, logged once at its end.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PassPhases {
    pub(crate) locks_ms: u64,
    pub(crate) admit_ms: u64,
    pub(crate) keep_rows_ms: u64,
    pub(crate) orphans_ms: u64,
    pub(crate) library_sync_ms: u64,
    pub(crate) settle_outcomes_ms: u64,
    pub(crate) spent_marks_ms: u64,
    pub(crate) payouts_ms: u64,
    pub(crate) drained_holds_ms: u64,
    pub(crate) observe_rest_ms: u64,
    pub(crate) releases_ms: u64,
    pub(crate) total_ms: u64,
}

/// The time since its last lap, in milliseconds.
struct Lap(std::time::Instant);

impl Lap {
    fn next(&mut self) -> u64 {
        let now = std::time::Instant::now();
        let ms = now.duration_since(self.0).as_millis() as u64;
        self.0 = now;
        ms
    }
}

fn log_pass_phases(session: &NetworkSession, p: PassPhases) {
    tracing::info!(
        locks_ms = p.locks_ms,
        admit_ms = p.admit_ms,
        keep_rows_ms = p.keep_rows_ms,
        orphans_ms = p.orphans_ms,
        library_sync_ms = p.library_sync_ms,
        settle_outcomes_ms = p.settle_outcomes_ms,
        spent_marks_ms = p.spent_marks_ms,
        payouts_ms = p.payouts_ms,
        drained_holds_ms = p.drained_holds_ms,
        observe_rest_ms = p.observe_rest_ms,
        releases_ms = p.releases_ms,
        total_ms = p.total_ms,
        "a shielded sync pass's phases"
    );
    #[cfg(test)]
    {
        *super::runtime::guard(&session.platform.last_pass_phases) = Some(p);
    }
    #[cfg(not(test))]
    let _ = session;
}

async fn pass(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    trigger: PassTrigger,
    runs: &(dyn Fn(&NetworkSession) -> bool + Sync),
) -> PassRun {
    #[cfg(test)]
    if let Some(queued) = session.platform.spends_queued.lock().unwrap().take() {
        let _ = queued.send(());
    }
    let started = std::time::Instant::now();
    let mut lap = Lap(started);
    let mut phases = PassPhases::default();
    // A spend's hold first, then the drain's lock (always in this order).
    let _spends = session.platform.shielded_spends.read().await;
    let _pass = session.platform.shielded_passes.read().await;
    phases.locks_ms = lap.next();
    if !runs(session) {
        return PassRun::Stopped;
    }
    #[cfg(test)]
    if let Some(admitting) = session.platform.admitting.lock().unwrap().take() {
        let _ = admitting.send(());
    }
    let coordinator = match admit_pass(session, manager).await {
        Ok(coordinator) => coordinator,
        Err(held) => {
            tracing::info!(?held, "a shielded sync pass is held back");
            return PassRun::Stopped;
        }
    };
    #[cfg(test)]
    {
        let pause = (session.platform.pass_pause.lock())
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(pause) = pause {
            let _ = pause.reached.send(());
            let _ = pause.resume.await;
        }
    }
    phases.admit_ms = lap.next();
    let wallets = pass_wallets(manager, &coordinator).await;
    if let PassTrigger::Receive(count) = trigger {
        let store = coordinator.store().read().await;
        if !store.tree_size().is_ok_and(|size| count > size)
            || wallets
                .iter()
                .any(|&wallet| session.hub.shielded_pass_failed(WalletId(wallet)))
            || !no_pending_redrives(&*store, &wallets)
        {
            return PassRun::Stopped;
        }
    }
    let mut kept = true;
    for &wallet in &wallets {
        kept &= keep_spend_rows(session, &coordinator, WalletId(wallet)).await;
    }
    if !kept {
        tracing::warn!(
            "imported shielded spends' history rows could not be kept; the sync pass is held back"
        );
        session.hub.note_shielded_pass_hold(
            wallets.into_iter().map(WalletId),
            IMPORT_HISTORY_UNAVAILABLE,
        );
        return PassRun::HeldImports;
    }
    phases.keep_rows_ms = lap.next();
    // #2295: a spend arms a redrive only under its hold, so none is armed
    // while this pass holds `_spends`: with none now, the pass broadcasts
    // nothing, and a waiting spend may end its quorum waits.
    let background = !matches!(trigger, PassTrigger::Forced);
    let preemptible =
        background && no_pending_redrives(&*coordinator.store().read().await, &wallets);
    let (orphaned, _) = orphaned_dispatches(session, &coordinator, &wallets).await;
    let closable = settles_nothing(session, manager, &wallets, &orphaned).await;
    // Of the accounts this pass scans: a wallet with none, as a watch-only
    // one, never has a balance to read.
    let established = (coordinator.registered_subwallets().await.iter())
        .all(|s| session.hub.shielded_established(WalletId(s.wallet_id)));
    let Some(turn) = PassTurn::enter(session, preemptible, closable, established) else {
        return PassRun::Stopped;
    };
    let heightless = orphaned
        .iter()
        .filter(|c| c.recorded_at.is_none())
        .map(|c| (c.wallet, c.st_hash, c.anchor))
        .collect();
    let remembered = turn.scope(async {
        let remembered =
            super::shielded_release::remember_orphan_anchors(session, manager, heightless).await;
        #[cfg(test)]
        run_probe(session, PassPhase::Anchors).await;
        remembered
    });
    if let Err(e) = remembered.await {
        tracing::warn!(error = %e, "the orphaned dispatch anchors could not be recorded");
    }
    if let PassTrigger::Periodic(Some((count, proved_at))) = trigger
        && orphaned.is_empty()
        && pool_is_idle(session, manager, &coordinator, count)
            .await
            .is_some()
    {
        tracing::debug!(
            count,
            "the shielded pool is unchanged; the periodic pass is skipped"
        );
        (session.platform.shielded_checked_at).fetch_max(proved_at, Ordering::AcqRel);
        let platform = &session.platform;
        let proved = platform.shielded_proved_at.load(Ordering::Acquire);
        let before = (platform.shielded_scan_began).fetch_max(proved, Ordering::AcqRel);
        // Every account has scanned all there is: nothing is behind either.
        platform.shielded_behind.store(false, Ordering::Release);
        note_given_up(session, &wallets, before).await;
        return PassRun::Ran(None);
    }
    prepare_drained_pass(session, &coordinator, !orphaned.is_empty()).await;
    // Again with no await until `sync_now` takes its slot: a stop moves the
    // epoch before its quiesce, which waits for a pass in the slot.
    if !runs(session) {
        return PassRun::Stopped;
    }
    phases.orphans_ms = lap.next();
    #[cfg(test)]
    session.platform.passes_run.fetch_add(1, Ordering::SeqCst);
    let force = !matches!(trigger, PassTrigger::Periodic(_));
    let before = session.platform.shielded_scan_began.load(Ordering::Acquire);
    let began = session.platform.shielded_proved_at.load(Ordering::Acquire);
    turn.takes_the_slot(manager);
    let scan = Box::pin(async {
        #[cfg(test)]
        {
            let stand_in = super::runtime::guard(&session.platform.scan_stand_in).take();
            if let Some(stand_in) = stand_in {
                stand_in().await;
                return ShieldedSyncPassSummary::default();
            }
        }
        manager.shielded_sync().sync_now(force).await
    });
    let stop = || {
        manager.shielded_sync().stop();
        #[cfg(test)]
        session.platform.scan_stopped.notify_one();
    };
    let summary = turn
        .scope(async {
            let summary = turn.scan(scan, stop).await;
            #[cfg(test)]
            run_probe(session, PassPhase::Sync).await;
            summary
        })
        .await;
    if !summary.is_empty() {
        turn.ran_its_course();
    }
    drop(turn);
    end_unreported_scan(session, manager);
    phases.library_sync_ms = lap.next();
    if summary.error_count() > 0 {
        tracing::info!(
            errors = summary.error_count(),
            "a shielded sync pass failed"
        );
    }
    let wallets = pass_wallets(manager, &coordinator).await;
    if scan_ended(&session.platform, began, &summary) {
        note_given_up(session, &wallets, before).await;
    }
    lap.next();
    for &wallet in &wallets {
        settle_outcomes(session, &coordinator, WalletId(wallet)).await;
        phases.settle_outcomes_ms += lap.next();
        note_store_spent_marks(&session.leases, &coordinator, WalletId(wallet)).await;
        phases.spent_marks_ms += lap.next();
        // A contact payout settles on its artifact's status (C-funding P7).
        session.settle_shielded_payouts(WalletId(wallet)).await;
        phases.payouts_ms += lap.next();
    }
    // After the scan: a note it read spent is lifted, and a hold the
    // library's resolutions cleared is back before any spend.
    let wallets: Vec<[u8; 32]> = wallets.into_iter().collect();
    if let Err(e) = sync_drained_holds(session, &coordinator, &wallets).await {
        // The holds taken stand; each spend's dispatch checks the journal.
        tracing::warn!(error = %e, "the drained shielded holds were not synced after the pass");
    }
    phases.drained_holds_ms = lap.next();
    for (&id, outcome) in &summary.wallet_results {
        let WalletShieldedOutcome::Ok(scan) = outcome else {
            continue;
        };
        let wallet = WalletId(id);
        let lib = PwShielded::open(session, wallet).await;
        if !scan.is_cooldown_skip
            && let Ok(lib) = &lib
            && let Err(error) = lib.recover_payment_rows().await
        {
            tracing::warn!(%wallet, %error, "could not recover Shielded payment history");
        }
        let now = crate::events::unix_now();
        if let Err(e) = async { observe_rest(&lib?, !scan.is_cooldown_skip, now).await }.await {
            tracing::warn!(wallet_id = %wallet, error = %e, "the shielded rest clock was not recorded");
        }
    }
    phases.observe_rest_ms = lap.next();
    if let Some(evidence) = &summary.evidence {
        // Settled with no pass running (Q110 110-3, E3), and only while no
        // lock or close has drained the passes since this one: a drain
        // that took the write first has ended this pass for its caller.
        let fence = &session.platform.hook_fence;
        let drains = fence.drains();
        let open = fence.refusal().is_none();
        drop(_pass);
        #[cfg(test)]
        {
            let pause = (session.platform.settle_pause.lock())
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some(pause) = pause {
                let _ = pause.reached.send(());
                let _ = pause.resume.await;
            }
        }
        let _passes = session.platform.shielded_passes.write().await;
        if open && runs(session) && fence.refusal().is_none() && fence.drains() == drains {
            if let Err(e) = release_drained_spends(session, &coordinator, evidence).await {
                tracing::warn!(error = %e, "the drained shielded spends were not settled after the pass");
            }
            if let Err(e) =
                release_orphaned_dispatches(session, &coordinator, evidence, orphaned).await
            {
                tracing::warn!(error = %e, "orphaned shielded dispatches were not settled after the pass");
            }
            if let Err(e) =
                super::shielded_unsent::release(session, &coordinator, evidence, &wallets).await
            {
                tracing::warn!(error = %e, "unsent shielded spends were not settled after the pass");
            }
        }
    }
    for &wallet in &wallets {
        if wallet_scanned(&summary, WalletId(wallet)) {
            let forgot = |anchor| {
                (summary.evidence.as_ref()).is_some_and(|e| e.anchor_recorded_at(&anchor).is_none())
            };
            super::open_sends::note_stuck(session, &coordinator, WalletId(wallet), forgot).await;
        }
    }
    phases.releases_ms = lap.next();
    phases.total_ms = started.elapsed().as_millis() as u64;
    log_pass_phases(session, phases);
    PassRun::Ran(Some(summary))
}

pub(super) fn wallet_scanned(summary: &ShieldedSyncPassSummary, wallet: WalletId) -> bool {
    matches!(
        summary.wallet_results.get(&wallet.0),
        Some(WalletShieldedOutcome::Ok(scan))
            if !scan.is_cooldown_skip && scan.balances.contains_key(&SHIELDED_ACCOUNT)
    )
}

/// Whether a periodic pass would find nothing (#178): Platform's proved
/// note `count` is the local tree's size, every bound account has scanned
/// the whole tree in this session and its rest clock's first scan is
/// marked, and no spend waits on a pass (stored, reserved, with an outcome
/// the journal has not read yet, or marked). `None` when any of it does not
/// hold or cannot be read, so the pass runs.
async fn pool_is_idle(
    session: &NetworkSession,
    manager: &Manager,
    coordinator: &NetworkShieldedCoordinator,
    count: u64,
) -> Option<()> {
    let tree = coordinator.store().read().await.tree_size().ok()?;
    if count != tree {
        return None;
    }
    let wallets = pass_wallets(manager, coordinator).await;
    for &wallet in &wallets {
        // A failed last pass is tried again whatever the count says: the
        // status reports it until a pass succeeds.
        if !coordinator
            .token_pool_balances(wallet)
            .await
            .ok()?
            .is_empty()
        {
            // The credit tree count says nothing about a watched token pool.
            return None;
        }
        if session.hub.shielded_pass_failed(WalletId(wallet)) {
            return None;
        }
        let appdb = session.live().ok()?.appdb;
        let scanned = match coordinator.local_balance_snapshot(wallet).await.ok()? {
            ShieldedLocalBalanceState::Unbound => true,
            ShieldedLocalBalanceState::RestoreIncomplete => false,
            ShieldedLocalBalanceState::Ready(snapshot) => {
                let appdb = Arc::clone(&appdb);
                let clock =
                    tokio::task::spawn_blocking(move || read_rest_clock(&appdb, WalletId(wallet)));
                clock.await.ok()?.ok()?.scanned
                    && snapshot.accounts.values().all(|a| {
                        a.source == ShieldedBalanceSource::ScannedThisSession
                            && a.last_scanned_index >= Some(tree)
                    })
            }
        };
        let settled = !reported_outcome(&session.leases, coordinator, &appdb, WalletId(wallet))
            .await?
            && !session.leases.marks_unrecorded(WalletId(wallet)).await;
        if !scanned || !settled {
            return None;
        }
    }
    let subwallets = coordinator.registered_subwallets().await;
    let store = coordinator.store().read().await;
    let idle = no_pending_redrives(&*store, &wallets)
        && (subwallets.iter()).all(|&s| store.stale_pending_spends(s).is_ok_and(|r| r.is_empty()));
    idle.then_some(())
}

fn no_pending_redrives(store: &impl ShieldedStore, wallets: &BTreeSet<[u8; 32]>) -> bool {
    wallets.iter().all(|&wallet| {
        store
            .pending_redrives_for_wallet(wallet)
            .is_ok_and(|pending| pending.is_empty())
    })
}

/// Keeps the count proved at a block time, and that time
/// ([`super::runtime::PlatformRuntime::shielded_proved_at`]); the newest count
/// kept, its time no later than now.
pub(super) fn keep_pool_count(
    session: &NetworkSession,
    (count, proved_at): (u64, u64),
) -> (u64, u64) {
    (session.platform.shielded_proved_at).fetch_max(proved_at, Ordering::AcqRel);
    let count = (count, proved_at.min(crate::events::unix_now()));
    let mut cache = super::runtime::guard(&session.platform.pool_notes);
    if let Some(kept) = *cache
        && kept.1 > count.1
    {
        return kept;
    }
    *cache = Some(count);
    count
}

/// The proved number of notes in Platform's shielded pool, and the proof's
/// block time (Unix seconds); `None` if the read fails.
/// [`NOTES_COUNT_TIMEOUT`] bounds each transport attempt, not the proof's
/// verification, which can block for a quorum: [`periodic_pass`] gives up on
/// it all after [`NOTES_COUNT_BUDGET`].
async fn notes_count(sdk: &dash_sdk::Sdk) -> Option<(u64, u64)> {
    if !sdk.prove() {
        return None;
    }
    let settings = dash_sdk::RequestSettings {
        timeout: Some(NOTES_COUNT_TIMEOUT),
        retries: Some(1),
        ban_failed_address: Some(false),
        ..Default::default()
    };
    match ShieldedNotesCount::fetch_with_metadata(sdk, NoParamQuery {}, Some(settings)).await {
        Ok((count, metadata)) => count.map(|c| (c.0, metadata.time_ms / 1000)),
        Err(e) => {
            tracing::debug!(error = %e, "the shielded note count was not read");
            None
        }
    }
}

/// How long one transport attempt of the note count's read waits.
const NOTES_COUNT_TIMEOUT: Duration = Duration::from_secs(5);

/// How old a proved note count the registration's pool check takes.
const POOL_NOTES_FRESH_SECS: u64 = 300;

/// How long a periodic pass waits for the note count, its two attempts and
/// the proof's verification included, before it runs as if the read failed
/// and ignores a later answer: a sixth of the 60 s pass interval. The read's
/// task, holding only the SDK, may block on past it for a quorum.
const NOTES_COUNT_BUDGET: Duration = Duration::from_secs(10);

// MARK: the Platform side's start

/// The shielded part of the Platform start, before its loops start
/// (`bringup.rs`): on an active network, the coordinator, each of
/// `wallets` bound (where its key is at hand), and the prover's key built
/// in the background. The library's own sync loop never runs (its passes
/// would skip [`admit_pass`]): the supervisor runs [`pass`] every
/// interval while the loops are on, and the stop quiesces a pass in flight
/// with the other loops.
pub(crate) async fn start(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    wallets: &[WalletId],
    cancel: &tokio::sync::watch::Receiver<bool>,
) {
    if manager.sdk_arc().protocol_version_number() < SHIELDED_ACTIVATION_VERSION {
        return;
    }
    if let Err(e) = coordinator(session, manager, Some(cancel.clone())).await {
        tracing::warn!(error = %e, "the shielded coordinator did not open");
        return;
    }
    for &wallet in wallets {
        let bound = match PwShielded::open(session, wallet).await {
            Ok(lib) => lib.bind().await,
            Err(e) => Err(e),
        };
        if let Err(e) = bound {
            tracing::warn!(wallet_id = %wallet, error = %e, "a wallet's shielded keys did not bind");
        }
    }
    warm_prover();
}

/// Builds the Orchard prover's key on the blocking pool, once per process
/// (about 3.5 s of CPU, `docs/research/shielded-cost.md`): a process-wide
/// cache that holds nothing of a session, so a close does not wait for it.
pub(crate) fn warm_prover() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if CachedOrchardProver::new().is_ready() || STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::task::spawn_blocking(|| {
        let started = std::time::Instant::now();
        CachedOrchardProver::new().warm_up();
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "the Orchard prover is ready"
        );
    });
}

/// Whether the supervisor runs shielded passes on this network: the
/// coordinator is configured (an active network's Platform start did).
pub(crate) async fn runs_sync(manager: &Manager) -> bool {
    manager.shielded_coordinator().await.is_some()
}
