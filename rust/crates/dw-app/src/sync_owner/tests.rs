use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

use super::*;
use crate::error::AppCode;

/// A session whose sync does what the test says, and keeps what was asked.
struct Fake {
    seen: Mutex<Option<Seen>>,
    calls: Mutex<Vec<&'static str>>,
    /// Starts that fail, and starts that end at once by themselves.
    refused: AtomicU32,
    dies: AtomicU32,
    /// Resets that fail.
    kept: AtomicU32,
    /// A stop waits until this has a permit.
    stops: tokio::sync::Semaphore,
    /// Starts that panic.
    panics: AtomicU32,
    /// Payments let in between a look and the hold after it.
    late: AtomicU32,
    /// What a payment is told ([`Chain::held`]).
    held: std::sync::atomic::AtomicBool,
    /// The same as the last start began.
    held_at_start: std::sync::atomic::AtomicBool,
}

impl Fake {
    fn see(&self, change: impl FnOnce(&mut Seen)) {
        change(lock(&self.seen).as_mut().expect("open"));
    }

    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *lock(&self.calls))
    }

    fn on(&self) -> bool {
        lock(&self.seen).as_ref().is_some_and(|s| s.on)
    }
}

fn err() -> AppError {
    AppError::app(AppCode::NetworkBusy, "a test")
}

fn spend(of: &AtomicU32) -> bool {
    of.try_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok()
}

impl Chain for Fake {
    fn see(&self) -> Option<Seen> {
        lock(&self.seen).clone()
    }

    fn start(&self) -> Doing<'_> {
        Box::pin(async {
            self.held_at_start.store(self.held.load(SeqCst), SeqCst);
            lock(&self.calls).push("start");
            tokio::task::yield_now().await;
            assert!(!spend(&self.panics), "a start that panics");
            if spend(&self.refused) {
                return Err(err());
            }
            let on = !spend(&self.dies);
            Fake::see(self, |s| s.on = on);
            Ok(())
        })
    }

    fn stop(&self) -> Doing<'_> {
        Box::pin(async {
            lock(&self.calls).push("stop");
            let _go = self.stops.acquire().await;
            Fake::see(self, |s| s.on = false);
            Ok(())
        })
    }

    fn hold(&self) -> Holding<'_> {
        Box::pin(async {
            if spend(&self.late) {
                Fake::see(self, |s| s.busy = true);
            }
            if lock(&self.seen).as_ref().is_some_and(|s| s.busy) {
                return Ok(false);
            }
            self.stop().await.map(|()| true)
        })
    }

    fn held(&self, on: bool) {
        self.held.store(on, SeqCst);
    }

    fn reset(&self) -> Doing<'_> {
        Box::pin(async {
            lock(&self.calls).push("reset");
            tokio::task::yield_now().await;
            if self.on() || spend(&self.kept) {
                Err(err())
            } else {
                Ok(())
            }
        })
    }
}

struct Rig {
    owner: Arc<SyncOwner>,
    slot: Arc<Mutex<Option<Arc<dyn Chain>>>>,
    shown: Arc<Mutex<Vec<Shown>>>,
    dir: tempfile::TempDir,
}

const NET: &str = "testnet";

fn fake(network: &str, wallets: &[&str]) -> Arc<Fake> {
    Arc::new(Fake {
        seen: Mutex::new(Some(Seen {
            network: network.into(),
            on: false,
            busy: false,
            wallets: Some(ids(wallets)),
            scanned: false,
            left: None,
        })),
        calls: Mutex::default(),
        refused: AtomicU32::new(0),
        dies: AtomicU32::new(0),
        kept: AtomicU32::new(0),
        stops: tokio::sync::Semaphore::new(1),
        panics: AtomicU32::new(0),
        late: AtomicU32::new(0),
        held: Default::default(),
        held_at_start: Default::default(),
    })
}

fn ids(wallets: &[&str]) -> Vec<String> {
    wallets.iter().map(|w| (*w).to_owned()).collect()
}

