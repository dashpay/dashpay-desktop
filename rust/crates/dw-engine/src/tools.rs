//! Tools window (QT-040, QT-117, QT-143, QT-147, QT-148, IOS-113;
//! docs/contracts/m2-engine.md §2.4): node information, warnings, rescan
//! progress and abort, chain-data reset and birth-height edits.
//!
//! Values only a full node has (mempool size and usage, local addresses,
//! inbound connections) are `None` or empty: SPV never estimates them
//! (DESIGN-opus §1.14). Peer disconnect and ban need dash-spv's network
//! manager, which platform-wallet does not expose (upstream U2); those
//! calls return `NotImplemented`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dashcore::BlockHash;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::changeset::{PlatformWalletChangeSet, PlatformWalletPersistence};

use crate::chain_files::SetAside;
use crate::events::unix_now;
use crate::session::SPV_DIR;
use crate::{DashNetwork, EngineError, NetworkSession, WalletId};

/// Version of this engine (`CARGO_PKG_VERSION`).
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The user agent the SPV client announces to peers.
pub const USER_AGENT: &str = concat!("/dashpay-desktop:", env!("CARGO_PKG_VERSION"), "/");
/// File that exists while a session is open; found at open, it means the
/// previous session did not close cleanly.
pub(crate) const SESSION_MARKER: &str = ".session-open";

/// "Total: X (Enabled: Y)".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MasternodeCount {
    pub total: u32,
    pub enabled: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainLockInfo {
    pub height: u32,
    pub block_hash: String,
    pub block_time: Option<u64>,
}

/// dash-qt Tools → Information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    pub user_agent: String,
    pub data_dir: String,
    pub startup_time: u64,
    pub network: DashNetwork,
    pub connections_in: u32,
    pub connections_out: u32,
    pub local_addresses: Vec<String>,
    pub tip_height: Option<u32>,
    pub tip_time: Option<u64>,
    pub tip_hash: Option<String>,
    pub best_chainlock: Option<ChainLockInfo>,
    pub masternodes: Option<MasternodeCount>,
    pub evonodes: Option<MasternodeCount>,
    pub mempool_tx_count: Option<u32>,
    pub mempool_usage_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WarningCode {
    UncleanShutdown,
    SyncStalled,
    ClockSkew,
    PlatformContextUnavailable,
    PrereleaseBuild,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineWarning {
    pub code: WarningCode,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RescanProgress {
    pub from_height: u32,
    pub current_height: Option<u32>,
    pub target_height: Option<u32>,
    pub started_at: u64,
    /// The wallets still rescanning because an older build scanned them
    /// with narrow CoinJoin pools: their first open after the upgrade
    /// replays them once from their birth.
    pub upgrade_wallets: Vec<WalletId>,
}

/// Open wallets whose history starts below the first block header this
/// install stores ([`NetworkSession::history_gap`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryGap {
    /// The first stored header's height, where dash-spv's scans start.
    pub start_height: u32,
    /// The open wallets whose scan start is below it, in id order.
    pub wallets: Vec<WalletId>,
}

/// The wallets of `births` whose history starts below `start`: at their
/// birth, or at the network's HD floor `floor` when that is later (dash-spv
/// anchors no lower than it).
pub(crate) fn wallets_below_header_start(
    start: u32,
    floor: u32,
    births: impl IntoIterator<Item = (WalletId, u32)>,
) -> Vec<WalletId> {
    (births.into_iter())
        .filter(|(_, birth)| (*birth).max(floor) < start)
        .map(|(id, _)| id)
        .collect()
}

/// One wallet's part of a running rescan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WalletRescan {
    /// The filter checkpoint before the rescan; the rescan is done for the
    /// wallet once the checkpoint is back here.
    pub resume_height: u32,
    /// Latest checkpoint reported since the rescan started.
    pub reached: Option<u32>,
    /// The replay an upgrade owes ([`RescanProgress::upgrade_wallets`]).
    pub upgrade: bool,
}

/// What [`NetworkSession::rewind`] does besides storing the replay record.
#[derive(Debug, Clone, Copy)]
enum Rewind {
    /// Lowers the checkpoint: a rescan, an abandon's, Rebuild Index.
    Now,
    /// Only stores the record, ahead of the change that rewinds.
    Ahead,
    /// Resumes a stored replay to `target`, or to the stored checkpoint
    /// when that is above it and not one a fork left (`forked_from`).
    Resume { target: u32, forked_from: u32 },
}

/// A rescan the engine started and has not seen finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RescanState {
    pub from_height: u32,
    pub started_at: u64,
    pub wallets: BTreeMap<WalletId, WalletRescan>,
}

impl RescanState {
    pub(crate) fn finished(&self) -> bool {
        self.wallets
            .values()
            .all(|w| w.reached.unwrap_or(0) >= w.resume_height)
    }

    /// Whether `wallet` is in the rescan and not back yet.
    pub(crate) fn replaying(&self, wallet: &WalletId) -> bool {
        (self.wallets.get(wallet)).is_some_and(|w| w.reached.unwrap_or(0) < w.resume_height)
    }

