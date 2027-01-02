//! Records a fork replaced the block of (#1219). key-wallet drops in memory
//! the records a reorg's truncation takes above its height, but the wallet
//! store (platform-wallet-storage, dashpay/platform#5380) keeps them with
//! the replaced block: after a restart a payment the new chain does not
//! hold loaded as mined, and its change counted and could be offered.
//!
//! The engine's store therefore marks, in app.sqlite and before it commits
//! a batch carrying a truncation, every stored record mined above the fork
//! with the block it names, and the records the batch itself carries above
//! it (a fold may hold blocks from both sides of the fork). A batch without
//! a truncation that stores a marked record in a block again clears its
//! mark once committed. At a load, a record still in its marked block
//! loads out of a block, InstantSend-locked if the session of the fork knew
//! a lock of it, and its outputs, with those of what is built on them, are
//! withheld (`crate::withhold`) until a block holds it again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, Weak};

use dashcore::{BlockHash, Txid};
use dw_appdb::AppDb;
use platform_wallet::changeset::{BlockSpend, PlatformWalletChangeSet};

use crate::WalletId;

/// Settings key prefix (wallet scope) of a record a fork replaced the block
/// of; the value is that block's hash, followed by [`LOCKED`] when the
/// session knew an InstantSend lock of the record.
pub(crate) const FORK_MARK_PREFIX: &str = "fork_replaced:";
const LOCKED: &str = " locked";

/// A record's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ForkMark {
    /// The block the fork replaced; `None` when the value does not read,
    /// which any block matches.
    pub block: Option<BlockHash>,
    /// The session of the fork knew an InstantSend lock of the record. An
    /// unreadable value says nothing of one: the lock that is stored decides.
    pub locked: bool,
}

impl ForkMark {
    fn read(value: Option<&str>) -> Self {
        let (hash, locked) = match value {
            Some(v) => match v.strip_suffix(LOCKED) {
                Some(hash) => (hash, true),
                None => (v, false),
            },
            None => ("", false),
        };
        match BlockHash::from_str(hash) {
            Ok(hash) => Self {
                block: Some(hash),
                locked,
            },
            Err(_) => Self {
                block: None,
                locked: false,
            },
        }
    }

    fn value(block: &BlockHash, locked: bool) -> String {
        match locked {
            true => format!("{block}{LOCKED}"),
            false => block.to_string(),
        }
    }
}

/// A wallet's marks, by record.
pub(crate) type ForkMarks = BTreeMap<Txid, ForkMark>;

/// Whether a record in `block` (`None`: out of a block) is still where the
/// fork its mark `replaced` names left it.
pub(crate) fn still_replaced(replaced: Option<BlockHash>, block: Option<BlockHash>) -> bool {
    match (replaced, block) {
        (_, None) | (None, Some(_)) => true,
        (Some(r), Some(b)) => r == b,
    }
}

/// What stands for the marks when they do not read: every record in a
/// block above the wallet's ChainLock, as possibly replaced and locked,
/// until the header chain holds its block
/// (`NetworkSession::settle_fork_marks`).
pub(crate) fn unread_marks<'a>(
    txs: &'a HashMap<Txid, crate::history::TxEntry>,
    chainlock: Option<u32>,
) -> impl Iterator<Item = (Txid, ForkMark)> + 'a {
    txs.iter().filter_map(move |(t, e)| {
        let block = e.context.block_info()?;
        let above = chainlock.is_none_or(|cl| block.height() > cl);
        let chain_locked = matches!(
            e.context,
            key_wallet::transaction_checking::TransactionContext::InChainLockedBlock(_)
        );
        (above && !chain_locked).then_some((
            *t,
            ForkMark {
                block: Some(block.block_hash()),
                locked: true,
            },
        ))
    })
}

