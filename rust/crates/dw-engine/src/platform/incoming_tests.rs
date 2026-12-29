//! Money on its way between the wallet's own balances (`incoming.rs`):
//! each route from its record to landed, its failures and its handover,
//! a restart (the same durable records read by a new process), and that the
//! balances plus what is on its way never dip below what the wallet holds
//! less the transfer's fees, at every step of every order the engine can
//! see the steps in.

use dashcore::{OutPoint, Txid};

use super::super::platform_moves::{HOLD_RULE, MoveInput};
use super::*;

const AT: u64 = 1_800_000_000;
const C: u64 = CREDITS_PER_DUFF;
/// Platform's fee for a move, kept on input 0.
const FEE: u64 = 20_000_000;
/// What an asset unlock's Core fee takes.
const CORE_FEE: u64 = super::super::shielded_kept::UNLOCK_FEE;

/// The wallet's own Core address a move pays.
fn core_address() -> String {
    use dashcore::address::Payload;
    let hash = dashcore::PubkeyHash::from_byte_array([7; 20]);
    dashcore::Address::new(dashcore::Network::Testnet, Payload::PubkeyHash(hash)).to_string()
}

fn core() -> ScriptBuf {
    core_script(&core_address()).unwrap()
}

/// A signed move of `kind` from `inputs` (address, credits, balance
/// before), recorded at `AT`, `pending`.
fn mv(kind: MoveKind, id: &str, inputs: &[(&str, u64, u64)]) -> MoveRecord {
    let given: u64 = inputs.iter().map(|(_, c, _)| c).sum();
    MoveRecord {
        tip: None,
        id: id.into(),
        kind,
        inputs: (inputs.iter().enumerate())
            .map(|(n, (address, credits, before))| MoveInput {
                address: (*address).into(),
                nonce: 1,
                credits: *credits,
                before: *before,
                fee_source: n == 0,
                unseen: 0,
            })
            .collect(),
        credits: given + FEE,
        fee_credits: FEE,
        expected_duffs: match kind {
            MoveKind::ToCore => (given / C).saturating_sub(CORE_FEE),
            _ => 0,
        },
        to: match kind {
            MoveKind::ToCore => core_address(),
            _ => "shielded-address".into(),
        },
        fee_from_output: false,
        at: AT,
        state: State::Pending,
        signed: true,
        answered: false,
        can_land: true,
        seen_at: None,
        unattributed: false,
        fee_taken: None,
        group: None,
        version: None,
        rule: HOLD_RULE,
        cancel_of: None,
        exit_of: None,
        link_conflict: false,
    }
}

/// An armed unshield of `credits` to `to`, `pending`.
fn unshield(n: u8, to: &str, credits: u64) -> FromShieldedRecord {
    let mut r = FromShieldedRecord::staged(
        FromShieldedSource::Unshield,
        ([n; 32], [n; 32]),
        to.into(),
        credits,
    );
    r.armed = true;
    r.at = AT;
    r
}

fn withdrawal(n: u8, credits: u64) -> OwnWithdrawal {
    OwnWithdrawal {
        id: [n; 32],
        script: core(),
        credits,
        duffs: credits / C,
        at: AT,
    }
}

fn unlock(n: u8, duffs: u64) -> Unlock {
    Unlock {
        outpoint: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
        index: u64::from(n),
        script: core(),
        value: duffs,
        fee: CORE_FEE,
        time: Some(AT + 60),
    }
}

fn snap(entries: &[(&str, u64)]) -> Snapshot {
    entries.iter().map(|(a, c)| ((*a).into(), *c)).collect()
}

/// The wallet as one test sees it: the records, what the engine reports
/// of each balance, and whether a shielded pass found a move's note.
#[derive(Clone)]
struct Wallet {
    moves: Vec<MoveRecord>,
    from_shielded: Vec<FromShieldedRecord>,
    withdrawals: Vec<OwnWithdrawal>,
    linked: HashSet<[u8; 32]>,
    unlocks: Vec<Unlock>,
    cache: Snapshot,
    baseline: Option<Snapshot>,
    arrived: bool,
    /// The records a read marked landed.
    marked: HashSet<String>,
    /// Core's balance, duffs.
    core: u64,
    /// The shielded balance, credits.
    shielded: u64,
}

impl Wallet {
    fn new() -> Self {
        Self {
            moves: Vec::new(),
            from_shielded: Vec::new(),
            withdrawals: Vec::new(),
            linked: HashSet::new(),
            unlocks: Vec::new(),
            cache: Snapshot::new(),
            baseline: None,
            arrived: false,
            marked: HashSet::new(),
            core: 0,
            shielded: 0,
        }
    }

    fn reading(&self) -> Reading {
        let records = Records {
            moves: &self.moves,
            from_shielded: &self.from_shielded,
            withdrawals: &self.withdrawals,
            linked: &self.linked,
            unlocks: self.unlocks.clone(),
            cache: &self.cache,
            baseline: self.baseline.as_ref(),
        };
        incoming(records, &self.marked, |_| self.arrived)
    }

