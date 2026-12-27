//! What a wallet's store holds of blocks the network has replaced, as an
//! earlier session proved it against synced headers: kept in the wallet's
//! settings (app.sqlite) until the wallet is loaded the next time, which takes
//! it back. A running wallet is never touched for it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;

use dashcore::{BlockHash, Txid};
use dw_appdb::AppDb;
use platform_wallet_storage::SqlitePersister;
use serde::{Deserialize, Serialize};

use crate::chain_gaps::SavedHeaders;
use crate::coins::appdb_job;
use crate::events::SessionHub;
use crate::fork_marks::ForkMarker;
use crate::replay_record::ReplayRecords;
use crate::scanned_block::{Block, OnChain, REPLACED_AT_MOST, ScannedBlock, back_to, on_chain};
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

pub(crate) const KEY: &str = "off_chain";
const VERSION: u32 = 1;

/// What is known of a wallet's blocks, one setting of the wallet.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Note {
    /// The blocks the network replaced, until a load takes the wallet back.
    pub replaced: Vec<Entry>,
    /// Those it was taken back for: each does so once, whatever becomes of the
    /// marks of the records in it.
    pub done: BTreeSet<Block>,
    /// A block up to which all the store holds has been compared, with a header
    /// for each block. While it is on the chain, and so is the block the wallet
    /// was scanned to, only what is above it is looked at.
    pub compared: Option<Block>,
    /// The records it was taken back for, until its scan has passed them
    /// ([`NetworkSession::awaiting_their_scan`]).
    pub awaited: BTreeSet<Txid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Thing {
    /// The block the wallet was scanned to; it is scanned again from `from`.
    Scanned { from: u32 },
    /// The store has a record or a spent coin in the block.
    Held,
}

/// A block the store has something of, and what the chain had there instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub thing: Thing,
    pub height: u32,
    pub stored: BlockHash,
    pub chain: BlockHash,
}

impl Entry {
    /// Whether it still stands before a load, against the headers stored on the
    /// device. Those can be older than the entry, which looks as if the chain had
    /// switched back: only the block it names says that it does.
    pub(crate) fn stands(&self, header: Option<BlockHash>) -> bool {
        header == Some(self.chain)
    }

    /// Whether synced headers have its block back.
    pub(crate) fn is_back(&self, header: Option<BlockHash>) -> bool {
        header == Some(self.stored)
    }

    /// Where the wallet is scanned from again for this entry: a payment can be in
    /// a lower block now.
    pub(crate) fn from(&self) -> u32 {
        match self.thing {
            Thing::Scanned { from } => from,
            Thing::Held => self.height.saturating_sub(REPLACED_AT_MOST),
        }
    }

    pub(crate) fn block(&self) -> Block {
        Block {
            height: self.height,
            hash: self.stored,
        }
    }
}

impl Note {
    /// `None` when nothing is known: the setting goes.
    fn encode(&self) -> Option<String> {
        let value = || serde_json::to_string(&(VERSION, self)).expect("plain values encode");
        (*self != Self::default()).then(value)
    }

    /// `None` for a value this build cannot read.
    fn decode(value: &str) -> Option<Self> {
        let (version, note) = serde_json::from_str::<(u32, serde_json::Value)>(value).ok()?;
        (version == VERSION).then(|| serde_json::from_value(note).ok())?
    }

    fn read(db: &AppDb, wallet: WalletId) -> Result<Option<Self>, dw_appdb::AppDbError> {
        Ok(match db.setting(&wallet.to_string(), KEY)? {
            Some(value) => Self::decode(&value),
            None => Some(Self::default()),
        })
    }

    fn write(&self, db: &AppDb, wallet: WalletId) -> Result<(), dw_appdb::AppDbError> {
        db.set_setting_durable(&wallet.to_string(), KEY, self.encode().as_deref())
    }
}

