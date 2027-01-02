//! A two-step payment beside another one to the same address that has no answer
//! from the network yet.

use super::*;
use crate::RouteAutoRefusal;
use crate::platform::abandoned_payment::{left, sent as went_out};

const PEER: &[&str] = &["127.0.0.1:19899"];
/// Long enough that no test waits for its end.
const HOUR: Duration = Duration::from_secs(3_600);
const SHORT: Duration = Duration::from_secs(1);

impl Fixture {
    /// A ready payment beside another one to its recipient without an answer, which
    /// it waits for that long at most.
    fn beside_another(&self, at_most: Duration, approved: bool) -> (RouteRecord, Txid) {
        *self.session.route_auto.answers.lock().unwrap() = Some(at_most);
        self.relock_and_unlock();
        let record = if approved {
            let record = route_with_approval(self, Credential::Passphrase(b"pass phrase"));
            self.credit_at(&record.own_address, 42, EXPECTED, true);
            record
        } else {
            self.ready(true)
        };
        (record, self.another())
    }

    fn another(&self) -> Txid {
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let (session, wallet) = (Arc::clone(&self.session), self.wallet);
        (self.engine).block_on(async move { went_out(&session, wallet, &to, 5_000_000).await })
    }

    fn goes_online(&self) {
        self.peers(PEER);
        self.accept_auto();
    }

    fn gets_an_answer(&self, txid: Txid) {
        let came = self.session.hub.answers.now();
        let noted = (self.session).note_answered(txid, vec![self.wallet], came);
        self.engine.block_on(noted);
    }

    /// The user's own Finish, past no question.
    fn finishes(&self, record: &RouteRecord) -> Result<RouteView, EngineError> {
        let terms = (self.session).address_terms(self.wallet, FOREIGN, AMOUNT, None);
        let purpose = GrantPurpose::Payment {
            max_duffs: route_finish_cap(record),
            payment: terms.unwrap().id,
        };
        let asked = Credential::Passphrase(b"pass phrase");
        let grant = (self.session.vault()).authorize(purpose, Some(&self.wallet.0), asked);
        let (id, grant) = (&record.id, grant.unwrap().id);
        let finish = (self.session).route_finish(self.wallet, id, grant, Vec::new());
        self.engine.block_on(finish)
    }

    /// Nothing sends it, and nothing says that an answer is missing.
    fn assert_stays(&self, record: &RouteRecord, when: &str) {
        for _ in 0..2 {
            assert!(self.auto().is_empty(), "{when}");
        }
        assert_eq!(
            self.reads(record),
            (RouteState::Ready, RouteAuto::Off),
            "{when}"
        );
        assert_eq!(self.bound(&record.id), None, "{when}");
    }

    fn assert_goes_once(
        &self,
        finished: Result<RouteView, EngineError>,
        record: &RouteRecord,
        when: &str,
    ) {
        let view = finished.unwrap();
        assert!(
            matches!(view.state, RouteState::Sent { .. }),
            "{when}: {view:?}"
        );
        let paid = self.sent_tx(&record.id);
        assert_eq!(paid_to(&paid, FOREIGN), AMOUNT, "{when}");
        assert!(self.auto().is_empty(), "{when}");
        assert_eq!(self.sent_tx(&record.id), paid, "{when}");
    }

    /// Passes find nothing to do yet, and nothing of it was sent.
    fn assert_waits(&self, record: &RouteRecord, when: &str) {
        for _ in 0..2 {
            assert!(self.auto().is_empty(), "{when}");
        }
        assert_eq!(self.reads(record), ON_ITS_WAY, "{when}");
        assert_eq!(self.bound(&record.id), None, "{when}");
    }

    fn assert_asks(&self, record: &RouteRecord, when: &str) {
        let passes = self.auto();
        assert_eq!(passes.len(), 1, "{when}");
        assert!(passes[0].2.is_err() && self.auto().is_empty(), "{when}");
        let (state, auto) = self.reads(record);
        assert_eq!(state, RouteState::Ready, "{when}");
        match auto {
            RouteAuto::Refused(RouteAutoRefusal::Contact(e)) => {
                assert_eq!(e.code(), "shielded.earlier_open", "{when}")
            }
            other => panic!("{when}: {other:?}"),
        }
    }

    fn assert_goes(&self, record: &RouteRecord, when: &str) {
        assert!(sent(&self.auto(), &record.id), "{when}");
        assert!(self.is_sent(record), "{when}");
    }
}

