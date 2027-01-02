//! A shielded pass holds the coordinator's store to write for its whole
//! network stream (rs-platform-wallet `sync.rs`), a first scan for long.
//! Meanwhile the sync read (`shielded_sync_info`) and a bound key's receive
//! address answer from the engine's own state and the wallet's keys. A held
//! write guard stands for the scan's hold.

use platform_wallet::PlatformEventHandler;
use platform_wallet::manager::shielded_sync::{ShieldedSyncPassSummary, WalletShieldedOutcome};
use tokio::sync::OwnedRwLockWriteGuard;

use super::super::shielded::{ShieldedAccount, ShieldedScanProgress, ShieldedSyncInfo};
use super::*;

/// How long a read may take while the store is held: well short of a scan.
const BOUND: Duration = Duration::from_secs(10);

type StoreGuard = OwnedRwLockWriteGuard<platform_wallet::wallet::shielded::FileBackedShieldedStore>;

/// The store's write guard, as a scan holds it for its whole stream.
fn hold_store(engine: &Engine, session: &Arc<NetworkSession>) -> StoreGuard {
    let (s, m) = (Arc::clone(session), session.manager().unwrap());
    engine.block_on(async move {
        let coordinator = pool::coordinator(&s, &m, None).await.unwrap();
        Arc::clone(coordinator.store()).write_owned().await
    })
}

fn info(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> ShieldedSyncInfo {
    let dp = session.dashpay(wallet);
    engine
        .block_on(async { tokio::time::timeout(BOUND, dp.shielded_sync_info()).await })
        .expect("the sync read waited for the store a pass holds")
        .unwrap()
}

fn address(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> String {
    let dp = session.dashpay(wallet);
    engine
        .block_on(async { tokio::time::timeout(BOUND, dp.shielded_receive_address()).await })
        .expect("the receive address waited for the store a pass holds")
        .unwrap()
        .address
}

/// The library's own default address of `wallet`'s bound viewing key.
fn library_address(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) -> String {
    let m = session.manager().unwrap();
    engine.block_on(async move {
        let pw = m.get_wallet(&wallet.0).await.unwrap();
        let raw = pw
            .shielded_default_address(dw_vault::SHIELDED_ACCOUNT)
            .await
            .unwrap();
        dpp::address_funds::OrchardAddress::from_raw_bytes(&raw)
            .unwrap()
            .to_bech32m_string(dashcore::Network::Regtest)
    })
}

/// A real first pass, failing in its network stream (Platform is
/// unreachable here): it takes the pass slot, then waits for the store the
/// scan holds. Meanwhile the sync read says syncing with the scan's progress,
/// bound and not established, and Receive shows the bound key's address;
/// the full status waits. Once the pass fails and lets the store go, the
/// sync read shows the failure and no progress, and the full status is not
/// ready, with no balance.
#[test]
fn a_first_scan_failing_mid_stream_holds_neither_read_and_establishes_nothing() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let expected = library_address(&engine, &session, wallet);
    let dp = session.dashpay(wallet);
    let m = session.manager().unwrap();

    let guard = hold_store(&engine, &session);
    let pass = {
        let m = Arc::clone(&m);
        session
            .rt
            .spawn(async move { m.shielded_sync().sync_now(true).await })
    };
    let slot = async {
        while !m.shielded_sync().is_syncing() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    (engine.block_on(async { tokio::time::timeout(BOUND, slot).await }))
        .expect("the pass takes its slot");
    session.hub.on_shielded_tree_progress(2, 10);
    let held = info(&engine, &session, wallet);
    assert!(held.active && held.syncing);
    let scan = ShieldedScanProgress {
        checked: 2,
        total: 10,
    };
    assert_eq!(held.scan, Some(scan));
    assert_eq!(held.account, Some(ShieldedAccount::Bound));
    assert!(!held.established, "nothing is established mid-scan");
    assert!(!held.last_pass_failed);
    assert_eq!(address(&engine, &session, wallet), expected);
    let full = engine.block_on(async {
        tokio::time::timeout(Duration::from_millis(300), dp.shielded_status()).await
    });
    assert!(full.is_err(), "the full status reads the store");
    drop(guard);

    let summary = engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(120), pass).await })
        .expect("the pass ends once the store is free")
        .unwrap();
    assert!(
        matches!(
            summary.wallet_results.get(&wallet.0),
            Some(WalletShieldedOutcome::Err(_))
        ),
        "{summary:?}"
    );
    let failed = info(&engine, &session, wallet);
    assert!(failed.last_pass_failed);
    assert!(!failed.established);
    assert_eq!(
        failed.looked_before,
        Some(false),
        "a failed pass is no look"
    );
    assert!(!failed.syncing);
    assert_eq!(failed.scan, None);
    assert_eq!(address(&engine, &session, wallet), expected);

    let after = engine.block_on(dp.shielded_status()).unwrap();
    assert!(!after.ready, "a failed first scan shows no balance");
    assert_eq!((after.balance, after.synced_index), (0, None));
    assert!(after.last_pass_failed);
    assert!(!info(&engine, &session, wallet).established);
}

