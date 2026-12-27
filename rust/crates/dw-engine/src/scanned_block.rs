//! The last block each wallet was scanned to, by height and hash, kept in the
//! wallet's settings of this installation (app.sqlite, in no backup): with its
//! hash the wallet's place can be compared with the header chain, which a height
//! alone does not allow.

use std::sync::Arc;
use std::time::Duration;

use dashcore::BlockHash;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use tokio::time::Instant;

use crate::coins::appdb_job;
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

/// How often at most a wallet's scanned block follows a scan that catches up.
const FOLLOW_EVERY: Duration = Duration::from_secs(10);

pub(crate) const KEY: &str = "scanned_block";
const VERSION: &str = "1";

/// A block by its place.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) struct Block {
    pub height: u32,
    pub hash: BlockHash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScannedBlock {
    pub block: Block,
    /// The highest ChainLock at or below the block known when it was written.
    /// The wallet's stored one says less: a lock reaches a wallet wherever its
    /// scan stands.
    pub chain_lock: Option<Block>,
}

impl ScannedBlock {
    pub(crate) fn encode(&self) -> String {
        let Block { height, hash } = self.block;
        match self.chain_lock {
            Some(lock) => format!("{VERSION}:{height}:{hash}:{}:{}", lock.height, lock.hash),
            None => format!("{VERSION}:{height}:{hash}"),
        }
    }

    /// `None` for a value this build cannot read: it proves nothing.
    pub(crate) fn decode(value: &str) -> Option<Self> {
        let mut parts = value.split(':');
        if parts.next()? != VERSION {
            return None;
        }
        let block = Block::read(&mut parts)??;
        let chain_lock = Block::read(&mut parts)?;
        let read = Self { block, chain_lock };
        (parts.next().is_none() && chain_lock.is_none_or(|l| l.height <= block.height))
            .then_some(read)
    }
}

impl Block {
    /// The next block of `parts`: `Some(None)` when they are at their end,
    /// `None` when they do not read.
    fn read<'a>(parts: &mut impl Iterator<Item = &'a str>) -> Option<Option<Self>> {
        let Some(height) = parts.next() else {
            return Some(None);
        };
        let (height, hash) = (height.parse().ok()?, parts.next()?.parse().ok()?);
        Some(Some(Self { height, hash }))
    }
}

/// What the header chain says of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnChain {
    Yes,
    /// Another block is there: the network replaced it.
    No,
    /// No header there, which proves nothing.
    Unknown,
}

pub(crate) fn on_chain(block: Block, header: Option<BlockHash>) -> OnChain {
    match header {
        Some(hash) if hash == block.hash => OnChain::Yes,
        Some(_) => OnChain::No,
        None => OnChain::Unknown,
    }
}

/// How far below a replaced block a wallet goes back when no ChainLock bounds
/// it: the scanned block does not say where the branches part.
pub(crate) const REPLACED_AT_MOST: u32 = 100;

/// Where a wallet scanned to `last`, which the network replaced, and stored at
/// height `stored` is scanned from again. `locked`: the ChainLock of `last` is on
/// the header chain.
pub(crate) fn back_to(last: &ScannedBlock, stored: u32, locked: bool, birth: u32) -> u32 {
    let bound = (last.chain_lock.filter(|_| locked)).map_or(0, |lock| lock.height);
    (last.block.height.min(stored))
        .saturating_sub(REPLACED_AT_MOST)
        .max(bound.min(stored))
        .max(birth.saturating_sub(1).min(stored))
}

impl NetworkSession {
    /// Has each open wallet's scanned block follow its scan while the session
    /// lasts: at once at the tip, now and then while it catches up.
    pub(crate) fn attach_scanned_blocks(self: &Arc<Self>) {
        let (weak, moved) = (Arc::downgrade(self), Arc::clone(&self.hub.scan_moved));
        self.rt.spawn(async move {
            let mut written = None::<Instant>;
            let mut compared = false;
            loop {
                // Without one it only looks for the session's end.
                let moved = tokio::time::timeout(FOLLOW_EVERY, moved.notified()).await;
                let Some(session) = weak.upgrade() else {
                    return;
                };
                if moved.is_err() {
                    continue;
                }
                let synced = session.hub.tracker().headers_synced();
                compared &= synced;
                let soon = written.is_some_and(|at| at.elapsed() < FOLLOW_EVERY);
                if !synced || (compared && soon && !session.hub.tracker().caught_up()) {
                    continue;
                }
                let Ok(_op) = session.enter().await else {
                    return;
                };
                if !std::mem::replace(&mut compared, true) {
                    session.note_replaced_blocks().await;
                }
                session.write_scanned_blocks().await;
                written = Some(Instant::now());
            }
        });
    }

