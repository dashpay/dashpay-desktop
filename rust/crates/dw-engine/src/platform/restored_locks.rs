//! The identity locks a restore from the phrase finds: an asset lock an
//! earlier install sent for a top-up or a registration (this app's or an
//! official mobile app's, whose locks pay the same keys) and whose Platform
//! step is not known to have run.
//!
//! - **Accounts.** A top-up of identity `i` pays a key of the account
//!   `IdentityTopUp { i }`, which no wallet has before its first top-up: the
//!   path is hardened, so it needs the seed. [`adopt_accounts`] gives the
//!   wallet the account of each of its identities as soon as the vault
//!   answers without a prompt: when a bring-up or a discovery found them, at
//!   the unlock after it, and when pending top-ups are listed. The account
//!   is added without key-wallet's rewind of the scan to the wallet's birth.
//!   No second scan is needed: the account holds no coins, and a lock paying
//!   it spends the wallet's own, so the scan stored the lock's transaction
//!   already. A scan that runs again for another reason tracks the locks of
//!   the accounts there are, also finished ones. No scan adds the key a lock
//!   needs before it is sent: [`add_keys`] does, before each top-up and
//!   registration.
//! - **Locks.** [`track_found`] reads those transactions: each asset lock in
//!   a ChainLocked block whose credit output pays one of those accounts or
//!   the registrations' (whose first keys the library's own scan knows), and
//!   that neither the library nor its store knows, is tracked
//!   `RecoveredFromChain`, as the library tracks a restored lock of its other
//!   funding accounts. Nothing is downloaded.
//! - **Checks.** A restored lock was most likely applied long ago, so it is
//!   neither listed nor in the way until Platform's proved state says it is
//!   unused ([`check_next`], one read at a time, no signature). An unused
//!   top-up then pends on its identity, until a proved read says otherwise;
//!   an unused registration gets its row, as "Finish transfers" gives it one.
//!   One proved used is recorded for good and never read again. One partly
//!   used is left to "Finish transfers". A pending top-up of this install is
//!   read too: one a stop cut off after Platform took it settles itself.

use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::{Address, OutPoint, Transaction, TxOut};
use dpp::identity::state_transition::asset_lock_proof::chain::ChainAssetLockProof;
use dpp::prelude::AssetLockProof;
use key_wallet::account::AccountType;
use key_wallet::bip32::{ChildIndex, ExtendedPubKey};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::managed_core_keys_account::ManagedCoreKeysAccount;
use key_wallet::transaction_checking::TransactionContext;
use key_wallet::{Network, Wallet};
use platform_wallet::changeset::{
    AccountAddressPoolEntry, AccountRegistrationEntry, AssetLockChangeSet, PlatformWalletChangeSet,
    PlatformWalletPersistence,
};
use platform_wallet::{
    AssetLockFundingType, AssetLockStatus, PlatformWalletInfo, TrackedAssetLock,
    UNKNOWN_REGISTRATION_SLOT,
};

use super::bringup::unattended_scan_key;
use super::errors::PlatformError;
use super::registration::{self, RegistrationWait};
use super::registration_flow::{LockInfo, PwLib};
use super::runtime::guard;
use super::startup_status::SpvState;
use super::topup::{self, TopUpLib};
use super::unfinished_auto::{KindChecks, PACE};
use super::unfinished_locks::SpentRead;
use crate::{EngineError, NetworkSession, PlatformChange, WalletId};

/// How long the check waits for the scan, the bring-up or a lock's ChainLock
/// before it looks again.
const LOOK_AGAIN: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(30)
};

/// How many keys past an account's own a look for locks covers: a lock that no
/// block shows used a key too.
const LOOK_AHEAD: u32 = 30;

/// The record, in the wallet's local scope of `app.sqlite`, of a restored
/// identity lock Platform proved used up, by outpoint.
const USED_PREFIX: &str = "recovery.identity.used.";

