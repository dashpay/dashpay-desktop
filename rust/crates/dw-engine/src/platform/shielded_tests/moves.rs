//! A move out of Shielded larger than one transition carries
//! (`shielded_move`): its plan and Max, one grant for every transition, a
//! stop before any transition that differs from the review, and a resume
//! after a stop or a kill at each boundary that never sends a transition
//! twice.

use std::collections::HashMap;
use std::time::Instant;

use dpp::shielded::compute_shielded_unshield_fee;
use dpp::shielded::compute_shielded_withdrawal_fee;

use platform_wallet::key_wallet_manager::WalletManager;

use super::super::incoming::PurchaseIntent;
use super::super::shielded::ShieldedSpendQuote;
use super::super::shielded_move::plan_tests::{
    account_0, lay_out_of, plan_of, plan_of_sources, prune_now, read_all, read_raw,
    rows_added_after, run_stored, whole_of, whole_of_sources, write, write_raw,
};
use super::super::shielded_move::{
    self as moves, MoveRecord, MoveStep, RECORD_V, ShieldedMoveState as State,
    ShieldedMoveTo as To, StepNote,
};
use super::super::{PaymentSync, ReviewedMove};
use super::*;

const DASH: u64 = 100_000_000_000;

fn wfee(notes: usize) -> u64 {
    compute_shielded_withdrawal_fee(notes.max(2), version(LATEST)).unwrap()
}

fn ufee(notes: usize) -> u64 {
    compute_shielded_unshield_fee(notes.max(2), version(LATEST)).unwrap()
}

/// Six notes of 1 DASH and three of 0.5: 7.5 DASH that one transition
/// cannot move.
fn nine() -> Vec<ShieldedNote> {
    let mut notes: Vec<ShieldedNote> = (10..16).map(|n| note(n, DASH)).collect();
    notes.extend((16..19).map(|n| note(n, DASH / 2)));
    notes
}

fn wallet_of(notes: Vec<ShieldedNote>) -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded::default());
    *lib.notes_now.lock().unwrap() = Some(notes);
    lib.consumes.store(true, Ordering::SeqCst);
    lib
}

fn start(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    to: To,
    credits: u64,
    grant: &str,
) -> Result<moves::ShieldedMoveOutcome, ShieldedError> {
    let (wallet, grant) = (fx.wallet, grant.to_owned());
    run(fx, lib, move |s, lib| async move {
        let own = (false, crate::platform::MovePurpose::Own);
        moves::start(&s, wallet, &*lib, (to, None), (credits, None), &grant, own).await
    })
}

fn finish(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    id: &str,
    grant: &str,
) -> Result<moves::ShieldedMoveOutcome, ShieldedError> {
    let (wallet, id, grant) = (fx.wallet, id.to_owned(), grant.to_owned());
    run(fx, lib, move |s, lib| async move {
        moves::finish(&s, wallet, &*lib, &id, &grant).await
    })
}

fn quote(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    to: To,
    credits: u64,
) -> Result<ShieldedSpendQuote, ShieldedError> {
    run(fx, lib, move |_, lib| async move {
        moves::move_quote(&*lib, to, credits, moves::MAX_TRANSITIONS).await
    })
}

fn records(fx: &Fixture) -> Vec<MoveRecord> {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move { read_all(&s, wallet).await })
}

/// Writes `record`, tagged with the wallet's key as a start tags it.
fn put(fx: &Fixture, record: &MoveRecord) {
    put_as_is(fx, &tagged(fx, record));
}

/// Writes `record` with the tag it has, or none.
fn put_as_is(fx: &Fixture, record: &MoveRecord) {
    let (s, wallet, record) = (Arc::clone(&fx.s), fx.wallet, record.clone());
    fx.engine
        .block_on(async move { write(&s, wallet, &record).await });
}

/// `record` tagged under the shielded spend key of a lease of the wallet's,
/// as a start tags its record.
fn tagged(fx: &Fixture, record: &MoveRecord) -> MoveRecord {
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(1)]);
    let key = (fx.s.lease_for(&fx.wallet, &lease).unwrap().unwrap())
        .call_shielded_spend_key()
        .unwrap();
    let mut record = record.clone();
    record.tag = Some(moves::tag_of(&key, fx.wallet, &record).unwrap());
    fx.s.end_flow(lease).unwrap();
    record
}

/// A record of the plan of `credits` over `notes` to the wallet's receive
/// address, each step noted as `notes_of` says.
fn record_of(notes: &[ShieldedNote], credits: u64, noted: &[StepNote]) -> MoveRecord {
    let mut steps = plan_of(notes, credits, To::Core, version(LATEST)).unwrap();
    for (s, n) in steps.iter_mut().zip(noted) {
        s.noted = n.clone();
    }
    MoveRecord {
        v: RECORD_V,
        id: "feed".into(),
        to: To::Core,
        address: core_address(9).to_string(),
        created_at: 1,
        steps,
        dismissed: false,
        opening: false,
        tag: None,
        purchase: None,
    }
}

/// Marks spent, in `lib`, the notes of `step` (Platform executed it).
fn spend_notes(lib: &FakeShielded, step: &MoveStep) {
    let gone: HashSet<String> = step.notes.iter().cloned().collect();
    let mut now = lib.notes_now.lock().unwrap();
    let notes = now.clone().unwrap();
    let mut all = lib.all_notes.lock().unwrap();
    let mut every = all.clone().unwrap_or_else(|| notes.clone());
    for n in every.iter_mut() {
        if gone.contains(&hex::encode(n.nullifier)) {
            n.is_spent = true;
        }
    }
    *all = Some(every);
    *now = Some(
        (notes.into_iter())
            .filter(|n| !gone.contains(&hex::encode(n.nullifier)))
            .collect(),
    );
}

/// Takes `step`'s notes out of the free set without spending them (the
/// library holds them for a transition it finishes).
fn hold_notes(lib: &FakeShielded, step: &MoveStep) {
    let gone: HashSet<String> = step.notes.iter().cloned().collect();
    let mut now = lib.notes_now.lock().unwrap();
    let notes = now.clone().unwrap();
    *now = Some(
        (notes.into_iter())
            .filter(|n| !gone.contains(&hex::encode(n.nullifier)))
            .collect(),
    );
}

// MARK: the plan and Max

/// The formula: one transition moves the six largest notes less their fee;
/// a move moves every note less the fee of each transition.
#[test]
fn max_is_every_note_less_each_transitions_fee() {
    let v = version(LATEST);
    let notes = nine();
    let one = 6 * DASH - wfee(6);
    let all = 6 * DASH + 3 * (DASH / 2) - wfee(6) - wfee(3);
    assert_eq!(whole_of(&notes, To::Core, v), (all, true));
    let steps = plan_of(&notes, all, To::Core, v).unwrap();
    assert_eq!(
        steps.iter().map(|s| (s.credits, s.fee)).collect::<Vec<_>>(),
        vec![(one, wfee(6)), (3 * (DASH / 2) - wfee(3), wfee(3))]
    );
    assert_eq!(steps[0].notes.len(), 6);
    assert_eq!(steps[1].notes.len(), 3);
    let to_platform = 6 * DASH + 3 * (DASH / 2) - ufee(6) - ufee(3);
    assert_eq!(whole_of(&notes, To::Platform, v), (to_platform, true));

    // At the one-transition cap and under it: one transition, its own fee.
    let at_cap = plan_of(&notes, one, To::Core, v).unwrap();
    assert_eq!(at_cap.len(), 1);
    assert_eq!(at_cap[0].fee, wfee(6));
    let under = plan_of(&notes, DASH, To::Core, v).unwrap();
    assert_eq!(under.len(), 1);
    assert_eq!(under[0].fee, wfee(2));
    // Just above the cap: two, the first spending its six notes whole.
    let above = plan_of(&notes, one + DASH / 10, To::Core, v).unwrap();
    assert_eq!(above.len(), 2);
    assert_eq!(above[0].credits, one);
    assert_eq!(above[1].credits, DASH / 10);
}

/// The owner's case: 17.04 held, the six largest move 14.80 after their
/// fee, the other 2.24 in four notes.
#[test]
fn the_owners_case_moves_17_03_in_two_transitions() {
    let v = version(LATEST);
    let big = (14_80 * DASH / 100 + wfee(6)) / 6;
    let mut notes: Vec<ShieldedNote> = (10..16).map(|n| note(n, big)).collect();
    let small = (17_04 * DASH / 100 - 6 * big) / 4;
    notes.extend((16..20).map(|n| note(n, small)));
    let (all, every) = whole_of(&notes, To::Core, v);
    assert!(every);
    assert_eq!(all, 6 * big + 4 * small - wfee(6) - wfee(4));
    let one = whole_of(&notes[..6], To::Core, v).0;
    assert_eq!(one, 6 * big - wfee(6));
    // At protocol 15: fees of 0.0037476 and 0.0030062 DASH; one transition
    // moves 14.80, every note 17.0332 (to four places).
    assert_eq!(LATEST, 15);
    assert_eq!((wfee(6), wfee(4)), (374_760_000, 300_620_000));
    let round = |credits: u64, places: u64| (credits + places / 2) / places;
    assert_eq!(round(one, DASH / 100), 14_80);
    assert_eq!(round(all, DASH / 10_000), 17_0332);
    assert_eq!(all + wfee(6) + wfee(4), 6 * big + 4 * small);
}

/// Many small receipts: Max stops at the ceiling of transitions, and says
/// the notes are not all taken.
#[test]
fn max_stops_at_the_ceiling_of_transitions() {
    let v = version(LATEST);
    let max = moves::MAX_TRANSITIONS;
    let notes: Vec<ShieldedNote> = (0..6 * max as u64 + 6)
        .map(|n| note(n, DASH / 10))
        .collect();
    let (all, every) = whole_of(&notes, To::Core, v);
    assert_eq!(all, max as u64 * (6 * (DASH / 10) - wfee(6)));
    assert!(!every);
    assert_eq!(plan_of(&notes, all, To::Core, v).unwrap().len(), max);
    assert!(plan_of(&notes, all + 1, To::Core, v).is_none());
}

/// Sixty-six notes of 0.1 (6.6 DASH), more than eight transitions take:
/// on the vault's key Max is the whole balance less eleven transitions'
/// fees, to the Dash wallet and to Platform. Its quote says eleven
/// transitions and their summed fee, and one grant sends all eleven.
#[test]
fn max_moves_sixty_six_notes_whole_in_eleven_transitions() {
    let tenths = || (0..66).map(|n| note(n, DASH / 10)).collect::<Vec<_>>();
    for to in [To::Core, To::Platform] {
        let (kind, fee) = match to {
            To::Core => (moves::ShieldedSpendKind::Core, wfee(6)),
            To::Platform => (moves::ShieldedSpendKind::Platform, ufee(6)),
        };
        let fx = Fixture::new(0);
        let lib = wallet_of(tenths());
        let one = 6 * (DASH / 10) - fee;
        let most = most_of(&fx, &lib, kind, moves::MAX_TRANSITIONS);
        assert_eq!(
            (most.whole, most.whole_every, most.rest),
            (11 * one, true, 0),
            "{to:?}"
        );
        let q = quote(&fx, &lib, to, most.whole).unwrap();
        assert_eq!(
            (q.transitions, q.fee_credits, q.total_credits),
            (11, 11 * fee, 66 * (DASH / 10)),
            "{to:?}"
        );
        let got = start(&fx, &lib, to, most.whole, &fx.grant(q.total_credits)).unwrap();
        assert_eq!(
            (got.view.state, got.view.transitions, got.view.fee_credits),
            (State::Done, 11, 11 * fee),
            "{to:?}"
        );
        assert_eq!(lib.spent().len(), 11, "{to:?}");
        assert!(lib.notes_now.lock().unwrap().as_ref().unwrap().is_empty());
    }
}

/// A quote says how many transitions it takes: one for what one
/// transition carries, else the plan's.
#[test]
fn a_quote_says_how_many_transitions_it_takes() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let q = quote(&fx, &lib, To::Core, DASH).unwrap();
    assert_eq!(q.transitions, 1);
    let all = 6 * DASH + 3 * (DASH / 2) - wfee(6) - wfee(3);
    let q = quote(&fx, &lib, To::Core, all).unwrap();
    assert_eq!((q.transitions, q.fee_credits), (2, wfee(6) + wfee(3)));
}

/// Beyond what one move takes, Max says what later moves would move: on a
/// lease's own key, the five transitions' rest; past the vault key's
/// ceiling, the transitions over it. A Send is one transition, never more.
#[test]
fn max_says_what_later_moves_would_move() {
    let fx = Fixture::new(0);
    let core = moves::ShieldedSpendKind::Core;
    let one = 6 * (DASH / 10) - wfee(6);
    let lib = wallet_of((0..66).map(|n| note(n, DASH / 10)).collect());
    let own = most_of(&fx, &lib, core, moves::MAX_TRANSITIONS_OWN_KEY);
    assert_eq!(
        (own.whole, own.whole_every, own.rest),
        (5 * one, false, 6 * one)
    );
    let send = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Send,
        moves::MAX_TRANSITIONS,
    );
    assert_eq!(send.rest, 0);

    let max = moves::MAX_TRANSITIONS as u64;
    let lib = wallet_of((0..6 * max + 6).map(|n| note(n, DASH / 10)).collect());
    let most = most_of(&fx, &lib, core, moves::MAX_TRANSITIONS);
    assert_eq!(
        (most.whole, most.whole_every, most.rest),
        (max * one, false, one)
    );

    // Notes worth less than their fee move in no move: nothing is left for
    // a later one.
    let mut notes = nine();
    let action = wfee(3) - wfee(2);
    notes.extend((30..33).map(|n| note(n, action / 2)));
    let lib = wallet_of(notes);
    let most = most_of(&fx, &lib, core, moves::MAX_TRANSITIONS);
    assert_eq!((most.whole_every, most.rest), (false, 0));
}

/// A note worth less than the fee of its action, and a last transition
/// under the withdrawal minimum, are left out of Max.
#[test]
fn a_transition_under_its_fee_or_the_minimum_is_left_out() {
    let v = version(LATEST);
    let all = 6 * DASH + 3 * (DASH / 2) - wfee(6) - wfee(3);
    let mut notes = nine();
    let action = wfee(3) - wfee(2);
    notes.extend((30..33).map(|n| note(n, action / 2)));
    assert_eq!(whole_of(&notes, To::Core, v), (all, false));

    let min = Rules::at(v).unwrap().min;
    let mut notes: Vec<ShieldedNote> = (10..22).map(|n| note(n, DASH)).collect();
    notes.push(note(40, min));
    let twelve = 12 * DASH - 2 * wfee(6);
    assert_eq!(whole_of(&notes, To::Core, v), (twelve, false));
    assert!(plan_of(&notes, twelve + 1, To::Core, v).is_none());
}

/// The quote above the cap is the plan's totals; above the plan's most,
/// `insufficient_funds` whose figures give that most in one derivation.
#[test]
fn the_quote_sums_the_fees_and_a_refusal_names_the_most() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let q = quote(&fx, &lib, To::Core, all).unwrap();
    assert_eq!(q.credits, all);
    assert_eq!(q.fee_credits, wfee(6) + wfee(3));
    assert_eq!(q.total_credits, 7 * DASH + DASH / 2);
    assert_eq!(q.grant.max_credits, q.total_credits);
    let v = version(LATEST);
    let arrives = expected_duffs(6 * DASH - wfee(6), v).unwrap()
        + expected_duffs(3 * (DASH / 2) - wfee(3), v).unwrap();
    assert_eq!(q.expected_duffs, Some(arrives));

    let probe = 7 * DASH + DASH / 2;
    let e = quote(&fx, &lib, To::Core, probe).unwrap_err();
    let ShieldedError::InsufficientFunds { needed, available } = e else {
        panic!("{e:?}")
    };
    assert_eq!(available - (needed - probe), all);

    // The ordinary quote of one transition is unchanged.
    let one = quote(&fx, &lib, To::Core, DASH).unwrap();
    let single = run(&fx, &lib, |_, lib| async move {
        pool::unshield_quote(&*lib, DASH, None).await
    })
    .unwrap();
    assert_eq!(one, single);
}

// MARK: moves

/// Max from Shielded moves every note in two transitions under one grant of
/// the reviewed total; the grant is charged exactly that.
#[test]
fn a_move_of_every_note_runs_two_transitions_under_one_grant() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(7 * DASH + DASH / 2)]);
    let started = Instant::now();
    let got = start(&fx, &lib, To::Core, all, &lease).unwrap();
    eprintln!("two transitions in the harness: {:?}", started.elapsed());
    assert_eq!(got.view.state, State::Done);
    assert_eq!(got.view.moved_credits, all);
    assert_eq!(got.view.fee_credits, wfee(6) + wfee(3));
    assert_eq!((got.view.transitions, got.view.done_transitions), (2, 2));
    let spent = lib.spent();
    assert_eq!(
        spent
            .iter()
            .map(|s| (s.operation, s.credits))
            .collect::<Vec<_>>(),
        vec![
            ("withdraw", 6 * DASH - wfee(6)),
            ("withdraw", 3 * (DASH / 2) - wfee(3))
        ]
    );
    assert_eq!(spent[0].to, spent[1].to, "one address for every transition");
    assert_eq!(fx.credits_spent(&lease), 7 * DASH + DASH / 2);
    assert!(lib.notes_now.lock().unwrap().as_ref().unwrap().is_empty());
    let kept = records(&fx);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].steps.iter().all(|s| s.noted == StepNote::Done));
    assert!(
        kept[0].steps.iter().all(|s| s.account == 0),
        "account 0's alone"
    );
}

/// A vault grant (not a lease) is redeemed once and covers both
/// transitions.
#[test]
fn one_vault_grant_covers_every_transition() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let grant = fx.grant(7 * DASH + DASH / 2);
    let got = start(
        &fx,
        &lib,
        To::Platform,
        all + wfee(6) + wfee(3) - ufee(6) - ufee(3),
        &grant,
    )
    .unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2);
    assert!(lib.spent().iter().all(|s| s.operation == "unshield"));
    assert!(!fx.unused(&grant));
}

/// At or under the cap the move is the ordinary spend: one transition, its
/// fee, no record.
#[test]
fn at_the_cap_a_move_is_one_ordinary_transition() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let one = 6 * DASH - wfee(6);
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(6 * DASH)]);
    let got = start(&fx, &lib, To::Core, one, &lease).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(got.view.id, None);
    assert_eq!(lib.spent().len(), 1);
    assert_eq!(fx.credits_spent(&lease), 6 * DASH);
    assert!(records(&fx).is_empty());
}

/// A grant short of the plan's total is refused before anything: the grant
/// kept, nothing sent, no record.
#[test]
fn a_grant_short_of_the_total_is_refused_before_anything() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let grant = fx.grant(7 * DASH);
    let e = start(&fx, &lib, To::Core, all, &grant).unwrap_err();
    assert_eq!(e.code(), "platform.grant_exceeded");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    assert!(records(&fx).is_empty());
}

/// A note of the second transition spent elsewhere after the first: the
/// move stops before signing it, says what moved, and keeps the rest.
#[test]
fn a_note_spent_elsewhere_stops_the_move_before_its_transition() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.after_spend.lock().unwrap() = Some(Box::new(|n, lib: &FakeShielded| {
        if n == 0 {
            let mut now = lib.notes_now.lock().unwrap();
            now.as_mut().unwrap().retain(|n| n.position != 18);
        }
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let grant = fx.grant(7 * DASH + DASH / 2);
    let got = start(&fx, &lib, To::Core, all, &grant).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert_eq!(got.stopped.as_deref(), Some("shielded.coins_changed"));
    assert_eq!(
        lib.spent().len(),
        1,
        "the second transition was never signed"
    );
    // Nothing resumes it.
    let id = got.view.id.unwrap();
    let again = finish(&fx, &lib, &id, &fx.grant(DASH)).unwrap();
    assert_eq!(again.view.state, State::Stopped);
    assert_eq!(lib.spent().len(), 1);
}

/// A transition whose fee would differ from the review stops the move
/// before it is signed.
#[test]
fn a_fee_unlike_the_review_stops_before_signing() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    record.steps[1].fee += 1;
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let got = finish(&fx, &lib, "feed", &fx.grant(2 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert_eq!(got.stopped.as_deref(), Some("shielded.coins_changed"));
    assert!(lib.spent().is_empty());
    assert!(records(&fx)[0].dismissed, "it never runs again");
    let again = finish(&fx, &lib, "feed", &fx.grant(2 * DASH)).unwrap();
    assert_eq!(again.view.state, State::Stopped);
    assert!(lib.spent().is_empty());
}

/// The first transition refused with nothing sent: the call's error, and
/// nothing of the move runs later.
#[test]
fn a_refused_first_transition_is_the_calls_error_and_never_runs_later() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((0, PlatformWalletError::ShieldedBuildError("x".into())));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let e = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap_err();
    assert_eq!(lib.spent().len(), 1);
    let kept = records(&fx);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].dismissed, "{e:?}");
    let got = finish(&fx, &lib, &kept[0].id, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert_eq!(got.view.moved_credits, 0);
    assert_eq!(lib.spent().len(), 1);
}

/// A transition noted handed off whose notes read free is noted planned
/// again at the next read, so a later spend of those notes elsewhere never
/// counts as this move's.
#[test]
fn a_handed_off_transition_whose_notes_read_free_is_planned_again() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let wallet = fx.wallet;
    let read = |fx: &Fixture, lib: &Arc<FakeShielded>| {
        run(fx, lib, move |s, lib| async move {
            moves::views(&s, wallet, &*lib).await
        })
        .unwrap()
    };
    assert_eq!(read(&fx, &lib)[0].state, State::Unfinished);
    assert_eq!(records(&fx)[0].steps[1].noted, StepNote::Planned);
    // Another payment then takes those notes.
    spend_notes(&lib, &record.steps[1]);
    let after = read(&fx, &lib);
    assert_eq!(after[0].state, State::Stopped);
    assert_eq!(after[0].moved_credits, 6 * DASH - wfee(6));
}

/// While the wallet holds a spend whose record was lost, a finish is
/// refused as any send is, before the grant: nothing signed.
#[test]
fn a_finish_waits_for_an_unrecorded_spend() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move {
            (s.leases)
                .record_unrecorded_spend(wallet, [9; 32], [7; 32], vec![[200; 32]])
                .await
        })
        .unwrap();
    let grant = fx.grant(10 * DASH);
    let e = finish(&fx, &lib, "feed", &grant).unwrap_err();
    assert_eq!(e.code(), "shielded.unrecorded_spend");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
}

