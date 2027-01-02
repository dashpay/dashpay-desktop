//! In-memory sync state: the snapshot behind `sync_snapshot`, `peers` and
//! the `Sync` event. Fed by dash-spv callbacks; read without I/O.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dash_spv::network::NetworkEvent;
use dash_spv::{ProgressPercentage, SyncProgress, SyncState};

use crate::standstill::WaitsFor;

/// SPV made no progress for this long while not caught up (IOS-023).
pub const STALL_AFTER: Duration = Duration::from_secs(45);

/// dash-spv sync phases, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncPhase {
    Headers,
    FilterHeaders,
    Filters,
    Masternodes,
}

/// Progress of one phase. Heights are `None` until dash-spv reports the phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPhaseProgress {
    pub phase: SyncPhase,
    pub current_height: Option<u32>,
    pub target_height: Option<u32>,
    pub done: bool,
}

/// The wallets' look through the blocks, while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    /// The last block that needed no look when this scan began.
    pub from_height: u32,
    /// How far the look has come. Ahead of what is stored: dash-spv stores
    /// up to [`SCAN_WINDOW`] blocks at once, after many minutes in a wallet
    /// with many transactions.
    pub height: u32,
    pub target_height: u32,
    /// Blocks read for the wallets since SPV started.
    pub blocks_read: u32,
    /// It is below blocks this session had looked at already: a rescan, or a
    /// new contact's addresses.
    pub went_back: bool,
    pub running_secs: u64,
}

/// The stored chain data is read through before SPV runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataCheck {
    /// Of the app's own look (`chain_gaps`), at the first start after an
    /// update or when a file is missing; `None` for dash-spv's check, which
    /// says nothing of its way.
    pub percent: Option<u8>,
}

/// How long the check of the stored data runs before it is reported: most
/// are over by then.
pub(crate) const CHECK_QUIET: Duration = Duration::from_secs(2);

/// A check of the stored data that has not come further for this long hangs:
/// it does with every file. dash-spv, which then opens them, tells of none and
/// has this long for all.
pub const CHECK_STUCK: Duration = Duration::from_secs(300);

/// Whole-network sync state. Raw values; damping is the host's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSnapshot {
    pub running: bool,
    /// Set while `running` is not yet, once it takes [`CHECK_QUIET`].
    pub checking: Option<DataCheck>,
    /// One row per phase, in [`SyncPhase`] order. The filters' height is
    /// [`ScanProgress::height`] while the scan runs.
    pub phases: Vec<SyncPhaseProgress>,
    /// `None` until the look begins, and once it is through.
    pub scan: Option<ScanProgress>,
    /// The phase dash-spv is working on; `None` when idle or caught up.
    pub active_phase: Option<SyncPhase>,
    /// Best stored header height.
    pub tip_height: Option<u32>,
    /// Block time of the best stored header, UNIX seconds.
    pub tip_time: Option<u64>,
    /// Height of the best validated ChainLock.
    pub chainlock_height: Option<u32>,
    pub connected_peers: u32,
    /// How many peers have connected so far, those gone since included.
    pub peer_arrivals: u64,
    /// dash-spv reached its steady state. See [`caught_up`].
    pub caught_up: bool,
    /// Seconds since the last progress, of the sync while it is not caught up
    /// or of `checking`; `None` while dash-spv rewrites the stored data.
    pub seconds_since_progress: Option<u64>,
    /// Connected, also with short breaks while the block headers are still to
    /// come, those or else the wallet's own part of the sync has not moved for
    /// [`crate::standstill::STUCK_AFTER`]; for
    /// [`crate::standstill::STUCK_AFTER_OLDER`] while older filter headers are
    /// missing.
    pub stuck: bool,
}

/// A connected SPV peer. dash-spv reports only addresses, so every other
/// field is `None` until upstream U2 exposes per-peer data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub address: String,
    pub user_agent: Option<String>,
    pub protocol_version: Option<u32>,
    pub best_height: Option<u32>,
    pub ping_ms: Option<u32>,
    /// UNIX seconds this engine first saw the connection.
    pub connected_since: Option<u64>,
    pub inbound: bool,
    pub bytes_sent: Option<u64>,
    pub bytes_received: Option<u64>,
}

/// Where a rescan starts (QT-117, QT-148, IOS-113).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RescanFrom {
    /// Each wallet's own birth height.
    WalletBirth,
    Genesis,
    Height(u32),
}

/// One phase as read from dash-spv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhaseReading {
    state: SyncState,
    current: u32,
    target: u32,
    missing_below: u32,
}

impl PhaseReading {
    fn of<P: ProgressPercentage>(state: SyncState, p: &P) -> Self {
        Self {
            state,
            current: p.current_height(),
            target: p.target_height(),
            missing_below: p.missing_below(),
        }
    }

    fn covered(self) -> u32 {
        self.current.saturating_sub(self.missing_below)
    }

