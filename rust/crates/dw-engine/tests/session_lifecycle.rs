//! Offline engine tests: real PlatformWalletManager + SqlitePersister in a temp
//! dir, regtest/devnet with loopback endpoints that nothing listens on. Vaults
//! use cheap Argon2id parameters and an in-process OS store.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineError, EngineEvent, EventSink, ImportOptions,
    NetworkSession, SessionOptions, WalletId,
};
use dw_vault::{
    Credential, GrantPurpose, KdfParams, KdfPolicy, LockState, MemoryOsStore, UnlockScope,
    VaultConfig, VaultError,
};
use key_wallet::bip32::{DerivationPath, ExtendedPrivKey};
use zeroize::Zeroizing;

/// BIP39 test vector phrase (all-zero entropy).
const ABANDON_12: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[derive(Default)]
struct Recorder(Mutex<Vec<EngineEvent>>);

impl EventSink for Recorder {
    fn emit(&self, event: EngineEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl Recorder {
    fn events(&self) -> Vec<EngineEvent> {
        self.0.lock().unwrap().clone()
    }
}

fn local_opts() -> SessionOptions {
    SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

/// Vault passphrase of the tests' encrypted vaults.
const PASSPHRASE: &[u8] = b"correct horse battery staple";

fn new_engine(root: &std::path::Path, sink: Arc<Recorder>) -> Engine {
    new_engine_with_store(root, sink, Arc::new(MemoryOsStore::new()))
}

/// `os_store` stands in for the OS keyring; share it between engines to model
/// an app restart on the same machine.
fn new_engine_with_store(
    root: &std::path::Path,
    sink: Arc<Recorder>,
    os_store: Arc<MemoryOsStore>,
) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: root.to_path_buf(),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store,
                ..VaultConfig::default()
            },
        },
        sink,
    )
    .unwrap()
}

/// Creates the session's vault: encrypted with [`PASSPHRASE`], or unencrypted.
fn create_vault(engine: &Engine, session: &Arc<NetworkSession>, encrypted: bool) {
    engine
        .block_on(session.vault_op(move |v| v.create(encrypted.then_some(PASSPHRASE))))
        .unwrap();
}

fn import(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    phrase: &str,
) -> Result<WalletId, EngineError> {
    engine.block_on(session.import_wallet(
        Zeroizing::new(phrase.as_bytes().to_vec()),
        Zeroizing::new(Vec::new()),
        ImportOptions {
            birth_height: Some(0),
            ..ImportOptions::default()
        },
    ))
}

/// The regtest P2PKH address at `m/44'/1'/0'/0/0` of `phrase`.
fn first_receive_address(phrase: &str) -> String {
    address_at(phrase, "m/44'/1'/0'/0/0")
}

/// The regtest P2PKH address of the key at `path` of `phrase`.
fn address_at(phrase: &str, path: &str) -> String {
    let secret = dw_vault::mnemonic::derive_secret(phrase.as_bytes(), b"", false).unwrap();
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &secret.seed[..]).unwrap();
    let child = master
        .derive_priv(&DerivationPath::from_str(path).unwrap())
        .unwrap();
    let pubkey = dashcore::PublicKey::new(child.private_key.public_key());
    dashcore::Address::p2pkh(&pubkey, dashcore::Network::Regtest).to_string()
}