    /// The wallets still rescanning for their upgrade's replay.
    fn upgrade_wallets(&self) -> Vec<WalletId> {
        (self.wallets.iter())
            .filter(|(_, w)| w.upgrade && w.reached.unwrap_or(0) < w.resume_height)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The lowest checkpoint among the wallets still rescanning.
    fn current_height(&self) -> Option<u32> {
        self.wallets
            .values()
            .filter(|w| w.reached.unwrap_or(0) < w.resume_height)
            .map(|w| w.reached)
            .min()
            .flatten()
    }

    /// A fork truncated the chain to `height`: `wallet`'s rescan is back
    /// at the new chain's height, not above it.
    pub(crate) fn truncate(&mut self, wallet: &WalletId, height: u32) -> bool {
        match self.wallets.get_mut(wallet) {
            Some(w) => {
                w.resume_height = w.resume_height.min(height);
                w.reached = w.reached.map(|r| r.min(height));
                true
            }
            None => false,
        }
    }

    /// Records a wallet's new checkpoint. Returns whether it belongs to the
    /// rescan.
    pub(crate) fn note_height(&mut self, wallet: &WalletId, height: u32) -> bool {
        match self.wallets.get_mut(wallet) {
            Some(w) => {
                w.reached = Some(height);
                true
            }
            None => false,
        }
    }
}

/// The version this build was released as. The release workflow passes its run's version as
/// `DW_BUILD_VERSION` (`0.1.0`, `0.1.0-rc.1`, `0.1.0-dev.57.g1a2b3c4`); a build without it (local,
/// tests, Nightly) is a dev build.
pub const BUILD_VERSION: &str = match option_env!("DW_BUILD_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};

/// Whether a build version is a test build, for dash-qt's "This is a pre-release test build"
/// warning. dash-qt shows it only when CLIENT_VERSION_IS_RELEASE is false. Only a build stamped
/// exactly this crate's X.Y.Z (a tagged vX.Y.Z, 0.x included) is a release; `-rc`, `-dev`, a
/// dry-run or odd tag (`0.1`, `0.2.0rc1`) and an unstamped build all warn.
pub(crate) fn is_test_build(version: &str) -> bool {
    version != ENGINE_VERSION
}

impl NetworkSession {
    /// The best chain height this session knows: SPV's header tip, or the
    /// highest height a wallet has processed (SPV reports its tip only after
    /// it started). `None` when neither is known.
    pub(crate) fn known_tip(&self) -> Option<u32> {
        let wallets = self
            .hub
            .wallets
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|w| w.tip())
            .max()
            .unwrap_or(0);
        let tip = self.hub.tracker().tip_height().unwrap_or(0).max(wallets);
        (tip > 0).then_some(tip)
    }

    /// The Information tab. In-memory read.
    pub fn node_info(&self) -> Result<NodeInfo, EngineError> {
        let _op = self.try_enter()?;
        let tracker = self.hub.tracker();
        let snapshot = tracker.snapshot();
        let (masternodes, evonodes) = match tracker.masternode_counts() {
            Some((m, e)) => (Some(m), Some(e)),
            None => (None, None),
        };
        drop(tracker);
        Ok(NodeInfo {
            user_agent: USER_AGENT.to_string(),
            data_dir: self.data_dir().to_string_lossy().into_owned(),
            startup_time: self.opened_at,
            network: self.network.clone(),
            connections_in: 0,
            connections_out: snapshot.connected_peers,
            local_addresses: Vec::new(),
            tip_height: snapshot.tip_height,
            tip_time: snapshot.tip_time,
            tip_hash: None,
            best_chainlock: self
                .hub
                .best_chainlock()
                .map(|(height, hash)| ChainLockInfo {
                    height,
                    block_hash: hash.to_string(),
                    block_time: None,
                }),
            masternodes,
            evonodes,
            mempool_tx_count: None,
            mempool_usage_bytes: None,
        })
    }

    /// Node warnings, most severe first. In-memory read.
    pub fn warnings(&self) -> Result<Vec<EngineWarning>, EngineError> {
        let _op = self.try_enter()?;
        let mut out = Vec::new();
        if self.unclean_previous {
            out.push(EngineWarning {
                code: WarningCode::UncleanShutdown,
                detail: "the previous session of this network did not close cleanly".into(),
            });
        }
        if let Some(since) = self.hub.tracker().stalled_for() {
            out.push(EngineWarning {
                code: WarningCode::SyncStalled,
                detail: format!("no sync progress for {since} s"),
            });
        }
        if !self.platform_context_ready() {
            out.push(EngineWarning {
                code: WarningCode::PlatformContextUnavailable,
                detail: "the trusted quorum service has not answered yet".into(),
            });
        }
        if is_test_build(BUILD_VERSION) {
            out.push(EngineWarning {
                code: WarningCode::PrereleaseBuild,
                detail: format!("build version {BUILD_VERSION}"),
            });
        }
        out.sort_by_key(|w| w.code);
        Ok(out)
    }

    /// The running rescan, `None` when none runs. A finished rescan is
    /// cleared here. In-memory read.
    pub fn rescan_progress(&self) -> Result<Option<RescanProgress>, EngineError> {
        let _op = self.try_enter()?;
        let mut guard = self.hub.rescan();
        if guard.as_ref().is_some_and(RescanState::finished) {
            *guard = None;
        }
        Ok(guard.as_ref().map(|r| RescanProgress {
            from_height: r.from_height,
            current_height: r.current_height(),
            // Done once its wallets are back at their checkpoints, not at
            // the network's tip.
            target_height: (r.wallets.values())
                .filter(|w| w.reached.unwrap_or(0) < w.resume_height)
                .map(|w| w.resume_height)
                .max(),
            started_at: r.started_at,
            upgrade_wallets: r.upgrade_wallets(),
        }))
    }

    /// Refuses a spend of `wallet_id`'s coins while a replay runs
    /// (0.1.x-bal §1). A rescan of any kind (the user's, an abandon's,
    /// platform-wallet's DIP-15 backfill after an unlock or in its DashPay
    /// sync loop) lowers key-wallet's filter checkpoint, and outputs spent
    /// above it read unspent until their spends replay. The checkpoint is
    /// read live; the replay is done back at the highest checkpoint seen
    /// (`WalletState::scan_target`: dash-spv advances it only past applied
    /// blocks), raised here to every live read, since the hub hears of a
    /// checkpoint late (a batch committed before a rewind, events a lagging
    /// subscriber of key-wallet's broadcast lost). Returns the checkpoint;
    /// called again with it as `floor` once the coins are selected, a rewind
    /// since refuses too. A rewind replayed back above `floor` by then is not
    /// seen: the network rejects what such a build spends twice. A fork
    /// truncation no event announced is applied first, so the target is
    /// not left above the chain (`SessionHub::detect_truncation`).
    pub(crate) async fn replay_guard(
        &self,
        wallet_id: WalletId,
        floor: u32,
    ) -> Result<u32, EngineError> {
        self.refuse_while_restored()?;
        self.refuse_until_taken_back(wallet_id)?;
        let replay = self.replay_wait(wallet_id, floor).await;
        self.hub.check_fork_spend(wallet_id)?;
        replay
    }

    /// A wallet that knows a block the network replaced, and could not be taken back
    /// for it at its load, may hold coins that are none any more, or offer one a
    /// payment spends: no rescan ends that, only a load that stores it. Asked by
    /// [`Self::replay_guard`], and where a masternode's kept inputs are signed.
    pub(crate) fn refuse_until_taken_back(&self, wallet: WalletId) -> Result<(), EngineError> {
        match self.live()?.store.forks.followed.not_taken_back(wallet) {
            false => Ok(()),
            true => Err(EngineError::Storage(
                "blocks the network replaced could not be taken out of the wallet".into(),
            )),
        }
    }

    /// [`Self::replay_guard`] without the money gate: what waits for a
    /// replay and moves no funds (the recovery scan).
    pub(crate) async fn replay_wait(
        &self,
        wallet_id: WalletId,
        floor: u32,
    ) -> Result<u32, EngineError> {
        let wallet = self.wallet(&wallet_id).await?;
        // The hub is written under the read lock, so a fork's truncation
        // (under the write lock) lowers the target after this raise.
        let state = crate::wallet_read::info_of(&wallet).await?;
        self.hub.observe_coins(wallet_id, &state.core_wallet);
        let live = state.core_wallet.synced_height();
        let (refused, target, loading) = self.hub.update_wallet_state(wallet_id, |s| {
            let target = s.scan_target;
            s.scan_target = s.scan_target.max(live);
            // A cancel sets its hold under the write lock, above which it
            // leaves the checkpoint: a read at or below it is a later rewind,
            // whose replay covers what the cancel skipped. A stale batch
            // event could not tell, so `update_heights` does not do this.
            s.note_rewind(live);
            let refused = match s.replay_cancelled {
                Some(_) => Some(EngineError::RescanInterrupted),
                None => {
                    (live < floor || s.replaying_at(live)).then_some(EngineError::RescanInProgress)
                }
            };
            (refused, target, s.loading)
        });
        // A wallet being opened has its replay resumed from its record.
        if live < target && !loading {
            self.record_seen_rewind(wallet_id, live, target, &state)
                .await;
        }
        refused.map_or(Ok(live), Err)
    }

    /// A rewind the guard reads that no replay record covers (platform-
    /// wallet's DashPay backfill, which lowers the checkpoint to its
    /// contacts' lowest funding height, payments.rs:179) is recorded from
    /// that floor, else from the birth height: the replay may have passed
    /// blocks since whose stores are not committed. A target above the
    /// known tip (a fork truncated the chain, its event not yet heard) is
    /// lowered to the tip.
    async fn record_seen_rewind(
        &self,
        wallet: WalletId,
        live: u32,
        target: u32,
        info: &platform_wallet::PlatformWalletInfo,
    ) {
        let Ok(session) = self.live() else {
            return;
        };
        session.replay.note_stale(wallet, target);
        let birth = info.core_wallet.birth_height().saturating_sub(1);
        let tip = self.hub.tracker().tip_height();
        let target = tip.map_or(target, |tip| target.min(tip)).max(live);
        let floor = || {
            let height_or_birth = |height| if height == 0 { birth } else { height };
            let contacts = (info.identity_manager.managed_identities())
                .flat_map(|m| m.dashpay().established_contacts().values())
                .map(|c| {
                    height_or_birth(c.outgoing_request.core_height_created_at)
                        .min(height_or_birth(c.incoming_request.core_height_created_at))
                })
                .min();
            match contacts {
                Some(funding) if funding <= live => funding,
                _ => birth,
            }
        };
        if let Err(e) = (session.replay)
            .note_seen(wallet, live, target, birth, floor)
            .await
        {
            tracing::warn!(error = %e, wallet = %wallet, "could not store the replay record");
        }
    }

    /// Lowers `wallet`'s filter checkpoint to `checkpoint`, as
    /// `spv_rescan_filters_blocking` (accessors.rs:851-875) does, storing
    /// its replay record first (`crate::replay_record`): a failed write
    /// leaves the checkpoint. The target is the checkpoint read under the
    /// same lock as the rewind (or the highest seen), so no store of a
    /// batch made before the rewind is above it. A wallet with a record is
    /// recorded even when not lowered. Returns the replay's target, `None`
    /// when the wallet is not loaded.
    pub(crate) async fn rewind_recorded(
        &self,
        manager: &crate::session::Manager,
        wallet: WalletId,
        checkpoint: u32,
    ) -> Result<Option<u32>, EngineError> {
        self.rewind(manager, wallet, checkpoint, Rewind::Now).await
    }

    /// Stores the record of a rewind of `wallet` to `checkpoint` that a
    /// change about to be stored makes (an abandon, Rebuild Index), before
    /// that change: [`Self::rewind_recorded`] lowers the checkpoint after it.
    /// Returns the replay's target, as that does.
    pub(crate) async fn record_rewind(
        &self,
        manager: &crate::session::Manager,
        wallet: WalletId,
        checkpoint: u32,
    ) -> Result<Option<u32>, EngineError> {
        self.rewind(manager, wallet, checkpoint, Rewind::Ahead)
            .await
    }

    async fn rewind(
        &self,
        manager: &crate::session::Manager,
        wallet: WalletId,
        checkpoint: u32,
        how: Rewind,
    ) -> Result<Option<u32>, EngineError> {
        let replay = self.live()?.replay;
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let Some(info) = wm.get_wallet_info_mut(&wallet.0) else {
            return Ok(None);
        };
        self.hub.detect_truncation(wallet, &info.core_wallet);
        // A resume reads its record under this lock, after every truncation
        // noted so far: one read before it may predate a fork.
        let (checkpoint, how) = match how {
            Rewind::Resume { .. } => match replay.get(wallet).await? {
                Some(r) if !r.cancelled => (
                    r.reached,
                    Rewind::Resume {
                        target: r.target,
                        forked_from: r.forked_from,
                    },
                ),
                _ => (checkpoint, how),
            },
            how => (checkpoint, how),
        };
        let current = info.core_wallet.synced_height();
        let lower = checkpoint < current;
        let target = self
            .record_locked(&replay, wallet, info, checkpoint, how)
            .await?;
        if matches!(how, Rewind::Ahead) {
            if lower {
                replay.note_pending(wallet, checkpoint);
            }
            return Ok(Some(target));
        }
        #[cfg(test)]
        if (replay.crash_after_write).swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err(EngineError::Internal("quit after the replay record".into()));
        }
        if lower {
            replay.note_stale(wallet, current);
            let before = info.core_wallet.account_generation();
            info.core_wallet.update_synced_height(checkpoint);
            let after = info.core_wallet.account_generation();
            replay.note_lowered(wallet, (before, current), (after, checkpoint));
            tracing::info!(wallet = %wallet, checkpoint, target, "rewound the filter checkpoint for a replay");
        }
        let flipped = self.hub.update_wallet_state(wallet, |s| {
            s.scan_target = match how {
                Rewind::Resume { .. } => target,
                Rewind::Now | Rewind::Ahead => s.scan_target.max(target),
            };
            if !lower {
                return false;
            }
            s.note_rewind(checkpoint);
            let catching_up = s.catching_up();
            s.synced_height = checkpoint;
            catching_up != s.catching_up()
        });
        if flipped {
            self.hub.pump.mark_balances(wallet);
        }
        // The scan is at or below `checkpoint` now: the end of its replay
        // has reprocessed the funding block of each coin given back that
        // waits from there (`crate::rescan_hold`).
        let from = checkpoint.min(current);
        replay.note_rewound(wallet, from);
        self.hub.history.with_wallet(wallet, |h| {
            for hold in h.rescan_holds.values_mut() {
                hold.armed |= hold.checkpoint >= from;
            }
        });
        Ok(Some(target))
    }

