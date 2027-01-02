//! What Activity lists for an address a move drew from: what arrived there,
//! the move's fall added back once ([`Fall`]), never more than arrived.

use super::*;

#[path = "platform_fall_sequence_tests.rs"]
mod sequence;

/// One kind of move of 1 DASH, or of all, from the one funded address.
struct Kind {
    name: &'static str,
    /// Makes it, its transition doing `act`.
    make: fn(&World, Act),
    /// Its output pays the fee: the inputs fall by their amounts alone.
    output_pays: bool,
    /// It lands by itself: no call of this session reads it done.
    late: bool,
}

const fn kind(name: &'static str, make: fn(&World, Act)) -> Kind {
    Kind {
        name,
        make,
        output_pays: false,
        late: false,
    }
}

const KINDS: [Kind; 14] = [
    kind("to Dash wallet", |w, act| {
        w.net.then(act);
        w.move_to(one(), &w.to, &w.f.grant(20 * DASH)).unwrap();
    }),
    kind("to Dash wallet, all", |w, act| {
        w.net.then(act);
        w.move_all(&w.f.grant(20 * DASH)).unwrap();
    }),
    kind("to an address", |w, act| {
        w.net.then(act);
        w.send(one(), &w.theirs(9).1, &w.f.grant(20 * DASH))
            .unwrap();
    }),
    Kind {
        output_pays: true,
        ..kind("to an address, all", |w, act| {
            w.net.then(act);
            w.send(WithdrawAmount::All, &w.theirs(9).1, &w.f.grant(20 * DASH))
                .unwrap();
        })
    },
    Kind {
        late: true,
        ..kind("to a contact", |w, act| {
            let held = w.held_move(one());
            cancel_exit::as_payout(w, &held.id);
            lands_as(w, act);
        })
    },
    kind("top-up", |w, act| {
        w.net.then(act);
        w.top_up(one()).unwrap();
    }),
    kind("to Shielded", |w, act| {
        w.net.fee.store(shield::pool_fee() / 2, Ordering::SeqCst);
        w.net.then(act);
        w.shield_now(one()).unwrap();
    }),
    kind("registration", |w, act| {
        let mut row = w.row(1);
        row.funding = DASH;
        w.net.then(act);
        w.pass(&mut row, true).unwrap();
    }),
    Kind {
        output_pays: true,
        ..kind("cancel", |w, act| {
            let held = w.held_move(one());
            w.net.then(act);
            w.cancel_held(&held.id).unwrap();
        })
    },
    kind("exit of a held move", |w, act| {
        w.held_send(one(), &w.theirs(9).1);
        w.net.then(act);
        w.exit_held().unwrap();
    }),
    Kind {
        late: true,
        ..kind("failed, then landed", |w, act| {
            w.held_move(one());
            lands_as(w, act);
        })
    },
    kind("identical retry", |w, act| {
        let to = w.theirs(9).1;
        let held = w.held_send(one(), &to);
        let quote = w.retry_quote(one(), &to, Some(&held.id)).unwrap();
        w.net.then(act);
        w.confirm(&quote.operation, &w.f.grant(20 * DASH)).unwrap();
    }),
    Kind {
        late: true,
        ..kind("outcome not stored", |w, act| {
            w.fail_next_outcome_write();
            w.net.then(act);
            w.move_to(one(), &w.to, &w.f.grant(20 * DASH)).unwrap();
        })
    },
    Kind {
        late: true,
        ..kind("app closed", |w, act| {
            if let Act::FeeSourceFundedThenExecutes(credits) = act {
                w.net.fund(w.address(0), credits);
            }
            w.net.then(Act::StopsAfterBroadcast);
            let out = w.move_to(one(), &w.to, &w.f.grant(20 * DASH));
            assert!(out.is_err());
        })
    },
];

/// The first transition sent executes late, as it was recorded, after a
/// deposit if `act` says so.
fn lands_as(w: &World, act: Act) {
    if let Act::FeeSourceFundedThenExecutes(credits) = act {
        w.net.fund(w.address(0), credits);
    }
    assert!(w.net.execute_sent(0));
}

/// What the address received and what it lost beside the move, in credits.
fn rows_of(w: &World, a: PlatformAddress) -> (u64, u64) {
    let (rows, a) = (w.activity(), bech32m(&a, Network::Regtest));
    let sum = |kind| {
        (rows.iter())
            .filter(|r| r.kind == kind && r.address.as_deref() == Some(a.as_str()))
            .map(|r| r.credits)
            .sum()
    };
    (
        sum(PlatformActivityKind::Incoming),
        sum(PlatformActivityKind::Outgoing),
    )
}

/// An address listed with 10 DASH, which Platform then shows at a later block.
fn listed_with_ten() -> (World, PlatformAddress) {
    with_ten(World::generated())
}

fn with_ten(w: World) -> (World, PlatformAddress) {
    let a = w.address(0);
    w.activity();
    w.net.fund(a, 10 * DASH);
    assert_eq!(w.received(), [10 * DASH]);
    w.net.tick();
    (w, a)
}

