//! The session's disk work runs on the blocking pool, never on a thread
//! that runs async tasks, and still in its place: what `open` and `close`
//! write is on disk when they return.

use std::collections::BTreeSet;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;

use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
use zeroize::Zeroizing;

use crate::session::disk_probe;
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, EngineEvent, EventSink, ImportOptions,
    NetworkSession, SessionOptions,
};

struct NoEvents;

impl EventSink for NoEvents {
    fn emit(&self, _: EngineEvent) {}
}

/// One async worker, so every async task runs on one known thread.
fn engine(root: &Path) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: root.to_path_buf(),
            worker_threads: Some(1),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NoEvents),
    )
    .unwrap()
}

fn options() -> SessionOptions {
    SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

fn open(engine: &Engine) -> Arc<NetworkSession> {
    (engine.block_on(engine.open_network(DashNetwork::Regtest, options()))).unwrap()
}

fn close(engine: &Engine) {
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
}

/// Hands the async worker's job to a thread of the blocking pool, as any
/// `block_in_place` on it does.
fn hand_over(engine: &Engine) {
    let task = async { tokio::task::block_in_place(|| std::thread::sleep(HAND_OVER)) };
    engine.block_on(async { tokio::spawn(task).await }).unwrap();
}

const HAND_OVER: std::time::Duration = std::time::Duration::from_millis(20);

/// The probe tells the async worker from the blocking pool, also once a
/// thread of the pool has become the worker.
#[test]
fn the_probe_tells_the_async_worker_from_the_blocking_pool() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(&dir.path().join("data"));
    for _ in 0..3 {
        let (worker, pool) = engine.block_on(async {
            let worker = tokio::spawn(async { disk_probe::runs_async_tasks() });
            let pool = tokio::task::spawn_blocking(disk_probe::runs_async_tasks);
            (worker.await.unwrap(), pool.await.unwrap())
        });
        assert_eq!((worker, pool), (true, false));
        hand_over(&engine);
    }
}

fn account_xpub() -> String {
    let master = ExtendedPrivKey::new_master(dashcore::Network::Testnet, &[7u8; 64]).unwrap();
    let path = DerivationPath::from_str("m/44'/1'/0'").unwrap();
    ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap()).to_string()
}

#[test]
fn session_disk_work_runs_off_the_async_worker_and_in_order() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let network_dir = root.join(DashNetwork::Regtest.dir_name());
    let marker = network_dir.join(crate::tools::SESSION_MARKER);
    let engine = engine(&root);

    // A CA file that does not read fails the open before any directory.
    let refused = engine.block_on(engine.open_network(
        DashNetwork::Regtest,
        SessionOptions {
            ca_cert_path: Some(dir.path().join("missing-ca.pem")),
            ..options()
        },
    ));
    assert!(
        matches!(refused, Err(EngineError::InvalidConfig(_))),
        "{:?}",
        refused.err()
    );
    assert!(!network_dir.exists());

    let session = open(&engine);
    assert_eq!(session.data_dir(), network_dir);
    assert!(marker.is_file(), "the open returned before its marker");
    hand_over(&engine);
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    let wallet = engine
        .block_on(session.import_wallet(
            Zeroizing::new(
                "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
                    .as_bytes()
                    .to_vec(),
            ),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..ImportOptions::default()
            },
        ))
        .unwrap();
    // On an async worker, as an app command awaits it.
    let s = Arc::clone(&session);
    engine
        .block_on(async move {
            tokio::spawn(async move {
                s.import_watch_only(account_xpub(), Default::default())
                    .await
            })
            .await
        })
        .unwrap()
        .unwrap();
    engine.block_on(session.unload_wallet(wallet)).unwrap();
    engine.block_on(session.load_wallet(wallet)).unwrap();
    hand_over(&engine);
    drop(session);
    close(&engine);
    assert!(
        !marker.exists(),
        "the close returned before the marker went"
    );

    // A reopen reads the wallet names it stored.
    let session = open(&engine);
    assert!(marker.is_file(), "the reopen returned before its marker");
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move { s.start_spv_inner(&*s.manager()?, None).await }))
        .unwrap();
    assert!(network_dir.join(crate::session::SPV_DIR).is_dir());
    hand_over(&engine);
    drop(session);
    close(&engine);

    let seen = disk_probe::seen(&network_dir);
    let sites: BTreeSet<&str> = seen.iter().map(|(site, _)| *site).collect();
    for site in [
        "kept key",
        "CA certificate",
        "network directory",
        "avatars directory",
        "backups directory",
        "wallet names",
        "session marker",
        "SPV directory",
        "restored mark",
        "restore row",
    ] {
        assert!(sites.contains(site), "{site} never ran: {sites:?}");
    }
    let on_worker: Vec<&str> = (seen.iter())
        .filter(|(_, on_async)| *on_async)
        .map(|(site, _)| *site)
        .collect();
    assert!(
        on_worker.is_empty(),
        "ran on the async worker: {on_worker:?}"
    );
}