/// Whether this device used the wallet's Shielded balance reads from its own
/// records, so also while the first scan after a start holds the store, and
/// with the vault locked. A refused operation is no use of it, and one wallet's
/// says nothing of another's.
#[test]
fn a_first_scan_leaves_readable_whether_shielded_was_used() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let _guard = hold_store(&engine, &session);
    let used = || info(&engine, &session, wallet).used;
    assert_eq!(used(), Some(false));

    let keep = |owner: WalletId, id: u8, status: ShieldedActivityStatus| {
        let row = ShieldedActivityEntry {
            id: [id; 32],
            kind: ShieldedActivityKind::Sent,
            direction: ShieldedDirection::Out,
            amount: 200,
            fee: Some(5),
            counterparty: None,
            memo: None,
            block_height: None,
            status,
            created_at_ms: 1_700_000_000_000,
            min_note_position: None,
            note_cmxs: vec![[id; 32]],
            spent_nullifiers: Vec::new(),
        };
        let appdb = session.live().unwrap().appdb;
        crate::platform::shielded_kept::write(&appdb, session.vault(), owner, &[row]).unwrap();
    };
    keep(wallet, 1, ShieldedActivityStatus::Failed);
    assert_eq!(used(), Some(false));
    keep(WalletId([9; 32]), 2, ShieldedActivityStatus::Confirmed);
    assert_eq!(used(), Some(false));
    keep(wallet, 3, ShieldedActivityStatus::Confirmed);
    assert_eq!(used(), Some(true));
    session.vault().lock();
    assert_eq!(used(), Some(true));
}

/// What lets the next account be added on one device is found by a restore on
/// another (docs/design/ACCOUNTS.md §4): a note that was already spent when
/// the first pass found it marks the wallet as used.
#[test]
fn a_note_already_spent_at_the_first_pass_says_that_shielded_was_used() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let note = platform_wallet::wallet::shielded::ShieldedNote {
        position: 1,
        cmx: [7; 32],
        nullifier: [8; 32],
        block_height: 9,
        is_spent: false,
        value: 5_000_000_000,
        note_data: vec![0; 115],
    };
    let id = subwallet(wallet);
    {
        let mut store = hold_store(&engine, &session);
        store.save_note(id, &note).unwrap();
        assert!(store.mark_spent(id, &note.nullifier).unwrap());
    }
    engine.block_on(async {
        let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
        pool::observe_rest(&lib, true, crate::events::unix_now())
            .await
            .unwrap();
    });
    let appdb = session.live().unwrap().appdb;
    assert!(pool::had_notes(&appdb, wallet).unwrap());
}

/// A wallet that only ever received to its Shielded balance, or was restored
/// here with Dash in it, has no operation of its own: the note a pass found
/// says that it is used, at once and also once it is spent. That a pass found
/// none doesn't. Marks that can't be read say neither.
#[test]
fn a_note_a_pass_found_says_that_shielded_is_used() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let used = || info(&engine, &session, wallet).used;
    let observe = || {
        engine.block_on(async {
            let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
            pool::observe_rest(&lib, true, crate::events::unix_now())
                .await
                .unwrap();
        });
    };
    observe();
    assert_eq!(used(), Some(false), "a pass found nothing");
    let note = platform_wallet::wallet::shielded::ShieldedNote {
        position: 1,
        cmx: [7; 32],
        nullifier: [8; 32],
        block_height: 9,
        is_spent: false,
        value: 5_000_000_000,
        note_data: vec![0; 115],
    };
    let id = subwallet(wallet);
    hold_store(&engine, &session).save_note(id, &note).unwrap();
    observe();
    assert_eq!(used(), Some(true));
    assert!(
        hold_store(&engine, &session)
            .mark_spent(id, &note.nullifier)
            .unwrap()
    );
    observe();
    {
        let _guard = hold_store(&engine, &session);
        assert_eq!(used(), Some(true), "while a pass holds the store");
    }
    let appdb = session.live().unwrap().appdb;
    assert!(!pool::had_notes(&appdb, WalletId([9; 32])).unwrap());
    assert!(pool::had_notes(&appdb, wallet).unwrap());
    appdb.delete_wallet(&wallet.to_string()).unwrap();
    assert!(!pool::had_notes(&appdb, wallet).unwrap(), "removed");
    rusqlite::Connection::open(session.data_dir().join("app.sqlite"))
        .unwrap()
        .execute_batch("ALTER TABLE settings_kv RENAME TO gone")
        .unwrap();
    assert_eq!(used(), None);
}

