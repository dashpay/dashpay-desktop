//! How long an answer about a restored transfer counts (`unfinished_auto`):
//! a proved "unused" until [`UNUSED_HOLDS`] after it was asked for, and what
//! ends it before.

use std::sync::{Barrier, mpsc};

use dashcore::Txid;
use dashcore::hashes::Hash;

use super::*;
use SpentRead::{Consumed, Remaining, Unread, Unspent};

const W: WalletId = WalletId([7; 32]);
const KIND: LockKindId = LockKindId::Shielded;
const MINUTE: Duration = Duration::from_secs(60);

fn at() -> OutPoint {
    OutPoint::new(Txid::from_byte_array([9; 32]), 0)
}

fn checks() -> (AutoChecks, Arc<KindChecks>) {
    let autos = AutoChecks::default();
    let checks = autos.of(W, KIND);
    (autos, checks)
}

/// A read asked now that shows `read`, kept as it is.
fn answer(checks: &KindChecks, read: SpentRead) {
    checks.note_restored(at(), read, read, checks.asks());
}

fn unused(checks: &KindChecks) -> bool {
    checks.unspent().contains(&at())
}

#[test]
fn reads_with_no_answer_do_not_stretch_the_proof() {
    let (_, checks) = checks();
    answer(&checks, Unspent);
    for minute in 1..=10 {
        checks.age(MINUTE);
        answer(&checks, Unread);
        assert!(unused(&checks), "{minute} minutes after the proof");
    }
    let left = checks.next_wakeup();
    assert!(left <= MINUTE, "a pass comes when it ends: {left:?}");
    checks.age(MINUTE);
    assert!(!unused(&checks), "11 minutes after the proof");
    answer(&checks, Unread);
    assert!(!unused(&checks), "and nothing brings it back");
}

#[test]
fn the_proof_counts_from_when_it_was_asked_for() {
    let (_, checks) = checks();
    let mut asked = checks.asks();
    asked.when.age(2 * MINUTE);
    checks.note_restored(at(), Unspent, Unspent, asked);
    checks.age(8 * MINUTE);
    assert!(unused(&checks));
    checks.age(MINUTE);
    assert!(!unused(&checks));
}

#[test]
fn an_hour_asleep_ends_the_proof() {
    let (_, checks) = checks();
    answer(&checks, Unspent);
    for when in checks.lock().unspent.values_mut() {
        when.boot = when.boot.map(|ms| ms - 3_600_000);
    }
    assert!(!unused(&checks));
    assert_eq!(checks.first_due(&[at()]), Some(at()), "asked about at once");
}

#[test]
fn without_a_boot_clock_nothing_stays_proved() {
    let (_, checks) = checks();
    answer(&checks, Unspent);
    for when in checks.lock().unspent.values_mut() {
        when.boot = None;
    }
    assert!(!unused(&checks));
    assert_eq!(checks.first_due(&[at()]), None, "not asked without a pause");
}

#[test]
fn a_proved_answer_replaces_the_proof() {
    for read in [Consumed, Remaining { credits: 5 }] {
        let (_, checks) = checks();
        answer(&checks, Unspent);
        answer(&checks, read);
        assert!(!unused(&checks), "{read:?}");
    }
}

#[test]
fn a_proved_answer_the_kind_does_not_keep_replaces_the_proof() {
    for read in [Unspent, Consumed, Remaining { credits: 5 }] {
        let (_, checks) = checks();
        answer(&checks, Unspent);
        checks.note_restored(at(), read, Unread, checks.asks());
        assert!(!unused(&checks), "{read:?}");
    }
}

#[test]
fn a_newer_proof_replaces_an_older_one() {
    let (_, checks) = checks();
    answer(&checks, Unspent);
    checks.age(10 * MINUTE);
    answer(&checks, Unspent);
    checks.age(10 * MINUTE);
    assert!(unused(&checks));
}

#[test]
fn an_older_proof_never_replaces_a_newer_one() {
    let (_, checks) = checks();
    let mut asked = checks.asks();
    asked.when.age(5 * MINUTE);
    answer(&checks, Unspent);
    checks.note_restored(at(), Unspent, Unspent, asked);
    checks.age(10 * MINUTE);
    assert!(unused(&checks));
}

#[test]
fn a_balance_that_moved_ends_the_proof_and_asks_at_once() {
    for silent in [false, true] {
        let (autos, checks) = checks();
        answer(&checks, Unspent);
        if silent {
            answer(&checks, Unread);
        }
        assert_eq!(checks.first_due(&[at()]), None);
        autos.balance_moved(W, KIND);
        assert!(!unused(&checks));
        assert_eq!(checks.first_due(&[at()]), Some(at()), "{silent}");
    }
}

#[test]
fn an_answer_asked_for_before_the_balance_moved_counts_for_nothing() {
    for read in [Unspent, Unread] {
        let (autos, checks) = checks();
        answer(&checks, Unspent);
        let asked = checks.asks();
        autos.balance_moved(W, KIND);
        checks.note_restored(at(), read, read, asked);
        assert!(!unused(&checks), "{read:?}");
    }
}

#[test]
fn a_lock_no_longer_listed_loses_its_proof() {
    let (_, checks) = checks();
    answer(&checks, Unspent);
    assert_eq!(checks.first_due(&[]), None);
    assert!(!unused(&checks));
}

#[test]
fn a_closed_wallet_and_another_session_know_nothing() {
    let (autos, checks) = checks();
    let other = WalletId([8; 32]);
    answer(&checks, Unspent);
    answer(&autos.of(other, KIND), Unspent);
    autos.forget(&W);
    assert!(!unused(&autos.of(W, KIND)));
    assert!(unused(&autos.of(other, KIND)), "the other wallet's stays");
    assert!(!unused(&AutoChecks::default().of(other, KIND)));
}

/// The balance moves right between the look at it and the keeping of the
/// answer: it waits for both, and then drops the answer.
#[test]
fn a_balance_cannot_move_between_the_look_and_the_keeping() {
    let (autos, checks) = checks();
    let autos = Arc::new(autos);
    let moving = Arc::clone(&autos);
    let (early, was_early) = mpsc::channel();
    *checks.between.lock().unwrap() = Some(Box::new(move || {
        let (moved, done) = mpsc::channel();
        std::thread::spawn(move || {
            moving.balance_moved(W, KIND);
            let _ = moved.send(());
        });
        let _ = early.send(done.recv_timeout(Duration::from_millis(300)).is_ok());
    }));
    answer(&checks, Unspent);
    let began = Instant::now();
    while checks.asks().moves == 0 {
        assert!(began.elapsed() < Duration::from_secs(30), "it never moved");
        std::thread::yield_now();
    }
    assert!(!unused(&checks), "an answer from before it moved");
    assert!(!was_early.recv().unwrap(), "it moved in between");
}

/// The same met by chance, whichever of the two comes first.
#[test]
fn a_balance_that_moves_as_an_answer_is_kept_drops_it() {
    const ROUNDS: usize = 20_000;
    let (autos, checks) = checks();
    let (start, end) = (Barrier::new(2), Barrier::new(2));
    let mut kept = 0;
    std::thread::scope(|s| {
        s.spawn(|| {
            for _ in 0..ROUNDS {
                start.wait();
                autos.balance_moved(W, KIND);
                end.wait();
            }
        });
        for _ in 0..ROUNDS {
            let asked = checks.asks();
            start.wait();
            checks.note_restored(at(), Unspent, Unspent, asked);
            end.wait();
            kept += usize::from(unused(&checks));
        }
    });
    assert_eq!(kept, 0, "answers from before the balance moved");
}
