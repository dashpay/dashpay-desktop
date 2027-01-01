//! What Activity lists for an address a move drew from: what arrived there,
//! the move's fall added back once ([`Fall`]), never more than arrived.

use super::*;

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
/// that, or less by the fee where no balance shows the fee (the call reads the
/// balances itself, unless what arrives comes meanwhile or it ends before); once,
/// and nothing is listed as lost.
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
/// as one of its own, unless its record lacks the balance before: then what
/// arrived is listed less all the move took, as before.
#[test]
fn a_move_open_at_an_update_is_read_by_this_version() {
    for (rule, balance_on_record) in [(HOLD_RULE, true), (0, true), (0, false)] {
        let (mut w, a) = listed_with_ten();
        w.net.then(Act::StopsAfterBroadcast);
        let out = w.move_to(one(), &w.to, &w.f.grant(2 * DASH));
        assert!(out.is_err());
        w.with_record(|m| {
            m.rule = rule;
            if !balance_on_record {
                m.inputs[0].before = 0;
            }
        });
        w.reopen();
        w.net.fund(a, 3 * DASH);
        w.net.tick();
        let took = if balance_on_record { 0 } else { DASH };
        let listed = 13 * DASH - took - w.net.fee();
        for _ in 0..2 {
            assert_eq!(rows_of(&w, a), (listed, 0), "{rule}, {balance_on_record}");
            w.net.tick();
        }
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
