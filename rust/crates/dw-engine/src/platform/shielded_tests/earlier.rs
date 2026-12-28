//! A second payment to someone while the first one from the Dash wallet has
//! no result (`earlier_payment.rs`): what holds it, what the user is asked,
//! what an answer frees, and that nothing goes out on a refusal.

use std::time::Instant;

use super::super::earlier_payment::{self as earlier, LOOK};
use super::super::shielded::{EarlierState, PaymentArrival, ShieldPayee};
use super::*;

const AMOUNT: u64 = 1_000_000;

type Paid = Result<(), &'static str>;

/// Who pays, by which name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Dash,
    Shielded,
}

const BOTH: [By; 2] = [By::Dash, By::Shielded];

/// A payment of the stranger's address, `named` as alice's, once its approval
/// is given; what the engine refused it with. Its approval is used exactly
/// when it goes.
fn pay(fx: &Fixture, lib: &Arc<FakeShielded>, by: By, named: bool, accepted: &[OutPoint]) -> Paid {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let accepted: Vec<Txid> = accepted.iter().map(|at| at.txid).collect();
    lib.hooks.store(true, Ordering::SeqCst);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let sent = || lib.recipients.lock().unwrap().len() + lib.spent.lock().unwrap().len();
    let before = sent();
    let credits = fx.grant(10 * NOTE);
    let paid = run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let (grant, paid) = match by {
            By::Dash => {
                let quote = pool::payment_quote(&s, &*lib, &to, AMOUNT).await.unwrap();
                let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
                let amount = FundAmount::Duffs { duffs: AMOUNT };
                let payee = payee.as_ref();
                let paid = pool::shield_from(
                    &s,
                    wallet,
                    &*lib,
                    amount,
                    &grant,
                    Some(&to),
                    None,
                    payee,
                    &accepted,
                )
                .await;
                (grant, paid.map(drop))
            }
            By::Shielded => {
                let options = crate::platform::ShieldedSendOptions {
                    tip: payee,
                    accept_earlier: accepted.iter().map(Txid::to_string).collect(),
                    ..Default::default()
                };
                let to = (&*to, NOTE);
                let paid = pool::send(&s, wallet, &*lib, to, None, &credits, options).await;
                (credits, paid.map(drop))
            }
        };
        let unused = s.vault.grant_was_asked(&grant).is_ok();
        assert_eq!(unused, paid.is_err(), "the approval of {paid:?}");
        paid
    });
    assert_eq!(sent() - before, usize::from(paid.is_ok()), "{by:?}");
    if by == By::Shielded && paid.is_ok() {
        // As the library records a send.
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [0xa1; 32],
            created_at_ms: crate::events::unix_now() * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, Status::Pending)
        });
    }
    paid.map_err(|e| e.code())
}

/// A payment to the stranger's address, `named` as alice's, that went
/// unanswered, Platform's proved answer about its lock being `now`.
fn unanswered(fx: &Fixture, lib: &Arc<FakeShielded>, named: bool, now: SpentRead) -> OutPoint {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let at = run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let quote = pool::payment_quote(&s, &*lib, &to, AMOUNT).await.unwrap();
        let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
        let amount = FundAmount::Duffs { duffs: AMOUNT };
        // Whatever stands is accepted: these tests ask about what follows.
        let open = pool::open_shields(&*lib).await.unwrap();
        let open: Vec<_> = open.iter().map(|o| o.lock.outpoint.txid).collect();
        let paid = pool::shield_from(
            &s,
            wallet,
            &*lib,
            amount,
            &grant,
            Some(&to),
            None,
            payee.as_ref(),
            &open,
        )
        .await
        .unwrap();
        let locks = lib.shield_locks().await;
        (locks.iter().map(|l| l.outpoint))
            .find(|at| at.txid.to_string() == paid.txid)
            .unwrap()
    });
    lib.spent_reads.lock().unwrap().insert(at, now);
    at
}

fn standing(fx: &Fixture, lib: &Arc<FakeShielded>, named: bool) -> Vec<(Txid, EarlierState)> {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let found = run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, &to, payee.as_ref()).await
    });
    (found.unwrap().into_iter())
        .map(|p| (p.txid.parse().unwrap(), p.state))
        .collect()
}

fn answer(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    at: OutPoint,
    arrived: bool,
) -> Result<PaymentArrival, &'static str> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        earlier::answer(&s, wallet, &*lib, &at.txid.to_string(), arrived).await
    })
    .map_err(|e| e.code())
}

/// What is kept of the answers to the payment by `at`.
fn kept(fx: &Fixture, at: OutPoint) -> Option<String> {
    let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
    fx.engine
        .block_on(async move {
            s.appdb_op(move |db| db.setting(&scope, &format!("said:{}", at.txid)))
                .await
        })
        .unwrap()
}

fn silent(lib: &FakeShielded) {
    lib.spent_hangs.store(true, Ordering::SeqCst);
    lib.sync_success.store(false, Ordering::SeqCst);
}