/// The blocks a wallet's store names, and how far it was scanned.
#[derive(Debug, Default)]
struct Named {
    blocks: BTreeSet<(u32, BlockHash)>,
    /// `None` before its height is stored for the first time.
    scanned: Option<u32>,
    birth: u32,
}

/// The blocks `wallet`'s records and spent coins are in, as `wallet.sqlite`
/// holds them (read-only) `above` a height, but those of records that `left_out`
/// names.
fn named(
    db_path: &Path,
    wallet: WalletId,
    above: u32,
    left_out: impl Fn(&Txid, &BlockHash) -> bool,
) -> Result<Named, rusqlite::Error> {
    let (scanned, birth) = crate::store::stored_heights(db_path, &wallet.0)?;
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let block = |height: i64, hash: &[u8]| {
        let hash = BlockHash::from_slice(hash).ok()?;
        let named = hash != BlockHash::all_zeros();
        named.then_some((u32::try_from(height).ok()?, hash))
    };
    let mut blocks = BTreeSet::new();
    let mut records = conn.prepare(
        "SELECT height, block_hash, txid FROM core_transactions \
         WHERE wallet_id = ?1 AND height > ?2 AND block_hash IS NOT NULL",
    )?;
    let mut rows = records.query(rusqlite::params![&wallet.0[..], above])?;
    while let Some(row) = rows.next()? {
        let (hash, txid): (Vec<u8>, Vec<u8>) = (row.get(1)?, row.get(2)?);
        let (Some(block), Ok(txid)) = (block(row.get(0)?, &hash), Txid::from_slice(&txid)) else {
            continue;
        };
        if !left_out(&txid, &block.1) {
            blocks.insert(block);
        }
    }
    let mut spends = conn.prepare(
        "SELECT height, block_hash FROM core_block_spends WHERE wallet_id = ?1 AND height > ?2",
    )?;
    let mut rows = spends.query(rusqlite::params![&wallet.0[..], above])?;
    while let Some(row) = rows.next()? {
        let hash: Vec<u8> = row.get(1)?;
        blocks.extend(block(row.get(0)?, &hash));
    }
    Ok(Named {
        blocks,
        scanned,
        birth: birth.unwrap_or(0),
    })
}

/// What `named` has of blocks the chain replaced, with the `headers` it has at
/// their heights. No header proves nothing.
fn replaced(named: &Named, headers: &BTreeMap<u32, BlockHash>) -> Vec<Entry> {
    let entry = |&(height, stored): &(u32, BlockHash)| {
        let chain = *headers.get(&height)?;
        (chain != stored).then_some(Entry {
            thing: Thing::Held,
            height,
            stored,
            chain,
        })
    };
    named.blocks.iter().filter_map(entry).collect()
}

/// `old` once the headers are synced: what is back on the chain goes, and what
/// is not names the block that is there now. Then what was `found`.
fn renewed(old: Vec<Entry>, headers: &BTreeMap<u32, BlockHash>, found: Vec<Entry>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = (old.into_iter())
        .filter(|e| !e.is_back(headers.get(&e.height).copied()))
        .map(|e| Entry {
            chain: headers.get(&e.height).copied().unwrap_or(e.chain),
            ..e
        })
        .collect();
    for entry in found {
        let kind = |e: &Entry| (e.block(), std::mem::discriminant(&e.thing));
        match entries.iter_mut().find(|e| kind(e) == kind(&entry)) {
            Some(known) if known.from() <= entry.from() => {}
            Some(known) => known.thing = entry.thing,
            None => entries.push(entry),
        }
    }
    entries
}

/// What a wallet is loaded from, while it is not loaded.
pub(crate) struct Closed<'a> {
    pub appdb: &'a Arc<AppDb>,
    pub persister: &'a Arc<SqlitePersister>,
    pub replay: &'a ReplayRecords,
    pub forks: &'a ForkMarker,
    pub data_dir: &'a Path,
    /// The running sync, once its headers are synced: dash-spv saves them later
    /// than it has them. `None`: those saved on the device count.
    pub synced: Option<&'a SessionHub>,
}

