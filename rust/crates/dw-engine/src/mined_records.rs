//! Payments in a block keep it through a start (#3061).
//!
//! No load gives key-wallet the records of the store back, so a payment that is
//! handed to dash-spv again after a start counts as new there, and unconfirmed:
//! its record takes the place of the stored one, which had its block, and its
//! change is withheld from the next start on. The library sends every asset
//! lock it still tracks as sent when it resumes it, one a block has too
//! ([`crate::platform::lease`]).
//! - [`recall`] gives key-wallet the stored record of such a lock first, so
//!   that the send changes nothing.
//! - [`put_back`] puts the records earlier versions stored without their block
//!   back into it, before their wallet loads.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use dashcore::{BlockHash, OutPoint, Txid};
use dw_appdb::AppDb;
use key_wallet::managed_account::transaction_record::TransactionRecord;
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::changeset::{
    CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet_storage::SqlitePersister;

use crate::fork_marks::{ForkMarks, still_replaced};
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

/// A block by its height and hash.
type Block = (u32, BlockHash);

fn storage(what: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Storage(format!("{what}: {e}"))
}

/// The stored records of `wallet` that name no block, each with the blocks the
/// coins it spends were spent by it in: the scan keeps those apart.
fn without_block(
    db_path: &Path,
    wallet: WalletId,
) -> Result<BTreeMap<Txid, BTreeSet<Block>>, rusqlite::Error> {
    let conn = read_only(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT t.txid, b.height, b.block_hash FROM core_transactions t \
         JOIN core_block_spends b ON b.wallet_id = t.wallet_id AND b.spender_txid = t.txid \
         WHERE t.wallet_id = ?1 AND t.height IS NULL AND t.record_blob IS NOT NULL",
    )?;
    let mut rows = stmt.query([&wallet.0[..]])?;
    let mut found: BTreeMap<Txid, BTreeSet<Block>> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let (txid, height, hash): (Vec<u8>, i64, Vec<u8>) = (row.get(0)?, row.get(1)?, row.get(2)?);
        if let (Ok(txid), Ok(height), Ok(hash)) = (
            Txid::from_slice(&txid),
            u32::try_from(height),
            BlockHash::from_slice(&hash),
        ) {
            found.entry(txid).or_default().insert((height, hash));
        }
    }
    Ok(found)
}

/// The coins of `wallet` stored unspent that a stored record spends, but those
/// only an abandoned one out of a block does.
fn spent_by_a_record(
    db_path: &Path,
    wallet: WalletId,
    abandoned: &HashSet<Txid>,
) -> Result<HashSet<OutPoint>, rusqlite::Error> {
    let conn = read_only(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT u.outpoint, t.txid, t.height IS NOT NULL FROM core_utxos u \
         JOIN core_transaction_inputs i ON i.wallet_id = u.wallet_id AND i.outpoint = u.outpoint \
         JOIN core_transactions t ON t.wallet_id = i.wallet_id AND t.txid = i.txid \
         WHERE u.wallet_id = ?1 AND u.spent = 0",
    )?;
    let mut rows = stmt.query([&wallet.0[..]])?;
    let mut spent = HashSet::new();
    while let Some(row) = rows.next()? {
        let (coin, spender, mined): (Vec<u8>, Vec<u8>, bool) =
            (row.get(0)?, row.get(1)?, row.get(2)?);
        if mined || Txid::from_slice(&spender).is_ok_and(|t| !abandoned.contains(&t)) {
            spent.extend(crate::store_repair::decode_outpoint(&coin));
        }
    }
    Ok(spent)
}