/// One wallet's checks in this session.
#[derive(Default)]
pub(crate) struct Checks {
    /// Which locks were read lately, and whether a pass runs.
    kind: Arc<KindChecks>,
    /// The locks Platform proved unused, until it proves otherwise.
    unused: Mutex<HashSet<OutPoint>>,
    /// The locks of the history the library's store knows although the
    /// library lists them no more: applied before the last start.
    stored: Mutex<HashSet<OutPoint>>,
    /// The used registration locks a look passed (`registration_look`).
    cleared: Mutex<HashSet<OutPoint>>,
    /// Those whose identity is out of reach and the user was told of.
    told: Mutex<HashSet<OutPoint>>,
    /// How many locks of the history pay no key of the wallet, as last logged.
    strange: Mutex<usize>,
    /// The identities made elsewhere that a start was stopped at.
    told_of: Mutex<HashSet<String>>,
    /// When a search for the phrase's identities last found none, UNIX
    /// seconds: a clock that goes on while the device sleeps.
    searched: Mutex<Option<u64>>,
    /// Held by the search that runs.
    searching: Arc<tokio::sync::Mutex<()>>,
    /// A later look is scheduled.
    waking: AtomicBool,
}

/// Every wallet's checks in this session.
#[derive(Default)]
pub(crate) struct IdentityChecks(Mutex<HashMap<WalletId, Arc<Checks>>>);

impl IdentityChecks {
    fn of(&self, wallet: WalletId) -> Arc<Checks> {
        let mut all = guard(&self.0);
        Arc::clone(all.entry(wallet).or_default())
    }

    /// The identity locks Platform proved unused in this session.
    pub(super) fn unused(&self, wallet: WalletId) -> HashSet<OutPoint> {
        guard(&self.of(wallet).unused).clone()
    }

    /// Adds `locks` to those a look passed; whether one is new.
    pub(super) fn clear(&self, wallet: WalletId, locks: impl Iterator<Item = OutPoint>) -> bool {
        add(&self.of(wallet).cleared, locks)
    }

    /// Adds `locks` to those the user is told of; whether one is new.
    pub(super) fn tell(&self, wallet: WalletId, locks: impl Iterator<Item = OutPoint>) -> bool {
        add(&self.of(wallet).told, locks)
    }

    /// Adds `identities` to those a start was stopped at; whether one is new.
    pub(super) fn tell_of(&self, wallet: WalletId, ids: impl Iterator<Item = String>) -> bool {
        add(&self.of(wallet).told_of, ids)
    }

    pub(super) fn cleared(&self, wallet: WalletId) -> HashSet<OutPoint> {
        guard(&self.of(wallet).cleared).clone()
    }

    /// The lock a search for `wallet`'s identities holds.
    pub(super) fn searching(&self, wallet: WalletId) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.of(wallet).searching)
    }

    /// A search just found that `wallet`'s phrase has no identity in reach.
    pub(super) fn note_search(&self, wallet: WalletId) {
        *guard(&self.of(wallet).searched) = Some(crate::events::unix_now());
    }

    /// Forgets [`Self::note_search`]: the phrase may have an identity now.
    pub(super) fn forget_search(&self, wallet: WalletId) {
        *guard(&self.of(wallet).searched) = None;
    }

    /// Whether [`Self::note_search`] was within the last `secs`.
    pub(super) fn searched_within(&self, wallet: WalletId, secs: u64) -> bool {
        let now = crate::events::unix_now();
        guard(&self.of(wallet).searched).is_some_and(|at| at <= now && now - at <= secs)
    }

    /// Tests: the last search is `by` seconds older.
    #[cfg(test)]
    pub(super) fn age_search(&self, wallet: WalletId, by: u64) {
        if let Some(at) = guard(&self.of(wallet).searched).as_mut() {
            *at -= by;
        }
    }

    /// Forgets a removed or closed wallet: added again, its locks are found
    /// and asked about again.
    pub(super) fn forget(&self, wallet: &WalletId) {
        guard(&self.0).remove(wallet);
    }

    /// Tests: every answer is `by` older.
    #[cfg(test)]
    pub(super) fn age(&self, wallet: WalletId, by: Duration) {
        self.of(wallet).kind.age(by);
    }
}

/// Adds `new` to `to`; whether one is new.
fn add<T: Eq + std::hash::Hash>(to: &Mutex<HashSet<T>>, new: impl Iterator<Item = T>) -> bool {
    let mut to = guard(to);
    let before = to.len();
    to.extend(new);
    to.len() > before
}

fn top_up_account(index: ChildIndex) -> AccountType {
    AccountType::IdentityTopUp {
        registration_index: index,
    }
}