/// `arrives` comes to the address of each kind of move, before it executes or
/// before the next read after it, its call answered or not: what is listed is
/// that, or less where no balance shows what the move took (the call reads the
/// balances itself, unless what arrives comes meanwhile or it ends before): by
/// the fee if the call was answered, else by all it may have taken; once, and
/// nothing is listed as lost.
fn every_kind_lists(arrives: fn(&World) -> u64, closed: bool) {
    let cases: Vec<(usize, bool, bool)> = (0..KINDS.len())
        .flat_map(|k| [(true, false), (false, false), (true, true)].map(|(a, d)| (k, a, d)))
        .filter(|(k, _, during)| !(*during && KINDS[*k].output_pays))
        .collect();
    let mut wrong = Vec::new();
    for some in cases.chunks(6) {
        std::thread::scope(|s| {
            let runs: Vec<_> = (some.iter())
                .map(|case| (case, s.spawn(|| a_kind_lists(*case, arrives, closed))))
                .collect();
            for ((k, answered, during), run) in runs {
                if run.join().is_err() {
                    let kind = KINDS[*k].name;
                    wrong.push(format!("{kind}, answered: {answered}, during: {during}"));
                }
            }
        });
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn a_kind_lists(
    (k, answered, during): (usize, bool, bool),
    arrives: fn(&World) -> u64,
    closed: bool,
) {
    let kind = &KINDS[k];
    let case = format!("{}, answered: {answered}, during: {during}", kind.name);
    // The fixture's wallet has the identity a top-up pays into.
    let (mut w, a) = with_ten(World::new());
    if kind.name == "to Shielded" {
        w.net.fee.store(shield::pool_fee() / 2, Ordering::SeqCst);
    }
    let (x, fee) = (arrives(&w), w.net.fee());
    (kind.make)(
        &w,
        match (during, answered) {
            (true, _) => Act::FeeSourceFundedThenExecutes(x),
            (false, true) => Act::Executes,
            (false, false) => Act::ExecutesUnanswered,
        },
    );
    if !during {
        w.net.fund(a, x);
    }
    w.net.tick();
    // Before the app closes, `x` comes ahead of the move, which reads it.
    let read = if during {
        kind.name == "app closed"
    } else {
        !kind.late
    };
    let listed = if kind.output_pays || read {
        x
    } else if kind.late {
        x.saturating_sub(DASH + fee)
    } else {
        x.saturating_sub(fee)
    };
    for read in 0..3 {
        assert_eq!(rows_of(&w, a), (10 * DASH + listed, 0), "{case}, {read}");
        if closed && read == 1 {
            w.reopen();
            w.net.tick();
        }
    }
    w.net.fund(a, DASH);
    let later = (11 * DASH + listed, 0);
    assert_eq!(rows_of(&w, a), later, "{case}, later");
}

#[test]
fn a_move_of_each_kind_with_nothing_arriving_lists_nothing() {
    every_kind_lists(|_| 0, false);
}

#[test]
fn what_arrives_beside_a_move_of_each_kind_is_listed() {
    every_kind_lists(|_| 3 * DASH, true);
}

/// As little as the fee is open by: listed where the fee is proved, else taken
/// for the fee.
#[test]
fn as_little_as_the_fee_beside_a_move_of_each_kind_is_never_listed_as_more() {
    every_kind_lists(|w| w.net.fee() / 2, false);
}

impl World {
    /// The one move's record as `change` leaves it.
    fn with_record(&self, change: impl FnOnce(&mut MoveRecord)) {
        let mut moved = self.moves().remove(0);
        change(&mut moved);
        self.store(&[moved]);
    }

    /// The fund was recorded a day earlier.
    fn funds_a_day_older(&self) {
        let (s, id) = (Arc::clone(&self.f.s), self.f.wallet);
        let older = async move {
            let store = Store::of(&s, id)?;
            let mut fund = store.funds().await?.remove(0);
            fund.at -= FUND_WAIT_SECS;
            store.commit(vec![fund_write(&fund)?]).await
        };
        self.f.engine.block_on(older).unwrap();
    }

    /// The balances of the next read did not verify, which is accepted.
    fn next_read_is_unverified(&self) {
        (self.f.s.trust).set_mode(crate::platform::trust::TrustMode::Degraded);
        let provenance = self.f.s.live().unwrap().provenance;
        provenance.fallback_in_use().unwrap();
        self.net.unverify_next_read();
    }
}

/// An earlier version kept the fall of a move it had settled and read when more
/// had arrived than the move took, whichever version wrote the move. It isn't
/// read again: nothing is listed for it.
#[test]
fn a_move_an_earlier_version_settled_is_not_added_back() {
    for rule in [0, HOLD_RULE] {
        let (mut w, a) = listed_with_ten();
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        w.with_record(|m| m.rule = rule);
        w.net.fund(a, 5 * DASH);
        w.net.tick();
        let listed = 14 * DASH - w.net.fee();
        assert_eq!(rows_of(&w, a), (listed, 0), "{rule}: as it listed it");
        assert!(w.moves()[0].inputs[0].unseen > 0, "{rule}: as it left it");
        for _ in 0..2 {
            w.reopen();
            w.net.tick();
            assert_eq!(rows_of(&w, a), (listed, 0), "{rule}");
        }
        w.net.fund(a, DASH);
        assert_eq!(rows_of(&w, a), (listed + DASH, 0), "{rule}, later");
    }
}

/// A move still open when the version changes is settled by this one, and read
/// as one of its own (answered: its fee alone is open), unless its record lacks
/// the balance before: then what arrived is listed less all the move took, as
/// before.
#[test]
fn a_move_open_at_an_update_is_read_by_this_version() {
    for (rule, balance_on_record) in [(HOLD_RULE, true), (0, true), (0, false)] {
        let (mut w, a) = listed_with_ten();
        w.net.then(Act::StopsAfterBroadcast);
        let out = w.move_to(one(), &w.to, &w.f.grant(2 * DASH));
        assert!(out.is_err());
        w.with_record(|m| {
            m.rule = rule;
            m.answered = true;
            if !balance_on_record {
                m.inputs[0].before = 0;
            }
        });
        w.unmark();
        w.reopen();
        w.net.fund(a, 3 * DASH);
        w.net.tick();
        let took = if balance_on_record { 0 } else { DASH };
        let listed = 13 * DASH - took - w.net.fee();
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (listed, 0), "{rule}, {balance_on_record}");
            w.net.tick();
        }
        let now = if balance_on_record { FALL_RULE } else { rule };
        assert_eq!(w.moves()[0].rule, now, "{rule}, {balance_on_record}");
    }
}

impl World {
    /// The stored baseline's JSON, as `change` leaves it.
    fn with_baseline(&self, change: impl FnOnce(&mut serde_json::Value)) -> serde_json::Value {
        let store = self.net.store.lock().unwrap();
        let (db, scope) = store.as_ref().unwrap();
        let text = db.setting(scope, BASELINE_KEY).unwrap().unwrap();
        let mut stored = serde_json::from_str(&text).unwrap();
        change(&mut stored);
        db.set_setting_durable(scope, BASELINE_KEY, Some(&stored.to_string()))
            .unwrap();
        stored
    }

    /// What the last read found at `a`.
    fn read_balance(&self, a: PlatformAddress) -> u64 {
        let baseline = self.with_baseline(|_| {});
        baseline["balances"][bech32m(&a, Network::Regtest)]
            .as_u64()
            .unwrap()
    }

    fn unmark(&self) {
        self.with_baseline(|b| {
            b.as_object_mut().unwrap().remove("falls_read").unwrap();
        });
    }

    /// 1.0.3 reads: it knows neither the mark of a settled move, which it keeps,
    /// nor the baseline's, which it drops, and keeps the fall of a move unless
    /// it sees the address fall.
    fn read_by_an_earlier_version(&self) {
        let marks = |rule: u8| {
            let mut moves = self.moves();
            moves.iter_mut().for_each(|m| m.rule = rule);
            self.store(&moves);
        };
        marks(HOLD_RULE);
        self.activity();
        marks(FALL_RULE);
        self.unmark();
    }

    /// The next read finds something to store and can't.
    fn read_fails_to_store(&self) {
        let db = self.f.s.data_dir().join(dw_appdb::APP_DB_FILE);
        let db = rusqlite::Connection::open(db).unwrap();
        db.execute_batch(
            "CREATE TRIGGER refused BEFORE INSERT ON settings_kv
             WHEN NEW.key LIKE 'platform_address/move/%'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
        let read = self.call(|net, s, wl, id| async move { activity(&*net, &s, &wl, id).await });
        assert!(read.is_err(), "{read:?}");
        db.execute_batch("DROP TRIGGER refused;").unwrap();
    }

    /// Another wallet of the same session.
    fn turn_to(&mut self, wallet: WalletId) {
        self.f.wallet = wallet;
        (self.pool, self.to) = self.own_addresses();
        self.net.store.lock().unwrap().as_mut().unwrap().1 =
            dw_appdb::local_scope(&wallet.to_string());
    }
}

/// Settled by this version, then read by an earlier one when more had arrived
/// than the move took, at a later block or the same: back on this version
/// nothing is listed for the move.
#[test]
fn a_move_settled_here_and_read_by_an_earlier_version_is_not_added_back() {
    for same_block in [false, true] {
        let (mut w, a) = listed_with_ten();
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        w.net.fund(a, 5 * DASH);
        if !same_block {
            w.net.tick();
        }
        w.read_by_an_earlier_version();
        let moved = &w.moves()[0];
        assert!(moved.rule == FALL_RULE && moved.unread(), "{moved:?}");
        let listed = 14 * DASH - w.net.fee();
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (listed, 0), "same block: {same_block}");
            w.reopen();
            w.net.tick();
        }
        w.net.fund(a, DASH);
        assert_eq!(rows_of(&w, a), (listed + DASH, 0));
        // The next move is this version's again.
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        w.net.fund(a, 5 * DASH);
        w.net.tick();
        assert_eq!(rows_of(&w, a), (listed + 6 * DASH, 0), "the next move");
    }
}