    /// [`Self::record_rewind`], for a caller that holds the manager's
    /// write lock and `wallet`'s info `info` under it. Returns the
    /// replay's target.
    pub(crate) async fn record_rewind_locked(
        &self,
        wallet: WalletId,
        info: &platform_wallet::PlatformWalletInfo,
        checkpoint: u32,
    ) -> Result<u32, EngineError> {
        let replay = self.live()?.replay;
        self.hub.detect_truncation(wallet, &info.core_wallet);
        let target = (self.record_locked(&replay, wallet, info, checkpoint, Rewind::Ahead)).await?;
        replay.note_ahead(wallet, checkpoint);
        // A filter batch in flight applied blocks above the scan: the
        // record covers them, so an open after a quit keeps the coins this
        // rewind holds until the scan is past them (#818).
        let processed = info.core_wallet.last_processed_height();
        if processed <= target {
            return Ok(target);
        }
        let current = info.core_wallet.synced_height();
        let birth = info.core_wallet.birth_height().saturating_sub(1);
        Ok(replay
            .note_rewind(wallet, checkpoint.min(current), processed, birth)
            .await?
            .target)
    }

    /// Stores the record of a rewind of `wallet`, whose info `info` the
    /// caller holds under the manager's write lock, to `checkpoint`.
    /// Returns the replay's target.
    async fn record_locked(
        &self,
        replay: &crate::replay_record::ReplayRecords,
        wallet: WalletId,
        info: &platform_wallet::PlatformWalletInfo,
        checkpoint: u32,
        how: Rewind,
    ) -> Result<u32, EngineError> {
        let current = info.core_wallet.synced_height();
        let birth = info.core_wallet.birth_height().saturating_sub(1);
        let target = match how {
            // platform-wallet stores the highest checkpoint: one above the
            // record's target is the replay's (a quit before its record
            // went), unless a fork left it there.
            Rewind::Resume {
                target,
                forked_from,
            } if current <= forked_from => target,
            Rewind::Resume { target, .. } => target.max(current),
            Rewind::Now | Rewind::Ahead => {
                if checkpoint >= current && replay.get(wallet).await?.is_none() {
                    return Ok(current);
                }
                current.max(self.hub.wallet_state(&wallet).map_or(0, |s| s.scan_target))
            }
        };
        Ok(replay
            .note_rewind(wallet, checkpoint.min(current), target, birth)
            .await?
            .target)
    }

