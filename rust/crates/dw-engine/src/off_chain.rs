//! What a wallet's store holds of blocks the network has replaced, as an
//! earlier session proved it against synced headers: kept in the wallet's
//! settings of this installation (app.sqlite, in no backup) until the wallet is
//! loaded the next time, which takes it back. In a running wallet only its records
//! in such a block are out of it from then on ([`NetworkSession::take_out`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use dashcore::{BlockHash, Txid};
use dw_appdb::{AppDb, local_scope};
use platform_wallet_storage::SqlitePersister;
use serde::{Deserialize, Serialize};

use crate::chain_gaps::SavedHeaders;
use crate::coins::appdb_job;
use crate::events::SessionHub;
use crate::fork_marks::ForkMarker;
use crate::platform::abandoned_payment::answers_over;
use crate::replay_record::ReplayRecords;
use crate::scanned_block::{Block, OnChain, REPLACED_AT_MOST, ScannedBlock, back_to, on_chain};
use crate::session::NetworkSession;
use crate::tx_actions::as_settings;
use crate::{EngineError, WalletId};

pub(crate) const KEY: &str = "off_chain";
pub(crate) const VERSION: u32 = 1;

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
    /// was scanned to, only what is above it is looked at. An earlier version stored it as
    /// `compared`: all is looked at once more after it.
    #[serde(rename = "compared_all")]
    pub compared: Option<Block>,
    /// The records it was taken back for, until its scan has passed them
    /// ([`NetworkSession::awaiting_their_scan`]).
    pub awaited: BTreeSet<Txid>,
    /// A load began to take the wallet back, and may have deleted what it knew of
    /// the blocks: it is scanned again from here, whatever is left of them.
    pub started: Option<u32>,
    /// The height the wallet stood at when somebody closed it: what the network
    /// replaced since then is unknown, so its next load looks back from there
    /// ([`way_back`]), and it gets no scanned block before.
    pub closed: Option<u32>,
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
    /// The block was on dash-spv's own chain while the wallet was open, so dash-spv
    /// took the wallet back before another header showed: only then does a scan
    /// without a load settle the entry. A later replacement can have begun above
    /// one it did not take the wallet back for.
    pub followed: bool,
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
        Ok(match db.setting(&local_scope(&wallet.to_string()), KEY)? {
            Some(value) => Self::decode(&value),
            None => Some(Self::default()),
        })
    }

    fn write(&self, db: &AppDb, wallet: WalletId) -> Result<(), dw_appdb::AppDbError> {
        let scope = local_scope(&wallet.to_string());
        db.set_setting_durable(&scope, KEY, self.encode().as_deref())
    }

    /// Once a load has stored all it owes the wallet, or owes it nothing.
    fn loaded(self) -> Self {
        Self {
            started: None,
            closed: None,
            ..self
        }
    }

    /// The wallet is closed at `height`, or was at a lower one and is still owed the
    /// look back from there.
    fn closed_at(self, height: u32) -> Self {
        Self {
            closed: Some(self.closed.map_or(height, |before| before.min(height))),
            ..self
        }
    }
}

/// The height `wallet` is stored at; without one nothing is known to be lower than
/// where its load finds it.
fn stored_height(wallet_db: &Path, wallet: WalletId) -> u32 {
    let heights = crate::store::stored_heights(wallet_db, &wallet.0);
    heights.ok().and_then(|h| h.0).unwrap_or(u32::MAX)
}

/// Stores that `wallet` was closed until now ([`Note::closed`]), before a session
/// runs.
pub(crate) fn mark_closed(
    db: &AppDb,
    wallet_db: &Path,
    wallet: WalletId,
) -> Result<(), dw_appdb::AppDbError> {
    match Note::read(db, wallet)? {
        Some(note) => (note.closed_at(stored_height(wallet_db, wallet))).write(db, wallet),
        None => Ok(()),
    }
}

/// The forks an open wallet followed in this session. dash-spv takes it back to
/// the fork itself, and it is scanned from there: once that is stored above any
/// height of the old chain, nothing is left to do for a block it was taken back for
/// ([`Entry::followed`]). Until then what is noted stays, for a session that ends
/// before.
#[derive(Default)]
pub(crate) struct Followed(Mutex<HashMap<WalletId, Follow>>);

#[derive(Default)]
struct Follow {
    /// The lowest fork whose truncation is stored, until the wallet is stored
    /// above all that is noted.
    fork: Option<u32>,
    /// The highest the wallet can have been on a chain that was replaced: a store
    /// up to there does not say of which chain it is.
    old_chain: u32,
    /// How often something noted went: a comparison that began before does not
    /// put it back.
    settled: u64,
    /// The last block the wallet was scanned to that was on dash-spv's chain while
    /// it was open, and the height of the highest one.
    on_chain: Option<(Block, u32)>,
    /// The wallet is open with what it knows of a replaced block, as taking it back
    /// for that could not be stored: it sends nothing until a load has stored it or
    /// knows that it owes nothing.
    not_taken_back: bool,
}