/// A move the earlier version settled and read keeps its fall, too much having
/// arrived. Then the address is emptied: that fall is not received, now or with
/// what arrives next.
#[test]
fn a_fall_an_earlier_version_left_is_gone_once_the_address_is_emptied() {
    let (mut w, a) = listed_with_ten();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.with_record(|m| m.rule = HOLD_RULE);
    w.net.fund(a, 5 * DASH);
    w.net.tick();
    let listed = 14 * DASH - w.net.fee();
    assert_eq!(rows_of(&w, a), (listed, 0));
    assert!(w.moves()[0].unread(), "as it left it");
    w.unmark();
    let all = WithdrawAmount::All;
    w.send(all, &w.theirs(9).1, &w.f.grant(20 * DASH)).unwrap();
    assert_eq!(w.net.credits(a), 0);
    for _ in 0..2 {
        w.net.tick();
        assert_eq!(rows_of(&w, a), (listed, 0), "emptied");
        w.reopen();
    }
    w.net.fund(a, 3 * DASH);
    assert_eq!(rows_of(&w, a), (listed + 3 * DASH, 0), "later");
}

/// Of two wallets the earlier version read one: the other's move is read as
/// this version's.
#[test]
fn what_an_earlier_version_read_of_one_wallet_changes_no_other() {
    let f = Fixture::new(0);
    let first = f.wallet;
    let mut w = World::beside(f);
    let second = w.f.wallet;
    for wallet in [first, second] {
        w.turn_to(wallet);
        let a = w.address(0);
        w.activity();
        w.net.fund(a, 10 * DASH);
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
        w.net.tick();
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        w.net.fund(a, 5 * DASH);
        w.net.tick();
    }
    w.turn_to(first);
    w.read_by_an_earlier_version();
    for _ in 0..2 {
        for (wallet, listed) in [(first, 14 * DASH - w.net.fee()), (second, 15 * DASH)] {
            w.turn_to(wallet);
            assert_eq!(rows_of(&w, w.address(0)), (listed, 0));
        }
        w.net.tick();
    }
}

/// The first read after an earlier version's sets its moves back, lists what it
/// finds and marks the baseline in one write: when that fails all is as before,
/// and the next read does it again. The mark comes also when nothing changed.
#[test]
fn the_first_read_after_an_earlier_version_is_one_write() {
    let (w, a) = listed_with_ten();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.unmark();
    w.net.fund(a, 5 * DASH);
    w.net.tick();
    let stored = |w: &World| (w.with_baseline(|_| {}), w.moves());
    let before = stored(&w);
    w.read_fails_to_store();
    assert_eq!(stored(&w), before);
    let listed = 14 * DASH - w.net.fee();
    assert_eq!(rows_of(&w, a), (listed, 0));
    let (baseline, moves) = stored(&w);
    assert_eq!(baseline["falls_read"], true);
    assert_eq!(moves[0].rule, HOLD_RULE);

    w.unmark();
    assert_eq!(rows_of(&w, a), (listed, 0), "the same block");
    assert_eq!(stored(&w), (baseline, moves));
}

/// No baseline at all: no version has compared anything, so a move settled
/// before the first read stays this version's.
#[test]
fn a_move_settled_before_the_first_read_is_this_versions() {
    let w = World::new();
    let a = w.address(0);
    let hold = w.held_for_a_fund(a);
    w.net.fund(a, 10 * DASH);
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    let baseline = w.call(|_, s, _, id| async move { Ok(Store::of(&s, id)?.baseline().await?) });
    assert_eq!(baseline.unwrap(), None);
    drop(hold);
    w.net.fund(a, 3 * DASH);
    w.net.tick();
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (0, 0), "a restored wallet's first read");
        let moved = &w.moves()[0];
        assert!(moved.rule == FALL_RULE && !moved.unread(), "{moved:?}");
        w.net.tick();
    }
    w.net.fund(a, DASH);
    assert_eq!(rows_of(&w, a), (DASH, 0));
}

/// The balances as an earlier version stored them, in either form, are read
/// without the mark; without it none is stored.
#[test]
fn a_baseline_without_the_mark_is_an_earlier_versions() {
    let text = r#"{"height":7,"balances":{"a":5}}"#;
    let read: Baseline = serde_json::from_str(text).unwrap();
    assert!(!read.falls_read);
    assert_eq!(serde_json::to_string(&read).unwrap(), text);
    let (w, _) = listed_with_ten();
    let store = w.net.store.lock().unwrap().clone().unwrap();
    let (db, scope) = store;
    db.set_setting_durable(&scope, BASELINE_KEY, None).unwrap();
    db.set_setting_durable(&scope, LEGACY_SNAPSHOT_KEY, Some(r#"{"a":5}"#))
        .unwrap();
    let read = w.call(|_, s, _, id| async move { Ok(Store::of(&s, id)?.baseline().await?) });
    assert!(!read.unwrap().unwrap().falls_read);
}

/// What an earlier version needs of a record: 1.0.3's fields without a default.
#[derive(Deserialize)]
struct EarlierRecord {
    id: String,
    inputs: Vec<MoveInput>,
    credits: u64,
    fee_credits: u64,
    expected_duffs: u64,
    to: String,
    at: u64,
    state: PlatformActivityState,
    #[serde(default)]
    rule: u8,
}

#[test]
fn an_earlier_version_reads_a_record_settled_here() {
    let (w, _) = listed_with_ten();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    let moved = w.moves().remove(0);
    let read: EarlierRecord = serde_json::from_value(w.stored(&moved.id)).unwrap();
    assert_eq!(read.rule, FALL_RULE);
    assert_eq!(
        (read.id, read.inputs, read.to, read.state),
        (moved.id, moved.inputs, moved.to, moved.state)
    );
    assert_eq!(
        (read.credits, read.fee_credits, read.expected_duffs, read.at),
        (
            moved.credits,
            moved.fee_credits,
            moved.expected_duffs,
            moved.at
        )
    );
}

/// A read whose write fails lists nothing and spends nothing.
#[test]
fn what_arrives_beside_a_move_is_listed_once_after_a_failed_write() {
    let (w, a) = listed_with_ten();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.net.fund(a, 3 * DASH);
    w.net.tick();
    w.read_fails_to_store();
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (13 * DASH, 0));
        w.net.tick();
    }
}

