//! The reads a sheet waits on end within `bounded_read::READ_BUDGET`, against
//! a DAPI node that takes the request and never answers, with no SDK attempt
//! deadline: what a phone's dead socket or a proof waiting for SPV looks like
//! to the caller. Nor does a close wait for one that only refreshes the
//! screen.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dpp::prelude::Identifier;
use zeroize::Zeroizing;

use super::registration_flow::b58;
use super::runtime::guard;
use crate::{DashNetwork, Engine, ImportOptions, NetworkSession, SessionOptions, WalletId};

/// A DAPI address that accepts connections and never answers on them, and
/// how many it took.
fn silent_dapi() -> (String, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let taken = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&taken);
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    (format!("http://{address}"), taken)
}

struct Silent {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
    taken: Arc<AtomicUsize>,
}

impl Silent {
    fn new() -> Self {
        let dir = dw_testutil::private_tempdir();
        let (dapi, taken) = silent_dapi();
        let events = Arc::new(super::journal_tests::Recorder::default());
        let engine = super::journal_tests::engine(dir.path(), events as Arc<dyn crate::EventSink>);
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec![dapi],
                    quorum_url: Some("http://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    dapi_request_timeout: Some(Duration::ZERO),
                    ..Default::default()
                },
            ))
            .unwrap();
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        let wallet = engine
            .block_on(session.import_wallet(
                Zeroizing::new(super::journal_tests::ABANDON_12.to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions::default(),
            ))
            .unwrap();
        *guard(&session.platform.read_budget) = Some(Duration::from_millis(500));
        Self {
            _dir: dir,
            engine,
            session,
            wallet,
            taken,
        }
    }

    /// `read`'s error code, failed if it has not ended within a minute or
    /// ended after more than a few budgets.
    fn code<T: std::fmt::Debug, E: std::fmt::Debug>(
        &self,
        read: impl Future<Output = Result<T, E>>,
        code: impl Fn(&E) -> &'static str,
    ) -> &'static str {
        let started = Instant::now();
        let ended = self
            .engine
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), read).await })
            .expect("the read never ended");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        code(&ended.expect_err("a silent node answered"))
    }
}

#[test]
fn finding_an_identity_ends_at_the_budget() {
    let t = Silent::new();
    let dp = t.session.dashpay(t.wallet);
    let id = b58(&Identifier::new([7; 32]));
    assert_eq!(
        t.code(dp.find_identity(id), |e| e.code()),
        "platform.timeout"
    );
}

#[test]
fn a_names_marketplace_state_ends_at_the_budget() {
    let t = Silent::new();
    let dp = t.session.dashpay(t.wallet);
    assert_eq!(
        t.code(dp.marketplace_name_state("alice".into()), |e| e.code()),
        "platform.timeout"
    );
}

/// No network once the SDK speaks protocol 11 or later: it answers at once
/// against a silent node (bounded all the same, for the first version read).
#[test]
fn the_platform_receive_address_needs_no_answer_from_the_node() {
    let t = Silent::new();
    let dp = t.session.dashpay(t.wallet);
    let address = t
        .engine
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(10), dp.platform_receive_address()).await
        })
        .expect("the read never ended")
        .unwrap();
    assert!(address.address.starts_with("tdash1"), "{}", address.address);
}

/// A close ends the read of the Platform addresses' activity (#3242): the
/// caller is told that the session closed, not that there is no activity.
#[test]
fn a_close_does_not_wait_for_the_platform_activity() {
    let t = Silent::new();
    (t.engine).block_on(t.session.mark_created_here(t.wallet));
    let before = t.taken.load(Ordering::SeqCst);
    let dp = t.session.dashpay(t.wallet);
    let read = (t.session.rt).spawn(async move { dp.platform_activity().await });
    let asked = Instant::now();
    while t.taken.load(Ordering::SeqCst) == before {
        assert!(asked.elapsed() < Duration::from_secs(30), "no request");
        assert!(!read.is_finished(), "the read ended without the node");
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = Arc::clone(&t.session);
    let closing = t.session.rt.spawn(async move { s.close().await });
    let (closed, read) = t.engine.block_on(async {
        let closed = tokio::time::timeout(Duration::from_secs(10), closing).await;
        let read = tokio::time::timeout(Duration::from_secs(60), read).await;
        (closed, read)
    });
    closed.expect("the close waits for the read").unwrap();
    let read = read.expect("the read outlives the close").unwrap();
    assert_eq!(
        read.expect_err("a silent node answered").code(),
        "network_not_open"
    );
}
