//! Coins that are free again. The open wallet takes them from its store, by what a start goes by
//! and once the store is as far as the wallet: when a payment that spent them can't go through
//! any more, for an abandon, and for a rescan.
//!
//! The wallet may have read blocks while it lacked a coin. Then the coin is held as an abandon's
//! is (`crate::rescan_hold`) during a replay, which takes it out if one of them spends it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashcore::{OutPoint, Txid};
use key_wallet::managed_account::transaction_record::TransactionRecord;
use key_wallet::transaction_checking::TransactionContext;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use key_wallet::{Utxo, Wallet};
use platform_wallet::PlatformWalletInfo;
use platform_wallet::changeset::PlatformWalletPersistence;
use platform_wallet_storage::SqlitePersister;
use rusqlite::OptionalExtension;

use crate::rescan_hold::RescanHold;
use crate::session::{Live, NetworkSession, WALLET_DB_FILE};
use crate::{EngineError, WalletId};

/// After how long the wallet is unlocked before more coins are taken in: it is locked for 50 ms
/// at a time at most.
const LOCKED_FOR: Duration = Duration::from_millis(25);

/// How many coins are taken in before the time is looked at again.
const AT_A_TIME: usize = 32;

/// After so many looks the log says that coins still wait.
const LOOKS: u32 = 10;

/// From which look on that can't tell Home names what it knows of them.
const SHOWN_FROM: u32 = 3;

/// Up to where a wallet had read all blocks when a coin became free: until then it watched who
/// spends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Watched {
    /// No block above this height was read then.
    pub to: u32,
    /// A replay starts above this one, if other blocks were read since.
    pub from: u32,
}

impl Watched {
    /// `read`: the height up to which the wallet had read every block.
    pub(crate) fn to(read: u32) -> Self {
        Self {
            to: read,
            from: read,
        }
    }

    /// The coin became free in the block at `height`.
    pub(crate) fn in_block(height: u32, read: u32) -> Self {
        let from = height.saturating_sub(1).min(read);
        Self {
            to: if from + 1 == height { height } else { from },
            from,
        }
    }

    fn lower(self, other: Self) -> Self {
        Self {
            to: self.to.min(other.to),
            from: self.from.min(other.from),
        }
    }
}

/// The coins of a wallet that are free again, until the wallet has them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Returned {
    pub coins: BTreeSet<OutPoint>,
    /// The payments the store drops before it has the coins unspent.
    pub dropped: BTreeSet<Txid>,
    /// Up to where the wallet watched each, where that is known.
    pub watched: BTreeMap<OutPoint, Watched>,
    /// Above this height a replay is due for coins that are held.
    pub again: Option<u32>,
    /// What the history knows of the coins' amounts.
    pub amounts: BTreeMap<OutPoint, u64>,
    looks: u32,
    told: bool,
}

impl Returned {
    pub(crate) fn of(
        coins: BTreeSet<OutPoint>,
        dropped: BTreeSet<Txid>,
        watched: Option<Watched>,
    ) -> Self {
        Self {
            watched: (watched.into_iter())
                .flat_map(|watched| coins.iter().map(move |coin| (*coin, watched)))
                .collect(),
            coins,
            dropped,
            ..Self::default()
        }
    }

    pub(crate) fn add(&mut self, more: Self) {
        for coin in &more.coins {
            let known = self.coins.contains(coin);
            match (self.watched.get(coin), more.watched.get(coin)) {
                (Some(before), Some(now)) => self.watched.insert(*coin, before.lower(*now)),
                (None, Some(now)) if !known => self.watched.insert(*coin, *now),
                _ => self.watched.remove(coin),
            };
        }
        self.coins.extend(more.coins);
        self.dropped.extend(more.dropped);
        self.amounts.extend(more.amounts);
        self.looks = 0;
        self.told = false;
    }

    /// The blocks above `height` are replaced: others are read there.
    pub(crate) fn replaced_above(&mut self, height: u32) {
        for watched in self.watched.values_mut() {
            *watched = watched.lower(Watched::to(height));
        }
    }

    /// The wallet has `coins`, or never will.
    pub(crate) fn settle(&mut self, coins: &BTreeSet<OutPoint>) {
        self.coins.retain(|coin| !coins.contains(coin));
        self.amounts.retain(|coin, _| !coins.contains(coin));
    }

    /// The amounts of the coins that the store does not tell of yet, once it is known that they
    /// take longer. Only of those that are free for sure: no block above `processed`, the height
    /// of the last one read, was read since.
    pub(crate) fn late(&self, processed: u32) -> BTreeMap<OutPoint, u64> {
        if self.looks < SHOWN_FROM {
            return BTreeMap::new();
        }
        let sure = |coin| {
            self.coins.contains(coin) && self.watched.get(coin).is_some_and(|w| processed <= w.to)
        };
        let late = self.amounts.iter().filter(|(coin, _)| sure(*coin));
        late.map(|(coin, amount)| (*coin, *amount)).collect()
    }