#[test]
fn created_wallet_survives_engine_restart() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let rec = Arc::new(Recorder::default());

    let engine = new_engine(&root, Arc::clone(&rec));
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    assert!(root.join("regtest").join("wallet.sqlite").exists());
    create_vault(&engine, &session, true);

    let created = engine.block_on(session.create_wallet(12)).unwrap();
    assert!(session.vault().has_wallet_secret(&created.wallet_id.0));
    assert_eq!(created.mnemonic.split_whitespace().count(), 12);

    let wallets = session.wallet_infos().unwrap();
    assert_eq!(wallets.len(), 1);
    assert_eq!(wallets[0].wallet_id, created.wallet_id);
    assert_eq!(wallets[0].name, "Wallet 1");
    assert!(wallets[0].has_mnemonic && !wallets[0].watch_only);
    // Nothing scanned yet: the balance is what the wallet knows, flagged as
    // catching up rather than passed off as a settled zero (review M-3).
    let known = dw_engine::WalletBalances {
        catching_up: true,
        ..Default::default()
    };
    assert_eq!(wallets[0].balances, Some(known));
    assert_eq!(session.balances(&created.wallet_id).unwrap(), Some(known));

    let events = rec.events();
    assert!(events.contains(&EngineEvent::SessionOpened {
        network: DashNetwork::Regtest
    }));
    assert!(events.contains(&EngineEvent::WalletCreated {
        network: DashNetwork::Regtest,
        wallet_id: created.wallet_id
    }));

    engine.block_on(engine.shutdown()).unwrap();
    assert!(!session.is_open());
    assert!(matches!(
        session.wallet_infos(),
        Err(EngineError::NetworkNotOpen(_))
    ));
    assert!(rec.events().contains(&EngineEvent::SessionClosed {
        network: DashNetwork::Regtest
    }));
    drop(session);
    drop(engine);

    let engine = new_engine(&root, Arc::new(Recorder::default()));
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let infos = session.wallet_infos().unwrap();
    assert_eq!(
        infos.iter().map(|w| w.wallet_id).collect::<Vec<_>>(),
        vec![created.wallet_id]
    );
    // Review H-2: the keys are still there after the restart.
    assert!(infos[0].has_mnemonic && !infos[0].watch_only);
    assert_eq!(infos[0].name, "Wallet 1");
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn imported_wallet_id_is_deterministic_and_network_scoped() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));

    let regtest = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    create_vault(&engine, &regtest, false);
    let a = import(&engine, &regtest, ABANDON_12).unwrap();
    // Importing a wallet whose keys the vault already holds is refused.
    let dup = import(&engine, &regtest, ABANDON_12);
    assert!(
        matches!(dup, Err(EngineError::WalletAlreadyExists(_))),
        "{dup:?}"
    );

    let devnet = DashNetwork::Devnet {
        name: "dwtest".into(),
    };
    let dev = engine
        .block_on(engine.open_network(devnet.clone(), local_opts()))
        .unwrap();
    assert!(
        dir.path()
            .join("devnet-dwtest")
            .join("wallet.sqlite")
            .exists()
    );
    create_vault(&engine, &dev, false);
    let b = import(&engine, &dev, ABANDON_12).unwrap();
    assert_ne!(a, b, "same mnemonic must yield distinct ids per network");

    // Close and reopen the regtest session inside the same engine: the
    // persister claim is released by close, and the id is unchanged.
    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    assert!(
        !engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    let regtest = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let ids: Vec<_> = regtest
        .wallet_infos()
        .unwrap()
        .into_iter()
        .map(|w| w.wallet_id)
        .collect();
    assert_eq!(ids, vec![a]);
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn dropping_engine_without_shutdown_releases_storage() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    create_vault(&engine, &s, true);
    let id = import(&engine, &s, ABANDON_12).unwrap();
    drop(s);
    // Review L2: dropping returns at once; the sessions are closed on a
    // background thread, so the storage is free shortly after.
    let started = std::time::Instant::now();
    drop(engine);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));

    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let s = loop {
        match engine.block_on(engine.open_network(DashNetwork::Regtest, local_opts())) {
            Ok(s) => break s,
            Err(EngineError::StorageInUse { .. }) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => panic!("{e:?}"),
        }
    };
    assert_eq!(
        s.wallet_infos()
            .unwrap()
            .into_iter()
            .map(|w| w.wallet_id)
            .collect::<Vec<_>>(),
        vec![id]
    );
}