/// With no earlier payment to them nothing is asked of Platform, and nothing
/// waits: two payments in a row go as they did.
#[test]
fn two_payments_in_a_row_ask_for_nothing() {
    for (named, by) in [false, true].into_iter().flat_map(|n| BOTH.map(|b| (n, b))) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        pay(&fx, &lib, By::Dash, named, &[]).unwrap();
        assert_eq!(standing(&fx, &lib, named), []);
        pay(&fx, &lib, by, named, &[]).unwrap();
        assert!(lib.spent_asked.lock().unwrap().is_empty(), "{by:?}");
        assert_eq!(lib.syncs.load(Ordering::SeqCst), 0, "{by:?}");
    }
}

/// Its Dash used and nothing to show that it arrived: both balances wait for
/// the user's word, by address and by username, and a warning does not do.
#[test]
fn a_used_payment_asks_before_the_next_one() {
    for (named, by) in [false, true].into_iter().flat_map(|n| BOTH.map(|b| (n, b))) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        assert_eq!(
            standing(&fx, &lib, named),
            [(at.txid, EarlierState::Unconfirmed)]
        );
        let refused = Err("shielded.earlier_unconfirmed");
        assert_eq!(pay(&fx, &lib, by, named, &[]), refused);
        assert_eq!(pay(&fx, &lib, by, named, &[at]), refused);
    }
}

/// Either answer frees the person for both balances, moves and settles
/// nothing, survives a lost connection, and a later one is added to it.
#[test]
fn an_answer_frees_the_person_and_settles_nothing() {
    for (named, arrived) in [false, true]
        .into_iter()
        .flat_map(|n| [(n, true), (n, false)])
    {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        assert_eq!(answer(&fx, &lib, at, !arrived), Ok(PaymentArrival::Said));
        assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        let said: Vec<serde_json::Value> = serde_json::from_str(&kept(&fx, at).unwrap()).unwrap();
        let said: Vec<_> = said.iter().map(|a| a["arrived"].clone()).collect();
        assert_eq!(said, [arrived, !arrived, arrived], "each stays on record");
        assert!(lib.settles.lock().unwrap().is_empty());
        let wallet = fx.wallet;
        let status = run(&fx, &lib, move |s, lib| async move {
            let status = pool::status(&*lib).await.unwrap();
            pool::marked_status(&s, wallet, status).await.unwrap()
        });
        assert_eq!(status.pending_shields.len(), 1, "still open");
        assert_eq!(status.pending_shields[0].said.unwrap().arrived, arrived);

        silent(&lib);
        let on_record = kept(&fx, at);
        let unchecked = Err("shielded.earlier_unchecked");
        assert_eq!(answer(&fx, &lib, at, !arrived), unchecked, "a new look");
        assert_eq!(kept(&fx, at), on_record);
        let asked = lib.spent_asked.lock().unwrap().len();
        assert_eq!(standing(&fx, &lib, named), []);
        for by in BOTH {
            pay(&fx, &lib, by, named, &[]).unwrap();
        }
        assert_eq!(lib.spent_asked.lock().unwrap().len(), asked, "asks no one");
    }
}

/// A used payment beside an equal one whose own note isn't known stays open,
/// and is asked about like any other: the user's word frees the person for
/// both balances.
#[test]
fn a_payment_whose_note_is_not_told_apart_can_be_answered() {
    for (named, arrived) in [false, true]
        .into_iter()
        .flat_map(|n| [(n, true), (n, false)])
    {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        pay(&fx, &lib, By::Dash, named, &[]).unwrap();
        let first = lib.funded.lock().unwrap().last().unwrap().outpoint;
        let note = delivered(&lib, first, 2);
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [2; 32],
            created_at_ms: 1,
            counterparty: Some(note.recipient.clone()),
            note_cmxs: vec![note.cmx],
            ..entry(Kind::Sent, note.value, Status::Confirmed)
        });
        lib.sent.lock().unwrap().push(note);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        let note = delivered(&lib, at, 3);
        lib.sent.lock().unwrap().push(note);
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(pending_of(&fx, &lib).len(), 1, "set up");

        let unconfirmed = [(at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, named), unconfirmed);
        for by in BOTH {
            let refused = Err("shielded.earlier_unconfirmed");
            assert_eq!(pay(&fx, &lib, by, named, &[]), refused, "{by:?}");
        }
        assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        assert_eq!(standing(&fx, &lib, named), []);
        for by in BOTH {
            pay(&fx, &lib, by, named, &[]).unwrap();
        }
    }
}

/// No answer is taken of a payment that is not proved used, or where that
/// can't be asked, and one whose note is there needs none.
#[test]
fn an_answer_needs_a_look_of_its_own() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    for arrived in [true, false] {
        assert_eq!(answer(&fx, &lib, at, arrived), Err("shielded.earlier_open"));
    }
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Unread);
    assert_eq!(
        answer(&fx, &lib, at, false),
        Err("shielded.earlier_unchecked")
    );
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    lib.sync_success.store(false, Ordering::SeqCst);
    assert_eq!(
        answer(&fx, &lib, at, false),
        Err("shielded.earlier_unchecked")
    );
    assert_eq!(kept(&fx, at), None);

    lib.sync_success.store(true, Ordering::SeqCst);
    let (note, scanned) = (delivered(&lib, at, 1), Arc::clone(&lib));
    *lib.on_sync.lock().unwrap() = Some(Box::new(move || {
        scanned.sent.lock().unwrap().push(note);
    }));
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Shown));
    assert_eq!(kept(&fx, at), None);
    pay(&fx, &lib, By::Dash, true, &[]).unwrap();
}