    /// Takes in what a look found. Whether the log should say that coins still wait.
    pub(crate) fn looked(&mut self, look: &Look) -> bool {
        self.settle(&look.settled);
        self.looks = match look.unread {
            true => self.looks.saturating_add(1).max(SHOWN_FROM),
            false => self.looks.saturating_add(1),
        };
        // A coin that something uses is not late.
        self.amounts.retain(|coin, _| !look.used.contains(coin));
        let waits = self.coins.iter().any(|coin| !look.used.contains(coin));
        let late = waits && !self.told && self.looks >= LOOKS;
        self.told |= late;
        late
    }
}

/// What one look at the store came to.
#[derive(Debug, Default)]
pub(crate) struct Look {
    /// The coins that wait no longer: the wallet has them, or the store has them as spent.
    settled: BTreeSet<OutPoint>,
    /// Those that something uses.
    used: BTreeSet<OutPoint>,
    /// The store could not be read.
    unread: bool,
}

/// What the store says of a wallet's coins.
#[derive(Debug, Default)]
struct Stored {
    /// The height of the last block that it has for the wallet, and its synced height.
    heights: (Option<u32>, Option<u32>),
    /// The dropped payments that it still has.
    dropped: BTreeSet<Txid>,
    /// The unspent ones, as a start has them.
    free: BTreeMap<OutPoint, Utxo>,
    /// Those it has as spent, or not at all.
    gone: BTreeSet<OutPoint>,
    /// Those of the rescanned blocks that the wallet lacks.
    found: BTreeSet<OutPoint>,
    /// How many of older blocks the wallet lacks.
    older: usize,
    /// How many of those the wallet has are spent here.
    spent: usize,
}

impl Stored {
    /// Whether it has all that a wallet at these heights has. It notes the first only for a
    /// block with something of the wallet.
    fn is_as_far(&self, (processed, synced): (u32, u32)) -> bool {
        self.heights.1 == Some(synced) && Some(processed) <= self.heights.0.max(self.heights.1)
    }
}

fn storage(e: impl std::fmt::Display) -> EngineError {
    EngineError::Storage(e.to_string())
}

/// The coins that are looked for in the store.
#[derive(Debug, Default)]
struct Wanted {
    coins: BTreeSet<OutPoint>,
    /// See [`Returned::dropped`].
    dropped: BTreeSet<Txid>,
    /// All coins that the blocks from this height made, but those the wallet has.
    from: Option<(u32, HashSet<OutPoint>)>,
}

fn read_stored(
    path: &Path,
    persister: &SqlitePersister,
    (wallet, network): (WalletId, dashcore::Network),
    wanted: &Wanted,
) -> Result<Stored, EngineError> {
    let mut conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(storage)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(storage)?;
    let tx = conn.transaction().map_err(storage)?;
    let mut stored = read_rows(&tx, wallet, network, wanted).map_err(storage)?;
    // Of a transaction in a block, or locked. A start has the others too; here they come with
    // their block.
    // In the order of their transactions: each is read once.
    let mut last: Option<(Txid, Option<TransactionRecord>)> = None;
    let mut free = BTreeMap::new();
    for (coin, mut utxo) in std::mem::take(&mut stored.free) {
        if last.as_ref().is_none_or(|(txid, _)| *txid != coin.txid) {
            let record = persister.get_core_tx_record(wallet.0, &coin.txid);
            last = Some((coin.txid, record.map_err(storage)?));
        }
        let Some((_, Some(record))) = &last else {
            continue;
        };
        let block = record.block_info();
        utxo.height = block.map_or(0, |b| b.height());
        utxo.is_coinbase = record.transaction.is_coin_base();
        utxo.is_confirmed = block.is_some();
        utxo.is_instantlocked = matches!(record.context, TransactionContext::InstantSend(_));
        if utxo.is_confirmed || utxo.is_instantlocked {
            free.insert(coin, utxo);
        }
    }
    stored.free = free;
    Ok(stored)
}