/// What was listed after a move was planned that lands later is not lost with
/// it: no row says so, whether an "Add from Dash wallet" is read with it or not,
/// and what comes later is listed.
#[test]
fn what_is_listed_before_a_move_lands_late_is_not_lost() {
    for name in ["to a contact", "failed, then landed", "registration"] {
        for added in [0, 2 * DASH] {
            let (mut w, a) = with_ten(World::new());
            let five = WithdrawAmount::Credits { credits: 5 * DASH };
            if name == "registration" {
                let mut row = w.row(1);
                row.funding = 5 * DASH;
                w.net.then(Act::Lost);
                assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
                w.net.tick();
                w.activity();
            } else {
                let held = w.held_move(five);
                if name == "to a contact" {
                    cancel_exit::as_payout(&w, &held.id);
                }
            }
            w.net.fund(a, 3 * DASH);
            let case = format!("{name}, added: {added}");
            assert_eq!(rows_of(&w, a), (13 * DASH, 0), "{case}");
            if added > 0 {
                let hold = w.fund_of(1, a, added);
                w.net.fund(a, added);
                w.fund_adds(1, a, added, added);
                drop(hold);
            }
            w.net.tick();
            assert!(w.net.execute_sent(0), "{case}");
            for _ in 0..2 {
                w.net.tick();
                assert_eq!(rows_of(&w, a), (13 * DASH, 0), "{case}, landed");
                // Restarted, it would wait for a read sure to show what was added.
                if added == 0 {
                    w.reopen();
                }
            }
            w.net.fund(a, DASH);
            assert_eq!(rows_of(&w, a), (14 * DASH, 0), "{case}, later");
        }
    }
}

/// Another device took the nonce of a move whose answer never came, for less
/// than the move: of what came beside the move only what the balance rose by is
/// listed, on its own address alone: the balance has it all, and all that comes
/// later is listed.
#[test]
fn a_move_whose_nonce_another_device_took_adds_nothing_back() {
    for held in [false, true] {
        let (mut w, a) = listed_with_ten();
        let b = w.address(1);
        if held {
            w.held_send(
                WithdrawAmount::Credits { credits: 5 * DASH },
                &w.theirs(9).1,
            );
        } else {
            w.net.then(Act::StopsAfterSigning);
            let amount = WithdrawAmount::Credits { credits: 5 * DASH };
            let out = w.move_to(amount, &w.to, &w.f.grant(20 * DASH));
            assert!(out.is_err());
            w.reopen();
        }
        {
            let mut state = w.net.state.lock().unwrap();
            let there = state.get_mut(&a).unwrap();
            *there = (there.0 + 1, there.1 - DASH / 2);
        }
        w.net.fund(a, DASH);
        w.net.fund(b, 3 * DASH);
        for _ in 0..2 {
            w.net.tick();
            assert_eq!(rows_of(&w, a), (10 * DASH + DASH / 2, 0), "{held}");
            assert_eq!(rows_of(&w, b), (3 * DASH, 0), "{held}");
            assert_eq!(w.read_balance(a), 10 * DASH + DASH / 2, "{held}");
        }
        w.net.fund(a, DASH);
        let later = (11 * DASH + DASH / 2, 0);
        assert_eq!(rows_of(&w, a), later, "{held}, later");
    }
}

/// A fund lands before a payment to a contact is planned, which balances that did
/// not verify settle: its fee is not known, and the fund is not received.
#[test]
fn a_fund_a_payout_of_unknown_fee_was_planned_on_is_not_received() {
    for adds in [DASH / 1_000, DASH / 200, DASH] {
        let (w, a) = listed_with_ten();
        let hold = w.fund_of(1, a, adds);
        w.net.fund(a, adds);
        w.net.tick();
        let held = w.held_move(one());
        cancel_exit::as_payout(&w, &held.id);
        w.with_record(|m| m.answered = true);
        w.fund_adds(1, a, adds, adds);
        drop(hold);
        w.next_read_is_unverified();
        lands_as(&w, Act::Executes);
        for read in 0..4 {
            w.net.tick();
            assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{adds}, {read}");
        }
        let paid = w.record(&held.id);
        assert_eq!(paid.state, PlatformActivityState::Done);
        assert_eq!(paid.fee_taken, None);
        w.net.fund(a, DASH);
        assert_eq!(rows_of(&w, a), (11 * DASH, 0), "{adds}, later");
    }
}

/// The fee of such a payment may be above what its plan kept: what the address
/// fell by is the payment's, and nothing is listed as lost.
#[test]
fn a_payouts_unknown_fee_above_the_planned_one_is_its_own() {
    let (w, a) = listed_with_ten();
    w.net.set_fee(10 * w.net.fee());
    let held = w.held_move(one());
    cancel_exit::as_payout(&w, &held.id);
    w.with_record(|m| m.answered = true);
    w.next_read_is_unverified();
    lands_as(&w, Act::Executes);
    for _ in 0..3 {
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    }
    assert_eq!(w.record(&held.id).fee_taken, None);
}

/// A read that lacks an address says nothing of a fund there, however late it is.
#[test]
fn a_fund_at_an_address_the_reads_lack_stays_to_be_read() {
    let w = World::generated();
    let store = Store::of(&w.f.s, w.f.wallet).unwrap();
    let mut funds = [FundRecord::pending(
        numbered_lock(1, DASH),
        "a".into(),
        DASH - 1,
    )];
    funds[0].complete(DASH - 1, false);
    for height in 10..14 {
        w.f.engine
            .block_on(observe(
                &store,
                (&mut [], &mut funds, &mut []),
                BTreeSet::new(),
                (
                    &seen(height, &[("b", Some(1))]),
                    &Exits::new(),
                    &Documents::new(),
                ),
                false,
            ))
            .unwrap();
        assert_eq!(funds[0].unseen, DASH - 1, "{height}");
        for fund in store.applied.lock().unwrap().values_mut() {
            fund.first = fund.first.map(|(h, at)| (h, at - PROOF_WAIT_SECS));
        }
    }
}

/// A payment a fee smaller than a fund comes during a move planned on that fund:
/// it is listed for itself, less the fee, not as the fund.
#[test]
fn a_payment_about_a_funds_size_is_not_listed_as_the_fund() {
    let (w, a) = listed_with_ten();
    let (adds, fee) = (DASH / 2, w.net.fee());
    let hold = w.fund_of(1, a, adds);
    w.net.fund(a, adds);
    w.net.tick();
    w.net.then(Act::FeeSourceFundedThenExecutes(adds - fee));
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.fund_adds(1, a, adds, adds);
    drop(hold);
    for _ in 0..3 {
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH + adds - 2 * fee, 0));
    }
}

/// Most of a fund's rise was read while it was open, and it is completed with its
/// estimate: what comes after a restart is listed at once.
#[test]
fn a_fund_read_while_open_holds_no_later_payment_back() {
    let (mut w, a) = listed_with_ten();
    let (lock, off) = (2 * DASH, DASH / 200);
    drop(w.fund_of_estimate(1, a, lock, lock - off));
    w.net.fund(a, lock - off - off / 2);
    w.net.tick();
    assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    w.fund_ends(1, a, lock, (lock - off, true));
    w.reopen();
    w.net.tick();
    w.net.fund(a, 3 * DASH);
    let (received, gone) = rows_of(&w, a);
    let all = 13 * DASH;
    assert!(
        (all - 2 * off..=all).contains(&received) && gone == 0,
        "{received}"
    );
}

/// A fund resumed a day after it was recorded: a node behind it is waited for, as
/// what it shows is no part of the fund.
#[test]
fn a_fund_of_a_day_ago_waits_for_a_proof_that_shows_it() {
    let (mut w, a) = listed_with_ten();
    let hold = w.fund_of(1, a, 5 * DASH);
    w.funds_a_day_older();
    w.net.fund(a, DASH / 10);
    let behind = w.platform();
    w.net.tick();
    w.net.fund(a, 5 * DASH);
    w.fund_adds(1, a, 5 * DASH, 5 * DASH);
    let now = w.platform();
    drop(hold);
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
    w.answered_at(now.0, &now.1);
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (10 * DASH + DASH / 10, 0));
        w.net.tick();
    }
}

