//! Payments in a block keep it through a start (#3061).
//!
//! No load gives key-wallet the stored records back (an unfinished asset lock
//! comes back from its own row, out of any block), so a payment that is
//! handed to dash-spv again after a start counts as new there, and unconfirmed:
//! its record takes the place of the stored one, which had its block, and its
//! change is withheld from the next start on. The library sends every asset
//! lock it still tracks as sent when it resumes it, one a block has too
//! ([`crate::platform::lease`]).
//! - [`recall`] gives key-wallet the stored record of such a lock first, so
//!   that the send changes nothing.
//! - [`put_back`] puts the records that need it, and that earlier versions stored
//!   without their block, back into it, before their wallet loads.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use dashcore::{BlockHash, OutPoint, Txid};
use dw_appdb::AppDb;
use key_wallet::managed_account::transaction_record::{OutputRole, TransactionRecord};
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::changeset::{
    BlockSpend, CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
};
use platform_wallet_storage::SqlitePersister;

use crate::fork_marks::{ForkMarks, still_replaced};
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

/// How often a store that is busy is asked again to write the repairs. It waits
/// some seconds each time.
const RETRIES: usize = 2;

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

/// The records of `wallet` that lost their block, in it again, where the header
/// saved on this device at that height is the block's: one without a saved
/// header waits for a later start. A record a fork took out of its block, or
/// that is abandoned, stays as it is, and so does one whose block its spends already
/// show ([`needs_its_block`]). A coin such a record pays that another
/// one spends is spent, one that still waits for its block too.
fn repairs(
    persister: &SqlitePersister,
    appdb: &AppDb,
    data_dir: &Path,
    wallet: WalletId,
) -> Result<CoreChangeSet, EngineError> {
    let db_path = data_dir.join(crate::session::WALLET_DB_FILE);
    let read = |e| storage("the records without a block", e);
    let mut core = CoreChangeSet::default();
    let mut lost = without_block(&db_path, wallet).map_err(read)?;
    if lost.is_empty() {
        return Ok(core);
    }
    let forked = crate::fork_marks::load(appdb, wallet)?;
    let abandoned = crate::tx_actions::abandoned_txids(appdb, wallet)?;
    lost.retain(|t, blocks| {
        let block = blocks.first().map(|b| b.1);
        blocks.len() == 1 && !replaced(&forked, t, block) && !abandoned.contains(t)
    });
    let heights = lost.values().flatten().map(|b| b.0).collect();
    let headers = crate::chain_gaps::saved_headers(data_dir, &heights)
        .map_err(|e| storage("the saved headers", e))?;
    let spends = (persister.block_spent_outpoints(&wallet.0))
        .inspect_err(|error| tracing::error!(%wallet, %error, "the coins blocks spent do not read"))
        .ok();
    for (txid, blocks) in &lost {
        let Some(&(height, hash)) = blocks.first() else {
            continue;
        };
        let there = headers.hashes.get(&height) == Some(&hash);
        let Some(&time) = headers.times.get(&height).filter(|_| there) else {
            continue;
        };
        let record = persister.get_core_tx_record(wallet.0, txid);
        // The load has its own rule for a damaged row; here it is only left out.
        let record = record.unwrap_or_else(|error| {
            tracing::error!(%wallet, %txid, %error, "a payment stored without its block does not read");
            None
        });
        if let Some(mut record) = (record)
            .filter(|r| r.context.block_info().is_none() && needs_its_block(r, spends.as_ref()))
        {
            let block = BlockInfo::new(height, hash, time);
            record.update_context(TransactionContext::InBlock(block));
            core.records.push(record);
        }
    }
    if !core.records.is_empty() {
        let spent = spent_by_a_record(&db_path, wallet, &abandoned).map_err(read)?;
        core.spent_utxos = (core.records.iter())
            .flat_map(|r| paid_by(r, &spent))
            .collect();
    }
    Ok(core)
}

