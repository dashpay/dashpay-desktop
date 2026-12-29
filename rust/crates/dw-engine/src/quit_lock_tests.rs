//! A shutdown locks every vault before it closes the first session: a close waits for the operations
//! under way, and one that never ends would keep the other sessions' keys with it (issue 426).

use std::sync::Arc;
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::{DashNetwork, Engine, EngineConfig, EngineEvent, NetworkSession, SessionOptions};

struct NoEvents;

impl crate::EventSink for NoEvents {
    fn emit(&self, _: EngineEvent) {}
}

fn engine(root: &std::path::Path) -> Engine {
    let vault = dw_vault::VaultConfig {
        kdf: dw_vault::KdfPolicy::Fixed(dw_vault::KdfParams::TEST),
        os_store: Arc::new(dw_vault::MemoryOsStore::new()),
        ..dw_vault::VaultConfig::default()
    };
    let config = EngineConfig {
        data_root: root.to_path_buf(),
        worker_threads: Some(2),
        vault,
    };
    Engine::new(config, Arc::new(NoEvents)).unwrap()
}

/// A session on `network` whose vault is encrypted and open.
fn unlocked(engine: &Engine, network: DashNetwork) -> Arc<NetworkSession> {
    let options = SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    };
    let session = engine
        .block_on(engine.open_network(network, options))
        .unwrap();
    let pass = Zeroizing::new(b"typed".to_vec());
    engine
        .block_on(session.vault_op(move |v| v.create(Some(&pass))))
        .unwrap();
    assert_eq!(
        session.vault().status().state,
        dw_vault::LockState::Unlocked
    );
    session
}

#[test]
fn a_shutdown_locks_every_vault_before_a_close_can_hang() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path());
    let sessions = [
        unlocked(&engine, DashNetwork::Regtest),
        unlocked(
            &engine,
            DashNetwork::Devnet {
                name: "quit".into(),
            },
        ),
    ];
    // An operation under way on each: whichever closes first waits for it.
    let held: Vec<_> = sessions.iter().map(|s| s.try_enter().unwrap()).collect();
    std::thread::scope(|scope| {
        let ended = scope.spawn(|| engine.block_on(engine.shutdown()));
        let at = Instant::now();
        let locked =
            |s: &Arc<NetworkSession>| s.vault().status().state == dw_vault::LockState::Locked;
        while !sessions.iter().all(locked) {
            assert!(at.elapsed() < Duration::from_secs(20), "a vault stays open");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!ended.is_finished(), "the closes wait");
        drop(held);
        ended.join().unwrap().unwrap();
    });
}