/// The wait for a fund as small as its fee, which each restart begins again, is
/// over a day after the fund.
#[test]
fn a_fund_as_small_as_its_fee_is_waited_for_a_day_at_most() {
    let (mut w, a) = listed_with_ten();
    let (lock, adds) = (DASH / 100, DASH / 200);
    drop(w.fund_of_estimate(1, a, lock, adds));
    w.net.fund(a, adds);
    w.fund_ends(1, a, lock, (adds, true));
    w.net.fund(a, DASH);
    for _ in 0..3 {
        w.reopen();
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    }
    w.funds_a_day_older();
    w.reopen();
    w.net.tick();
    let (received, gone) = rows_of(&w, a);
    assert!(
        (11 * DASH - 2 * adds..=11 * DASH).contains(&received) && gone == 0,
        "{received}"
    );
}

/// A move lands after a later payment was listed, and an "Add from Dash wallet"
/// after it. Restarted, a node that shows the move but not yet the fund reads
/// neither: the fund is not listed when it shows.
#[test]
fn a_fund_behind_a_late_landing_is_not_listed() {
    let (mut w, a) = listed_with_ten();
    w.held_send(
        WithdrawAmount::Credits { credits: 5 * DASH },
        &w.theirs(9).1,
    );
    w.net.fund(a, 6 * DASH);
    assert_eq!(rows_of(&w, a), (16 * DASH, 0));
    w.net.tick();
    assert!(w.net.execute_sent(0));
    let behind = w.platform();
    let hold = w.fund_of(1, a, 2 * DASH);
    w.net.fund(a, 2 * DASH);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    drop(hold);
    w.net.tick();
    let now = w.platform();
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (16 * DASH, 0), "behind");
    w.answered_at(now.0, &now.1);
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (16 * DASH, 0));
        w.net.tick();
    }
    w.proof_wait_over();
    assert_eq!(rows_of(&w, a), (16 * DASH, 0), "no longer waited for");
    w.net.tick();
    w.net.fund(a, DASH);
    assert_eq!(rows_of(&w, a), (17 * DASH, 0), "later");
}

/// A fund that landed before a create was planned is in the balance it was
/// planned on. The create fails, its fee alone taken: the fund is not added
/// twice.
#[test]
fn a_fund_a_failed_create_was_planned_on_is_not_listed() {
    let (w, a) = listed_with_ten();
    let hold = w.fund_of(1, a, 2 * DASH);
    w.net.fund(a, 2 * DASH);
    w.net.tick();
    w.net.create_fails.store(true, Ordering::SeqCst);
    let mut row = w.row(1);
    row.funding = 5 * DASH;
    w.net.then(Act::ExecutesUnanswered);
    assert_eq!(w.pass(&mut row, true).unwrap(), RegisterOutcome::Unknown);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    drop(hold);
    for _ in 0..3 {
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
        w.net.tick();
    }
    w.net.fund(a, DASH);
    assert_eq!(rows_of(&w, a), (11 * DASH, 0), "later");
}

/// Another device spends from one of a move's two addresses before the move is
/// settled: that is gone there, and nothing was received on the other.
#[test]
fn what_another_device_spends_beside_a_move_is_not_received_elsewhere() {
    for (answered, added) in [(true, 0), (false, 0), (true, 2 * DASH), (false, 2 * DASH)] {
        let (mut w, a) = listed_with_ten();
        let b = w.address(1);
        w.net.fund(b, 10 * DASH);
        assert_eq!(rows_of(&w, b), (10 * DASH, 0));
        w.net.tick();
        // What was added is in the balance the move is planned on.
        for (n, to) in [(1, a), (2, b)].into_iter().filter(|_| added > 0) {
            drop(w.fund_of(n, to, added));
            w.net.fund(to, added);
        }
        w.net.then(Act::StopsAfterSigning);
        let amount = WithdrawAmount::Credits { credits: 15 * DASH };
        let out = w.move_to(amount, &w.to, &w.f.grant(20 * DASH));
        assert!(out.is_err());
        w.reopen();
        let fee = w.net.fee();
        w.with_record(|m| {
            m.answered = answered;
            assert_eq!(m.inputs.len(), 2);
            let planned = m.credits - m.given();
            m.inputs.iter_mut().for_each(|i| i.credits = 5 * DASH);
            m.credits = m.given() + planned;
        });
        let moved = &w.moves()[0];
        for address in [a, b] {
            let name = bech32m(&address, Network::Regtest);
            let input = moved.inputs.iter().find(|i| i.address == name).unwrap();
            let took = if input.fee_source { fee } else { 2 * DASH };
            let mut state = w.net.state.lock().unwrap();
            state.insert(address, (input.nonce, added + 5 * DASH - took));
        }
        for (n, to) in [(1, a), (2, b)].into_iter().filter(|_| added > 0) {
            w.fund_adds(n, to, added, added);
        }
        for _ in 0..3 {
            w.net.tick();
            let mut rows = [rows_of(&w, a), rows_of(&w, b)];
            rows.sort_unstable();
            assert!(rows[1].1 > 0, "{answered}, {added}: {rows:?}");
            assert!(rows[1].1 <= 2 * DASH, "{answered}, {added}: {rows:?}");
            assert_eq!(rows[0], (10 * DASH, 0), "{answered}, {added}");
            assert_eq!(rows[1].0, 10 * DASH, "{answered}, {added}");
        }
    }
}

/// A fund read together with a fall that leaves no rise is spent: what comes
/// later is listed whole.
#[test]
fn a_fund_read_without_a_rise_takes_nothing_of_a_later_payment() {
    let (w, a) = listed_with_ten();
    let hold = w.fund_of(1, a, 2 * DASH);
    w.net.then(Act::FeeSourceFundedThenExecutes(3 * DASH));
    let five = WithdrawAmount::Credits { credits: 5 * DASH };
    w.move_to(five, &w.to, &w.f.grant(6 * DASH)).unwrap();
    w.net.state.lock().unwrap().get_mut(&a).unwrap().1 -= 7 * DASH;
    w.net.fund(a, 2 * DASH);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    drop(hold);
    for _ in 0..3 {
        w.net.tick();
        let (received, gone) = rows_of(&w, a);
        assert!(received == 10 * DASH && gone <= 7 * DASH, "{gone}");
        let (s, id) = (Arc::clone(&w.f.s), w.f.wallet);
        let funds = async move { Store::of(&s, id).unwrap().funds().await };
        let to_read = w.f.engine.block_on(funds).unwrap()[0].unseen > 0;
        assert_eq!(to_read, w.moves()[0].unread(), "read in one");
    }
    w.net.fund(a, 3 * DASH);
    assert_eq!(rows_of(&w, a).0, 13 * DASH, "later");
}

