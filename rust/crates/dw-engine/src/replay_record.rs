//! The replay record (0.1.x row 58). A rewind of a wallet's filter
//! checkpoint credits again, from their funding blocks, the coins it spent
//! above the new checkpoint until their spends replay, and the stored coin
//! keeps that credit (`UPSERT_UTXO_SQL` resets the spent mark) while the
//! stored checkpoint does not go down (monotonic-max). A quit mid-replay
//! would leave the coin spendable for good. So each rewind first stores a
//! record (app.sqlite, the wallet's `replay` setting), which goes once a
//! store above its target is committed, or at a clean close with the
//! replay back and stored; a session that opens with a record rewinds the
//! wallet to it again and refuses its spends until the replay is back
//! (`NetworkSession::resume_replay`).
//!
//! The record's start follows the replay ([`ReplayRecords::follow`]), so an
//! app closed again and again gets through a long one. It moves up only to
//! a committed checkpoint of the scan since the last rewind ([`Scan`]), and
//! no coin is stored credited at or below it ([`ReplayRecords::before_store`]):
//! every coin the store holds unspent then has its spends up to the start
//! stored too. The wallet store commits without waiting for the disk, and
//! app.sqlite does wait: the store is synced before a start goes up or a
//! record goes ([`ReplayRecords::write`]), or a power loss could keep that
//! and lose the spends below it.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use dw_appdb::AppDb;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use tokio::sync::{Mutex, mpsc};

use crate::coins::appdb_job;
use crate::events::SessionHub;
use crate::keys::{WIDE_SCAN_SETTING, WideScan};
use crate::session::Manager;
use crate::{EngineError, WalletId};

const KEY: &str = "replay";

/// How often a record's start follows its replay at most: each time waits
/// for the disk. A commit within that time moves it once the time is over:
/// a scan can commit many batches at once and then none for minutes.
pub(crate) const FOLLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a clean close, of the session or of one wallet, waits for the
/// notes of its last commits. After that no start of a closed session moves
/// any more: it waits only for a write under way.
const SETTLE_AT_CLOSE: std::time::Duration = std::time::Duration::from_secs(2);

/// A wallet's unfinished replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReplayRecord {
    /// The highest checkpoint the wallet had when it was rewound: the
    /// replay is done once a store above it is committed.
    pub target: u32,
    /// Where a resume starts: the lowest checkpoint a rewind lowered it to,
    /// or the highest one the replay has stored since
    /// ([`ReplayRecords::follow`]).
    pub reached: u32,
    /// The user cancelled the replay: it is not resumed, and spends are
    /// refused until a rewind to `reached` or below.
    pub cancelled: bool,
    /// When a fork lowered the target: the highest checkpoint the wallet
    /// can have stored before it (0: no fork did). A stored checkpoint at
    /// it or below is the old chain's, which the replay does not reach, so
    /// the record stays until the wallet's checkpoint is back at it.
    pub forked_from: u32,
}

impl ReplayRecord {
    /// What a stored value this build cannot read stands for: a hold, which
    /// the resume raises to the wallet's birth height, so that a rescan
    /// from the birth height replays whatever it was.
    pub(crate) const UNREADABLE: Self = Self {
        target: 0,
        reached: 0,
        cancelled: true,
        forked_from: 0,
    };

    fn encode(&self) -> String {
        format!(
            "2:{}:{}:{}:{}",
            self.target,
            self.reached,
            u8::from(self.cancelled),
            self.forked_from
        )
    }

    /// Whether a wallet whose checkpoint is `live` is past the old chain's
    /// stored checkpoint, if a fork left one ([`Self::forked_from`]).
    fn past_fork(&self, live: u32) -> bool {
        live >= self.forked_from
    }

