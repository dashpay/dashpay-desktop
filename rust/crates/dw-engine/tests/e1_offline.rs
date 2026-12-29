//! Offline tests of the E1 calls: wallet registry (names, rename, remove),
//! receive addresses and requests, history queries, sync state, and the
//! session lifecycle rules (M1 close admission, M7 directory modes, events).

use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dw_appdb::dispatch::{DISPATCH_DB_FILE, DispatchJournal, JournalOpen};
use dw_engine::platform::{FlowKind, LeaseStateView, RevokeCause};
use dw_engine::{
    AddressChain, AddressFilter, DashNetwork, Engine, EngineConfig, EngineError, EngineEvent,
    EventSink, HistoryFilter, HistoryQuery, HistorySort, ImportOptions, NetworkSession, NoticeCode,
    RescanFrom, SessionOptions, SpvState, WalletId,
};
use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use key_wallet::bip32::{DerivationPath, ExtendedPrivKey};
use zeroize::Zeroizing;

const ABANDON_12: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const LEGAL_12: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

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

fn new_engine(root: &std::path::Path, sink: Arc<Recorder>) -> Engine {
    new_engine_with(root, sink, Arc::new(MemoryOsStore::new()))
}

/// `os_store` stands in for the OS keyring; share it to model a restart.
fn new_engine_with(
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

fn open(engine: &Engine) -> Arc<NetworkSession> {
    engine
        .block_on(engine.open_network(DashNetwork::Regtest, local_opts()))
        .unwrap()
}

fn unencrypted_vault(engine: &Engine, s: &Arc<NetworkSession>) {
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
}

fn import(
    engine: &Engine,
    s: &Arc<NetworkSession>,
    phrase: &str,
    options: ImportOptions,
) -> Result<WalletId, EngineError> {
    engine.block_on(s.import_wallet(
        Zeroizing::new(phrase.as_bytes().to_vec()),
        Zeroizing::new(Vec::new()),
        options,
    ))
}

fn genesis() -> ImportOptions {
    ImportOptions {
        birth_height: Some(0),
        ..ImportOptions::default()
    }
}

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
fn wallet_name_set_rename_and_clear_persist_across_reopen() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let store = Arc::new(MemoryOsStore::new());
    let start = || {
        let engine = new_engine_with(&root, Arc::new(Recorder::default()), Arc::clone(&store));
        let session = open(&engine);
        (engine, session)
    };
    let (engine, session) = start();
    unencrypted_vault(&engine, &session);
    let wallet = import(
        &engine,
        &session,
        ABANDON_12,
        ImportOptions {
            name: Some("  Savings ".into()),
            ..genesis()
        },
    )
    .unwrap();
    engine.block_on(engine.shutdown()).unwrap();

    for (expected, rename) in [
        (Some("Savings"), " Wallet 1 "),
        (Some("Wallet 1"), "  "),
        (None, ""),
    ] {
        let (engine, session) = start();
        let info = session.wallet_info(&wallet).unwrap();
        assert_eq!(info.name, expected.unwrap_or("Wallet 1"));
        assert_eq!(info.custom_name.as_deref(), expected);
        assert_eq!(
            session.wallet_load_states().unwrap()[0]
                .custom_name
                .as_deref(),
            expected
        );
        engine
            .block_on(session.rename_wallet(wallet, rename.into()))
            .unwrap();
        engine.block_on(engine.shutdown()).unwrap();
    }
}

