//! Auto-Lock's clock for time away from a phone app (docs/design/MOBILE-UNLOCK.md, "Auto-lock").
//!
//! Time away is measured on the boot clock ([`crate::pin_unlock::SystemBootClock`]): it counts
//! sleep and the user cannot set it. No boot id: a reboot ends the process that holds the
//! reading, and iOS refuses apps the id. The wall clock is kept only as a second witness: one set
//! back by more than [`WALL_BACK_TOLERANCE_MS`] locks. A clock that cannot be read locks too (fail
//! closed).

/// A system surface over the app (a Face ID prompt, a permission alert, Control Center; on
/// Android a window over the app with no `Resumed`) is not time away up to this long, or the
/// Auto-Lock setting if longer.
pub const COVERED_LIMIT_SECS: u64 = 180;

/// The in-app browser (Buy Dash, an Android Custom Tab with a session) is not time away up to
/// this long, or the Auto-Lock setting if longer: a purchase takes minutes with the tab in front
/// and the screen on, as iOS's in-app Safari view counts as front. Any sign the user left (the
/// screen off, the tab hidden) is `away`, timed from the same start. Under "Immediately" the
/// allowance is [`COVERED_LIMIT_SECS`] instead ([`Cover::allowance_secs`]).
pub const BROWSING_LIMIT_SECS: u64 = 10 * 60;

/// "Immediately", as the setting stores it (the renderer's `LOCK_ON_LEAVE_SECS`; 0 is refused):
/// any time away at all locks.
pub const IMMEDIATELY_SECS: u64 = 1;

/// A wall clock this little behind is a network time correction, not a clock set back.
pub const WALL_BACK_TOLERANCE_MS: u64 = 5_000;

/// When the user left: the boot clock's milliseconds (`None` when it could not be read) and the
/// wall clock's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    pub boot_ms: Option<u64>,
    pub wall_ms: u64,
}

/// The same two clocks now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub boot_ms: Option<u64>,
    pub wall_ms: u64,
}

/// Milliseconds away by the boot clock; `None` when it was unreadable either time or ran back.
pub fn away_ms(left: &Left, now: &Now) -> Option<u64> {
    now.boot_ms?.checked_sub(left.boot_ms?)
}

/// Whether the vault locks: `limit_secs` is the Auto-Lock setting (`None`: Never); a cover's
/// `allowance_secs` ([`Cover::allowance_secs`]; 0 for time away) is not time away up to its length.
/// Locks when the boot clock was unreadable either time or ran back, the wall clock was set back,
/// or the time reached the limit.
pub fn locks(left: &Left, now: &Now, limit_secs: Option<u64>, allowance_secs: u64) -> bool {
    let Some(limit) = limit_secs else {
        return false;
    };
    let limit_ms = if allowance_secs == 0 && limit <= IMMEDIATELY_SECS {
        0
    } else {
        limit.max(allowance_secs).saturating_mul(1000)
    };
    if now.wall_ms.saturating_add(WALL_BACK_TOLERANCE_MS) < left.wall_ms {
        return true;
    }
    match away_ms(left, now) {
        Some(ms) => ms >= limit_ms,
        None => true,
    }
}

/// What covers the app while it is not in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cover {
    /// A system surface, or a screen of the app's own launched over it: [`COVERED_LIMIT_SECS`].
    System,
    /// The in-app browser: [`BROWSING_LIMIT_SECS`]; [`COVERED_LIMIT_SECS`] under "Immediately".
    Browsing,
}

impl Cover {
    /// Not time away up to this long, under the Auto-Lock setting `limit_secs`.
    pub fn allowance_secs(self, limit_secs: Option<u64>) -> u64 {
        match self {
            Cover::System => COVERED_LIMIT_SECS,
            Cover::Browsing if limit_secs.is_some_and(|l| l <= IMMEDIATELY_SECS) => {
                COVERED_LIMIT_SECS
            }
            Cover::Browsing => BROWSING_LIMIT_SECS,
        }
    }
}

/// The app's absence since it was last in front, from the first event that began it. Every
/// return decides on it ([`Absence::returned`]), so no timer has to have run.
///
/// The platforms' event contract (docs/design/MOBILE-UNLOCK.md, "Auto-lock"):
/// - `covered` / `browsing` stamp the boot clock; another cover never moves the stamp (the larger
///   allowance holds);
/// - `away` stamps it, or, while covered, keeps the cover's stamp and holds it to the plain limit
///   (a frozen process delivers a late `away`: timed from its arrival it would be about 0 s);
///   another `away` never moves it;
/// - `front` decides; a `front` with no stamp after the app was paused (events lost) locks;
///   one with neither (a repeated `front`) locks nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Absence {
    pub away: Option<Left>,
    pub covered: Option<(Left, Cover)>,
    /// The window was paused (`Suspended`) since the last return.
    pub paused: bool,
}

/// What a return decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Returned {
    /// The vault locks before the app says it is in front.
    pub lock: bool,
    /// The signing window ends ([`Absence::window_due`], or events were lost).
    pub end_window: bool,
    /// Time away by the boot clock, when the user left.
    pub away_ms: Option<u64>,
}

impl Absence {
    pub const IN_FRONT: Absence = Absence {
        away: None,
        covered: None,
        paused: false,
    };

    /// Nothing stamped: no bound runs.
    pub fn in_front(&self) -> bool {
        self.away.is_none() && self.covered.is_none()
    }

    /// The last return decided and nothing since: a page that loads now may hear `front` again
    /// ([`LockGate::settle_load`]). Not while away or covered, nor after a pause with nothing
    /// stamped, which the next return decides (it locks).
    pub fn settled(&self) -> bool {
        self.in_front() && !self.paused
    }

