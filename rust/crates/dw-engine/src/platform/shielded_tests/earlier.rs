//! A second payment to someone while the first one from the Dash wallet has
//! no result (`earlier_payment.rs`): what holds it, what the user is asked,
//! what an answer frees, and that nothing goes out on a refusal.

use std::time::Instant;

use dw_appdb::dispatch::ArtifactStatus;

use super::super::abandoned_payment;
use super::super::earlier_payment::{self as earlier, LOOK};
use super::super::shield_used::{self, Scan, Settled};
use super::super::shielded::{EarlierState, PaymentArrival, PendingShield, ShieldPayee};
use super::paid_again::listed;
use super::unfinished::reopen;
use super::*;

pub(super) const AMOUNT: u64 = 1_000_000;

pub(super) type Paid = Result<(), &'static str>;

/// Who pays, by which name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    Dash,
    Shielded,
}

pub(super) const BOTH: [By; 2] = [By::Dash, By::Shielded];

/// A payment of the stranger's address, `named` as alice's, once its approval
/// is given; what the engine refused it with. Its approval is used exactly
/// when it goes.
pub(super) fn pay(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    by: By,
    named: bool,
    accepted: &[OutPoint],
) -> Paid {
    pay_to(fx, lib, stranger(), by, named, accepted)
}

/// [`pay`], to the address `at`.
fn pay_to(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    at: OrchardAddress,
    by: By,
    named: bool,
    accepted: &[OutPoint],
) -> Paid {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let accepted: Vec<Txid> = accepted.iter().map(|at| at.txid).collect();
    lib.hooks.store(true, Ordering::SeqCst);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let sent = || lib.recipients.lock().unwrap().len() + lib.spent.lock().unwrap().len();
    let before = sent();
    let credits = fx.grant(10 * NOTE);
    let paid = run(fx, lib, move |s, lib| async move {
        let to = at.to_bech32m_string(Network::Regtest);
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
        // As the library records a send, by the id its hook gave the journal.
        let sends = lib.spent.lock().unwrap().len() as u8;
        lib.rows.lock().unwrap().push(ShieldedActivityEntry {
            id: [sends - 1; 32],
            created_at_ms: crate::events::unix_now() * 1_000,
            counterparty: Some(at.to_raw_bytes().to_vec()),
            ..entry(Kind::Sent, NOTE, Status::Pending)
        });
    }
    paid.map_err(|e| e.code())
}

/// A payment to the stranger's address, `named` as alice's, that went
/// unanswered, Platform's proved answer about its lock being `now`. The app
/// noted no doubt about it, as an earlier version.
pub(super) fn unanswered(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    named: bool,
    now: SpentRead,
) -> OutPoint {
    let at = no_result(fx, lib, named, now);
    untell(fx, at);
    at
}

/// [`unanswered`], with the doubt that is noted then.
pub(super) fn no_result(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    named: bool,
    now: SpentRead,
) -> OutPoint {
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

pub(super) fn standing(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    named: bool,
) -> Vec<(Txid, EarlierState)> {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let found = run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, Some(&to), payee.as_ref()).await
    });
    (found.unwrap().into_iter())
        .map(|p| (p.txid.parse().unwrap(), p.state))
        .collect()
}

pub(super) fn answer(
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
            pool::marked_status(&s, wallet, &*lib, status)
                .await
                .unwrap()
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
/// can't be asked, and one whose note is there needs none: after "It didn't
/// arrive" the next payment waits until the user was shown that it did.
#[test]
fn an_answer_needs_a_look_and_an_arrival_is_shown_first() {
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
    assert_eq!(pay(&fx, &lib, By::Dash, true, &[]), ARRIVED);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    assert_eq!(kept(&fx, at), None, "no answer of theirs to correct");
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
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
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
            let status = pool::marked_status(&s, wallet, &*lib, status)
                .await
                .unwrap();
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
pub(super) enum Finds {
    Payment,
    Look,
    Check,
}

pub(super) const FINDS: [Finds; 3] = [Finds::Payment, Finds::Look, Finds::Check];

pub(super) fn found(fx: &Fixture, lib: &Arc<FakeShielded>, by: Finds, at: OutPoint) {
    match by {
        Finds::Payment => return,
        Finds::Look => {
            let said: Vec<serde_json::Value> = kept(fx, at)
                .map(|said| serde_json::from_str(&said).unwrap())
                .unwrap_or_default();
            let no = said.last().is_some_and(|said| said["arrived"] == false);
            let told = [(at.txid, EarlierState::Arrived)];
            let listed = usize::from(no || tells(fx).contains(&at.txid));
            assert_eq!(standing(fx, lib, false), told[..listed]);
        }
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

/// Said that it did not arrive, and then its note is found: what is kept of
/// the answers is replaced by `kept` where that is given.
fn arrived_after_all(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    kept: Option<&'static str>,
) -> OutPoint {
    let at = unanswered(fx, lib, false, SpentRead::Consumed);
    assert_eq!(answer(fx, lib, at, false), Ok(PaymentArrival::Said));
    if let Some(kept) = kept {
        let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
        fx.engine
            .block_on(async move {
                let key = format!("said:{}", at.txid);
                s.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(kept)))
                    .await
            })
            .unwrap();
    }
    let note = delivered(lib, at, 1);
    lib.sent.lock().unwrap().push(note);
    at
}

/// That it arrived is proved, so it is told also where the answers do not
/// read: it is kept over them first.
#[test]
fn an_arrival_is_kept_over_an_answer_that_does_not_read() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = arrived_after_all(&fx, &lib, Some("{"));
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    assert!((kept(&fx, at).unwrap()).starts_with(r#"[{"arrived":true,"#));
    for by in BOTH {
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// Nor does a write that fails keep it from being told. Once it was, the next
/// payment goes, also where their answer could not be corrected.
#[test]
fn an_arrival_whose_answer_can_not_be_corrected_is_told_once() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = arrived_after_all(&fx, &lib, None);
        let sql = |sql: &str| {
            let path = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
            rusqlite::Connection::open(path)
                .unwrap()
                .execute_batch(sql)
                .unwrap();
        };
        sql("CREATE TRIGGER no_answer BEFORE INSERT ON settings_kv
             WHEN NEW.key LIKE 'said:%' BEGIN SELECT RAISE(ABORT, 'injected'); END");
        let said = kept(&fx, at);
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        assert_eq!(kept(&fx, at), said, "nothing was written");
        for by in [by, By::Dash] {
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// What the look for "It didn't arrive" came to, before the payment is known
/// to have arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Arrived,
    NoAnswer,
    Open,
    /// It was cut off.
    CutOff,
}

/// Says that the payment by `at` didn't arrive, with `look`, and then it is
/// known that it did.
fn arrives_after_no(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint, look: Look) {
    let read = |read| {
        lib.spent_reads.lock().unwrap().insert(at, read);
    };
    let note = delivered(lib, at, 1);
    match look {
        Look::Arrived => {
            lib.sent.lock().unwrap().push(note);
            assert_eq!(answer(fx, lib, at, false), Ok(PaymentArrival::Shown));
            return;
        }
        Look::NoAnswer => {
            read(SpentRead::Unread);
            let unchecked = Err("shielded.earlier_unchecked");
            assert_eq!(answer(fx, lib, at, false), unchecked);
        }
        Look::Open => {
            read(SpentRead::Unspent);
            assert_eq!(answer(fx, lib, at, false), Err("shielded.earlier_open"));
        }
        Look::CutOff => {
            lib.spent_hangs.store(true, Ordering::SeqCst);
            let wallet = fx.wallet;
            let cut = run(fx, lib, move |s, lib| async move {
                let txid = at.txid.to_string();
                let answer = earlier::answer(&s, wallet, &*lib, &txid, false);
                tokio::time::timeout(LOOK / 3, answer).await.is_err()
            });
            assert!(cut, "set up");
            lib.spent_hangs.store(false, Ordering::SeqCst);
        }
    }
    read(SpentRead::Consumed);
    lib.sent.lock().unwrap().push(note);
    found(fx, lib, Finds::Check, at);
}

/// Whether a payment to `to`, `named` as alice's, would go from the Dash
/// wallet.
fn admitted(fx: &Fixture, lib: &Arc<FakeShielded>, to: OrchardAddress, named: bool) -> Paid {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    run(fx, lib, move |s, lib| async move {
        let to = to.to_bech32m_string(Network::Regtest);
        let admitted = earlier::admit(&s, wallet, &*lib, &to, payee.as_ref(), &[], true);
        admitted.await.map(drop)
    })
    .map_err(|e| e.code())
}

/// The payments whose arrival the user is to be told of.
pub(super) fn tells(fx: &Fixture) -> Vec<Txid> {
    let (s, scope) = (Arc::clone(&fx.s), format!("shield-dispatch:{}", fx.wallet));
    let marks = fx.engine.block_on(async move {
        s.appdb_op(move |db| db.settings_with_prefix(&scope, "tell:"))
            .await
    });
    (marks.unwrap().iter())
        .filter(|(_, tell)| tell == "1")
        .map(|(key, _)| key["tell:".len()..].parse().unwrap())
        .collect()
}

/// Whether that of `txid` alone comes to be noted.
fn comes_to_tell(fx: &Fixture, txid: Txid) -> bool {
    let until = Instant::now() + Duration::from_secs(120);
    while tells(fx) != [txid] {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

pub(super) const ARRIVED: Paid = Err("shielded.earlier_arrived");

/// Takes the noted doubt about the payment by `at` away, as in the records of
/// a version that noted none.
pub(super) fn untell(fx: &Fixture, at: OutPoint) {
    let (scope, key) = (
        format!("shield-dispatch:{}", fx.wallet),
        format!("tell:{}", at.txid),
    );
    fx.engine
        .block_on(fx.s.appdb_op(move |db| db.set_setting_durable(&scope, &key, None)))
        .unwrap();
}

/// Runs `sql` on the fixture's `app.sqlite`.
pub(super) fn sql(fx: &Fixture, sql: &str) {
    let db = rusqlite::Connection::open(fx.s.data_dir().join(dw_appdb::APP_DB_FILE));
    db.unwrap().execute_batch(sql).unwrap();
}

pub(super) const NO_DOUBT: &str = "CREATE TRIGGER no_doubt BEFORE INSERT ON settings_kv
    WHEN NEW.key LIKE 'tell:%' BEGIN SELECT RAISE(ABORT, 'injected'); END";

/// "It didn't arrive", and it did: the next payment to them is refused until
/// the user was shown that, also after a restart. Nobody else waits for it.
#[test]
fn an_arrival_is_told_before_the_next_payment() {
    let cases = [Look::Arrived, Look::NoAnswer, Look::Open, Look::CutOff]
        .into_iter()
        .flat_map(|look| [false, true].map(|named| (look, named)))
        .flat_map(|(look, named)| BOTH.map(|by| (look, named, by)))
        .flat_map(|(look, named, by)| [false, true].map(|closes| (look, named, by, closes)));
    for (look, named, by, closes) in cases {
        let case = format!("{look:?}, named: {named}, {by:?}, closes: {closes}");
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        arrives_after_no(&fx, &lib, at, look);
        for _ in 0..2 {
            if closes {
                super::unfinished::reopen(&mut fx, &lib);
            }
            let arrived = [(at.txid, EarlierState::Arrived)];
            assert_eq!(standing(&fx, &lib, named), arrived, "{case}");
            assert_eq!(admitted(&fx, &lib, payee(), false), Ok(()), "{case}");
            assert_eq!(pay(&fx, &lib, by, named, &[]), ARRIVED, "{case}");
        }
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        // Once in all, whichever balance pays them and by which name.
        for (by, named) in BOTH.into_iter().flat_map(|b| [(b, true), (b, false)]) {
            assert_eq!(standing(&fx, &lib, named), [], "{case}");
            pay(&fx, &lib, by, named, &[]).unwrap();
        }
    }
}

/// The user was asked whether it arrived, and gave no answer: they may have
/// asked its recipient. Once it arrived, the next payment to that person is
/// refused until they were shown that. While it didn't, the question comes
/// again as before.
#[test]
fn an_arrival_after_the_question_is_told_before_the_next_payment() {
    let cases = [false, true]
        .into_iter()
        .flat_map(|named| BOTH.map(|by| (named, by)))
        .flat_map(|(named, by)| [false, true].map(|closes| (named, by, closes)));
    for (named, by, closes) in cases {
        let case = format!("named: {named}, {by:?}, closes: {closes}");
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        let asks = [(at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, named), asks, "{case}");
        let unconfirmed = Err("shielded.earlier_unconfirmed");
        assert_eq!(pay(&fx, &lib, by, named, &[]), unconfirmed, "{case}");

        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        found(&fx, &lib, Finds::Check, at);
        for _ in 0..2 {
            if closes {
                super::unfinished::reopen(&mut fx, &lib);
            }
            let arrived = [(at.txid, EarlierState::Arrived)];
            assert_eq!(standing(&fx, &lib, named), arrived, "{case}");
            assert_eq!(admitted(&fx, &lib, payee(), false), Ok(()), "{case}");
            assert_eq!(pay(&fx, &lib, by, named, &[]), ARRIVED, "{case}");
        }
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        pay(&fx, &lib, by, named, &[]).unwrap();
    }
}

/// An arrival is told by the person, not by the way they are paid: to the
/// address the payment went to, by the username, and by the username at an
/// address it has now. The new address alone is nobody known.
#[test]
fn an_arrival_is_told_by_username_and_by_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Consumed);
    arrives_after_no(&fx, &lib, at, Look::Arrived);
    assert_eq!(admitted(&fx, &lib, stranger(), true), ARRIVED);
    assert_eq!(admitted(&fx, &lib, stranger(), false), ARRIVED);
    assert_eq!(admitted(&fx, &lib, payee(), true), ARRIVED);
    assert_eq!(admitted(&fx, &lib, payee(), false), Ok(()));
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    for (to, named) in [(stranger(), true), (stranger(), false), (payee(), true)] {
        assert_eq!(admitted(&fx, &lib, to, named), Ok(()));
    }
}

/// Only an arrival stops a payment: not the question, once it is answered, nor
/// "It didn't arrive" while that is so, for as many payments as are made, nor
/// a question about a payment that can't have arrived.
#[test]
fn what_did_not_arrive_stops_no_payment() {
    for by in BOTH {
        for arrived in [Some(true), Some(false), None] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
            let asks = [(at.txid, EarlierState::Unconfirmed)];
            assert_eq!(standing(&fx, &lib, false), asks);
            if let Some(arrived) = arrived {
                assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
                assert_eq!(tells(&fx), [], "the answer says it now");
            } else {
                let left = SpentRead::Remaining { credits: 5_000_000 };
                lib.spent_reads.lock().unwrap().insert(at, left);
                let wallet = fx.wallet;
                run(&fx, &lib, move |s, lib| async move {
                    super::super::unfinished_shields::read_spent(&s, wallet, &*lib, at).await;
                });
            }
            for _ in 0..2 {
                assert_eq!(standing(&fx, &lib, false), [], "{arrived:?}");
                pay(&fx, &lib, by, false, &[]).unwrap();
            }
        }
    }
}

/// A payment that Platform refused didn't arrive, also once what was left of it
/// was recovered, which settles it: it stops nothing and is never said to have
/// arrived, whatever was noted or answered. A kept answer stands alone, as an
/// earlier version kept it.
#[test]
fn a_recovered_payment_is_not_said_to_have_arrived() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Doubt {
        Asked,
        Unchecked,
        Said,
        Warned,
    }
    for doubt in [Doubt::Asked, Doubt::Unchecked, Doubt::Said, Doubt::Warned] {
        for (by, removed) in BOTH.into_iter().flat_map(|b| [false, true].map(|r| (b, r))) {
            let case = format!("{doubt:?}, {by:?}, removed: {removed}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let now = match doubt {
                Doubt::Warned => SpentRead::Unspent,
                Doubt::Asked | Doubt::Said => SpentRead::Consumed,
                Doubt::Unchecked => SpentRead::Unread,
            };
            let at = unanswered(&fx, &lib, false, now);
            match doubt {
                Doubt::Asked | Doubt::Unchecked => {
                    assert_eq!(standing(&fx, &lib, false).len(), 1);
                    assert_eq!(tells(&fx), [at.txid]);
                }
                Doubt::Said => {
                    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
                    assert_eq!(tells(&fx), []);
                }
                Doubt::Warned => {
                    lib.spent_hangs.store(true, Ordering::SeqCst);
                    pay(&fx, &lib, by, false, &[at]).unwrap_err();
                    lib.spent_hangs.store(false, Ordering::SeqCst);
                }
            }
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, lib| async move {
                record_remaining(&s, wallet, LockKindId::Shielded, at, 5_000_000).await;
                ShieldedLib::settle(&*lib, at.txid).await.unwrap();
                if removed {
                    // What a recover marks stays when the wallet goes, the
                    // kept rest doesn't.
                    s.appdb_op(move |db| {
                        let (scope, local) = (
                            format!("shield-dispatch:{wallet}"),
                            dw_appdb::local_scope(&wallet.to_string()),
                        );
                        let mark = format!("remainder:{}", at.txid);
                        db.set_setting_durable(&scope, &mark, Some("1"))?;
                        let left = format!("recovery.shield.remaining.{at}");
                        assert!(db.setting(&local, &left)?.is_some(), "set up");
                        db.set_setting_durable(&local, &left, None)
                    })
                    .await
                    .unwrap();
                }
            });
            assert_eq!(standing(&fx, &lib, false), [], "{case}");
            for arrived in [false, true] {
                let open = Err("shielded.earlier_open");
                assert_eq!(answer(&fx, &lib, at, arrived), open, "{case}");
            }
            pay(&fx, &lib, by, false, &[at]).unwrap();
            pay(&fx, &lib, by, false, &[]).unwrap();
            assert_eq!(tells(&fx), [], "{case}");
        }
    }
}

/// A payment that takes its time is on its way, and raises no doubt: Home and
/// its details show it meanwhile, also after the app was closed and opened
/// again, and to type its address says nothing of it. Once it arrived, the
/// next payment goes, from either balance. A note about another payment to the
/// same person stays as it was.
#[test]
fn a_payment_on_its_way_raises_no_doubt() {
    for (named, restarts) in [false, true]
        .into_iter()
        .flat_map(|n| [false, true].map(|r| (n, r)))
    {
        for by in BOTH {
            let case = format!("{by:?}, named: {named}, restarts: {restarts}");
            let mut fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let hold = Arc::new(crate::coins::TestPause::default());
            *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
            *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
            // The library stores the lock once it is broadcast.
            *lib.row_after.lock().unwrap() = RowAfter::InstantSend;
            let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
            let task = fx.s.rt.spawn(async move {
                let payee = named.then(alice);
                let to = stranger().to_bech32m_string(Network::Regtest);
                let quote = pool::payment_quote(&s, &*paying, &to, AMOUNT)
                    .await
                    .unwrap();
                let grant = payment_grant(&s, wallet, quote.total_duffs, quote.payment_plan);
                let amount = FundAmount::Duffs { duffs: AMOUNT };
                let (to, payee) = (Some(&*to), payee.as_ref());
                pool::shield_from(&s, wallet, &*paying, amount, &grant, to, None, payee, &[]).await
            });
            assert!(hold.wait_reached(Duration::from_secs(30)));
            let at = lib.funded.lock().unwrap()[0].outpoint;
            let shown = |fx: &Fixture| {
                for _ in 0..2 {
                    let shown = listed(fx, &lib, at);
                    assert!(!shown.consumption_unknown && !shown.used, "{case}");
                }
                assert_eq!(tells(fx), [], "{case}");
            };
            let read = |read| {
                lib.spent_reads.lock().unwrap().insert(at, read);
            };
            read(SpentRead::Unspent);
            shown(&fx);
            if restarts {
                task.abort();
                let _ = fx.engine.block_on(task);
                reopen(&mut fx, &lib);
                shown(&fx);
                checked_open(&fx, &lib, &Arc::default());
                shown(&fx);
                let warns = [(at.txid, EarlierState::Warn)];
                assert_eq!(standing(&fx, &lib, false), warns, "{case}");
                shown(&fx);
                read(SpentRead::Consumed);
                let note = delivered(&lib, at, 1);
                lib.sent.lock().unwrap().push(note);
                found(&fx, &lib, Finds::Check, at);
            } else {
                hold.release.notify_one();
                let paid = fx.engine.block_on(task).unwrap().unwrap();
                assert!(matches!(paid.state, ShieldState::Applied { .. }), "{case}");
            }
            assert_eq!(tells(&fx), [], "{case}");
            let other = BOTH.into_iter().find(|other| *other != by).unwrap();
            for by in [by, other] {
                pay(&fx, &lib, by, named, &[]).unwrap();
            }
        }
    }
}

/// A Finish that only opens its review again has not failed: it says nothing
/// new of the payment, and notes nothing.
#[test]
fn a_finish_to_be_reviewed_again_notes_no_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let grant = payment_grant(&fx.s, fx.wallet, 1, listed(&fx, &lib, at).payment_plan);
    pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
    assert_eq!(tells(&fx), []);
    let wallet = fx.wallet;
    let ended = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
    });
    assert!(
        matches!(ended, Err(ShieldedError::PaidSince(_))),
        "{ended:?}"
    );
    assert_eq!(tells(&fx), []);
}