    /// A phase is done when dash-spv says `Synced`, or when it idles in
    /// `WaitForEvents` with its target reached. The second case is dash-spv's
    /// steady state once fully synced (the iOS gotcha: a synced client sits
    /// in `WaitForEvents` at ≈ 1.0 progress, not in `Synced`).
    fn done(&self) -> bool {
        match self.state {
            SyncState::Synced => true,
            SyncState::WaitForEvents => self.target > 0 && self.current >= self.target,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Readings {
    headers: Option<PhaseReading>,
    filter_headers: Option<PhaseReading>,
    filters: Option<PhaseReading>,
    masternodes: Option<PhaseReading>,
    /// `Blocks` has no target; only its state matters for `caught_up`.
    blocks_state: Option<SyncState>,
    blocks_processed: u32,
    last_block: u32,
    overall: SyncState,
    chainlock_height: Option<u32>,
}

impl Readings {
    fn from_progress(p: &SyncProgress) -> Self {
        Self {
            headers: p
                .headers()
                .ok()
                .map(|h| PhaseReading::of(h.state(), h))
                // The stored tip, not tip + buffered: heights the UI shows
                // must be stored headers.
                .map(|mut r| {
                    if let Ok(h) = p.headers() {
                        r.current = h.tip_height();
                    }
                    r
                }),
            filter_headers: p
                .filter_headers()
                .ok()
                .map(|f| PhaseReading::of(f.state(), f)),
            filters: p.filters().ok().map(|f| PhaseReading {
                state: f.state(),
                current: f.committed_height(),
                target: f.target_height(),
                missing_below: 0,
            }),
            masternodes: p.masternodes().ok().map(|m| PhaseReading {
                state: m.state(),
                current: m.current_height(),
                target: m.target_height(),
                missing_below: 0,
            }),
            blocks_state: p.blocks().ok().map(|b| b.state()),
            blocks_processed: p.blocks().map_or(0, |b| b.processed()),
            last_block: p.blocks().map_or(0, |b| b.last_processed()),
            overall: p.state(),
            chainlock_height: p
                .chainlocks()
                .ok()
                .map(|c| c.best_validated_height())
                .filter(|h| *h > 0),
        }
    }

    fn heights(&self) -> [u32; 4] {
        [
            self.headers.map_or(0, PhaseReading::covered),
            self.filter_headers.map_or(0, PhaseReading::covered),
            self.filters.map_or(0, |r| r.current),
            self.masternodes.map_or(0, |r| r.current),
        ]
    }
}

/// How many filter headers below the first stored one are missing.
fn older_missing(r: &Readings) -> u32 {
    r.filter_headers.map_or(0, |f| f.missing_below)
}

/// Whether dash-spv is caught up with the network.
///
/// `SyncProgress::is_synced` is true only when every manager says `Synced`.
/// A fully synced dash-spv instead parks its managers in `WaitForEvents`
/// with progress ≈ 1.0, so that state counts as caught up when every phase
/// that has reported is at its target and none is syncing or waiting for
/// connections. Headers must have reported: an idle client that has not
/// started is not caught up.
fn caught_up(r: &Readings) -> bool {
    if r.headers.is_some_and(|h| h.missing_below > 0)
        || r.filter_headers.is_some_and(|h| h.missing_below > 0)
    {
        return false;
    }
    if matches!(r.overall, SyncState::Synced) {
        return true;
    }
    if !matches!(r.overall, SyncState::WaitForEvents) || r.headers.is_none() {
        return false;
    }
    let phases_done = [r.headers, r.filter_headers, r.filters, r.masternodes]
        .into_iter()
        .flatten()
        .all(|p| p.done());
    let blocks_idle = r
        .blocks_state
        .is_none_or(|s| matches!(s, SyncState::Synced | SyncState::WaitForEvents));
    phases_done && blocks_idle
}

/// How far past the stored height dash-spv works: 16 batches of 5,000 blocks
/// (`MAX_LOOKAHEAD_BATCHES`, `BATCH_PROCESSING_SIZE`).
const SCAN_WINDOW: u32 = 80_000;

/// The scan under way ([`ScanProgress`]).
#[derive(Debug, Clone, Copy)]
struct Scan {
    from: u32,
    height: u32,
    since: Instant,
}

impl Scan {
    fn at(committed: u32) -> Self {
        Self {
            from: committed,
            height: committed,
            since: Instant::now(),
        }
    }

    /// A block at `height` was read, with the scan stored to `filters`.
    fn read(&mut self, height: u32, filters: PhaseReading, went_back_from: Option<u32>) {
        let reach = (filters.current.saturating_add(SCAN_WINDOW)).min(filters.target);
        let reach = went_back_from.map_or(reach, |from| reach.min(from));
        if height <= reach {
            self.height = self.height.max(height);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerEntry {
    connected_since: u64,
}

#[derive(Debug, Clone, Copy)]
struct Checking {
    /// Which check it is ([`SyncTracker::check_number`]).
    number: u64,
    since: Instant,
    /// Tests: on top of that, as the clock of a machine just started does not
    /// reach that far back.
    aged: Duration,
    /// How old it was when it last came further.
    moved: Duration,
    check: DataCheck,
    opening: Option<Opening>,
}

impl Checking {
    fn age(&self) -> Duration {
        self.since.elapsed() + self.aged
    }

    /// How long it has not come further.
    fn still(&self) -> Duration {
        self.age().saturating_sub(self.moved)
    }
}

/// dash-spv opens the stored data, of which it reports no progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    /// It reads the files.
    Read,
    /// It writes them anew, or deletes them, and cut short it deletes all of
    /// them: never said to hang.
    Rewrite,
}

/// Sync state of one session.
#[derive(Debug)]
pub(crate) struct SyncTracker {
    running: bool,
    /// The run ended by itself, reported by dash-spv; its client stays.
    failed: bool,
    /// The check of the stored data.
    checking: Option<Checking>,
    checks: u64,
    readings: Readings,
    tip_time: Option<u64>,
    /// Height `tip_time` belongs to.
    tip_time_height: Option<u32>,
    peers: BTreeMap<SocketAddr, PeerEntry>,
    peer_arrivals: u64,
    filters_verified: u32,
    filters_stored: u32,
    blocks_downloaded: u32,
    scan: Option<Scan>,
    /// The height the scan was at when it went back below it, until it has
    /// passed it. The abandoned scan's blocks are still queued, all above:
    /// they say nothing of where the new one is.
    went_back_from: Option<u32>,
    /// The blocks read since dash-spv's last count: it reports none while it
    /// works through stored ones.
    blocks_since: u32,
    blocks_read: u32,
    last_block_read: Option<u32>,
    last_progress: Instant,
    stall_notified: bool,
    standstill: crate::standstill::Standstill,
    /// The block headers that wait to be stored, less those missing below the
    /// first stored one.
    headers_waiting: i64,
    /// Block headers were being downloaded when they were last reported with a peer.
    headers_open: bool,
    /// Masternode and evonode counts of the synced list, with the
    /// masternode-phase height they were read at.
    masternode_counts: Option<(crate::MasternodeCount, crate::MasternodeCount)>,
    masternode_counts_height: Option<u32>,
}

impl Default for SyncTracker {
    fn default() -> Self {
        Self {
            running: false,
            failed: false,
            checking: None,
            checks: 0,
            readings: Readings::default(),
            tip_time: None,
            tip_time_height: None,
            peers: BTreeMap::new(),
            peer_arrivals: 0,
            filters_verified: 0,
            filters_stored: 0,
            blocks_downloaded: 0,
            scan: None,
            went_back_from: None,
            blocks_since: 0,
            blocks_read: 0,
            last_block_read: None,
            last_progress: Instant::now(),
            stall_notified: false,
            standstill: Default::default(),
            headers_waiting: 0,
            headers_open: false,
            masternode_counts: None,
            masternode_counts_height: None,
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl SyncTracker {
    /// A check of the stored data begins.
    pub(crate) fn check_begins(&mut self) {
        self.checks += 1;
        self.checking = Some(Checking {
            number: self.checks,
            since: Instant::now(),
            aged: Duration::ZERO,
            moved: Duration::ZERO,
            check: DataCheck { percent: None },
            opening: None,
        });
    }

    /// The check of the stored data ended.
    pub(crate) fn check_ends(&mut self) {
        self.checking = None;
    }

    /// The check that began last, for [`Self::check_moved`].
    pub(crate) fn check_number(&self) -> u64 {
        self.checks
    }

    /// The check's last part begins, dash-spv's own.
    pub(crate) fn check_opens(&mut self, opening: Opening) {
        if let Some(checking) = &mut self.checking {
            checking.moved = checking.age();
            checking.check = DataCheck { percent: None };
            checking.opening = Some(opening);
        }
    }

    /// Tests: the check began, and last moved, `ago`.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn checking_since(&mut self, ago: Duration) {
        if let Some(checking) = &mut self.checking {
            (checking.aged, checking.moved) = (ago, Duration::ZERO);
        }
    }

    /// dash-spv has read the stored data for [`CHECK_STUCK`]: nothing ends
    /// that, and a close waits for it before all else.
    pub(crate) fn opening_hangs(&self) -> bool {
        (self.checking).is_some_and(|checking| {
            checking.opening == Some(Opening::Read) && checking.still() >= CHECK_STUCK
        })
    }

    /// The look of check `number` came as far as `check` says. One that was
    /// given up may still say so once: during a later check, that is nothing.
    pub(crate) fn check_moved(&mut self, number: u64, check: DataCheck) {
        if let Some(checking) = &mut self.checking
            && checking.number == number
        {
            checking.moved = checking.age();
            checking.check = check;
        }
    }

    /// SPV runs, as the session last said.
    pub(crate) fn running(&self) -> bool {
        self.running
    }

    /// dash-spv's run failed: nothing syncs until it is started again.
    /// Returns whether the snapshot changed.
    pub(crate) fn set_failed(&mut self) -> bool {
        !std::mem::replace(&mut self.failed, true) && self.running
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed
    }

    /// SPV started or stopped. Returns whether the snapshot changed.
    pub(crate) fn set_running(&mut self, running: bool) -> bool {
        let failed = std::mem::take(&mut self.failed);
        if self.running == running {
            return failed && running;
        }
        self.running = running;
        self.last_progress = Instant::now();
        self.stall_notified = false;
        if running {
            // A fresh client reports its own progress; a verdict from the
            // previous run must not make it look caught up.
            self.readings = Readings::default();
            self.filters_verified = 0;
            self.blocks_downloaded = 0;
            self.forget_scan();
            self.tip_time_height = None;
            self.headers_open = false;
            self.standstill.started();
        } else {
            // The heights stay: they still describe the stored chain.
            // `caught_up` and the peer list are only reported while running.
            self.peers.clear();
        }
        true
    }

    /// Applies a dash-spv progress report. Returns whether the snapshot changed.
    pub(crate) fn on_progress(&mut self, progress: &SyncProgress) -> bool {
        let was_stuck = self.stuck();
        let new = Readings::from_progress(progress);
        // What dash-spv has not reported yet stays as it was.
        let filters = progress.filters().ok();
        let verified = filters.map_or(self.filters_verified, |f| f.processed());
        let filters_advanced = verified > self.filters_verified;
        let stored = filters.map(|f| f.stored_height());
        let stored_to = stored.unwrap_or(self.filters_stored);
        // Those of older blocks: the others show in the height they are stored to.
        let older_filters = verified.saturating_sub(self.filters_verified)
            > stored_to.saturating_sub(self.filters_stored);
        self.filters_verified = verified;
        self.filters_stored = stored_to;
        if let Ok(headers) = progress.headers() {
            let waiting = i64::from(headers.buffered()) - i64::from(headers.missing_below());
            let more = waiting > std::mem::replace(&mut self.headers_waiting, waiting);
            if headers.state() != SyncState::WaitingForConnections {
                self.headers_open = headers.state() == SyncState::Syncing;
            }
            // Once `Synced`, a higher tip is a new block.
            let stored = self.headers_open
                && (self.readings.headers).is_some_and(|h| headers.tip_height() > h.current);
            let all_there = !self.headers_open && headers.missing_below() == 0;
            if more || stored || all_there {
                self.standstill.restart_headers();
            }
        }
        let height = |reading: Option<PhaseReading>| reading.map(|r| r.current);
        self.standstill.report(crate::standstill::Heights {
            headers: height(new.headers),
            filter_headers: height(new.filter_headers),
            stored_filters: stored,
            filters: height(new.filters),
        });
        let downloaded = (progress.blocks()).map_or(self.blocks_downloaded, |b| b.downloaded());
        let blocks_came = downloaded > self.blocks_downloaded;
        self.blocks_downloaded = downloaded;
        if older_filters
            || blocks_came
            || new.blocks_processed > self.readings.blocks_processed
            || older_missing(&new) < older_missing(&self.readings)
        {
            self.standstill.restart();
        }
        if older_missing(&new) > 0 {
            self.standstill.older_are_missing();
        }
        let changed = new != self.readings;
        if !changed && !filters_advanced {
            return was_stuck != self.stuck();
        }
        let was_caught_up = caught_up(&self.readings);
        let is_caught_up = caught_up(&new);
        let advanced = new
            .heights()
            .iter()
            .zip(self.readings.heights().iter())
            .any(|(n, o)| n > o);
        let blocks_advanced = new.blocks_processed > self.readings.blocks_processed;
        // A sync_status read can observe the stall before the next notice tick.
        let was_stalled = !was_caught_up && self.last_progress.elapsed() >= STALL_AFTER;
        if was_caught_up || filters_advanced || advanced || blocks_advanced || is_caught_up {
            self.last_progress = Instant::now();
            self.stall_notified = false;
        }
        if new.blocks_processed != self.readings.blocks_processed {
            self.blocks_since = 0;
            self.blocks_read = self.blocks_read.max(new.blocks_processed);
        }
        let headers_done = |r: &Readings| (r.headers).filter(|h| h.missing_below == 0 && h.done());
        if new.headers != self.readings.headers && headers_done(&new).is_some() {
            self.standstill.heard_of_headers();
        }
        self.follow_scan(&new, is_caught_up);
        self.readings = new;
        if self.nothing_missing() {
            self.standstill.restart();
        }
        changed || (was_stalled && !self.stall_notified) || was_stuck != self.stuck()
    }

    /// Moves [`Self::scan`] on to `new`, which replaces the readings.
    fn follow_scan(&mut self, new: &Readings, caught_up: bool) {
        let Some(filters) = new
            .filters
            .filter(|f| f.target > 0 && !f.done() && !caught_up)
        else {
            self.scan = None;
            self.went_back_from = None;
            return;
        };
        let before = self.readings.filters.map(|f| f.current);
        if let Some(before) = before.filter(|b| filters.current < *b) {
            self.went_back_from = Some(self.went_back_from.map_or(before, |f| f.max(before)));
            self.scan = None;
        }
        if self.went_back_from.is_some_and(|f| filters.current >= f) {
            self.went_back_from = None;
        }
        // Not before it runs: until then its start is still being worked out,
        // and older headers can be on their way. A lost connection later
        // leaves it as it is.
        if self.scan.is_none() && matches!(filters.state, SyncState::Syncing) {
            self.scan = Some(Scan::at(filters.current));
        }
        let Some(scan) = &mut self.scan else { return };
        scan.height = scan.height.max(filters.current);
        // dash-spv's first `last_block` is where the last run left off.
        if new.blocks_processed > self.readings.blocks_processed {
            scan.read(new.last_block, filters, self.went_back_from);
        }
    }

    fn forget_scan(&mut self) {
        self.scan = None;
        self.went_back_from = None;
        self.blocks_since = 0;
        self.blocks_read = 0;
        self.last_block_read = None;
    }

    /// A wallet's event for the block at `height`: work, though dash-spv's
    /// own report of it can be minutes away. Returns whether the snapshot
    /// changed.
    pub(crate) fn on_block_read(&mut self, height: u32) -> bool {
        if !self.running || caught_up(&self.readings) {
            return false;
        }
        self.last_progress = Instant::now();
        self.stall_notified = false;
        self.standstill.restart();
        if older_missing(&self.readings) > 0 {
            self.standstill.older_are_missing();
        }
        // One event per wallet the block concerns.
        if self.last_block_read.replace(height) != Some(height) {
            self.blocks_since = self.blocks_since.saturating_add(1);
            self.blocks_read = self.blocks_read.max(
                self.readings
                    .blocks_processed
                    .saturating_add(self.blocks_since),
            );
        }
        if let (Some(scan), Some(filters)) = (&mut self.scan, self.readings.filters) {
            scan.read(height, filters, self.went_back_from);
        }
        true
    }

    /// Applies a peer connect/disconnect. Returns whether the snapshot changed.
    pub(crate) fn on_network_event(&mut self, event: &NetworkEvent) -> bool {
        match event {
            NetworkEvent::PeersUpdated { addresses, .. } => {
                let now = unix_now();
                let before: Vec<SocketAddr> = self.peers.keys().copied().collect();
                self.peers.retain(|a, _| addresses.contains(a));
                if !addresses.is_empty() {
                    self.standstill.has_peer();
                }
                for a in addresses {
                    self.peer_arrivals += u64::from(!self.peers.contains_key(a));
                    self.peers.entry(*a).or_insert(PeerEntry {
                        connected_since: now,
                    });
                }
                before != self.peers.keys().copied().collect::<Vec<_>>()
            }
            NetworkEvent::PeerConnected(address) => {
                self.standstill.has_peer();
                let fresh = !self.peers.contains_key(address);
                self.peer_arrivals += u64::from(fresh);
                self.peers.entry(*address).or_insert(PeerEntry {
                    connected_since: unix_now(),
                });
                fresh
            }
            NetworkEvent::PeerDisconnected(address) => self.peers.remove(address).is_some(),
        }
    }

    /// The connected peers.
    pub(crate) fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Best stored header height, if dash-spv reported one.
    pub(crate) fn tip_height(&self) -> Option<u32> {
        self.readings.headers.map(|h| h.current).filter(|h| *h > 0)
    }

    /// The network's best height as dash-spv knows it: the peers' best
    /// header, or the stored tip when that is higher.
    pub(crate) fn network_tip(&self) -> Option<u32> {
        self.readings
            .headers
            .map(|h| h.current.max(h.target))
            .filter(|h| *h > 0)
    }

    pub(crate) fn chainlock_height(&self) -> Option<u32> {
        self.readings.chainlock_height
    }

    /// The header height a tip-time lookup is due for, if any.
    pub(crate) fn tip_time_due(&self) -> Option<u32> {
        let tip = self.tip_height()?;
        (self.tip_time_height != Some(tip)).then_some(tip)
    }

    pub(crate) fn current_tip_time(&self) -> Option<u64> {
        let height = self.tip_height()?;
        (self.tip_time_height == Some(height))
            .then_some(self.tip_time)
            .flatten()
    }

    /// The time of the latest tip whose time was read, the current one's or
    /// an earlier one's.
    pub(crate) fn last_tip_time(&self) -> Option<u64> {
        self.tip_time
    }

    #[cfg(test)]
    pub(crate) fn blocks_read(&self) -> u32 {
        self.blocks_read
    }

    /// Moves the header tip, as a progress report would, and reads as
    /// running and caught up (tests only).
    #[cfg(test)]
    pub(crate) fn set_tip_height(&mut self, height: u32) {
        self.readings.headers = Some(PhaseReading {
            state: SyncState::Synced,
            current: height,
            target: height,
            missing_below: 0,
        });
        self.readings.overall = SyncState::Synced;
        self.running = true;
    }

    /// Headers synced below a `target` a peer claimed (tests only).
    #[cfg(test)]
    pub(crate) fn set_claimed_target(&mut self, target: u32) {
        self.readings.headers.as_mut().expect("headers").target = target;
    }

    /// The filters at `current`, still syncing (tests only).
    #[cfg(test)]
    pub(crate) fn set_filters_syncing(&mut self, current: u32) {
        self.readings.filters = Some(PhaseReading {
            state: SyncState::Syncing,
            current,
            target: 1_000_000,
            missing_below: 0,
        });
        self.readings.overall = SyncState::Syncing;
    }

    /// Headers at `current` of the peers' `target`, still syncing, as a
    /// progress report during catch-up would say (tests only).
    #[cfg(test)]
    pub(crate) fn set_headers_syncing(&mut self, current: u32, target: u32) {
        self.readings.headers = Some(PhaseReading {
            state: SyncState::Syncing,
            current,
            target,
            missing_below: 0,
        });
        self.readings.overall = SyncState::Syncing;
        self.running = true;
    }

    /// Moves the ChainLock, as a progress report would (tests only).
    #[cfg(test)]
    pub(crate) fn set_chainlock_height(&mut self, height: u32) {
        self.readings.chainlock_height = Some(height);
    }

    pub(crate) fn set_tip_time(&mut self, height: u32, time: Option<u64>) {
        self.tip_time_height = Some(height);
        self.tip_time = time;
    }

    /// Forgets every reading (the chain data was deleted). Keeps the
    /// running flag, and the count of the checks: a number is given once.
    pub(crate) fn reset(&mut self) {
        let mut standstill = std::mem::take(&mut self.standstill);
        standstill.chain_reset();
        *self = Self {
            running: self.running,
            checks: self.checks,
            standstill,
            ..Self::default()
        };
    }

    /// The masternode-phase height a masternode count is due for: the
    /// phase is done and the counts were not read at this height yet.
    pub(crate) fn masternode_counts_due(&self) -> Option<u32> {
        let r = self.readings.masternodes.filter(|r| r.done())?;
        (self.masternode_counts_height != Some(r.current)).then_some(r.current)
    }

    pub(crate) fn set_masternode_counts(
        &mut self,
        height: u32,
        counts: Option<(crate::MasternodeCount, crate::MasternodeCount)>,
    ) {
        self.masternode_counts_height = Some(height);
        self.masternode_counts = counts;
    }

    /// The headers and masternode phases are done (DASHPAY §2.2: the quorum
    /// provider's "masternode sync"). Headers too: after time offline the
    /// masternode phase can report done against a stale tip.
    pub(crate) fn masternodes_synced(&self) -> bool {
        let done = |r: Option<PhaseReading>| r.is_some_and(|r| r.done());
        done(self.readings.headers) && done(self.readings.masternodes)
    }

    /// The height the masternode phase reports the list synced to, once
    /// [`Self::masternodes_synced`] (MG-03 D3).
    pub(crate) fn masternode_list_height(&self) -> Option<u32> {
        self.masternodes_synced()
            .then(|| self.readings.masternodes.map(|r| r.current))
            .flatten()
    }

    /// Masternode and evonode counts, once the masternode phase finished.
    pub(crate) fn masternode_counts(
        &self,
    ) -> Option<(crate::MasternodeCount, crate::MasternodeCount)> {
        self.readings
            .masternodes
            .is_some_and(|r| r.done())
            .then_some(self.masternode_counts)
            .flatten()
    }

    /// Seconds without progress while a stall is reported (same rule as
    /// `Notice{SyncStalled}`).
    pub(crate) fn stalled_for(&self) -> Option<u64> {
        (self.running && self.stall_notified && !caught_up(&self.readings))
            .then(|| self.last_progress.elapsed().as_secs())
    }

    /// `true` once per stall: running, not caught up, and no progress for
    /// [`STALL_AFTER`].
    pub(crate) fn check_stall(&mut self) -> bool {
        if !self.running || caught_up(&self.readings) || self.stall_notified {
            return false;
        }
        if self.last_progress.elapsed() >= STALL_AFTER {
            self.stall_notified = true;
            return true;
        }
        false
    }

    /// What is at work with a peer to ask: the block headers, or once those are
    /// synced, the filter headers or the filters short of them.
    fn waits_for(&self) -> Option<WaitsFor> {
        if !self.running || self.failed || self.peers.is_empty() {
            return None;
        }
        if self.headers_to_come() {
            return Some(WaitsFor::Headers);
        }
        (self.headers_synced() && self.behind()).then_some(WaitsFor::Filters)
    }

    /// Whether dash-spv downloads block headers, or did and waits for a peer to go on.
    /// It stays `Synced` while it gets those of new blocks, or older ones.
    fn headers_to_come(&self) -> bool {
        (self.readings.headers).is_some_and(|h| self.headers_open || h.missing_below > 0)
    }

    /// [`SyncSnapshot::stuck`].
    fn stuck(&self) -> bool {
        self.running
            && !self.failed
            && !caught_up(&self.readings)
            && (self.headers_to_come() && self.standstill.headers_are_stuck()
                || !self.peers.is_empty() && self.behind() && self.standstill.is_stuck())
    }

    /// Whether the filter headers or the filters are at work and short of the
    /// headers.
    fn behind(&self) -> bool {
        let r = &self.readings;
        let Some(headers) = r.headers else {
            return false;
        };
        let short = |phase: Option<PhaseReading>| {
            phase.is_some_and(|p| {
                matches!(p.state, SyncState::Syncing)
                    && (p.current < headers.current || p.missing_below > 0)
            })
        };
        short(r.filter_headers) || short(r.filters)
    }

    /// Whether the filters have reached the synced headers.
    fn nothing_missing(&self) -> bool {
        let r = &self.readings;
        let Some(headers) = r.headers.filter(|_| self.headers_synced()) else {
            return false;
        };
        let there = |phase: Option<PhaseReading>| {
            phase.is_some_and(|p| p.missing_below == 0 && p.current >= headers.current)
        };
        there(r.filter_headers) && there(r.filters)
    }

    /// Lets the time since the last look count. Returns whether the snapshot changed.
    pub(crate) fn look_for_a_standstill(&mut self, now: crate::standstill::Now) -> bool {
        let waits_for = self.waits_for();
        // A client that is off has none, and is asked anew when it starts.
        let peers = !self.running || !self.peers.is_empty();
        let was_stuck = self.stuck();
        self.standstill.look(now, waits_for, peers);
        was_stuck != self.stuck()
    }

    /// A phone's app left the screen, or is back on it.
    pub(crate) fn on_screen(&mut self, visible: bool) {
        self.standstill.on_screen(visible);
    }

    /// Tests: the clock itself.
    #[cfg(test)]
    pub(crate) fn standstill(&mut self) -> &mut crate::standstill::Standstill {
        &mut self.standstill
    }

    pub(crate) fn caught_up(&self) -> bool {
        self.running && caught_up(&self.readings)
    }

    /// Whether the headers are synced, whatever the filters do. Not whether
    /// they reached the best height a peer claimed: dash-spv keeps the highest
    /// claim for good, a wrong peer's too.
    pub(crate) fn headers_synced(&self) -> bool {
        self.running && (self.readings.headers).is_some_and(|h| h.missing_below == 0 && h.done())
    }

    /// The height the filter scan has committed, once caught up. A wallet
    /// whose own checkpoint is lower is still to be scanned up to it.
    pub(crate) fn scanned_to(&self) -> Option<u32> {
        let filters = self.readings.filters.filter(|_| self.caught_up())?;
        Some(filters.current)
    }

    pub(crate) fn snapshot(&self) -> SyncSnapshot {
        let r = &self.readings;
        let running = self.running && !self.failed;
        let row = |phase, reading: Option<PhaseReading>| SyncPhaseProgress {
            phase,
            current_height: reading.map(PhaseReading::covered),
            target_height: reading.map(|p| p.target).filter(|t| *t > 0),
            done: reading.is_some_and(|p| p.missing_below == 0 && p.done()),
        };
        let caught_up = running && self.caught_up();
        let scan = (self.scan.zip(r.filters))
            .filter(|_| running && !caught_up)
            .map(|(scan, filters)| ScanProgress {
                from_height: scan.from,
                height: scan.height,
                target_height: filters.target,
                blocks_read: self.blocks_read,
                went_back: self.went_back_from.is_some(),
                running_secs: scan.since.elapsed().as_secs(),
            });
        let mut filters = row(SyncPhase::Filters, r.filters);
        if let Some(scan) = scan {
            filters.current_height = Some(scan.height);
        }
        let phases = vec![
            row(SyncPhase::Headers, r.headers),
            row(SyncPhase::FilterHeaders, r.filter_headers),
            filters,
            row(SyncPhase::Masternodes, r.masternodes),
        ];
        let active_phase = if !running || caught_up {
            None
        } else {
            [
                (SyncPhase::Headers, r.headers),
                (SyncPhase::FilterHeaders, r.filter_headers),
                (SyncPhase::Filters, r.filters),
                (SyncPhase::Masternodes, r.masternodes),
            ]
            .into_iter()
            .find(|(_, p)| {
                p.is_some_and(|p| p.missing_below > 0 || matches!(p.state, SyncState::Syncing))
            })
            .map(|(phase, _)| phase)
        };
        let checking =
            (self.checking).filter(|checking| !self.running && checking.age() >= CHECK_QUIET);
        SyncSnapshot {
            running,
            checking: checking.map(|checking| checking.check),
            phases,
            scan,
            active_phase,
            tip_height: self.tip_height(),
            tip_time: self.current_tip_time(),
            chainlock_height: r.chainlock_height,
            connected_peers: if running {
                u32::try_from(self.peers.len()).unwrap_or(u32::MAX)
            } else {
                0
            },
            peer_arrivals: self.peer_arrivals,
            caught_up,
            seconds_since_progress: (running && !caught_up)
                .then(|| self.last_progress.elapsed())
                .or(checking
                    .filter(|checking| checking.opening != Some(Opening::Rewrite))
                    .map(|checking| checking.still()))
                .map(|still| still.as_secs()),
            stuck: self.stuck(),
        }
    }

    pub(crate) fn peers(&self) -> Vec<PeerInfo> {
        if !self.running {
            return Vec::new();
        }
        self.peers
            .iter()
            .map(|(address, entry)| PeerInfo {
                address: address.to_string(),
                user_agent: None,
                protocol_version: None,
                best_height: None,
                ping_ms: None,
                connected_since: Some(entry.connected_since),
                // dash-spv only makes outbound connections.
                inbound: false,
                bytes_sent: None,
                bytes_received: None,
            })
            .collect()
    }
}

impl crate::NetworkSession {
    /// Current sync state. In-memory read; also pushed as `EngineEvent::Sync`.
    pub fn sync_snapshot(&self) -> Result<SyncSnapshot, crate::EngineError> {
        let _op = self.try_enter()?;
        Ok(self.hub.tracker().snapshot())
    }

    /// SPV does not start, as dash-spv hangs in the stored data
    /// (`SyncTracker::opening_hangs`). In-memory read.
    pub fn start_hangs(&self) -> bool {
        self.hub.tracker().opening_hangs()
    }

    /// Connected peers. In-memory read.
    pub fn peers(&self) -> Result<Vec<PeerInfo>, crate::EngineError> {
        let _op = self.try_enter()?;
        Ok(self.hub.tracker().peers())
    }

    /// "Change peers" (IOS-023): restarts the SPV client, which drops every
    /// connection and dials again from dash-spv's peer store and seeds.
    /// dash-spv has no per-peer disconnect, so with configured peers only
    /// (`spv_peers`) the same peers are dialled again.
    pub async fn rotate_peers(self: &std::sync::Arc<Self>) -> Result<(), crate::EngineError> {
        let this = std::sync::Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            // Not beside a start or stop, which would read SPV stopped while
            // it restarts.
            let _lifecycle = this.platform.lifecycle.lock().await;
            if !manager.spv().is_started() {
                return Err(crate::EngineError::SpvNotRunning);
            }
            this.stop_spv_inner(&manager).await?;
            this.start_spv_inner(&manager, None).await?;
            this.spv_runs().await;
            Ok(())
        })
        .await
    }

    /// Schedules a compact-filter rescan for every wallet of the network
    /// (QT-117, QT-148, IOS-113): rewinds each wallet's filter checkpoint so
    /// the running filter sync re-matches from there. Progress arrives as
    /// `Sync` events; found transactions as `HistoryChanged`. The rescan is
    /// stored before each rewind: a restart before it finishes resumes it
    /// (`crate::replay_record`). `RescanInProgress` while an earlier rescan
    /// runs.
    pub async fn rescan(
        self: &std::sync::Arc<Self>,
        from: RescanFrom,
    ) -> Result<(), crate::EngineError> {
        let this = std::sync::Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let manager = this.manager()?;
            if !manager.spv().is_started() {
                return Err(crate::EngineError::SpvNotRunning);
            }
            if let RescanFrom::Height(h) = from
                // No known height yet: nothing to rescan up to (M1 rule).
                && h > this.known_tip().unwrap_or(0)
            {
                return Err(crate::EngineError::HeightOutOfRange(h));
            }
            // No wallet is loaded or removed between the list and the rewinds.
            let _lifecycle = this.wallet_lifecycle.hold().await;
            // A refused request changes no marker.
            if this.rescan_running() {
                return Err(crate::EngineError::RescanInProgress);
            }
            let ids: Vec<crate::WalletId> = manager
                .list_wallet_ids_blocking()
                .into_iter()
                .map(crate::WalletId)
                .collect();
            let start = match from {
                RescanFrom::WalletBirth => None,
                RescanFrom::Genesis => Some(0),
                RescanFrom::Height(h) => Some(h.saturating_sub(1)),
            };
            for id in &ids {
                this.prepare_rescan(&manager, *id, start).await?;
            }
            let from_height = match from {
                RescanFrom::WalletBirth => ids
                    .iter()
                    .map(|id| this.hub.wallet_state(id).map_or(0, |s| s.birth_height))
                    .min()
                    .unwrap_or(0),
                RescanFrom::Genesis => 0,
                RescanFrom::Height(h) => h,
            };
            let hub = std::sync::Arc::clone(&this.hub);
            this.start_rescan(ids, from_height, move |wallet| match from {
                RescanFrom::WalletBirth => hub.wallet_state(wallet).map_or(0, |s| s.birth_height),
                RescanFrom::Genesis => 0,
                RescanFrom::Height(h) => h,
            })
            .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use dash_spv::{
        BlockHeadersProgress, FilterHeadersProgress, FiltersProgress, MasternodesProgress,
    };

    use super::*;

    fn headers(state: SyncState, tip: u32, target: u32) -> BlockHeadersProgress {
        let mut h = BlockHeadersProgress::default();
        h.update_target_height(target);
        h.update_tip_height(tip);
        h.set_state(state);
        h
    }

    fn filter_headers(state: SyncState, current: u32, target: u32) -> FilterHeadersProgress {
        let mut f = FilterHeadersProgress::default();
        f.update_target_height(target);
        f.update_current_height(current);
        f.set_state(state);
        f
    }

    fn masternodes(state: SyncState, current: u32, target: u32) -> MasternodesProgress {
        let mut m = MasternodesProgress::default();
        m.update_target_height(target);
        m.update_current_height(current);
        m.set_state(state);
        m
    }

    fn running() -> SyncTracker {
        let mut t = SyncTracker::default();
        t.set_running(true);
        t
    }

    #[test]
    fn steady_wait_for_events_at_target_counts_as_caught_up() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::WaitForEvents, 1000, 1000));
        p.update_filter_headers(filter_headers(SyncState::WaitForEvents, 1000, 1000));
        p.update_masternodes(masternodes(SyncState::WaitForEvents, 1000, 1000));
        assert!(!p.is_synced(), "dash-spv itself does not call this synced");
        assert!(t.on_progress(&p));
        let s = t.snapshot();
        assert!(s.caught_up);
        assert_eq!(s.active_phase, None);
        assert_eq!(s.tip_height, Some(1000));
        assert!(
            s.phases
                .iter()
                .filter(|p| p.current_height.is_some())
                .all(|p| p.done)
        );
        assert_eq!(s.seconds_since_progress, None);
    }

    const PEER: &str = "10.0.0.1:9999";

    fn connected(t: &mut SyncTracker, peers: &[&str]) {
        t.on_network_event(&NetworkEvent::PeersUpdated {
            addresses: peers.iter().map(|p| p.parse().unwrap()).collect(),
            best_height: 10,
        });
    }

    /// The headers are there, the filter headers at 300 and the filters at 289 are not.
    fn short_of(tip: u32) -> SyncProgress {
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, tip, tip));
        p.update_filter_headers(filter_headers(SyncState::Syncing, 300, tip));
        p
    }

    use crate::standstill::Now;

    /// Looks every second for `secs`.
    fn wait(t: &mut SyncTracker, now: &mut Now, secs: u64) -> bool {
        (0..secs).fold(false, |stuck, _| {
            now.steady += Duration::from_secs(1);
            now.wall += Duration::from_secs(1);
            t.look_for_a_standstill(*now) || stuck
        })
    }

    fn stands() -> (SyncTracker, Now) {
        let mut t = running();
        connected(&mut t, &[PEER]);
        t.on_progress(&short_of(305));
        let now = Now::read();
        t.look_for_a_standstill(now);
        (t, now)
    }

    #[test]
    fn a_sync_is_stuck_though_new_headers_come() {
        let (mut t, mut now) = stands();
        for tip in 306..310 {
            assert!(!wait(&mut t, &mut now, 149));
            assert!(!t.snapshot().stuck);
            t.on_progress(&short_of(tip));
        }
        assert!(wait(&mut t, &mut now, 4));
        assert!(t.snapshot().stuck);
        assert_eq!(
            t.snapshot().seconds_since_progress,
            Some(0),
            "a header is progress there"
        );
        // One filter header.
        let mut p = short_of(310);
        p.update_filter_headers(filter_headers(SyncState::Syncing, 301, 310));
        t.on_progress(&p);
        assert!(!t.snapshot().stuck);
    }

    /// The filters are synced, and go back to read blocks again, which don't come.
    #[test]
    fn a_scan_that_goes_back_is_stuck_when_no_block_comes() {
        let mut t = running();
        connected(&mut t, &[PEER]);
        let at = |state, filters| {
            let mut p = SyncProgress::default();
            p.update_headers(headers(SyncState::Synced, 305, 305));
            p.update_filter_headers(filter_headers(SyncState::Synced, 305, 305));
            let mut f = FiltersProgress::default();
            f.update_target_height(305);
            f.update_committed_height(filters);
            f.set_state(state);
            p.update_filters(f);
            p
        };
        t.on_progress(&at(SyncState::Synced, 305));
        let mut now = Now::read();
        t.look_for_a_standstill(now);
        assert!(!wait(&mut t, &mut now, 1_000), "nothing is missing");
        t.on_progress(&at(SyncState::Syncing, 290));
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 2));
        assert!(t.snapshot().stuck);
        t.on_progress(&at(SyncState::Syncing, 291));
        assert!(!t.snapshot().stuck);
    }

    #[test]
    fn a_sync_is_stuck_only_while_a_peer_is_connected() {
        let (mut t, mut now) = stands();
        assert!(wait(&mut t, &mut now, 600));
        assert!(t.snapshot().stuck);
        connected(&mut t, &[]);
        assert!(!t.snapshot().stuck);
        connected(&mut t, &[PEER]);
        assert!(t.snapshot().stuck, "it still stands where it did");
    }

    /// [`short_of`] 305, or with every newer filter header there, and `missing` ones
    /// below the first stored.
    fn older_to_come(missing: u32, current: u32) -> SyncProgress {
        let mut p = short_of(305);
        let mut older = filter_headers(SyncState::Syncing, current, 305);
        older.update_missing_below(missing);
        p.update_filter_headers(older);
        p
    }

    #[test]
    fn while_older_filter_headers_come_a_sync_is_stuck_after_an_hour() {
        for current in [300, 305] {
            let (mut t, mut now) = stands();
            t.on_progress(&older_to_come(6_000, current));
            assert!(!wait(&mut t, &mut now, 3_599), "{current}");
            assert!(!t.snapshot().stuck);
            assert!(wait(&mut t, &mut now, 1), "{current}");
            assert!(t.snapshot().stuck);
        }
    }

    #[test]
    fn older_filter_headers_that_are_stored_are_a_move() {
        let (mut t, mut now) = stands();
        t.on_progress(&older_to_come(6_000, 300));
        assert!(!wait(&mut t, &mut now, 3_500));
        t.on_progress(&older_to_come(4_000, 300));
        assert!(!wait(&mut t, &mut now, 3_599));
        assert!(wait(&mut t, &mut now, 1));
    }

    #[test]
    fn once_the_older_filter_headers_are_there_ten_minutes_count_from_zero() {
        let (mut t, mut now) = stands();
        t.on_progress(&older_to_come(2_000, 300));
        assert!(!wait(&mut t, &mut now, 3_500));
        t.on_progress(&short_of(305));
        assert!(!t.snapshot().stuck);
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
    }

    /// Also after a new start of dash-spv, which finds them missing again a little later.
    #[test]
    fn missing_older_filter_headers_do_not_take_back_what_was_counted() {
        let (mut t, mut now) = stands();
        assert!(!wait(&mut t, &mut now, 500));
        t.on_progress(&older_to_come(6_000, 300));
        assert!(!wait(&mut t, &mut now, 1_500));
        t.on_progress(&older_to_come(8_000, 300));
        assert!(!wait(&mut t, &mut now, 1_000));
        t.set_running(false);
        t.set_running(true);
        connected(&mut t, &[PEER]);
        t.on_progress(&short_of(305));
        assert!(!wait(&mut t, &mut now, 100), "not known yet");
        t.on_progress(&older_to_come(8_000, 300));
        assert!(!wait(&mut t, &mut now, 499));
        assert!(wait(&mut t, &mut now, 1), "an hour in all");
    }

    #[test]
    fn after_a_block_read_older_filter_headers_still_have_an_hour() {
        let (mut t, mut now) = stands();
        t.on_progress(&older_to_come(6_000, 300));
        assert!(!wait(&mut t, &mut now, 3_000));
        t.on_block_read(295);
        assert!(!wait(&mut t, &mut now, 3_599));
        assert!(wait(&mut t, &mut now, 1));
    }

    #[test]
    fn a_gap_pauses_the_hour_too() {
        let (mut t, mut now) = stands();
        t.on_progress(&older_to_come(6_000, 300));
        assert!(!wait(&mut t, &mut now, 3_000));
        connected(&mut t, &[]);
        assert!(!wait(&mut t, &mut now, 5_000));
        connected(&mut t, &[PEER]);
        t.standstill().on_screen(false);
        assert!(!wait(&mut t, &mut now, 5_000));
        t.standstill().on_screen(true);
        now.wall += Duration::from_secs(5_000);
        assert!(!wait(&mut t, &mut now, 1));
        t.standstill().heard_of_headers();
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
    }

    /// Checked filters alone, with the same heights, take it back and are told once.
    #[test]
    fn a_stuck_sync_that_moves_again_is_told_though_no_height_does() {
        let (mut t, mut now) = stands();
        let checked = |tip, count| {
            let mut filters = FiltersProgress::default();
            filters.set_state(SyncState::Syncing);
            filters.update_committed_height(289);
            filters.update_target_height(tip);
            filters.add_processed(count);
            let mut p = short_of(tip);
            p.update_filters(filters);
            p
        };
        t.on_progress(&checked(305, 0));
        assert!(wait(&mut t, &mut now, 600));
        assert!(t.on_progress(&checked(306, 0)), "new headers, no move");
        assert!(t.snapshot().stuck);
        assert!(t.on_progress(&checked(306, 1)));
        assert!(!t.snapshot().stuck);
        assert!(!t.on_progress(&checked(306, 2)), "nothing new to tell");
    }

    /// The filters of a long absence, a batch at a time, before the first range is
    /// looked through.
    #[test]
    fn filters_that_are_stored_in_a_download_are_a_move() {
        let (mut t, mut now) = stands();
        for batch in 0..5 {
            let mut filters = FiltersProgress::default();
            filters.set_state(SyncState::Syncing);
            filters.update_committed_height(289);
            filters.update_stored_height(305 + batch * 1_000);
            filters.update_target_height(9_000);
            filters.add_processed(batch * 1_000);
            let mut p = short_of(9_000);
            p.update_filter_headers(filter_headers(SyncState::Synced, 9_000, 9_000));
            p.update_filters(filters);
            t.on_progress(&p);
            assert!(!wait(&mut t, &mut now, 590), "{batch}");
        }
    }

    /// Every header and filter header up to `tip`, the filters up to `stored`,
    /// `checked` of them in this run, and the scan at `committed`.
    fn filters_to(tip: u32, stored: u32, checked: u32, committed: u32) -> SyncProgress {
        let mut filters = FiltersProgress::default();
        filters.set_state(SyncState::Syncing);
        filters.update_committed_height(committed);
        filters.update_stored_height(stored);
        filters.update_target_height(tip);
        filters.add_processed(checked);
        let mut p = short_of(tip);
        p.update_filter_headers(filter_headers(SyncState::Synced, tip, tip));
        p.update_filters(filters);
        p
    }

    /// After a short absence the filters come in the ranges dash-spv makes of them:
    /// 1,000 each, and the rest. The scan stores nothing before the last one.
    #[test]
    fn no_range_of_filters_leaves_a_sync_stuck_while_the_next_one_comes() {
        for (missing, ranges) in [(999, 1), (1_000, 1), (1_001, 2), (1_500, 2)] {
            let (mut t, mut now) = stands();
            t.on_progress(&filters_to(305, 305, 5, 304));
            let tip = 305 + missing;
            t.on_progress(&filters_to(tip, 305, 5, 304));
            let ends = (1..).map(|n| (n * 1_000).min(missing));
            for (n, end) in ends.take(ranges).enumerate() {
                assert!(!wait(&mut t, &mut now, 590), "{missing}, range {n}");
                t.on_progress(&filters_to(tip, 305 + end, 5 + end, 304));
            }
            assert!(!wait(&mut t, &mut now, 5), "{missing}, the scan");
            t.on_progress(&filters_to(tip, tip, 5 + missing, tip - 1));
            assert!(!wait(&mut t, &mut now, 599), "{missing}, stored");
        }
    }

    /// A new start knows nothing at first: what it reports then is compared with what
    /// was known before.
    #[test]
    fn an_older_filter_after_an_empty_report_is_a_move() {
        let (mut t, mut now) = stands();
        t.on_progress(&filters_to(305, 305, 5, 289));
        assert!(wait(&mut t, &mut now, 600));
        t.set_running(false);
        t.set_running(true);
        connected(&mut t, &[PEER]);
        t.on_progress(&SyncProgress::default());
        t.on_progress(&filters_to(305, 305, 0, 289));
        assert!(t.snapshot().stuck, "as before");
        t.on_progress(&SyncProgress::default());
        t.on_progress(&filters_to(305, 305, 1, 289));
        assert!(!t.snapshot().stuck, "a filter of an older block");
        assert!(wait(&mut t, &mut now, 600));
        t.on_progress(&SyncProgress::default());
        t.on_progress(&filters_to(305, 305, 1, 289));
        assert!(t.snapshot().stuck, "the same one again");
    }

    /// Each new block brings its header, its filter header and its filter while the
    /// scan waits.
    #[test]
    fn a_sync_is_stuck_though_new_blocks_filters_come() {
        let (mut t, mut now) = stands();
        let tip = |tip, checked| filters_to(tip, tip, checked, 289);
        t.on_progress(&tip(305, 5));
        for block in 1..=3 {
            assert!(!wait(&mut t, &mut now, 150), "{block}");
            t.on_progress(&tip(305 + block, 5 + block));
        }
        assert!(!wait(&mut t, &mut now, 149));
        assert!(wait(&mut t, &mut now, 1));
        assert!(t.on_progress(&tip(309, 9)) && t.snapshot().stuck);
        t.on_progress(&tip(309, 10));
        assert!(!t.snapshot().stuck, "a filter of an older block");
    }

    /// The matched blocks of a range can take long before the first is read.
    #[test]
    fn a_block_that_came_is_a_move_and_told() {
        let (mut t, mut now) = stands();
        let came = |count| {
            let mut blocks = dash_spv::BlocksProgress::default();
            blocks.set_state(SyncState::Syncing);
            blocks.add_requested(9);
            blocks.add_downloaded(count);
            let mut p = short_of(305);
            p.update_blocks(blocks);
            p
        };
        t.on_progress(&came(0));
        assert!(wait(&mut t, &mut now, 600));
        assert!(t.on_progress(&came(1)));
        assert!(!t.snapshot().stuck);
        for count in 2..9 {
            assert!(!wait(&mut t, &mut now, 599), "{count}");
            t.on_progress(&came(count));
        }
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
        t.set_running(false);
        t.set_running(true);
        connected(&mut t, &[PEER]);
        t.on_progress(&came(1));
        assert!(!t.snapshot().stuck, "the first after a new start");
        assert!(wait(&mut t, &mut now, 600));
        t.on_progress(&SyncProgress::default());
        t.on_progress(&came(1));
        assert!(t.snapshot().stuck, "the same one again");
    }

    /// What was counted before a new start of dash-spv, or before a long absence,
    /// says nothing until that has reported where it is. It does at once then.
    #[test]
    fn a_stuck_sync_is_told_again_only_once_it_was_heard_of() {
        let (mut t, mut now) = stands();
        assert!(wait(&mut t, &mut now, 600));
        t.set_running(false);
        t.set_running(true);
        connected(&mut t, &[PEER]);
        assert!(!t.snapshot().stuck, "only a peer");
        assert!(!wait(&mut t, &mut now, 5));
        let mut p = short_of(305);
        p.update_headers(headers(SyncState::Syncing, 305, 330));
        t.on_progress(&p);
        assert!(!t.snapshot().stuck, "headers still come");
        let mut p = short_of(305);
        p.update_filter_headers(filter_headers(SyncState::WaitForEvents, 300, 305));
        t.on_progress(&p);
        assert!(!t.snapshot().stuck, "the filter headers do not work yet");
        assert!(t.on_progress(&short_of(305)));
        assert!(t.snapshot().stuck);

        t.standstill().on_screen(false);
        wait(&mut t, &mut now, 60);
        t.standstill().on_screen(true);
        assert!(wait(&mut t, &mut now, 1), "that it is not known is told");
        assert!(!t.snapshot().stuck);
        assert!(t.on_progress(&short_of(306)));
        assert!(t.snapshot().stuck);
        assert!(!wait(&mut t, &mut now, 60));
        assert!(t.snapshot().stuck, "and stays");
    }

    /// The last peer goes, and one comes back at the same height: dash-spv says that it
    /// waits for connections, and then that the headers are synced again, with or
    /// without the step between them.
    #[test]
    fn the_count_goes_on_after_a_reconnect_at_the_same_height() {
        for syncs_between in [true, false] {
            let (mut t, mut now) = stands();
            assert!(!wait(&mut t, &mut now, 599));
            let mut p = short_of(305);
            connected(&mut t, &[]);
            p.update_headers(headers(SyncState::WaitingForConnections, 305, 305));
            t.on_progress(&p);
            assert!(!wait(&mut t, &mut now, 60), "{syncs_between}");
            connected(&mut t, &[PEER]);
            if syncs_between {
                p.update_headers(headers(SyncState::Syncing, 305, 305));
                t.on_progress(&p);
                assert!(!wait(&mut t, &mut now, 3));
            }
            t.on_progress(&short_of(305));
            assert!(wait(&mut t, &mut now, 1), "{syncs_between}");
            assert!(t.snapshot().stuck, "{syncs_between}");
        }
    }

    #[test]
    fn a_block_read_for_a_wallet_is_a_move() {
        let (mut t, mut now) = stands();
        assert!(!wait(&mut t, &mut now, 599));
        t.on_block_read(295);
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
    }

    /// The connection was lost in a sync and is back: dash-spv asks for the headers
    /// first, `buffered` of them came, and `missing` are to come below the first stored.
    fn asks_for_headers(tip: u32, buffered: u32, missing: u32) -> SyncProgress {
        let mut p = short_of(305);
        let state = match missing {
            0 => SyncState::Syncing,
            _ => SyncState::Synced,
        };
        let mut h = headers(state, tip, 9_000);
        h.update_buffered(buffered);
        h.update_missing_below(missing);
        p.update_headers(h);
        p
    }

    fn headers_hang(missing: u32) -> (SyncTracker, Now) {
        let (mut t, mut now) = stands();
        connected(&mut t, &[]);
        assert!(!wait(&mut t, &mut now, 60));
        connected(&mut t, &[PEER]);
        t.on_progress(&asks_for_headers(305, 0, missing));
        t.look_for_a_standstill(now);
        (t, now)
    }

    #[test]
    fn a_sync_is_stuck_while_its_headers_do_not_come() {
        for missing in [0, 6_000] {
            let (mut t, mut now) = headers_hang(missing);
            assert!(!wait(&mut t, &mut now, 599), "{missing}");
            assert!(wait(&mut t, &mut now, 1), "{missing}");
            assert!(t.snapshot().stuck);
            assert!(t.on_progress(&asks_for_headers(305, 2_000, missing)));
            assert!(!t.snapshot().stuck, "it moved: {missing}");
            assert!(wait(&mut t, &mut now, 600));
            t.on_progress(&short_of(305));
            assert!(!t.snapshot().stuck, "they are all there: {missing}");
        }
    }

    #[test]
    fn older_headers_do_not_come_though_new_blocks_do() {
        let (mut t, mut now) = headers_hang(6_000);
        for tip in 306..310 {
            assert!(!wait(&mut t, &mut now, 149), "{tip}");
            t.on_progress(&asks_for_headers(tip, 0, 6_000));
        }
        assert!(wait(&mut t, &mut now, 4));
    }

    #[test]
    fn headers_that_come_slowly_are_never_stuck() {
        let came = |step: u32| {
            [
                asks_for_headers(305, step * 2_000, 0),
                asks_for_headers(305 + step * 2_000, 0, 0),
                asks_for_headers(305, step * 2_000, 60_000),
                asks_for_headers(305, 0, 60_000 - step * 2_000),
            ]
        };
        for way in 0..4 {
            let (mut t, mut now) = headers_hang(0);
            for step in 0..20 {
                t.on_progress(&came(step)[way]);
                assert!(!wait(&mut t, &mut now, 590), "{way}: {step}");
            }
        }
    }

    #[test]
    fn filter_headers_that_come_meanwhile_are_a_move() {
        let (mut t, mut now) = headers_hang(0);
        for at in 301..310 {
            assert!(!wait(&mut t, &mut now, 590), "{at}");
            let mut p = asks_for_headers(330, 0, 0);
            p.update_filter_headers(filter_headers(SyncState::Syncing, at, 9_000));
            t.on_progress(&p);
        }
    }

    /// Also between two looks. The time without a peer does not count.
    #[test]
    fn peers_that_come_and_go_leave_the_time_for_the_headers_going() {
        let gone = NetworkEvent::PeerDisconnected(PEER.parse().unwrap());
        for (without, anew) in [(0, false), (1, false), (29, false), (30, true), (300, true)] {
            for (way, back) in [("list", PEER), ("event", PEER), ("list", OTHER)] {
                let case = format!("{without} s, {way}, {back}");
                let (mut t, mut now) = headers_hang(0);
                assert!(!wait(&mut t, &mut now, 500), "{case}");
                match way {
                    "list" => connected(&mut t, &[]),
                    _ => _ = t.on_network_event(&gone),
                }
                assert!(!wait(&mut t, &mut now, without), "{case}");
                connected(&mut t, &[back]);
                assert_eq!(wait(&mut t, &mut now, 100), !anew, "{case}");
                assert_eq!(wait(&mut t, &mut now, 500), anew, "{case}");
                assert!(t.snapshot().stuck, "{case}");
            }
        }
    }

    /// It is stuck after ten minutes with a peer, and stays so while that one is gone for
    /// a moment.
    #[test]
    fn a_sync_whose_peer_keeps_leaving_is_stuck_and_stays_so() {
        let (mut t, mut now) = headers_hang(0);
        let mut with = 0;
        let round = |t: &mut SyncTracker, now: &mut Now| {
            let told = wait(t, now, 4);
            connected(t, &[]);
            let told = wait(t, now, 6) || told;
            connected(t, &[PEER]);
            told
        };
        while !t.snapshot().stuck {
            assert!(with < 600, "ten minutes with a peer");
            round(&mut t, &mut now);
            with += 4;
        }
        assert_eq!(with, 600);
        for _ in 0..20 {
            assert!(!round(&mut t, &mut now), "nothing new to tell");
            assert!(t.snapshot().stuck);
        }
        connected(&mut t, &[]);
        assert!(!wait(&mut t, &mut now, 29));
        assert!(t.snapshot().stuck);
        assert!(wait(&mut t, &mut now, 1), "no peer for long");
        assert!(!t.snapshot().stuck);
    }

    enum Report {
        Peers(&'static [&'static str]),
        Progress(Box<SyncProgress>),
    }

    const OTHER: &str = "10.0.0.2:9999";
    const THIRD: &str = "10.0.0.3:9999";

    /// Peers that come and go: which are there, how long and how long none is after
    /// that, in milliseconds.
    const ROUNDS: [(&[&str], u64, u64); 12] = [
        (&[PEER], 12_300, 40),
        (&[OTHER], 2_100, 6_500),
        (&[PEER, OTHER], 21_700, 0),
        (&[OTHER, THIRD], 900, 350),
        (&[THIRD], 8_800, 4_200),
        (&[PEER], 300, 15),
        (&[PEER], 33_000, 1_700),
        (&[PEER, OTHER, THIRD], 7_400, 0),
        (&[THIRD], 1_600, 0),
        (&[OTHER], 16_900, 9_300),
        (&[PEER, THIRD], 4_600, 80),
        (&[OTHER], 27_100, 2_900),
    ];

    /// What dash-spv reports in `rounds`: each time it asks for the headers anew, and none
    /// come; a new block now and then only moves the target. And how long that takes.
    fn reports(rounds: &[(&'static [&'static str], u64, u64)]) -> (Vec<(u64, Report)>, u64) {
        let (mut at, mut reports) = (0, Vec::new());
        for (n, (peers, with, without)) in rounds.iter().enumerate() {
            let report = |state| {
                let mut p = asks_for_headers(305, 0, 0);
                p.update_headers(headers(state, 305, 9_000 + n as u32 / 5));
                Report::Progress(Box::new(p))
            };
            reports.push((at, Report::Peers(peers)));
            reports.push((at, report(SyncState::WaitingForConnections)));
            reports.push((at + 10, report(SyncState::Syncing)));
            at += with;
            if *without > 0 {
                reports.push((at, Report::Peers(&[])));
                reports.push((at + 1, report(SyncState::Syncing)));
                reports.push((at + 12, report(SyncState::WaitingForConnections)));
                at += without;
            }
        }
        (reports, at)
    }

    /// Plays `reports`, which take `length`, again and again, with a look each second.
    /// Returns the seconds until it is stuck, and how many of the looks found a peer.
    fn play((reports, length): &(Vec<(u64, Report)>, u64)) -> (u64, u64) {
        let mut t = running();
        let start = Now::read();
        let (mut second, mut with, mut stuck) = (0, 0, None);
        for round in 0..20 {
            for (at, report) in reports {
                while second * 1_000 <= round * length + at {
                    let passed = Duration::from_secs(second);
                    t.look_for_a_standstill(Now {
                        steady: start.steady + passed,
                        wall: start.wall + passed,
                    });
                    second += 1;
                    if stuck.is_none() {
                        with += u64::from(t.peer_count() > 0);
                        stuck = t.snapshot().stuck.then_some(second);
                    }
                }
                match report {
                    Report::Peers(peers) => connected(&mut t, peers),
                    Report::Progress(p) => _ = t.on_progress(p),
                }
                if stuck.is_some() {
                    assert!(t.snapshot().stuck, "it stays so: second {second}");
                }
            }
        }
        (stuck.expect("it is never stuck"), with)
    }

    #[test]
    fn a_sync_with_peers_that_come_and_go_is_stuck_after_ten_minutes_with_one() {
        let (all, with) = play(&reports(&ROUNDS));
        assert!((600..=605).contains(&with), "{with}");
        assert!((700..=800).contains(&all), "{all}");
        let longer = ROUNDS.map(|(peers, with, without)| (peers, with, without * 3));
        let (all, with) = play(&reports(&longer));
        assert!((600..=605).contains(&with), "{with}");
        assert!((900..=1_100).contains(&all), "{all}");
    }

    /// A client that was started again has asked for no headers yet.
    #[test]
    fn a_new_start_that_still_connects_does_not_wait_for_headers() {
        let (mut t, mut now) = headers_hang(0);
        t.set_running(false);
        t.set_running(true);
        connected(&mut t, &[PEER]);
        let mut p = asks_for_headers(305, 0, 0);
        p.update_headers(headers(SyncState::WaitingForConnections, 305, 9_000));
        t.on_progress(&p);
        assert!(!wait(&mut t, &mut now, 5_000));
        t.on_progress(&asks_for_headers(305, 0, 0));
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
    }

    /// Headers that are all there end the time for them, also between two looks.
    #[test]
    fn headers_that_were_all_there_in_between_have_ten_minutes_again() {
        let (mut t, mut now) = headers_hang(0);
        assert!(!wait(&mut t, &mut now, 500));
        t.on_progress(&short_of(305));
        t.on_progress(&asks_for_headers(305, 0, 0));
        assert!(!wait(&mut t, &mut now, 599));
        assert!(wait(&mut t, &mut now, 1));
    }

    /// Its peers keep leaving, and yet headers come: while one is there, or with its
    /// leaving, whether that is told first or the headers are.
    #[test]
    fn a_sync_that_moves_is_never_stuck_though_its_peers_keep_leaving() {
        for (way, state) in [
            ("there", SyncState::Syncing),
            ("headers first", SyncState::Syncing),
            ("leaves first", SyncState::Syncing),
            ("leaves first", SyncState::WaitingForConnections),
        ] {
            let (mut t, mut now) = headers_hang(0);
            for step in 1..500 {
                let case = format!("{way}, {state:?}: {step}");
                let mut p = asks_for_headers(305, 0, 0);
                p.update_headers(headers(state, 305 + step / 20 * 100, 90_000));
                assert!(!wait(&mut t, &mut now, 10), "{case}");
                if way == "there" {
                    t.on_progress(&p);
                }
                assert!(!wait(&mut t, &mut now, 10), "{case}");
                if way == "headers first" {
                    t.on_progress(&p);
                }
                t.on_network_event(&NetworkEvent::PeerDisconnected(PEER.parse().unwrap()));
                connected(&mut t, &[]);
                if way == "leaves first" {
                    t.on_progress(&p);
                }
                p.update_headers(headers(
                    SyncState::WaitingForConnections,
                    305 + step / 20 * 100,
                    90_000,
                ));
                t.on_progress(&p);
                assert!(!wait(&mut t, &mut now, 5), "{case}");
                connected(&mut t, &[PEER]);
                assert!(!t.snapshot().stuck, "{case}");
            }
        }
    }

    #[test]
    fn a_new_start_has_ten_minutes_for_the_headers() {
        for missing in [0, 6_000] {
            let (mut t, mut now) = headers_hang(missing);
            assert!(!wait(&mut t, &mut now, 500), "{missing}");
            t.set_running(false);
            t.set_running(true);
            t.on_network_event(&NetworkEvent::PeerConnected(PEER.parse().unwrap()));
            t.on_progress(&asks_for_headers(305, 0, missing));
            assert!(!wait(&mut t, &mut now, 599), "{missing}");
            assert!(wait(&mut t, &mut now, 1), "{missing}");
            assert!(t.snapshot().stuck, "{missing}");
        }
    }

    /// After a sleep the connection may be gone, though still listed.
    #[test]
    fn a_long_gap_starts_the_time_for_the_headers_over() {
        for (gap, anew) in [(20, false), (3_600, true)] {
            let (mut t, mut now) = headers_hang(0);
            assert!(!wait(&mut t, &mut now, 500));
            now.wall += Duration::from_secs(gap);
            t.look_for_a_standstill(now);
            assert_eq!(wait(&mut t, &mut now, 100), !anew, "{gap}");
            assert_eq!(wait(&mut t, &mut now, 500), anew, "{gap}");
        }
    }

    #[test]
    fn without_peers_or_work_a_sync_is_never_stuck() {
        let (mut t, mut now) = stands();
        connected(&mut t, &[]);
        assert!(!wait(&mut t, &mut now, 100_000));
        let mut p = short_of(305);
        p.update_headers(headers(SyncState::Syncing, 305, 400));
        t.on_progress(&p);
        assert!(!wait(&mut t, &mut now, 100_000));
        connected(&mut t, &[PEER]);
        // The filter headers have not begun, or nothing is missing.
        p.update_headers(headers(SyncState::Synced, 305, 305));
        p.update_filter_headers(filter_headers(SyncState::WaitForEvents, 300, 305));
        t.on_progress(&p);
        assert!(!wait(&mut t, &mut now, 100_000));
        p.update_filter_headers(filter_headers(SyncState::Synced, 305, 305));
        t.on_progress(&p);
        assert!(!wait(&mut t, &mut now, 100_000));
    }

    /// A gap leaves the peers and the headers as they were known: they count once the
    /// headers are reported anew.
    #[test]
    fn what_was_known_before_a_gap_does_not_count_after_it() {
        let (mut t, mut now) = stands();
        assert!(!wait(&mut t, &mut now, 599));
        now.wall += Duration::from_secs(3_600);
        assert!(!wait(&mut t, &mut now, 3_000), "one peer, from before");
        t.on_progress(&short_of(305));
        assert!(!wait(&mut t, &mut now, 100), "nothing new");
        let mut p = short_of(305);
        p.update_headers(headers(SyncState::Syncing, 305, 330));
        t.on_progress(&p);
        assert!(!wait(&mut t, &mut now, 100), "headers still come");
        t.on_progress(&short_of(330));
        assert!(wait(&mut t, &mut now, 5));
    }

    #[test]
    fn a_sync_that_was_through_once_starts_the_count_over() {
        let (mut t, mut now) = stands();
        wait(&mut t, &mut now, 599);
        let mut p = short_of(305);
        p.update_filter_headers(filter_headers(SyncState::Synced, 305, 305));
        let mut filters = FiltersProgress::default();
        filters.update_target_height(305);
        filters.update_committed_height(305);
        filters.set_state(SyncState::Synced);
        p.update_filters(filters);
        t.on_progress(&p);
        assert!(t.nothing_missing());
        assert!(!wait(&mut t, &mut now, 100_000), "nothing is missing");
        t.on_progress(&short_of(306));
        assert!(!wait(&mut t, &mut now, 599));
    }

    /// Whatever time a download takes: each part of it is a move.
    #[test]
    fn a_reset_ends_it_and_the_download_after_it_does_not_begin_it_again() {
        let (mut t, mut now) = stands();
        assert!(wait(&mut t, &mut now, 600));
        t.reset();
        assert!(!t.snapshot().stuck);
        connected(&mut t, &[PEER]);
        for at in (0..60).map(|n| n * 2_000) {
            let mut p = short_of(120_000);
            p.update_filter_headers(filter_headers(SyncState::Syncing, at, 120_000));
            t.on_progress(&p);
            assert!(!wait(&mut t, &mut now, 300));
        }
    }

    /// "Change peers" starts dash-spv again, which reports the same.
    #[test]
    fn a_change_of_peers_does_not_end_a_standstill() {
        let (mut t, mut now) = stands();
        wait(&mut t, &mut now, 400);
        t.set_running(false);
        wait(&mut t, &mut now, 20);
        t.set_running(true);
        t.on_progress(&SyncProgress::default());
        wait(&mut t, &mut now, 5);
        connected(&mut t, &[PEER]);
        t.on_progress(&short_of(306));
        assert!(!wait(&mut t, &mut now, 199));
        assert!(wait(&mut t, &mut now, 1), "ten minutes in all");
    }

    /// The quorum provider's "masternode sync" (E0-10b): the headers and
    /// masternode phases done, whatever the filter phases do.
    #[test]
    fn masternodes_synced_needs_headers_and_masternodes() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Syncing, 500, 1000));
        p.update_masternodes(masternodes(SyncState::Syncing, 400, 1000));
        p.update_filter_headers(filter_headers(SyncState::Syncing, 400, 1000));
        t.on_progress(&p);
        assert!(!t.masternodes_synced());
        p.update_masternodes(masternodes(SyncState::WaitForEvents, 1000, 1000));
        t.on_progress(&p);
        assert!(!t.masternodes_synced(), "headers are still syncing");
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        t.on_progress(&p);
        assert!(t.masternodes_synced());
        assert!(!t.snapshot().caught_up, "filter headers are still syncing");
    }

    #[test]
    fn backfill_advances_sync_without_moving_the_tip() {
        let mut t = running();
        let mut p = SyncProgress::default();
        let mut h = headers(SyncState::Synced, 1000, 1000);
        h.update_missing_below(500);
        p.update_headers(h);
        t.on_progress(&p);
        let s = t.snapshot();
        assert!(!s.caught_up && !s.phases[0].done);
        assert_eq!(s.active_phase, Some(SyncPhase::Headers));
        assert_eq!(s.phases[0].current_height, Some(500));
        assert_eq!(s.tip_height, Some(1000));
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall());
        let mut h = headers(SyncState::Synced, 1000, 1000);
        h.update_missing_below(400);
        p.update_headers(h);
        t.on_progress(&p);
        assert_eq!(t.stalled_for(), None);
        assert_eq!(t.snapshot().phases[0].current_height, Some(600));
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        let mut f = filter_headers(SyncState::Syncing, 1000, 1000);
        f.update_missing_below(300);
        p.update_filter_headers(f);
        t.on_progress(&p);
        assert_eq!(t.snapshot().active_phase, Some(SyncPhase::FilterHeaders));
        assert_eq!(t.snapshot().phases[1].current_height, Some(700));
        p.update_filter_headers(filter_headers(SyncState::Synced, 1000, 1000));
        t.on_progress(&p);
        assert!(t.caught_up());
    }

    fn scanning(committed: u32, target: u32) -> FiltersProgress {
        let mut f = FiltersProgress::default();
        f.set_state(SyncState::Syncing);
        f.update_target_height(target);
        f.update_committed_height(committed);
        f
    }

    /// The field case (rc.63): a wallet with 33,000 transactions reads blocks
    /// for half an hour before dash-spv stores the first batch, and for
    /// minutes between two of its reports.
    #[test]
    fn blocks_read_between_two_stored_batches_are_progress() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 2_593_143, 2_593_143));
        p.update_filters(scanning(2_167_092, 2_593_143));
        t.on_progress(&p);
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.on_block_read(2_180_781));
        assert!(!t.check_stall(), "a wallet's block event is progress");
        let s = t.snapshot();
        let scan = s.scan.unwrap();
        assert_eq!((scan.from_height, scan.height), (2_167_092, 2_180_781));
        assert_eq!((scan.blocks_read, scan.went_back), (1, false));
        assert_eq!(s.phases[2].current_height, Some(2_180_781));

        t.on_block_read(2_180_781);
        assert_eq!(t.snapshot().scan.unwrap().blocks_read, 1, "two wallets");

        // A block that turned out not to concern the wallet has no event.
        let mut blocks = dash_spv::BlocksProgress::default();
        blocks.set_state(SyncState::Syncing);
        blocks.add_processed(40);
        blocks.update_last_processed(2_206_956);
        p.update_blocks(blocks);
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.on_progress(&p));
        assert!(!t.check_stall(), "dash-spv's own count is progress");
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.height, scan.blocks_read), (2_206_956, 40));

        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall(), "no block, no filter: a stall");
        assert!(t.on_block_read(2_207_000));
        assert_eq!(t.stalled_for(), None);
    }

    /// A rewind leaves the abandoned scan's blocks queued: they are work, not
    /// the place of the new scan.
    #[test]
    fn a_scan_that_went_back_starts_from_its_floor() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 2_593_143, 2_593_143));
        p.update_filters(scanning(2_439_975, 2_593_143));
        t.on_progress(&p);
        t.on_block_read(2_477_044);
        let mut waiting = scanning(2_363_409, 2_593_143);
        waiting.set_state(SyncState::WaitForEvents);
        p.update_filters(waiting);
        t.on_progress(&p);
        assert_eq!(t.snapshot().scan, None, "older headers first");
        p.update_filters(scanning(2_363_409, 2_593_143));
        t.on_progress(&p);
        t.on_block_read(2_440_100);
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.from_height, scan.height), (2_363_409, 2_363_409));
        assert!(scan.went_back);
        t.on_block_read(2_370_000);
        assert_eq!(t.snapshot().scan.unwrap().height, 2_370_000);
        t.on_block_read(2_365_000);
        assert_eq!(t.snapshot().scan.unwrap().height, 2_370_000, "never back");
        p.update_filters(scanning(2_440_000, 2_593_143));
        t.on_progress(&p);
        t.on_block_read(2_441_000);
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.height, scan.went_back), (2_441_000, false));
    }

    /// dash-spv starts its count of blocks at 0 and its last block at the
    /// wallets' own height, up to 80,000 past the stored one after a quit in
    /// the middle, or another wallet's tip.
    #[test]
    fn where_the_last_run_left_off_is_no_progress() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 2_593_143, 2_593_143));
        p.update_filters(scanning(2_167_092, 2_593_143));
        let mut blocks = dash_spv::BlocksProgress::default();
        blocks.set_state(SyncState::Syncing);
        blocks.update_last_processed(2_239_000);
        p.update_blocks(blocks.clone());
        t.on_progress(&p);
        assert_eq!(t.snapshot().scan.unwrap().height, 2_167_092);
        blocks.add_processed(1);
        blocks.update_last_processed(2_168_000);
        p.update_blocks(blocks);
        t.on_progress(&p);
        assert_eq!(t.snapshot().scan.unwrap().height, 2_168_000);
    }

    #[test]
    fn a_lost_connection_keeps_the_scans_start() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 1_000_000, 1_000_000));
        p.update_filters(scanning(200_000, 1_000_000));
        t.on_progress(&p);
        let mut f = scanning(700_000, 1_000_000);
        f.set_state(SyncState::WaitingForConnections);
        p.update_filters(f.clone());
        t.on_progress(&p);
        f.update_committed_height(705_000);
        p.update_filters(f);
        t.on_progress(&p);
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.from_height, scan.height), (200_000, 705_000));
    }

    #[test]
    fn a_scan_ends_with_the_sync_and_the_next_one_starts_there() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        let mut f = scanning(1000, 1000);
        f.set_state(SyncState::Synced);
        p.update_filters(f);
        t.on_progress(&p);
        assert!(t.caught_up());
        assert_eq!(t.snapshot().scan, None);
        assert!(!t.on_block_read(1000), "a new block says nothing");
        p.update_headers(headers(SyncState::Synced, 1002, 1002));
        p.update_filters(scanning(1000, 1002));
        t.on_progress(&p);
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.from_height, scan.height), (1000, 1000));
        assert_eq!((scan.target_height, scan.went_back), (1002, false));
        t.set_running(false);
        assert_eq!(t.snapshot().scan, None);
    }

    /// The wallet's height is known before what there is to scan: a new
    /// wallet's scan starts at its birth, not at 0.
    #[test]
    fn a_scan_starts_where_the_filters_begin() {
        let mut t = running();
        let mut p = SyncProgress::default();
        let mut f = FiltersProgress::default();
        f.update_target_height(5000);
        p.update_filters(f);
        t.on_progress(&p);
        assert_eq!(t.snapshot().scan, None, "headers first");
        p.update_filters(scanning(4000, 5000));
        t.on_progress(&p);
        let scan = t.snapshot().scan.unwrap();
        assert_eq!((scan.from_height, scan.height), (4000, 4000));
        // Only the masternode list is left.
        let mut f = scanning(5000, 5000);
        f.set_state(SyncState::Synced);
        p.update_filters(f);
        p.update_masternodes(masternodes(SyncState::Syncing, 100, 5000));
        t.on_progress(&p);
        assert!(!t.caught_up());
        assert_eq!(t.snapshot().scan, None);
    }

    #[test]
    fn verified_filters_clear_stalls_without_repeating_snapshots_or_advancing_the_scan() {
        let mut t = running();
        let mut p = SyncProgress::default();
        let mut f = FiltersProgress::default();
        f.set_state(SyncState::Syncing);
        f.update_target_height(5000);
        f.update_committed_height(99);
        p.update_filters(f.clone());
        t.on_progress(&p);
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall());
        f.add_processed(1000);
        p.update_filters(f.clone());
        assert!(t.on_progress(&p));
        assert_eq!(t.stalled_for(), None);
        f.add_processed(1000);
        p.update_filters(f.clone());
        assert!(!t.on_progress(&p));
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.snapshot().seconds_since_progress.unwrap() >= STALL_AFTER.as_secs());
        f.add_processed(1000);
        p.update_filters(f);
        assert!(
            t.on_progress(&p),
            "clear a stall read before the notice tick"
        );
        assert!(!t.check_stall());
        assert!(!t.caught_up());
        assert_eq!(t.snapshot().phases[2].current_height, Some(99));
    }

    #[test]
    fn syncing_phase_is_active_and_not_caught_up() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        p.update_filter_headers(filter_headers(SyncState::Syncing, 400, 1000));
        t.on_progress(&p);
        let s = t.snapshot();
        assert!(!s.caught_up);
        assert_eq!(s.active_phase, Some(SyncPhase::FilterHeaders));
        assert_eq!(s.phases[1].current_height, Some(400));
        assert_eq!(s.phases[1].target_height, Some(1000));
        assert!(s.seconds_since_progress.is_some());
    }

    #[test]
    fn idle_before_any_target_is_not_caught_up() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::WaitForEvents, 0, 0));
        t.on_progress(&p);
        assert!(!t.snapshot().caught_up);
        // A phase behind its target while idle is not done either.
        p.update_headers(headers(SyncState::WaitForEvents, 900, 1000));
        t.on_progress(&p);
        assert!(!t.snapshot().caught_up);
    }

    #[test]
    fn stopped_client_is_never_caught_up_and_has_no_peers() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 10, 10));
        t.on_progress(&p);
        t.on_network_event(&NetworkEvent::PeersUpdated {
            addresses: vec!["127.0.0.1:19899".parse().unwrap()],
            best_height: 10,
        });
        assert_eq!(t.snapshot().connected_peers, 1);
        assert_eq!(t.peers().len(), 1);
        assert!(t.snapshot().caught_up);
        t.set_running(false);
        let s = t.snapshot();
        assert!(!s.caught_up && !s.running);
        assert_eq!(s.connected_peers, 0);
        assert_eq!(s.tip_height, Some(10), "stored heights stay");
        assert!(t.peers().is_empty());
    }

    #[test]
    fn stall_is_reported_once_and_cleared_by_progress() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Syncing, 10, 1000));
        t.on_progress(&p);
        assert!(!t.check_stall());
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall());
        assert!(!t.check_stall(), "one notice per stall");
        p.update_headers(headers(SyncState::Syncing, 20, 1000));
        t.on_progress(&p);
        assert!(!t.check_stall());
        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall(), "a new stall is reported again");
    }

    #[test]
    fn peer_events_track_connections() {
        let mut t = running();
        let a: SocketAddr = "10.0.0.1:9999".parse().unwrap();
        let b: SocketAddr = "10.0.0.2:9999".parse().unwrap();
        assert!(t.on_network_event(&NetworkEvent::PeerConnected(a)));
        assert_eq!(t.snapshot().peer_arrivals, 1);
        assert!(t.on_network_event(&NetworkEvent::PeersUpdated {
            addresses: vec![a, b],
            best_height: 0,
        }));
        assert_eq!(t.snapshot().peer_arrivals, 2, "one is new");
        assert!(t.on_network_event(&NetworkEvent::PeerDisconnected(a)));
        assert_eq!(t.snapshot().peer_arrivals, 2);
        let peers = t.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].address, b.to_string());
        assert!(peers[0].connected_since.is_some());
        assert!(peers[0].user_agent.is_none());
        t.on_network_event(&NetworkEvent::PeerConnected(a));
        assert_eq!(t.snapshot().peer_arrivals, 3, "it came back");
        t.set_running(false);
        t.set_running(true);
        assert_eq!(t.snapshot().peer_arrivals, 3);
        t.on_network_event(&NetworkEvent::PeerConnected(a));
        assert_eq!(t.snapshot().peer_arrivals, 4, "after a new start, too");
    }

    /// Hosts see a check of the stored data only once it takes a while, and no
    /// longer once SPV runs or it ended, however it did.
    #[test]
    fn a_check_of_the_stored_data_is_seen_only_while_it_takes_long() {
        let at = |percent| DataCheck { percent };
        let mut tracker = SyncTracker::default();
        tracker.check_begins();
        let first = tracker.check_number();
        assert_eq!(tracker.snapshot().checking, None, "a quick start");
        tracker.checking_since(CHECK_QUIET);
        assert_eq!(tracker.snapshot().checking, Some(at(None)));
        let quiet = CHECK_QUIET.as_secs();
        assert!(tracker.snapshot().seconds_since_progress.unwrap() >= quiet);
        tracker.check_moved(first, at(Some(4)));
        assert_eq!(
            tracker.snapshot().checking,
            Some(at(Some(4))),
            "still the same check"
        );
        assert!(tracker.snapshot().seconds_since_progress.unwrap() < quiet);
        tracker.set_running(true);
        assert_eq!(tracker.snapshot().checking, None);
        tracker.set_running(false);
        tracker.check_ends();
        assert_eq!(tracker.snapshot().checking, None);
        assert_eq!(tracker.snapshot().seconds_since_progress, None);
        tracker.check_moved(first, at(Some(5)));
        assert!(tracker.checking.is_none(), "given up, it says nothing");

        tracker.check_begins();
        assert_eq!(tracker.snapshot().checking, None, "the next start");
        tracker.check_opens(Opening::Read);
        tracker.checking_since(CHECK_STUCK);
        tracker.check_moved(first, at(Some(6)));
        assert!(tracker.opening_hangs(), "nor does it for a later check");
        assert_eq!(tracker.snapshot().checking, Some(at(None)));
        let second = tracker.check_number();
        tracker.check_moved(second, at(None));
        assert_eq!(
            tracker.checking.map(|checking| checking.opening),
            Some(Some(Opening::Read)),
            "that it moved leaves what it does"
        );

        tracker.check_ends();
        tracker.reset();
        tracker.check_begins();
        assert!(tracker.check_number() > second, "nor after a reset");
    }

    /// A run that failed shows as one that is off, until it is started again.
    #[test]
    fn a_failed_run_reads_stopped_until_the_next_start() {
        let mut t = running();
        assert!(t.snapshot().running);
        assert!(t.set_failed(), "the snapshot changed");
        assert!(!t.set_failed(), "told once");
        let failed = t.snapshot();
        assert!(!failed.running && !failed.caught_up);
        assert_eq!((failed.connected_peers, failed.active_phase), (0, None));
        t.set_running(false);
        assert!(t.set_running(true) && t.snapshot().running);
        assert!(!t.failed());
    }

    /// Only dash-spv's reading hangs a start: the engine's own look ends with
    /// a stop, and cutting a rewrite short costs all of the chain data.
    #[test]
    fn a_start_hangs_only_while_dash_spv_reads_for_long() {
        let hangs = |opening, moved: Duration| {
            let mut tracker = SyncTracker::default();
            tracker.check_begins();
            if let Some(opening) = opening {
                tracker.check_opens(opening);
            }
            tracker.checking_since(moved);
            let quiet = tracker.snapshot().seconds_since_progress;
            (tracker.opening_hangs(), quiet)
        };
        let long = Some(CHECK_STUCK.as_secs());
        assert_eq!(hangs(Some(Opening::Read), CHECK_STUCK), (true, long));
        assert_eq!(hangs(Some(Opening::Rewrite), CHECK_STUCK), (false, None));
        assert_eq!(hangs(None, CHECK_STUCK), (false, long));
        let less = CHECK_STUCK - Duration::from_secs(1);
        assert!(!hangs(Some(Opening::Read), less).0);
        assert!(!SyncTracker::default().opening_hangs());
    }

    #[test]
    fn snapshot_omits_tip_time_when_height_advances_before_lookup() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Syncing, 100, 1000));
        t.on_progress(&p);
        t.set_tip_time(100, Some(1_700_000_000));
        assert_eq!(t.snapshot().tip_height, Some(100));
        assert_eq!(t.snapshot().tip_time, Some(1_700_000_000));

        p.update_headers(headers(SyncState::Syncing, 101, 1000));
        t.on_progress(&p);
        let snap = t.snapshot();
        assert_eq!(snap.tip_height, Some(101));
        assert_eq!(snap.tip_time, None);

        t.set_tip_time(101, Some(1_700_000_150));
        assert_eq!(t.snapshot().tip_time, Some(1_700_000_150));
    }

    fn filters(state: SyncState, committed: u32, target: u32) -> FiltersProgress {
        let mut f = FiltersProgress::default();
        f.update_target_height(target);
        f.update_committed_height(committed);
        f.set_state(state);
        f
    }

    #[test]
    fn leaving_caught_up_after_idle_resets_stall_clock() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        p.update_filter_headers(filter_headers(SyncState::Synced, 1000, 1000));
        p.update_filters(filters(SyncState::Synced, 1000, 1000));
        p.update_masternodes(masternodes(SyncState::Synced, 1000, 1000));
        assert!(t.on_progress(&p));
        assert!(t.caught_up());

        t.last_progress = Instant::now() - STALL_AFTER;

        p.update_filters(filters(SyncState::Syncing, 400, 1000));
        assert!(t.on_progress(&p));
        let s = t.snapshot();
        assert!(!s.caught_up);
        assert!(s.seconds_since_progress.unwrap() < STALL_AFTER.as_secs());
        assert!(!t.check_stall());
        assert_eq!(t.stalled_for(), None);

        t.last_progress = Instant::now() - STALL_AFTER;
        assert!(t.check_stall());
        assert!(t.stalled_for().unwrap() >= STALL_AFTER.as_secs());
    }

    #[test]
    fn target_bump_resets_clock_only_when_leaving_caught_up() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::WaitForEvents, 1000, 1000));
        p.update_filter_headers(filter_headers(SyncState::WaitForEvents, 1000, 1000));
        p.update_filters(filters(SyncState::WaitForEvents, 1000, 1000));
        p.update_masternodes(masternodes(SyncState::WaitForEvents, 1000, 1000));
        assert!(t.on_progress(&p));
        assert!(t.caught_up());

        t.last_progress = Instant::now() - STALL_AFTER;

        p.update_filters(filters(SyncState::Syncing, 1000, 1002));
        assert!(t.on_progress(&p));
        assert!(!t.caught_up());
        assert!(t.snapshot().seconds_since_progress.unwrap() < STALL_AFTER.as_secs());
        assert!(!t.check_stall());

        t.last_progress = Instant::now() - STALL_AFTER;
        p.update_filters(filters(SyncState::Syncing, 1000, 1003));
        assert!(t.on_progress(&p));
        assert!(t.check_stall());
    }

    #[test]
    fn verified_filters_while_caught_up_do_not_report_a_stall_clear() {
        let mut t = running();
        let mut p = SyncProgress::default();
        p.update_headers(headers(SyncState::Synced, 1000, 1000));
        p.update_filter_headers(filter_headers(SyncState::Synced, 1000, 1000));
        let mut f = filters(SyncState::Synced, 1000, 1000);
        p.update_filters(f.clone());
        p.update_masternodes(masternodes(SyncState::Synced, 1000, 1000));
        assert!(t.on_progress(&p));
        assert!(t.caught_up());

        t.last_progress = Instant::now() - STALL_AFTER;
        f.add_processed(1);
        p.update_filters(f);
        assert!(!t.on_progress(&p));
        assert!(t.caught_up());
    }
}
