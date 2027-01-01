//! A payment to another address of a person who may still get an earlier one at
//! their Shielded address (`earlier_payment.rs`, `KnownPayee`): a username's
//! Dash or Platform address, or a contact.

use std::time::Duration;

use tokio::time::Instant;

use super::super::abandoned_payment;
use super::super::earlier_payment::{self as earlier, Admitted, KnownPayee, LOOK, Payee};
use super::super::shielded::{EarlierState, PaymentArrival, ShieldOutcome};
use super::earlier::{
    ARRIVED, BOTH, By, Finds, Paid, answer, found, no_result, paid_to, pay, standing, tells,
    unanswered,
};
use super::unfinished::reopen;
use super::*;

/// Alice, and the earlier payments to her that the user was warned of.
struct To {
    payee: KnownPayee,
    accept_earlier: Vec<String>,
}

/// [`To`], her published Shielded address the stranger's where `published`.
fn known(published: bool, accepted: &[OutPoint]) -> To {
    To {
        payee: KnownPayee {
            identity: alice().identity,
            shielded: published.then(|| stranger().to_bech32m_string(Network::Regtest)),
            dash: None,
        },
        accept_earlier: accepted.iter().map(|at| at.txid.to_string()).collect(),
    }
}

fn parsed(fx: &Fixture, to: &To) -> Payee {
    to.payee.parse(&fx.s, &to.accept_earlier).unwrap()
}

/// Whether the wallet's own records ask for a look before `to` is paid.
fn asks(fx: &Fixture, lib: &Arc<FakeShielded>, to: &To) -> bool {
    let (wallet, to) = (fx.wallet, parsed(fx, to));
    run(fx, lib, move |s, _| async move {
        earlier::asks(&s, wallet, &to).await
    })
    .unwrap()
}

/// A payment to `to` at another address, up to where it is prepared.
fn admit(fx: &Fixture, lib: &Arc<FakeShielded>, to: &To) -> Result<Admitted, &'static str> {
    let (wallet, to) = (fx.wallet, parsed(fx, to));
    run(fx, lib, move |s, lib| async move {
        if !earlier::asks(&s, wallet, &to).await? {
            return Ok(Admitted::default());
        }
        earlier::admit_held(&s, wallet, &*lib, &to, Instant::now() + LOOK).await
    })
    .map_err(|e| e.code())
}

fn paid(fx: &Fixture, lib: &Arc<FakeShielded>, to: &To) -> Paid {
    admit(fx, lib, to).map(drop)
}

fn read(lib: &FakeShielded, at: OutPoint, now: SpentRead) {
    lib.spent_reads.lock().unwrap().insert(at, now);
}

/// It arrived, and a check found that.
fn arrives(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint) {
    read(lib, at, SpentRead::Consumed);
    let note = delivered(lib, at, 1);
    lib.sent.lock().unwrap().push(note);
    found(fx, lib, Finds::Check, at);
}

/// What an open payment to them asks doesn't depend on which of their addresses
/// the new one goes to.
#[test]
fn an_open_payment_stands_in_the_way_at_any_address() {
    for (now, code) in [
        (SpentRead::Unspent, "shielded.earlier_open"),
        (SpentRead::Consumed, "shielded.earlier_unconfirmed"),
        (SpentRead::Unread, "shielded.earlier_unchecked"),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, now);
        for published in [true, false] {
            let to = known(published, &[]);
            assert_eq!(paid(&fx, &lib, &to), Err(code), "published: {published}");
        }
        if now == SpentRead::Consumed {
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
            paid(&fx, &lib, &known(true, &[])).unwrap();
        }
    }
}

/// One made to the address alone counts as theirs once they are known to
/// publish it.
#[test]
fn a_payment_to_their_address_alone_counts_as_theirs() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    unanswered(&fx, &lib, false, SpentRead::Consumed);
    let unconfirmed = Err("shielded.earlier_unconfirmed");
    assert_eq!(paid(&fx, &lib, &known(true, &[])), unconfirmed);
    assert!(!asks(&fx, &lib, &known(false, &[])));
}

/// They are one person by every username, and as a contact: the identity
/// counts.
#[test]
fn a_person_is_their_identity() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    unanswered(&fx, &lib, true, SpentRead::Consumed);
    let mut to = known(false, &[]);
    assert_eq!(
        paid(&fx, &lib, &to),
        Err("shielded.earlier_unconfirmed"),
        "no username is named"
    );
    to.payee.identity = dpp::prelude::Identifier::new([0x42; 32])
        .to_string(dpp::platform_value::string_encoding::Encoding::Base58);
    let asked = lib.spent_asked.lock().unwrap().len();
    paid(&fx, &lib, &to).unwrap();
    assert!(!asks(&fx, &lib, &to), "somebody else");
    assert_eq!(lib.spent_asked.lock().unwrap().len(), asked);
}

