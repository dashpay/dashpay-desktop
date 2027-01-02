//! The catch-up's resume pass (E0-04 H6 part 2, §2a.1; Mode B's pin
//! semantics, §2a.3).
//!
//! **What it does.** For one wallet, it reads the tracked asset-lock rows
//! ([`TrackedLocks::rows`]) and resumes every `Built` or `Broadcast` one
//! through the library's public `resume_asset_lock` ([`Resumer::resume`]).
//! The rows resume concurrently, each in its own task, so one slow proof
//! wait does not hold the others. Once a row's attempt has returned,
//! whatever it returned, the row stops blocking the wallet's funding calls
//! ([`LeaseTable::note_resumed`], §2a.3's funding gate); a row the library
//! could not resume stays `Built`/`Broadcast` and is resumed again by the
//! next pass. An attempt that could not start (the wallet is not loaded, the
//! session is gone, the task panicked) is not noted: its row keeps
//! blocking until a later pass runs it. After the rows, a funding refresh
//! is requested, so the statuses of §2a.5 move.
//!
//! **Pin semantics** (§2a.3). Mode B has no fence in the library, so the
//! resume may resend a `Built` row signed before a lock (r4 M1): allowed
//! under Mode B's weaker promise. The pass runs in tasks it spawns, outside
//! any `DispatchScope` (a task-local, not inherited), so the hand-offs are
//! unscoped; at the pin the library never calls the fence's `admit`, so
//! H7's notice for unscoped hand-offs has nothing to see.
//!
//! **When it runs** (H6, §6.4, §8.6). Nothing runs before SPV has started:
//! [`LeaseTable::spv_started`] (E0-05's bring-up, through
//! `start_spv_inner`) arms the passes and runs one for every loaded
//! wallet; a stop disarms them until the next start, which runs them all
//! again. After that a pass runs again for every loaded wallet on each SPV
//! peers 0 → >0 transition ([`LeaseTable::request_resume`] from the hub)
//! and after the dispatch journal recovers from a write failure (the first
//! write that succeeds after one failed, `Effects::resume`), and for one
//! wallet when it is opened again ([`LeaseTable::wallet_opened`]), and for
//! one half a minute after Platform did not answer what it is asked before
//! a transfer to Shielded or to Platform is sent ([`Resumed::PlatformSilent`]),
//! and for one whose asset lock the network settles: the lock may be one
//! nothing sends ([`Resumed::Suppressed`]).
//!
//! **No send before a durable record** (§2a.7, review OD-01). The library
//! tracks a funding call's lock `Built` before its store reaches the
//! changeset tap, which records the lock durably; a pass reading the rows
//! in between would send it unrecorded. So a pass skips a pending row that
//! carries a signature of a funding call of this process (running, or
//! ended after signing) while the row has no durable signed record
//! ([`unrecorded_signer`](super::mode_b::unrecorded_signer)); the record's landing, or the
//! call's end, runs the wallet's pass again.
//!
//! **One pass at a time per wallet.** A trigger while the wallet's pass
//! runs schedules exactly one more, which starts when it ends (it reads the
//! rows again). The coordinator lives in J; J is never held across the
//! library call or any await.
//!
//! **Ending.** An SPV stop ([`LeaseTable::spv_stopped`]) and close's
//! `abort_tasks` abort every pass (its row tasks with it), and no pass starts
//! once close froze the table. Closing a wallet
//! ([`LeaseTable::wallet_closed`]) or removing it ends its pass and forgets
//! which of its rows were resumed: they block its funding again until the
//! pass that runs when it is opened again. A pass that was ended notes
//! nothing more.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dashcore::Txid;
use tokio::task::{AbortHandle, JoinSet};

use super::table::LeaseTable;
use crate::WalletId;

/// What one row's resume did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resumed {
    /// The library made its attempt (whatever it returned), or the row is
    /// no longer tracked: it stops blocking the wallet's funding calls.
    Ran,
    /// As [`Self::Ran`], but Platform did not answer what it is asked before
    /// the lock is sent: the pass runs again
    /// ([`PLATFORM_RETRY`]).
    PlatformSilent,
    /// The row has a durable Abandon, or is an Add's that Platform credits
    /// no more or whose credit its rules, newer than this build, leave open,
    /// and must not block unrelated funding.
    Suppressed,
    /// The attempt could not start: the row keeps blocking until a later
    /// pass runs it.
    NotRun,
}

/// How long after a pass that Platform did not answer
/// ([`Resumed::PlatformSilent`]) the next one runs. SPV connects before
/// Platform's proofs can be checked, so the first pass of a start often
/// gets no answer, and no other trigger may follow.
const PLATFORM_RETRY: Duration = match cfg!(test) {
    true => Duration::from_millis(500),
    false => Duration::from_secs(30),
};