/// A payment to one of the wallet's own Shielded addresses is never said to
/// have arrived after all: it stops no other to that address, whatever was
/// said of its result.
#[test]
fn a_payment_to_the_wallet_itself_stops_no_other() {
    for settled in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let own = fx.engine.block_on(lib.address()).unwrap();
        let own = OrchardAddress::from_raw_bytes(&own).unwrap();
        let at = used_payment_to(&fx, &lib, own);
        assert!(listed(&fx, &lib, at).consumption_unknown);
        assert_eq!(tells(&fx), [at.txid]);
        if settled {
            checked_open(&fx, &lib, &Arc::default());
            assert!(lib.settles.lock().unwrap().contains(&at.txid));
        }
        used_payment_to(&fx, &lib, own);
    }
}

/// A fundraiser's address (diversifier index 1) is asked about as any other. A payment to the
/// wallet's own one is a move to itself.
#[test]
fn a_fundraisers_address_is_asked_about_as_any_other() {
    let (own, theirs) = (fundraisers_address_of(7), fundraisers_address_of(9));
    for (now, asks) in [
        (SpentRead::Consumed, "shielded.earlier_unconfirmed"),
        (SpentRead::Unspent, "shielded.earlier_open"),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = used_payment_to(&fx, &lib, theirs);
        lib.spent_reads.lock().unwrap().insert(at, now);
        assert_eq!(admitted(&fx, &lib, theirs, false), Err(asks));
    }
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = used_payment_to(&fx, &lib, own);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    assert_eq!(admitted(&fx, &lib, own, false), Ok(()));
    checked_open(&fx, &lib, &Arc::default());
    assert_eq!(*lib.settles.lock().unwrap(), [at.txid], "a move of its own");
}

/// A Finish that fails before it signs says "Couldn't add", and nothing of an
/// earlier try. If that arrived, it is told before the next payment. Of a
/// payment that no earlier try can have sent nothing is noted.
#[test]
fn an_arrival_after_a_finish_that_failed_is_told_before_the_next_payment() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Fails {
        /// What was paid since can't be read.
        Reading,
        /// Before it is marked as being sent again.
        Unmarked,
        Marked,
    }
    for (by, sent, fails) in [
        (By::Dash, true, Fails::Reading),
        (By::Shielded, true, Fails::Unmarked),
        (By::Dash, true, Fails::Marked),
        (By::Dash, false, Fails::Reading),
        (By::Dash, false, Fails::Unmarked),
        (By::Dash, false, Fails::Marked),
    ] {
        let case = format!("{by:?}, sent: {sent}, {fails:?}");
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let hold = Arc::new(crate::coins::TestPause::default());
        *lib.row_after.lock().unwrap() = RowAfter::InstantSend;
        *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
        let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
        let task = fx.s.rt.spawn(async move {
            let to = stranger().to_bech32m_string(Network::Regtest);
            pay_from_core(&s, wallet, &paying, &to).await
        });
        assert!(hold.wait_reached(Duration::from_secs(30)));
        task.abort();
        let _ = fx.engine.block_on(task);
        reopen(&mut fx, &lib);
        let at = lib.funded.lock().unwrap()[0].outpoint;
        let read = |read| {
            lib.spent_reads.lock().unwrap().insert(at, read);
        };
        read(SpentRead::Unspent);
        if !sent {
            let s = Arc::clone(&fx.s);
            fx.engine
                .block_on(async move { earlier::note_sent(&s, wallet, at.txid).await });
        }
        *lib.applies.lock().unwrap() = Some(Err(PlatformError::Unavailable));
        let grant = payment_grant(&fx.s, wallet, 1, listed(&fx, &lib, at).payment_plan);
        assert_eq!(tells(&fx), [], "{case}");
        let turn = match fails {
            Fails::Reading => Some(&lib.history_hangs),
            Fails::Unmarked => Some(&lib.owner_unread),
            Fails::Marked => None,
        };
        let set = |on| turn.map_or((), |turn| turn.store(on, Ordering::SeqCst));
        set(true);
        let failed = run(&fx, &lib, move |s, lib| async move {
            pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
        });
        set(false);
        match failed {
            Ok(outcome) => {
                let unapplied = matches!(outcome.state, ShieldState::NotApplied { .. });
                assert!(unapplied && fails != Fails::Reading, "{case}");
            }
            Err(error) => {
                assert_eq!(error.code(), "shielded.paid_since_unread", "{case}");
                assert_eq!(fails, Fails::Reading, "{case}");
            }
        }
        if !sent {
            assert_eq!(tells(&fx), [], "{case}");
            continue;
        }
        assert_eq!(tells(&fx), [at.txid], "{case}");
        read(SpentRead::Consumed);
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        found(&fx, &lib, Finds::Check, at);
        assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{case}");
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// A payment that ends as sent takes only its own doubt away, and that only
/// once its arrival is recorded.
#[test]
fn a_payment_that_was_sent_ends_no_other_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let [other, at] = [0; 2].map(|_| no_result(&fx, &lib, false, SpentRead::Unspent));
    let both = std::collections::BTreeSet::from([other.txid, at.txid]);
    let noted = || {
        tells(&fx)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(noted(), both);
    let finish = || finished(&fx, &lib, at, Applied::Done);
    lib.settle_fails.store(true, Ordering::SeqCst);
    assert!(matches!(finish(), ShieldState::Applied { .. }));
    assert_eq!(noted(), both);
    lib.settle_fails.store(false, Ordering::SeqCst);
    assert!(matches!(finish(), ShieldState::Applied { .. }));
    assert_eq!(tells(&fx), [other.txid]);
}

/// The app says "Not confirmed" of a payment, on Home and in its details,
/// before anyone opened Send: once it arrived, that is told too.
#[test]
fn an_arrival_after_not_confirmed_is_told_before_the_next_payment() {
    for (named, by) in [false, true].into_iter().flat_map(|n| BOTH.map(|b| (n, b))) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(tells(&fx), [at.txid]);
        // One known used before the doubt was noted gets it at the next look.
        untell(&fx, at);
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(tells(&fx), [at.txid]);
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        checked_open(&fx, &lib, &Arc::default());
        assert!(lib.settles.lock().unwrap().contains(&at.txid), "set up");
        assert_eq!(pay(&fx, &lib, by, named, &[]), ARRIVED);
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        pay(&fx, &lib, by, named, &[]).unwrap();
    }
}