/// A refusal of the second transition with nothing sent leaves the move
/// unfinished; a finish runs only the rest.
#[test]
fn a_refused_transition_resumes_and_runs_only_the_rest() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((1, PlatformWalletError::ShieldedBuildError("x".into())));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    let rest = 3 * (DASH / 2);
    assert_eq!(got.view.remaining_credits, rest);
    let id = got.view.id.unwrap();

    // Short of what is left: refused, nothing signed.
    let short = fx.grant(rest - 1);
    assert_eq!(
        finish(&fx, &lib, &id, &short).unwrap_err().code(),
        "platform.grant_exceeded"
    );
    assert!(fx.unused(&short));
    assert_eq!(lib.spent().len(), 2);

    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * DASH)]);
    let done = finish(&fx, &lib, &id, &lease).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(done.view.moved_credits, all);
    assert_eq!(fx.credits_spent(&lease), rest, "only the reviewed rest");
    assert_eq!(lib.spent().len(), 3);
    // Idempotent: a second finish sends nothing.
    let again = finish(&fx, &lib, &id, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(again.view.state, State::Done);
    assert_eq!(lib.spent().len(), 3);
}

/// An unconfirmed second transition leaves the move pending: nothing runs
/// it again.
#[test]
fn an_unconfirmed_transition_is_pending_and_never_sent_again() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        1,
        PlatformWalletError::ShieldedSpendUnconfirmed {
            refusal: None,
            operation: "withdraw",
            reason: "timeout".into(),
        },
    ));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Pending);
    let id = got.view.id.unwrap();
    let record = &records(&fx)[0];
    assert_eq!(record.steps[1].noted, StepNote::Pending);
    hold_notes(&lib, &record.steps[1]);
    let again = finish(&fx, &lib, &id, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(again.view.state, State::Pending);
    assert_eq!(lib.spent().len(), 2);
}

/// The library's refusal of an opening transition, as the tests inject it.
const OPENING_REFUSED: &str = "the opening transition, refused by the test library";

/// `got` is the injected refusal itself: not the outcome write's error nor a
/// failed read of the notes, which share its code.
fn is_the_opening_refusal<T: std::fmt::Debug>(got: &Result<T, ShieldedError>) {
    match got {
        Err(ShieldedError::Platform(PlatformError::Internal { detail })) => {
            assert!(
                detail.contains(OPENING_REFUSED),
                "another internal error: {got:?}"
            )
        }
        _ => panic!("not the opening's refusal: {got:?}"),
    }
}

/// While the library has a transition, the stored record's text changes:
/// the outcome's compare-and-swap write is refused, as a write that fails.
fn outcome_write_fails(fx: &Fixture, lib: &FakeShielded) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let db = &s.live().unwrap().appdb;
        for (key, raw) in db.settings_with_prefix(&scope, "shielded-move:").unwrap() {
            let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let other = serde_json::to_string_pretty(&value).unwrap();
            db.set_scoped_settings_if_durable(None, &[(&scope, &key, Some(&other))])
                .unwrap();
        }
        true
    }));
}

/// The opening transition refused with nothing sent while its outcome
/// cannot be written: the move reads stopped, never pending or unfinished,
/// and a Finish signs nothing (#2411).
#[test]
fn an_opening_refused_while_its_record_cannot_be_written_reads_stopped() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedBuildError(OPENING_REFUSED.into()),
    ));
    outcome_write_fails(&fx, &lib);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2));
    *lib.probe.lock().unwrap() = None;
    is_the_opening_refusal(&got);
    let shown = views(&fx, &lib);
    assert!(
        shown
            .iter()
            .all(|v| !v.can_finish && v.state != State::Unfinished),
        "{shown:?}"
    );
    let id = records(&fx)[0].id.clone();
    let sent = lib.spent().len();
    let _ = finish(&fx, &lib, &id, &fx.grant(10 * DASH));
    assert_eq!(lib.spent().len(), sent, "a Finish signs nothing");
}

/// An opening transition that may have gone keeps its own path when its
/// outcome cannot be written: pending while the library holds it, and,
/// once it went, the rest finishes.
#[test]
fn an_unconfirmed_opening_whose_record_cannot_be_written_resumes_once_it_went() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedSpendUnconfirmed {
            refusal: None,
            operation: "withdraw",
            reason: "timeout".into(),
        },
    ));
    outcome_write_fails(&fx, &lib);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    *lib.probe.lock().unwrap() = None;
    assert_eq!(got.view.state, State::Pending);
    let record = records(&fx)[0].clone();
    hold_notes(&lib, &record.steps[0]);
    assert_eq!(views(&fx, &lib)[0].state, State::Pending);
    spend_notes(&lib, &record.steps[0]);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Unfinished, true)
    );
    let got = finish(&fx, &lib, &record.id, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2, "the opening once, then the rest");
}

// MARK: kill and resume

/// The app was killed at each boundary of a two-transition move; a finish
/// after the restart sends exactly the transitions that never went.
#[test]
fn a_kill_at_every_boundary_resumes_without_sending_twice() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    struct Cell {
        name: &'static str,
        noted: [StepNote; 2],
        /// Step 0's notes: spent (Platform executed it) or held.
        first: Option<bool>,
        second: Option<bool>,
        state: State,
        after: State,
        sent: usize,
    }
    use StepNote::*;
    let cells = [
        Cell {
            name: "record written, first not handed off",
            noted: [Sending, Planned],
            first: None,
            second: None,
            state: State::Unfinished,
            after: State::Done,
            sent: 2,
        },
        Cell {
            name: "first sent and executed, not noted",
            noted: [Sending, Planned],
            first: Some(true),
            second: None,
            state: State::Unfinished,
            after: State::Done,
            sent: 1,
        },
        Cell {
            name: "first sent, held by the library",
            noted: [Sending, Planned],
            first: Some(false),
            second: None,
            state: State::Pending,
            after: State::Pending,
            sent: 0,
        },
        Cell {
            name: "between transitions",
            noted: [Done, Planned],
            first: Some(true),
            second: None,
            state: State::Unfinished,
            after: State::Done,
            sent: 1,
        },
        Cell {
            name: "second handed off, not sent",
            noted: [Done, Sending],
            first: Some(true),
            second: None,
            state: State::Unfinished,
            after: State::Done,
            sent: 1,
        },
        Cell {
            name: "second sent and held",
            noted: [Done, Sending],
            first: Some(true),
            second: Some(false),
            state: State::Pending,
            after: State::Pending,
            sent: 0,
        },
        Cell {
            name: "after the last, before its note",
            noted: [Done, Sending],
            first: Some(true),
            second: Some(true),
            state: State::Done,
            after: State::Done,
            sent: 0,
        },
    ];
    for cell in cells {
        let fx = Fixture::new(0);
        let notes = nine();
        let record = record_of(&notes, all, &cell.noted);
        let lib = wallet_of(notes);
        for (i, gone) in [cell.first, cell.second].into_iter().enumerate() {
            match gone {
                Some(true) => spend_notes(&lib, &record.steps[i]),
                Some(false) => hold_notes(&lib, &record.steps[i]),
                None => {}
            }
        }
        put(&fx, &record);
        let views = run(&fx, &lib, {
            let wallet = fx.wallet;
            move |s, lib| async move { moves::views(&s, wallet, &*lib).await }
        })
        .unwrap();
        assert_eq!(views[0].state, cell.state, "{}", cell.name);
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * DASH)]);
        let got = finish(&fx, &lib, "feed", &lease).unwrap();
        assert_eq!(got.view.state, cell.after, "{}", cell.name);
        assert_eq!(lib.spent().len(), cell.sent, "{}", cell.name);
        let charged: u64 = (record.steps.iter().rev().take(cell.sent))
            .map(|s| s.credits + s.fee)
            .sum();
        if cell.sent > 0 {
            assert_eq!(fx.credits_spent(&lease), charged, "{}", cell.name);
        }
    }
}

/// A kill after a new move's record was written and before its opening
/// transition went to the library (the record says its opening is in
/// flight, its notes all read free): nothing moved, and the move reads
/// stopped, whole in Shielded, never unfinished; a Finish signs nothing.
#[test]
fn a_kill_before_a_new_moves_opening_hand_off_reads_stopped() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    record.opening = true;
    let lib = wallet_of(notes);
    put(&fx, &record);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish, shown[0].moved_credits),
        (State::Stopped, false, 0)
    );
    assert_eq!(shown[0].left_credits, 7 * DASH + DASH / 2);
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert!(lib.spent().is_empty());
}

/// The opening flag only reads the state now. A flagged opening that went
/// (its notes read spent at the first read after a kill) reads unfinished,
/// and a Finish sends exactly the rest; nothing was written as dismissed.
/// One first read with its notes free and spent only later reads as the
/// same record without the flag does: its step was noted planned again, so
/// the later spend is another's (a step is moved only by its own
/// transition).
#[test]
fn a_flagged_opening_that_went_after_all_resumes_the_rest() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let fx = Fixture::new(0);
    let notes = nine();
    let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    record.opening = true;
    let lib = wallet_of(notes.clone());
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Unfinished, true)
    );
    assert!(
        !records(&fx)[0].dismissed,
        "the stop is read, never written"
    );
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(
        (lib.spent().iter()).map(|s| s.credits).collect::<Vec<_>>(),
        vec![record.steps[1].credits]
    );
    let read = |opening: bool| {
        let fx = Fixture::new(0);
        let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
        record.opening = opening;
        let lib = wallet_of(notes.clone());
        put(&fx, &record);
        let first = views(&fx, &lib)[0].state;
        spend_notes(&lib, &record.steps[0]);
        let later = views(&fx, &lib)[0].clone();
        let _ = finish(&fx, &lib, "feed", &fx.grant(10 * DASH));
        (first, later.state, later.can_finish, lib.spent().len())
    };
    assert_eq!(read(false), (State::Unfinished, State::Stopped, false, 0));
    assert_eq!(read(true), (State::Stopped, State::Stopped, false, 0));
}

/// No path signs a flagged record's opening while its notes read free: a
/// Finish stops before it, as the view does, and so does the run itself,
/// asked directly past a Finish's checks.
#[test]
fn a_finish_never_signs_a_flagged_opening_that_never_went() {
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    for (noted, direct) in [
        (StepNote::Sending, false),
        (StepNote::Planned, false),
        (StepNote::Sending, true),
        (StepNote::Planned, true),
    ] {
        let fx = Fixture::new(0);
        let mut record = record_of(&notes, all, &[noted.clone(), StepNote::Planned]);
        record.opening = true;
        let lib = wallet_of(notes.clone());
        put(&fx, &record);
        if direct {
            let (wallet, grant) = (fx.wallet, fx.grant(10 * DASH));
            let ran = run(&fx, &lib, move |s, lib| async move {
                run_stored(&s, wallet, &*lib, "feed", &grant).await
            })
            .unwrap();
            assert!(ran.opening);
        } else {
            let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
            assert_eq!(got.view.state, State::Stopped);
        }
        assert!(lib.spent().is_empty(), "{noted:?}, direct: {direct}");
    }
}

/// The opening's outcome clears the flag in the write that notes it: an
/// unconfirmed opening is noted pending with the flag gone, and reads
/// pending while the library holds it, as without the flag.
#[test]
fn an_unconfirmed_opening_once_noted_reads_as_without_the_flag() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedSpendUnconfirmed {
            refusal: None,
            operation: "withdraw",
            reason: "timeout".into(),
        },
    ));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    let kept = records(&fx)[0].clone();
    assert_eq!(
        (kept.steps[0].noted.clone(), kept.opening),
        (StepNote::Pending, false)
    );
    assert_eq!(views(&fx, &lib)[0].state, State::Pending);
}

/// A move read stopped because its opening never went is pruned once old,
/// as a dismissed one is.
#[test]
fn a_flagged_move_that_never_began_is_pruned_once_old() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    record.opening = true;
    let lib = wallet_of(notes);
    put(&fx, &record);
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, lib| async move {
        prune_now(&s, wallet, &*lib).await;
        Ok::<_, ShieldedError>(())
    })
    .unwrap();
    assert!(records(&fx).is_empty());
}

/// A record as builds before the opening flag wrote it (no `opening` key)
/// reads and finishes as it did: one whose opening was handed off with its
/// notes free, and one mid-move with its opening done.
#[test]
fn a_record_without_the_opening_flag_reads_and_finishes_as_before() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    for (noted, sent) in [
        ([StepNote::Sending, StepNote::Planned], 2),
        ([StepNote::Done, StepNote::Planned], 1),
    ] {
        let fx = Fixture::new(0);
        let notes = nine();
        let record = tagged(&fx, &record_of(&notes, all, &noted));
        let lib = wallet_of(notes);
        if noted[0] == StepNote::Done {
            spend_notes(&lib, &record.steps[0]);
        }
        let raw = serde_json::to_string(&record).unwrap();
        assert!(!raw.contains("\"opening\""));
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine
            .block_on(async move { write_raw(&s, wallet, "feed", &raw).await });
        let shown = views(&fx, &lib);
        assert_eq!(
            (shown[0].state, shown[0].can_finish),
            (State::Unfinished, true)
        );
        let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
        assert_eq!(got.view.state, State::Done);
        assert_eq!(lib.spent().len(), sent);
    }
}

/// A dismissed move runs nothing more.
#[test]
fn a_dismissed_move_runs_nothing() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let wallet = fx.wallet;
    let view = run(&fx, &lib, move |s, lib| async move {
        moves::dismiss(&s, wallet, &*lib, "feed").await
    })
    .unwrap();
    assert_eq!(view.state, State::Stopped);
    assert_eq!(view.moved_credits, 6 * DASH - wfee(6));
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert!(lib.spent().is_empty());
}

/// A dismissal is written before the notes are read: when that read then
/// fails, the call still answers the stopped move, from its record.
#[test]
fn a_dismissal_answers_from_the_record_when_the_notes_cannot_be_read() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    lib.notes_unreadable.store(true, Ordering::SeqCst);
    let wallet = fx.wallet;
    let view = run(&fx, &lib, move |s, lib| async move {
        moves::dismiss(&s, wallet, &*lib, "feed").await
    })
    .unwrap();
    assert_eq!(view.state, State::Stopped);
    assert!(records(&fx)[0].dismissed);
}

/// Finishing a move the user already stopped runs nothing, and its progress
/// closes on no refusal it never met; a stop a refusal made still closes on
/// that refusal.
#[test]
fn finishing_a_dismissed_move_reports_no_refusal() {
    use super::super::shielded::move_progress;
    use crate::{EngineEvent, MoveProgressStatus};
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    record.dismissed = true;
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(
        (got.view.state, got.stopped.as_deref()),
        (State::Stopped, None)
    );
    let mut refused = got.clone();
    refused.stopped = Some("shielded.coins_changed".into());
    let statuses = |events: &[EngineEvent]| -> Vec<MoveProgressStatus> {
        (events.iter())
            .filter_map(|e| match e {
                EngineEvent::MoveProgress { status, .. } => Some(status.clone()),
                _ => None,
            })
            .collect()
    };
    for (outcome, want) in [
        (got, vec![MoveProgressStatus::Running]),
        (
            refused,
            vec![
                MoveProgressStatus::Running,
                MoveProgressStatus::Failed {
                    code: "shielded.coins_changed".into(),
                },
            ],
        ),
    ] {
        fx.events.0.lock().unwrap().clear();
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        fx.engine
            .block_on(move_progress::report_move(
                &s,
                wallet,
                Some(7),
                async move { Ok(outcome) },
                move_progress::move_outcome,
            ))
            .unwrap();
        let seen = statuses(&fx.events.0.lock().unwrap());
        assert_eq!(seen, want);
    }
}

/// A step refused earlier whose notes something else spent is not counted
/// as moved.
#[test]
fn notes_spent_by_another_spend_never_count_as_moved() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(
        &notes,
        all,
        &[
            StepNote::Done,
            StepNote::Refused {
                code: "platform.unavailable".into(),
            },
        ],
    );
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    spend_notes(&lib, &record.steps[1]);
    put(&fx, &record);
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert!(lib.spent().is_empty());
}

/// The lease ends after the first transition (its key lapsed, or the vault
/// locked): the second is not signed, the move is unfinished, and a finish
/// under a new grant of what is left runs it.
#[test]
fn a_lease_that_ends_mid_move_stops_before_signing_and_resumes() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(7 * DASH + DASH / 2)]);
    let (s, wallet, l) = (Arc::clone(&fx.s), fx.wallet, lease.clone());
    *lib.after_spend.lock().unwrap() = Some(Box::new(move |n, _: &FakeShielded| {
        if n == 0 {
            s.lease_for(&wallet, &l).unwrap().unwrap().end();
        }
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &lease).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    assert!(got.stopped.is_some());
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert_eq!(lib.spent().len(), 1, "nothing signed after the lease ended");
    assert_eq!(records(&fx)[0].steps[1].noted, StepNote::Planned);
    let id = got.view.id.unwrap();
    let done = finish(&fx, &lib, &id, &fx.grant(got.view.remaining_credits)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2);
}

// MARK: the record trusts nothing it names

fn views(fx: &Fixture, lib: &Arc<FakeShielded>) -> Vec<moves::ShieldedMoveView> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        moves::views(&s, wallet, &*lib).await
    })
    .unwrap()
}

/// A record whose address is not the wallet's (edited, or written whole by
/// something that can write `app.sqlite`) is never paid: it reads stopped,
/// and a finish is refused before the grant is read, nothing signed, the
/// move stopped for good.
#[test]
fn a_record_naming_an_address_not_the_wallets_is_never_paid() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mainnet_own = own_platform(0).to_bech32m_string(Network::Mainnet);
    let mainnet_core = Address::new(
        Network::Mainnet,
        Payload::PubkeyHash(PubkeyHash::from_byte_array([9; 20])),
    );
    for (to, address) in [
        (To::Core, mainnet_core.to_string()),
        (To::Core, "not an address".to_owned()),
        (To::Platform, mainnet_own),
    ] {
        let fx = Fixture::new(0);
        let notes = nine();
        let mut record = record_of(&notes, all, &[StepNote::Planned, StepNote::Planned]);
        (record.to, record.address) = (to, address.clone());
        let lib = wallet_of(notes);
        put(&fx, &record);
        assert_eq!(views(&fx, &lib)[0].state, State::Stopped, "{address}");
        let grant = fx.grant(10 * DASH);
        let e = finish(&fx, &lib, "feed", &grant).unwrap_err();
        assert_eq!(e.code(), "shielded.invalid_address", "{address}");
        assert!(fx.unused(&grant), "{address}");
        assert!(lib.spent().is_empty(), "{address}");
        assert!(records(&fx)[0].dismissed, "{address}");
    }
}

/// A Core address of the network the wallet's keys do not derive now (one a
/// reload has not resolved yet) is never paid, and the move waits rather
/// than stops: no Finish is offered, and once the keys derive it again the
/// move finishes as reviewed.
#[test]
fn a_core_address_not_resolved_yet_waits_and_finishes_once_it_does() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let address = core_address(3).to_string();
    record.address = address.clone();
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish, shown[0].resolving),
        (State::Unfinished, false, true)
    );
    let grant = fx.grant(10 * DASH);
    let e = finish(&fx, &lib, "feed", &grant).unwrap_err();
    assert_eq!(e.code(), "shielded.invalid_address");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    assert!(!records(&fx)[0].dismissed, "it waits, not stopped");
    // The keys derive it again (a full sync re-warmed the account).
    lib.own_core.lock().unwrap().insert(address);
    let shown = views(&fx, &lib);
    assert!(shown[0].can_finish && !shown[0].resolving);
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 1);
}

/// A Platform address of the network that is not among the account's
/// addresses read now waits, as a Core one does: never paid, no Finish, not
/// stopped; once the account holds it again the move finishes as reviewed.
#[test]
fn a_platform_address_not_in_the_account_yet_waits_and_finishes_once_it_is() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - ufee(6) - ufee(3);
    let mut steps = plan_of(&notes, all, To::Platform, version(LATEST)).unwrap();
    steps[0].noted = StepNote::Done;
    let address = own_platform(7);
    let record = MoveRecord {
        v: RECORD_V,
        id: "feed".into(),
        to: To::Platform,
        address: platform_text(address),
        created_at: 1,
        steps,
        dismissed: false,
        opening: false,
        tag: None,
        purchase: None,
    };
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish, shown[0].resolving),
        (State::Unfinished, false, true)
    );
    let grant = fx.grant(10 * DASH);
    let e = finish(&fx, &lib, "feed", &grant).unwrap_err();
    assert_eq!(e.code(), "shielded.invalid_address");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    assert!(!records(&fx)[0].dismissed, "it waits, not stopped");
    (lib.platform.lock().unwrap().as_mut().unwrap().addresses).insert(address);
    let shown = views(&fx, &lib);
    assert!(shown[0].can_finish && !shown[0].resolving);
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 1);
}

/// The address is checked at every transition: one that stops resolving
/// between transitions is not paid, and the move waits for it.
#[test]
fn the_address_is_the_wallets_at_every_transition() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.after_spend.lock().unwrap() = Some(Box::new(|n, lib: &FakeShielded| {
        if n == 0 {
            lib.own_core.lock().unwrap().clear();
        }
    }));
    let other = core_address(4).to_string();
    lib.own_core.lock().unwrap().insert(other.clone());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let notes = nine();
    let mut record = record_of(&notes, all, &[StepNote::Planned, StepNote::Planned]);
    record.address = other;
    put(&fx, &record);
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    assert_eq!(got.stopped.as_deref(), Some("shielded.invalid_address"));
    assert_eq!(lib.spent().len(), 1);
    assert!(!records(&fx)[0].dismissed);
}

/// A record of another version is shown, never acted on, and left when the
/// user dismisses it.
#[test]
fn a_record_of_another_version_is_shown_and_never_run() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Planned, StepNote::Planned]);
    record.v = RECORD_V + 1;
    let lib = wallet_of(notes);
    let (s, wallet, raw) = (
        Arc::clone(&fx.s),
        fx.wallet,
        serde_json::to_string(&record).unwrap(),
    );
    fx.engine
        .block_on(async move { write_raw(&s, wallet, "feed", &raw).await });
    let shown = views(&fx, &lib);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].state, State::Unreadable);
    let grant = fx.grant(10 * DASH);
    assert!(finish(&fx, &lib, "feed", &grant).is_err());
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    let left = run(&fx, &lib, move |s, lib| async move {
        moves::dismiss(&s, wallet, &*lib, "feed").await
    })
    .unwrap();
    assert_eq!(left.state, State::Unreadable);
    assert!(views(&fx, &lib).is_empty());
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let kept = fx
        .engine
        .block_on(async move { read_raw(&s, wallet, "feed").await });
    assert_eq!(
        kept,
        Some(serde_json::to_string(&record).unwrap()),
        "left as it is"
    );
}