impl Rig {
    fn on(phone: bool, dir: tempfile::TempDir) -> Self {
        let slot = Arc::new(Mutex::new(None::<Arc<dyn Chain>>));
        let shown = Arc::new(Mutex::new(Vec::new()));
        let (from, to) = (Arc::clone(&slot), Arc::clone(&shown));
        let owner = SyncOwner::new(
            phone,
            dir.path().to_owned(),
            Box::new(move || lock(&from).clone()),
            Box::new(move |s| lock(&to).push(s.clone())),
        );
        tokio::spawn(Arc::clone(&owner).work());
        Self {
            owner,
            slot,
            shown,
            dir,
        }
    }

    fn phone() -> Self {
        Self::on(true, tempfile::tempdir().unwrap())
    }

    /// `chain` is in the session's slot from here on.
    fn open(&self, chain: &Arc<Fake>) {
        *lock(&self.slot) = Some(Arc::clone(chain) as Arc<dyn Chain>);
        self.owner.session_changed();
    }

    fn charged(&self) {
        self.owner.looked(false, true);
    }

    async fn rest(&self) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// A phone with one wallet, its sync asked for and its session open.
async fn syncing(free: bool) -> (Rig, Arc<Fake>) {
    let rig = Rig::phone();
    rig.owner.looked(free, true);
    rig.owner.ask(NET);
    let chain = fake(NET, &["a"]);
    rig.open(&chain);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    (rig, chain)
}

#[tokio::test(start_paused = true)]
async fn a_start_asked_for_before_the_session_is_in_its_slot_is_made_then() {
    let rig = Rig::phone();
    rig.owner.ask(NET);
    rig.rest().await;
    let chain = fake(NET, &["a"]);
    assert!(chain.calls().is_empty());
    rig.open(&chain);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
}

#[tokio::test(start_paused = true)]
async fn a_network_nobody_asked_to_sync_stays_off() {
    let rig = Rig::phone();
    let chain = fake(NET, &["a"]);
    rig.owner.looked(true, true);
    rig.open(&chain);
    rig.rest().await;
    assert!(chain.calls().is_empty());
    // Asked for on another network: the session is still the one it leaves.
    rig.owner.ask("mainnet");
    rig.rest().await;
    assert!(chain.calls().is_empty());
    let next = fake("mainnet", &["b"]);
    rig.open(&next);
    rig.rest().await;
    assert_eq!((next.calls(), chain.calls()), (vec!["start"], vec![]));
}

#[tokio::test(start_paused = true)]
async fn the_last_answer_counts_in_whichever_order_they_come() {
    use Choice::{Now, Wait};
    for answers in [[Wait, Now], [Now, Wait]] {
        for apart in [false, true] {
            let (rig, chain) = syncing(false).await;
            for choice in answers {
                rig.owner.answer(NET, choice, None).unwrap();
                if apart {
                    rig.rest().await;
                }
            }
            rig.rest().await;
            let runs = answers[1] == Now;
            assert_eq!(chain.on(), runs, "{answers:?} {apart}");
            assert_eq!(rig.owner.shown().waits, !runs);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_during_a_stop_that_hangs_shows_at_once_and_holds_after_it() {
    let (rig, chain) = syncing(false).await;
    let hang = chain.stops.acquire().await.unwrap();
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(rig.owner.shown().waits, "it is about to be off");
    let number = rig.owner.answer(NET, Choice::Now, None).unwrap();
    rig.rest().await;
    assert!(chain.calls().is_empty(), "one at a time");
    drop(hang);
    rig.owner.settled(number).await.unwrap();
    assert_eq!(chain.calls(), ["start"]);
    assert!(chain.on() && !rig.owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn wifi_that_goes_during_the_download_pauses_it_and_brings_it_back() {
    let (rig, chain) = syncing(true).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    // A run of its own, so that the answer is older than the download.
    rig.owner.reset(None).await.unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop", "reset", "start"]);
    for _ in 0..2 {
        rig.owner.looked(false, false);
        rig.rest().await;
        assert!(chain.calls().is_empty(), "for a moment only");
    }
    rig.owner.looked(false, false);
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    let shown = rig.owner.shown();
    assert!(shown.waits && shown.paused);
    rig.owner.looked(true, false);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    assert!(!rig.owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn a_stop_waits_for_what_is_on_its_way() {
    let (rig, chain) = syncing(false).await;
    Fake::see(&chain, |s| s.busy = true);
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert!(chain.calls().is_empty());
    assert!(rig.owner.shown().waits_later && !rig.owner.shown().waits);
    Fake::see(&chain, |s| s.busy = false);
    tokio::time::sleep(BUSY_LOOK).await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(rig.owner.shown().waits && !rig.owner.shown().waits_later);
}

/// The look finds nothing on its way, and a payment begins before the sync is
/// stopped: it runs on, Home says that it waits later, and stops after it.
#[tokio::test(start_paused = true)]
async fn a_payment_let_in_right_before_the_stop_is_waited_for() {
    let (rig, chain) = syncing(false).await;
    chain.late.store(1, SeqCst);
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert!(chain.calls().is_empty() && chain.on());
    assert!(rig.owner.shown().waits_later && !rig.owner.shown().waits);
    assert!(chain.held.load(SeqCst), "no other payment begins");
    Fake::see(&chain, |s| s.busy = false);
    tokio::time::sleep(BUSY_LOOK).await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(rig.owner.shown().waits && chain.held.load(SeqCst));
}

/// A payment is refused for the connection's cost only as long as the sync
/// waits for that, or is about to.
#[tokio::test(start_paused = true)]
async fn payments_begin_again_once_the_sync_no_longer_waits() {
    let (rig, chain) = syncing(false).await;
    assert!(!chain.held.load(SeqCst));
    Fake::see(&chain, |s| s.busy = true);
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert!(chain.held.load(SeqCst));
    rig.owner.answer(NET, Choice::Now, None).unwrap();
    rig.rest().await;
    assert!(chain.on() && !chain.held.load(SeqCst), "taken back");
    assert!(chain.calls().is_empty());
    Fake::see(&chain, |s| s.busy = false);
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(chain.held.load(SeqCst));
    rig.owner.looked(true, true);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    assert!(
        chain.held_at_start.load(SeqCst),
        "never told of a sync that stopped"
    );
    assert!(!chain.held.load(SeqCst));
    rig.owner.stop();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(!chain.held.load(SeqCst), "the user's own stop is no wait");
}

/// The engine tries a start that failed again until it is told to stop, though
/// the sync reads as off.
#[tokio::test(start_paused = true)]
async fn a_stop_after_a_failed_start_reaches_the_engine_once() {
    let rig = Rig::phone();
    let chain = fake(NET, &["a"]);
    chain.refused.store(1, SeqCst);
    rig.open(&chain);
    rig.owner.ask(NET);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    assert!(!chain.on());
    let number = rig.owner.stop();
    rig.owner.settled(number).await.unwrap();
    assert_eq!(chain.calls(), ["stop"]);
    rig.owner.wake();
    tokio::time::sleep(RETRY_MOST).await;
    assert!(chain.calls().is_empty(), "told once");
    rig.owner.ask(NET);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
}

#[tokio::test(start_paused = true)]
async fn a_reset_during_a_wait_leaves_it_waiting() {
    let (rig, chain) = syncing(false).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    rig.owner.reset(None).await.unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["reset"]);
    assert!(rig.owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn a_page_that_dies_in_a_reset_leaves_the_sync_running() {
    let (rig, chain) = syncing(true).await;
    let hang = chain.stops.acquire().await.unwrap();
    let owner = Arc::clone(&rig.owner);
    let page = tokio::spawn(async move { owner.reset(None).await });
    rig.rest().await;
    page.abort();
    let _ = page.await;
    drop(hang);
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop", "start"]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_import_takes_its_answer_back_unless_a_newer_one_came() {
    let (rig, chain) = syncing(false).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    let import = |choice| rig.owner.answer(NET, choice, Some(ids(&["a"]))).unwrap();
    let now = import(Choice::Now);
    rig.rest().await;
    assert!(chain.on());
    rig.owner.import_ended(NET, now, true).unwrap();
    rig.rest().await;
    assert!(!chain.on(), "the wallet before it still waits");
    let old = import(Choice::Now);
    rig.owner.answer(NET, Choice::Now, None).unwrap();
    rig.owner.import_ended(NET, old, true).unwrap();
    rig.rest().await;
    assert!(chain.on());
}

#[tokio::test(start_paused = true)]
async fn an_answer_ends_only_with_the_import_and_the_scan_it_was_given_for() {
    let (rig, chain) = syncing(true).await;
    // The wallet before it is caught up.
    Fake::see(&chain, |s| s.scanned = true);
    let number = (rig.owner.answer(NET, Choice::Wait, Some(ids(&["a"])))).unwrap();
    let kept = || rig.owner.answers.read(NET).is_some();
    rig.rest().await;
    assert!(kept());
    Fake::see(&chain, |s| {
        s.wallets = Some(ids(&["a", "b"]));
        s.scanned = false;
    });
    rig.owner.import_ended(NET, number, false).unwrap();
    rig.rest().await;
    assert!(kept());
    Fake::see(&chain, |s| s.scanned = true);
    rig.owner.wake();
    rig.rest().await;
    assert!(!kept());
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_cannot_be_stored_changes_nothing() {
    let (rig, chain) = syncing(false).await;
    let Rig { owner, dir, .. } = rig;
    drop(dir);
    assert!(owner.answer(NET, Choice::Wait, None).is_err());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(chain.on() && chain.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn download_now_works_on_a_phone_whose_storage_is_full() {
    let (rig, chain) = syncing(false).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert!(!chain.on());
    let Rig { owner, dir, .. } = rig;
    drop(dir);
    owner.answer(NET, Choice::Now, None).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(chain.on() && !owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn an_answer_is_meant_until_the_sync_has_followed_it_once() {
    let (rig, chain) = syncing(true).await;
    // The phone left Wi-Fi since the last look, which the owner still goes by.
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    assert!(chain.calls().is_empty());
    rig.owner.looked(false, false);
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"], "at the first look after it");
    rig.owner.looked(true, false);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    // A look found it free since: from here on it takes three.
    rig.owner.looked(false, false);
    rig.rest().await;
    assert!(chain.calls().is_empty() && chain.on());
}

#[tokio::test(start_paused = true)]
async fn an_open_that_waits_for_its_start_waits_for_the_session_in_its_slot() {
    let rig = Rig::phone();
    rig.owner.looked(true, true);
    rig.owner.ask(NET);
    rig.rest().await;
    let chain = fake(NET, &["a"]);
    rig.open(&chain);
    rig.owner.settled_soon().await;
    assert_eq!(chain.calls(), ["start"]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_holds_after_a_restart() {
    let (rig, _) = syncing(false).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    let again = Rig::on(true, rig.dir);
    again.owner.ask(NET);
    let chain = fake(NET, &["a"]);
    again.open(&chain);
    again.rest().await;
    assert!(
        chain.calls().is_empty(),
        "nobody has looked at the connection"
    );
    assert!(again.owner.asks_connection());
    let shown = again.owner.shown();
    assert!(shown.waits && !shown.paused);
    again.owner.looked(true, true);
    again.rest().await;
    assert_eq!(chain.calls(), ["start"]);
}

#[tokio::test(start_paused = true)]
async fn a_start_that_fails_is_tried_again_by_a_phone_with_a_growing_pause() {
    let rig = Rig::phone();
    rig.owner.looked(true, true);
    let chain = fake(NET, &["a"]);
    chain.refused.store(2, SeqCst);
    chain.dies.store(1, SeqCst);
    rig.open(&chain);
    let number = rig.owner.ask(NET);
    assert!(rig.owner.settled(number).await.is_err());
    assert_eq!(chain.calls(), ["start"]);
    tokio::time::sleep(RETRY + Duration::from_millis(1)).await;
    assert_eq!(chain.calls(), ["start"], "refused again");
    tokio::time::sleep(RETRY).await;
    assert!(chain.calls().is_empty(), "the pause doubled");
    tokio::time::sleep(RETRY + Duration::from_millis(1)).await;
    assert_eq!(chain.calls(), ["start"], "taken, and ended by itself");
    // Asked for by the user: at once.
    rig.owner.ask(NET);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    assert!(chain.on());
}

#[tokio::test(start_paused = true)]
async fn a_panic_leaves_nobody_without_a_worker() {
    let rig = Rig::phone();
    rig.owner.looked(true, true);
    rig.owner.ask(NET);
    let chain = fake(NET, &["a"]);
    chain.panics.store(1, SeqCst);
    rig.open(&chain);
    rig.rest().await;
    assert!(!chain.on());
    tokio::time::sleep(RETRY * 2).await;
    assert!(chain.on());
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.charged();
    rig.rest().await;
    assert!(!chain.on() && rig.owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn a_computer_starts_it_once_for_each_time_it_was_asked_and_never_waits() {
    let rig = Rig::on(false, tempfile::tempdir().unwrap());
    let chain = fake(NET, &[]);
    rig.open(&chain);
    rig.owner.ask(NET);
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"], "without a wallet too");
    rig.charged();
    rig.owner.looked(false, false);
    Fake::see(&chain, |s| s.on = false);
    rig.owner.wake();
    tokio::time::sleep(RETRY_MOST).await;
    assert!(chain.calls().is_empty(), "it ended by itself and stays off");
    assert!(!rig.owner.shown().waits && !rig.owner.asks_connection());
    rig.owner.reset(None).await.unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["reset", "start"]);
    let number = rig.owner.stop();
    rig.owner.settled(number).await.unwrap();
    assert_eq!(chain.calls(), ["stop"]);
}

#[tokio::test(start_paused = true)]
async fn a_switch_during_a_stop_that_hangs_leaves_the_new_network_running() {
    let (rig, old) = syncing(false).await;
    let hang = old.stops.acquire().await.unwrap();
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    let new = fake("mainnet", &["b"]);
    rig.owner.ask("mainnet");
    rig.open(&new);
    drop(hang);
    rig.rest().await;
    assert_eq!(new.calls(), ["start"], "its wallet was never asked about");
    assert!(!rig.owner.shown().waits);
    // Back again: the answer is still there.
    *lock(&old.seen) = None;
    let back = fake(NET, &["a"]);
    rig.owner.ask(NET);
    rig.open(&back);
    rig.rest().await;
    assert!(back.calls().is_empty() && rig.owner.shown().waits);
}

#[tokio::test(start_paused = true)]
async fn a_closed_session_is_left_alone() {
    let (rig, chain) = syncing(true).await;
    *lock(&chain.seen) = None;
    rig.owner.wake();
    rig.rest().await;
    assert!(chain.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn what_is_shown_is_sent_only_when_it_changes_and_the_newest_has_the_highest_number() {
    let (rig, _chain) = syncing(false).await;
    rig.owner.answer(NET, Choice::Wait, None).unwrap();
    rig.rest().await;
    rig.owner.wake();
    rig.rest().await;
    rig.owner.answer(NET, Choice::Now, None).unwrap();
    rig.rest().await;
    let shown = lock(&rig.shown).clone();
    assert!(shown.is_sorted_by_key(|s| s.number));
    let waits: Vec<bool> = shown.iter().map(|s| s.waits).collect();
    assert_eq!(waits, [false, true, false]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_given_for_a_reset_counts_from_the_reset_on() {
    let (rig, chain) = syncing(false).await;
    // Nearly caught up: little is left of the download before it.
    Fake::see(&chain, |s| s.left = Some(1));
    let kept = || rig.owner.answers.read(NET);
    rig.owner.reset(Some(Choice::Wait)).await.unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop", "reset"], "and no start");
    assert!(rig.owner.shown().waits);
    assert_eq!(kept(), Some(Answer::settled(Choice::Wait, None)));
}

/// A rescan needs the sync on: "wait" stops it only once that has begun.
#[tokio::test(start_paused = true)]
async fn what_waits_for_wifi_begins_before_the_sync_stops() {
    let (rig, chain) = syncing(false).await;
    let work = async {
        rig.rest().await;
        assert!(chain.on(), "stopped before it began");
        Ok(())
    };
    let wait = Some(Choice::Wait);
    rig.owner.downloading(wait, false, work).await.unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(rig.owner.shown().waits);
    // One that did not begin is not waited for.
    rig.owner.answer(NET, Choice::Now, None).unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    let fails = async { Err(err()) };
    let failed = rig.owner.downloading(wait, false, fails).await;
    failed.unwrap_err();
    rig.rest().await;
    assert!(chain.on() && !rig.owner.shown().waits);
}

/// The store failed after the first of two wallets, whose rescan is on its way:
/// "wait" holds it, though the caller hears of the error. "Now" goes as before.
#[tokio::test(start_paused = true)]
async fn a_rescan_that_fails_half_way_waits_for_wifi_all_the_same() {
    use crate::error::EngineCode;
    for (choice, waits) in [(Choice::Wait, true), (Choice::Now, false)] {
        let (rig, chain) = syncing(false).await;
        let half = async {
            Fake::see(&chain, |s| s.left = Some(1_000_000_000));
            Err(AppError::new(
                EngineCode::Storage,
                "the second wallet's record",
            ))
        };
        let failed = (rig.owner.downloading(Some(choice), false, half).await).unwrap_err();
        assert_eq!(failed.code, EngineCode::Storage.into());
        rig.rest().await;
        assert_eq!((rig.owner.shown().waits, !chain.on()), (waits, waits));
        let kept = waits.then(|| Answer::settled(choice, None));
        assert_eq!(rig.owner.answers.read(NET), kept);
        // So after a restart too.
        let again = Rig::on(true, rig.dir);
        again.charged();
        again.owner.ask(NET);
        let chain = fake(NET, &["a"]);
        again.open(&chain);
        again.rest().await;
        assert_eq!(chain.on(), !waits);
    }
}

/// A list of wallets that can't be read says nothing new: with none seen yet the
/// phone waits, and one with a wallet syncs on.
#[tokio::test(start_paused = true)]
async fn an_unreadable_list_of_wallets_changes_nothing() {
    let rig = Rig::phone();
    rig.charged();
    rig.owner.ask(NET);
    let chain = fake(NET, &["a"]);
    Fake::see(&chain, |s| s.wallets = None);
    rig.open(&chain);
    rig.rest().await;
    assert_eq!(chain.calls(), Vec::<&str>::new());
    Fake::see(&chain, |s| s.wallets = Some(ids(&["a"])));
    rig.owner.wake();
    rig.rest().await;
    assert_eq!(chain.calls(), ["start"]);
    Fake::see(&chain, |s| s.wallets = None);
    for _ in 0..4 {
        rig.charged();
        rig.owner.wake();
        rig.rest().await;
    }
    assert!(chain.on());
    assert_eq!(chain.calls(), Vec::<&str>::new());
}

/// Keys for a wallet that is there have it scanned again: the answer stays.
#[tokio::test(start_paused = true)]
async fn an_import_that_adds_no_wallet_keeps_its_answer() {
    let (rig, chain) = syncing(false).await;
    let number = (rig.owner)
        .answer(NET, Choice::Wait, Some(ids(&["a"])))
        .unwrap();
    rig.rest().await;
    rig.owner.import_ended(NET, number, false).unwrap();
    rig.rest().await;
    assert_eq!(chain.calls(), ["stop"]);
    assert!(rig.owner.shown().waits);
    assert_eq!(
        rig.owner.answers.read(NET),
        Some(Answer::settled(Choice::Wait, None))
    );
}

#[tokio::test(start_paused = true)]
async fn an_answer_given_for_a_reset_that_fails_is_taken_back() {
    let (rig, chain) = syncing(false).await;
    for before in [None, Some(Choice::Now)] {
        if let Some(before) = before {
            rig.owner.answer(NET, before, None).unwrap();
        }
        chain.kept.store(1, SeqCst);
        rig.owner.reset(Some(Choice::Wait)).await.unwrap_err();
        rig.rest().await;
        assert!(chain.on() && !rig.owner.shown().waits);
        let kept = rig.owner.answers.read(NET).map(|answer| answer.choice);
        assert_eq!(kept, before);
    }
}