/// Whether a pass ever scanned all of the account on this device: not one that
/// failed or was skipped, nor another wallet's. It holds over a restart, goes
/// with the wallet, and can be unreadable.
#[test]
fn a_pass_that_scanned_the_account_is_remembered() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let looked = || info(&engine, &session, wallet).looked_before;
    let pass = |scanned: bool| {
        engine.block_on(async {
            let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
            pool::observe_rest(&lib, scanned, crate::events::unix_now())
                .await
                .unwrap();
        });
    };
    assert_eq!(looked(), Some(false), "restored or new");
    pass(false);
    assert_eq!(looked(), Some(false), "not all of it");
    pass(true);
    assert_eq!(looked(), Some(true));
    assert_eq!(info(&engine, &session, wallet).used, Some(false));
    pass(false);
    assert_eq!(looked(), Some(true), "a later one that was cut short");
    let appdb = session.live().unwrap().appdb;
    let file = session.data_dir().join("app.sqlite");
    let reopened = dw_appdb::AppDb::open(&file).unwrap();
    assert!(pool::had_first_scan(&reopened, wallet).unwrap(), "on disk");
    assert!(!pool::had_first_scan(&appdb, WalletId([9; 32])).unwrap());
    appdb.delete_wallet(&wallet.to_string()).unwrap();
    assert_eq!(looked(), Some(false), "removed");
    rusqlite::Connection::open(file)
        .unwrap()
        .execute_batch("ALTER TABLE settings_kv RENAME TO gone")
        .unwrap();
    assert_eq!(looked(), None);
}

/// Keeps a note of `wallet` in the store, as a pass that found it.
fn found_note(engine: &Engine, session: &Arc<NetworkSession>, wallet: WalletId) {
    let note = platform_wallet::wallet::shielded::ShieldedNote {
        position: 1,
        cmx: [7; 32],
        nullifier: [8; 32],
        block_height: 9,
        is_spent: false,
        value: 5_000_000_000,
        note_data: vec![0; 115],
    };
    (hold_store(engine, session).save_note(subwallet(wallet), &note)).unwrap();
}

/// A first pass that finds a note and ends while the two are read: it may look
/// as if it still ran, never as if it had found nothing.
#[test]
fn a_first_pass_that_ends_between_the_reads_never_looks_empty() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    found_note(&engine, &session, wallet);
    let read = engine.block_on(async {
        let ends = async {
            let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
            pool::observe_rest(&lib, true, crate::events::unix_now())
                .await
                .unwrap();
        };
        pool::looked_and_used(&session, wallet, ends).await
    });
    assert_eq!(read, (Some(false), Some(true)));
    let after = info(&engine, &session, wallet);
    assert_eq!((after.looked_before, after.used), (Some(true), Some(true)));
}

