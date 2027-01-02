//! A two-step payment reads as on its way while an attempt at its second step
//! runs and may still send it.

use tokio::task::JoinHandle;

use super::*;
use crate::send::route::hold_routes;

#[derive(Debug, Clone, Copy, PartialEq)]
enum By {
    Itself,
    Finish,
}

type Attempted = JoinHandle<Result<RouteView, EngineError>>;

impl Fixture {
    /// A payment whose second step is ready, `consent` given at Start or not.
    fn ready(&self, consent: bool) -> RouteRecord {
        let own = self.own_address();
        let (record, running) = self.begin_shown(&own, consent).unwrap();
        self.note(&record.id, RouteStep1::Sent { reference: None });
        drop(running);
        self.credit_at(&own, 40, EXPECTED, true);
        assert_eq!(self.reads(&record).0, RouteState::Ready);
        record
    }

    /// An attempt at the second step, held before it is sent until the answer.
    fn attempt(&self, record: &RouteRecord, by: By) -> (Attempted, impl FnOnce() + use<>) {
        let (reached, at) = std::sync::mpsc::channel();
        let (release, hold) = tokio::sync::oneshot::channel();
        *self.session.route_auto.before_send.lock().unwrap() = Some((reached, hold));
        let (session, wallet, id) = (Arc::clone(&self.session), self.wallet, record.id.clone());
        let attempt = match by {
            By::Itself => (self.session.rt)
                .spawn(async move { session.route_auto_finish().await.pop().unwrap().2 }),
            By::Finish => {
                let grant = self.payment_grant(FOREIGN, AMOUNT, route_finish_cap(record));
                (self.session.rt)
                    .spawn(async move { session.route_finish(wallet, &id, grant, vec![]).await })
            }
        };
        at.recv_timeout(Duration::from_secs(60)).unwrap();
        (attempt, move || release.send(()).unwrap())
    }

    /// What arrived is spent, and other coins are there to pay from.
    fn leave_short(&self) {
        self.spend(OutPoint::new(Txid::from_byte_array([40; 32]), 0));
        self.credit_elsewhere(45);
    }

    /// Another coin in the wallet, not at a payment's address.
    fn credit_elsewhere(&self, seed: u8) {
        let (session, id) = (Arc::clone(&self.session), self.wallet);
        let inner = Arc::clone(&session);
        let other = self.engine.block_on(async move {
            session
                .on_runtime(async move {
                    let wallet = inner.wallet(&id).await?;
                    Ok(wallet.core().next_change_address_for_account(0).await?)
                })
                .await
        });
        self.credit_at(&other.unwrap().to_string(), seed, COIN, true);
    }

    fn reads(&self, record: &RouteRecord) -> (RouteState, RouteAuto) {
        let view = self.view(&record.id, Step1Evidence::Unknown);
        (view.state, view.auto)
    }

    fn is_sent(&self, record: &RouteRecord) -> bool {
        matches!(self.reads(record), (RouteState::Sent { .. }, _))
    }
}

/// A payment that is ready, on a network that accepts it.
fn ready_payment(encrypted: bool) -> (Fixture, RouteRecord) {
    let f = fixture(encrypted);
    if encrypted {
        f.relock_and_unlock();
    }
    let record = f.ready(true);
    let f = f.reopen();
    f.accept_auto();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    if encrypted {
        f.relock_and_unlock();
    }
    (f, record)
}

const ON_ITS_WAY: (RouteState, RouteAuto) = (RouteState::Ready, RouteAuto::Armed);
const NOT_SENT: (RouteState, RouteAuto) = (RouteState::Ready, RouteAuto::Off);

/// By itself or by Finish, until it is sent.
#[test]
fn a_payment_that_is_being_sent_reads_as_on_its_way() {
    for by in [By::Itself, By::Finish] {
        let (f, record) = ready_payment(by == By::Itself);
        let routes = f.engine.block_on(hold_routes());
        let (attempt, goes_on) = f.attempt(&record, by);
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{by:?}");
        goes_on();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{by:?}, going on");
        assert_eq!(f.session.route_auto_runs(), by == By::Itself);
        drop(routes);
        f.engine.block_on(attempt).unwrap().unwrap();
        assert!(f.is_sent(&record), "{by:?}");
    }
}