/// A record is written against the text stored, not a re-serialization of
/// it: one stored in another layout still runs.
#[test]
fn a_write_compares_the_stored_text() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = tagged(
        &fx,
        &record_of(&notes, all, &[StepNote::Done, StepNote::Planned]),
    );
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    let (s, wallet, raw) = (
        Arc::clone(&fx.s),
        fx.wallet,
        serde_json::to_string_pretty(&record).unwrap(),
    );
    fx.engine
        .block_on(async move { write_raw(&s, wallet, "feed", &raw).await });
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(lib.spent().len(), 1);
}

/// A record written before steps named their account reads as account
/// 0's, and its rest is finished from account 0.
#[test]
fn a_record_from_before_steps_named_their_account_finishes_on_account_0() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = tagged(
        &fx,
        &record_of(&notes, all, &[StepNote::Done, StepNote::Planned]),
    );
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    let mut old = serde_json::to_value(&record).unwrap();
    for step in old["steps"].as_array_mut().unwrap() {
        step.as_object_mut().unwrap().remove("account").unwrap();
    }
    let raw = serde_json::to_string(&old).unwrap();
    assert!(!raw.contains("\"account\""));
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move { write_raw(&s, wallet, "feed", &raw).await });
    let read = records(&fx);
    assert_eq!(read.len(), 1);
    assert!(read[0].steps.iter().all(|s| s.account == 0));
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Done);
    let spent = lib.spent();
    assert_eq!(
        spent
            .iter()
            .map(|s| (s.account, s.credits))
            .collect::<Vec<_>>(),
        vec![(0, 3 * (DASH / 2) - wfee(3))]
    );
}

// MARK: a step is moved only by its own transition

/// The reviewers' case: a transition noted pending whose notes the library
/// released, and another spend taking them before anything read the moves.
/// The other spend settles the move first: its step is never counted moved.
#[test]
fn another_spend_of_a_released_steps_notes_never_counts_as_moved() {
    for noted in [StepNote::Pending, StepNote::Sending] {
        let fx = Fixture::new(0);
        let notes = nine();
        let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
        let record = record_of(&notes, all, &[StepNote::Done, noted.clone()]);
        let lib = wallet_of(notes);
        spend_notes(&lib, &record.steps[0]);
        put(&fx, &record);
        let (wallet, credits) = (fx.wallet, record.steps[1].credits);
        let grant = fx.grant(2 * DASH);
        let paid = run(&fx, &lib, move |s, lib| async move {
            pool::unshield(
                &s,
                wallet,
                &*lib,
                credits,
                None,
                &grant,
                (false, crate::platform::MovePurpose::Own),
            )
            .await
        });
        assert!(paid.is_ok(), "{noted:?}: {paid:?}");
        assert_eq!(lib.spent().len(), 1);
        let after = views(&fx, &lib);
        assert_eq!(after[0].state, State::Stopped, "{noted:?}");
        assert_eq!(after[0].moved_credits, 6 * DASH - wfee(6), "{noted:?}");
        assert_eq!(after[0].left_credits, 0, "{noted:?}");
        assert_eq!(records(&fx)[0].steps[1].noted, StepNote::Planned);
    }
}

/// The mirror: the move's own transition, held by the library, confirms
/// while another spend of other notes runs: it is the move's, moved.
#[test]
fn a_held_step_confirming_beside_another_spend_is_moved() {
    let fx = Fixture::new(0);
    let mut notes = nine();
    notes.push(note(40, 2 * DASH));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&nine(), all, &[StepNote::Done, StepNote::Pending]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    hold_notes(&lib, &record.steps[1]);
    put(&fx, &record);
    let wallet = fx.wallet;
    let grant = fx.grant(3 * DASH);
    let paid = run(&fx, &lib, move |s, lib| async move {
        pool::unshield(
            &s,
            wallet,
            &*lib,
            DASH,
            None,
            &grant,
            (false, crate::platform::MovePurpose::Own),
        )
        .await
    });
    assert!(paid.is_ok(), "{paid:?}");
    assert_eq!(records(&fx)[0].steps[1].noted, StepNote::Pending);
    // Platform executes the move's own held transition.
    let step = record.steps[1].clone();
    let mut all_now = lib.all_notes.lock().unwrap();
    for n in all_now.as_mut().unwrap().iter_mut() {
        if step.notes.contains(&hex::encode(n.nullifier)) {
            n.is_spent = true;
        }
    }
    drop(all_now);
    let after = views(&fx, &lib);
    assert_eq!(after[0].state, State::Done);
    assert_eq!(after[0].moved_credits, all);
}

// MARK: what the line says

/// "What is left" is read from the notes: every note of the transitions not
/// done that is still free, fees included; nothing once they were spent
/// elsewhere.
#[test]
fn what_is_left_is_the_free_notes_of_the_steps_not_done() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let shown = views(&fx, &lib);
    assert_eq!(shown[0].moved_credits, 6 * DASH - wfee(6));
    assert_eq!(
        shown[0].left_credits,
        3 * (DASH / 2),
        "the unrun fee stays too"
    );
    // One of them spent elsewhere: only what is still free.
    {
        let mut now = lib.notes_now.lock().unwrap();
        now.as_mut().unwrap().retain(|n| n.position != 18);
    }
    let shown = views(&fx, &lib);
    assert_eq!(shown[0].state, State::Stopped);
    assert_eq!(shown[0].left_credits, 2 * (DASH / 2));
    spend_notes(&lib, &record.steps[1]);
    assert_eq!(views(&fx, &lib)[0].left_credits, 0);
}

// MARK: write order

/// Each transition is noted handed off on disk before the library has it,
/// and its outcome only after the library returns.
#[test]
fn each_transition_is_noted_sending_before_the_library_has_it() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let on_disk = |s: &crate::NetworkSession, wallet: crate::WalletId| -> Vec<String> {
        let scope = dw_appdb::local_scope(&wallet.to_string());
        let rows = (s.live().unwrap().appdb)
            .settings_with_prefix(&scope, "shielded-move:")
            .unwrap();
        let Some((_, raw)) = rows.into_iter().next() else {
            return Vec::new();
        };
        let record: MoveRecord = serde_json::from_str(&raw).unwrap();
        (record.steps.iter())
            .map(|s| match s.noted {
                StepNote::Planned => "planned",
                StepNote::Sending => "sending",
                StepNote::Done => "done",
                StepNote::Pending => "pending",
                StepNote::Refused { .. } => "refused",
            })
            .map(str::to_owned)
            .collect()
    };
    type Seen = Arc<Mutex<Vec<(&'static str, Vec<String>)>>>;
    let seen: Seen = Arc::default();
    let (s, wallet, at) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(&seen));
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        at.lock().unwrap().push(("handed", on_disk(&s, wallet)));
        true
    }));
    let (s, at) = (Arc::clone(&fx.s), Arc::clone(&seen));
    *lib.after_spend.lock().unwrap() = Some(Box::new(move |_, _: &FakeShielded| {
        at.lock().unwrap().push(("returning", on_disk(&s, wallet)));
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Done);
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("handed", s(&["sending", "planned"])),
            ("returning", s(&["sending", "planned"])),
            ("handed", s(&["done", "sending"])),
            ("returning", s(&["done", "sending"])),
        ]
    );
    // Each transition's own activity row is its own.
    let kept = &records(&fx)[0];
    assert_eq!(
        (kept.steps.iter())
            .map(|s| s.activity.clone())
            .collect::<Vec<_>>(),
        vec![Some(hex::encode([150; 32])), Some(hex::encode([151; 32]))]
    );
    assert_eq!(got.view.activities.len(), 2);
}

/// A refused and an unconfirmed transition are noted as such once the
/// library returns, never before.
#[test]
fn a_refused_or_unconfirmed_transition_is_noted_after_the_library_returns() {
    for (e, want) in [
        (
            PlatformWalletError::ShieldedBuildError("x".into()),
            "refused",
        ),
        (
            PlatformWalletError::ShieldedSpendUnconfirmed {
                refusal: None,
                operation: "withdraw",
                reason: "timeout".into(),
            },
            "pending",
        ),
    ] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        *lib.fail_at.lock().unwrap() = Some((1, e));
        let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
        start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
        let noted = &records(&fx)[0].steps[1].noted;
        let got = match noted {
            StepNote::Refused { .. } => "refused",
            StepNote::Pending => "pending",
            other => panic!("{other:?}"),
        };
        assert_eq!(got, want);
    }
}

/// The notes cannot be read right after a transition went to the library
/// unconfirmed: the call says pending, not an error.
#[test]
fn an_unreadable_read_after_a_hand_off_is_pending_not_an_error() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedSpendUnconfirmed {
            refusal: None,
            operation: "withdraw",
            reason: "timeout".into(),
        },
    ));
    lib.unreadable_after_spend.store(true, Ordering::SeqCst);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Pending);
    assert_eq!(lib.spent().len(), 1);
}

/// The lease ends while a transition's library call runs (the key lapsed
/// with the keys already out): that transition still finishes, the next is
/// not signed, and the move is unfinished, finished later under a new grant.
#[test]
fn a_lease_that_ends_during_a_transition_lets_it_finish_and_signs_no_more() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(7 * DASH + DASH / 2)]);
    let (s, wallet, l) = (Arc::clone(&fx.s), fx.wallet, lease.clone());
    let ended = Arc::new(AtomicBool::new(false));
    let once = Arc::clone(&ended);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        if !once.swap(true, Ordering::SeqCst) {
            s.lease_for(&wallet, &l).unwrap().unwrap().end();
        }
        true
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &lease).unwrap();
    assert!(ended.load(Ordering::SeqCst));
    assert_eq!(got.view.state, State::Unfinished);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert_eq!(lib.spent().len(), 1);
    let done = finish(
        &fx,
        &lib,
        &got.view.id.unwrap(),
        &fx.grant(got.view.remaining_credits),
    )
    .unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2);
}

// MARK: a note received mid-move

/// A note received between transitions that the library's own selection
/// would take first: the step is not signed, and the move is not given up
/// (its notes are all free): it finishes once the new note is spent.
#[test]
fn a_note_received_mid_move_waits_and_never_stops_the_move() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.after_spend.lock().unwrap() = Some(Box::new(|n, lib: &FakeShielded| {
        if n == 0 {
            lib.notes_now
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .push(note(50, 3 * DASH));
        }
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    assert_eq!(got.stopped.as_deref(), Some("shielded.coins_changed"));
    assert_eq!(lib.spent().len(), 1);
    assert!(!records(&fx)[0].dismissed);
    // Home offers no Finish that would refuse.
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish, shown[0].resolving),
        (State::Unfinished, false, false)
    );
    // The received note is spent elsewhere: the move finishes as reviewed.
    lib.notes_now
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .retain(|n| n.position != 50);
    assert!(views(&fx, &lib)[0].can_finish);
    let id = got.view.id.unwrap();
    let done = finish(&fx, &lib, &id, &fx.grant(got.view.remaining_credits)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2);
    assert_eq!(lib.spent()[1].credits, 3 * (DASH / 2) - wfee(3));
}

// MARK: a lease's own key

/// What later moves would move never counts more than they move: a note
/// over one withdrawal's limit counts that limit to the Dash wallet, its
/// change none.
#[test]
fn later_moves_never_count_a_notes_change() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let cap = Rules::at(v).unwrap().max;
    let one = 6 * (DASH / 10) - wfee(6);
    let tenths: Vec<ShieldedNote> = (0..66).map(|n| note(n, DASH / 10)).collect();
    let lib = wallet_of_sources(vec![note(70, cap + DASH)], tenths);
    let core = moves::ShieldedSpendKind::Core;
    let own = most_of(&fx, &lib, core, moves::MAX_TRANSITIONS_OWN_KEY);
    assert_eq!((own.whole, own.rest), (cap + 4 * one, 7 * one));
    let most = most_of(&fx, &lib, core, moves::MAX_TRANSITIONS);
    assert_eq!(
        (most.whole, most.whole_every, most.rest),
        (cap + 11 * one, false, 0)
    );
}

/// A move whose lease will hold its own key (a locked vault opened for the
/// payment alone) plans at most `MAX_TRANSITIONS_OWN_KEY` transitions, so it
/// ends before that key lapses; on the vault's own key it plans up to
/// `MAX_TRANSITIONS`. Max says so and what later moves take, and more is
/// refused before anything.
#[test]
fn a_locked_vaults_move_plans_at_most_five_transitions() {
    const PASS: &[u8] = b"move passphrase";
    let fx = Fixture::new(0);
    let lib = wallet_of((0..100).map(|n| note(n, DASH / 10)).collect());
    let one = 6 * (DASH / 10) - wfee(6);
    let most = |fx: &Fixture, lib: &Arc<FakeShielded>| {
        run(fx, lib, move |s, lib| async move {
            moves::most(&*lib, moves::ShieldedSpendKind::Core, moves::ceiling(&s)).await
        })
        .unwrap()
    };
    // The vault's own key: every note, in seventeen transitions.
    assert_eq!(moves::ceiling(&fx.s), moves::MAX_TRANSITIONS);
    let all = 16 * one + 4 * (DASH / 10) - wfee(4);
    let whole = most(&fx, &lib);
    assert_eq!((whole.whole, whole.whole_every, whole.rest), (all, true, 0));
    let got = start(&fx, &lib, To::Core, 8 * one, &fx.grant(10 * DASH)).unwrap();
    assert_eq!((got.view.state, got.view.transitions), (State::Done, 8));

    // Encrypted and locked: the passphrase opens the payment alone.
    fx.engine
        .block_on(fx.s.vault_op(|v| {
            let change = v.authorize(
                dw_vault::GrantPurpose::ChangeCredential,
                None,
                dw_vault::Credential::None,
            )?;
            v.encrypt(PASS, &change.id)
        }))
        .unwrap();
    fx.engine.block_on(fx.s.lock_vault()).unwrap();
    assert_eq!(moves::ceiling(&fx.s), moves::MAX_TRANSITIONS_OWN_KEY);
    let capped = most(&fx, &lib);
    assert_eq!(capped.whole, 5 * one);
    assert!(!capped.whole_every);
    assert_eq!(capped.rest, all - 8 * one - 5 * one);
    let grant = || {
        let purpose = dw_vault::GrantPurpose::PlatformOp {
            max_duffs: 0,
            max_credits: 10 * DASH,
        };
        let credential = dw_vault::Credential::Passphrase(PASS);
        (fx.s
            .vault
            .authorize(purpose, Some(&fx.wallet.0), credential))
        .unwrap()
        .id
    };
    let own = grant();
    assert_eq!(fx.s.vault.grant_holds_key(&own), Some(true));
    // Reviewed with the vault unlocked, confirmed at five: "move up to what
    // five take first", not a balance short of it.
    let e = start(&fx, &lib, To::Core, 6 * one, &own).unwrap_err();
    assert!(
        matches!(e, ShieldedError::TooManyNotes { most, .. } if most == capped.whole),
        "{e:?}"
    );
    assert!(fx.unused(&own), "refused before anything");
    assert_eq!(lib.spent().len(), 8);
    let got = start(&fx, &lib, To::Core, 5 * one, &grant()).unwrap();
    assert_eq!((got.view.state, got.view.transitions), (State::Done, 5));
    assert_eq!(lib.spent().len(), 13);
}

// MARK: History's rows

/// A payment received while a transition runs is never taken for the
/// transition's own row: a transition that added none records none, and
/// one that added its own records that one.
#[test]
fn a_receipt_arriving_meanwhile_is_never_the_moves_row() {
    for own_rows in [false, true] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        lib.no_row_on_spend.store(!own_rows, Ordering::SeqCst);
        *lib.after_spend.lock().unwrap() = Some(Box::new(|n, lib: &FakeShielded| {
            let mut receipt = entry(Kind::Received, DASH, Status::Confirmed);
            (receipt.id, receipt.direction) = ([200 + n as u8; 32], Direction::In);
            lib.rows.lock().unwrap().push(receipt);
        }));
        let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
        let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
        assert_eq!(got.view.state, State::Done);
        let want = if own_rows {
            vec![hex::encode([150; 32]), hex::encode([151; 32])]
        } else {
            Vec::new()
        };
        assert_eq!(got.view.activities, want, "own rows: {own_rows}");
    }
}

/// A quit during a transition's library call leaves the step handed off
/// with no activity row noted, though the library wrote one: the next read
/// gives the step the one row that is its own (outgoing, of the move's
/// kind, to its address, spending exactly its notes), so History shows the
/// transition once; a receipt, a row of other notes or one another step
/// has is never taken.
#[test]
fn a_quit_during_a_transitions_call_still_gets_its_row() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    record.steps[0].activity = Some(hex::encode([150; 32]));
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    spend_notes(&lib, &record.steps[1]);
    let row = |id: u8, step: &MoveStep, credits: u64| {
        let mut row = spend_row("withdraw", &record.address, credits);
        row.id = [id; 32];
        row.spent_nullifiers = (step.notes.iter())
            .map(|n| <[u8; 32]>::try_from(hex::decode(n).unwrap()).unwrap())
            .collect();
        row
    };
    let mut receipt = entry(Kind::Received, DASH, Status::Confirmed);
    (receipt.id, receipt.direction) = ([200; 32], Direction::In);
    receipt.spent_nullifiers = row(0, &record.steps[1], 0).spent_nullifiers;
    lib.rows.lock().unwrap().extend([
        row(150, &record.steps[0], record.steps[0].credits),
        receipt,
        row(151, &record.steps[1], record.steps[1].credits),
    ]);
    put(&fx, &record);
    let want = vec![hex::encode([150; 32]), hex::encode([151; 32])];
    assert_eq!(views(&fx, &lib)[0].activities, want);
    assert_eq!(
        records(&fx)[0].steps[1].activity,
        Some(hex::encode([151; 32]))
    );
    assert_eq!(views(&fx, &lib)[0].activities, want);
}

/// A transition's row that the library writes after the move's own read and
/// before the next transition arms is given to its step by the arming's
/// settle; the move carries on from that record rather than stop on it.
#[test]
fn a_row_given_while_the_next_transition_arms_does_not_stop_the_move() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let mut row = spend_row("withdraw", &record.address, record.steps[0].credits);
    row.id = [150; 32];
    row.spent_nullifiers = (record.steps[0].notes.iter())
        .map(|n| <[u8; 32]>::try_from(hex::decode(n).unwrap()).unwrap())
        .collect();
    let mut row = Some(row);
    // Finish's check is the first; the run's own, after its settle, the
    // second.
    *lib.on_address_check.lock().unwrap() = Some(Box::new(move |n, lib: &FakeShielded| {
        if n == 1
            && let Some(row) = row.take()
        {
            lib.rows.lock().unwrap().push(row);
        }
    }));
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(lib.spent().len(), 1);
    assert_eq!(
        records(&fx)[0].steps[0].activity,
        Some(hex::encode([150; 32]))
    );
}

/// A run carries on from its record as stored only when a settle since its
/// read added activity rows to steps that had none: any other change (a
/// fee, an amount, the notes, a step's state, the address, where it goes,
/// when it began, dismissed, the steps, a row a step already had, replaced
/// or removed), or none at all, is not carried on from.
#[test]
fn a_run_carries_on_only_from_rows_added_to_steps_that_had_none() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let base = tagged(
        &fx,
        &record_of(&notes, all, &[StepNote::Done, StepNote::Planned]),
    );
    let raw0 = serde_json::to_string(&base).unwrap();
    let check = |before: &MoveRecord, before_raw: &str, now: &MoveRecord| -> bool {
        let (s, w) = (Arc::clone(&fx.s), fx.wallet);
        let (now_raw, before, before_raw) = (
            serde_json::to_string(now).unwrap(),
            before.clone(),
            before_raw.to_owned(),
        );
        fx.engine.block_on(async move {
            write_raw(&s, w, "feed", &now_raw).await;
            rows_added_after(&s, w, &before, &before_raw)
                .await
                .is_some()
        })
    };
    let with_row = |r: &MoveRecord| {
        let mut r = r.clone();
        r.steps[0].activity = Some("aa".repeat(32));
        r
    };
    assert!(check(&base, &raw0, &with_row(&base)), "a row added");
    let mut both = with_row(&base);
    both.steps[1].activity = Some("cc".repeat(32));
    assert!(check(&base, &raw0, &both), "rows added to both steps");
    let refuse = |name: &str, edit: &dyn Fn(&mut MoveRecord)| {
        let mut m = with_row(&base);
        edit(&mut m);
        assert!(
            !check(&base, &raw0, &m),
            "carried on past a change of {name}"
        );
    };
    refuse("fee", &|m| m.steps[1].fee += 1);
    refuse("account", &|m| m.steps[1].account = TIP);
    refuse("credits", &|m| m.steps[1].credits += 1);
    refuse("notes", &|m| {
        m.steps[1].notes.pop();
    });
    refuse("a step's state", &|m| m.steps[1].noted = StepNote::Sending);
    refuse("a step's state to done", &|m| {
        m.steps[1].noted = StepNote::Done
    });
    refuse("dismissed", &|m| m.dismissed = true);
    refuse("the address", &|m| m.address = core_address(4).to_string());
    refuse("where it goes", &|m| m.to = To::Platform);
    refuse("when it began", &|m| m.created_at += 1);
    refuse("the tag", &|m| m.tag = Some("00".repeat(32)));
    refuse("a step added", &|m| {
        let s = m.steps[1].clone();
        m.steps.push(s);
    });
    refuse("a step removed", &|m| {
        m.steps.pop();
    });
    let had = with_row(&base);
    let had_raw = serde_json::to_string(&had).unwrap();
    let mut other = had.clone();
    other.steps[0].activity = Some("bb".repeat(32));
    assert!(!check(&had, &had_raw, &other), "a step's row replaced");
    let mut cleared = had.clone();
    cleared.steps[0].activity = None;
    assert!(!check(&had, &had_raw, &cleared), "a step's row removed");
    assert!(!check(&base, &raw0, &base), "no change");
}

/// Two rows that could each be the step's: it stays without one, rather
/// than take another's.
#[test]
fn a_step_with_two_candidate_rows_takes_neither() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    for id in [150, 151] {
        let mut row = spend_row("withdraw", &record.address, record.steps[0].credits);
        row.id = [id; 32];
        row.spent_nullifiers = (record.steps[0].notes.iter())
            .map(|n| <[u8; 32]>::try_from(hex::decode(n).unwrap()).unwrap())
            .collect();
        lib.rows.lock().unwrap().push(row);
    }
    put(&fx, &record);
    assert!(views(&fx, &lib)[0].activities.is_empty());
    assert_eq!(records(&fx)[0].steps[0].activity, None);
}

// MARK: a late refusal

/// A fee that cannot be read after a transition went: the call says what
/// moved and what is left, not an error.
#[test]
fn a_fee_read_failing_after_a_transition_went_reports_what_moved() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    lib.fee_fails_after_a_spend.store(true, Ordering::SeqCst);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    assert_eq!(got.view.moved_credits, 6 * DASH - wfee(6));
    assert_eq!(got.view.left_credits, 3 * (DASH / 2));
    assert!(got.stopped.is_some());
    assert_eq!(lib.spent().len(), 1);
}

