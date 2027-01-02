//! Session operations over the history read model: loading persisted
//! history at open, `history_page` and `tx_detail`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use dashcore::ephemerealdata::instant_lock::InstantLock;
use dashcore::{OutPoint, ScriptBuf, Transaction, Txid};
use dw_appdb::{AppDb, LabelKind};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use key_wallet::managed_account::managed_account_type::ManagedAccountType;
use key_wallet::managed_account::managed_core_funds_account::ManagedCoreFundsAccount;
use key_wallet::managed_account::transaction_record::TransactionRecord;
use key_wallet::transaction_checking::TransactionContext;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::PlatformWalletInfo;
use platform_wallet::changeset::PlatformWalletPersistence;

use crate::events::HeldSend;
use crate::history::{
    AddressChain, ChainView, HistoryPage, HistoryQuery, Labels, Owned, TxDetail, TxEntry,
    detail_of, page, records_of, username_purposes, validate_query,
};
use crate::platform::attribution::Payees;
use crate::session::{Manager, WALLET_DB_FILE};
use crate::{EngineError, NetworkSession, WalletId};

/// Every spent claim the engine restores goes through this one helper, so
/// platform-wallet's claim mirror can see each claimed outpoint: a block
/// that later spends one is then captured as a block spend even though the
/// wallet holds neither the coin nor its claimant's record.
pub(crate) fn restore_spent_claims(
    info: &mut PlatformWalletInfo,
    claims: &[(OutPoint, Option<Txid>)],
) -> Vec<OutPoint> {
    #[cfg(test)]
    (claims_restored().lock().unwrap_or_else(|p| p.into_inner()))
        .extend(claims.iter().map(|(o, _)| *o));
    info.restore_spent_outpoints(claims)
}

/// Tests: every outpoint [`restore_spent_claims`] restored a claim on.
#[cfg(test)]
pub(crate) fn claims_restored() -> &'static std::sync::Mutex<HashSet<OutPoint>> {
    static RESTORED: std::sync::OnceLock<std::sync::Mutex<HashSet<OutPoint>>> =
        std::sync::OnceLock::new();
    RESTORED.get_or_init(Default::default)
}

/// Every script the wallet's funds accounts own: BIP44 and BIP32 accounts,
/// DIP9 CoinJoin accounts and DashPay receiving accounts. Watch-only DashPay
/// contact accounts are not the wallet's.
pub(crate) fn owned_scripts(info: &PlatformWalletInfo) -> HashMap<ScriptBuf, Owned> {
    let accounts = &info.core_wallet.accounts;
    let mut map = HashMap::new();
    let mut add = |account: &ManagedCoreFundsAccount, coinjoin: bool| {
        let pools: Vec<(
            &key_wallet::managed_account::address_pool::AddressPool,
            AddressChain,
        )> = match account.managed_account_type() {
            ManagedAccountType::Standard {
                external_addresses,
                internal_addresses,
                ..
            }
            | ManagedAccountType::CoinJoin {
                external_addresses,
                internal_addresses,
                ..
            } => vec![
                (external_addresses, AddressChain::Receiving),
                (internal_addresses, AddressChain::Change),
            ],
            other => other
                .address_pools()
                .into_iter()
                .map(|p| (p, AddressChain::Receiving))
                .collect(),
        };
        for (pool, chain) in pools {
            for info in pool.addresses().values() {
                map.insert(
                    info.address.script_pubkey(),
                    Owned::new(info.address.clone(), chain, coinjoin),
                );
            }
        }
    };
    for a in accounts.standard_bip44_accounts.values() {
        add(a, false);
    }
    for a in accounts.standard_bip32_accounts.values() {
        add(a, false);
    }
    for a in accounts.coinjoin_accounts.values() {
        add(a, true);
    }
    for a in accounts.dashpay_receival_accounts.values() {
        add(a, false);
    }
    map
}

/// Every address of the wallet's asset-lock funding accounts, by what a
/// lock crediting it is for (platform-wallet's `funding_family`): the
/// seed derives them, so a restore classifies its locks as the device that
/// made them did.
pub(crate) fn funding_scripts(
    info: &PlatformWalletInfo,
) -> BTreeMap<ScriptBuf, crate::history::LockFamily> {
    use crate::history::LockFamily;
    use key_wallet::managed_account::managed_core_keys_account::ManagedCoreKeysAccount;
    let accounts = &info.core_wallet.accounts;
    let mut map = BTreeMap::new();
    let mut add = |account: Option<&ManagedCoreKeysAccount>, family: LockFamily| {
        for pool in account
            .into_iter()
            .flat_map(|a| a.managed_account_type().address_pools())
        {
            for info in pool.addresses().values() {
                map.insert(info.address.script_pubkey(), family);
            }
        }
    };
    add(
        accounts.asset_lock_shielded_address_topup.as_ref(),
        LockFamily::Shield,
    );
    add(
        accounts.asset_lock_address_topup.as_ref(),
        LockFamily::PlatformTopUp,
    );
    add(
        accounts.identity_registration.as_ref(),
        LockFamily::Registration,
    );
    add(
        accounts.identity_topup_not_bound.as_ref(),
        LockFamily::TopUp(None),
    );
    add(
        accounts.identity_invitation.as_ref(),
        LockFamily::Invitation,
    );
    for (index, account) in &accounts.identity_topup {
        add(Some(account), LockFamily::TopUp(Some(index.get())));
    }
    map
}

/// Tests: how the next history load's first stored record read goes wrong
/// (`SessionHub::record_read_fault`).
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) enum RecordFault {
    /// The read fails.
    Error,
    /// The listed record reads as absent.
    Missing,
    /// The record read names another txid.
    Mismatched,
    /// The record read holds another transaction.
    OtherTransaction,
}

#[cfg(test)]
impl RecordFault {
    fn apply(
        self,
        read: Result<Option<TransactionRecord>, platform_wallet::changeset::PersistenceError>,
    ) -> Result<Option<TransactionRecord>, platform_wallet::changeset::PersistenceError> {
        match self {
            Self::Error => Err(platform_wallet::changeset::PersistenceError::LockPoisoned),
            Self::Missing => Ok(None),
            Self::Mismatched => read.map(|r| {
                r.map(|mut r| {
                    r.txid = Txid::all_zeros();
                    r
                })
            }),
            Self::OtherTransaction => read.map(|r| {
                r.map(|mut r| {
                    r.transaction.lock_time = r.transaction.lock_time.wrapping_add(1);
                    r
                })
            }),
        }
    }
}

/// Height of the ChainLock key-wallet applied to the wallet: the only one
/// its finality order lets beat an InstantSend lock.
pub(crate) fn applied_chainlock(info: &PlatformWalletInfo) -> Option<u32> {
    (info.core_wallet.metadata.last_applied_chain_lock.as_ref()).map(|c| c.block_height)
}

/// One wallet's stored transactions: those whose record is stored, and the
/// recordless ones (height-only rows, kept for their coins).
#[derive(Default, Clone)]
pub(crate) struct Persisted {
    pub(crate) records: Vec<Txid>,
    pub(crate) recordless: HashSet<Txid>,
    /// Of `recordless`, the rows without a height: an unconfirmed coin's,
    /// no evidence that its transaction settled.
    pub(crate) unconfirmed: HashSet<Txid>,
    /// Spends the store's open dropped as not signed by their coins'
    /// owner: never restored from a mark. This build's repair records them
    /// in the app database ([`crate::store_repair::store_dropped`]); a store
    /// upgraded from the fork keeps the fork's own in
    /// `core_dropped_unsigned_spends`.
    pub(crate) dropped: HashSet<Txid>,
    /// Of `dropped`, those whose verdict may be wrong, so nothing built on
    /// them is dropped with them (#739): a record that doesn't read, the
    /// repair's structural drops, and the fork's drops whose record has an
    /// input script that isn't push-only.
    pub(crate) dropped_doubtful: HashSet<Txid>,
    /// Transactions with a verified InstantSend lock stored and no record,
    /// by the transactions their lock names inputs of: what links a locked
    /// child whose record is gone to its parents (#611).
    pub(crate) lock_parents: HashMap<Txid, Vec<Txid>>,
    /// The same locks, by the coins each names: held spent while no record
    /// spends them (#611).
    pub(crate) lock_inputs: HashMap<Txid, Vec<OutPoint>>,
    /// A stored lock row didn't decode: which transactions it links is
    /// unknown.
    pub(crate) locks_unread: bool,
    /// A `core_transactions` row's txid did not decode. The listing is
    /// incomplete: the load restores no claim and drops nothing (#1220).
    pub(crate) listing_incomplete: bool,
    /// Rows with a height. An unreadable one may be a mined winner, so the
    /// load restores no claim.
    pub(crate) confirmed: HashSet<Txid>,
}

/// What [`persisted_txids`] listed. `wallets_unread` is a row whose
/// `wallet_id` did not decode: every wallet's listing is incomplete.
#[derive(Default, Clone)]
pub(crate) struct TxListing {
    pub wallets: HashMap<[u8; 32], Persisted>,
    pub wallets_unread: bool,
}

/// Tests: how many malformed transaction keys or unreadable records the
/// last loads noticed. A test resets it, injects the fault, and checks it
/// moved. [`FAULT_GATE`] serializes the tests that share these flags.
#[cfg(test)]
pub(crate) static FAULT_HITS: AtomicUsize = AtomicUsize::new(0);

/// Held for a whole test that uses [`FAULT_HITS`], [`FAIL_SENT_MARKS`] or
/// [`FORCE_UNREADABLE`].
#[cfg(test)]
pub(crate) static FAULT_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
fn note_fault() {
    FAULT_HITS.fetch_add(1, Ordering::Relaxed);
}

/// Tests: the next history load of this wallet file's sent marks fails.
/// Keyed by the file so another test's load does not consume it.
#[cfg(test)]
pub(crate) static FAIL_SENT_MARKS: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// Tests: reads of this txid in this wallet file fail until cleared.
/// Survives a new session, unlike [`SessionHub::unreadable_record`].
#[cfg(test)]
pub(crate) static FORCE_UNREADABLE: std::sync::Mutex<Option<(std::path::PathBuf, Txid)>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn force_unreadable(db: &Path, txid: &Txid) -> bool {
    FORCE_UNREADABLE.lock().unwrap().as_ref() == Some(&(db.to_path_buf(), *txid))
}

#[cfg(test)]
fn take_mark_fault(db: &Path) -> bool {
    let mut slot = FAIL_SENT_MARKS.lock().unwrap();
    if slot.as_deref() == Some(db) {
        *slot = None;
        note_fault();
        true
    } else {
        false
    }
}

impl Persisted {
    /// Adds the claims the open's repair dropped from `wallet`'s store
    /// ([`crate::store_repair::store_dropped`]); false when they don't read.
    pub(crate) fn add_store_dropped(&mut self, appdb: &AppDb, wallet: WalletId) -> bool {
        let held = |t: &Txid| self.records.contains(t) || self.recordless.contains(t);
        match crate::store_repair::store_dropped(appdb, wallet, held) {
            Ok((dropped, doubtful)) => {
                self.dropped.extend(dropped);
                self.dropped_doubtful.extend(doubtful);
                true
            }
            Err(e) => {
                tracing::warn!(%wallet, error = %e, "could not read the claims the store's repair dropped");
                false
            }
        }
    }

    /// Whether a load restores `txid`'s claims from its sent mark: not a
    /// spend the store's open dropped, nor an abandoned payment whose saved
    /// copy doesn't read back (`unread`) unless the store still holds it.
    pub(crate) fn keeps_mark(&self, txid: &Txid, unread: &BTreeSet<Txid>) -> bool {
        !self.dropped.contains(txid)
            && (!unread.contains(txid)
                || self.records.contains(txid)
                || self.recordless.contains(txid))
    }
}

/// Txids of the stored transactions per wallet, read from `wallet.sqlite`
/// over a read-only connection (SqlitePersister has no enumeration API;
/// `get_core_tx_record` then reads each record).
/// The stored records of `wallet` named by `txids` that `read` returns:
/// each the listed key's record, of the transaction it names. The bool is
/// false when one was missing or another's (`missing`) or unreadable
/// (`unreadable`). A database error is unreadable evidence of that txid; a
/// record that is absent or names another transaction is missing evidence
/// (#1221).
#[cfg(test)]
pub(crate) static RECORD_READ_PASSES: std::sync::LazyLock<
    std::sync::Mutex<HashMap<WalletId, usize>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

fn read_records<'a, E: std::fmt::Display>(
    wallet: WalletId,
    txids: impl IntoIterator<Item = &'a Txid>,
    mut read: impl FnMut(&Txid) -> Result<Option<TransactionRecord>, E>,
) -> (Vec<TransactionRecord>, bool, HashSet<Txid>, bool) {
    let mut clean = true;
    let mut missing = false;
    let mut unreadable = HashSet::new();
    #[cfg(test)]
    let mut had_any = false;
    let records = (txids.into_iter())
        .filter_map(|t| {
            #[cfg(test)]
            {
                had_any = true;
            }
            match read(t) {
                Ok(Some(r)) if r.txid == *t && r.transaction.txid() == *t => Some(r),
                Ok(found) => {
                    tracing::warn!(%wallet, txid = %t, found = ?found.map(|r| r.txid), "a listed transaction record is missing or another's");
                    clean = false;
                    missing = true;
                    None
                }
                Err(e) => {
                    tracing::warn!(%wallet, txid = %t, error = %e, "unreadable transaction record");
                    clean = false;
                    unreadable.insert(*t);
                    #[cfg(test)]
                    note_fault();
                    None
                }
            }
        })
        .collect();
    #[cfg(test)]
    if had_any {
        *RECORD_READ_PASSES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(wallet)
            .or_default() += 1;
    }
    (records, clean, unreadable, missing)
}

pub(crate) fn persisted_txids(db_path: &Path) -> Result<TxListing, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut stmt = conn.prepare(
        "SELECT wallet_id, txid, record_blob IS NULL, height IS NULL FROM core_transactions",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, bool>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })?;
    let mut out: HashMap<[u8; 32], Persisted> = HashMap::new();
    let mut wallets_unread = false;
    for row in rows {
        let (wallet, txid, recordless, unconfirmed) = row?;
        let Ok(wallet) = <[u8; 32]>::try_from(wallet) else {
            wallets_unread = true;
            #[cfg(test)]
            note_fault();
            continue;
        };
        let Ok(txid) = Txid::from_slice(&txid) else {
            out.entry(wallet).or_default().listing_incomplete = true;
            #[cfg(test)]
            note_fault();
            continue;
        };
        let persisted = out.entry(wallet).or_default();
        if !unconfirmed {
            persisted.confirmed.insert(txid);
        }
        if recordless && unconfirmed {
            persisted.unconfirmed.insert(txid);
        }
        if recordless {
            persisted.recordless.insert(txid);
        } else {
            persisted.records.push(txid);
        }
    }
    type Row = (Vec<u8>, Vec<u8>, Option<Vec<u8>>);
    let dropped = || -> Result<Vec<Row>, rusqlite::Error> {
        let mut stmt = conn.prepare(
            "SELECT wallet_id, txid, \
             CASE WHEN length(record_blob) <= ?1 THEN record_blob END \
             FROM core_dropped_unsigned_spends",
        )?;
        let rows = stmt.query_map([lock_size_limit()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    };
    match dropped() {
        Ok(rows) => {
            for (wallet, txid, blob) in rows {
                let (Ok(wallet), Ok(txid)) =
                    (<[u8; 32]>::try_from(wallet), Txid::from_slice(&txid))
                else {
                    continue;
                };
                let record = blob.as_deref().and_then(decode_record);
                // The store doesn't say which input it found unsigned: one
                // input that isn't push-only makes the verdict doubtful.
                let doubtful = !record.is_some_and(|r| {
                    r.txid == txid
                        && r.transaction.txid() == txid
                        && (r.transaction.input.iter())
                            .all(|i| crate::tx_actions::push_only(&i.script_sig))
                });
                let persisted = out.entry(wallet).or_default();
                persisted.dropped.insert(txid);
                if doubtful {
                    persisted.dropped_doubtful.insert(txid);
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not read the spends the store dropped as unsigned")
        }
    }
    // Verified locks of transactions without a record; one with a record
    // links through its record's inputs. A failed query fails the listing,
    // so no wallet loads complete without them. As in the store, a blob
    // over its size limit isn't read (SQLite returns NULL for it), and the
    // wallet's locks count as unread.
    let mut stmt = conn.prepare(LOCKS_WITHOUT_RECORD)?;
    let rows = stmt.query_map([lock_size_limit()], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, Option<Vec<u8>>>(2)?,
        ))
    })?;
    for row in rows {
        let (wallet, txid, blob) = row?;
        let Ok(wallet) = <[u8; 32]>::try_from(wallet) else {
            continue;
        };
        let persisted = out.entry(wallet).or_default();
        let Ok(txid) = Txid::from_slice(&txid) else {
            persisted.locks_unread = true;
            continue;
        };
        match blob.as_deref().and_then(decode_lock) {
            Some(lock) if lock.txid == txid => {
                let parents = lock.inputs.iter().map(|o| o.txid).collect();
                persisted.lock_parents.insert(txid, parents);
                persisted.lock_inputs.insert(txid, lock.inputs);
            }
            // The store ignores a lock row for another transaction too.
            Some(lock) => {
                tracing::warn!(%txid, lock_txid = %lock.txid, "a stored lock names another transaction; ignored");
            }
            None => {
                let oversize = blob.is_none();
                tracing::warn!(%txid, oversize, "a stored InstantSend lock is unreadable");
                persisted.locks_unread = true;
            }
        }
    }
    Ok(TxListing {
        wallets: out,
        wallets_unread,
    })
}