    fn incoming(&self) -> Vec<IncomingTransfer> {
        self.reading().list
    }

    /// The app's read: what it saw land is marked, as `read` marks it.
    fn read(&mut self) -> Vec<IncomingTransfer> {
        let reading = self.reading();
        self.marked.extend(reading.landed);
        reading.list
    }

    fn ids(&self) -> Vec<String> {
        self.incoming().into_iter().map(|t| t.id).collect()
    }

    /// Home's total in duffs: the three balances and what is on its way.
    fn total(&self) -> u64 {
        let platform: u64 = self.cache.values().sum();
        let on_way: u64 = self.incoming().iter().map(|t| t.duffs).sum();
        self.core + platform / C + self.shielded / C + on_way
    }
}

/// Platform → Core, in order: recorded, signed; Platform executes and the
/// library's cache drops; a proved read settles it `done`; Platform pays
/// it out on Core. Listed from the cache's drop until the payout, by the
/// move's own row id.
#[test]
fn a_move_to_core_is_incoming_from_the_drop_to_the_payout() {
    let mut w = Wallet::new();
    w.cache = snap(&[("a0", 10 * C * 1_000_000)]);
    let before = 10 * C * 1_000_000;
    let amount = before - FEE;
    w.moves
        .push(mv(MoveKind::ToCore, "move-1", &[("a0", amount, before)]));
    assert!(w.ids().is_empty(), "signed, the cache still holds it");
    w.cache = snap(&[]);
    let listed = w.incoming();
    assert_eq!(listed.len(), 1);
    let t = &listed[0];
    assert_eq!(
        (t.id.as_str(), t.from, t.to),
        ("move-1", Pool::Platform, Pool::Core)
    );
    assert_eq!(t.duffs, amount / C - CORE_FEE);
    assert_eq!(t.credits, t.duffs * C);
    assert_eq!(t.since, AT);
    w.moves[0].state = State::Done;
    assert_eq!(w.ids(), ["move-1"]);
    // The handover: the unlock in the wallet's history is in Core's balance
    // in the same read that drops the entry.
    w.unlocks.push(unlock(1, amount / C - CORE_FEE));
    assert!(w.ids().is_empty());
}

/// A move settled `done` before the library's cache saw it is listed at
/// once: a brief overlap (the cache still counts it), never a gap.
#[test]
fn a_done_move_is_listed_before_the_cache_drops() {
    let mut w = Wallet::new();
    let before = 5 * C * 1_000_000;
    w.cache = snap(&[("a0", before)]);
    let mut m = mv(MoveKind::ToCore, "move-1", &[("a0", before - FEE, before)]);
    m.state = State::Done;
    w.moves.push(m);
    assert_eq!(w.ids(), ["move-1"]);
}

/// A move that can never land, or one a proof shows unexecuted whose
/// inputs the cache still holds, is not listed: the money is still in the
/// Platform balance. One that can never land is not listed whatever the
/// cache shows.
#[test]
fn a_failed_or_replaced_move_is_not_incoming() {
    let before = 5 * C * 1_000_000;
    for (state, can_land, cache) in [
        (State::Failed, false, before),
        (State::Failed, false, 0),
        (State::Failed, true, before),
        (State::Replaced, false, before),
        (State::Replaced, false, 0),
    ] {
        let mut w = Wallet::new();
        let mut m = mv(MoveKind::ToCore, "move-1", &[("a0", before - FEE, before)]);
        (m.state, m.can_land) = (state, can_land);
        w.moves.push(m);
        w.cache = snap(&[("a0", cache)]);
        assert!(w.ids().is_empty(), "{state:?} {can_land} {cache}");
    }
}

/// A move of a group whose proof does not say which member executed names
/// no payout: it is not listed.
#[test]
fn an_unattributed_group_is_not_incoming() {
    let mut w = Wallet::new();
    let mut m = mv(MoveKind::ToCore, "move-1", &[("a0", 10 * C, 20 * C)]);
    m.state = State::Done;
    m.unattributed = true;
    w.moves.push(m.clone());
    assert!(w.ids().is_empty());
    m.unattributed = false;
    m.group = Some(super::super::platform_moves::GroupOutcome {
        debit: None,
        to: None,
    });
    w.moves = vec![m];
    assert!(w.ids().is_empty());
}

/// A deposit to an input after the move was planned keeps its pending move
/// off the list until it is proved done: the cache does not show the drop.
#[test]
fn a_deposit_to_an_input_waits_for_the_proof() {
    let mut w = Wallet::new();
    let before = 5 * C * 1_000_000;
    w.moves.push(mv(
        MoveKind::ToCore,
        "move-1",
        &[("a0", before - FEE, before)],
    ));
    w.cache = snap(&[("a0", 3 * C * 1_000_000)]);
    assert!(w.ids().is_empty());
    w.moves[0].state = State::Done;
    assert_eq!(w.ids(), ["move-1"]);
}