    /// Resumes `wallet`'s stored replay as it is loaded, before
    /// SPV scans it: the checkpoint goes back to the record's start and
    /// spends wait for the record's target; a record from below the birth
    /// height lowers the birth to its start first. A cancelled replay is not
    /// resumed: its hold comes back, no lower than a rescan from the birth
    /// height rewinds to. A record that cannot be read, or a failed resume,
    /// holds spends until such a rescan; the record stays. The record is
    /// read again under the manager's lock, which a fork's truncation
    /// takes, before it is resumed or its hold published, so a fork in
    /// between lowers what is.
    pub(crate) async fn resume_replay(&self, manager: &crate::session::Manager, wallet: WalletId) {
        let Ok(live) = self.live() else {
            return;
        };
        let (birth, processed) = {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.get_wallet_info(&wallet.0)).map_or((0, 0), |i| {
                (
                    i.core_wallet.birth_height(),
                    i.core_wallet.last_processed_height(),
                )
            })
        };
        // From key-wallet's processed height, so a fork before the rewind's
        // lock is found under it (`SessionHub::detect_truncation`).
        self.hub.update_wallet_state(wallet, |s| {
            s.processed_height = s.processed_height.max(processed);
        });
        let floor = birth.saturating_sub(1);
        // Under the manager's lock, after the truncations found under it:
        // the hold's target is the record's then, and a fork after it
        // lowers the published one.
        let replay = &live.replay;
        let hold = |raise: bool| async move {
            let wm = manager.wallet_manager_arc();
            let wm = wm.write().await;
            if let Some(info) = wm.get_wallet_info(&wallet.0) {
                self.hub.detect_truncation(wallet, &info.core_wallet);
            }
            let raised = if raise {
                (replay.raise_hold(wallet, floor).await)
                    .inspect_err(|e| tracing::warn!(error = %e, wallet = %wallet, "could not store the replay hold at the birth height"))
                    .ok()
            } else {
                None
            };
            let (reached, target) = match replay.get(wallet).await {
                Ok(Some(r)) => (raised.unwrap_or(r.reached.max(floor)), r.target),
                Ok(None) => return,
                Err(e) => {
                    tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record: spends wait for a rescan from the birth height");
                    (floor, 0)
                }
            };
            self.hub.update_wallet_state(wallet, |s| {
                s.scan_target = s.scan_target.max(target);
                s.replay_cancelled = Some(s.replay_cancelled.map_or(reached, |h| h.min(reached)));
            });
            self.hub.mark_drops(wallet);
        };
        let record = match live.replay.get(wallet).await {
            Ok(Some(record)) => record,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record: spends wait for a rescan from the birth height");
                self.hub.update_wallet_state(wallet, |s| {
                    s.replay_cancelled = Some(s.replay_cancelled.map_or(floor, |h| h.min(floor)));
                });
                self.hub.mark_drops(wallet);
                return;
            }
        };
        #[cfg(test)]
        let pause = self.hub.pause_resume.lock().unwrap().take();
        #[cfg(test)]
        if let Some(pause) = pause {
            pause
                .reached
                .store(true, std::sync::atomic::Ordering::SeqCst);
            pause.release.notified().await;
        }
        if record.cancelled {
            hold(true).await;
            return;
        }
        // A replay from below the birth is a rescan from there whose lower
        // birth was not stored: dash-spv would never certify the wallet.
        if let Err(e) =
            (self.lower_birth_height(manager, wallet, record.reached.saturating_add(1))).await
        {
            tracing::warn!(error = %e, wallet = %wallet, "replay not resumed: its start below the birth height could not be stored; spends wait for a rescan");
            hold(false).await;
            return;
        }
        let resumed = (self.rewind(
            manager,
            wallet,
            record.reached,
            Rewind::Resume {
                target: record.target,
                forked_from: record.forked_from,
            },
        ))
        .await;
        match resumed {
            Ok(Some(target)) => {
                self.pause_publish().await;
                let upgrade = (self.upgrade_replay(wallet).await)
                    .is_some_and(|mark| crate::keys::is_upgrade_replay(&mark, &record));
                // The scan may have passed heights, or reached the target,
                // since the rewind: their events found no rescan to note.
                let wm = manager.wallet_manager_arc();
                let wm = wm.read().await;
                let scanned = wm
                    .get_wallet_info(&wallet.0)
                    .map(|i| i.core_wallet.synced_height());
                if scanned.is_none_or(|h| h < target) {
                    self.publish_replay(wallet, record.reached, target, upgrade, scanned);
                }
                drop(wm);
                let _ = self.hub.settle_rescan_holds(wallet, None);
            }
            Ok(None) => {
                tracing::warn!(wallet = %wallet, "replay not resumed: the wallet is not loaded");
                hold(false).await;
            }
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "replay not resumed: spends wait for a rescan");
                hold(false).await;
            }
        }
    }

    /// Shows `wallet`'s replay from above `reached` to `target` as a
    /// rescan: spends wait for it, so it reports progress and can be
    /// cancelled. `scanned` is key-wallet's synced height, read under the
    /// manager's lock: the scan's progress since the rewind.
    pub(crate) fn publish_replay(
        &self,
        wallet: WalletId,
        reached: u32,
        target: u32,
        upgrade: bool,
        scanned: Option<u32>,
    ) {
        self.hub.publish_rescan(|rescan| {
            if rescan.as_ref().is_some_and(RescanState::finished) {
                *rescan = None;
            }
            let state = rescan.get_or_insert_with(|| RescanState {
                from_height: reached.saturating_add(1),
                started_at: unix_now(),
                wallets: BTreeMap::new(),
            });
            state.from_height = state.from_height.min(reached.saturating_add(1));
            state.wallets.insert(
                wallet,
                WalletRescan {
                    resume_height: target,
                    reached: scanned.filter(|h| *h > reached),
                    upgrade,
                },
            );
        });
    }

    /// Tests: holds a rescan's publication while a pause is set.
    async fn pause_publish(&self) {
        #[cfg(test)]
        {
            let pause = self.hub.pause_publish.lock().unwrap().take();
            if let Some(pause) = pause {
                pause
                    .reached
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
    }

    /// `select` between [`Self::replay_guard`] and its second call.
    pub(crate) async fn replay_guarded<T, E: From<EngineError>>(
        &self,
        wallet_id: WalletId,
        select: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let guarded = self.replay_guard(wallet_id, 0).await?;
        let selected = select.await?;
        self.replay_guard(wallet_id, guarded).await?;
        Ok(selected)
    }

    /// Whether a rescan the engine started is still running.
    pub(crate) fn rescan_running(&self) -> bool {
        let mut guard = self.hub.rescan();
        if guard.as_ref().is_some_and(RescanState::finished) {
            *guard = None;
        }
        guard.is_some()
    }

    /// The app may be ended soon and hear no more of it (a phone put it in
    /// the background): what a running rescan has stored is noted now, so
    /// the next start goes on from there. Does not wait for it.
    pub fn keep_rescan_progress(&self) {
        if let Ok(live) = self.live() {
            live.replay
                .note(crate::replay_record::ReplayNote::Catchup(None));
        }
    }

    /// dash-qt `abortrescan`: every wallet's filter checkpoint goes back to
    /// where it was before the rescan (or stays where the rescan has got to
    /// when that is further), so the scan stops; what it found stays.
    /// `false` when no rescan ran.
    pub async fn cancel_rescan(self: &Arc<Self>) -> Result<bool, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let live = this.live()?;
            let manager = Arc::clone(&live.manager);
            let Some(state) = this.hub.rescan().take() else {
                return Ok(false);
            };
            if state.finished() {
                return Ok(false);
            }
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let mut cancels = Vec::new();
            for (id, w) in &state.wallets {
                if let Some(info) = wm.get_wallet_info(&id.0) {
                    this.hub.detect_truncation(*id, &info.core_wallet);
                    let current = info.core_wallet.synced_height();
                    // Never above the wallet's replay target, which a fork
                    // lowers.
                    let resume_height = (this.hub.wallet_state(id))
                        .map_or(w.resume_height, |s| w.resume_height.min(s.scan_target));
                    if current < resume_height {
                        cancels.push((*id, current, resume_height));
                    }
                }
            }
            // Each hold is stored before its checkpoint moves: one that
            // cannot be leaves the rescan running, as if not cancelled.
            let mut stored = Vec::new();
            for (id, current, resume_height) in &cancels {
                match live.replay.note_cancel(*id, *current, *resume_height).await {
                    Ok(old) => stored.push((*id, old)),
                    Err(e) => {
                        for (id, old) in stored {
                            if let Err(e) = live.replay.restore(id, old).await {
                                tracing::warn!(error = %e, wallet = %id, "could not put back the replay record of a failed cancel");
                            }
                        }
                        // No higher than the wallets' targets, which a
                        // fork since lowered.
                        this.hub.publish_rescan(|rescan| {
                            if rescan.is_none() {
                                *rescan = Some(state);
                            }
                        });
                        return Err(e);
                    }
                }
            }
            for (id, current, resume_height) in cancels {
                if let Some(info) = wm.get_wallet_info_mut(&id.0) {
                    this.hub.history.with_wallet(id, |h| h.fork_restores.cancel_rescan());
                    info.core_wallet.update_synced_height(resume_height);
                    // Under the lock that moved the checkpoint, so no
                    // spend reads it without the hold; the lowest of
                    // two cancels.
                    (this.hub).update_wallet_state(id, |s| {
                        s.replay_cancelled =
                            Some(s.replay_cancelled.map_or(current, |r| r.min(current)));
                    });
                }
            }
            // Counted under the lock: a rescan started after the cancel
            // rewinds under it, so it can't pass for the cancelled one.
            (this.hub.rescan_cancels).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(wm);
            for id in state.wallets.keys() {
                this.refresh_wallet_state(&manager, *id).await;
                this.hub.mark_drops(*id);
            }
            this.hub.pump.mark_sync();
            Ok(true)
        })
        .await
    }

    /// Open wallets whose history starts below the first stored header.
    /// While SPV runs, a scan still below that header waits for automatic
    /// backfill. Only a scan already past the gap warrants a reset notice.
    /// `resumes`: SPV is stopped for a while only, so the same holds.
    pub async fn history_gap(
        self: &Arc<Self>,
        resumes: bool,
    ) -> Result<Option<HistoryGap>, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            let dir = this.data_dir().join(SPV_DIR);
            let start = tokio::task::spawn_blocking(move || stored_header_start(&dir)).await??;
            let Some(start_height) = start else {
                return Ok(None);
            };
            let floor = {
                use dashcore::network::constants::NetworkExt;
                this.network.core_network().hd_wallet_sync_floor()
            };
            let syncing = resumes || this.platform_spv_state(&manager) != crate::SpvState::Stopped;
            let births: Vec<(WalletId, u32)> = {
                let wm = manager.wallet_manager_arc();
                let wm = wm.read().await;
                (manager.list_wallet_ids_blocking().into_iter())
                    .filter_map(|id| {
                        let info = wm.get_wallet_info(&id)?;
                        if syncing && info.core_wallet.synced_height() < start_height {
                            return None;
                        }
                        Some((WalletId(id), info.core_wallet.birth_height()))
                    })
                    .collect()
            };
            let wallets = wallets_below_header_start(start_height, floor, births);
            Ok((!wallets.is_empty()).then_some(HistoryGap {
                start_height,
                wallets,
            }))
        })
        .await
    }

    /// Sets the wallet's birth height in wallet.sqlite, then in memory.
    /// Returns its filter checkpoint.
    pub(crate) async fn store_birth_height(
        &self,
        wallet_id: WalletId,
        height: u32,
    ) -> Result<u32, EngineError> {
        let live = self.live()?;
        let manager = &live.manager;
        if manager.get_wallet(&wallet_id.0).await.is_none() {
            return Err(EngineError::WalletNotFound(wallet_id.to_string()));
        }
        // Stored first: a failed write leaves memory as it was, so a retry
        // cannot rewind against a birth that was never stored.
        #[cfg(test)]
        if crate::keys::fails_for(&FAIL_BIRTH_STORE, self.data_dir(), wallet_id) {
            return Err(EngineError::Storage("test: birth height not stored".into()));
        }
        let persister = Arc::clone(&live.persister);
        let network = self.network.core_network();
        tokio::task::spawn_blocking(move || {
            let changeset = PlatformWalletChangeSet {
                wallet_metadata: Some(platform_wallet::changeset::WalletMetadataEntry {
                    network,
                    // Not stored by the SQLite persister (it keys rows by the
                    // wallet id); the wallet's own id is the documented
                    // fallback.
                    wallet_group_id: wallet_id.0,
                    birth_height: height,
                }),
                ..Default::default()
            };
            persister.store(wallet_id.0, changeset)?;
            persister.flush(wallet_id.0)
        })
        .await?
        .map_err(|e| EngineError::Storage(format!("birth height: {e}")))?;
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm
            .get_wallet_info_mut(&wallet_id.0)
            .ok_or_else(|| EngineError::WalletNotFound(wallet_id.to_string()))?;
        info.core_wallet.metadata.birth_height = height;
        Ok(info.core_wallet.synced_height())
    }

    /// Lowers open wallet `id`'s birth height to `height` (stored and in
    /// memory) when it is above it: dash-spv scans no block below the
    /// earliest birth, and a wallet whose checkpoint sits below its own
    /// birth is never certified again, so a rewind below the birth goes
    /// after this.
    pub(crate) async fn lower_birth_height(
        &self,
        manager: &crate::session::Manager,
        id: WalletId,
        height: u32,
    ) -> Result<(), EngineError> {
        let birth = {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.get_wallet_info(&id.0)).map(|info| info.core_wallet.birth_height())
        };
        if birth.is_some_and(|birth| height < birth) {
            self.store_birth_height(id, height).await?;
            self.refresh_wallet_state(manager, id).await;
        }
        Ok(())
    }

    /// Rewinds the filter checkpoint of `wallets` to just below `start(id)`
    /// and records the rescan for `rescan_progress`. dash-spv never scans
    /// below a wallet's birth height, so a rescan from below it lowers the
    /// birth height to the rescan start (stored), as dash-qt's
    /// `rescanblockchain` scans from any height. `RescanInProgress` when one
    /// already runs. Caller holds the operation guard.
    pub(crate) async fn start_rescan(
        &self,
        wallets: Vec<WalletId>,
        from_height: u32,
        start: impl Fn(&WalletId) -> u32,
    ) -> Result<(), EngineError> {
        if self.rescan_running() {
            return Err(EngineError::RescanInProgress);
        }
        let manager = self.manager()?;
        let mut state = RescanState {
            from_height,
            started_at: unix_now(),
            wallets: BTreeMap::new(),
        };
        let mut planned = BTreeMap::new();
        {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            for id in &wallets {
                if let Some(info) = wm.get_wallet_info(&id.0) {
                    self.hub.detect_truncation(*id, &info.core_wallet);
                    let resume_height = info.core_wallet.synced_height();
                    // The checkpoint is the last scanned height.
                    let checkpoint = start(id).saturating_sub(1);
                    if checkpoint < resume_height {
                        planned.insert(*id, resume_height);
                    }
                }
            }
        }
        let mut fork_rescans = Vec::new();
        let mut failed = None;
        for id in wallets {
            let mut taken_in = BTreeSet::new();
            if self.upgrade_replay(id).await.is_some() {
                self.set_upgrade_replay(id, None).await;
            }
            let from = start(&id);
            let revision = self
                .hub
                .history
                .read_wallet(&id, |h| h.fork_restores.rescan_revision(from));
            // Its replay is stored before a lower birth is: a quit in
            // between leaves the rescan owed, not a birth below a checkpoint
            // that is trusted.
            let target = match async {
                let target = self
                    .record_rewind(&manager, id, from.saturating_sub(1))
                    .await?;
                if let Some(target) = target.filter(|_| planned.contains_key(&id)) {
                    taken_in = self.take_in_rescanned(id, from, target).await;
                }
                self.lower_birth_height(&manager, id, from).await?;
                self.rewind_recorded(&manager, id, from.saturating_sub(1))
                    .await
            }
            .await
            {
                Ok(target) => target,
                Err(err) => {
                    // The coins put in for the scan stay held until it can be.
                    if !taken_in.is_empty() {
                        self.hub.reads_again(&id, from.saturating_sub(1));
                    }
                    failed = Some(err);
                    break;
                }
            };
            if let Some(target) = target {
                let target = match planned.get(&id) {
                    Some(&resume_height) => {
                        let resume_height = resume_height.min(target);
                        state.wallets.insert(
                            id,
                            WalletRescan {
                                resume_height,
                                ..Default::default()
                            },
                        );
                        resume_height
                    }
                    None => target,
                };
                if let Some(revision) = revision {
                    fork_rescans.push((id, revision, target));
                }
            }
            self.hub.pump.mark_history(id, None);
        }
        if !state.wallets.is_empty() || !fork_rescans.is_empty() {
            self.pause_publish().await;
            // The scan may have passed heights since the rewind: their
            // events found no rescan to note.
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            for (id, w) in &mut state.wallets {
                let checkpoint = start(id).saturating_sub(1);
                w.reached = (wm.get_wallet_info(&id.0))
                    .map(|i| i.core_wallet.synced_height())
                    .filter(|h| *h > checkpoint);
            }
            let ids: Vec<WalletId> = state.wallets.keys().copied().collect();
            self.hub.publish_rescan(|rescan| {
                for (id, revision, target) in fork_rescans {
                    self.hub
                        .history
                        .with_wallet(id, |h| h.fork_restores.start_rescan(revision, target));
                }
                if !state.wallets.is_empty() {
                    *rescan = Some(state);
                }
            });
            drop(wm);
            for id in ids {
                let _ = self.hub.settle_rescan_holds(id, None);
            }
            self.hub.pump.mark_sync();
        } else if failed.is_none() {
            self.hub.pump.mark_sync();
        }
        if let Some(err) = failed {
            return Err(err);
        }
        Ok(())
    }

    /// QT-148 "Rebuild Index" equivalent: deletes the SPV chain data, as a
    /// whole or not at all ([`crate::chain_files`]), and
    /// keeps wallets, vault and app data, but for the drops' spend notes. SPV must be stopped, no wallet
    /// mixing or with a session open (`MixingActive`), and no signed
    /// round's inputs held (`InputsHeld`): the reset would hide that
    /// round's transaction from the wallet. Mixing does not start while it
    /// runs. Every
    /// wallet's filter checkpoint goes back below its birth height, so the
    /// next `start_spv` syncs headers again and rescans each wallet.
    pub async fn reset_chain_data(self: &Arc<Self>) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            let _lifecycle = this.platform.lifecycle.lock().await;
            if this.platform_spv_state(&manager) != crate::SpvState::Stopped {
                return Err(EngineError::SpvRunning);
            }
            // A client whose stop ran out of time reads as stopped while it
            // still saves: waited for, as it would make a new folder with
            // only what it had not saved yet.
            manager.spv().stop().await?;
            this.hub.end_rebroadcast_holds();
            // Refused before any replay record is stored.
            this.expire_all_held();
            let _coinjoin = this.coinjoin.claim_reset()?;
            // No wallet opens or closes between the two lists below.
            let _wallets = this.wallet_lifecycle.hold().await;
            let wallets: Vec<(WalletId, u32)> = (manager.list_wallet_ids_blocking().into_iter())
                .map(|id| {
                    let wallet = WalletId(id);
                    let birth = this.hub.wallet_state(&wallet).map_or(0, |s| s.birth_height);
                    (wallet, birth.saturating_sub(1))
                })
                .collect();
            // Aside first: a refused rename (a file held open) has stored and
            // deleted nothing. Deleted only once every record is stored.
            let dir = this.data_dir().to_path_buf();
            let aside = tokio::task::spawn_blocking({
                let dir = dir.clone();
                move || SetAside::take(&dir, || Ok(()))
            })
            .await??;
            crate::chain_files::cut(&dir, "chain_reset.aside")?;
            if let Err(e) = this.record_reset(&manager, &wallets).await {
                if let Some(aside) = aside {
                    tokio::task::spawn_blocking(move || aside.put_back()).await?;
                }
                return Err(e);
            }
            crate::chain_files::cut(&dir, "chain_reset.stored")?;
            // An error leaves the chain data as it was; the records stored
            // for its reset then have the wallets scanned again below.
            let deleted = match aside {
                Some(aside) => tokio::task::spawn_blocking(move || aside.delete()).await?,
                None => Ok(()),
            };
            // Its blocks are fetched again, and kept again if still needed.
            (manager.wallet_manager_arc().write().await).clear_awaiting_chain_lock();
            *this.hub.rescan() = None;
            this.hub.tracker().reset();
            for (wallet, checkpoint) in wallets {
                this.rewind_recorded(&manager, wallet, checkpoint).await?;
                this.refresh_wallet_state(&manager, wallet).await;
                this.hub.pump.mark_history(wallet, None);
                this.hub.pump.mark_balances(wallet);
            }
            this.hub.pump.mark_sync();
            Ok(deleted?)
        })
        .await
    }

    /// What a reset stores before the chain data goes: each wallet's replay,
    /// and no spend note, as those are proven against the header chain it
    /// deletes (#749, Q81b S3).
    async fn record_reset(
        &self,
        manager: &crate::session::Manager,
        wallets: &[(WalletId, u32)],
    ) -> Result<(), EngineError> {
        for (wallet, checkpoint) in wallets {
            let _ = self.record_rewind(manager, *wallet, *checkpoint).await?;
        }
        self.record_closed_rewinds(|_, birth| Some(birth.saturating_sub(1)))
            .await?;
        let every: Vec<WalletId> = (wallets.iter().map(|(w, _)| *w))
            .chain(self.live()?.store.unloaded().into_iter().map(WalletId))
            .collect();
        self.appdb_op(move |db| {
            (every.iter()).try_for_each(|w| {
                // Each is scanned again from its birth, on whatever chain comes.
                let scope = dw_appdb::local_scope(&w.to_string());
                db.set_setting(&scope, crate::scanned_block::KEY, None)?;
                db.set_setting(&scope, crate::scanned_before::KEY, None)?;
                crate::tx_actions::forget_spend_notes(db, *w)
            })
        })
        .await
    }

    /// The replay record of a rewind of each closed wallet to the checkpoint
    /// `back_to` says from its stored one and its birth height: its next open
    /// rescans it from there. Returns how many it lowers.
    pub(crate) async fn record_closed_rewinds(
        &self,
        back_to: impl Fn(u32, u32) -> Option<u32>,
    ) -> Result<usize, EngineError> {
        let live = self.live()?;
        let mut lowered = 0;
        for id in live.store.unloaded() {
            let db_path = self.data_dir().join(crate::session::WALLET_DB_FILE);
            let (synced, birth) =
                tokio::task::spawn_blocking(move || crate::store::stored_heights(&db_path, &id))
                    .await?
                    .map_err(|e| EngineError::Storage(format!("the stored checkpoint: {e}")))?;
            let birth = birth.unwrap_or(0);
            let Some((synced, checkpoint)) = synced
                .and_then(|s| Some((s, back_to(s, birth)?)))
                .filter(|(s, checkpoint)| s > checkpoint)
            else {
                continue;
            };
            (live.replay)
                .note_rewind(WalletId(id), checkpoint, synced, birth.saturating_sub(1))
                .await?;
            lowered += 1;
        }
        Ok(lowered)
    }

    /// IOS-113 "edit birth height": stores `height` as the wallet's birth
    /// height (wallet.sqlite and memory). Lower than the filter checkpoint:
    /// a rescan of this wallet from `height` is stored first, then
    /// scheduled; `RescanInProgress` while one runs. Above the known tip:
    /// `HeightOutOfRange`.
    pub async fn set_birth_height(
        self: &Arc<Self>,
        wallet_id: WalletId,
        height: u32,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let live = this.live()?;
            this.require_wallet(&wallet_id)?;
            // Without a known tip the height cannot be checked.
            if this.known_tip().is_some_and(|tip| height > tip) {
                return Err(EngineError::HeightOutOfRange(height));
            }
            // A lower birth than the checkpoint owes a rescan from it: no
            // second rescan is started, and the replay is stored before the
            // birth, so a quit in between leaves it owed.
            let checkpoint = height.saturating_sub(1);
            let synced = {
                let wm = live.manager.wallet_manager_arc();
                let wm = wm.read().await;
                (wm.get_wallet_info(&wallet_id.0)).map_or(0, |i| i.core_wallet.synced_height())
            };
            if checkpoint < synced {
                if this.rescan_running() {
                    return Err(EngineError::RescanInProgress);
                }
                (this.prepare_rescan(&live.manager, wallet_id, Some(checkpoint))).await?;
                this.record_rewind(&live.manager, wallet_id, checkpoint)
                    .await?;
            }
            let synced = this.store_birth_height(wallet_id, height).await?;
            this.refresh_wallet_state(&live.manager, wallet_id).await;
            if checkpoint < synced {
                this.start_rescan(vec![wallet_id], height, |_| height)
                    .await?;
            }
            this.hub.pump.mark_balances(wallet_id);
            Ok(())
        })
        .await
    }
}