/// A host that drops its engine and makes another on the same root at once
/// (the Swift app's lifecycle): the new engine shares the root's instance
/// lock while the old one's drop thread still holds it, or takes it once
/// that is gone; it is never refused.
#[test]
fn an_engine_made_again_at_once_after_a_drop_opens_its_root() {
    let dir = dw_testutil::private_tempdir();
    for _ in 0..50 {
        let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
        drop(engine);
    }
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn second_engine_on_same_data_dir_gets_storage_in_use() {
    let dir = dw_testutil::private_tempdir();
    let first = new_engine(dir.path(), Arc::new(Recorder::default()));
    let _s = first
        .block_on(first.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();

    let second = new_engine(dir.path(), Arc::new(Recorder::default()));
    let err = second
        .block_on(second.open_network(DashNetwork::Regtest, local_opts()))
        .err();
    assert!(
        matches!(err, Some(EngineError::StorageInUse { .. })),
        "{err:?}"
    );
    first.block_on(first.shutdown()).unwrap();
}

/// A wallet file a newer build wrote (a migration this build does not have
/// in its schema history) is refused at open as written by a newer build,
/// not the generic `storage`, and is left as it was (DP3-04b D35). The
/// open's store-upgrade check refuses it before any store opens
/// (`SchemaTooNew`), so every file of the network directory is unchanged.
#[test]
fn a_wallet_file_from_a_newer_build_is_refused_unchanged() {
    let tree = |dir: &std::path::Path| {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let entry = e.unwrap();
                let bytes = entry
                    .file_type()
                    .unwrap()
                    .is_file()
                    .then(|| std::fs::read(entry.path()).unwrap());
                (entry.file_name(), bytes)
            })
            .collect();
        files.sort();
        files
    };
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let net = s.data_dir().to_path_buf();
    let db = net.join("wallet.sqlite");
    drop(s);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);

    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO refinery_schema_history (version, name, applied_on, checksum)
             VALUES (999, 'from_a_newer_build', '2026-10-17T00:00:00Z', '1')",
            [],
        )
        .unwrap();
    let before = tree(&net);

    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let err = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .err()
        .expect("refused");
    match &err {
        EngineError::StoreRefused(r) => {
            assert_eq!(r.cause, "SchemaTooNew");
            assert!(r.detail.contains("schema version 999 is newer"), "{err}");
        }
        EngineError::Internal(m) => {
            assert_eq!(
                m,
                &format!("{}SchemaTooNew", dw_engine::store_upgrade::NO_SCREEN)
            )
        }
        other => panic!("{other:?}"),
    }
    let after = tree(&net);
    let names = |entries: &[(std::ffi::OsString, Option<Vec<u8>>)]| {
        entries
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&after),
        names(&before),
        "refused open changed the listing"
    );
    assert!(after == before, "refused open changed file contents");
}

/// The same for `app.sqlite`, whose newer migration only its own open meets.
#[test]
fn an_app_database_from_a_newer_build_is_refused_as_too_new() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let net = s.data_dir().to_path_buf();
    drop(s);
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);

    let stores = ["app.sqlite", "wallet.sqlite"].map(|name| net.join(name));
    rusqlite::Connection::open(&stores[0])
        .unwrap()
        .execute(
            "INSERT INTO refinery_schema_history (version, name, applied_on, checksum)
             VALUES (2099010101, 'from_a_newer_build', '2026-12-23T00:00:00Z', '1')",
            [],
        )
        .unwrap();
    let read = || stores.each_ref().map(|path| std::fs::read(path).unwrap());
    let before = read();

    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let err = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .err()
        .expect("refused");
    match &err {
        EngineError::StorageTooNew(m) => {
            assert!(m.contains("V2099010101__from_a_newer_build"), "{m}")
        }
        other => panic!("{other:?}"),
    }
    assert!(read() == before, "refused open changed a store");
}

