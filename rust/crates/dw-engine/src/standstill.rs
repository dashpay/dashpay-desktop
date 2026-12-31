//! How long the wallet's own part of the sync has not moved, while nothing keeps
//! it from moving: neither a new block's header nor its filter header or filter is
//! progress of it. While the block headers are still to come, how long they have not.

use std::time::{Duration, Instant, SystemTime};

/// The sync counts as stuck after this long.
pub(crate) const STUCK_AFTER: Duration = Duration::from_secs(10 * 60);
/// While older filter headers are still to come.
pub(crate) const STUCK_AFTER_OLDER: Duration = Duration::from_secs(60 * 60);
/// Nothing looked for this long: the app did not run, or the computer slept.
const GAP: Duration = Duration::from_secs(10);
/// After this long the connections from before may be gone, though still listed.
const STALE_AFTER: Duration = Duration::from_secs(30);

/// So many block headers ahead are no new blocks but a download, which moves:
/// dash-spv asks for the filters by the 1,000, so with fewer to come there is
/// only one range of them.
const DOWNLOAD: u32 = 1_000;

/// How far dash-spv reports the wallet's own part of the sync.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Heights {
    pub headers: Option<u32>,
    pub filter_headers: Option<u32>,
    pub stored_filters: Option<u32>,
    pub filters: Option<u32>,
}

/// A height that is a move only until it has reached the block headers: then it
/// follows each new block, whether or not the rest stands still.
#[derive(Debug, Default)]
struct Follower {
    height: Option<u32>,
    follows: bool,
}

impl Follower {
    /// Whether the height reported now is a move.
    fn report(&mut self, headers: Option<u32>, new: Option<u32>) -> bool {
        let Some(new) = new else {
            return false;
        };
        let old = self.height.replace(new);
        let far = (headers.zip(old))
            .is_some_and(|(headers, old)| headers.saturating_sub(old) >= DOWNLOAD);
        let back = old.is_some_and(|old| new < old);
        self.follows &= !far && !back;
        let moved = old != Some(new) && !self.follows;
        self.follows |= headers.is_some_and(|headers| new >= headers);
        moved
    }
}

/// A time on both clocks: some systems' monotonic one stands still in a sleep.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Now {
    pub steady: Instant,
    pub wall: SystemTime,
}

impl Now {
    pub(crate) fn read() -> Self {
        Self {
            steady: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    fn since(&self, before: Self) -> Duration {
        let steady = self.steady.saturating_duration_since(before.steady);
        let wall = self.wall.duration_since(before.wall).unwrap_or_default();
        steady.max(wall)
    }
}

/// What the sync waits for while all it needs is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaitsFor {
    /// The block headers, without which the rest can't go on.
    Headers,
    /// The filter headers or the filters.
    Filters,
}

#[derive(Debug, Default)]
pub(crate) struct Standstill {
    still: Duration,
    /// The same for the block headers. Not kept once no peer was there for
    /// [`STALE_AFTER`].
    headers_still: Duration,
    /// How long no peer has been there.
    alone: Duration,
    looked: Option<Now>,
    /// The last look with the app on screen.
    seen: Option<Now>,
    /// Kept while dash-spv is started again, which reports them anew.
    filters: Option<u32>,
    filter_headers: Follower,
    stored_filters: Follower,
    /// A phone's app that is not on screen: what it is still allowed to do there
    /// says nothing.
    hidden: bool,
    /// No report of the block headers came since the app was away for long, or
    /// since there was no peer: the peers known can be those from before.
    unheard: bool,
    /// Filter headers below the first stored one are missing: until the next move,
    /// for a new start of dash-spv does not know of them at first.
    older: bool,
}

impl Standstill {
    /// It moved, or had nothing left to do.
    pub(crate) fn restart(&mut self) {
        self.restart_headers();
        self.still = Duration::ZERO;
        self.older = false;
    }

    /// Block headers came.
    pub(crate) fn restart_headers(&mut self) {
        self.headers_still = Duration::ZERO;
    }