/// What [`way_back`] reads.
struct Known {
    /// `None` for one this build cannot read.
    note: Option<Note>,
    scanned_block: Option<ScannedBlock>,
    stored: u32,
    birth: u32,
    headers: SavedHeaders,
}

/// Where a wallet is scanned from again, and the entries that hold: `None` when
/// its store fits the headers saved on the device. `later`: it was closed until
/// now.
fn way_back(known: &Known, later: bool) -> Option<(u32, Vec<Entry>)> {
    let recent = |height: u32| height.max(known.stored.saturating_sub(REPLACED_AT_MOST));
    let holds: Vec<Entry> = (known.note.iter().flat_map(|n| &n.replaced))
        .filter(|e| e.stands(known.headers.hashes.get(&e.height).copied()))
        .cloned()
        .collect();
    let mut from: Vec<u32> = holds.iter().map(Entry::from).collect();
    if known.note.is_none() {
        from.push(recent(0));
    }
    // The store can be above the saved headers.
    from.extend(
        known
            .headers
            .last
            .filter(|last| *last < known.stored)
            .map(recent),
    );
    let scanned = known.scanned_block.map(|s| s.block);
    let noted = |b: &Block| (known.note.iter().flat_map(|n| &n.replaced)).any(|e| e.block() == *b);
    from.extend(
        (scanned.filter(|b| later && b.height < known.stored && !noted(b)))
            .map(|b| recent(b.height)),
    );
    let from = (from.into_iter().min()?).max(known.birth.saturating_sub(1));
    // No block of the wallet's is below its birth.
    (from < known.stored || !holds.is_empty()).then(|| (from.min(known.stored), holds))
}