/// Stores the [`repairs`] of the closed `wallet`; returns how many records are
/// back in their block. What does not read is logged, and the next load tries
/// again. An error means that the store does not write: it may keep the repairs
/// for later, and the wallet must not load without them.
pub(crate) fn put_back(
    persister: &SqlitePersister,
    appdb: &AppDb,
    data_dir: &Path,
    wallet: WalletId,
) -> Result<usize, EngineError> {
    let unwritten = |e| storage("payments put back into their block", e);
    let core = match repairs(persister, appdb, data_dir, wallet) {
        Ok(core) => core,
        Err(error) => {
            tracing::error!(%wallet, %error, "payments stored without their block could not be read");
            return Ok(0);
        }
    };
    let back = core.records.len();
    if back == 0 {
        return Ok(0);
    }
    let changes = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    let mut stored = persister.store(wallet.0, changes.clone());
    for _ in 0..RETRIES {
        if !stored.as_ref().is_err_and(|e| e.is_transient()) {
            break;
        }
        stored = persister.store(wallet.0, changes.clone());
    }
    stored.map_err(unwritten)?;
    tracing::warn!(%wallet, records = back, "payments stored without their block are back in it");
    Ok(back)
}

/// Whether the wallet needs `record` to name its block: it pays the wallet, or is
/// an asset lock, which [`NetworkSession::recall`] looks up. The spends of any other
/// payment say which block it is in
/// ([`crate::history::WalletHistory::spent_in_blocks`]), but not where `spends` lack a
/// coin of the wallet; where another spent one, the payment is in none. Without `spends`,
/// which did not read, such a payment waits for a later start.
fn needs_its_block(
    record: &TransactionRecord,
    spends: Option<&BTreeMap<OutPoint, BlockSpend>>,
) -> bool {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    let pays = |role| matches!(role, OutputRole::Received | OutputRole::Change);
    matches!(
        record.transaction.special_transaction_payload,
        Some(TransactionPayload::AssetLockPayloadType(_))
    ) || (record.output_details.iter()).any(|o| pays(o.role))
        || spends.is_some_and(|spends| {
            let by: Vec<Option<Txid>> = (record.input_details.iter())
                .filter_map(|own| record.transaction.input.get(own.index as usize))
                .map(|input| (spends.get(&input.previous_output)).map(|s| s.spender_txid))
                .collect();
            by.contains(&None) && by.iter().flatten().all(|txid| *txid == record.txid)
        })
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
    /// may send it again: key-wallet has its stored record, if that is still in
    /// its block. An error leaves the lock for a later resume.
    pub(crate) async fn recall(
        &self,
        wallet: &platform_wallet::PlatformWallet,
        txid: Txid,
    ) -> Result<(), EngineError> {
        // One out of a block can be the copy the load made of the lock's row.
        let known = |info: &platform_wallet::PlatformWalletInfo| {
            (info.core_wallet.accounts.all_accounts().iter())
                .filter_map(|a| a.transactions().get(&txid))
                .any(|r| !matches!(r.context, TransactionContext::Mempool))
        };
        let id = WalletId(wallet.wallet_id());
        loop {
            // The resume itself finds a wallet that is closed by now.
            match (wallet.wallet_manager().read().await).get_wallet_info(&id.0) {
                Some(info) if !known(info) => {}
                _ => return Ok(()),
            }
            let truncations = self.hub.truncations();
            let Some((mut record, (height, hash))) = self.record_in_its_block(id, txid).await?
            else {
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
            let (loaded, there) = self.hub.history.read_wallet(&id, |h| {
                let there = h.txs.get(&txid).and_then(|e| block_of(&e.context));
                (h.loaded, there.is_some_and(|b| b.1 == hash))
            });
            if !loaded {
                return Err(EngineError::Internal("the history is not loaded".into()));
            }
            if known(info) || !there || height > info.core_wallet.last_processed_height() {
                return Ok(());
            }
            let mut accounts = info.core_wallet.accounts.all_accounts_mut();
            for account in &mut accounts {
                account.transactions_mut().remove(&txid);
            }
            // Any account's record makes the payment a known one.
            let own = (accounts.iter())
                .position(|a| a.managed_account_type().to_account_type() == record.account_type);
            let Some(account) = accounts.get_mut(own.unwrap_or(0)) else {
                return Err(EngineError::Internal("a wallet without an account".into()));
            };
            record.account_type = account.managed_account_type().to_account_type();
            account.transactions_mut().insert(txid, record);
            // Without this a fork that is noticed late is not found to have taken it.
            (self.hub.history).with_wallet(id, |h| h.session_held.insert(txid));
            return Ok(());
        }
    }

    /// The stored record of `txid`, if it is in a block the saved chain holds,
    /// or, where that is not known, one no fork is marked to have replaced.
    async fn record_in_its_block(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Result<Option<(TransactionRecord, Block)>, EngineError> {
        // One a fork took out of its block for a time is back in it.
        self.settle_fork_marks(wallet).await;
        let live = self.live()?;
        let (persister, appdb) = (live.persister.clone(), live.appdb.clone());
        let (record, forked) = tokio::task::spawn_blocking(move || {
            let record = (persister.get_core_tx_record(wallet.0, &txid))
                .map_err(|e| storage("the record of a resumed lock", e))?;
            Ok::<_, EngineError>((record, crate::fork_marks::load(&appdb, wallet)?))
        })
        .await??;
        let Some((record, block)) = record.and_then(|r| block_of(&r.context).map(|b| (r, b)))
        else {
            return Ok(None);
        };
        let there = match self.hub.header_hash(block.0).await {
            Some(hash) => hash == block.1,
            None => !replaced(&forked, &txid, Some(block.1)),
        };
        Ok(there.then_some((record, block)))
    }
}

fn block_of(context: &TransactionContext) -> Option<Block> {
    context.block_info().map(|b| (b.height(), b.block_hash()))
}

#[cfg(test)]
mod tests {
    use key_wallet::account::{AccountType, StandardAccountType};
    use key_wallet::managed_account::transaction_record::{InputDetail, TransactionDirection};
    use key_wallet::transaction_checking::TransactionType;

    use super::*;

    fn coin(n: u8) -> OutPoint {
        OutPoint::new(Txid::from_byte_array([n; 32]), 0)
    }

    /// A payment of the wallet's `coins`, without change.
    fn payment(coins: [u8; 2]) -> TransactionRecord {
        let address = dashcore::Address::p2pkh(
            &dashcore::PublicKey::from_slice(&[2; 33]).unwrap(),
            dashcore::Network::Regtest,
        );
        let input = coins.map(|n| dashcore::TxIn {
            previous_output: coin(n),
            ..Default::default()
        });
        let own = [0, 1].map(|index| InputDetail {
            index,
            value: 5,
            address: address.clone(),
        });
        TransactionRecord::new(
            dashcore::Transaction {
                version: 2,
                lock_time: 0,
                input: input.into(),
                output: Vec::new(),
                special_transaction_payload: None,
            },
            AccountType::Standard {
                index: key_wallet::ChildIndex::ZERO,
                standard_account_type: StandardAccountType::BIP44Account,
            },
            TransactionContext::Mempool,
            TransactionType::Standard,
            TransactionDirection::Outgoing,
            own.into(),
            Vec::new(),
            -10,
        )
    }

    /// Of payments beside each other, each is judged by its own coins: the first two
    /// overlap, the last two are alike.
    #[test]
    fn a_payment_needs_its_block_whatever_the_others_beside_it_do() {
        let all = [[1, 2], [2, 3], [4, 5], [6, 7]].map(payment);
        let needs = |spent: &[(u8, usize)]| {
            let spends = (spent.iter()).map(|(n, by)| {
                let spend = BlockSpend {
                    outpoint: coin(*n),
                    height: 9,
                    block_hash: BlockHash::from_byte_array([9; 32]),
                    spender_txid: all[*by].txid,
                };
                (coin(*n), spend)
            });
            let spends = spends.collect();
            all.each_ref().map(|r| needs_its_block(r, Some(&spends)))
        };
        assert_eq!(needs(&[(1, 0)]), [true; 4], "nothing against any");
        assert_eq!(needs(&[(2, 0)]), [true, false, true, true]);
        assert_eq!(needs(&[(2, 1)]), [false, true, true, true]);
        assert_eq!(needs(&[(1, 0), (2, 0)]), [false, false, true, true]);
        assert_eq!(needs(&[(4, 2), (5, 2)]), [true, true, false, true]);
        assert_eq!(needs(&[(6, 3), (7, 3)]), [true, true, true, false]);
        assert!(!(all.iter()).any(|r| needs_its_block(r, None)), "unread");
    }
}