/// The marks of `wallet`.
pub(crate) fn load(appdb: &AppDb, wallet: WalletId) -> Result<ForkMarks, dw_appdb::AppDbError> {
    let rows = appdb.settings_with_prefix_lossy(&wallet.to_string(), FORK_MARK_PREFIX)?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, value)| {
            let txid = Txid::from_str(key.strip_prefix(FORK_MARK_PREFIX)?).ok()?;
            Some((txid, ForkMark::read(value.as_deref())))
        })
        .collect())
}

/// The mark of the record `txid` of `wallet`.
pub(crate) fn mark_of(
    appdb: &AppDb,
    wallet: WalletId,
    txid: Txid,
) -> dw_appdb::Result<Option<ForkMark>> {
    let kept = appdb.setting_kept(&wallet.to_string(), &key(&txid))?;
    Ok(kept.map(|value| ForkMark::read(value.as_deref())))
}

/// The settings that mark each of `records`, a record and the block the network
/// replaced, `locked` those with a verified InstantSend lock. What is noted of the network's
/// answer ends with them (`abandoned_payment::answers_over`).
pub(crate) fn writes(
    records: &[(Txid, BlockHash)],
    locked: &HashSet<Txid>,
) -> Vec<(String, Option<String>)> {
    (records.iter())
        .map(|(txid, block)| {
            let value = ForkMark::value(block, locked.contains(txid));
            (key(txid), Some(value))
        })
        .collect()
}

/// The transactions that spent coins of `wallet` in blocks above `height` that are
/// `replaced`, each with its block, as wallet.sqlite has them (read-only). One that pays
/// the wallet nothing has no record in its block where that was read after a start.
pub(crate) fn spenders(
    db_path: &Path,
    wallet: &[u8; 32],
    height: u32,
    replaced: impl Fn(u32, &BlockHash) -> bool,
) -> Result<BTreeMap<Txid, BlockHash>, rusqlite::Error> {
    let conn = read_only(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT spender_txid, height, block_hash FROM core_block_spends \
         WHERE wallet_id = ?1 AND height > ?2",
    )?;
    let mut rows = stmt.query(rusqlite::params![&wallet[..], i64::from(height)])?;
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let (txid, height, hash): (Vec<u8>, u32, Vec<u8>) = (row.get(0)?, row.get(1)?, row.get(2)?);
        if let (Ok(txid), Ok(hash)) = (Txid::from_slice(&txid), BlockHash::from_slice(&hash))
            && replaced(height, &hash)
        {
            out.insert(txid, hash);
        }
    }
    Ok(out)
}

fn key(txid: &Txid) -> String {
    format!("{FORK_MARK_PREFIX}{txid}")
}

/// Held while marks are written or cleared, so that one is not cleared for another's sake.
#[derive(Default)]
struct Marked {
    /// Each wallet's marked txids, read once per session.
    of: HashMap<[u8; 32], HashSet<Txid>>,
    /// How often this session wrote a mark of each record.
    written: HashMap<[u8; 32], HashMap<Txid, u64>>,
}

impl Marked {
    fn note(&mut self, wallet: [u8; 32], txids: impl Iterator<Item = Txid>) {
        let written = self.written.entry(wallet).or_default();
        let mut set = self.of.get_mut(&wallet);
        for txid in txids {
            *written.entry(txid).or_default() += 1;
            if let Some(set) = &mut set {
                set.insert(txid);
            }
        }
    }

    /// Those of `txids` with no mark written since `seen`.
    fn unchanged(&self, wallet: [u8; 32], txids: &[Txid], seen: &Seen) -> Vec<Txid> {
        let written = self.written.get(&wallet);
        let same = |t: &&Txid| written.and_then(|w| w.get(*t)) == seen.0.get(*t);
        txids.iter().filter(same).copied().collect()
    }
}

/// The marks of a wallet as they were at a moment ([`ForkMarker::seen`]): one written since
/// is not cleared. Of one session, which every clear ends with.
#[derive(Debug, Default, Clone)]
pub(crate) struct Seen(HashMap<Txid, u64>);