/// A note linked to the payment shows that it arrived, also where a stop kept
/// it from being settled.
#[test]
fn a_linked_payment_needs_no_answer() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    let key = (
        format!("shield-dispatch:{}", fx.wallet),
        format!("activity:{}", at.txid),
    );
    fx.engine
        .block_on(fx.s.appdb_op(move |db| db.set_setting_durable(&key.0, &key.1, Some("1"))))
        .unwrap();
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Shown));
    assert_eq!(kept(&fx, at), None);
    for by in BOTH {
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// Finish signs nothing for a payment that was answered for: its Dash is used.
#[test]
fn an_answered_payment_cannot_be_finished() {
    for arrived in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
        assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        let paid = lib.recipients.lock().unwrap().len();
        let wallet = fx.wallet;
        let state = run(&fx, &lib, move |s, lib| async move {
            let status = pool::status(&*lib).await.unwrap();
            let status = pool::marked_status(&s, wallet, status).await.unwrap();
            let grant = payment_grant(&s, wallet, 1, status.pending_shields[0].payment_plan);
            let txid = at.txid.to_string();
            pool::resume(&s, wallet, &*lib, &txid, &grant)
                .await
                .unwrap()
                .state
        });
        assert_eq!(state, ShieldState::ConsumptionUnknown);
        assert_eq!(lib.recipients.lock().unwrap().len(), paid);
    }
}

/// Who finds a note first: the payment, Send's own look before it, or the
/// background check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finds {
    Payment,
    Look,
    Check,
}

const FINDS: [Finds; 3] = [Finds::Payment, Finds::Look, Finds::Check];

fn found(fx: &Fixture, lib: &Arc<FakeShielded>, by: Finds, at: OutPoint) {
    match by {
        Finds::Payment => return,
        Finds::Look => assert_eq!(standing(fx, lib, false), []),
        Finds::Check => checked_open(fx, lib, &Arc::default()),
    }
    assert!(lib.settles.lock().unwrap().contains(&at.txid), "{by:?}");
}

/// The note turns up after "It didn't arrive": the next payment is refused,
/// whoever found the note, with nothing asked of the network, until the user
/// was shown that: a refusal nobody saw is none. After "It arrived" it goes at
/// once. The last answer counts.
#[test]
fn a_note_that_turns_up_refuses_the_next_one() {
    let cases = [false, true]
        .into_iter()
        .flat_map(|a| BOTH.map(|b| (a, b)))
        .flat_map(|(a, b)| FINDS.map(|f| (a, b, f)));
    for (arrived, by, finds) in cases {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
        for said in [!arrived, arrived] {
            assert_eq!(answer(&fx, &lib, at, said), Ok(PaymentArrival::Said));
        }
        silent(&lib);
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        found(&fx, &lib, finds, at);
        if !arrived {
            for _ in 0..2 {
                assert_eq!(
                    pay(&fx, &lib, by, false, &[]),
                    Err("shielded.earlier_arrived"),
                    "{finds:?}"
                );
            }
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        }
        pay(&fx, &lib, by, false, &[]).unwrap();
        assert!(lib.settles.lock().unwrap().contains(&at.txid));
    }
}

/// It may still go through. A payment to the address goes once the user was
/// warned of this one; a username waits for its Finish, until a payment to
/// the person was made since.
#[test]
fn an_unused_payment_warns_an_address_and_holds_a_username() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        let warn = [(at.txid, EarlierState::Warn)];
        let open = Err("shielded.earlier_open");
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [0xa2; 32],
            created_at_ms: crate::events::unix_now() * 1_000,
            counterparty: Some(stranger().to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, Status::Failed)
        });
        let finish = [(at.txid, EarlierState::Finish)];
        assert_eq!(standing(&fx, &lib, true), finish, "a failed one is none");
        assert_eq!(pay(&fx, &lib, by, true, &[at]), open, "a username");
        assert_eq!(standing(&fx, &lib, false), warn);
        assert_eq!(pay(&fx, &lib, by, false, &[]), open);
        let other = OutPoint::new(Txid::from_byte_array([9; 32]), 0);
        assert_eq!(
            pay(&fx, &lib, by, false, &[other]),
            open,
            "warned of another"
        );
        pay(&fx, &lib, by, false, &[at]).unwrap();

        // Finishing it would pay them twice now.
        assert_eq!(standing(&fx, &lib, true), warn, "{by:?}");
        assert_eq!(pay(&fx, &lib, By::Dash, true, &[]), open);
        pay(&fx, &lib, By::Dash, true, &[at]).unwrap();
    }
}

