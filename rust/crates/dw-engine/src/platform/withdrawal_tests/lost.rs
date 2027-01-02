//! A Disconnect of which nothing was heard, and the identity's writes after it.

use super::super::super::app_connect::pending_disconnects_for_identity;
use super::*;

const WAIT: u64 = 10 * 60;
const HOUR: u64 = 60 * 60;
const LATE: &str = "platform.unavailable";

/// A tenth of what a Disconnect may cost at most.
const SMALL: u64 = super::super::super::app_connect::DISCONNECT_FEE_BOUND / 10;

fn now() -> u64 {
    crate::events::unix_now()
}

impl World {
    fn next(&self) -> u64 {
        (self.net.state() & IDENTITY_NONCE_VALUE_FILTER) + 1
    }

    fn take(&self, credits: u64) -> Result<(), CreditsError> {
        let amount = WithdrawAmount::Credits { credits };
        self.withdraw(amount, &self.f.grant(4 * DASH)).map(drop)
    }

    /// The nonce a change of the keys would be signed at.
    fn key_change(&self) -> Result<u64, KeyChangeWaits> {
        let (s, wallet) = (&self.f.s, self.f.wallet);
        let at = (self.net.state(), 1);
        self.f.engine.block_on(async {
            let held = pending_disconnects_for_identity(s, wallet, id(ME)).await?;
            key_change_nonce(s, wallet, id(ME), 0, at, (held, None)).await
        })
    }
}

/// It holds for ten minutes by the clock, and where the clock says that it is yet to be
/// signed, or an older version stored no time, not at all. Mutants: take a time to come for
/// now; wait for one without a time.
#[test]
fn the_clock_makes_no_lost_disconnect_hold_longer() {
    for (at, holds) in [
        (now() - WAIT + 30, true),
        (now() - WAIT, false),
        (now() + HOUR, false),
        (0, false),
    ] {
        let w = World::new(10 * DASH);
        let first = w.next();
        w.lost_disconnect(first, at);
        w.net.answer(Answer::Applied { fee: FEE });
        let taken = w.take(DASH);
        assert_eq!(taken.is_err(), holds, "{at}");
        if !holds {
            assert_eq!(nonce_of(&w.net.sent()[0]), first);
        }
    }
}

/// Once another write of the wallet ran at its nonce it never runs, and nothing of it
/// stays, however small that was, whether the answer came or only the next try found that
/// it had. Mutants: keep it; drop it where the other one's result isn't known.
#[test]
fn a_lost_disconnect_goes_with_the_write_that_took_its_nonce() {
    for heard in [true, false] {
        let w = World::new(10 * DASH);
        w.lost_disconnect(w.next(), now() - WAIT);
        if heard {
            w.net.answer(Answer::Applied { fee: FEE });
            w.take(SMALL).unwrap();
        } else {
            w.net.answer(Answer::Pending);
            assert_eq!(
                w.take(SMALL).unwrap_err().code(),
                "platform.broadcast_unknown"
            );
            assert!(w.has_lost_disconnect());
            let sent = std::mem::take(&mut *w.net.pending.lock().unwrap());
            assert!(w.net.execute(&sent[0], FEE));
            let told = w.take(SMALL).unwrap_err();
            assert_eq!(told.code(), "credits.withdrawal_landed");
        }
        assert!(!w.has_lost_disconnect(), "{heard}");
    }
}

/// Keys enabled at its nonce, which leave the app's alone: it is dropped once a read shows
/// that nonce used, and the app is not taken for disconnected. Mutant: keep it.
#[test]
fn a_lost_disconnect_goes_with_keys_enabled_at_its_nonce() {
    use super::super::super::flows::KEY_UPDATE_CREDITS;
    let w = World::of(Fixture::with_keys(keys(false), 10 * DASH), 10 * DASH);
    w.f.net.nonces.lock().unwrap().insert(id(ME), (4, 9));
    w.lost_disconnect(5, now() - WAIT);
    w.f.enable_keys(&w.f.grant(KEY_UPDATE_CREDITS)).unwrap();
    assert_eq!(*w.f.net.add_keys_nonces.lock().unwrap(), [5]);
    assert!(!w.has_lost_disconnect());
}

/// On an answer from before what is known nothing is signed at its nonce, though that shows
/// it open; on a current one it is. Mutant: take it on any answer.
#[test]
fn a_lost_disconnects_nonce_is_taken_on_a_current_answer_alone() {
    let w = World::new(10 * DASH);
    let first = w.next();
    w.lost_disconnect(first, now() - WAIT);
    let before = w.net.snapshot();
    w.net.other_write(first + 1);
    w.learn(w.net.state());
    w.net.lag_for(before, READ_BACK_TRIES as u32);
    assert_eq!(w.take(DASH).unwrap_err().code(), LATE);
    assert!(w.net.sent().is_empty());
    w.net.answer(Answer::Applied { fee: FEE });
    w.take(DASH).unwrap();
    assert_eq!(nonce_of(&w.net.sent()[0]), first);
}

/// A Disconnect, a withdrawal and a transfer at one nonce, nothing heard of any: one of them
/// runs, whichever arrives first. The next withdrawal is told once: of the withdrawal by its
/// name, else that it can't be told. Then it goes on past them.
#[test]
fn of_three_at_one_nonce_one_runs() {
    for which in 0..3 {
        let w = World::new(20 * DASH);
        let first = w.next();
        w.lost_disconnect(first, now() - WAIT);
        w.net.answer(Answer::Pending);
        let unknown = "platform.broadcast_unknown";
        assert_eq!(w.take(DASH).unwrap_err().code(), unknown);
        w.age(WAIT as i64);
        let ask = WithdrawAmount::Credits { credits: 2 * DASH };
        let moved = w.transfer_to(&w.own(), ask, &w.f.grant(4 * DASH));
        assert_eq!(moved.unwrap_err().code(), unknown);
        let sent = std::mem::take(&mut *w.net.pending.lock().unwrap());
        assert_eq!(
            sent.iter().map(nonce_of).collect::<Vec<_>>(),
            [first, first]
        );
        match which {
            0 => w.net.other_write(first),
            n => assert!(w.net.execute(&sent[n - 1], FEE)),
        }
        for late in &sent {
            assert!(!w.net.execute(late, FEE), "no second one runs");
        }
        let told = match which {
            1 => "credits.withdrawal_landed",
            _ => "credits.earlier_unknown",
        };
        assert_eq!(w.take(3 * DASH).unwrap_err().code(), told, "{which}");
        w.net.answer(Answer::Applied { fee: FEE });
        w.take(3 * DASH).unwrap();
        assert_eq!(nonce_of(w.net.sent().last().unwrap()), first + 1);
    }
}

/// One that Platform is too far behind for is of a test network before it was started over,
/// once no answer about that can be as old; on mainnet, and before, it waits. Mutants: wait
/// for good; drop it on mainnet.
#[test]
fn a_restarted_test_network_forgets_a_lost_disconnect() {
    use crate::DashNetwork::{Mainnet, Testnet};
    for (network, ago, goes) in [
        (Testnet, HOUR, true),
        (Testnet, HOUR - 30, false),
        (Mainnet, HOUR, false),
    ] {
        let name = format!("{network:?} {ago}");
        let w = World::on(network, 10 * DASH);
        let next = w.next();
        w.lost_disconnect(next + 40, now() - ago);
        w.net.answer(Answer::Applied { fee: FEE });
        assert_eq!(w.key_change().ok(), goes.then_some(next), "{name}");
        assert_eq!(w.take(DASH).is_ok(), goes, "{name}");
    }
}