    /// The user left.
    pub fn away(&mut self, at: Left) {
        if self.away.is_some() {
            return;
        }
        self.away = Some(self.covered.take().map_or(at, |(since, _)| since));
    }

    /// Something covers the app. Nothing changes once the user left.
    pub fn covered(&mut self, at: Left, cover: Cover) {
        if self.away.is_some() {
            return;
        }
        let (since, was) = self.covered.unwrap_or((at, cover));
        self.covered = Some((since, was.max(cover)));
    }

    /// The window was paused.
    pub fn paused(&mut self) {
        self.paused = true;
    }

    /// Whether the bound that began is reached at `now` (see [`locks`]).
    pub fn due(&self, now: &Now, limit_secs: Option<u64>) -> bool {
        self.away.is_some_and(|l| locks(&l, now, limit_secs, 0))
            || self
                .covered
                .is_some_and(|(l, c)| locks(&l, now, limit_secs, c.allowance_secs(limit_secs)))
    }

    /// Whether the signing window ends at `now`: at the bound [`Self::due`] decides, or once a
    /// cover has been up for its own allowance ([`Cover::allowance_secs`]), whatever the Auto-Lock
    /// setting: the wallet stays unlocked up to the lock's bound, the window does not.
    pub fn window_due(&self, now: &Now, limit_secs: Option<u64>) -> bool {
        self.due(now, limit_secs)
            || self.covered.is_some_and(|(l, c)| {
                let allowance = c.allowance_secs(limit_secs);
                locks(&l, now, Some(allowance), allowance)
            })
    }

    /// Seconds until the next bound not yet passed: a cover's own allowance
    /// ([`Self::window_due`]), then the lock's ([`Self::due`]); at least one. `None` while nothing
    /// is stamped, or once only the lock's is left under Auto-Lock Never.
    pub fn next_check_secs(&self, now: &Now, limit_secs: Option<u64>) -> Option<u64> {
        let (since, window, lock) = match (self.away, self.covered) {
            (Some(l), _) => (l, None, limit_secs),
            (None, Some((l, c))) => {
                let allowance = c.allowance_secs(limit_secs);
                (l, Some(allowance), limit_secs.map(|x| x.max(allowance)))
            }
            (None, None) => return None,
        };
        let gone = away_ms(&since, now).unwrap_or(0) / 1000;
        let next = window.filter(|&w| w > gone).or(lock)?;
        Some(next.saturating_sub(gone).max(1))
    }

    /// Back in front: decides, then the absence ends.
    pub fn returned(&mut self, now: &Now, limit_secs: Option<u64>) -> Returned {
        let lost = self.paused && self.in_front();
        let returned = Returned {
            lock: limit_secs.is_some() && (lost || self.due(now, limit_secs)),
            end_window: lost || self.window_due(now, limit_secs),
            away_ms: self.away.map(|l| away_ms(&l, now).unwrap_or(0)),
        };
        *self = Self::IN_FRONT;
        returned
    }
}

/// How long a return gives the engine's lock to make the vault read locked before it locks the
/// vault itself ([`lock_closed`]). On devices the engine's gate took 6-31 ms.
pub const ENGINE_LOCK_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a return that still found the vault unlocked waits before it locks again.
pub const RELOCK_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// One lock at a time, and no `front` while one runs: a return waits for a lock already in flight
/// (a timer's), then locks when one is owed, and only then does the renderer hear `front`. A
/// return decides as its event arrives ([`LockGate::owe`]), so a later return that wins the gate
/// first still locks for an earlier one.
pub struct LockGate {
    one: tokio::sync::Mutex<()>,
    owed: std::sync::atomic::AtomicBool,
    /// Returns decided and not yet through the gate: each will say `front` itself.
    returning: std::sync::atomic::AtomicUsize,
}

impl LockGate {
    pub fn new() -> Self {
        Self {
            one: tokio::sync::Mutex::new(()),
            owed: std::sync::atomic::AtomicBool::new(false),
            returning: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A return decided the vault locks: the next return through the gate locks first.
    pub fn owe(&self) {
        self.owed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// A return was decided (locking when `lock`): it goes through [`Self::settle_return`].
    pub fn begin_return(&self, lock: bool) {
        self.returning
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if lock {
            self.owe();
        }
    }

    /// A return is under way, or a lock is owed: either says `front` itself, after the lock.
    fn busy(&self) -> bool {
        self.returning.load(std::sync::atomic::Ordering::SeqCst) > 0
            || self.owed.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The page loaded again (its web content process was killed and reloaded) and asks for the
    /// return it may have missed: `front` again, after a lock in flight, only while no return is
    /// under way and no lock is owed (that return's own `front` reaches the new page, after the
    /// lock). Nothing is decided here: the last return's decision stands, and `front` must still
    /// check the app is in front.
    pub async fn settle_load(&self, front: impl FnOnce()) -> bool {
        if self.busy() {
            return false;
        }
        let _one = self.one.lock().await;
        if self.busy() {
            return false;
        }
        front();
        true
    }

    /// Runs `lock` while no other lock or return does; whether the vault reads locked after it.
    pub async fn lock(&self, lock: impl std::future::Future<Output = bool>) -> bool {
        let _one = self.one.lock().await;
        lock.await
    }

    /// A return's order: a lock in flight ends, then `lock` when one is owed, then `front`. An
    /// owed lock that leaves the vault reading unlocked runs again until it reads locked: `front`
    /// never goes out over an unlocked vault past the limit.
    pub async fn settle_return<F>(&self, mut lock: impl FnMut() -> F, front: impl FnOnce())
    where
        F: std::future::Future<Output = bool>,
    {
        // However this ends (a dropped task too), the return is no longer under way.
        struct Done<'a>(&'a std::sync::atomic::AtomicUsize);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                let _ = self.0.fetch_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |n| Some(n.saturating_sub(1)),
                );
            }
        }
        let _done = Done(&self.returning);
        let _one = self.one.lock().await;
        if self.owed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            while !lock().await {
                tokio::time::sleep(RELOCK_EVERY).await;
            }
        }
        front();
    }
}