/// The wallet's identity indexes with no top-up account.
fn missing_accounts(
    wallet: &Wallet,
    info: &PlatformWalletInfo,
    id: WalletId,
) -> BTreeSet<ChildIndex> {
    let managed = &info.core_wallet.accounts.identity_topup;
    (info.identity_manager.wallet_managed_identities(&id.0))
        .filter_map(|m| ChildIndex::new(m.identity_index?).ok())
        .filter(|i| !managed.contains_key(i) || !wallet.accounts.identity_topup.contains_key(i))
        .collect()
}

/// Gives wallet `id` the top-up account of each of its identities (module
/// doc). Nothing while the vault would need a prompt: the next unlock calls
/// it again.
pub(super) async fn adopt_accounts(session: &Arc<NetworkSession>, id: WalletId) {
    let Ok(manager) = session.manager() else {
        return;
    };
    let wm = manager.wallet_manager_arc();
    let missing = {
        let wm = wm.read().await;
        match wm.get_wallet_and_info(&id.0) {
            Some((wallet, info)) => missing_accounts(wallet, info, id),
            None => return,
        }
    };
    if missing.is_empty() || !session.platform.lock.borrow().prompt_free {
        return;
    }
    let network = session.network.core_network();
    let keys = (session.platform.key_work)
        .run(session.vault.clone(), move |vault| {
            account_keys(&unattended_scan_key(vault, id)?, network, &missing)
        })
        .await;
    let (Some(keys), Ok(live)) = (keys, session.live()) else {
        return;
    };
    let mut wm = wm.write().await;
    let Some((wallet, info)) = wm.get_wallet_mut_and_info_mut(&id.0) else {
        return;
    };
    for (index, xpub) in keys {
        match add_account(wallet, info, index, xpub, |changes| {
            live.store.store(id.0, changes).map_err(|e| e.to_string())
        }) {
            Ok(()) => {
                tracing::info!(wallet_id = %id, %index, "an identity's top-up account was added")
            }
            Err(e) => {
                tracing::warn!(wallet_id = %id, %index, error = %e, "an identity's top-up account could not be added; the next unlock tries again");
            }
        }
    }
}

/// The extended public key of each identity's top-up account.
fn account_keys(
    scan: &super::VaultScanKey,
    network: Network,
    indexes: &BTreeSet<ChildIndex>,
) -> Result<Vec<(ChildIndex, ExtendedPubKey)>, EngineError> {
    let refused = |e: String| EngineError::InvalidArgument(e);
    let master = scan.master().map_err(|e| refused(e.to_string()))?;
    (indexes.iter())
        .map(|&index| {
            let path = top_up_account(index).derivation_path(network);
            let key = master
                .derive_priv(&path)
                .map_err(|e| refused(e.to_string()))?;
            Ok((index, ExtendedPubKey::from_priv(&key)))
        })
        .collect()
}

/// Adds the account as the library's top-up does (`asset_lock/build.rs`
/// `ensure_identity_topup_account`), but with the scan left where it is, and
/// takes it out again when `store` fails, so a later call stores it.
pub(crate) fn add_account(
    wallet: &mut Wallet,
    info: &mut PlatformWalletInfo,
    index: ChildIndex,
    xpub: ExtendedPubKey,
    store: impl FnOnce(PlatformWalletChangeSet) -> Result<(), String>,
) -> Result<(), String> {
    let account_type = top_up_account(index);
    let wallet_side = !wallet.accounts.identity_topup.contains_key(&index);
    if wallet_side {
        (wallet.add_account(account_type, Some(xpub))).map_err(|e| e.to_string())?;
    }
    let account = (wallet.accounts.identity_topup.get(&index)).ok_or("the account is missing")?;
    let account_xpub = account.account_xpub;
    let accounts = &mut info.core_wallet.accounts.identity_topup;
    let managed_side = !accounts.contains_key(&index);
    let stored = (|| {
        if managed_side {
            let managed =
                ManagedCoreKeysAccount::from_account(account).map_err(|e| e.to_string())?;
            accounts.insert(index, managed);
        }
        let account_address_pools = (accounts.get(&index)).map_or_else(Vec::new, pool_entries);
        store(PlatformWalletChangeSet {
            account_registrations: vec![AccountRegistrationEntry {
                account_type,
                account_xpub,
            }],
            account_address_pools,
            ..Default::default()
        })
    })();
    if stored.is_err() {
        if managed_side {
            accounts.remove(&index);
        }
        if wallet_side {
            wallet.accounts.identity_topup.remove(&index);
        }
    }
    stored
}