/// Lock rows with no record, their blob NULL when over `?1` bytes.
const LOCKS_WITHOUT_RECORD: &str = "SELECT l.wallet_id, l.txid, \
     CASE WHEN length(l.islock_blob) <= ?1 THEN l.islock_blob END \
     FROM core_instant_locks l WHERE NOT EXISTS \
     (SELECT 1 FROM core_transactions t WHERE t.wallet_id = l.wallet_id \
     AND t.txid = l.txid AND t.record_blob IS NOT NULL)";

pub(crate) fn lock_size_limit() -> i64 {
    i64::try_from(platform_wallet_storage::SIZE_LIMIT_BYTES).unwrap_or(i64::MAX)
}

/// A stored blob, decoded as the store encodes it, every byte used.
pub(crate) fn decode_stored<T: serde::de::DeserializeOwned>(blob: &[u8]) -> Option<T> {
    let config =
        bincode::config::standard().with_limit::<{ platform_wallet_storage::SIZE_LIMIT_BYTES }>();
    match bincode::serde::decode_from_slice(blob, config) {
        Ok((value, used)) if used == blob.len() => Some(value),
        _ => None,
    }
}

/// A stored record's blob, decoded as the store encodes it.
pub(crate) fn decode_record(blob: &[u8]) -> Option<TransactionRecord> {
    decode_stored(blob)
}

/// A stored lock row's blob, decoded as the store encodes it.
pub(crate) fn decode_lock(blob: &[u8]) -> Option<dashcore::InstantLock> {
    decode_stored(blob)
}

/// The lock rows stored for some transactions: those with one stored as
/// verified, and those whose rows are all unverified (#859).
#[derive(Debug, Default)]
pub(crate) struct StoredLocks {
    pub verified: HashSet<Txid>,
    pub unverified: HashSet<Txid>,
}

/// Of `txids`, those with an output of theirs stored for `wallet`, and
/// those with an InstantSend lock stored for them.
pub(crate) fn txids_with_outputs_and_locks(
    db_path: &Path,
    wallet: WalletId,
    txids: impl IntoIterator<Item = Txid>,
) -> Result<(HashSet<Txid>, StoredLocks), rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut outputs = conn.prepare(
        "SELECT 1 FROM core_utxos WHERE wallet_id = ?1 AND substr(outpoint, 2, 32) = ?2 LIMIT 1",
    )?;
    let mut locks =
        conn.prepare("SELECT 1 FROM core_instant_locks WHERE wallet_id = ?1 AND txid = ?2")?;
    let (mut with_outputs, mut locked) = (HashSet::new(), StoredLocks::default());
    for txid in txids {
        let key = rusqlite::params![wallet.0.as_slice(), AsRef::<[u8]>::as_ref(&txid)];
        if outputs.exists(key)? {
            with_outputs.insert(txid);
        }
        if locks.exists(key)? {
            locked.verified.insert(txid);
        }
    }
    Ok((with_outputs, locked))
}

/// What the store has of a payment's InstantSend lock: the library stores only verified ones.
pub(crate) enum VerifiedLock {
    Absent,
    Valid(dashcore::InstantLock),
    /// It does not decode, is too large, or names another transaction: it says nothing.
    Unreadable,
}

/// The lock row of `txid` that `wallet` has stored.
pub(crate) fn read_verified_lock(
    conn: &rusqlite::Connection,
    wallet: WalletId,
    txid: &Txid,
) -> Result<VerifiedLock, rusqlite::Error> {
    use rusqlite::OptionalExtension as _;
    let blob: Option<Option<Vec<u8>>> = conn
        .query_row(
            "SELECT CASE WHEN length(islock_blob) <= ?3 THEN islock_blob END \
             FROM core_instant_locks WHERE wallet_id = ?1 AND txid = ?2",
            rusqlite::params![
                wallet.0.as_slice(),
                AsRef::<[u8]>::as_ref(txid),
                lock_size_limit()
            ],
            |r| r.get(0),
        )
        .optional()?;
    let Some(blob) = blob else {
        return Ok(VerifiedLock::Absent);
    };
    Ok(match blob.as_deref().and_then(decode_lock) {
        Some(lock) if lock.txid == *txid => VerifiedLock::Valid(lock),
        _ => VerifiedLock::Unreadable,
    })
}

/// Whether `wallet` has a verified InstantSend lock of `txid` stored; an error where
/// that says nothing ([`VerifiedLock::Unreadable`]).
pub(crate) fn verified_lock(
    db_path: &Path,
    wallet: WalletId,
    txid: &Txid,
) -> Result<bool, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    match read_verified_lock(&conn, wallet, txid)? {
        VerifiedLock::Absent => Ok(false),
        VerifiedLock::Valid(_) => Ok(true),
        VerifiedLock::Unreadable => Err(rusqlite::Error::InvalidColumnType(
            0,
            "islock_blob".to_owned(),
            rusqlite::types::Type::Blob,
        )),
    }
}

/// The parts of a [`ChainView`] read from the library's state.
pub(crate) struct ViewParts {
    pub owned: HashMap<ScriptBuf, Owned>,
    pub funding: BTreeMap<ScriptBuf, crate::history::LockFamily>,
    pub payees: Payees,
    pub tip: u32,
    pub chainlock_height: Option<u32>,
    pub drops: crate::history::Drops,
}

impl ViewParts {
    pub(crate) fn view<'a>(
        &'a self,
        history: &'a crate::history::WalletHistory,
        network: dashcore::Network,
    ) -> ChainView<'a> {
        ChainView {
            owned: &self.owned,
            funding: &self.funding,
            history: &history.txs,
            lock_unverified: &history.fork_unverified,
            locks_awaited: &history.locks_awaited,
            tip: self.tip,
            chainlock_height: self.chainlock_height,
            network,
            payees: &self.payees,
            drops: &self.drops,
        }
    }
}

/// `sent`, and every payment of `h` a fork took out of its block, whoever made it,
/// with the coins of the wallet it spends.
fn with_replaced(
    h: &crate::history::WalletHistory,
    sent: &crate::tx_actions::Sent,
) -> crate::tx_actions::Sent {
    let mut all = sent.clone();
    for (txid, e) in (h.fork_replaced.keys()).filter_map(|t| Some((*t, h.txs.get(t)?))) {
        let coins: BTreeSet<OutPoint> = (e.own_inputs.keys())
            .filter_map(|n| Some(e.tx.input.get(*n as usize)?.previous_output))
            .collect();
        if !coins.is_empty() {
            (all.entry(txid).or_default().coins).extend(coins);
        }
    }
    all
}

/// Coins, each with the payment that claims it.
type Claims = Vec<(OutPoint, Txid)>;

/// Of `claims`, those to restore, and those of payments that share a coin with one of
/// them. A payment with a coin that a block spent (`spent`) claims nothing. Of payments that
/// share a coin only one claims it, the one that does already (`claimed`): key-wallet never
/// gives back a coin two claim.
fn one_claimant(
    mut claims: Claims,
    spent: impl Fn(&OutPoint, &Txid) -> bool,
    claimed: impl Fn(&OutPoint) -> Option<Txid>,
) -> (Claims, Claims) {
    let beaten: BTreeSet<Txid> = (claims.iter())
        .filter(|(coin, t)| spent(coin, t))
        .map(|(_, t)| *t)
        .collect();
    claims.retain(|(_, t)| !beaten.contains(t));
    let mut claimant: HashMap<OutPoint, Txid> = HashMap::new();
    for (coin, txid) in &claims {
        let one = (claimant.entry(*coin)).or_insert_with(|| claimed(coin).unwrap_or(*txid));
        if claimed(coin).is_none() && txid < one {
            *one = *txid;
        }
    }
    (claims.into_iter()).partition(|(coin, t)| claimant[coin] == *t)
}

/// The claims of the payments of `h` a fork took out of their block, and which of
/// those payments are locked. One key-wallet holds a record of (`recorded`), or
/// swept, is left to it. So is a coin it holds (`held`): the history keeps that one
/// back (`crate::withhold`).
fn replaced_claims(
    h: &crate::history::WalletHistory,
    recorded: impl Fn(&Txid) -> bool,
    held: impl Fn(&OutPoint) -> bool,
    proves_final: impl Fn(&TxEntry) -> bool,
) -> (Vec<(OutPoint, Txid)>, HashSet<Txid>) {
    let replaced = with_replaced(h, &Default::default());
    let mut claims = crate::history::unmined_own_spends(&h.txs, &replaced, proves_final);
    claims.retain(|(o, t)| !h.swept.contains(t) && !recorded(t) && !held(o));
    let locked = crate::history::locked_claimants(&h.txs, &claims);
    (claims, locked)
}

/// The spend claims a load chooses for `h` from the payments this app sent
/// (`sent`) and those of [`with_replaced`], under the guard that installs them, and
/// the claimants the history holds locked. Spends key-wallet holds a record of this
/// session, or swept, are left to it.
///
/// `recorded` is [`crate::history::WalletHistory::as_recorded`] of `h`.
fn claim_choice(
    h: &crate::history::WalletHistory,
    recorded: &HashMap<Txid, TxEntry>,
    sent: &crate::tx_actions::Sent,
    proves_final: impl Fn(&TxEntry) -> bool,
) -> (Vec<(OutPoint, Txid)>, HashSet<Txid>) {
    let all = with_replaced(h, sent);
    let mut claims = crate::history::unmined_own_spends(recorded, &all, proves_final);
    // An incomplete load still claims an unlocked payment (#1221). A locked
    // one keeps the hold the history already applies without a claim.
    if h.load_incomplete {
        // A payment known only from its mark stays claimed. One the history
        // holds locked keeps the lock's hold instead of a claim.
        claims.retain(|(_, spender)| match h.txs.get(spender) {
            Some(e) => !e.instant_locked || h.unreadable_records.contains(spender),
            None => true,
        });
    }
    claims.extend(unreadable_payment_claims(h, sent));
    claims.retain(|(_, spender)| !h.session_held.contains(spender) && !h.swept.contains(spender));
    let locked = crate::history::locked_claimants(&h.txs, &claims);
    (claims, locked)
}

/// Payments the app sent, each with the wallet's coins it spends.
type OnTheirWay = Vec<(Txid, BTreeSet<OutPoint>)>;

/// Coins of a sent payment whose stored record did not read, from its mark,
/// until a read succeeds (#1221). A payment a mined or locked transaction
/// already beats on one of those coins claims nothing: that coin is the
/// winner's.
fn unreadable_payment_claims(
    h: &crate::history::WalletHistory,
    sent: &crate::tx_actions::Sent,
) -> Vec<(OutPoint, Txid)> {
    if h.unreadable_records.is_empty() {
        return Vec::new();
    }
    let taken = taken_coins(h);
    (sent.iter())
        .filter(|(t, m)| {
            h.unreadable_records.contains(*t)
                && m.kept
                && !h.txs.contains_key(*t)
                && !m.coins.iter().any(|o| taken.contains(o))
        })
        .flat_map(|(t, m)| m.coins.iter().map(move |o| (*o, *t)))
        .collect()
}

/// Of `unsettled`, the payments whose coins are to be held: those whose coins the load does not
/// claim. With `claims` it claims those of the ones `h` lists, but not of one that loses a coin
/// to another payment for now, of a locked one only when it read everything, and of the ones
/// whose record did not read. Whether a payment is over is judged when the holds are read, but
/// for what `block_spends` says of one that `h` does not list.
fn to_hold(
    h: &crate::history::WalletHistory,
    unsettled: OnTheirWay,
    claims: bool,
    block_spends: &[platform_wallet::changeset::BlockSpend],
) -> Vec<(Txid, HeldSend)> {
    let locked = |e: &TxEntry| h.load_incomplete && crate::history::instant_locked(e);
    let beaten = |t: &Txid, coins: &BTreeSet<OutPoint>| {
        (h.txs.iter())
            .filter(|(other, e)| *other != t && e.network_has())
            .any(|(_, e)| (e.tx.input.iter()).any(|i| coins.contains(&i.previous_output)))
    };
    let claimed = |t: &Txid, coins: &BTreeSet<OutPoint>| {
        let listed = |e: &TxEntry| claims && !locked(e) && !beaten(t, coins);
        h.unreadable_records.contains(t) || h.txs.get(t).is_some_and(listed)
    };
    // What `h` says of one that it lists goes first.
    let spends: Vec<_> = (block_spends.iter())
        .filter(|s| !h.txs.contains_key(&s.spender_txid))
        .cloned()
        .collect();
    (unsettled.into_iter())
        .filter(|(t, coins)| !claimed(t, coins) && !h.swept.contains(t))
        .map(|(t, coins)| {
            let mut held = HeldSend {
                coins,
                ..Default::default()
            };
            held.beaten = held.beaten_by(&t, &spends);
            (t, held)
        })
        .collect()
}

/// The coins that payments of `h` in a block, or locked, spend.
fn taken_coins(h: &crate::history::WalletHistory) -> BTreeSet<OutPoint> {
    (h.txs.values())
        .filter(|e| e.context.block_info().is_some() || e.instant_locked)
        .flat_map(|e| e.tx.input.iter().map(|i| i.previous_output))
        .collect()
}

/// The last load's sent marks of `h` that the app database still holds
/// (`current`, when it read) and that were not dropped since, and the
/// payments `txid`'s lock can revive: `txid` and its unlocked descendants
/// out of a block. None when the load restored no claim or none of them
/// has a mark.
fn revived_marks(
    h: &crate::history::WalletHistory,
    txid: Txid,
    current: Option<&HashSet<Txid>>,
) -> Option<(crate::tx_actions::Sent, HashSet<Txid>)> {
    let marks = h.claim_marks.as_ref()?;
    let mut revived: HashSet<Txid> = crate::history::unmined_children(&h.txs, &[txid])
        .into_iter()
        .collect();
    revived.insert(txid);
    let kept = |t: &Txid| current.is_none_or(|c| c.contains(t)) && !h.drops.contains_key(t);
    if !revived.iter().any(|t| marks.contains_key(t) && kept(t)) {
        return None;
    }
    let sent = (marks.iter())
        .filter(|(t, _)| kept(t))
        .map(|(t, m)| (*t, m.clone()))
        .collect();
    Some((sent, revived))
}

enum StoredLock {
    MissingRecord,
    /// The payment is in a block: stored, unless that has its ChainLock.
    Mined,
    Saved,
}

#[cfg(test)]
pub(crate) mod lock_index_fault {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static ARMED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(crate) fn arm(db_path: &Path) {
        ARMED.lock().unwrap().push(db_path.to_path_buf());
    }

    pub(crate) fn take(db_path: &Path) -> bool {
        let mut armed = ARMED.lock().unwrap();
        let found = armed.iter().position(|p| p == db_path);
        found.map(|i| armed.remove(i)).is_some()
    }
}

async fn store_lock(
    live: &crate::session::Live,
    wallet: WalletId,
    txid: Txid,
    lock: &InstantLock,
    recordless: bool,
) -> Result<StoredLock, EngineError> {
    let (persister, store, appdb, lock) = (
        Arc::clone(&live.persister),
        Arc::clone(&live.store),
        Arc::clone(&live.appdb),
        lock.clone(),
    );
    tokio::task::spawn_blocking(move || {
        let storage = |e: platform_wallet::changeset::PersistenceError| {
            EngineError::Storage(format!("storing InstantSend lock: {e}"))
        };
        let record = (persister.get_core_tx_record(wallet.0, &txid)).map_err(storage)?;
        let mined = record.as_ref().is_some_and(|r| r.block_info().is_some());
        match record {
            Some(record) if record.context.is_chain_locked() => return Ok(StoredLock::Mined),
            Some(_) => {}
            None if !recordless
                && !crate::tx_actions::has_recordless_lock_mark(
                    &appdb,
                    wallet,
                    txid,
                    store.is_unloaded(&wallet.0),
                )? =>
            {
                return Ok(StoredLock::MissingRecord);
            }
            None => {}
        }
        let changeset = platform_wallet::changeset::PlatformWalletChangeSet {
            core: Some(platform_wallet::changeset::CoreChangeSet {
                instant_locks_for_non_final_records: BTreeMap::from([(txid, lock)]),
                ..Default::default()
            }),
            ..Default::default()
        };
        store.store(wallet.0, changeset).map_err(storage)?;
        Ok(match mined {
            true => StoredLock::Mined,
            false => StoredLock::Saved,
        })
    })
    .await?
}