impl Closed<'_> {
    /// [`Self::take_back`]; a wallet that can't be is loaded as it is: the note
    /// stays for the next load, and a coin whose spend went keeps its spent mark.
    pub(crate) async fn take_back_or_log(&self, wallet: WalletId, later: bool) {
        if let Err(error) = self.take_back(wallet, later).await {
            tracing::error!(%wallet, %error, "blocks the network replaced could not be taken out of the wallet: the next load tries again");
        }
    }

    /// Before `wallet` is loaded: has it scanned again from where the network
    /// replaced blocks its store knows, and takes its records out of them, as a
    /// fork and a restart leave a wallet. Cut short, it is done again at the next
    /// load.
    async fn take_back(&self, wallet: WalletId, later: bool) -> Result<(), EngineError> {
        let settings = move |db: &AppDb| {
            let scanned = db.setting(&wallet.to_string(), crate::scanned_block::KEY)?;
            Ok::<_, dw_appdb::AppDbError>((Note::read(db, wallet)?, scanned))
        };
        let (mut note, scanned_block) = appdb_job(Arc::clone(self.appdb), settings).await?;
        let heights: BTreeSet<u32> = (note.iter().flat_map(|n| &n.replaced))
            .map(|e| e.height)
            .collect();
        let synced = match self.synced {
            Some(hub) => {
                let hashes = hub.header_hashes(heights.clone()).await;
                Some(SavedHeaders {
                    last: None,
                    hashes: hashes.into_iter().collect(),
                })
            }
            None => None,
        };
        let before = note.clone();
        let wallet_db = self.data_dir.join(crate::session::WALLET_DB_FILE);
        let (dir, path) = (self.data_dir.to_path_buf(), wallet_db.clone());
        let known = tokio::task::spawn_blocking(move || {
            let (stored, birth) = crate::store::stored_heights(&path, &wallet.0)
                .map_err(|e| EngineError::Storage(format!("the stored checkpoint: {e}")))?;
            // Nothing is left in a block whose payments were mined again.
            if let Some(note) = &mut note {
                (note.replaced)
                    .retain(|e| e.thing != Thing::Held || holds_any(&path, wallet, e.block()));
            }
            let birth = birth.unwrap_or(0);
            let headers = synced.unwrap_or_else(|| {
                crate::chain_gaps::saved_headers(&dir, &heights).unwrap_or_else(|error| {
                    tracing::warn!(%wallet, %error, "the saved headers do not read: nothing is known of its blocks");
                    SavedHeaders::default()
                })
            });
            Ok::<_, EngineError>(Known {
                headers,
                scanned_block: scanned_block.as_deref().and_then(ScannedBlock::decode),
                stored: stored.unwrap_or(birth.saturating_sub(1)),
                birth,
                note,
            })
        })
        .await??;
        let Some((from, holds)) = way_back(&known, later) else {
            if known.note.is_none() || known.note != before {
                let note = known.note.unwrap_or_default();
                appdb_job(Arc::clone(self.appdb), move |db| note.write(db, wallet)).await?;
            }
            return Ok(());
        };
        // A scan that starts no higher covers it, and keeps its place.
        let covered = (self.replay.get(wallet).await?).is_some_and(|r| r.reached <= from);
        if covered && holds.is_empty() && known.note.is_some() {
            return Ok(());
        }
        tracing::warn!(%wallet, from, stored = known.stored, blocks = holds.len(), "the wallet is scanned again from below blocks the network replaced or may have");
        let (records, locked) = {
            let (persister, holds) = (Arc::clone(self.persister), holds.clone());
            let dir = self.data_dir.to_path_buf();
            tokio::task::spawn_blocking(move || {
                // First, and on disk: cut short here the note is still there, and
                // a coin keeps its spent mark.
                let chain = holds.iter().map(|e| (e.height, Some(e.chain))).collect();
                (persister.delete_block_spends_off_chain(&wallet.0, &chain))
                    .map_err(|e| EngineError::Storage(format!("the coins spent there: {e}")))?;
                crate::replay_record::sync_wallet_store(&wallet_db)?;
                let read = |e| EngineError::Storage(format!("the records of replaced blocks: {e}"));
                crate::chain_files::cut(&dir, "off_chain.back")?;
                let records = records_in(&wallet_db, wallet, &holds).map_err(read)?;
                let txids = records.iter().map(|r| r.0);
                let (_, locks) =
                    crate::history_ops::txids_with_outputs_and_locks(&wallet_db, wallet, txids)
                        .map_err(read)?;
                Ok::<_, EngineError>((records, locks.verified))
            })
            .await??
        };
        // One that does not read starts over: what it named is found again by
        // comparing everything.
        let mut note = known.note.unwrap_or_default();
        note.replaced.retain(|e| !holds.contains(e));
        let held = holds.iter().filter(|e| e.thing == Thing::Held);
        note.done.extend(held.map(Entry::block));
        note.awaited.extend(records.iter().map(|r| r.0));
        let mut more = crate::fork_marks::writes(&records, &locked);
        more.push((KEY.into(), note.encode()));
        let scanned = known.scanned_block.map(|s| s.block);
        if holds.iter().any(|e| Some(e.block()) == scanned) {
            more.push((crate::scanned_block::KEY.into(), None));
        }
        (self.replay)
            .go_back(wallet, from, known.stored, more)
            .await?;
        (self.forks).note_marked(wallet.0, records.iter().map(|r| r.0));
        Ok(())
    }
}

/// Whether the store has a record or a spent coin of `wallet` in `block`; one
/// that does not read may.
fn holds_any(db_path: &Path, wallet: WalletId, block: Block) -> bool {
    let read = || {
        let conn = rusqlite::Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let hash: &[u8] = block.hash.as_ref();
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM core_transactions \
                            WHERE wallet_id = ?1 AND height = ?2 AND block_hash = ?3) \
                 OR EXISTS (SELECT 1 FROM core_block_spends \
                            WHERE wallet_id = ?1 AND height = ?2 AND block_hash = ?3)",
            rusqlite::params![&wallet.0[..], i64::from(block.height), hash],
            |row| row.get::<_, bool>(0),
        )
    };
    read().unwrap_or(true)
}