pub(super) fn pool_entries(account: &ManagedCoreKeysAccount) -> Vec<AccountAddressPoolEntry> {
    let account = account.managed_account_type();
    (account.address_pools().into_iter())
        .map(|pool| AccountAddressPoolEntry {
            account_type: account.to_account_type(),
            pool_type: pool.pool_type(),
            addresses: pool.addresses().values().cloned().collect(),
        })
        .filter(|entry| !entry.addresses.is_empty())
        .collect()
}

/// An asset lock of the wallet's history that is in a block.
struct FoundLock {
    height: u32,
    /// Its transaction is stored as ChainLocked.
    chain_locked: bool,
    tx: Transaction,
}

impl FoundLock {
    fn credit_outputs(&self) -> &[TxOut] {
        match &self.tx.special_transaction_payload {
            Some(TransactionPayload::AssetLockPayloadType(p)) => &p.credit_outputs,
            _ => &[],
        }
    }
}

/// What a look at the wallet's stored transactions came to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Found {
    /// A lock is tracked that was not before.
    pub(super) tracked: bool,
    /// A lock waits for its block's ChainLock.
    pub(super) waiting: bool,
}

/// Tracks the locks of the wallet's stored transactions that pay an
/// identity's top-up account or register one, and that the library never
/// tracked (module doc). Each lock found moves its account's window of keys on,
/// which may bring in another.
pub(super) async fn track_found(session: &NetworkSession, id: WalletId) -> Found {
    let mut found = Found::default();
    let (Ok(manager), Ok(live)) = (session.manager(), session.live()) else {
        return found;
    };
    let mined = mined_locks(session, id);
    let checks = session.platform.identity_checks.of(id);
    let wm = manager.wallet_manager_arc();
    loop {
        let mut due = Vec::new();
        found.waiting = false;
        {
            let wm = wm.read().await;
            let Some((wallet, info)) = wm.get_wallet_and_info(&id.0) else {
                return found;
            };
            log_strange(&checks, wallet, info, id, &mined);
            let chain_lock = crate::history_ops::applied_chainlock(info);
            let stored = guard(&checks.stored);
            for (at, lock, _) in identity_locks(wallet, info, &mined) {
                if info.tracked_asset_locks.contains_key(&at) || stored.contains(&at) {
                    continue;
                }
                match lock.chain_locked || chain_lock >= Some(lock.height) {
                    true => due.push(at),
                    false => found.waiting = true,
                }
            }
        }
        if due.is_empty() {
            return found;
        }
        let persister = Arc::clone(&live.persister);
        let read = tokio::task::spawn_blocking(move || {
            let status = |at: &OutPoint| persister.asset_lock_status(&id.0, at);
            let (mut new, mut stored, mut unread) = (HashSet::new(), Vec::new(), false);
            for at in due {
                match status(&at) {
                    Ok(None) => drop(new.insert(at)),
                    Ok(Some(_)) => stored.push(at),
                    Err(e) => {
                        tracing::warn!(%at, error = %e, "a lock's stored status");
                        unread = true;
                    }
                }
            }
            (new, stored, unread)
        });
        let Ok((new, stored, unread)) = read.await else {
            return found;
        };
        // One whose row does not read is looked at again.
        found.waiting |= unread;
        guard(&checks.stored).extend(stored);
        let mut wm = wm.write().await;
        let Some((wallet, info)) = wm.get_wallet_mut_and_info_mut(&id.0) else {
            return found;
        };
        let store = |changes| live.store.store(id.0, changes).map_err(|e| e.to_string());
        match track(wallet, info, &mined, &new, store) {
            Ok(0) => return found,
            Ok(count) => {
                tracing::info!(wallet_id = %id, count, "restored identity locks are tracked");
                found.tracked = true;
            }
            Err(e) => {
                tracing::warn!(wallet_id = %id, error = %e, "restored identity locks could not be stored; the next look finds them again");
                found.waiting = true;
                return found;
            }
        }
    }
}