/// One that was refused says so and can be sent by Finish, and reads as on its
/// way then.
#[test]
fn a_payment_that_was_refused_can_be_finished() {
    for by in [By::Itself, By::Finish] {
        let (f, record) = ready_payment(by == By::Itself);
        f.broadcast_refusing("rejected: bad-txns-something");
        let (attempt, goes_on) = f.attempt(&record, by);
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{by:?}");
        goes_on();
        f.engine.block_on(attempt).unwrap().unwrap_err();
        let reads = f.reads(&record);
        match by {
            By::Itself => assert!(matches!(reads, (RouteState::Ready, RouteAuto::Refused(_)))),
            By::Finish => assert_eq!(reads, NOT_SENT),
        }
        f.accept_auto();
        let (attempt, goes_on) = f.attempt(&record, By::Finish);
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{by:?}, then Finish");
        goes_on();
        f.engine.block_on(attempt).unwrap().unwrap();
        assert!(f.is_sent(&record), "{by:?}");
    }
}

/// Of two attempts, the end of one leaves the other's as it is.
#[test]
fn each_attempt_counts_for_itself() {
    for (first, second) in [(By::Itself, By::Finish), (By::Finish, By::Itself)] {
        let (f, record) = ready_payment(true);
        f.broadcast_refusing("rejected: bad-txns-something");
        let (one, one_goes_on) = f.attempt(&record, first);
        let (two, two_goes_on) = f.attempt(&record, second);
        one_goes_on();
        f.engine.block_on(one).unwrap().unwrap_err();
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{first:?} ended");
        two_goes_on();
        f.engine.block_on(two).unwrap().unwrap_err();
        let (state, auto) = f.reads(&record);
        assert_eq!(state, RouteState::Ready);
        // Finish's refusal is its caller's.
        let refused = matches!(auto, RouteAuto::Refused(_));
        assert_eq!(refused, second == By::Itself, "{first:?}: {auto:?}");
    }
}

/// An attempt that can't send any more doesn't read as on its way, though it
/// has not ended.
#[test]
fn a_locked_wallets_attempt_is_not_on_its_way() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let record = f.ready(false);
    assert_eq!(f.reads(&record), NOT_SENT);
    let (attempt, goes_on) = f.attempt(&record, By::Finish);
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    f.session.lock_vault_sync().unwrap();
    assert_eq!(f.reads(&record), NOT_SENT, "locked");
    f.unlock(dw_vault::UnlockScope::Full);
    assert_eq!(f.reads(&record), NOT_SENT, "unlocked again");
    let (again, again_goes_on) = f.attempt(&record, By::Finish);
    goes_on();
    f.engine.block_on(attempt).unwrap().unwrap_err();
    assert_eq!(f.reads(&record), ON_ITS_WAY, "the one since");
    again_goes_on();
    f.engine.block_on(again).unwrap().unwrap();
    assert!(f.is_sent(&record));
}

/// Nor does one whose approval went before its draft was read.
#[test]
fn an_attempt_without_its_approval_is_not_on_its_way() {
    let f = fixture(true);
    f.relock_and_unlock();
    f.accept_auto();
    let record = f.ready(false);
    // The draft's read writes the arrival once more, and waits for its turn to.
    f.note_arrival(false);
    let (reached, at) = std::sync::mpsc::channel();
    let (release, hold) = tokio::sync::oneshot::channel();
    *f.session.route_auto.before_send.lock().unwrap() = Some((reached, hold));
    let grant = f.payment_grant(FOREIGN, AMOUNT, route_finish_cap(&record));
    let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
    let routes = f.engine.block_on(hold_routes());
    let before = f.in_line();
    let attempt =
        (f.session.rt).spawn(async move { session.route_finish(wallet, &id, grant, vec![]).await });
    until("the draft is in line", || f.in_line() == before + 1);
    f.relock_and_unlock();
    drop(routes);
    at.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(f.reads(&record), NOT_SENT);
    release.send(()).unwrap();
    f.engine.block_on(attempt).unwrap().unwrap_err();
    assert_eq!(f.reads(&record), NOT_SENT);
    assert_eq!(f.bound(&record.id), None);
}