/// It waits, and goes on by itself with the answer, a lock or a block.
#[test]
fn a_payment_waits_for_the_answer_of_another_to_its_recipient() {
    for approved in [false, true] {
        for end in ["answer", "lock", "block"] {
            let when = format!("{end}, approved {approved}");
            let f = fixture(true);
            let (record, other) = f.beside_another(HOUR, approved);
            f.goes_online();
            f.assert_waits(&record, &when);
            match end {
                "answer" => f.gets_an_answer(other),
                _ => f.session.hub.history.with_wallet(f.wallet, |h| {
                    let e = h.txs.get_mut(&other).unwrap();
                    match end {
                        "lock" => e.instant_locked = true,
                        _ => {
                            e.context =
                                key_wallet::transaction_checking::TransactionContext::InBlock(
                                    key_wallet::transaction_checking::BlockInfo::new(
                                        5,
                                        dashcore::BlockHash::all_zeros(),
                                        1,
                                    ),
                                )
                        }
                    }
                }),
            }
            f.assert_goes(&record, &when);
        }
    }
}

/// Without an answer it asks in the end, and only the user sends it from then on: an
/// answer that comes after all sends nothing, before a start or after it, nor does an
/// unlock. It takes the question back, and their Finish goes without it, which asks
/// again after a start while there is none.
#[test]
fn a_payment_asks_when_no_answer_comes_in_time() {
    for (approved, answered_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let when = format!("approved {approved}, answered before the start {answered_first}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        f.assert_asks(&record, &when);
        assert!(f.finishes(&record).is_err(), "{when}: Finish asks, too");
        if answered_first {
            f.gets_an_answer(other);
            f.assert_stays(&record, &when);
            f.relock_and_unlock();
            f.assert_stays(&record, &format!("{when}: unlocked"));
        }
        let f = f.reopen();
        f.credit_at(&record.own_address, 40, EXPECTED, true);
        f.relock_and_unlock();
        f.goes_online();
        if !answered_first {
            assert_eq!(f.another(), other);
            assert!(f.auto().is_empty(), "{when}: after a start");
            match f.finishes(&record) {
                Err(EngineError::Contact(e)) => assert_eq!(e.code(), "shielded.earlier_open"),
                other => panic!("{when}: not asked: {other:?}"),
            }
            f.gets_an_answer(other);
        }
        f.assert_stays(&record, &format!("{when}: after a start"));
        f.assert_goes_once(f.finishes(&record), &record, &when);
    }
}

/// So it is in a wallet without a passphrase.
#[test]
fn a_payment_that_asked_stays_after_a_start_without_a_passphrase() {
    let f = fixture(false);
    *f.session.route_auto.answers.lock().unwrap() = Some(SHORT);
    let (record, other) = (f.ready(true), f.another());
    f.goes_online();
    f.assert_waits(&record, "waits");
    std::thread::sleep(SHORT);
    f.assert_asks(&record, "asks");
    let f = f.reopen();
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    f.session.route_note_unlock();
    f.goes_online();
    f.gets_an_answer(other);
    f.assert_stays(&record, "after a start");
    let grant = f.payment_grant(FOREIGN, AMOUNT, route_finish_cap(&record));
    let finish = (f.session).route_finish(f.wallet, &record.id, grant, Vec::new());
    f.assert_goes_once(f.engine.block_on(finish), &record, "Finish");
}

/// The answer comes as the time is over. Before the question it goes on, and never
/// reads as stopped; after it, it stops, and nothing goes out.
#[test]
fn an_answer_as_the_time_is_over_sends_or_stops_it() {
    for approved in [false, true] {
        for stops in [false, true] {
            let when = format!("approved {approved}, asked first {stops}");
            let f = fixture(true);
            let (record, other) = f.beside_another(SHORT, approved);
            f.goes_online();
            f.assert_waits(&record, &when);
            std::thread::sleep(SHORT);
            let (attempt, go_on) = f.attempt(&record, By::Itself);
            assert_eq!(f.reads(&record), ON_ITS_WAY, "{when}");
            if stops {
                let (reached, at) = std::sync::mpsc::channel();
                let (release, hold) = tokio::sync::oneshot::channel();
                *f.session.route_auto.before_stop.lock().unwrap() = Some((reached, hold));
                go_on();
                at.recv_timeout(Duration::from_secs(60)).unwrap();
                f.gets_an_answer(other);
                assert_eq!(f.reads(&record), ON_ITS_WAY, "{when}");
                release.send(()).unwrap();
                assert!(f.engine.block_on(attempt).unwrap().is_err(), "{when}");
                f.assert_stays(&record, &when);
            } else {
                f.gets_an_answer(other);
                go_on();
                assert!(f.engine.block_on(attempt).unwrap().is_ok(), "{when}");
                assert!(f.is_sent(&record), "{when}");
            }
        }
    }
}

/// Left to the user while an attempt at it is under way, it isn't sent by that one, whose
/// end is no refusal. They send it once.
#[test]
fn an_attempt_under_way_ends_once_the_payment_is_left_to_the_user() {
    for approved in [false, true] {
        let when = format!("approved {approved}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        let (attempt, go_on) = f.attempt(&record, By::Itself);
        let left = f.session.route_left_to_user(f.wallet, &record.id);
        assert!(f.engine.block_on(left), "{when}");
        f.gets_an_answer(other);
        go_on();
        assert!(f.engine.block_on(attempt).unwrap().is_err(), "{when}");
        f.assert_stays(&record, &when);
        f.assert_goes_once(f.finishes(&record), &record, &when);
    }
}

/// A payment that doesn't read, and that the history doesn't have, can have been to its
/// recipient: it stops, and only the user sends it.
#[test]
fn a_payment_stops_for_one_that_does_not_read() {
    for approved in [false, true] {
        let when = format!("approved {approved}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        let (session, wallet) = (Arc::clone(&f.session), f.wallet);
        let copy = format!("{}{other}", crate::tx_actions::SENT_TX_PREFIX);
        let coins = format!("{}{other}", crate::tx_actions::SENT_PREFIX);
        let coin = OutPoint::new(other, 9).to_string();
        let unread = vec![(copy, Some("zz".into())), (coins, Some(coin))];
        (f.engine)
            .block_on(async move { session.write_settings(wallet, unread).await })
            .unwrap();
        (f.session.hub.history).with_wallet(f.wallet, |h| h.txs.remove(&other));
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        f.assert_asks(&record, &when);
        f.relock_and_unlock();
        assert!(f.auto().is_empty(), "{when}: unlocked");
        assert!(f.finishes(&record).is_err(), "{when}: Finish asks, too");
        assert_eq!(f.bound(&record.id), None, "{when}");
    }
}

/// Where the card offers Resume before that, which asks the user, it is left to them as
/// well, before they can be asked.
#[test]
fn a_payment_is_left_to_the_user_before_resume_can_ask() {
    let f = fixture(true);
    let (record, other) = f.beside_another(HOUR, false);
    f.goes_online();
    let vault = |op: fn(&dw_vault::Vault) -> Result<(), dw_vault::VaultError>| {
        f.engine.block_on(f.session.vault_op(op)).unwrap();
    };
    vault(|v| device_auth::enroll(v, b"pass phrase").map(drop));
    f.session.lock_vault_sync().unwrap();
    vault(|v| v.unlock_device().map(drop));
    assert_eq!(f.reads(&record), (RouteState::Ready, RouteAuto::Off));
    f.gets_an_answer(other);
    f.relock_and_unlock();
    f.assert_stays(&record, "answered");
    f.assert_goes_once(f.finishes(&record), &record, "Finish");
}

/// Where it can't be read what stands before it, nothing is asked and nothing stored: it
/// reads as on its way, and the next read looks again.
#[test]
fn a_payment_is_left_to_nobody_while_the_others_do_not_read() {
    let f = fixture(true);
    let (record, _) = f.beside_another(HOUR, false);
    f.goes_online();
    let vault = |op: fn(&dw_vault::Vault) -> Result<(), dw_vault::VaultError>| {
        f.engine.block_on(f.session.vault_op(op)).unwrap();
    };
    vault(|v| device_auth::enroll(v, b"pass phrase").map(drop));
    f.session.lock_vault_sync().unwrap();
    vault(|v| v.unlock_device().map(drop));
    let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(&path, "settings.read_sent:", dw_appdb::fault::Stage::Before);
    assert_eq!(f.reads(&record), ON_ITS_WAY);
    assert!(f.route_records()[0].auto, "nothing is stored");
    assert_eq!(f.reads(&record), (RouteState::Ready, RouteAuto::Off));
    assert!(!f.route_records()[0].auto, "the next read stores it");
}

/// While it can't be stored that only the user sends it, it doesn't read as stopped and
/// goes on waiting. It can still be cancelled. One with the approval of its Start is
/// sent by nothing else, and stops at once.
#[test]
fn a_payment_stops_only_once_that_is_stored() {
    for (approved, cancelled) in [(false, false), (true, false), (false, true)] {
        let when = format!("approved {approved}, cancelled {cancelled}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        let (reached, at) = std::sync::mpsc::channel();
        let (release, hold) = tokio::sync::oneshot::channel();
        *f.session.route_auto.before_stop.lock().unwrap() = Some((reached, hold));
        let (attempt, go_on) = f.attempt(&record, By::Itself);
        go_on();
        at.recv_timeout(Duration::from_secs(60)).unwrap();
        let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(path).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        release.send(()).unwrap();
        assert!(f.engine.block_on(attempt).unwrap().is_err(), "{when}");
        if approved {
            assert!(!record.auto, "{when}");
            db.execute_batch("ROLLBACK").unwrap();
            f.gets_an_answer(other);
            f.assert_stays(&record, &when);
            continue;
        }
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{when}");
        db.execute_batch("ROLLBACK").unwrap();
        if cancelled {
            f.cancel_route(&record.id).unwrap();
            f.gets_an_answer(other);
            assert!(
                f.auto().is_empty() && f.bound(&record.id).is_none(),
                "{when}"
            );
            continue;
        }
        f.assert_waits(&record, &when);
        f.gets_an_answer(other);
        f.assert_goes(&record, &when);
    }
}

/// The time counts from the first pass with a peer, and anew after an unlock: no
/// wait lasts for good, and none begins while nobody could answer.
#[test]
fn the_wait_for_an_answer_counts_only_with_a_peer() {
    let f = fixture(true);
    let (record, _) = f.beside_another(SHORT, false);
    f.peers(&[]);
    for _ in 0..3 {
        f.assert_waits(&record, "offline");
        std::thread::sleep(SHORT);
    }
    f.goes_online();
    f.assert_waits(&record, "a peer came");
    f.session.lock_vault_sync().unwrap();
    std::thread::sleep(SHORT);
    assert!(f.auto().is_empty(), "locked");
    f.unlock(dw_vault::UnlockScope::Full);
    f.assert_waits(&record, "unlocked");
    std::thread::sleep(SHORT);
    f.assert_asks(&record, "in the end");
}

/// Without a peer in between it begins anew with the next one, also where the last one
/// went just before the time was over.
#[test]
fn the_wait_for_an_answer_begins_anew_after_the_peers_were_gone() {
    let (at_most, more) = (Duration::from_secs(6), Duration::from_millis(500));
    for lost_after in [Duration::from_secs(1), at_most - more] {
        let peer = Peer::new();
        let (f, record) = about_to_go(&[&peer], &Arc::default(), at_most.as_secs());
        f.another();
        let connected = |peers: &[&str]| {
            f.peers(peers);
            let now = f.session.sync_snapshot().unwrap().connected_peers;
            assert_eq!(now as usize, peers.len());
        };
        let when = format!("lost after {lost_after:?}");
        let begun = Instant::now();
        f.assert_waits(&record, &when);
        std::thread::sleep(lost_after.saturating_sub(begun.elapsed()));
        connected(&[]);
        std::thread::sleep(Duration::from_secs(2));
        connected(&[&peer.at.to_string()]);
        let again = Instant::now();
        f.assert_waits(&record, &format!("{when}: a peer again"));
        std::thread::sleep((at_most + more).saturating_sub(begun.elapsed()));
        f.assert_waits(&record, &format!("{when}: the first time is over"));
        std::thread::sleep((at_most + more).saturating_sub(again.elapsed()));
        f.assert_asks(&record, &format!("{when}: in the end"));
    }
}

/// One that something else refuses once the time is over stays refused: the answer
/// starts no other attempt and takes nothing back.
#[test]
fn an_answer_starts_nothing_after_another_refusal() {
    for approved in [false, true] {
        let when = format!("approved {approved}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        f.broadcast_refusing("rejected: no");
        let (attempt, go_on) = f.attempt(&record, By::Itself);
        f.gets_an_answer(other);
        go_on();
        assert!(f.engine.block_on(attempt).unwrap().is_err(), "{when}");
        let refused = f.reads(&record);
        assert!(
            matches!(refused.1, RouteAuto::Refused(RouteAutoRefusal::Send(_))),
            "{when}: {refused:?}"
        );
        f.accept_auto();
        for _ in 0..2 {
            assert!(f.auto().is_empty(), "{when}");
        }
        assert_eq!(f.reads(&record), refused, "{when}");
    }
}

/// The end of that time starts a pass by itself: nothing else may happen for long.
#[test]
fn the_end_of_the_wait_starts_a_pass() {
    let (peer, heard) = (Peer::new(), Arc::new(Heard::default()));
    let (f, record) = about_to_go(&[&peer], &heard, 1);
    f.another();
    std::thread::sleep(Duration::from_millis(500));
    f.assert_waits(&record, "waits");
    heard.0.lock().unwrap().clear();
    let wakes = |e: &crate::EngineEvent| matches!(e, crate::EngineEvent::HistoryChanged { .. });
    assert!(heard.hears(wakes), "nothing starts a pass");
    f.assert_asks(&record, "in the end");
}

/// Closed while it waits, it waits anew at the next start, and asks in the end
/// where no answer ever comes.
#[test]
fn a_payment_that_waited_when_the_app_closed_asks_in_the_end() {
    let f = fixture(true);
    let (record, _) = f.beside_another(HOUR, false);
    f.goes_online();
    f.assert_waits(&record, "waits");
    let f = f.reopen();
    *f.session.route_auto.answers.lock().unwrap() = Some(SHORT);
    f.credit_at(&record.own_address, 40, EXPECTED, true);
    f.another();
    f.relock_and_unlock();
    f.goes_online();
    f.assert_waits(&record, "after a start");
    std::thread::sleep(SHORT);
    f.assert_asks(&record, "after a start");
}

/// A Cancel ends the payment while it waits, and nothing sends it later.
#[test]
fn a_payment_that_waits_for_an_answer_can_be_cancelled() {
    let f = fixture(true);
    let (record, other) = f.beside_another(HOUR, false);
    f.goes_online();
    f.assert_waits(&record, "waits");
    f.cancel_route(&record.id).unwrap();
    f.gets_an_answer(other);
    assert!(f.auto().is_empty() && f.bound(&record.id).is_none());
}

/// It waits for none that the user was warned of at Start, and is asked about one
/// that they abandoned as before.
#[test]
fn a_payment_waits_for_no_other_it_was_warned_of() {
    for approved in [false, true] {
        let when = format!("one of them is abandoned, approved {approved}");
        let f = fixture(true);
        let (record, _) = f.beside_another(HOUR, approved);
        f.goes_online();
        let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
        let (session, wallet) = (Arc::clone(&f.session), f.wallet);
        let abandoned = async move { left(&session, wallet, "somebody", &to, 7_000_000).await };
        f.engine.block_on(abandoned);
        let has_approval = || f.session.route_auto.payment(wallet, &record).is_some();
        assert_eq!(has_approval(), approved, "{when}");
        f.assert_asks(&record, &when);
        assert!(!has_approval(), "{when}");
    }
}

/// Another payment that takes its Dash while it waits leaves it ready, and nothing
/// of it is sent by itself. Finish pays it once, from other Dash, and refuses where
/// there isn't enough.
#[test]
fn a_payment_whose_dash_went_while_it_waited_is_left_to_finish() {
    let f = fixture(true);
    let (record, other) = f.beside_another(HOUR, false);
    f.goes_online();
    f.assert_waits(&record, "waits");
    let draft = f.draft(vec![pay(&f.own_address(), AMOUNT)]);
    let prepared = draft.prepare(f.spend_grant(AMOUNT + FEE_ROOM));
    let prepared = f.engine.block_on(prepared).unwrap();
    f.gets_an_answer(other);
    let is_open = |when: &str| {
        for _ in 0..2 {
            assert!(f.auto().is_empty(), "{when}");
        }
        assert_eq!(
            f.reads(&record),
            (RouteState::Ready, RouteAuto::Off),
            "{when}"
        );
        assert_eq!(f.bound(&record.id), None, "{when}");
    };
    is_open("the answer came");
    assert!(f.finishes(&record).is_err(), "no other Dash");
    is_open("Finish refused");
    f.credit(43, EXPECTED);
    let view = f.finishes(&record).unwrap();
    assert!(matches!(view.state, RouteState::Sent { .. }), "{view:?}");
    let paid = f.sent_tx(&record.id);
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
    assert_ne!(paid.txid().to_string(), prepared.summary().txid);
    f.credit(44, EXPECTED);
    assert!(f.finishes(&record).is_err() && f.auto().is_empty(), "once");
    assert_eq!(f.sent_tx(&record.id), paid);
}