/// A wallet's stored history and the payments this app sent, read before
/// the wallet is loaded.
pub(crate) type StoredSpends = (crate::history::WalletHistory, crate::tx_actions::Sent);

/// A transaction, and the height and hash of a block.
type InBlock = (Txid, u32, dashcore::BlockHash);

/// Persisted records, first-seen times and abandoned transactions of one
/// wallet.
struct LoadedHistory {
    wallet: WalletId,
    records: Vec<TransactionRecord>,
    seen: Vec<(String, u64)>,
    abandoned: Vec<(Txid, dashcore::Transaction)>,
    /// [`crate::tx_actions::load_defeats`].
    defeats: std::collections::HashMap<Txid, crate::history::Defeat>,
    /// [`crate::tx_actions::load_defeats_swept`].
    defeats_swept: HashSet<Txid>,
    /// [`crate::tx_actions::load_beaten_locks`].
    beaten_locks: std::collections::HashSet<Txid>,
    /// [`crate::tx_actions::load_drop_inputs`].
    drop_inputs: BTreeMap<Txid, crate::tx_actions::OwnInputs>,
    /// [`crate::rescan_hold::load_for_open`].
    rescan_holds: BTreeMap<OutPoint, crate::rescan_hold::RescanHold>,
    /// [`crate::fork_marks::load`].
    fork_marks: crate::fork_marks::ForkMarks,
    /// The marked records with an InstantSend lock stored for them.
    fork_locked: StoredLocks,
    /// The marks and their locks read.
    forks_read: bool,
    /// [`crate::dropped_locks::awaited`]; `None` when it did not read.
    locks_awaited: Option<BTreeSet<Txid>>,
    /// The wallet's coins processed blocks spent, and the saved headers at those of the
    /// payments no record has in that block.
    block_spends: Vec<platform_wallet::changeset::BlockSpend>,
    spend_headers: crate::chain_gaps::SavedHeaders,
    /// The payments this app sent (#88).
    sent: crate::tx_actions::Sent,
    /// Those of `sent` not known to be over.
    unsettled: OnTheirWay,
    /// Every stored record was listed and read, and so were the abandoned
    /// and sent marks: the pruning of marks needs all three.
    complete: bool,
    /// As `complete`, but the sent marks' saved copies may not have read
    /// (`SentRead::CoinsOnly`): enough to restore the spend claims. An
    /// unreadable unconfirmed record does not clear it (#1221); a malformed
    /// key, a missing record, or an unreadable mined record does.
    claims: bool,
    /// Every stored transaction of the wallet, with a record or not, when
    /// every stored record was listed and read; else none.
    stored: HashSet<Txid>,
    /// Of `stored`, those that settle a sent payment: a record, or a
    /// height-only row with a height.
    settled: HashSet<Txid>,
    /// [`Persisted::lock_parents`].
    lock_parents: HashMap<Txid, Vec<Txid>>,
    /// [`Persisted::lock_inputs`].
    lock_inputs: HashMap<Txid, Vec<OutPoint>>,
    /// The transactions the store dropped as unsigned claims
    /// ([`Persisted::dropped`]), those key-wallet swept as claims
    /// (`tx_actions::claims_swept`) and what the claim rule dropped
    /// ([`crate::tx_actions::load_dropped`]): their children are the claim
    /// rule's, never orphans. Not `dropped`, which seeds the claim rule's
    /// own drop at this load.
    orphan_exempt: HashSet<Txid>,
    /// [`Persisted::dropped`] (never-valid claims) and what this app
    /// dropped ([`crate::tx_actions::load_dropped`]).
    dropped: crate::tx_actions::Dead,
    /// [`crate::store_repair::store_restored`]; `None` when it didn't read.
    put_back: Option<HashSet<Txid>>,
    /// The restore holds (`restore_gate`), and whether a build waits for
    /// this load; `None` when they didn't read.
    restore_holds: Option<(std::collections::BTreeMap<Txid, BTreeSet<OutPoint>>, bool)>,
    /// Records a database error kept from the load (#1221).
    unreadable: HashSet<Txid>,
    /// Coins of sent payments among `unreadable`.
    unread_holds: BTreeSet<OutPoint>,
    /// [`Persisted::listing_incomplete`] or a row whose wallet id did not
    /// decode.
    listing_gap: bool,
    /// The sent marks could not be read.
    marks_unread: bool,
    abandoned_unread: bool,
    abandoned_uncopied: BTreeSet<Txid>,
}

impl NetworkSession {
    /// Fills the history store at open: persisted records first (they
    /// include chainlocked transactions platform-wallet no longer keeps in
    /// memory), then the in-memory records, then first-seen times.
    pub(crate) async fn load_history(self: &Arc<Self>) -> Result<(), EngineError> {
        let ids: Vec<WalletId> = self
            .manager()?
            .list_wallet_ids_blocking()
            .into_iter()
            .map(WalletId)
            .collect();
        self.load_history_for(ids).await
    }