/// Without an open payment to them, or one that they are to be told of, no
/// look is asked for: nothing waits, and no network is read.
#[test]
fn an_ordinary_payment_asks_for_no_look() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    assert!(!asks(&fx, &lib, &known(true, &[])), "none was ever made");
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    assert!(asks(&fx, &lib, &known(true, &[])));
    arrives(&fx, &lib, at);
    assert!(!asks(&fx, &lib, &known(true, &[])), "it arrived");
}

/// An arrival they had in doubt is told before the next payment to them at any
/// address, once.
#[test]
fn an_arrival_is_told_before_a_payment_at_any_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = no_result(&fx, &lib, true, SpentRead::Unspent);
    assert_eq!(tells(&fx), [at.txid]);
    arrives(&fx, &lib, at);
    for published in [true, false] {
        assert_eq!(paid(&fx, &lib, &known(published, &[])), ARRIVED);
    }
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    assert!(!asks(&fx, &lib, &known(true, &[])));
    for by in BOTH {
        pay(&fx, &lib, by, true, &[]).unwrap();
    }
}

/// "Send anyway" counts for the payments the warning showed. One that opened
/// since is asked about.
#[test]
fn send_anyway_counts_for_the_payments_shown() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    let by_address = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let open = Err("shielded.earlier_open");
    let to = known(true, &[at, by_address]);
    assert_eq!(paid(&fx, &lib, &to), open, "one is to be finished");
    pay(&fx, &lib, By::Shielded, false, &[at, by_address]).unwrap();
    let warned: Vec<_> = standing(&fx, &lib, true);
    let warn = |at: OutPoint| (at.txid, EarlierState::Warn);
    assert_eq!(warned, [warn(at), warn(by_address)]);
    assert_eq!(paid(&fx, &lib, &known(true, &[at])), open);
    assert_eq!(paid(&fx, &lib, &known(true, &[by_address])), open);
    paid(&fx, &lib, &known(true, &[at, by_address])).unwrap();
}

/// Where they are paid now isn't known: they may have left the address of the
/// earlier one, so nobody has to finish it before they are paid again.
#[test]
fn without_their_address_an_open_payment_warns() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    let wallet = fx.wallet;
    let state = |to: Option<String>| {
        let found = run(&fx, &lib, move |s, lib| async move {
            earlier::standing(&s, wallet, &*lib, to.as_deref(), Some(&alice())).await
        });
        (found.unwrap().into_iter())
            .map(|p| p.state)
            .collect::<Vec<_>>()
    };
    let theirs = stranger().to_bech32m_string(Network::Regtest);
    assert_eq!(state(Some(theirs)), [EarlierState::Finish]);
    assert_eq!(state(None), [EarlierState::Warn]);
    let open = Err("shielded.earlier_open");
    assert_eq!(paid(&fx, &lib, &known(false, &[])), open, "not warned");
    paid(&fx, &lib, &known(false, &[at])).unwrap();
}

/// Until it is prepared, no payment to a Shielded address starts, and one that
/// is being made asks for a look before it is in any record.
#[test]
fn the_look_holds_until_the_payment_is_prepared() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    let admitted = admit(&fx, &lib, &known(true, &[])).unwrap();
    let wallet = fx.wallet;
    let free = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, move |s, _| async move {
            let lock = pool::wallet_lock(&s, wallet);
            tokio::time::timeout(Duration::from_millis(50), lock.lock())
                .await
                .is_ok()
        })
    };
    assert!(!free(&lib));
    drop(admitted);
    assert!(free(&lib));

    let other = Fixture::new(0);
    let lib = real_rows(&other);
    assert!(!asks(&other, &lib, &known(false, &[])));
    let to = stranger().to_bech32m_string(Network::Regtest);
    let payee = alice();
    let making = earlier::Makes::to(&other.s, other.wallet, &to, Some(&payee));
    assert!(asks(&other, &lib, &known(false, &[])));
    drop(making);
    assert!(!asks(&other, &lib, &known(false, &[])));
}

