//! Keeps a phone's screen on while a first scan or a long catch-up runs: a
//! phone that sleeps suspends the app, and the download stops with it. Never
//! past the end of the catch-up, and not for one that stays stalled
//! ([`STALL_GRACE`]). The plugin drops it while the app is away or the phone
//! saves battery.
//!
//! Only on a connection that charges for nothing: nobody was asked whether the
//! whole chain may come over mobile data. And only over a wallet that locks by
//! itself ([`locks_itself`]).
//!
//! Not while the stored blocks are looked through before the sync begins
//! ([`SyncStatus::checking`]): that reads the phone's own files, once after an
//! update, and downloads nothing. It goes on when the phone wakes, or begins
//! again if the app was ended meanwhile.
//!
//! The renderer hears it (`ShellEvent::Awake`): nobody may be there to put a
//! screen that stays on to sleep, so the wallet locks after its Auto-Lock
//! time without a touch meanwhile (settings/autoLock.ts).

use std::time::Duration;

use dw_engine::NetworkSession;
use dw_engine::sync::STALL_AFTER;

use crate::bridge::AppEvent;
use crate::dto::SyncStatus;

/// Blocks left from which a catch-up is long: a week and a half. A shorter
/// one ends before a phone sleeps.
const LONG: u32 = 5_000;

/// How long after the engine calls the sync stalled the screen still stays
/// on: a slow peer is replaced by then, and a phone asleep would not.
pub(crate) const STALL_GRACE: Duration = Duration::from_secs(300);

/// The most blocks a phase of `sync` still has to go; a phase that does not
/// know its place yet counts for none.
fn left(sync: &SyncStatus) -> u32 {
    let of = |current: Option<u32>, target: Option<u32>| Some(target?.saturating_sub(current?));
    sync.phases
        .iter()
        .filter(|p| !p.done)
        .filter_map(|p| of(p.current_height, p.target_height))
        .max()
        .unwrap_or(0)
}

/// Whether the screen is kept on, by the sync's events so far and what allows it.
pub(crate) struct Keeper {
    /// The catch-up under way was long once: so it is to its end, however
    /// little is left.
    long: bool,
    /// It has stalled for longer than [`STALL_GRACE`].
    given_up: bool,
    /// The connection charged for nothing, and the wallet locks by itself, when
    /// that was last asked.
    allowed: bool,
    /// Bumped by every event of a sync that is not stalled.
    progress: u64,
    /// The progress whose stall was answered.
    answered: Option<u64>,
}

impl Keeper {
    pub(crate) const fn new() -> Self {
        Self {
            long: false,
            given_up: false,
            allowed: false,
            progress: 0,
            answered: None,
        }
    }

    pub(crate) fn on(&self) -> bool {
        self.wants() && self.allowed
    }

    /// A long catch-up would have the screen on.
    pub(crate) fn wants(&self) -> bool {
        self.long && !self.given_up
    }

    /// Takes in `event`. A stall is answered, once, with what [`Self::give_up`]
    /// takes after [`STALL_GRACE`]: the engine may say no more until something
    /// comes in.
    pub(crate) fn hear(&mut self, event: &AppEvent) -> Option<u64> {
        let status = match event {
            AppEvent::Sync { status, .. } if status.running && !status.caught_up => status,
            AppEvent::Sync { .. }
            | AppEvent::SpvStateChanged { running: false, .. }
            | AppEvent::SessionClosed { .. } => {
                *self = Self {
                    progress: self.progress + 1,
                    ..Self::new()
                };
                return None;
            }
            _ => return None,
        };
        let quiet = Duration::from_secs(status.seconds_since_progress.unwrap_or(0));
        if quiet < STALL_AFTER {
            self.progress += 1;
            self.given_up = false;
            self.long |= left(status) >= LONG;
            return None;
        }
        self.given_up |= quiet >= STALL_AFTER + STALL_GRACE;
        let first = self.wants() && self.answered != Some(self.progress);
        first.then(|| *self.answered.insert(self.progress))
    }

    /// Nothing came in since the stall that answered `progress`.
    pub(crate) fn give_up(&mut self, progress: u64) {
        self.given_up |= self.progress == progress;
    }

    /// Whether the screen may stay on, by the last look at the connection and
    /// the wallet.
    pub(crate) fn allow(&mut self, allowed: bool) {
        self.allowed = allowed;
    }
}

/// How long to wait before the plugin is asked again after a call that failed.
/// It doubles up to a minute.
const ASK_AGAIN: Duration = Duration::from_secs(1);
const ASK_AGAIN_MOST: Duration = Duration::from_secs(60);