/// Counts of regular masternodes and evonodes in a masternode list.
pub(crate) fn count_masternodes(
    list: &[platform_wallet::masternode::MasternodeListSummary],
) -> (MasternodeCount, MasternodeCount) {
    let mut mn = MasternodeCount {
        total: 0,
        enabled: 0,
    };
    let mut evo = mn;
    for entry in list {
        let bucket = if entry.is_evonode { &mut evo } else { &mut mn };
        bucket.total += 1;
        if entry.is_valid {
            bucket.enabled += 1;
        }
    }
    (mn, evo)
}

/// Keeps the higher of two ChainLocks.
pub(crate) fn better_chainlock(
    current: Option<(u32, BlockHash)>,
    new: (u32, BlockHash),
) -> Option<(u32, BlockHash)> {
    match current {
        Some(c) if c.0 >= new.0 => Some(c),
        _ => Some(new),
    }
}

/// The height of the first block header dash-spv stores under `spv_dir`:
/// the first slot of the lowest header segment that is not an empty slot.
/// `None` when no header is stored. Backfill can lower the start.
/// dash-spv replaces a segment file whole (a
/// temporary `.segment_….tmp` renamed over it), so this reads a whole file
/// while SPV runs too.
pub(crate) fn stored_header_start(spv_dir: &std::path::Path) -> std::io::Result<Option<u32>> {
    // dash-spv's `Persistable for HashedBlockHeader` (storage/segments.rs):
    // 10,000 slots of 112 bytes, an 80-byte header and its hash; an empty
    // slot holds a header of version `i32::MAX` and every other byte 0xFF.
    const SLOTS: u32 = 10_000;
    const SLOT_BYTES: usize = 112;
    let dir = spv_dir.join("block_headers");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut lowest: Option<(u32, std::path::PathBuf)> = None;
    for entry in entries {
        let entry = entry?;
        // dash-spv's layout names segments with six digits or more; files
        // of its older four-digit layout are migrated when SPV opens them.
        let id = (entry.file_name().to_str()).and_then(|name| {
            let digits = name.strip_prefix("segment_")?.strip_suffix(".dat")?;
            if digits.len() < 6 {
                return None;
            }
            digits.parse::<u32>().ok()
        });
        if let Some(id) = id
            && lowest.as_ref().is_none_or(|(l, _)| id < *l)
        {
            lowest = Some((id, entry.path()));
        }
    }
    let Some((id, path)) = lowest else {
        return Ok(None);
    };
    let mut empty = [0xFF_u8; 80];
    empty[..4].copy_from_slice(&i32::MAX.to_le_bytes());
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        // Deleted since it was listed: dash-spv cleared its store.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let first = (bytes.as_chunks::<SLOT_BYTES>().0.iter()).position(|slot| slot[..80] != empty);
    Ok(first.and_then(|offset| id.checked_mul(SLOTS)?.checked_add(offset as u32)))
}