/// `wallet`'s stored records in the blocks of `entries`, with those blocks.
fn records_in(
    db_path: &Path,
    wallet: WalletId,
    entries: &[Entry],
) -> Result<Vec<(Txid, BlockHash)>, rusqlite::Error> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut stmt = conn.prepare(
        "SELECT txid FROM core_transactions \
         WHERE wallet_id = ?1 AND height = ?2 AND block_hash = ?3",
    )?;
    let mut records = Vec::new();
    for block in entries.iter().map(Entry::block).collect::<BTreeSet<_>>() {
        let hash: &[u8] = block.hash.as_ref();
        let of = rusqlite::params![&wallet.0[..], i64::from(block.height), hash];
        let mut rows = stmt.query(of)?;
        while let Some(row) = rows.next()? {
            let txid: Vec<u8> = row.get(0)?;
            records.extend(Txid::from_slice(&txid).ok().map(|t| (t, block.hash)));
        }
    }
    Ok(records)
}

impl NetworkSession {
    /// Compares what each wallet's store holds in blocks, and the block it was
    /// scanned to, with the headers, which must be synced, and notes for the
    /// wallet's next load what the network replaced. Nothing else reads the
    /// note, and nothing about a wallet changes.
    pub(crate) async fn note_replaced_blocks(&self) {
        let Ok(live) = self.live() else { return };
        let _alone = self.scanned_blocks.lock().await;
        let closed = live.store.unloaded();
        for id in (live.manager.list_wallet_ids_blocking().into_iter()).chain(closed) {
            let wallet = WalletId(id);
            if let Err(error) = self.note_replaced_blocks_held(wallet).await {
                tracing::warn!(%wallet, %error, "its blocks are not compared with the chain");
            }
        }
    }

    /// [`Self::note_replaced_blocks`] of one wallet.
    pub(crate) async fn note_replaced_blocks_of(
        &self,
        wallet: WalletId,
    ) -> Result<(), EngineError> {
        let _alone = self.scanned_blocks.lock().await;
        self.note_replaced_blocks_held(wallet).await.map(drop)
    }