/// The asset locks of the wallet's history that are in a block, lowest first.
fn mined_locks(session: &NetworkSession, id: WalletId) -> Vec<FoundLock> {
    let mut mined: Vec<FoundLock> = session.hub.history.read(&id, |txs| {
        (txs.values())
            .filter(|e| {
                matches!(
                    e.tx.special_transaction_payload,
                    Some(TransactionPayload::AssetLockPayloadType(_))
                )
            })
            .filter_map(|e| {
                Some(FoundLock {
                    height: e.context.block_info()?.height(),
                    chain_locked: matches!(e.context, TransactionContext::InChainLockedBlock(_)),
                    tx: e.tx.clone(),
                })
            })
            .collect()
    });
    mined.sort_by_key(|l| (l.height, l.tx.txid()));
    mined
}

/// The wallet's account `key` funds an identity from.
fn account_mut(
    info: &mut PlatformWalletInfo,
    key: AccountType,
) -> Option<&mut ManagedCoreKeysAccount> {
    let accounts = &mut info.core_wallet.accounts;
    match key {
        AccountType::IdentityRegistration => accounts.identity_registration.as_mut(),
        AccountType::IdentityTopUp { registration_index } => {
            accounts.identity_topup.get_mut(&registration_index)
        }
        _ => None,
    }
}