#[test]
fn rejects_bad_arguments() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    create_vault(&engine, &s, false);
    assert!(matches!(
        engine.block_on(s.create_wallet(13)),
        Err(EngineError::InvalidArgument(_))
    ));
    let bad = import(&engine, &s, "not a mnemonic");
    assert!(
        matches!(bad, Err(EngineError::InvalidMnemonic(_))),
        "{bad:?}"
    );
    assert!(matches!(
        s.balances(&"00".repeat(32).parse().unwrap()),
        Err(EngineError::WalletNotFound(_))
    ));
    // Regtest has no default DAPI endpoints.
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    let err = engine
        .block_on(engine.open_network(DashNetwork::Regtest, SessionOptions::default()))
        .err();
    assert!(
        matches!(err, Some(EngineError::InvalidConfig(_))),
        "{err:?}"
    );
    let err = engine
        .block_on(engine.open_network(
            DashNetwork::Devnet {
                name: "../etc".into(),
            },
            local_opts(),
        ))
        .err();
    assert!(
        matches!(err, Some(EngineError::InvalidArgument(_))),
        "{err:?}"
    );
}

#[test]
fn spv_starts_and_stops_without_reachable_peers() {
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = new_engine(dir.path(), Arc::clone(&rec));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    assert!(!s.spv_running().unwrap());
    engine.block_on(s.start_spv()).unwrap();
    assert!(s.spv_running().unwrap());
    // `start_spv` returns before SPV runs (E0-05); a stop before then would
    // cancel the start.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while s.spv_state().unwrap() != dw_engine::SpvState::Running {
        assert!(std::time::Instant::now() < deadline, "SPV did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    engine.block_on(s.stop_spv()).unwrap();
    assert!(!s.spv_running().unwrap());
    let events = rec.events();
    assert!(events.contains(&EngineEvent::SpvStateChanged {
        network: DashNetwork::Regtest,
        running: true
    }));
    assert!(events.contains(&EngineEvent::SpvStateChanged {
        network: DashNetwork::Regtest,
        running: false
    }));
    engine.block_on(engine.shutdown()).unwrap();
}

/// Review H-1: no path registers a wallet whose seed is not in the vault.
#[test]
fn import_without_usable_vault_registers_nothing() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();

    let err = import(&engine, &s, ABANDON_12);
    assert!(
        matches!(err, Err(EngineError::Vault(VaultError::NoVault))),
        "{err:?}"
    );
    let err = engine.block_on(s.create_wallet(12));
    assert!(
        matches!(err, Err(EngineError::Vault(VaultError::NoVault))),
        "{err:?}"
    );
    assert!(s.wallet_infos().unwrap().is_empty());

    create_vault(&engine, &s, true);
    s.lock_vault_sync().unwrap();
    let err = import(&engine, &s, ABANDON_12);
    assert!(
        matches!(err, Err(EngineError::Vault(VaultError::Locked))),
        "{err:?}"
    );
    assert!(s.wallet_infos().unwrap().is_empty());
    engine.block_on(engine.shutdown()).unwrap();
}