/// Locks fail-closed: `engine` (the engine's lock, which revokes leases, emits the lock and then
/// drains) runs to its end in the background, and this returns as soon as `locked()` holds. When
/// `engine` ends without it (it failed) or `within` passes first (it is held up), `lock_here`
/// locks the vault without the engine's admission. Whether the vault reads locked.
///
/// Only the vault's own lock holds up a return: what the engine does after the vault reads
/// locked (draining in-flight work and shielded passes, clearing WalletConnect) goes on after
/// `front`.
pub async fn lock_closed<F>(
    engine: F,
    locked: impl Fn() -> bool,
    lock_here: impl FnOnce() + Send + 'static,
    within: std::time::Duration,
) -> bool
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let mut task = tokio::spawn(engine);
    let deadline = tokio::time::Instant::now() + within;
    loop {
        if locked() {
            return true;
        }
        let tick = tokio::time::Instant::now() + std::time::Duration::from_millis(5);
        tokio::select! {
            _ = &mut task => break,
            () = tokio::time::sleep_until(tick.min(deadline)) => {
                if tokio::time::Instant::now() >= deadline {
                    break;
                }
            }
        }
    }
    if locked() {
        return true;
    }
    // The vault's lock waits for its gated operations in flight (a signature, a file write).
    let _ = tokio::task::spawn_blocking(lock_here).await;
    locked()
}

/// The app's absence with the number of its last presence event, and the gate every lock and
/// return goes through: what a return and a page load read and change together.
pub struct Returns {
    held: std::sync::Mutex<(u64, Absence)>,
    gate: LockGate,
    /// Tests: runs inside [`Returns::decide`], between the absence's reset and the return's mark.
    #[cfg(test)]
    between: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Returns {
    pub fn new() -> Self {
        Self {
            held: std::sync::Mutex::new((0, Absence::IN_FRONT)),
            gate: LockGate::new(),
            #[cfg(test)]
            between: std::sync::Mutex::new(None),
        }
    }

    /// The absence and its event number, locked.
    pub fn held(&self) -> std::sync::MutexGuard<'_, (u64, Absence)> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn gate(&self) -> &LockGate {
        &self.gate
    }

    /// Back in front: decides on the clocks ([`Absence::returned`]), counts the event and marks the
    /// return under way, as one step under the absence's lock, so a page load never sees the
    /// absence settled before the return's mark (K4-1). The return's event number and decision.
    pub fn decide(&self, now: &Now, limit_secs: Option<u64>) -> (u64, Returned) {
        let mut held = self.held();
        let back = held.1.returned(now, limit_secs);
        held.0 += 1;
        #[cfg(test)]
        if let Some(between) = self.between.lock().unwrap().take() {
            between();
        }
        self.gate.begin_return(back.lock);
        (held.0, back)
    }

    /// A page loaded: the event whose `front` it may hear again, when the app is settled in front
    /// and no return is under way.
    pub fn loaded(&self) -> Option<u64> {
        let held = self.held();
        (held.1.settled() && !self.gate.busy()).then_some(held.0)
    }

    /// `front` again for the load of `event` ([`LockGate::settle_load`]), sent under the absence's
    /// lock while nothing changed since.
    pub async fn settle_load(&self, event: u64, front: impl FnOnce()) -> bool {
        let mut sent = false;
        self.gate
            .settle_load(|| {
                let held = self.held();
                if held.0 == event && held.1.settled() {
                    front();
                    sent = true;
                }
            })
            .await;
        sent
    }
}

impl Default for Returns {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for LockGate {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(boot_ms: u64, wall_ms: u64) -> Left {
        Left {
            boot_ms: Some(boot_ms),
            wall_ms,
        }
    }

    fn now(boot_ms: u64, wall_ms: u64) -> Now {
        Now {
            boot_ms: Some(boot_ms),
            wall_ms,
        }
    }

    const DAY: u64 = 86_400_000;
    const MINUTE: Option<u64> = Some(60);
    const IMMEDIATELY: Option<u64> = Some(1);

    #[test]
    fn a_short_leave_stays_unlocked_and_one_past_the_limit_locks() {
        let l = left(10_000, 50 * DAY);
        assert!(!locks(&l, &now(40_000, 50 * DAY + 30_000), MINUTE, 0));
        assert!(locks(&l, &now(70_000, 50 * DAY + 60_000), MINUTE, 0));
    }

    #[test]
    fn the_wall_clock_set_back_locks_even_after_a_short_leave() {
        // The review's case: away a few seconds, the date set back a day.
        let l = left(10_000, 50 * DAY);
        assert!(locks(&l, &now(15_000, 49 * DAY), MINUTE, 0));
        assert!(locks(&l, &now(15_000, 49 * DAY), IMMEDIATELY, 0));
    }

    #[test]
    fn the_wall_clock_set_forward_does_not_shorten_or_lengthen_the_count() {
        let l = left(10_000, 50 * DAY);
        assert!(!locks(&l, &now(20_000, 52 * DAY), MINUTE, 0));
        assert_eq!(away_ms(&l, &now(20_000, 52 * DAY)), Some(10_000));
    }