/// What a payment to a person asks where Shielded was never used here, all of
/// it while a scan holds the store. A spend of this wallet's makes it `used`
/// from the moment it is journaled, whatever became of it; a journal that
/// doesn't read says neither. A payment of the Dash wallet to their Shielded
/// address, signed and not known to be handed over, doesn't: that one the
/// check of the payee asks about.
#[test]
fn each_earlier_payment_is_known_while_a_scan_holds_the_store() {
    use super::super::earlier_payment::{KnownPayee, asks};
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    engine.block_on(async {
        let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
        pool::observe_rest(&lib, true, crate::events::unix_now())
            .await
            .unwrap();
    });
    let _guard = hold_store(&engine, &session);
    let read = || {
        let info = info(&engine, &session, wallet);
        assert!(info.active);
        (info.looked_before, info.used)
    };
    let bob = super::super::registration_flow::b58(&[7; 32].into());
    let asked = |identity: &str| {
        let payee = KnownPayee::of(identity).parse(&session, &[]).unwrap();
        engine
            .block_on(async { tokio::time::timeout(BOUND, asks(&session, wallet, &payee)).await })
            .expect("the check waited for the store a pass holds")
            .unwrap()
    };
    assert_eq!(read(), (Some(true), Some(false)));
    assert!(!asked(&bob));

    let (step, txid) = (
        "shield/pay-ab/funding",
        dashcore::Txid::from_byte_array([0xab; 32]),
    );
    session.leases.signed_here(wallet, step, txid);
    let payee = serde_json::json!({ "identity": bob, "username": null, "dash": null });
    let scope = dw_appdb::dispatch_scope(&wallet.to_string());
    (session.live().unwrap().appdb)
        .set_setting_durable(&scope, &pool::payee_key(step), Some(&payee.to_string()))
        .unwrap();
    assert_eq!(
        read(),
        (Some(true), Some(false)),
        "it spends no note of ours"
    );
    assert!(asked(&bob));

    let sent = NewShieldedArtifact {
        source_account: 0,
        activity: [1; 32],
        origin: ArtifactOrigin::Dispatched,
        st_hash: Some([2; 32]),
        kind: Some(ArtifactKind::Transfer),
        anchor: Some([3; 32]),
        identity_id: None,
        selected: vec![[4; 32]],
        published: vec![[4; 32]],
    };
    let recorded = session.leases.record_shielded_artifact(wallet, sent);
    assert!(engine.block_on(recorded).unwrap());
    assert_eq!(read(), (Some(true), Some(true)));

    let journal = (session.data_dir()).join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    rusqlite::Connection::open(journal)
        .unwrap()
        .execute_batch("ALTER TABLE shielded_artifact RENAME TO gone")
        .unwrap();
    assert_eq!(read(), (Some(true), None));
}

/// A backup file carries neither what a pass found nor that one looked: a
/// wallet restored from it is looked through anew.
#[test]
fn a_backup_says_nothing_of_a_look() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    found_note(&engine, &session, wallet);
    engine.block_on(async {
        let lib = pool::PwShielded::open(&session, wallet).await.unwrap();
        pool::observe_rest(&lib, true, crate::events::unix_now())
            .await
            .unwrap();
    });
    let id = wallet.to_string();
    let appdb = session.live().unwrap().appdb;
    assert!(pool::had_first_scan(&appdb, wallet).unwrap());
    assert!(pool::had_notes(&appdb, wallet).unwrap());
    let rows = appdb.export_wallet_rows(&id).unwrap();
    appdb.delete_wallet(&id).unwrap();
    appdb.import_wallet_rows(&id, &rows).unwrap();
    assert!(!pool::had_first_scan(&appdb, wallet).unwrap());
    assert!(!pool::had_notes(&appdb, wallet).unwrap());
}

/// A balance is never shown before the note behind it is marked: a close
/// right after leaves the next start to wait for it. Once marked, a status
/// writes no more. A mark that can't be written holds no balance back, and
/// the wallet counts as used for the session.
#[test]
fn a_balance_shown_marks_its_notes_first() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let find = |n: u8| {
        let note = platform_wallet::wallet::shielded::ShieldedNote {
            position: u64::from(n),
            cmx: [n; 32],
            nullifier: [n + 100; 32],
            block_height: 9,
            is_spent: false,
            value: 5_000_000_000,
            note_data: vec![0; 115],
        };
        let mut store = hold_store(&engine, &session);
        store.save_note(subwallet(wallet), &note).unwrap();
        (store.set_last_synced_note_index(subwallet(wallet), 9)).unwrap();
    };
    let shown = || {
        let status = engine.block_on(session.dashpay(wallet).shielded_status());
        let status = status.unwrap();
        (status.ready, status.balance)
    };
    let used = || info(&engine, &session, wallet).used;
    let appdb = session.live().unwrap().appdb;
    let marks = || pool::read_rest_clock(&appdb, wallet).unwrap().seen.len();
    let sql = |sql: &str| {
        let db = rusqlite::Connection::open(session.data_dir().join("app.sqlite"));
        db.unwrap().execute_batch(sql).unwrap();
    };
    sql("CREATE TRIGGER full BEFORE INSERT ON settings_kv \
         WHEN NEW.key LIKE 'shielded.rest.%' \
         BEGIN SELECT RAISE(FAIL, 'injected'); END;");
    find(1);
    assert_eq!(used(), Some(false));
    assert_eq!(shown(), (true, 5_000_000_000));
    assert_eq!((marks(), used()), (0, Some(true)), "not written");

    sql("DROP TRIGGER full;");
    assert_eq!(shown(), (true, 5_000_000_000));
    assert_eq!((marks(), used()), (1, Some(true)));
    find(2);
    assert_eq!(shown(), (true, 10_000_000_000));
    assert_eq!(marks(), 1, "a later note is the pass's to mark");
}