/// Two moves of one amount to one address: each payout pays one, the
/// oldest first, so the second stays listed until its own payout.
#[test]
fn each_payout_lands_one_move() {
    let mut w = Wallet::new();
    let before = 5 * C * 1_000_000;
    for (n, id) in ["move-1", "move-2"].into_iter().enumerate() {
        let mut m = mv(MoveKind::ToCore, id, &[("a0", before - FEE, before)]);
        (m.state, m.at) = (State::Done, AT + n as u64);
        m.inputs[0].nonce = 1 + n as u32;
        w.moves.push(m);
    }
    let duffs = (before - FEE) / C - CORE_FEE;
    w.unlocks.push(unlock(1, duffs));
    assert_eq!(w.ids(), ["move-2"]);
    // Platform signed the first payout again under another txid: still one.
    let mut again = unlock(2, duffs);
    again.index = 1;
    w.unlocks.push(again);
    assert_eq!(w.ids(), ["move-2"]);
    w.unlocks.push(unlock(3, duffs));
    assert!(w.ids().is_empty());
}

/// An unlock dated hours before the move was recorded is not its payout,
/// nor is one of another amount or to another address.
#[test]
fn only_its_own_payout_lands_a_move() {
    let mut w = Wallet::new();
    let before = 5 * C * 1_000_000;
    let mut m = mv(MoveKind::ToCore, "move-1", &[("a0", before - FEE, before)]);
    m.state = State::Done;
    w.moves.push(m);
    let duffs = (before - FEE) / C - CORE_FEE;
    let mut early = unlock(1, duffs);
    early.time = Some(AT - 3 * 3_600);
    let other_amount = unlock(2, duffs / 2);
    let mut other_address = unlock(3, duffs);
    other_address.script = ScriptBuf::new();
    w.unlocks = vec![early, other_amount, other_address];
    assert_eq!(w.ids(), ["move-1"]);
}

/// Shielded → Core: listed from its row until its payout; a row settled
/// not executed or failed is never in the list (`own_withdrawals`).
#[test]
fn a_withdrawal_from_shielded_is_incoming_until_its_payout() {
    let mut w = Wallet::new();
    let credits = 2 * C * 1_000_000;
    w.withdrawals.push(withdrawal(7, credits));
    let listed = w.incoming();
    assert_eq!(listed.len(), 1);
    let t = &listed[0];
    assert_eq!(t.id, hex::encode([7; 32]));
    assert_eq!(
        (t.from, t.to, t.credits),
        (Pool::Shielded, Pool::Core, credits)
    );
    // Platform carves the unlock's fee out of the payout.
    w.unlocks.push(unlock(1, credits / C - CORE_FEE));
    assert!(w.ids().is_empty());
}

/// Shielded → Platform: listed from the armed record until its rise is
/// read and the cache holds it; never once its artifact reads not
/// executed; never before it is armed.
#[test]
fn an_unshield_to_platform_is_incoming_until_the_cache_holds_it() {
    let mut w = Wallet::new();
    let credits = 3 * C * 1_000_000;
    let mut r = unshield(4, "p1", credits);
    r.armed = false;
    w.from_shielded.push(r);
    assert!(w.ids().is_empty(), "unarmed: nothing sent");
    w.from_shielded[0].armed = true;
    let id = w.from_shielded[0].id();
    assert_eq!(w.ids(), std::slice::from_ref(&id));
    assert_eq!(w.incoming()[0].to, Pool::Platform);
    // Executed: the artifact says so, before a read saw the rise.
    w.from_shielded[0].state = State::Done;
    w.from_shielded[0].unseen = credits;
    assert_eq!(w.ids(), std::slice::from_ref(&id));
    // A proved read saw it; the library's cache has not yet.
    w.from_shielded[0].unseen = 0;
    w.baseline = Some(snap(&[("p1", credits)]));
    assert_eq!(w.ids(), std::slice::from_ref(&id));
    w.cache = snap(&[("p1", credits)]);
    assert!(w.read().is_empty());
    assert!(w.marked.contains(&id));
    // Moved on since: a move from the address leaves its baseline as it
    // was while the move is pending; marked landed, it is not listed again.
    w.cache = snap(&[]);
    assert!(w.ids().is_empty());
    let mut failed = unshield(5, "p2", credits);
    failed.state = State::Failed;
    w.from_shielded = vec![failed];
    assert!(w.ids().is_empty());
}

/// A registration's refund is no transfer the user started: not listed.
#[test]
fn a_registration_refund_is_not_incoming() {
    let mut w = Wallet::new();
    let mut r = FromShieldedRecord::staged(
        FromShieldedSource::Registration { draft: 1 },
        ([1; 32], [1; 32]),
        "p1".into(),
        C,
    );
    r.armed = true;
    w.from_shielded.push(r);
    assert!(w.ids().is_empty());
}

