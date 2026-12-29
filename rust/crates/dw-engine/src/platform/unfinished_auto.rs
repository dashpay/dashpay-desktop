//! The background check of restored transfers. A restore reads every past
//! Core → Shielded and Core → Platform address lock back from the chain as
//! `RecoveredFromChain`, or with no proof when it saw the block before its
//! ChainLock (#1717), and each lists Checking: Platform may already have
//! used it. Once the kind's side has caught up, this check reads Platform's
//! proved state of each such lock, one at a time ([`check_next`]), the read
//! a restored lock's Check again makes first ([`LockKind::check`]). It
//! takes no lease and signs nothing, so it finishes no lock and pays
//! nothing:
//!
//! - proved used up: kept as [`Mark::Used`], durably, so the lock leaves the
//!   lists for good and no restart reads it again;
//! - proved partly used: its remainder kept ([`Mark::Remaining`]);
//! - proved unused: noted for this session ([`KindChecks::unspent`]), so it
//!   lists Ready and Finish adds it; read again after [`RECHECK_AFTER`]. A
//!   shield's finish reads Platform again before it applies; a type-4 one
//!   applies, and Platform refuses a lock it already used (only a proved
//!   read then takes it as used);
//! - no proved answer (an error, a timeout, no proof), or an answer the
//!   kind does not keep: it stays Checking, held as before, with Check
//!   again; not read again before [`RECHECK_AFTER`], so every pass ends.
//!
//! After [`UNREAD_IN_A_ROW`] reads in a row with no proved answer (Platform
//! unreachable), the pass notes every lock still due as unanswered and
//! ends, so their Check again shows at once. Each read runs under the
//! kind's wallet lock, after the lock's standing is read again there: one a
//! finish settled meanwhile, or one already kept, is not read.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use dashcore::OutPoint;

use super::unfinished_locks::{
    self as locks, LockKind, LockKindId, LockOrigin, SpentRead, UnfinishedState,
};
use crate::WalletId;

/// How long a proved "unused", or a check with no proved answer, holds
/// before the lock is read again.
pub(crate) const RECHECK_AFTER: Duration = Duration::from_secs(10 * 60);

/// The first wait of a lock whose look at the pool had to be put off, as
/// another pass ran or a spend came first; doubled each time, at most
/// [`RECHECK_AFTER`].
pub(crate) const PUT_OFF: Duration = Duration::from_secs(30);

/// How many reads in a row with no proved answer end a pass.
pub(crate) const UNREAD_IN_A_ROW: u32 = 3;

/// The pause between two reads of one pass, so a restore's dozens of locks
/// are read one after the other, not at once.
pub(crate) const PACE: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_millis(250)
};

/// Every wallet's checks in this session, by kind.
#[derive(Default)]
pub(crate) struct AutoChecks {
    kinds: Mutex<HashMap<(WalletId, LockKindId), Arc<KindChecks>>>,
}

impl AutoChecks {
    pub(crate) fn of(&self, wallet: WalletId, kind: LockKindId) -> Arc<KindChecks> {
        let mut kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(kinds.entry((wallet, kind)).or_default())
    }
}

/// One kind's checks of one wallet: what this session's reads showed, and
/// whether a pass runs.
#[derive(Default)]
pub(crate) struct KindChecks {
    inner: Mutex<Checked>,
}

#[derive(Default)]
struct Checked {
    running: bool,
    /// Proved unused, when read.
    unspent: HashMap<OutPoint, Instant>,
    /// Any other answer, when read: kept by the kind (the lock left the
    /// list), or left Checking (no proved answer, an answer the kind does
    /// not keep, a keep that failed).
    held: HashMap<OutPoint, Instant>,
    /// Of `held`, those put off, and how often in a row ([`PUT_OFF`]).
    put_off: HashMap<OutPoint, u32>,
    /// The pass's reads in a row with no proved answer.
    unread_run: u32,
}

impl Checked {
    /// How long what is remembered of `at` holds.
    fn wait(&self, at: &OutPoint) -> Duration {
        self.put_off.get(at).map_or(RECHECK_AFTER, |times| {
            (PUT_OFF * 2u32.pow(times.saturating_sub(1).min(8))).min(RECHECK_AFTER)
        })
    }

