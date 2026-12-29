//! An in-app close that must not cut what runs (`Engine::close_network_unless_busy`)
//! against a real session: an operation admitted before the check that
//! becomes busy during the drain refuses the close, and the session goes
//! on unchanged.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::SweepDestination;
use super::sweep_tests::{
    HANG_GUARD, ReleaseOnDrop, hook, move_quote, pause_at, reached, spawn_move, spend_grant, within,
};
use crate::coins::{GATE_HOLDS, GateHolds, TestPause};
use crate::platform::lease::session_tests::{Fixture, fixture};
use crate::platform::{FlowKind, LeaseStateView};
use crate::{CloseRefused, DashNetwork, NetworkSession};

const COIN: u64 = 100_000_000;

/// What the app's check finds: flows holding a live lease, mixing, and
/// `broadcasts` (the app's count of broadcasts not yet returned).
#[derive(Debug, Default, PartialEq)]
struct Busy {
    flows: usize,
    mixing: bool,
    broadcast: bool,
}

fn busy(
    broadcasts: Arc<AtomicUsize>,
) -> impl Fn(&NetworkSession) -> Option<Busy> + Send + Sync + 'static {
    move |s| {
        let flows = (s.leases().unwrap().iter())
            .filter(|l| {
                !matches!(
                    l.state,
                    LeaseStateView::Revoked { .. } | LeaseStateView::Ended
                )
            })
            .count();
        let busy = Busy {
            flows,
            mixing: s.mixing_busy(),
            broadcast: broadcasts.load(Ordering::SeqCst) > 0,
        };
        (busy != Busy::default()).then_some(busy)
    }
}

/// The close, on its own thread, refused or not.
fn close(f: &Fixture, broadcasts: &Arc<AtomicUsize>) -> Result<bool, CloseRefused<Busy>> {
    let busy = busy(Arc::clone(broadcasts));
    f.engine.block_on(
        f.engine
            .close_network_unless_busy(DashNetwork::Regtest, HANG_GUARD, busy),
    )
}

/// Waits until the close is draining.
fn draining(f: &Fixture, drains: usize) {
    until(
        || f.session.gate.drains() == drains,
        "the close never drained",
    );
}

/// Polls `done` until it holds; a run that passes [`HANG_GUARD`] hangs.
fn until(done: impl Fn() -> bool, what: &str) {
    let guard = std::time::Instant::now() + HANG_GUARD;
    while !done() {
        assert!(
            std::time::Instant::now() < guard,
            "hang guard: {what} in {HANG_GUARD:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The session is the open one, admits operations and kept its wallet.
fn unchanged(f: &Fixture) {
    let open = f.engine.block_on(f.engine.session(&DashNetwork::Regtest));
    assert!(open.is_some_and(|s| Arc::ptr_eq(&s, &f.session)));
    assert!(f.session.is_open());
    assert!(f.session.try_enter().is_ok());
    within(f, f.session.wallet(&f.wallet)).unwrap();
}

fn refused_busy(r: Result<bool, CloseRefused<Busy>>, expected: Busy) {
    match r {
        Err(CloseRefused::Busy(b)) => assert_eq!(b, expected),
        other => panic!("{other:?}"),
    }
}

/// Mixing admitted before the check, waiting before it sets its flag: the
/// close waits for it, sees it mixing and is refused.
#[test]
fn a_mixing_start_admitted_before_the_check_refuses_the_close() {
    let f = fixture(false);
    f.enable_coinjoin();
    for n in 1..=4 {
        f.credit_coinjoin(n, COIN);
    }
    hook(&f, 500, &[]);
    let read = pause_at(&f, |h, p| h.start_after_read = Some(p));
    let _release = ReleaseOnDrop(vec![Arc::clone(&read)]);
    let starting = {
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        (f.session.rt).spawn(async move { s.start_mixing(w).await })
    };
    reached(&read);
    let broadcasts = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let closing = scope.spawn(|| close(&f, &broadcasts));
        draining(&f, 1);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!closing.is_finished(), "the close waits for the start");
        read.release.notify_one();
        refused_busy(
            closing.join().unwrap(),
            Busy {
                mixing: true,
                ..Busy::default()
            },
        );
    });
    within(&f, async { starting.await.unwrap() }).unwrap();
    assert!(f.session.coinjoin.is_mixing(&f.wallet));
    unchanged(&f);
}