/// Platform → Shielded: listed from the cache's drop until a shielded pass
/// that began after it was read done; its note's value.
#[test]
fn a_move_to_shielded_is_incoming_until_a_pass_finds_its_note() {
    let mut w = Wallet::new();
    let before = 4 * C * 1_000_000;
    let note = before - FEE;
    w.cache = snap(&[("a0", before)]);
    w.moves
        .push(mv(MoveKind::ToShielded, "move-s", &[("a0", note, before)]));
    assert!(w.ids().is_empty());
    w.cache = snap(&[]);
    let listed = w.incoming();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].from, listed[0].to),
        (Pool::Platform, Pool::Shielded)
    );
    assert_eq!(listed[0].credits, note);
    w.moves[0].state = State::Done;
    assert_eq!(w.ids(), ["move-s"]);
    w.arrived = true;
    assert!(w.ids().is_empty());
}

/// `arrived` is asked of a done move to Shielded only.
#[test]
fn only_a_done_shield_is_asked_whether_it_arrived() {
    let mut w = Wallet::new();
    w.moves
        .push(mv(MoveKind::ToShielded, "pending", &[("a0", C, 2 * C)]));
    let mut done = mv(MoveKind::ToShielded, "done", &[("a1", C, 2 * C)]);
    done.state = State::Done;
    w.moves.push(done);
    w.moves
        .push(mv(MoveKind::ToCore, "core", &[("a2", C, 2 * C)]));
    let mut asked = Vec::new();
    let records = Records {
        moves: &w.moves,
        from_shielded: &[],
        withdrawals: &[],
        linked: &HashSet::new(),
        unlocks: Vec::new(),
        cache: &w.cache,
        baseline: None,
    };
    let marked = HashSet::from(["marked".to_string()]);
    let mut marked_done = mv(MoveKind::ToShielded, "marked", &[("a3", C, 2 * C)]);
    marked_done.state = State::Done;
    let mut moves = w.moves.clone();
    moves.push(marked_done);
    let records = Records {
        moves: &moves,
        ..records
    };
    let reading = incoming(records, &marked, |m| {
        asked.push(m.id.clone());
        false
    });
    assert_eq!(asked, ["done"], "a marked shield is not asked again");
    assert!(reading.list.iter().all(|t| t.id != "marked"));
}

/// A move read done with a pass running waits for a pass that begins
/// after a read with none running; a later pass lands it; a failed last
/// pass lands nothing; another wallet's watch is its own.
#[test]
fn a_shield_lands_on_a_pass_begun_after_it_was_read_done() {
    let h = Handovers::default();
    let (a, b) = (WalletId([1; 32]), WalletId([2; 32]));
    let running = Pass {
        running: true,
        last: Some(AT + 50),
    };
    assert!(!h.passed(a, "m", running, AT + 100));
    assert!(
        !h.passed(a, "m", running, AT + 200),
        "no watch while one runs"
    );
    let idle = Pass {
        running: false,
        last: Some(AT + 150),
    };
    assert!(!h.passed(a, "m", idle, AT + 300), "the watch starts at 300");
    assert!(!h.passed(
        a,
        "m",
        Pass {
            last: Some(AT + 300),
            ..idle
        },
        AT + 310
    ));
    assert!(!h.passed(a, "m", Pass { last: None, ..idle }, AT + 400));
    assert!(h.passed(
        a,
        "m",
        Pass {
            last: Some(AT + 301),
            running: true
        },
        AT + 400
    ));
    assert!(!h.passed(
        b,
        "m",
        Pass {
            last: Some(AT + 301),
            ..idle
        },
        AT + 400
    ));
    // A restart: a new process starts its watches again.
    h.forget(&a);
    assert!(!h.passed(
        a,
        "m",
        Pass {
            last: Some(AT + 500),
            ..idle
        },
        AT + 400
    ));
    h.keep(a, &HashSet::new());
    assert!(!h.passed(
        a,
        "m",
        Pass {
            last: Some(AT + 500),
            ..idle
        },
        AT + 401
    ));
}

/// A restart: a new process reads the same durable records and lists the
/// same transfers; what only this process knew (a pass after a shield) is
/// asked again.
#[test]
fn a_restart_lists_the_same_transfers() {
    let mut w = Wallet::new();
    let before = 6 * C * 1_000_000;
    let mut to_core = mv(MoveKind::ToCore, "move-1", &[("a0", before - FEE, before)]);
    to_core.state = State::Done;
    let mut to_shielded = mv(MoveKind::ToShielded, "move-2", &[("a1", C, 2 * C)]);
    to_shielded.state = State::Done;
    w.moves = vec![to_core, to_shielded];
    w.withdrawals.push(withdrawal(9, 2 * C * 1_000_000));
    w.from_shielded.push(unshield(3, "p1", C));
    let first = w.incoming();
    assert_eq!(first.len(), 4);
    // The stored records, as JSON, read back by the next process.
    let moves: Vec<MoveRecord> = (w.moves.iter())
        .map(|m| serde_json::from_str(&serde_json::to_string(m).unwrap()).unwrap())
        .collect();
    let from_shielded: Vec<FromShieldedRecord> = (w.from_shielded.iter())
        .map(|r| serde_json::from_str(&serde_json::to_string(r).unwrap()).unwrap())
        .collect();
    let restarted = Wallet {
        moves,
        from_shielded,
        ..w.clone()
    };
    assert_eq!(restarted.incoming(), first);
}