// MARK: the signing window

/// A move under a grant from the signing window that stops part way gives
/// back to the window what its lease left unused, so the finish's grant of
/// the rest is not counted twice against it.
#[test]
fn a_window_moves_unused_remainder_is_not_charged_twice() {
    let fx = Fixture::new(0);
    let small: Vec<ShieldedNote> = (10..16)
        .map(|n| note(n, DASH / 20))
        .chain((16..19).map(|n| note(n, DASH / 40)))
        .collect();
    let lib = wallet_of(small);
    let (vault, full) = fx.open_window();
    let total = 6 * (DASH / 20) + 3 * (DASH / 40);
    let all = total - wfee(6) - wfee(3);
    let window_grant = |credits| fx.window_grant(credits);
    let duffs = |credits: u64| credits.div_ceil(1000);
    *lib.fail_at.lock().unwrap() = Some((1, PlatformWalletError::ShieldedBuildError("x".into())));
    let got = start(&fx, &lib, To::Core, all, &window_grant(total)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    let rest = got.view.remaining_credits;
    assert_eq!(
        vault.signing_window_remaining(),
        Some(full - duffs(total) + rest / 1000),
        "the unused rest came back"
    );
    let done = finish(&fx, &lib, &got.view.id.unwrap(), &window_grant(rest)).unwrap();
    assert_eq!(done.view.state, State::Done);
    let charged = full - vault.signing_window_remaining().unwrap();
    assert!(
        charged <= duffs(total) + 1,
        "{charged} against {}",
        duffs(total)
    );
}

// MARK: every spend source (account 0 and the tip accounts)

const TIP: u32 = platform_wallet::SHIELDED_IDENTITY_ACCOUNT_BASE;

/// `own` in account 0 and `tips` in the tip account [`TIP`].
fn wallet_of_sources(own: Vec<ShieldedNote>, tips: Vec<ShieldedNote>) -> Arc<FakeShielded> {
    let lib = wallet_of(own.iter().chain(&tips).cloned().collect());
    let tip_notes = tips.iter().map(|n| n.nullifier).collect();
    lib.tips.lock().unwrap().insert(TIP, tip_notes);
    lib
}

fn most_of(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    kind: moves::ShieldedSpendKind,
    ceiling: usize,
) -> moves::ShieldedMost {
    run(fx, lib, move |_, lib| async move {
        moves::most(&*lib, kind, ceiling).await
    })
    .unwrap()
}

/// Each spend's operation, account and amount, in order.
fn sent(lib: &FakeShielded) -> Vec<(&'static str, u32, u64)> {
    (lib.spent().iter())
        .map(|s| (s.operation, s.account, s.credits))
        .collect()
}

/// Three notes of 1 DASH.
fn three() -> Vec<ShieldedNote> {
    (20..23).map(|n| note(n, DASH)).collect()
}

/// A wallet whose Shielded notes are all a tip account's: Max is every note
/// less each transition's fee, and the move takes them, from that account.
#[test]
fn a_tip_only_wallets_max_is_its_whole_balance_and_the_move_completes() {
    let fx = Fixture::new(0);
    let v = version(LATEST);
    let lib = wallet_of_sources(Vec::new(), nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let most = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Core,
        moves::MAX_TRANSITIONS,
    );
    assert_eq!((most.whole, most.whole_every), (all, true));
    assert_eq!(most.one, 6 * DASH - wfee(6));
    let q = quote(&fx, &lib, To::Core, all).unwrap();
    assert_eq!((q.credits, q.fee_credits), (all, wfee(6) + wfee(3)));
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(7 * DASH + DASH / 2)]);
    let got = start(&fx, &lib, To::Core, all, &lease).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(got.view.moved_credits, all);
    assert_eq!(
        sent(&lib),
        vec![
            ("withdraw", TIP, 6 * DASH - wfee(6)),
            ("withdraw", TIP, 3 * (DASH / 2) - wfee(3)),
        ]
    );
    let arrives: u64 = (lib.spent().iter())
        .map(|s| expected_duffs(s.credits, v).unwrap())
        .sum();
    assert_eq!(q.expected_duffs, Some(arrives), "to the duff");
    assert_eq!(fx.credits_spent(&lease), 7 * DASH + DASH / 2);
    assert!(lib.notes_now.lock().unwrap().as_ref().unwrap().is_empty());
}

/// Notes in account 0 and a tip account: Max is every note of both less
/// each transition's fee; the plan takes account 0's transition first, then
/// the tip account's, each transition's notes from one account.
#[test]
fn a_mixed_wallets_max_spans_every_source_one_source_per_transition() {
    let fx = Fixture::new(0);
    let v = version(LATEST);
    let lib = wallet_of_sources(three(), nine());
    let own = 3 * DASH - wfee(3);
    let (big, rest) = (6 * DASH - wfee(6), 3 * (DASH / 2) - wfee(3));
    let all = own + big + rest;
    let most = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Core,
        moves::MAX_TRANSITIONS,
    );
    assert_eq!((most.whole, most.whole_every), (all, true));
    assert_eq!((most.one, most.one_every), (big, false));
    // Two transitions: the two that move the most, and not every note.
    let two = most_of(&fx, &lib, moves::ShieldedSpendKind::Core, 2);
    assert_eq!((two.whole, two.whole_every), (big + own, false));

    let q = quote(&fx, &lib, To::Core, all).unwrap();
    assert_eq!(q.fee_credits, wfee(3) + wfee(6) + wfee(3));
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(11 * DASH)]);
    let got = start(&fx, &lib, To::Core, all, &lease).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(
        sent(&lib),
        vec![
            ("withdraw", 0, own),
            ("withdraw", TIP, big),
            ("withdraw", TIP, rest),
        ]
    );
    let arrives: u64 = (lib.spent().iter())
        .map(|s| expected_duffs(s.credits, v).unwrap())
        .sum();
    assert_eq!(q.expected_duffs, Some(arrives), "to the duff");
    assert_eq!(fx.credits_spent(&lease), q.total_credits);
    assert!(lib.notes_now.lock().unwrap().as_ref().unwrap().is_empty());

    // To Platform: the same, at the unshield's fees.
    let lib = wallet_of_sources(three(), nine());
    let all = 3 * DASH - ufee(3) + 6 * DASH - ufee(6) + 3 * (DASH / 2) - ufee(3);
    let most = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Platform,
        moves::MAX_TRANSITIONS,
    );
    assert_eq!((most.whole, most.whole_every), (all, true));
}

/// An amount one transition of a tip account carries is the ordinary
/// spend, from that account; one account 0 carries stays account 0's, as
/// the ordinary spend picks.
#[test]
fn an_amount_one_tip_transition_carries_is_the_ordinary_spend() {
    let fx = Fixture::new(0);
    let tips: Vec<ShieldedNote> = (10..16).map(|n| note(n, DASH)).collect();
    let lib = wallet_of_sources(vec![note(30, DASH / 10)], tips);
    let q = quote(&fx, &lib, To::Core, 2 * DASH).unwrap();
    assert_eq!(q.fee_credits, wfee(3));
    let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(3 * DASH)]);
    let got = start(&fx, &lib, To::Core, 2 * DASH, &lease).unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(got.view.id, None, "no record");
    assert_eq!(sent(&lib), vec![("withdraw", TIP, 2 * DASH)]);
    assert_eq!(fx.credits_spent(&lease), 2 * DASH + wfee(3));

    let small = DASH / 20;
    let q = quote(&fx, &lib, To::Core, small).unwrap();
    assert_eq!(q.fee_credits, wfee(1));
    start(&fx, &lib, To::Core, small, &fx.grant(DASH)).unwrap();
    assert_eq!(sent(&lib)[1], ("withdraw", 0, small));
    assert!(records(&fx).is_empty());
}

/// The sources of `three()` in account 0 and `nine()` in [`TIP`].
fn mixed() -> moves::Sources {
    let mut sources = account_0(&three());
    sources.insert(TIP, nine());
    sources
}

/// A plan of less than Max over two accounts: each transition's notes are
/// one account's, and only the last leaves change.
#[test]
fn only_the_last_transition_of_a_mixed_plan_leaves_change() {
    let v = version(LATEST);
    let sources = mixed();
    let all = 3 * DASH - wfee(3) + 6 * DASH - wfee(6) + 3 * (DASH / 2) - wfee(3);
    for credits in [all, all - DASH / 3, 3 * DASH - wfee(3) + DASH, 7 * DASH] {
        let steps =
            plan_of_sources(&sources, credits, To::Core, v, moves::MAX_TRANSITIONS).unwrap();
        assert_eq!(steps.iter().map(|s| s.credits).sum::<u64>(), credits);
        for (i, step) in steps.iter().enumerate() {
            let source: HashMap<String, u64> = (sources[&step.account].iter())
                .map(|n| (hex::encode(n.nullifier), n.value))
                .collect();
            let taken: u64 = (step.notes.iter()).map(|n| source[n]).sum();
            assert!(
                step.notes.iter().all(|n| source.contains_key(n)),
                "{credits}: step {i}"
            );
            if i + 1 < steps.len() {
                assert_eq!(taken, step.credits + step.fee, "{credits}: step {i} whole");
            }
        }
        let accounts: Vec<u32> = steps.iter().map(|s| s.account).collect();
        let mut sorted = accounts.clone();
        sorted.sort_unstable();
        assert_eq!(accounts, sorted, "account 0's first");
    }
}

/// A transition forced to its recorded account never takes another's: a
/// step of account 0 whose notes another spend took, with the tip account
/// able to pay it, is not signed; nor is a step recorded as account 0's
/// whose notes are the tip account's. The grant is kept.
#[test]
fn a_step_is_never_paid_from_another_account() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let sources = mixed();
    let all = whole_of_sources(&sources, To::Core, v, moves::MAX_TRANSITIONS).0;
    let mut record = record_of(&three(), 3 * DASH - wfee(3), &[]);
    record.steps = plan_of_sources(&sources, all, To::Core, v, moves::MAX_TRANSITIONS).unwrap();
    assert_eq!(record.steps[0].account, 0);
    let lib = wallet_of_sources(three(), nine());
    // Account 0's notes spent by another spend: its step is not signed.
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let grant = fx.grant(10 * DASH);
    let got = finish(&fx, &lib, "feed", &grant).unwrap();
    assert_eq!(got.view.state, State::Stopped);
    assert!(lib.spent().is_empty());
    assert!(fx.unused(&grant));

    // Recorded as account 0's, its notes the tip account's: account 0 alone
    // is quoted, and its notes are not the step's.
    let fx = Fixture::new(0);
    let lib = wallet_of_sources(three(), nine());
    let mut wrong = record_of(&three(), 3 * DASH - wfee(3), &[]);
    wrong.steps = plan_of_sources(&sources, all, To::Core, v, moves::MAX_TRANSITIONS).unwrap();
    wrong.steps.remove(0);
    wrong.steps[0].account = 0;
    put(&fx, &wrong);
    let grant = fx.grant(10 * DASH);
    let got = finish(&fx, &lib, "feed", &grant).unwrap();
    assert_eq!(got.stopped.as_deref(), Some("shielded.insufficient_funds"));
    assert_eq!(got.view.state, State::Unfinished);
    assert!(lib.spent().is_empty());
    assert!(fx.unused(&grant));
}

/// Each transition is signed with the keys of the account it spends from:
/// the tip account's with that account's, account 0's with account 0's.
#[test]
fn each_transition_signs_with_its_own_accounts_keys() {
    let fx = Fixture::new(0);
    let lib = wallet_of_sources(three(), nine());
    let max = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Core,
        moves::MAX_TRANSITIONS,
    )
    .whole;
    start(&fx, &lib, To::Core, max - max % 1000, &fx.grant(20 * DASH)).unwrap();
    let keys: HashMap<u32, [u8; 96]> = (fx.s.vault())
        .shielded_viewing_keys(&fx.wallet.0, &[dw_vault::SHIELDED_ACCOUNT, TIP])
        .unwrap()
        .into_iter()
        .collect();
    assert_ne!(keys[&dw_vault::SHIELDED_ACCOUNT], keys[&TIP]);
    let spent = lib.spent();
    let accounts: HashSet<u32> = spent.iter().map(|s| s.account).collect();
    assert_eq!(accounts, HashSet::from([dw_vault::SHIELDED_ACCOUNT, TIP]));
    for s in &spent {
        assert_eq!(s.fvk, keys[&s.account], "account {}", s.account);
    }
}

/// A kill between account 0's transition and the tip account's: the move
/// resumes on the tip account, with the recorded steps as they were.
#[test]
fn a_kill_between_accounts_resumes_on_the_recorded_account() {
    let v = version(LATEST);
    let sources = mixed();
    let all = whole_of_sources(&sources, To::Core, v, moves::MAX_TRANSITIONS).0;
    use StepNote::*;
    for (name, noted) in [
        (
            "account 0's sent and executed, not noted",
            [Sending, Planned, Planned],
        ),
        ("between accounts", [Done, Planned, Planned]),
        (
            "the tip account's handed off, not sent",
            [Done, Sending, Planned],
        ),
    ] {
        let fx = Fixture::new(0);
        let mut record = record_of(&three(), 3 * DASH - wfee(3), &[]);
        record.steps = plan_of_sources(&sources, all, To::Core, v, moves::MAX_TRANSITIONS).unwrap();
        for (s, n) in record.steps.iter_mut().zip(&noted) {
            s.noted = n.clone();
        }
        let lib = wallet_of_sources(three(), nine());
        spend_notes(&lib, &record.steps[0]);
        put(&fx, &record);
        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * DASH)]);
        let got = finish(&fx, &lib, "feed", &lease).unwrap();
        assert_eq!(got.view.state, State::Done, "{name}");
        assert_eq!(
            sent(&lib),
            vec![
                ("withdraw", TIP, record.steps[1].credits),
                ("withdraw", TIP, record.steps[2].credits),
            ],
            "{name}"
        );
        let kept = &records(&fx)[0];
        let planned = |r: &MoveRecord| -> Vec<(u32, u64, u64, Vec<String>)> {
            (r.steps.iter())
                .map(|s| (s.account, s.credits, s.fee, s.notes.clone()))
                .collect()
        };
        assert_eq!(
            planned(kept),
            planned(&record),
            "{name}: never planned again"
        );
    }
}

/// A tip account's transition that fails while the library still holds its
/// notes is pending, not refused: nothing of it is given back to the
/// signing window, and it is never sent again.
#[test]
fn a_failed_tip_transition_the_library_holds_is_pending_and_kept_charged() {
    const PASS: &[u8] = b"window passphrase";
    let fx = Fixture::new(0);
    let unit = DASH / 40;
    let own: Vec<ShieldedNote> = (20..23).map(|n| note(n, unit)).collect();
    let mut tips: Vec<ShieldedNote> = (10..16).map(|n| note(n, unit)).collect();
    tips.extend((16..19).map(|n| note(n, unit / 2)));
    let lib = wallet_of_sources(own, tips);
    lib.hold_failed();
    fx.engine
        .block_on(fx.s.vault_op(|v| {
            let change = v.authorize(
                dw_vault::GrantPurpose::ChangeCredential,
                None,
                dw_vault::Credential::None,
            )?;
            v.encrypt(PASS, &change.id)?;
            v.unlock(PASS, dw_vault::UnlockScope::Full)?;
            v.set_signing_window_allowed(&v.vault_id().unwrap(), true);
            Ok::<_, dw_vault::VaultError>(())
        }))
        .unwrap();
    let vault = fx.s.vault.clone();
    let full = vault.signing_window_remaining().unwrap();
    let total = 3 * unit + 6 * unit + 3 * (unit / 2);
    let all = total - wfee(3) - wfee(6) - wfee(3);
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: total,
    };
    let grant = (vault.authorize(purpose, Some(&fx.wallet.0), dw_vault::Credential::None))
        .unwrap()
        .id;
    *lib.fail_at.lock().unwrap() = Some((1, PlatformWalletError::ShieldedBuildError("x".into())));
    let got = start(&fx, &lib, To::Core, all, &grant).unwrap();
    assert_eq!(got.view.state, State::Pending);
    let kept = &records(&fx)[0];
    assert_eq!(kept.steps[1].account, TIP);
    assert_eq!(kept.steps[1].noted, StepNote::Pending);
    let last = &kept.steps[2];
    assert_eq!(
        vault.signing_window_remaining(),
        Some(full - total.div_ceil(1000) + (last.credits + last.fee) / 1000),
        "only the transition never handed off came back"
    );
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits: total,
    };
    let grant = (vault.authorize(purpose, Some(&fx.wallet.0), dw_vault::Credential::None))
        .unwrap()
        .id;
    let again = finish(&fx, &lib, &got.view.id.unwrap(), &grant).unwrap();
    assert_eq!(again.view.state, State::Pending);
    assert_eq!(lib.spent().len(), 2, "never sent again");
}

/// The ceilings count every transition, whatever its account:
/// `MAX_TRANSITIONS` on the vault's key, five on a key of the payment's own.
#[test]
fn the_ceilings_count_transitions_of_every_account() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let max = moves::MAX_TRANSITIONS;
    let tenth = |n: u64| note(n, DASH / 10);
    let own: Vec<ShieldedNote> = (0..18).map(tenth).collect();
    // One transition more than the ceiling: three of account 0's, the rest
    // the tip account's.
    let tips: Vec<ShieldedNote> = (18..18 + 6 * (max as u64 - 2)).map(tenth).collect();
    let one = 6 * (DASH / 10) - wfee(6);
    let lib = wallet_of_sources(own.clone(), tips.clone());
    for (ceiling, want) in [(max, max as u64), (moves::MAX_TRANSITIONS_OWN_KEY, 5)] {
        let most = most_of(&fx, &lib, moves::ShieldedSpendKind::Core, ceiling);
        assert_eq!(
            (most.whole, most.whole_every, most.rest),
            (want * one, false, (max as u64 + 1 - want) * one)
        );
    }
    let mut sources = account_0(&own);
    sources.insert(TIP, tips);
    let all = max as u64 * one;
    let steps = plan_of_sources(&sources, all, To::Core, v, max).unwrap();
    let accounts: Vec<u32> = steps.iter().map(|s| s.account).collect();
    assert_eq!(accounts[..4], [0, 0, 0, TIP]);
    assert_eq!(accounts.len(), max);
    assert!(plan_of_sources(&sources, 8 * one, To::Core, v, 5).is_none());
    // More than the ceiling moves: the ceiling, not a shortfall, so the most
    // one move takes.
    let e = quote(&fx, &lib, To::Core, all + 1).unwrap_err();
    assert!(
        matches!(e, ShieldedError::TooManyNotes { most, .. } if most == all),
        "{e:?}"
    );
}

/// Max floored to whole duffs always plans: a transition is counted only
/// when it moves at least the minimum and a duff, so the floor never leaves
/// the last one under the minimum. Core and Platform, one account or two.
#[test]
fn max_in_whole_duffs_always_plans() {
    let v = version(LATEST);
    for to in [To::Core, To::Platform] {
        let min = moves::plan_tests::min_of(to, v);
        let fee = |n: usize| match to {
            To::Core => wfee(n),
            To::Platform => ufee(n),
        };
        for extra in [0, 1, 998, 999, 1000, 1001] {
            let small = note(50, min + extra + fee(1));
            let twelve: Vec<ShieldedNote> = (10..22).map(|n| note(n, DASH)).collect();
            let mut one_account = twelve.clone();
            one_account.push(small.clone());
            let mut two = account_0(&twelve);
            two.insert(TIP, vec![small.clone()]);
            for sources in [account_0(&one_account), two] {
                let (whole, _) = whole_of_sources(&sources, to, v, moves::MAX_TRANSITIONS);
                let counted = 2 * (6 * DASH - fee(6)) + if extra >= 999 { min + extra } else { 0 };
                assert_eq!(whole, counted, "{to:?} +{extra}");
                let floored = whole - whole % 1000;
                let steps = plan_of_sources(&sources, floored, to, v, moves::MAX_TRANSITIONS);
                assert!(steps.is_some(), "{to:?} +{extra}: Max {floored} plans");
            }
        }
    }
}

/// An amount whose last transition would move less than the minimum is
/// refused at the quote with the most under it that moves, in whole duffs,
/// and that amount plans; nothing is reserved or signed.
#[test]
fn an_amount_leaving_its_last_transition_under_the_minimum_is_refused_with_what_moves() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let min = moves::plan_tests::min_of(To::Core, v);
    let first = 6 * DASH - wfee(6);
    let e = quote(&fx, &lib, To::Core, first + min / 2).unwrap_err();
    assert_eq!(e.code(), "shielded.below_minimum");
    let ShieldedError::MoveUnderMinimum { min: least, most } = e else {
        panic!("{e:?}")
    };
    assert_eq!((least, most), (min, first - first % 1000));
    assert!(quote(&fx, &lib, To::Core, most).is_ok());
    assert!(quote(&fx, &lib, To::Core, first + min).is_ok());
    let grant = fx.grant(10 * DASH);
    let e = start(&fx, &lib, To::Core, first + min / 2, &grant).unwrap_err();
    assert_eq!(e.code(), "shielded.below_minimum");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    // A Platform move's minimum is a credit: never refused so.
    assert!(quote(&fx, &lib, To::Platform, 6 * DASH - ufee(6) + 1).is_ok());
}

/// Pay's Max (`one`) is what the spend's own quote takes over every
/// account, to the duff: tip-only, account 0's alone, and both.
#[test]
fn pays_one_is_what_the_spend_quotes_over_every_account() {
    let fx = Fixture::new(0);
    for (name, lib) in [
        ("tip only", wallet_of_sources(Vec::new(), nine())),
        ("account 0 alone", wallet_of(nine())),
        ("both", wallet_of_sources(three(), nine())),
    ] {
        let send = most_of(
            &fx,
            &lib,
            moves::ShieldedSpendKind::Send,
            moves::MAX_TRANSITIONS,
        )
        .one;
        let core = most_of(
            &fx,
            &lib,
            moves::ShieldedSpendKind::Core,
            moves::MAX_TRANSITIONS,
        )
        .one;
        let (send, core) = (send - send % 1000, core - core % 1000);
        let quotes = run(&fx, &lib, move |_, lib| async move {
            Ok::<_, ShieldedError>((
                pool::send_quote(&*lib, &payee_text(), send).await.is_ok(),
                pool::send_quote(&*lib, &payee_text(), send + 1000)
                    .await
                    .is_ok(),
                pool::unshield_quote(&*lib, core, None).await.is_ok(),
                pool::unshield_quote(&*lib, core + 1000, None).await.is_ok(),
            ))
        })
        .unwrap();
        assert_eq!(quotes, (true, false, true, false), "{name}");
    }
}