/// How the pass reaches the library. The real one is
/// [`super::mode_b::SessionTracked`]; tests use a fake.
#[async_trait]
pub(crate) trait Resumer: Send + Sync + 'static {
    /// The loaded wallets.
    async fn wallets(&self) -> Vec<WalletId>;
    /// Resumes tracked row `txid` of `wallet` (`resume_asset_lock`, with
    /// the library's own bounds).
    async fn resume(&self, wallet: WalletId, txid: Txid) -> Resumed;
}

/// One wallet's running pass.
#[derive(Debug)]
struct Pass {
    id: u64,
    /// A trigger arrived while it ran: one more pass follows.
    again: bool,
    task: Option<AbortHandle>,
}

/// The passes' coordinator, in J.
#[derive(Debug, Default)]
pub(crate) struct Passes {
    /// SPV has started this session: passes run.
    armed: bool,
    next: u64,
    running: HashMap<WalletId, Pass>,
    /// Wallets whose pass skipped an unrecorded lock of a funding call
    /// (§2a.7): the call's end runs their pass again.
    deferred: HashSet<WalletId>,
    /// Wallets whose next pass waits for [`PLATFORM_RETRY`], one each.
    retries: HashMap<WalletId, AbortHandle>,
}

impl Passes {
    /// Whether a pass of `wallet` deferred a lock; forgets it.
    pub(super) fn take_deferred(&mut self, wallet: &WalletId) -> bool {
        self.deferred.remove(wallet)
    }

    /// Whether pass `id` of `wallet` is still the wallet's pass.
    pub(super) fn current(&self, wallet: &WalletId, id: u64) -> bool {
        self.running.get(wallet).is_some_and(|p| p.id == id)
    }

    /// Ends `wallet`'s pass (a close or removal of the wallet).
    pub(super) fn end(&mut self, wallet: &WalletId) {
        if let Some(retry) = self.retries.remove(wallet) {
            retry.abort();
        }
        if let Some(task) = self.running.remove(wallet).and_then(|p| p.task) {
            task.abort();
        }
    }

    /// Ends every pass (an SPV stop, close).
    pub(super) fn abort_all(&mut self) {
        for (_, retry) in self.retries.drain() {
            retry.abort();
        }
        for (_, p) in self.running.drain() {
            if let Some(task) = p.task {
                task.abort();
            }
        }
    }
}

impl LeaseTable {
    /// Installs the session's resume path (once).
    pub(crate) fn install_resumer(&self, resumer: Arc<dyn Resumer>) {
        let _ = self.resumer.set(resumer);
    }

    /// SPV has started (E0-05's bring-up, a peer rotation): arms the passes
    /// and runs one for every loaded wallet (H6 part 2).
    pub(crate) fn spv_started(self: &Arc<Self>) {
        self.with_j(|i, _| i.mode_b.passes.armed = true);
        self.request_resume(None);
    }

    /// SPV stops: running passes end, and none starts until it starts
    /// again, which runs one for every loaded wallet. A resume that sent its
    /// lock holds the SPV client for up to 65 s, waiting for the network to
    /// accept it, and the library's stop waits for the client without a limit.
    pub(crate) fn spv_stopped(&self) {
        self.with_j(|i, _| {
            i.mode_b.passes.armed = false;
            i.mode_b.passes.abort_all();
        });
    }

    /// Runs a pass for `wallet`, or for every loaded wallet (`None`): an
    /// SPV peers 0 → >0 transition, the journal's recovery. Nothing before
    /// SPV has started, or once close froze the table.
    pub(crate) fn request_resume(self: &Arc<Self>, wallet: Option<WalletId>) {
        let Some(resumer) = self.resumer.get().cloned() else {
            return;
        };
        if let Some(wallet) = wallet {
            self.start_pass(wallet);
            return;
        }
        let table = Arc::clone(self);
        self.rt.spawn(async move {
            for wallet in resumer.wallets().await {
                table.start_pass(wallet);
            }
        });
    }

    /// A closed wallet was opened again (§8.6): its funding statuses are
    /// read again and its rows resumed.
    pub(crate) fn wallet_opened(self: &Arc<Self>, wallet: WalletId) {
        self.request_refresh(wallet);
        self.request_resume(Some(wallet));
    }

    /// A wallet was closed (§8.6): its pass ends, and its rows block its
    /// funding again until the pass that runs when it is opened.
    pub(crate) fn wallet_closed(&self, wallet: WalletId) {
        self.with_j(|i, fx| {
            i.mode_b.wallet_closed(&wallet);
            fx.notify();
        });
    }