    /// Returns whether another block can take the place of the one the wallet was
    /// scanned to: it is on the chain, or noted, or a scan covers it. The caller
    /// holds [`Self::scanned_blocks`].
    pub(crate) async fn note_replaced_blocks_held(
        &self,
        wallet: WalletId,
    ) -> Result<bool, EngineError> {
        let live = self.live()?;
        let last = self.scanned_block(wallet).await?;
        let path = self.data_dir().join(crate::session::WALLET_DB_FILE);
        let read = move |db: &AppDb| {
            Ok::<_, dw_appdb::AppDbError>((
                Note::read(db, wallet)?,
                crate::fork_marks::load(db, wallet)?,
                crate::tx_actions::abandoned_txids(db, wallet)?,
            ))
        };
        let (old, marks, abandoned) = appdb_job(Arc::clone(&live.appdb), read).await?;
        // The next load starts one over that does not read.
        let Some(old) = old else {
            return Ok(false);
        };
        // Read before the rest: all below it is of its chain.
        let tip = self.hub.tracker().tip_height();
        let up_to = match tip {
            Some(height) => {
                let hash = self.hub.header_hash(height).await;
                hash.map(|hash| Block { height, hash })
            }
            None => None,
        };
        let on_the_chain = async |block: Block| {
            on_chain(block, self.hub.header_hash(block.height).await) == OnChain::Yes
        };
        let above = match (old.compared, &last) {
            (Some(_), Some(last)) if !on_the_chain(last.block).await => 0,
            (Some(compared), _) if on_the_chain(compared).await => compared.height,
            _ => 0,
        };
        // A wallet's history, once it is read, lists its own records: a contact's,
        // which an older version stored, is not one.
        let own = (self.hub.history).read_wallet(&wallet, |h| {
            (h.loaded && !h.load_incomplete && !live.store.is_unloaded(&wallet.0))
                .then(|| h.txs.keys().copied().collect::<HashSet<_>>())
        });
        let left_out = move |txid: &Txid, block: &BlockHash| {
            abandoned.contains(txid)
                || own.as_ref().is_some_and(|own| !own.contains(txid))
                || (marks.get(txid)).is_some_and(|mark| mark.block == Some(*block))
        };
        let mut named = tokio::task::spawn_blocking(move || named(&path, wallet, above, left_out))
            .await?
            .map_err(|e| EngineError::Storage(format!("the blocks of its records: {e}")))?;
        let heights = (named.blocks.iter().map(|b| b.0))
            .chain(old.replaced.iter().map(|e| e.height))
            .chain(old.done.iter().map(|b| b.height))
            .chain(last.iter().map(|p| p.block.height))
            .chain(last.iter().filter_map(|p| p.chain_lock).map(|l| l.height))
            .collect();
        let headers: BTreeMap<_, _> = self.hub.header_hashes(heights).await.into_iter().collect();
        let header = |block: Block| headers.get(&block.height).copied();
        let every_header = (named.blocks.iter()).all(|(height, _)| headers.contains_key(height));
        // One that is back on the chain can be replaced again.
        let back = |b: &Block| on_chain(*b, header(*b)) == OnChain::Yes;
        let done: BTreeSet<Block> = old.done.iter().filter(|b| !back(b)).copied().collect();
        (named.blocks).retain(|&(height, hash)| !done.contains(&Block { height, hash }));
        let mut found = replaced(&named, &headers);
        let mut replaceable = true;
        if let Some(last) = last
            && let Some(chain) = header(last.block)
            && chain != last.block.hash
        {
            let locked = (last.chain_lock).is_some_and(|l| on_chain(l, header(l)) == OnChain::Yes);
            let stored = named.scanned.unwrap_or(last.block.height);
            let from = back_to(&last, stored, locked, named.birth);
            // Only a scan that starts as low says what the scanned block does.
            replaceable = (live.replay.get(wallet).await?).is_some_and(|r| r.reached <= from);
            if !replaceable {
                found.push(Entry {
                    thing: Thing::Scanned { from },
                    height: last.block.height,
                    stored: last.block.hash,
                    chain,
                });
                replaceable = true;
            }
        } else if let Some(last) = last {
            replaceable = header(last.block).is_some();
        }
        let mut note = Note {
            replaced: renewed(old.replaced.clone(), &headers, found),
            done,
            ..old.clone()
        };
        // Not while anything is unknown, or of a chain that is gone meanwhile.
        if let Some(up_to) = up_to.filter(|_| every_header)
            && on_the_chain(up_to).await
        {
            note.compared = Some(up_to);
        }
        for e in note.replaced.iter().filter(|e| !old.replaced.contains(e)) {
            tracing::warn!(%wallet, height = e.height, thing = ?e.thing, "the wallet knows a block the network replaced: restart the app to put it right");
        }
        if note != old {
            appdb_job(Arc::clone(&live.appdb), move |db| note.write(db, wallet)).await?;
        }
        Ok(replaceable)
    }

    /// The records `wallet` was taken back for whose blocks are being scanned
    /// again: they may be in one, so nothing abandons or sends them until then.
    pub(crate) async fn awaiting_their_scan(
        &self,
        wallet: WalletId,
    ) -> Result<BTreeSet<Txid>, EngineError> {
        let live = self.live()?;
        let out = (self.hub.history).read_wallet(&wallet, |h| {
            h.fork_replaced.keys().copied().collect::<BTreeSet<_>>()
        });
        let cancelled = (live.replay.get(wallet).await?).is_some_and(|record| record.cancelled);
        if out.is_empty() || cancelled {
            return Ok(BTreeSet::new());
        }
        let note = appdb_job(Arc::clone(&live.appdb), move |db| Note::read(db, wallet)).await?;
        let awaited = note.unwrap_or_default().awaited;
        Ok(awaited.intersection(&out).copied().collect())
    }