/// A flow admitted before the check, waiting before its lease: the close
/// waits for it, sees the lease and is refused; the flow keeps its lease.
#[test]
fn a_flow_admitted_before_the_check_refuses_the_close() {
    let f = fixture(false);
    let grant = f.platform_op(0, 1_000);
    let admitted = pause_at(&f, |h, p| h.flow_admitted = Some(p));
    let _release = ReleaseOnDrop(vec![Arc::clone(&admitted)]);
    let flowing = {
        let (s, w) = (Arc::clone(&f.session), f.wallet);
        (f.session.rt).spawn(async move {
            s.begin_flow(w, FlowKind::ContactRequest, vec![grant], None)
                .await
        })
    };
    reached(&admitted);
    let broadcasts = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let closing = scope.spawn(|| close(&f, &broadcasts));
        draining(&f, 1);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!closing.is_finished(), "the close waits for the flow");
        admitted.release.notify_one();
        refused_busy(
            closing.join().unwrap(),
            Busy {
                flows: 1,
                ..Busy::default()
            },
        );
    });
    f.engine.block_on(flowing).unwrap().unwrap();
    let leases = f.session.leases().unwrap();
    assert!(
        matches!(leases[..], [ref l] if !matches!(l.state, LeaseStateView::Revoked { .. } | LeaseStateView::Ended))
    );
    unchanged(&f);
}

/// A broadcast started before the check refuses the close at once and
/// returns its result; one asked for while the close drains waits for the
/// decision, refuses it, and then runs on the session it started on.
#[test]
fn a_broadcast_started_before_the_decision_refuses_the_close() {
    let f = fixture(false);
    for n in 1..=4 {
        f.credit_coinjoin(n, COIN);
    }
    let wire = hook(&f, 500, &[]);
    let broadcasts = Arc::new(AtomicUsize::new(0));

    // Started (the app counts it, then the engine admits it) before the check.
    let before = pause_at(&f, |h, p| h.before_broadcast = Some((0, p)));
    let _release = ReleaseOnDrop(vec![Arc::clone(&before)]);
    broadcasts.fetch_add(1, Ordering::SeqCst);
    let moving = spawn_move(&f);
    reached(&before);
    refused_busy(
        close(&f, &broadcasts),
        Busy {
            broadcast: true,
            ..Busy::default()
        },
    );
    assert_eq!(f.session.gate.drains(), 0, "refused by the first check");
    before.release.notify_one();
    let moved = f.engine.block_on(moving).unwrap().unwrap();
    broadcasts.fetch_sub(1, Ordering::SeqCst);
    assert_eq!((moved.txids.len(), wire.txs().len()), (1, 1));
    unchanged(&f);

    // Asked for while the close drains an operation admitted earlier.
    f.credit_coinjoin(9, COIN);
    let wire = hook(&f, 500, &[]);
    // Read before the pause: the plan is an operation of its own.
    let (quote, grant) = (move_quote(&f), spend_grant(&f));
    let held = Arc::new(TestPause::default());
    let _release = ReleaseOnDrop(vec![Arc::clone(&held)]);
    let earlier = {
        let (s, held) = (Arc::clone(&f.session), Arc::clone(&held));
        (f.session.rt).spawn(async move {
            let _op = s.enter().await.unwrap();
            held.mark_reached();
            held.release.notified().await;
        })
    };
    reached(&held);
    std::thread::scope(|scope| {
        let closing = scope.spawn(|| close(&f, &broadcasts));
        draining(&f, 1);
        broadcasts.fetch_add(1, Ordering::SeqCst);
        let moving = {
            let (s, w) = (Arc::clone(&f.session), f.wallet);
            (f.session.rt).spawn(async move {
                s.move_mixed_coins(w, SweepDestination::Wallet, quote, grant)
                    .await
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            wire.txs().is_empty(),
            "the broadcast waits for the decision"
        );
        held.release.notify_one();
        refused_busy(
            closing.join().unwrap(),
            Busy {
                broadcast: true,
                ..Busy::default()
            },
        );
        let moved = f.engine.block_on(moving).unwrap().unwrap();
        broadcasts.fetch_sub(1, Ordering::SeqCst);
        assert_eq!((moved.txids.len(), wire.txs().len()), (1, 1));
    });
    f.engine.block_on(earlier).unwrap();
    unchanged(&f);
}

/// Nothing busy: the close commits, and an operation that waited on the
/// pause is refused.
#[test]
fn an_idle_session_closes_and_refuses_what_waited() {
    let f = fixture(false);
    let held = Arc::new(TestPause::default());
    let _release = ReleaseOnDrop(vec![Arc::clone(&held)]);
    let earlier = {
        let (s, held) = (Arc::clone(&f.session), Arc::clone(&held));
        (f.session.rt).spawn(async move {
            let _op = s.enter().await.unwrap();
            held.mark_reached();
            held.release.notified().await;
        })
    };
    reached(&held);
    let broadcasts = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let closing = scope.spawn(|| close(&f, &broadcasts));
        draining(&f, 1);
        let late = {
            let s = Arc::clone(&f.session);
            (f.session.rt).spawn(async move { s.enter().await.is_err() })
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!late.is_finished(), "waits on the pause");
        held.release.notify_one();
        assert!(matches!(closing.join().unwrap(), Ok(true)));
        assert!(
            f.engine.block_on(late).unwrap(),
            "refused once the close committed"
        );
    });
    f.engine.block_on(earlier).unwrap();
    assert!(!f.session.is_open());
    assert!(
        f.engine
            .block_on(f.engine.session(&DashNetwork::Regtest))
            .is_none()
    );
}