impl Followed {
    fn lock(&self) -> MutexGuard<'_, HashMap<WalletId, Follow>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The store has the truncation of `wallet` at `fork`, which was at most at
    /// `old_chain`. A second fork before the first is done counts from the lower
    /// one: up to a higher one the wallet was scanned before it.
    pub(crate) fn cut(&self, wallet: WalletId, fork: u32, old_chain: u32) {
        let mut followed = self.lock();
        let known = followed.entry(wallet).or_default();
        known.fork = Some(known.fork.map_or(fork, |known| known.min(fork)));
        known.old_chain = known.old_chain.max(old_chain);
    }

    /// Whether `wallet` could not be taken back for a replaced block it knows, from
    /// its last load on ([`Follow::not_taken_back`]).
    pub(crate) fn set_not_taken_back(&self, wallet: WalletId, known: bool) {
        self.lock().entry(wallet).or_default().not_taken_back = known;
    }

    pub(crate) fn not_taken_back(&self, wallet: WalletId) -> bool {
        (self.lock().get(&wallet)).is_some_and(|known| known.not_taken_back)
    }

    /// Nothing is known of `wallet`'s store any more: it was closed or removed, or
    /// something of it is not stored.
    pub(crate) fn forget(&self, wallet: WalletId) {
        if let Some(known) = self.lock().get_mut(&wallet) {
            (known.fork, known.on_chain) = (None, None);
        }
    }

    /// `wallet` is open or about to be, and `block`, which it was scanned to, is on
    /// dash-spv's chain.
    pub(crate) fn saw_on_chain(&self, wallet: WalletId, block: Block) {
        let mut followed = self.lock();
        let known = &mut followed.entry(wallet).or_default().on_chain;
        let highest = known.map_or(0, |(_, highest)| highest);
        *known = Some((block, highest.max(block.height)));
    }

    /// The height up to which `wallet`'s blocks were on dash-spv's chain while it was
    /// open, if `last` was.
    fn on_chain_up_to(&self, wallet: WalletId, last: Block) -> Option<u32> {
        let (block, highest) = self.lock().get(&wallet)?.on_chain?;
        (block == last).then_some(highest)
    }

    /// Tests: the fork `wallet` is still scanned from.
    #[cfg(test)]
    pub(crate) fn fork(&self, wallet: WalletId) -> Option<u32> {
        self.lock().get(&wallet).and_then(|known| known.fork)
    }

    fn settled(&self, wallet: WalletId) -> u64 {
        self.lock().get(&wallet).map_or(0, |known| known.settled)
    }

    /// The store has `wallet` at `height`, in a batch after the truncation. Above
    /// the old chain, what is noted of blocks between the fork and there goes, and
    /// the block it was scanned to with it. Returns whether any did.
    pub(crate) fn stored(
        &self,
        db: &AppDb,
        wallet_db: &Path,
        wallet: WalletId,
        height: u32,
    ) -> Result<bool, EngineError> {
        let mut followed = self.lock();
        let Some(known) = followed.get_mut(&wallet) else {
            return Ok(false);
        };
        let Some(fork) = known.fork.filter(|_| height > known.old_chain) else {
            return Ok(false);
        };
        let scope = local_scope(&wallet.to_string());
        let last = db.setting(&scope, crate::scanned_block::KEY)?;
        let last = (last.as_deref().and_then(ScannedBlock::decode)).map(|last| last.block);
        let Some(mut note) = Note::read(db, wallet)? else {
            known.fork = None;
            return Ok(false);
        };
        let passed = |at: u32| at > fork && at <= height;
        let noted = note.replaced.len();
        note.replaced.retain(|e| !(e.followed && passed(e.height)));
        // Another block can be all that tells of a replacement dash-spv did not follow.
        let seen = |last: Block| known.on_chain.is_some_and(|(block, _)| block == last);
        let last_goes = last.is_some_and(|last| passed(last.height) && seen(last));
        let goes = last_goes || note.replaced.len() < noted;
        if goes {
            // A power cut must not take the new blocks back once this is gone.
            crate::replay_record::sync_wallet_store(wallet_db)?;
            let value = note.encode();
            let mut writes = vec![(scope.as_str(), KEY, value.as_deref())];
            if last_goes {
                writes.push((scope.as_str(), crate::scanned_block::KEY, None));
            }
            db.set_scoped_settings_durable(&writes)?;
            known.settled += 1;
        }
        let above = |at: u32| at > height;
        if !last.is_some_and(|last| above(last.height))
            && !note.replaced.iter().any(|e| above(e.height))
        {
            known.fork = None;
        }
        Ok(goes)
    }