    /// [`Self::load_history`] for some wallets (a wallet just loaded).
    pub(crate) async fn load_history_for(
        self: &Arc<Self>,
        ids: Vec<WalletId>,
    ) -> Result<(), EngineError> {
        #[cfg(test)]
        let fail = (self.hub.fail_history_read).swap(false, std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let fail = false;
        #[cfg(test)]
        let fail_dropped =
            (self.hub.fail_dropped_read).swap(false, std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let fail_dropped = false;
        #[cfg(test)]
        let fail_forks =
            (self.hub.fail_forks_read).swap(false, std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let fail_forks = false;
        #[cfg(test)]
        let fail_abandoned =
            (self.hub.fail_abandoned_read).swap(false, std::sync::atomic::Ordering::SeqCst);
        #[cfg(test)]
        let fail_restored =
            (self.hub.fail_restored_read).swap(false, std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let fail_restored = false;
        #[cfg(test)]
        let fault = self.hub.record_read_fault.lock().unwrap().take();
        #[cfg(test)]
        let unreadable = self.hub.unreadable_record.lock().unwrap().0.take();
        let live = self.live()?;
        let db_path = self.data_dir().join(WALLET_DB_FILE);
        let data_dir = self.data_dir().to_path_buf();
        let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
        let wallet_ids = ids.clone();
        let network = self.network.core_network();
        let marks: HashMap<WalletId, _> = (ids.iter())
            .map(|id| (*id, live.store.forks.seen(id.0)))
            .collect();
        let loaded = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let mut fault = fault;
            let listing = if fail {
                Err(rusqlite::Error::InvalidQuery)
            } else {
                persisted_txids(&db_path)
            };
            let (txids, listed, wallets_unread) = match listing {
                Ok(listing) => (listing.wallets, true, listing.wallets_unread),
                Err(e) => {
                    tracing::warn!(error = %e, "could not list persisted transactions; history starts empty");
                    (HashMap::new(), false, false)
                }
            };
            wallet_ids
                .into_iter()
                .map(|wallet| {
                    let mut persisted = txids.get(&wallet.0).cloned().unwrap_or_default();
                    if wallets_unread {
                        persisted.listing_incomplete = true;
                    }
                    let store_read = persisted.add_store_dropped(&appdb, wallet);
                    let (records, read, unreadable, missing) =
                        read_records(wallet, &persisted.records, |t| {
                        let read = persister.get_core_tx_record(wallet.0, t);
                        #[cfg(test)]
                        let read = match fault.take() {
                            Some(f) => f.apply(read),
                            None => read,
                        };
                        #[cfg(test)]
                        let read = match unreadable == Some(*t) || force_unreadable(&db_path, t) {
                            true => RecordFault::Error.apply(read),
                            false => read,
                        };
                        read
                    });
                    let winner_unread =
                        (unreadable.iter()).any(|t| persisted.confirmed.contains(t));
                    let listing_ok = listed && !persisted.listing_incomplete;
                    let clean = listing_ok && read && !missing && !winner_unread;
                    let seen = appdb.tx_seen_times(&wallet.to_string()).unwrap_or_else(|e| {
                        tracing::warn!(%wallet, error = %e, "could not read first-seen times");
                        Vec::new()
                    });
                    let (abandoned, marks_read) = crate::tx_actions::load_abandoned(&appdb, wallet);
                    #[cfg(test)]
                    let (abandoned, marks_read) = match fail_abandoned {
                        true => (Default::default(), false),
                        false => (abandoned, marks_read),
                    };
                    let defeats = crate::tx_actions::load_defeats(&appdb, wallet);
                    let mut defeats_swept = crate::tx_actions::load_defeats_swept(&appdb, wallet);
                    crate::tx_actions::backfill_defeats_swept(
                        &appdb,
                        &db_path,
                        wallet,
                        &defeats,
                        &abandoned.copies,
                        &mut defeats_swept,
                    );
                    let beaten_locks = crate::tx_actions::load_beaten_locks(&appdb, wallet);
                    let drop_inputs = crate::tx_actions::load_drop_inputs(&appdb, wallet, network);
                    let (rescan_holds, holds_read) =
                        match crate::rescan_hold::load_for_open(&appdb, wallet) {
                            Ok(holds) => (holds, true),
                            Err(e) => {
                                tracing::warn!(%wallet, error = %e, "could not read the coins waiting for a rescan: every coin an abandoned payment spent waits");
                                let spent = (abandoned.copies.iter())
                                    .flat_map(|(_, tx)| tx.input.iter().map(|i| i.previous_output));
                                (spent.map(|o| (o, crate::rescan_hold::RescanHold::unread())).collect(), false)
                            }
                        };
                    let (fork_marks, mut forks_read) = match (!fail_forks).then(|| crate::fork_marks::load(&appdb, wallet)) {
                        Some(Ok(marks)) => (marks, true),
                        Some(Err(e)) => {
                            tracing::warn!(%wallet, error = %e, "could not read the records a fork replaced: every record above the ChainLock waits for its header");
                            (crate::fork_marks::ForkMarks::new(), false)
                        }
                        None => (crate::fork_marks::ForkMarks::new(), false),
                    };
                    let fork_locked = match fork_marks.is_empty() {
                        true => StoredLocks::default(),
                        false => match txids_with_outputs_and_locks(&db_path, wallet, fork_marks.keys().copied()) {
                            Ok((_, locked)) => locked,
                            Err(e) => {
                                tracing::warn!(%wallet, error = %e, "could not read the locks of the records a fork replaced: each counts as locked");
                                forks_read = false;
                                StoredLocks {
                                    verified: fork_marks.keys().copied().collect(),
                                    unverified: HashSet::new(),
                                }
                            }
                        }
                    };
                    let locks_awaited = crate::dropped_locks::awaited(&appdb, wallet)
                        .inspect_err(|e| tracing::warn!(%wallet, error = %e, "could not read the payments that wait for their lock: none out of a block can be abandoned"))
                        .ok();
                    let block_spends: Vec<_> = match persister.block_spent_outpoints(&wallet.0) {
                        Ok(spends) => spends.into_values().collect(),
                        Err(e) => {
                            tracing::warn!(%wallet, error = %e, "could not read the coins blocks spent: a payment one of them holds can show as unconfirmed");
                            Vec::new()
                        }
                    };
                    let (mut sent, sent_read) = crate::tx_actions::read_sent(&appdb, wallet);
                    #[cfg(test)]
                    let sent_read = if take_mark_fault(&db_path) {
                        crate::tx_actions::SentRead::Failed
                    } else {
                        sent_read
                    };
                    let (dropped_here, dropped_read) = match fail_dropped {
                        true => (crate::tx_actions::Dead::new(), false),
                        false => crate::tx_actions::load_dropped(&appdb, wallet),
                    };
                    sent.retain(|t, _| {
                        persisted.keeps_mark(t, &abandoned.unread) && !dropped_here.contains_key(t)
                    });
                    // A malformed key, a missing record, or an unreadable
                    // mined record restores nothing. An unreadable
                    // unconfirmed record does not: its payment's mark
                    // still claims the coins (#1221).
                    let claims = listing_ok
                        && !missing
                        && !winner_unread
                        && marks_read
                        && sent_read != crate::tx_actions::SentRead::Failed;
                    let ended = |t: &Txid| {
                        persisted.confirmed.contains(t) || abandoned.unread.contains(t)
                    };
                    // The load claims the coins of one whose copy does not read.
                    let unsettled = (sent.iter())
                        .filter(|(_, mark)| mark.kept && (mark.tx.is_some() || !claims))
                        .filter(|(t, _)| !ended(t))
                        .map(|(t, mark)| (*t, mark.coins.clone()))
                        .collect();
                    let abandoned_uncopied = abandoned.unread;
                    let abandoned = abandoned.copies;
                    // Unread, no load is complete: nothing is dropped.
                    let (swept_claims, claims_read) =
                        match crate::tx_actions::claims_swept(&appdb, wallet) {
                            Ok(swept) => (swept, true),
                            Err(e) => {
                                tracing::warn!(%wallet, error = %e, "could not read the claims swept");
                                (HashSet::new(), false)
                            }
                        };
                    let put_back = match fail_restored {
                        true => Err(dw_appdb::AppDbError::Corrupt("test".into())),
                        false => crate::store_repair::store_restored(&appdb, wallet),
                    };
                    let put_back = put_back
                        .inspect_err(|e| tracing::warn!(%wallet, error = %e, "could not read the claims the store's repair put back: no other spender proves a coin"))
                        .ok();
                    let restore_holds = crate::restore_gate::read_holds(&appdb, wallet)
                        .and_then(|h| Ok((h, crate::restore_gate::build_pending(&appdb, wallet)?)))
                        .inspect_err(|e| {
                            tracing::warn!(%wallet, error = %e, "could not read the restore holds")
                        })
                        .ok();
                    let stored: HashSet<Txid> = match clean {
                        true => (persisted.records.into_iter())
                            .chain(persisted.recordless)
                            .collect(),
                        false => HashSet::new(),
                    };
                    let settled = (stored.iter())
                        .filter(|t| !persisted.unconfirmed.contains(*t))
                        .copied()
                        .collect();
                    let unread_holds: BTreeSet<OutPoint> = (sent.iter())
                        .filter(|(t, m)| unreadable.contains(*t) && m.kept)
                        .flat_map(|(_, m)| m.coins.iter().copied())
                        .collect();
                    let listing_gap = persisted.listing_incomplete;
                    let marks_unread = sent_read == crate::tx_actions::SentRead::Failed;
                    // Those of the payments whose record names another block, or none.
                    let recorded: HashSet<_> = (records.iter())
                        .filter_map(|r| Some((r.txid, r.context.block_info()?.block_hash())))
                        .collect();
                    let heights: BTreeSet<u32> = (block_spends.iter())
                        .filter(|s| !recorded.contains(&(s.spender_txid, s.block_hash)))
                        .map(|s| s.height)
                        .collect();
                    let spend_headers = match heights.is_empty() {
                        true => Default::default(),
                        false => crate::chain_gaps::saved_headers(&data_dir, &heights).unwrap_or_else(|e| {
                            tracing::warn!(%wallet, error = %e, "could not read the headers of the blocks that spent the wallet's coins");
                            Default::default()
                        }),
                    };
                    LoadedHistory {
                        wallet,
                        records,
                        seen,
                        abandoned,
                        defeats,
                        defeats_swept,
                        beaten_locks,
                        drop_inputs,
                        rescan_holds,
                        fork_marks,
                        fork_locked,
                        forks_read,
                        locks_awaited,
                        block_spends,
                        spend_headers,
                        sent,
                        unsettled,
                        complete: clean
                            && holds_read
                            && forks_read
                            && dropped_read
                            && store_read
                            && !persisted.locks_unread
                            && claims_read
                            && marks_read
                            && sent_read == crate::tx_actions::SentRead::Complete,
                        claims,
                        stored,
                        settled,
                        lock_parents: persisted.lock_parents,
                        lock_inputs: persisted.lock_inputs,
                        orphan_exempt: (persisted.dropped.iter().copied())
                            .chain(swept_claims)
                            .chain(dropped_here.keys().copied())
                            .collect(),
                        dropped: {
                            let mut dead: crate::tx_actions::Dead = (persisted.dropped.iter())
                                .filter(|t| !persisted.dropped_doubtful.contains(*t))
                                .map(|t| (*t, crate::history::DropCause::InvalidClaim))
                                .collect();
                            for (t, cause) in dropped_here {
                                dead.entry(t).or_insert(cause);
                            }
                            dead
                        },
                        put_back,
                        restore_holds,
                        unreadable,
                        unread_holds,
                        listing_gap,
                        marks_unread,
                        abandoned_unread: !marks_read,
                        abandoned_uncopied,
                    }
                })
                .collect::<Vec<_>>()
        })
        .await?;

        #[cfg(test)]
        let pause = self.hub.pause_history.lock().unwrap().take();
        #[cfg(test)]
        if let Some(pause) = pause {
            pause
                .reached
                .store(true, std::sync::atomic::Ordering::SeqCst);
            pause.release.notified().await;
        }
        let wm = live.manager.wallet_manager_arc();
        let wm = wm.read().await;
        let mut sends = Vec::new();
        let mut buildable = Vec::new();
        for LoadedHistory {
            wallet,
            records,
            seen,
            abandoned,
            defeats,
            defeats_swept,
            beaten_locks,
            drop_inputs,
            rescan_holds,
            mut fork_marks,
            fork_locked,
            forks_read,
            locks_awaited,
            block_spends,
            spend_headers,
            sent,
            unsettled,
            complete,
            claims,
            stored,
            settled,
            lock_parents,
            lock_inputs,
            orphan_exempt,
            dropped,
            put_back,
            restore_holds,
            unreadable,
            unread_holds,
            listing_gap,
            marks_unread,
            abandoned_unread,
            abandoned_uncopied,
        } in loaded
        {
            let info = wm.get_wallet_info(&wallet.0);
            // The load applies a tracked asset lock again from its row, always out of a
            // block: a stored record that names one says more.
            let in_blocks: HashSet<Txid> = (records.iter())
                .filter(|r| r.context.block_info().is_some())
                .map(|r| r.txid)
                .collect();
            let replayed = |r: &TransactionRecord| {
                matches!(r.context, TransactionContext::Mempool) && in_blocks.contains(&r.txid)
            };
            let in_memory: Vec<TransactionRecord> = info
                .map(|info| {
                    (info.core_wallet.transaction_history().into_iter())
                        .filter(|r| !replayed(r))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            // The wallet's coins whose transaction is stored (with its
            // record, or a height-only row), read under the same guard as
            // the records: a coin credited after them, or not stored yet,
            // waits for its own event ([`NetworkSession::coin_snapshot`]).
            // A load that failed to read a record, or read one missing or
            // another's, keeps every coin waiting. A contact's record comes
            // only from a store written before platform-wallet stopped
            // persisting those; a contact's ProRegTx is never left to this
            // hold alone: `upsert` keeps it out of sight for its collateral,
            // locked as an own one's.
            let loaded_coins: HashSet<Txid> = match info {
                Some(info) => (crate::coins::read_coins(&info.core_wallet).coins.iter())
                    .map(|c| c.utxo.outpoint.txid)
                    .filter(|t| stored.contains(t))
                    .collect(),
                None => HashSet::new(),
            };
            let seen: HashMap<String, u64> = seen.into_iter().collect();
            let (stale_forks, held, locks_over) =
                self.hub.history.with_wallet_records(wallet, |h, locks| {
                    h.set_loaded_coins(loaded_coins);
                    h.load_incomplete = !complete;
                    let first_load = !h.loaded;
                    h.loaded = true;
                    h.unreadable_records = unreadable;
                    h.unread_holds = unread_holds;
                    h.listing_gap = listing_gap;
                    h.marks_unread = marks_unread;
                    h.abandoned_unread = abandoned_unread;
                    h.abandoned_uncopied = abandoned_uncopied;
                    h.put_back_unread = put_back.is_none();
                    h.put_back = put_back.unwrap_or_default();
                    h.lock_parents = lock_parents;
                    h.lock_inputs = lock_inputs;
                    for r in &records {
                        if !h.awaiting_after_fork(&r.txid) {
                            h.upsert_with_locks(r, None, locks);
                        }
                    }
                    let held: HashSet<Txid> = in_memory.iter().map(|r| r.txid).collect();
                    h.apply_pre_load_forks(&records, &held, locks.overflow);
                    for r in &in_memory {
                        h.upsert_with_locks(r, None, locks);
                    }
                    h.session_held.extend(in_memory.iter().map(|r| r.txid));
                    h.mark_abandoned(&abandoned);
                    h.defeats = defeats;
                    h.defeats_swept = defeats_swept;
                    h.fill_dropped_inputs(&drop_inputs);
                    for (coin, hold) in rescan_holds {
                        h.rescan_holds.entry(coin).or_insert(hold);
                    }
                    for (t, cause) in &dropped {
                        (h.drops).insert(*t, crate::history::DropInfo::new(*cause));
                    }
                    h.restore_holds_unread =
                        restore_holds.as_ref().is_none_or(|(_, pending)| *pending);
                    if let Some((holds, _)) = &restore_holds {
                        h.restore_holds = holds.clone();
                    }
                    if complete {
                        h.add_unrecorded_sends(&sent, &settled, self.network.core_network());
                        for txid in sent.keys() {
                            h.remember_if_buffered(txid, locks);
                        }
                    }
                    // What this session's first load finds spent by an unmined
                    // transaction: a lock on it may have been heard before the
                    // open, and is gone with that session.
                    if first_load {
                        let carried: Vec<OutPoint> = (h.txs.values())
                            .filter(|e| e.context.block_info().is_none())
                            .flat_map(|e| e.tx.input.iter().map(|i| i.previous_output))
                            .collect();
                        h.carried_spends.extend(carried);
                    }
                    for t in &beaten_locks {
                        if let Some(e) = h.txs.get_mut(t) {
                            e.instant_locked = true;
                        }
                    }
                    // Stored apart from the records, which can still say mempool.
                    for t in info
                        .into_iter()
                        .flat_map(|i| i.core_wallet.instant_send_locks())
                    {
                        h.set_instant_locked(t);
                    }
                    for (txid, entry) in h.txs.iter_mut() {
                        if let Some(t) = seen.get(&txid.to_string()) {
                            entry.first_seen = Some(*t);
                        }
                    }
                    let chainlock = (info
                        .and_then(|i| i.core_wallet.metadata.last_applied_chain_lock.as_ref()))
                    .map(|c| c.block_height);
                    if !forks_read {
                        fork_marks.extend(crate::fork_marks::unread_marks(&h.txs, chainlock));
                    }
                    let stale = h.replaced_by_forks(fork_marks, &fork_locked);
                    h.load_block_spends(&block_spends);
                    let locks_over = h.load_locks_awaited(locks_awaited, chainlock, |t| {
                        info.is_some_and(|i| i.core_wallet.instant_send_locks().contains(t))
                    });
                    (
                        stale,
                        to_hold(h, unsettled, claims, &block_spends),
                        locks_over,
                    )
                });
            if !locks_over.is_empty() {
                let appdb = Arc::clone(&live.appdb);
                tokio::task::spawn_blocking(move || {
                    if let Err(e) =
                        crate::dropped_locks::forget_awaited(&appdb, wallet, &locks_over)
                    {
                        tracing::warn!(%wallet, error = %e, "could not forget the locks that came back");
                    }
                });
            }
            for (txid, send) in held {
                self.hub.hold_sent(wallet, txid, send);
            }
            if !stale_forks.is_empty() {
                let (appdb, forks) = (Arc::clone(&live.appdb), Arc::clone(&live.store.forks));
                let marks = marks.get(&wallet).cloned().unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    forks.clear(&appdb, wallet.0, &stale_forks, &marks)
                });
            }
            sends.push((
                wallet,
                sent,
                complete,
                claims,
                settled,
                (stored, orphan_exempt),
                dropped,
                spend_headers,
            ));
            if let (true, Some((_, pending))) = (complete, &restore_holds) {
                buildable.push((wallet, *pending));
            }
        }
        drop(wm);
        for (
            wallet,
            sent,
            complete,
            claims,
            settled,
            (stored, orphan_exempt),
            dropped,
            spend_headers,
        ) in sends
        {
            self.restore_unmined_spends(
                &live.manager,
                wallet,
                &sent,
                (complete, claims),
                (&settled, (&stored, &orphan_exempt)),
            )
            .await;
            // What the history holds built on a claim the store's open
            // dropped as unsigned, or on what this app dropped, is dropped
            // with it (#739).
            if complete && !dropped.is_empty() {
                let _ = self
                    .abandon_on_dead(
                        &live.manager,
                        wallet,
                        &dropped,
                        crate::tx_actions::DeadSource::Load,
                    )
                    .await;
            }
            // The store can give back what a defeat's sweep took (the
            // beaten payment's record, change and lock, #1561): each
            // defeat whose sweep ended and whose payment key-wallet holds
            // again is swept again.
            let defeats: Vec<Txid> = (self.hub.history).read_wallet(&wallet, |h| {
                (h.defeats.keys())
                    .filter(|t| h.held_defeat(t))
                    .copied()
                    .collect()
            });
            let held: Vec<Txid> = {
                let wm = live.manager.wallet_manager_arc();
                let wm = wm.read().await;
                let core = wm.get_wallet_info(&wallet.0).map(|i| &i.core_wallet);
                (defeats.into_iter())
                    .filter(|t| {
                        core.is_some_and(|c| {
                            c.instant_send_locks().contains(t)
                                || (c.accounts.all_accounts().iter())
                                    .any(|a| a.transactions().contains_key(t))
                        })
                    })
                    .collect()
            };
            for txid in held {
                self.resweep_chainlock_defeat(wallet, txid).await;
            }
            // Not before the claims, which are of payments out of a block.
            (self.hub.history).with_wallet(wallet, |h| {
                for (txid, height, hash) in h.spent_in_blocks() {
                    if spend_headers.hashes.get(&height) == Some(&hash) {
                        let time = spend_headers.times.get(&height).copied();
                        h.mined_by_spends(&txid, height, hash, time.unwrap_or(0));
                    }
                }
            });
            // The excluded coins (`crate::withhold`) read the history: the
            // balance read before it loaded counts them.
            self.reread_balances(wallet).await;
        }
        let restored = self.hub.restore.is_restored();
        for wallet in ids {
            let build =
                (buildable.iter()).any(|(w, pending)| *w == wallet && (restored || *pending));
            if build {
                let (hub, appdb) = (Arc::clone(&self.hub), Arc::clone(&live.appdb));
                tokio::task::spawn_blocking(move || hub.build_restore_holds(&appdb, wallet, true))
                    .await?;
            } else {
                self.hub.refresh_restore_held(wallet);
            }
        }
        self.hub.restore.wake.notify_one();
        Ok(())
    }

    /// key-wallet rebuilds no records at load, so it no longer knows which
    /// of its coins the payments this app sent and that are still out of a
    /// block spent: a scan reaching such a coin's funding block would
    /// credit it again beside the change the store gave back (#88). Each
    /// one is restored as a spent-output claim held by its payment. An
    /// abandon or a competing spend that beats the payment settles the
    /// claim. A block or InstantSend lock beats an unlocked payment; only a
    /// ChainLock-covered block beats an InstantSend-locked payment.
    /// Spends key-wallet holds a record of this session are left to it.
    /// Then the marks of payments gone from the history go, and of those
    /// the SPV header chain proves final: it holds their block, at or below the
    /// block of this wallet's own applied ChainLock, which it holds too. A
    /// load that did not read every stored record and mark does neither,
    /// except that one whose sent marks read without their saved copies
    /// still restores the claims. A complete load then drops what can never
    /// confirm (`NetworkSession::drop_dead`), with `all_stored`, every
    /// stored transaction, and `orphan_exempt` ([`LoadedHistory`]), for the
    /// orphans.
    async fn restore_unmined_spends(
        self: &Arc<Self>,
        manager: &Manager,
        wallet: WalletId,
        sent: &crate::tx_actions::Sent,
        (complete, claims): (bool, bool),
        (stored, (all_stored, orphan_exempt)): (&HashSet<Txid>, (&HashSet<Txid>, &HashSet<Txid>)),
    ) {
        if !claims {
            tracing::warn!(%wallet, "history load incomplete: no spend claim restored");
            self.hub
                .history
                .with_wallet(wallet, |h| h.claim_marks = None);
            self.apply_spend_claims(manager, wallet, BTreeSet::new(), |_, _| {
                (Vec::new(), HashSet::new())
            })
            .await;
            self.replay_locks(wallet).await;
            self.refresh_held(manager, wallet).await;
            return;
        }
        let (mut candidates, mut own) = (Vec::new(), None);
        let heights = self
            .hub
            .history
            .read(&wallet, crate::history::rival_heights);
        self.apply_spend_claims(manager, wallet, heights, |core, proves_final| {
            self.hub.history.with_wallet(wallet, |h| {
                for t in core.instant_send_locks() {
                    h.set_instant_locked(t);
                }
                let recorded = h.as_recorded();
                let choice = claim_choice(h, &recorded, sent, proves_final);
                own = (core.metadata.last_applied_chain_lock.as_ref())
                    .map(|c| (c.block_height, c.block_hash));
                candidates =
                    crate::history::settled_candidates(&recorded, sent, stored, own.map(|c| c.0));
                candidates.retain(|(t, _)| !h.awaiting_after_fork(t));
                h.claim_marks = Some(sent.clone());
                choice
            })
        })
        .await;
        self.replay_locks(wallet).await;
        if !complete {
            tracing::warn!(%wallet, "history load incomplete: no sent mark settled");
            self.refresh_held(manager, wallet).await;
            return;
        }
        self.drop_dead(manager, wallet, Some((all_stored, orphan_exempt)))
            .await;
        let settled = self.proven_settled(candidates, own).await;
        if !settled.is_empty() {
            let gone = settled.clone();
            let forgotten = self
                .appdb_op(move |db| crate::tx_actions::forget_sent(db, wallet, &settled))
                .await;
            match forgotten {
                Ok(()) => self.hub.history.drop_claims(&wallet, gone),
                Err(e) => {
                    tracing::warn!(%wallet, error = %e, "could not drop the marks of settled payments")
                }
            }
        }
    }

    /// Indexes the unmined transaction keys a closed wallet can match
    /// without accessing an unreadable record or taking its abandon gate.
    pub(crate) async fn index_closed_lock_targets(
        &self,
        wallet: WalletId,
    ) -> Result<(), EngineError> {
        self.hub.begin_closed_lock_index(wallet);
        #[cfg(test)]
        if lock_index_fault::take(&self.data_dir().join(WALLET_DB_FILE)) {
            return Err(EngineError::Storage(
                "listing closed-wallet InstantSend targets".into(),
            ));
        }
        let appdb = self.live()?.appdb;
        let path = self.data_dir().join(WALLET_DB_FILE);
        let (records, marks) = tokio::task::spawn_blocking(move || {
            let records = (|| -> Result<HashSet<Txid>, rusqlite::Error> {
                let conn = rusqlite::Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                conn.busy_timeout(std::time::Duration::from_secs(5))?;
                let mut stmt = conn.prepare(
                    "SELECT txid FROM core_transactions WHERE wallet_id = ?1 AND height IS NULL AND record_blob IS NOT NULL",
                )?;
                let rows = stmt.query_map([wallet.0.as_slice()], |r| r.get::<_, Vec<u8>>(0))?;
                rows.filter_map(|row| match row {
                    Ok(bytes) => Txid::from_slice(&bytes).ok().map(Ok),
                    Err(e) => Some(Err(e)),
                }).collect()
            })();
            (records, crate::tx_actions::lock_mark_ids(&appdb, wallet))
        }).await?;
        let targets = records
            .as_ref()
            .into_iter()
            .chain(marks.as_ref())
            .flatten()
            .copied()
            .collect();
        let complete = records.is_ok() && marks.is_ok();
        self.hub
            .index_closed_lock_targets(wallet, targets, complete);
        records.map_err(|e| {
            EngineError::Storage(format!("listing closed-wallet InstantSend targets: {e}"))
        })?;
        marks?;
        Ok(())
    }

    /// Preserve the locks already buffered before retrying a wallet open
    /// that may finish an older abandon.
    pub(crate) async fn persist_pending_locks_before_open(
        &self,
        live: &crate::session::Live,
        wallet: WalletId,
    ) -> Result<(), EngineError> {
        for lock in self.hub.pending_locks_for_open(wallet) {
            store_lock(live, wallet, lock.txid, &lock, false).await?;
        }
        Ok(())
    }

    /// Persists locks accepted before shutdown while both stores are open.
    /// One that can't be stored is saved in the app database for the next
    /// start ([`Self::store_saved_locks`]).
    pub(crate) async fn drain_pending_locks(&self) {
        for (wallet, lock, mut recordless) in self.hub.seal_lock_delivery() {
            let txid = lock.txid;
            let Err(error) = self
                .rerun_locked_claim(wallet, txid, &lock, &mut recordless)
                .await
            else {
                continue;
            };
            let saved = match self.live() {
                Ok(live) => {
                    let appdb = Arc::clone(&live.appdb);
                    tokio::task::spawn_blocking(move || {
                        crate::tx_actions::save_pending_lock(&appdb, wallet, &lock, recordless)
                    })
                    .await
                    .map_err(EngineError::from)
                    .and_then(|r| r.map_err(|e| EngineError::Storage(e.to_string())))
                }
                Err(e) => Err(e),
            };
            match saved {
                Ok(()) => {
                    tracing::warn!(%wallet, %txid, %error, "could not persist an accepted InstantSend lock during close; saved for the next start");
                }
                Err(saving) => {
                    tracing::error!(%wallet, %txid, %error, %saving, "could not persist or save an accepted InstantSend lock during close");
                }
            }
        }
    }

    /// Stores the locks a close saved instead ([`Self::drain_pending_locks`])
    /// before any wallet's history loads; returns those still not stored,
    /// whose saved copies stay for the next start.
    pub(crate) async fn store_saved_locks(&self, wallets: Vec<WalletId>) -> Vec<InstantLock> {
        let Ok(live) = self.live() else {
            return Vec::new();
        };
        let appdb = Arc::clone(&live.appdb);
        let saved = tokio::task::spawn_blocking(move || {
            (wallets.into_iter())
                .flat_map(|wallet| {
                    (crate::tx_actions::saved_pending_locks(&appdb, wallet).into_iter())
                        .map(move |(lock, recordless)| (wallet, lock, recordless))
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let mut failed = Vec::new();
        for (wallet, lock, recordless) in saved {
            let txid = lock.txid;
            // The drain's claim choice isn't rerun: a durable mark of the
            // payment stores the lock without its record.
            let appdb = Arc::clone(&live.appdb);
            let marked = tokio::task::spawn_blocking(move || {
                crate::tx_actions::has_recordless_lock_mark(&appdb, wallet, txid, true)
            })
            .await;
            let Ok(Ok(marked)) = marked else {
                tracing::warn!(%wallet, %txid, "could not read the marks of a saved InstantSend lock");
                failed.push(lock);
                continue;
            };
            match store_lock(&live, wallet, txid, &lock, recordless || marked).await {
                Ok(StoredLock::Saved | StoredLock::Mined) => {}
                Ok(StoredLock::MissingRecord) => {
                    tracing::warn!(%wallet, %txid, "saved InstantSend lock has no record or mark yet; keeping saved copy");
                    failed.push(lock);
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%wallet, %txid, %error, "could not store a saved InstantSend lock");
                    failed.push(lock);
                    continue;
                }
            }
            let appdb = Arc::clone(&live.appdb);
            let dropped = tokio::task::spawn_blocking(move || {
                crate::tx_actions::drop_saved_pending_lock(&appdb, wallet, txid)
            })
            .await;
            if !matches!(dropped, Ok(Ok(()))) {
                tracing::warn!(%wallet, %txid, "could not drop a stored InstantSend lock's saved copy");
            }
        }
        failed
    }

    /// Hands the hub what follows a lock that wallets learned of without an
    /// event of theirs ([`Self::rerun_locked_claim`]).
    pub(crate) fn attach_lock_rerun(self: &Arc<Self>) {
        let Ok(live) = self.live() else {
            return;
        };
        let weak = Arc::downgrade(self);
        let rt = self.rt.clone();
        #[cfg(test)]
        let hub = Arc::downgrade(&self.hub);
        self.hub.attach_lock_rerun(
            &live.store,
            Box::new(move |txid, lock, wallets| {
                let task = weak.clone();
                let run = rt.spawn(async move {
                    if let Some(session) = task.upgrade() {
                        for wallet in wallets {
                            if let Ok(_op) = session.enter().await {
                                if session.hub.closed_lock_index_incomplete(&wallet)
                                    && let Err(error) =
                                        session.index_closed_lock_targets(wallet).await
                                {
                                    tracing::warn!(%wallet, %error, "could not index all closed-wallet InstantSend targets");
                                }
                                session.run_lock(wallet, txid, &lock).await;
                            }
                        }
                    }
                });
                #[cfg(test)]
                if let Some(hub) = hub.upgrade() {
                    hub.lock_reruns
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(run);
                }
                #[cfg(not(test))]
                drop(run);
            }),
        );
    }

    async fn replay_locks(self: &Arc<Self>, wallet: WalletId) {
        for (txid, lock) in self.hub.take_loading_locks(wallet) {
            if self.hub.replay_pending_lock(wallet, txid, &lock) {
                self.run_lock(wallet, txid, &lock).await;
            }
        }
    }

    async fn run_lock(self: &Arc<Self>, wallet: WalletId, txid: Txid, lock: &InstantLock) {
        if !self.attempt_lock(wallet, txid, lock, false).await {
            return;
        }
        let session = Arc::downgrade(self);
        self.rt.spawn(async move {
            while let Some(open) = session.upgrade() {
                match open.hub.take_due_lock_retries() {
                    crate::events::LockRetries::Ready(retries) => {
                        for (wallet, lock, recordless) in retries {
                            let Ok(_op) = open.enter().await else {
                                return;
                            };
                            open.attempt_lock(wallet, lock.txid, &lock, recordless)
                                .await;
                        }
                    }
                    crate::events::LockRetries::Wait(at) => {
                        drop(open);
                        tokio::time::sleep_until(at).await;
                    }
                    crate::events::LockRetries::Done => return,
                }
            }
        });
    }

    fn lock_retry_at(&self) -> tokio::time::Instant {
        #[cfg(not(test))]
        let delay = std::time::Duration::from_secs(30);
        #[cfg(test)]
        let delay = std::time::Duration::from_millis(
            self.hub
                .lock_retry_millis
                .load(std::sync::atomic::Ordering::SeqCst),
        );
        tokio::time::Instant::now() + delay
    }

    async fn attempt_lock(
        &self,
        wallet: WalletId,
        txid: Txid,
        lock: &InstantLock,
        mut recordless: bool,
    ) -> bool {
        let Err(error) = self
            .process_pending_lock(wallet, txid, lock, &mut recordless)
            .await
        else {
            return false;
        };
        let (start, first) =
            self.hub
                .queue_lock_retry(wallet, txid, recordless, self.lock_retry_at());
        if first {
            tracing::warn!(%wallet, %txid, %error, "could not store an InstantSend lock; will retry");
        }
        start
    }

    async fn process_pending_lock(
        &self,
        wallet: WalletId,
        txid: Txid,
        lock: &InstantLock,
        recordless: &mut bool,
    ) -> Result<(), EngineError> {
        loop {
            self.rerun_locked_claim(wallet, txid, lock, recordless)
                .await?;
            if self.hub.finish_pending_lock(wallet, txid) {
                return Ok(());
            }
        }
    }

    async fn rerun_locked_claim(
        &self,
        wallet: WalletId,
        txid: Txid,
        lock: &InstantLock,
        recordless: &mut bool,
    ) -> Result<(), EngineError> {
        let live = self.live()?;
        let history = &self.hub.history;
        let _abandon = self.abandon_gate(wallet).write_owned().await;
        let abandoned_copy = history.read_wallet(&wallet, |h| {
            (h.txs.get(&txid)).is_some_and(|e| e.abandoned && e.context.block_info().is_none())
                && !h.drops.contains_key(&txid)
        });
        // A stored record or abandon mark must have its lock before the
        // next load can observe the newly installed claims.
        *recordless |= abandoned_copy;
        let stored = store_lock(&live, wallet, txid, lock, *recordless).await?;
        if matches!(stored, StoredLock::MissingRecord) {
            // The library writes the record in its turn, behind the blocks that
            // are read. Should the app end before that, the next start has it.
            let waits = history.read_wallet(&wallet, |h| {
                !h.drops.contains_key(&txid)
                    && (h.txs.get(&txid)).is_some_and(|e| e.context.block_info().is_none())
            });
            if waits {
                let (appdb, lock) = (Arc::clone(&live.appdb), lock.clone());
                tokio::task::spawn_blocking(move || {
                    crate::tx_actions::save_pending_lock(&appdb, wallet, &lock, false)
                })
                .await?
                .map_err(|e| EngineError::Storage(e.to_string()))?;
            }
        }
        let active = || {
            history.read_wallet(&wallet, |h| {
                h.loaded
                    && (h.txs.get(&txid)).is_some_and(|e| {
                        e.context.block_info().is_none() && crate::history::instant_locked(e)
                    })
            })
        };
        if matches!(stored, StoredLock::Mined) || !active() {
            return Ok(());
        }
        let current = self
            .appdb_op(move |db| Ok(crate::tx_actions::read_sent(db, wallet)))
            .await;
        let current: Option<HashSet<Txid>> = match current {
            Ok((sent, read)) if read != crate::tx_actions::SentRead::Failed => {
                Some(sent.into_keys().collect())
            }
            _ => {
                tracing::warn!(%wallet, %txid, "sent marks unread: the load's are used after a lock");
                None
            }
        };
        let current = current.as_ref();
        if !history.read_wallet(&wallet, |h| revived_marks(h, txid, current).is_some()) {
            return Ok(());
        }
        let heights = history.read(&wallet, crate::history::rival_heights);
        let claimants = self
            .apply_spend_claims(&live.manager, wallet, heights, |_, proves_final| {
                history.with_wallet(wallet, |h| match revived_marks(h, txid, current) {
                    Some((sent, revived)) => {
                        let (mut claims, locked) =
                            claim_choice(h, &h.as_recorded(), &sent, proves_final);
                        claims.retain(|(_, spender)| revived.contains(spender));
                        (claims, locked)
                    }
                    None => (Vec::new(), HashSet::new()),
                })
            })
            .await;
        if matches!(stored, StoredLock::MissingRecord) && claimants.contains(&txid) {
            *recordless = true;
            store_lock(&live, wallet, txid, lock, true).await?;
        }
        Ok(())
    }

    /// Claims the coins of the payments a fork took out of their block in this
    /// session, as a load does ([`Self::restore_unmined_spends`]): key-wallet gave
    /// them back. A block that spent one is scanned again where the history does not know
    /// by whom, and so are those above `above`, the height a fork left the blocks to, where
    /// a ChainLock had key-wallet forget what they spent.
    pub(crate) async fn claim_replaced(&self, wallet: WalletId, above: Option<u32>) {
        let Ok(live) = self.live() else { return };
        let history = &self.hub.history;
        let heights = history.read(&wallet, crate::history::rival_heights);
        let (mut scan_from, mut synced) = (None, 0);
        self.apply_spend_claims(&live.manager, wallet, heights, |core, proves_final| {
            synced = core.synced_height();
            let accounts = core.accounts.all_accounts();
            let recorded = |t: &Txid| accounts.iter().any(|a| a.has_transaction(t));
            let funding = core.accounts.all_funding_accounts();
            let held = |o: &OutPoint| funding.iter().any(|a| a.utxos.contains_key(o));
            let observed = core.observed_spent_outpoints();
            let applied = core.metadata.last_applied_chain_lock.as_ref();
            let chain_lock = (applied.map(|cl| cl.block_height))
                .max(self.hub.best_chainlock().map(|(height, _)| height));
            let forgotten = above
                .filter(|above| core.synced_height() > *above && chain_lock > Some(*above))
                .map(|above| above + 1);
            history.read_wallet(&wallet, |h| {
                let (claims, mut locked) = replaced_claims(h, recorded, held, proves_final);
                for (coin, txid) in claims.iter().filter(|(coin, _)| !h.knows_spend(coin)) {
                    let at = observed.get(coin).copied();
                    if at.is_some() {
                        locked.insert(*txid);
                    }
                    scan_from = (scan_from.into_iter().chain(at.or(forgotten))).min();
                }
                (claims, locked)
            })
        })
        .await;
        if let Some(at) = scan_from {
            // Where a batch applied the block and did not count it as scanned yet, one below
            // what is: the batch then can't count it either.
            let scanned = at.min(synced).saturating_sub(1);
            if let Err(e) = self.rewind_recorded(&live.manager, wallet, scanned).await {
                tracing::warn!(%wallet, error = %e, "could not scan a block again");
            }
        }
        self.reread_balances(wallet).await;
    }

    /// [`crate::history::proven_settled`] against the SPV header chain,
    /// read after the claims' guard: the lock's header first, and the
    /// candidates' only when it holds the lock's block.
    async fn proven_settled(
        &self,
        candidates: Vec<(Txid, Option<(u32, dashcore::BlockHash)>)>,
        chainlock: Option<(u32, dashcore::BlockHash)>,
    ) -> Vec<Txid> {
        let heights: BTreeSet<u32> = (candidates.iter())
            .filter_map(|(_, b)| b.map(|b| b.0))
            .collect();
        let headers = match chainlock {
            Some(cl) if !heights.is_empty() => self.headers_under(cl, heights).await,
            _ => None,
        };
        crate::history::proven_settled(candidates, chainlock, &headers.unwrap_or_default())
    }

    /// The records of `wallet` a load took out of their block for a fork's
    /// mark (`crate::fork_marks`), and the payments whose coins one block spent,
    /// whose block the stored header chain holds.
    pub(crate) async fn in_a_stored_block(&self, wallet: WalletId) -> Vec<Txid> {
        let (demoted, spent) = (self.hub.history)
            .read_wallet(&wallet, |h| (h.fork_demoted_blocks(), h.spent_in_blocks()));
        let mut held = self.on_the_stored_chain(demoted).await;
        held.extend(self.on_the_stored_chain(spent).await);
        held.into_iter().map(|b| b.0).collect()
    }

    async fn on_the_stored_chain(&self, blocks: Vec<InBlock>) -> Vec<InBlock> {
        let mut held = Vec::new();
        for block in blocks {
            if self.hub.header_hash(block.1).await == Some(block.2) {
                held.push(block);
            }
        }
        held
    }

    /// The records of `wallet` a load took out of their block for a fork's
    /// mark (`crate::fork_marks`) whose block the SPV header chain holds
    /// at its height are on the active chain: each goes back into its
    /// block, is no longer withheld, and its mark goes. A payment whose coins one
    /// block spent goes into that block, and keeps its mark: its stored record can
    /// still name another. It is out of the block again once the chain holds another
    /// there. Returns whether any changed.
    pub(crate) async fn settle_fork_marks(&self, wallet: WalletId) -> bool {
        let mut changed: Vec<Txid> = Vec::new();
        let (held, marks) = loop {
            // Before the history and the headers: a mark written from here on stays.
            let marks = (self.live()).map(|live| live.store.forks.seen(wallet.0));
            let (replacements, in_blocks, demoted, spent) =
                (self.hub.history).read_wallet(&wallet, |h| {
                    let candidates = (h.fork_demoted_blocks(), h.spent_in_blocks());
                    (
                        h.replacements,
                        h.in_spent_blocks(),
                        candidates.0,
                        candidates.1,
                    )
                });
            if in_blocks.is_empty() && demoted.is_empty() && spent.is_empty() {
                break (Vec::new(), marks);
            }
            let mut replaced = Vec::new();
            for block in in_blocks {
                if (self.hub.header_hash(block.1).await).is_some_and(|hash| hash != block.2) {
                    replaced.push(block);
                }
            }
            // Stored before the history lets go of the block: where that fails, the next look
            // finds it again.
            if !replaced.is_empty() {
                let out: Vec<_> = replaced.iter().map(|b| (b.0, b.2)).collect();
                let answers = Arc::clone(&self.hub.answers);
                let over = move |db: &AppDb| {
                    use crate::platform::abandoned_payment::answers_over;
                    let over = answers_over(db, &answers, wallet, out, false)?;
                    db.set_settings_durable(
                        &wallet.to_string(),
                        &crate::tx_actions::as_settings(&over),
                    )
                };
                if let Err(error) = self.appdb_op(over).await {
                    tracing::warn!(%wallet, %error, "that the answer to a payment is over could not be stored");
                    replaced.clear();
                }
            }
            let demoted = self.on_the_stored_chain(demoted).await;
            let spent = self.on_the_stored_chain(spent).await;
            let settled = (self.hub.history).with_wallet(wallet, |h| {
                // The headers read may be of blocks replaced since.
                if h.replacements != replacements {
                    return false;
                }
                let still = h.in_spent_blocks();
                for block in replaced.iter().filter(|b| still.contains(b)) {
                    h.out_of_its_spent_block(&block.0);
                }
                changed.extend(replaced.iter().map(|b| b.0));
                // Another block can have it: looked at again.
                if !replaced.is_empty() {
                    return false;
                }
                for (txid, ..) in &demoted {
                    h.back_in_its_block(txid);
                }
                let still = h.spent_in_blocks();
                for block in spent.iter().filter(|b| still.contains(b)) {
                    // The next start reads the time of its header.
                    h.mined_by_spends(&block.0, block.1, block.2, 0);
                }
                changed.extend(demoted.iter().chain(&spent).map(|b| b.0));
                true
            });
            if settled {
                break (demoted.iter().map(|b| b.0).collect::<Vec<Txid>>(), marks);
            }
        };
        if changed.is_empty() {
            return false;
        }
        self.hub.pump.mark_history(wallet, Some(&changed));
        self.hub.resume_put_back(wallet, &changed);
        if let (Ok(marks), Ok(live)) = (marks, self.live()) {
            let (appdb, forks) = (Arc::clone(&live.appdb), Arc::clone(&live.store.forks));
            drop(live);
            let clear = move |db: &AppDb| {
                forks.clear(db, wallet.0, &held, &marks);
                Ok(())
            };
            if let Err(error) = crate::coins::appdb_job(appdb, clear).await {
                tracing::warn!(%wallet, %error, "the marks of records back in their block stay");
            }
        }
        true
    }

    /// The SPV header chain's hashes at `heights` and at the ChainLock's,
    /// read after any guard, if the chain holds the ChainLock's block
    /// before and after (a Rebuild Index keeps the lock but not the
    /// headers): what [`crate::history::proven_final`] reads.
    pub(crate) async fn headers_under(
        &self,
        (height, hash): (u32, dashcore::BlockHash),
        heights: BTreeSet<u32>,
    ) -> Option<HashMap<u32, dashcore::BlockHash>> {
        let holds = || async { self.hub.header_hash(height).await == Some(hash) };
        if !holds().await {
            return None;
        }
        let mut headers = self.hub.header_hashes(heights).await;
        if !holds().await {
            return None;
        }
        headers.insert(height, hash);
        Some(headers)
    }

    /// Stores `tx`, which spends the coins `own` of `wallet`, as sent and no longer as
    /// abandoned; `abandoned_only`: nothing where it is not. Whether it was stored as sent
    /// before, what was abandoned, and how the write ended: one that fails can be stored.
    pub(crate) async fn store_sent(
        &self,
        wallet: WalletId,
        tx: Transaction,
        own: Vec<crate::tx_actions::OwnCoin>,
        abandoned_only: bool,
    ) -> Result<
        (
            bool,
            Option<crate::tx_actions::SentAgain>,
            Result<(), EngineError>,
        ),
        EngineError,
    > {
        let ours = own.iter().map(|(coin, _)| *coin).collect();
        let listed = self.lists_abandoned(wallet, &tx.txid().to_string());
        let scope = wallet.to_string();
        let (marked, again, written) = self
            .appdb_op(move |db| {
                let of = (tx.txid(), Some(&tx));
                let sent = crate::tx_actions::sent_writes(db, &scope, of, &own, &ours, listed)?;
                let writes = crate::tx_actions::as_settings(&sent.writes);
                let written = match abandoned_only && sent.again.is_none() {
                    true => Ok(()),
                    false => db.set_settings_durable(&scope, &writes),
                };
                Ok((sent.marked, sent.again, written))
            })
            .await?;
        Ok((marked, again, written.map_err(EngineError::from)))
    }

    /// Whether Activity shows the payment `txid` of `wallet` as abandoned.
    pub(crate) fn lists_abandoned(&self, wallet: WalletId, txid: &str) -> bool {
        (txid.parse::<Txid>()).is_ok_and(|txid| {
            (self.hub.history).read_wallet(&wallet, |h| {
                h.txs.get(&txid).is_some_and(|e| e.is_abandoned())
            })
        })
    }

    /// Stores `writes` of `wallet`'s settings, all or none.
    pub(crate) async fn write_settings(
        &self,
        wallet: WalletId,
        writes: Vec<(String, Option<String>)>,
    ) -> Result<(), EngineError> {
        let scope = wallet.to_string();
        let write = move |db: &AppDb| {
            db.set_settings_durable(&scope, &crate::tx_actions::as_settings(&writes))
        };
        self.appdb_op(write).await
    }

    /// The abandoned payment `again` of `wallet` was sent again: it waits as any other the app
    /// has sent, and its coins are held at once. key-wallet leaves it out until a block has it,
    /// so they are claimed too, after the call when something holds the abandon gate: the
    /// caller itself may, and a resend does until the network answers.
    pub(crate) async fn waits_again(
        self: &Arc<Self>,
        wallet: WalletId,
        again: crate::tx_actions::SentAgain,
    ) {
        let (txid, mark) = (again.txid, again.mark);
        let Ok(live) = self.live() else { return };
        if live.store.is_unloaded(&wallet.0) {
            return;
        }
        let held = HeldSend::until_a_start(mark.coins.clone());
        self.hub.hold_sent(wallet, txid, held);
        let network = self.network.core_network();
        (self.hub.history).with_wallet(wallet, |h| h.waits_again(txid, &mark, network));
        self.hub.pump.mark_balances(wallet);
        self.hub.pump.mark_history(wallet, Some(&[txid]));
        if let Ok(_abandon) = self.abandon_gate(wallet).try_write_owned() {
            self.claim_sent_again(wallet, txid, mark).await;
            return;
        }
        let (gate, this) = (self.abandon_gate(wallet), Arc::downgrade(self));
        #[cfg(test)]
        let running = self.hub.reread_started();
        self.rt.spawn(async move {
            let _abandon = gate.write_owned().await;
            if let Some(this) = this.upgrade()
                && let Ok(_op) = this.try_enter()
            {
                this.claim_sent_again(wallet, txid, mark).await;
            }
            #[cfg(test)]
            drop(running);
        });
        self.reread_balances(wallet).await;
    }

    /// The abandoned payment `again` of `wallet` was not sent, and a write that failed can
    /// have it stored as sent or as abandoned: the next start tells. Its coins are held until
    /// then, and not claimed: a claim is stored, and would outlast that. `as_sent`: it is most
    /// likely stored as sent, and shows so.
    pub(crate) async fn hold_until_a_start(
        &self,
        wallet: WalletId,
        again: crate::tx_actions::SentAgain,
        as_sent: bool,
    ) {
        let Ok(live) = self.live() else { return };
        if live.store.is_unloaded(&wallet.0) {
            return;
        }
        let held = HeldSend::until_a_start(again.mark.coins.clone());
        self.hub.hold_sent(wallet, again.txid, held);
        if as_sent {
            let network = self.network.core_network();
            (self.hub.history)
                .with_wallet(wallet, |h| h.waits_again(again.txid, &again.mark, network));
            self.hub.pump.mark_history(wallet, Some(&[again.txid]));
        }
        self.hub.pump.mark_balances(wallet);
        self.reread_balances(wallet).await;
    }

    /// Claims the coins of `txid`, sent again after an abandon, from its sent `mark`, as a load
    /// does ([`Self::restore_unmined_spends`]). The caller holds the abandon gate.
    async fn claim_sent_again(
        &self,
        wallet: WalletId,
        txid: Txid,
        mark: crate::tx_actions::SentMark,
    ) {
        let Ok(live) = self.live() else { return };
        let sent = crate::tx_actions::Sent::from([(txid, mark)]);
        let history = &self.hub.history;
        let heights = history.read(&wallet, crate::history::rival_heights);
        self.apply_spend_claims(&live.manager, wallet, heights, |_, proves_final| {
            history.read_wallet(&wallet, |h| {
                let claims = crate::history::unmined_own_spends(&h.txs, &sent, proves_final);
                let locked = crate::history::locked_claimants(&h.txs, &claims);
                (claims, locked)
            })
        })
        .await;
        self.reread_balances(wallet).await;
    }

    /// Restores the claims `select` chooses, given the wallet and the best
    /// ChainLock backed by the active headers (one applied while this
    /// wallet was closed counts), under the write lock
    /// that installs them, as key-wallet spent-output claims of `wallet`. A
    /// claimed coin the wallet still holds (a block processed for a wallet
    /// opened later before its claims were set, or a store written while
    /// the claim was not restored) is spent by a live payment this app
    /// sent: it leaves the funds accounts, is stored as spent and the
    /// balance is announced. The coins dead transactions' drops hold for
    /// good, as the wallet's open read them (`tx_actions::dropped_holds`),
    /// are claimed with no claimant, as the drops left them. Returns the
    /// payments that nothing has beaten, also one whose coins another claims.
    async fn apply_spend_claims(
        &self,
        manager: &Manager,
        wallet: WalletId,
        rival_heights: BTreeSet<u32>,
        select: impl FnOnce(
            &key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
            &dyn Fn(&TxEntry) -> bool,
        ) -> (Vec<(OutPoint, Txid)>, HashSet<Txid>),
    ) -> BTreeSet<Txid> {
        let Ok(live) = self.live() else {
            return BTreeSet::new();
        };
        let holds = self.hub.dropped_holds(wallet);
        #[cfg(test)]
        let pause = self.hub.pause_spend_claims.lock().unwrap().take();
        #[cfg(test)]
        if let Some(pause) = pause {
            pause
                .reached
                .store(true, std::sync::atomic::Ordering::SeqCst);
            pause.release.notified().await;
        }
        let wm = manager.wallet_manager_arc();
        let truncations = self.hub.truncations();
        let chainlock = if rival_heights.is_empty() {
            None
        } else {
            let wm = wm.read().await;
            (wm.get_all_wallet_infos().values())
                .filter_map(|info| info.core_wallet.metadata.last_applied_chain_lock.as_ref())
                .map(|cl| (cl.block_height, cl.block_hash))
                .chain(self.hub.best_chainlock())
                .max_by_key(|(height, _)| *height)
        };
        let headers = match chainlock {
            Some(cl) => self.headers_under(cl, rival_heights).await,
            None => None,
        };
        let _writes = self.event_writes_or_none(manager, wallet).await;
        let mut wm = wm.write().await;
        let headers = headers.filter(|_| self.hub.truncations() == truncations);
        let proves_final = |entry: &TxEntry| {
            (entry.context.block_info().zip(headers.as_ref())).is_some_and(|(block, headers)| {
                crate::history::proven_final(
                    (block.height(), block.block_hash()),
                    chainlock,
                    headers,
                )
            })
        };
        let Some(info) = wm.get_wallet_info_mut(&wallet.0) else {
            return BTreeSet::new();
        };
        let core = &mut info.core_wallet;
        let (claims, locked) = select(core, &proves_final);
        if claims.is_empty() && holds.is_empty() {
            return BTreeSet::new();
        }
        // Observations carry only a height. A lock needs the rival's
        // proven block hash, which the claim choice already checked.
        let observed = core.observed_spent_outpoints();
        let (claims, unbeaten) = (self.hub.history).with_wallet(wallet, |h| {
            h.claimed_at_load.extend(claims.iter().map(|c| c.1));
            let spent =
                |coin: &OutPoint, t: &Txid| observed.contains_key(coin) && !locked.contains(t);
            let claimed = |coin: &OutPoint| {
                let live = |t: &&Txid| h.txs.get(*t).is_some_and(|e| !e.is_abandoned());
                h.claimed.get(coin).filter(live).copied()
            };
            let (claims, others) = one_claimant(claims, spent, claimed);
            let unbeaten: BTreeSet<Txid> = claims.iter().chain(&others).map(|c| c.1).collect();
            h.shared_coins.extend(others);
            (claims, unbeaten)
        });
        let restore: Vec<(OutPoint, Option<Txid>)> = (claims.iter())
            .map(|(o, t)| (*o, Some(*t)))
            .chain(holds.iter().map(|o| (*o, None)))
            .collect();
        let held = restore_spent_claims(info, &restore);
        let core = &mut info.core_wallet;
        (self.hub.history).with_wallet(wallet, |h| {
            h.claimed
                .extend(restore.iter().filter_map(|(o, t)| Some((*o, (*t)?))))
        });
        if held.is_empty() {
            return unbeaten;
        }
        let mut removed: Vec<key_wallet::Utxo> = Vec::new();
        for account in core.accounts.all_funding_accounts_mut() {
            removed.extend(held.iter().filter_map(|o| account.utxos.remove(o)));
        }
        core.update_balance();
        self.hub.publish_core_balance(wallet, core);
        for utxo in &removed {
            let spenders: Vec<Txid> = (claims.iter())
                .filter(|(o, _)| *o == utxo.outpoint)
                .map(|(_, t)| *t)
                .collect();
            tracing::warn!(%wallet, outpoint = %utxo.outpoint, value = utxo.value(), ?spenders,
                "dropped a coin an unmined own transaction spends");
        }
        if removed.is_empty() {
            return unbeaten;
        }
        // Stored under the lock that dropped them, so no write of a later
        // change to the same coins lands before this one.
        let persister = Arc::clone(&live.persister);
        let stored = tokio::task::spawn_blocking(move || {
            let changeset = platform_wallet::changeset::PlatformWalletChangeSet {
                core: Some(platform_wallet::changeset::CoreChangeSet {
                    spent_utxos: removed,
                    ..Default::default()
                }),
                ..Default::default()
            };
            persister.store(wallet.0, changeset)
        })
        .await;
        drop(wm);
        if !matches!(stored, Ok(Ok(()))) {
            tracing::warn!(%wallet, ?stored, "could not store the dropped coins as spent");
        }
        unbeaten
    }

    /// The stored history of `wallet` and the payments this app sent, read
    /// from wallet.sqlite before the wallet is loaded, so its spend claims
    /// can be restored before a block is processed for it
    /// ([`Self::apply_stored_spends`]). No payment when a stored record or
    /// mark could not be read, so none claims.
    pub(crate) async fn stored_spends(
        &self,
        wallet: WalletId,
    ) -> Result<StoredSpends, EngineError> {
        let live = self.live()?;
        let db_path = self.data_dir().join(WALLET_DB_FILE);
        let (persister, appdb) = (Arc::clone(&live.persister), Arc::clone(&live.appdb));
        #[cfg(test)]
        let unreadable = self.hub.unreadable_record.lock().unwrap().1.take();
        let network = self.network.core_network();
        let stored = tokio::task::spawn_blocking(move || {
            let mut history = crate::history::WalletHistory::default();
            let (mut sent, sent_read) = crate::tx_actions::read_sent(&appdb, wallet);
            if sent_read == crate::tx_actions::SentRead::Failed {
                tracing::warn!(%wallet, "stored spends incomplete: none claimed before the history load");
                return (history, crate::tx_actions::Sent::new());
            }
            if sent.is_empty() {
                return (history, sent);
            }
            let mut listing = match persisted_txids(&db_path) {
                Ok(listing) => listing,
                Err(e) => {
                    tracing::warn!(%wallet, error = %e, "could not list stored transactions for spend claims");
                    return (history, crate::tx_actions::Sent::new());
                }
            };
            if listing.wallets_unread {
                tracing::warn!(%wallet, "stored spends incomplete: a transaction key did not read");
                return (history, crate::tx_actions::Sent::new());
            }
            let mut persisted = listing.wallets.remove(&wallet.0).unwrap_or_default();
            if persisted.listing_incomplete {
                tracing::warn!(%wallet, "stored spends incomplete: a transaction key did not read");
                return (history, crate::tx_actions::Sent::new());
            }
            // Read and marked abandoned as the history load does.
            let (records, _read, unreadable, missing) = read_records(wallet, &persisted.records, |t| {
                let read = persister.get_core_tx_record(wallet.0, t);
                #[cfg(test)]
                let read = match unreadable == Some(*t) || force_unreadable(&db_path, t) {
                    true => RecordFault::Error.apply(read),
                    false => read,
                };
                read
            });
            for r in &records {
                history.upsert(r, None);
            }
            let (abandoned, marks_read) = crate::tx_actions::load_abandoned(&appdb, wallet);
            history.mark_abandoned(&abandoned.copies);
            history.defeats = crate::tx_actions::load_defeats(&appdb, wallet);
            history.defeats_swept = crate::tx_actions::load_defeats_swept(&appdb, wallet);
            crate::tx_actions::backfill_defeats_swept(
                &appdb,
                &db_path,
                wallet,
                &history.defeats,
                &abandoned.copies,
                &mut history.defeats_swept,
            );
            history.hold_defeats();
            let (dropped_here, dropped_read) = crate::tx_actions::load_dropped(&appdb, wallet);
            let store_read = persisted.add_store_dropped(&appdb, wallet);
            sent.retain(|t, _| {
                persisted.keeps_mark(t, &abandoned.unread) && !dropped_here.contains_key(t)
            });
            let winner_unread = (unreadable.iter()).any(|t| persisted.confirmed.contains(t));
            // Any record that did not read: claim nothing here. The history
            // load claims an unlocked payment afterwards (#1221) and leaves
            // a locked one to the hold it already has.
            if !unreadable.is_empty()
                || missing
                || winner_unread
                || !(marks_read && dropped_read && store_read)
            {
                tracing::warn!(%wallet, "stored spends incomplete: none claimed before the history load");
                return (history, crate::tx_actions::Sent::new());
            }
            history.unreadable_records = unreadable;
            let stored: HashSet<Txid> = (persisted.records.iter())
                .chain(&persisted.recordless)
                .filter(|t| !persisted.unconfirmed.contains(*t))
                .copied()
                .collect();
            history.add_unrecorded_sends(&sent, &stored, network);
            (history, sent)
        })
        .await?;
        Ok(stored)
    }

    /// Restores the spend claims of `stored` once `wallet` is registered,
    /// with the InstantSend locks its store holds apart from the records.
    pub(crate) async fn apply_stored_spends(
        &self,
        manager: &Manager,
        wallet: WalletId,
        (mut history, sent): StoredSpends,
    ) {
        let heights = crate::history::rival_heights(&history.txs);
        self.apply_spend_claims(manager, wallet, heights, |core, proves_final| {
            for t in core.instant_send_locks() {
                history.set_instant_locked(t);
            }
            let mut claims = crate::history::unmined_own_spends(&history.txs, &sent, proves_final);
            claims.extend(unreadable_payment_claims(&history, &sent));
            let locked = crate::history::locked_claimants(&history.txs, &claims);
            (claims, locked)
        })
        .await;
    }

    /// Transaction and address labels of a wallet (dw-appdb), plus asset-lock
    /// purposes from registration rows and settled shield funding locks, and
    /// the Shielded withdrawals the install's wallets kept.
    pub(crate) async fn labels(
        &self,
        appdb: &Arc<AppDb>,
        wallet: WalletId,
    ) -> Result<Labels, EngineError> {
        let appdb = Arc::clone(appdb);
        let shield_locks = self.leases.shield_lock_txids(wallet);
        let payments = self.leases.shield_payment_txids(wallet).unwrap_or_default();
        let payment_steps: HashMap<_, _> = (payments.iter())
            .filter_map(|txid| Some((*txid, self.leases.shield_payment_step(wallet, *txid).ok()??)))
            .collect();
        let settled_shields = match &shield_locks {
            Some(locks) if !locks.is_empty() => match self.leases.top_ups_settled(wallet).await {
                Ok(settled) => settled,
                Err(e) => {
                    tracing::warn!(
                        "labels: could not read settled shield top-ups for {wallet}: {e}"
                    );
                    HashSet::new()
                }
            },
            _ => HashSet::new(),
        };
        let withdrawals = crate::platform::shielded_kept::kept_withdrawals(self, wallet).await;
        let own_payouts = crate::platform::shielded_kept::own_payouts(self, wallet).await;
        tokio::task::spawn_blocking(move || {
            let w = wallet.to_string();
            let mut purpose = username_purposes(&appdb.registration_rows(&w)?);
            let mut payees = HashMap::new();
            if let Some(locks) = shield_locks
                && !locks.is_empty()
            {
                use crate::platform::LockKindId;
                use crate::platform::unfinished_locks::{Mark, read_marks};
                match (
                    read_marks(&appdb, wallet, LockKindId::Shielded, Mark::Settled),
                    read_marks(&appdb, wallet, LockKindId::Shielded, Mark::Remaining),
                ) {
                    (Ok(settled_rows), Ok(remaining_rows)) => {
                        let settled_marks: HashSet<_> =
                            settled_rows.into_iter().map(|o| o.txid).collect();
                        let remaining: HashSet<_> =
                            remaining_rows.into_iter().map(|o| o.txid).collect();
                        let dispatch = format!("shield-dispatch:{wallet}");
                        for txid in locks {
                            if (settled_shields.contains(&txid) || settled_marks.contains(&txid))
                                && !remaining.contains(&txid)
                            {
                                let payment = payments.contains(&txid);
                                if payment
                                    && appdb
                                        .setting(&dispatch, &format!("remainder:{txid}"))?
                                        .is_some()
                                {
                                    continue;
                                }
                                let label = if payment
                                    && appdb.setting(&dispatch, &format!("own:{txid}"))?.as_deref()
                                        != Some("1")
                                {
                                    let activity_id =
                                        appdb.setting(&dispatch, &format!("activity:{txid}"))?;
                                    if let Some(step) = payment_steps.get(&txid)
                                        && let Some(payee) =
                                            crate::platform::shielded_pool::kept_payee(
                                                &appdb, wallet, step,
                                            )?
                                    {
                                        payees.insert(txid.to_string(), payee);
                                    }
                                    crate::history::TxPurpose::ShieldPayment { activity_id }
                                } else {
                                    crate::history::TxPurpose::Shield
                                };
                                purpose.entry(txid.to_string()).or_insert(label);
                            }
                        }
                    }
                    (settled_res, remaining_res) => {
                        if let Err(e) = settled_res {
                            tracing::warn!(
                                "labels: could not read settled shielded marks for {w}: {e}"
                            );
                        }
                        if let Err(e) = remaining_res {
                            tracing::warn!(
                                "labels: could not read remaining shielded marks for {w}: {e}"
                            );
                        }
                    }
                }
            }
            Ok::<_, dw_appdb::AppDbError>(Labels {
                tx: appdb.labels(&w, LabelKind::Tx)?.into_iter().collect(),
                address: appdb.labels(&w, LabelKind::Address)?.into_iter().collect(),
                fiat: appdb
                    .tx_fiat(&w)?
                    .into_iter()
                    .filter_map(|s| {
                        let source = crate::rates::RateSourceId::from_stored(&s.source)?;
                        Some((
                            s.txid,
                            crate::rates::TxFiat {
                                currency: s.currency,
                                price: s.price,
                                rate_at: s.rate_at,
                                source,
                            },
                        ))
                    })
                    .collect(),
                purpose,
                payees,
                coinjoin_sends: appdb
                    .settings_with_prefix(&w, crate::send::COINJOIN_SEND_PREFIX)?
                    .into_iter()
                    .filter_map(|(k, _)| {
                        k.strip_prefix(crate::send::COINJOIN_SEND_PREFIX)
                            .map(str::to_owned)
                    })
                    .collect(),
                withdrawals,
                own_payouts,
                unlock_purposes: Default::default(),
            })
        })
        .await?
        .map_err(|e| EngineError::Storage(e.to_string()))
    }

    /// What a chain view needs from the library's state, read under its
    /// lock: the owned scripts, the DashPay payees, the tip and the best
    /// ChainLock height.
    pub(crate) fn view_parts(&self, info: &PlatformWalletInfo, wallet: &WalletId) -> ViewParts {
        let meta = &info.core_wallet.metadata;
        let owned = owned_scripts(info);
        let drops = self.drop_states(info, wallet, &owned);
        let tracker_tip = self.hub.tracker().tip_height().unwrap_or(0);
        ViewParts {
            owned,
            funding: funding_scripts(info),
            payees: self.payees(info, wallet),
            tip: meta
                .last_processed_height
                .max(meta.synced_height)
                .max(self.hub.wallet_state(wallet).map_or(0, |s| s.tip()))
                .max(tracker_tip),
            chainlock_height: self.chainlock_height(&info.core_wallet),
            drops,
        }
    }

    /// The state of each transaction of `wallet` this app dropped
    /// ([`crate::history::drop_states`]), read under the manager's lock
    /// `info` is held under. Empty, and no read of the history, when the
    /// wallet dropped nothing.
    fn drop_states(
        &self,
        info: &PlatformWalletInfo,
        wallet: &WalletId,
        owned: &HashMap<ScriptBuf, Owned>,
    ) -> crate::history::Drops {
        if (self.hub.history).read_wallet(wallet, |h| h.drops.is_empty()) {
            return crate::history::Drops::default();
        }
        let core = &info.core_wallet;
        let funding = core.accounts.all_funding_accounts();
        // A coin given back that waits for its rescan is not back yet.
        let held = self.hub.rescan_held(wallet);
        let unspent =
            |o: &OutPoint| !held.contains(o) && funding.iter().any(|a| a.utxos.contains_key(o));
        let spent = core.observed_spent_outpoints();
        let block_spent = |o: &OutPoint| spent.contains_key(o);
        let state = self.hub.wallet_state(wallet);
        let (scan_at, pending) =
            crate::history::scan_facts(state.as_ref(), self.hub.abandon_batch_pending(wallet));
        let facts = crate::history::DropFacts {
            unspent: &unspent,
            block_spent: &block_spent,
            scan_at,
            pending,
            birth: core.birth_height(),
        };
        (self.hub.history).read_wallet(wallet, |h| crate::history::Drops {
            states: crate::history::drop_states(&h.txs, &h.drops, owned, &facts),
            inputs: h.drop_inputs.clone(),
        })
    }

    /// Height of the best ChainLock the wallet applied or SPV reported.
    pub(crate) fn chainlock_height(
        &self,
        core: &key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    ) -> Option<u32> {
        (core.metadata.last_applied_chain_lock.as_ref())
            .map(|c| c.block_height)
            .max(self.hub.tracker().chainlock_height())
    }

    /// Runs `f` with the wallet's chain view, over the history store's own
    /// entries under its read lock, with no copy (H-06). `f` must be a pure
    /// function of the view: no lock, task or store a history writer may
    /// wait on. `WalletNotFound` for an unknown wallet.
    pub(crate) async fn with_view<R>(
        &self,
        manager: &Manager,
        wallet: WalletId,
        f: impl FnOnce(&ChainView<'_>) -> R,
    ) -> Result<R, EngineError> {
        self.view_of(manager, wallet, false, f).await
    }

    /// [`Self::with_view`] for a read that shows payees: their names are
    /// fetched first, outside the history store's lock.
    pub(crate) async fn with_view_naming_payees<R>(
        &self,
        manager: &Manager,
        wallet: WalletId,
        f: impl FnOnce(&ChainView<'_>) -> R,
    ) -> Result<R, EngineError> {
        self.view_of(manager, wallet, true, f).await
    }

    async fn view_of<R>(
        &self,
        manager: &Manager,
        wallet: WalletId,
        name_payees: bool,
        f: impl FnOnce(&ChainView<'_>) -> R,
    ) -> Result<R, EngineError> {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = wm
            .get_wallet_info(&wallet.0)
            .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
        let parts = self.view_parts(info, &wallet);
        drop(wm);
        if name_payees {
            self.fetch_payee_names(wallet, &parts.payees);
        }
        let network = self.network.core_network();
        Ok(self
            .hub
            .history
            .read_wallet(&wallet, |history| f(&parts.view(history, network))))
    }

    /// One page of dash-qt history records (QT-086…089, IOS-027/028).
    pub async fn history_page(
        self: &Arc<Self>,
        wallet: WalletId,
        query: HistoryQuery,
    ) -> Result<HistoryPage, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            validate_query(&query)?;
            let records = this.wallet_records(wallet).await?;
            page(records, &query)
        })
        .await
    }

    /// The txids (display hex) of the wallet's asset unlocks: Platform's
    /// payouts to Core, which a swap never pays (issue 2098).
    pub async fn asset_unlock_txids(
        self: &Arc<Self>,
        wallet: WalletId,
    ) -> Result<HashSet<String>, EngineError> {
        use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let live = this.live()?;
            this.with_view(&live.manager, wallet, |view| {
                (view.history.iter())
                    .filter(|(_, e)| {
                        matches!(
                            e.tx.special_transaction_payload,
                            Some(TransactionPayload::AssetUnlockPayloadType(_))
                        )
                    })
                    .map(|(txid, _)| txid.to_string())
                    .collect()
            })
            .await
        })
        .await
    }

    /// Every dash-qt record of a wallet, unsorted. Records of a watch-only
    /// wallet are marked `involves_watch_only` (m2-engine.md §5). Caller
    /// holds the operation guard.
    pub(crate) async fn wallet_records(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<crate::TxRecord>, EngineError> {
        let live = self.live()?;
        let labels = self.labels(&live.appdb, wallet).await?;
        let watch_only = !self.vault.has_wallet_secret(&wallet.0);
        let mut records = self
            .with_view_naming_payees(&live.manager, wallet, |view| {
                view.history
                    .iter()
                    .flat_map(|(txid, entry)| records_of(txid, entry, view, &labels).0)
                    .collect::<Vec<_>>()
            })
            .await?;
        if watch_only {
            for r in &mut records {
                r.involves_watch_only = true;
            }
        }
        Ok(records)
    }

    /// The transaction details dialog (QT-092, IOS-031). `txid` is display
    /// hex.
    pub async fn tx_detail(
        self: &Arc<Self>,
        wallet: WalletId,
        txid: String,
    ) -> Result<TxDetail, EngineError> {
        let parsed = parse_txid(&txid)?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let live = this.live()?;
            let labels = this.labels(&live.appdb, wallet).await?;
            let appdb = Arc::clone(&live.appdb);
            let message = tokio::task::spawn_blocking(move || {
                appdb.tx_message(&wallet.to_string(), &parsed.to_string())
            })
            .await?
            .map_err(|e| EngineError::Storage(e.to_string()))?;
            let watch_only = !this.vault.has_wallet_secret(&wallet.0);
            let mut detail = this
                .with_view_naming_payees(&live.manager, wallet, |view| {
                    view.history
                        .get(&parsed)
                        .map(|entry| detail_of(&parsed, entry, view, &labels, message))
                })
                .await?
                .ok_or(EngineError::TxNotFound(txid))?;
            for r in &mut detail.records {
                r.involves_watch_only = watch_only;
            }
            Ok(detail)
        })
        .await
    }
}

/// Parses a display-order txid: 64 lower-case hex characters.
pub(crate) fn parse_txid(s: &str) -> Result<Txid, EngineError> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(EngineError::InvalidArgument(
            "txid must be 64 lower-case hex characters".into(),
        ));
    }
    Txid::from_str(s).map_err(|e| EngineError::InvalidArgument(format!("txid: {e}")))
}