    /// A value this build cannot read, or one that starts its replay above
    /// its target, is [`Self::UNREADABLE`]. A version 1 value has no fork.
    fn decode(value: &str) -> Self {
        let parsed = (|| {
            let mut parts = value.split(':');
            let version = parts.next()?;
            if version != "1" && version != "2" {
                return None;
            }
            let target = parts.next()?.parse().ok()?;
            let reached = parts.next()?.parse().ok()?;
            let cancelled = match parts.next()? {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            let forked_from = match version {
                "1" => 0,
                _ => parts.next()?.parse().ok()?,
            };
            (parts.next().is_none() && reached <= target).then_some(Self {
                target,
                reached,
                cancelled,
                forked_from,
            })
        })();
        parsed.unwrap_or_else(|| {
            tracing::warn!(
                value,
                "unreadable replay record: spends wait for a rescan from the birth height"
            );
            Self::UNREADABLE
        })
    }

    /// `old` with a rewind to `checkpoint` of a replay done at `target`:
    /// overlapping rewinds replay from the lowest to the highest.
    pub(crate) fn merged(old: Option<Self>, checkpoint: u32, target: u32) -> Self {
        match old {
            None => Self {
                target,
                reached: checkpoint,
                cancelled: false,
                forked_from: 0,
            },
            Some(r) => Self {
                target: r.target.max(target),
                reached: r.reached.min(checkpoint),
                // As `WalletState::note_rewind`: a rewind to the hold or
                // below replays what the cancel skipped.
                cancelled: r.cancelled && checkpoint > r.reached,
                ..r
            },
        }
    }

    /// A hold below `floor`, the checkpoint a rescan from the wallet's
    /// birth height rewinds to, is that rescan's (as the resume holds it).
    fn lifted(self, floor: u32) -> Self {
        if self.cancelled && self.reached < floor {
            Self {
                reached: floor,
                target: self.target.max(floor),
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Debug)]
pub(crate) enum ReplayNote {
    /// The persister committed a store whose checkpoint is `height`.
    Committed { wallet: WalletId, height: u32 },
    /// A fork truncated the wallet to `height`; the highest checkpoint the
    /// hub had seen was `from`.
    Truncated {
        wallet: WalletId,
        height: u32,
        from: u32,
    },
    /// Something for which the hub held `wallet`'s record ([`ReplayRecords`]'s
    /// `held`) is over: its rescan, its opening or an abandon. The store that
    /// ends the record can have come before.
    Unheld(WalletId),
    /// The app may end soon, or the wallet named is closed: the starts, or
    /// that wallet's, follow what is stored now, however recently they moved
    /// ([`FOLLOW_EVERY`]).
    Catchup(Option<WalletId>),
    /// Answered once every note before it is applied.
    Settled(tokio::sync::oneshot::Sender<()>),
}

/// What tells a commit of the scan since a wallet's last rewind from one a
/// batch made before it, whose event the persistence adapter still held.
/// key-wallet's account generation goes up with every lowering of the
/// checkpoint, whoever makes it. The library marks the events in flight at
/// its own (`RewindBarrier`) and the adapter drops them; at ours nothing
/// marks them, so ours counts only with none in flight.
#[derive(Debug, Default, Clone, Copy)]
struct Scan {
    /// The wallet's commits this session.
    commits: u64,
    /// How many of them came before the wallet was last removed: a note of
    /// theirs, applied once it is imported again, changes no record.
    removed: u64,
    /// A generation, and the number of commits above which each is of the
    /// scan since the lowering that began it.
    since: Option<(u64, u64)>,
    /// The generation and checkpoint up to which all the scan reported is
    /// stored.
    stored: Option<(u64, u32)>,
    /// The lowest rewind an abandon recorded and has not made yet: the
    /// record starts there, and the scan goes on above it. `pending` holds
    /// the other rewinds stored ahead, and also keeps their records from
    /// ending.
    ahead: Option<u32>,
    /// One of our rewinds ran with commits in flight: none of this session
    /// can be placed any more.
    lost: bool,
    /// When the record's start last followed the replay this session
    /// ([`FOLLOW_EVERY`]).
    followed: Option<std::time::Instant>,
    /// The last commit's height and number, when it would have ended the
    /// record had the hub not held it ([`ReplayNote::Unheld`]).
    held: Option<(u32, u64)>,
}

/// The session's replay records: every read and write of one goes through
/// `records`, so each wallet has one writer.
pub(crate) struct ReplayRecords {
    appdb: Arc<AppDb>,
    /// wallet.sqlite.
    wallet_db: std::path::PathBuf,
    /// What app.sqlite holds, for the wallets read so far (`None`: none).
    records: Mutex<HashMap<WalletId, Option<ReplayRecord>>>,
    /// Each note, a commit's with its number ([`Scan::commits`]).
    notes: mpsc::UnboundedSender<(ReplayNote, u64)>,
    receiver: std::sync::Mutex<Option<mpsc::UnboundedReceiver<(ReplayNote, u64)>>>,
    scans: std::sync::Mutex<HashMap<WalletId, Scan>>,
    hub: std::sync::OnceLock<Weak<SessionHub>>,
    /// Whether SPV started this session: no commit is in flight before.
    scanning: std::sync::atomic::AtomicBool,
    /// Whether a clean close has waited long enough ([`SETTLE_AT_CLOSE`]).
    closing: std::sync::atomic::AtomicBool,
    /// The start of each record app.sqlite holds, or may hold after a read
    /// or a write that failed: no lower than it.
    starts: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// This session's commits: each wallet's highest committed checkpoint,
    /// and whether a store of its Core changes failed (the persistence
    /// adapter then holds its stored checkpoint back for the session).
    commits: std::sync::Mutex<HashMap<WalletId, (u32, bool)>>,
    /// The highest checkpoint a batch made before one of this session's
    /// rewinds of the wallet can carry: the in-session clear needs a
    /// commit above it as well as above the target, which a fork or a
    /// resume can leave lower.
    stale: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// Truncations noted ([`ReplayNote::Truncated`]: height, and the
    /// highest checkpoint seen before) and not yet applied to the wallet's
    /// record, in order: every read applies them first, so a write that
    /// follows a note sees it.
    truncations: std::sync::Mutex<HashMap<WalletId, Vec<(u32, u32)>>>,
    /// The highest checkpoint a wallet can have stored before one of this
    /// session's forks, above the chain the fork left: a record written
    /// after it keeps it as `forked_from`, as one the fork truncated does.
    forked: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// The old chain's checkpoints a record's `forked_from` is lifted to
    /// ([`Self::lift`]) and not yet stored: every read lifts it again,
    /// and no record ends while one is noted.
    lifts: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// Rewinds whose record is stored ahead of the change that makes them
    /// and that have not taken effect: each wallet's lowest such
    /// checkpoint. Until the checkpoint is down there, a commit above the
    /// target is no sign the replay ran, so no record of such a wallet
    /// ends (#1234).
    pending: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// Tests: each wallet's last committed checkpoint.
    #[cfg(test)]
    last_commits: std::sync::Mutex<HashMap<WalletId, u32>>,
    /// Tests: holds the next commit's note before it is applied.
    #[cfg(test)]
    pub(crate) pause_commit: std::sync::Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: holds the next truncation's note before it is applied.
    #[cfg(test)]
    pub(crate) pause_truncated: std::sync::Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// Tests: a close clears nothing, as a crash.
    #[cfg(test)]
    pub(crate) crash_on_close: std::sync::atomic::AtomicBool,
    /// Tests: the next recorded rewind fails after its record is stored,
    /// as a quit there would leave it.
    #[cfg(test)]
    pub(crate) crash_after_write: std::sync::atomic::AtomicBool,
    /// Tests: every write fails.
    #[cfg(test)]
    pub(crate) fail_writes: std::sync::atomic::AtomicBool,
    /// Tests: every read fails.
    #[cfg(test)]
    pub(crate) fail_reads: std::sync::atomic::AtomicBool,
    /// Tests: [`FOLLOW_EVERY`], none by default.
    #[cfg(test)]
    pub(crate) follow_every: std::sync::Mutex<std::time::Duration>,
    /// Tests: runs once the wallet store is synced; its failure is the
    /// sync's.
    #[cfg(test)]
    pub(crate) on_sync: std::sync::Mutex<Option<SyncHook>>,
}

#[cfg(test)]
pub(crate) type SyncHook = Box<dyn Fn() -> std::io::Result<()> + Send>;

/// Waits until all `wallet_db` has committed is on disk. In WAL mode with
/// `synchronous=NORMAL` SQLite syncs the log only at a checkpoint, and the
/// database after it, before the log starts over: what is not in the synced
/// database is in the log. Without a log there is nothing to wait for.
pub(crate) fn sync_wallet_store(wallet_db: &std::path::Path) -> std::io::Result<()> {
    let mut log = wallet_db.as_os_str().to_owned();
    log.push("-wal");
    // Windows syncs only what is open for writing.
    match std::fs::OpenOptions::new().write(true).open(log) {
        // As SQLite does where the volume has no `F_FULLFSYNC`.
        #[cfg(target_vendor = "apple")]
        Ok(log) => log
            .sync_all()
            .or_else(|_| rustix::fs::fsync(&log).map_err(Into::into)),
        #[cfg(not(target_vendor = "apple"))]
        Ok(log) => log.sync_all(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether `wallet`'s stored replay was cancelled, or cannot be read: some
/// blocks below its checkpoint wait for a rescan.
pub(crate) fn cancelled_in(appdb: &AppDb, wallet: WalletId) -> Result<bool, dw_appdb::AppDbError> {
    let value = appdb.setting(&wallet.to_string(), KEY)?;
    Ok(value.is_some_and(|v| ReplayRecord::decode(&v).cancelled))
}

/// Whether `wallet` has a replay record stored, read from `appdb` alone
/// (an open, before its session's records are read).
pub(crate) fn stored_in(appdb: &AppDb, wallet: WalletId) -> Result<bool, dw_appdb::AppDbError> {
    Ok(appdb.setting(&wallet.to_string(), KEY)?.is_some())
}

impl ReplayRecords {
    pub(crate) fn new(appdb: Arc<AppDb>, wallet_db: std::path::PathBuf) -> Arc<Self> {
        let (notes, receiver) = mpsc::unbounded_channel();
        Arc::new(Self {
            appdb,
            wallet_db,
            records: Mutex::new(HashMap::new()),
            notes,
            receiver: std::sync::Mutex::new(Some(receiver)),
            scans: Default::default(),
            hub: Default::default(),
            scanning: Default::default(),
            closing: Default::default(),
            starts: Default::default(),
            commits: Default::default(),
            stale: Default::default(),
            truncations: Default::default(),
            forked: Default::default(),
            lifts: Default::default(),
            pending: Default::default(),
            #[cfg(test)]
            last_commits: Default::default(),
            #[cfg(test)]
            pause_commit: Default::default(),
            #[cfg(test)]
            pause_truncated: Default::default(),
            #[cfg(test)]
            crash_on_close: Default::default(),
            #[cfg(test)]
            crash_after_write: Default::default(),
            #[cfg(test)]
            fail_writes: Default::default(),
            #[cfg(test)]
            fail_reads: Default::default(),
            #[cfg(test)]
            follow_every: Default::default(),
            #[cfg(test)]
            on_sync: Default::default(),
        })
    }

    /// Queues `note` for the task [`Self::start`] runs.
    pub(crate) fn note(&self, note: ReplayNote) {
        let mut number = 0;
        match note {
            ReplayNote::Committed { wallet, height } => {
                let mut commits = self.commits.lock().unwrap_or_else(|p| p.into_inner());
                let entry = commits.entry(wallet).or_default();
                entry.0 = entry.0.max(height);
                number = self.scan(wallet, |s| {
                    s.commits += 1;
                    s.commits
                });
            }
            ReplayNote::Truncated {
                wallet,
                height,
                from,
            } => (self.truncations.lock().unwrap_or_else(|p| p.into_inner()))
                .entry(wallet)
                .or_default()
                .push((height, from)),
            ReplayNote::Unheld(_) | ReplayNote::Catchup(_) | ReplayNote::Settled(_) => {}
        }
        #[cfg(test)]
        let commit = match &note {
            ReplayNote::Committed { wallet, height } => Some((*wallet, *height)),
            _ => None,
        };
        let _ = self.notes.send((note, number));
        // Seen only once its note is ahead of a later `settled`.
        #[cfg(test)]
        if let Some((wallet, height)) = commit {
            (self.last_commits.lock().unwrap_or_else(|p| p.into_inner())).insert(wallet, height);
        }
    }

    /// Tests: queues `note` as the commit `number`, after later ones.
    #[cfg(test)]
    pub(crate) fn note_late(&self, note: ReplayNote, number: u64) {
        let _ = self.notes.send((note, number));
    }

    /// The highest checkpoint of `wallet` committed in this session.
    pub(crate) fn highest_commit(&self, wallet: WalletId) -> Option<u32> {
        let commits = self.commits.lock().unwrap_or_else(|p| p.into_inner());
        commits.get(&wallet).map(|commit| commit.0)
    }

    /// A store of `wallet`'s Core changes failed.
    pub(crate) fn note_store_failed(&self, wallet: WalletId) {
        let mut commits = self.commits.lock().unwrap_or_else(|p| p.into_inner());
        commits.entry(wallet).or_default().1 = true;
    }

    /// A batch made before a rewind of `wallet` read now can carry
    /// checkpoint `height`.
    pub(crate) fn note_stale(&self, wallet: WalletId, height: u32) {
        let mut stale = self.stale.lock().unwrap_or_else(|p| p.into_inner());
        let entry = stale.entry(wallet).or_default();
        *entry = (*entry).max(height);
    }

    /// A rewind of `wallet` to `checkpoint` is recorded and has not taken
    /// effect. The caller holds the manager's write lock.
    pub(crate) fn note_pending(&self, wallet: WalletId, checkpoint: u32) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let entry = pending.entry(wallet).or_insert(checkpoint);
        *entry = (*entry).min(checkpoint);
    }

    /// `wallet`'s checkpoint is at `checkpoint` or below: the rewinds
    /// recorded to it or above have taken effect. The caller holds the
    /// manager's write lock.
    pub(crate) fn note_rewound(&self, wallet: WalletId, checkpoint: u32) {
        self.scan(wallet, |s| s.ahead = s.ahead.filter(|a| *a < checkpoint));
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        if pending.get(&wallet).is_some_and(|p| *p >= checkpoint) {
            pending.remove(&wallet);
        }
    }

    fn rewind_pending(&self, wallet: WalletId) -> bool {
        (self.pending.lock().unwrap_or_else(|p| p.into_inner())).contains_key(&wallet)
    }

    /// Whether the hub still waits on `wallet`'s replay: a cancel's hold,
    /// a load not yet resumed, or a rescan not back. No record of such a
    /// wallet ends.
    fn held(hub: &SessionHub, wallet: WalletId) -> bool {
        hub.wallet_state(&wallet)
            .is_some_and(|s| s.replay_cancelled.is_some() || s.loading)
            || (hub.rescan().as_ref()).is_some_and(|r| r.replaying(&wallet))
            || hub.abandon_batch_pending(&wallet)
            || hub
                .history
                .read_wallet(&wallet, |h| h.rescan_holds.values().any(|hold| !hold.armed))
    }

    /// After a clean shutdown of the manager, whose persistence adapter
    /// committed every event before it returned: a replay back at its
    /// target, with a store at the target or above committed and none of
    /// the wallet's failed this session, is stored whole, and its record
    /// goes, unless the hub still holds it or the checkpoint is not back at
    /// the old chain's a fork left stored. A fork's record first takes the
    /// old chain's checkpoint a commit above the wallet's showed
    /// ([`Self::lift`]), then the session's progress below that
    /// ([`Self::raise_forked`]), as its commits' notes may not be applied
    /// yet; one whose lift is not stored stays. The strict rule of
    /// [`Self::committed`] is for a running session, whose adapter may
    /// still hold a batch made before the rewind. The start of a replay not
    /// back yet follows the last commit first ([`ReplayNote::Catchup`]).
    pub(crate) async fn close(&self, manager: &Manager, hub: &SessionHub) {
        #[cfg(test)]
        if self
            .crash_on_close
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        self.catch_up(None).await;
        self.closing
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let commits = self
            .commits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let mut records = self.records.lock().await;
        for (wallet, (committed, failed)) in commits {
            if failed {
                continue;
            }
            let Some(live) = (wm.get_wallet_info(&wallet.0)).map(|i| i.core_wallet.synced_height())
            else {
                continue;
            };
            let record = match self.load(&mut records, wallet).await {
                Ok(Some(r)) => r,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record");
                    continue;
                }
            };
            // The session's commits whose notes are not applied yet.
            let r = if committed > live {
                let forked = self.old_chains_commit(wallet, committed, live);
                (self.lift(&mut records, wallet, record, committed, forked)).await
            } else {
                record
            };
            let r = (self.raise(&mut records, wallet, r, committed.min(live))).await;
            if Self::held(hub, wallet) {
                continue;
            }
            if !r.cancelled
                && live >= r.target
                && committed >= r.target
                && r.past_fork(live)
                && !self.lift_noted(wallet)
                && !self.rewind_pending(wallet)
                && let Err(e) = self.write(&mut records, wallet, None).await
            {
                tracing::warn!(error = %e, wallet = %wallet, "could not delete the finished replay record");
            }
        }
    }

    /// Applies the notes until the records are dropped (once).
    pub(crate) fn start(self: &Arc<Self>, manager: Weak<Manager>, hub: Weak<SessionHub>) {
        let receiver = self
            .receiver
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let Some(mut receiver) = receiver else {
            return;
        };
        let _ = self.hub.set(hub.clone());
        let records = Arc::downgrade(self);
        tokio::spawn(async move {
            // Each wallet's last commit that came too soon for its start to
            // follow ([`FOLLOW_EVERY`]), and when it is tried again.
            let mut early = HashMap::<WalletId, (u32, u64, tokio::time::Instant)>::new();
            loop {
                let next = early.iter().min_by_key(|(_, (_, _, at))| *at);
                let next = next.map(|(wallet, commit)| (*wallet, *commit));
                let note = match next {
                    None => receiver.recv().await,
                    Some((wallet, (height, number, at))) => {
                        match tokio::time::timeout_at(at, receiver.recv()).await {
                            Ok(note) => note,
                            Err(_) => {
                                let Some(records) = records.upgrade() else {
                                    break;
                                };
                                let again =
                                    (records.follow(wallet, height, number, &manager, &hub)).await;
                                early.remove(&wallet);
                                early.extend(again.map(|at| (wallet, (height, number, at))));
                                continue;
                            }
                        }
                    }
                };
                let Some((note, number)) = note else {
                    break;
                };
                let Some(records) = records.upgrade() else {
                    break;
                };
                match note {
                    // It must drop nothing of the next import's: a commit the
                    // hub holds, or one waiting to be followed.
                    ReplayNote::Committed { wallet, .. }
                        if records.of_a_removed_wallet(wallet, number) => {}
                    ReplayNote::Committed { wallet, height } => {
                        (records.committed(wallet, height, number, &manager, &hub)).await;
                        let again = (records.follow(wallet, height, number, &manager, &hub)).await;
                        early.remove(&wallet);
                        early.extend(again.map(|at| (wallet, (height, number, at))));
                        if let Some(hub) = hub.upgrade() {
                            hub.look_for_returned(wallet);
                        }
                    }
                    ReplayNote::Truncated { wallet, .. } => records.truncated(wallet).await,
                    ReplayNote::Unheld(wallet) => {
                        if let Some((height, number)) = records.scan(wallet, |s| s.held.take()) {
                            (records.end(wallet, height, number, &manager, &hub)).await;
                        }
                    }
                    ReplayNote::Catchup(only) => {
                        let due: Vec<_> =
                            (early.extract_if(|w, _| only.is_none_or(|only| only == *w))).collect();
                        for (wallet, (height, number, _)) in due {
                            records.scan(wallet, |s| s.followed = None);
                            (records.follow(wallet, height, number, &manager, &hub)).await;
                        }
                    }
                    ReplayNote::Settled(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
    }

    /// Tests: the checkpoint of `wallet`'s last committed store.
    #[cfg(test)]
    pub(crate) fn last_commit(&self, wallet: WalletId) -> Option<u32> {
        (self.last_commits.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .copied()
    }

    /// The starts follow what is stored now ([`ReplayNote::Catchup`]), before
    /// the session closes, or `wallet`'s before that does. That does not wait
    /// long: a start that stays lower is safe.
    pub(crate) async fn catch_up(&self, wallet: Option<WalletId>) {
        self.note(ReplayNote::Catchup(wallet));
        let _ = tokio::time::timeout(SETTLE_AT_CLOSE, self.settled()).await;
    }

    /// Waits until the notes queued so far are applied.
    pub(crate) async fn settled(&self) {
        let (done, applied) = tokio::sync::oneshot::channel();
        self.note(ReplayNote::Settled(done));
        let _ = applied.await;
    }

    /// `wallet`'s record, with the truncations noted so far applied. Each
    /// stays noted until its record is stored: one that cannot be fails
    /// the read, and the next read applies it again. A lift noted
    /// ([`Self::lift`]) follows them; one not stored is in the record read.
    async fn load(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        let mut record = self.load_stored(records, wallet).await?;
        while let Some((height, from)) = self.next_truncation(wallet) {
            record = (self.truncate_record(records, wallet, record, height, from)).await?;
            let mut noted = self.truncations.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(queue) = noted.get_mut(&wallet) {
                queue.remove(0);
                if queue.is_empty() {
                    noted.remove(&wallet);
                }
            }
        }
        let lift = (self.lifts.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .copied();
        if let Some(height) = lift {
            record = match record {
                Some(r) if r.forked_from < height => {
                    Some(self.lift(records, wallet, r, height, true).await)
                }
                stored => {
                    self.lift_stored(wallet, height);
                    stored
                }
            };
        }
        Ok(record)
    }

    /// The first truncation of `wallet` noted and not yet applied.
    fn next_truncation(&self, wallet: WalletId) -> Option<(u32, u32)> {
        (self.truncations.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .and_then(|queue| queue.first().copied())
    }

    async fn load_stored(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        #[cfg(test)]
        let fails = self.fail_reads.load(std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let fails = false;
        if !fails && let Some(record) = records.get(&wallet) {
            return Ok(*record);
        }
        let (db, scope) = (Arc::clone(&self.appdb), wallet.to_string());
        let read = match fails {
            true => Err(EngineError::Storage("replay record read failed".into())),
            false => appdb_job(db, move |db| db.setting(&scope, KEY)).await,
        };
        if read.is_err() {
            // It may start anywhere: `before_store` reads it.
            (self.starts.lock().unwrap_or_else(|p| p.into_inner())).insert(wallet, u32::MAX);
        }
        let record = read?.map(|value| ReplayRecord::decode(&value));
        self.cache(records, wallet, record);
        Ok(record)
    }

    /// Keeps `record`, which app.sqlite holds.
    fn cache(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: Option<ReplayRecord>,
    ) {
        records.insert(wallet, record);
        let mut starts = self.starts.lock().unwrap_or_else(|p| p.into_inner());
        match record {
            Some(r) => starts.insert(wallet, r.reached),
            None => starts.remove(&wallet),
        };
    }

    /// Stores `record`, durably. One that leaves out part of the replay the
    /// stored one names waits for the wallet store to be on disk first.
    async fn write(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: Option<ReplayRecord>,
    ) -> Result<(), EngineError> {
        self.write_with(records, wallet, record, Vec::new()).await
    }

    /// [`Self::write`] with `more` settings of the wallet, each `(scope, key,
    /// value)`, all or none stored.
    async fn write_with(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: Option<ReplayRecord>,
        more: Vec<(String, String, Option<String>)>,
    ) -> Result<(), EngineError> {
        let shorter = match (records.get(&wallet), record) {
            (Some(Some(old)), Some(new)) => new.reached > old.reached,
            (Some(None), _) => false,
            (Some(Some(_)), None) | (None, _) => true,
        };
        if shorter {
            let wallet_db = self.wallet_db.clone();
            tokio::task::spawn_blocking(move || sync_wallet_store(&wallet_db)).await??;
            #[cfg(test)]
            if let Some(hook) = &*self.on_sync.lock().unwrap() {
                hook()?;
            }
        }
        let (db, scope) = (Arc::clone(&self.appdb), wallet.to_string());
        let value = record.map(|r| r.encode());
        let store = move |db: &AppDb| {
            let more = (more.iter()).map(|(s, k, v)| (s.as_str(), k.as_str(), v.as_deref()));
            let writes: Vec<_> = more
                .chain([(scope.as_str(), KEY, value.as_deref())])
                .collect();
            db.set_scoped_settings_durable(&writes)
        };
        #[cfg(test)]
        let written = if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
            Err(EngineError::Storage("replay record write failed".into()))
        } else {
            appdb_job(db, store).await
        };
        #[cfg(not(test))]
        let written = appdb_job(db, store).await;
        match written {
            Ok(()) => {
                self.cache(records, wallet, record);
                if let Some(r) = record {
                    self.lift_stored(wallet, r.forked_from);
                }
                Ok(())
            }
            Err(e) => {
                // Read again next time: the write may or may not have landed.
                records.remove(&wallet);
                if let Some(r) = record {
                    let mut starts = self.starts.lock().unwrap_or_else(|p| p.into_inner());
                    let start = starts.entry(wallet).or_insert(r.reached);
                    *start = (*start).max(r.reached);
                }
                Err(e)
            }
        }
    }

    pub(crate) async fn get(&self, wallet: WalletId) -> Result<Option<ReplayRecord>, EngineError> {
        let mut records = self.records.lock().await;
        self.load(&mut records, wallet).await
    }

    /// `wallet`'s stored record, read without applying this session's forks
    /// or keeping it (a read through [`Self::get`] may store them). `Err`
    /// when it cannot be read.
    pub(crate) async fn stored(
        &self,
        wallet: WalletId,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        #[cfg(test)]
        if self.fail_reads.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(EngineError::Storage("replay record read failed".into()));
        }
        if let Some(record) = self.records.lock().await.get(&wallet) {
            return Ok(*record);
        }
        let (db, scope) = (Arc::clone(&self.appdb), wallet.to_string());
        let value = appdb_job(db, move |db| db.setting(&scope, KEY)).await?;
        Ok(value.map(|v| ReplayRecord::decode(&v)))
    }

    /// Stores, durably, a rewind of `wallet` to `checkpoint` whose replay
    /// is done at `target`, merged with its record, whose hold is no lower
    /// than `floor` (the wallet's birth height less one). Returns the
    /// record.
    pub(crate) async fn note_rewind(
        &self,
        wallet: WalletId,
        checkpoint: u32,
        target: u32,
        floor: u32,
    ) -> Result<ReplayRecord, EngineError> {
        let mut records = self.records.lock().await;
        let old = self.load(&mut records, wallet).await?;
        let record = self.with_forks(
            wallet,
            ReplayRecord::merged(old.map(|r| r.lifted(floor)), checkpoint, target),
        );
        if old != Some(record) {
            self.write(&mut records, wallet, Some(record)).await?;
        }
        Ok(record)
    }

    /// Whether the store has every block that `core`, the state of `wallet`, has again since
    /// its last rewind, and no replay is owed. The caller holds the manager's lock.
    pub(crate) async fn is_through(
        &self,
        wallet: WalletId,
        core: &key_wallet::wallet::managed_wallet_info::ManagedWalletInfo,
    ) -> Result<bool, EngineError> {
        let at = (core.account_generation(), core.synced_height());
        let Some(record) = self.get(wallet).await? else {
            let stored = self.scan(wallet, |s| {
                s.lost || s.stored.is_none_or(|stored| stored == at)
            });
            return Ok(stored && !self.rewind_pending(wallet));
        };
        Ok(!record.cancelled
            && at.1 >= record.target
            && record.past_fork(at.1)
            && !self.rewind_pending(wallet)
            && self.scan(wallet, |s| {
                !s.lost && s.ahead.is_none() && s.stored == Some(at)
            }))
    }

    /// Whether it can't be told any more this session which blocks the store of `wallet` has,
    /// and whether nothing was told of it yet.
    pub(crate) fn is_lost_or_untold(&self, wallet: WalletId) -> (bool, bool) {
        self.scan(wallet, |s| (s.lost, s.stored.is_none()))
    }

    fn scan<T>(&self, wallet: WalletId, f: impl FnOnce(&mut Scan) -> T) -> T {
        let mut scans = self.scans.lock().unwrap_or_else(|p| p.into_inner());
        f(scans.entry(wallet).or_default())
    }

    /// SPV is about to start: what each wallet holds is what is stored, and
    /// no commit is in flight, when it is the session's first start.
    pub(crate) async fn scan_starts(&self, manager: &Manager) {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        if (self.scanning).swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        for (id, info) in wm.get_all_wallet_infos() {
            let core = &info.core_wallet;
            let (generation, synced) = (core.account_generation(), core.synced_height());
            self.scan(WalletId(*id), |s| {
                s.since = Some((generation, s.commits));
                s.stored = Some((generation, synced));
            });
        }
    }

    /// An abandon recorded a rewind of `wallet` to `checkpoint` and makes it
    /// later. The caller holds the manager's write lock.
    pub(crate) fn note_ahead(&self, wallet: WalletId, checkpoint: u32) {
        self.scan(wallet, |s| {
            s.ahead = Some(s.ahead.map_or(checkpoint, |a| a.min(checkpoint)));
        });
    }

    /// `wallet` is about to be opened in a running session: its record is
    /// read before SPV can store a coin of it ([`Self::before_store`]).
    pub(crate) async fn wallet_opens(&self, wallet: WalletId) {
        let mut records = self.records.lock().await;
        if let Err(e) = self.load_stored(&mut records, wallet).await {
            tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record");
        }
    }

    /// `wallet` was opened in a running session, with checkpoint `loaded`:
    /// its generation started over, and the library drops what it had in
    /// flight when it was closed, but for the commit under way. With the
    /// scan still at `loaded`, nothing was reported since.
    pub(crate) async fn wallet_opened(
        &self,
        manager: &Manager,
        wallet: WalletId,
        loaded: Option<u32>,
    ) {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let at = (wm.get_wallet_info(&wallet.0))
            .map(|i| {
                (
                    i.core_wallet.account_generation(),
                    i.core_wallet.synced_height(),
                )
            })
            .filter(|(_, synced)| loaded == Some(*synced));
        self.scan(wallet, |s| {
            *s = Scan {
                commits: s.commits,
                removed: s.removed,
                since: at.map(|(generation, _)| (generation, s.commits + 1)),
                stored: at,
                ..Scan::default()
            }
        });
    }

    /// Tests: holds the records, as a task that reads or writes one does.
    #[cfg(test)]
    pub(crate) async fn hold(&self) -> impl Drop + '_ {
        self.records.lock().await
    }

    /// Tests: a rewind of `wallet` ran with a batch in flight.
    #[cfg(test)]
    pub(crate) fn lose_scan(&self, wallet: WalletId) {
        self.scan(wallet, |s| s.lost = true);
    }

    /// The engine lowered `wallet`'s checkpoint: its generation and height
    /// `before` and `after`. The caller holds the manager's write lock.
    pub(crate) fn note_lowered(&self, wallet: WalletId, before: (u64, u32), after: (u64, u32)) {
        let scanning = self.scanning.load(std::sync::atomic::Ordering::SeqCst);
        self.scan(wallet, |s| {
            let idle = !scanning || s.stored == Some(before);
            s.lost |= !idle;
            // A commit still under way at `before` is no less so now.
            let past = (s.since)
                .filter(|(g, _)| *g == before.0)
                .map_or(0, |(_, n)| n);
            s.since = idle.then_some((after.0, past.max(s.commits)));
            s.stored = idle.then_some(after);
        });
    }

    /// Commit `number` of `wallet`, at `height`: the record's start moves up
    /// to it when it is of the scan since the last lowering. A lowering we
    /// did not make shows as a new generation: one commit may have been
    /// under way at it, and the adapter dropped what else it held. The
    /// record is written under the manager's lock, which every lowering
    /// takes, so none comes in between. Returns when to try the commit
    /// again, if it came too soon ([`FOLLOW_EVERY`]).
    async fn follow(
        &self,
        wallet: WalletId,
        height: u32,
        number: u64,
        manager: &Weak<Manager>,
        hub: &Weak<SessionHub>,
    ) -> Option<tokio::time::Instant> {
        let (manager, hub) = (manager.upgrade()?, hub.upgrade()?);
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let core = &wm.get_wallet_info(&wallet.0)?.core_wallet;
        let (generation, live) = (core.account_generation(), core.synced_height());
        let placed = self.scan(wallet, |s| {
            if s.lost {
                return false;
            }
            if s.since.is_none_or(|(g, _)| g != generation) {
                s.since = Some((generation, s.commits + 1));
            }
            let placed = height <= live && s.since.is_some_and(|(_, after)| number > after);
            if placed {
                s.stored = Some((generation, height));
            }
            placed && s.ahead.is_none()
        });
        #[cfg(not(test))]
        let every = FOLLOW_EVERY;
        #[cfg(test)]
        let every = *self.follow_every.lock().unwrap();
        let placed = placed && !self.rewind_pending(wallet);
        let failed = (self.commits.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .is_some_and(|c| c.1);
        let refused =
            (hub.wallet_state(&wallet)).is_none_or(|s| s.loading || s.replay_cancelled.is_some());
        if !placed || failed || refused {
            return None;
        }
        let due = self.scan(wallet, |s| s.followed.map(|t| t + every));
        if let Some(due) = due.filter(|due| *due > std::time::Instant::now()) {
            return Some(due.into());
        }
        let mut records = self.records.lock().await;
        if self.closing.load(std::sync::atomic::Ordering::SeqCst)
            || self.of_a_removed_wallet(wallet, number)
        {
            return None;
        }
        let record = match self.load(&mut records, wallet).await {
            Ok(Some(r)) if !r.cancelled && r.reached < height.min(r.target) => r,
            Ok(_) => return None,
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record");
                return None;
            }
        };
        let raised = ReplayRecord {
            reached: height.min(record.target),
            ..record
        };
        self.scan(wallet, |s| s.followed = Some(std::time::Instant::now()));
        if let Err(e) = self.write(&mut records, wallet, Some(raised)).await {
            tracing::warn!(error = %e, wallet = %wallet, "could not store the replay's progress");
        }
        None
    }

    /// Before `core` is stored for `wallet`: a coin it credits at or below
    /// the record's start, or a fork below it, shows that the library
    /// lowered the checkpoint there (its contacts' backfill). The start goes
    /// below it first, as the coin's spends may not be stored again before a
    /// quit. `Err` when that cannot be stored: the store must not run.
    pub(crate) fn before_store(
        &self,
        wallet: WalletId,
        core: &platform_wallet::changeset::CoreChangeSet,
    ) -> Result<(), EngineError> {
        let below = (core.new_utxos.iter().chain(&core.rescan_utxos))
            .filter(|u| u.height > 0)
            .map(|u| u.height - 1)
            .chain(core.block_spends_truncated_above)
            .min();
        let start = || {
            (self.starts.lock().unwrap_or_else(|p| p.into_inner()))
                .get(&wallet)
                .copied()
        };
        let Some(below) = below.filter(|b| start().is_some_and(|s| *b < s)) else {
            return Ok(());
        };
        let mut records = self.lock_from_a_store();
        let record = self.read_from_a_store(&records, wallet)?;
        let Some(record) = record.filter(|r| r.reached > below) else {
            self.cache(&mut records, wallet, record);
            return Ok(());
        };
        let lowered = ReplayRecord {
            reached: below,
            ..record
        };
        self.write_from_a_store(&mut records, wallet, lowered, None)
    }

    /// Stores `covered`, the contacts whose blocks the scan covers
    /// ([`crate::contact_coverage`]), and, in the same write, the replay from
    /// `rewind`, the checkpoint the library lowered the scan to for it, if
    /// that is below the one last stored. `loaded` is the checkpoint the
    /// wallet was loaded with. The caller holds the manager's write lock.
    /// `Err` when it cannot be stored, or would add to what a cancelled
    /// replay leaves out: the library then keeps the record for the session,
    /// and scans again at the next launch.
    pub(crate) fn cover_contacts(
        &self,
        wallet: WalletId,
        covered: &platform_wallet::changeset::DashPayBackfillRecord,
        rewind: Option<u32>,
        loaded: Option<u32>,
    ) -> Result<(), EngineError> {
        use crate::contact_coverage as coverage;
        let mut records = self.lock_from_a_store();
        let old = self.read_from_a_store(&records, wallet)?;
        let rewind = rewind.map(|to| (to, self.rewound_from(wallet, old, covered, to, loaded)));
        if old.is_some_and(|r| r.cancelled) {
            let stored = coverage::stored(&self.appdb, wallet)?;
            let known = (covered.covered().iter())
                .all(|c| stored.covers(&c.owner, &c.contact, c.account_index, c.covered_from));
            if rewind.is_some() || !known {
                return Err(EngineError::RescanInterrupted);
            }
        }
        let value = coverage::encode(covered);
        let Some((checkpoint, target)) = rewind else {
            let scope = dw_appdb::local_scope(&wallet.to_string());
            return Ok((self.appdb).set_setting_durable(&scope, coverage::KEY, Some(&value))?);
        };
        let record = self.with_forks(wallet, ReplayRecord::merged(old, checkpoint, target));
        self.write_from_a_store(&mut records, wallet, record, Some(&value))
    }

    /// Where the replay of the library's rewind of `wallet` to `checkpoint`
    /// is done: the highest checkpoint the wallet had. The hub, which hears
    /// of one late and of none while the wallet is opened, may know a lower
    /// one: it learns this one, for the spends. One that a fork's old chain
    /// can have had is not the new chain's: `forked_from` keeps it.
    fn rewound_from(
        &self,
        wallet: WalletId,
        old: Option<ReplayRecord>,
        covered: &platform_wallet::changeset::DashPayBackfillRecord,
        checkpoint: u32,
        loaded: Option<u32>,
    ) -> u32 {
        let committed = (self.commits.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .map_or(0, |c| c.0);
        let seen = (covered.rewound_from)
            .max(committed)
            .max(loaded.unwrap_or(0))
            .max(checkpoint);
        self.note_stale(wallet, seen);
        let truncated = (self.truncations.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .and_then(|noted| noted.iter().map(|(_, from)| *from).max());
        let forked = (self.forked.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .copied();
        let old_chain = (old.map(|r| r.forked_from).max(truncated).max(forked)).unwrap_or(0);
        (self.hub.get().and_then(Weak::upgrade))
            .filter(|hub| hub.wallet_state(&wallet).is_some())
            .map_or(seen, |hub| {
                hub.update_wallet_state(wallet, |s| {
                    if seen > old_chain {
                        s.scan_target = s.scan_target.max(seen);
                    }
                    s.scan_target.max(checkpoint)
                })
            })
    }

    fn read_from_a_store(
        &self,
        records: &HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        Ok(match records.get(&wallet) {
            Some(record) => *record,
            None => (self.appdb.setting(&wallet.to_string(), KEY)?)
                .map(|value| ReplayRecord::decode(&value)),
        })
    }

    /// Stores `record`, which starts no higher than the stored one, with
    /// `coverage` when given.
    fn write_from_a_store(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: ReplayRecord,
        coverage: Option<&str>,
    ) -> Result<(), EngineError> {
        #[cfg(test)]
        if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(EngineError::Storage("replay record write failed".into()));
        }
        let (scope, value) = (wallet.to_string(), record.encode());
        let local = dw_appdb::local_scope(&scope);
        let writes: Vec<_> = std::iter::once((scope.as_str(), KEY, Some(value.as_str())))
            .chain(coverage.map(|c| (local.as_str(), crate::contact_coverage::KEY, Some(c))))
            .collect();
        self.appdb.set_scoped_settings_durable(&writes)?;
        self.cache(records, wallet, Some(record));
        Ok(())
    }

    /// `records` for a store. The adapter stores on a blocking thread, which
    /// may wait for the lock; an async caller lends its worker's tasks, the
    /// lock's holder among them, to another.
    fn lock_from_a_store(
        &self,
    ) -> tokio::sync::MutexGuard<'_, HashMap<WalletId, Option<ReplayRecord>>> {
        let wait = || {
            loop {
                match self.records.try_lock() {
                    Ok(records) => return records,
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
                }
            }
        };
        let workers = tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
        match workers {
            true => tokio::task::block_in_place(wait),
            false => wait(),
        }
    }

    /// A read of checkpoint `live` below the highest seen, `target`: a
    /// rewind the record does not explain (none, or one below its start)
    /// is stored from `floor()`, the lowest checkpoint it can have had. A
    /// cancel's hold stays unless `live` is at it or below: a read above it
    /// is no sign that the rewind went back that far. A hold is no lower
    /// than `birth`, the wallet's birth height less one.
    pub(crate) async fn note_seen(
        &self,
        wallet: WalletId,
        live: u32,
        target: u32,
        birth: u32,
        floor: impl FnOnce() -> u32,
    ) -> Result<(), EngineError> {
        let mut records = self.records.lock().await;
        let stored = self.load(&mut records, wallet).await?;
        let old = stored.map(|r| r.lifted(birth));
        let checkpoint = match old {
            Some(r) if live >= r.reached => r.reached,
            _ => floor().min(live),
        };
        let record = self.with_forks(
            wallet,
            ReplayRecord {
                cancelled: old.is_some_and(|r| r.cancelled && live > r.reached),
                ..ReplayRecord::merged(old, checkpoint, target)
            },
        );
        if stored != Some(record) {
            self.write(&mut records, wallet, Some(record)).await?;
        }
        Ok(())
    }

    /// The user cancelled `wallet`'s replay, which had got to `reached` of
    /// `target`: its record becomes a hold. Returns what it replaces.
    pub(crate) async fn note_cancel(
        &self,
        wallet: WalletId,
        reached: u32,
        target: u32,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        let mut records = self.records.lock().await;
        let old = self.load(&mut records, wallet).await?;
        let record = match old {
            Some(r) => ReplayRecord {
                cancelled: true,
                ..r
            },
            None => self.with_forks(
                wallet,
                ReplayRecord {
                    target,
                    reached,
                    cancelled: true,
                    forked_from: 0,
                },
            ),
        };
        if old != Some(record) {
            self.write(&mut records, wallet, Some(record)).await?;
        }
        Ok(old)
    }

    /// Puts back `wallet`'s record as it was before a cancel that did not
    /// happen, but for a start lowered since ([`Self::before_store`]).
    pub(crate) async fn restore(
        &self,
        wallet: WalletId,
        record: Option<ReplayRecord>,
    ) -> Result<(), EngineError> {
        let mut records = self.records.lock().await;
        let now = self.load(&mut records, wallet).await?;
        let record = record.map(|r| ReplayRecord {
            reached: now.map_or(r.reached, |n| n.reached.min(r.reached)),
            ..r
        });
        if now != record {
            self.write(&mut records, wallet, record).await?;
        }
        Ok(())
    }

    /// The resume found `wallet`'s hold below `floor`, the lowest
    /// checkpoint a rescan from its birth height rewinds to: the hold is
    /// stored at `floor`, so that rescan ends it. Returns the hold.
    pub(crate) async fn raise_hold(
        &self,
        wallet: WalletId,
        floor: u32,
    ) -> Result<u32, EngineError> {
        let mut records = self.records.lock().await;
        match self.load(&mut records, wallet).await? {
            Some(r) if r.cancelled && r.reached < floor => {
                let raised = ReplayRecord {
                    reached: floor,
                    target: r.target.max(floor),
                    ..r
                };
                self.write(&mut records, wallet, Some(raised)).await?;
                Ok(floor)
            }
            Some(r) => Ok(r.reached),
            None => Ok(floor),
        }
    }

    /// Forgets a wallet that was removed, and again one that is about to be
    /// imported: a removal that could not delete its app.sqlite rows leaves a
    /// record there to read, and a restore taken back forgets nothing. No
    /// commit numbered until now ([`Self::note`]) counts for the same wallet
    /// imported again, whenever its note is applied: each looks at
    /// [`Scan::removed`] under the records' lock, which this holds, before it
    /// changes the record. A batch stored but not yet numbered, as its thread
    /// stopped in between, is not covered.
    pub(crate) async fn forget(&self, wallet: WalletId) {
        let mut records = self.records.lock().await;
        records.remove(&wallet);
        (self.starts.lock().unwrap_or_else(|p| p.into_inner())).remove(&wallet);
        // Commits go on counting, or an old number would do for a wallet
        // imported again.
        self.scan(wallet, |s| {
            *s = Scan {
                commits: s.commits,
                removed: s.commits,
                ..Scan::default()
            }
        });
        (self.lifts.lock().unwrap_or_else(|p| p.into_inner())).remove(&wallet);
        (self.truncations.lock().unwrap_or_else(|p| p.into_inner())).remove(&wallet);
        (self.forked.lock().unwrap_or_else(|p| p.into_inner())).remove(&wallet);
        (self.pending.lock().unwrap_or_else(|p| p.into_inner())).remove(&wallet);
    }

    /// `record` with this session's forks of `wallet` (`forked`).
    fn with_forks(&self, wallet: WalletId, record: ReplayRecord) -> ReplayRecord {
        let forked = (self.forked.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .copied()
            .unwrap_or(0);
        ReplayRecord {
            forked_from: record.forked_from.max(forked),
            ..record
        }
    }

    /// Applies the commit of a store at `height`: a fork's target follows
    /// it, and the replay's record ends if it was all that was missing
    /// ([`Self::end`]).
    async fn committed(
        &self,
        wallet: WalletId,
        height: u32,
        number: u64,
        manager: &Weak<Manager>,
        hub: &Weak<SessionHub>,
    ) {
        self.scan(wallet, |s| s.held = None);
        #[cfg(test)]
        {
            let pause = self.pause_commit.lock().unwrap().take();
            if let Some(pause) = pause {
                pause
                    .reached
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                pause.release.notified().await;
            }
        }
        if let Some(live) = Self::live(manager, wallet).await {
            self.raise_forked(wallet, height, number, live).await;
        }
        self.end(wallet, height, number, manager, hub).await;
    }

    /// A committed store at `height`: above the target, with the wallet's
    /// checkpoint at the target or above, the replay is done and stored. No
    /// batch made before a rewind is above the checkpoint the rewind read
    /// under its lock (`stale`), which a new rewind's target is not below,
    /// so a store above both follows the replay. A fork's lower target, or
    /// a resume's below the stored checkpoint, waits for a commit above
    /// `stale` or a clean close; a fork's, also for the checkpoint back at
    /// the old chain's stored one, and a store above that: one at it or
    /// below may be the old chain's, applied only after the fork. Nothing
    /// ends after a failed store of the wallet (its later checkpoints are not
    /// stored), or while the hub holds it: the store is then tried again
    /// after that ([`Scan::held`]).
    async fn end(
        &self,
        wallet: WalletId,
        height: u32,
        number: u64,
        manager: &Weak<Manager>,
        hub: &Weak<SessionHub>,
    ) {
        // Read first: the truncations noted so far raise `stale`.
        let due = |r: Option<ReplayRecord>| {
            r.filter(|r| !r.cancelled && height > r.target.max(r.forked_from))
        };
        match self.get(wallet).await {
            Ok(r) if due(r).is_some() => {}
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record");
                return;
            }
        }
        let (committed, stale) = (
            self.commits
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&wallet)
                .copied(),
            self.stale
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&wallet)
                .copied(),
        );
        if committed.is_some_and(|(_, failed)| failed) || height <= stale.unwrap_or(0) {
            return;
        }
        let held = hub.upgrade().is_none_or(|hub| Self::held(&hub, wallet));
        let Some(manager) = manager.upgrade() else {
            return;
        };
        // The manager's lock before the records', as a rewind takes them.
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(live) = (wm.get_wallet_info(&wallet.0)).map(|i| i.core_wallet.synced_height())
        else {
            return;
        };
        let mut records = self.records.lock().await;
        if self.of_a_removed_wallet(wallet, number) {
            return;
        }
        match self.load(&mut records, wallet).await {
            Ok(r)
                if due(r).is_some_and(|r| live >= r.target && r.past_fork(live))
                    && !self.lift_noted(wallet)
                    && !self.rewind_pending(wallet) =>
            {
                if held {
                    self.scan(wallet, |s| s.held = Some((height, number)));
                } else if let Err(e) = self.write(&mut records, wallet, None).await {
                    tracing::warn!(error = %e, wallet = %wallet, "could not delete the finished replay record");
                }
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record")
            }
        }
    }

    /// A commit at `height` of a replay whose target a fork lowered, above
    /// that target and at most the old chain's height: the stored
    /// checkpoint cannot tell the new chain's progress from the old one's,
    /// so the target follows the commit, up to the wallet's checkpoint: the
    /// persister lags the wallet, so a store above it is the old chain's,
    /// stored late. Applied to the record as it was before the truncations
    /// noted after the commit, as the notes came. A commit above `live`,
    /// the wallet's checkpoint, after a fork is the old chain's: the
    /// highest checkpoint stored before the fork (`forked_from`, and
    /// `forked`) is at least its height.
    async fn raise_forked(&self, wallet: WalletId, height: u32, number: u64, live: u32) {
        let mut records = self.records.lock().await;
        if self.of_a_removed_wallet(wallet, number) {
            return;
        }
        let forked = self.old_chains_commit(wallet, height, live);
        match self.load_stored(&mut records, wallet).await {
            Ok(Some(r)) => {
                let r = self.raise(&mut records, wallet, r, height.min(live)).await;
                if height > live {
                    self.lift(&mut records, wallet, r, height, forked).await;
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not read the replay record")
            }
        }
    }

    /// Whether commit `number` came before `wallet` was removed
    /// ([`Self::forget`]). The caller holds the records' lock, or this may
    /// change at once.
    fn of_a_removed_wallet(&self, wallet: WalletId, number: u64) -> bool {
        self.scan(wallet, |s| number <= s.removed)
    }

    /// Whether a commit at `height`, above `live` (the wallet's
    /// checkpoint), follows one of this session's forks of `wallet`: it is
    /// the old chain's, and `forked` keeps it.
    fn old_chains_commit(&self, wallet: WalletId, height: u32, live: u32) -> bool {
        height > live && {
            let mut forked = self.forked.lock().unwrap_or_else(|p| p.into_inner());
            forked
                .get_mut(&wallet)
                .map(|f| *f = (*f).max(height))
                .is_some()
        }
    }

    /// `record` with its `forked_from` lifted to `height`, the old chain's
    /// checkpoint a commit above the wallet's showed, when a fork left the
    /// record or `forked` (one of this session's forks). The lift stays
    /// noted until a record that keeps it is stored or read.
    async fn lift(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: ReplayRecord,
        height: u32,
        forked: bool,
    ) -> ReplayRecord {
        if record.forked_from >= height || (!forked && record.forked_from == 0) {
            return record;
        }
        let lifted = ReplayRecord {
            forked_from: height,
            ..record
        };
        {
            let mut lifts = self.lifts.lock().unwrap_or_else(|p| p.into_inner());
            let entry = lifts.entry(wallet).or_default();
            *entry = (*entry).max(height);
        }
        if let Err(e) = self.write(records, wallet, Some(lifted)).await {
            tracing::error!(error = %e, wallet = %wallet, "could not store the old chain's checkpoint of a fork: the next read stores it")
        }
        lifted
    }

    /// A record with `forked_from` at `height` or above is stored, or was
    /// read from the store.
    fn lift_stored(&self, wallet: WalletId, height: u32) {
        let mut lifts = self.lifts.lock().unwrap_or_else(|p| p.into_inner());
        if lifts.get(&wallet).is_some_and(|h| *h <= height) {
            lifts.remove(&wallet);
        }
    }

    /// Whether a lift of `wallet`'s record is not stored yet.
    fn lift_noted(&self, wallet: WalletId) -> bool {
        (self.lifts.lock().unwrap_or_else(|p| p.into_inner())).contains_key(&wallet)
    }

    /// `record`, with its target raised to `height` when a fork lowered it
    /// below and `height` is at most the old chain's ([`Self::raise_forked`]).
    async fn raise(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        record: ReplayRecord,
        height: u32,
    ) -> ReplayRecord {
        if record.forked_from == 0 || record.target >= height || height > record.forked_from {
            return record;
        }
        let raised = ReplayRecord {
            target: height,
            ..record
        };
        match self.write(records, wallet, Some(raised)).await {
            Ok(()) => raised,
            Err(e) => {
                tracing::warn!(error = %e, wallet = %wallet, "could not store the replay's progress after a fork");
                record
            }
        }
    }

    /// `wallet`'s filter checkpoint, read under the manager's lock (taken
    /// before the records').
    async fn live(manager: &Weak<Manager>, wallet: WalletId) -> Option<u32> {
        let manager = manager.upgrade()?;
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        (wm.get_wallet_info(&wallet.0)).map(|i| i.core_wallet.synced_height())
    }

    /// Applies every truncation noted so far to its wallet's record. One
    /// that cannot be stored stays noted.
    pub(crate) async fn apply_truncations(&self) {
        let wallets: Vec<WalletId> = (self.truncations.lock().unwrap_or_else(|p| p.into_inner()))
            .keys()
            .copied()
            .collect();
        for wallet in wallets {
            self.truncated(wallet).await;
        }
    }

    /// Applies the truncations noted for `wallet` (its record's read does).
    async fn truncated(&self, wallet: WalletId) {
        #[cfg(test)]
        crate::coins::pause_at(&self.pause_truncated).await;
        let mut records = self.records.lock().await;
        if let Err(e) = self.load(&mut records, wallet).await {
            tracing::error!(error = %e, wallet = %wallet, "could not apply the replay record of a fork: a reopen may scan from the old chain's checkpoint");
        }
    }

    /// `wallet` is scanned to the tip, at `live`. Where the network's chain ends
    /// below the height the wallet was taken back from ([`Self::go_back`]), its
    /// replay is done there: every block has been read. Returns whether it was.
    pub(crate) async fn at_the_tip(
        &self,
        wallet: WalletId,
        live: u32,
    ) -> Result<bool, EngineError> {
        let mut records = self.records.lock().await;
        let record = self.load(&mut records, wallet).await?;
        let ends_below = |r: &ReplayRecord| {
            !r.cancelled && r.reached <= live && live < r.target && r.target <= r.forked_from
        };
        let Some(record) = record.filter(ends_below) else {
            return Ok(false);
        };
        let done = ReplayRecord {
            target: live,
            ..record
        };
        self.write(&mut records, wallet, Some(done)).await?;
        Ok(true)
    }

    /// Has `wallet`, which is not loaded, scanned again from `height` once it is:
    /// its store has it at `stored`.
    /// As after a fork ([`Self::truncate_record`]), merged with its record; the
    /// settings `more` are stored with it, all or none.
    pub(crate) async fn go_back(
        &self,
        wallet: WalletId,
        height: u32,
        stored: u32,
        more: Vec<(String, String, Option<String>)>,
    ) -> Result<(), EngineError> {
        let mut records = self.records.lock().await;
        let old = self.load(&mut records, wallet).await?;
        self.lower_wide_scan(wallet, height).await?;
        // Done only at the height the wallet was at: spends wait until then.
        let record = match old {
            Some(old) => ReplayRecord {
                target: old.target.max(stored),
                reached: old.reached.min(height),
                forked_from: old.forked_from.max(stored),
                ..old
            },
            None => ReplayRecord {
                target: stored,
                reached: height,
                cancelled: false,
                forked_from: stored,
            },
        };
        self.write_with(&mut records, wallet, Some(record), more)
            .await
    }

    /// Lowers `wallet`'s pending wide-scan marker to a fork's `height` when
    /// it starts above it ([`WideScan::truncated_to`]): the new chain's
    /// blocks above it may be matched with narrow pools. The write is kept
    /// only over the marker read, so a lower start noted meanwhile stays.
    async fn lower_wide_scan(&self, wallet: WalletId, height: u32) -> Result<(), EngineError> {
        let (db, scope) = (
            Arc::clone(&self.appdb),
            dw_appdb::local_scope(&wallet.to_string()),
        );
        appdb_job(db, move |db| {
            loop {
                let marker = db.setting(&scope, WIDE_SCAN_SETTING)?;
                let lower = (marker.as_deref())
                    .and_then(WideScan::parse)
                    .and_then(|m| m.truncated_to(height));
                let Some(lower) = lower.map(WideScan::encode) else {
                    return Ok(());
                };
                let guard = (scope.as_str(), WIDE_SCAN_SETTING, marker.as_deref());
                let write = (scope.as_str(), WIDE_SCAN_SETTING, Some(lower.as_str()));
                if db.set_scoped_settings_if_durable(Some(guard), &[write])? {
                    return Ok(());
                }
            }
        })
        .await
    }

    /// A fork truncated the wallet to `height`, whose highest checkpoint
    /// the hub had seen was `from`: the replay is done at the new chain's
    /// height, not above it. The old target stays the bound of the
    /// in-session clear, and the record keeps the highest checkpoint the
    /// wallet can have stored before the fork, which a resume does not
    /// replay to; so does a record written later this session. With no
    /// record, a stored checkpoint above the fork gets one from the fork:
    /// the store keeps the old chain's checkpoint, which a reopen would
    /// otherwise scan from. Returns the record, or the failed write's
    /// error.
    async fn truncate_record(
        &self,
        records: &mut HashMap<WalletId, Option<ReplayRecord>>,
        wallet: WalletId,
        old: Option<ReplayRecord>,
        height: u32,
        from: u32,
    ) -> Result<Option<ReplayRecord>, EngineError> {
        self.lower_wide_scan(wallet, height).await?;
        let committed = (self.commits.lock().unwrap_or_else(|p| p.into_inner()))
            .get(&wallet)
            .map_or(0, |c| c.0);
        let stored = old.map_or(0, |r| r.target).max(committed).max(from);
        if stored > height {
            let mut forked = self.forked.lock().unwrap_or_else(|p| p.into_inner());
            let entry = forked.entry(wallet).or_default();
            *entry = (*entry).max(stored);
        }
        let Some(old) = old else {
            if stored <= height {
                return Ok(None);
            }
            let record = ReplayRecord {
                target: height,
                reached: height,
                cancelled: false,
                forked_from: stored,
            };
            self.note_stale(wallet, stored);
            self.write(records, wallet, Some(record)).await?;
            return Ok(Some(record));
        };
        self.note_stale(wallet, old.target);
        let record = ReplayRecord {
            target: old.target.min(height),
            reached: old.reached.min(height),
            forked_from: if stored > height {
                old.forked_from.max(stored)
            } else {
                old.forked_from
            },
            ..old
        };
        if record != old {
            self.write(records, wallet, Some(record)).await?;
        }
        Ok(Some(record))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_2_record_reads_and_a_version_1_record_still_does() {
        let forked = ReplayRecord::decode("2:900:399:0:1000");
        assert_eq!(
            (forked.target, forked.reached, forked.cancelled),
            (900, 399, false)
        );
        let old = ReplayRecord::decode("1:900:399:1");
        assert_eq!((old.target, old.reached, old.cancelled), (900, 399, true));
    }

    #[test]
    fn records_round_trip_and_overlapping_rewinds_merge() {
        let r = ReplayRecord {
            target: 1_000,
            reached: 399,
            cancelled: true,
            forked_from: 0,
        };
        assert_eq!(ReplayRecord::decode(&r.encode()), r);
        assert_eq!(
            ReplayRecord::decode("3:1000:399:0:0"),
            ReplayRecord::UNREADABLE
        );
        assert_eq!(
            ReplayRecord::decode("2:1000:399:0"),
            ReplayRecord::UNREADABLE,
            "a version 2 value without its fork"
        );
        assert_eq!(
            ReplayRecord::decode("1:1000:1001:0"),
            ReplayRecord::UNREADABLE,
            "a replay that starts above its target"
        );
        assert_eq!(ReplayRecord::decode("1:1000:1000:0").reached, 1_000);
        let forked = ReplayRecord {
            target: 900,
            forked_from: 1_000,
            cancelled: false,
            ..r
        };
        assert_eq!(forked.encode(), "2:900:399:0:1000");
        assert_eq!(ReplayRecord::decode(&forked.encode()), forked);
        assert_eq!(
            ReplayRecord::decode("1:900:399:1"),
            ReplayRecord {
                target: 900,
                reached: 399,
                cancelled: true,
                forked_from: 0,
            },
            "a version 1 value has no fork"
        );
        assert_eq!(
            ReplayRecord::decode("2:1000:1001:0:0"),
            ReplayRecord::UNREADABLE
        );
        let merged = ReplayRecord::merged(Some(r), 799, 1_200);
        assert_eq!((merged.target, merged.reached), (1_200, 399));
        assert!(merged.cancelled, "a rewind above the hold keeps it");
        assert!(!ReplayRecord::merged(Some(r), 399, 1_000).cancelled);
        assert_eq!(
            ReplayRecord::merged(Some(forked), 299, 950).forked_from,
            1_000,
            "a rewind keeps the fork"
        );
        let unreadable = ReplayRecord::UNREADABLE.lifted(499);
        assert_eq!((unreadable.reached, unreadable.target), (499, 499));
        assert!(
            !ReplayRecord::merged(Some(unreadable), 499, 1_000).cancelled,
            "a rescan from the birth height ends an unreadable record's hold"
        );
    }
}