/// One transfer's life in every order the engine can see its steps in:
/// at each step Home's total (the balances and what is on its way) is at
/// least what the wallet held less the transfer's fees, never a dip; where
/// a balance lags the engine's evidence the transfer may be counted twice
/// more at most (the source's cache not caught up with a proved move, and
/// the destination already showing it); once each balance reflects
/// everything the total is exactly what was held less the fees.
#[test]
fn balances_plus_incoming_never_dip_across_a_transfer() {
    type Step = fn(&mut Wallet);
    struct Route {
        name: &'static str,
        start: fn() -> Wallet,
        /// Steps that may come in either order, then the last one.
        racing: Vec<Step>,
        last: Step,
        /// Fees in duffs, paid once the source dropped.
        fees: u64,
    }
    const HELD: u64 = 8 * C * 1_000_000;
    let amount = HELD - FEE;
    let payout = amount / C - CORE_FEE;
    let routes = vec![
        Route {
            name: "platform to core",
            start: || {
                let mut w = Wallet::new();
                w.cache = snap(&[("a0", HELD)]);
                w.moves
                    .push(mv(MoveKind::ToCore, "m", &[("a0", HELD - FEE, HELD)]));
                w
            },
            racing: vec![|w| w.cache = snap(&[]), |w| w.moves[0].state = State::Done],
            last: |w| {
                let duffs = (HELD - FEE) / C - CORE_FEE;
                w.unlocks.push(unlock(1, duffs));
                w.core += duffs;
            },
            fees: HELD / C - payout,
        },
        Route {
            name: "platform to shielded",
            start: || {
                let mut w = Wallet::new();
                w.cache = snap(&[("a0", HELD)]);
                w.moves
                    .push(mv(MoveKind::ToShielded, "m", &[("a0", HELD - FEE, HELD)]));
                w
            },
            racing: vec![
                |w| w.cache = snap(&[]),
                |w| w.moves[0].state = State::Done,
                // A pass finds the note, perhaps before the move reads done.
                |w| w.shielded += HELD - FEE,
            ],
            last: |w| w.arrived = true,
            fees: FEE / C,
        },
        Route {
            name: "shielded to platform",
            start: || {
                let mut w = Wallet::new();
                w.shielded = HELD;
                w
            },
            racing: vec![
                // The library holds the notes and the record is armed.
                |w| {
                    w.shielded = 0;
                    w.from_shielded.push(unshield(1, "p1", HELD - FEE));
                },
                // The library's pass sees the rise on Platform.
                |w| {
                    if w.from_shielded.is_empty() {
                        return;
                    }
                    w.cache = snap(&[("p1", HELD - FEE)]);
                },
                // The artifact reads executed.
                |w| {
                    if let Some(r) = w.from_shielded.first_mut() {
                        r.state = State::Done;
                        r.unseen = r.credits;
                    }
                },
            ],
            // The artifact reads executed, if it had not, and the engine's
            // proved read sees the rise.
            last: |w| {
                let r = &mut w.from_shielded[0];
                r.state = State::Done;
                r.unseen = 0;
                w.baseline = Some(snap(&[("p1", HELD - FEE)]));
                w.cache = snap(&[("p1", HELD - FEE)]);
            },
            fees: FEE / C,
        },
        Route {
            name: "shielded to core",
            start: || {
                let mut w = Wallet::new();
                w.shielded = HELD;
                w
            },
            racing: vec![|w| {
                w.shielded = 0;
                w.withdrawals.push(withdrawal(1, HELD - FEE));
            }],
            last: |w| {
                let duffs = (HELD - FEE) / C - CORE_FEE;
                w.unlocks.push(unlock(1, duffs));
                w.core += duffs;
            },
            fees: HELD / C - ((HELD - FEE) / C - CORE_FEE),
        },
    ];
    for route in routes {
        let start = (route.start)();
        let held = start.total();
        assert_eq!(held, HELD / C, "{}", route.name);
        let n = route.racing.len();
        let mut orders: Vec<Vec<usize>> = vec![Vec::new()];
        for _ in 0..n {
            orders = (orders.into_iter())
                .flat_map(|o| {
                    (0..n)
                        .filter(|i| !o.contains(i))
                        .map(|i| [o.clone(), vec![i]].concat())
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        for order in orders {
            let mut w = start.clone();
            for &i in &order {
                (route.racing[i])(&mut w);
                w.read();
                assert!(
                    w.total() >= held - route.fees,
                    "{}: {order:?} dips to {} below {}",
                    route.name,
                    w.total(),
                    held - route.fees
                );
                assert!(w.total() <= held + 2 * held, "{}: {order:?}", route.name);
            }
            (route.last)(&mut w);
            w.read();
            assert_eq!(w.total(), held - route.fees, "{}: {order:?}", route.name);
            assert!(w.incoming().is_empty(), "{}: {order:?}", route.name);
        }
    }
}

/// Review finding 1: an unshield that landed long ago is not listed again
/// when a later move leaves its address (the baseline of a pending move's
/// inputs stays as it was, the cache falls): once a read saw it land, it is
/// marked, and only the move is on its way.
#[test]
fn a_landed_unshield_is_not_listed_again_when_its_address_is_spent() {
    let mut w = Wallet::new();
    let landed = 5 * C * 1_000_000;
    let mut r = unshield(1, "x", landed);
    (r.state, r.unseen) = (State::Done, 0);
    w.from_shielded.push(r);
    w.baseline = Some(snap(&[("x", landed)]));
    w.cache = snap(&[("x", landed)]);
    assert!(w.read().is_empty());
    let moved = 2 * C * 1_000_000;
    w.moves
        .push(mv(MoveKind::ToCore, "move-1", &[("x", moved, landed)]));
    w.cache = snap(&[("x", landed - moved - FEE)]);
    assert_eq!(w.ids(), ["move-1"]);
    // A restart: the mark is durable.
    let restarted = w.clone();
    assert_eq!(restarted.ids(), ["move-1"]);
}

/// A held shield failed by height and its exit to Core sign the same
/// inputs at the same nonces: at most one executes, so one is listed, the
/// newest while neither is done, then the one settled done.
#[test]
fn an_exit_beside_a_held_shield_is_listed_once() {
    let mut w = Wallet::new();
    let before = 4 * C * 1_000_000;
    let mut held = mv(
        MoveKind::ToShielded,
        "shield",
        &[("a0", before - FEE, before)],
    );
    (held.state, held.can_land) = (State::Failed, true);
    let mut exit = mv(MoveKind::ToCore, "exit", &[("a0", before - FEE, before)]);
    exit.at = AT + 60;
    w.moves = vec![held, exit];
    w.cache = snap(&[]);
    let listed = w.incoming();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].id.as_str(), listed[0].to), ("exit", Pool::Core));
    // The shield executed: evidence settles it done and the exit failed.
    w.moves[0].state = State::Done;
    (w.moves[1].state, w.moves[1].can_land) = (State::Failed, false);
    let listed = w.incoming();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].to),
        ("shield", Pool::Shielded)
    );
}