    /// Starts `wallet`'s pass, or asks the running one for one more.
    fn start_pass(self: &Arc<Self>, wallet: WalletId) {
        let id = self.with_j(|i, _| {
            if i.closed || !i.mode_b.passes.armed {
                return None;
            }
            let passes = &mut i.mode_b.passes;
            if let Some(p) = passes.running.get_mut(&wallet) {
                p.again = true;
                return None;
            }
            let id = passes.next;
            passes.next += 1;
            passes.running.insert(
                wallet,
                Pass {
                    id,
                    again: false,
                    task: None,
                },
            );
            Some(id)
        });
        let Some(id) = id else {
            return;
        };
        let table = Arc::clone(self);
        // Tracked, so close waits for it to let go of the wallet (BL-544).
        let Some(task) = (self.background).spawn(&self.rt, async move {
            table.run_pass(wallet, id).await;
        }) else {
            // Closed since the J step above: the pass never runs.
            self.with_j(|i, _| {
                if i.mode_b.passes.current(&wallet, id) {
                    i.mode_b.passes.running.remove(&wallet);
                }
            });
            return;
        };
        // Registered so close aborts it. Aborted here when close ran since
        // the J step above (its `abort_tasks` already ran), or when the
        // pass was ended meanwhile (SPV stopped, the wallet closed or
        // removed: its end found no handle); a pass that already finished is not hurt.
        self.with_j(|i, _| match i.mode_b.passes.running.get_mut(&wallet) {
            Some(p) if p.id == id && !i.closed => p.task = Some(task),
            _ => task.abort(),
        });
    }

    async fn run_pass(self: Arc<Self>, wallet: WalletId, id: u64) {
        // A pass that panics ends here, so the wallet's next trigger
        // starts a pass again.
        struct Unwind<'a>(&'a LeaseTable, WalletId, u64);
        impl Drop for Unwind<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.with_j(|i, _| {
                        if i.mode_b.passes.current(&self.1, self.2) {
                            i.mode_b.passes.running.remove(&self.1);
                        }
                    });
                }
            }
        }
        let _unwind = Unwind(&self, wallet, id);
        let source = self.tracked.get().cloned().zip(self.resumer.get().cloned());
        loop {
            let mut resumes = JoinSet::new();
            // `None`: the wallet is not loaded, so it has no rows to resume.
            let mut loaded = false;
            let mut silent = false;
            if let Some((tracked, resumer)) = &source
                && let Some(rows) = tracked.rows(wallet).await
            {
                loaded = true;
                for row in rows.into_iter().filter(|r| r.status.pending()) {
                    if let Some(step) = self.defer_unrecorded(wallet, &row) {
                        tracing::info!(wallet_id = %wallet, txid = %row.txid, step, "the catch-up defers a signed asset lock until its record is durable");
                        continue;
                    }
                    let resumer = Arc::clone(resumer);
                    // A resume holds the wallet across the library's wait:
                    // tracked too, as dropping `resumes` only aborts it. None
                    // starts after close.
                    let Some(resume) = (self.background)
                        .track(async move { (row.txid, resumer.resume(wallet, row.txid).await) })
                    else {
                        return;
                    };
                    resumes.spawn(resume);
                }
            }
            while let Some(done) = resumes.join_next().await {
                match done {
                    Ok((
                        txid,
                        ran @ (Resumed::Ran | Resumed::PlatformSilent | Resumed::Suppressed),
                    )) => {
                        silent |= ran == Resumed::PlatformSilent;
                        if !self.note_resumed_by(wallet, txid, id) {
                            // Ended: nothing more.
                            return;
                        }
                    }
                    Ok((txid, Resumed::NotRun)) => {
                        tracing::debug!(wallet_id = %wallet, %txid, "the catch-up could not resume a tracked asset lock");
                    }
                    Err(e) => {
                        tracing::warn!(wallet_id = %wallet, error = %e, "a tracked asset lock's resume did not return");
                    }
                }
            }
            if loaded {
                self.request_refresh(wallet);
            }
            let (again, ended) = self.with_j(|i, _| {
                let passes = &mut i.mode_b.passes;
                match passes.running.get_mut(&wallet) {
                    Some(p) if p.id == id && p.again && !i.closed => {
                        p.again = false;
                        (true, false)
                    }
                    Some(p) if p.id == id => {
                        passes.running.remove(&wallet);
                        (false, true)
                    }
                    // Another one took over, or the wallet was closed.
                    _ => (false, false),
                }
            });
            if !again {
                if silent && ended {
                    self.retry_later(wallet);
                }
                return;
            }
        }
    }

    /// Runs `wallet`'s pass again after [`PLATFORM_RETRY`], unless SPV stops
    /// or the wallet is closed before.
    fn retry_later(self: &Arc<Self>, wallet: WalletId) {
        let table = Arc::downgrade(self);
        self.with_j(|i, _| {
            let passes = &mut i.mode_b.passes;
            if i.closed || !passes.armed || passes.retries.contains_key(&wallet) {
                return;
            }
            let retry = self.rt.spawn(async move {
                tokio::time::sleep(PLATFORM_RETRY).await;
                if let Some(table) = table.upgrade() {
                    table.with_j(|i, _| i.mode_b.passes.retries.remove(&wallet));
                    table.start_pass(wallet);
                }
            });
            passes.retries.insert(wallet, retry.abort_handle());
        });
    }

    /// The step a funding call of this process signed pending row `row`
    /// for, while the row has no durable record of it (§2a.7): the pass
    /// skips it, and the record's landing or the call's end runs the pass
    /// again.
    fn defer_unrecorded(
        &self,
        wallet: WalletId,
        row: &super::mode_b::TrackedRow,
    ) -> Option<String> {
        self.with_j(|i, _| {
            let step = super::mode_b::unrecorded_signer(i, wallet, row)?;
            i.mode_b.passes.deferred.insert(wallet);
            Some(step)
        })
    }

    /// Pass `id` resumed row `txid`; `false` once the pass was ended.
    fn note_resumed_by(&self, wallet: WalletId, txid: Txid, id: u64) -> bool {
        self.with_j(|i, fx| {
            if !i.mode_b.passes.current(&wallet, id) {
                return false;
            }
            i.mode_b.note_resumed(wallet, txid);
            fx.notify();
            true
        })
    }

    /// Whether the passes SPV's start asked for have ended, and none runs (tests).
    #[cfg(test)]
    pub(crate) fn passes_ended(&self) -> bool {
        self.with_j(|i, _| i.mode_b.passes.next > 0 && i.mode_b.passes.running.is_empty())
    }

    /// How many passes have begun (tests).
    #[cfg(test)]
    pub(crate) fn passes_begun(&self) -> u64 {
        self.with_j(|i, _| i.mode_b.passes.next)
    }

    /// Whether a pass of `wallet` runs now (tests).
    #[cfg(test)]
    pub(crate) fn pass_running(&self, wallet: WalletId) -> bool {
        self.with_j(|i, _| i.mode_b.passes.running.contains_key(&wallet))
    }
}