/// Whatever the app said of an earlier payment while its result was open: Send,
/// that it may have arrived; Home, that it can't confirm it; the next Send, that
/// it is to be finished first, can't be checked, or may still go through. The
/// user went no further, and once it arrived, that is told before the next
/// payment, once in all, from either balance.
#[test]
fn an_arrival_after_an_open_result_is_told_before_the_next_payment() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Says {
        Result,
        Home,
        FinishFirst,
        Unchecked,
        Refusal,
    }
    use Says::*;
    for says in [Result, Home, FinishFirst, Unchecked, Refusal] {
        for by in BOTH {
            let case = format!("{says:?}, {by:?}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let named = says == FinishFirst;
            let now = match says {
                Unchecked => SpentRead::Unread,
                _ => SpentRead::Unspent,
            };
            let at = match says {
                Result => no_result(&fx, &lib, named, now),
                _ => {
                    let at = unanswered(&fx, &lib, named, now);
                    assert_eq!(tells(&fx), [], "{case}");
                    at
                }
            };
            let state = match says {
                Result => None,
                Home => {
                    let wallet = fx.wallet;
                    let status = run(&fx, &lib, move |s, lib| async move {
                        let status = pool::status(&*lib).await.unwrap();
                        pool::marked_status(&s, wallet, &*lib, status)
                            .await
                            .unwrap()
                    });
                    assert!(status.pending_shields[0].consumption_unknown, "{case}");
                    None
                }
                Refusal => {
                    let open = Err("shielded.earlier_open");
                    assert_eq!(pay(&fx, &lib, by, named, &[]), open, "{case}");
                    None
                }
                FinishFirst => Some(EarlierState::Finish),
                Unchecked => Some(EarlierState::Unchecked),
            };
            if let Some(state) = state {
                assert_eq!(standing(&fx, &lib, named), [(at.txid, state)], "{case}");
            }
            assert_eq!(tells(&fx), [at.txid], "{case}");
            lib.spent_reads
                .lock()
                .unwrap()
                .insert(at, SpentRead::Consumed);
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, Finds::Check, at);
            for by in BOTH {
                assert_eq!(pay(&fx, &lib, by, named, &[]), ARRIVED, "{case}");
            }
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            pay(&fx, &lib, by, named, &[]).unwrap();
        }
    }
}

fn warned(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    named: bool,
    txids: &[Txid],
) -> Result<(), &'static str> {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let txids: Vec<_> = txids.iter().map(Txid::to_string).collect();
    run(fx, lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::warned(&s, wallet, &*lib, Some(&to), payee.as_ref(), &txids).await
    })
    .map_err(|e| e.code())
}

/// Send warned of a payment, and the user went back: once it arrived, that is
/// told before the next payment, once in all, also after a restart, and also if
/// it arrived before the warning was noted. The payment listed for the typed
/// address alone, with no warning shown, is not.
#[test]
fn an_arrival_after_a_warning_is_told_before_the_next_payment() {
    for by in BOTH {
        for (shown, late, restarts) in [
            (true, false, false),
            (true, false, true),
            (true, true, false),
            (false, false, false),
        ] {
            let case = format!("{by:?}, shown: {shown}, late: {late}, restarts: {restarts}");
            let mut fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
            let warns = [(at.txid, EarlierState::Warn)];
            assert_eq!(standing(&fx, &lib, false), warns, "{case}");
            assert_eq!(tells(&fx), [], "{case}");
            let note = || {
                silent(&lib);
                for _ in 0..2 {
                    warned(&fx, &lib, false, &[at.txid]).unwrap();
                }
                lib.spent_hangs.store(false, Ordering::SeqCst);
                lib.sync_success.store(true, Ordering::SeqCst);
            };
            if shown && !late {
                note();
            }
            lib.spent_reads
                .lock()
                .unwrap()
                .insert(at, SpentRead::Consumed);
            let arrives = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(arrives);
            found(&fx, &lib, Finds::Check, at);
            if late {
                note();
            }
            if restarts {
                reopen(&mut fx, &lib);
            }
            if shown {
                for by in BOTH {
                    assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{case}");
                }
                assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            }
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// "Send anyway" went before its warning was noted: the user chose that both may
/// arrive, so neither payment stops the next one once it arrived.
#[test]
fn a_warning_noted_after_send_anyway_stops_nothing() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, by, false, &[at]).unwrap();
        warned(&fx, &lib, false, &[at.txid]).unwrap();
        assert_eq!(tells(&fx), [], "{by:?}");
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        // A note for each payment of the Dash wallet.
        for cmx in [1, 2] {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
        }
        found(&fx, &lib, Finds::Check, at);
        for by in BOTH {
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// A warning notes the payments it showed, and no other: none that came up
/// meanwhile, to someone else or of nobody, and none that was answered, refused
/// or seen as sent before it is noted.
#[test]
fn a_warning_notes_only_the_payments_it_showed() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let [shown, came_up, answered, sent, refused] =
        [0; 5].map(|_| unanswered(&fx, &lib, false, SpentRead::Unspent));
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(answered, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, answered, true), Ok(PaymentArrival::Said));
    let state = finished(&fx, &lib, sent, Applied::Done);
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    // What the status noted of the others meanwhile.
    for at in [shown, came_up, refused] {
        untell(&fx, at);
    }
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        record_remaining(&s, wallet, LockKindId::Shielded, refused, 5_000_000).await;
    });
    let nobodys = Txid::from_byte_array([9; 32]);
    let all = [&shown, &answered, &sent, &refused].map(|at| at.txid);
    warned(&fx, &lib, false, &[&all[..], &[nobodys]].concat()).unwrap();
    assert_eq!(
        tells(&fx),
        [shown.txid],
        "not {}, which came up",
        came_up.txid
    );
    untell(&fx, shown);
    let (s, l) = (Arc::clone(&fx.s), Arc::clone(&lib));
    let elsewhere = fx.engine.block_on(async move {
        let to = super::paid_again::another().to_bech32m_string(Network::Regtest);
        earlier::warned(&s, wallet, &*l, Some(&to), None, &[shown.txid.to_string()]).await
    });
    elsewhere.unwrap();
    assert_eq!(tells(&fx), []);
}

/// The user's Finish of the payment by `at`, whose apply ends as `how`.
fn finished(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint, how: Applied) -> ShieldState {
    *lib.applies.lock().unwrap() = Some(Ok(how));
    let grant = payment_grant(&fx.s, fx.wallet, 1, listed(fx, lib, at).payment_plan);
    let wallet = fx.wallet;
    let outcome = run(fx, lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
    });
    outcome.unwrap().state
}

/// Past "Send anyway" what still stands of a payment notes nothing more. What
/// the user is told anew does: "Not confirmed", and a Finish with no result.
#[test]
fn what_is_said_after_send_anyway_notes_the_doubt_again() {
    for says in ["not confirmed", "a finish"] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
        assert_eq!(standing(&fx, &lib, false).len(), 1);
        assert!(listed(&fx, &lib, at).consumption_unknown);
        assert_eq!(tells(&fx), [], "{says}");
        let read = |read| {
            lib.spent_reads.lock().unwrap().insert(at, read);
        };
        match says {
            "not confirmed" => {
                read(SpentRead::Consumed);
                let asks = [(at.txid, EarlierState::Unconfirmed)];
                assert_eq!(standing(&fx, &lib, false), asks);
            }
            _ => {
                let state = finished(&fx, &lib, at, Applied::Unknown);
                assert_eq!(state, ShieldState::ConsumptionUnknown);
            }
        }
        assert_eq!(tells(&fx), [at.txid], "{says}");
    }
}

/// A Finish ends with no result, and the check after it proves the payment
/// refused: there is no arrival to tell of, so nothing is noted.
#[test]
fn a_finish_that_was_refused_notes_no_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let hold = Arc::new(crate::coins::TestPause::default());
    *lib.apply_hold.lock().unwrap() = Some(Arc::clone(&hold));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Unknown));
    let grant = payment_grant(&fx.s, fx.wallet, 1, listed(&fx, &lib, at).payment_plan);
    untell(&fx, at);
    let (s, wallet, paying) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&lib));
    let finishing = (fx.s.rt).spawn(async move {
        pool::resume(&s, wallet, &*paying, &at.txid.to_string(), &grant).await
    });
    assert!(hold.wait_reached(Duration::from_secs(30)));
    let refused = SpentRead::Remaining { credits: 5_000_000 };
    lib.spent_reads.lock().unwrap().insert(at, refused);
    hold.release.notify_one();
    let finished = fx.engine.block_on(finishing).unwrap().unwrap();
    assert_eq!(finished.state, ShieldState::ConsumptionUnknown);
    assert_eq!(tells(&fx), []);
}

/// Finish says "Not confirmed" of a payment whose Dash was used also where the
/// scan that would show its arrival can't run: once that shows, it is told
/// before the next payment. One that Platform refused is not.
#[test]
fn an_arrival_after_an_unread_finish_is_told_before_the_next_payment() {
    for by in BOTH {
        for refused in [false, true] {
            let case = format!("{by:?}, refused: {refused}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
            let read = |read| {
                lib.spent_reads.lock().unwrap().insert(at, read);
            };
            read(match refused {
                true => SpentRead::Remaining { credits: 5_000_000 },
                false => SpentRead::Consumed,
            });
            lib.sync_success.store(false, Ordering::SeqCst);
            let grant = payment_grant(&fx.s, fx.wallet, 1, listed(&fx, &lib, at).payment_plan);
            if !refused {
                // The Finish notes it by itself, whatever Home said before.
                untell(&fx, at);
            }
            let wallet = fx.wallet;
            let outcome = run(&fx, &lib, move |s, lib| async move {
                pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
            })
            .unwrap();
            assert!(outcome.used_before, "{case}");
            assert_eq!(outcome.state, ShieldState::ConsumptionUnknown, "{case}");
            lib.sync_success.store(true, Ordering::SeqCst);
            if refused {
                assert_eq!(tells(&fx), [], "{case}");
                pay(&fx, &lib, by, false, &[]).unwrap();
                continue;
            }
            assert_eq!(tells(&fx), [at.txid], "{case}");
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, Finds::Check, at);
            for by in BOTH {
                assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{case}");
            }
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// A Finish says "Not confirmed" also while the record of whom it pays can't be
/// read, and that is noted: once it arrived, that is told before the next
/// payment to them.
#[test]
fn a_finish_that_reads_no_recipient_notes_the_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    let grant = payment_grant(&fx.s, fx.wallet, 1, listed(&fx, &lib, at).payment_plan);
    untell(&fx, at);
    lib.spent_reads
        .lock()
        .unwrap()
        .insert(at, SpentRead::Consumed);
    sql(
        &fx,
        "UPDATE settings_kv SET key = 'away:' || key WHERE key LIKE 'shield/pay-%'",
    );
    let wallet = fx.wallet;
    let outcome = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
    });
    assert_eq!(outcome.unwrap().state, ShieldState::ConsumptionUnknown);
    assert_eq!(tells(&fx), [at.txid]);
    sql(
        &fx,
        "UPDATE settings_kv SET key = substr(key, 6) WHERE key LIKE 'away:%'",
    );
    let note = delivered(&lib, at, 1);
    lib.sent.lock().unwrap().push(note);
    found(&fx, &lib, Finds::Check, at);
    for by in BOTH {
        assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED);
    }
}

/// A payment that the status lists as "Not confirmed" is noted as it is read,
/// if it wasn't yet: that is what Home and the details show.
#[test]
fn a_status_that_says_not_confirmed_notes_the_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    checked_open(&fx, &lib, &Arc::default());
    untell(&fx, at);
    let wallet = fx.wallet;
    let status = || {
        run(&fx, &lib, move |s, lib| async move {
            let status = pool::status(&*lib).await.unwrap();
            pool::marked_status(&s, wallet, &*lib, status)
                .await
                .unwrap()
        })
    };
    assert!(status().pending_shields[0].used);
    assert_eq!(tells(&fx), [at.txid]);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    assert!(status().pending_shields[0].said.unwrap().arrived);
    assert_eq!(tells(&fx), []);
}