/// Nor does one whose rise went to another device's spend, with no move here.
#[test]
fn a_fund_another_device_spent_takes_nothing_of_a_later_payment() {
    for spent in [2 * DASH, 2 * DASH + DASH / 2] {
        let (w, a) = listed_with_ten();
        let hold = w.fund_of(1, a, 2 * DASH);
        w.net.fund(a, 2 * DASH);
        w.fund_adds(1, a, 2 * DASH, 2 * DASH);
        {
            let mut state = w.net.state.lock().unwrap();
            let there = state.get_mut(&a).unwrap();
            *there = (there.0 + 1, there.1 - spent);
        }
        drop(hold);
        for _ in 0..3 {
            w.net.tick();
            assert_eq!(rows_of(&w, a).0, 10 * DASH, "{spent}");
        }
        w.net.fund(a, 3 * DASH);
        assert_eq!(rows_of(&w, a), (13 * DASH, spent - 2 * DASH), "{spent}");
    }
}

/// A fund no larger than the fee its estimate assumes: a payment a node behind
/// the fund shows is not taken for it, which is not received later.
#[test]
fn a_fund_as_small_as_its_fee_waits_for_a_proof_that_shows_it() {
    let (mut w, a) = listed_with_ten();
    let (lock, adds) = (DASH / 100, DASH / 200);
    let hold = w.fund_of_estimate(1, a, lock, adds);
    w.net.fund(a, adds / 2);
    let behind = w.platform();
    w.net.tick();
    w.net.fund(a, adds);
    w.fund_ends(1, a, lock, (adds, true));
    let now = w.platform();
    drop(hold);
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
    w.answered_at(now.0, &now.1);
    for _ in 0..3 {
        let (received, gone) = rows_of(&w, a);
        assert!(received <= 10 * DASH + adds / 2 && gone == 0, "{received}");
        w.net.tick();
    }
    w.proof_wait_over();
    assert!(rows_of(&w, a).0 <= 10 * DASH + adds / 2);
    w.net.tick();
    w.net.fund(a, DASH);
    let (received, _) = rows_of(&w, a);
    assert!(
        (11 * DASH..=11 * DASH + adds / 2).contains(&received),
        "{received}"
    );
}

/// Nor is it counted twice beside a move planned on it, a larger one landing after
/// the move or not.
#[test]
fn a_fund_as_small_as_its_fee_beside_a_move_is_not_received() {
    for two in [false, true] {
        let (w, a) = listed_with_ten();
        let (lock, adds) = (DASH / 100, DASH / 200);
        let hold = w.fund_of_estimate(1, a, lock, adds);
        w.net.fund(a, adds);
        w.net.tick();
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        assert!(w.moves()[0].fee_taken.is_some());
        w.fund_ends(1, a, lock, (adds, true));
        if two {
            drop(w.fund_of(2, a, 2 * DASH));
            w.net.fund(a, 2 * DASH);
            w.fund_adds(2, a, 2 * DASH, 2 * DASH);
        }
        drop(hold);
        assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{two}");
        w.proof_wait_over();
        for _ in 0..3 {
            assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{two}");
            w.net.tick();
        }
    }
}

/// Another device spends, then a move is made. Restarted, a node behind the move
/// shows that spend: it is listed as gone, and the move is read once it shows.
#[test]
fn what_another_device_spent_before_a_move_is_not_taken_for_the_moves() {
    let (mut w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    {
        let mut state = w.net.state.lock().unwrap();
        let there = state.get_mut(&a).unwrap();
        *there = (there.0 + 1, there.1 - DASH / 2);
    }
    w.net.tick();
    let behind = w.platform();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.net.tick();
    let now = w.platform();
    drop(hold);
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, DASH / 2), "behind");
    w.answered_at(now.0, &now.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, DASH / 2));
}

/// A fund completed with its estimate that added more, with no move there: the
/// rest is no payment, and what came with it is listed less that.
#[test]
fn a_fund_that_added_more_than_its_estimate_is_not_received() {
    let (estimate, adds) = beside_adds();
    for came in [0, 3 * DASH] {
        let (w, a) = listed_with_ten();
        let hold = w.fund_of_estimate(1, a, 2 * DASH, estimate);
        w.net.fund(a, adds + came);
        w.fund_ends(1, a, 2 * DASH, (estimate, true));
        drop(hold);
        let listed = 10 * DASH + came.saturating_sub(beside_short());
        for _ in 0..2 {
            w.net.tick();
            assert_eq!(rows_of(&w, a), (listed, 0), "{came}");
        }
        w.net.fund(a, DASH);
        assert_eq!(rows_of(&w, a), (listed + DASH, 0), "{came}, later");
    }
}

/// A pending "Add from Dash wallet" to an address listed before keeps nothing
/// back beside a move: what comes is listed but for what the fund may add.
#[test]
fn a_pending_fund_to_a_listed_address_holds_nothing_back() {
    let (w, a) = listed_with_ten();
    drop(w.fund_of(1, a, 2 * DASH));
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.net.fund(a, 3 * DASH);
    w.net.tick();
    assert_eq!(rows_of(&w, a), (11 * DASH, 0));
    w.net.fund(a, 2 * DASH);
    w.net.tick();
    assert_eq!(rows_of(&w, a), (13 * DASH, 0), "the fund landed");
}

/// A node shows the first of two moves: the other's fall is still read once it
/// shows too.
#[test]
fn a_fall_a_node_behind_does_not_show_is_read_later() {
    let (mut w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.net.tick();
    let behind = w.platform();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.net.tick();
    let now = w.platform();
    drop(hold);
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
    assert_eq!(w.moves().iter().filter(|m| m.unread()).count(), 1);
    w.answered_at(now.0, &now.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0));
}

/// A little comes, a move is made and a fund added. Restarted, a node behind both
/// shows a rise by that little: it is not the fund's, which is not received later.
#[test]
fn a_node_behind_a_move_and_a_fund_reads_neither() {
    for came in [DASH / 20, DASH, 3 * DASH] {
        let (mut w, a) = listed_with_ten();
        let hold = w.fund_of(1, a, 2 * DASH);
        w.net.fund(a, came);
        let behind = w.platform();
        let five = WithdrawAmount::Credits { credits: 5 * DASH };
        w.move_to(five, &w.to, &w.f.grant(6 * DASH)).unwrap();
        w.net.fund(a, 2 * DASH);
        w.fund_adds(1, a, 2 * DASH, 2 * DASH);
        w.net.tick();
        let now = w.platform();
        drop(hold);
        w.reopen();
        w.answered_at(behind.0, &behind.1);
        assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{came}, behind");
        w.answered_at(now.0, &now.1);
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (10 * DASH + came, 0), "{came}");
            w.net.tick();
        }
    }
}