/// Review finding 3: a move failed by height may still execute; once the
/// cache shows its inputs fallen it is listed, before a proof settles it.
#[test]
fn a_move_failed_by_height_is_listed_once_the_cache_shows_it_gone() {
    let mut w = Wallet::new();
    let before = 4 * C * 1_000_000;
    let mut m = mv(MoveKind::ToCore, "move-1", &[("a0", before - FEE, before)]);
    (m.state, m.can_land) = (State::Failed, true);
    w.moves.push(m);
    w.cache = snap(&[("a0", before)]);
    assert!(w.ids().is_empty(), "the cache still holds it");
    w.cache = snap(&[]);
    assert_eq!(w.ids(), ["move-1"]);
}

/// Review finding 2: an own withdrawal row may still pay only while its
/// spend's artifact stands: a spend refused before its artifact was
/// written, or released unsent, has none, and its notes are back.
#[test]
fn a_withdrawal_with_no_artifact_never_pays() {
    use dw_appdb::dispatch::{ArtifactOrigin, ArtifactStatus, ShieldedArtifact};
    let id = [3; 32];
    let artifact = |status| ShieldedArtifact {
        activity: id,
        origin: ArtifactOrigin::Dispatched,
        st_hash: None,
        kind: None,
        anchor: None,
        identity_id: None,
        status,
        disposition: None,
        acked: false,
        at: 0,
        selected: Vec::new(),
        published: Vec::new(),
        source_account: 0,
    };
    let may = |confirmed, artifacts: Option<&[ShieldedArtifact]>| {
        shielded_kept::may_still_pay(confirmed, &id, artifacts)
    };
    assert!(may(true, Some(&[])), "confirmed");
    assert!(may(false, None), "no journal read: it may");
    assert!(!may(false, Some(&[])), "no artifact: refused or released");
    let other = ShieldedArtifact {
        activity: [4; 32],
        ..artifact(ArtifactStatus::Registered)
    };
    assert!(!may(false, Some(&[other])));
    for (status, pays) in [
        (ArtifactStatus::Registered, true),
        (ArtifactStatus::Unresolved { unrecorded: false }, true),
        (ArtifactStatus::Executed, true),
        (ArtifactStatus::NotExecuted, false),
        (ArtifactStatus::Archived, false),
    ] {
        assert_eq!(may(false, Some(&[artifact(status)])), pays, "{status:?}");
    }
}

