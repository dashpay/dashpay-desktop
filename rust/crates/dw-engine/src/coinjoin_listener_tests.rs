//! The CoinJoin queue listener against a mock masternode: what it holds is
//! bounded, and it reconnects after a frame past the bound.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use dw_coinjoin::messages::Queue;
use dw_coinjoin::queue::QueueVerdict;
use dw_p2p::commands::DSQUEUE;
use dw_p2p::testing::{MockConn, MockPeer};
use dw_p2p::{PeerEntry, PeerPicker};

use super::now_secs;
use crate::platform::lease::session_tests::{Fixture, fixture};

const MASTERNODE: [u8; 32] = [1; 32];
/// More than loopback's socket buffers hold.
const FLOOD_BYTES: usize = 64 << 20;
const TIME_LIMIT: Duration = Duration::from_secs(180);

fn queue(denom: u32, signature: usize) -> Vec<u8> {
    Queue {
        denom,
        pro_tx_hash: MASTERNODE,
        time: now_secs() as i64,
        ready: false,
        signature: vec![0; signature],
    }
    .encode()
}

/// Sends an ordinary queue until the listener checked one: the first can
/// arrive before it subscribed.
async fn assert_listens(f: &Fixture, conn: &mut MockConn) {
    let verdicts = &f.session.coinjoin.queue_verdicts;
    verdicts.lock().unwrap().clear();
    for _ in 0..300 {
        conn.send(DSQUEUE, &queue(4, 96)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // The listed masternode's queue reached the signature check.
        if verdicts
            .lock()
            .unwrap()
            .contains(&QueueVerdict::BadSignature)
        {
            return;
        }
    }
    panic!("the listener handled no queue");
}

/// The limit is the test thread's own clock: a blocked runtime runs no
/// timer.
#[test]
fn the_queue_listener_is_bounded_and_reconnects() {
    let (done, finished) = mpsc::channel();
    let test = std::thread::spawn(move || {
        bounded_and_reconnects();
        let _ = done.send(());
    });
    if finished.recv_timeout(TIME_LIMIT) == Err(mpsc::RecvTimeoutError::Timeout) {
        panic!("the listener test did not finish within {TIME_LIMIT:?}");
    }
    if let Err(panic) = test.join() {
        std::panic::resume_unwind(panic);
    }
}

fn bounded_and_reconnects() {
    let f = fixture(false);
    let coinjoin = &f.session.coinjoin;
    let peer = f
        .engine
        .block_on(MockPeer::bind(dashcore::Network::Regtest))
        .unwrap();
    *coinjoin.picker.lock().unwrap() = PeerPicker::new(vec![PeerEntry {
        pro_tx_hash: MASTERNODE,
        service: Some(peer.addr()),
        operator_public_key: [2; 48],
        is_valid: true,
        is_evonode: false,
    }]);
    coinjoin.set_mixing_for_test(f.wallet, true);
    f.session.ensure_queue_listener();
    let accept = || async {
        tokio::time::timeout(Duration::from_secs(30), peer.accept())
            .await
            .expect("the listener did not connect")
            .unwrap()
    };
    let mut conn = f.engine.block_on(accept());
    f.engine.block_on(assert_listens(&f, &mut conn));

    // The listener waits at the gate, so nothing leaves its stream.
    let gate = f.engine.block_on(coinjoin.listener_gate.lock());
    let frame = queue(0, 800);
    let frames = FLOOD_BYTES / frame.len();
    let sent = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    f.engine.block_on(async {
        let flood = async {
            while sent.load(Ordering::SeqCst) < frames && !stop.load(Ordering::SeqCst) {
                conn.send(DSQUEUE, &frame).await.unwrap();
                sent.fetch_add(1, Ordering::SeqCst);
            }
        };
        let stalled = async {
            let mut last = usize::MAX;
            while last != sent.load(Ordering::SeqCst) {
                last = sent.load(Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            stop.store(true, Ordering::SeqCst);
            drop(gate);
        };
        tokio::join!(flood, stalled);
    });
    let sent = sent.into_inner();
    assert!(sent < frames, "the listener took all {sent} queues");
    f.engine.block_on(assert_listens(&f, &mut conn));

    // A frame past the byte bound ends the connection; the next one works.
    f.engine
        .block_on(conn.send(DSQUEUE, &queue(4, 64 << 10)))
        .unwrap();
    let mut conn = f.engine.block_on(accept());
    f.engine.block_on(assert_listens(&f, &mut conn));
    coinjoin.set_mixing_for_test(f.wallet, false);
}