/// "Not confirmed" is said also where the doubt can't be noted, which is tried
/// again at the next look. It is noted once: not at every look, and not again
/// after an answer.
#[test]
fn a_doubt_is_noted_once_and_holds_up_no_status() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    sql(&fx, NO_DOUBT);
    let used = || {
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            shield_used::is_used(&s, wallet, at.txid).await
        })
    };
    checked_open(&fx, &lib, &Arc::default());
    assert!(used());
    assert_eq!(tells(&fx), []);
    sql(&fx, "DROP TRIGGER no_doubt");
    checked_open(&fx, &lib, &Arc::default());
    assert_eq!(tells(&fx), [at.txid]);

    // Every further write of it leaves a trace.
    sql(
        &fx,
        "CREATE TABLE written (n); CREATE TRIGGER count_doubt AFTER UPDATE ON settings_kv
         WHEN NEW.key LIKE 'tell:%' BEGIN INSERT INTO written VALUES (1); END;
         CREATE TRIGGER count_new AFTER INSERT ON settings_kv
         WHEN NEW.key LIKE 'tell:%' BEGIN INSERT INTO written VALUES (1); END",
    );
    let written = || {
        let db = rusqlite::Connection::open(fx.s.data_dir().join(dw_appdb::APP_DB_FILE));
        let count = db
            .unwrap()
            .query_row("SELECT count(*) FROM written", [], |r| r.get(0));
        count.unwrap()
    };
    for _ in 0..3 {
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(standing(&fx, &lib, false).len(), 1);
    }
    assert_eq!(written(), 0u32);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    assert_eq!(tells(&fx), []);
    for _ in 0..3 {
        checked_open(&fx, &lib, &Arc::default());
        assert_eq!(standing(&fx, &lib, false), []);
    }
    assert_eq!((written(), tells(&fx)), (0, vec![]));
}

/// A question about a payment that the wallet has no record of notes the doubt
/// too.
#[test]
fn a_question_with_no_record_of_the_payment_notes_the_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    caught_up(&fx);
    *lib.rows_read.lock().unwrap() = Some(None);
    let asks = [(at.txid, EarlierState::Unconfirmed)];
    assert_eq!(standing(&fx, &lib, false), asks);
    assert_eq!(tells(&fx), [at.txid]);
}

/// "Send anyway" ends the doubt about a payment that may still go through, and
/// the looks at it that follow bring none.
#[test]
fn a_look_after_send_anyway_notes_no_doubt() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        pay(&fx, &lib, by, false, &[at]).unwrap();
        for _ in 0..3 {
            checked_open(&fx, &lib, &Arc::default());
            let warns = [(at.txid, EarlierState::Warn)];
            assert_eq!(standing(&fx, &lib, false), warns, "{by:?}");
        }
        assert_eq!(tells(&fx), [], "{by:?}");
    }
}

/// A Finish ends the doubt about its payment once that is recorded as arrived.
/// Without a result the doubt stays, and an arrival is told.
#[test]
fn a_finish_ends_the_doubt_once_its_payment_arrived() {
    for arrives in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        let open = Err("shielded.earlier_open");
        assert_eq!(answer(&fx, &lib, at, false).map(drop), open);
        assert_eq!(tells(&fx), [at.txid]);
        let how = if arrives {
            Applied::Done
        } else {
            Applied::Unknown
        };
        let state = finished(&fx, &lib, at, how);
        if arrives {
            assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
            assert!(lib.settles.lock().unwrap().contains(&at.txid));
            assert_eq!(tells(&fx), []);
        } else {
            assert_eq!(state, ShieldState::ConsumptionUnknown);
            assert_eq!(tells(&fx), [at.txid]);
            lib.spent_reads
                .lock()
                .unwrap()
                .insert(at, SpentRead::Consumed);
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, Finds::Check, at);
            assert_eq!(pay(&fx, &lib, By::Dash, false, &[]), ARRIVED);
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        }
        for by in BOTH {
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// A doubt that can't be stored stands all the same: the app says it without
/// waiting, and once the payment arrived, that is told before the next one,
/// once, from either balance, also after the wallet was locked or closed. It is
/// stored as soon as that works again, and not after it was told.
#[test]
fn a_doubt_that_can_not_be_stored_is_told_all_the_same() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Works {
        Never,
        BeforeItArrives,
        OnceItIsTold,
    }
    for works in [Works::Never, Works::BeforeItArrives, Works::OnceItIsTold] {
        for reopens in [false, true] {
            let case = format!("{works:?}, reopens: {reopens}");
            let mut fx = Fixture::new(0);
            let lib = real_rows(&fx);
            sql(&fx, NO_DOUBT);
            let at = no_result(&fx, &lib, false, SpentRead::Unspent);
            assert!(listed(&fx, &lib, at).consumption_unknown, "{case}");
            assert_eq!(tells(&fx), [], "{case}");
            if works == Works::BeforeItArrives {
                sql(&fx, "DROP TRIGGER no_doubt");
                assert_eq!(standing(&fx, &lib, false).len(), 1);
                assert_eq!(tells(&fx), [at.txid], "{case}");
            }
            lib.spent_reads
                .lock()
                .unwrap()
                .insert(at, SpentRead::Consumed);
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, Finds::Check, at);
            if reopens {
                reopen(&mut fx, &lib);
            }
            for by in BOTH {
                assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{case}");
            }
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            if works == Works::OnceItIsTold {
                sql(&fx, "DROP TRIGGER no_doubt");
            }
            for by in BOTH {
                pay(&fx, &lib, by, false, &[]).unwrap();
            }
            assert_eq!(tells(&fx), [], "{case}");
        }
    }
}

/// What ends a stored doubt ends one that could not be stored: it isn't told
/// any more, and never stored later.
#[test]
fn a_doubt_that_can_not_be_stored_ends_as_any_other() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ends {
        Seen,
        Answered,
        Corrected,
        SentAnyway,
        Refused,
        Finished,
    }
    use Ends::*;
    for ends in [Seen, Answered, Corrected, SentAnyway, Refused, Finished] {
        for works in [true, false] {
            let case = format!("{ends:?}, works again: {works}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            sql(&fx, NO_DOUBT);
            let at = no_result(&fx, &lib, false, SpentRead::Unspent);
            let read = |read| {
                lib.spent_reads.lock().unwrap().insert(at, read);
            };
            let arrives = || {
                read(SpentRead::Consumed);
                // One for the payment that went past it too.
                for cmx in [1, 2] {
                    let note = delivered(&lib, at, cmx);
                    lib.sent.lock().unwrap().push(note);
                }
                found(&fx, &lib, Finds::Check, at);
            };
            match ends {
                Seen => {
                    arrives();
                    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
                }
                Answered => {
                    read(SpentRead::Consumed);
                    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
                }
                Corrected => {
                    read(SpentRead::Consumed);
                    // It isn't taken without the note.
                    answer(&fx, &lib, at, false).unwrap_err();
                    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
                }
                SentAnyway => {
                    // It doesn't go on without the note.
                    pay(&fx, &lib, By::Dash, false, &[at]).unwrap_err();
                    sql(&fx, "DROP TRIGGER no_doubt");
                    pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
                    sql(&fx, NO_DOUBT);
                }
                Refused => {
                    read(SpentRead::Remaining { credits: 5_000_000 });
                    for _ in 0..2 {
                        assert_eq!(standing(&fx, &lib, false), [], "{case}");
                    }
                }
                Finished => {
                    let state = finished(&fx, &lib, at, Applied::Done);
                    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
                }
            }
            if works {
                sql(&fx, "DROP TRIGGER no_doubt");
            }
            if matches!(ends, Answered | Corrected | SentAnyway) {
                arrives();
            }
            for by in BOTH {
                pay(&fx, &lib, by, false, &[]).unwrap();
            }
            assert_eq!(tells(&fx), [], "{case}");
        }
    }
}

/// That the user saw an arrival stands over whatever a page that is out of date
/// still asks.
#[test]
fn an_arrival_that_was_seen_is_not_noted_again() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = no_result(&fx, &lib, false, SpentRead::Consumed);
    let note = delivered(&lib, at, 1);
    lib.sent.lock().unwrap().push(note);
    found(&fx, &lib, Finds::Check, at);
    assert_eq!(pay(&fx, &lib, By::Dash, false, &[]), ARRIVED);
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        for doubt in [earlier::Doubt::Open, earlier::Doubt::Unconfirmed] {
            earlier::note_doubt(&s, wallet, at.txid, doubt).await;
        }
        let to = abandoned_payment::To {
            identity: Some(alice().identity),
            ..Default::default()
        };
        super::super::payee_paid(&s, wallet, &to, &[at.txid], &Default::default()).await;
    });
    warned(&fx, &lib, false, &[at.txid]).unwrap();
    pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Shown));
    assert_eq!(tells(&fx), []);
    for by in BOTH {
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// That the user saw an arrival, or went past the warning, stands also while it
/// can't be stored: what the app says of the payment then notes nothing more.
#[test]
fn what_ended_a_doubt_stands_before_it_is_stored() {
    for seen in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = no_result(&fx, &lib, false, SpentRead::Unspent);
        assert_eq!(tells(&fx), [at.txid]);
        sql(
            &fx,
            "CREATE TRIGGER no_end BEFORE INSERT ON settings_kv
             WHEN NEW.key LIKE 'tell:%' AND NEW.value <> '1'
             BEGIN SELECT RAISE(ABORT, 'injected'); END",
        );
        let arrives = || {
            (lib.spent_reads.lock().unwrap()).insert(at, SpentRead::Consumed);
            // One for the payment that went past it too.
            for cmx in [1, 2] {
                let note = delivered(&lib, at, cmx);
                lib.sent.lock().unwrap().push(note);
            }
            found(&fx, &lib, Finds::Check, at);
        };
        if seen {
            arrives();
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        } else {
            pay(&fx, &lib, By::Dash, false, &[at]).unwrap();
        }
        assert!(earlier::stands(&fx.s, fx.wallet), "seen: {seen}");
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            earlier::note_doubt(&s, wallet, at.txid, earlier::Doubt::Open).await;
        });
        if !seen {
            arrives();
        }
        for by in BOTH {
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// A doubt that can't be stored goes with the wallet, and is its own: another
/// wallet, or the same phrase on another network, has none.
#[test]
fn a_doubt_that_can_not_be_stored_goes_with_the_wallet() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    sql(&fx, NO_DOUBT);
    no_result(&fx, &lib, false, SpentRead::Unspent);
    assert!(earlier::stands(&fx.s, fx.wallet));
    let other = Fixture::new(0);
    assert_eq!(other.wallet, fx.wallet, "the same phrase, stored elsewhere");
    assert!(!earlier::stands(&other.s, other.wallet));
    earlier::forget_wallet(&fx.s, fx.wallet);
    assert!(!earlier::stands(&fx.s, fx.wallet));
}

/// "It didn't arrive" with no answer from the network leaves the payment as it
/// was: open, unanswered, and in the way as before.
#[test]
fn a_look_without_an_answer_leaves_the_payment_open() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    let finish = [(at.txid, EarlierState::Finish)];
    assert_eq!(standing(&fx, &lib, true), finish);
    let read = |read| {
        lib.spent_reads.lock().unwrap().insert(at, read);
    };
    read(SpentRead::Unread);
    let unchecked = Err("shielded.earlier_unchecked");
    assert_eq!(answer(&fx, &lib, at, false).map(drop), unchecked);
    assert_eq!(kept(&fx, at), None);
    assert!(lib.settles.lock().unwrap().is_empty());
    assert_eq!(pending_of(&fx, &lib).len(), 1);
    assert_eq!(
        standing(&fx, &lib, true),
        [(at.txid, EarlierState::Unchecked)]
    );
    for by in BOTH {
        assert_eq!(pay(&fx, &lib, by, true, &[]), unchecked, "{by:?}");
    }
    read(SpentRead::Unspent);
    assert_eq!(standing(&fx, &lib, true), finish);
    for by in BOTH {
        let open = Err("shielded.earlier_open");
        assert_eq!(pay(&fx, &lib, by, true, &[]), open, "{by:?}");
    }
    read(SpentRead::Consumed);
    let asks = [(at.txid, EarlierState::Unconfirmed)];
    assert_eq!(standing(&fx, &lib, true), asks);
}

/// Where the user's doubt can't be noted, neither "It didn't arrive" nor a
/// payment past a warning goes on, with nothing asked of the network; both can
/// be tried again.
#[test]
fn a_doubt_that_can_not_be_noted_stops_what_needs_it() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    let asked = || lib.spent_asked.lock().unwrap().len();
    sql(&fx, NO_DOUBT);
    let asks = [(at.txid, EarlierState::Unconfirmed)];
    assert_eq!(standing(&fx, &lib, false), asks, "asked all the same");
    let before = asked();
    assert!(answer(&fx, &lib, at, false).is_err());
    assert_eq!((asked(), kept(&fx, at)), (before, None));
    assert_eq!(standing(&fx, &lib, false), asks);
    sql(&fx, "DROP TRIGGER no_doubt");
    assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
    assert_eq!(standing(&fx, &lib, false), []);

    let open = unanswered(&fx, &lib, false, SpentRead::Unspent);
    sql(&fx, NO_DOUBT);
    let before = asked();
    for by in BOTH {
        assert!(pay(&fx, &lib, by, false, &[open]).is_err(), "{by:?}");
    }
    assert_eq!(asked(), before);
    sql(&fx, "DROP TRIGGER no_doubt");
    for by in BOTH {
        pay(&fx, &lib, by, false, &[open]).unwrap();
    }
    assert!(!tells(&fx).contains(&open.txid), "both went past it");
}

