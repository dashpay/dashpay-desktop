//! The reads a sheet waits on end within `bounded_read::READ_BUDGET`, against
//! a DAPI node that takes the request and never answers, with no SDK attempt
//! deadline: what a phone's dead socket or a proof waiting for SPV looks like
//! to the caller.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dpp::prelude::Identifier;
use zeroize::Zeroizing;

use super::registration_flow::b58;
use super::runtime::guard;
use crate::{DashNetwork, Engine, ImportOptions, NetworkSession, SessionOptions, WalletId};

/// A DAPI address that accepts connections and never answers on them.
fn silent_dapi() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    format!("http://{address}")
}

struct Silent {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    wallet: WalletId,
}

impl Silent {
    fn new() -> Self {
        let dir = dw_testutil::private_tempdir();
        let events = Arc::new(super::journal_tests::Recorder::default());
        let engine = super::journal_tests::engine(dir.path(), events as Arc<dyn crate::EventSink>);
        let session = engine
            .block_on(engine.open_network(
                DashNetwork::Regtest,
                SessionOptions {
                    dapi_addresses: vec![silent_dapi()],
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
