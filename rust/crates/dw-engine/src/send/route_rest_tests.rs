//! What sends a two-step payment after an automatic attempt that found no peer.

use super::*;

const NO_PEER: &str = "SPV broadcast not sent: no connected peers";

/// What comes after an attempt that found no peer, or beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    Peer,
    Block,
    Dash,
    Unlock,
    AWhile,
}

impl Fixture {
    fn comes(&self, then: Then) {
        match then {
            Then::Nothing => {}
            Then::Peer => self.a_peer_comes(),
            Then::Block => self.session.hub.tracker().set_tip_height(1_009),
            Then::Dash => self.credit_elsewhere(61),
            Then::Unlock => self.relock_and_unlock(),
            Then::AWhile => std::thread::sleep(Duration::from_millis(5_200)),
        }
    }

    /// How many automatic attempts the events of a while bring.
    fn tries(&self) -> usize {
        (0..5).map(|_| self.auto().len()).sum()
    }
}

/// An attempt that found no peer brings no other by itself. A peer, a block,
/// Dash or a while does, also one that comes while it runs.
#[test]
fn a_payment_that_found_no_peer_goes_on_with_what_comes() {
    for then in [
        Then::Nothing,
        Then::Peer,
        Then::Block,
        Then::Dash,
        Then::AWhile,
    ] {
        goes_on_with(then, true);
    }
}

/// So does one an earlier version began, which no approval is held for, and with
/// an unlock as well.
#[test]
fn a_payment_an_earlier_version_began_goes_on_with_what_comes() {
    for then in [Then::Nothing, Then::Peer, Then::Unlock] {
        goes_on_with(then, false);
    }
}

fn goes_on_with(then: Then, approved: bool) {
    for beside in [false, true] {
        if beside && matches!(then, Then::Unlock | Then::AWhile) {
            continue;
        }
        let case = format!("{then:?}, beside it: {beside}, approved: {approved}");
        let f = fixture(true);
        f.relock_and_unlock();
        f.peers(&["127.0.0.1:19899"]);
        let record = if approved {
            let record = route_with_approval(&f, Credential::Passphrase(b"pass phrase"));
            f.credit_at(&record.own_address, 42, EXPECTED, true);
            assert!(!record.auto, "{case}");
            record
        } else {
            f.ready(true)
        };
        f.broadcast_refusing(NO_PEER);
        let (attempt, goes_on) = f.attempt(&record, By::Itself);
        if beside {
            f.comes(then);
        }
        goes_on();
        f.engine.block_on(attempt).unwrap().unwrap_err();
        if !beside {
            assert_eq!(f.tries(), 0, "{case}: nothing came");
            f.comes(then);
        }
        let more = usize::from(then != Then::Nothing);
        assert_eq!(f.tries(), more, "{case}");
        assert_eq!(f.reads(&record), ON_ITS_WAY, "{case}");
        assert_eq!(f.bound(&record.id), None);
        // Without an approval each attempt takes its part of the signing window.
        if then == Then::Peer && approved {
            f.accept_auto();
            assert_eq!(f.tries(), 0, "{case}: nobody knows of another peer yet");
            f.comes(then);
            assert_eq!(f.tries(), 1, "{case}");
            assert!(f.is_sent(&record) && f.auto().is_empty(), "{case}");
        }
    }
}

/// Finish beside an automatic pass that could send it, too: it goes out once.
#[test]
fn finish_beside_an_automatic_pass_sends_it_once() {
    for finish_first in [false, true] {
        let f = fixture(true);
        let record = authorized_route(&f, false);
        f.credit_at(&record.own_address, 42, EXPECTED, true);
        let net = Arc::new(Net::default());
        *f.session.route_auto.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let grant = f.payment_grant(FOREIGN, AMOUNT, route_finish_cap(&record));
        let (session, wallet, id) = (Arc::clone(&f.session), f.wallet, record.id.clone());
        let finish = async move { session.route_finish(wallet, &id, grant, vec![]).await };
        let session = Arc::clone(&f.session);
        let pass = async move { session.route_auto_finish().await };
        let (finish, pass) = f.engine.block_on(async {
            if finish_first {
                tokio::join!(finish, pass)
            } else {
                let (pass, finish) = tokio::join!(pass, finish);
                (finish, pass)
            }
        });
        // One of them sends it, and the other hears so or finds nothing to do.
        let by_pass = sent(&pass, &record.id);
        assert!(finish.is_ok() != by_pass, "{finish:?}, {pass:?}");
        if let Err(e) = finish {
            assert_eq!(refusal::<()>(Err(e)), "sent");
        }
        assert!(f.is_sent(&record) && f.auto().is_empty());
        assert_eq!(net.taken.lock().unwrap().len(), 1);
    }
}