/// A mixing start, funded, spawned on the session; `entering` holds it
/// in the gate before it is admitted. The gate's holds are the start's
/// alone: no other operation entering the gate meanwhile takes them.
fn held_mixing_start(
    f: &Fixture,
) -> (
    Arc<TestPause>,
    Arc<GateHolds>,
    tokio::task::JoinHandle<Result<(), crate::EngineError>>,
) {
    f.enable_coinjoin();
    for n in 1..=4 {
        f.credit_coinjoin(n, COIN);
    }
    hook(f, 500, &[]);
    let holds = Arc::new(GateHolds::default());
    let entering = gate_pause(&holds.entering);
    let starting = {
        let (s, w, h) = (Arc::clone(&f.session), f.wallet, Arc::clone(&holds));
        (f.session.rt).spawn(GATE_HOLDS.scope(h, async move { s.start_mixing(w).await }))
    };
    reached(&entering);
    (entering, holds, starting)
}

fn gate_pause(slot: &std::sync::Mutex<Option<Arc<TestPause>>>) -> Arc<TestPause> {
    let pause = Arc::new(TestPause::default());
    *slot.lock().unwrap() = Some(Arc::clone(&pause));
    pause
}

/// Waits until the close sealed the gate and ended its pause.
fn sealed(f: &Fixture) {
    until(
        || f.session.gate.is_closed() && f.session.gate.pause_ended(),
        "the close never sealed",
    );
}

/// The held mixing start was refused, and mixing never started.
fn refused_start(f: &Fixture, starting: tokio::task::JoinHandle<Result<(), crate::EngineError>>) {
    let started = f.engine.block_on(starting).unwrap();
    assert!(
        started.is_err(),
        "admitted on a sealed session: {started:?}"
    );
    assert!(!f.session.coinjoin.is_mixing(&f.wallet));
    assert!(
        (f.session.coinjoin.mixers().get(&f.wallet)).is_none_or(|m| m.task.is_none()),
        "its loop was spawned"
    );
    assert!(!f.session.is_open());
}

/// Row 74 r2 M1: an entrant past the gate's closed check when the switch
/// pauses, admitted after both checks passed and before the commit, reads
/// the pause and the seal on either side of the commit. It is refused, and
/// the mixing start it carries neither sets the flag nor spawns its loop.
#[test]
fn an_entrant_admitted_across_the_commit_is_refused() {
    let f = fixture(false);
    let (entering, holds, starting) = held_mixing_start(&f);
    let between = gate_pause(&holds.between_loads);
    let checked = gate_pause(&f.session.gate.hold_before_sessions);
    let broadcasts = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        // In the scope: a failed assert frees the close before the scope
        // joins it.
        let _release = ReleaseOnDrop(vec![
            Arc::clone(&entering),
            Arc::clone(&between),
            Arc::clone(&checked),
        ]);
        let closing = scope.spawn(|| close(&f, &broadcasts));
        until(
            || checked.reached.load(Ordering::SeqCst) || closing.is_finished(),
            "the close never reached its sessions",
        );
        assert!(
            checked.reached.load(Ordering::SeqCst),
            "the close ended before its sessions: {:?}",
            closing.join().unwrap()
        );
        assert_eq!(f.session.gate.drains(), 1, "both checks passed");
        // Admitted now. Reading the seal first, it would wait between its
        // loads; it reads the pause, which is still there, and backs off.
        let backoffs = || holds.backed_off.load(Ordering::SeqCst);
        let before = backoffs();
        entering.release.notify_one();
        // Whichever it does first; the bound only ends a test that hangs.
        let deadline = std::time::Instant::now() + HANG_GUARD;
        let backed_off = loop {
            if backoffs() > before {
                break true;
            }
            if between.reached.load(Ordering::SeqCst) {
                break false;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "hang guard: the entrant neither backed off nor reached its last load"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(
            backed_off,
            "the entrant read the seal before the pause, and waits between its loads"
        );
        checked.release.notify_one();
        sealed(&f);
        between.release.notify_one();
        assert!(matches!(closing.join().unwrap(), Ok(true)));
    });
    holds.between_loads.lock().unwrap().take();
    refused_start(&f, starting);
}

/// Row 74 r2 M1: an entrant past the gate's closed check when the switch
/// pauses, admitted only once the commit sealed the gate and ended the
/// pause, is refused.
#[test]
fn an_entrant_admitted_after_the_commit_is_refused() {
    let f = fixture(false);
    let (entering, _holds, starting) = held_mixing_start(&f);
    let broadcasts = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        // In the scope: a failed assert frees the close before the scope
        // joins it.
        let _release = ReleaseOnDrop(vec![Arc::clone(&entering)]);
        let closing = scope.spawn(|| close(&f, &broadcasts));
        sealed(&f);
        assert_eq!(f.session.gate.drains(), 1, "both checks passed");
        // Its read lock keeps the session's close at the gate meanwhile.
        entering.release.notify_one();
        assert!(matches!(closing.join().unwrap(), Ok(true)));
    });
    refused_start(&f, starting);
}