/// The credit outputs of `locks` that pay a top-up account of the wallet or
/// its registration account, up to [`LOOK_AHEAD`] keys past those it has,
/// each with the account.
fn identity_locks<'a>(
    wallet: &Wallet,
    info: &PlatformWalletInfo,
    locks: &'a [FoundLock],
) -> Vec<(OutPoint, &'a FoundLock, AccountType)> {
    let known = &info.core_wallet.accounts;
    let mut accounts: Vec<_> = (known.identity_topup.values())
        .chain(&known.identity_registration)
        .cloned()
        .collect();
    for account in &mut accounts {
        move_window(wallet, account, LOOK_AHEAD);
    }
    let owner = |script| {
        (accounts.iter())
            .find(|a| a.contains_script_pub_key(script))
            .map(|a| a.managed_account_type().to_account_type())
    };
    (locks.iter())
        .flat_map(|lock| {
            let txid = lock.tx.txid();
            (0u32..)
                .zip(lock.credit_outputs())
                .filter_map(move |(vout, output)| {
                    let account = owner(&output.script_pubkey)?;
                    Some((OutPoint::new(txid, vout), lock, account))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Marks the keys of `account` that `locks` pay as used, up to [`LOOK_AHEAD`]
/// past those it has; whether any was not.
fn mark_paid(wallet: &Wallet, account: &mut ManagedCoreKeysAccount, locks: &[FoundLock]) -> bool {
    let mut ahead = account.clone();
    move_window(wallet, &mut ahead, LOOK_AHEAD);
    let paid = |script: &dashcore::ScriptBuf| {
        (ahead.managed_account_type().address_pools().into_iter())
            .flat_map(|pool| pool.addresses().values())
            .find(|key| !key.is_used() && key.address.script_pubkey() == *script)
            .map(|key| key.address.clone())
    };
    let paid: Vec<Address> = (locks.iter())
        .flat_map(FoundLock::credit_outputs)
        .filter_map(|output| paid(&output.script_pubkey))
        .collect();
    for address in &paid {
        if !account.contains_address(address) {
            move_window(wallet, account, LOOK_AHEAD);
        }
        account.mark_address_used(address);
    }
    !paid.is_empty()
}

/// Logs how many of `mined` pay no key the wallet knows, when that changed: one
/// further on than a look goes is not found. Not before every identity has its
/// top-up account.
fn log_strange(
    checks: &Checks,
    wallet: &Wallet,
    info: &PlatformWalletInfo,
    id: WalletId,
    mined: &[FoundLock],
) {
    if !missing_accounts(wallet, info, id).is_empty() {
        return;
    }
    let found: HashSet<OutPoint> = (identity_locks(wallet, info, mined).into_iter())
        .map(|(at, ..)| at)
        .collect();
    let accounts = info.core_wallet.accounts.all_accounts();
    let strange = (mined.iter())
        .filter(|lock| {
            let txid = lock.tx.txid();
            (0u32..).zip(lock.credit_outputs()).all(|(vout, output)| {
                !found.contains(&OutPoint::new(txid, vout))
                    && !(accounts.iter()).any(|a| a.contains_script_pub_key(&output.script_pubkey))
            })
        })
        .count();
    let logged = std::mem::replace(&mut *guard(&checks.strange), strange);
    if strange > 0 && strange != logged {
        tracing::warn!(wallet_id = %id, strange, ahead = LOOK_AHEAD, "asset locks of this wallet pay no key it knows");
    }
}

/// Gives `account` the keys past its last used one, and `ahead` more; whether
/// any was missing.
fn move_window(wallet: &Wallet, account: &mut ManagedCoreKeysAccount, ahead: u32) -> bool {
    let key = account.managed_account_type().to_account_type();
    let source = wallet.key_source_for_account(key);
    let mut moved = false;
    for pool in account.managed_account_type_mut().address_pools_mut() {
        let before = pool.highest_generated();
        let new = (pool.maintain_gap_limit(&source))
            .and_then(|_| pool.generate_addresses(ahead, &source));
        match new {
            Ok(_) => moved |= pool.highest_generated() != before,
            Err(e) => {
                tracing::warn!(account = ?key, error = %e, "an account's keys could not be extended");
            }
        }
    }
    moved
}

/// Before a lock of `funding_type` for identity `index`: the library takes only
/// a key the account already has, and adds more only for a lock the wallet saw
/// on the network. Without this the one after five unseen ones is refused. A key
/// that a lock in a block pays is used, also where no look has found that lock
/// yet. The changed keys are stored before one can be used.
pub(super) async fn add_keys(
    session: &NetworkSession,
    id: WalletId,
    funding_type: AssetLockFundingType,
    index: u32,
) -> Result<(), PlatformError> {
    let key = match (funding_type, ChildIndex::new(index)) {
        (AssetLockFundingType::IdentityRegistration, _) => AccountType::IdentityRegistration,
        // The library refuses a top-up at an index that is no child index.
        (AssetLockFundingType::IdentityTopUp, Ok(index)) => top_up_account(index),
        _ => return Ok(()),
    };
    let (manager, live) = (session.manager()?, session.live()?);
    let mined = mined_locks(session, id);
    let wm = manager.wallet_manager_arc();
    let mut wm = wm.write().await;
    let Some((wallet, info)) = wm.get_wallet_mut_and_info_mut(&id.0) else {
        return Ok(());
    };
    // Before its first top-up the library adds the account, with its first keys.
    let Some(account) = account_mut(info, key) else {
        return Ok(());
    };
    let mut moved = account.clone();
    let mut marked = false;
    // Each one marked brings further keys within reach.
    while mark_paid(wallet, &mut moved, &mined) {
        marked = true;
    }
    if !move_window(wallet, &mut moved, 0) && !marked {
        return Ok(());
    }
    let changes = PlatformWalletChangeSet {
        account_address_pools: pool_entries(&moved),
        ..Default::default()
    };
    (live.store.store(id.0, changes)).map_err(|e| PlatformError::Storage {
        detail: e.to_string(),
    })?;
    *account = moved;
    Ok(())
}

/// Tracks the locks of `mined` at `new`, through `store` first; how many. A
/// key a lock pays is used: the account's window moves past it, and no later
/// lock pays it again.
fn track(
    wallet: &Wallet,
    info: &mut PlatformWalletInfo,
    mined: &[FoundLock],
    new: &HashSet<OutPoint>,
    store: impl FnOnce(PlatformWalletChangeSet) -> Result<(), String>,
) -> Result<usize, String> {
    let network = info.core_wallet.network;
    let (mut locks, mut accounts) = (BTreeMap::new(), BTreeMap::new());
    for (at, lock, key) in identity_locks(wallet, info, mined) {
        if !new.contains(&at) || info.tracked_asset_locks.contains_key(&at) {
            continue;
        }
        let output = &lock.credit_outputs()[at.vout as usize];
        let (funding_type, identity_index) = match key {
            AccountType::IdentityTopUp { registration_index } => (
                AssetLockFundingType::IdentityTopUp,
                registration_index.get(),
            ),
            _ => (
                AssetLockFundingType::IdentityRegistration,
                UNKNOWN_REGISTRATION_SLOT,
            ),
        };
        locks.insert(
            at,
            TrackedAssetLock {
                operation_id: None,
                shielded_recipient: None,
                identity_recipient: None,
                minimum_recipient_credits: None,
                platform_address_recipients: None,
                out_point: at,
                transaction: lock.tx.clone(),
                account_index: 0,
                funding_type,
                identity_index,
                amount: output.value,
                status: AssetLockStatus::RecoveredFromChain,
                proof: Some(AssetLockProof::Chain(ChainAssetLockProof {
                    core_chain_locked_height: lock.height,
                    out_point: at,
                })),
            },
        );
        if let Ok(address) = Address::from_script(&output.script_pubkey, network) {
            let account = match accounts.entry(key) {
                Entry::Occupied(at) => at.into_mut(),
                Entry::Vacant(at) => match account_mut(info, key) {
                    Some(known) => at.insert(known.clone()),
                    None => continue,
                },
            };
            if !account.contains_address(&address) {
                move_window(wallet, account, LOOK_AHEAD);
            }
            account.mark_address_used(&address);
            move_window(wallet, account, 0);
        }
    }
    if locks.is_empty() {
        return Ok(0);
    }
    store(PlatformWalletChangeSet {
        account_address_pools: accounts.values().flat_map(pool_entries).collect(),
        asset_locks: Some(AssetLockChangeSet {
            asset_locks: (locks.iter()).map(|(at, l)| (*at, l.into())).collect(),
            ..Default::default()
        }),
        ..Default::default()
    })?;
    let count = locks.len();
    for (key, moved) in accounts {
        if let Some(account) = account_mut(info, key) {
            *account = moved;
        }
    }
    info.tracked_asset_locks.extend(locks);
    Ok(count)
}

/// The restored identity locks recorded used; none when they cannot be read
/// (they are then read from Platform again).
pub(super) async fn used(session: &NetworkSession, wallet: WalletId) -> HashSet<OutPoint> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let read = session
        .appdb_op(move |db| db.settings_with_prefix(&scope, USED_PREFIX))
        .await;
    match read {
        Ok(rows) => (rows.iter())
            .filter_map(|(key, _)| key.strip_prefix(USED_PREFIX)?.parse().ok())
            .collect(),
        Err(e) => {
            tracing::warn!(wallet_id = %wallet, error = %e, "the used identity locks could not be read");
            HashSet::new()
        }
    }
}

/// Records, durably, that Platform proved the lock `at` used up.
pub(super) async fn record_used(session: &NetworkSession, wallet: WalletId, at: OutPoint) {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let key = format!("{USED_PREFIX}{at}");
    if let Err(e) = session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("1")))
        .await
    {
        tracing::warn!(wallet_id = %wallet, %at, error = %e, "a used identity lock could not be recorded");
    }
}

/// Platform just proved the lock `at` unused.
pub(super) fn note_unused(session: &NetworkSession, wallet: WalletId, at: OutPoint) {
    let checks = session.platform.identity_checks.of(wallet);
    guard(&checks.unused).insert(at);
}

/// Platform reports the lock `at` taken, without a proof: an earlier proof
/// that it was unused may be out of date.
pub(super) fn forget_unused(session: &NetworkSession, wallet: WalletId, at: OutPoint) {
    let checks = session.platform.identity_checks.of(wallet);
    guard(&checks.unused).remove(&at);
}

/// Reads Platform's proved state of the first of `locks`, every lock
/// [`step`] asks about, that no recent read answered, and keeps what it
/// says; whether that changed what is known. `None` when every one is
/// answered. An unanswered read changes nothing: a lock known to be unused
/// stays so.
pub(super) async fn check_next(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl TopUpLib,
    locks: &[OutPoint],
) -> Option<bool> {
    let checks = session.platform.identity_checks.of(wallet);
    guard(&checks.unused).retain(|at| locks.contains(at));
    let at = checks.kind.first_due(locks)?;
    let read = lib.spent(at).await;
    tracing::info!(wallet_id = %wallet, %at, ?read, "an identity lock was checked");
    let changed = match read {
        SpentRead::Unread => false,
        SpentRead::Unspent => guard(&checks.unused).insert(at),
        SpentRead::Consumed => {
            topup::settle_own(session, wallet, at.txid).await;
            record_used(session, wallet, at).await;
            guard(&checks.unused).remove(&at);
            true
        }
        SpentRead::Remaining { .. } => guard(&checks.unused).remove(&at),
    };
    if checks.kind.note(at, read) {
        // Platform is out of reach: the rest wait as this one does.
        checks.kind.hold_due(locks);
    }
    Some(changed)
}

/// Identity locks not known to be finished.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Restored {
    /// Those with their proof: an apply could take them now.
    pub(super) proved: Vec<OutPoint>,
    /// One still waits for its ChainLock.
    pub(super) waiting: bool,
}

impl<'a> FromIterator<&'a LockInfo> for Restored {
    fn from_iter<I: IntoIterator<Item = &'a LockInfo>>(locks: I) -> Self {
        let mut out = Self::default();
        for lock in locks {
            match lock.status.has_proof() {
                true => out.proved.push(lock.outpoint),
                false => out.waiting = true,
            }
        }
        out
    }
}