/// Review H-2: after a restart the wallet still has its keys: unlocking the
/// vault lets it sign, and the signature verifies against its address.
#[test]
fn imported_wallet_signs_after_restart_and_unlock() {
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = new_engine(dir.path(), Arc::clone(&rec));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    create_vault(&engine, &s, true);
    assert!(rec.events().contains(&EngineEvent::VaultLockState {
        network: DashNetwork::Regtest,
        state: LockState::Unlocked,
    }));
    let id = import(&engine, &s, ABANDON_12).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
    drop(s);
    drop(engine);

    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let status = s.vault().status();
    assert_eq!(status.state, LockState::Locked);
    assert_eq!(status.wallets_with_secrets, vec![id.0]);
    assert_eq!(
        s.wallet_infos()
            .unwrap()
            .into_iter()
            .map(|w| w.wallet_id)
            .collect::<Vec<_>>(),
        vec![id]
    );

    // Locked: no grant without the passphrase.
    let locked =
        engine.block_on(s.vault_op(move |v| {
            v.authorize(GrantPurpose::SignMessage, Some(&id.0), Credential::None)
        }));
    assert!(
        matches!(locked, Err(EngineError::Vault(VaultError::Locked))),
        "{locked:?}"
    );

    engine
        .block_on(s.vault_op(|v| v.unlock(PASSPHRASE, UnlockScope::Full)))
        .unwrap();
    let grant = engine
        .block_on(s.vault_op(move |v| {
            v.authorize(GrantPurpose::SignMessage, Some(&id.0), Credential::None)
        }))
        .unwrap();
    // MG-04 D50: no message signature by a ProTx owner key, which the
    // wallet lists: no key for it (r2 n-3); the grant survives the refusal.
    // A voting key is refused the same way, still before the grant is spent.
    let owner = address_at(ABANDON_12, "m/9'/1'/3'/2'/0");
    let refused =
        engine.block_on(s.sign_message(id, owner.clone(), b"m".to_vec(), grant.id.clone()));
    assert!(
        matches!(&refused, Err(EngineError::AddressNoKey(a)) if *a == owner),
        "{refused:?}"
    );
    let voting = address_at(ABANDON_12, "m/9'/1'/3'/1'/0");
    let refused_voting =
        engine.block_on(s.sign_message(id, voting.clone(), b"m".to_vec(), grant.id.clone()));
    assert!(
        matches!(&refused_voting, Err(EngineError::AddressNoKey(a)) if *a == voting),
        "{refused_voting:?}"
    );
    let address = first_receive_address(ABANDON_12);
    let message = b"dashwallet-desktop restart test".to_vec();
    let signature = engine
        .block_on(s.sign_message(id, address.clone(), message.clone(), grant.id.clone()))
        .unwrap();
    dw_message::verify_message(&address, &signature, &message, dashcore::Network::Regtest).unwrap();

    // Grants are single use.
    let reused = engine.block_on(s.sign_message(id, address, message, grant.id));
    assert!(
        matches!(reused, Err(EngineError::Vault(VaultError::GrantInvalid))),
        "{reused:?}"
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// Re-importing the phrase of a registered wallet whose vault records were
/// lost attaches the keys again instead of failing.
#[test]
fn import_attaches_keys_to_registered_wallet_without_secret() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    create_vault(&engine, &s, false);
    let id = import(&engine, &s, ABANDON_12).unwrap();
    assert!(s.vault().delete_wallet_secret(&id.0).unwrap());
    assert!(!s.vault().has_wallet_secret(&id.0));

    assert_eq!(import(&engine, &s, ABANDON_12).unwrap(), id);
    assert!(s.vault().has_wallet_secret(&id.0));
    assert_eq!(s.wallet_infos().unwrap().len(), 1);
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn bad_options_fail_open_before_anything_is_created() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let ca = dir.path().join("ca.pem");
    // Starts like a certificate, then stops: used to panic an engine task at
    // the first DAPI call.
    std::fs::write(&ca, b"-----BEGIN CERTIFICATE-----\nMIIDHzCCAgegAwIBAgIU").unwrap();
    let engine = new_engine(&root, Arc::new(Recorder::default()));
    for opts in [
        SessionOptions {
            ca_cert_path: Some(ca),
            ..local_opts()
        },
        SessionOptions {
            initial_protocol_version: Some(u32::MAX),
            ..local_opts()
        },
    ] {
        let err = engine
            .block_on(engine.open_network(DashNetwork::Regtest, opts))
            .map(drop)
            .unwrap_err();
        assert!(matches!(err, EngineError::InvalidConfig(_)), "{err:?}");
        assert!(!root.join("regtest").exists(), "open created a directory");
    }
}

/// E0-10b: the trusted-only toggle is stored globally and read when a
/// session opens; the degraded mode reports `Trusted` either way. Also a
/// close and reopen with the quorum provider wired into the session hub.
#[test]
fn the_trusted_only_toggle_survives_a_reopen() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let open = || {
        engine
            .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
            .unwrap()
    };
    let close = || {
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        )
    };
    let s = open();
    assert!(!s.trusted_quorums_only().unwrap());
    assert_eq!(
        s.quorum_source().unwrap(),
        dw_engine::platform::QuorumSource::Spv
    );
    if !cfg!(debug_assertions) {
        assert!(engine.block_on(s.set_trusted_quorums_only(true)).is_err());
        drop(s);
        close();
        engine.block_on(engine.shutdown()).unwrap();
        return;
    }
    engine.block_on(s.set_trusted_quorums_only(true)).unwrap();
    assert!(s.trusted_quorums_only().unwrap(), "applied at once");
    drop(s);
    close();

    let s = open();
    assert!(s.trusted_quorums_only().unwrap(), "read when reopened");
    engine.block_on(s.set_trusted_quorums_only(false)).unwrap();
    drop(s);
    close();
    assert!(!open().trusted_quorums_only().unwrap());
    engine.block_on(engine.shutdown()).unwrap();
}