/// Its Dash gets used between the warning and the approval's use: the warning
/// is worth nothing then.
#[test]
fn a_warning_ends_once_the_dash_is_used() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        let warn = [(at.txid, EarlierState::Warn)];
        assert_eq!(standing(&fx, &lib, false), warn);
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        let refused = Err("shielded.earlier_unconfirmed");
        assert_eq!(pay(&fx, &lib, by, false, &[at]), refused);
        // The answer, too, looks for itself.
        assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// No proved answer refuses and keeps nothing, and several payments wait
/// together, not one after the other.
#[test]
fn a_look_without_an_answer_refuses_after_one_wait() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let open = [0; 3].map(|_| unanswered(&fx, &lib, false, SpentRead::Unspent));
        lib.spent_hangs.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let refused = Err("shielded.earlier_unchecked");
        assert_eq!(pay(&fx, &lib, by, false, &open), refused);
        assert!(began.elapsed() >= LOOK && began.elapsed() < LOOK * 2);
        lib.spent_hangs.store(false, Ordering::SeqCst);

        // Used, and the scan that would show its arrival can't run.
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(open[1], SpentRead::Consumed);
        lib.sync_success.store(false, Ordering::SeqCst);
        assert_eq!(pay(&fx, &lib, by, false, &open), refused);
        lib.sync_success.store(true, Ordering::SeqCst);
        let states: Vec<_> = standing(&fx, &lib, false);
        assert_eq!(states[1], (open[1].txid, EarlierState::Unconfirmed));
        let warn = EarlierState::Warn;
        assert_eq!(
            [states[0], states[2]],
            [(open[0].txid, warn), (open[2].txid, warn)]
        );
    }
}

/// An answer that does not read is none, so the question comes again.
#[test]
fn an_answer_that_does_not_read_is_asked_again() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
    fx.engine
        .block_on(async move {
            let key = format!("said:{}", at.txid);
            s.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("{")))
                .await
        })
        .unwrap();
    assert_eq!(
        standing(&fx, &lib, false),
        [(at.txid, EarlierState::Unconfirmed)]
    );
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    assert_eq!(standing(&fx, &lib, false), []);
}

/// An answer takes no payment out of the count: one new note is not enough
/// for two, whatever was said of one of them.
#[test]
fn an_answer_settles_no_other_payment() {
    for arrived in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let first = unanswered(&fx, &lib, false, SpentRead::Consumed);
        assert_eq!(answer(&fx, &lib, first, arrived), Ok(PaymentArrival::Said));
        let second = unanswered(&fx, &lib, false, SpentRead::Consumed);
        let note = delivered(&lib, first, 1);
        lib.sent.lock().unwrap().push(note);
        checked_open(&fx, &lib, &Arc::default());
        assert!(lib.settles.lock().unwrap().is_empty(), "said {arrived}");
        assert_eq!(
            standing(&fx, &lib, false),
            [(second.txid, EarlierState::Unconfirmed)]
        );
    }
}

/// Answered for, then a payment from Shielded has no result: the Dash wallet
/// waits for that one, as it could pay the person twice.
#[test]
fn an_open_shielded_payment_holds_the_dash_wallet_after_an_answer() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    lib.unresolved.lock().unwrap().push(UnresolvedSpend {
        activity_id: "ab".repeat(32),
        transition: "cd".repeat(32),
        attempts: 1,
    });
    assert_eq!(
        pay(&fx, &lib, By::Dash, false, &[]),
        Err("shielded.spend_pending")
    );
    lib.unresolved.lock().unwrap().clear();
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
}

/// What is kept of the wallet's payments, by key, the id of the only one's step
/// and of its lock left out.
fn marks(fx: &Fixture) -> Vec<String> {
    let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
    let marks = fx.engine.block_on(async move {
        s.appdb_op(move |db| db.settings_with_prefix(&scope, ""))
            .await
    });
    let name = |key: String| match key.split_once(':') {
        Some((kind, _)) => kind.to_owned(),
        None => "recipient".to_owned(),
    };
    let mut marks: Vec<_> = marks.unwrap().into_iter().map(|(k, _)| name(k)).collect();
    marks.sort_unstable();
    marks
}

/// Leaves of the wallet's payment by `txid` what a version kept that did not
/// mark the sending of one, `before` where it kept the notes sent before it.
fn as_an_older_version(fx: &Fixture, txid: Txid, before: bool) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine.block_on(async move {
        let step = s.leases.shield_payment_step(wallet, txid).unwrap().unwrap();
        s.appdb_op(move |db| {
            let scope = format!("shield-dispatch:{wallet}");
            let mut gone = vec![format!("sending:{txid}"), earlier::marked_key(&step)];
            if !before {
                gone.push(super::super::shield_used::before_key(&step));
            }
            for key in gone {
                db.set_setting_durable(&scope, &key, None)?;
            }
            let local = dw_appdb::local_scope(&wallet.to_string());
            db.set_setting_durable(&local, &format!("shielded.shield_unknown.{txid}"), None)
        })
        .await
        .unwrap();
    });
}