/// Review nit A: a held move to Core beside its cancel (a send to the
/// wallet's own Platform address, newer, at the same inputs and nonces):
/// the move is listed while neither is settled, so its payout is not
/// missing if it is the one that executed.
#[test]
fn a_held_move_beside_its_cancel_stays_listed() {
    let mut w = Wallet::new();
    let before = 4 * C * 1_000_000;
    let mut held = mv(MoveKind::ToCore, "held", &[("a0", before - FEE, before)]);
    (held.state, held.can_land) = (State::Failed, true);
    let mut cancel = mv(
        MoveKind::Transfer,
        "cancel",
        &[("a0", before - FEE, before)],
    );
    cancel.at = AT + 60;
    w.moves = vec![held, cancel];
    w.cache = snap(&[]);
    assert_eq!(w.ids(), ["held"]);
    // The cancel executed: evidence settles it done and the move failed.
    w.moves[1].state = State::Done;
    (w.moves[0].state, w.moves[0].can_land) = (State::Failed, false);
    assert!(w.ids().is_empty());
}

/// #2688: a move made for a gift card payment is arriving until the coin
/// list may spend its payout: not while the unlock is unmined and not known
/// as the wallet's own. Of two orders of one amount each has its own move.
#[test]
fn a_purchase_move_arrives_once_its_payout_can_be_spent() {
    let link = |order: &str| PurchaseLink {
        purchase: PurchaseIntent {
            provider: "piggy".into(),
            order: order.into(),
            duffs: 1_990_000,
        }
        .into(),
        script: hex::encode(core().as_bytes()),
        credits: 2 * C * 1_000_000,
        at: AT,
        scanned: None,
    };
    let links = HashMap::from([([1; 32], link("a")), ([2; 32], link("b"))]);
    let mut withdrawals: Vec<OwnWithdrawal> = [3, 1, 2]
        .map(|n| withdrawal(n, 2 * C * 1_000_000))
        .into_iter()
        .collect();
    withdrawals[0].credits = 5 * C * 1_000_000;
    withdrawals[0].duffs = 5_000_000;
    withdrawals[2].at = AT + 1;
    let read = |unlocks: Vec<(Unlock, Standing)>, own: &[u8]| -> Vec<(bool, String)> {
        let own = (own.iter())
            .map(|n| Txid::from_byte_array([*n; 32]))
            .collect();
        let sent = (dashcore::Network::Testnet, &[][..]);
        purchase_moves(&[], &withdrawals, (unlocks, &own), &links, sent)
            .into_iter()
            .map(|(purchase, made)| {
                assert_eq!((made.duffs, made.brings), (1_990_000, 2_000_000 - CORE_FEE));
                (made.arriving, purchase.order.clone())
            })
            .collect()
    };
    let of = |arriving: [bool; 2]| {
        let orders = [order_hash("piggy", "a"), order_hash("piggy", "b")];
        arriving.into_iter().zip(orders).collect::<Vec<_>>()
    };
    let paid = |n: u8| unlock(n, 2_000_000 - CORE_FEE);
    assert_eq!(read(vec![], &[]), of([true, true]));
    let unmined = vec![(paid(1), Standing::Minable)];
    assert_eq!(read(unmined.clone(), &[]), of([true, true]));
    assert_eq!(read(unmined, &[1]), of([false, true]));
    let settled = vec![(paid(1), Standing::Settled)];
    assert_eq!(read(settled, &[]), of([false, true]));
    let both = vec![(paid(1), Standing::Settled), (paid(2), Standing::Settled)];
    assert_eq!(read(both, &[]), of([false, false]));
    // Mined, by its block's time, a day before this device said it was made.
    let mut early = paid(1);
    early.time = Some(AT - 86_400);
    let settled = vec![(early, Standing::Settled)];
    assert_eq!(read(settled, &[]), of([false, true]));
}

/// Of a move's equal parts the one payout that is in is the oldest's,
/// whatever order the records are read in.
#[test]
fn one_payout_of_equal_parts_is_the_oldest_ones() {
    let credits = 2 * C * 1_000_000;
    let part = |at| {
        let purchase = PurchaseIntent {
            provider: "payment".into(),
            order: "alone".into(),
            duffs: 3_000_000,
        };
        PurchaseLink::of_step(purchase.into(), &core(), credits, at)
    };
    let (older, newer) = (AT, AT + 2 * 86_400);
    let links = HashMap::from([([1; 32], part(newer)), ([2; 32], part(older))]);
    let mut withdrawals = vec![withdrawal(1, credits), withdrawal(2, credits)];
    (withdrawals[0].at, withdrawals[1].at) = (newer, older);
    let mut paid = unlock(1, 2_000_000 - CORE_FEE);
    paid.time = Some(newer + 60);
    let unlocks = (vec![(paid, Standing::Settled)], &HashSet::new());
    let sent = (dashcore::Network::Testnet, &[][..]);
    let read: Vec<(u64, bool)> = purchase_moves(&[], &withdrawals, unlocks, &links, sent)
        .into_iter()
        .map(|(_, made)| (made.at, made.arriving))
        .collect();
    assert_eq!(read, [(older, false), (newer, true)]);
}