/// Two wallets on the network's one coordinator, one established and the
/// other's last pass failed, the next pass holding the store: each
/// wallet's sync read and address are its own, whichever is read first.
#[test]
fn a_wallet_switch_during_a_scan_shows_each_wallets_own() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, a) = first_launch(&engine);
    let b = engine
        .block_on(session.import_wallet(
            Zeroizing::new(OTHER_PHRASE.as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(bind(&engine, &session, b));
    let (a_address, b_address) = (
        library_address(&engine, &session, a),
        library_address(&engine, &session, b),
    );
    assert_ne!(a_address, b_address);
    {
        let mut guard = hold_store(&engine, &session);
        guard.set_last_synced_note_index(subwallet(a), 0).unwrap();
    }
    let a_status = engine.block_on(session.dashpay(a).shielded_status());
    assert!(a_status.unwrap().ready);
    session
        .hub
        .on_shielded_sync_completed(&ShieldedSyncPassSummary {
            wallet_results: [(b.0, WalletShieldedOutcome::Err("stream reset".into()))]
                .into_iter()
                .collect(),
            sync_unix_seconds: 1_700_000_000,
            evidence: None,
        });

    let _guard = hold_store(&engine, &session);
    for order in [[a, b], [b, a]] {
        for wallet in order {
            let held = info(&engine, &session, wallet);
            assert_eq!(held.account, Some(ShieldedAccount::Bound));
            assert_eq!(held.established, wallet == a, "{wallet:?}");
            assert_eq!(held.last_pass_failed, wallet == b, "{wallet:?}");
            let want = if wallet == a { &a_address } else { &b_address };
            assert_eq!(&address(&engine, &session, wallet), want);
        }
    }
}

/// A pass the library cuts short, or stops at a gap between fetched
/// ranges, reports no completion, the only event that cleared the scan's
/// progress. Its last progress, at the tree's end, then read on every later
/// syncing read (here a move's refresh ask) as a scan near done: the status
/// bar's "Syncing Shielded… 99.9%" that never ended. Progress reads only
/// while the library's pass runs, and the engine's pass ends what its pass
/// left; a pass still holding the slot keeps its own.
#[test]
fn a_pass_cut_short_leaves_no_scan_progress_behind() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine_at(dir.path());
    let (session, wallet) = first_launch(&engine);
    let m = session.manager().unwrap();
    let end = ShieldedScanProgress {
        checked: 10,
        total: 10,
    };

    let guard = hold_store(&engine, &session);
    let pass = {
        let m = Arc::clone(&m);
        session
            .rt
            .spawn(async move { m.shielded_sync().sync_now(true).await })
    };
    let slot = async {
        while !m.shielded_sync().is_syncing() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    (engine.block_on(async { tokio::time::timeout(BOUND, slot).await }))
        .expect("the pass takes its slot");
    session.hub.on_shielded_tree_progress(10, 10);
    pool::end_unreported_scan(&session, &m);
    let running = info(&engine, &session, wallet);
    assert!(running.syncing);
    assert_eq!(running.scan, Some(end), "a running pass keeps its progress");

    m.shielded_sync().stop();
    drop(guard);
    (engine.block_on(async { tokio::time::timeout(Duration::from_secs(120), pass).await }))
        .expect("the cut pass ends")
        .unwrap();
    assert!(!m.shielded_sync().is_syncing());
    // As the library left it when the pass reported no completion.
    session.hub.on_shielded_tree_progress(10, 10);

    let _refresh = session.platform.shielded_refreshes.ask();
    let asked = info(&engine, &session, wallet);
    assert!(asked.syncing, "a refresh ask reads as syncing");
    assert_eq!(asked.scan, None, "with no progress of the cut pass");
    let status = engine.block_on(session.dashpay(wallet).shielded_status());
    assert_eq!(status.unwrap().scan, None, "nor in the full status");

    pool::end_unreported_scan(&session, &m);
    assert_eq!(session.hub.shielded_scan(), None, "the pass's end ends it");
}