/// The notes change between the review and the start so that one
/// transition no longer carries the amount: the start plans it again, and a
/// total above the reviewed grant is refused with the grant kept.
#[test]
fn a_start_that_needs_more_than_the_review_stays_within_its_grant() {
    let fx = Fixture::new(0);
    let tips: Vec<ShieldedNote> = (10..16).map(|n| note(n, DASH)).collect();
    let lib = wallet_of_sources(three(), tips.clone());
    let q = quote(&fx, &lib, To::Core, 4 * DASH).unwrap();
    assert_eq!(q.fee_credits, wfee(5), "one transition of the tip account");
    let gone = MoveStep {
        account: TIP,
        credits: 0,
        fee: 0,
        notes: tips[..2].iter().map(|n| hex::encode(n.nullifier)).collect(),
        noted: StepNote::Done,
        activity: None,
    };
    spend_notes(&lib, &gone);
    let grant = fx.grant(q.total_credits);
    let e = start(&fx, &lib, To::Core, 4 * DASH, &grant).unwrap_err();
    assert_eq!(e.code(), "platform.grant_exceeded");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty());
    assert!(records(&fx).is_empty());
}

/// A one-transition move's view says the fee the transition was armed with
/// (quoted again under its hold), not the plan's earlier quote: here the
/// notes change between the two, and the armed transition takes more.
#[test]
fn a_one_transition_moves_view_says_its_armed_fee() {
    let fx = Fixture::new(0);
    let lib = wallet_of(vec![note(10, 6 * DASH)]);
    *lib.on_receive_address.lock().unwrap() = Some(Box::new(|lib: &FakeShielded| {
        *lib.notes_now.lock().unwrap() = Some((20..35).map(|n| note(n, 2 * DASH / 5)).collect());
    }));
    let got = start(&fx, &lib, To::Core, DASH, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.transitions, 1);
    assert_eq!(lib.spent().len(), 1);
    assert_ne!(wfee(3), wfee(1));
    assert_eq!(got.view.fee_credits, wfee(3));
}

// MARK: one withdrawal's limit and the ceiling's refusal

/// Platform's limit is for one withdrawal, not for the move: six notes of a
/// fifth of it move whole in two transitions (five, then one), each under
/// the limit, and Max is all six less the two fees, as the plan moves.
#[test]
fn notes_over_one_withdrawals_limit_move_whole_in_more_transitions() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let cap = Rules::at(v).unwrap().max;
    let each = cap / 5;
    let notes: Vec<ShieldedNote> = (10..16).map(|n| note(n, each)).collect();
    let max = 6 * each - wfee(5) - wfee(1);
    assert_eq!(whole_of(&notes, To::Core, v), (max, true));
    let steps = plan_of(&notes, max, To::Core, v).unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.notes.len(), s.credits))
            .collect::<Vec<_>>(),
        vec![(5, 5 * each - wfee(5)), (1, each - wfee(1))]
    );
    assert!(steps.iter().all(|s| s.credits <= cap));
    let lib = wallet_of(notes);
    let most = most_of(
        &fx,
        &lib,
        moves::ShieldedSpendKind::Core,
        moves::MAX_TRANSITIONS,
    );
    assert_eq!((most.whole, most.whole_every), (max, true));
    let floored = max - max % 1000;
    let q = quote(&fx, &lib, To::Core, floored).unwrap();
    assert_eq!(q.fee_credits, wfee(5) + wfee(1));
}

/// The notes each step names, worth exactly its amount and fee: no change.
fn whole_step(sources: &moves::Sources, step: &MoveStep) -> bool {
    let value: HashMap<String, u64> = (sources[&step.account].iter())
        .map(|n| (hex::encode(n.nullifier), n.value))
        .collect();
    step.notes.iter().map(|n| value[n]).sum::<u64>() == step.credits + step.fee
}

/// No plan leaves change on a transition but its last, whatever the
/// amount, over one account or two, small notes or notes over one
/// withdrawal's limit.
#[test]
fn no_plan_leaves_change_but_on_its_last_transition() {
    let v = version(LATEST);
    let cap = Rules::at(v).unwrap().max;
    let mut over = account_0(&(10..16).map(|n| note(n, cap / 5)).collect::<Vec<_>>());
    over.insert(TIP, nine());
    let mut big_first = account_0(&[note(90, cap + DASH)]);
    big_first.insert(TIP, nine());
    let mut big_and_small = account_0(&[vec![note(90, cap + DASH)], three()].concat());
    big_and_small.insert(TIP, nine());
    let wallets = [
        account_0(&nine()),
        mixed(),
        account_0(&(0..60).map(|n| note(n, DASH / 10 + n)).collect::<Vec<_>>()),
        over,
        big_first,
        big_and_small,
    ];
    for (w, sources) in wallets.iter().enumerate() {
        for to in [To::Core, To::Platform] {
            let (max, _) = whole_of_sources(sources, to, v, moves::MAX_TRANSITIONS);
            let floored = max - max % 1000;
            assert!(
                plan_of_sources(sources, floored, to, v, moves::MAX_TRANSITIONS).is_some(),
                "wallet {w} {to:?}: Max {floored} plans"
            );
            let mut planned = 0;
            for k in 1..=40u64 {
                let credits = max / 40 * k + k * 7_777_777;
                let credits = credits.min(max);
                let Some(steps) = plan_of_sources(sources, credits, to, v, moves::MAX_TRANSITIONS)
                else {
                    continue;
                };
                planned += 1;
                assert_eq!(steps.iter().map(|s| s.credits).sum::<u64>(), credits);
                let last = steps.len() - 1;
                for (i, step) in steps.iter().enumerate().take(last) {
                    assert!(
                        whole_step(sources, step),
                        "wallet {w} {to:?} {credits}: step {i}"
                    );
                }
            }
            assert!(planned >= 30, "wallet {w} {to:?}: {planned} planned");
        }
    }
}

/// One note worth more than one withdrawal's limit: only a plan's last
/// transition may take it, as `cap` leaving change, and Max counts one such
/// transition. The library selects an account's largest notes first, so no
/// transition of that account spends its other notes while the big one is
/// unspent: they move in a later move. Max and an amount between the limit
/// and Max plan with that transition last and every other whole; above Max,
/// the refusal names Max, which plans.
#[test]
fn a_note_over_one_withdrawals_limit_moves_last_and_max_plans() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let cap = Rules::at(v).unwrap().max;
    let big = note(90, cap + DASH);
    let other = note(91, cap + 2 * DASH);
    let nine_moves = 6 * DASH - wfee(6) + (3 * DASH / 2 - wfee(3));
    let shapes: [(&str, Vec<ShieldedNote>, Vec<ShieldedNote>, u64); 5] = [
        (
            "big in account 0, tips",
            vec![big.clone()],
            nine(),
            cap + nine_moves,
        ),
        (
            "big in the tip account",
            nine(),
            vec![big.clone()],
            cap + nine_moves,
        ),
        (
            "big and small in account 0, tips",
            [vec![big.clone()], three()].concat(),
            nine(),
            cap + nine_moves,
        ),
        (
            "big and small in account 0 alone",
            [vec![big.clone()], three()].concat(),
            Vec::new(),
            cap,
        ),
        ("big in both", vec![big.clone()], vec![other.clone()], cap),
    ];
    for (name, own, tips, max) in shapes {
        let mut sources = account_0(&own);
        if !tips.is_empty() {
            sources.insert(TIP, tips.clone());
        }
        let lib = wallet_of_sources(own, tips);
        let most = most_of(
            &fx,
            &lib,
            moves::ShieldedSpendKind::Core,
            moves::MAX_TRANSITIONS,
        );
        assert_eq!((most.whole, most.whole_every), (max, false), "{name}");
        let floored = max - max % 1000;
        for credits in [floored, (cap + floored) / 2, cap + 1000] {
            if credits > floored {
                continue;
            }
            let steps = plan_of_sources(&sources, credits, To::Core, v, moves::MAX_TRANSITIONS)
                .unwrap_or_else(|| panic!("{name}: {credits} plans"));
            assert_eq!(
                steps.iter().map(|s| s.credits).sum::<u64>(),
                credits,
                "{name}"
            );
            let (last, rest) = steps.split_last().unwrap();
            assert!(
                rest.iter().all(|s| whole_step(&sources, s)),
                "{name}: {credits}"
            );
            assert!(last.credits <= cap, "{name}: {credits}");
            if credits > nine_moves.min(max) {
                let over = [&big, &other].map(|n| hex::encode(n.nullifier));
                assert!(
                    over.contains(&last.notes[0]),
                    "{name}: {credits} ends over the limit"
                );
            }
            assert!(
                quote(&fx, &lib, To::Core, credits).is_ok(),
                "{name}: {credits} quotes"
            );
        }
        let e = quote(&fx, &lib, To::Core, floored + DASH / 2).unwrap_err();
        assert!(
            matches!(e, ShieldedError::TooManyNotes { most, .. } if most == max),
            "{name}: above Max, {e:?}"
        );
    }
    // Above Max but within what moves in more moves: Max, never a fee; above
    // every note: a shortfall.
    let lib = wallet_of([vec![note(92, cap + 100 * DASH)], three()].concat());
    let e = quote(&fx, &lib, To::Core, cap + 50 * DASH).unwrap_err();
    assert!(
        matches!(e, ShieldedError::TooManyNotes { most, .. } if most == cap),
        "{e:?}"
    );
    let held = cap + 103 * DASH;
    let e = quote(&fx, &lib, To::Core, held + 1).unwrap_err();
    let ShieldedError::InsufficientFunds { needed, available } = e else {
        panic!("{e:?}")
    };
    assert_eq!(
        (available, available - (needed - (held + 1))),
        (held, held - wfee(4))
    );
    // Every transition of the big note's account selects the big note first.
    let own = [vec![big.clone()], three()].concat();
    let steps = plan_of_sources(&account_0(&own), 2 * DASH, To::Core, v, 1).unwrap();
    assert_eq!(steps[0].notes, vec![hex::encode(big.nullifier)]);
}

/// A layout that would leave change before its last transition is no plan:
/// the over-limit note's transition laid out first leaves change, so the
/// layout is refused; laid out last, it plans.
#[test]
fn a_layout_leaving_change_before_its_last_transition_is_no_plan() {
    let v = version(LATEST);
    let cap = Rules::at(v).unwrap().max;
    let mut sources = account_0(&[note(90, cap + DASH)]);
    sources.insert(TIP, nine());
    let credits = cap + 5 * DASH;
    assert!(lay_out_of(&sources, &[(0, 1), (TIP, 1)], credits, To::Core, v).is_none());
    let steps = lay_out_of(&sources, &[(TIP, 1), (0, 1)], credits, To::Core, v).unwrap();
    assert_eq!(
        steps.iter().map(|s| s.account).collect::<Vec<_>>(),
        [TIP, 0]
    );
}

/// No refusal points at an amount that is itself refused: Max in whole
/// duffs quotes, and every refusal naming a `most` (`too_many_notes`,
/// `below_minimum`) names one that quotes, as it is and in whole duffs.
/// Over every wallet shape these tests use, to Core and to Platform.
#[test]
fn every_most_a_refusal_names_quotes() {
    let v = version(LATEST);
    let fx = Fixture::new(0);
    let cap = Rules::at(v).unwrap().max;
    let (big, other) = (note(90, cap + DASH), note(91, cap + 2 * DASH));
    let small: Vec<ShieldedNote> = (0..60).map(|n| note(n, DASH / 10 + n)).collect();
    let fifths: Vec<ShieldedNote> = (30..36).map(|n| note(n, cap / 5)).collect();
    let wallets: [(Vec<ShieldedNote>, Vec<ShieldedNote>); 9] = [
        (nine(), Vec::new()),
        (three(), nine()),
        (small, Vec::new()),
        (fifths, nine()),
        (vec![big.clone()], nine()),
        (nine(), vec![big.clone()]),
        ([vec![big.clone()], three()].concat(), nine()),
        ([vec![big.clone()], three()].concat(), Vec::new()),
        (vec![big], vec![other]),
    ];
    for (w, (own, tips)) in wallets.into_iter().enumerate() {
        let held: u64 = own.iter().chain(&tips).map(|n| n.value).sum();
        let lib = wallet_of_sources(own, tips);
        for to in [To::Core, To::Platform] {
            let kind = match to {
                To::Core => moves::ShieldedSpendKind::Core,
                To::Platform => moves::ShieldedSpendKind::Platform,
            };
            let max = most_of(&fx, &lib, kind, moves::MAX_TRANSITIONS).whole;
            let floored = max - max % 1000;
            if let Err(e) = quote(&fx, &lib, to, floored) {
                panic!("wallet {w} {to:?}: Max {floored}: {e:?}");
            }
            if to == To::Core && cap + DASH <= floored {
                assert!(
                    quote(&fx, &lib, to, cap + DASH).is_ok(),
                    "wallet {w}: cap + 1"
                );
            }
            for k in 1..=60u64 {
                let credits = held / 50 * k + k * 7_777_777;
                let most = match quote(&fx, &lib, to, credits) {
                    Err(ShieldedError::TooManyNotes { most, .. }) => {
                        assert_eq!(most, max, "wallet {w} {to:?} {credits}");
                        most
                    }
                    Err(ShieldedError::MoveUnderMinimum { most, .. }) => most,
                    Err(ShieldedError::InsufficientFunds { .. }) => {
                        assert!(credits > max, "wallet {w} {to:?} {credits}");
                        continue;
                    }
                    Ok(_) => continue,
                    Err(e) => panic!("wallet {w} {to:?} {credits}: {e:?}"),
                };
                for named in [most, most - most % 1000] {
                    assert!(
                        quote(&fx, &lib, to, named).is_ok(),
                        "wallet {w} {to:?} {credits}: names {named}"
                    );
                }
            }
        }
    }
}

/// Above what the ceiling's transitions move, when more transitions would
/// move it: `too_many_notes` naming the most, never a fee. Above every
/// note's worth: `insufficient_funds`, whose figures give that worth.
#[test]
fn the_ceiling_is_refused_as_the_most_one_move_takes_not_as_a_fee() {
    let fx = Fixture::new(0);
    let max = moves::MAX_TRANSITIONS as u64;
    let lib = wallet_of((0..6 * max + 6).map(|n| note(n, DASH / 10)).collect());
    let one = 6 * (DASH / 10) - wfee(6);
    let e = quote(&fx, &lib, To::Core, max * one + DASH / 10).unwrap_err();
    let ShieldedError::TooManyNotes { most, .. } = e else {
        panic!("{e:?}")
    };
    assert_eq!(most, max * one);
    let every = (max + 1) * one;
    let balance = (6 * max + 6) * (DASH / 10);
    let e = quote(&fx, &lib, To::Core, balance).unwrap_err();
    let ShieldedError::InsufficientFunds { needed, available } = e else {
        panic!("{e:?}")
    };
    assert_eq!(
        (available, available - (needed - balance)),
        (balance, every)
    );
}

/// `listing`, failing `case` if it waits for long (see [`bounded`]).
async fn within<F: std::future::Future>(case: &str, listing: F) -> F::Output {
    tokio::time::timeout(std::time::Duration::from_secs(30), listing)
        .await
        .unwrap_or_else(|_| panic!("{case}: the listing waited"))
}

/// `listing` run on `rt`, failing `case` if it waits for long: a listing
/// never waits for the wallet's lock, so one that does fails rather than
/// holding up the call it runs inside.
fn bounded<F: std::future::Future>(
    rt: &tokio::runtime::Runtime,
    case: &str,
    listing: F,
) -> F::Output {
    rt.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(30), listing)
            .await
            .unwrap_or_else(|_| panic!("{case}: the listing waited"))
    })
}

/// Lists the wallet's moves from inside the library's first call, as Home's
/// poll would while the move runs (the move holds the wallet's lock), and
/// then, with `rewrite`, changes the stored record as [`outcome_write_fails`]
/// does.
fn list_in_send(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    rewrite: bool,
) -> Arc<Mutex<Vec<moves::ShieldedMoveView>>> {
    let seen: Arc<Mutex<Vec<moves::ShieldedMoveView>>> = Arc::default();
    let (s, wallet, weak, got) = (
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::downgrade(lib),
        Arc::clone(&seen),
    );
    let calls = std::sync::atomic::AtomicUsize::new(0);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        if calls.fetch_add(1, Ordering::SeqCst) > 0 {
            return true;
        }
        let lib = weak.upgrade().unwrap();
        let shown = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    bounded(
                        &rt,
                        "a listing inside the opening's call",
                        moves::views(&s, wallet, &*lib),
                    )
                })
                .join()
                .unwrap()
        });
        got.lock().unwrap().extend(shown.unwrap());
        if rewrite {
            let scope = dw_appdb::local_scope(&wallet.to_string());
            let db = &s.live().unwrap().appdb;
            for (key, raw) in db.settings_with_prefix(&scope, "shielded-move:").unwrap() {
                let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
                let other = serde_json::to_string_pretty(&value).unwrap();
                db.set_scoped_settings_if_durable(None, &[(&scope, &key, Some(&other))])
                    .unwrap();
            }
        }
        true
    }));
    seen
}

/// An opening refused while its record cannot be written reads pending to
/// a listing while its call runs, and stopped once the wallet is idle
/// (#2411): never unfinished, never finishable.
#[test]
fn a_refused_opening_reads_pending_while_its_call_runs_then_stopped() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() =
        Some((0, PlatformWalletError::ShieldedBuildError("refused".into())));
    let seen = list_in_send(&fx, &lib, true);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let _ = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2));
    *lib.probe.lock().unwrap() = None;
    let mid = seen.lock().unwrap().clone();
    assert_eq!(
        (mid[0].state, mid[0].can_finish),
        (State::Pending, false),
        "{mid:?}"
    );
    assert!(records(&fx)[0].opening, "the outcome was not written");
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Stopped, false),
        "{shown:?}"
    );
    let (id, sent) = (records(&fx)[0].id.clone(), lib.spent().len());
    let _ = finish(&fx, &lib, &id, &fx.grant(10 * DASH));
    assert_eq!(lib.spent().len(), sent, "a Finish signs nothing");
}

/// A confirmed opening whose outcome cannot be written: the record keeps
/// `Sending` and the flag, the notes read spent, so the opening reads done
/// and the move unfinished; a Finish sends only the rest.
#[test]
fn a_confirmed_opening_whose_record_cannot_be_written_finishes_the_rest() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    outcome_write_fails(&fx, &lib);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    *lib.probe.lock().unwrap() = None;
    assert_eq!(
        (got.view.state, got.stopped.as_deref()),
        (State::Unfinished, None),
        "{got:?}"
    );
    let record = records(&fx)[0].clone();
    assert_eq!(
        (record.steps[0].noted.clone(), record.opening),
        (StepNote::Sending, true)
    );
    assert_eq!(lib.spent().len(), 1);
    let shown = views(&fx, &lib);
    assert_eq!(
        (
            shown[0].state,
            shown[0].can_finish,
            shown[0].done_transitions
        ),
        (State::Unfinished, true, 1),
        "{shown:?}"
    );
    let id = record.id.clone();
    let done = finish(&fx, &lib, &id, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done, "{done:?}");
    assert_eq!(lib.spent().len(), 2, "only the rest was sent");
}

/// An opening refused while neither its outcome can be written nor the
/// notes read after it: the call returns the refusal, never a pending move,
/// and the record left behind (`Sending`, flagged) reads stopped to every
/// reader after it, with nothing to finish and nothing signed.
#[test]
fn an_opening_refused_while_its_record_and_the_notes_cannot_be_read_returns_the_refusal() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedBuildError(OPENING_REFUSED.into()),
    ));
    let wallet = fx.wallet;
    outcome_write_fails(&fx, &lib);
    lib.unreadable_after_spend.store(true, Ordering::SeqCst);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2));
    *lib.probe.lock().unwrap() = None;
    lib.unreadable_after_spend.store(false, Ordering::SeqCst);
    lib.notes_unreadable.store(false, Ordering::SeqCst);
    is_the_opening_refusal(&got);
    let record = records(&fx)[0].clone();
    assert_eq!(
        (record.steps[0].noted.clone(), record.opening),
        (StepNote::Sending, true)
    );
    let sent = lib.spent().len();
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish, shown[0].moved_credits),
        (State::Stopped, false, 0),
        "{shown:?}"
    );
    assert!(records(&fx)[0].opening, "a settling read keeps the flag");
    let id = record.id.clone();
    let again = finish(&fx, &lib, &id, &fx.grant(10 * DASH));
    assert!(
        again
            .as_ref()
            .is_ok_and(|o| o.view.state == State::Stopped && o.stopped.is_none()),
        "{again:?}"
    );
    let left = run(&fx, &lib, move |s, lib| async move {
        moves::dismiss(&s, wallet, &*lib, &id).await
    })
    .unwrap();
    assert_eq!(left.state, State::Stopped);
    assert_eq!(views(&fx, &lib)[0].state, State::Stopped);
    assert_eq!(lib.spent().len(), sent, "nothing more signed");
}

/// A flagged opening first read while something other than a move holds the
/// wallet's lock (no settle) keeps `Sending`; once its notes read spent it is unfinished,
/// and a Finish sends only the rest, never writing the move dismissed. A
/// record without the flag reads the same from there.
fn busy_first_read_then_spent(opening: bool) -> (State, State, bool, State, Vec<u64>, bool) {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    record.opening = opening;
    let lib = wallet_of(notes);
    put(&fx, &record);
    let wallet = fx.wallet;
    let first = run(&fx, &lib, move |s, lib| async move {
        let lock = crate::platform::shielded_pool::wallet_lock(&s, wallet);
        let _busy = lock.lock().await;
        within("a first read while busy", moves::views(&s, wallet, &*lib)).await
    })
    .unwrap();
    assert_eq!(
        records(&fx)[0].steps[0].noted,
        StepNote::Sending,
        "not settled"
    );
    spend_notes(&lib, &record.steps[0]);
    let shown = views(&fx, &lib);
    let got = finish(&fx, &lib, "feed", &fx.grant(10 * DASH));
    (
        first[0].state,
        shown[0].state,
        shown[0].can_finish,
        got.map(|o| o.view.state).unwrap_or(State::Unreadable),
        lib.spent().iter().map(|s| s.credits).collect(),
        records(&fx)[0].dismissed,
    )
}

#[test]
fn a_flagged_opening_read_while_busy_resumes_once_spent() {
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let rest = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]).steps[1].credits;
    // Another holder of the lock, not a move: read as before the busy rule.
    for (opening, first) in [(true, State::Stopped), (false, State::Unfinished)] {
        assert_eq!(
            busy_first_read_then_spent(opening),
            (
                first,
                State::Unfinished,
                true,
                State::Done,
                vec![rest],
                false
            ),
            "opening {opening}"
        );
    }
}