/// A move of a day ago is read now, by a node behind a fund just applied: the
/// address waits no longer for the move, and the fund is not received later.
#[test]
fn a_fund_behind_a_move_of_a_day_ago_is_not_received() {
    let (mut w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.a_day_later();
    w.net.tick();
    let behind = w.platform();
    let fund = w.fund_of(1, a, 2 * DASH);
    w.net.tick();
    w.net.fund(a, 2 * DASH);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    let now = w.platform();
    drop((hold, fund));
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
    w.answered_at(now.0, &now.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    w.net.fund(a, DASH);
    assert_eq!(rows_of(&w, a), (11 * DASH, 0), "later");
}

/// Two funds to one address, both outcomes lost: the second lands, and the first
/// takes its rise. Found landed, the second has that rise, and the first lands
/// as its own: neither is received, and what comes later is.
#[test]
fn a_fund_whose_rise_another_took_leaves_the_others_landing_its_own() {
    for waits in [false, true] {
        let (mut w, a) = listed_with_ten();
        let first = w.fund_of(1, a, 2 * DASH);
        drop(first);
        let second = w.fund_of(2, a, DASH);
        drop(second);
        w.net.fund(a, DASH);
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
        w.fund_ends(2, a, DASH, (DASH, true));
        w.reopen();
        for _ in 0..3 {
            w.net.tick();
            assert_eq!(rows_of(&w, a), (10 * DASH, 0));
            if waits {
                w.proof_wait_over();
            }
        }
        w.net.fund(a, 2 * DASH);
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{waits}, the first lands");
        w.fund_ends(1, a, 2 * DASH, (2 * DASH, true));
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{waits}, found landed");
        w.net.fund(a, 3 * DASH);
        assert_eq!(rows_of(&w, a), (13 * DASH, 0), "{waits}, later");
    }
}

/// A create that failed in its block took its fee alone: what a fund was measured
/// to add beside it lacks that fee, which is not received.
#[test]
fn a_fund_measured_beside_a_failed_create_is_not_received() {
    let (estimate, adds) = beside_adds();
    let fee = adds - estimate;
    let (w, a) = with_ten(World::new());
    let hold = w.fund_of_estimate(1, a, 2 * DASH, estimate);
    w.net.fund(a, adds);
    let mut row = w.row(1);
    row.funding = 5 * DASH;
    w.net.then(Act::StopsAfterSigning);
    let _ = w.pass(&mut row, true);
    {
        let mut state = w.net.state.lock().unwrap();
        let there = state.get_mut(&a).unwrap();
        *there = (there.0 + 1, there.1 - fee);
    }
    w.fund_adds(1, a, 2 * DASH, adds - fee);
    drop(hold);
    for _ in 0..3 {
        w.net.tick();
        assert_eq!(rows_of(&w, a).0, 10 * DASH);
    }
}

/// A move an earlier version settled and didn't read stays that address's fall
/// beside one of this version: neither is listed as gone.
#[test]
fn an_unread_move_of_an_earlier_version_is_read_beside_a_new_one() {
    let (w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.with_record(|m| m.rule = HOLD_RULE);
    let five = WithdrawAmount::Credits { credits: 5 * DASH };
    w.move_to(five, &w.to, &w.f.grant(6 * DASH)).unwrap();
    assert!(w.moves().iter().all(MoveRecord::unread));
    drop(hold);
    for _ in 0..2 {
        w.net.tick();
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    }
    w.net.fund(a, DASH);
    assert_eq!(rows_of(&w, a), (11 * DASH, 0), "later");
}

/// What leaves without a move on record (the phrase in use elsewhere) is
/// listed as gone, alone or beside a move.
#[test]
fn what_another_device_spends_is_listed_as_gone() {
    for beside in [false, true] {
        let (w, a) = listed_with_ten();
        if beside {
            w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        }
        w.net.state.lock().unwrap().get_mut(&a).unwrap().1 -= 2 * DASH;
        w.net.tick();
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (10 * DASH, 2 * DASH), "{beside}");
            w.net.tick();
        }
    }
}

/// A wallet with a done move of its second address, and its first listed with 10
/// DASH and the only one the next move can draw from, the last read at a height
/// far above where a test network starts over.
fn before_a_start_over() -> (World, [PlatformAddress; 2]) {
    let w = World::generated();
    let (a, b) = (w.address(0), w.address(1));
    w.activity();
    w.net.fund(b, 5 * DASH);
    w.move_all(&w.f.grant(5 * DASH)).unwrap();
    w.net.fund(a, 10 * DASH);
    w.net.height.store(5_000, Ordering::SeqCst);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0));
    (w, [a, b])
}

impl World {
    /// The test network starts over, `a` at `nonce` with `credits` there.
    fn starts_over(&self, [a, b]: [PlatformAddress; 2], (nonce, credits): (u32, u64)) {
        let mut state = self.net.state.lock().unwrap();
        *state.get_mut(&a).unwrap() = (nonce, credits);
        *state.get_mut(&b).unwrap() = (0, 0);
        self.net.height.store(10, Ordering::SeqCst);
    }
}

/// What a move took on a test network before that was started over is no part of
/// what arrives on it since, also where another device used its nonce again.
#[test]
fn a_move_done_before_a_network_started_over_adds_nothing_to_what_arrives() {
    for nonce in [0, 1] {
        let (mut w, at) = before_a_start_over();
        let moved = w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        assert_eq!(moved.state, PlatformActivityState::Done);
        assert!(w.moves().iter().any(MoveRecord::unread));
        w.starts_over(at, (nonce, 2 * DASH));
        assert_eq!(rows_of(&w, at[0]), (12 * DASH, 0), "{nonce}");
        w.net.fund(at[0], 5 * DASH);
        for _ in 0..2 {
            assert_eq!(rows_of(&w, at[0]), (17 * DASH, 0), "{nonce}, later");
            w.reopen();
            w.net.tick();
        }
        assert_eq!(w.read_balance(at[0]), 7 * DASH);
    }
}

/// A move still open when a test network starts over, answered before or not: what
/// arrives beside it is listed less what the address lost since, once it lands there
/// or another device takes its nonce.
#[test]
fn a_move_open_while_a_network_starts_over_adds_nothing_to_what_arrives() {
    for (answered, lands) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("answered: {answered}, lands: {lands}");
        let (mut w, at) = before_a_start_over();
        w.net.then(Act::Lost);
        let open = w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        assert_eq!(open.state, PlatformActivityState::Pending, "{case}");
        let sent = w.net.sent().len() - 1;
        let mut moves = w.moves();
        let it = moves.iter_mut().find(|m| m.id == open.id).unwrap();
        it.answered = answered;
        w.store(&moves);
        w.starts_over(at, (0, 2 * DASH));
        assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "{case}, open");
        w.net.fund(at[0], 5 * DASH);
        let took = if lands {
            assert!(w.net.execute_sent(sent));
            DASH + w.net.fee()
        } else {
            w.net.state.lock().unwrap().get_mut(&at[0]).unwrap().0 = 1;
            w.net.lose(at[0], DASH / 10);
            DASH / 10
        };
        w.net.tick();
        for _ in 0..2 {
            assert_eq!(rows_of(&w, at[0]), (17 * DASH - took, 0), "{case}");
            w.reopen();
            w.net.tick();
        }
        assert_eq!(w.read_balance(at[0]), 7 * DASH - took, "{case}");
        w.net.fund(at[0], 3 * DASH);
        assert_eq!(rows_of(&w, at[0]), (20 * DASH - took, 0), "{case}, later");
    }
}

/// An add read while it was open on a test network before that was started over, and
/// applied there again: its rise is its own, not received.
#[test]
fn a_fund_open_while_a_network_starts_over_is_not_received() {
    let (w, at) = before_a_start_over();
    drop(w.fund_of(1, at[0], 5 * DASH));
    w.net.fund(at[0], 5 * DASH);
    assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "read while open");
    w.starts_over(at, (0, 0));
    assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "started over");
    w.net.fund(at[0], 5 * DASH);
    w.fund_adds(1, at[0], 5 * DASH, 5 * DASH);
    for _ in 0..2 {
        w.net.tick();
        assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "applied again");
    }
    w.net.fund(at[0], 3 * DASH);
    assert_eq!(rows_of(&w, at[0]), (13 * DASH, 0), "later");
}

