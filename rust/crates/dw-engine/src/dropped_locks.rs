//! InstantSend locks the upgrade of a 1.0 store drops.
//!
//! The persister's V032 deletes every stored lock, as it can't tell which one
//! the released app verified, and the network's peers send them again. Until
//! then a payment that was locked reads as unlocked. Two kinds are noted
//! before the persister opens the store:
//!
//! - Every payment a verified lock names. It can't be abandoned until its lock
//!   is back or a ChainLocked block has it
//!   ([`WalletHistory::locks_awaited`](crate::history::WalletHistory)): the
//!   network has it, and its coins would be offered again.
//! - One marked abandoned before its lock came, which the first load would
//!   sweep.
//!   [`finish_marked_abandons`](crate::tx_actions::finish_marked_abandons)
//!   keeps it as it kept those under an unverified lock (#859): unconfirmed,
//!   its coins held, with Abandon offered again unless its lock was verified.

use std::collections::BTreeSet;
use std::path::Path;
use std::str::FromStr;

use dashcore::Txid;
use dw_appdb::AppDb;
use rusqlite::{Connection, OpenFlags};

use crate::tx_actions::ABANDONED_PREFIX;
use crate::{EngineError, WalletId};

/// Settings key prefix (wallet scope) of an abandoned payment that had a lock
/// the upgrade drops. It goes with the first load that has judged it.
const DROPPED_LOCK_PREFIX: &str = "dropped_lock:";

/// Settings key prefix (wallet scope) of a payment whose verified lock the
/// upgrade dropped, until the lock is back or a ChainLocked block has the
/// payment.
const AWAITED_LOCK_PREFIX: &str = "awaited_lock:";

/// The persister's migration that deletes the stored locks.
const LOCKS_DROPPED: i64 = 32;

fn storage(e: impl std::fmt::Display) -> EngineError {
    EngineError::Storage(format!("noting the locks the upgrade drops: {e}"))
}

/// Notes them for every wallet of `network_dir`'s store, when the persister
/// has yet to drop its locks. Before the store opens; an error stops the open,
/// as the locks would be gone after it.
pub(crate) fn note(network_dir: &Path, appdb: &AppDb) -> Result<(), EngineError> {
    let path = network_dir.join(crate::session::WALLET_DB_FILE);
    if !path.exists() {
        return Ok(());
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(storage)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(storage)?;
    if !holds_older_locks(&conn).map_err(storage)? {
        return Ok(());
    }
    let settled = locked_and_before(&conn).map_err(storage)?;
    if settled.is_empty() {
        return Ok(());
    }
    for wallet in wallets(&conn).map_err(storage)? {
        let forks = crate::fork_marks::load(appdb, wallet).map_err(storage)?;
        let awaited = verified_unsettled(&conn, wallet, &forks).map_err(storage)?;
        let marks = txids_of(appdb, wallet, ABANDONED_PREFIX)?;
        let keys: Vec<String> = (awaited.iter())
            .map(|t| format!("{AWAITED_LOCK_PREFIX}{t}"))
            .chain((marks.intersection(&settled)).map(|t| format!("{DROPPED_LOCK_PREFIX}{t}")))
            .collect();
        if keys.is_empty() {
            continue;
        }
        write(appdb, wallet, &keys, Some(""))?;
        tracing::info!(%wallet, payments = keys.len(), "payments the network locked stay counted through the upgrade");
    }
    Ok(())
}

/// The payments of `wallet` whose verified lock the upgrade dropped.
pub(crate) fn awaited(appdb: &AppDb, wallet: WalletId) -> Result<BTreeSet<Txid>, EngineError> {
    txids_of(appdb, wallet, AWAITED_LOCK_PREFIX)
}

/// Forgets `over` of [`awaited`]: a lock or a ChainLocked block has each.
pub(crate) fn forget_awaited(
    appdb: &AppDb,
    wallet: WalletId,
    over: &BTreeSet<Txid>,
) -> Result<(), EngineError> {
    let keys: Vec<String> = (over.iter())
        .map(|t| format!("{AWAITED_LOCK_PREFIX}{t}"))
        .collect();
    write(appdb, wallet, &keys, None)
}

fn write(
    appdb: &AppDb,
    wallet: WalletId,
    keys: &[String],
    value: Option<&str>,
) -> Result<(), EngineError> {
    let writes: Vec<(&str, Option<&str>)> = keys.iter().map(|k| (k.as_str(), value)).collect();
    (appdb.set_settings_durable(&wallet.to_string(), &writes)).map_err(storage)
}

/// The abandoned payments of `wallet` [`note`] named.
pub(crate) fn noted(appdb: &AppDb, wallet: WalletId) -> Result<BTreeSet<Txid>, EngineError> {
    txids_of(appdb, wallet, DROPPED_LOCK_PREFIX)
}

/// Forgets `noted` of `wallet`: a later Abandon of one of them is judged by
/// the lock the store has then.
pub(crate) fn forget(
    appdb: &AppDb,
    wallet: WalletId,
    noted: &BTreeSet<Txid>,
) -> Result<(), EngineError> {
    if noted.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> = (noted.iter())
        .map(|t| format!("{DROPPED_LOCK_PREFIX}{t}"))
        .collect();
    write(appdb, wallet, &keys, None)
}

fn txids_of(appdb: &AppDb, wallet: WalletId, prefix: &str) -> Result<BTreeSet<Txid>, EngineError> {
    let rows = appdb
        .settings_with_prefix_lossy(&wallet.to_string(), prefix)
        .map_err(storage)?;
    Ok((rows.into_iter())
        .filter_map(|(key, _)| Txid::from_str(&key[prefix.len()..]).ok())
        .collect())
}

fn holds_older_locks(conn: &Connection) -> rusqlite::Result<bool> {
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' \
         AND name IN ('refinery_schema_history', 'core_instant_locks', 'core_transactions', 'wallets')",
        [],
        |r| r.get(0),
    )?;
    if tables < 4 {
        return Ok(false);
    }
    let version: Option<i64> = conn.query_row(
        "SELECT MAX(version) FROM refinery_schema_history",
        [],
        |r| r.get(0),
    )?;
    Ok(version.is_some_and(|v| v < LOCKS_DROPPED))
}