/// Tests: stores `count` copies of the regtest genesis header from `height`
/// under `spv_dir`, as dash-spv does.
#[cfg(test)]
pub(crate) async fn store_test_headers(spv_dir: &std::path::Path, height: u32, count: usize) {
    use dash_spv::test_utils::{
        BlockHeaderStorage, PersistentBlockHeaderStorage, PersistentStorage,
    };
    let header = dashcore::blockdata::constants::genesis_block(dashcore::Network::Regtest).header;
    let headers = vec![dash_spv::types::HashedBlockHeader::from(header); count];
    let mut storage = PersistentBlockHeaderStorage::open(spv_dir).await.unwrap();
    storage
        .store_headers_at_height(&headers, height)
        .await
        .unwrap();
    storage.persist(spv_dir).await.unwrap();
}

/// Tests: wallets whose birth height cannot be stored.
#[cfg(test)]
pub(crate) static FAIL_BIRTH_STORE: crate::keys::WalletFaults = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
mod tests {
    use super::*;

    /// A wallet is reported only when its history starts below the stored
    /// headers: from its birth, or from the HD floor when that is later.
    #[test]
    fn wallets_below_the_header_start_count_from_their_birth_or_the_floor() {
        let (a, b, c) = (WalletId([1; 32]), WalletId([2; 32]), WalletId([3; 32]));
        let births = [(a, 0), (b, 300_000), (c, 500_000)];
        assert_eq!(wallets_below_header_start(400_000, 227_121, births), [a, b]);
        assert_eq!(wallets_below_header_start(200_000, 227_121, births), []);
        assert_eq!(wallets_below_header_start(500_000, 0, births), [a, b]);
        assert_eq!(wallets_below_header_start(0, 0, births), []);
    }