/// A spend of unknown result marked at the first read: no settle, the
/// flagged opening reads stopped, a Finish is refused, nothing signed.
#[test]
fn a_flagged_opening_with_a_marked_spend_signs_nothing() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let mut record = record_of(&notes, all, &[StepNote::Sending, StepNote::Planned]);
    record.opening = true;
    let lib = wallet_of(notes);
    put(&fx, &record);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    fx.engine
        .block_on(async move {
            (s.leases)
                .record_unrecorded_spend(wallet, [9; 32], [7; 32], vec![[200; 32]])
                .await
        })
        .unwrap();
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Stopped, false)
    );
    assert_eq!(records(&fx)[0].steps[0].noted, StepNote::Sending);
    let grant = fx.grant(10 * DASH);
    assert!(finish(&fx, &lib, "feed", &grant).is_err());
    assert!(lib.spent().is_empty());
    // The spend of unknown result is accounted for, and the opening went after
    // all: the move is unfinished, never written dismissed, and a Finish sends
    // only the rest.
    fx.s.leases.note_spent_nullifiers(fx.wallet, &[[200; 32]]);
    spend_notes(&lib, &record.steps[0]);
    let shown = views(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Unfinished, true),
        "{shown:?}"
    );
    assert!(!records(&fx)[0].dismissed);
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(
        lib.spent().iter().map(|s| s.credits).collect::<Vec<_>>(),
        vec![record.steps[1].credits]
    );
}

type Seen = Arc<Mutex<Vec<(State, bool, Vec<StepNote>, bool)>>>;

/// Whether the wallet's lock was free, at each read a hook saw.
type Flags = Arc<Mutex<Vec<bool>>>;

/// Home's listing from another thread while each transition is with the
/// library: pending, nothing to finish, and the record not rewritten (the
/// move holds the wallet's lock, so the listing settles nothing).
#[test]
fn a_listing_during_each_hand_off_reads_pending_and_rewrites_nothing() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let seen: Seen = Arc::default();
    let (s, wallet, at, weak) = (
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::clone(&seen),
        Arc::downgrade(&lib),
    );
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        let (s, at, weak) = (Arc::clone(&s), Arc::clone(&at), weak.clone());
        std::thread::spawn(move || {
            let lib = weak.upgrade().unwrap();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let shown = bounded(
                &rt,
                "a listing during a hand-off",
                moves::views(&s, wallet, &*lib),
            )
            .unwrap();
            let all = rt.block_on(read_all(&s, wallet));
            at.lock().unwrap().push((
                shown[0].state,
                shown[0].can_finish,
                all[0].steps.iter().map(|x| x.noted.clone()).collect(),
                all[0].opening,
            ));
        })
        .join()
        .unwrap();
        true
    }));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(7 * DASH + DASH / 2)).unwrap();
    *lib.probe.lock().unwrap() = None;
    assert_eq!(got.view.state, State::Done);
    assert_eq!(
        seen.lock().unwrap().clone(),
        vec![
            (
                State::Pending,
                false,
                vec![StepNote::Sending, StepNote::Planned],
                true
            ),
            (
                State::Pending,
                false,
                vec![StepNote::Done, StepNote::Sending],
                false
            ),
        ]
    );
    assert_eq!(lib.spent().len(), 2);
    assert_eq!(views(&fx, &lib)[0].state, State::Done);
}

/// An idle listing holds the wallet's lock from its record read through its
/// last read of the notes, so no move or Finish hands a transition off in
/// between and leaves it offering Finish for it; and lets the lock go before
/// it reads the network (the protocol version), so a Transfer or a Finish
/// never waits on that read.
#[test]
fn an_idle_listing_holds_the_lock_through_its_notes_reads_and_not_the_network() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let free_at = |seen: &Flags| -> OnNotesRead {
        let (s, wallet, seen) = (Arc::clone(&fx.s), fx.wallet, Arc::clone(seen));
        Arc::new(move || {
            let lock = crate::platform::shielded_pool::wallet_lock(&s, wallet);
            seen.lock().unwrap().push(lock.try_lock().is_ok());
        })
    };
    let (reads, refreshes): (Flags, Flags) = Default::default();
    *lib.on_notes_read.lock().unwrap() = Some(free_at(&reads));
    *lib.on_refresh.lock().unwrap() = Some(free_at(&refreshes));
    let shown = views(&fx, &lib);
    *lib.on_notes_read.lock().unwrap() = None;
    *lib.on_refresh.lock().unwrap() = None;
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Unfinished, true)
    );
    let (reads, refreshes) = (
        reads.lock().unwrap().clone(),
        refreshes.lock().unwrap().clone(),
    );
    assert!(
        reads.len() >= 2,
        "the listing read the notes again after settling: {reads:?}"
    );
    assert!(
        reads.iter().all(|f| !f),
        "a notes read with the lock free: {reads:?}"
    );
    assert!(
        !refreshes.is_empty(),
        "the listing read the protocol version"
    );
    assert!(
        refreshes.iter().all(|f| *f),
        "the lock held across a network read: {refreshes:?}"
    );
}

/// [`views`] while something holds the wallet's lock that is not a move (a
/// listing, a spend): as an idle read would, never pending.
fn views_under_another_holder(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
) -> Vec<moves::ShieldedMoveView> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let lock = crate::platform::shielded_pool::wallet_lock(&s, wallet);
        let _held = lock.lock().await;
        within(
            "a listing under another holder",
            moves::views(&s, wallet, &*lib),
        )
        .await
    })
    .unwrap()
}

/// Two listings overlapping with no move running: the second finds the lock
/// held by the first, which settles, and reads the record as an idle read
/// would (a transition handed off and left, its notes free, unfinished with
/// Finish), never pending.
#[test]
fn a_listing_overlapping_another_reads_as_an_idle_read() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let second: Arc<Mutex<Vec<moves::ShieldedMoveView>>> = Arc::default();
    let (s, wallet, weak, got) = (
        Arc::clone(&fx.s),
        fx.wallet,
        Arc::downgrade(&lib),
        Arc::clone(&second),
    );
    let calls = std::sync::atomic::AtomicUsize::new(0);
    *lib.on_notes_read.lock().unwrap() = Some(Arc::new(move || {
        if calls.fetch_add(1, Ordering::SeqCst) > 0 {
            return;
        }
        let lib = weak.upgrade().unwrap();
        let shown = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    bounded(
                        &rt,
                        "a listing inside another",
                        moves::views(&s, wallet, &*lib),
                    )
                })
                .join()
                .unwrap()
        });
        got.lock().unwrap().extend(shown.unwrap());
    }));
    let first = views(&fx, &lib);
    *lib.on_notes_read.lock().unwrap() = None;
    let second = second.lock().unwrap().clone();
    assert_eq!(second.len(), 1, "the second listing ran inside the first");
    assert_eq!(
        (second[0].state, second[0].can_finish),
        (State::Unfinished, true),
        "{second:?}"
    );
    assert_eq!(
        (first[0].state, first[0].can_finish),
        (State::Unfinished, true),
        "{first:?}"
    );
}

/// A move's run that ends in an error, or panics, leaves no mark: a listing
/// afterwards, with the lock held by something else, reads as an idle read
/// would.
#[test]
fn a_move_that_errs_or_panics_leaves_no_running_mark() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((
        0,
        PlatformWalletError::ShieldedBuildError(OPENING_REFUSED.into()),
    ));
    // The outcome is not written: the record stays flagged and `Sending`, so
    // it reads stopped only if no move's mark is left behind.
    outcome_write_fails(&fx, &lib);
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    is_the_opening_refusal(&start(
        &fx,
        &lib,
        To::Core,
        all,
        &fx.grant(7 * DASH + DASH / 2),
    ));
    *lib.probe.lock().unwrap() = None;
    let record = records(&fx)[0].clone();
    assert_eq!(
        (
            record.steps[0].noted.clone(),
            record.opening,
            record.dismissed
        ),
        (StepNote::Sending, true, false)
    );
    // The refused opening's record (flagged, its notes free) reads stopped.
    let shown = views_under_another_holder(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Stopped, false),
        "{shown:?}"
    );

    let fx = Fixture::new(0);
    let notes = nine();
    let lib = wallet_of(notes.clone());
    *lib.on_receive_address.lock().unwrap() = Some(Box::new(|_| panic!("the library panics")));
    let grant = fx.grant(7 * DASH + DASH / 2);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        start(&fx, &lib, To::Core, all, &grant)
    }));
    assert!(
        panicked.is_err(),
        "the move panicked: {:?}",
        panicked.as_ref().ok()
    );
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    // A transition handed off and left, its notes free: unfinished, not pending.
    let shown = views_under_another_holder(&fx, &lib);
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Unfinished, true),
        "{shown:?}"
    );
}

/// A listing that finds the lock taken by a move's last transition, which
/// ends (its mark dropped) while the listing reads: it reads the transition
/// it saw handed off as pending, never offering Finish for a move just done.
#[test]
fn a_listing_whose_move_ends_while_it_reads_never_offers_finish() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    super::super::shielded_move::plan_tests::set_moving(&fx.s, fx.wallet, true);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook_ended = Arc::clone(&ended);
    *lib.on_notes_read.lock().unwrap() = Some(Arc::new(move || {
        if !hook_ended.swap(true, Ordering::SeqCst) {
            super::super::shielded_move::plan_tests::set_moving(&s, wallet, false);
        }
    }));
    let shown = views_under_another_holder(&fx, &lib);
    *lib.on_notes_read.lock().unwrap() = None;
    assert!(
        ended.load(Ordering::SeqCst),
        "the move ended inside the listing's read"
    );
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Pending, false),
        "{shown:?}"
    );
}

/// A move that starts after the listing missed the lock (another listing or
/// a spend held it) and runs when the listing checks: the transition it saw
/// handed off reads pending, never finishable.
#[test]
fn a_listing_whose_move_starts_while_it_reads_never_offers_finish() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Sending]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook_started = Arc::clone(&started);
    *lib.on_notes_read.lock().unwrap() = Some(Arc::new(move || {
        if !hook_started.swap(true, Ordering::SeqCst) {
            super::super::shielded_move::plan_tests::set_moving(&s, wallet, true);
        }
    }));
    let shown = views_under_another_holder(&fx, &lib);
    *lib.on_notes_read.lock().unwrap() = None;
    super::super::shielded_move::plan_tests::set_moving(&fx.s, fx.wallet, false);
    assert!(
        started.load(Ordering::SeqCst),
        "the move started inside the listing's read"
    );
    assert_eq!(
        (shown[0].state, shown[0].can_finish),
        (State::Pending, false),
        "{shown:?}"
    );
}

/// Home's listing from inside the library's call for the transition a
/// Finish hands off: pending, nothing to finish; the Finish then completes it.
#[test]
fn a_listing_during_a_finishs_hand_off_reads_pending() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    let seen = list_in_send(&fx, &lib, false);
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    *lib.probe.lock().unwrap() = None;
    let mid = seen.lock().unwrap().clone();
    assert_eq!(mid.len(), 1, "the listing ran inside the Finish's call");
    assert_eq!(
        (mid[0].state, mid[0].can_finish),
        (State::Pending, false),
        "{mid:?}"
    );
    assert_eq!(done.view.state, State::Done);
}

/// A listing while a move runs reads as pending only a transition handed
/// off: one still planned (not handed off) keeps its reading, so a move left
/// to finish with nothing in flight never reads as pending.
#[test]
fn a_busy_listing_leaves_a_planned_transition_as_it_reads() {
    let fx = Fixture::new(0);
    let notes = nine();
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put(&fx, &record);
    super::super::shielded_move::plan_tests::set_moving(&fx.s, fx.wallet, true);
    let shown = views_under_another_holder(&fx, &lib);
    super::super::shielded_move::plan_tests::set_moving(&fx.s, fx.wallet, false);
    assert_eq!(shown[0].state, State::Unfinished, "{shown:?}");
}

// MARK: the record's tag

const MOVE_PASS: &[u8] = b"move passphrase";

/// Encrypts the fixture's vault and locks it.
fn encrypt_and_lock(fx: &Fixture) {
    fx.engine
        .block_on(fx.s.vault_op(|v| {
            let change = v.authorize(
                dw_vault::GrantPurpose::ChangeCredential,
                None,
                dw_vault::Credential::None,
            )?;
            v.encrypt(MOVE_PASS, &change.id)
        }))
        .unwrap();
    fx.engine.block_on(fx.s.lock_vault()).unwrap();
}

/// A grant of `max_credits` the passphrase authorises.
fn passphrase_grant(fx: &Fixture, max_credits: u64) -> String {
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs: 0,
        max_credits,
    };
    (fx.s.vault)
        .authorize(
            purpose,
            Some(&fx.wallet.0),
            dw_vault::Credential::Passphrase(MOVE_PASS),
        )
        .unwrap()
        .id
}

fn dismiss(fx: &Fixture, lib: &Arc<FakeShielded>, id: &str) -> moves::ShieldedMoveView {
    let (wallet, id) = (fx.wallet, id.to_owned());
    run(fx, lib, move |s, lib| async move {
        moves::dismiss(&s, wallet, &*lib, &id).await
    })
    .unwrap()
}

/// A record unreadable: listed as such, a finish of it refused before its
/// grant is read with nothing signed, gone once dismissed.
fn assert_unreadable(fx: &Fixture, lib: &Arc<FakeShielded>, id: &str) {
    let shown = views(fx, lib);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].state, State::Unreadable);
    let grant = fx.grant(10 * DASH);
    assert_eq!(
        finish(fx, lib, id, &grant).unwrap_err().code(),
        "invalid_argument"
    );
    assert!(fx.unused(&grant), "refused before the grant");
    assert!(lib.spent().is_empty(), "nothing signed");
    assert_eq!(dismiss(fx, lib, id).state, State::Unreadable);
    assert!(views(fx, lib).is_empty());
}

/// A record the wallet did not tag never runs, under a grant the vault
/// issues with no credential (a quiet finish's): a genuine record sent to
/// another of the wallet's own addresses, and one planted with a tag of
/// the writer's making. It reads as it says until a finish checks it, then
/// unreadable; its notes stay in Shielded and a new move takes them.
#[test]
fn a_record_whose_tag_does_not_verify_never_runs() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let notes = nine();
    for case in ["redirected", "planted"] {
        let fx = Fixture::new(0);
        let lib = wallet_of(notes.clone());
        let planned = record_of(&notes, all, &[StepNote::Planned, StepNote::Planned]);
        let forged = match case {
            "redirected" => {
                let other = core_address(8).to_string();
                lib.own_core.lock().unwrap().insert(other.clone());
                let mut record = tagged(&fx, &planned);
                record.address = other;
                record
            }
            _ => MoveRecord {
                tag: Some(hex::encode([7u8; 32])),
                ..planned
            },
        };
        put_as_is(&fx, &forged);
        let shown = views(&fx, &lib);
        assert_eq!(shown[0].state, State::Unfinished, "{case}");

        let quiet = fx.grant(10 * DASH);
        let e = finish(&fx, &lib, "feed", &quiet).unwrap_err();
        assert_eq!(e.code(), "invalid_argument", "{case}");
        assert!(lib.spent().is_empty(), "{case}: nothing signed");
        assert_unreadable(&fx, &lib, "feed");

        let got = start(&fx, &lib, To::Core, all, &fx.grant(10 * DASH)).unwrap();
        assert_eq!(got.view.state, State::Done, "{case}");
        assert_eq!(got.view.moved_credits, all, "{case}");
        assert_eq!(lib.spent().len(), 2, "{case}");
    }
}

/// A record with no tag, as this build's version or as version 1 (a move
/// an older build left unfinished at the upgrade), reads unreadable and
/// never runs. What it did not move stays in Shielded, and a new move
/// takes it.
#[test]
fn an_untagged_or_older_record_reads_unreadable_and_its_notes_move_again() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let notes = nine();
    for v in [1, RECORD_V] {
        let fx = Fixture::new(0);
        let lib = wallet_of(notes.clone());
        let mut record = record_of(&notes, all, &[StepNote::Done, StepNote::Planned]);
        record.v = v;
        spend_notes(&lib, &record.steps[0]);
        put_as_is(&fx, &record);
        assert_unreadable(&fx, &lib, "feed");

        let rest = 3 * (DASH / 2) - wfee(3);
        let got = start(&fx, &lib, To::Core, rest, &fx.grant(10 * DASH)).unwrap();
        assert_eq!(got.view.state, State::Done, "v{v}");
        assert_eq!(lib.spent().len(), 1, "v{v}");
        assert!(lib.notes_now.lock().unwrap().as_ref().unwrap().is_empty());
    }
}

/// A record that is not text reads unreadable, and stops the payments of its
/// own gift card order alone.
#[test]
fn a_record_that_is_not_text_fails_its_own_order_alone() {
    let fx = Fixture::new(0);
    let notes = nine();
    let mut record = tagged(
        &fx,
        &record_of(&notes, 7 * DASH, &[StepNote::Done, StepNote::Planned]),
    );
    let purchase = PurchaseIntent {
        provider: "piggy".into(),
        order: "7".into(),
        duffs: 12_345_678,
    };
    record.purchase = Some(purchase.into());
    let lib = wallet_of(notes);
    put_as_is(&fx, &record);
    let path = fx.s.data_dir().join(dw_appdb::APP_DB_FILE);
    let db = rusqlite::Connection::open(path).unwrap();
    let sql = "UPDATE settings_kv SET value = CAST(X'FF' AS TEXT) WHERE key = 'shielded-move:feed'";
    assert_eq!(db.execute(sql, []).unwrap(), 1);

    let read = |order: &str| {
        let dashpay = fx.s.dashpay(fx.wallet);
        (fx.engine).block_on(dashpay.purchase_moves("piggy".into(), order.into()))
    };
    let refused = read("7").unwrap_err();
    assert!(refused.to_string().contains("unreadable"), "{refused}");
    assert!(read("8").unwrap().is_empty());
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, _| async move {
        moves::stop_for_purchase(&s, wallet, "piggy", "8").await
    })
    .unwrap();
    assert_unreadable(&fx, &lib, "feed");
}

/// A record whose step count or totals are out of bounds reads unreadable,
/// even under the wallet's own tag: its sums never overflow, and it never
/// runs.
#[test]
fn a_record_out_of_bounds_reads_unreadable() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let notes = nine();
    let planned = record_of(&notes, all, &[StepNote::Planned, StepNote::Planned]);
    assert_eq!(planned.totals(), Some((all, wfee(6) + wfee(3))));
    type Change = fn(&mut MoveRecord);
    let cases: [(&str, Change); 5] = [
        ("amounts overflow", |r| r.steps[0].credits = u64::MAX),
        ("fees overflow", |r| r.steps[1].fee = u64::MAX),
        ("amounts and fees overflow", |r| {
            r.steps[0].credits = u64::MAX - r.steps[1].credits
        }),
        ("no step", |r| r.steps.clear()),
        ("too many steps", |r| {
            let step = r.steps[1].clone();
            r.steps.resize(moves::MAX_TRANSITIONS + 1, step);
        }),
    ];
    for (case, change) in cases {
        let fx = Fixture::new(0);
        let lib = wallet_of(notes.clone());
        let mut record = planned.clone();
        change(&mut record);
        assert_eq!(record.totals(), None, "{case}");
        put(&fx, &record);
        assert_unreadable(&fx, &lib, "feed");
    }
}

/// A move started under the vault's own key finishes under a lease that
/// holds its own (a locked vault opened for the payment alone): one tag
/// from either key.
#[test]
fn a_move_tagged_under_the_vaults_key_finishes_under_a_leases_own_key() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((1, PlatformWalletError::ShieldedBuildError("x".into())));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let got = start(&fx, &lib, To::Core, all, &fx.grant(10 * DASH)).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    let id = got.view.id.unwrap();
    assert!(records(&fx)[0].tag.is_some(), "the start tagged it");

    encrypt_and_lock(&fx);
    let own = passphrase_grant(&fx, 10 * DASH);
    assert_eq!(fx.s.vault.grant_holds_key(&own), Some(true));
    let done = finish(&fx, &lib, &id, &own).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(done.view.moved_credits, all);
    assert_eq!(lib.spent().len(), 3);
}

/// A move started under a lease's own key finishes under the vault's.
#[test]
fn a_move_tagged_under_a_leases_own_key_finishes_under_the_vaults() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    *lib.fail_at.lock().unwrap() = Some((1, PlatformWalletError::ShieldedBuildError("x".into())));
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    encrypt_and_lock(&fx);
    let own = passphrase_grant(&fx, 10 * DASH);
    assert_eq!(fx.s.vault.grant_holds_key(&own), Some(true));
    let got = start(&fx, &lib, To::Core, all, &own).unwrap();
    assert_eq!(got.view.state, State::Unfinished);
    let id = got.view.id.unwrap();

    fx.engine
        .block_on(fx.s.vault_op(|v| v.unlock(MOVE_PASS, dw_vault::UnlockScope::Full)))
        .unwrap();
    let vaults = passphrase_grant(&fx, 10 * DASH);
    assert_eq!(fx.s.vault.grant_holds_key(&vaults), Some(false));
    let done = finish(&fx, &lib, &id, &vaults).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(done.view.moved_credits, all);
}

/// `start` for a payment, `purchase` the gift card order it pays.
fn start_for(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    (to, purchase): (To, Option<PurchaseIntent>),
    credits: u64,
    grant: &str,
) -> Result<moves::ShieldedMoveOutcome, ShieldedError> {
    let (wallet, grant) = (fx.wallet, grant.to_owned());
    let to = (to, purchase.map(Into::into));
    let payment = (false, crate::platform::MovePurpose::Payment);
    run(fx, lib, move |s, lib| async move {
        moves::start(&s, wallet, &*lib, to, (credits, None), &grant, payment).await
    })
}

fn start_payment(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    to: To,
    credits: u64,
    grant: &str,
) -> Result<moves::ShieldedMoveOutcome, ShieldedError> {
    start_for(fx, lib, (to, None), credits, grant)
}

const RESCANS: [PaymentSync; 3] = [
    PaymentSync::Rescanning,
    PaymentSync::RescanInterrupted,
    PaymentSync::RescanFirst,
];

fn an_order() -> PurchaseIntent {
    PurchaseIntent {
        provider: "piggy".into(),
        order: "7".into(),
        duffs: 12_345_678,
    }
}

fn payment_sync(fx: &Fixture) -> PaymentSync {
    (fx.engine.block_on(fx.s.payment_sync(fx.wallet))).unwrap()
}

fn rescan_is(fx: &Fixture, state: PaymentSync) {
    fx.s.rescan_in_tests(fx.wallet, state);
}

fn sync_is(fx: &Fixture, state: crate::SpvState) {
    *fx.s.platform.spv_state_in_tests.lock().unwrap() = Some(state);
}