/// A payment to the stranger as alice that stays without a proof of its lock.
fn unproved(fx: &Fixture, lib: &Arc<FakeShielded>) -> Txid {
    let wallet = fx.wallet;
    *lib.fund_end.lock().unwrap() = Some(FundEnd::ProofTimeout);
    run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        let quote = pool::payment_quote(&s, &*lib, &to, AMOUNT).await.unwrap();
        let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
        let (amount, payee) = (FundAmount::Duffs { duffs: AMOUNT }, alice());
        let paid = pool::shield_from(
            &s,
            wallet,
            &*lib,
            amount,
            &grant,
            Some(&to),
            None,
            Some(&payee),
            &[],
        );
        let paid = paid.await.unwrap();
        assert_eq!(paid.state, ShieldState::ProofWaiting);
        paid.txid.parse().unwrap()
    })
}

/// An older version did not keep which of its payments were sent: Platform is
/// asked about each of them, and none goes unsaid.
#[test]
fn a_payment_of_an_older_version_may_have_been_sent() {
    use EarlierState::{Finish, Unchecked, Unconfirmed, Warn};
    for (before, named) in [(false, false), (false, true), (true, false), (true, true)] {
        for (now, state, refusal) in [
            (Some(SpentRead::Unspent), None, "shielded.earlier_open"),
            (
                Some(SpentRead::Consumed),
                Some(Unconfirmed),
                "shielded.earlier_unconfirmed",
            ),
            (None, Some(Unchecked), "shielded.earlier_unchecked"),
        ] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, named, now.unwrap_or(SpentRead::Unread));
            as_an_older_version(&fx, at.txid, before);
            let kept = [(before, "before"), (named, "payee"), (true, "recipient")];
            let kept: Vec<_> = (kept.into_iter())
                .filter_map(|(kept, key)| kept.then_some(key))
                .collect();
            assert_eq!(marks(&fx), kept);
            if now.is_none() {
                silent(&lib);
            }
            let case = format!("{before} {named} {now:?}");
            let state = state.unwrap_or(if named { Finish } else { Warn });
            assert_eq!(standing(&fx, &lib, named), [(at.txid, state)], "{case}");
            for by in BOTH {
                assert_eq!(
                    pay(&fx, &lib, by, named, &[]),
                    Err(refusal),
                    "{case} {by:?}"
                );
            }
            if state == Warn {
                pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
            }
        }
    }
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let txid = unproved(&fx, &lib);
    as_an_older_version(&fx, txid, true);
    let lock = OutPoint::new(txid, 0);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(lock, SpentRead::Unspent);
    assert_eq!(standing(&fx, &lib, false), [(txid, Warn)]);
}

/// The app stops before a payment is marked as being sent, or after it and
/// before its hand-over: only the second may have been sent.
#[test]
fn a_stop_around_the_hand_over() {
    use EarlierState::Warn;
    for marked in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let hold = Arc::new(crate::coins::TestPause::default());
        let held = match marked {
            true => &lib.apply_hold,
            false => &lib.owns_hold,
        };
        *held.lock().unwrap() = Some(Arc::clone(&hold));
        let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
        let task = fx.s.rt.spawn(async move {
            let to = stranger().to_bech32m_string(Network::Regtest);
            pay_from_core(&s, wallet, &paying, &to).await
        });
        assert!(hold.wait_reached(Duration::from_secs(30)));
        task.abort();
        let _ = fx.engine.block_on(task);
        *held.lock().unwrap() = None;
        let given = lib.recipients.lock().unwrap().len();
        assert_eq!(given, usize::from(marked), "what the library was given");
        let sending: &[_] = if marked { &["sending"] } else { &[] };
        assert_eq!(
            marks(&fx),
            [&["before", "marked", "recipient"], sending].concat()
        );

        let at = lib.funded.lock().unwrap()[0].outpoint;
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Unspent);
        let open: &[_] = if marked { &[(at.txid, Warn)] } else { &[] };
        assert_eq!(standing(&fx, &lib, false), open);
        let paid = pay(&fx, &lib, By::Shielded, false, &[]);
        assert_eq!(paid.is_err(), marked, "{paid:?}");
    }
}

/// A mark that can't be written stops the payment: with its recipient's before
/// the lock is made, as it is sent before anything of it is.
#[test]
fn a_payment_that_cannot_be_marked_is_not_sent() {
    for key in ["marked:", "sending:"] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        rusqlite::Connection::open(fx.s.data_dir().join("app.sqlite"))
            .unwrap()
            .execute_batch(&format!(
                "CREATE TRIGGER no_mark BEFORE INSERT ON settings_kv \
                 WHEN NEW.key LIKE '{key}%' BEGIN SELECT RAISE(FAIL, 'injected'); END;"
            ))
            .unwrap();
        let wallet = fx.wallet;
        let paid = run(&fx, &lib, move |s, lib| async move {
            let to = stranger().to_bech32m_string(Network::Regtest);
            let quote = pool::payment_quote(&s, &*lib, &to, AMOUNT).await.unwrap();
            let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
            let amount = FundAmount::Duffs { duffs: AMOUNT };
            pool::shield_from(
                &s,
                wallet,
                &*lib,
                amount,
                &grant,
                Some(&to),
                None,
                None,
                &[],
            )
            .await
        });
        assert!(lib.recipients.lock().unwrap().is_empty(), "{key} {paid:?}");
        match key {
            "marked:" => {
                assert!(paid.is_err());
                assert!(lib.funded.lock().unwrap().is_empty(), "no lock was made");
            }
            _ => {
                let state = paid.unwrap().state;
                assert!(matches!(state, ShieldState::NotApplied { .. }), "{state:?}");
                assert_eq!(standing(&fx, &lib, false), [], "it was never sent");
            }
        }
    }
}