/// An attempt goes on while the peer is away. Finish is refused then, and the
/// automatic one goes on once there is a peer; nothing else starts it.
#[test]
fn an_attempt_without_a_peer_goes_on_to_its_end() {
    for (attempts, ended) in [
        (&[By::Finish][..], NOT_SENT),
        (&[By::Itself], ON_ITS_WAY),
        (&[By::Finish, By::Itself], ON_ITS_WAY),
    ] {
        let peer = Peer::new();
        let dir = dw_testutil::private_tempdir();
        let at = vec![peer.at.to_string()];
        let (engine, session) = open_at(dir.path(), at, Arc::default());
        let wallet = new_wallet(&engine, &session);
        let f = Fixture {
            _dir: dir,
            engine,
            session,
            wallet,
        };
        f.relock_and_unlock();
        let record = f.ready(attempts.contains(&By::Itself));
        f.with_peers(1);
        let running: Vec<_> = attempts.iter().map(|by| f.attempt(&record, *by)).collect();
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{attempts:?}");
        drop(peer);
        until("the peer is gone", || {
            f.session.sync_snapshot().unwrap().connected_peers == 0
        });
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{attempts:?}, no peer");
        assert!(f.auto().is_empty());
        for (attempt, goes_on) in running {
            assert_eq!(f.reads(&record), ON_ITS_WAY, "{attempts:?}, one runs");
            goes_on();
            f.engine.block_on(attempt).unwrap().unwrap_err();
        }
        assert_eq!(f.reads(&record), ended, "{attempts:?}, ended");
        assert!(f.auto().is_empty());
        assert_eq!(f.bound(&record.id), None);
    }
}

/// One that arrived short reads as on its way, too, while Finish sends it from
/// other coins, and says how short it is again where that is refused.
#[test]
fn a_short_payment_reads_as_on_its_way_while_it_is_sent() {
    for refused in [false, true] {
        let f = fixture(false);
        f.accept_auto();
        if refused {
            f.broadcast_refusing("rejected: bad-txns-something");
        }
        let record = f.ready(false);
        f.leave_short();
        assert_eq!(f.view(&record.id, Step1Evidence::Unknown).arrived_duffs, 0);
        let (attempt, goes_on) = f.attempt(&record, By::Finish);
        assert_eq!(f.reads(&record), ON_ITS_WAY);
        let none = HashMap::new();
        let views = f.session.route_views(f.wallet, &none);
        let view = f.engine.block_on(views).unwrap().pop().unwrap();
        assert_eq!(view.arrived_duffs, AMOUNT);
        goes_on();
        assert_eq!(f.engine.block_on(attempt).unwrap().is_err(), refused);
        if refused {
            assert_eq!(f.reads(&record), NOT_SENT);
            assert_eq!(f.view(&record.id, Step1Evidence::Unknown).arrived_duffs, 0);
        } else {
            assert!(f.is_sent(&record));
        }
    }
}

/// It waits for another payment to the same address while it is prepared: the page
/// heard that it is being sent, and a read says so meanwhile.
#[test]
fn a_short_payment_that_waits_for_another_reads_as_on_its_way() {
    let changed = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::Platform { .. });
    let heard = Arc::new(Heard::default());
    let f = Fixture::listening(&heard);
    f.relock_and_unlock();
    f.accept_auto();
    let record = f.ready(false);
    f.leave_short();
    assert_eq!(f.reads(&record), NOT_SENT);
    let address: dashcore::Address<_> = FOREIGN.parse().unwrap();
    let to = crate::platform::abandoned_payment::To {
        addresses: vec![address.assume_checked()],
        ..Default::default()
    };
    let another = crate::platform::Sends::to(&f.session, f.wallet, to);
    let pause = Arc::new(crate::coins::TestPause::default());
    *f.session.hub.pause_after_sends.lock().unwrap() = Some(Arc::clone(&pause));
    std::thread::sleep(Duration::from_millis(1_500));
    heard.0.lock().unwrap().clear();
    let (attempt, goes_on) = f.attempt(&record, By::Finish);
    assert!(heard.hears(changed), "it is being sent");
    goes_on();
    until("it waits", || pause.reached.load(Ordering::SeqCst));
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    drop(another);
    pause.release.notify_one();
    f.engine.block_on(attempt).unwrap().unwrap();
    assert!(f.is_sent(&record));
}