    #[test]
    fn a_long_sleep_counts_because_the_boot_clock_counts_sleep() {
        let l = left(10_000, 50 * DAY);
        assert!(locks(
            &l,
            &now(10_000 + 3_600_000, 50 * DAY + 3_600_000),
            MINUTE,
            0
        ));
    }

    #[test]
    fn a_network_time_correction_of_a_few_seconds_back_is_no_clock_set_back() {
        let l = left(10_000, 50 * DAY);
        assert!(!locks(&l, &now(20_000, 50 * DAY - 3_000), MINUTE, 0));
        assert!(locks(&l, &now(20_000, 50 * DAY - 6_000), MINUTE, 0));
    }

    #[test]
    fn a_boot_clock_that_went_backwards_locks() {
        // Only a reset (a reboot, which ends this process) runs it back: fail closed.
        let l = left(10_000_000, 50 * DAY);
        assert!(locks(&l, &now(5_000, 50 * DAY + 1_000), MINUTE, 0));
    }

    #[test]
    fn an_unreadable_boot_clock_locks_either_time() {
        let readable = left(10_000, 50 * DAY);
        let unreadable_now = Now {
            boot_ms: None,
            wall_ms: 50 * DAY + 1_000,
        };
        assert!(locks(&readable, &unreadable_now, MINUTE, 0));
        let unreadable_left = Left {
            boot_ms: None,
            wall_ms: 50 * DAY,
        };
        assert!(locks(
            &unreadable_left,
            &now(11_000, 50 * DAY + 1_000),
            MINUTE,
            0
        ));
    }

    #[test]
    fn immediately_locks_after_a_second_away() {
        let l = left(10_000, 50 * DAY);
        // Any time away at all: the setting stores Immediately as one second.
        assert!(locks(&l, &now(10_400, 50 * DAY + 400), IMMEDIATELY, 0));
        assert!(locks(&l, &now(10_000, 50 * DAY), IMMEDIATELY, 0));
        assert!(locks(&l, &now(11_000, 50 * DAY + 1_000), IMMEDIATELY, 0));
    }

    #[test]
    fn never_stays_never() {
        let l = left(10_000, 50 * DAY);
        assert!(!locks(&l, &now(10_000 + 30 * DAY, 80 * DAY), None, 0));
        assert!(!locks(&l, &now(15_000, 49 * DAY), None, 0));
    }

    #[test]
    fn a_system_surface_over_the_app_has_its_allowance_and_still_locks_past_it() {
        // A Face ID prompt or a share sheet's system window for two minutes: not away, also
        // with Immediately; held past three minutes it locks.
        let l = left(10_000, 50 * DAY);
        assert!(!locks(
            &l,
            &now(130_000, 50 * DAY + 120_000),
            MINUTE,
            COVERED_LIMIT_SECS
        ));
        assert!(!locks(
            &l,
            &now(130_000, 50 * DAY + 120_000),
            IMMEDIATELY,
            COVERED_LIMIT_SECS
        ));
        assert!(locks(
            &l,
            &now(190_000, 50 * DAY + 180_000),
            MINUTE,
            COVERED_LIMIT_SECS
        ));
        // A setting longer than the allowance keeps its own length.
        assert!(!locks(
            &l,
            &now(250_000, 50 * DAY + 240_000),
            Some(300),
            COVERED_LIMIT_SECS
        ));
        // A clock set back under a cover locks all the same.
        assert!(locks(
            &l,
            &now(20_000, 49 * DAY),
            MINUTE,
            COVERED_LIMIT_SECS
        ));
    }

    const HOUR: u64 = 3_600_000;

    fn at(boot_ms: u64, wall_ms: u64) -> Left {
        left(boot_ms, wall_ms)
    }

    #[test]
    fn covered_stamps_the_boot_clock_and_a_cover_with_the_phone_asleep_locks_on_front() {
        // The review's N-1: covered, the phone asleep 3 h (no timer ran), then front.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        let back = a.returned(&now(10_000 + 3 * HOUR, 50 * DAY + 3 * HOUR), MINUTE);
        assert!(back.lock);
        assert_eq!(back.away_ms, None);
        assert!(a.in_front());
    }

    #[test]
    fn a_repeated_cover_does_not_move_the_stamp() {
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        a.covered(at(10_000 + HOUR, 50 * DAY + HOUR), Cover::System);
        a.covered(at(10_000 + HOUR, 50 * DAY + HOUR), Cover::Browsing);
        assert_eq!(a.covered, Some((at(10_000, 50 * DAY), Cover::Browsing)));
        assert!(
            a.returned(&now(10_000 + HOUR + 1_000, 50 * DAY + HOUR + 1_000), MINUTE)
                .lock
        );
    }

    #[test]
    fn away_while_covered_keeps_the_covers_stamp_and_holds_it_to_the_plain_limit() {
        // A frozen process: covered at 0:00, `away` and `front` both at the 10:00 thaw.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::Browsing);
        a.away(at(10_000 + 600_000, 50 * DAY + 600_000));
        assert_eq!(a.away, Some(at(10_000, 50 * DAY)));
        assert_eq!(a.covered, None);
        let back = a.returned(&now(10_000 + 600_000, 50 * DAY + 600_000), MINUTE);
        assert!(back.lock);
        assert_eq!(back.away_ms, Some(600_000));
        // Covered 20 s, then away (the screen went off) 30 s: 50 s from the stamp, under the limit.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        a.away(at(30_000, 50 * DAY + 20_000));
        assert!(!a.returned(&now(60_000, 50 * DAY + 50_000), MINUTE).lock);
    }