/// "Send anyway" keeps the doubt about the payment it goes past until the new
/// one went, and is known to have: refused, or with no result, the doubt
/// stays, and an arrival is told before the next payment.
#[test]
fn a_warned_payment_is_doubted_until_the_new_one_went() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum New {
        Went,
        Refused,
        NoResult,
    }
    for new in [New::Went, New::Refused, New::NoResult] {
        for by in BOTH {
            let case = format!("{new:?}, {by:?}");
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
            let read = |read| {
                lib.spent_reads.lock().unwrap().insert(at, read);
            };
            match new {
                New::Went => {
                    pay(&fx, &lib, by, false, &[at]).unwrap();
                    // It arrived, with a note of its own.
                    let note = delivered(&lib, at, 2);
                    lib.sent.lock().unwrap().push(note);
                }
                New::Refused => {
                    read(SpentRead::Unread);
                    let unchecked = Err("shielded.earlier_unchecked");
                    assert_eq!(pay(&fx, &lib, by, false, &[at]), unchecked, "{case}");
                }
                New::NoResult => {
                    let second = unanswered(&fx, &lib, false, SpentRead::Unspent);
                    assert_eq!(tells(&fx), [at.txid], "{case}");
                    let lib = Arc::clone(&lib);
                    // It arrived, with a note of its own.
                    let note = delivered(&lib, second, 2);
                    lib.sent.lock().unwrap().push(note);
                    fx.engine
                        .block_on(async move { ShieldedLib::settle(&*lib, second.txid).await })
                        .unwrap();
                }
            }
            let doubted = new != New::Went;
            assert_eq!(!tells(&fx).is_empty(), doubted, "{case}");
            read(SpentRead::Consumed);
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, Finds::Check, at);
            if doubted {
                assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{case}");
                assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            }
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
}

/// A new payment ends the doubt about those the user was warned of, and no
/// other. Two are open, and only one was shown: nothing goes, and once the
/// other one arrived, that is told.
#[test]
fn a_new_payment_ends_no_other_doubt() {
    for by in BOTH {
        for refused in [false, true] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let [shown, other] = [0; 2].map(|_| unanswered(&fx, &lib, false, SpentRead::Unspent));
            let open = "shielded.earlier_open";
            assert_eq!(answer(&fx, &lib, other, false), Err(open));
            assert_eq!(pay(&fx, &lib, by, false, &[shown]), Err(open), "{by:?}");
            let read = |read| {
                lib.spent_reads.lock().unwrap().insert(other, read);
            };
            if refused {
                // It stands in no way, and nothing of it is left to tell.
                read(SpentRead::Remaining { credits: 5_000_000 });
                pay(&fx, &lib, by, false, &[shown]).unwrap();
                assert_eq!(standing(&fx, &lib, false).len(), 1, "{by:?}");
                assert_eq!(tells(&fx), [], "{by:?}");
                continue;
            }
            read(SpentRead::Consumed);
            // A note for each, as nothing tells the two payments apart.
            for cmx in [1, 2] {
                let note = delivered(&lib, other, cmx);
                lib.sent.lock().unwrap().push(note);
            }
            assert_eq!(pay(&fx, &lib, by, false, &[shown]), ARRIVED, "{by:?}");
            assert_eq!(answer(&fx, &lib, other, true), Ok(PaymentArrival::Shown));
            assert_eq!(tells(&fx), [shown.txid], "{by:?}");
            pay(&fx, &lib, by, false, &[shown]).unwrap();
            assert_eq!(tells(&fx), [], "{by:?}");
        }
    }
}

/// Nor does it end the doubt about a payment to someone else.
#[test]
fn a_new_payment_ends_no_doubt_about_someone_else() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let theirs = used_payment_to(&fx, &lib, super::paid_again::another());
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(theirs, SpentRead::Unspent);
        assert!(listed(&fx, &lib, theirs).consumption_unknown);
        untell(&fx, at);
        assert_eq!(tells(&fx), [theirs.txid], "{by:?}");
        pay(&fx, &lib, by, false, &[at]).unwrap();
        assert_eq!(tells(&fx), [theirs.txid], "{by:?}");
    }
}

/// Records without a noted doubt read as they did: a payment that arrived is
/// told where the kept answer says that it didn't, and only there.
#[test]
fn records_without_a_noted_doubt_read_as_before() {
    for said in [Some(false), Some(true), None] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
        assert_eq!(
            standing(&fx, &lib, false),
            [(at.txid, EarlierState::Unconfirmed)]
        );
        if let Some(arrived) = said {
            assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        }
        untell(&fx, at);
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        found(&fx, &lib, Finds::Look, at);
        for by in BOTH {
            let paid = pay(&fx, &lib, by, false, &[]);
            assert_eq!(paid.is_err(), said == Some(false), "{said:?}: {paid:?}");
        }
    }
}

/// Like the payment's other marks, the noted doubt stays when the wallet is
/// removed, for the day it comes back.
#[test]
fn a_noted_doubt_outlives_the_wallets_removal() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    arrives_after_no(&fx, &lib, at, Look::Arrived);
    assert_eq!(tells(&fx), [at.txid]);
    let appdb = fx.s.live().unwrap().appdb;
    appdb.delete_wallet(&fx.wallet.to_string()).unwrap();
    assert_eq!(tells(&fx), [at.txid]);
}

/// Of two such payments to one person, each is told.
#[test]
fn two_arrivals_are_both_told() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let two = [0; 2].map(|_| unanswered(&fx, &lib, false, SpentRead::Unspent));
        for at in two {
            let used = SpentRead::Consumed;
            lib.spent_reads.lock().unwrap().insert(at, used);
        }
        for at in two {
            assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
        }
        for (at, cmx) in two.into_iter().zip(1..) {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
        }
        for at in two {
            assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Shown));
        }
        for at in two {
            assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED, "{by:?}");
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        }
        pay(&fx, &lib, by, false, &[]).unwrap();
    }
}

/// "It arrived" leaves nothing to tell, also over an earlier "It didn't".
#[test]
fn an_arrival_the_user_knew_of_is_not_told() {
    for doubted in [false, true] {
        for by in BOTH {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
            if doubted {
                assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
            }
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            assert_eq!(tells(&fx), []);
            pay(&fx, &lib, by, false, &[]).unwrap();
        }
    }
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
    assert_eq!(tells(&fx), [], "only its Finish can send it");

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
        let status = pool::marked_status(&s, wallet, &*lib, status)
            .await
            .unwrap();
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
            earlier::standing(&s, wallet, &*lib, Some(&to), who.as_ref()).await
        })
        .unwrap()
    };
    let bob = ShieldPayee {
        identity: dpp::prelude::Identifier::new([0x42; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: None,
        dash: None,
    };
    assert_eq!(elsewhere(None).len(), 0);
    assert_eq!(elsewhere(Some(bob)).len(), 0);
    let hers = elsewhere(Some(alice()));
    assert_eq!(hers.len(), 1);
    assert_eq!(hers[0].txid, at.txid.to_string());
    assert_eq!(hers[0].duffs, Some(AMOUNT));
}

/// What `alice`, or her address alone, is asked about before a payment to
/// `to`.
fn asked(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    to: OrchardAddress,
    named: bool,
) -> Vec<super::super::shielded::EarlierPayment> {
    let (wallet, payee) = (fx.wallet, named.then(alice));
    let found = run(fx, lib, move |s, lib| async move {
        let to = to.to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, Some(&to), payee.as_ref()).await
    });
    found.unwrap()
}

/// The question and the warning name what the recipient gets: the lock's
/// value less the pool's fee, which was on top of the amount.
#[test]
fn an_earlier_payment_names_what_its_recipient_gets() {
    for now in [SpentRead::Unspent, SpentRead::Consumed] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, now);
        let lock = {
            let funded = lib.funded.lock().unwrap();
            funded
                .iter()
                .find(|l| l.outpoint == at)
                .map(|l| l.amount)
                .unwrap()
        };
        assert!(lock > AMOUNT, "set up: the fee is on top");
        for named in [false, true] {
            let duffs: Vec<_> = (asked(&fx, &lib, stranger(), named).iter())
                .map(|p| p.duffs)
                .collect();
            assert_eq!(duffs, [Some(AMOUNT)], "{now:?}, named: {named}");
        }
    }
}

/// A username pays another address now: the earlier payment would still go to
/// the old one, so it can't be finished from here. It warns.
#[test]
fn a_username_at_another_address_now_is_only_warned() {
    for by in BOTH {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        let state = |to| asked(&fx, &lib, to, true)[0].state;
        assert_eq!(state(stranger()), EarlierState::Finish, "the same address");
        assert_eq!(state(payee()), EarlierState::Warn, "another one");
        let wallet = fx.wallet;
        let admitted = |accepted: Vec<Txid>| {
            run(&fx, &lib, move |s, lib| async move {
                let to = payee().to_bech32m_string(Network::Regtest);
                let who = alice();
                earlier::admit(
                    &s,
                    wallet,
                    &*lib,
                    &to,
                    Some(&who),
                    &accepted,
                    by == By::Dash,
                )
                .await
                .map(drop)
            })
            .map_err(|e| e.code())
        };
        assert_eq!(admitted(vec![]), Err("shielded.earlier_open"));
        assert_eq!(admitted(vec![at.txid]), Ok(()), "once warned");
    }
}

/// A look that ends while a used payment is settled, or that can't read the
/// links, has no answer, whether or not the wallet has a record of the lock:
/// nothing is taken for proved, no answer is kept and nothing is sent.
#[test]
fn a_look_cut_off_while_settling_is_no_answer() {
    for (record, hangs) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("record: {record}, hangs: {hangs}");
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
        if !record {
            caught_up(&fx);
            *lib.rows_read.lock().unwrap() = Some(None);
        }
        let stops = match hangs {
            true => &lib.links_hang,
            false => &lib.links_fail,
        };
        stops.store(true, Ordering::SeqCst);
        let unchecked = Err("shielded.earlier_unchecked");
        assert_eq!(
            standing(&fx, &lib, false),
            [(at.txid, EarlierState::Unchecked)],
            "{case}"
        );
        assert_eq!(answer(&fx, &lib, at, true).map(drop), unchecked, "{case}");
        assert_eq!(kept(&fx, at), None, "{case}");
        for by in BOTH {
            assert_eq!(pay(&fx, &lib, by, false, &[]), unchecked, "{case}");
        }
        stops.store(false, Ordering::SeqCst);
        assert_eq!(
            standing(&fx, &lib, false),
            [(at.txid, EarlierState::Unconfirmed)],
            "{case}"
        );
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    }
}

/// A look that ends between the writes of a settlement, or one of which
/// fails, leaves nothing wrong: the next look knows that the payment
/// arrived, a later check settles it, and its note stays its own, so an equal
/// payment waits for another.
#[test]
fn a_settlement_cut_off_between_its_writes_is_finished_later() {
    for hangs in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let first = unanswered(&fx, &lib, false, SpentRead::Consumed);
        let note = delivered(&lib, first, 1);
        let stops = match hangs {
            true => &lib.settle_hangs,
            false => &lib.settle_fails,
        };
        lib.sent.lock().unwrap().push(note);
        stops.store(true, Ordering::SeqCst);
        assert_eq!(
            standing(&fx, &lib, false),
            [(first.txid, EarlierState::Unchecked)],
            "hangs: {hangs}"
        );
        let linked = |lib: &FakeShielded| -> Vec<_> {
            let linked = lib.linked.lock().unwrap();
            linked
                .iter()
                .map(|(txid, row)| (*txid, row.note_cmxs.clone()))
                .collect()
        };
        assert_eq!(linked(&lib), [(first.txid, vec![[1; 32]])]);

        // The link says that it arrived; recording that is still to do.
        let arrived = [(first.txid, EarlierState::Arrived)];
        assert_eq!(standing(&fx, &lib, false), arrived, "hangs: {hangs}");
        assert_eq!(pending_of(&fx, &lib).len(), 1, "hangs: {hangs}");
        stops.store(false, Ordering::SeqCst);
        let wallet = fx.wallet;
        let settled = run(&fx, &lib, move |s, lib| async move {
            shield_used::settle(&s, wallet, &*lib, first, Scan::Done).await
        });
        assert_eq!(settled, Settled::Yes, "hangs: {hangs}");
        // "Couldn't check" was said of it: its arrival is told first.
        assert_eq!(pay(&fx, &lib, By::Dash, false, &[]), ARRIVED);
        assert_eq!(answer(&fx, &lib, first, true), Ok(PaymentArrival::Shown));

        let next = unanswered(&fx, &lib, false, SpentRead::Consumed);
        assert_eq!(
            standing(&fx, &lib, false),
            [(next.txid, EarlierState::Unconfirmed)],
            "hangs: {hangs}"
        );
        assert_eq!(linked(&lib), [(first.txid, vec![[1; 32]])], "taken once");
        let open: Vec<_> = pending_of(&fx, &lib).into_iter().map(|p| p.0).collect();
        assert_eq!(open, [next.txid.to_string()]);
    }
}