/// What the engine's store needs to keep the marks: wallet.sqlite, read
/// for the records above a fork, and app.sqlite, which holds the marks.
pub(crate) struct ForkMarker {
    db_path: PathBuf,
    appdb: Weak<AppDb>,
    /// The session's hub, whose history knows the records' locks.
    hub: Weak<crate::events::SessionHub>,
    marked: Mutex<Marked>,
    pub(crate) followed: crate::off_chain::Followed,
    /// Tests: the next batch with marks to write stops once they are
    /// written, before it is committed, as a crash there would.
    #[cfg(test)]
    pub(crate) stop_after_marks: std::sync::atomic::AtomicBool,
}

impl ForkMarker {
    pub(crate) fn new(
        db_path: PathBuf,
        appdb: Weak<AppDb>,
        hub: Weak<crate::events::SessionHub>,
    ) -> Self {
        Self {
            db_path,
            appdb,
            hub,
            marked: Mutex::default(),
            followed: Default::default(),
            #[cfg(test)]
            stop_after_marks: Default::default(),
        }
    }

    /// Once a batch of `wallet` is committed: `fork` when it carries a
    /// truncation, else the `height` it stores
    /// ([`crate::off_chain::Followed`]). `highest`: what this session has stored
    /// of it, this batch included.
    pub(crate) fn follow(
        &self,
        wallet: [u8; 32],
        fork: Option<u32>,
        height: Option<u32>,
        highest: Option<u32>,
    ) {
        let wallet = WalletId(wallet);
        let done = match (fork, height) {
            (Some(fork), _) => {
                match crate::store::stored_heights(&self.db_path, &wallet.0) {
                    Ok((stored, _)) => {
                        let old_chain = stored.max(highest).unwrap_or(0);
                        self.followed.cut(wallet, fork, old_chain);
                    }
                    Err(error) => {
                        tracing::warn!(%wallet, %error, "how far it was scanned does not read: what is noted of replaced blocks stays");
                        self.followed.forget(wallet);
                    }
                }
                return;
            }
            (None, Some(height)) => self.appdb().and_then(|appdb| {
                (self.followed.stored(&appdb, &self.db_path, wallet, height))
                    .map_err(|e| e.to_string())
            }),
            (None, None) => return,
        };
        match done {
            Ok(true) => {
                if let Some(hub) = self.hub.upgrade() {
                    hub.scan_moved.notify_one();
                }
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%wallet, %error, "what was noted of replaced blocks stays: the next start scans them again");
            }
        }
    }

    fn marked(&self) -> std::sync::MutexGuard<'_, Marked> {
        self.marked.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Marks of `txids` are being stored past [`Self::mark`].
    pub(crate) fn note_marked(&self, wallet: [u8; 32], txids: impl Iterator<Item = Txid>) {
        self.marked().note(wallet, txids);
    }

    /// The marks of `wallet` as they are now: taken before what a clear of them goes by is
    /// read.
    pub(crate) fn seen(&self, wallet: [u8; 32]) -> Seen {
        Seen(
            (self.marked().written.get(&wallet))
                .cloned()
                .unwrap_or_default(),
        )
    }

    /// Stores `marks` ([`writes`]) of the records `txids` of `wallet`.
    pub(crate) fn mark(
        &self,
        appdb: &AppDb,
        wallet: [u8; 32],
        marks: &[(String, Option<String>)],
        txids: impl Iterator<Item = Txid>,
    ) -> Result<(), dw_appdb::AppDbError> {
        let mut marked = self.marked();
        let marks: Vec<_> = (marks.iter())
            .map(|(key, value)| (key.as_str(), value.as_deref()))
            .collect();
        appdb.set_settings_durable(&WalletId(wallet).to_string(), &marks)?;
        marked.note(wallet, txids);
        Ok(())
    }

    /// Clears the marks of the records `stale` of `wallet` that are still as `seen`. Best
    /// effort: a mark left is dropped at a later load.
    pub(crate) fn clear(&self, appdb: &AppDb, wallet: [u8; 32], stale: &[Txid], seen: &Seen) {
        let mut marked = self.marked();
        let stale = marked.unchanged(wallet, stale, seen);
        if stale.is_empty() {
            return;
        }
        let keys: Vec<String> = stale.iter().map(key).collect();
        let writes: Vec<(&str, Option<&str>)> = keys.iter().map(|k| (k.as_str(), None)).collect();
        match appdb.set_settings_durable(&WalletId(wallet).to_string(), &writes) {
            Ok(()) => {
                if let Some(set) = marked.of.get_mut(&wallet) {
                    set.retain(|t| !stale.contains(t));
                }
            }
            Err(e) => {
                tracing::warn!(wallet = %WalletId(wallet), error = %e, "could not clear the marks of records a fork no longer replaces");
            }
        }
    }

    /// The session's, or none's once that is over.
    pub(crate) fn answers(&self) -> std::sync::Arc<crate::platform::abandoned_payment::Answers> {
        let hub = self.hub.upgrade();
        hub.map_or_else(Default::default, |hub| std::sync::Arc::clone(&hub.answers))
    }

    fn appdb(&self) -> Result<std::sync::Arc<AppDb>, String> {
        self.appdb
            .upgrade()
            .ok_or_else(|| "the app database is closed".to_owned())
    }

    /// Before `changeset` is committed: when it carries a truncation, marks
    /// the records above the fork the store holds, and those it carries.
    /// An error refuses the batch, so no truncation is stored unmarked.
    pub(crate) fn before_store(
        &self,
        wallet: [u8; 32],
        changeset: &PlatformWalletChangeSet,
    ) -> Result<(), String> {
        let Some(fork) = (changeset.core.as_ref()).and_then(|c| c.block_spends_truncated_above)
        else {
            return Ok(());
        };
        let mut marks = mined_above(&self.db_path, &wallet, fork)
            .map_err(|e| format!("reading the records above a fork: {e}"))?;
        marks.extend(
            carried(changeset)
                .filter(|(_, (height, _))| *height > fork)
                .map(|(txid, (_, hash))| (txid, hash)),
        );
        // A spend goes with its block, so one that is there is in it again. A record stays:
        // it was in that block since only where its mark went.
        let mut spent = spenders(&self.db_path, &wallet, fork, |_, _| true)
            .map_err(|e| format!("reading the coins spent above a fork: {e}"))?;
        spent.retain(|txid, _| !marks.contains_key(txid));
        let appdb = self.appdb()?;
        let over = (|| {
            let marked = load(&appdb, WalletId(wallet))?;
            let known =
                |t: &Txid, b: &BlockHash| marked.get(t).is_some_and(|m| m.block == Some(*b));
            let anew = marks.iter().filter(|(txid, block)| !known(txid, block));
            let anew = anew.chain(&spent).map(|(txid, block)| (*txid, *block));
            let (id, answers) = (WalletId(wallet), self.answers());
            crate::platform::abandoned_payment::answers_over(&appdb, &answers, id, anew, true)
        })()
        .map_err(|e| format!("reading what was answered above a fork: {e}"))?;
        if marks.is_empty() && over.is_empty() {
            return Ok(());
        }
        let txids: Vec<Txid> = marks.keys().copied().collect();
        let locked = match self.hub.upgrade() {
            Some(hub) => hub.history.locked_of(&WalletId(wallet), &txids),
            None => txids.iter().copied().collect(),
        };
        let records: Vec<_> = marks.iter().map(|(t, h)| (*t, *h)).collect();
        let mut writes = writes(&records, &locked);
        writes.extend(over);
        self.mark(&appdb, wallet, &writes, txids.into_iter())
            .map_err(|e| format!("storing the records a fork replaced: {e}"))?;
        tracing::warn!(wallet = %WalletId(wallet), fork, records = marks.len(), "marked the stored records a fork replaced the block of");
        #[cfg(test)]
        if (self.stop_after_marks).swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err("test: stopped once the marks were written".into());
        }
        Ok(())
    }

    /// Once a batch is committed: the wallet's coins its blocks spent, after those in
    /// blocks above `cut` went.
    pub(crate) fn note_block_spends(
        &self,
        wallet: [u8; 32],
        cut: Option<u32>,
        spends: &[BlockSpend],
    ) {
        if (cut.is_some() || !spends.is_empty())
            && let Some(hub) = self.hub.upgrade()
        {
            hub.note_block_spends(WalletId(wallet), cut, spends);
        }
    }

    /// Once a batch is committed: the records it stored in a block again
    /// ([`mined_again`]) lose their marks, as `seen` before it was. A failed clear leaves a
    /// mark, which a later load drops once the record's block differs from it.
    pub(crate) fn after_store(&self, wallet: [u8; 32], mined: Vec<Txid>, seen: &Seen) {
        if mined.is_empty() {
            return;
        }
        let Ok(appdb) = self.appdb() else {
            return;
        };
        let cleared: Vec<Txid> = {
            let mut marked = self.marked();
            let set = match marked.of.entry(wallet) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    match load(&appdb, WalletId(wallet)) {
                        Ok(marks) => e.insert(marks.into_keys().collect()),
                        Err(e) => {
                            tracing::warn!(wallet = %WalletId(wallet), error = %e, "could not read the records a fork replaced");
                            return;
                        }
                    }
                }
            };
            mined.into_iter().filter(|t| set.contains(t)).collect()
        };
        self.clear(&appdb, wallet, &cleared, seen);
    }
}