    /// Filter headers below the first stored one are missing. What was counted
    /// before stays.
    pub(crate) fn older_are_missing(&mut self) {
        self.older = true;
    }

    /// A phone's app left the screen, or is back on it.
    pub(crate) fn on_screen(&mut self, visible: bool) {
        self.hidden = !visible;
    }

    /// The chain data goes: what is known of it with it.
    pub(crate) fn chain_reset(&mut self) {
        let hidden = self.hidden;
        *self = Self {
            hidden,
            ..Self::default()
        };
    }

    /// dash-spv reports `heights`; one it has not yet says nothing.
    pub(crate) fn report(&mut self, heights: Heights) {
        let headers = heights.headers;
        let filters = heights
            .filters
            .is_some_and(|new| self.filters.replace(new) != Some(new));
        let filter_headers = self.filter_headers.report(headers, heights.filter_headers);
        let stored_filters = self.stored_filters.report(headers, heights.stored_filters);
        if filters || filter_headers || stored_filters {
            self.restart();
        }
    }

    /// dash-spv starts anew and has reported nothing yet.
    pub(crate) fn started(&mut self) {
        self.restart_headers();
        self.unheard = true;
    }

    /// dash-spv reports the block headers, all there, otherwise than before: a peer
    /// is there now.
    pub(crate) fn heard_of_headers(&mut self) {
        self.unheard = false;
    }

    /// A peer is there.
    pub(crate) fn has_peer(&mut self) {
        self.alone = Duration::ZERO;
    }

    /// Looks at the time, with `waits_for`: `None` unless all it needs is there, and
    /// `peers`: whether any is known. Time without that, and a gap, do not count.
    pub(crate) fn look(&mut self, now: Now, waits_for: Option<WaitsFor>, peers: bool) {
        let passed = now.since(self.looked.replace(now).unwrap_or(now));
        let mut away = Duration::ZERO;
        if !self.hidden {
            away = now.since(self.seen.replace(now).unwrap_or(now));
        }
        self.unheard |= away >= STALE_AFTER || !peers;
        if peers {
            self.has_peer();
        } else {
            self.alone += passed;
        }
        let others = peers && waits_for != Some(WaitsFor::Headers);
        if away >= STALE_AFTER || self.alone >= STALE_AFTER || others {
            self.restart_headers();
        }
        if self.hidden || passed >= GAP {
            return;
        }
        match waits_for {
            Some(WaitsFor::Headers) => self.headers_still += passed,
            Some(WaitsFor::Filters) if !self.unheard => self.still += passed,
            _ => {}
        }
    }

    pub(crate) fn headers_are_stuck(&self) -> bool {
        self.headers_still >= STUCK_AFTER
    }