/// While the wallet's record of its payments is still being read, a payment to
/// a person waits, and is refused in the end. Where it can't be read, it is
/// refused at once, whichever of their addresses it is to; and neither is an
/// answer that there is no earlier one.
#[test]
fn a_record_that_is_not_read_is_no_answer() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let to = stranger().to_bech32m_string(Network::Regtest);
    let wallet = fx.wallet;
    let admit = || {
        let to = parsed(&fx, &known(true, &[]));
        run(&fx, &lib, move |s, _| async move {
            earlier::admit_payee(&s, wallet, to).await.map(drop)
        })
        .map_err(|e| e.code())
    };
    assert_eq!(listed(&fx, &lib), Ok(0), "nobody was paid");
    admit().unwrap();
    fx.s.leases.unread_journal(true);
    for asked in [&admit as &dyn Fn() -> Paid, &|| listed(&fx, &lib).map(drop)] {
        let began = std::time::Instant::now();
        assert_eq!(asked(), Err("shielded.not_synced"));
        assert!(began.elapsed() >= LOOK);
    }
    fx.s.leases.unread_journal(false);
    assert_eq!(admit(), Err("shielded.earlier_unchecked"));
    assert_eq!(listed(&fx, &lib), Err("shielded.earlier_unchecked"));
    let shielded = run(&fx, &lib, move |s, lib| async move {
        let payee = alice();
        let admitted = earlier::admit(&s, wallet, &*lib, &to, Some(&payee), &[], true);
        admitted.await.map(drop)
    });
    assert!(shielded.is_err());
}

/// How many earlier payments to Alice the app is told of.
fn listed(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<usize, &'static str> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, _| async move {
        earlier::listed(&s, wallet, None, Some(alice())).await
    })
    .map(|found| found.len())
    .map_err(|e| e.code())
}

/// The same is asked whichever address the new payment is to.
#[test]
fn a_payment_that_may_be_theirs_warns_at_any_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    paid_to(&fx, at.txid, true, Some(Some("{")));
    for published in [false, true] {
        // They receive at another Shielded address by now.
        let now = published.then(|| payee().to_bech32m_string(Network::Regtest));
        let to = |accepted| {
            let mut to = known(false, accepted);
            to.payee.shielded = now.clone();
            to
        };
        let open = Err("shielded.earlier_open");
        assert_eq!(paid(&fx, &lib, &to(&[])), open);
        paid(&fx, &lib, &to(&[at])).unwrap();
    }
}

/// A payment to Alice's Shielded address, `approved` or not, that waits for its
/// turn behind `turn`.
struct Waits {
    fx: Fixture,
    lib: Arc<FakeShielded>,
    turn: tokio::sync::OwnedMutexGuard<()>,
    first: tokio::task::JoinHandle<Result<ShieldOutcome, ShieldedError>>,
}

fn waits(approved: bool) -> Waits {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let lock = pool::wallet_lock(&fx.s, fx.wallet);
    let turn = fx.engine.block_on(lock.lock_owned());
    let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
    let first = fx.s.rt.spawn(async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let quote = pool::payment_quote(&s, &*paying, &to, super::earlier::AMOUNT);
        let quote = quote.await.unwrap();
        // The approval of another payment is refused.
        let plan = quote.payment_plan.filter(|_| approved).or(Some([7; 32]));
        let grant = payment_grant(&s, wallet, quote.total_duffs, plan);
        let duffs = super::earlier::AMOUNT;
        let (amount, who) = (FundAmount::Duffs { duffs }, alice());
        let to = Some(&*to);
        pool::shield_from(
            &s,
            wallet,
            &*paying,
            amount,
            &grant,
            to,
            None,
            Some(&who),
            &[],
        )
        .await
    });
    let began = std::time::Instant::now();
    while !asks(&fx, &lib, &known(false, &[])) {
        assert!(began.elapsed() < Duration::from_secs(30), "it is not known");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(fx.s.leases.shield_payments(fx.wallet).is_empty());
    Waits {
        fx,
        lib,
        turn,
        first,
    }
}