#[test]
fn bidi_override_names_are_refused() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(&dir.path().join("data"), Arc::new(Recorder::default()));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);
    let spoof = "\u{202E}elbat";

    let created = import(
        &engine,
        &s,
        LEGAL_12,
        ImportOptions {
            name: Some(spoof.into()),
            ..genesis()
        },
    );
    assert!(
        matches!(created, Err(EngineError::NameRejected(_))),
        "{created:?}"
    );
    assert!(s.wallet_infos().unwrap().is_empty());

    let a = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    let renamed = engine.block_on(s.rename_wallet(a, spoof.into()));
    assert!(
        matches!(renamed, Err(EngineError::NameRejected(_))),
        "{renamed:?}"
    );
    let info = s.wallet_info(&a).unwrap();
    assert_eq!(info.name, "Wallet 1");
    assert_eq!(info.custom_name, None);
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn names_rename_and_remove() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let rec = Arc::new(Recorder::default());
    let store = Arc::new(MemoryOsStore::new());
    let engine = new_engine_with(&root, Arc::clone(&rec), Arc::clone(&store));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);

    let a = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    let b = import(
        &engine,
        &s,
        LEGAL_12,
        ImportOptions {
            name: Some("  Savings  ".into()),
            ..genesis()
        },
    )
    .unwrap();
    let rejected = import(
        &engine,
        &s,
        LEGAL_12,
        ImportOptions {
            name: Some(" ".into()),
            ..genesis()
        },
    );
    assert!(
        matches!(rejected, Err(EngineError::NameRejected(_))),
        "{rejected:?}"
    );

    let infos = s.wallet_infos().unwrap();
    assert_eq!(
        infos
            .iter()
            .map(|i| (i.wallet_id, i.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(a, "Wallet 1"), (b, "Savings")]
    );
    assert!(infos.iter().all(|i| i.hd && i.created_at.is_some()));
    assert_eq!(infos[0].birth_height, Some(0));
    assert_eq!(s.wallet_info(&b).unwrap().name, "Savings");

    engine
        .block_on(s.rename_wallet(a, "Spending".into()))
        .unwrap();
    assert!(matches!(
        engine.block_on(s.rename_wallet(a, "x".repeat(65))),
        Err(EngineError::NameRejected(_))
    ));
    let unknown: WalletId = "00".repeat(32).parse().unwrap();
    assert!(matches!(
        engine.block_on(s.rename_wallet(unknown, "x".into())),
        Err(EngineError::WalletNotFound(_))
    ));
    assert_eq!(s.wallet_info(&a).unwrap().name, "Spending");

    // Remove needs a Wipe grant.
    let wrong = engine
        .block_on(s.vault_op(move |v| {
            v.authorize(GrantPurpose::SignMessage, Some(&b.0), Credential::None)
        }))
        .unwrap();
    assert!(matches!(
        engine.block_on(s.remove_wallet(b, wrong.id)),
        Err(EngineError::Vault(
            dw_vault::VaultError::GrantPurposeMismatch
        ))
    ));
    assert!(matches!(
        engine.block_on(s.remove_wallet(b, "nope".into())),
        Err(EngineError::Vault(dw_vault::VaultError::GrantInvalid))
    ));
    let wipe = engine
        .block_on(
            s.vault_op(move |v| v.authorize(GrantPurpose::Wipe, Some(&b.0), Credential::None)),
        )
        .unwrap();
    engine.block_on(s.remove_wallet(b, wipe.id)).unwrap();
    assert!(!s.vault().has_wallet_secret(&b.0));
    assert_eq!(
        s.wallet_infos()
            .unwrap()
            .into_iter()
            .map(|i| i.wallet_id)
            .collect::<Vec<_>>(),
        vec![a]
    );
    assert!(rec.events().contains(&EngineEvent::WalletRemoved {
        network: DashNetwork::Regtest,
        wallet_id: b
    }));
    engine.block_on(engine.shutdown()).unwrap();
    drop(s);
    drop(engine);

    // After a restart the removal and the rename are still in effect.
    let engine = new_engine_with(&root, Arc::new(Recorder::default()), store);
    let s = open(&engine);
    let infos = s.wallet_infos().unwrap();
    assert_eq!(infos.len(), 1);
    assert_eq!(
        (infos[0].wallet_id, infos[0].name.as_str()),
        (a, "Spending")
    );
    // The removed wallet can be imported again and gets a fresh default name.
    let again = import(&engine, &s, LEGAL_12, genesis()).unwrap();
    assert_eq!(again, b);
    assert_eq!(s.wallet_info(&b).unwrap().name, "Wallet 2");
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn remove_wallet_refuses_a_locked_vault_without_a_key_carrying_grant() {
    // Encrypted and locked, with a grant that carries no key: refused before
    // anything is consumed, nothing removed.
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = new_engine(&dir.path().join("data"), Arc::clone(&rec));
    let s = open(&engine);
    engine
        .block_on(s.vault_op(|v| v.create(Some(b"remove passphrase"))))
        .unwrap();
    let a = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    s.lock_vault_sync().unwrap();
    let r = engine.block_on(s.remove_wallet(a, "not-a-grant".into()));
    assert!(
        matches!(r, Err(EngineError::Vault(dw_vault::VaultError::Locked))),
        "{r:?}"
    );
    assert!(s.wallet_info(&a).is_ok());
    assert!(s.vault().has_wallet_secret(&a.0));
    // A Wipe grant issued with the passphrase carries its own key: the
    // wallet and its seed are removed while the vault stays locked.
    let wipe = engine
        .block_on(s.vault_op(move |v| {
            v.authorize(
                GrantPurpose::Wipe,
                Some(&a.0),
                Credential::Passphrase(b"remove passphrase"),
            )
        }))
        .unwrap();
    engine.block_on(s.remove_wallet(a, wipe.id)).unwrap();
    assert!(s.wallet_infos().unwrap().is_empty());
    assert!(!s.vault().has_wallet_secret(&a.0));
    assert_eq!(s.vault().lock_state(), dw_vault::LockState::Locked);
    engine.block_on(engine.shutdown()).unwrap();
}

/// DEC-134: when the seed cannot be deleted, the removal fails closed.
#[test]
fn remove_wallet_fails_closed_when_the_seed_cannot_be_deleted() {
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = new_engine(&dir.path().join("data"), Arc::clone(&rec));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);
    let a = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    // A dispatch record of the wallet, written through a second connection.
    let journal_path = s.data_dir().join(DISPATCH_DB_FILE);
    let journal = match DispatchJournal::open(&journal_path, 0).unwrap() {
        JournalOpen::Ready(j) => j,
        JournalOpen::NewerSchema(_) => unreachable!(),
    };
    journal
        .register(&a.0, &[7; 32], &[1; 16], &[2; 16], b"", 0)
        .unwrap();
    let rows_of = |w: &WalletId| {
        journal
            .load()
            .unwrap()
            .0
            .iter()
            .filter(|r| r.wallet == w.0)
            .count()
    };
    let wipe = |s: &Arc<NetworkSession>| {
        engine
            .block_on(
                s.vault_op(move |v| v.authorize(GrantPurpose::Wipe, Some(&a.0), Credential::None)),
            )
            .unwrap()
            .id
    };
    // A directory where the vault writes its temporary file before the
    // atomic rename (dw-vault `file::write`) makes the deletion fail.
    let obstruction = s.vault().dir().join("vault.dwv.tmp");
    std::fs::create_dir(&obstruction).unwrap();
    // A flow of the wallet running when the removal starts.
    let op = s
        .vault()
        .authorize(
            GrantPurpose::PlatformOp {
                max_duffs: 0,
                max_credits: 1,
            },
            Some(&a.0),
            Credential::None,
        )
        .unwrap()
        .id;
    engine
        .block_on(s.begin_flow(a, FlowKind::ContactRequest, vec![op], None))
        .unwrap();
    let grant = wipe(&s);
    let r = engine.block_on(s.remove_wallet(a, grant.clone()));
    assert!(matches!(r, Err(EngineError::Vault(_))), "{r:?}");
    // The documented cost of failing closed (review Opus high, DEC-134 (3)):
    // the grant is consumed and the wallet's leases are revoked.
    assert!(matches!(
        engine.block_on(s.remove_wallet(a, grant)),
        Err(EngineError::Vault(dw_vault::VaultError::GrantInvalid))
    ));
    assert_eq!(
        s.leases().unwrap()[0].state,
        LeaseStateView::Revoked {
            cause: RevokeCause::WalletRemoved
        }
    );
    // Nothing of the wallet is removed, and it stays usable.
    assert_eq!(
        s.wallet_infos()
            .unwrap()
            .into_iter()
            .map(|i| i.wallet_id)
            .collect::<Vec<_>>(),
        vec![a]
    );
    assert!(s.vault().has_wallet_secret(&a.0));
    engine.block_on(s.next_receive_address(a, None)).unwrap();
    assert_eq!(rows_of(&a), 1, "no journal erase");
    assert!(!rec.events().iter().any(|e| matches!(
        e,
        EngineEvent::WalletRemoved { .. }
            | EngineEvent::Notice {
                code: NoticeCode::WalletSecretNotDeleted,
                ..
            }
    )));

    // Once the vault can be written, a fresh grant removes it all.
    std::fs::remove_dir(&obstruction).unwrap();
    engine.block_on(s.remove_wallet(a, wipe(&s))).unwrap();
    assert!(s.wallet_infos().unwrap().is_empty());
    assert!(!s.vault().has_wallet_secret(&a.0));
    assert_eq!(rows_of(&a), 0, "the journal rows are erased");
    assert!(rec.events().contains(&EngineEvent::WalletRemoved {
        network: DashNetwork::Regtest,
        wallet_id: a,
    }));
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn receive_addresses_requests_and_lookahead() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);
    let id = import(
        &engine,
        &s,
        ABANDON_12,
        ImportOptions {
            lookahead: Some(30),
            ..genesis()
        },
    )
    .unwrap();

    let current = engine.block_on(s.current_receive_address(id)).unwrap();
    assert_eq!(current.address, address_at(ABANDON_12, "m/44'/1'/0'/0/0"));
    assert_eq!(current.derivation_path, "m/44'/1'/0'/0/0");
    assert_eq!(
        (current.chain, current.index, current.used),
        (AddressChain::Receiving, 0, false)
    );
    assert_eq!(current.balance, Some(0));

    let first = engine
        .block_on(s.next_receive_address(id, Some("Shop".into())))
        .unwrap();
    assert_ne!(first.address, current.address);
    assert_eq!(first.index, 1);
    assert_eq!(first.label.as_deref(), Some("Shop"));
    let second = engine.block_on(s.next_receive_address(id, None)).unwrap();
    assert_eq!(second.index, 2, "an issued address is never issued again");

    let request = engine
        .block_on(s.create_receive_request(
            id,
            Some(150_000_000),
            Some("Rent".into()),
            Some("May".into()),
        ))
        .unwrap();
    assert_eq!(request.address, address_at(ABANDON_12, "m/44'/1'/0'/0/3"));
    assert_eq!(
        request.uri,
        format!(
            "dash:{}?amount=1.50000000&label=Rent&message=May",
            request.address
        )
    );
    let any = engine
        .block_on(s.create_receive_request(id, Some(0), None, None))
        .unwrap();
    assert_eq!(any.amount, None, "0 means any amount");
    let listed = engine.block_on(s.receive_requests(id)).unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![any.id, request.id]
    );
    engine
        .block_on(s.delete_receive_request(id, any.id))
        .unwrap();
    assert!(matches!(
        engine.block_on(s.delete_receive_request(id, any.id)),
        Err(EngineError::RequestNotFound(_))
    ));

    let all = engine
        .block_on(s.addresses(id, AddressFilter::default()))
        .unwrap();
    let receiving = all
        .iter()
        .filter(|a| a.chain == AddressChain::Receiving)
        .count();
    let change = all
        .iter()
        .filter(|a| a.chain == AddressChain::Change)
        .count();
    assert!(receiving >= 30 && change >= 30, "{receiving} {change}");
    let labelled = all
        .iter()
        .find(|a| a.index == 3 && a.chain == AddressChain::Receiving)
        .unwrap();
    assert_eq!(labelled.label.as_deref(), Some("Rent"));
    let only_change = engine
        .block_on(s.addresses(
            id,
            AddressFilter {
                chain: Some(AddressChain::Change),
                used: Some(false),
            },
        ))
        .unwrap();
    assert_eq!(only_change.len(), change);

    // Issuing every address inside the gap ends in GapLimit.
    let mut result = Ok(first);
    for _ in 0..receiving {
        result = engine.block_on(s.next_receive_address(id, None));
        if result.is_err() {
            break;
        }
    }
    assert!(matches!(result, Err(EngineError::GapLimit)), "{result:?}");

    // A restore scans 1000 addresses ahead.
    let restored = import(&engine, &s, LEGAL_12, genesis()).unwrap();
    let wide = engine
        .block_on(s.addresses(
            restored,
            AddressFilter {
                chain: Some(AddressChain::Receiving),
                used: None,
            },
        ))
        .unwrap();
    assert_eq!(wide.len(), 1000);
    assert!(matches!(
        import(
            &engine,
            &s,
            LEGAL_12,
            ImportOptions {
                lookahead: Some(1001),
                ..genesis()
            }
        ),
        Err(EngineError::InvalidArgument(_))
    ));
    engine.block_on(engine.shutdown()).unwrap();
}