/// A payment that waits for its proof was never sent: as before, a username
/// waits for its Finish, and the address is paid from Shielded. One whose
/// sending the app did not see end may have gone.
#[test]
fn a_payment_never_sent_holds_only_a_username() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let wallet = fx.wallet;
    let txid = unproved(&fx, &lib);
    assert_eq!(standing(&fx, &lib, false), []);
    let finish = EarlierState::Finish;
    assert_eq!(standing(&fx, &lib, true), [(txid, finish)]);
    assert!(lib.spent_asked.lock().unwrap().is_empty(), "nothing to ask");
    assert_eq!(
        pay(&fx, &lib, By::Shielded, true, &[]),
        Err("shielded.earlier_open")
    );

    let s = Arc::clone(&fx.s);
    let known = fx
        .engine
        .block_on(async move { earlier::note_sending(&s, wallet, txid).await });
    assert_eq!(known.ok(), Some(false));
    let warn = EarlierState::Warn;
    assert_eq!(standing(&fx, &lib, false), [(txid, warn)]);
    assert_eq!(
        pay(&fx, &lib, By::Shielded, false, &[]),
        Err("shielded.earlier_open")
    );
}

/// The mark of a payment being sent stands while its result is not known, and
/// only then.
#[test]
fn a_payment_is_marked_while_it_is_sent() {
    for (applied, marked) in [
        (Ok(Applied::Done), false),
        (Ok(Applied::Unknown), true),
        (Err(PlatformError::Unavailable), false),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let (wallet, case) = (fx.wallet, format!("{applied:?}"));
        *lib.applies.lock().unwrap() = Some(applied);
        let left = run(&fx, &lib, move |s, lib| async move {
            let to = stranger().to_bech32m_string(Network::Regtest);
            pay_from_core(&s, wallet, &lib, &to).await;
            let scope = format!("shield-dispatch:{wallet}");
            s.appdb_op(move |db| db.settings_with_prefix(&scope, "sending:"))
                .await
                .unwrap()
                .len()
        });
        assert_eq!(left, usize::from(marked), "{case}");
    }
}

/// A later try that was refused before it signed says nothing of the one
/// before, which may have been sent.
#[test]
fn a_refused_retry_leaves_the_mark() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    *lib.applies.lock().unwrap() = Some(Err(PlatformError::Unavailable));
    let wallet = fx.wallet;
    let (state, left) = run(&fx, &lib, move |s, lib| async move {
        let status = pool::status(&*lib).await.unwrap();
        let status = pool::marked_status(&s, wallet, status).await.unwrap();
        let grant = payment_grant(&s, wallet, 1, status.pending_shields[0].payment_plan);
        let txid = at.txid.to_string();
        let again = pool::resume(&s, wallet, &*lib, &txid, &grant).await;
        let (scope, key) = (
            format!("shield-dispatch:{wallet}"),
            format!("sending:{txid}"),
        );
        let left = s.appdb_op(move |db| db.setting(&scope, &key)).await;
        (again.unwrap().state, left.unwrap())
    });
    assert!(matches!(state, ShieldState::NotApplied { .. }), "{state:?}");
    assert!(left.is_some());
}

/// Platform refused it after a penalty: it delivered nothing, and holds
/// nobody, also with no answer from the network.
#[test]
fn a_refused_payment_holds_nobody() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let left = SpentRead::Remaining { credits: 5_000_000 };
    let at = unanswered(&fx, &lib, false, left);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        record_remaining(&s, wallet, LockKindId::Shielded, at, 5_000_000).await;
    });
    silent(&lib);
    assert_eq!(standing(&fx, &lib, true), []);
    for by in BOTH {
        pay(&fx, &lib, by, true, &[]).unwrap();
    }
}

/// What a look sees of a rest is kept, and the pages hear of it once: once
/// that is used up too, nobody is asked whether the refused payment arrived.
#[test]
fn a_look_keeps_the_rest_it_saw() {
    for named in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let left = SpentRead::Remaining { credits: 5_000_000 };
        let at = unanswered(&fx, &lib, named, left);
        let marks = &fx.s.hub.pump.platform_marks;
        *marks.lock().unwrap() = Some(Vec::new());
        assert_eq!(standing(&fx, &lib, named), []);
        let heard = [(fx.wallet, [crate::PlatformChange::Shielded].into())];
        assert_eq!(marks.lock().unwrap().as_deref(), Some(&heard[..]));
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        assert_eq!(standing(&fx, &lib, named), [], "named: {named}");
        assert_eq!(marks.lock().unwrap().as_deref(), Some(&heard[..]));
        for by in BOTH {
            pay(&fx, &lib, by, named, &[]).unwrap();
        }
    }
}