/// One that still waits for another Shielded payment to end counts too, in no
/// record yet: the next one to the same person waits for both, and goes where
/// the first one is refused.
#[test]
fn a_payment_that_waits_for_its_turn_counts() {
    for approved in [true, false] {
        let Waits {
            fx,
            lib,
            turn,
            first,
        } = waits(approved);
        let payee = parsed(&fx, &known(false, &[]));
        let (s, wallet, looks) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
        let second = fx.s.rt.spawn(async move {
            let until = Instant::now() + Duration::from_secs(30);
            earlier::admit_held(&s, wallet, &*looks, &payee, until).await
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished(), "it waits");
        drop(turn);
        assert_eq!(fx.engine.block_on(first).unwrap().is_ok(), approved);
        let second = fx.engine.block_on(second).unwrap().map(drop);
        let open = second.map_err(|e| e.code());
        match approved {
            true => assert_eq!(open, Err("shielded.earlier_open")),
            false => assert_eq!(open, Ok(())),
        }
    }
}

/// So does one that waits for something else before its turn, with the wallet
/// free: the next one and Send's own look wait until it goes on or ends.
#[test]
fn a_payment_that_is_only_started_counts() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let to = stranger().to_bech32m_string(Network::Regtest);
    let who = alice();
    let started = earlier::Makes::to(&fx.s, fx.wallet, &to, Some(&who));
    let wallet = fx.wallet;
    let admit = |wait: Duration| {
        let (s, lib, payee) = (
            Arc::clone(&fx.s),
            Arc::clone(&lib),
            parsed(&fx, &known(false, &[])),
        );
        fx.s.rt.spawn(async move {
            earlier::admit_held(&s, wallet, &*lib, &payee, Instant::now() + wait).await
        })
    };
    let late = fx.engine.block_on(admit(Duration::from_millis(300)));
    let late = late.unwrap().map(drop).map_err(|e| e.code());
    assert_eq!(late, Err("shielded.earlier_unchecked"));
    let next = admit(Duration::from_secs(30));
    let (s, looks) = (Arc::clone(&fx.s), Arc::clone(&lib));
    let look = fx
        .s
        .rt
        .spawn(async move { earlier::standing(&s, wallet, &*looks, None, Some(&alice())).await });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!next.is_finished() && !look.is_finished(), "they wait");
    // To somebody else nothing waits.
    let bob = parsed(
        &fx,
        &To {
            payee: KnownPayee {
                identity: bob(),
                ..known(false, &[]).payee
            },
            accept_earlier: Vec::new(),
        },
    );
    let (s, looks) = (Arc::clone(&fx.s), Arc::clone(&lib));
    let until = Instant::now() + Duration::from_secs(5);
    let other = async move { earlier::admit_held(&s, wallet, &*looks, &bob, until).await };
    fx.engine.block_on(fx.s.rt.spawn(other)).unwrap().unwrap();
    drop(started);
    // It holds the wallet's lock until it is dropped, so it goes first.
    drop(fx.engine.block_on(next).unwrap().unwrap());
    assert_eq!(fx.engine.block_on(look).unwrap().unwrap().len(), 0);
}

/// Given up while it waits, it was never sent: nothing asks about it.
#[test]
fn a_payment_given_up_while_it_waits_is_none() {
    for closed in [false, true] {
        let Waits {
            mut fx,
            lib,
            turn,
            first,
        } = waits(true);
        if !closed {
            first.abort();
            assert!(fx.engine.block_on(first).unwrap_err().is_cancelled());
            // The other one still runs.
            assert!(!asks(&fx, &lib, &known(false, &[])));
            drop(turn);
        } else {
            first.abort();
            drop((turn, first));
            reopen(&mut fx, &lib);
        }
        assert!(!asks(&fx, &lib, &known(true, &[])));
        assert_eq!(listed(&fx, &lib), Ok(0));
        paid(&fx, &lib, &known(true, &[])).unwrap();
        assert!(fx.s.leases.shield_payments(fx.wallet).is_empty());
    }
}

/// Of two payments to the same person the second one waits for the first one,
/// and is refused if that one's result is unknown then, or once its look took
/// too long.
#[test]
fn a_payment_beside_one_being_made_waits_for_its_result() {
    for ends in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let hold = Arc::new(crate::coins::TestPause::default());
        *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
        *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
        let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
        let mut first = fx.s.rt.spawn(async move {
            let to = stranger().to_bech32m_string(Network::Regtest);
            let quote = pool::payment_quote(&s, &*paying, &to, super::earlier::AMOUNT);
            let quote = quote.await.unwrap();
            let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
            let amount = FundAmount::Duffs {
                duffs: super::earlier::AMOUNT,
            };
            let (to, payee) = (Some(&*to), Some(alice()));
            let (lib, payee) = (&*paying, payee.as_ref());
            pool::shield_from(&s, wallet, lib, amount, &grant, to, None, payee, &[]).await
        });
        assert!(hold.wait_reached(Duration::from_secs(30)));
        let to = known(false, &[]);
        assert!(asks(&fx, &lib, &to));
        let (s, looks, payee) = (Arc::clone(&fx.s), Arc::clone(&lib), parsed(&fx, &to));
        let second = fx.s.rt.spawn(async move {
            let until = Instant::now() + LOOK;
            earlier::admit_held(&s, wallet, &*looks, &payee, until).await
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished(), "it waits");
        if ends {
            hold.release.notify_one();
            fx.engine.block_on(&mut first).unwrap().unwrap();
        }
        let refused = fx.engine.block_on(second).unwrap().map(drop);
        let code = match ends {
            true => "shielded.earlier_open",
            false => "shielded.earlier_unchecked",
        };
        assert_eq!(refused.unwrap_err().code(), code);
        if !ends {
            hold.release.notify_one();
            fx.engine.block_on(&mut first).unwrap().unwrap();
        }
    }
}