fn not_ready<T: std::fmt::Debug>(r: Result<T, ShieldedError>, state: PaymentSync) {
    assert!(
        matches!(
            r,
            Err(ShieldedError::Platform(PlatformError::SyncNotReady { state: s })) if s == state
        ),
        "{r:?}"
    );
}

/// A payment's move to the Dash wallet, in one transition and in several, is
/// refused while the sync is not running, before its grant is redeemed or
/// anything is signed: the same grant pays once the sync runs. The user's own
/// move goes in every state, and so does one to the Platform balance, which
/// needs no sync to show.
#[test]
fn a_payments_move_waits_for_the_sync_and_keeps_its_grant() {
    use crate::SpvState::{Running, Starting, Stopped};
    let purchases = [None, Some(an_order())];
    for (credits, order) in (purchases.iter()).flat_map(|p| [(DASH / 2, p), (7 * DASH, p)]) {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        let grant = fx.grant(8 * DASH);
        let start_payment = |fx: &Fixture, lib: &_, to: To, credits, grant: &str| {
            let order = order.clone().filter(|_| to == To::Core);
            start_for(fx, lib, (to, order), credits, grant)
        };
        for (state, said) in [
            (Stopped, PaymentSync::Stopped),
            (Starting, PaymentSync::Starting),
        ] {
            sync_is(&fx, state);
            assert_eq!(payment_sync(&fx), said);
            let read = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let reads = Arc::clone(&read);
            *lib.on_sources.lock().unwrap() = Some(Box::new(move || {
                reads.store(true, std::sync::atomic::Ordering::SeqCst);
            }));
            not_ready(start_payment(&fx, &lib, To::Core, credits, &grant), said);
            lib.on_sources.lock().unwrap().take();
            let read = read.load(std::sync::atomic::Ordering::SeqCst);
            assert!(!read, "refused at once, before any note is chosen");
        }
        assert!(records(&fx).is_empty(), "nothing was planned");
        let scope = dw_appdb::local_scope(&fx.wallet.to_string());
        let written =
            fx.s.appdb_op(move |db| db.settings_with_prefix(&scope, "shielded-"));
        let written = fx.engine.block_on(written).unwrap();
        assert_eq!(written, [], "nor linked to its order");
        // A start, a stop or a restart is under way.
        sync_is(&fx, Running);
        let held = fx.s.platform.lifecycle.try_lock().unwrap();
        assert_eq!(payment_sync(&fx), PaymentSync::Starting);
        let busy = start_payment(&fx, &lib, To::Core, credits, &grant);
        not_ready(busy, PaymentSync::Starting);
        drop(held);
        let out = start_payment(&fx, &lib, To::Core, credits, &grant).unwrap();
        assert_eq!(out.view.moved_credits, credits);
        assert!(fx.s.platform.lifecycle.try_lock().is_ok(), "let go again");

        for (to, own) in [(To::Core, true), (To::Platform, false)] {
            let fx = Fixture::new(0);
            let lib = wallet_of(nine());
            sync_is(&fx, Stopped);
            let grant = fx.grant(8 * DASH);
            let out = match own {
                true => start(&fx, &lib, to, credits, &grant),
                false => start_payment(&fx, &lib, to, credits, &grant),
            };
            assert_eq!(out.unwrap().view.moved_credits, credits, "{to:?} {own}");
        }
    }
}

/// A gift card order's move is a payment's: `MoveFor::Purchase` waits for the
/// sync as `MoveFor::Payment` does, and the user's own does not.
#[test]
fn a_purchases_move_is_a_payments() {
    use crate::platform::MoveFor;
    let fx = Fixture::new(0);
    sync_is(&fx, crate::SpvState::Stopped);
    let code = |what: MoveFor| {
        let dashpay = fx.s.dashpay(fx.wallet);
        let call = dashpay.shielded_move(To::Core, DASH, "none".into(), false, None, what);
        fx.engine.block_on(call).unwrap_err().code().to_owned()
    };
    assert_eq!(
        code(MoveFor::Purchase(an_order())),
        "platform.sync_not_ready"
    );
    assert_eq!(code(MoveFor::Payment), "platform.sync_not_ready");
    let reviewed = ReviewedMove {
        total_credits: 0,
        expected_duffs: None,
        transitions: 1,
    };
    assert_ne!(code(MoveFor::Own(reviewed)), "platform.sync_not_ready");
}

/// A start looks through the stored blocks, and so does a restart, which holds
/// the lifecycle meanwhile: both say so once it takes a while.
#[test]
fn a_payments_move_is_told_that_the_stored_blocks_are_checked() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let grant = fx.grant(DASH);
    let says = |said| {
        assert_eq!(payment_sync(&fx), said);
        let refused = start_payment(&fx, &lib, To::Core, DASH / 2, &grant);
        not_ready(refused, said);
    };
    sync_is(&fx, crate::SpvState::Starting);
    says(PaymentSync::Starting);
    let checking = fx.s.hub.checking_data(&fx.s.rt);
    std::thread::sleep(crate::sync::CHECK_QUIET);
    says(PaymentSync::Checking);
    sync_is(&fx, crate::SpvState::Running);
    let held = fx.s.platform.lifecycle.try_lock().unwrap();
    says(PaymentSync::Checking);
    drop(checking);
    says(PaymentSync::Starting);
    drop(held);
    start_payment(&fx, &lib, To::Core, DASH / 2, &grant).unwrap();
}

/// While the wallet is scanned again it signs no payment, so none moves Dash
/// first: refused before anything is planned, linked or signed, with the grant
/// kept, and gone on with once the rescan is over. The user's own move goes.
#[test]
fn a_payments_move_waits_for_a_rescan_and_keeps_its_grant() {
    for state in RESCANS {
        for (credits, order) in [(DASH / 2, None), (7 * DASH, Some(an_order()))] {
            let fx = Fixture::new(0);
            let lib = wallet_of(nine());
            sync_is(&fx, crate::SpvState::Running);
            let grant = fx.grant(8 * DASH);
            let pay = || start_for(&fx, &lib, (To::Core, order.clone()), credits, &grant);
            rescan_is(&fx, state);
            assert_eq!(payment_sync(&fx), state);
            not_ready(pay(), state);
            assert!(records(&fx).is_empty(), "nothing was planned");
            assert!(lib.spent().is_empty(), "nothing was signed");
            rescan_is(&fx, PaymentSync::Ready);
            assert_eq!(payment_sync(&fx), PaymentSync::Ready);
            assert_eq!(pay().unwrap().view.moved_credits, credits);

            let fx = Fixture::new(0);
            let lib = wallet_of(nine());
            sync_is(&fx, crate::SpvState::Running);
            rescan_is(&fx, state);
            let grant = fx.grant(8 * DASH);
            let own = start(&fx, &lib, To::Core, credits, &grant).unwrap();
            assert_eq!(own.view.moved_credits, credits);
        }
    }
}

/// The rescan that a chain reorganization asked for runs: it is told as one that
/// runs, not as one the user has to start.
#[test]
fn a_rescan_asked_for_is_told_as_running_once_it_runs() {
    let fx = Fixture::new(0);
    sync_is(&fx, crate::SpvState::Running);
    rescan_is(&fx, PaymentSync::RescanFirst);
    assert_eq!(payment_sync(&fx), PaymentSync::RescanFirst);
    fx.s.scan_height_in_tests(fx.wallet, 400);
    assert_eq!(payment_sync(&fx), PaymentSync::Rescanning);
}

/// The library goes back over the blocks for a contact's earlier payments and
/// tells nobody: the engine's own copy says that all is scanned. The move asks
/// the library itself, at once and again as the grant is redeemed.
#[test]
fn a_rescan_nobody_told_of_refuses_a_payments_move() {
    for credits in [DASH / 2, 7 * DASH] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        sync_is(&fx, crate::SpvState::Running);
        rescan_is(&fx, PaymentSync::Ready);
        assert_eq!(payment_sync(&fx), PaymentSync::Ready);
        let grant = fx.grant(8 * DASH);
        let back = crate::NetworkSession::SCANNED - 600;
        fx.s.scan_height_in_tests(fx.wallet, back);
        let copy = fx.s.hub.wallet_state(&fx.wallet).unwrap();
        assert!(!copy.replaying_at(copy.synced_height), "it has not heard");
        assert_eq!(payment_sync(&fx), PaymentSync::Rescanning);
        let refused = start_payment(&fx, &lib, To::Core, credits, &grant);
        not_ready(refused, PaymentSync::Rescanning);

        rescan_is(&fx, PaymentSync::Ready);
        assert_eq!(payment_sync(&fx), PaymentSync::Ready);
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        *lib.on_sources.lock().unwrap() = Some(Box::new(move || {
            s.scan_height_in_tests(wallet, back);
        }));
        let refused = start_payment(&fx, &lib, To::Core, credits, &grant);
        not_ready(refused, PaymentSync::Rescanning);
        assert!(lib.spent().is_empty(), "nothing was signed");
        rescan_is(&fx, PaymentSync::Ready);
        start_payment(&fx, &lib, To::Core, credits, &grant).unwrap();
    }
}

/// A rescan starts after the call's first look: it is asked again as the grant
/// is redeemed, and refused with the grant kept.
#[test]
fn a_rescan_that_starts_while_a_payments_move_waits_refuses_it() {
    for state in RESCANS {
        for credits in [DASH / 2, 7 * DASH] {
            let fx = Fixture::new(0);
            let lib = wallet_of(nine());
            sync_is(&fx, crate::SpvState::Running);
            let grant = fx.grant(8 * DASH);
            let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
            *lib.on_sources.lock().unwrap() = Some(Box::new(move || {
                s.rescan_in_tests(wallet, state);
            }));
            not_ready(start_payment(&fx, &lib, To::Core, credits, &grant), state);
            assert!(lib.spent().is_empty(), "nothing was signed");
            rescan_is(&fx, PaymentSync::Ready);
            start_payment(&fx, &lib, To::Core, credits, &grant).unwrap();
        }
    }
}

/// The sync stops after the call's first look, while it waits for a pass: it is
/// asked again as the grant is redeemed, and refused with the grant kept.
#[test]
fn a_sync_that_stops_while_a_payments_move_waits_refuses_it() {
    for credits in [DASH / 2, 7 * DASH] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        sync_is(&fx, crate::SpvState::Running);
        let grant = fx.grant(8 * DASH);
        let s = Arc::clone(&fx.s);
        *lib.on_sources.lock().unwrap() = Some(Box::new(move || {
            *s.platform.spv_state_in_tests.lock().unwrap() = Some(crate::SpvState::Stopped);
        }));
        let refused = start_payment(&fx, &lib, To::Core, credits, &grant);
        not_ready(refused, PaymentSync::Stopped);
        sync_is(&fx, crate::SpvState::Running);
        start_payment(&fx, &lib, To::Core, credits, &grant).unwrap();
    }
}

/// dash-spv's loop fails while its client stays started, here because the
/// library's wallet events end, and a payment's move is refused as with the
/// sync stopped: nothing would see its Dash come in. Without a peer the sync
/// runs, and after a change of peers, which also starts a failed one again.
#[test]
fn a_payments_move_is_refused_once_the_syncs_own_run_failed() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let grant = fx.grant(DASH);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let asked = Instant::now();
        while !done() {
            assert!(asked.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let says = |said| until(&format!("{said:?}"), &|| payment_sync(&fx) == said);
    fx.engine.block_on(fx.s.start_spv()).unwrap();
    says(PaymentSync::Ready);
    fx.engine.block_on(fx.s.rotate_peers()).unwrap();
    says(PaymentSync::Ready);
    assert!(fx.s.sync_snapshot().unwrap().running);

    let manager = fx.s.manager().unwrap();
    let ended = WalletManager::new(Network::Regtest);
    let wallets = fx.engine.block_on(async {
        std::mem::replace(&mut *manager.wallet_manager_arc().write().await, ended)
    });
    drop(wallets);
    // While it still runs, the wallet, gone here, would be asked for its rescan.
    until("the loop ended, and Home says so too", &|| {
        !manager.spv().is_running() && !fx.s.sync_snapshot().unwrap().running
    });
    says(PaymentSync::Stopped);
    assert!(manager.spv().is_started());
    let refused = start_payment(&fx, &lib, To::Core, DASH / 2, &grant);
    not_ready(refused, PaymentSync::Stopped);

    // The wallet itself is gone with the library's own: the sync alone is asked.
    fx.engine.block_on(fx.s.rotate_peers()).unwrap();
    assert!(manager.spv().is_running() && fx.s.sync_snapshot().unwrap().running);
    fx.engine.block_on(fx.s.stop_spv()).unwrap();
    says(PaymentSync::Stopped);
}

/// A payment's move of several transitions runs to its end when the sync stops
/// after its first one: a part alone would pay nobody.
#[test]
fn a_payments_move_under_way_is_not_cut_by_a_sync_that_stops() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    sync_is(&fx, crate::SpvState::Running);
    let grant = fx.grant(8 * DASH);
    let s = Arc::clone(&fx.s);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        *s.platform.spv_state_in_tests.lock().unwrap() = Some(crate::SpvState::Stopped);
        true
    }));
    let out = start_payment(&fx, &lib, To::Core, 7 * DASH, &grant).unwrap();
    assert_eq!(payment_sync(&fx), PaymentSync::Stopped);
    assert!(out.view.transitions > 1);
    assert_eq!(out.view.moved_credits, 7 * DASH);
    assert_eq!(out.stopped, None);
}

/// Nothing stops the sync while the grant is being redeemed: a vault lock under
/// way holds the redeeming, and `platform.lifecycle` stays held as long.
#[test]
fn the_sync_cannot_stop_while_a_payments_grant_is_redeemed() {
    use crate::platform::flows::RevokeCause;
    use crate::platform::lease::lock::Scope;
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    sync_is(&fx, crate::SpvState::Running);
    let (wallet, grant) = (fx.wallet, fx.grant(DASH));
    let lock = fx.s.leases.freeze(RevokeCause::Lock, Scope::All, true);
    run(&fx, &lib, move |s, lib| async move {
        let paying = Arc::clone(&s);
        let task = s
            .redeeming_in_tests(async move {
                let ask = (false, crate::platform::MovePurpose::Payment);
                let to = (To::Core, None);
                (moves::start(&paying, wallet, &*lib, to, (DASH / 2, None), &grant, ask).await)
                    .map(drop)
            })
            .await;
        assert!(!task.is_finished(), "the lock holds the redeeming");
        drop(lock);
        let _ = task.await.unwrap();
    });
    assert!(fx.s.platform.lifecycle.try_lock().is_ok(), "let go again");
}

/// The wallet's withdrawals ask the dispatch hook, as the library's do.
fn hooked_wallet_of(fx: &Fixture, notes: Vec<ShieldedNote>) -> Arc<FakeShielded> {
    let lib = wallet_of(notes);
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    lib.hooks.store(true, Ordering::SeqCst);
    lib
}

/// A rescan begins and the sync stops as soon as something was handed over.
fn rescans_once_sent(fx: &Fixture, lib: &FakeShielded) {
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        s.rescan_in_tests(wallet, PaymentSync::Rescanning);
        *s.platform.spv_state_in_tests.lock().unwrap() = Some(crate::SpvState::Stopped);
        true
    }));
}

/// Nothing of a payment's move left the wallet or stands in its way.
fn nothing_left(fx: &Fixture, lib: &FakeShielded) {
    assert!(lib.spent().is_empty(), "nothing was sent");
    assert!(fx.s.platform.move_intents.lock().unwrap().is_empty());
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let sent = async move { s.leases.shielded_artifacts(wallet).await };
    for a in fx.engine.block_on(sent).unwrap() {
        assert_eq!(a.status, dw_appdb::dispatch::ArtifactStatus::NotExecuted);
    }
}

/// A rescan that begins while the grant is redeemed refuses the move all the
/// same, from Shielded in one transition, in several and for Send.
#[test]
fn a_rescan_that_begins_while_a_payments_grant_is_redeemed_refuses_its_move() {
    use crate::platform::MovePurpose::Payment;
    use crate::platform::flows::RevokeCause;
    use crate::platform::lease::lock::Scope;
    for credits in [None, Some(DASH / 2), Some(7 * DASH)] {
        let fx = Fixture::new(0);
        let lib = hooked_wallet_of(&fx, nine());
        sync_is(&fx, crate::SpvState::Running);
        rescan_is(&fx, PaymentSync::Ready);
        let (wallet, grant) = (fx.wallet, fx.grant(8 * DASH));
        let lock = fx.s.leases.freeze(RevokeCause::Lock, Scope::All, true);
        let refused = run(&fx, &lib, move |s, lib| async move {
            let paying = Arc::clone(&s);
            let task = s
                .redeeming_in_tests(async move {
                    let ask = (false, Payment);
                    let to = (To::Core, None);
                    match credits {
                        Some(credits) => {
                            (moves::start(&paying, wallet, &*lib, to, (credits, None), &grant, ask)
                                .await)
                                .map(drop)
                        }
                        None => (pool::unshield(&paying, wallet, &*lib, DASH, None, &grant, ask)
                            .await)
                            .map(drop),
                    }
                })
                .await;
            s.scan_height_in_tests(wallet, crate::NetworkSession::SCANNED - 600);
            drop(lock);
            task.await.unwrap()
        });
        not_ready(refused, PaymentSync::Rescanning);
        nothing_left(&fx, &lib);
    }
}

/// So does one that begins while the transition is proved or its artifact is
/// written, whatever told of it: the hook asks last. The wallet pays once the
/// rescan is over; the user's own move goes.
#[test]
fn a_rescan_that_begins_while_a_payments_move_is_proved_refuses_it() {
    let silent = None;
    for begins in RESCANS.map(Some).into_iter().chain([silent]) {
        for (credits, order, written) in [
            (DASH / 2, None, false),
            (DASH / 2, None, true),
            (7 * DASH, Some(an_order()), true),
        ] {
            let fx = Fixture::new(0);
            let lib = hooked_wallet_of(&fx, nine());
            sync_is(&fx, crate::SpvState::Running);
            let begin = || {
                rescan_is(&fx, PaymentSync::Ready);
                let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
                let at = match written {
                    true => &lib.on_artifact,
                    false => &lib.on_proof,
                };
                *at.lock().unwrap() = Some(Box::new(move || match begins {
                    Some(state) => s.rescan_in_tests(wallet, state),
                    None => s.scan_height_in_tests(wallet, crate::NetworkSession::SCANNED - 600),
                }));
            };
            let pay = || {
                let to = (To::Core, order.clone());
                start_for(&fx, &lib, to, credits, &fx.grant(8 * DASH))
            };
            begin();
            not_ready(pay(), begins.unwrap_or(PaymentSync::Rescanning));
            nothing_left(&fx, &lib);
            rescan_is(&fx, PaymentSync::Ready);
            assert_eq!(pay().unwrap().view.moved_credits, credits);

            let fx = Fixture::new(0);
            let lib = hooked_wallet_of(&fx, nine());
            rescan_is(&fx, begins.unwrap_or(PaymentSync::Rescanning));
            let own = start(&fx, &lib, To::Core, credits, &fx.grant(8 * DASH)).unwrap();
            assert_eq!(own.view.moved_credits, credits);
        }
    }
}

/// All that a grant from the signing window was charged comes back when a rescan
/// refuses its move after it was redeemed: of one transition, of several, and
/// Send's.
#[test]
fn a_window_is_not_charged_for_a_move_a_rescan_refused() {
    let small = || (1..=9).map(|n| note(n, DASH / 24)).collect();
    let one = DASH / 8;
    let several = 8 * (DASH / 24) - wfee(6) - wfee(3);
    for (credits, moved) in [(one, true), (several, true), (one, false)] {
        let fx = Fixture::new(0);
        let (vault, full) = fx.open_window();
        let lib = hooked_wallet_of(&fx, small());
        sync_is(&fx, crate::SpvState::Running);
        rescan_is(&fx, PaymentSync::Ready);
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        *lib.on_proof.lock().unwrap() = Some(Box::new(move || {
            s.rescan_in_tests(wallet, PaymentSync::Rescanning);
        }));
        // The window counts whole duffs, rounded up.
        let grant = fx.window_grant(3 * DASH / 8 + 1);
        let refused = match moved {
            true => start_payment(&fx, &lib, To::Core, credits, &grant).map(drop),
            false => run(&fx, &lib, move |s, lib| async move {
                let ask = (false, crate::platform::MovePurpose::Payment);
                (pool::unshield(&s, wallet, &*lib, credits, None, &grant, ask).await).map(drop)
            }),
        };
        not_ready(refused, PaymentSync::Rescanning);
        nothing_left(&fx, &lib);
        assert_eq!(vault.signing_window_remaining(), Some(full));
        if moved {
            rescan_is(&fx, PaymentSync::Ready);
            let paid = start_payment(&fx, &lib, To::Core, credits, &fx.window_grant(3 * DASH / 8));
            assert_eq!(paid.unwrap().view.transitions > 1, credits == several);
        }
    }
}

/// A Send's first step whose answer was lost may have gone: its approval is
/// used, all it was charged stays, and a rescan that begins once it left does
/// not make its refusal one that says nothing went.
#[test]
fn a_window_stays_charged_for_a_first_step_whose_answer_was_lost() {
    let fx = Fixture::new(0);
    let (vault, full) = fx.open_window();
    let lib = hooked_wallet_of(&fx, (1..=9).map(|n| note(n, DASH / 24)).collect());
    sync_is(&fx, crate::SpvState::Running);
    rescan_is(&fx, PaymentSync::Ready);
    // The library keeps no record of it, and the engine's marker finds nothing new to name.
    lib.loses_record.store(true, Ordering::SeqCst);
    lib.reserved.lock().unwrap().extend(reserved(0));
    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "withdraw",
        reason: "proof fetch failed".into(),
    });
    rescans_once_sent(&fx, &lib);
    let grant = fx.window_grant(3 * DASH / 8);
    let charged = vault.signing_window_remaining().unwrap();
    assert!(charged < full);
    let (wallet, g) = (fx.wallet, grant.clone());
    let lost = run(&fx, &lib, move |s, lib| async move {
        let ask = (true, crate::platform::MovePurpose::Payment);
        code(pool::unshield(&s, wallet, &*lib, DASH / 8, None, &g, ask).await)
    });
    assert_eq!(lost, "platform.broadcast_unknown");
    assert_eq!(lib.spent().len(), 1, "it was handed over");
    assert!(vault.grant_was_asked(&grant).is_err(), "used");
    assert_eq!(vault.signing_window_remaining(), Some(charged));
}