    /// The start height read from dash-spv's files is the one dash-spv
    /// reads back, for headers stored at a checkpoint, in a later segment
    /// and across two segments, and none for an empty or missing store.
    #[test]
    fn the_stored_header_start_is_the_one_dash_spv_reads() {
        use dash_spv::test_utils::{
            BlockHeaderStorage, PersistentBlockHeaderStorage, PersistentStorage,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        for height in [0, 9_999, 200_000, 1_234_567] {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(stored_header_start(dir.path()).unwrap(), None);
            let read = rt.block_on(async {
                store_test_headers(dir.path(), height, 2).await;
                let reopened = PersistentBlockHeaderStorage::open(dir.path())
                    .await
                    .unwrap();
                reopened.get_start_height().await
            });
            assert_eq!(read, Some(height));
            assert_eq!(
                stored_header_start(dir.path()).unwrap(),
                read,
                "at {height}"
            );
        }
    }

    #[test]
    fn rescan_state_finishes_when_every_wallet_is_back() {
        let a = WalletId([1; 32]);
        let b = WalletId([2; 32]);
        let mut s = RescanState {
            from_height: 10,
            started_at: 0,
            wallets: BTreeMap::from([
                (
                    a,
                    WalletRescan {
                        resume_height: 100,
                        reached: None,
                        upgrade: false,
                    },
                ),
                (
                    b,
                    WalletRescan {
                        resume_height: 50,
                        reached: None,
                        upgrade: false,
                    },
                ),
            ]),
        };
        assert!(!s.finished());
        assert_eq!(s.current_height(), None);
        assert!(s.note_height(&a, 40));
        assert!(s.note_height(&b, 30));
        assert_eq!(s.current_height(), Some(30));
        s.note_height(&b, 50);
        assert_eq!(s.current_height(), Some(40), "b is done");
        assert!(!s.note_height(&WalletId([3; 32]), 1));
        s.note_height(&a, 120);
        assert!(s.finished());
    }

    #[test]
    fn test_qt_040_test_build_rule() {
        assert!(!is_test_build(ENGINE_VERSION));
        for v in ["-rc.1", "-dev.57.g1a2b3c4", "-dev", ".1", "rc1"] {
            assert!(is_test_build(&format!("{ENGINE_VERSION}{v}")), "{v}");
        }
        for v in ["", "0.1", "0.0.0-rel1", "foo", "9.9.9"] {
            assert!(is_test_build(v), "{v}");
        }
        if option_env!("DW_BUILD_VERSION").is_none() {
            assert_eq!(BUILD_VERSION, concat!(env!("CARGO_PKG_VERSION"), "-dev"));
        }
    }

    #[test]
    fn chainlock_keeps_the_highest() {
        let h = |n| BlockHash::from_byte_array([n; 32]);
        let c = better_chainlock(None, (10, h(1)));
        let c = better_chainlock(c, (9, h(2)));
        assert_eq!(c, Some((10, h(1))));
        assert_eq!(better_chainlock(c, (11, h(3))), Some((11, h(3))));
    }
}