    pub(crate) fn is_stuck(&self) -> bool {
        let after = match self.older {
            true => STUCK_AFTER_OLDER,
            false => STUCK_AFTER,
        };
        !self.unheard && self.still >= after
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Heights = at(300, 289);
    const FILTERS: Option<WaitsFor> = Some(WaitsFor::Filters);

    const fn at(filter_headers: u32, filters: u32) -> Heights {
        Heights {
            headers: Some(305),
            stored_filters: Some(filters),
            filter_headers: Some(filter_headers),
            filters: Some(filters),
        }
    }

    struct Sync {
        clock: Standstill,
        now: Now,
    }

    impl Sync {
        fn started() -> Self {
            let mut new = Self {
                clock: Standstill::default(),
                now: Now::read(),
            };
            new.clock.report(AT);
            new.clock.look(new.now, FILTERS, true);
            new
        }

        fn passes(&mut self, steady: u64, wall: u64) {
            self.now.steady += Duration::from_secs(steady);
            self.now.wall += Duration::from_secs(wall);
        }

        /// Looks every second for `secs`; the seconds after which it was stuck.
        fn stands(&mut self, secs: u64, could: bool, peers: bool) -> Option<u64> {
            let waits_for = FILTERS.filter(|_| could);
            let mut stuck = None;
            for second in 1..=secs {
                self.passes(1, 1);
                let was = self.clock.is_stuck();
                self.clock.look(self.now, waits_for, peers);
                if !was && self.clock.is_stuck() {
                    stuck = Some(second);
                }
            }
            stuck
        }

        /// A visit of `secs` to a phone's app that was off screen for an hour.
        fn visit(&mut self, secs: u64) -> Option<u64> {
            self.clock.on_screen(false);
            self.stands(1_800, true, true);
            self.passes(1_800, 1_800);
            self.clock.on_screen(true);
            assert_eq!(self.stands(30, true, true), None, "nothing new heard");
            self.clock.heard_of_headers();
            self.stands(secs, true, true)
        }
    }

    #[test]
    fn it_is_stuck_after_ten_minutes_and_not_before() {
        let mut s = Sync::started();
        assert_eq!(s.stands(599, true, true), None);
        assert!(!s.clock.is_stuck());
        assert_eq!(s.stands(1, true, true), Some(1));
        assert!(s.clock.is_stuck());
    }

    #[test]
    fn any_move_starts_it_over() {
        for moved in [at(301, 289), at(300, 290), at(300, 200)] {
            let mut s = Sync::started();
            s.stands(700, true, true);
            s.clock.report(moved);
            assert!(!s.clock.is_stuck(), "{moved:?}");
            assert_eq!(s.stands(1_000, true, true), Some(600));
        }
    }

    /// `headers`, `filter_headers` and `stored_filters`; the filters stay at 289.
    fn all(headers: u32, filter_headers: u32, stored_filters: u32) -> Heights {
        Heights {
            headers: Some(headers),
            filter_headers: Some(filter_headers),
            stored_filters: Some(stored_filters),
            filters: Some(289),
        }
    }

    #[test]
    fn what_only_follows_new_blocks_is_no_move() {
        for stored in [true, false] {
            let at = |tip| match stored {
                true => all(tip, tip, tip),
                false => all(tip, tip, 289),
            };
            let blocks = |s: &mut Sync| {
                (305..=310).find_map(|tip| {
                    s.clock.report(at(tip));
                    s.stands(150, true, true).map(|after| (tip, after))
                })
            };
            let mut s = Sync::started();
            s.stands(500, true, true);
            assert_eq!(blocks(&mut s), Some((308, 150)), "{stored}");
            s.clock.started();
            s.clock.heard_of_headers();
            s.clock.report(at(311));
            assert!(s.clock.is_stuck(), "a new start changes nothing: {stored}");
            s.clock.report(all(311, 303, 289));
            assert!(!s.clock.is_stuck(), "a replaced block: {stored}");
            assert_eq!(blocks(&mut s), Some((308, 150)), "{stored}");
        }
    }

    /// Both had reached the headers before; then so many came that it is a download.
    #[test]
    fn a_download_after_a_long_absence_is_a_move_again() {
        let mut s = Sync::started();
        s.clock.report(all(305, 305, 305));
        for filter_headers in (305..60_000).step_by(2_000) {
            s.clock.report(all(60_000, filter_headers + 2_000, 305));
            assert_eq!(s.stands(590, true, true), None, "{filter_headers}");
        }
        for stored in (305..60_000).step_by(1_000) {
            s.clock.report(all(60_000, 60_000, stored + 1_000));
            assert_eq!(s.stands(590, true, true), None, "{stored}");
        }
    }

    /// The headers come by the 2,000, and the rest reaches them each time.
    #[test]
    fn a_first_download_moves_with_each_of_its_steps() {
        let mut s = Sync::started();
        s.clock.report(all(4_000, 4_000, 4_000));
        for headers in (6_000..40_000).step_by(2_000) {
            s.clock
                .report(all(headers, headers - 2_000, headers - 2_000));
            s.clock.report(all(headers, headers, headers - 2_000));
            assert_eq!(s.stands(590, true, true), None, "{headers}");
            s.clock.report(all(headers, headers, headers));
            assert_eq!(s.stands(590, true, true), None, "{headers}");
        }
    }

    /// Its last part is shorter than the ones before, and both had just reached the
    /// headers.
    #[test]
    fn the_last_part_of_a_first_download_is_a_move() {
        let mut s = Sync::started();
        s.clock.report(all(4_000, 4_000, 4_000));
        s.clock.report(all(5_999, 4_000, 4_000));
        for (filter_headers, stored) in [(4_000, 4_000), (5_999, 4_000), (5_999, 5_000)] {
            s.clock.report(all(5_999, filter_headers, stored));
            assert_eq!(s.stands(590, true, true), None, "{stored}");
        }
        s.clock.report(all(5_999, 5_999, 5_999));
        assert_eq!(s.stands(590, true, true), None);
    }

    #[test]
    fn filters_that_come_slowly_while_blocks_do_are_never_stuck() {
        let mut s = Sync::started();
        for step in 0..30 {
            let headers = Some(305 + step * 4);
            s.clock.report(Heights {
                headers,
                ..at(305 + step * 4, 289 + step)
            });
            assert_eq!(s.stands(590, true, true), None, "{step}");
        }
    }

    #[test]
    fn the_time_without_what_it_needs_does_not_count() {
        let mut s = Sync::started();
        s.stands(200, true, true);
        assert_eq!(s.stands(5_000, false, true), None);
        assert_eq!(s.stands(1_000, true, true), Some(400));
    }

    #[test]
    fn short_visits_to_a_phones_app_add_up() {
        let mut s = Sync::started();
        for _ in 0..4 {
            assert_eq!(s.visit(120), None);
        }
        assert_eq!(s.visit(119), None);
        assert_eq!(s.visit(120), Some(1));
    }

    #[test]
    fn one_filter_in_any_visit_starts_it_over() {
        let mut s = Sync::started();
        for _ in 0..4 {
            s.visit(140);
        }
        s.clock.report(at(300, 290));
        assert_eq!(s.visit(299), None);
        assert_eq!(s.visit(299), None);
        assert_eq!(s.visit(299), Some(2));
    }

    #[test]
    fn a_short_time_away_goes_on_at_once_and_a_longer_one_after_new_headers() {
        for hidden in [true, false] {
            for (away, at_once) in [(20, true), (29, true), (30, false), (90, false)] {
                let mut s = Sync::started();
                s.stands(500, true, true);
                if hidden {
                    s.clock.on_screen(false);
                    s.stands(away - 1, true, true);
                    s.clock.on_screen(true);
                    s.passes(1, 1);
                } else {
                    s.passes(away, away);
                }
                s.clock.look(s.now, FILTERS, true);
                let counted = s.stands(105, true, true).is_some();
                assert_eq!(counted, at_once, "{away} s, hidden: {hidden}");
                s.clock.heard_of_headers();
                assert!(s.stands(105, true, true).is_some() != at_once);
            }
        }
    }

    /// Asleep, or not run: a computer's monotonic clock can stand still meanwhile.
    #[test]
    fn a_gap_does_not_count_and_the_count_goes_on_after_it() {
        for (steady, wall) in [(3_600, 3_600), (0, 3_600), (3_600, 0)] {
            let mut s = Sync::started();
            s.stands(599, true, true);
            s.passes(steady, wall);
            s.clock.look(s.now, FILTERS, true);
            assert_eq!(
                s.stands(900, true, true),
                None,
                "the peers from before: {steady}, {wall}"
            );
            s.clock.heard_of_headers();
            assert_eq!(s.stands(5, true, true), Some(1), "{steady}, {wall}");
        }
    }

    #[test]
    fn peers_that_come_back_count_once_they_were_heard() {
        let mut s = Sync::started();
        s.stands(599, true, true);
        s.stands(100, false, false);
        assert_eq!(s.stands(100, true, true), None);
        s.clock.heard_of_headers();
        assert_eq!(s.stands(5, true, true), Some(1));
    }

    #[test]
    fn a_chain_reset_ends_it_and_off_the_screen_it_stays() {
        let mut s = Sync::started();
        s.stands(600, true, true);
        s.clock.on_screen(false);
        s.clock.chain_reset();
        assert!(!s.clock.is_stuck());
        s.clock.heard_of_headers();
        assert_eq!(s.stands(5_000, true, true), None);
    }
}