/// What the phone's screen does, by the plugin's own word and not by what it
/// was asked: until it says that the screen may sleep, Auto-Lock goes on
/// counting in front.
pub(crate) struct Screen {
    kept: bool,
    /// The change its last word was about.
    change: u64,
    pause: Duration,
}

impl Screen {
    pub(crate) const fn new() -> Self {
        Self {
            kept: false,
            change: 0,
            pause: ASK_AGAIN,
        }
    }

    pub(crate) fn kept(&self) -> bool {
        self.kept
    }

    /// The plugin's word, in an answer or by itself; whether it is news.
    pub(crate) fn heard(&mut self, on: bool, change: u64) -> bool {
        self.pause = ASK_AGAIN;
        if change < self.change {
            return false;
        }
        self.change = change;
        std::mem::replace(&mut self.kept, on) != on
    }

    /// The plugin did not answer: ask it again after this long.
    pub(crate) fn failed(&mut self) -> Duration {
        let pause = self.pause;
        self.pause = (pause * 2).min(ASK_AGAIN_MOST);
        pause
    }
}

/// Whether an open wallet of `session` locks without a touch while the screen
/// is kept on: not with Auto-Lock at Never. Before there is one, a new
/// recovery phrase would stay lit, or one typed in to restore, on a phone
/// nobody puts to sleep.
pub(crate) fn locks_itself(session: &NetworkSession, auto_lock_secs: Option<u64>) -> bool {
    auto_lock_secs.is_some()
        && session.vault().status().encrypted
        && session.wallet_load_states().is_ok_and(|w| !w.is_empty())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::dto::{DataCheckStatus, SyncPhaseName, SyncPhaseStatus};

    fn sync(current: Option<u32>, target: u32) -> SyncStatus {
        SyncStatus {
            running: true,
            checking: None,
            phases: vec![
                SyncPhaseStatus {
                    phase: SyncPhaseName::Headers,
                    current_height: Some(0),
                    target_height: Some(target),
                    done: true,
                },
                SyncPhaseStatus {
                    phase: SyncPhaseName::Filters,
                    current_height: current,
                    target_height: Some(target),
                    done: false,
                },
            ],
            active_phase: Some(SyncPhaseName::Filters),
            tip_height: Some(target),
            tip_time: None,
            chainlock_height: None,
            connected_peers: 3,
            peer_arrivals: 3,
            caught_up: false,
            seconds_since_progress: Some(1),
            stuck: false,
            scan: None,
        }
    }

    fn event(status: SyncStatus) -> AppEvent {
        AppEvent::Sync {
            network: "mainnet".into(),
            status,
        }
    }

    /// A catch-up of 2,480,000 blocks that last came further `secs` ago.
    pub(crate) fn quiet_for(secs: u64) -> AppEvent {
        event(SyncStatus {
            seconds_since_progress: Some(secs),
            ..sync(Some(100_000), 2_580_000)
        })
    }

    /// Kept on by a catch-up of 2,480,000 blocks.
    fn kept() -> Keeper {
        let mut keeper = on_wifi();
        assert_eq!(keeper.hear(&quiet_for(1)), None);
        assert!(keeper.on());
        keeper
    }

    fn on_wifi() -> Keeper {
        let mut keeper = Keeper::new();
        wifi(&mut keeper);
        keeper
    }

    fn wifi(keeper: &mut Keeper) {
        keeper.allow(true);
    }

    #[test]
    fn a_long_catch_up_keeps_the_screen_on_to_its_end() {
        let near = event(sync(Some(2_579_990), 2_580_000));
        let mut keeper = on_wifi();
        keeper.hear(&near);
        assert!(!keeper.on(), "a new block is no catch-up");
        keeper.hear(&event(sync(None, 2_580_000)));
        assert!(!keeper.on(), "not known yet");

        let mut keeper = kept();
        keeper.hear(&near);
        assert!(keeper.on());
        keeper.hear(&event(SyncStatus {
            caught_up: true,
            ..sync(Some(2_580_000), 2_580_000)
        }));
        assert!(!keeper.on());
    }

    #[test]
    fn a_stall_ends_it_after_its_grace_and_only_progress_brings_it_back() {
        let stall = STALL_AFTER.as_secs();
        let mut keeper = kept();
        let quiet = keeper.hear(&quiet_for(stall)).unwrap();
        assert!(keeper.on());
        // Something came in meanwhile: that stall is over.
        keeper.hear(&quiet_for(0));
        keeper.give_up(quiet);
        assert!(keeper.on());
        // Nothing did.
        let quiet = keeper.hear(&quiet_for(stall)).unwrap();
        keeper.give_up(quiet);
        assert!(!keeper.on());
        assert_eq!(keeper.hear(&quiet_for(stall + 1)), None);
        assert!(!keeper.on(), "still stalled");
        keeper.hear(&quiet_for(0));
        assert!(keeper.on());

        // Peers that come and go without a block do not hold it on, and
        // start no second timer.
        keeper.hear(&quiet_for(stall + 60)).unwrap();
        assert_eq!(keeper.hear(&quiet_for(stall + 61)), None);
        keeper.hear(&quiet_for((STALL_AFTER + STALL_GRACE).as_secs()));
        assert!(!keeper.on());
    }

    #[test]
    fn a_long_catch_up_that_stalls_near_its_end_keeps_the_screen_on_again() {
        let near = |quiet| {
            event(SyncStatus {
                seconds_since_progress: Some(quiet),
                ..sync(Some(2_579_000), 2_580_000)
            })
        };
        let mut keeper = kept();
        let quiet = keeper.hear(&near(STALL_AFTER.as_secs())).unwrap();
        keeper.give_up(quiet);
        assert!(!keeper.on());
        keeper.hear(&near(0));
        assert!(keeper.on());
        // The next catch-up is judged by itself.
        keeper.hear(&event(SyncStatus {
            caught_up: true,
            ..sync(Some(2_580_000), 2_580_000)
        }));
        wifi(&mut keeper);
        keeper.hear(&near(0));
        assert!(!keeper.on());
    }

    #[test]
    fn mobile_data_does_not_keep_the_screen_on() {
        let mut keeper = Keeper::new();
        keeper.hear(&quiet_for(1));
        assert!(keeper.wants() && !keeper.on(), "not known yet");
        keeper.allow(true);
        assert!(keeper.on());
        keeper.allow(false);
        assert!(!keeper.on(), "Wi-Fi is gone");
        keeper.allow(true);
        assert!(keeper.on(), "and back");
        // Wi-Fi goes while the sync is stalled, and no event comes.
        keeper.hear(&quiet_for(STALL_AFTER.as_secs())).unwrap();
        assert!(keeper.on());
        keeper.allow(false);
        assert!(!keeper.on());
        // The sync ended: the next catch-up has a look of its own.
        keeper.allow(true);
        keeper.hear(&AppEvent::SessionClosed {
            network: "mainnet".into(),
        });
        keeper.hear(&quiet_for(1));
        assert!(!keeper.on());
    }

    #[test]
    fn a_screen_the_plugin_did_not_release_counts_as_kept() {
        let mut screen = Screen::new();
        assert!(screen.heard(true, 1) && screen.kept());
        // The release fails, and is asked for again, each time later.
        assert_eq!(screen.failed(), ASK_AGAIN);
        assert_eq!(screen.failed(), ASK_AGAIN * 2);
        assert!(screen.kept());
        assert!(screen.heard(false, 2) && !screen.kept());
        assert_eq!(screen.failed(), ASK_AGAIN);
        assert!(!screen.kept(), "one that was never confirmed is off");
        let longest = (0..12).map(|_| screen.failed()).max();
        assert_eq!(longest, Some(ASK_AGAIN_MOST));
    }

    #[test]
    fn battery_saver_ends_it_by_itself_and_a_late_answer_changes_nothing() {
        let mut screen = Screen::new();
        screen.heard(true, 1);
        assert!(screen.heard(false, 2), "Battery Saver");
        assert!(!screen.heard(true, 1) && !screen.kept(), "late");
        assert!(screen.heard(true, 3) && screen.kept());
        assert!(!screen.heard(true, 3), "no news");
    }

    /// A choice: the look reads the phone's own files, once, and a sleep only
    /// delays it.
    #[test]
    fn looking_through_the_stored_blocks_does_not_keep_the_screen_on() {
        let look = event(SyncStatus {
            running: false,
            checking: Some(DataCheckStatus { percent: Some(40) }),
            ..sync(Some(100_000), 2_580_000)
        });
        let mut keeper = Keeper::new();
        keeper.hear(&look);
        assert!(!keeper.wants());
        keeper.hear(&quiet_for(1));
        wifi(&mut keeper);
        assert!(keeper.on(), "the catch-up after it does");
        keeper.hear(&look);
        assert!(!keeper.on());
    }

    #[test]
    fn it_goes_when_the_sync_ends() {
        for end in [
            event(SyncStatus {
                running: false,
                ..sync(Some(100_000), 2_580_000)
            }),
            AppEvent::SpvStateChanged {
                network: "mainnet".into(),
                running: false,
            },
            AppEvent::SessionClosed {
                network: "mainnet".into(),
            },
        ] {
            let mut keeper = kept();
            keeper.hear(&AppEvent::Rates);
            assert!(keeper.on());
            keeper.hear(&end);
            assert!(!keeper.on());
        }
    }
}