fn read_rows(
    tx: &rusqlite::Transaction<'_>,
    wallet: WalletId,
    network: dashcore::Network,
    wanted: &Wanted,
) -> rusqlite::Result<Stored> {
    let id = wallet.0.as_slice();
    let mut stored = Stored::default();
    let heights = tx.query_row(
        "SELECT last_processed_height, synced_height FROM core_sync_state WHERE wallet_id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    stored.heights = heights.optional()?.unwrap_or_default();
    let mut has_tx =
        tx.prepare("SELECT 1 FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2")?;
    for txid in &wanted.dropped {
        let key: &[u8] = txid.as_ref();
        if has_tx.exists(rusqlite::params![id, key])? {
            stored.dropped.insert(*txid);
        }
    }
    if let Some((from, has)) = &wanted.from {
        let mut rows = tx.prepare(
            "SELECT u.outpoint, t.height, \
                    u.spent = 0 AND NOT EXISTS (\
                        SELECT 1 FROM core_block_spends b \
                        WHERE b.wallet_id = u.wallet_id AND b.outpoint = u.outpoint) \
             FROM core_utxos u LEFT JOIN core_transactions t \
               ON t.wallet_id = u.wallet_id AND t.txid = substr(u.outpoint, 2, 32) \
             WHERE u.wallet_id = ?1 AND u.is_sweep_placeholder = 0",
        )?;
        let mut rows = rows.query([id])?;
        while let Some(row) = rows.next()? {
            let coin: Vec<u8> = row.get(0)?;
            let Some(coin) = crate::store_repair::decode_outpoint(&coin) else {
                continue;
            };
            let height: Option<u32> = row.get(1)?;
            match (row.get(2)?, has.contains(&coin)) {
                (true, false) if height.is_none_or(|h| h < *from) => stored.older += 1,
                (true, false) => {
                    stored.found.insert(coin);
                }
                (false, true) => stored.spent += 1,
                _ => {}
            }
        }
    }
    let mut row = tx.prepare(
        "SELECT value, script, \
                spent = 0 AND is_sweep_placeholder = 0 AND NOT EXISTS (\
                    SELECT 1 FROM core_block_spends b \
                    WHERE b.wallet_id = u.wallet_id AND b.outpoint = u.outpoint) \
         FROM core_utxos u \
         WHERE wallet_id = ?1 AND outpoint = ?2 AND length(script) <= 10000",
    )?;
    for coin in wanted.coins.union(&stored.found) {
        let key = crate::store_repair::encode_outpoint(coin);
        let found = row.query_row(rusqlite::params![id, key], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get(2)?))
        });
        let Some((value, script, true)) = found.optional()? else {
            stored.gone.insert(*coin);
            continue;
        };
        let script = dashcore::ScriptBuf::from(script);
        let address = dashcore::Address::from_script(&script, network);
        let (Ok(address), Ok(value)) = (address, u64::try_from(value)) else {
            continue;
        };
        let out = dashcore::TxOut {
            value,
            script_pubkey: script,
        };
        let utxo = Utxo::new(*coin, out, address, 0, false);
        stored.free.insert(*coin, utxo);
    }
    Ok(stored)
}

/// Those of `coins` that a funds account of `core` holds.
fn held(core: &ManagedWalletInfo, coins: &BTreeSet<OutPoint>) -> BTreeSet<OutPoint> {
    (core.accounts.all_funding_accounts().into_iter())
        .flat_map(|a| coins.iter().filter(|coin| a.utxos.contains_key(*coin)))
        .copied()
        .collect()
}

/// Those of `coins` that a transaction `core` has spends.
fn spent(core: &ManagedWalletInfo, coins: &BTreeSet<OutPoint>) -> BTreeSet<OutPoint> {
    (core.accounts.all_accounts().into_iter())
        .flat_map(|a| a.transactions().values())
        .flat_map(|r| r.transaction.input.iter().map(|i| i.previous_output))
        .filter(|coin| coins.contains(coin))
        .collect()
}

/// Those of `coins` that a block spends which `core` saw and that is not final yet.
fn seen_spent<'a>(
    core: &ManagedWalletInfo,
    coins: impl Iterator<Item = &'a OutPoint>,
) -> BTreeSet<OutPoint> {
    let observed = core.observed_spent_outpoints();
    coins
        .filter(|coin| observed.contains_key(*coin))
        .copied()
        .collect()
}

/// The store is told of each block that spends one of `coins`, though the wallet lacks them.
fn watch(info: &mut PlatformWalletInfo, coins: &BTreeSet<OutPoint>) {
    let claims: Vec<_> = coins.iter().map(|coin| (*coin, None)).collect();
    crate::history_ops::restore_spent_claims(info, &claims);
}

/// Puts `coins` in the accounts of `core` that derive their addresses, if one does: a contact's
/// too, which [`held`] does not tell of.
fn take_in(
    wallet: &Wallet,
    core: &mut ManagedWalletInfo,
    coins: Vec<Utxo>,
) -> Result<(), EngineError> {
    (core.restore_utxos(wallet, coins))
        .map(drop)
        .map_err(|e| EngineError::Internal(e.to_string()))
}

/// Takes up to [`AT_A_TIME`] coins out of `coins`.
fn next_of(coins: &mut BTreeMap<OutPoint, Utxo>) -> Vec<Utxo> {
    (0..AT_A_TIME)
        .map_while(|_| coins.pop_first().map(|(_, utxo)| utxo))
        .collect()
}

impl NetworkSession {
    /// The holds of the `released` coins of wallet `id` are over. Those that `core` lacks are
    /// free again, and the mark of each stays until the wallet has it. The caller holds the
    /// manager's lock, as for [`Self::forget_released_holds`].
    pub(crate) async fn released_holds(
        &self,
        id: WalletId,
        core: &ManagedWalletInfo,
        released: BTreeSet<OutPoint>,
    ) {
        let here = held(core, &released);
        let mut lacks: BTreeSet<OutPoint> = released.difference(&here).copied().collect();
        // The wallet had those as the blocks were read: what took one out is stored.
        let had = self.hub.forget_held_again(&id, &released);
        lacks.retain(|coin| !had.contains(coin));
        let out: Vec<&OutPoint> = had.difference(&here).collect();
        if !out.is_empty() {
            tracing::info!(wallet = %id, coins = ?out, "coins that were held are not back: the replay took them out");
        }
        self.hub
            .note_returned(id, Returned::of(lacks, BTreeSet::new(), None));
        self.forget_released_holds(id, here).await;
    }