/// An add recorded done between the last read of a test network and the first after
/// it was started over, where it was applied again: read while it was open before,
/// its rise is still its own, not received.
#[test]
fn a_fund_recorded_done_as_a_network_started_over_is_not_received() {
    use crate::platform::unfinished_locks::{self as locks, LockKindId, Mark};
    for way in ["proved", "used", "found used"] {
        let (w, at) = before_a_start_over();
        drop(w.fund_of(1, at[0], 2 * DASH));
        w.net.fund(at[0], 2 * DASH);
        assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "{way}, read while open");
        w.starts_over(at, (0, 2 * DASH));
        let (s, id) = (Arc::clone(&w.f.s), w.f.wallet);
        let (at_lock, _) = numbered_lock(1, 2 * DASH);
        let kind = LockKindId::PlatformAddress;
        match way {
            "proved" => w.fund_adds(1, at[0], 2 * DASH, 2 * DASH),
            "used" => (w.f.engine)
                .block_on(
                    async move { fund_used(&s, id, &at_lock.txid.to_string(), 2 * DASH).await },
                )
                .unwrap(),
            _ => (w.f.engine)
                .block_on(async move { locks::record(&s, id, kind, Mark::Used, at_lock).await }),
        }
        // Refused, its read being below the last one's.
        assert!(w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).is_err());
        for _ in 0..2 {
            assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0), "{way}");
            w.net.tick();
        }
        assert!((w.activity().iter()).all(|r| r.state == PlatformActivityState::Done));
        w.net.fund(at[0], 3 * DASH);
        assert_eq!(rows_of(&w, at[0]), (13 * DASH, 0), "{way}, later");
    }
}

/// A read from before an add that shows a smaller payment to its address is not
/// taken for it, however long ago the move still unread there was: the add would be
/// listed as received.
#[test]
fn a_payment_read_before_a_fund_beside_a_move_of_a_day_ago_is_not_taken_for_it() {
    for answered in [true, false] {
        let (mut w, a) = listed_with_ten();
        let hold = w.held_for_a_fund(a);
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        if !answered {
            w.with_record(|m| (m.answered, m.fee_taken) = (false, None));
        }
        w.a_day_later();
        w.net.tick();
        w.net.fund(a, DASH / 10);
        let behind = w.platform();
        let fund = w.fund_of(1, a, 2 * DASH);
        w.net.tick();
        w.net.fund(a, 2 * DASH);
        w.fund_adds(1, a, 2 * DASH, 2 * DASH);
        let now = w.platform();
        drop((hold, fund));
        w.reopen();
        w.answered_at(behind.0, &behind.1);
        assert_eq!(rows_of(&w, a), (10 * DASH, 0), "{answered}, behind");
        w.answered_at(now.0, &now.1);
        let listed = 10 * DASH + if answered { DASH / 10 } else { 0 };
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (listed, 0), "{answered}");
            w.net.tick();
        }
        w.proof_wait_over();
        assert_eq!(rows_of(&w, a), (listed, 0), "{answered}, waited");
        w.net.fund(a, 3 * DASH);
        assert_eq!(rows_of(&w, a), (listed + 3 * DASH, 0), "{answered}, later");
    }
}

/// The same beside two moves with other terms at one nonce, whose fall is not added
/// back: the payment is listed less what they took. The fund shown with nothing else
/// is read at once, and what comes later listed whole.
#[test]
fn a_payment_read_before_a_fund_beside_a_group_is_not_taken_for_it() {
    for came in [3 * DASH / 2, 0] {
        let (mut w, a) = listed_with_ten();
        let hold = w.held_for_a_fund(a);
        w.net.then(Act::Lost);
        w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
        w.net.tick();
        w.activity();
        w.net.then(Act::EarlierExecutes(0));
        let half = WithdrawAmount::Credits { credits: DASH / 2 };
        w.move_to(half, &w.to, &w.f.grant(2 * DASH)).unwrap();
        assert!((w.moves().iter()).any(|m| m.group.is_some() && m.unread()));
        w.net.tick();
        w.net.fund(a, came);
        let behind = w.platform();
        let fund = w.fund_of(1, a, 5 * DASH);
        w.net.tick();
        w.net.fund(a, 5 * DASH);
        w.fund_adds(1, a, 5 * DASH, 5 * DASH);
        let now = w.platform();
        drop((hold, fund));
        w.reopen();
        if came > 0 {
            w.answered_at(behind.0, &behind.1);
            assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
            w.answered_at(now.0, &now.1);
        }
        let listed = 10 * DASH + came.saturating_sub(DASH + w.net.fee());
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (listed, 0), "{came}");
            w.net.tick();
        }
        w.net.fund(a, 3 * DASH);
        assert_eq!(rows_of(&w, a), (listed + 3 * DASH, 0), "{came}, later");
    }
}

/// A node behind both a move of over a day ago and a fund shows a payment larger
/// than the move: it is not taken for the fund.
#[test]
fn a_payment_read_before_a_move_of_a_day_ago_and_a_fund_is_not_taken_for_it() {
    let (mut w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    w.net.fund(a, 3 * DASH / 2);
    let behind = w.platform();
    w.net.tick();
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.a_day_later();
    let fund = w.fund_of(1, a, 2 * DASH);
    w.net.tick();
    w.net.fund(a, 2 * DASH);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    let now = w.platform();
    drop((hold, fund));
    w.reopen();
    w.answered_at(behind.0, &behind.1);
    assert_eq!(rows_of(&w, a), (10 * DASH, 0), "behind");
    w.answered_at(now.0, &now.1);
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (23 * DASH / 2, 0));
        w.net.tick();
    }
}

/// A fund beside a move of today whose fee is not proved is read with the first
/// proof that shows both: what comes later is listed whole.
#[test]
fn a_fund_beside_a_move_of_today_whose_fee_is_not_proved_is_read_at_once() {
    let (mut w, a) = listed_with_ten();
    let hold = w.held_for_a_fund(a);
    w.move_to(one(), &w.to, &w.f.grant(2 * DASH)).unwrap();
    w.with_record(|m| (m.answered, m.fee_taken) = (true, None));
    let fund = w.fund_of(1, a, 2 * DASH);
    w.net.tick();
    w.net.fund(a, 2 * DASH);
    w.fund_adds(1, a, 2 * DASH, 2 * DASH);
    drop((hold, fund));
    w.reopen();
    for _ in 0..2 {
        assert_eq!(rows_of(&w, a), (10 * DASH, 0));
        w.net.tick();
    }
    w.net.fund(a, 3 * DASH);
    assert_eq!(rows_of(&w, a), (13 * DASH, 0), "later");
}

/// An add read before a test network was started over takes nothing of what arrives
/// on it since.
#[test]
fn a_fund_read_before_a_network_started_over_takes_nothing_of_what_arrives() {
    let (w, at) = before_a_start_over();
    drop(w.fund_of(1, at[0], 2 * DASH));
    w.net.fund(at[0], 2 * DASH);
    w.fund_adds(1, at[0], 2 * DASH, 2 * DASH);
    assert_eq!(rows_of(&w, at[0]), (10 * DASH, 0));
    w.starts_over(at, (0, 5 * DASH));
    for _ in 0..2 {
        assert_eq!(rows_of(&w, at[0]), (15 * DASH, 0));
        w.net.tick();
    }
}