/// How one step of the check ended.
enum Step {
    /// A lock was read, and whether that changed what is known: more may be
    /// due.
    Read(bool),
    /// The scan, the bring-up or a ChainLock is still to come.
    Early,
    /// Nothing is due.
    Done,
}

async fn step(session: &Arc<NetworkSession>, wallet: WalletId, lib: &PwLib) -> Step {
    // A wallet with no seed finishes nothing.
    if !session.vault.has_wallet_secret(&wallet.0) {
        return Step::Done;
    }
    adopt_accounts(session, wallet).await;
    let found = track_found(session, wallet).await;
    if !session.leases.journal_ready() {
        return match session.leases.journal_loading() {
            true => Step::Early,
            false => Step::Done,
        };
    }
    registration::drop_unfinishable(session, wallet, lib).await;
    let top_ups = topup::to_check(session, wallet, lib).await;
    let registrations = registration::restored_free(session, wallet, lib).await;
    let waiting = found.waiting || top_ups.waiting || registrations.waiting;
    let locks = [top_ups.proved, registrations.proved].concat();
    match TopUpLib::funding_hold(lib) {
        None => {}
        // The next start, or the unlock, looks again.
        Some(RegistrationWait::Unlock) => return Step::Done,
        Some(_) if !matches!(session.spv_state(), Ok(s) if s != SpvState::Stopped) => {
            return Step::Done;
        }
        // A bring-up skipped or unanswered runs again only for a lock that
        // needs it; its end looks again.
        Some(RegistrationWait::Startup) if locks.is_empty() && !waiting => return Step::Done,
        hold => {
            session.platform.ask_on_startup_hold(wallet, hold);
            return Step::Early;
        }
    }
    if let Some(changed) = check_next(session, wallet, lib, &locks).await {
        return Step::Read(changed);
    }
    let unused = session.platform.identity_checks.unused(wallet);
    registration::import_restored(session, wallet, lib, &unused).await;
    match waiting {
        true => Step::Early,
        false => Step::Done,
    }
}