    fn fresh(&self, at: &OutPoint, now: Instant) -> bool {
        let wait = self.wait(at);
        let recent = |when: Option<&Instant>| when.is_some_and(|w| now - *w < wait);
        recent(self.unspent.get(at)) || recent(self.held.get(at))
    }
}

/// Clears [`KindChecks::running`] when the pass ends, however it ends.
pub(crate) struct Running(Arc<KindChecks>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.lock().running = false;
    }
}

impl KindChecks {
    fn lock(&self) -> std::sync::MutexGuard<'_, Checked> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pass's mark, unless one runs.
    pub(crate) fn begin(self: &Arc<Self>) -> Option<Running> {
        let mut checked = self.lock();
        if std::mem::replace(&mut checked.running, true) {
            return None;
        }
        checked.unread_run = 0;
        Some(Running(Arc::clone(self)))
    }

    pub(crate) fn running(&self) -> bool {
        self.lock().running
    }

    /// How long until the earliest remembered answer should be checked again.
    /// When no answer is remembered, retry after one normal recheck interval.
    pub(crate) fn next_wakeup(&self) -> Duration {
        let now = Instant::now();
        let checked = self.lock();
        checked
            .unspent
            .iter()
            .chain(checked.held.iter())
            .filter_map(|(at, when)| {
                (checked.wait(at)).checked_sub(now.saturating_duration_since(*when))
            })
            .filter(|delay| !delay.is_zero())
            .min()
            .unwrap_or(RECHECK_AFTER)
            .max(PACE)
    }

    /// The locks proved unused less than [`RECHECK_AFTER`] ago.
    pub(crate) fn unspent(&self) -> HashSet<OutPoint> {
        let now = Instant::now();
        let checked = self.lock();
        (checked.unspent.iter())
            .filter(|(_, when)| now - **when < RECHECK_AFTER)
            .map(|(at, _)| *at)
            .collect()
    }

    /// Keeps what a read of `at` showed, so the lock is not read again
    /// before [`RECHECK_AFTER`] whatever the kind kept of it; whether the
    /// pass has had [`UNREAD_IN_A_ROW`] reads with no proved answer.
    pub(crate) fn note(&self, at: OutPoint, read: SpentRead) -> bool {
        let now = Instant::now();
        let mut checked = self.lock();
        checked.unspent.remove(&at);
        checked.held.remove(&at);
        checked.put_off.remove(&at);
        match read {
            SpentRead::Unspent => checked.unspent.insert(at, now),
            _ => checked.held.insert(at, now),
        };
        checked.unread_run = match read {
            SpentRead::Unread => checked.unread_run + 1,
            _ => 0,
        };
        checked.unread_run >= UNREAD_IN_A_ROW
    }

    /// The look at `at` had to be put off: it is due again soon.
    pub(super) fn note_put_off(&self, at: OutPoint) {
        let mut checked = self.lock();
        checked.unspent.remove(&at);
        checked.held.insert(at, Instant::now());
        *checked.put_off.entry(at).or_default() += 1;
        checked.unread_run = 0;
    }

    /// The first of `locks`, every lock the caller would check, that no
    /// recent read answered. What was remembered of any other is dropped.
    pub(super) fn first_due(&self, locks: &[OutPoint]) -> Option<OutPoint> {
        let now = Instant::now();
        let mut checked = self.lock();
        checked.unspent.retain(|at, _| locks.contains(at));
        checked.held.retain(|at, _| locks.contains(at));
        checked.put_off.retain(|at, _| locks.contains(at));
        (locks.iter().copied()).find(|at| !checked.fresh(at, now))
    }

    /// Notes each of `locks` no recent read answered as unanswered, unread.
    pub(super) fn hold_due(&self, locks: &[OutPoint]) {
        let now = Instant::now();
        let mut checked = self.lock();
        for at in locks {
            if !checked.fresh(at, now) {
                checked.held.insert(*at, now);
            }
        }
    }

    /// Whether it remembers any answer.
    pub(super) fn remembers(&self) -> bool {
        let checked = self.lock();
        !(checked.unspent.is_empty() && checked.held.is_empty())
    }