/// An abandoned payment to them at a Dash address stands in the way at their
/// Shielded one too, from either balance.
#[test]
fn an_abandoned_payment_stands_in_the_way_from_either_balance() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        let left = fx.engine.block_on(async move {
            let key = dashcore::PublicKey::from_slice(&[2; 33]).unwrap();
            let to = Address::p2pkh(&key, Network::Regtest);
            abandoned_payment::left(&s, wallet, &alice().identity, &to, 7_000).await
        });
        assert_eq!(standing(&fx, &lib, true), [(left, EarlierState::Warn)]);
        assert_eq!(standing(&fx, &lib, false), [], "the address alone");
        let open = Err("shielded.earlier_open");
        assert_eq!(pay(&fx, &lib, by, true, &[]), open, "{by:?}");
        pay(&fx, &lib, by, true, &[OutPoint::new(left, 0)]).unwrap();
        assert_eq!(standing(&fx, &lib, true), [], "{by:?}: it went past");
    }
}

/// A payment by username from the Shielded balance waits for one from the Dash
/// wallet to them that was started first, and somebody else's doesn't.
#[test]
fn a_send_waits_for_the_one_started_before() {
    let fx = Fixture::new(0);
    let to = |identity: String| abandoned_payment::To {
        identity: Some(identity),
        ..Default::default()
    };
    let started = earlier::Makes::to(&fx.s, fx.wallet, "", Some(&alice()));
    let turn = |to: abandoned_payment::To| {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        (fx.s.rt).spawn(async move { earlier::turn_to(&s, wallet, &to).await.map(drop) })
    };
    fx.engine.block_on(turn(to(bob()))).unwrap().unwrap();
    let waits = turn(to(alice().identity));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!waits.is_finished(), "it did not wait");
    drop(started);
    fx.engine.block_on(waits).unwrap().unwrap();
}

/// Refused while the one started before is still made, it goes at the next try
/// once that one is done.
#[test]
fn a_send_refused_for_the_one_started_before_goes_after_it() {
    let fx = Fixture::new(0);
    let started = earlier::Makes::to(&fx.s, fx.wallet, "", Some(&alice()));
    let turn = || {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine.block_on(async move {
            let to = abandoned_payment::To {
                identity: Some(alice().identity),
                ..Default::default()
            };
            let turn = earlier::turn_to(&s, wallet, &to);
            let turn = tokio::time::timeout(60 * LOOK, turn).await;
            turn.expect("an answer").map(drop)
        })
    };
    assert_eq!(turn().unwrap_err().code(), "shielded.earlier_unchecked");
    drop(started);
    turn().unwrap();
}

/// "Send anyway" counts for the person who is paid: an arrival at somebody else
/// is told all the same, and nothing is noted for them.
#[test]
fn send_anyway_counts_for_the_person_paid() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = no_result(&fx, &lib, true, SpentRead::Unspent);
    let went = |identity: String| {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine.block_on(async move {
            let to = abandoned_payment::To {
                identity: Some(identity),
                ..Default::default()
            };
            let past = Default::default();
            super::super::payee_paid(&s, wallet, &to, &[at.txid], &past).await
        });
    };
    assert_eq!(tells(&fx), [at.txid]);
    went(bob());
    assert_eq!(tells(&fx), [at.txid], "it was not to them");
    went(alice().identity);
    assert_eq!(tells(&fx), []);

    let to_bob = To {
        payee: KnownPayee {
            identity: bob(),
            ..known(false, &[]).payee
        },
        ..known(false, &[at])
    };
    let (s, wallet, looks) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
    let payee = parsed(&fx, &to_bob);
    let until = Instant::now() + LOOK;
    let goes = async move { earlier::admit_held(&s, wallet, &*looks, &payee, until).await };
    drop(fx.engine.block_on(goes).unwrap());
    assert_eq!(tells(&fx), []);
}

fn bob() -> String {
    dpp::prelude::Identifier::new([0x42; 32])
        .to_string(dpp::platform_value::string_encoding::Encoding::Base58)
}