/// An automatic attempt is noted once, and one by hand beside it on its own.
#[test]
fn an_attempt_is_noted_once() {
    let (f, record) = ready_payment(true);
    f.broadcast_refusing("rejected: bad-txns-something");
    let noted = || f.session.route_auto.attempts.lock().unwrap().len();
    let (itself, itself_goes_on) = f.attempt(&record, By::Itself);
    assert_eq!(noted(), 1);
    let (finish, finish_goes_on) = f.attempt(&record, By::Finish);
    assert_eq!(noted(), 2);
    for (attempt, goes_on, left) in [(itself, itself_goes_on, 1), (finish, finish_goes_on, 0)] {
        goes_on();
        f.engine.block_on(attempt).unwrap().unwrap_err();
        assert_eq!(noted(), left);
    }
}

/// From the hand-over on it goes on, whatever became of the attempt.
#[test]
fn a_payment_that_is_handed_over_reads_as_on_its_way() {
    let f = fixture(true);
    f.relock_and_unlock();
    let record = f.ready(true);
    let handed_over = f.auto_until_crash(true);
    f.session.lock_vault_sync().unwrap();
    let view = f.view(&record.id, Step1Evidence::Unknown);
    assert_eq!((view.state, view.auto), ON_ITS_WAY);
    assert_eq!(view.arrived_duffs, AMOUNT);
    f.crash(handed_over);
}

impl Fixture {
    /// A read of the payment that waits for its turn to note the arrival: it goes
    /// on once nobody holds the routes.
    fn waiting_read(&self) -> JoinHandle<Vec<RouteView>> {
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        let before = self.in_line();
        let read = (self.session.rt)
            .spawn(async move { session.route_views(wallet, &HashMap::new()).await.unwrap() });
        until("the read is in line", || self.in_line() == before + 1);
        read
    }

    /// How many reads and sends were in line for the route lock.
    fn in_line(&self) -> usize {
        self.session.route_auto.in_line.load(Ordering::SeqCst)
    }

    /// Without the note of its arrival the next read writes it once more.
    fn note_arrival(&self, arrived: bool) {
        let noted = self.route_records().pop().unwrap();
        let anew = RouteRecord {
            arrived,
            ..noted.clone()
        };
        (self.engine)
            .block_on((self.session).route_replace(self.wallet, &noted, Some(&anew)))
            .unwrap();
    }

    /// What a read says that `attempt` ends beside, and how that one ended.
    fn read_beside(
        &self,
        (attempt, goes_on): (Attempted, impl FnOnce()),
    ) -> ((RouteState, RouteAuto), bool) {
        self.note_arrival(false);
        let routes = self.engine.block_on(hold_routes());
        let before = self.in_line();
        goes_on();
        until("the attempt is in line", || self.in_line() == before + 1);
        let read = self.waiting_read();
        drop(routes);
        let sent = self.engine.block_on(attempt).unwrap().is_ok();
        let view = self.engine.block_on(read).unwrap().pop().unwrap();
        ((view.state, view.auto), sent)
    }
}

/// A read that an attempt ends beside counts it, and only that one: the next
/// says what came of it.
#[test]
fn a_read_beside_the_end_of_an_attempt_counts_it() {
    for refused in [false, true] {
        let (f, record) = ready_payment(false);
        if refused {
            f.broadcast_refusing("rejected: bad-txns-something");
        }
        let (read, sent) = f.read_beside(f.attempt(&record, By::Finish));
        assert_eq!(sent, !refused);
        assert_eq!(read, ON_ITS_WAY, "refused: {refused}");
        if refused {
            assert_eq!(f.reads(&record), NOT_SENT);
        } else {
            assert!(f.is_sent(&record));
        }
    }
}