/// The records `changeset` stores in a block, which clear their marks once
/// it is committed; none for a batch carrying a truncation, whose blocks
/// may be the replaced branch's.
pub(crate) fn mined_again(changeset: &PlatformWalletChangeSet) -> Vec<Txid> {
    match (changeset.core.as_ref()).is_some_and(|c| c.block_spends_truncated_above.is_none()) {
        true => carried(changeset).map(|(t, _)| t).collect(),
        false => Vec::new(),
    }
}

/// The records `changeset` carries in a block, with its height and hash.
fn carried(
    changeset: &PlatformWalletChangeSet,
) -> impl Iterator<Item = (Txid, (u32, BlockHash))> + '_ {
    (changeset.core.iter())
        .flat_map(|c| c.records.iter().chain(&c.account_records))
        .filter_map(|r| {
            let block = r.context.block_info()?;
            Some((r.txid, (block.height(), block.block_hash())))
        })
}

fn read_only(db_path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// The records of `wallet` wallet.sqlite holds in a block above `height`,
/// with that block's hash (read-only).
fn mined_above(
    db_path: &Path,
    wallet: &[u8; 32],
    height: u32,
) -> Result<BTreeMap<Txid, BlockHash>, rusqlite::Error> {
    let conn = read_only(db_path)?;
    let mut stmt = conn.prepare(
        "SELECT txid, block_hash FROM core_transactions \
         WHERE wallet_id = ?1 AND height > ?2 AND block_hash IS NOT NULL",
    )?;
    let rows = stmt.query_map(rusqlite::params![&wallet[..], i64::from(height)], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (txid, hash) = row?;
        let (Ok(txid), Ok(hash)) = (Txid::from_slice(&txid), BlockHash::from_slice(&hash)) else {
            continue;
        };
        out.insert(txid, hash);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_reads_back_its_block_and_lock_and_an_unreadable_one_names_neither() {
        let block = BlockHash::from_byte_array([7; 32]);
        for locked in [false, true] {
            let value = ForkMark::value(&block, locked);
            assert_eq!(
                ForkMark::read(Some(&value)),
                ForkMark {
                    block: Some(block),
                    locked
                }
            );
        }
        for value in [
            None,
            Some(""),
            Some("not a hash"),
            Some("not a hash locked"),
        ] {
            assert_eq!(
                ForkMark::read(value),
                ForkMark {
                    block: None,
                    locked: false
                }
            );
        }
        assert!(still_replaced(None, Some(block)));
        assert!(still_replaced(Some(block), None));
        assert!(!still_replaced(
            Some(block),
            Some(BlockHash::from_byte_array([8; 32]))
        ));
    }
}