/// Another person's payment holds nobody else; the same person's does under a
/// new address, by the username's identity.
#[test]
fn only_a_payment_to_the_same_person_counts() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let wallet = fx.wallet;
    let at = unanswered(&fx, &lib, true, SpentRead::Consumed);
    let elsewhere = move |who: Option<ShieldPayee>| {
        run(&fx, &lib, move |s, lib| async move {
            let to = payee().to_bech32m_string(Network::Regtest);
            earlier::standing(&s, wallet, &*lib, &to, who.as_ref()).await
        })
        .unwrap()
    };
    let bob = ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x42; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: None,
    };
    assert_eq!(elsewhere(None).len(), 0);
    assert_eq!(elsewhere(Some(bob)).len(), 0);
    let hers = elsewhere(Some(alice()));
    assert_eq!(hers.len(), 1);
    assert_eq!(hers[0].txid, at.txid.to_string());
    assert_eq!(hers[0].duffs.map(|d| d > AMOUNT), Some(true));
}

/// The user was warned that it may still go through, and it arrived before
/// the new one was sent: that is refused, whoever found the note.
#[test]
fn a_warned_payment_that_arrives_refuses_the_new_one() {
    for (by, finds) in BOTH.into_iter().flat_map(|b| FINDS.map(|f| (b, f))) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        assert_eq!(standing(&fx, &lib, false), [(at.txid, EarlierState::Warn)]);
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        found(&fx, &lib, finds, at);
        let arrived = Err("shielded.earlier_arrived");
        assert_eq!(pay(&fx, &lib, by, false, &[at]), arrived, "{finds:?}");
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// Notes that can't be read say nothing: no answer is kept, and an answered
/// payment holds until they can.
#[test]
fn unread_notes_are_no_sign() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    let unchecked = "shielded.earlier_unchecked";
    lib.sent_unread.store(true, Ordering::SeqCst);
    let asked = [(at.txid, EarlierState::Unchecked)];
    assert_eq!(standing(&fx, &lib, false), asked);
    assert_eq!(answer(&fx, &lib, at, false), Err(unchecked));
    assert_eq!(kept(&fx, at), None);
    lib.sent_unread.store(false, Ordering::SeqCst);
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    lib.sent_unread.store(true, Ordering::SeqCst);
    for by in BOTH {
        assert_eq!(pay(&fx, &lib, by, false, &[]), Err(unchecked));
    }
    lib.sent_unread.store(false, Ordering::SeqCst);
    pay(&fx, &lib, By::Shielded, false, &[]).unwrap();
}

/// The wait has an end also where a scan holds the wallet's own records.
#[test]
fn a_held_history_refuses_after_one_wait() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    lib.history_hangs.store(true, Ordering::SeqCst);
    let unchecked = "shielded.earlier_unchecked";
    for by in BOTH {
        let began = Instant::now();
        assert_eq!(pay(&fx, &lib, by, false, &[]), Err(unchecked));
        assert!(began.elapsed() >= LOOK && began.elapsed() < LOOK * 2);
    }
    assert_eq!(answer(&fx, &lib, at, true), Err(unchecked));
    assert_eq!(kept(&fx, at), None);
}

/// The wallet has synced, as the hub records it.
fn caught_up(fx: &Fixture) {
    use dash_spv::{BlockHeadersProgress, SyncProgress, SyncState};
    let mut headers = BlockHeadersProgress::default();
    headers.update_target_height(1000);
    headers.update_tip_height(1000);
    headers.set_state(SyncState::Synced);
    let mut progress = SyncProgress::default();
    progress.update_headers(headers);
    let mut tracker = fx.s.hub.tracker.lock().unwrap();
    tracker.set_running(true);
    tracker.on_progress(&progress);
    assert!(tracker.caught_up());
}

/// The wallet has no record of its lock: while it syncs a username waits for
/// it. Synced, it warns, as it can't be finished. Once used it asks, with no
/// amount to name.
#[test]
fn a_payment_with_no_record_waits_for_the_sync() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    *lib.rows_read.lock().unwrap() = Some(None);
    let reads = |named, state| assert_eq!(standing(&fx, &lib, named), [(at.txid, state)]);
    reads(true, EarlierState::Syncing);
    reads(false, EarlierState::Warn);
    caught_up(&fx);
    reads(true, EarlierState::Warn);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    reads(true, EarlierState::Unconfirmed);
    let wallet = fx.wallet;
    let found = run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, &to, None).await
    });
    assert_eq!(found.unwrap()[0].duffs, None);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    pay(&fx, &lib, By::Shielded, true, &[]).unwrap();
}