/// Starts the background look at the wallet's restored identity locks,
/// unless one runs. It takes no lease and signs nothing. It ends when
/// nothing is due or SPV is stopped. It looks again after [`LOOK_AGAIN`]
/// while the scan, the bring-up or a ChainLock is to come, and after
/// [`super::unfinished_auto::RECHECK_AFTER`] while a lock is unused or unanswered: another device
/// may finish it.
pub(super) fn start(session: &Arc<NetworkSession>, wallet: WalletId) {
    let checks = session.platform.identity_checks.of(wallet);
    let Some(running) = checks.kind.begin() else {
        return;
    };
    let weak = Arc::downgrade(session);
    session.rt.spawn(async move {
        let _running = running;
        let mut changed = false;
        let wake = loop {
            let Some(session) = weak.upgrade() else {
                return;
            };
            let ended = topup::on_lib(&session, wallet, move |session, lib| async move {
                Ok::<_, PlatformError>(step(&session, wallet, &lib).await)
            })
            .await;
            drop(session);
            match ended {
                Ok(Step::Read(news)) => changed |= news,
                Ok(Step::Early) => break Some(LOOK_AGAIN),
                Ok(Step::Done) => {
                    break checks.kind.remembers().then(|| checks.kind.next_wakeup());
                }
                // The wallet or the session left.
                Err(e) => {
                    tracing::debug!(wallet_id = %wallet, error = %e, "the look at restored identity locks ended");
                    break None;
                }
            }
            tokio::time::sleep(PACE).await;
        };
        if changed && let Some(session) = weak.upgrade() {
            (session.hub.pump).mark_platform(
                wallet,
                [
                    PlatformChange::Registration { draft: None },
                    PlatformChange::Identities,
                ],
            );
        }
        if let Some(delay) = wake
            && !checks.waking.swap(true, Ordering::SeqCst)
        {
            let checks = Arc::clone(&checks);
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                checks.waking.store(false, Ordering::SeqCst);
                if let Some(session) = weak.upgrade() {
                    start(&session, wallet);
                }
            });
        }
    });
}