#[cfg(test)]
mod lock_row_tests {
    use super::*;

    fn encode(lock: &dashcore::InstantLock) -> Vec<u8> {
        let config = bincode::config::standard()
            .with_limit::<{ platform_wallet_storage::SIZE_LIMIT_BYTES }>();
        bincode::serde::encode_to_vec(lock, config).unwrap()
    }

    /// A lock row reads as absent, as its payment's lock, or as unreadable, the same for
    /// everyone who asks.
    #[test]
    fn a_stored_lock_is_absent_valid_or_unreadable() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE core_instant_locks (wallet_id BLOB, txid BLOB, islock_blob BLOB);",
        )
        .unwrap();
        let (wallet, txid) = (WalletId([1; 32]), Txid::from_byte_array([10; 32]));
        let lock = |txid: Txid| {
            encode(&dashcore::InstantLock {
                txid,
                ..Default::default()
            })
        };
        let read = || match read_verified_lock(&conn, wallet, &txid).unwrap() {
            VerifiedLock::Absent => "absent",
            VerifiedLock::Valid(lock) if lock.txid == txid => "valid",
            VerifiedLock::Valid(_) => "valid for another",
            VerifiedLock::Unreadable => "unreadable",
        };
        assert_eq!(read(), "absent", "no row");
        let mut oversize = lock(txid);
        oversize.resize(platform_wallet_storage::SIZE_LIMIT_BYTES + 1, 0);
        for (blob, want) in [
            (Some(lock(txid)), "valid"),
            (Some(lock(Txid::from_byte_array([11; 32]))), "unreadable"),
            (Some(vec![0xff; 8]), "unreadable"),
            (Some(vec![]), "unreadable"),
            (None, "unreadable"),
            (Some(oversize), "unreadable"),
        ] {
            let size = blob.as_ref().map(Vec::len);
            conn.execute("DELETE FROM core_instant_locks", []).unwrap();
            let row = rusqlite::params![&wallet.0[..], &txid.as_byte_array()[..], blob];
            conn.execute("INSERT INTO core_instant_locks VALUES (?1, ?2, ?3)", row)
                .unwrap();
            assert_eq!(read(), want, "{size:?} bytes");
        }
    }

    /// A lock row with no record links its transaction to the
    /// lock's inputs; one that doesn't decode, is over the store's size
    /// limit or has a malformed txid leaves its wallet's locks unread; one
    /// with a record and one naming another transaction are skipped.
    #[test]
    fn lock_rows_without_a_record_link_their_inputs_or_leave_locks_unread() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WALLET_DB_FILE);
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE core_transactions (wallet_id BLOB, txid BLOB, record_blob BLOB, height INTEGER);
             CREATE TABLE core_instant_locks (wallet_id BLOB, txid BLOB, islock_blob BLOB);
             CREATE TABLE core_dropped_unsigned_spends (wallet_id BLOB, txid BLOB);",
        )
        .unwrap();
        let txid = |n: u8| Txid::from_byte_array([n; 32]);
        let lock = |t: Txid, parent: Txid| dashcore::InstantLock {
            txid: t,
            inputs: vec![OutPoint::new(parent, 0)],
            ..Default::default()
        };
        let add_lock = |wallet: u8, t: Txid, blob: Vec<u8>| {
            conn.execute(
                "INSERT INTO core_instant_locks VALUES (?1, ?2, ?3)",
                rusqlite::params![[wallet; 32].as_slice(), t.as_byte_array().as_slice(), blob],
            )
            .unwrap();
        };
        add_lock(1, txid(10), encode(&lock(txid(10), txid(11))));
        add_lock(1, txid(12), encode(&lock(txid(12), txid(13))));
        conn.execute(
            "INSERT INTO core_transactions VALUES (?1, ?2, x'00', 5)",
            rusqlite::params![[1u8; 32].as_slice(), txid(12).as_byte_array().as_slice()],
        )
        .unwrap();
        add_lock(1, txid(16), encode(&lock(txid(17), txid(18))));
        add_lock(2, txid(20), vec![0xff; 8]);
        let mut oversize = encode(&lock(txid(30), txid(31)));
        oversize.resize(platform_wallet_storage::SIZE_LIMIT_BYTES + 1, 0);
        add_lock(3, txid(30), oversize);
        conn.execute(
            "INSERT INTO core_instant_locks VALUES (?1, x'0102', ?2)",
            rusqlite::params![[4u8; 32].as_slice(), encode(&lock(txid(40), txid(41)))],
        )
        .unwrap();
        drop(conn);

        let conn = rusqlite::Connection::open(&path).unwrap();
        let blob_of = |wallet: u8| -> Option<Vec<u8>> {
            let mut stmt = conn.prepare(LOCKS_WITHOUT_RECORD).unwrap();
            let mut rows = stmt.query([lock_size_limit()]).unwrap();
            while let Some(r) = rows.next().unwrap() {
                if r.get::<_, Vec<u8>>(0).unwrap() == [wallet; 32] {
                    return r.get(2).unwrap();
                }
            }
            panic!("no row of wallet {wallet}")
        };
        assert!(blob_of(3).is_none(), "an oversized blob isn't returned");
        assert!(blob_of(2).is_some());
        drop(conn);

        let out = persisted_txids(&path).unwrap().wallets;
        let one = &out[&[1u8; 32]];
        assert_eq!(
            one.lock_parents,
            HashMap::from([(txid(10), vec![txid(11)])])
        );
        assert!(!one.locks_unread);
        for wallet in [2u8, 3, 4] {
            assert!(out[&[wallet; 32]].lock_parents.is_empty());
            assert!(out[&[wallet; 32]].locks_unread, "wallet {wallet}");
        }
    }
}