#[cfg(test)]
type AtRecord = Arc<dyn Fn(bool) + Send + Sync>;

/// Tests: where a call and a pass meet at one lock.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Stops {
    record: std::sync::Mutex<Option<AtRecord>>,
    pass: std::sync::Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    /// The locks a pass asked the library to send.
    pub(crate) taken: std::sync::Mutex<Vec<Txid>>,
    /// Those of them the library holds for the pass, which waits for a peer.
    pub(crate) held: std::sync::Mutex<Vec<Txid>>,
}

#[cfg(test)]
impl std::fmt::Debug for Stops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stops").finish_non_exhaustive()
    }
}

#[cfg(test)]
impl Stops {
    /// A call that signed a lock runs `stop` before its record is written
    /// (`false`), and once it is durable and a pass was asked for (`true`).
    pub(crate) fn stop_at_record(&self, stop: impl Fn(bool) + Send + Sync + 'static) {
        *self.record.lock().unwrap() = Some(Arc::new(stop));
    }

    pub(super) fn at_record(&self, durable: bool) {
        let stop = self.record.lock().unwrap().clone();
        if let Some(stop) = stop {
            stop(durable);
        }
    }

    /// Until `true` is sent, a pass does nothing with a lock it takes up.
    pub(crate) fn hold_passes(&self) -> tokio::sync::watch::Sender<bool> {
        let (go, goes) = tokio::sync::watch::channel(false);
        *self.pass.lock().unwrap() = Some(goes);
        go
    }

    pub(super) async fn at_pass(&self) {
        let goes = self.pass.lock().unwrap().clone();
        if let Some(mut goes) = goes {
            let _ = goes.wait_for(|go| *go).await;
        }
    }

    /// `resume` of the library, noted once it waits for something else than
    /// the wallet `state`: it holds the lock from then on.
    pub(super) async fn watched<T, M>(
        self: Arc<Self>,
        txid: Txid,
        state: Arc<tokio::sync::RwLock<M>>,
        resume: impl Future<Output = T>,
    ) -> T {
        self.taken.lock().unwrap().push(txid);
        let mut resume = std::pin::pin!(resume);
        let mut free = false;
        let short = std::time::Duration::from_millis(5);
        loop {
            tokio::select! {
                biased;
                done = &mut resume => return done,
                () = std::future::ready(()), if free => break,
                () = tokio::time::sleep(short) => free = state.try_write().is_ok(),
            }
        }
        self.held.lock().unwrap().push(txid);
        resume.await
    }
}