    /// `wallet` is scanned to the tip: no payment of its waits for that any more.
    /// The caller holds [`Self::scanned_blocks`].
    pub(crate) async fn await_no_scan(&self, wallet: WalletId) -> Result<(), EngineError> {
        let appdb = Arc::clone(&self.live()?.appdb);
        appdb_job(appdb, move |db| {
            match Note::read(db, wallet)?.filter(|note| !note.awaited.is_empty()) {
                Some(note) => Note {
                    awaited: BTreeSet::new(),
                    ..note
                }
                .write(db, wallet),
                None => Ok(()),
            }
        })
        .await
    }

    /// Tests: the blocks noted of `wallet`.
    #[cfg(test)]
    pub(crate) async fn replaced_blocks(
        &self,
        wallet: WalletId,
    ) -> Result<Vec<Entry>, EngineError> {
        let appdb = Arc::clone(&self.live()?.appdb);
        let note = appdb_job(appdb, move |db| Note::read(db, wallet)).await?;
        Ok(note.unwrap_or_default().replaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(byte: u8) -> BlockHash {
        BlockHash::from_byte_array([byte; 32])
    }

    fn entry(thing: Thing) -> Entry {
        Entry {
            thing,
            height: 295,
            stored: hash(1),
            chain: hash(2),
        }
    }

    fn things() -> [Thing; 2] {
        [Thing::Scanned { from: 195 }, Thing::Held]
    }

    fn block(height: u32) -> Block {
        Block {
            height,
            hash: hash(1),
        }
    }

    #[test]
    fn a_note_reads_back_and_a_value_of_another_version_does_not() {
        let note = Note {
            replaced: things().map(entry).to_vec(),
            done: BTreeSet::from([block(7)]),
            compared: Some(block(9)),
            awaited: BTreeSet::from([Txid::from_byte_array([3; 32])]),
        };
        let value = note.encode().unwrap();
        assert_eq!(Note::decode(&value), Some(note));
        assert_eq!(Note::default().encode(), None);
        let other = value.replacen("[1,", "[2,", 1);
        assert_ne!(other, value);
        for value in ["", "{}", "[1,{}]", &other] {
            assert_eq!(Note::decode(value), None, "{value}");
        }
    }

    #[test]
    fn only_the_block_an_entry_names_shows_that_it_stands_or_is_back() {
        for thing in things() {
            let entry = entry(thing);
            let says = |header| (entry.stands(header), entry.is_back(header));
            assert_eq!(says(Some(hash(2))), (true, false));
            assert_eq!(says(Some(hash(1))), (false, true));
            assert_eq!(says(Some(hash(9))), (false, false));
            assert_eq!(says(None), (false, false));
        }
    }

    #[test]
    fn a_payment_is_scanned_for_from_as_far_below_as_a_replaced_block_reaches() {
        assert_eq!(things().map(|t| entry(t).from()), [195, 195]);
    }

    #[test]
    fn a_block_is_replaced_only_where_the_chain_has_another() {
        let named = Named {
            blocks: BTreeSet::from([(290, hash(1)), (295, hash(1)), (300, hash(1))]),
            ..Default::default()
        };
        let headers = BTreeMap::from([(290, hash(1)), (295, hash(2))]);
        assert_eq!(replaced(&named, &headers), [entry(Thing::Held)]);
    }

    #[test]
    fn a_note_follows_the_chain_entry_by_entry() {
        let (scanned, held) = (entry(Thing::Scanned { from: 195 }), entry(Thing::Held));
        let lower = Entry {
            height: 290,
            ..held.clone()
        };
        let old = vec![lower.clone(), scanned.clone()];
        // The higher one is back on the chain, the lower one is not.
        let headers = BTreeMap::from([(290, hash(2)), (295, hash(1))]);
        let left = renewed(old.clone(), &headers, vec![]);
        assert_eq!(left, std::slice::from_ref(&lower));
        // A third block took its place, and nothing is known of the other.
        let headers = BTreeMap::from([(290, hash(9))]);
        let third = Entry {
            chain: hash(9),
            ..lower.clone()
        };
        let now = renewed(old.clone(), &headers, vec![held.clone(), third.clone()]);
        assert_eq!(now, [third, scanned.clone(), held]);
        // One entry of a kind for a block, from the lowest it was found with.
        let from = |from| vec![entry(Thing::Scanned { from })];
        for (found, kept) in [(190, 190), (195, 195), (200, 195)] {
            let now = renewed(vec![scanned.clone()], &headers, from(found));
            assert_eq!(now, from(kept), "{found}");
        }
    }

    fn known(last: Option<u32>) -> Known {
        Known {
            note: Some(Note::default()),
            scanned_block: None,
            stored: 300,
            birth: 0,
            headers: SavedHeaders {
                last,
                ..Default::default()
            },
        }
    }

    fn scanned_from(known: &Known, later: bool) -> Option<u32> {
        way_back(known, later).map(|(from, _)| from)
    }

    /// Without a saved header, after a reset or on a new device, nothing is
    /// known, and nothing goes back.
    #[test]
    fn a_wallet_above_the_last_saved_header_goes_back_to_it_and_without_one_stays() {
        for (last, from) in [
            (None, None),
            (Some(300), None),
            (Some(305), None),
            (Some(295), Some(295)),
            (Some(120), Some(200)),
        ] {
            assert_eq!(scanned_from(&known(last), false), from, "{last:?}");
        }
    }

    #[test]
    fn a_wallet_goes_back_no_further_than_its_birth_and_not_at_all_from_there() {
        for (birth, from) in [(297, Some(296)), (301, None), (302, None)] {
            let young = Known {
                birth,
                ..known(Some(295))
            };
            assert_eq!(scanned_from(&young, false), from, "{birth}");
        }
    }

    #[test]
    fn only_a_wallet_closed_until_now_goes_back_to_the_block_it_was_scanned_to() {
        let behind = |height| Known {
            scanned_block: Some(ScannedBlock {
                block: Block {
                    height,
                    hash: hash(1),
                },
                chain_lock: None,
            }),
            ..known(Some(300))
        };
        assert_eq!(scanned_from(&behind(290), true), Some(290));
        assert_eq!(scanned_from(&behind(150), true), Some(200));
        assert_eq!(scanned_from(&behind(300), true), None);
        assert_eq!(scanned_from(&behind(310), true), None);
        assert_eq!(scanned_from(&behind(290), false), None);
    }

    #[test]
    fn a_note_that_does_not_read_takes_a_wallet_back_over_its_last_blocks() {
        let unread = Known {
            note: None,
            ..known(Some(300))
        };
        assert_eq!(scanned_from(&unread, false), Some(200));
    }

    #[test]
    fn only_the_entries_the_saved_headers_show_take_a_wallet_back() {
        let lower = Entry {
            height: 250,
            ..entry(Thing::Held)
        };
        let upper = entry(Thing::Scanned { from: 195 });
        let with = |hashes: &[(u32, BlockHash)]| Known {
            note: Some(Note {
                replaced: vec![lower.clone(), upper.clone()],
                ..Default::default()
            }),
            headers: SavedHeaders {
                last: Some(300),
                hashes: hashes.iter().copied().collect(),
            },
            ..known(None)
        };
        // The saved headers end between them, or are older than the note.
        let (from, holds) = way_back(&with(&[(250, hash(2))]), false).unwrap();
        assert_eq!((from, holds), (150, vec![lower.clone()]));
        assert!(way_back(&with(&[(250, hash(1)), (295, hash(1))]), false).is_none());
        let both = with(&[(250, hash(2)), (295, hash(2))]);
        assert_eq!(way_back(&both, false).unwrap().1.len(), 2);
    }
}