/// "Include my username in payment requests" (DP3-03b) is per wallet, kept
/// across a restart, and goes with the wallet when it is removed.
#[test]
fn username_in_requests_survives_a_restart() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let store = Arc::new(MemoryOsStore::new());
    let engine = new_engine_with(&root, Arc::new(Recorder::default()), Arc::clone(&store));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);
    let a = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    let b = import(&engine, &s, LEGAL_12, genesis()).unwrap();
    let on = |engine: &Engine, s: &Arc<NetworkSession>, w| {
        engine.block_on(s.username_in_requests(w)).unwrap()
    };
    assert!(!on(&engine, &s, a) && !on(&engine, &s, b), "off by default");
    engine
        .block_on(s.set_username_in_requests(a, true))
        .unwrap();
    assert!(on(&engine, &s, a));
    assert!(!on(&engine, &s, b), "one wallet's setting is its own");
    engine.block_on(engine.shutdown()).unwrap();
    drop(s);
    drop(engine);

    let engine = new_engine_with(&root, Arc::new(Recorder::default()), Arc::clone(&store));
    let s = open(&engine);
    assert!(on(&engine, &s, a), "on after a restart");
    assert!(!on(&engine, &s, b));

    // A removed wallet's setting goes with it: imported again, it is off.
    let wipe = engine
        .block_on(
            s.vault_op(move |v| v.authorize(GrantPurpose::Wipe, Some(&a.0), Credential::None)),
        )
        .unwrap();
    engine.block_on(s.remove_wallet(a, wipe.id)).unwrap();
    assert_eq!(import(&engine, &s, ABANDON_12, genesis()).unwrap(), a);
    assert!(!on(&engine, &s, a));
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn empty_history_and_query_errors() {
    let dir = dw_testutil::private_tempdir();
    let engine = new_engine(dir.path(), Arc::new(Recorder::default()));
    let s = open(&engine);
    unencrypted_vault(&engine, &s);
    let id = import(&engine, &s, ABANDON_12, genesis()).unwrap();
    let query = HistoryQuery {
        filter: HistoryFilter::default(),
        sort: HistorySort::NewestFirst,
        cursor: None,
        limit: 50,
    };
    let page = engine.block_on(s.history_page(id, query.clone())).unwrap();
    assert!(page.records.is_empty());
    assert_eq!(page.total_matching, Some(0));
    assert_eq!(page.next_cursor, None);

    let bad_limit = HistoryQuery {
        limit: 0,
        ..query.clone()
    };
    assert!(matches!(
        engine.block_on(s.history_page(id, bad_limit)),
        Err(EngineError::InvalidQuery(_))
    ));
    let stale = HistoryQuery {
        cursor: Some("v2.0.0.0.x.0".into()),
        ..query.clone()
    };
    assert!(matches!(
        engine.block_on(s.history_page(id, stale)),
        Err(EngineError::StaleCursor)
    ));
    let unknown: WalletId = "00".repeat(32).parse().unwrap();
    assert!(matches!(
        engine.block_on(s.history_page(unknown, query)),
        Err(EngineError::WalletNotFound(_))
    ));
    assert!(matches!(
        engine.block_on(s.tx_detail(id, "ab".repeat(32))),
        Err(EngineError::TxNotFound(_))
    ));
    assert!(matches!(
        engine.block_on(s.tx_detail(id, "AB".repeat(32))),
        Err(EngineError::InvalidArgument(_))
    ));
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn sync_state_events_and_spv_requirements() {
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(Recorder::default());
    let engine = new_engine(dir.path(), Arc::clone(&rec));
    let s = open(&engine);

    let snap = s.sync_snapshot().unwrap();
    assert!(!snap.running && !snap.caught_up);
    assert_eq!(snap.phases.len(), 4);
    assert_eq!(snap.connected_peers, 0);
    assert!(s.peers().unwrap().is_empty());
    assert!(matches!(
        engine.block_on(s.rescan(RescanFrom::Genesis)),
        Err(EngineError::SpvNotRunning)
    ));
    assert!(matches!(
        engine.block_on(s.rotate_peers()),
        Err(EngineError::SpvNotRunning)
    ));

    // `start_spv` returns before SPV runs (E0-05); with no wallet the
    // bring-up has nothing to do and SPV starts at once.
    engine.block_on(s.start_spv()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.spv_state().unwrap() != SpvState::Running {
        assert!(Instant::now() < deadline, "SPV did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(s.sync_snapshot().unwrap().running);
    // The pump delivers a Sync event for the start within its interval.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !rec
        .events()
        .iter()
        .any(|e| matches!(e, EngineEvent::Sync { snapshot, .. } if snapshot.running))
    {
        assert!(
            Instant::now() < deadline,
            "no Sync event: {:?}",
            rec.events()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(
        engine.block_on(s.rescan(RescanFrom::Height(1_000_000))),
        Err(EngineError::HeightOutOfRange(1_000_000))
    ));
    engine.block_on(s.rescan(RescanFrom::WalletBirth)).unwrap();
    engine.block_on(s.rotate_peers()).unwrap();
    assert!(s.spv_running().unwrap());
    engine.block_on(s.stop_spv()).unwrap();
    assert!(!s.sync_snapshot().unwrap().running);
    engine.block_on(engine.shutdown()).unwrap();
    // Review M1: calls after close are refused.
    assert!(matches!(
        s.sync_snapshot(),
        Err(EngineError::NetworkNotOpen(_))
    ));
    assert!(matches!(
        engine.block_on(s.start_spv()),
        Err(EngineError::NetworkNotOpen(_))
    ));
}

/// Review M7: a data root the user chose keeps its permissions; only the
/// directories the engine creates are restricted.
#[cfg(unix)]
#[test]
fn chosen_data_root_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("chosen");
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    let engine = new_engine(&root, Arc::new(Recorder::default()));
    let s = open(&engine);
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&root), 0o755);
    assert_eq!(mode(&root.join("regtest")), 0o700);
    drop(s);
    engine.block_on(engine.shutdown()).unwrap();
}