fn read_only(db_path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// Stores each record of the closed `wallet` that lost its block in it again,
/// where the header saved on this device at that height is the block's: one
/// without a saved header waits for a later start. A record a fork took out of
/// its block, or that is abandoned, stays as it is. A coin such a record pays
/// that another one spends is stored spent, one that still waits for its block
/// too. Returns how many are back.
pub(crate) fn put_back(
    persister: &SqlitePersister,
    appdb: &AppDb,
    data_dir: &Path,
    wallet: WalletId,
) -> Result<usize, EngineError> {
    let db_path = data_dir.join(crate::session::WALLET_DB_FILE);
    let read = |e| storage("the records without a block", e);
    let mut lost = without_block(&db_path, wallet).map_err(read)?;
    if lost.is_empty() {
        return Ok(0);
    }
    let forked = crate::fork_marks::load(appdb, wallet)?;
    let abandoned = crate::tx_actions::abandoned_txids(appdb, wallet)?;
    lost.retain(|t, blocks| {
        let block = blocks.first().map(|b| b.1);
        blocks.len() == 1 && !replaced(&forked, t, block) && !abandoned.contains(t)
    });
    let heights = lost.values().flatten().map(|b| b.0).collect();
    let headers = crate::chain_gaps::saved_headers_at(data_dir, &heights)
        .map_err(|e| storage("the saved headers", e))?;
    let mut core = CoreChangeSet::default();
    for (txid, blocks) in &lost {
        let Some(&(height, hash)) = blocks.first() else {
            continue;
        };
        let Some(&(_, time)) = headers.get(&height).filter(|(saved, _)| *saved == hash) else {
            continue;
        };
        let record = (persister.get_core_tx_record(wallet.0, txid))
            .map_err(|e| storage("a record without a block", e))?;
        if let Some(mut record) = record.filter(|r| r.context.block_info().is_none()) {
            let block = BlockInfo::new(height, hash, time);
            record.update_context(TransactionContext::InBlock(block));
            core.records.push(record);
        }
    }
    let back = core.records.len();
    if back == 0 {
        return Ok(0);
    }
    let spent = spent_by_a_record(&db_path, wallet, &abandoned).map_err(read)?;
    core.spent_utxos = (core.records.iter())
        .flat_map(|r| paid_by(r, &spent))
        .collect();
    let changes = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    (persister.store(wallet.0, changes))
        .and_then(|()| persister.flush(wallet.0))
        .map_err(|e| storage("payments put back into their block", e))?;
    tracing::warn!(%wallet, records = back, "payments stored without their block are back in it");
    Ok(back)
}

/// [`put_back`]; a wallet it fails for is loaded as it is, and the next load
/// tries again.
pub(crate) fn put_back_or_log(
    persister: &SqlitePersister,
    appdb: &AppDb,
    data_dir: &Path,
    wallet: WalletId,
) {
    if let Err(error) = put_back(persister, appdb, data_dir, wallet) {
        tracing::error!(%wallet, %error, "payments stored without their block could not be put back into it");
    }
}

/// Whether a fork took the record `txid` out of `block`.
fn replaced(marks: &ForkMarks, txid: &Txid, block: Option<BlockHash>) -> bool {
    (marks.get(txid)).is_some_and(|m| still_replaced(m.block, block))
}

/// The coins among `spent` that `record` pays.
fn paid_by(record: &TransactionRecord, spent: &HashSet<OutPoint>) -> Vec<key_wallet::Utxo> {
    let height = record.context.block_info().map_or(0, |b| b.height());
    (record.output_details.iter())
        .filter_map(|d| {
            let outpoint = OutPoint::new(record.txid, d.index);
            let output = record.transaction.output.get(d.index as usize)?;
            let address = d.address.clone()?;
            (spent.contains(&outpoint))
                .then(|| key_wallet::Utxo::new(outpoint, output.clone(), address, height, false))
        })
        .collect()
}

impl NetworkSession {
    /// Before the library resumes the tracked asset lock `txid` of `wallet`, and
    /// may send it again: key-wallet has its stored record, if that is in a
    /// block no fork replaced. An error leaves the lock for a later resume.
    pub(crate) async fn recall(
        &self,
        wallet: &platform_wallet::PlatformWallet,
        txid: Txid,
    ) -> Result<(), EngineError> {
        let known = |info: &platform_wallet::PlatformWalletInfo| {
            (info.core_wallet.accounts.all_accounts().into_iter()).any(|a| a.has_transaction(&txid))
        };
        let id = WalletId(wallet.wallet_id());
        let live = self.live()?;
        loop {
            // The resume itself finds a wallet that is closed by now.
            match (wallet.wallet_manager().read().await).get_wallet_info(&id.0) {
                Some(info) if !known(info) => {}
                _ => return Ok(()),
            }
            let truncations = self.hub.truncations();
            let (persister, appdb) = (live.persister.clone(), live.appdb.clone());
            let record = tokio::task::spawn_blocking(move || {
                let forked = crate::fork_marks::load(&appdb, id)?;
                let record = (persister.get_core_tx_record(id.0, &txid))
                    .map_err(|e| storage("the record of a resumed lock", e))?;
                Ok::<_, EngineError>(record.filter(|r| {
                    let block = r.context.block_info().map(|b| b.block_hash());
                    block.is_some() && !replaced(&forked, &txid, block)
                }))
            })
            .await??;
            let Some(mut record) = record else {
                return Ok(());
            };
            let mut wm = wallet.wallet_manager().write().await;
            let Some(info) = wm.get_wallet_info_mut(&id.0) else {
                return Ok(());
            };
            self.hub.detect_truncation(id, &info.core_wallet);
            if self.hub.truncations() != truncations {
                continue;
            }
            // Its mark may not be stored yet.
            let height = record.context.block_info().map(|b| b.height());
            if known(info) || height > Some(info.core_wallet.last_processed_height()) {
                return Ok(());
            }
            let mut accounts = info.core_wallet.accounts.all_accounts_mut();
            // Any account's record makes the payment a known one.
            let own = (accounts.iter())
                .position(|a| a.managed_account_type().to_account_type() == record.account_type);
            let Some(account) = accounts.get_mut(own.unwrap_or(0)) else {
                return Err(EngineError::Internal("a wallet without an account".into()));
            };
            record.account_type = account.managed_account_type().to_account_type();
            account.transactions_mut().insert(txid, record);
            return Ok(());
        }
    }
}