/// As a scan files sends it finds: one row with no date, of the notes to `to`
/// in turn, their commitments from `cmx` on, and of the wallet's own change,
/// naming the first recipient alone.
fn scanned(lib: &FakeShielded, cmx: u8, to: &[OrchardAddress]) {
    let mut note_cmxs = Vec::new();
    for (cmx, to) in (cmx..).zip(to) {
        note_cmxs.push([cmx; 32]);
        lib.sent.lock().unwrap().push(ShieldedOutgoingNote {
            cmx: [cmx; 32],
            recipient: to.to_raw_bytes().to_vec(),
            value: NOTE,
            memo: Vec::new(),
            block_height: 1,
        });
    }
    note_cmxs.push([cmx + 0x10; 32]);
    lib.rows.lock().unwrap().push(ShieldedActivityEntry {
        id: [cmx; 32],
        counterparty: Some(to[0].to_raw_bytes().to_vec()),
        note_cmxs,
        ..entry(Kind::Sent, NOTE, Status::Confirmed)
    });
}

/// A send to them from the Shielded balance that only a scan found has no
/// date. It counts as made after the payment, so that is not finished, unless
/// its note is among those kept as being there before. Whom the row names and
/// what else it holds decide nothing.
#[test]
fn a_later_send_with_no_date_counts_as_paid_since() {
    for to in [vec![stranger()], vec![payee(), stranger()]] {
        for before in [false, true] {
            let case = format!("notes: {}, before: {before}", to.len());
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            if before {
                scanned(&lib, 0xa0, &to);
            }
            let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
            let finish = [(at.txid, EarlierState::Finish)];
            assert_eq!(standing(&fx, &lib, true), finish, "{case}");
            scanned(&lib, 0xb0, &[payee()]);
            assert_eq!(standing(&fx, &lib, true), finish, "to another: {case}");
            match before {
                // With nothing kept, none is known to be older.
                true => {
                    let wallet = fx.wallet;
                    run(&fx, &lib, move |s, _| async move {
                        forget_before(&s, wallet, at.txid).await;
                    });
                }
                false => scanned(&lib, 0xa0, &to),
            }
            let warn = [(at.txid, EarlierState::Warn)];
            assert_eq!(standing(&fx, &lib, true), warn, "{case}");
        }
    }
}

/// A send to them with no date and no known note counts as later too.
#[test]
fn a_send_with_no_date_and_no_note_counts_as_paid_since() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    lib.rows.lock().unwrap().push(ShieldedActivityEntry {
        counterparty: Some(stranger().to_raw_bytes().to_vec()),
        ..entry(Kind::Sent, NOTE, Status::Confirmed)
    });
    assert_eq!(standing(&fx, &lib, true), [(at.txid, EarlierState::Warn)]);
}

/// A dated send whose recipient does not read is judged by its notes. With
/// none known it may have been to anyone, so it counts too.
#[test]
fn a_later_send_whose_recipient_does_not_read_is_judged_by_its_notes() {
    let cases = [
        (Some(stranger()), EarlierState::Warn),
        (Some(payee()), EarlierState::Finish),
        (None, EarlierState::Warn),
    ];
    for (n, (to, state)) in cases.into_iter().enumerate() {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        assert_eq!(
            standing(&fx, &lib, true),
            [(at.txid, EarlierState::Finish)],
            "{n}"
        );
        if let Some(to) = to {
            scanned(&lib, 0xa0, &[to]);
        } else {
            let row = entry(Kind::Sent, NOTE, Status::Confirmed);
            lib.rows.lock().unwrap().push(row);
        }
        let mut rows = lib.rows.lock().unwrap();
        let row = rows.last_mut().unwrap();
        row.counterparty = None;
        row.created_at_ms = crate::events::unix_now() * 1_000;
        drop(rows);
        assert_eq!(standing(&fx, &lib, true), [(at.txid, state)], "{n}");
    }
}

/// Until the pool was scanned the wallet has no notes to show: that is no
/// sign that a used payment did not arrive, nor that nothing was sent since.
/// A look scans before it reads them; where that brings none, there is no
/// answer.
#[test]
fn a_look_before_the_first_scan_scans() {
    use EarlierState::{Finish, Unconfirmed, Warn};
    // `then`: once the scan brings a send to them since.
    let states = [
        (SpentRead::Unspent, Finish, Warn),
        (SpentRead::Consumed, Unconfirmed, Unconfirmed),
    ];
    for (now, state, then) in states {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, now);
        // A used one is known used from here on, and not scanned for again.
        assert_eq!(standing(&fx, &lib, true), [(at.txid, state)], "{now:?}");

        lib.syncs.fetch_add(1, Ordering::SeqCst);
        lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
        untell(&fx, at);
        let wallet = fx.wallet;
        let found = run(&fx, &lib, move |s, lib| async move {
            let (to, who) = (stranger().to_bech32m_string(Network::Regtest), alice());
            earlier::standing(&s, wallet, &*lib, Some(&to), Some(&who)).await
        });
        let unchecked = "shielded.earlier_unchecked";
        assert_eq!(found.unwrap_err().code(), unchecked, "{now:?}");
        assert_eq!(tells(&fx), [at.txid], "{now:?}");
        let refused = pay(&fx, &lib, By::Dash, true, &[at]);
        assert_eq!(refused, Err(unchecked), "{now:?}");
        // The Shielded balance has nothing to spend yet either.
        let refused = pay(&fx, &lib, By::Shielded, true, &[at]);
        assert_eq!(refused, Err("shielded.not_synced"), "{now:?}");

        lib.ledger_missing_after_scan.store(false, Ordering::SeqCst);
        started_anew(&lib);
        let finds = Arc::clone(&lib);
        *lib.on_sync.lock().unwrap() = Some(Box::new(move || scanned(&finds, 0xa0, &[stranger()])));
        let syncs = lib.syncs.load(Ordering::SeqCst);
        assert_eq!(standing(&fx, &lib, true), [(at.txid, then)], "{now:?}");
        assert_eq!(standing(&fx, &lib, true), [(at.txid, then)], "{now:?}");
        assert_eq!(lib.syncs.load(Ordering::SeqCst), syncs + 1, "once");
    }
}

/// The first scan takes the whole look, and may keep to itself what the look
/// reads: "Couldn't check" is said of the payment all the same, and noted.
#[test]
fn a_first_scan_that_takes_the_whole_look_notes_the_doubt() {
    for (by, runs) in [
        ("the page", false),
        ("a refusal", false),
        ("the page", true),
        ("a refusal", true),
    ] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
        lib.syncs.fetch_add(1, Ordering::SeqCst);
        lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
        lib.scan_hangs.store(true, Ordering::SeqCst);
        // It may run already as the look begins.
        lib.scan_holds.store(runs, Ordering::SeqCst);
        let unchecked = if by == "the page" {
            let wallet = fx.wallet;
            let found = run(&fx, &lib, move |s, lib| async move {
                let to = stranger().to_bech32m_string(Network::Regtest);
                earlier::standing(&s, wallet, &*lib, Some(&to), None).await
            });
            // In time to say which one it is.
            let found = found.map(drop);
            assert!(
                matches!(&found, Err(ShieldedError::EarlierUnchecked { txid }) if *txid == at.txid.to_string()),
                "{found:?}"
            );
            found.map_err(|e| e.code())
        } else {
            pay(&fx, &lib, By::Dash, false, &[])
        };
        assert_eq!(
            unchecked,
            Err("shielded.earlier_unchecked"),
            "{by}, runs: {runs}"
        );
        assert!(comes_to_tell(&fx, at.txid), "{by}, runs: {runs}");
    }
}

/// A refusal names the payment, and the doubt about it is noted.
#[test]
fn a_refusal_always_names_the_payment() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    lib.syncs.fetch_add(1, Ordering::SeqCst);
    lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
    lib.scan_hangs.store(true, Ordering::SeqCst);
    let other = rusqlite::Connection::open(fx.s.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let wallet = fx.wallet;
    let found = run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, Some(&to), None).await
    });
    other.execute_batch("COMMIT").unwrap();
    let found = found.map(drop);
    assert!(
        matches!(&found, Err(ShieldedError::EarlierUnchecked { txid }) if *txid == at.txid.to_string()),
        "{found:?}"
    );
    assert!(comes_to_tell(&fx, at.txid));
}

/// The app starts anew: the wallet's notes are to be scanned for again.
fn started_anew(lib: &FakeShielded) {
    *lib.scan_ledger.lock().unwrap() = Some(Ledger {
        spendable: 2 * NOTE,
        synced_index: None,
    });
}

/// After a start, a used payment that did arrive asks nothing: the look scans,
/// finds its note and settles it. The user was asked about it before, so the
/// new payment waits until they were shown that.
#[test]
fn after_a_start_an_arrived_payment_asks_nothing_once_scanned() {
    for (named, by) in [false, true].into_iter().flat_map(|n| BOTH.map(|b| (n, b))) {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        let asks = [(at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, named), asks, "before it arrived");
        started_anew(&lib);
        let (finds, note) = (Arc::clone(&lib), delivered(&lib, at, 1));
        *lib.on_sync.lock().unwrap() =
            Some(Box::new(move || finds.sent.lock().unwrap().push(note)));
        let arrived = [(at.txid, EarlierState::Arrived)];
        assert_eq!(standing(&fx, &lib, named), arrived, "{named} {by:?}");
        assert_eq!(*lib.settles.lock().unwrap(), [at.txid]);
        assert_eq!(pay(&fx, &lib, by, named, &[]), ARRIVED);
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
        pay(&fx, &lib, by, named, &[]).unwrap();
    }
}

/// After a start, a scan that brings nothing lets no answer through: neither
/// one the look would give, nor one of the user's, nor a new payment.
#[test]
fn after_a_start_a_scan_that_brings_nothing_lets_no_answer_through() {
    for named in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        let asks = [(at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, named), asks);
        lib.syncs.fetch_add(1, Ordering::SeqCst);
        lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
        let wallet = fx.wallet;
        let found = run(&fx, &lib, move |s, lib| async move {
            let (to, who) = (stranger().to_bech32m_string(Network::Regtest), alice());
            earlier::standing(&s, wallet, &*lib, Some(&to), named.then_some(&who)).await
        });
        let unchecked = "shielded.earlier_unchecked";
        assert_eq!(found.unwrap_err().code(), unchecked);
        for arrived in [true, false] {
            assert_eq!(answer(&fx, &lib, at, arrived), Err(unchecked));
        }
        assert_eq!(kept(&fx, at), None);
        let refused = pay(&fx, &lib, By::Dash, named, &[]);
        assert_eq!(refused, Err(unchecked));

        lib.ledger_missing_after_scan.store(false, Ordering::SeqCst);
        assert_eq!(standing(&fx, &lib, named), asks, "asked again once scanned");
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    }
}

/// A payment never sent holds no address, and one Platform refused holds
/// nobody: neither waits for the first scan.
#[test]
fn what_holds_nobody_does_not_wait_for_the_first_scan() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    for refused in [false, true] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        if refused {
            let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
            let wallet = fx.wallet;
            run(&fx, &lib, move |s, _| async move {
                record_remaining(&s, wallet, LockKindId::Shielded, at, 5_000_000).await;
            });
        } else {
            unproved(&fx, &lib);
        }
        lib.syncs.fetch_add(1, Ordering::SeqCst);
        lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
        let syncs = lib.syncs.load(Ordering::SeqCst);
        assert_eq!(standing(&fx, &lib, false), [], "refused: {refused}");
        if refused {
            pay(&fx, &lib, By::Dash, false, &[]).unwrap();
        }
        assert_eq!(lib.syncs.load(Ordering::SeqCst), syncs, "{refused}");
    }
}

/// The background check of a payment known used, before the first scan, does
/// not say that nothing shows its arrival.
#[test]
fn a_check_before_the_first_scan_has_no_result() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    lib.syncs.fetch_add(1, Ordering::SeqCst);
    lib.ledger_missing_after_scan.store(true, Ordering::SeqCst);
    let wallet = fx.wallet;
    let settled = |lib: &Arc<FakeShielded>| {
        run(&fx, lib, move |s, lib| async move {
            shield_used::settle(&s, wallet, &*lib, at, Scan::Done).await
        })
    };
    assert_eq!(settled(&lib), Settled::Unread);
    lib.ledger_missing_after_scan.store(false, Ordering::SeqCst);
    assert_eq!(settled(&lib), Settled::No);
}

/// Where the record of the settled payments does not read, nothing is asked
/// and nothing is sent.
#[test]
fn a_record_of_settled_payments_that_does_not_read_stops_the_look() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    lib.settled_fails.store(true, Ordering::SeqCst);
    let wallet = fx.wallet;
    let found = run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, Some(&to), None).await
    });
    assert!(found.is_err(), "{found:?}");
    assert!(answer(&fx, &lib, at, true).is_err());
    assert_eq!(kept(&fx, at), None);
    for by in BOTH {
        assert!(pay(&fx, &lib, by, false, &[]).is_err(), "{by:?}");
    }
    lib.settled_fails.store(false, Ordering::SeqCst);
    let asks = [(at.txid, EarlierState::Unconfirmed)];
    assert_eq!(standing(&fx, &lib, false), asks);
}