/// Where the first part of a payment's move went, what it took stays charged,
/// whatever becomes of the next: only what was never signed comes back. A
/// rescan and a stopped sync are no refusal of a later part.
#[test]
fn a_window_stays_charged_for_the_parts_that_went() {
    for refused in [true, false] {
        let fx = Fixture::new(0);
        let (vault, full) = fx.open_window();
        let lib = hooked_wallet_of(&fx, (1..=9).map(|n| note(n, DASH / 24)).collect());
        sync_is(&fx, crate::SpvState::Running);
        rescan_is(&fx, PaymentSync::Ready);
        rescans_once_sent(&fx, &lib);
        if refused {
            let e = PlatformWalletError::ShieldedBuildError("x".into());
            *lib.fail_at.lock().unwrap() = Some((1, e));
        }
        let all = 9 * (DASH / 24);
        let grant = fx.window_grant(all);
        let charged = vault.signing_window_remaining().unwrap();
        let ran = start_payment(&fx, &lib, To::Core, all - wfee(6) - wfee(3), &grant).unwrap();
        assert!(vault.grant_was_asked(&grant).is_err(), "used");
        assert_eq!(lib.spent().len(), 2, "both were asked for");
        let rest = ran.view.remaining_credits;
        assert_eq!(ran.view.state == State::Unfinished, refused);
        assert_eq!(rest > 0, refused);
        let left = vault.signing_window_remaining().unwrap();
        assert_eq!(left, charged + rest / 1000);
        assert!(left < full, "the part that went stays charged");
    }
}

/// #2688: every transition of a move made for a gift card payment names the
/// payment to the hook, of one transition or several, and of a move a
/// restart cut off once it is finished.
#[test]
fn every_transition_of_a_move_for_a_purchase_names_it() {
    use super::super::incoming::MovePurchase;
    let purchase = MovePurchase::from(PurchaseIntent {
        provider: "piggy".into(),
        order: "7".into(),
        duffs: 12_345_678,
    });
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let probed = |fx: &Fixture, lib: &Arc<FakeShielded>| {
        let (s, wallet, want) = (Arc::clone(&fx.s), fx.wallet, purchase.clone());
        *lib.probe.lock().unwrap() = Some(Box::new(move || {
            let links = s.platform.purchase_intents.lock().unwrap();
            links.get(&wallet).is_some_and(|l| l.purchase == want)
        }));
    };
    for (credits, transitions) in [(DASH, 1), (all, 2)] {
        for named in [true, false] {
            let fx = Fixture::new(0);
            let lib = wallet_of(nine());
            probed(&fx, &lib);
            let (wallet, grant) = (fx.wallet, fx.grant(10 * DASH));
            let to = (To::Core, named.then(|| purchase.clone()));
            sync_is(&fx, crate::SpvState::Running);
            run(&fx, &lib, move |s, lib| async move {
                let payment = (false, crate::platform::MovePurpose::Payment);
                moves::start(&s, wallet, &*lib, to, (credits, None), &grant, payment).await
            })
            .unwrap();
            assert_eq!(*lib.probed.lock().unwrap(), vec![named; transitions]);
            let left = fx.s.platform.purchase_intents.lock().unwrap().len();
            assert_eq!(left, 0, "nothing stands once the call returned");
        }
    }

    // Cut off between its transitions. The tag does not cover the payment,
    // so an older app finishes the record too.
    let fx = Fixture::new(0);
    let notes = nine();
    let mut record = tagged(
        &fx,
        &record_of(&notes, all, &[StepNote::Done, StepNote::Planned]),
    );
    record.purchase = Some(purchase.clone());
    let lib = wallet_of(notes);
    spend_notes(&lib, &record.steps[0]);
    put_as_is(&fx, &record);
    probed(&fx, &lib);
    let done = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
    assert_eq!(done.view.state, State::Done);
    assert_eq!(*lib.probed.lock().unwrap(), [true]);
}

/// #2688: a payment that moves the rest of its order's cut off move itself
/// gives that move up first: no finish runs it any more. Another order's,
/// and a move for no order, still finish.
#[test]
fn a_stopped_purchases_move_is_never_finished() {
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let ours = |order: &str| PurchaseIntent {
        provider: "piggy".into(),
        order: order.into(),
        duffs: 12_345_678,
    };
    for (made_for, stopped) in [(Some("7"), true), (Some("8"), false), (None, false)] {
        let fx = Fixture::new(0);
        let notes = nine();
        let mut record = tagged(
            &fx,
            &record_of(&notes, all, &[StepNote::Done, StepNote::Planned]),
        );
        record.purchase = made_for.map(|order| ours(order).into());
        let lib = wallet_of(notes);
        spend_notes(&lib, &record.steps[0]);
        put_as_is(&fx, &record);
        assert_eq!(views(&fx, &lib)[0].state, State::Unfinished);
        let wallet = fx.wallet;
        run(&fx, &lib, move |s, _| async move {
            moves::stop_for_purchase(&s, wallet, "piggy", "7").await
        })
        .unwrap();
        let view = &views(&fx, &lib)[0];
        let sent = finish(&fx, &lib, "feed", &fx.grant(10 * DASH)).unwrap();
        if stopped {
            assert_eq!(
                (view.state, view.moved_credits),
                (State::Stopped, record.steps[0].credits)
            );
            assert_eq!(sent.view.state, State::Stopped);
            assert!(lib.spent().is_empty(), "nothing leaves Shielded");
        } else {
            assert_eq!(view.state, State::Unfinished, "{made_for:?}");
            assert_eq!(sent.view.state, State::Done, "{made_for:?}");
        }
    }
}

/// A move's payment is no part of its record, which is written as a version
/// before payments were kept writes it: such an app rewrites the record and
/// leaves the payment, which goes with the record in the end.
#[test]
fn a_moves_purchase_outlives_an_older_app_rewriting_its_record() {
    let fx = Fixture::new(0);
    let notes = nine();
    let mut record = record_of(&notes, 7 * DASH, &[StepNote::Done, StepNote::Planned]);
    let bare = serde_json::to_string(&record).unwrap();
    let purchase = PurchaseIntent {
        provider: "piggy".into(),
        order: "7".into(),
        duffs: 12_345_678,
    };
    record.purchase = Some(purchase.into());
    assert_eq!(serde_json::to_string(&record).unwrap(), bare);
    let mut record = tagged(&fx, &record);
    put_as_is(&fx, &record);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let read = || fx.engine.block_on(read_all(&s, wallet));
    assert_eq!(read(), [record.clone()]);

    record.steps[1].noted = StepNote::Done;
    let rewritten = serde_json::to_string(&record).unwrap();
    (fx.engine).block_on(write_raw(&s, wallet, "feed", &rewritten));
    assert_eq!(read(), [record.clone()]);

    let lib = wallet_of(notes);
    for step in &record.steps {
        spend_notes(&lib, step);
    }
    run(&fx, &lib, move |s, lib| async move {
        prune_now(&s, wallet, &*lib).await
    });
    assert!(read().is_empty());
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let left = (fx.engine)
        .block_on(s.appdb_op(move |db| db.settings_with_prefix(&scope, "shielded-move")))
        .unwrap();
    assert_eq!(left, []);
}

/// A payment that could not be found again by its order is refused, and so
/// is one for a move that never reaches the Dash wallet.
#[test]
fn a_move_is_refused_for_a_purchase_it_could_not_be_found_by() {
    let of = |provider: &str, order: &str, duffs| PurchaseIntent {
        provider: provider.into(),
        order: order.into(),
        duffs,
    };
    let fx = Fixture::new(0);
    sync_is(&fx, crate::SpvState::Running);
    let asked = |to: To, purchase: PurchaseIntent| {
        let purchase = crate::platform::MoveFor::Purchase(purchase);
        let dashpay = fx.s.dashpay(fx.wallet);
        let call = dashpay.shielded_move(to, DASH, "none".into(), false, None, purchase);
        let refused = fx.engine.block_on(call).unwrap_err();
        refused.code() == "invalid_argument"
    };
    assert!(asked(To::Platform, of("piggy", "7", 1)));
    assert!(asked(To::Core, of("", "7", 1)));
    assert!(asked(To::Core, of("piggy", "", 1)));
    assert!(asked(To::Core, of("piggy", "7", 0)));
    assert!(
        !asked(To::Core, of("piggy", "7", 1)),
        "refused for its grant"
    );
}

// MARK: the check between the approval and the signature

/// A move of `credits` to the Dash wallet as the facade runs it, its progress
/// named 7.
fn moving(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    credits: u64,
    grant: &str,
) -> tokio::task::JoinHandle<Result<moves::ShieldedMoveOutcome, ShieldedError>> {
    use super::super::shielded::move_progress;
    let (s, lib, wallet) = (Arc::clone(&fx.s), Arc::clone(lib), fx.wallet);
    let grant = grant.to_owned();
    fx.s.rt.spawn(async move {
        let own = (false, crate::platform::MovePurpose::Own);
        let credits = (credits, None);
        let call = moves::start(&s, wallet, &*lib, (To::Core, None), credits, &grant, own);
        let call = move_progress::limited(&s, call);
        move_progress::report_move(&s, wallet, Some(7), call, move_progress::move_outcome).await
    })
}

fn cancel_check(fx: &Fixture) -> bool {
    fx.s.dashpay(fx.wallet).cancel_move_check(7).unwrap()
}

fn until_it_waits(fx: &Fixture) {
    let s = Arc::clone(&fx.s);
    fx.engine.block_on(async move {
        tokio::time::timeout(Duration::from_secs(30), async {
            while pool::spends_waiting(&s) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the move waits for the pass");
    });
}

/// A pass that does not end holds an approved move in its check. The user's
/// cancel, or the check's own limit, ends the move with nothing signed, its
/// grant unused; the pass's end later sends nothing of it, and the same move
/// goes once nothing holds it.
#[test]
fn a_move_that_ends_in_its_check_signs_nothing() {
    for cancelled in [true, false] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        if !cancelled {
            *fx.s.platform.move_checks.limit.lock().unwrap() = Some(Duration::from_millis(300));
        }
        let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
        let grant = fx.grant(7 * DASH + DASH / 2);
        let s = Arc::clone(&fx.s);
        let pass = fx
            .engine
            .block_on(async { s.platform.shielded_spends.read().await });
        let call = moving(&fx, &lib, all, &grant);
        until_it_waits(&fx);
        if cancelled {
            assert!(cancel_check(&fx));
        }
        let ended = fx
            .engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(30), call).await })
            .expect("the move ended while the pass still ran")
            .unwrap();
        assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
        assert!(!cancel_check(&fx), "no move runs any more");
        drop(pass);
        std::thread::sleep(Duration::from_millis(200));
        assert!(lib.spent().is_empty());
        assert!(records(&fx).is_empty());
        assert!(fx.unused(&grant));
        *fx.s.platform.move_checks.limit.lock().unwrap() = None;
        let got = start(&fx, &lib, To::Core, all, &grant).unwrap();
        assert_eq!(got.view.state, State::Done);
        assert_eq!(lib.spent().len(), 2);
    }
}

/// The app stood still in a move's check, past the check's limit. Whatever is
/// ready first once it runs again, nothing is signed and the grant is unused.
#[test]
fn a_move_whose_app_stood_still_in_its_check_signs_nothing() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let grant = fx.grant(7 * DASH + DASH / 2);
    let s = Arc::clone(&fx.s);
    let pass = fx
        .engine
        .block_on(async { s.platform.shielded_spends.read().await });
    let call = moving(&fx, &lib, all, &grant);
    until_it_waits(&fx);
    let gap = Duration::from_secs(65);
    fx.s.platform.move_checks.stood_still(fx.wallet, 7, gap);
    drop(pass);
    let ended = fx.engine.block_on(call).unwrap();
    assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
    assert!(lib.spent().is_empty());
    assert!(records(&fx).is_empty());
    assert!(fx.unused(&grant));
}

/// The number of a move that runs names no second one: a cancel would end the
/// wrong one of them.
#[test]
fn two_moves_that_run_never_share_a_number() {
    use super::super::shielded::move_progress;
    let fx = Fixture::new(0);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let named = |id| {
        let (s, (listed, runs)) = (Arc::clone(&s), tokio::sync::oneshot::channel());
        let call = s.clone().rt.spawn(async move {
            let stands = async {
                let _ = listed.send(());
                std::future::pending::<Result<(), ShieldedError>>().await
            };
            move_progress::report_move(&s, wallet, Some(id), stands, |()| None).await
        });
        (call, runs)
    };
    let (first, runs) = named(7);
    fx.engine.block_on(runs).unwrap();
    let (second, _) = named(7);
    let refused = fx.engine.block_on(second).unwrap();
    assert_eq!(refused.unwrap_err().code(), "invalid_argument");
    let (other, runs) = named(8);
    fx.engine.block_on(runs).unwrap();
    assert!(cancel_check(&fx), "the first is still the one it names");
    let ended = fx.engine.block_on(first).unwrap();
    assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
    assert!(!other.is_finished());
    let (again, runs) = named(7);
    fx.engine.block_on(runs).unwrap();
    assert!(cancel_check(&fx), "the number is free again");
    let ended = fx.engine.block_on(again).unwrap();
    assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
}

/// A note that arrives after the approval makes the move cheaper, in one
/// transition or in fewer: it takes and brings something else than its review
/// showed, so it is refused although the grant covers it. As reviewed it goes.
#[test]
fn a_move_that_got_cheaper_since_its_review_signs_nothing() {
    let several = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    for (to, credits, arrives) in [
        (To::Core, several, 20 * DASH),
        (To::Core, 2 * DASH + DASH / 4, 20 * DASH),
        (To::Platform, 2 * DASH + DASH / 4, 20 * DASH),
    ] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        let quoted = quote(&fx, &lib, to, credits).unwrap();
        let reviewed = ReviewedMove {
            total_credits: quoted.total_credits,
            expected_duffs: quoted.expected_duffs,
            transitions: quoted.transitions,
        };
        let grant = fx.grant(quoted.total_credits);
        let go = || {
            let (wallet, grant) = (fx.wallet, grant.clone());
            run(&fx, &lib, move |s, lib| async move {
                let own = (false, crate::platform::MovePurpose::Own);
                let credits = (credits, Some(reviewed));
                moves::start(&s, wallet, &*lib, (to, None), credits, &grant, own).await
            })
        };
        let notes = lib.notes_now.lock().unwrap().clone().unwrap();
        let mut more = notes.clone();
        more.push(note(40, arrives));
        *lib.notes_now.lock().unwrap() = Some(more);
        let now = quote(&fx, &lib, to, credits).unwrap();
        assert!(now.total_credits < quoted.total_credits, "{to:?} {credits}");
        assert_eq!(go().unwrap_err().code(), "shielded.coins_changed");
        assert!(lib.spent().is_empty());
        assert!(records(&fx).is_empty());
        assert!(fx.unused(&grant));
        *lib.notes_now.lock().unwrap() = Some(notes);
        assert_eq!(go().unwrap().view.state, State::Done, "{to:?} {credits}");
    }
}

/// Once the grant is spent a cancel says so and stops nothing: the move goes
/// on to its end.
#[test]
fn a_cancel_after_the_check_stops_nothing() {
    let fx = Fixture::new(0);
    let lib = wallet_of(nine());
    let all = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let grant = fx.grant(7 * DASH + DASH / 2);
    let said = Arc::new(Mutex::new(Vec::new()));
    let (dashpay, answers) = (fx.s.dashpay(fx.wallet), Arc::clone(&said));
    *lib.after_spend.lock().unwrap() = Some(Box::new(move |_, _: &FakeShielded| {
        let answer = dashpay.cancel_move_check(7).unwrap();
        answers.lock().unwrap().push(answer);
    }));
    let call = moving(&fx, &lib, all, &grant);
    let got = fx.engine.block_on(call).unwrap().unwrap();
    assert_eq!(got.view.state, State::Done);
    assert_eq!(lib.spent().len(), 2);
    assert_eq!(*said.lock().unwrap(), [false, false]);
}

/// The balance fell after the approval, as when another device spent: the move
/// is refused on the notes there are now, whether it was one transition or
/// several, with nothing signed and the grant unused.
#[test]
fn a_balance_that_fell_after_the_approval_signs_nothing() {
    let several = 7 * DASH + DASH / 2 - wfee(6) - wfee(3);
    let one = 5 * DASH;
    for credits in [several, one] {
        let fx = Fixture::new(0);
        let lib = wallet_of(nine());
        let quoted = quote(&fx, &lib, To::Core, credits).unwrap();
        let grant = fx.grant(quoted.total_credits);
        *lib.notes_now.lock().unwrap() = Some(vec![note(10, DASH), note(11, DASH)]);
        let refused = fx
            .engine
            .block_on(moving(&fx, &lib, credits, &grant))
            .unwrap()
            .unwrap_err();
        assert_eq!(refused.code(), "shielded.insufficient_funds");
        assert!(lib.spent().is_empty());
        assert!(records(&fx).is_empty());
        assert!(fx.unused(&grant));
    }
}

/// What ends a cancelled move for good is asked where every flow's grant is
/// spent: a call that goes on in its own task after the cancel gets no lease,
/// whichever balance it moves, and its grant stays unused.
#[test]
fn a_cancelled_move_gets_no_lease_from_any_flow() {
    use super::super::shielded::move_progress;
    for flow in [
        FlowKind::ShieldedSpend,
        FlowKind::Shield,
        FlowKind::PlatformAddressFund,
        FlowKind::PlatformAddressMove,
    ] {
        let fx = Fixture::new(0);
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        let grant = fx.grant(DASH);
        let (go, gone) = tokio::sync::oneshot::channel::<()>();
        let (said, lease) = tokio::sync::oneshot::channel();
        let asks = grant.clone();
        let call = fx.s.rt.spawn(async move {
            let task = async {
                let on = Arc::clone(&s);
                let goes_on = move_progress::inherit(async move {
                    let _ = gone.await;
                    let _ = said.send(on.begin_lease(wallet, flow, &[asks]).await.map(drop));
                });
                s.rt.spawn(goes_on).await.unwrap();
                Ok::<(), ShieldedError>(())
            };
            move_progress::report_move(&s, wallet, Some(7), task, |()| None).await
        });
        fx.engine.block_on(async {
            while !fx.s.dashpay(wallet).cancel_move_check(7).unwrap() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let ended = fx.engine.block_on(call).unwrap();
        assert_eq!(ended.unwrap_err().code(), "platform.cancelled");
        go.send(()).unwrap();
        let lease = fx.engine.block_on(lease).unwrap();
        assert!(
            matches!(lease, Err(crate::platform::lease::LeaseError::Locked)),
            "{flow:?}"
        );
        assert!(fx.unused(&grant), "{flow:?}");
    }
}

/// Nor may it go on under a lease that another step of its flow began.
#[test]
fn a_cancelled_move_gets_no_lease_begun_before() {
    use super::super::shielded::move_progress;
    let fx = Fixture::new(0);
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    let grants = [fx.grant(DASH)];
    let begun = s.begin_lease(wallet, FlowKind::PlatformAddressMove, &grants);
    let begun = fx.engine.block_on(begun).unwrap();
    let id = begun.id_string();
    assert!(matches!(s.lease_for(&wallet, &id), Some(Ok(_))));
    let call = async {
        assert!(s.dashpay(wallet).cancel_move_check(7).unwrap());
        Ok::<_, ShieldedError>(())
    };
    let asked = async {
        call.await?;
        let lease = s.lease_for(&wallet, &id);
        assert!(matches!(
            lease,
            Some(Err(crate::platform::lease::LeaseError::Locked))
        ));
        Ok(())
    };
    let ended = move_progress::report_move(&s, wallet, Some(7), asked, |()| None);
    fx.engine.block_on(ended).unwrap();
}

/// The time this device takes for a proof is not the check's: a move that
/// proves for longer than the limit goes on, and one that waits as long for an
/// answer does not.
#[test]
fn a_proof_takes_none_of_the_checks_time() {
    use super::super::shielded::move_progress;
    let fx = Fixture::new(0);
    let (s, wallet) = (&fx.s, fx.wallet);
    *s.platform.move_checks.limit.lock().unwrap() = Some(Duration::from_secs(6));
    for proves in [true, false] {
        let call = async {
            let long = tokio::time::sleep(Duration::from_secs(7));
            match proves {
                true => move_progress::proving(long).await,
                false => long.await,
            }
            Ok::<_, ShieldedError>(move_progress::passes_check()())
        };
        let call = move_progress::limited(s, call);
        let ended =
            (fx.engine).block_on(move_progress::report_move(s, wallet, Some(7), call, |_| {
                None
            }));
        match proves {
            true => assert!(ended.unwrap(), "the check still runs"),
            false => assert_eq!(ended.unwrap_err().code(), "platform.cancelled"),
        }
    }
}

/// A Cancel in the very moment the approval is spent: one of the two wins.
/// Either the move gets its lease and the cancel says that it came too late,
/// or the cancel holds, nothing is signed and the approval stays unused. Each
/// order is forced once; then the two meet as they come.
#[test]
fn a_cancel_as_the_approval_is_spent_has_one_winner() {
    use super::super::shielded::move_progress;
    use tokio::sync::oneshot::channel;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum First {
        Cancel,
        Lease,
        Either(u64),
    }
    let fx = Fixture::new(0);
    let orders = [First::Cancel, First::Lease];
    for first in orders.into_iter().chain((0..60).map(First::Either)) {
        let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
        let grant = fx.grant(DASH);
        let (ready, at_the_line) = channel::<()>();
        let (go, gone) = channel::<()>();
        let asks = grant.clone();
        let call = fx.s.rt.spawn(async move {
            let on = Arc::clone(&s);
            let lease = async move {
                let asks = [asks];
                let lease = on.begin_lease(wallet, FlowKind::ShieldedSpend, &asks);
                lease.await.map(|lease| lease.end()).is_ok()
            };
            let task = async move {
                let went = match first {
                    First::Lease => {
                        let went = lease.await;
                        let _ = ready.send(());
                        let _ = gone.await;
                        went
                    }
                    First::Cancel => {
                        let _ = ready.send(());
                        let _ = gone.await;
                        lease.await
                    }
                    First::Either(round) => {
                        let _ = ready.send(());
                        tokio::time::sleep(Duration::from_micros(round * 7 % 200)).await;
                        lease.await
                    }
                };
                Ok::<_, ShieldedError>(went)
            };
            move_progress::report_move(&s, wallet, Some(7), task, |_| None).await
        });
        let cancelled = fx.engine.block_on(async {
            at_the_line.await.unwrap();
            if let First::Either(round) = first {
                tokio::time::sleep(Duration::from_micros(round * 13 % 200)).await;
            }
            let cancelled = fx.s.dashpay(wallet).cancel_move_check(7).unwrap();
            let _ = go.send(());
            cancelled
        });
        let went = matches!(fx.engine.block_on(call).unwrap(), Ok(true));
        assert_ne!(cancelled, went, "{first:?}");
        assert_eq!(fx.unused(&grant), cancelled, "{first:?}");
        match first {
            First::Cancel => assert!(cancelled),
            First::Lease => assert!(went),
            First::Either(_) => {}
        }
    }
}