/// A quorum service that counts the connections made to it and answers
/// each with a 404.
struct CountingService {
    url: String,
    connections: Arc<std::sync::atomic::AtomicUsize>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl CountingService {
    fn start() -> Self {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let connections = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (count, stopped) = (Arc::clone(&connections), Arc::clone(&stop));
        std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        count.fetch_add(1, Ordering::SeqCst);
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                        let _ = stream.read(&mut [0u8; 4096]);
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        );
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        });
        Self {
            url,
            connections,
            stop,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for CountingService {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Strict trust (DASHPAY §2.2): a default session asks the trusted quorum
/// service for nothing, at open, with SPV running or after it stops; its
/// Platform context needs no service. The developer toggle does ask it.
#[test]
fn a_default_session_never_contacts_the_trusted_service() {
    let service = CountingService::start();
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let opts = SessionOptions {
        quorum_url: Some(service.url.clone()),
        ..local_opts()
    };
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, opts))
        .unwrap();
    create_vault(&engine, &s, false);
    engine.block_on(s.create_wallet(12)).unwrap();
    engine.block_on(s.start_spv()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while s.spv_state().unwrap() != dw_engine::SpvState::Running {
        assert!(std::time::Instant::now() < deadline, "SPV did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    engine.block_on(s.stop_spv()).unwrap();
    assert!(s.platform_context_ready());
    assert!(
        s.warnings()
            .unwrap()
            .iter()
            .all(|w| w.code != dw_engine::WarningCode::PlatformContextUnavailable),
        "{:?}",
        s.warnings()
    );
    assert_eq!(
        service.connections(),
        0,
        "the trusted service was contacted"
    );

    if cfg!(debug_assertions) {
        engine.block_on(s.set_trusted_quorums_only(true)).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while service.connections() == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the toggle did not reach the service"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        engine.block_on(s.set_trusted_quorums_only(false)).unwrap();
    }
    drop(s);
    engine.block_on(engine.shutdown()).unwrap();
}

/// `platform_status` (`dwcli platform-status`) verifies its proof only with
/// a quorum key SPV verified: without SPV it refuses at once, asking no node.
#[test]
fn platform_status_needs_spv() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap();
    let started = std::time::Instant::now();
    let refused = engine.block_on(s.platform_status()).unwrap_err();
    assert!(matches!(refused, EngineError::SpvNotRunning), "{refused:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));

    // Plain regtest: SPV keeps no masternode list, so it refuses at once
    // rather than waiting for a sync that never comes.
    if std::env::var_os("DWD_REGTEST_MASTERNODES").is_none() {
        engine.block_on(s.start_spv()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.spv_state().unwrap() != dw_engine::SpvState::Running {
            assert!(std::time::Instant::now() < deadline, "SPV did not start");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let started = std::time::Instant::now();
        let refused = engine.block_on(s.platform_status()).unwrap_err();
        assert!(
            matches!(&refused, EngineError::Spv(m) if m.contains("masternode list")),
            "{refused:?}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        engine.block_on(s.stop_spv()).unwrap();
    }
    drop(s);
    engine.block_on(engine.shutdown()).unwrap();
}