/// Home's list leaves out a payment's move whose Dash is in, though its block's
/// time is a day before this device said it was made. Of one made for no
/// payment the clock decides: its address may have been paid before.
#[test]
fn a_payments_move_that_is_in_is_not_listed_whatever_the_clock_said() {
    let mut w = Wallet::new();
    w.withdrawals = vec![withdrawal(1, 2 * C * 1_000_000)];
    let mut paid = unlock(1, 2_000_000 - CORE_FEE);
    paid.time = Some(AT - 86_400);
    w.unlocks = vec![paid];
    assert_eq!(w.incoming().len(), 1);
    w.linked = HashSet::from([[1; 32]]);
    assert!(w.incoming().is_empty());
}

/// Parts recorded in the same second are paid in the same order at each read.
#[test]
fn equal_parts_of_one_second_are_paid_in_one_order() {
    let (one, two) = (withdrawal(1, C), withdrawal(2, C));
    for given in [[one.clone(), two.clone()], [two, one]] {
        let (sorted, awaited) = oldest_first(&given, |_| true);
        assert_eq!(
            sorted.iter().map(|w| w.id).collect::<Vec<_>>(),
            [[1; 32], [2; 32]]
        );
        assert!(awaited.iter().all(|a| a.at.is_none()));
    }
}

/// A move with no known height may be paid at any: it stands for all.
#[test]
fn payments_are_looked_for_from_the_least_height_on() {
    let above = |heights: &[Option<u32>]| payments_above(heights.iter().copied());
    assert_eq!(above(&[]), None);
    assert_eq!(above(&[Some(9), Some(7), Some(8)]), Some(Some(7)));
    assert_eq!(above(&[Some(9), None, Some(8)]), Some(None));
}

/// A damaged record stops its payment for a day, one with no date for good.
#[test]
fn a_damaged_record_with_no_date_stops_for_good() {
    assert!(still_stops(AT, AT + DAMAGED_STOPS_SECS - 1));
    assert!(!still_stops(AT, AT + DAMAGED_STOPS_SECS));
    assert!(still_stops(0, AT));
}

/// A link that reads but names no address is damaged where the withdrawal has
/// no row of its own, which would name it.
#[test]
fn a_link_to_no_address_is_damaged_without_a_row() {
    let of = |script: &str, kept: &[[u8; 32]]| {
        let link = serde_json::json!({
            "purchase": {"order": "o", "duffs": 1},
            "script": script, "credits": 1, "at": AT,
        });
        let key = format!("{PURCHASE_PREFIX}o:{}", hex::encode([1; 32]));
        let (links, damaged) = links_of(vec![(key, Some(link.to_string()))], "o");
        assert!(damaged.is_empty() && links.len() == 1);
        assert!(unfollowed(&links, "another", &HashSet::new()).is_empty());
        unfollowed(&links, "o", &kept.iter().copied().collect())
    };
    let named = hex::encode(core().as_bytes());
    assert!(of(&named, &[]).is_empty());
    for script in ["", "6a", "zz"] {
        assert_eq!(of(script, &[]), [Some([1; 32])], "{script}");
        assert!(of(script, &[[1; 32]]).is_empty(), "{script}");
    }
}

/// A block above the best ChainLock may still be replaced.
#[test]
fn a_moves_height_is_no_higher_than_the_best_chainlock() {
    assert_eq!(settled_height(Some(1_000), Some(998)), Some(998));
    assert_eq!(settled_height(Some(1_000), Some(1_001)), Some(1_000));
    assert_eq!(settled_height(Some(1_000), None), None);
    assert_eq!(settled_height(None, Some(1_000)), None);
}

/// A payment of the same amount in a later block than the chain was settled
/// to when the move was recorded, or in none, may be the one it was made for:
/// to one payee or to several in all. Whatever this device's clock said.
#[test]
fn a_moves_payment_may_have_been_sent() {
    const SETTLED: u32 = 1_000;
    let sent = |out: u64, outputs: &[u64], height: Option<u32>| Outgoing {
        out: Some(out),
        outputs: outputs.to_vec(),
        height,
    };
    for (sent, may) in [
        (sent(1_000, &[1_000, 50], Some(SETTLED + 1)), true),
        (sent(1_000, &[400, 600, 50], Some(SETTLED + 1)), true),
        // To an address of the wallet's own.
        (sent(0, &[1_000], Some(SETTLED + 1)), true),
        (sent(1_000, &[1_000], None), true),
        (sent(1_000, &[1_000], Some(SETTLED)), false),
        (sent(1_001, &[1_001], Some(SETTLED + 1)), false),
        (sent(1_001, &[1_001], None), false),
    ] {
        assert_eq!(sent.may_be(1_000, Some(SETTLED)), may, "{sent:?}");
    }
    // Recorded with no height: any payment of the amount may be it.
    assert!(sent(1_000, &[1_000], Some(1)).may_be(1_000, None));
    assert!(!sent(1_001, &[1_001], Some(1)).may_be(1_000, None));
    assert!(Outgoing::unread().may_be(1_000, Some(SETTLED)));
}