    /// Takes the coins of wallet `id` that are free again ([`Returned`]) from its store: those
    /// that no payment and no open step of the app uses. What can't be told yet waits for the
    /// wallet's next event, and for a start at the latest.
    pub(crate) async fn take_returned_coins(&self, id: WalletId) {
        let held = self.hub.held_until_over(&id);
        if held.is_empty() && self.hub.returned_coins(&id).is_none() {
            return;
        }
        let Ok(live) = self.live() else { return };
        if !held.is_empty() {
            self.end_held(id, &held).await;
        }
        let Some(returned) = self.hub.returned_coins(&id) else {
            return;
        };
        if returned.again.is_some() && !self.read_again(&live, id).await {
            return;
        }
        if returned.coins.is_empty() {
            return;
        }
        let look = match self.look_for_returned(&live, id, &returned).await {
            Ok(Some(look)) => look,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(wallet = %id, error = %e, "could not read whether coins are free again");
                Look {
                    unread: true,
                    ..Look::default()
                }
            }
        };
        if self.hub.looked_for_returned(&id, &look) {
            tracing::warn!(wallet = %id, "coins that are free again are not back yet");
        }
        self.read_again(&live, id).await;
    }

    /// Lowers the scan of wallet `id` to where the replay is to start ([`Returned::again`]).
    /// Whether none is due any more; the next look tries once more.
    async fn read_again(&self, live: &Live, id: WalletId) -> bool {
        loop {
            let Some(from) = self.hub.returned_coins(&id).and_then(|r| r.again) else {
                return true;
            };
            #[cfg(test)]
            if (self.hub.returned_stays).load(std::sync::atomic::Ordering::SeqCst) {
                return false;
            }
            if let Err(e) = self.rewind_recorded(&live.manager, id, from).await {
                tracing::warn!(wallet = %id, error = %e, "could not read blocks again for coins that are held");
                return false;
            }
            if self.hub.went_back(&id, from) {
                break;
            }
        }
        self.refresh_wallet_state(&live.manager, id).await;
        self.hub.pump.mark_balances(id);
        true
    }

    /// The payments of wallet `id` that can't go through any more, by blocks that the header
    /// chain proves final ([`crate::history::proven_final`]).
    pub(crate) async fn lost_for_good(&self, id: WalletId) -> BTreeSet<Txid> {
        let heights = (self.hub.history).read_wallet(&id, |h| h.rival_blocks());
        let chainlock = self.hub.best_chainlock().filter(|_| !heights.is_empty());
        let Some(chainlock) = chainlock else {
            return BTreeSet::new();
        };
        let truncations = self.hub.truncations();
        let headers = self.headers_under(chainlock, heights).await;
        let Some(headers) = headers.filter(|_| self.hub.truncations() == truncations) else {
            return BTreeSet::new();
        };
        (self.hub.history).read_wallet(&id, |h| {
            h.lost_for_good(|height, hash| {
                crate::history::proven_final((height, *hash), Some(chainlock), &headers)
            })
        })
    }

    /// Nothing is held any longer for those of the payments `held` that can't go through any
    /// more: the coins that they and the payments built on them spend are free again.
    async fn end_held(&self, id: WalletId, held: &BTreeMap<Txid, BTreeSet<OutPoint>>) {
        let lost = self.lost_for_good(id).await;
        let over: Vec<&Txid> = held.keys().filter(|txid| lost.contains(*txid)).collect();
        if over.is_empty() {
            return;
        }
        let coins = (self.hub.history).read_wallet(&id, |h| {
            (over.iter())
                .flat_map(|txid| h.coins_of_lost(**txid, &lost))
                .collect()
        });
        // Their coins were claimed until now, so no block's spend of one went unseen.
        self.hub.sends_over(&id, over.iter().copied());
        (self.hub).note_free(id, coins, BTreeSet::new(), Watched::to);
        self.reread_balances(id).await;
    }

    /// Whether no rescan or replay of wallet `id` runs or is owed, and the store has all it read.
    async fn is_through(
        &self,
        live: &Live,
        id: WalletId,
        core: &ManagedWalletInfo,
    ) -> Result<bool, EngineError> {
        let Some(state) = self.hub.wallet_state(&id) else {
            return Ok(false);
        };
        // Nothing was stored yet in this session: then the wallet has to be as it was read first.
        let (lost, untold) = live.replay.is_lost_or_untold(id);
        let changed = state.first_generation != Some(core.account_generation());
        Ok(
            !(state.replaying_at(core.synced_height()) || !lost && untold && changed)
                && live.replay.is_through(id, core).await?,
        )
    }

    async fn read_from_store(
        &self,
        live: &Live,
        id: WalletId,
        wanted: Wanted,
    ) -> Result<Stored, EngineError> {
        #[cfg(test)]
        if (self.hub.returned_unread).load(std::sync::atomic::Ordering::SeqCst) {
            return Err(storage("test: the store does not read"));
        }
        let path = self.data_dir().join(WALLET_DB_FILE);
        let persister = Arc::clone(&live.persister);
        let wallet = (id, self.network().core_network());
        let read = move || read_stored(&path, &persister, wallet, &wanted);
        let stored = tokio::task::spawn_blocking(read).await;
        stored.map_err(|e| EngineError::Internal(e.to_string()))?
    }

    /// One look at the store; none while it is not as far as the wallet.
    async fn look_for_returned(
        &self,
        live: &Live,
        id: WalletId,
        returned: &Returned,
    ) -> Result<Option<Look>, EngineError> {
        let wm = live.manager.wallet_manager_arc();
        let mut look = Look::default();
        {
            let wm = wm.read().await;
            let Some(info) = wm.get_wallet_info(&id.0) else {
                return Ok(None);
            };
            let core = &info.core_wallet;
            look.settled = held(core, &returned.coins);
            self.hub.settle_returned(&id, &look.settled);
            self.forget_released_holds(id, look.settled.clone()).await;
            if look.settled.len() == returned.coins.len() {
                return Ok(Some(look));
            }
            if !self.is_through(live, id, core).await? {
                // A store that is behind is waited for; a scan is not late.
                let scans = (self.hub.wallet_state(&id))
                    .is_none_or(|s| s.replaying_at(core.synced_height()))
                    || live.replay.get(id).await?.is_some();
                return Ok((!scans).then_some(look));
            }
        }
        let lost = self.lost_for_good(id).await;
        let used = self.used_by_open_steps(live, id).await?;
        let wanted = Wanted {
            coins: returned.coins.difference(&look.settled).copied().collect(),
            dropped: returned.dropped.clone(),
            from: None,
        };
        let mut stored = self.read_from_store(live, id, wanted).await?;
        if !stored.dropped.is_empty() {
            // What the store has as spent can be so by one of these.
            stored.gone.clear();
            let listed = (self.hub.history).read_wallet(&id, |h| {
                (stored.dropped.iter())
                    .all(|txid| h.txs.get(txid).is_some_and(|e| !e.is_abandoned()))
            });
            if !listed {
                return Ok(Some(look));
            }
        }
        let Some(used) = used else {
            return Ok(Some(look));
        };
        stored.free.retain(|coin, _| !used.contains(coin));
        look.used
            .extend((used.into_iter()).filter(|coin| returned.coins.contains(coin)));
        let mut holds = false;
        while !(holds && stored.free.is_empty()) {
            let mut wm = wm.write().await;
            let since = Instant::now();
            let Some((wallet, info)) = wm.get_wallet_and_info_mut(&id.0) else {
                break;
            };
            self.hub.detect_truncation(id, &info.core_wallet);
            let core = &info.core_wallet;
            let heights = (core.last_processed_height(), core.synced_height());
            // What this look holds already has a scan to come.
            let through = holds || self.is_through(live, id, core).await?;
            if !through || !stored.is_as_far(heights) {
                break;
            }
            // Which blocks the store has can't be told: each coin from its own block on.
            let unsure = live.replay.is_lost_or_untold(id).0;
            let watched = (self.hub.returned_coins(&id).filter(|_| !unsure))
                .map_or_else(BTreeMap::new, |now| now.watched);
            look.settled.append(&mut stored.gone);
            self.leave_used(
                id,
                core,
                &mut stored.free,
                &returned.dropped,
                &lost,
                &mut look,
            );
            // Blocks were read since: a replay goes over them with the coin in the wallet. None
            // of those spends a coin whose own transaction is in no block.
            let missed = |coin: &OutPoint, utxo: &Utxo| match watched.get(coin) {
                _ if !utxo.is_confirmed => None,
                Some(watched) if heights.0 <= watched.to => None,
                Some(watched) => Some(watched.from),
                None => Some(utxo.height.saturating_sub(1)),
            };
            let late: BTreeMap<OutPoint, (Utxo, u32)> = (stored.free.iter())
                .filter_map(|(coin, utxo)| Some((*coin, (utxo.clone(), missed(coin, utxo)?))))
                .collect();
            stored.free.retain(|coin, _| !late.contains_key(coin));
            let seen = seen_spent(core, stored.free.keys());
            stored.free.retain(|coin, _| !seen.contains(coin));
            look.used.extend(seen);
            if !late.is_empty() {
                holds = true;
                let left = (self.hold_late(id, (wallet, info), late, since, &mut look)).await?;
                stored.free.extend(left);
                self.end_look(id, info, &look, since);
                continue;
            }
            let core = &mut info.core_wallet;
            let mut taken = BTreeSet::new();
            while !stored.free.is_empty() && (taken.is_empty() || since.elapsed() < LOCKED_FOR) {
                let next = next_of(&mut stored.free);
                taken.extend(next.iter().map(|u| u.outpoint));
                take_in(wallet, core, next)?;
            }
            self.log_not_taken(id, info, &taken);
            look.settled.extend(&taken);
            self.end_look(id, info, &look, since);
            if !taken.is_empty() {
                tracing::info!(wallet = %id, coins = taken.len(), "coins that are free again are back");
            }
            if stored.free.is_empty() {
                break;
            }
        }
        {
            let _wm = wm.read().await;
            self.forget_released_holds(id, look.settled.clone()).await;
        }
        Ok(Some(look))
    }

    /// Puts the coins of `late` in the wallet, held until a replay from the height of each is
    /// done. Returns those that are left when the wallet has been locked for long enough.
    ///
    /// One that such a block spends is out already, and the store does not know that: it is told
    /// by the replay. That is asked for once.
    async fn hold_late(
        &self,
        id: WalletId,
        (wallet, info): (&Wallet, &mut PlatformWalletInfo),
        mut late: BTreeMap<OutPoint, (Utxo, u32)>,
        since: Instant,
        look: &mut Look,
    ) -> Result<BTreeMap<OutPoint, Utxo>, EngineError> {
        let seen = seen_spent(&info.core_wallet, late.keys());
        let mut gone: BTreeMap<OutPoint, u32> = (late
            .extract_if(.., |coin, _| seen.contains(coin)))
        .map(|(coin, (_, from))| (coin, from))
        .collect();
        gone.retain(|coin, _| !self.hub.is_watched(&id, coin));
        look.used
            .extend(seen.into_iter().filter(|coin| !gone.contains_key(coin)));
        if let Some(from) = gone.values().min().copied() {
            let coins: BTreeSet<OutPoint> = gone.into_keys().collect();
            watch(info, &coins);
            self.hub.note_held_again(&id, &coins, false);
            look.settled.extend(&coins);
            self.hold(id, info, coins, from).await?;
        }
        let mut lowest: Option<u32> = None;
        let mut failed = Ok(());
        let mut coins = BTreeSet::new();
        while !late.is_empty() && (coins.is_empty() || since.elapsed() < LOCKED_FOR) {
            let next: BTreeMap<OutPoint, (Utxo, u32)> =
                (0..AT_A_TIME).map_while(|_| late.pop_first()).collect();
            let named: BTreeSet<OutPoint> = next.keys().copied().collect();
            lowest = lowest
                .into_iter()
                .chain(next.values().map(|(_, from)| *from))
                .min();
            let next = next.into_values().map(|(utxo, _)| utxo).collect();
            failed = take_in(wallet, &mut info.core_wallet, next);
            if failed.is_err() {
                break;
            }
            coins.extend(named);
        }
        self.log_not_taken(id, info, &coins);
        look.settled.extend(&coins);
        let here = held(&info.core_wallet, &coins);
        if let Some(from) = lowest.filter(|_| !here.is_empty()) {
            self.hub.note_held_again(&id, &here, true);
            self.hold(id, info, here, from).await?;
        }
        failed?;
        Ok((late.into_iter())
            .map(|(coin, (utxo, _))| (coin, utxo))
            .collect())
    }

    /// Holds `coins` of wallet `id` until a replay from `from` is done.
    /// They stay held when that can't be stored, and the next look tries once more.
    async fn hold(
        &self,
        id: WalletId,
        info: &PlatformWalletInfo,
        coins: BTreeSet<OutPoint>,
        from: u32,
    ) -> Result<(), EngineError> {
        let holds = |target| -> BTreeMap<OutPoint, RescanHold> {
            (coins.iter())
                .map(|coin| (*coin, RescanHold::new(from, target)))
                .collect()
        };
        let core = &info.core_wallet;
        let at = core.synced_height().max(core.last_processed_height());
        (self.hub.history).with_wallet(id, |h| h.rescan_holds.extend(holds(at)));
        self.hub.reads_again(&id, from);
        let target = self.record_rewind_locked(id, info, from).await?;
        (self.hub.history).with_wallet(id, |h| h.rescan_holds.extend(holds(target)));
        self.write_marks(id, crate::rescan_hold::hold_marks(&holds(target)))
            .await?;
        tracing::info!(wallet = %id, coins = coins.len(), from, "coins that are free again are held until a replay is done");
        Ok(())
    }

    /// Those of `coins` that no account of the wallet's own takes are not back, and don't come
    /// later either.
    fn log_not_taken(&self, id: WalletId, info: &PlatformWalletInfo, coins: &BTreeSet<OutPoint>) {
        let here = held(&info.core_wallet, coins);
        let out: Vec<&OutPoint> = coins.difference(&here).collect();
        if !out.is_empty() {
            tracing::warn!(wallet = %id, coins = ?out, "coins that are free again are not back: no account of the wallet takes them");
        }
    }

    /// The caller holds the manager's write lock, `since` then.
    fn end_look(&self, id: WalletId, info: &mut PlatformWalletInfo, look: &Look, _since: Instant) {
        let core = &mut info.core_wallet;
        core.update_balance();
        self.hub.settle_returned(&id, &look.settled);
        self.hub.publish_core_balance(id, core);
        #[cfg(test)]
        self.locked_for(_since);
    }

    /// Takes out of `free` the coins that something uses, and those the wallet has.
    fn leave_used(
        &self,
        id: WalletId,
        core: &ManagedWalletInfo,
        free: &mut BTreeMap<OutPoint, Utxo>,
        dropped: &BTreeSet<Txid>,
        lost: &BTreeSet<Txid>,
        look: &mut Look,
    ) {
        let named: BTreeSet<OutPoint> = free.keys().copied().collect();
        let here = held(core, &named);
        let mut used = spent(core, &named);
        used.extend((self.hub.dropped_holds(id).into_iter()).filter(|coin| named.contains(coin)));
        used.extend((self.hub.rescan_held(&id).into_iter()).filter(|coin| named.contains(coin)));
        used.extend(self.used_by_payments(id, &named, dropped, lost));
        free.retain(|coin, _| !used.contains(coin) && !here.contains(coin));
        look.settled.extend(here);
        look.used.append(&mut used);
    }

    #[cfg(test)]
    fn locked_for(&self, since: Instant) {
        let mut longest = self.hub.returned_locked_for.lock().unwrap();
        *longest = since.elapsed().max(*longest);
    }

    /// The coins that an abandon gave back wait for its scan. Those that no scan gives the wallet
    /// again, as their own transaction is final, are put in it before that, held as the others.
    pub(crate) async fn take_in_held(&self, id: WalletId) {
        let taken = async {
            let live = self.live()?;
            let wm = live.manager.wallet_manager_arc();
            let coins: BTreeSet<OutPoint> = {
                let wm = wm.read().await;
                let Some(info) = wm.get_wallet_info(&id.0) else {
                    return Ok(());
                };
                let core = &info.core_wallet;
                let holds = (self.hub.history)
                    .read_wallet(&id, |h| h.rescan_holds.keys().copied().collect());
                let here = held(core, &holds);
                let accounts = core.accounts.all_accounts();
                let is_final = |coin: &OutPoint| {
                    accounts
                        .iter()
                        .any(|a| a.transaction_is_finalized(&coin.txid))
                };
                (holds.into_iter())
                    .filter(|coin| !here.contains(coin) && is_final(coin))
                    .collect()
            };
            if coins.is_empty() {
                return Ok(());
            }
            let wanted = Wanted {
                coins,
                ..Wanted::default()
            };
            let stored = self.read_from_store(&live, id, wanted).await?;
            let mut wm = wm.write().await;
            let Some((wallet, info)) = wm.get_wallet_and_info_mut(&id.0) else {
                return Ok(());
            };
            let held = self.hub.rescan_held(&id);
            let coins = (stored.free.into_iter())
                .filter(|(coin, _)| held.contains(coin))
                .map(|(_, utxo)| utxo)
                .collect();
            take_in(wallet, &mut info.core_wallet, coins)?;
            info.core_wallet.update_balance();
            self.hub.publish_core_balance(id, &info.core_wallet);
            Ok::<_, EngineError>(())
        };
        if let Err(e) = taken.await {
            tracing::warn!(wallet = %id, error = %e, "could not put coins given back in the wallet before their scan");
        }
    }

    /// A rescan of wallet `id` reads the blocks from `from` on again, up to `target`. The coins
    /// they made that the store has unspent and the wallet lacks are put in it before that, held
    /// until it is through. Returns those.
    pub(crate) async fn take_in_rescanned(
        &self,
        id: WalletId,
        from: u32,
        target: u32,
    ) -> BTreeSet<OutPoint> {
        let mut taken = BTreeSet::new();
        if let Err(e) = self.take_in_from(id, (from, target), &mut taken).await {
            tracing::warn!(wallet = %id, error = %e, "could not compare the coins with the store before a rescan");
        }
        taken
    }

    async fn take_in_from(
        &self,
        id: WalletId,
        (from, target): (u32, u32),
        taken: &mut BTreeSet<OutPoint>,
    ) -> Result<(), EngineError> {
        let live = self.live()?;
        let wm = live.manager.wallet_manager_arc();
        let has = {
            let wm = wm.read().await;
            let Some(info) = wm.get_wallet_info(&id.0) else {
                return Ok(());
            };
            let accounts = info.core_wallet.accounts.all_funding_accounts().into_iter();
            accounts.flat_map(|a| a.utxos.keys().copied()).collect()
        };
        let lost = self.lost_for_good(id).await;
        let Some(used) = self.used_by_open_steps(&live, id).await? else {
            return Ok(());
        };
        let wanted = Wanted {
            from: Some((from, has)),
            ..Wanted::default()
        };
        let mut stored = self.read_from_store(&live, id, wanted).await?;
        stored.free.retain(|coin, _| !used.contains(coin));
        if stored.older > 0 || stored.spent > 0 {
            tracing::info!(wallet = %id, older = stored.older, spent = stored.spent,
                "the wallet's coins and its store's differ beyond what the rescan brings");
        }
        while !stored.free.is_empty() {
            let mut wm = wm.write().await;
            let since = Instant::now();
            let Some((wallet, info)) = wm.get_wallet_and_info_mut(&id.0) else {
                break;
            };
            let mut look = Look::default();
            self.leave_used(
                id,
                &info.core_wallet,
                &mut stored.free,
                &BTreeSet::new(),
                &lost,
                &mut look,
            );
            let seen = seen_spent(&info.core_wallet, stored.free.keys());
            if !seen.is_empty() {
                watch(info, &seen);
                self.hub.note_held_again(&id, &seen, false);
                stored.free.retain(|coin, _| !seen.contains(coin));
            }
            let core = &mut info.core_wallet;
            let mut first = true;
            while !stored.free.is_empty() && (first || since.elapsed() < LOCKED_FOR) {
                first = false;
                let next = next_of(&mut stored.free);
                let hold = RescanHold::new(from.saturating_sub(1), target);
                (self.hub.history).with_wallet(id, |h| {
                    h.rescan_holds
                        .extend(next.iter().map(|u| (u.outpoint, hold)));
                });
                let named: BTreeSet<OutPoint> = next.iter().map(|u| u.outpoint).collect();
                let placed = take_in(wallet, core, next);
                let here = held(core, &named);
                (self.hub.history).with_wallet(id, |h| {
                    h.rescan_holds
                        .retain(|o, _| !named.contains(o) || here.contains(o))
                });
                placed?;
                self.hub.note_held_again(&id, &here, true);
                taken.extend(here);
            }
            core.update_balance();
            self.hub.publish_core_balance(id, core);
            #[cfg(test)]
            self.locked_for(since);
        }
        Ok(())
    }

    /// The coins that an open step of the app holds: a transfer whose end isn't known, what
    /// follows a mixing round, a masternode's. `None` when one can't be asked.
    async fn used_by_open_steps(
        &self,
        live: &Live,
        id: WalletId,
    ) -> Result<Option<HashSet<OutPoint>>, EngineError> {
        if !self.leases.journal_ready() {
            return Ok(None);
        }
        let back = self.leases.locks_taken_back(id);
        let mut used = {
            let wm = live.manager.wallet_manager_arc();
            let wm = wm.read().await;
            let locks = wm.get_wallet_info(&id.0).map(|i| &i.tracked_asset_locks);
            crate::coins::pending_lock_inputs(
                (locks.into_iter().flat_map(|l| l.values()))
                    .filter(|l| !back.contains(&l.out_point.txid)),
            )
        };
        used.extend(self.leases.unresolved_lock_inputs(id));
        let wallet = id.to_string();
        let (rows, sweeps) = self
            .appdb_op(move |db| {
                let sweeps = crate::coinjoin::SweepRows::read(db, &dw_appdb::local_scope(&wallet))?;
                Ok((db.held_outpoints(&wallet, dw_appdb::Holder::None)?, sweeps))
            })
            .await?;
        used.extend(
            (rows.into_iter())
                .filter_map(|(txid, vout)| Some(OutPoint::new(txid.parse().ok()?, vout))),
        );
        let (states, _) = self.sweep_view(id, sweeps).await;
        let pending: Vec<_> = (states.into_iter())
            .filter(|(_, state)| *state == crate::coinjoin::SweepOutState::Pending)
            .map(|(sweep, _)| sweep)
            .collect();
        used.extend(crate::coinjoin::held_inputs(&pending));
        Ok(Some(used))
    }

    /// Those of `coins` that a payment uses: one the wallet lists, one signed here or by a
    /// hardware wallet, a mixing round. The `dropped` ones and the `lost` ones are over, but a
    /// locked one keeps its coins until it is abandoned.
    fn used_by_payments(
        &self,
        id: WalletId,
        coins: &BTreeSet<OutPoint>,
        dropped: &BTreeSet<Txid>,
        lost: &BTreeSet<Txid>,
    ) -> BTreeSet<OutPoint> {
        let over: Vec<crate::send::SpendOwner> = (dropped.union(lost))
            .map(|txid| crate::send::SpendOwner::Tx(*txid))
            .collect();
        let signed = self.spends.held_besides(&id, &over);
        (self.hub.history).read_wallet(&id, |h| {
            if h.load_incomplete || h.marks_unread || !(h.loaded || h.added_here) {
                return coins.clone();
            }
            (h.txs.iter())
                .filter(|(txid, e)| {
                    let over = lost.contains(*txid) && !crate::history::instant_locked(e);
                    !e.is_abandoned() && !over
                })
                .flat_map(|(_, e)| e.tx.input.iter().map(|i| i.previous_output))
                .chain(h.unread_holds.iter().copied())
                .chain(signed)
                .filter(|coin| coins.contains(coin))
                .collect()
        })
    }
}