fn wallets(conn: &Connection) -> rusqlite::Result<Vec<WalletId>> {
    (conn.prepare("SELECT wallet_id FROM wallets")?)
        .query_map([], |r| r.get::<_, [u8; 32]>(0).map(WalletId))?
        .collect()
}

/// Those of `wallet` a verified lock names that no ChainLocked block has:
/// out of a block, above the last ChainLock, or in a block a fork replaced.
fn verified_unsettled(
    conn: &Connection,
    wallet: WalletId,
    forks: &crate::fork_marks::ForkMarks,
) -> rusqlite::Result<BTreeSet<Txid>> {
    let verified: bool = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('core_instant_locks') WHERE name = 'verified'",
        [],
        |r| Ok(r.get::<_, i64>(0)? > 0),
    )?;
    if !verified {
        return Ok(BTreeSet::new());
    }
    let mut rows = conn.prepare(
        "SELECT t.txid, t.height IS NULL OR t.height > coalesce( \
             (SELECT s.chainlock_height FROM core_sync_state s WHERE s.wallet_id = t.wallet_id), 0) \
         FROM core_instant_locks l \
         JOIN core_transactions t ON t.wallet_id = l.wallet_id AND t.txid = l.txid \
         WHERE l.wallet_id = ?1 AND l.verified = 1",
    )?;
    let mut awaited = BTreeSet::new();
    let mut rows = rows.query([wallet.0.as_slice()])?;
    while let Some(row) = rows.next()? {
        let Ok(txid) = Txid::from_slice(&row.get::<_, Vec<u8>>(0)?) else {
            continue;
        };
        if row.get(1)? || forks.contains_key(&txid) {
            awaited.insert(txid);
        }
    }
    Ok(awaited)
}

/// The transactions with a stored lock, whichever wallet has it, and the
/// stored ones out of a block that they spend from: the network locks a
/// payment only once what it spends is settled.
fn locked_and_before(conn: &Connection) -> rusqlite::Result<BTreeSet<Txid>> {
    let mut todo: Vec<Txid> = (conn.prepare("SELECT DISTINCT txid FROM core_instant_locks")?)
        .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        .filter_map(|t| t.map(|t| Txid::from_slice(&t).ok()).transpose())
        .collect::<rusqlite::Result<_>>()?;
    let mut settled: BTreeSet<Txid> = todo.iter().copied().collect();
    let mut records = conn.prepare(
        "SELECT record_blob FROM core_transactions \
         WHERE txid = ?1 AND height IS NULL AND record_blob IS NOT NULL",
    )?;
    while let Some(txid) = todo.pop() {
        let mut rows = records.query([AsRef::<[u8]>::as_ref(&txid)])?;
        while let Some(row) = rows.next()? {
            let rusqlite::types::ValueRef::Blob(blob) = row.get_ref(0)? else {
                continue;
            };
            let record = crate::history_ops::decode_record(blob);
            for input in record.iter().flat_map(|r| &r.transaction.input) {
                let parent = input.previous_output.txid;
                if settled.insert(parent) {
                    todo.push(parent);
                }
            }
        }
    }
    Ok(settled)
}