    /// Stores what `change` makes of `wallet`'s note, unless something noted went
    /// since `settled`. Returns whether it is stored.
    fn update(
        &self,
        db: &AppDb,
        wallet: WalletId,
        settled: Option<u64>,
        change: impl FnOnce(Note) -> Note,
    ) -> Result<bool, dw_appdb::AppDbError> {
        let mut followed = self.lock();
        let now = followed.entry(wallet).or_default().settled;
        if settled.is_some_and(|then| then != now) {
            return Ok(false);
        }
        if let Some(old) = Note::read(db, wallet)? {
            let new = change(old.clone());
            if new != old {
                new.write(db, wallet)?;
            }
        }
        Ok(true)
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
/// holds them (read-only) `above` a height, and those of the records `always` names at
/// any, but those of records that `left_out` names.
fn named(
    db_path: &Path,
    wallet: WalletId,
    above: u32,
    always: &HashSet<Txid>,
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
    let mut record = conn.prepare(
        "SELECT height, block_hash FROM core_transactions \
         WHERE wallet_id = ?1 AND txid = ?2 AND block_hash IS NOT NULL",
    )?;
    for txid in always {
        let id: &[u8] = txid.as_ref();
        let mut rows = record.query(rusqlite::params![&wallet.0[..], id])?;
        while let Some(row) = rows.next()? {
            let hash: Vec<u8> = row.get(1)?;
            blocks.extend(block(row.get(0)?, &hash).filter(|b| !left_out(txid, &b.1)));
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
fn replaced(
    named: &Named,
    headers: &BTreeMap<u32, BlockHash>,
    followed: impl Fn(u32) -> bool,
) -> Vec<Entry> {
    let entry = |&(height, stored): &(u32, BlockHash)| {
        let chain = *headers.get(&height)?;
        (chain != stored).then_some(Entry {
            thing: Thing::Held,
            height,
            stored,
            chain,
            followed: followed(height),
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
    add(&mut entries, found);
    entries
}

/// Adds what was `found`. One noted already can name a header that is gone by now.
fn add(entries: &mut Vec<Entry>, found: Vec<Entry>) {
    for entry in found {
        let kind = |e: &Entry| (e.block(), std::mem::discriminant(&e.thing));
        match entries.iter_mut().find(|e| kind(e) == kind(&entry)) {
            Some(known) => {
                known.chain = entry.chain;
                known.followed &= entry.followed;
                if entry.from() < known.from() {
                    known.thing = entry.thing;
                }
            }
            None => entries.push(entry),
        }
    }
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
    /// The headers are the running sync's, not those saved on the device.
    synced: bool,
}

impl Known {
    /// Whether each block noted, and the one the wallet was scanned to, is on the
    /// chain or among `taken_out`. Saved headers can be older than what was noted, so
    /// only synced ones say what is on the chain.
    fn settled(&self, taken_out: &[Entry]) -> bool {
        let Some(note) = &self.note else {
            return false;
        };
        (note.replaced.iter().map(Entry::block))
            .chain(self.scanned_block.map(|last| last.block))
            .all(|block| {
                (self.synced && self.headers.hashes.get(&block.height) == Some(&block.hash))
                    || taken_out.iter().any(|entry| entry.block() == block)
            })
    }
}

/// Where a wallet is scanned from again, and the entries that hold: `None` when
/// its store fits the headers saved on the device.
fn way_back(known: &Known) -> Option<(u32, Vec<Entry>)> {
    let closed_at = known.note.as_ref().and_then(|note| note.closed);
    let closed = closed_at.is_some();
    let lowest = closed_at.map_or(known.stored, |at| at.min(known.stored));
    let recent = |height: u32| height.max(lowest.saturating_sub(REPLACED_AT_MOST));
    let holds: Vec<Entry> = (known.note.iter().flat_map(|n| &n.replaced))
        .filter(|e| e.stands(known.headers.hashes.get(&e.height).copied()))
        .cloned()
        .collect();
    let mut from: Vec<u32> = holds.iter().map(Entry::from).collect();
    from.extend(known.note.iter().filter_map(|n| n.started));
    if known.note.is_none() {
        from.push(recent(0));
    }
    // Until it has one: a scan under way says nothing of the blocks it has read.
    if closed && known.scanned_block.is_none() {
        from.push(recent(0));
    }
    let scanned = known.scanned_block.map(|s| s.block);
    // The app ended before the last headers were saved. A stored block at the
    // wallet's height is compared once they are there again.
    let compared_later = !known.synced && scanned.is_some_and(|b| b.height >= known.stored);
    from.extend(
        (known.headers.last)
            .filter(|last| *last < known.stored && !compared_later)
            .map(recent),
    );
    let noted = |b: &Block| (known.note.iter().flat_map(|n| &n.replaced)).any(|e| e.block() == *b);
    from.extend(
        (scanned.filter(|b| closed && b.height < known.stored && !noted(b)))
            .map(|b| recent(b.height)),
    );
    let from = (from.into_iter().min()?).max(known.birth.saturating_sub(1));
    // No block of the wallet's is below its birth.
    (from < known.stored || !holds.is_empty()).then(|| (from.min(known.stored), holds))
}

impl Closed<'_> {
    /// [`Self::take_back`]; a wallet that can't be is loaded as it is: the note
    /// stays for the next load, and a coin whose spend went keeps its spent mark.
    /// Where it knows a replaced block, it sends nothing until then: a later load
    /// ends that only by taking it back, or once the headers say it owes nothing.
    pub(crate) async fn take_back_or_log(&self, wallet: WalletId) {
        let mut found = false;
        let taken = self.take_back(wallet, &mut found).await;
        let followed = &self.forks.followed;
        let held = followed.not_taken_back(wallet);
        let holds = match taken {
            Ok(settled) => held && !settled,
            Err(error) => {
                tracing::error!(%wallet, %error, found, "blocks the network replaced could not be taken out of the wallet: the next load tries again");
                held || found
            }
        };
        followed.set_not_taken_back(wallet, holds);
    }

    /// Before `wallet` is loaded: has it scanned again from where the network
    /// replaced blocks its store knows, and takes its records out of them, as a
    /// fork and a restart leave a wallet. Cut short, it is done again at the next
    /// load. `found`: the wallet knows a replaced block, or did when an earlier load
    /// began. Returns whether every block noted was taken out or is known to be on the
    /// chain ([`Known::settled`]).
    async fn take_back(&self, wallet: WalletId, found: &mut bool) -> Result<bool, EngineError> {
        let settings = move |db: &AppDb| {
            let scope = local_scope(&wallet.to_string());
            let scanned = db.setting(&scope, crate::scanned_block::KEY)?;
            let marks = crate::fork_marks::load(db, wallet)?;
            let abandoned = crate::tx_actions::abandoned_txids(db, wallet)?;
            let note = Note::read(db, wallet)?;
            Ok::<_, dw_appdb::AppDbError>((note, scanned, marks, abandoned))
        };
        let (mut note, scanned_block, marks, abandoned) =
            appdb_job(Arc::clone(self.appdb), settings).await?;
        let closed = note.as_ref().is_none_or(|note| note.closed.is_some());
        let began = note.as_ref().is_some_and(|note| note.started.is_some());
        *found = began || note.as_ref().is_some_and(|note| !note.replaced.is_empty());
        let record = self.replay.get(wallet).await?;
        let scanned_block = scanned_block.as_deref().and_then(ScannedBlock::decode);
        let heights: BTreeSet<u32> = (note.iter().flat_map(|n| &n.replaced))
            .map(|e| e.height)
            .chain(scanned_block.map(|last| last.block.height))
            .collect();
        let synced = match self.synced {
            Some(hub) => {
                let hashes = hub.header_hashes(heights.clone()).await;
                Some(SavedHeaders {
                    last: hub.tracker().tip_height(),
                    hashes: hashes.into_iter().collect(),
                    ..SavedHeaders::default()
                })
            }
            None => None,
        };
        let before = note.clone();
        let wallet_db = self.data_dir.join(crate::session::WALLET_DB_FILE);
        let (dir, path) = (self.data_dir.to_path_buf(), wallet_db.clone());
        let online = synced.is_some();
        let marked: HashMap<Txid, BlockHash> = (marks.iter())
            .filter_map(|(txid, mark)| Some((*txid, mark.block?)))
            .collect();
        let known = tokio::task::spawn_blocking(move || {
            let (stored, birth) = crate::store::stored_heights(&path, &wallet.0)
                .map_err(|e| EngineError::Storage(format!("the stored checkpoint: {e}")))?;
            // Nothing is left in a block whose payments were mined again.
            if let Some(note) = &mut note {
                (note.replaced)
                    .retain(|e| e.thing != Thing::Held || holds_any(&path, wallet, e.block()));
            }
            let birth = birth.unwrap_or(0);
            let stored = stored.unwrap_or(birth.saturating_sub(1));
            let saved = |heights: &BTreeSet<u32>| {
                crate::chain_gaps::saved_headers(&dir, heights).unwrap_or_else(|error| {
                    tracing::warn!(%wallet, %error, "the saved headers do not read: nothing is known of its blocks");
                    SavedHeaders::default()
                })
            };
            let mut headers = synced.unwrap_or_else(|| saved(&heights));
            // Compared here, as a session does: none may have while it was closed.
            if let Some(note) = note.as_mut().filter(|note| note.closed.is_some() && !online)
                && let Some(last) = scanned_block
                && let Some(&chain) = headers.hashes.get(&last.block.height)
                && chain != last.block.hash
            {
                let from = back_to(&last, stored, false, birth);
                let left_out = |txid: &Txid, block: &BlockHash| marked.get(txid) == Some(block);
                let mut named = named(&path, wallet, from, &abandoned, left_out)
                    .map_err(|e| EngineError::Storage(format!("the blocks of its records: {e}")))?;
                (named.blocks)
                    .retain(|&(height, hash)| !note.done.contains(&Block { height, hash }));
                let more = saved(&named.blocks.iter().map(|b| b.0).collect());
                headers.hashes.extend(more.hashes);
                let mut found = replaced(&named, &headers.hashes, |_| false);
                found.push(Entry {
                    thing: Thing::Scanned { from },
                    height: last.block.height,
                    stored: last.block.hash,
                    chain,
                    followed: false,
                });
                add(&mut note.replaced, found);
            }
            Ok::<_, EngineError>(Known {
                headers,
                synced: online,
                scanned_block,
                stored,
                birth,
                note,
            })
        })
        .await??;
        // Saved headers can be older than those of a session that runs.
        if let Some(last) = known.scanned_block.map(|last| last.block)
            && !closed
            && known.headers.hashes.get(&last.height) == Some(&last.hash)
        {
            self.forks.followed.saw_on_chain(wallet, last);
        }
        let way_back = way_back(&known);
        *found = began || (way_back.iter()).any(|(_, holds)| !holds.is_empty());
        let settled = known.settled(way_back.as_ref().map_or(&[], |(_, holds)| holds));
        let Some((from, holds)) = way_back else {
            // The wallet stands no higher than where that scan was to start.
            let note = known.note.clone().unwrap_or_default().loaded();
            if known.note.is_none() || before.as_ref() != Some(&note) {
                appdb_job(Arc::clone(self.appdb), move |db| note.write(db, wallet)).await?;
            }
            return Ok(settled);
        };
        // A scan that starts no higher covers it, and keeps its place.
        // Unless it could not end: the chain ends below the height it goes up to.
        let last = known.headers.last.filter(|_| known.synced);
        let ends_below = last.is_some_and(|last| last < known.stored);
        let covered = record
            .is_some_and(|r| r.reached <= from && !(ends_below && r.forked_from < known.stored));
        if let Some(note) = &known.note
            && covered
            && holds.is_empty()
        {
            if note.started.is_some() || note.closed.is_some() {
                let note = note.clone().loaded();
                appdb_job(Arc::clone(self.appdb), move |db| note.write(db, wallet)).await?;
            }
            return Ok(settled);
        }
        tracing::warn!(%wallet, from, stored = known.stored, blocks = holds.len(), "the wallet is scanned again from below blocks the network replaced or may have");
        // One that does not read starts over: what it named is found again by
        // comparing everything.
        let mut note = known.note.unwrap_or_default();
        // On disk before anything is deleted, and before a write that can fail.
        note.started = Some(from);
        let started = note.clone();
        appdb_job(Arc::clone(self.appdb), move |db| started.write(db, wallet)).await?;
        crate::chain_files::cut(self.data_dir, "off_chain.started")?;
        // Before those spends go: nothing else names a payment without a record there.
        let (path, chain) = (wallet_db.clone(), holds.clone());
        let spent = tokio::task::spawn_blocking(move || {
            let chain: HashMap<u32, BlockHash> =
                chain.iter().map(|e| (e.height, e.chain)).collect();
            crate::fork_marks::spenders(&path, &wallet.0, 0, |height, block| {
                chain.get(&height).is_some_and(|there| there != block)
            })
        })
        .await?
        .map_err(|e| EngineError::Storage(format!("what spent the coins there: {e}")))?;
        let answers = self.forks.answers();
        let over = move |db: &AppDb| {
            let over = answers_over(db, &answers, wallet, spent, false)?;
            db.set_settings_durable(&wallet.to_string(), &as_settings(&over))
        };
        appdb_job(Arc::clone(self.appdb), over).await?;
        let (records, mut locked) = {
            let (persister, holds) = (Arc::clone(self.persister), holds.clone());
            let dir = self.data_dir.to_path_buf();
            tokio::task::spawn_blocking(move || {
                // Cut short here, a coin keeps its spent mark and the note says
                // that the wallet is scanned again.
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
        // A lock an earlier session knew of stays known.
        locked.extend(marks.iter().filter(|(_, m)| m.locked).map(|(t, _)| *t));
        let mut note = note.loaded();
        note.replaced.retain(|e| !holds.contains(e));
        let held = holds.iter().filter(|e| e.thing == Thing::Held);
        note.done.extend(held.map(Entry::block));
        note.awaited.extend(records.iter().map(|r| r.0));
        let scope = wallet.to_string();
        let local = local_scope(&scope);
        let replaced = records.clone();
        let answers = self.forks.answers();
        let over = move |db: &AppDb| answers_over(db, &answers, wallet, replaced, false);
        let over = appdb_job(Arc::clone(self.appdb), over).await?;
        let mut more: Vec<_> = (crate::fork_marks::writes(&records, &locked).into_iter())
            .chain(over)
            .map(|(key, value)| (scope.clone(), key, value))
            .collect();
        more.push((local.clone(), KEY.into(), note.encode()));
        let scanned = known.scanned_block.map(|s| s.block);
        if holds.iter().any(|e| Some(e.block()) == scanned) {
            more.push((local, crate::scanned_block::KEY.into(), None));
        }
        // Before and after: the marks go with the rest of what is stored here.
        (self.forks).note_marked(wallet.0, records.iter().map(|r| r.0));
        (self.replay)
            .go_back(wallet, from, known.stored, more)
            .await?;
        (self.forks).note_marked(wallet.0, records.iter().map(|r| r.0));
        *found = false;
        crate::chain_files::cut(self.data_dir, "off_chain.stored")?;
        Ok(settled)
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
    /// Stores that `wallet` is closed, or about to be ([`Note::closed`]), and returns
    /// what was stored of that before. A note that does not read has it looked
    /// through as well.
    pub(crate) async fn mark_closed(&self, wallet: WalletId) -> Result<Option<u32>, EngineError> {
        let wallet_db = self.data_dir().join(crate::session::WALLET_DB_FILE);
        let height = tokio::task::spawn_blocking(move || stored_height(&wallet_db, wallet)).await?;
        (self.change_closed(wallet, move |note| note.closed_at(height))).await
    }

    /// Takes [`Self::mark_closed`] back: what was stored `before`.
    pub(crate) async fn unmark_closed(
        &self,
        wallet: WalletId,
        before: Option<u32>,
    ) -> Result<(), EngineError> {
        let change = move |note| Note {
            closed: before,
            ..note
        };
        self.change_closed(wallet, change).await.map(drop)
    }

    async fn change_closed(
        &self,
        wallet: WalletId,
        change: impl FnOnce(Note) -> Note + Send + 'static,
    ) -> Result<Option<u32>, EngineError> {
        let live = self.live()?;
        let store = Arc::clone(&live.store);
        appdb_job(Arc::clone(&live.appdb), move |db| {
            let mut before = None;
            (store.forks.followed).update(db, wallet, None, |note| {
                before = note.closed;
                change(note)
            })?;
            Ok::<_, dw_appdb::AppDbError>(before)
        })
        .await
    }

    /// Whether the look back a closed `wallet` is owed is still to come.
    pub(crate) async fn is_owed_a_look_back(&self, wallet: WalletId) -> Result<bool, EngineError> {
        let appdb = Arc::clone(&self.live()?.appdb);
        let note = appdb_job(appdb, move |db| Note::read(db, wallet)).await?;
        Ok(note.is_some_and(|note| note.closed.is_some()))
    }

    /// Compares what each wallet's store holds in blocks, and the block it was
    /// scanned to, with the headers, which must be synced, and notes for the
    /// wallet's next load what the network replaced ([`Self::take_out`] is all that
    /// changes before).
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
        loop {
            if let Some(replaceable) = self.compare_blocks(wallet).await? {
                return Ok(replaceable);
            }
        }
    }

    /// [`Self::note_replaced_blocks_held`], or `None` when the wallet's store
    /// followed a fork meanwhile: what was read is out of date.
    async fn compare_blocks(&self, wallet: WalletId) -> Result<Option<bool>, EngineError> {
        let live = self.live()?;
        let settled = live.store.forks.followed.settled(wallet);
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
            return Ok(Some(false));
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
        let (own, holds) = (self.hub.history).read_wallet(&wallet, |h| {
            let own = (h.loaded && !h.load_incomplete && !live.store.is_unloaded(&wallet.0))
                .then(|| h.txs.keys().copied().collect::<HashSet<_>>());
            let holds: HashSet<BlockHash> = (h.txs.values())
                .filter_map(|e| Some(e.context.block_info()?.block_hash()))
                .collect();
            (own, holds)
        });
        // One back in its block is no longer marked, whatever is still to be cleared.
        let marks: HashMap<Txid, _> = (self.hub.history).read_wallet(&wallet, |h| {
            let is_in = |t: &Txid| h.txs.get(t)?.context.block_info().map(|b| b.block_hash());
            (marks.into_iter())
                .filter(|(txid, mark)| mark.block.is_none() || is_in(txid) != mark.block)
                .collect()
        });
        let listed = own.is_some();
        let left_out = move |txid: &Txid, block: &BlockHash| {
            own.as_ref().is_some_and(|own| !own.contains(txid))
                || (marks.get(txid)).is_some_and(|mark| mark.block == Some(*block))
        };
        // These are compared at any height.
        let named = move || named(&path, wallet, above, &abandoned, left_out);
        let mut named = tokio::task::spawn_blocking(named)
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
        // One that is on the chain, or that the history has a payment in, is compared again.
        let back = |b: &Block| on_chain(*b, header(*b)) == OnChain::Yes || holds.contains(&b.hash);
        let done: BTreeSet<Block> = old.done.iter().filter(|b| !back(b)).copied().collect();
        let before = named.blocks.len();
        (named.blocks).retain(|&(height, hash)| !done.contains(&Block { height, hash }));
        // Only the history tells whether a payment is back in one of those.
        let all_looked_at = listed || named.blocks.len() == before;
        let open = !live.store.is_unloaded(&wallet.0);
        let seen = (last.filter(|_| open))
            .and_then(|last| live.store.forks.followed.on_chain_up_to(wallet, last.block));
        let followed = |height: u32| seen.is_some_and(|seen| height <= seen);
        let mut found = replaced(&named, &headers, followed);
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
                    followed: followed(last.block.height),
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
        if let Some(up_to) = up_to.filter(|_| every_header && all_looked_at)
            && on_the_chain(up_to).await
        {
            note.compared = Some(up_to);
        }
        for e in note.replaced.iter().filter(|e| !old.replaced.contains(e)) {
            tracing::warn!(%wallet, height = e.height, thing = ?e.thing, "the wallet knows a block the network replaced: restart the app to put it right");
        }
        #[cfg(test)]
        crate::coins::pause_at(&self.hub.pause_comparison).await;
        let mut held = note.replaced.clone();
        if note != old {
            let store = Arc::clone(&live.store);
            let write = move |db: &AppDb| {
                (store.forks.followed).update(db, wallet, Some(settled), |now| Note {
                    // It can be closed meanwhile.
                    closed: now.closed,
                    ..note
                })
            };
            if !appdb_job(Arc::clone(&live.appdb), write).await? {
                return Ok(None);
            }
        }
        held.retain(|e| e.thing == Thing::Held);
        if open && !held.is_empty() {
            self.take_out(wallet, held).await?;
        }
        // A payment is in its block while the headers have it.
        if open && (self.hub.history).read_wallet(&wallet, |h| !h.fork_demoted_blocks().is_empty())
        {
            self.hub.reread_balance(wallet);
        }
        Ok(Some(replaceable))
    }

    /// The open `wallet` has its records in the blocks of `entries` out of a block
    /// from now on, as its next load has them: the marks first, then Activity, then
    /// the claims on their coins. Of a payment without a record there only the answer ends.
    async fn take_out(&self, wallet: WalletId, entries: Vec<Entry>) -> Result<(), EngineError> {
        let live = self.live()?;
        let path = self.data_dir().join(crate::session::WALLET_DB_FILE);
        let read = move || {
            let records = records_in(&path, wallet, &entries)?;
            let txids = records.iter().map(|r| r.0);
            let (_, locks) =
                crate::history_ops::txids_with_outputs_and_locks(&path, wallet, txids)?;
            let mut spent = crate::fork_marks::spenders(&path, &wallet.0, 0, |height, block| {
                (entries.iter()).any(|e| e.height == height && e.stored == *block)
            })?;
            spent.retain(|txid, _| !records.iter().any(|(t, _)| t == txid));
            Ok::<_, rusqlite::Error>((records, locks.verified, spent))
        };
        let (mut records, mut locked, spent) = (tokio::task::spawn_blocking(read).await?)
            .map_err(|e| EngineError::Storage(format!("the records of replaced blocks: {e}")))?;
        let answers = Arc::clone(&self.hub.answers);
        let over = move |db: &AppDb| {
            let over = answers_over(db, &answers, wallet, spent, false)?;
            if !over.is_empty() {
                db.set_settings_durable(&wallet.to_string(), &as_settings(&over))?;
            }
            Ok::<_, dw_appdb::AppDbError>(!over.is_empty())
        };
        if appdb_job(Arc::clone(&live.appdb), over).await? {
            self.hub.pump.mark_history(wallet, None);
        }
        let history = &self.hub.history;
        history.read_wallet(&wallet, |h| {
            records.retain(|(txid, block)| h.stored_in(txid, block));
        });
        if records.is_empty() {
            return Ok(());
        }
        let txids: Vec<Txid> = records.iter().map(|r| r.0).collect();
        locked.extend(history.locked_of(&wallet, &txids));
        // A lock an earlier session knew of stays known.
        let known = move |db: &AppDb| crate::fork_marks::load(db, wallet);
        let known = appdb_job(Arc::clone(&live.appdb), known).await?;
        locked.extend(known.iter().filter(|(_, m)| m.locked).map(|(t, _)| *t));
        let mut marks = crate::fork_marks::writes(&records, &locked);
        let (forks, replaced) = (Arc::clone(&live.store.forks), records.clone());
        let answers = Arc::clone(&self.hub.answers);
        let write = move |db: &AppDb| {
            marks.extend(answers_over(db, &answers, wallet, replaced, false)?);
            forks.mark(db, wallet.0, &marks, txids.into_iter())
        };
        appdb_job(Arc::clone(&live.appdb), write).await?;
        let out = history.with_wallet(wallet, |h| h.take_out_stored(&records, &locked));
        self.hub.pump.mark_history(wallet, Some(&out));
        self.hub.claim_replaced(wallet, None);
        Ok(())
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
        let record = live.replay.get(wallet).await?;
        if out.is_empty() {
            return Ok(out);
        }
        // Scanned to the tip in this session, a record that is still there is for
        // the next start.
        let over = match record {
            Some(record) => record.cancelled || self.scanned_to_the_tip(wallet, record.target),
            None => self.scanned_to_the_tip(wallet, 0),
        };
        if over {
            return Ok(BTreeSet::new());
        }
        let note = appdb_job(Arc::clone(&live.appdb), move |db| Note::read(db, wallet)).await?;
        let awaited = note.unwrap_or_default().awaited;
        Ok(awaited.intersection(&out).copied().collect())
    }

    /// Whether the open `wallet` is scanned to the tip, and at least to `target`.
    pub(crate) fn scanned_to_the_tip(&self, wallet: WalletId, target: u32) -> bool {
        let (caught_up, to) = {
            let tracker = self.hub.tracker();
            (tracker.caught_up(), tracker.scanned_to().unwrap_or(0))
        };
        let state = self.hub.scan_state(&wallet);
        caught_up && state.is_some_and(|(loading, at)| !loading && at >= target.max(to))
    }

    /// `wallet` is scanned to the tip: no payment of its waits for that any more.
    /// The caller holds [`Self::scanned_blocks`].
    pub(crate) async fn await_no_scan(&self, wallet: WalletId) -> Result<(), EngineError> {
        let live = self.live()?;
        let store = Arc::clone(&live.store);
        appdb_job(Arc::clone(&live.appdb), move |db| {
            (store.forks.followed).update(db, wallet, None, |note| Note {
                awaited: BTreeSet::new(),
                ..note
            })
        })
        .await
        .map(drop)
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
            followed: true,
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
            started: Some(5),
            closed: Some(6),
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

    /// As it was stored before the mark was there.
    #[test]
    fn a_note_without_the_mark_is_not_closed_and_keeps_the_rest() {
        let note = Note {
            replaced: things().map(entry).to_vec(),
            done: BTreeSet::from([block(7)]),
            compared: Some(block(9)),
            awaited: BTreeSet::from([Txid::from_byte_array([3; 32])]),
            started: Some(5),
            closed: None,
        };
        let value = note.encode().unwrap();
        let older = value.replacen(",\"closed\":null", "", 1);
        assert_ne!(older, value);
        assert_eq!(Note::decode(&older), Some(note));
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
        let found = |followed| replaced(&named, &headers, move |_| followed);
        assert_eq!(found(true), [entry(Thing::Held)]);
        assert!(!found(false)[0].followed);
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
        // Once not followed it stays so, whichever was noted first.
        let not = |mut entries: Vec<Entry>| {
            entries[0].followed = false;
            entries
        };
        for (known, found) in [(from(195), not(from(195))), (not(from(195)), from(195))] {
            assert_eq!(renewed(known, &headers, found), not(from(195)));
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
            synced: false,
        }
    }

    fn scanned_from(mut known: Known, closed: bool) -> Option<u32> {
        if let Some(note) = &mut known.note {
            note.closed = closed.then_some(u32::MAX);
        }
        way_back(&known).map(|(from, _)| from)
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
            assert_eq!(scanned_from(known(last), false), from, "{last:?}");
        }
    }

    /// Its block is compared once the headers are there again; one below its height
    /// says too little. Synced headers that end lower are the chain.
    #[test]
    fn a_wallet_above_the_last_saved_header_stays_where_its_stored_block_is() {
        for (height, synced, from) in [
            (300, false, None),
            (299, false, Some(295)),
            (300, true, Some(295)),
        ] {
            let above = Known {
                scanned_block: Some(ScannedBlock {
                    block: Block {
                        height,
                        hash: hash(1),
                    },
                    chain_lock: None,
                }),
                synced,
                ..known(Some(295))
            };
            assert_eq!(scanned_from(above, false), from, "{height}, {synced}");
        }
    }

    #[test]
    fn a_wallet_goes_back_no_further_than_its_birth_and_not_at_all_from_there() {
        for (birth, from) in [(297, Some(296)), (301, None), (302, None)] {
            let young = Known {
                birth,
                ..known(Some(295))
            };
            assert_eq!(scanned_from(young, false), from, "{birth}");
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
        assert_eq!(scanned_from(behind(290), true), Some(290));
        assert_eq!(scanned_from(behind(150), true), Some(200));
        assert_eq!(scanned_from(behind(300), true), None);
        assert_eq!(scanned_from(behind(310), true), None);
        assert_eq!(scanned_from(behind(290), false), None);
    }

    #[test]
    fn only_a_wallet_closed_until_now_goes_back_without_a_scanned_block() {
        for (last, birth, closed, from) in [
            (Some(300), 0, true, Some(200)),
            (Some(300), 251, true, Some(250)),
            (Some(300), 0, false, None),
            (None, 0, true, Some(200)),
        ] {
            let until_now = Known {
                birth,
                ..known(last)
            };
            let says = scanned_from(until_now, closed);
            assert_eq!(says, from, "{last:?}, {birth}, {closed}");
        }
    }

    /// From where it was closed, however far it is now.
    #[test]
    fn a_wallet_that_was_closed_goes_back_from_the_height_it_was_closed_at() {
        for (closed, birth, from) in [
            (300, 0, 200),
            (310, 0, 200),
            (180, 0, 80),
            (180, 151, 150),
            (60, 0, 0),
        ] {
            let mut known = Known {
                birth,
                ..known(Some(300))
            };
            known.note = Some(Note::default().closed_at(closed));
            assert_eq!(way_back(&known), Some((from, vec![])), "{closed}, {birth}");
        }
        let note = Note::default().closed_at(180);
        assert_eq!(note.clone().closed_at(300), note, "the lower one stays");
        assert_eq!(note.closed_at(170), Note::default().closed_at(170));
    }

    /// Whatever became of the blocks it had begun for.
    #[test]
    fn a_wallet_that_was_being_taken_back_goes_back_as_far_again() {
        for replaced in [vec![], vec![entry(Thing::Held)]] {
            let begun = Known {
                note: Some(Note {
                    replaced,
                    started: Some(220),
                    ..Default::default()
                }),
                ..known(Some(300))
            };
            assert_eq!(way_back(&begun), Some((220, vec![])));
        }
    }

    #[test]
    fn a_note_that_does_not_read_takes_a_wallet_back_over_its_last_blocks() {
        let unread = Known {
            note: None,
            ..known(Some(300))
        };
        assert_eq!(scanned_from(unread, false), Some(200));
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
                ..SavedHeaders::default()
            },
            ..known(None)
        };
        // The saved headers end between them, or are older than the note.
        let (from, holds) = way_back(&with(&[(250, hash(2))])).unwrap();
        assert_eq!((from, holds), (150, vec![lower.clone()]));
        assert!(way_back(&with(&[(250, hash(1)), (295, hash(1))])).is_none());
        let both = with(&[(250, hash(2)), (295, hash(2))]);
        assert_eq!(way_back(&both).unwrap().1.len(), 2);
    }
}