/// A read that an attempt begins beside counts it, too.
#[test]
fn a_read_beside_the_start_of_an_attempt_counts_it() {
    let (f, record) = ready_payment(false);
    f.note_arrival(false);
    let routes = f.engine.block_on(hold_routes());
    let read = f.waiting_read();
    // The attempt has none to write, so that it waits for nobody.
    f.note_arrival(true);
    let (attempt, goes_on) = f.attempt(&record, By::Finish);
    assert!(!read.is_finished());
    drop(routes);
    let view = f.engine.block_on(read).unwrap().pop().unwrap();
    assert_eq!((view.state, view.auto), ON_ITS_WAY);
    goes_on();
    f.engine.block_on(attempt).unwrap().unwrap();
    assert!(f.is_sent(&record));
}

/// So does one beside a payment that arrived short.
#[test]
fn a_read_beside_a_short_payment_that_is_sent_counts_it() {
    let f = fixture(false);
    f.accept_auto();
    let record = f.ready(false);
    f.leave_short();
    let attempt = f.attempt(&record, By::Finish);
    f.credit_at(&record.own_address, 41, EXPECTED, true);
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    assert_eq!(f.read_beside(attempt), (ON_ITS_WAY, true));
    assert!(f.is_sent(&record));
}

/// The page is told of an end once the attempt counts no more, so that what it
/// reads then is what came of it.
#[test]
fn an_attempt_counts_no_more_when_the_page_hears_of_its_end() {
    let f = fixture(false);
    let record = f.ready(false);
    let (attempt, goes_on) = f.attempt(&record, By::Finish);
    // Nothing is there to pay from any more: it ends before it is handed over.
    f.spend(OutPoint::new(Txid::from_byte_array([40; 32]), 0));
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    // Nothing is told to the page meanwhile.
    let told = f.session.hub.pump.platform_marks.lock().unwrap();
    goes_on();
    let limit = Instant::now() + Duration::from_secs(20);
    while f.reads(&record) != NOT_SENT {
        assert!(Instant::now() < limit, "it still counts");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!attempt.is_finished(), "the page is not told yet");
    drop(told);
    f.engine.block_on(attempt).unwrap().unwrap_err();
    assert_eq!(f.reads(&record), NOT_SENT);
}

/// Asking whether a pass runs keeps none from running.
#[test]
fn each_pass_runs_beside_reads_that_ask_for_one() {
    const PASSES: usize = 100;
    let f = fixture(false);
    f.broadcast_refusing("no peers connected");
    f.ready(true);
    let over = std::sync::atomic::AtomicBool::new(false);
    let over = &over;
    let ran = std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while !over.load(Ordering::SeqCst) {
                    f.session.route_auto_runs();
                }
            });
        }
        // Each tries the payment again, which no peer takes.
        let ran = (0..PASSES)
            .filter(|_| {
                f.a_peer_comes();
                !f.auto().is_empty()
            })
            .count();
        over.store(true, Ordering::SeqCst);
        ran
    });
    assert_eq!(ran, PASSES);
    assert!(!f.session.route_auto_runs());
}

/// The page hears of an attempt's start and of its end, however it ends, and
/// not by a change of the history, which has the ready payments sent.
#[test]
fn the_page_hears_of_an_attempts_start_and_end() {
    let changed = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::Platform { .. });
    let heard = Arc::new(Heard::default());
    let f = Fixture::listening(&heard);
    f.relock_and_unlock();
    f.accept_auto();
    let record = f.ready(false);
    std::thread::sleep(Duration::from_millis(1_500));
    heard.0.lock().unwrap().clear();
    let (attempt, _held) = f.attempt(&record, By::Finish);
    let history = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::HistoryChanged { .. });
    assert!(!heard.0.lock().unwrap().iter().any(history));
    assert!(heard.hears(changed), "it started");
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    attempt.abort();
    f.engine.block_on(attempt).unwrap_err();
    std::thread::sleep(Duration::from_millis(1_000));
    assert!(!heard.0.lock().unwrap().iter().any(history));
    assert!(heard.hears(changed), "it ended");
    assert_eq!(f.reads(&record), NOT_SENT);
}