#[cfg(test)]
mod claim_restore_tests {
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// Identifier tokens in Rust source outside comments and string/char
    /// literals, together with their 1-based line numbers and whether the
    /// token sits inside `fn restore_spent_claims`'s body.
    fn scan_restore_outpoints(text: &str, allow_in_helper: bool) -> (Vec<usize>, usize) {
        let target = concat!("restore_spent", "_outpoints");
        let bytes = text.as_bytes();
        let len = bytes.len();
        let (mut i, mut line) = (0usize, 1usize);
        let mut hits = Vec::new();
        let mut exempt = 0usize;
        let mut brace_depth = 0usize;
        let mut saw_fn = false;
        let mut helper_header = false;
        let mut helper_depth: Option<usize> = None;

        while i < len {
            let b = bytes[i];
            if b == b'\n' {
                line += 1;
                i += 1;
                continue;
            }
            // Line comment.
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // Nested block comment.
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                let mut depth = 1usize;
                i += 2;
                while i < len && depth > 0 {
                    if bytes[i] == b'\n' {
                        line += 1;
                        i += 1;
                    } else if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            // Raw string literal: r"...", r#"..."#, br"...", br#"..."#.
            if b == b'r' || (b == b'b' && i + 1 < len && bytes[i + 1] == b'r') {
                let mut j = if b == b'b' { i + 2 } else { i + 1 };
                let mut hashes = 0usize;
                while j < len && bytes[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < len && bytes[j] == b'"' {
                    i = j + 1;
                    while i < len {
                        if bytes[i] == b'\n' {
                            line += 1;
                            i += 1;
                        } else if bytes[i] == b'"' {
                            let mut k = i + 1;
                            let mut matched = 0usize;
                            while matched < hashes && k < len && bytes[k] == b'#' {
                                matched += 1;
                                k += 1;
                            }
                            if matched == hashes {
                                i = k;
                                break;
                            }
                            i += 1;
                        } else {
                            i += 1;
                        }
                    }
                    continue;
                }
            }
            // Normal or byte string literal.
            if b == b'"' || (b == b'b' && i + 1 < len && bytes[i + 1] == b'"') {
                i += if b == b'b' { 2 } else { 1 };
                while i < len {
                    match bytes[i] {
                        b'\n' => {
                            line += 1;
                            i += 1;
                        }
                        b'\\' => {
                            i = (i + 2).min(len);
                        }
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
                continue;
            }
            // Char or byte char literal (not a lifetime like `'a`).
            if b == b'\'' || (b == b'b' && i + 1 < len && bytes[i + 1] == b'\'') {
                let q = if b == b'b' { i + 1 } else { i };
                if q + 1 < len && bytes[q + 1] == b'\\' {
                    let mut j = q + 2;
                    while j < len && bytes[j] != b'\'' && bytes[j] != b'\n' {
                        j += 1;
                    }
                    if j < len && bytes[j] == b'\'' {
                        i = j + 1;
                        continue;
                    }
                } else if q + 2 < len && bytes[q + 2] == b'\'' {
                    i = q + 3;
                    continue;
                }
                i += 1;
                continue;
            }
            if b == b'{' {
                brace_depth += 1;
                if helper_header {
                    helper_depth = Some(brace_depth);
                    helper_header = false;
                }
                saw_fn = false;
                i += 1;
                continue;
            }
            if b == b'}' {
                if helper_depth == Some(brace_depth) {
                    helper_depth = None;
                }
                brace_depth = brace_depth.saturating_sub(1);
                saw_fn = false;
                i += 1;
                continue;
            }
            if b == b';' {
                saw_fn = false;
                helper_header = false;
                i += 1;
                continue;
            }
            if b.is_ascii_alphabetic() || b == b'_' {
                let start = i;
                i += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let ident = &text[start..i];
                if ident == "fn" {
                    saw_fn = true;
                } else {
                    if saw_fn && ident == "restore_spent_claims" {
                        helper_header = true;
                    }
                    saw_fn = false;
                }
                if ident == target {
                    if allow_in_helper && helper_depth.is_some() {
                        exempt += 1;
                    } else {
                        hits.push(line);
                    }
                }
                continue;
            }
            i += 1;
        }
        (hits, exempt)
    }

    /// No engine code restores spent claims on key-wallet's wallet
    /// directly (including via method references): every caller goes through
    /// [`super::restore_spent_claims`].
    #[test]
    fn only_the_helper_restores_spent_claims() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let helper = root.join("src").join("history_ops.rs");
        let mut files = Vec::new();
        for dir in ["src", "tests", "examples"] {
            if root.join(dir).is_dir() {
                sources(&root.join(dir), &mut files);
            }
        }
        let (mut found, mut exempt) = (Vec::new(), 0);
        for file in &files {
            let text = std::fs::read_to_string(file).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let (hits, in_helper) = scan_restore_outpoints(&text, *file == helper);
            exempt += in_helper;
            for line_no in hits {
                let snippet = lines.get(line_no - 1).copied().unwrap_or("").trim();
                found.push(format!("{}:{}: {snippet}", file.display(), line_no));
            }
        }
        assert_eq!(exempt, 1, "the helper's own call");
        assert!(
            found.is_empty(),
            "spent claims restored past the helper: {found:#?}"
        );
    }

    #[test]
    fn the_claim_restore_guard_catches_method_refs_and_missing_delegation() {
        let target = concat!("restore_spent", "_outpoints");
        let method_ref = format!(
            "fn other() {{ let _ = PlatformWalletInfo::{target}; }}\n\
             fn restore_spent_claims() {{ info.{target}(claims); }}\n"
        );
        let (hits, exempt) = scan_restore_outpoints(&method_ref, true);
        assert_eq!(hits, vec![1], "method reference outside helper is caught");
        assert_eq!(exempt, 1, "helper delegation counted");

        let missing = "fn restore_spent_claims() { let _ = Vec::new(); }\n";
        let (hits, exempt) = scan_restore_outpoints(missing, true);
        assert!(hits.is_empty());
        assert_eq!(exempt, 0, "missing delegation fails exact-one check");

        let comments_and_strings = format!(
            "// {target}\n\
             /* nested /* {target} */ {target} */\n\
             const S: &str = \"{target}\";\n\
             const R: &str = r#\"{target}\"#;\n\
             fn restore_spent_claims() {{ info.{target}(claims); }}\n"
        );
        let (hits, exempt) = scan_restore_outpoints(&comments_and_strings, true);
        assert!(
            hits.is_empty(),
            "comments and strings are ignored: {hits:?}"
        );
        assert_eq!(exempt, 1);
    }
}

#[cfg(test)]
mod replaced_claims_tests {
    use key_wallet::transaction_checking::TransactionContext;

    use super::*;

    fn coin(n: u8) -> OutPoint {
        OutPoint::new(Txid::from_byte_array([n; 32]), 0)
    }

    /// A payment goes with the lowest block that spent a coin of it through another one.
    #[test]
    fn a_payment_is_held_with_the_block_that_has_another() {
        let [its, other] = [7, 8].map(|n| Txid::from_byte_array([n; 32]));
        let sent: OnTheirWay = vec![(its, BTreeSet::from([coin(1), coin(2)]))];
        let h = crate::history::WalletHistory::default();
        let beaten = |outpoint: OutPoint, spender_txid: Txid| {
            let spends = [4, 3, 5].map(|height| platform_wallet::changeset::BlockSpend {
                outpoint,
                height,
                block_hash: dashcore::BlockHash::from_byte_array([1; 32]),
                spender_txid,
            });
            let held = to_hold(&h, sent.clone(), true, &spends);
            assert_eq!(held.len(), 1);
            assert_eq!((held[0].0, &held[0].1.coins), (its, &sent[0].1));
            held[0].1.beaten
        };
        assert_eq!(beaten(coin(2), other), Some(3));
        assert_eq!(beaten(coin(3), other), None, "a coin of no concern");
        assert_eq!(beaten(coin(2), its), None, "held until the scan is there");
    }

    /// The Dash of a listed payment is held after a load that claims, where another one of its
    /// coins comes first for now.
    #[test]
    fn dash_of_a_payment_beside_another_one_is_held() {
        let its = payment(&[coin(1), coin(2)]);
        let id = its.tx.txid();
        let sent: OnTheirWay = vec![(id, BTreeSet::from([coin(1), coin(2)]))];
        let other = payment(&[coin(2)]);
        let rival = other.tx.txid();
        let mut h = crate::history::WalletHistory::default();
        h.txs.extend([(id, its), (rival, other)]);
        let spend = platform_wallet::changeset::BlockSpend {
            outpoint: coin(2),
            height: 9,
            block_hash: dashcore::BlockHash::from_byte_array([9; 32]),
            spender_txid: rival,
        };
        let held = |h: &_| to_hold(h, sent.clone(), true, std::slice::from_ref(&spend));
        assert!(held(&h).is_empty(), "the load claims it");
        h.txs.get_mut(&rival).unwrap().instant_locked = true;
        let one = held(&h);
        assert_eq!((one.len(), one[0].0, one[0].1.beaten), (1, id, None));
        assert!(h.is_over(&id, &sent[0].1), "not while the lock is certain");
        h.fork_unverified.insert(rival);
        assert_eq!(held(&h), one);
        assert!(!h.is_over(&id, &sent[0].1));
    }

    /// A payment of the wallet's `coins`.
    fn payment(coins: &[OutPoint]) -> TxEntry {
        let address = dashcore::Address::p2pkh(
            &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
            dashcore::Network::Regtest,
        );
        let tx = dashcore::Transaction {
            version: 2,
            lock_time: 0,
            input: (coins.iter())
                .map(|coin| dashcore::TxIn {
                    previous_output: *coin,
                    ..Default::default()
                })
                .collect(),
            output: Vec::new(),
            special_transaction_payload: None,
        };
        TxEntry {
            tx,
            context: TransactionContext::Mempool,
            instant_locked: false,
            first_seen: None,
            own_inputs: (0..coins.len() as u32)
                .map(|n| (n, (5, address.clone())))
                .collect(),
            abandoned: false,
        }
    }

    /// Another payment of one of its coins ends a payment once that is locked for certain or
    /// in a block.
    #[test]
    fn a_payment_is_over_once_another_is_certain() {
        let its = Txid::from_byte_array([7; 32]);
        let coins = BTreeSet::from([coin(1), coin(2)]);
        let other = payment(&[coin(2)]);
        let txid = other.tx.txid();
        let mut h = crate::history::WalletHistory::default();
        h.txs.insert(txid, other);
        assert!(!h.is_over(&its, &coins), "only seen");
        h.txs.get_mut(&txid).unwrap().instant_locked = true;
        assert!(h.is_over(&its, &coins), "locked");
        assert!(
            !h.is_over(&its, &BTreeSet::from([coin(1)])),
            "no coin of it"
        );
        assert!(!h.is_over(&txid, &coins), "itself");
        h.fork_unverified.insert(txid);
        assert!(!h.is_over(&its, &coins), "a lock that is not certain");
        let hash = dashcore::BlockHash::from_byte_array([9; 32]);
        let block = key_wallet::transaction_checking::BlockInfo::new(9, hash, 0);
        h.txs.get_mut(&txid).unwrap().context = TransactionContext::InBlock(block);
        assert!(h.is_over(&its, &coins), "in a block");
    }

    const MARK: crate::fork_marks::ForkMark = crate::fork_marks::ForkMark {
        block: None,
        locked: false,
    };

    #[test]
    fn a_payment_a_fork_took_out_claims_only_what_key_wallet_does_not_know() {
        let coin = coin(1);
        let entry = payment(&[coin]);
        let txid = entry.tx.txid();
        let mut h = crate::history::WalletHistory::default();
        h.txs.insert(txid, entry);
        let claims = |h: &_, known| replaced_claims(h, |_| known, |_| false, |_| false).0;
        assert!(claims(&h, false).is_empty(), "no fork took it out");
        h.fork_replaced.insert(txid, MARK);
        assert_eq!(claims(&h, false), [(coin, txid)]);
        assert!(claims(&h, true).is_empty(), "key-wallet has its record");
        h.swept.insert(txid);
        assert!(claims(&h, false).is_empty(), "key-wallet swept it");
    }

    /// Each of several such payments claims its own coins, whatever the others are: the
    /// first two overlap, the last two are alike.
    #[test]
    fn payments_out_of_their_block_claim_their_coins_beside_each_other() {
        let coins = [[1, 2], [2, 3], [4, 5], [6, 7]].map(|c| c.map(coin));
        let payments = coins.map(|c| payment(&c));
        let txids = payments.each_ref().map(|e| e.tx.txid());
        let mut h = crate::history::WalletHistory::default();
        h.txs = txids.into_iter().zip(payments).collect();
        let claims = |h: &_| -> BTreeSet<_> {
            let claims = replaced_claims(h, |_| false, |_| false, |_| false).0;
            claims.into_iter().collect()
        };
        let of = |which: &[usize]| -> BTreeSet<_> {
            (which.iter())
                .flat_map(|n| coins[*n].map(|c| (c, txids[*n])))
                .collect()
        };
        for (one, txid) in txids.into_iter().enumerate() {
            h.fork_replaced = [(txid, MARK)].into();
            assert_eq!(claims(&h), of(&[one]), "{one} alone");
        }
        h.fork_replaced = txids.map(|t| (t, MARK)).into();
        assert_eq!(claims(&h), of(&[0, 1, 2, 3]));
        let block = key_wallet::transaction_checking::BlockInfo::new(
            9,
            dashcore::BlockHash::from_byte_array([9; 32]),
            0,
        );
        for (mined, left) in [(0, [2, 3]), (1, [2, 3])] {
            h.txs.get_mut(&txids[mined]).unwrap().context = TransactionContext::InBlock(block);
            assert_eq!(claims(&h), of(&left), "a block has {mined}");
            h.txs.get_mut(&txids[mined]).unwrap().context = TransactionContext::Mempool;
        }
        h.txs.get_mut(&txids[2]).unwrap().abandoned = true;
        assert_eq!(
            claims(&h),
            of(&[0, 1, 3]),
            "one of the like ones is abandoned"
        );
    }

    /// One payment claims a coin that several spend: the one that does already.
    #[test]
    fn one_payment_claims_a_shared_coin() {
        let [first, second] = [1, 2].map(|n| Txid::from_byte_array([n; 32]));
        let all = vec![(coin(1), second), (coin(1), first), (coin(2), second)];
        let of = |claimant: Option<Txid>, spent: Option<OutPoint>| {
            let claimed = |c: &OutPoint| claimant.filter(|_| *c == coin(1));
            let (mut claims, mut others) =
                one_claimant(all.clone(), |c, _| spent == Some(*c), claimed);
            claims.sort_unstable();
            others.sort_unstable();
            (claims, others)
        };
        let of_first = (
            vec![(coin(1), first), (coin(2), second)],
            vec![(coin(1), second)],
        );
        assert_eq!(of(None, None), of_first);
        assert_eq!(of(Some(first), None), of_first);
        let of_second = (
            vec![(coin(1), second), (coin(2), second)],
            vec![(coin(1), first)],
        );
        assert_eq!(of(Some(second), None), of_second);
        // One that claims it and is not among them, as a beaten one that is not abandoned.
        let of_another = (
            vec![(coin(2), second)],
            vec![(coin(1), first), (coin(1), second)],
        );
        let another = Txid::from_byte_array([9; 32]);
        assert_eq!(of(Some(another), None), of_another);
        assert_eq!(of(None, Some(coin(1))), (vec![], vec![]), "both are beaten");
        let left = (vec![(coin(1), first)], vec![]);
        assert_eq!(of(None, Some(coin(2))), left, "one of them is beaten");
    }
}