    pub(crate) async fn write_scanned_blocks(&self) {
        // Until then the headers can be older than what is stored.
        if !self.hub.tracker().headers_synced() {
            return;
        }
        let Ok(manager) = self.manager() else { return };
        let _alone = self.scanned_blocks.lock().await;
        for id in manager.list_wallet_ids_blocking() {
            let wallet = WalletId(id);
            if let Err(error) = self.write_scanned_block(wallet).await {
                tracing::warn!(%wallet, %error, "the last scanned block is not stored");
            }
        }
    }

    pub(crate) async fn scanned_block(
        &self,
        wallet: WalletId,
    ) -> Result<Option<ScannedBlock>, EngineError> {
        let db = Arc::clone(&self.live()?.appdb);
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let value = appdb_job(db, move |db| db.setting(&scope, KEY)).await?;
        Ok(value.as_deref().and_then(ScannedBlock::decode))
    }

    /// Stores the block `wallet`'s scan has reached; `false` when it can't be
    /// told or is stored already. A stored block that was replaced is noted first
    /// (`crate::off_chain`).
    async fn write_scanned_block(&self, wallet: WalletId) -> Result<bool, EngineError> {
        let live = self.live()?;
        // Until its replay is resumed its height is the old one.
        if (self.hub.scan_state(&wallet)).is_some_and(|(loading, _)| loading) {
            return Ok(false);
        }
        {
            // A fork no event told of lowers the replay record first.
            let wm = live.manager.wallet_manager_arc();
            let wm = wm.read().await;
            if let Some(info) = wm.get_wallet_info(&wallet.0) {
                self.hub.detect_truncation(wallet, &info.core_wallet);
            }
        }
        self.end_replay_at_the_tip(wallet).await?;
        let record = live.replay.get(wallet).await?;
        let old = self.scanned_block(wallet).await?;
        let scanned = || async {
            let wm = live.manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.get_wallet_info(&wallet.0)).map(|info| info.core_wallet.synced_height())
        };
        let Some(reached) = scanned().await else {
            return Ok(false);
        };
        // At the tip, with no replay to come, in this session or the next.
        if record.is_none() && self.scanned_to_the_tip(wallet, 0) {
            self.await_no_scan(wallet).await?;
        }
        // A replay counts only up to where it stands.
        let height = record.map_or(reached, |r| reached.min(r.reached));
        let Some(hash) = self.hub.header_hash(height).await else {
            return Ok(false);
        };
        let block = Block { height, hash };
        if old.is_some_and(|old| old.block == block) {
            live.store.forks.followed.saw_on_chain(wallet, block);
            return Ok(false);
        }
        if self.is_owed_a_look_back(wallet).await? {
            return Ok(false);
        }
        // Between the two reads of the new block, so both are of one chain.
        if let Some(old) = &old {
            let header = self.hub.header_hash(old.block.height).await;
            if on_chain(old.block, header) != OnChain::Yes
                && !self.note_replaced_blocks_held(wallet).await?
            {
                return Ok(false);
            }
        } else {
            // Noted first: with a block of its own the wallet counts as on the chain.
            self.note_replaced_blocks_held(wallet).await?;
        }
        let chain_lock = self.chain_lock_up_to(block).await;
        // Both must still hold: the wallet's height, and the header read there.
        if scanned().await.is_none_or(|now| now < height)
            || self.hub.header_hash(height).await != Some(hash)
        {
            return Ok(false);
        }
        self.set_scanned_block(wallet, ScannedBlock { block, chain_lock })
            .await?;
        live.store.forks.followed.saw_on_chain(wallet, block);
        Ok(true)
    }

    async fn set_scanned_block(
        &self,
        wallet: WalletId,
        last: ScannedBlock,
    ) -> Result<(), EngineError> {
        let db = Arc::clone(&self.live()?.appdb);
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let value = last.encode();
        appdb_job(db, move |db| {
            db.set_setting_durable(&scope, KEY, Some(&value))
        })
        .await
    }

    /// Tests: stores the block the open `wallet` is scanned to, as the app has
    /// once the headers were synced. Without its header it has a made-up hash.
    #[cfg(test)]
    pub(crate) async fn store_scanned_block(&self, wallet: WalletId) {
        let live = self.live().unwrap();
        let scanned = {
            let wm = live.manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = wm.get_wallet_info(&wallet.0).unwrap();
            info.core_wallet.synced_height()
        };
        let record = live.replay.get(wallet).await.unwrap();
        let height = record.map_or(scanned, |r| scanned.min(r.reached));
        let known = self.hub.header_hash(height).await;
        let hash = known.unwrap_or(BlockHash::from_byte_array([0x5c; 32]));
        let last = ScannedBlock {
            block: Block { height, hash },
            chain_lock: None,
        };
        self.set_scanned_block(wallet, last).await.unwrap();
    }

    /// Lets `wallet` send again where the chain ends below the height it was
    /// taken back from: scanned to the tip, it has read every block there is.
    async fn end_replay_at_the_tip(&self, wallet: WalletId) -> Result<(), EngineError> {
        let live = self.live()?;
        let tip = {
            let tracker = self.hub.tracker();
            // The tip of headers synced now, not of those saved.
            let synced = tracker.headers_synced() && tracker.caught_up();
            tracker.tip_height().filter(|_| synced)
        };
        let wm = live.manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(info) = wm.get_wallet_info(&wallet.0) else {
            return Ok(());
        };
        let scanned = info.core_wallet.synced_height();
        if tip.is_some_and(|tip| scanned >= tip) && live.replay.at_the_tip(wallet, scanned).await? {
            (self.hub).update_wallet_state(wallet, |s| s.scan_target = s.scan_target.min(scanned));
            if let Some(rescan) = self.hub.rescan().as_mut() {
                rescan.truncate(&wallet, scanned);
                // No event tells of a height it went back to and stayed at.
                rescan.note_height(&wallet, scanned);
            }
            self.hub.pump.mark_sync();
        }
        Ok(())
    }

    /// The highest block at or below `block` a ChainLock on the header chain
    /// covers: `block` itself under a higher one.
    async fn chain_lock_up_to(&self, block: Block) -> Option<Block> {
        let (height, hash) = self.hub.best_chainlock()?;
        let lock = Block { height, hash };
        let header = self.hub.header_hash(height).await;
        (on_chain(lock, header) == OnChain::Yes).then_some(if height >= block.height {
            block
        } else {
            lock
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(height: u32, byte: u8) -> Block {
        let hash = BlockHash::from_byte_array([byte; 32]);
        Block { height, hash }
    }

    fn scanned(height: u32, lock: Option<u32>) -> ScannedBlock {
        ScannedBlock {
            block: block(height, 7),
            chain_lock: lock.map(|h| block(h, 8)),
        }
    }

    #[test]
    fn a_scanned_block_reads_back_and_a_value_that_does_not_read_proves_nothing() {
        for written in [
            scanned(300, None),
            scanned(300, Some(295)),
            scanned(300, Some(300)),
        ] {
            assert_eq!(ScannedBlock::decode(&written.encode()), Some(written));
        }
        let hash = block(1, 7).hash;
        for value in [
            String::new(),
            "1".into(),
            "1:300".into(),
            format!("2:300:{hash}"),
            format!("1:x:{hash}"),
            "1:300:abc".into(),
            format!("1:300:{hash}:295"),
            format!("1:300:{hash}:301:{hash}"),
            format!("1:300:{hash}:295:{hash}:9"),
        ] {
            assert_eq!(ScannedBlock::decode(&value), None, "{value}");
        }
    }

    #[test]
    fn only_another_header_at_its_height_shows_that_a_block_was_replaced() {
        let scanned = block(300, 7);
        assert_eq!(on_chain(scanned, Some(scanned.hash)), OnChain::Yes);
        assert_eq!(on_chain(scanned, Some(block(300, 9).hash)), OnChain::No);
        assert_eq!(on_chain(scanned, None), OnChain::Unknown);
    }

    #[test]
    fn a_wallet_goes_back_as_far_as_a_replacement_can_reach_and_no_further_than_its_chain_lock() {
        for (last, stored, locked, birth, from) in [
            (scanned(300, None), 300, false, 0, 200),
            (scanned(300, Some(280)), 300, true, 0, 280),
            (scanned(300, Some(280)), 300, false, 0, 200),
            (scanned(300, Some(150)), 300, true, 0, 200),
            (scanned(301, None), 289, false, 0, 189),
            (scanned(300, None), 300, false, 251, 250),
            (scanned(60, None), 60, false, 0, 0),
            (scanned(300, Some(295)), 289, true, 0, 289),
        ] {
            assert_eq!(back_to(&last, stored, locked, birth), from, "{last:?}");
        }
    }
}