/// Where Platform does not say whether another payment to them made a note,
/// the used one's own can't be told apart yet: that is no sign that it did
/// not arrive, so nothing is asked and nothing is sent.
#[test]
fn a_look_that_misses_an_answer_about_another_payment_is_no_answer() {
    use crate::platform::unfinished_locks::{LockKindId, record_remaining};
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let refused = unanswered(&fx, &lib, false, SpentRead::Consumed);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        record_remaining(&s, wallet, LockKindId::Shielded, refused, 5_000_000).await;
    });
    let at = unanswered(&fx, &lib, false, SpentRead::Consumed);
    let asks = [(at.txid, EarlierState::Unconfirmed)];
    assert_eq!(standing(&fx, &lib, false), asks, "no note");
    let note = delivered(&lib, at, 1);
    lib.sent.lock().unwrap().push(note);
    lib.spent_hangs.store(true, Ordering::SeqCst);
    let unchecked = [(at.txid, EarlierState::Unchecked)];
    assert_eq!(standing(&fx, &lib, false), unchecked);
    for by in BOTH {
        let refused = Err("shielded.earlier_unchecked");
        assert_eq!(pay(&fx, &lib, by, false, &[]), refused, "{by:?}");
    }
    lib.spent_hangs.store(false, Ordering::SeqCst);
    let arrived = [(at.txid, EarlierState::Arrived)];
    assert_eq!(standing(&fx, &lib, false), arrived);
    assert_eq!(*lib.settles.lock().unwrap(), [at.txid]);
}

/// An arrival the user is to be told of is listed, whoever found it, until
/// they saw it, with nothing asked of the network. One they never doubted, or
/// said themselves, is not.
#[test]
fn an_arrival_to_be_told_is_listed_until_it_is_seen() {
    for (named, finds) in [false, true]
        .into_iter()
        .flat_map(|n| [(n, Finds::Look), (n, Finds::Check)])
    {
        for said in [Some(false), Some(true), None] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
            if let Some(arrived) = said {
                assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
            }
            let note = delivered(&lib, at, 1);
            lib.sent.lock().unwrap().push(note);
            found(&fx, &lib, finds, at);
            silent(&lib);
            let asked = lib.spent_asked.lock().unwrap().len();
            let synced = lib.syncs.load(Ordering::SeqCst);
            let told = [(at.txid, EarlierState::Arrived)];
            let listed = &told[..usize::from(said == Some(false))];
            for _ in 0..2 {
                assert_eq!(standing(&fx, &lib, named), listed, "{said:?} {finds:?}");
            }
            assert_eq!(lib.spent_asked.lock().unwrap().len(), asked);
            assert_eq!(lib.syncs.load(Ordering::SeqCst), synced);
            if said == Some(false) {
                assert_eq!(pay(&fx, &lib, By::Dash, named, &[]), ARRIVED);
                assert_eq!(standing(&fx, &lib, named), told, "nobody saw it yet");
                assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
            }
            assert_eq!(standing(&fx, &lib, named), []);
            pay(&fx, &lib, By::Dash, named, &[]).unwrap();
        }
    }
}

/// Beside an arrival that is listed, a payment that asks is still noted as
/// doubted: it is the one Send says something of.
#[test]
fn an_arrival_listed_first_hides_no_doubt() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let two = [0; 2].map(|_| unanswered(&fx, &lib, false, SpentRead::Unspent));
    let reads = |at, read| {
        lib.spent_reads.lock().unwrap().insert(at, read);
    };
    let [first, next] = two;
    reads(first, SpentRead::Consumed);
    assert_eq!(answer(&fx, &lib, first, false), Ok(PaymentArrival::Said));
    // Its note is linked to it.
    let (scope, key) = (
        format!("shield-dispatch:{}", fx.wallet),
        format!("activity:{}", first.txid),
    );
    fx.engine
        .block_on(fx.s.appdb_op(move |db| db.set_setting_durable(&scope, &key, Some("1"))))
        .unwrap();
    let arrived = (first.txid, EarlierState::Arrived);
    let warns = [arrived, (next.txid, EarlierState::Warn)];
    assert_eq!(standing(&fx, &lib, false), warns);
    reads(next, SpentRead::Unread);
    for at in two {
        untell(&fx, at);
    }
    assert_eq!(tells(&fx), []);
    let asks = [arrived, (next.txid, EarlierState::Unchecked)];
    assert_eq!(standing(&fx, &lib, false), asks);
    assert_eq!(tells(&fx), [next.txid]);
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
        assert_eq!(pay(&fx, &lib, by, false, &[]), arrived, "until it is seen");
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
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
        assert!(began.elapsed() >= LOOK - earlier::GLANCE && began.elapsed() < LOOK * 2);
        assert_eq!(tells(&fx), [at.txid], "said of it, so noted");
        untell(&fx, at);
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
/// it, and a used one can't be checked. Synced, it warns, as it can't be
/// finished. Once used it asks, with no amount to name.
#[test]
fn a_payment_with_no_record_waits_for_the_sync() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    *lib.rows_read.lock().unwrap() = Some(None);
    let reads = |named, state| assert_eq!(standing(&fx, &lib, named), [(at.txid, state)]);
    let now = |read| lib.spent_reads.lock().unwrap().insert(at, read);
    reads(true, EarlierState::Syncing);
    reads(false, EarlierState::Warn);
    now(SpentRead::Consumed);
    reads(true, EarlierState::Unchecked);
    now(SpentRead::Unspent);
    caught_up(&fx);
    reads(true, EarlierState::Warn);
    now(SpentRead::Consumed);
    reads(true, EarlierState::Unconfirmed);
    let wallet = fx.wallet;
    let found = run(&fx, &lib, move |s, lib| async move {
        let to = stranger().to_bech32m_string(Network::Regtest);
        earlier::standing(&s, wallet, &*lib, Some(&to), None).await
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

/// The journal's record of a spend `id` of `kind` that took the note
/// `[id; 32]`, `status` what became of it.
pub(super) fn journaled(fx: &Fixture, id: u8, kind: ArtifactKind, status: ArtifactStatus) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let artifact = NewShieldedArtifact {
        source_account: 0,
        activity: [id; 32],
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some([id; 32]),
        kind: Some(kind),
        anchor: Some([7; 32]),
        identity_id: None,
        selected: vec![[id; 32]],
        published: vec![[id; 32]],
    };
    fx.engine.block_on(async move {
        (s.leases.record_shielded_artifact(wallet, artifact).await).unwrap();
        if status != ArtifactStatus::Registered {
            (s.leases)
                .settle_shielded_artifact(wallet, [id; 32], status, None, true)
                .await
                .unwrap();
        } else {
            // It went out, and no pass has settled it yet.
            (s.leases)
                .note_spent_nullifiers_off_thread(wallet, vec![[id; 32]])
                .await;
        }
    });
}

/// A later send from the Shielded balance counts for the username it paid,
/// wherever they receive now.
#[test]
fn a_later_send_to_the_username_counts_at_any_address() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    journaled(
        &fx,
        0xa3,
        ArtifactKind::Transfer,
        ArtifactStatus::Registered,
    );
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

/// Whom it paid is not known: it may have been anyone, who can pay all the same.
#[test]
fn a_payment_with_a_lost_recipient_warns() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Consumed);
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
    let warned = [(at.txid, EarlierState::Warn)];
    for named in [true, false] {
        assert_eq!(standing(&fx, &lib, named), warned);
        for by in BOTH {
            let open = Err("shielded.earlier_open");
            assert_eq!(pay(&fx, &lib, by, named, &[]), open);
            pay(&fx, &lib, by, named, &[at]).unwrap();
        }
    }
    // Only a username is meant: whichever balance pays, it is named.
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    paid_to(&fx, at.txid, true, Some(Some("{")));
    for by in BOTH {
        let open = Err("shielded.earlier_open");
        let elsewhere =
            |named, accepted: &[OutPoint]| pay_to(&fx, &lib, payee(), by, named, accepted);
        assert_eq!(elsewhere(true, &[]), open, "{by:?}");
        elsewhere(true, &[at]).unwrap();
        elsewhere(false, &[]).unwrap();
    }
}

/// What else the wallet signs a lock for pays nobody at a Shielded address, and
/// neither does a payment to an address of its own: none has such a note, and
/// none is asked about.
#[test]
fn only_a_payment_to_somebody_else_is_asked_about() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    for (n, step) in [
        "shield/1/funding",
        "topup/0-1/funding",
        "registration/7/funding",
        "paddr/1/funding",
    ]
    .into_iter()
    .enumerate()
    {
        let txid = Txid::from_byte_array([n as u8 + 1; 32]);
        fx.s.leases.signed_here(fx.wallet, step, txid);
        assert_eq!(fx.s.leases.shield_payments(fx.wallet).len(), 0, "{step}");
    }
    let at = unanswered(&fx, &lib, false, SpentRead::Unspent);
    paid_to(&fx, at.txid, false, None);
    let own = format!(
        "INSERT INTO settings_kv (scope, key, value)
         VALUES ('shield-dispatch:{}', 'own:{}', '1')",
        fx.wallet, at.txid
    );
    assert_eq!(standing(&fx, &lib, true).len(), 1);
    sql(&fx, &own);
    for who in [ALICE, BOB, None] {
        assert_eq!(asks_of(&fx, &lib, who, stranger()).0, vec![], "{who:?}");
    }
}

/// An open payment as 1.0.1 and 1.0.2 recorded it says to whom it was: it is
/// asked about by name and amount, and of nobody else.
#[test]
fn a_payment_of_an_older_version_says_to_whom_it_was() {
    for before in [true, false] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        as_an_older_version(&fx, at.txid, before);
        let wallet = fx.wallet;
        let step = fx.s.leases.shield_payment_step(wallet, at.txid);
        let (scope, step) = (format!("shield-dispatch:{wallet}"), step.unwrap().unwrap());
        let s = Arc::clone(&fx.s);
        let of = move |key: String| s.live().unwrap().appdb.setting(&scope, &key).unwrap();
        // Their only two notes of whom it paid, in their form.
        let to = stranger().to_bech32m_string(Network::Regtest);
        let (salt, address) = (of(step.clone()).unwrap(), to);
        assert_eq!(salt.split_once(':').unwrap(), (&salt[..32], &*address));
        let name = of(format!("payee:{step}")).unwrap();
        assert_eq!(name, serde_json::to_string(&alice()).unwrap());

        let (states, ..) = asks_of(&fx, &lib, ALICE, stranger());
        assert_eq!(states[0].1, EarlierState::Finish);
        assert!(states[0].0.is_some(), "its amount is said");
        assert_eq!(asks_of(&fx, &lib, BOB, payee()).0, vec![]);
        assert_eq!(asks_of(&fx, &lib, None, payee()).0, vec![]);
    }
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
        let warned = (lost.txid, EarlierState::Warn);
        let asked = [warned, (at.txid, EarlierState::Unconfirmed)];
        assert_eq!(standing(&fx, &lib, false), asked);
        // One note could be either's. Two could be neither's, with no list of
        // those from before.
        for cmx in 1..=(if listed { 1 } else { 2 }) {
            let note = delivered(&lib, at, cmx);
            lib.sent.lock().unwrap().push(note);
            assert_eq!(standing(&fx, &lib, false), asked, "{listed} {cmx}");
        }
        assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));
        assert_eq!(standing(&fx, &lib, false), [warned]);
        pay(&fx, &lib, By::Shielded, false, &[lost]).unwrap();
    }
}

/// Changes what is recorded of whom the payment by `txid` paid: whether its
/// address `reads`, and the note of its username where `payee` is given,
/// `Some(None)` for no note.
pub(super) fn paid_to(fx: &Fixture, txid: Txid, reads: bool, payee: Option<Option<&'static str>>) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move {
            let step = s.leases.shield_payment_step(wallet, txid).unwrap().unwrap();
            let scope = format!("shield-dispatch:{wallet}");
            s.appdb_op(move |db| {
                // Not its own any more, with the address as before.
                let kept = db.setting(&scope, &step)?.unwrap_or_default();
                let whole = kept.trim_start_matches('!');
                let address = if reads {
                    whole.into()
                } else {
                    format!("!{whole}")
                };
                db.set_setting_durable(&scope, &step, Some(&address))?;
                match payee {
                    Some(note) => db.set_setting_durable(&scope, &format!("payee:{step}"), note),
                    None => Ok(()),
                }
            })
            .await
        })
        .unwrap();
}

/// Whom a new payment pays: alice, somebody else, or an address alone.
const ALICE: Option<u8> = Some(0x41);
const BOB: Option<u8> = Some(0x42);

/// What a payment to `who` at `to` is asked, and whether it goes, first with
/// nothing accepted, then once the user was warned of all of it.
fn asks_of(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    who: Option<u8>,
    to: OrchardAddress,
) -> (Vec<(Option<u64>, EarlierState)>, Paid, Paid) {
    let wallet = fx.wallet;
    let payee = who.map(|n| crate::platform::ShieldPayee {
        identity: dpp::prelude::Identifier::new([n; 32])
            .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
        username: None,
        dash: None,
    });
    run(fx, lib, move |s, lib| async move {
        let to = to.to_bech32m_string(Network::Regtest);
        let found = earlier::standing(&s, wallet, &*lib, Some(&to), payee.as_ref()).await;
        let found = found.unwrap();
        let all: Vec<Txid> = (found.iter()).map(|p| p.txid.parse().unwrap()).collect();
        let mut goes = Vec::new();
        for accepted in [&[][..], &all[..]] {
            let paid = earlier::admit(&s, wallet, &*lib, &to, payee.as_ref(), accepted, false);
            goes.push(paid.await.map(|_| ()).map_err(|e| e.code()));
        }
        let states = found.into_iter().map(|p| (p.duffs, p.state)).collect();
        (states, goes[0], goes[1])
    })
}