/// Finish is offered only where it can work.
#[test]
fn a_payment_that_cannot_be_finished_warns_a_username() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let reads = |state| assert_eq!(standing(&fx, &lib, true), [(at.txid, state)]);
    reads(EarlierState::Finish);
    *lib.pool_fee.lock().unwrap() = Some(u64::MAX);
    reads(EarlierState::Warn);
    *lib.pool_fee.lock().unwrap() = None;
    *lib.rows_read.lock().unwrap() = Some(Some(LockStatus::Consumed));
    reads(EarlierState::Warn);
}

/// A later send from the Shielded balance counts for the username it paid,
/// wherever they receive now.
#[test]
fn a_later_send_to_the_username_counts_at_any_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    let row = ShieldedActivityEntry {
        id: [0xa3; 32],
        created_at_ms: crate::events::unix_now() * 1_000,
        counterparty: Some(payee().to_raw_bytes().to_vec()),
        ..entry(Kind::Sent, NOTE, Status::Pending)
    };
    lib.rows.lock().unwrap().push(row);
    let reads = |state| assert_eq!(standing(&fx, &lib, true), [(at.txid, state)]);
    reads(EarlierState::Finish);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        let _slot = pool::PayeeSlot::set(&s, wallet, alice());
        pool::keep_payee(&s, wallet, [0xa3; 32]).await;
    });
    reads(EarlierState::Warn);
}

/// Whom it paid is lost: it stands between nobody.
#[test]
fn a_payment_with_a_lost_recipient_names_nobody() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    unanswered(&fx, &lib, true, SpentRead::Consumed);
    assert_eq!(standing(&fx, &lib, true).len(), 1);
    let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
    fx.engine
        .block_on(async move {
            s.appdb_op(move |db| {
                for (key, _) in db.settings_with_prefix(&scope, "")? {
                    db.set_setting_durable(&scope, &key, None)?;
                }
                Ok(())
            })
            .await
        })
        .unwrap();
    assert_eq!(standing(&fx, &lib, true), []);
    pay(&fx, &lib, By::Shielded, true, &[]).unwrap();
}

/// A payment that went through but could not be recorded settled keeps its
/// mark, so it is looked at before the next one.
#[test]
fn a_payment_not_recorded_settled_keeps_its_mark() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    lib.settle_fails.store(true, Ordering::SeqCst);
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
    lib.settle_fails.store(false, Ordering::SeqCst);
    let states: Vec<_> = (standing(&fx, &lib, false).into_iter())
        .map(|(_, state)| state)
        .collect();
    assert_eq!(states, [EarlierState::Warn]);
}

/// A later payment of the same amount whose recipient is no longer known
/// still counts as having made a new note, whatever older one there is: the
/// open one settles once there is a note for each.
#[test]
fn a_later_payment_with_a_lost_recipient_counts_as_one_of_theirs() {
    let old = {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        delivered(&lib, unanswered(&fx, &lib, false, SpentRead::Unspent), 1)
    };
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    lib.sent.lock().unwrap().push(old);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
    let lost = lib.funded.lock().unwrap().last().unwrap().outpoint;
    assert!(lib.settles.lock().unwrap().contains(&lost.txid), "set up");
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move {
            forget_before(&s, wallet, lost.txid).await;
            let step = s.leases.shield_payment_step(wallet, lost.txid);
            let step = step.unwrap().unwrap();
            let scope = format!("shield-dispatch:{wallet}");
            s.appdb_op(move |db| db.set_setting_durable(&scope, &step, None))
                .await
        })
        .unwrap();
    for (cmx, open) in [(2, 1), (3, 0)] {
        let note = delivered(&lib, at, cmx);
        lib.sent.lock().unwrap().push(note);
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(pending_of(&fx, &lib).len(), open, "note {cmx}");
    }
}

/// An older payment of the same amount whose recipient is no longer known
/// leaves the question to be asked: it holds nobody up for good, and makes no
/// note the other's.
#[test]
fn a_lost_recipient_beside_it_leaves_the_question() {
    for listed in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let lost = unanswered(&fx, &lib, false, SpentRead::Unspent);
        let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(lost, SpentRead::Consumed);
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine
            .block_on(async move {
                let step = |txid| s.leases.shield_payment_step(wallet, txid).unwrap().unwrap();
                let mut gone = vec![step(lost.txid)];
                if !listed {
                    gone.push(crate::platform::shield_used::before_key(&step(at.txid)));
                }
                let scope = format!("shield-dispatch:{wallet}");
                s.appdb_op(move |db| {
                    for key in &gone {
                        db.set_setting_durable(&scope, key, None)?;
                    }
                    Ok(())
                })
                .await
            })
            .unwrap();
        let asked = [(at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, false), asked);
        // One note could be either's. Two could be neither's, with no list of
        // those from before.
        for cmx in 1..=(if listed { 1 } else { 2 }) {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
            assert_eq!(standing(&fx, &lib, false), asked, "{listed} {cmx}");
        }
        assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
        pay(&fx, &lib, By::Shielded, false, &[]).unwrap();
    }
}