    /// Notes `locks` as read with no proved answer, unread.
    fn hold(&self, locks: &[OutPoint]) {
        let now = Instant::now();
        let mut checked = self.lock();
        for at in locks {
            checked.held.insert(*at, now);
        }
    }

    #[cfg(test)]
    pub(crate) fn age(&self, by: Duration) {
        let mut guard = self.lock();
        let checked = &mut *guard;
        for when in (checked.unspent.values_mut()).chain(checked.held.values_mut()) {
            *when = when.checked_sub(by).unwrap_or(*when);
        }
    }

    #[cfg(test)]
    pub(crate) fn remembered(&self) -> usize {
        let checked = self.lock();
        checked.unspent.len() + checked.held.len()
    }
}

/// The restored locks of `kind` that read Checking only because a restore
/// read them back from the chain (no apply of this install's may have
/// executed) and that no recent read of this session answered. None until
/// the kind's side has caught up, or while the kind is not active.
pub(crate) async fn due(kind: &impl LockKind, checks: &KindChecks) -> Vec<OutPoint> {
    if !kind.caught_up() || kind.not_active().is_some() {
        return Vec::new();
    }
    let Ok(listed) = locks::detect(kind).await else {
        return Vec::new();
    };
    let active: HashSet<OutPoint> = (listed.iter())
        .filter(|l| {
            l.origin == LockOrigin::Restored
                && matches!(l.state, UnfinishedState::Checking | UnfinishedState::Ready)
        })
        .filter_map(|l| Some(OutPoint::new(l.txid.parse().ok()?, l.vout)))
        .collect();
    let restored: Vec<OutPoint> = (listed.iter())
        .filter(|l| l.origin == LockOrigin::Restored && l.state == UnfinishedState::Checking)
        .filter_map(|l| Some(OutPoint::new(l.txid.parse().ok()?, l.vout)))
        .collect();
    let checking: HashSet<OutPoint> = restored.iter().copied().collect();
    {
        let mut checked = checks.lock();
        checked.unspent.retain(|at, _| active.contains(at));
        checked.held.retain(|at, _| checking.contains(at));
    }
    if restored.is_empty() {
        return restored;
    }
    let unknown = kind.unknown_locks().await;
    let rows = kind.locks().await;
    let tried: HashSet<OutPoint> = (rows.iter())
        .filter(|l| unknown.holds(l))
        .map(|l| l.info.outpoint)
        .collect();
    let now = Instant::now();
    let checked = checks.lock();
    (restored.into_iter())
        .filter(|at| !tried.contains(at) && !checked.fresh(at, now))
        .collect()
}

/// Reads the first lock [`due`] names under the kind's wallet lock, as it
/// stands there; what the read showed, `None` when none is due. The read
/// that makes [`UNREAD_IN_A_ROW`] with no proved answer holds every lock
/// still due unread, so the pass ends with them Checking.
pub(crate) async fn check_next(
    kind: &impl LockKind,
    checks: &KindChecks,
) -> Option<(OutPoint, SpentRead)> {
    if due(kind, checks).await.is_empty() {
        return None;
    }
    let wallet_lock = kind.wallet_lock();
    let _held = wallet_lock.lock().await;
    let at = *due(kind, checks).await.first()?;
    let read = kind.check(at).await;
    tracing::info!(%at, kind = ?kind.id(), ?read, "a restored transfer was checked");
    if checks.note(at, read) {
        let rest = due(kind, checks).await;
        tracing::warn!(kind = ?kind.id(), left = rest.len(), "Platform gave no proved answer: the rest wait for Check again");
        checks.hold(&rest);
    }
    Some((at, read))
}

/// Every lock [`due`] names, one at a time, [`PACE`] apart; what each read
/// showed. The session's own check runs [`check_next`] one step at a time
/// (`unfinished::start_checks`).
#[cfg(test)]
pub(crate) async fn check_all(
    kind: &impl LockKind,
    checks: &KindChecks,
) -> Vec<(OutPoint, SpentRead)> {
    let mut read = Vec::new();
    while let Some(one) = check_next(kind, checks).await {
        read.push(one);
        tokio::time::sleep(PACE).await;
    }
    read
}