/// Among payments to others, one whose record does not say whom it paid: who
/// may have been its recipient is warned of it and can pay all the same, and
/// nobody else is asked anything. That ends once its result is known.
#[test]
fn a_payment_that_may_be_theirs_is_warned_of() {
    const HERS: &str =
        r#"{"identity":"5PjDJaGfSPJj4tFzMRCiuuAasKg5n8dJKXKenhuwZexx","username":7}"#;
    // It was to the stranger's address, the new one is to another.
    let here = payee();
    // The note of the address, that of the username, and who may be meant.
    let cases = [
        // It names a username, not which: its address is another one's too.
        (true, Some(Some("{")), [true, true, false]),
        // It says who it was.
        (true, Some(Some(HERS)), [true, false, false]),
        (false, Some(Some(HERS)), [true, false, true]),
        // It was to an address alone, which no note says.
        (false, Some(None), [true, true, true]),
        (false, Some(Some("{")), [true, true, true]),
        (true, Some(Some("")), [true, true, false]),
    ];
    for (address, name, asked) in cases {
        for now in [SpentRead::Unspent, SpentRead::Consumed, SpentRead::Unread] {
            let fx = Fixture::new(0);
            let lib = real_rows(&fx);
            let case = format!("{address:?} {name:?} {now:?}");
            pay(&fx, &lib, By::Dash, false, &[]).unwrap();
            let at = unanswered(&fx, &lib, true, now);
            paid_to(&fx, at.txid, address, name);
            for (who, asked) in [ALICE, BOB, None].into_iter().zip(asked) {
                let (states, goes, warned) = asks_of(&fx, &lib, who, here);
                if !asked {
                    assert_eq!((states, goes), (vec![], Ok(())), "{who:?} {case}");
                    continue;
                }
                let open = Err("shielded.earlier_open");
                let sure = who == ALICE && name == Some(Some(HERS));
                if !sure || now == SpentRead::Unspent {
                    assert_eq!(states.len(), 1, "{who:?} {case}");
                    assert_eq!(states[0].1, EarlierState::Warn, "{who:?} {case}");
                    assert_eq!(states[0].0.is_none(), !sure, "{who:?} {case}");
                    assert_eq!((goes, warned), (open, Ok(())), "{who:?} {case}");
                } else {
                    assert!(goes.is_err(), "{who:?} {case}");
                }
            }
            untell(&fx, at);
            let settled = dw_appdb::dispatch::TopUpSettled::Applied;
            let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
            fx.engine
                .block_on(async move { s.leases.settle_top_up(wallet, at.txid, settled).await })
                .unwrap();
            for who in [ALICE, BOB, None] {
                let (states, goes, _) = asks_of(&fx, &lib, who, here);
                assert_eq!((states, goes), (vec![], Ok(())), "settled: {who:?} {case}");
            }
        }
    }
}

/// An arrival is told among other payments, whatever the user had answered.
#[test]
fn an_arrival_is_told_whatever_became_of_the_answer() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
    let at = arrived_after_all(&fx, &lib, Some("{"));
    // A note for each of the two.
    let note = delivered(&lib, at, 2);
    lib.sent.lock().unwrap().push(note);
    untell(&fx, at);
    assert_eq!(
        standing(&fx, &lib, false),
        [(at.txid, EarlierState::Arrived)]
    );
    for by in BOTH {
        assert_eq!(pay(&fx, &lib, by, false, &[]), ARRIVED);
    }
    assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Shown));
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
}

/// A later payment counts as made to them too where its note does not say to
/// whom: a Finish of the first one would pay them again.
#[test]
fn a_later_payment_that_may_be_theirs_counts_as_paid_since() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    pay_to(&fx, &lib, payee(), By::Dash, false, &[]).unwrap();
    let later = lib.funded.lock().unwrap().last().unwrap().outpoint.txid;
    let since = || {
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, lib| async move {
            let paid = earlier::payments(&s, wallet, &*lib, earlier::LOOK).await;
            paid.unwrap().since(at.txid).unwrap().is_some()
        })
    };
    for (address, note, state, counts) in [
        (true, None, EarlierState::Finish, false),
        (true, Some("{"), EarlierState::Warn, true),
        (false, None, EarlierState::Warn, true),
    ] {
        paid_to(&fx, later, address, Some(note));
        assert_eq!(standing(&fx, &lib, true), [(at.txid, state)], "{note:?}");
        assert_eq!(since(), counts, "{note:?}");
    }
}

/// "Send anyway" to somebody else ends no question of the one it was to: they
/// are told once it arrived.
#[test]
fn going_past_a_payment_that_may_be_theirs_ends_nothing() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    let at = no_result(&fx, &lib, true, SpentRead::Unspent);
    paid_to(&fx, at.txid, true, Some(Some("{")));
    assert_eq!(tells(&fx), [at.txid]);
    pay_to(&fx, &lib, payee(), By::Shielded, true, &[at]).unwrap();
    assert_eq!(tells(&fx), [at.txid]);
    paid_to(&fx, at.txid, true, Some(None));
    pay(&fx, &lib, By::Shielded, false, &[at]).unwrap();
    assert_eq!(tells(&fx), [], "to them");
}

/// Of many notes each concerns only whom it could be about.
#[test]
fn a_note_says_nothing_of_the_others() {
    let fx = Fixture::new(0);
    let lib = real_rows(&fx);
    pay(&fx, &lib, By::Dash, false, &[]).unwrap();
    let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
    paid_to(&fx, at.txid, true, Some(Some("x")));
    sql(
        &fx,
        "UPDATE settings_kv SET value = CAST(x'ff' AS TEXT) WHERE key LIKE 'payee:%' AND value = 'x'",
    );
    for (who, warned) in [(ALICE, true), (BOB, true), (None, false)] {
        let (states, goes, then) = asks_of(&fx, &lib, who, payee());
        assert_eq!(states.len(), usize::from(warned), "{who:?}");
        assert_eq!((goes.is_ok(), then), (!warned, Ok(())), "{who:?}");
    }
}

/// The open payment by `at` as the status lists it.
fn listed_as(fx: &Fixture, lib: &Arc<FakeShielded>, at: OutPoint) -> PendingShield {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let status = pool::status(&*lib).await.unwrap();
        let status = pool::marked_status(&s, wallet, &*lib, status).await;
        (status.unwrap().pending_shields.into_iter())
            .find(|p| p.txid == at.txid.to_string())
            .unwrap()
    })
}

/// The app starts again; the library has its rows of the locks `at` as before.
fn restarts(fx: &mut Fixture, lib: &Arc<FakeShielded>, at: &[OutPoint]) {
    let rows: Vec<_> = (at.iter())
        .map(|at| fx.engine.block_on(lib.row(*at)).unwrap())
        .collect();
    reopen(fx, lib);
    for row in rows {
        fx.engine.block_on(lib.track(row, false));
    }
}

/// A payment whose address is not known is answered for like any other once its
/// Dash was used: that ends its warning for everyone, for good, and no other's.
#[test]
fn an_answer_needs_no_address() {
    for (named, arrived) in [(true, false), (false, false), (false, true)] {
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let other = unanswered(&fx, &lib, false, SpentRead::Consumed);
        paid_to(&fx, other.txid, false, None);
        let at = unanswered(&fx, &lib, named, SpentRead::Consumed);
        paid_to(&fx, at.txid, false, None);
        // Whoever it names is asked, anyone else warned.
        let mine = if named {
            EarlierState::Unconfirmed
        } else {
            EarlierState::Warn
        };
        let both = [(other.txid, EarlierState::Warn), (at.txid, mine)];
        assert_eq!(standing(&fx, &lib, true), both);
        let listed = listed_as(&fx, &lib, at);
        assert!(listed.recipient_unavailable && listed.used && listed.said.is_none());
        assert_eq!(listed.recipient_user.is_some(), named);

        assert_eq!(answer(&fx, &lib, at, arrived), Ok(PaymentArrival::Said));
        for restarted in [false, true] {
            if restarted {
                restarts(&mut fx, &lib, &[other, at]);
            }
            assert_eq!(standing(&fx, &lib, true), both[..1], "{restarted}");
            assert_eq!(standing(&fx, &lib, false), both[..1], "{restarted}");
            let said = listed_as(&fx, &lib, at).said.unwrap();
            assert_eq!(said.arrived, arrived);
        }
        pay(&fx, &lib, By::Shielded, true, &[other]).unwrap();
    }
}

/// A noted doubt is told, and noted anew, whatever its mark is.
#[test]
fn a_noted_doubt_is_told_whatever_its_mark() {
    for mark in ["CAST(x'ff' AS TEXT)", "'x'", "''"] {
        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = no_result(&fx, &lib, false, SpentRead::Consumed);
        assert_eq!(tells(&fx), [at.txid]);
        sql(
            &fx,
            &format!("UPDATE settings_kv SET value = {mark} WHERE key LIKE 'tell:%'"),
        );
        let note = delivered(&lib, at, 1);
        lib.sent.lock().unwrap().push(note);
        assert_eq!(pay(&fx, &lib, By::Dash, false, &[]), ARRIVED, "{mark}");

        let fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let at = no_result(&fx, &lib, false, SpentRead::Unspent);
        sql(
            &fx,
            &format!("UPDATE settings_kv SET value = {mark} WHERE key LIKE 'tell:%'"),
        );
        let refused = pay(&fx, &lib, By::Dash, false, &[]);
        assert!(refused.is_err(), "{mark}");
        assert!(tells(&fx).contains(&at.txid), "{mark}");
    }
}

/// Platform proves the Dash unused, and nothing can finish the payment: "It
/// didn't arrive" ends what is asked of it, and only that. Its Dash stays what
/// it was, and the wallet never pays with it again.
#[test]
fn a_payment_nothing_can_finish_ends_with_the_answer() {
    for name in [None, Some(None)] {
        let mut fx = Fixture::new(0);
        let lib = real_rows(&fx);
        let other = unanswered(&fx, &lib, false, SpentRead::Unspent);
        paid_to(&fx, other.txid, false, None);
        let at = unanswered(&fx, &lib, true, SpentRead::Unspent);
        // As long as its address reads, only a Finish ends it.
        let open = Err("shielded.earlier_open");
        assert_eq!(answer(&fx, &lib, at, false), open);
        paid_to(&fx, at.txid, false, name);
        let warned = |at: OutPoint| (at.txid, EarlierState::Warn);
        assert_eq!(standing(&fx, &lib, true), [warned(other), warned(at)]);
        assert_eq!(answer(&fx, &lib, at, true), open, "it can't have arrived");
        assert_eq!(standing(&fx, &lib, true), [warned(other), warned(at)]);
        let before = listed_as(&fx, &lib, at);
        assert_eq!(answer(&fx, &lib, at, false), Ok(PaymentArrival::Said));

        let signed = lib.recipients.lock().unwrap().len();
        for restarted in [false, true] {
            if restarted {
                restarts(&mut fx, &lib, &[other, at]);
            }
            assert_eq!(standing(&fx, &lib, true), [warned(other)], "{restarted}");
            assert_eq!(standing(&fx, &lib, false), [warned(other)], "{restarted}");
            let now = listed_as(&fx, &lib, at);
            assert!(!now.said.as_ref().unwrap().arrived && !now.used);
            assert_eq!(PendingShield { said: None, ..now }, before, "{restarted}");
            checked_open(&fx, &lib, &Arc::default());
            for reads in [false, true] {
                paid_to(&fx, at.txid, reads, name);
                assert!(listed_as(&fx, &lib, at).said.is_some());
                let refused = Err("platform.unavailable");
                assert_eq!(finishes(&fx, &lib, at), refused, "{restarted} {reads}");
                assert_eq!(standing(&fx, &lib, true), [warned(other)], "{restarted}");
            }
            paid_to(&fx, at.txid, false, name);
        }
        assert_eq!(lib.recipients.lock().unwrap().len(), signed, "sent again");
        pay(&fx, &lib, By::Shielded, true, &[other]).unwrap();

        // Platform took it after all: nothing says that it is pending any more,
        // and the answer can be corrected.
        lib.spent_reads
            .lock()
            .unwrap()
            .insert(at, SpentRead::Consumed);
        // The background check finds it, or Send's own look.
        if name.is_none() {
            checked_open(&fx, &lib, &Arc::default());
            assert!(listed_as(&fx, &lib, at).used);
        }
        assert_eq!(standing(&fx, &lib, true), [warned(other)]);
        assert!(listed_as(&fx, &lib, at).used);
        assert_eq!(answer(&fx, &lib, at, true), Ok(PaymentArrival::Said));
    }
}

/// The user's Finish of the payment by `at`, with an approval of what is shown.
fn finishes(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    at: OutPoint,
) -> Result<ShieldState, &'static str> {
    let (wallet, plan) = (
        fx.wallet,
        listed_as(fx, lib, at).payment_plan.or(Some([7; 32])),
    );
    run(fx, lib, move |s, lib| async move {
        let grant = payment_grant(&s, wallet, 1, plan);
        pool::resume(&s, wallet, &*lib, &at.txid.to_string(), &grant).await
    })
    .map(|done| done.state)
    .map_err(|e| e.code())
}
