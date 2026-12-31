//! InstantSend locks the upgrade of a 1.0 store drops.
//!
//! The persister's V032 deletes every stored lock, as it can't tell which one
//! the released app verified, and the network's peers send them again. Until
//! then a payment that was locked reads as unlocked. That is no loss for one
//! that is on its way, but one marked abandoned before its lock came would be
//! swept by the first load, and its coins, which the network holds spent,
//! offered again. So the abandoned payments with a lock are noted before the
//! persister opens the store, and
//! [`finish_marked_abandons`](crate::tx_actions::finish_marked_abandons) keeps
//! them as it kept those under an unverified lock (#859): unconfirmed, their
//! coins held, with Abandon offered again.

use std::collections::{BTreeMap, BTreeSet, HashSet};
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

/// The persister's migration that deletes the stored locks.
const LOCKS_DROPPED: i64 = 32;

fn storage(e: impl std::fmt::Display) -> EngineError {
    EngineError::Storage(format!("noting the locks of abandoned payments: {e}"))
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
    let mut marked: BTreeMap<WalletId, BTreeSet<Txid>> = BTreeMap::new();
    for wallet in wallets(&conn).map_err(storage)? {
        let marks = txids_of(appdb, wallet, ABANDONED_PREFIX)?;
        if !marks.is_empty() {
            marked.insert(wallet, marks);
        }
    }
    if marked.is_empty() {
        return Ok(());
    }
    let settled = locked_and_before(&conn).map_err(storage)?;
    for (wallet, marks) in marked {
        let keys: Vec<String> = (marks.iter())
            .filter(|t| settled.contains(*t))
            .map(|t| format!("{DROPPED_LOCK_PREFIX}{t}"))
            .collect();
        if keys.is_empty() {
            continue;
        }
        let writes: Vec<(&str, Option<&str>)> =
            keys.iter().map(|k| (k.as_str(), Some(""))).collect();
        (appdb.set_settings_durable(&wallet.to_string(), &writes)).map_err(storage)?;
        tracing::info!(%wallet, payments = keys.len(), "abandoned payments the network locked stay counted through the upgrade");
    }
    Ok(())
}

/// The payments of `wallet` [`note`] named.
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
    let writes: Vec<(&str, Option<&str>)> = keys.iter().map(|k| (k.as_str(), None)).collect();
    (appdb.set_settings_durable(&wallet.to_string(), &writes)).map_err(storage)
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

/// The transactions with a stored lock, whichever wallet has it, and the
/// stored ones out of a block that they spend from: the network locks a
/// payment only once what it spends is settled.
fn locked_and_before(conn: &Connection) -> rusqlite::Result<HashSet<Txid>> {
    let mut todo: Vec<Txid> = (conn.prepare("SELECT DISTINCT txid FROM core_instant_locks")?)
        .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        .filter_map(|t| t.map(|t| Txid::from_slice(&t).ok()).transpose())
        .collect::<rusqlite::Result<_>>()?;
    let mut settled: HashSet<Txid> = todo.iter().copied().collect();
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