/// The page hears that a payment is handed over, and that it no longer is,
/// before anything else tells it: also while it waits for another that began
/// after it was prepared, and however it ends.
#[test]
fn the_page_hears_of_a_hand_overs_start_and_end() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Case {
        Sent,
        /// Another payment to the same address, from the Shielded balance, began
        /// after this one was prepared: the hand-over waits for it.
        AnotherBeganSince,
        BrokenOff,
    }
    let changed = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::Platform { .. });
    for case in [Case::Sent, Case::AnotherBeganSince, Case::BrokenOff] {
        let heard = Arc::new(Heard::default());
        let (one, two) = (Peer::new(), Peer::new());
        let got = || {
            [
                one.got.lock().unwrap().clone(),
                two.got.lock().unwrap().clone(),
            ]
        };
        let dir = dw_testutil::private_tempdir();
        let at = vec![one.at.to_string(), two.at.to_string()];
        let (engine, session) = open_at(dir.path(), at, Arc::clone(&heard));
        let wallet = new_wallet(&engine, &session);
        let f = Fixture {
            _dir: dir,
            engine,
            session,
            wallet,
        };
        f.relock_and_unlock();
        let record = f.ready(false);
        f.leave_short();
        f.with_peers(2);
        let (attempt, goes_on) = f.attempt(&record, By::Finish);
        assert_eq!(f.reads(&record), ON_ITS_WAY);
        let waits = case == Case::AnotherBeganSince;
        let hub = &f.session.hub;
        let stops = |at: &Mutex<Option<Arc<crate::coins::TestPause>>>| {
            let pause = Arc::new(crate::coins::TestPause::default());
            *at.lock().unwrap() = Some(Arc::clone(&pause));
            pause
        };
        let reached = |pause: &crate::coins::TestPause| {
            until("it stops", || pause.reached.load(Ordering::SeqCst));
        };
        std::thread::sleep(Duration::from_millis(1_500));
        heard.0.lock().unwrap().clear();
        let (pause, another) = if waits {
            // This one is prepared and being handed over; the other begins now.
            let (looks, waits) = (stops(&hub.pause_hand_over), stops(&hub.pause_after_sends));
            goes_on();
            reached(&looks);
            let address: dashcore::Address<_> = FOREIGN.parse().unwrap();
            let to = crate::platform::abandoned_payment::To {
                addresses: vec![address.assume_checked()],
                ..Default::default()
            };
            let another = crate::platform::Sends::to(&f.session, f.wallet, to);
            looks.release.notify_one();
            reached(&waits);
            (waits, Some(another))
        } else {
            let pause = stops(&hub.pause_hand_off);
            goes_on();
            reached(&pause);
            (pause, None)
        };
        assert!(heard.hears(changed), "{case:?}: it is handed over");
        let reads = f.reads(&record);
        match waits {
            true => assert_eq!(reads, ON_ITS_WAY),
            // Its transaction is known by now.
            false => assert!(matches!(reads.0, RouteState::Sending { .. }), "{reads:?}"),
        }
        assert!(got().concat().is_empty(), "{case:?}");
        std::thread::sleep(Duration::from_millis(1_500));
        heard.0.lock().unwrap().clear();
        if case == Case::BrokenOff {
            attempt.abort();
            assert!(f.engine.block_on(attempt).unwrap_err().is_cancelled());
            assert!(heard.hears(changed), "{case:?}");
            pause.release.notify_one();
            continue;
        }
        drop(another);
        pause.release.notify_one();
        until("a peer has it", || !got().concat().is_empty());
        // The other tells of it.
        let txid = got().concat()[0];
        let other = if got()[0].is_empty() { &one } else { &two };
        other.says(txid);
        f.engine.block_on(attempt).unwrap().unwrap();
        assert!(heard.hears(changed), "{case:?}: it ended");
        assert!(f.is_sent(&record), "{case:?}");
        assert_eq!(got().concat(), [txid], "{case:?}: once");
    }
}

#[path = "route_rest_tests.rs"]
mod rest;
#[path = "route_awaits_tests.rs"]
mod route_awaits;