    #[test]
    fn a_repeated_away_does_not_move_the_stamp_and_a_cover_after_it_changes_nothing() {
        let mut a = Absence::IN_FRONT;
        a.away(at(20_000, 50 * DAY + 10_000));
        a.away(at(10_000 + HOUR, 50 * DAY + HOUR));
        a.covered(at(10_000 + HOUR, 50 * DAY + HOUR), Cover::Browsing);
        assert_eq!(a.away, Some(at(20_000, 50 * DAY + 10_000)));
        assert_eq!(a.covered, None);
        assert!(
            a.returned(&now(10_000 + HOUR + 1_000, 50 * DAY + HOUR + 1_000), MINUTE)
                .lock
        );
    }

    #[test]
    fn front_after_a_cover_alone_decides_on_its_allowance() {
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        assert!(!a.returned(&now(70_000, 50 * DAY + 60_000), MINUTE).lock);
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        assert!(a.returned(&now(190_000, 50 * DAY + 180_000), MINUTE).lock);
        // A setting longer than the allowance keeps its own length.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        assert!(
            !a.returned(&now(250_000, 50 * DAY + 240_000), Some(300))
                .lock
        );
    }

    #[test]
    fn browsing_takes_minutes_and_locks_past_ten_minutes_or_the_setting() {
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::Browsing);
        let nine = 9 * 60_000;
        assert!(!a.due(&now(10_000 + nine, 50 * DAY + nine), MINUTE));
        assert!(a.due(&now(10_000 + 600_000, 50 * DAY + 600_000), MINUTE));
        assert!(!a.due(&now(10_000 + 600_000, 50 * DAY + 600_000), Some(900)));
        assert!(
            !a.returned(&now(10_000 + nine, 50 * DAY + nine), MINUTE)
                .lock
        );
        // Left on screen 3 h with no leave signal: locks on return.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::Browsing);
        assert!(
            a.returned(&now(10_000 + 3 * HOUR, 50 * DAY + 3 * HOUR), MINUTE)
                .lock
        );
    }

    #[test]
    fn browsing_under_immediately_is_allowed_three_minutes() {
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::Browsing);
        let (s170, s190) = (170_000, 190_000);
        assert!(!a.due(&now(10_000 + s170, 50 * DAY + s170), IMMEDIATELY));
        assert!(a.due(&now(10_000 + s190, 50 * DAY + s190), IMMEDIATELY));
        assert_eq!(
            a.next_check_secs(&now(10_000, 50 * DAY), IMMEDIATELY),
            Some(180)
        );
        assert!(
            !a.clone()
                .returned(&now(10_000 + s170, 50 * DAY + s170), IMMEDIATELY)
                .lock
        );
        assert!(
            a.returned(&now(10_000 + s190, 50 * DAY + s190), IMMEDIATELY)
                .lock
        );
        // Any other limit keeps ten minutes: one minute does not lock at 190 s or 9 min.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::Browsing);
        let nine = 9 * 60_000;
        assert!(!a.due(&now(10_000 + s190, 50 * DAY + s190), MINUTE));
        assert!(
            !a.returned(&now(10_000 + nine, 50 * DAY + nine), MINUTE)
                .lock
        );
        assert_eq!(Cover::Browsing.allowance_secs(MINUTE), BROWSING_LIMIT_SECS);
        assert_eq!(Cover::Browsing.allowance_secs(None), BROWSING_LIMIT_SECS);
        assert_eq!(
            Cover::System.allowance_secs(IMMEDIATELY),
            COVERED_LIMIT_SECS
        );
    }

    #[test]
    fn a_front_with_no_stamp_after_a_pause_locks_and_a_repeated_front_locks_nothing() {
        // Events lost: paused, then `front` with nothing stamped: unknown time away.
        let mut a = Absence::IN_FRONT;
        a.paused();
        assert!(a.returned(&now(20_000, 50 * DAY), MINUTE).lock);
        // A `front` that arrives twice: the second decides nothing.
        let mut a = Absence::IN_FRONT;
        a.paused();
        a.away(at(10_000, 50 * DAY));
        assert!(
            a.returned(&now(10_000 + HOUR, 50 * DAY + HOUR), MINUTE)
                .lock
        );
        let again = a.returned(&now(10_000 + HOUR + 1, 50 * DAY + HOUR + 1), MINUTE);
        assert_eq!(
            again,
            Returned {
                lock: false,
                end_window: false,
                away_ms: None
            }
        );
        // Never stays never, lost events included; the signing window ends.
        let mut a = Absence::IN_FRONT;
        a.paused();
        let back = a.returned(&now(20_000, 50 * DAY), None);
        assert!(!back.lock);
        assert!(back.end_window);
    }

    #[test]
    fn under_never_a_cover_ends_the_window_at_its_allowance_and_never_locks() {
        for (cover, allowance_ms) in [(Cover::System, 180_000), (Cover::Browsing, 600_000)] {
            let mut a = Absence::IN_FRONT;
            a.covered(at(10_000, 50 * DAY), cover);
            assert_eq!(
                a.next_check_secs(&now(10_000, 50 * DAY), None),
                Some(allowance_ms / 1000)
            );
            let before = now(
                10_000 + allowance_ms - 10_000,
                50 * DAY + allowance_ms - 10_000,
            );
            let past = now(10_000 + allowance_ms, 50 * DAY + allowance_ms);
            assert!(!a.window_due(&before, None));
            assert!(a.window_due(&past, None));
            assert!(!a.due(&past, None));
            let mut early = a;
            assert_eq!(
                early.returned(&before, None),
                Returned {
                    lock: false,
                    end_window: false,
                    away_ms: None
                }
            );
            assert_eq!(
                a.returned(&past, None),
                Returned {
                    lock: false,
                    end_window: true,
                    away_ms: None
                }
            );
        }
        // Away under Never: the window already ended as the user left; nothing to time.
        let mut a = Absence::IN_FRONT;
        a.away(at(10_000, 50 * DAY));
        assert_eq!(a.next_check_secs(&now(10_000, 50 * DAY), None), None);
        assert!(!a.window_due(&now(10_000 + 3 * HOUR, 50 * DAY + 3 * HOUR), None));
        // A wall clock set back ends it, as it would lock under a limit.
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        assert!(a.window_due(&now(11_000, 49 * DAY), None));
    }

    #[test]
    fn under_any_limit_a_cover_ends_the_window_at_its_own_allowance_and_the_lock_waits() {
        const ONE_HOUR: Option<u64> = Some(3_600);
        const ONE_DAY: Option<u64> = Some(86_400);
        for limit in [IMMEDIATELY, MINUTE, ONE_HOUR, ONE_DAY, None] {
            for cover in [Cover::System, Cover::Browsing] {
                let allowance_ms = cover.allowance_secs(limit) * 1000;
                let lock_ms = limit.map(|l| l.max(allowance_ms / 1000) * 1000);
                let t = |ms: u64| now(10_000 + ms, 50 * DAY + ms);
                let mut a = Absence::IN_FRONT;
                a.covered(at(10_000, 50 * DAY), cover);
                assert_eq!(a.next_check_secs(&t(0), limit), Some(allowance_ms / 1000));
                assert!(!a.window_due(&t(allowance_ms - 1_000), limit));
                assert!(a.window_due(&t(allowance_ms), limit));
                // Past the window's bound the timer waits for the lock's, or stops under Never.
                assert_eq!(
                    a.next_check_secs(&t(allowance_ms), limit),
                    lock_ms.map(|l| ((l - allowance_ms) / 1000).max(1))
                );
                let unlocked = lock_ms.is_none_or(|l| allowance_ms < l);
                assert_eq!(a.due(&t(allowance_ms), limit), !unlocked);
                let mut back_at_allowance = a;
                assert_eq!(
                    back_at_allowance.returned(&t(allowance_ms), limit),
                    Returned {
                        lock: !unlocked,
                        end_window: true,
                        away_ms: None
                    }
                );
                if let Some(l) = lock_ms {
                    assert!(a.window_due(&t(l), limit) && a.due(&t(l), limit));
                }
            }
        }
        // Under "Immediately" the browser's allowance is a system surface's.
        assert_eq!(
            Cover::Browsing.allowance_secs(IMMEDIATELY),
            COVERED_LIMIT_SECS
        );
        // 1 h and 24 h: 3 minutes under Control Center ends the window, the wallet stays unlocked.
        for limit in [Some(3_600), Some(86_400)] {
            let mut a = Absence::IN_FRONT;
            a.covered(at(10_000, 50 * DAY), Cover::System);
            let back = a.returned(&now(10_000 + 180_000, 50 * DAY + 180_000), limit);
            assert!(back.end_window && !back.lock);
            let mut a = Absence::IN_FRONT;
            a.covered(at(10_000, 50 * DAY), Cover::Browsing);
            let back = a.returned(&now(10_000 + 600_000, 50 * DAY + 600_000), limit);
            assert!(back.end_window && !back.lock);
        }
    }

    #[test]
    fn a_stamp_on_an_unreadable_clock_locks_on_return() {
        let mut a = Absence::IN_FRONT;
        a.covered(
            Left {
                boot_ms: None,
                wall_ms: 50 * DAY,
            },
            Cover::Browsing,
        );
        assert!(a.returned(&now(11_000, 50 * DAY + 1_000), MINUTE).lock);
    }

    #[test]
    fn the_next_check_follows_the_bound() {
        let mut a = Absence::IN_FRONT;
        a.covered(at(10_000, 50 * DAY), Cover::System);
        assert_eq!(a.next_check_secs(&now(10_000, 50 * DAY), MINUTE), Some(180));
        a.away(at(70_000, 50 * DAY + 60_000));
        assert_eq!(
            a.next_check_secs(&now(70_000, 50 * DAY + 60_000), MINUTE),
            Some(1)
        );
        assert_eq!(
            a.next_check_secs(&now(70_000, 50 * DAY + 60_000), None),
            None
        );
        assert_eq!(Absence::IN_FRONT.next_check_secs(&now(0, 0), MINUTE), None);
    }

    #[tokio::test]
    async fn a_return_past_the_limit_says_front_only_after_the_lock_ended() {
        use std::sync::atomic::{AtomicU8, Ordering};
        let gate = LockGate::new();
        let step = AtomicU8::new(0);
        gate.owe();
        gate.settle_return(
            || async {
                // The lock takes its time: `front` must still wait for it.
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                assert_eq!(step.swap(1, Ordering::SeqCst), 0);
                true
            },
            || assert_eq!(step.swap(2, Ordering::SeqCst), 1),
        )
        .await;
        assert_eq!(step.load(Ordering::SeqCst), 2);
        // Not owed: no lock runs, `front` at once.
        let ran = AtomicU8::new(0);
        gate.settle_return(
            || async {
                ran.store(1, Ordering::SeqCst);
                true
            },
            || {},
        )
        .await;
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_return_waits_for_a_lock_already_in_flight_even_when_its_own_is_not_due() {
        // The device trace: the timer's lock was still running when the return's check passed,
        // and `front` went out 11 s before the vault was locked.
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let gate = Arc::new(LockGate::new());
        let locked = Arc::new(AtomicBool::new(false));
        let (started, has_started) = tokio::sync::oneshot::channel();
        let timer = tokio::spawn({
            let (gate, locked) = (Arc::clone(&gate), Arc::clone(&locked));
            async move {
                gate.lock(async {
                    started.send(()).unwrap();
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    locked.store(true, Ordering::SeqCst);
                    true
                })
                .await
            }
        });
        has_started.await.unwrap();
        let front_saw_locked = AtomicBool::new(false);
        gate.settle_return(
            || async { true },
            || front_saw_locked.store(locked.load(Ordering::SeqCst), Ordering::SeqCst),
        )
        .await;
        assert!(front_saw_locked.load(Ordering::SeqCst));
        assert!(timer.await.unwrap());
    }

    #[tokio::test]
    async fn a_later_return_that_wins_the_gate_still_locks_for_an_earlier_one() {
        // Front A decides the vault locks; before its task runs, the user leaves and comes back
        // (front C, not due). C's task takes the gate first: it must lock before its `front`.
        use std::sync::atomic::{AtomicBool, Ordering};
        let gate = LockGate::new();
        let locked = AtomicBool::new(false);
        gate.owe(); // A
        let front_saw_locked = AtomicBool::new(false);
        gate.settle_return(
            || async {
                locked.store(true, Ordering::SeqCst);
                true
            },
            || front_saw_locked.store(locked.load(Ordering::SeqCst), Ordering::SeqCst),
        )
        .await; // C
        assert!(front_saw_locked.load(Ordering::SeqCst));
        // A's own turn then finds nothing owed.
        let again = AtomicBool::new(false);
        gate.settle_return(
            || async {
                again.store(true, Ordering::SeqCst);
                true
            },
            || {},
        )
        .await;
        assert!(!again.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_return_never_says_front_while_an_owed_lock_leaves_the_vault_unlocked() {
        // K3-1: a lock that leaves the vault unlocked used to let `front` through. The return
        // locks again until the vault reads locked; only then does the renderer hear `front`.
        use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
        let gate = LockGate::new();
        let tries = AtomicU8::new(0);
        let front = AtomicBool::new(false);
        gate.owe();
        gate.settle_return(
            || async {
                assert!(!front.load(Ordering::SeqCst));
                tries.fetch_add(1, Ordering::SeqCst) >= 2
            },
            || front.store(true, Ordering::SeqCst),
        )
        .await;
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        assert!(front.load(Ordering::SeqCst));
        // A vault that never reads locked: no `front`, however long.
        gate.owe();
        let waited = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            gate.settle_return(
                || async { false },
                || panic!("front over an unlocked vault"),
            ),
        )
        .await;
        assert!(waited.is_err());
    }

    #[test]
    fn a_page_loaded_while_away_hears_nothing_until_the_return() {
        let mut a = Absence::IN_FRONT;
        assert!(a.settled());
        a.away(at(10_000, 50 * DAY));
        assert!(!a.settled());
        let mut c = Absence::IN_FRONT;
        c.covered(at(10_000, 50 * DAY), Cover::Browsing);
        assert!(!c.settled());
        let mut p = Absence::IN_FRONT;
        p.paused();
        assert!(
            !p.settled(),
            "a pause with nothing stamped is the next return's to decide"
        );
        a.returned(&now(20_000, 50 * DAY + 10_000), MINUTE);
        assert!(a.settled());
    }

    #[tokio::test]
    async fn a_page_loaded_in_front_with_nothing_pending_hears_front_once() {
        use std::sync::atomic::{AtomicU8, Ordering};
        let gate = LockGate::new();
        let fronts = AtomicU8::new(0);
        assert!(
            gate.settle_load(|| {
                fronts.fetch_add(1, Ordering::SeqCst);
            })
            .await
        );
        assert_eq!(fronts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_page_loaded_during_a_return_hears_only_the_returns_front() {
        // The return was decided (locking) and waits for a lock in flight; the page reloads.
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
        let gate = Arc::new(LockGate::new());
        let locked = Arc::new(AtomicBool::new(false));
        let fronts = Arc::new(AtomicU8::new(0));
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let timer = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                gate.lock(async {
                    started.send(()).unwrap();
                    let _ = released.await;
                    true
                })
                .await
            }
        });
        has_started.await.unwrap();
        gate.begin_return(true);
        let back = tokio::spawn({
            let (gate, locked, fronts) =
                (Arc::clone(&gate), Arc::clone(&locked), Arc::clone(&fronts));
            async move {
                gate.settle_return(
                    || {
                        let locked = Arc::clone(&locked);
                        async move {
                            locked.store(true, Ordering::SeqCst);
                            true
                        }
                    },
                    || {
                        fronts.fetch_add(1, Ordering::SeqCst);
                    },
                )
                .await
            }
        });
        // The load while the return is under way: no `front` of its own.
        assert!(
            !gate
                .settle_load(|| panic!("a load's front during a return"))
                .await
        );
        release.send(()).unwrap();
        timer.await.unwrap();
        back.await.unwrap();
        assert_eq!(fronts.load(Ordering::SeqCst), 1);
        assert!(locked.load(Ordering::SeqCst));
        // Once the return is through, a later load hears `front` again.
        assert!(gate.settle_load(|| ()).await);
    }

    #[tokio::test]
    async fn a_load_that_reaches_the_gate_behind_a_new_return_says_nothing() {
        // The load passed its first check, then a return began while it waited for a lock.
        use std::sync::Arc;
        let gate = Arc::new(LockGate::new());
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let timer = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                gate.lock(async {
                    started.send(()).unwrap();
                    let _ = released.await;
                    true
                })
                .await
            }
        });
        has_started.await.unwrap();
        let load = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                gate.settle_load(|| panic!("a load's front behind a return"))
                    .await
            }
        });
        tokio::task::yield_now().await;
        gate.begin_return(false);
        release.send(()).unwrap();
        timer.await.unwrap();
        assert!(!load.await.unwrap());
    }

    #[test]
    fn a_page_load_during_a_return_never_sees_it_settled_and_unmarked() {
        // K4-1: the return reset the absence, and a load landed before the return was marked
        // under way: it got `front` before the owed lock. The seam runs the load there.
        use std::sync::Arc;
        use std::sync::mpsc;
        let returns = Arc::new(Returns::new());
        {
            let mut held = returns.held();
            held.1.away(at(10_000, 50 * DAY));
            held.0 += 1;
        }
        let (tx, rx) = mpsc::channel();
        let load = Arc::new(std::sync::Mutex::new(None));
        *returns.between.lock().unwrap() = Some(Box::new({
            let (returns, load) = (Arc::clone(&returns), Arc::clone(&load));
            move || {
                let loading = std::thread::spawn(move || {
                    let event = returns.loaded();
                    // The seam stopped listening once the return held it back: fine.
                    let _ = tx.send(event);
                    event
                });
                // A load that is not held back by the return reads at once.
                let early = rx.recv_timeout(std::time::Duration::from_millis(200));
                *load.lock().unwrap() = Some((loading, early.ok()));
            }
        }));
        let (_, back) = returns.decide(&now(10_000 + HOUR, 50 * DAY + HOUR), MINUTE);
        assert!(back.lock);
        let (loading, early) = load.lock().unwrap().take().unwrap();
        assert_eq!(
            early, None,
            "the load read the absence between its reset and the mark"
        );
        assert_eq!(
            loading.join().unwrap(),
            None,
            "a load during a return gets no `front`"
        );
    }

    #[tokio::test]
    async fn a_page_load_with_a_lock_owed_gets_no_front() {
        // A return whose mark was missed still owes its lock: no load may say `front` before it.
        let gate = LockGate::new();
        gate.owe();
        assert!(
            !gate
                .settle_load(|| panic!("a load's front before the owed lock"))
                .await
        );
        let returns = Returns::new();
        returns.gate().owe();
        assert_eq!(returns.loaded(), None);
    }

    #[tokio::test]
    async fn a_page_load_once_settled_hears_front_for_its_event_only() {
        let returns = Returns::new();
        let event = returns.loaded().expect("settled in front at start");
        assert!(returns.settle_load(event, || ()).await);
        // A presence event since: the load's `front` is stale.
        {
            let mut held = returns.held();
            held.0 += 1;
        }
        assert!(
            !returns
                .settle_load(event, || panic!("a stale load's front"))
                .await
        );
    }

    /// [`lock_closed`] with a vault the test reads and locks.
    struct TestVault(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl TestVault {
        fn new() -> Self {
            Self(std::sync::Arc::default())
        }
        fn locked(&self) -> impl Fn() -> bool + use<> {
            let v = std::sync::Arc::clone(&self.0);
            move || v.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn lock_from(&self) -> impl FnOnce() + Send + 'static + use<> {
            let v = std::sync::Arc::clone(&self.0);
            move || v.store(true, std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[tokio::test]
    async fn a_return_waits_for_the_vault_to_read_locked_never_for_what_follows() {
        // The engine's lock reads locked at once, then drains for seconds (shielded passes,
        // in-flight signers, WalletConnect): the return goes on once the vault reads locked.
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let vault = TestVault::new();
        let drained = Arc::new(AtomicBool::new(false));
        let locked_here = Arc::new(AtomicBool::new(false));
        let started = std::time::Instant::now();
        let engine = {
            let (lock, drained) = (vault.lock_from(), Arc::clone(&drained));
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                lock();
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                drained.store(true, Ordering::SeqCst);
            }
        };
        let here = {
            let locked_here = Arc::clone(&locked_here);
            move || locked_here.store(true, Ordering::SeqCst)
        };
        assert!(lock_closed(engine, vault.locked(), here, ENGINE_LOCK_WITHIN).await);
        assert!(!drained.load(Ordering::SeqCst));
        assert!(
            !locked_here.load(Ordering::SeqCst),
            "the engine's lock was enough"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_lock_that_fails_before_the_vault_locks_locks_the_vault_itself() {
        // K3-1: the engine's lock fails (its session closing) and ends with the vault unlocked.
        let vault = TestVault::new();
        let started = std::time::Instant::now();
        assert!(
            lock_closed(
                async {},
                vault.locked(),
                vault.lock_from(),
                ENGINE_LOCK_WITHIN
            )
            .await
        );
        assert!(vault.locked()());
        // At once: it did not wait out the bound.
        assert!(started.elapsed() < ENGINE_LOCK_WITHIN);
    }

    #[tokio::test]
    async fn a_lock_held_up_before_the_vault_locks_locks_the_vault_itself_within_its_bound() {
        // K3-1: the engine's lock waits on something slow (a long engine call) before its gate.
        let vault = TestVault::new();
        let started = std::time::Instant::now();
        let within = std::time::Duration::from_millis(100);
        let engine = std::future::pending::<()>();
        assert!(lock_closed(engine, vault.locked(), vault.lock_from(), within).await);
        assert!(vault.locked()());
        assert!(started.elapsed() >= within);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_vault_that_cannot_lock_reads_as_unlocked() {
        let vault = TestVault::new();
        let within = std::time::Duration::from_millis(10);
        assert!(!lock_closed(async {}, vault.locked(), || {}, within).await);
    }
}
