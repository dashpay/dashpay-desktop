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
        self.engine.block_on(self.session.note_answered(txid));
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

/// Without an answer it asks in the end. One that comes after all takes the question
/// away, and the payment goes on by itself.
#[test]
fn a_payment_asks_when_no_answer_comes_in_time() {
    for approved in [false, true] {
        let when = format!("approved {approved}");
        let f = fixture(true);
        let (record, other) = f.beside_another(SHORT, approved);
        f.goes_online();
        f.assert_waits(&record, &when);
        std::thread::sleep(SHORT);
        f.assert_asks(&record, &when);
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

/// Without a peer in between it begins anew with the next one.
#[test]
fn the_wait_for_an_answer_begins_anew_after_the_peers_were_gone() {
    let (peer, at_most) = (Peer::new(), Duration::from_secs(6));
    let (f, record) = about_to_go(&[&peer], &Arc::default(), at_most.as_secs());
    f.another();
    let connected = |peers: &[&str]| {
        f.peers(peers);
        let now = f.session.sync_snapshot().unwrap().connected_peers;
        assert_eq!(now as usize, peers.len());
    };
    let begun = Instant::now();
    f.assert_waits(&record, "a peer");
    std::thread::sleep(Duration::from_secs(1));
    connected(&[]);
    std::thread::sleep(Duration::from_secs(2));
    connected(&[&peer.at.to_string()]);
    let again = Instant::now();
    f.assert_waits(&record, "a peer again");
    std::thread::sleep((at_most + Duration::from_millis(500)).saturating_sub(begun.elapsed()));
    f.assert_waits(&record, "the first time is over");
    std::thread::sleep((at_most + Duration::from_millis(500)).saturating_sub(again.elapsed()));
    f.assert_asks(&record, "in the end");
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
    let finish = || {
        let terms = (f.session).address_terms(f.wallet, FOREIGN, AMOUNT, None);
        let purpose = GrantPurpose::Payment {
            max_duffs: route_finish_cap(&record),
            payment: terms.unwrap().id,
        };
        let asked = Credential::Passphrase(b"pass phrase");
        let grant = (f.session.vault()).authorize(purpose, Some(&f.wallet.0), asked);
        let (id, grant) = (&record.id, grant.unwrap().id);
        let finish = (f.session).route_finish(f.wallet, id, grant, Vec::new());
        f.engine.block_on(finish)
    };
    assert!(finish().is_err(), "no other Dash");
    is_open("Finish refused");
    f.credit(43, EXPECTED);
    let view = finish().unwrap();
    assert!(matches!(view.state, RouteState::Sent { .. }), "{view:?}");
    let paid = f.sent_tx(&record.id);
    assert_eq!(paid_to(&paid, FOREIGN), AMOUNT);
    assert_ne!(paid.txid().to_string(), prepared.summary().txid);
    f.credit(44, EXPECTED);
    assert!(finish().is_err() && f.auto().is_empty(), "once");
    assert_eq!(f.sent_tx(&record.id), paid);
}
