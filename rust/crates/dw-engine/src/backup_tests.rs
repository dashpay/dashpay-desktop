//! Issue 340: a backup of a wallet holding a TEXT value that is not UTF-8
//! succeeds and restores the value byte for byte; a failed automatic backup
//! is recorded until one succeeds; the first unlock backs every wallet up.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dw_vault::{MemoryOsStore, UnlockScope};

use super::*;
use crate::coins::TestPause;
use crate::{Engine, EngineConfig, EventSink, SessionOptions};

const PHRASE: &[u8] =
    b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const OTHER_PHRASE: &[u8] = b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong";
const KEY: &[u8] = b"abandoned:\xff";
const VALUE: &[u8] = b"v\xfe1";
const VAULT_PASSPHRASE: &[u8] = b"vault pw";

#[derive(Default)]
struct Notices {
    notices: Mutex<Vec<(NoticeCode, String)>>,
    backups: AtomicUsize,
}

impl EventSink for Notices {
    fn emit(&self, event: EngineEvent) {
        match event {
            EngineEvent::Notice { code, detail, .. } => {
                self.notices.lock().unwrap().push((code, detail));
            }
            EngineEvent::Backups { .. } => {
                self.backups.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Notices {
    fn backup_failed(&self) -> usize {
        let seen = self.notices.lock().unwrap();
        seen.iter()
            .filter(|(c, _)| *c == NoticeCode::BackupFailed)
            .count()
    }

    fn wait_for_backup_failed(&self, n: usize) {
        wait_until(&format!("{n} BackupFailed notices"), || {
            self.backup_failed() >= n
        });
    }

    /// `Backups` events: automatic backups written.
    fn written(&self) -> usize {
        self.backups.load(Ordering::SeqCst)
    }

    fn wait_for_written(&self, n: usize) {
        wait_until(&format!("{n} Backups events"), || self.written() >= n);
    }
}

fn open(data_root: PathBuf, sink: Arc<dyn EventSink>) -> (Engine, Arc<NetworkSession>) {
    let (engine, session) = launch(data_root, sink, &Arc::new(MemoryOsStore::new()));
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    (engine, session)
}

/// An engine on `data_root` with its regtest session open.
fn launch(
    data_root: PathBuf,
    sink: Arc<dyn EventSink>,
    os_store: &Arc<MemoryOsStore>,
) -> (Engine, Arc<NetworkSession>) {
    launch_on(data_root, sink, os_store, None)
}

/// [`launch`] on a computer with Touch ID or Windows Hello.
fn launch_with_device(
    data_root: PathBuf,
    sink: Arc<dyn EventSink>,
    os_store: &Arc<MemoryOsStore>,
) -> (Engine, Arc<NetworkSession>) {
    let device = Arc::new(crate::device_auth::TestDevice);
    launch_on(data_root, sink, os_store, Some(device))
}

fn launch_on(
    data_root: PathBuf,
    sink: Arc<dyn EventSink>,
    os_store: &Arc<MemoryOsStore>,
    device_auth: Option<Arc<dyn dw_vault::DeviceAuth>>,
) -> (Engine, Arc<NetworkSession>) {
    use dw_vault::{KdfParams, KdfPolicy, VaultConfig};
    let engine = Engine::new(
        EngineConfig {
            data_root,
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: os_store.clone(),
                device_auth,
                ..Default::default()
            },
        },
        sink,
    )
    .unwrap();
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    (engine, session)
}

/// An encrypted vault holding the wallets of `phrases`, keeping `keep`
/// automatic backups, launched again: locked, its imports' automatic
/// backups renamed to 2020 (older than any backup made now).
fn relaunched_locked(
    root: &Path,
    phrases: &[&[u8]],
    keep: u32,
    sink: Arc<Notices>,
) -> (Engine, Arc<NetworkSession>, Vec<WalletId>) {
    relaunched_locked_on(root, phrases, keep, sink, &Arc::new(MemoryOsStore::new()))
}

/// [`relaunched_locked`] on a store the test launches from again.
fn relaunched_locked_on(
    root: &Path,
    phrases: &[&[u8]],
    keep: u32,
    sink: Arc<Notices>,
    os_store: &Arc<MemoryOsStore>,
) -> (Engine, Arc<NetworkSession>, Vec<WalletId>) {
    let first = Arc::new(Notices::default());
    let (engine, session) = launch(root.to_path_buf(), first.clone(), os_store);
    engine
        .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
        .unwrap();
    let ids: Vec<_> = phrases
        .iter()
        .map(|p| import(&engine, &session, p))
        .collect();
    wait_for_listed(&engine, &session, ids.len());
    engine.block_on(session.set_backup_policy(keep)).unwrap();
    let dir = session.backup_directory();
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        let old = dir.join(format!("{}.2020-01-01-00-00.{EXTENSION}", b.wallet_id));
        std::fs::rename(&b.path, old).unwrap();
    }
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);

    let (engine, session) = launch(root.to_path_buf(), sink, os_store);
    assert_eq!(session.vault().lock_state(), LockState::Locked);
    (engine, session, ids)
}

/// Waits until `n` automatic backups are listed and none is being written.
fn wait_for_listed(engine: &Engine, session: &Arc<NetworkSession>, n: usize) {
    wait_until(&format!("{n} automatic backups"), || {
        engine
            .block_on(session.automatic_backups(None))
            .unwrap()
            .len()
            >= n
            && session.backups.in_flight().is_empty()
    });
}

fn unlock(engine: &Engine, session: &Arc<NetworkSession>) {
    engine
        .block_on(session.vault_op(|v| v.unlock(VAULT_PASSPHRASE, UnlockScope::Full)))
        .unwrap();
}

/// Puts a file where the automatic backups folder is.
fn block_backups(session: &NetworkSession) {
    let backups = session.backup_directory();
    std::fs::remove_dir_all(&backups).ok();
    std::fs::write(&backups, b"not a folder").unwrap();
}

/// A version 2 backup of `a` (with the damaged row) and `b`, both with
/// passphrase `bk`: restored into a vault that has `b`'s keys, it attaches
/// `a`'s and then fails `AlreadyExists(b)`, rolling `a` back.
fn write_two_wallet_backup(session: &NetworkSession, a: WalletId, b: WalletId, file: &Path) {
    let b64 = |v: &[u8]| base64::engine::general_purpose::STANDARD.encode(v);
    let header = serde_json::json!({
        "format": "dwbackup", "format_version": 2, "network": "regtest", "created_at": 1,
        "wallet_ids": [a.to_string(), b.to_string()], "automatic": false, "app_version": "test",
    });
    let header_line = serde_json::to_vec(&header).unwrap();
    let bundles: Vec<_> = [(a, true), (b, false)]
        .into_iter()
        .map(|(id, damaged)| {
            let rows: Vec<_> = damaged
                .then(|| serde_json::json!([{ "t": id.to_string() }, { "tb": b64(KEY) }, { "tb": b64(VALUE) }]))
                .into_iter()
                .collect();
            let payload = serde_json::json!({
                "name": "A", "birth_height": 0, "created_at": null,
                "app_rows": [{ "table": "settings_kv", "columns": ["scope", "key", "value"], "rows": rows }],
            });
            session
                .vault()
                .backup_bundle(&id.0, Some(b"bk"), &serde_json::to_vec(&payload).unwrap(), &header_line)
                .unwrap()
        })
        .collect();
    let mut out = b"DWBACKUP 2\n".to_vec();
    out.extend_from_slice(&header_line);
    out.push(b'\n');
    out.extend(serde_json::to_vec(&serde_json::json!({ "bundles": bundles })).unwrap());
    out.push(b'\n');
    std::fs::write(file, out).unwrap();
}

fn import(engine: &Engine, session: &Arc<NetworkSession>, phrase: &[u8]) -> WalletId {
    engine
        .block_on(session.import_wallet(
            Zeroizing::new(phrase.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions {
                birth_height: Some(0),
                ..Default::default()
            },
        ))
        .unwrap()
}

fn app_db(session: &NetworkSession) -> rusqlite::Connection {
    rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap()
}

/// Stores the settings row `KEY` = `VALUE` of `id`, both TEXT that is not
/// UTF-8.
fn store_damaged_row(session: &NetworkSession, id: WalletId) {
    app_db(session)
        .execute(
            "INSERT INTO settings_kv (scope, key, value) \
             VALUES (?1, CAST(?2 AS TEXT), CAST(?3 AS TEXT))",
            rusqlite::params![id.to_string(), KEY, VALUE],
        )
        .unwrap();
}

/// The type and bytes of each key and value of `id`'s settings rows whose
/// key is not UTF-8.
fn damaged_rows(session: &NetworkSession, id: WalletId) -> Vec<(String, Vec<u8>, String, Vec<u8>)> {
    let db = app_db(session);
    let mut stmt = db
        .prepare(
            "SELECT typeof(key), CAST(key AS BLOB), typeof(value), CAST(value AS BLOB) \
             FROM settings_kv WHERE scope = ?1 ORDER BY key",
        )
        .unwrap();
    stmt.query_map([id.to_string()], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })
    .unwrap()
    .collect::<rusqlite::Result<Vec<(String, Vec<u8>, String, Vec<u8>)>>>()
    .unwrap()
    .into_iter()
    .filter(|(_, key, _, _)| std::str::from_utf8(key).is_err())
    .collect()
}

fn backup(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, dest: &Path) {
    let info = engine
        .block_on(session.backup_wallet(
            id,
            dest.to_path_buf(),
            Some(Zeroizing::new(b"bk".to_vec())),
        ))
        .unwrap();
    assert_eq!(info.path, dest);
}

/// The file's header and its one bundle's payload, opened with `bk`.
fn open_backup(session: &NetworkSession, path: &Path) -> (BackupHeader, serde_json::Value) {
    let bytes = std::fs::read(path).unwrap();
    let (header, header_line, body) = split_header(&bytes).unwrap();
    let body = parse_body(body).unwrap();
    let (_, plain) = open_bundle(
        session.vault(),
        &body.bundles[0],
        Some(b"bk"),
        header_line,
        true,
    )
    .unwrap();
    (header, serde_json::from_slice(&plain).unwrap())
}

fn expected_damaged_row() -> Vec<(String, Vec<u8>, String, Vec<u8>)> {
    vec![("text".into(), KEY.to_vec(), "text".into(), VALUE.to_vec())]
}

/// The backup succeeds as version 2, carrying the key and value as `tb`,
/// and a restore into another data folder stores the same TEXT bytes.
#[test]
fn a_backup_of_a_non_utf8_key_restores_byte_identical() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    store_damaged_row(&session, id);
    let file = dir.path().join("w.dwbackup");

    backup(&engine, &session, id, &file);

    assert!(std::fs::read(&file).unwrap().starts_with(b"DWBACKUP 2\n"));
    let (header, payload) = open_backup(&session, &file);
    assert_eq!(header.format_version, 2);
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let settings = payload["app_rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["table"] == "settings_kv")
        .unwrap();
    assert!(
        settings["rows"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!([
                { "t": id.to_string() }, { "tb": b64(KEY) }, { "tb": b64(VALUE) }
            ])),
        "{settings}"
    );

    let (engine_b, session_b) = open(dir.path().join("b"), Arc::new(Notices::default()));
    let restored = engine_b
        .block_on(session_b.restore_backup(file, Some(Zeroizing::new(b"bk".to_vec()))))
        .unwrap();

    assert_eq!(restored, [id]);
    assert_eq!(damaged_rows(&session_b, id), expected_damaged_row());
}

/// The mark of a phrase generated here (#3242) goes with the wallet: added
/// again from a backup or from its phrase, it is a restored wallet.
#[test]
fn a_generated_wallet_added_again_is_a_restored_one() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = engine
        .block_on(session.import_generated_wallet(
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    let scope = dw_appdb::local_scope(&id.to_string());
    let marked = || {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        let key = "wallet.generated_here";
        appdb.setting(&scope, key).unwrap().is_some()
    };
    let remove = || {
        let wipe = session
            .vault()
            .authorize(
                dw_vault::GrantPurpose::Wipe,
                Some(&id.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id;
        engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    };
    assert!(marked());
    let file = dir.path().join("w.dwbackup");
    backup(&engine, &session, id, &file);
    remove();
    assert!(!marked(), "removed");
    let passphrase = Some(Zeroizing::new(b"bk".to_vec()));
    let restored = engine.block_on(session.restore_backup(file, passphrase));
    assert_eq!(restored.unwrap(), [id]);
    assert!(!marked(), "from the backup");
    // A removal's pre-delete backup is named by the second.
    let removed = unix_now();
    while unix_now() <= removed {
        std::thread::sleep(Duration::from_millis(10));
    }
    remove();
    assert_eq!(import(&engine, &session, PHRASE), id);
    assert!(!marked(), "from the phrase");
}

/// What is stored of the blocks a wallet was scanned to belongs to this
/// installation. No backup has it, a restore does not change it, and it goes with
/// the wallet.
#[test]
fn a_backup_has_nothing_of_the_blocks_a_wallet_was_scanned_to() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    let keys = [
        crate::scanned_block::KEY,
        crate::off_chain::KEY,
        crate::scanned_before::KEY,
    ];
    let scope = dw_appdb::local_scope(&id.to_string());
    let stored = |session: &NetworkSession| {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        keys.map(|key| appdb.setting(&scope, key).unwrap())
    };
    let [block, other] = ["07", "09"].map(|byte| byte.repeat(32));
    let note = serde_json::json!([1, {
        "replaced": [{
            "thing": "Held", "height": 5, "stored": block, "chain": other, "followed": false,
        }],
        "done": [], "compared": null, "awaited": [], "closed": 5,
    }]);
    let own = [format!("1:5:{block}"), note.to_string(), "1:5".into()];
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    for (key, value) in keys.iter().zip(&own) {
        appdb.set_setting(&scope, key, Some(value)).unwrap();
    }
    drop(appdb);
    let own = own.map(Some);
    let last = engine.block_on(session.scanned_block(id)).unwrap();
    assert_eq!(
        last.map(|last| last.block.height),
        Some(5),
        "it is read there"
    );
    let noted = engine.block_on(session.replaced_blocks(id)).unwrap();
    assert_eq!(noted.len(), 1, "it is read there");
    let file = dir.path().join("w.dwbackup");
    backup(&engine, &session, id, &file);
    let (_, payload) = open_backup(&session, &file);
    for key in keys {
        assert!(!payload.to_string().contains(key), "{key}");
    }

    let passphrase = || Some(Zeroizing::new(b"bk".to_vec()));
    let (engine_b, session_b) = open(dir.path().join("b"), Arc::new(Notices::default()));
    let restored = engine_b.block_on(session_b.restore_backup(file.clone(), passphrase()));
    assert_eq!(restored.unwrap(), [id]);
    assert_eq!(stored(&session_b), [None, None, None], "a new device");

    let again = engine.block_on(session.restore_backup(file.clone(), passphrase()));
    assert!(
        matches!(again, Err(EngineError::Backup(BackupFailure::AlreadyExists(there))) if there == id),
        "{again:?}"
    );
    assert_eq!(stored(&session), own, "the wallet is there");
    assert!(session.vault().delete_wallet_secret(&id.0).unwrap());
    let keys_back = engine.block_on(session.restore_backup(file, passphrase()));
    assert_eq!(keys_back.unwrap(), [id]);
    assert_eq!(stored(&session), own, "there without its keys");

    let wipe = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert_eq!(stored(&session), [None, None, None], "removed");
    assert_eq!(import(&engine, &session, PHRASE), id);
    assert_eq!(stored(&session), [None, None, None], "added again");
}

/// A backup whose TEXT values are all UTF-8 is still version 1, which
/// older apps read, and carries no `tb` value.
#[test]
fn a_backup_without_non_utf8_text_stays_format_1() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    let file = dir.path().join("w.dwbackup");

    backup(&engine, &session, id, &file);

    assert!(std::fs::read(&file).unwrap().starts_with(b"DWBACKUP 1\n"));
    let (header, payload) = open_backup(&session, &file);
    assert_eq!(header.format_version, 1);
    assert!(!payload.to_string().contains("\"tb\""), "{payload}");
}

/// The backup of a damaged row panics nowhere, so the engine is not marked
/// poisoned (DEC-110), and the next backup still succeeds.
#[test]
fn a_backup_of_a_non_utf8_row_leaves_the_engine_unpoisoned() {
    let name = "backup::backup_tests::a_backup_of_a_non_utf8_row_leaves_the_engine_unpoisoned";
    if !crate::platform::avatar_tests::in_child(name, "DW_BACKUP_NON_UTF8_CHILD") {
        return;
    }
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    store_damaged_row(&session, id);

    backup(&engine, &session, id, &dir.path().join("1.dwbackup"));

    assert!(!crate::engine_poisoned());
    backup(&engine, &session, id, &dir.path().join("2.dwbackup"));
    assert!(!crate::engine_poisoned());
}

/// A restore that attaches keys to a watch-only wallet and then fails
/// leaves the bundle's non-UTF-8 key row behind (rows of an existing wallet
/// are put back by key, and the key is not text). A backup of the wallet
/// still succeeds once its keys are back.
#[test]
fn a_damaged_row_a_rolled_back_restore_leaves_does_not_break_a_backup() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let a = import(&engine, &session, PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    let file = dir.path().join("two.dwbackup");
    write_two_wallet_backup(&session, a, b, &file);
    assert!(session.vault().delete_wallet_secret(&a.0).unwrap());

    let restored =
        engine.block_on(session.restore_backup(file, Some(Zeroizing::new(b"bk".to_vec()))));

    assert!(
        matches!(restored, Err(EngineError::Backup(BackupFailure::AlreadyExists(id))) if id == b),
        "{restored:?}"
    );
    assert!(!session.vault().has_wallet_secret(&a.0), "rolled back");
    assert_eq!(
        damaged_rows(&session, a),
        expected_damaged_row(),
        "left behind"
    );
    assert_eq!(import(&engine, &session, PHRASE), a);
    let again = dir.path().join("again.dwbackup");
    backup(&engine, &session, a, &again);
    assert!(std::fs::read(&again).unwrap().starts_with(b"DWBACKUP 2\n"));
}

/// A session with an encrypted vault that holds `OTHER_PHRASE`'s wallet, and a
/// backup whose restore there stores `PHRASE`'s and then fails.
fn a_restore_about_to_fail(
    dir: &Path,
) -> (
    Engine,
    Arc<NetworkSession>,
    WalletId,
    impl FnOnce(&Engine, &Arc<NetworkSession>),
) {
    let (engine, session) = open(dir.join("a"), Arc::new(Notices::default()));
    let a = import(&engine, &session, PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    let file = dir.join("two.dwbackup");
    write_two_wallet_backup(&session, a, b, &file);
    engine.block_on(engine.shutdown()).unwrap();

    let (engine, session) = launch(
        dir.join("b"),
        Arc::new(Notices::default()),
        &Arc::new(MemoryOsStore::new()),
    );
    engine
        .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
        .unwrap();
    assert_eq!(import(&engine, &session, OTHER_PHRASE), b);
    let restore = move |engine: &Engine, session: &Arc<NetworkSession>| {
        let passphrase = Some(Zeroizing::new(b"bk".to_vec()));
        let restored = engine.block_on(session.restore_backup(file, passphrase));
        assert!(
            matches!(restored, Err(EngineError::Backup(BackupFailure::AlreadyExists(id))) if id == b),
            "{restored:?}"
        );
    };
    (engine, session, a, restore)
}

#[test]
fn a_restore_that_fails_leaves_what_the_vault_held_before() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, a, restore) = a_restore_about_to_fail(dir.path());
    let secret = dw_vault::mnemonic::derive_secret(PHRASE, b"", false).unwrap();
    session.vault().store_wallet_secret(&a.0, &secret).unwrap();

    restore(&engine, &session);

    session.vault().lock();
    unlock(&engine, &session);
    let held = session.vault().reveal_open_mnemonic(&a.0).unwrap();
    assert_eq!(&held.phrase[..], PHRASE);
    assert!(engine.block_on(session.wallet(&a)).is_err(), "rolled back");
    assert_eq!(import(&engine, &session, PHRASE), a);
}

#[test]
fn a_restore_that_fails_takes_what_it_stored_out_of_the_vault() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, a, restore) = a_restore_about_to_fail(dir.path());

    restore(&engine, &session);

    assert!(!session.vault().has_wallet_secret(&a.0));
    assert!(engine.block_on(session.wallet(&a)).is_err(), "rolled back");
}

#[test]
fn a_restore_that_fails_leaves_a_watch_only_wallet_watch_only() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, a, restore) = a_restore_about_to_fail(dir.path());
    assert_eq!(import(&engine, &session, PHRASE), a);
    assert!(session.vault().delete_wallet_secret(&a.0).unwrap());

    restore(&engine, &session);

    assert!(!session.vault().has_wallet_secret(&a.0));
    assert!(engine.block_on(session.wallet(&a)).is_ok(), "still there");
}

/// The automatic backups of the v0.3.0 release (encrypted vault, `DWBACKUP
/// 1`, written at import: the wallet's name and fingerprint) restore with
/// its vault passphrase into a new data folder.
#[test]
fn a_release_backup_still_restores() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/upgrade/v0.3.0");
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("expected.json")).unwrap()).unwrap();
    let passphrase = expected["passphrase"].as_str().unwrap().as_bytes().to_vec();
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("data"), Arc::new(Notices::default()));
    let mut files: Vec<_> = std::fs::read_dir(root.join("data/regtest/backups"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 2);

    for file in files {
        assert!(std::fs::read(&file).unwrap().starts_with(b"DWBACKUP 1\n"));
        let restored = engine
            .block_on(
                session.restore_backup(file.clone(), Some(Zeroizing::new(passphrase.clone()))),
            )
            .unwrap();
        let id = restored[0];
        assert_eq!(
            restored,
            [automatic_wallet(&file.file_name().unwrap().to_string_lossy()).unwrap()]
        );
        let wallet = expected["wallets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["walletId"] == id.to_string().as_str())
            .unwrap();
        assert_eq!(
            session.hub.name_of(&id).map(|n| n.name).as_deref(),
            wallet["name"].as_str()
        );
    }
    for wallet in expected["wallets"].as_array().unwrap() {
        let id = wallet["walletId"].as_str().unwrap().to_owned();
        let fingerprint = engine
            .block_on(session.appdb_op(move |db| db.setting(&id, "bip32.master_fingerprint")))
            .unwrap();
        assert!(fingerprint.is_some_and(|f| f.len() == 8), "{wallet}");
    }
}

/// A failed automatic backup is recorded and sends `BackupFailed`; the
/// record goes when one succeeds, when automatic backups are turned off,
/// and with the wallet.
#[test]
fn a_failed_automatic_backup_is_recorded_and_announced_until_one_succeeds() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let backups = session.backup_directory();
    let block = || {
        std::fs::remove_dir_all(&backups).ok();
        std::fs::write(&backups, b"not a folder").unwrap();
    };
    let failures = || {
        engine
            .block_on(session.automatic_backup_failures())
            .unwrap()
    };
    block();
    let before = unix_now();

    // The import's own automatic backup fails.
    let id = import(&engine, &session, PHRASE);
    notices.wait_for_backup_failed(1);

    let recorded = failures();
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].0, id);
    assert!(
        (before..=unix_now()).contains(&recorded[0].1),
        "{recorded:?}"
    );

    std::fs::remove_file(&backups).unwrap();
    engine.block_on(session.automatic_backup(id, false));
    assert_eq!(failures(), []);
    assert_eq!(notices.backup_failed(), 1);
    assert_eq!(
        engine
            .block_on(session.automatic_backups(Some(id)))
            .unwrap()
            .len(),
        1
    );

    let fail_again = || {
        block();
        let n = notices.backup_failed();
        engine.block_on(session.automatic_backup(id, false));
        assert_eq!(notices.backup_failed(), n + 1);
        assert_eq!(failures().len(), 1);
        std::fs::remove_file(&backups).unwrap();
    };
    fail_again();
    engine.block_on(session.set_backup_policy(0)).unwrap();
    assert_eq!(failures(), []);

    engine.block_on(session.set_backup_policy(3)).unwrap();
    fail_again();

    // From here on the vault's credential is this device's alone: no file is
    // made, and the failure no longer matters.
    session.set_device_bound(Arc::new(|_| true));
    engine.block_on(session.automatic_backup(id, false));
    assert_eq!(failures(), []);
    let files = engine.block_on(session.automatic_backups(Some(id)));
    assert_eq!(files.unwrap().len(), 0);
    let wipe = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert_eq!(failures(), []);
}

fn failures(engine: &Engine, session: &Arc<NetworkSession>) -> Vec<(WalletId, u64)> {
    let mut f = engine
        .block_on(session.automatic_backup_failures())
        .unwrap();
    f.sort();
    f
}

fn record_failure_at(session: &NetworkSession, id: WalletId, at: &str) {
    let scope = dw_appdb::local_scope(&id.to_string());
    session
        .live()
        .unwrap()
        .appdb
        .set_setting(&scope, AUTO_FAILED_SETTING, Some(at))
        .unwrap();
}

/// A manual backup that succeeds runs an automatic backup when the last
/// one failed. With the folder still unwritable the record stays, dated
/// now; once the folder is free the record goes, also after a restart.
#[test]
fn a_manual_backup_retries_a_failed_automatic_backup() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let os_store = Arc::new(MemoryOsStore::new());
    let root = dir.path().join("a");
    let (engine, session) = launch(root.clone(), notices.clone(), &os_store);
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    block_backups(&session);
    let id = import(&engine, &session, PHRASE);
    notices.wait_for_backup_failed(1);
    record_failure_at(&session, id, "1000");
    let before = unix_now();

    backup(&engine, &session, id, &dir.path().join("1.dwbackup"));

    let still = failures(&engine, &session);
    assert_eq!(still.len(), 1, "{still:?}");
    assert_eq!(still[0].0, id);
    assert!((before..=unix_now()).contains(&still[0].1), "{still:?}");
    assert_eq!(notices.backup_failed(), 2);

    std::fs::remove_file(session.backup_directory()).unwrap();
    backup(&engine, &session, id, &dir.path().join("2.dwbackup"));

    assert_eq!(failures(&engine, &session), []);
    assert_eq!(
        engine
            .block_on(session.automatic_backups(Some(id)))
            .unwrap()
            .len(),
        1
    );
    engine.block_on(engine.shutdown()).unwrap();
    drop(engine);
    let (engine, session) = launch(root, Arc::new(Notices::default()), &os_store);
    assert_eq!(failures(&engine, &session), []);
}

/// A manual backup with no failed automatic one before it writes no
/// automatic backup.
#[test]
fn a_manual_backup_without_a_failure_writes_no_automatic_backup() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(b.path).unwrap();
    }

    backup(&engine, &session, id, &dir.path().join("1.dwbackup"));

    assert_eq!(
        engine.block_on(session.automatic_backups(None)).unwrap(),
        []
    );
}

/// An automatic backup whose file of the same minute appears while it is
/// built (another automatic backup of that minute) is skipped: nothing is
/// recorded or announced, and the file is left as it is.
#[test]
fn an_automatic_backup_of_a_minute_already_written_is_skipped() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    let backups = session.backup_directory();
    let mut complete = Vec::new();
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        complete = std::fs::read(&b.path).unwrap();
        std::fs::remove_file(b.path).unwrap();
    }
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    let s = Arc::clone(&session);
    let task = session
        .rt
        .spawn(async move { s.automatic_backup(id, false).await });
    assert!(pause.wait_reached(Duration::from_secs(60)));
    let now = unix_now();
    let taken: Vec<_> = [now - 60, now, now + 60]
        .into_iter()
        .map(|t| backups.join(automatic_name(&id, t)))
        .collect();
    for path in &taken {
        std::fs::write(path, &complete).unwrap();
    }

    pause.release.notify_one();
    engine.block_on(task).unwrap();

    assert_eq!(failures(&engine, &session), []);
    assert_eq!(notices.backup_failed(), 0);
    notices.wait_for_written(1);
    assert_eq!(notices.written(), 1);
    for path in &taken {
        assert_eq!(std::fs::read(path).unwrap(), complete);
    }
}

/// A failure record that is not UTF-8 text (a crafted row) is skipped when
/// the failures are listed, and turning automatic backups off still
/// deletes it with the others, in the write of the policy.
#[test]
fn an_unreadable_failure_record_neither_hides_others_nor_stops_turning_backups_off() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let a = import(&engine, &session, PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    wait_for_listed(&engine, &session, 2);
    app_db(&session)
        .execute(
            "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, CAST(?3 AS TEXT))",
            rusqlite::params![
                dw_appdb::local_scope(&a.to_string()),
                AUTO_FAILED_SETTING,
                b"\xff".to_vec()
            ],
        )
        .unwrap();
    record_failure_at(&session, b, "5");

    assert_eq!(failures(&engine, &session), [(b, 5)]);

    engine.block_on(session.set_backup_policy(0)).unwrap();

    assert_eq!(session.backup_policy().unwrap().keep, 0);
    let left: i64 = app_db(&session)
        .query_row(
            "SELECT count(*) FROM settings_kv WHERE key = ?1",
            [AUTO_FAILED_SETTING],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

/// An automatic backup of a wallet with a damaged row is version 2, and a
/// restore of it stores the row's TEXT bytes as they were.
#[test]
fn an_automatic_backup_of_a_damaged_row_restores_byte_identical() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(b.path).unwrap();
    }
    store_damaged_row(&session, id);

    engine.block_on(session.automatic_backup(id, false));

    let written = engine
        .block_on(session.automatic_backups(Some(id)))
        .unwrap();
    assert_eq!(written.len(), 1);
    assert!(
        std::fs::read(&written[0].path)
            .unwrap()
            .starts_with(b"DWBACKUP 2\n")
    );
    assert!(read_header(&written[0].path).unwrap().automatic);
    assert_eq!(notices.backup_failed(), 0);
    let file = dir.path().join("auto.dwbackup");
    std::fs::copy(&written[0].path, &file).unwrap();
    let wipe = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert_eq!(damaged_rows(&session, id), []);

    let restored = engine.block_on(session.restore_backup(file, None)).unwrap();

    assert_eq!(restored, [id]);
    assert_eq!(damaged_rows(&session, id), expected_damaged_row());
}

/// An encrypted vault is locked at open, where nothing is backed up; its
/// first unlock backs every wallet up once, in the background, and the
/// policy's rotation still holds. A second unlock backs nothing up.
#[test]
fn the_first_unlock_backs_up_every_wallet_once() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, ids) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 1, notices.clone());
    let listed = || engine.block_on(session.automatic_backups(None)).unwrap();
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 0);
    assert_eq!(listed().len(), 2);

    unlock(&engine, &session);
    notices.wait_for_written(2);

    let after = listed();
    assert_eq!(after.len(), 2, "{after:?}");
    for id in &ids {
        let mine: Vec<_> = after.iter().filter(|b| b.wallet_id == *id).collect();
        assert_eq!(mine.len(), 1, "{after:?}");
        assert!(
            !mine[0].path.to_string_lossy().contains(".2020-"),
            "{after:?}"
        );
    }
    assert_eq!(notices.backup_failed(), 0);
    assert_eq!(failures(&engine, &session), []);

    engine.block_on(session.lock_vault()).unwrap();
    for b in after {
        std::fs::remove_file(b.path).unwrap();
    }
    unlock(&engine, &session);

    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(listed(), []);
    assert_eq!(notices.written(), 2);
}

/// The first unlock's automatic backups that fail are recorded and
/// announced (`BackupFailed`, the app's toast).
#[test]
fn a_failed_backup_after_the_first_unlock_is_recorded_and_announced() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, mut ids) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    block_backups(&session);

    unlock(&engine, &session);
    notices.wait_for_backup_failed(2);

    ids.sort();
    let recorded: Vec<_> = failures(&engine, &session)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(recorded, ids);
    assert_eq!(notices.written(), 0);
}

/// The unlock returns while its automatic backup is still held: run on the
/// runtime with a bounded wait, so an unlock that waited for its backups
/// fails here instead of hanging.
#[test]
fn unlock_returns_before_its_backups_finish() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, ids) = relaunched_locked(dir.path(), &[PHRASE], 10, notices.clone());
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());

    let (sent, unlocked) = std::sync::mpsc::channel();
    let s = Arc::clone(&session);
    session.rt.spawn(async move {
        let out = s
            .vault_op(|v| v.unlock(VAULT_PASSPHRASE, UnlockScope::Full))
            .await;
        sent.send(out.is_ok()).unwrap();
    });

    assert_eq!(unlocked.recv_timeout(Duration::from_secs(60)), Ok(true));
    assert!(pause.wait_reached(Duration::from_secs(60)));
    assert_eq!(notices.written(), 0);
    pause.release.notify_one();
    notices.wait_for_written(1);
    let listed = engine
        .block_on(session.automatic_backups(Some(ids[0])))
        .unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
}

fn wipe_grant(session: &NetworkSession, id: WalletId) -> String {
    session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id
}

/// Waits until `task` ended or someone waits for the wallet lifecycle lock.
fn wait_finished_or_held<T>(session: &NetworkSession, task: &tokio::task::JoinHandle<T>) {
    wait_until("the call ends or waits for the lifecycle lock", || {
        task.is_finished() || session.wallet_lifecycle.waiting() > 0
    });
}

/// "Backups to keep" None set while an automatic backup is being written
/// waits for it, then keeps what it wrote and deletes the failure it
/// recorded. Unix only: it fails the backup by taking write permission away.
#[cfg(unix)]
#[test]
fn turning_backups_off_during_an_automatic_backup_keeps_its_backup_and_no_record() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(b.path).unwrap();
    }
    let during_a_backup = |block: bool| {
        let pause = Arc::new(TestPause::default());
        *session.backups.pause.lock().unwrap() = Some(pause.clone());
        let s = Arc::clone(&session);
        let backup = session.rt.spawn(async move {
            s.automatic_backup(id, false).await;
        });
        assert!(pause.wait_reached(Duration::from_secs(60)));
        if block {
            set_mode(&session.backup_directory(), 0o500);
        }
        let s = Arc::clone(&session);
        let off = session
            .rt
            .spawn(async move { s.set_backup_policy(0).await });
        wait_until("turning off ends or waits for the policy lock", || {
            off.is_finished() || session.backups.policy_waiting() > 0
        });
        pause.release.notify_one();
        engine.block_on(backup).unwrap();
        engine.block_on(off).unwrap().unwrap();
    };

    during_a_backup(false);

    assert_eq!(session.backup_policy().unwrap().keep, 0);
    let kept = engine.block_on(session.automatic_backups(None)).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(failures(&engine, &session), []);
    for b in kept {
        std::fs::remove_file(b.path).unwrap();
    }

    engine.block_on(session.set_backup_policy(3)).unwrap();
    during_a_backup(true);

    set_mode(&session.backup_directory(), 0o700);
    assert_eq!(notices.backup_failed(), 1);
    assert_eq!(failures(&engine, &session), []);
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Lowering "Backups to keep", or turning automatic backups off, deletes
/// no backup: a wallet's oldest go only when its next automatic backup is
/// written, under the count then set.
#[test]
fn a_lower_backup_count_deletes_nothing_until_the_next_backup() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    wait_until("no backup in flight", || {
        session.backups.in_flight().is_empty()
    });
    let backups = session.backup_directory();
    for minute in 0..3 {
        std::fs::write(backups.join(at_minute(id, minute)), &bytes).unwrap();
    }
    let listed = || list_automatic(&backups, "regtest", None).unwrap();

    engine.block_on(session.set_backup_policy(1)).unwrap();
    assert_eq!(listed().len(), 3);
    engine.block_on(session.set_backup_policy(0)).unwrap();
    assert_eq!(listed().len(), 3);
    assert_eq!(session.backup_policy().unwrap().keep, 0);

    engine.block_on(session.set_backup_policy(1)).unwrap();
    not_at_a_minute_end();
    run_automatic(&engine, &session, id);
    let left = listed();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path, backups.join(automatic_name(&id, unix_now())));
}

/// A phrase whose wallet is only watched (its master key added watch-only)
/// does not replace the vault: the seeds and the passphrase stay.
#[test]
fn a_recovery_for_a_watch_only_wallet_is_refused() {
    use key_wallet::bip32::{ChildNumber, ExtendedPrivKey, ExtendedPubKey};
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = launch(
        dir.path().join("a"),
        Arc::new(Notices::default()),
        &Arc::new(MemoryOsStore::new()),
    );
    engine
        .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
        .unwrap();
    let held = import(&engine, &session, PHRASE);
    let network = session.network.core_network();
    let seed = dw_vault::mnemonic::derive_secret(OTHER_PHRASE, b"", false)
        .unwrap()
        .seed;
    let mut xpub =
        ExtendedPubKey::from_priv(&ExtendedPrivKey::new_master(network, &seed[..]).unwrap());
    xpub.depth = 3;
    xpub.child_number = ChildNumber::Hardened(key_wallet::ChildIndex::ZERO);
    let watched = engine
        .block_on(session.import_watch_only(xpub.to_string(), Default::default()))
        .unwrap();
    assert_eq!(
        watched.0,
        dw_vault::mnemonic::wallet_id_for_seed(&seed, network).unwrap()
    );
    let vault_id = session.vault().vault_id();
    session.vault().lock();

    let refused = engine.block_on(session.recover_vault(
        watched.0,
        Zeroizing::new(OTHER_PHRASE.to_vec()),
        Zeroizing::new(Vec::new()),
        Zeroizing::new(b"new pw".to_vec()),
    ));

    assert!(
        matches!(
            refused,
            Err(EngineError::Vault(dw_vault::VaultError::RecoveryMismatch))
        ),
        "{refused:?}"
    );
    assert_eq!(session.vault().vault_id(), vault_id);
    session
        .vault()
        .unlock(VAULT_PASSPHRASE, UnlockScope::Full)
        .unwrap();
    assert_eq!(session.vault().status().wallets_with_secrets, vec![held.0]);
}

/// With "Backups to keep" None, a user backup deletes a failure record that
/// is still there: the Settings row it shows says to make one.
#[test]
fn a_backup_with_automatic_backups_off_clears_a_stale_failure_record() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    engine.block_on(session.set_backup_policy(0)).unwrap();
    record_failure_at(&session, id, "1000");

    backup(&engine, &session, id, &dir.path().join("1.dwbackup"));

    assert_eq!(failures(&engine, &session), []);
}

/// A recovery ("Forgot passphrase") of a vault locked at launch backs every
/// wallet up under the new passphrase, and so does a passphrase change
/// later in the same session.
#[test]
fn a_credential_change_backs_every_wallet_up_again() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, ids) = relaunched_locked(dir.path(), &[PHRASE], 10, notices.clone());

    engine
        .block_on(session.recover_vault(
            ids[0].0,
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            Zeroizing::new(b"new pw".to_vec()),
        ))
        .unwrap();
    notices.wait_for_written(1);

    let listed = || {
        engine
            .block_on(session.automatic_backups(Some(ids[0])))
            .unwrap()
    };
    let newest = || {
        listed()
            .into_iter()
            .find(|b| {
                let name = b.path.to_string_lossy();
                !name.contains(".2020-") && !name.contains(".2021-")
            })
            .unwrap()
            .path
    };
    let sealed_with = |file: PathBuf, folder: &str, old: &[u8], new: &[u8]| {
        let (engine_b, session_b) = open(dir.path().join(folder), Arc::new(Notices::default()));
        let restore = |pw: &[u8]| {
            engine_b
                .block_on(session_b.restore_backup(file.clone(), Some(Zeroizing::new(pw.to_vec()))))
        };
        assert!(
            matches!(
                restore(old),
                Err(EngineError::Backup(BackupFailure::WrongPassphrase))
            ),
            "{folder}: the old passphrase"
        );
        assert_eq!(
            restore(new).unwrap(),
            [ids[0]],
            "{folder}: the new passphrase"
        );
    };
    // Beside the replaced vault's own.
    wait_until("the new vault's backup", || listed().len() == 2);
    sealed_with(newest(), "b", VAULT_PASSPHRASE, b"new pw");
    let backups = session.backup_directory();
    std::fs::rename(
        newest(),
        backups.join(format!("{}.2021-01-01-00-00.{EXTENSION}", ids[0])),
    )
    .unwrap();

    engine
        .block_on(session.change_passphrase(
            Zeroizing::new(b"new pw".to_vec()),
            Zeroizing::new(b"newer pw".to_vec()),
        ))
        .unwrap();
    wait_until("the backup under the newer passphrase", || {
        listed().len() == 3
    });
    sealed_with(newest(), "c", b"new pw", b"newer pw");
    assert_eq!(notices.backup_failed(), 0);
}

/// Whether copies made before a passphrase change or a reset still wait.
fn old_copies_wait(session: &NetworkSession) -> bool {
    session.copies_to_follow().unwrap().is_some()
}

/// The vault's backups and replaced files settled, or `n` runs over.
fn wait_for_runs(session: &NetworkSession, n: usize) {
    wait_until("the backups' runs to end", || {
        session.backups.runs_done.load(Ordering::SeqCst) >= n && session.backups.settled()
    });
}

/// Restores `file` into an engine of its own with `pw`.
fn restores(root: &Path, file: &Path, pw: &[u8]) -> Result<Vec<WalletId>, EngineError> {
    let folder = tempfile::tempdir_in(root).unwrap();
    let (engine, session) = open(folder.path().join("data"), Arc::new(Notices::default()));
    engine.block_on(session.restore_backup(file.into(), Some(Zeroizing::new(pw.to_vec()))))
}

fn wrong_passphrase(r: Result<Vec<WalletId>, EngineError>) -> bool {
    matches!(r, Err(EngineError::Backup(BackupFailure::WrongPassphrase)))
}

fn change(engine: &Engine, session: &Arc<NetworkSession>, new: &[u8]) {
    engine
        .block_on(session.change_passphrase(
            Zeroizing::new(VAULT_PASSPHRASE.to_vec()),
            Zeroizing::new(new.to_vec()),
        ))
        .unwrap();
}

/// An earlier backup is one of a wallet that is here which what opens the
/// vault now does not open. The automatic ones follow a change; those the
/// user saved don't. A folder that can't be read is no answer.
#[test]
fn an_earlier_backup_is_one_that_only_a_passphrase_from_before_opens() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE, OTHER_PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let folder = session.backup_directory();
    let saved = ["one", "two"].map(|name| folder.join(name).with_extension(EXTENSION));
    for (id, path) in ids.iter().zip(&saved) {
        let made = session.backup_wallet(*id, path.clone(), None);
        engine.block_on(made).unwrap();
    }
    let earlier = || engine.block_on(session.has_earlier_backup());
    assert!(!earlier().unwrap(), "all take today's");

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);
    assert!(earlier().unwrap());
    std::fs::remove_file(&saved[0]).unwrap();
    assert!(earlier().unwrap(), "the other wallet's");
    let v = session.vault();
    let wipe = v.authorize(
        GrantPurpose::Wipe,
        Some(&ids[1].0),
        Credential::Passphrase(b"new pw"),
    );
    engine
        .block_on(session.remove_wallet(ids[1], wipe.unwrap().id))
        .unwrap();
    assert!(!earlier().unwrap(), "its wallet is gone");

    std::fs::rename(&folder, dir.path().join("moved")).unwrap();
    assert!(!earlier().unwrap());
    std::fs::write(&folder, b"no folder").unwrap();
    assert!(earlier().is_err());
}

/// A passphrase change makes every automatic backup over for the new
/// passphrase, a removed wallet's included, with the content it had. A
/// backup the user saved keeps every byte, and a file that does not open is
/// left as it is.
#[test]
fn automatic_backups_follow_a_passphrase_change() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE, OTHER_PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let saved = dir.path().join("saved.dwbackup");
    engine
        .block_on(session.backup_wallet(ids[0], saved.clone(), None))
        .unwrap();
    let saved_bytes = std::fs::read(&saved).unwrap();
    let wipe = {
        let v = session.vault();
        (v.authorize(
            GrantPurpose::Wipe,
            Some(&ids[1].0),
            Credential::Passphrase(VAULT_PASSPHRASE),
        ))
        .unwrap()
        .id
    };
    engine
        .block_on(session.remove_wallet(ids[1], wipe))
        .unwrap();
    let old = |id: WalletId| {
        (session.backup_directory()).join(format!("{id}.2020-01-01-00-00.{EXTENSION}"))
    };
    let before = std::fs::read(old(ids[0])).unwrap();
    let broken =
        (session.backup_directory()).join(format!("{}.2019-01-01-00-00.{EXTENSION}", ids[0]));
    let mut cut: serde_json::Value =
        serde_json::from_slice(&before[header_end(&before)..]).unwrap();
    let sealed = &mut cut["bundles"][0]["payload"]["ct"];
    *sealed = serde_json::json!(sealed.as_str().unwrap().replace('0', "1"));
    let mut bytes = before[..header_end(&before)].to_vec();
    bytes.extend(serde_json::to_vec(&cut).unwrap());
    std::fs::write(&broken, &bytes).unwrap();

    let shared = |path: &Path| {
        let read = engine.block_on(session.backup_to_share(path.into()));
        read.unwrap()
    };
    let opens = |path: &Path| {
        let (bytes, opens) = shared(path).unwrap();
        assert_eq!(bytes, std::fs::read(path).unwrap());
        opens
    };
    assert_eq!(opens(&saved), OpensWith::Today);
    assert_eq!(opens(&old(ids[0])), OpensWith::Today);

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);

    assert!(!old_copies_wait(&session));
    let listed = engine.block_on(session.automatic_backups(None)).unwrap();
    assert!(listed.len() >= 4, "none was given up: {listed:?}");
    for b in listed.iter().filter(|b| b.path != broken) {
        assert!(
            wrong_passphrase(restores(dir.path(), &b.path, VAULT_PASSPHRASE)),
            "{:?}",
            b.path
        );
        let restored = restores(dir.path(), &b.path, b"new pw").unwrap();
        assert_eq!(restored, [b.wallet_id], "{:?}", b.path);
    }
    assert_eq!(opens(&old(ids[0])), OpensWith::Today, "made over");
    // Today's passphrase restores it here, but opens no copy of it elsewhere.
    assert_eq!(opens(&saved), OpensWith::Earlier);
    assert!(shared(&dir.path().join("none.dwbackup")).is_none());
    assert_eq!(opens(&broken), OpensWith::Earlier, "damaged");
    let (other, elsewhere) = open(dir.path().join("b"), Arc::new(Notices::default()));
    let there = other.block_on(elsewhere.backup_to_share(saved.clone()));
    let (_, there) = there.unwrap().unwrap();
    assert_eq!(there, OpensWith::Own, "another vault's");
    session.set_device_bound(Arc::new(|_| true));
    assert_eq!(
        opens(&saved),
        OpensWith::Own,
        "a PIN restores it only with that"
    );
    let after = std::fs::read(old(ids[0])).unwrap();
    let parts = |bytes: &[u8]| {
        let end = header_end(bytes);
        let mut body: serde_json::Value = serde_json::from_slice(&bytes[end..]).unwrap();
        body["bundles"][0]["slot"].take();
        (bytes[..end].to_vec(), body)
    };
    assert_ne!(before, after);
    assert_eq!(parts(&before), parts(&after), "only the slot is new");
    assert_eq!(std::fs::read(&broken).unwrap(), bytes);
    assert_eq!(std::fs::read(&saved).unwrap(), saved_bytes);
    assert_eq!(
        restores(dir.path(), &saved, VAULT_PASSPHRASE).unwrap(),
        [ids[0]]
    );
}

/// A backup from before the wallet had any passphrase, on a phone whose PIN
/// opens it now: none that is typed opens it, so none is asked for again.
#[test]
fn a_backup_only_the_device_could_open_takes_no_typed_passphrase() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    let made = engine
        .block_on(session.automatic_backups(Some(id)))
        .unwrap();
    session.set_device_bound(Arc::new(|_| true));
    let grant = (session.vault())
        .authorize(GrantPurpose::ChangeCredential, None, Credential::None)
        .unwrap();
    let secret = b"a secret of the device";
    engine
        .block_on(session.encrypt_vault(Zeroizing::new(secret.to_vec()), grant.id))
        .unwrap();
    session.vault().unlock(secret, UnlockScope::Full).unwrap();
    let typed = Some(Zeroizing::new(b"typed".to_vec()));
    let restored = engine.block_on(session.restore_backup(made[0].path.clone(), typed));
    assert!(wrong_passphrase(restored));
}

/// A second change right after the first, whose clean-up still runs: every
/// automatic backup ends up under the last passphrase, and one to a secret
/// nobody types takes none along.
#[test]
fn a_change_during_the_clean_up_of_another_is_not_lost() {
    for last in [Some(&b"newer pw"[..]), None] {
        let dir = dw_testutil::private_tempdir();
        let (engine, session, _) = relaunched_locked(
            &dir.path().join("a"),
            &[PHRASE, OTHER_PHRASE],
            10,
            Arc::new(Notices::default()),
        );
        unlock(&engine, &session);
        wait_for_runs(&session, 1);
        change(&engine, &session, b"new pw");
        let from = Zeroizing::new(b"new pw".to_vec());
        match last {
            Some(pw) => {
                engine.block_on(session.change_passphrase(from, Zeroizing::new(pw.to_vec())))
            }
            None => engine
                .block_on(session.change_to_device_secret(from, Zeroizing::new(vec![b'f'; 64]))),
        }
        .unwrap();
        wait_for_runs(&session, 3);
        assert!(!old_copies_wait(&session));
        for b in engine.block_on(session.automatic_backups(None)).unwrap() {
            if last.is_none() && !b.path.to_string_lossy().contains(".2020-") {
                continue;
            }
            let opens: Vec<_> = [VAULT_PASSPHRASE, b"new pw", b"newer pw"]
                .into_iter()
                .filter(|pw| restores(dir.path(), &b.path, pw).is_ok())
                .collect();
            match last {
                Some(pw) => assert_eq!(opens, [pw], "{:?}", b.path),
                None => assert_eq!(opens.len(), 1, "{:?}", b.path),
            }
        }
    }
}

/// A change waits for a clean-up that runs, before it writes its note or
/// touches the vault.
#[test]
fn a_change_waits_for_a_running_clean_up() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, _) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let running = engine.block_on(session.backups.old_copies.lock());
    let changing = session.rt.spawn({
        let session = Arc::clone(&session);
        async move {
            let pw = |pw: &[u8]| Zeroizing::new(pw.to_vec());
            (session.change_passphrase(pw(VAULT_PASSPHRASE), pw(b"new pw"))).await
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(!changing.is_finished());
    assert!(!old_copies_wait(&session), "not changed yet");
    drop(running);
    engine.block_on(changing).unwrap().unwrap();
    wait_for_runs(&session, 2);
    assert!(!old_copies_wait(&session), "and it was carried out");

    let running = engine.block_on(session.backups.old_copies.lock());
    let replacing = session.rt.spawn({
        let session = Arc::clone(&session);
        async move { (session.change_lost_passphrase(Zeroizing::new(vec![b'f'; 64]))).await }
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(!replacing.is_finished());
    drop(running);
    engine.block_on(replacing).unwrap().unwrap();
}

/// A change to a secret nobody types leaves the earlier backups opening
/// with the passphrase the user knows, and so does a wrong old passphrase.
#[test]
fn automatic_backups_do_not_follow_a_secret_nobody_types() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let old = (session.backup_directory()).join(format!("{}.2020-01-01-00-00.{EXTENSION}", ids[0]));
    let bytes = std::fs::read(&old).unwrap();
    let wrong = engine.block_on(session.change_passphrase(
        Zeroizing::new(b"not it".to_vec()),
        Zeroizing::new(b"new pw".to_vec()),
    ));
    assert!(wrong.is_err());
    assert!(!old_copies_wait(&session), "nothing changed");
    engine
        .block_on(session.change_to_device_secret(
            Zeroizing::new(VAULT_PASSPHRASE.to_vec()),
            Zeroizing::new([b'f'; 64].to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 2);
    assert_eq!(std::fs::read(&old).unwrap(), bytes);

    // The secret is lost and another one takes its place.
    engine
        .block_on(session.change_lost_passphrase(Zeroizing::new(vec![b'g'; 64])))
        .unwrap();
    wait_for_runs(&session, 3);
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
}

/// A move from a secret nobody types to a passphrase that failed, or was cut
/// short, before the vault was written: the vault still opens with the
/// secret, so the copies that open with a passphrase the user knows stay as
/// they are when the clean-up runs again.
#[test]
fn a_move_to_a_passphrase_that_did_not_happen_touches_no_copy() {
    const SECRET: &[u8] = &[b'f'; 64];
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("a");
    let (engine, session, ids) =
        relaunched_locked(&root, &[PHRASE], 10, Arc::new(Notices::default()));
    engine
        .block_on(session.recover_vault(
            ids[0].0,
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            Zeroizing::new(SECRET.to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 1);
    let old = (session.backup_directory()).join(format!("{}.2020-01-01-00-00.{EXTENSION}", ids[0]));
    let bytes = std::fs::read(&old).unwrap();
    let copies = || session.vault().status().replaced_vault_copies;
    assert_eq!(copies(), 1);
    let to_typed = || {
        engine.block_on(session.change_passphrase(
            Zeroizing::new(SECRET.to_vec()),
            Zeroizing::new(b"new pw".to_vec()),
        ))
    };
    let staging = session.vault().dir().join("vault.dwv.tmp");
    std::fs::create_dir(&staging).unwrap();
    assert!(to_typed().is_err(), "the vault could not be written");
    std::fs::remove_dir(&staging).unwrap();
    engine.block_on(session.make_old_copies_over());
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
    assert_eq!(copies(), 1);
    assert_eq!(
        restores(dir.path(), &old, VAULT_PASSPHRASE).unwrap(),
        [ids[0]]
    );

    // The replaced vault's stay with the move that happens too.
    to_typed().unwrap();
    wait_for_runs(&session, 2);
    assert!(!old_copies_wait(&session));
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
    assert_eq!(copies(), 1);
}

/// A phone's move from its own secret to a passphrase backs up twice: at
/// once, while the secret's slot is still there, and again once it went, in
/// the same session or after the app starts again. The first makes no backup
/// and touches no old copy: neither the replaced vault and its backup nor
/// one an earlier version made under the phone's secret. The second makes
/// over the latter and leaves the former.
#[test]
fn a_phones_move_to_a_passphrase_makes_its_copies_over_once_it_is_backed_up() {
    const SECRET: &[u8] = &[b'f'; 64];
    for (earlier_version, restart) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("a");
        let os_store = Arc::new(MemoryOsStore::new());
        let sink = Arc::new(Notices::default());
        let (engine, session, ids) = relaunched_locked_on(&root, &[PHRASE], 10, sink, &os_store);
        let bound = Arc::new(AtomicBool::new(!earlier_version));
        let slot = Arc::clone(&bound);
        session.set_device_bound(Arc::new(move |_| slot.load(Ordering::SeqCst)));
        engine
            .block_on(session.recover_vault(
                ids[0].0,
                Zeroizing::new(PHRASE.to_vec()),
                Zeroizing::new(Vec::new()),
                Zeroizing::new(SECRET.to_vec()),
            ))
            .unwrap();
        wait_for_runs(&session, 1);
        bound.store(true, Ordering::SeqCst);
        let named = |date: &str| {
            (session.backup_directory()).join(format!("{}.{date}-00-00.{EXTENSION}", ids[0]))
        };
        let (old, under_secret) = (named("2020-01-01"), named("2020-01-02"));
        let made: Vec<_> = (engine.block_on(session.automatic_backups(None)).unwrap())
            .into_iter()
            .map(|b| b.path)
            .filter(|p| *p != old)
            .collect();
        assert_eq!(made.len(), usize::from(earlier_version));
        for file in made {
            std::fs::rename(file, &under_secret).unwrap();
        }
        let before = [&old, &under_secret].map(|p| std::fs::read(p).ok());
        assert_eq!(session.vault().status().replaced_vault_copies, 1);

        engine
            .block_on(session.change_passphrase(
                Zeroizing::new(SECRET.to_vec()),
                Zeroizing::new(b"new pw".to_vec()),
            ))
            .unwrap();
        wait_for_runs(&session, 2);
        assert_eq!(session.vault().status().replaced_vault_copies, 1);
        assert_eq!([&old, &under_secret].map(|p| std::fs::read(p).ok()), before);
        assert!(old_copies_wait(&session));

        let (engine, session) = if restart {
            engine.block_on(engine.shutdown()).unwrap();
            drop((session, engine));
            let (engine, session) = launch(root, Arc::new(Notices::default()), &os_store);
            engine
                .block_on(session.vault_op(|v| v.unlock(b"new pw", UnlockScope::Full)))
                .unwrap();
            wait_for_runs(&session, 1);
            (engine, session)
        } else {
            bound.store(false, Ordering::SeqCst);
            session.back_up_after_credential_change();
            wait_for_runs(&session, 3);
            (engine, session)
        };
        assert_eq!(session.vault().status().replaced_vault_copies, 1);
        assert!(!old_copies_wait(&session));
        assert_eq!(std::fs::read(&old).ok(), before[0]);
        let left = engine.block_on(session.automatic_backups(None)).unwrap();
        assert_eq!(left.len(), 2 + usize::from(earlier_version));
        for b in left.iter().filter(|b| b.path != old) {
            assert_eq!(restores(dir.path(), &b.path, b"new pw").unwrap(), [ids[0]]);
        }
    }
}

/// Closes the session and leaves its vault, and any it replaced, as an
/// earlier version wrote them: not saying whether the passphrase is one the
/// user types.
fn as_an_earlier_version_wrote_it(session: Arc<NetworkSession>, engine: Engine) {
    let dir = session.vault().dir().to_path_buf();
    engine.block_on(engine.shutdown()).unwrap();
    drop((session, engine));
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name != "vault.dwv" && !name.starts_with("vault.dwv.replaced-") {
            continue;
        }
        let mut vault: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let slot = vault["slot_p"].as_object_mut().unwrap();
        assert_eq!(slot.remove("copies_follow"), Some(false.into()), "{name}");
        std::fs::write(&path, serde_json::to_vec(&vault).unwrap()).unwrap();
    }
}

/// A passphrase set before the app kept track, with automatic backups that
/// open with an earlier one: they follow it at the first unlock, once the
/// host says that no secret of the device opens the vault, and not while it
/// says one does or says nothing. Stopped half way, the next start finishes.
/// A file the user saved keeps every byte.
#[test]
fn backups_from_before_an_update_follow_the_passphrase_set_before_it() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("a");
    let os_store = Arc::new(MemoryOsStore::new());
    let (engine, session, ids) = relaunched_locked_on(
        &root,
        &[PHRASE, OTHER_PHRASE],
        10,
        Arc::new(Notices::default()),
        &os_store,
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let saved = dir.path().join("saved.dwbackup");
    engine
        .block_on(session.backup_wallet(ids[0], saved.clone(), None))
        .unwrap();
    let saved_bytes = std::fs::read(&saved).unwrap();
    engine
        .block_on(session.change_to_device_secret(
            Zeroizing::new(VAULT_PASSPHRASE.to_vec()),
            Zeroizing::new(b"new pw".to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 2);
    let old: Vec<_> = (ids.iter())
        .map(|id| (session.backup_directory()).join(format!("{id}.2020-01-01-00-00.{EXTENSION}")))
        .collect();
    let read = || -> Vec<_> { old.iter().map(|p| std::fs::read(p).unwrap()).collect() };
    let before = read();
    as_an_earlier_version_wrote_it(session, engine);

    let start = |bound: Option<bool>| {
        let (engine, session) = launch(root.clone(), Arc::new(Notices::default()), &os_store);
        if let Some(bound) = bound {
            session.set_device_bound(Arc::new(move |_| bound));
        }
        engine
            .block_on(session.vault_op(|v| v.unlock(b"new pw", UnlockScope::Full)))
            .unwrap();
        wait_for_runs(&session, 1);
        (engine, session)
    };
    let stop = |engine: Engine, session: Arc<NetworkSession>| {
        engine.block_on(engine.shutdown()).unwrap();
        drop((session, engine));
    };
    for unsure in [None, Some(true)] {
        let (engine, session) = start(unsure);
        assert_eq!(read(), before);
        stop(engine, session);
    }

    let (engine, session) = start(Some(false));
    assert!(!old_copies_wait(&session));
    for (file, id) in old.iter().zip(&ids) {
        assert_eq!(restores(dir.path(), file, b"new pw").unwrap(), [*id]);
        assert!(wrong_passphrase(restores(
            dir.path(),
            file,
            VAULT_PASSPHRASE
        )));
    }
    // Stopped after the first file, before it was noted that all follow.
    std::fs::write(&old[1], &before[1]).unwrap();
    let appdb = session.live().unwrap().appdb;
    appdb
        .set_setting("", COPIES_FOLLOWED_SETTING, None)
        .unwrap();
    drop(appdb);
    stop(engine, session);
    let (engine, session) = start(Some(false));
    assert!(!old_copies_wait(&session));
    assert_ne!(read()[1], before[1]);
    for (file, id) in old.iter().zip(&ids) {
        assert_eq!(restores(dir.path(), file, b"new pw").unwrap(), [*id]);
    }
    assert_eq!(std::fs::read(&saved).unwrap(), saved_bytes);
    assert_eq!(
        restores(dir.path(), &saved, VAULT_PASSPHRASE).unwrap(),
        [ids[0]]
    );
    stop(engine, session);
}

/// A reset deletes nothing: the replaced vault's file and its automatic
/// backups stay, byte for byte, and open with the earlier passphrase. Not
/// when the new vault holds every wallet with a backup of its own, nor when
/// one was removed and added again before or after, whose new backup lacks
/// what only the app kept (here a Dash Core wallet's address range).
#[test]
fn a_reset_deletes_no_backup_and_no_vault() {
    const RANGE: &str = "2500,40";
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE, OTHER_PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    let old: Vec<_> = (ids.iter())
        .map(|id| (session.backup_directory()).join(format!("{id}.2020-01-01-00-00.{EXTENSION}")))
        .collect();
    let range = |session: &NetworkSession, id: WalletId| {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        appdb
            .setting(&id.to_string(), crate::compat::ISSUED_SETTING)
            .unwrap()
    };
    let add_again = |id: WalletId, phrase: &[u8], passphrase: &[u8]| {
        let grant = (session.vault())
            .authorize(
                GrantPurpose::Wipe,
                Some(&id.0),
                Credential::Passphrase(passphrase),
            )
            .unwrap()
            .id;
        engine.block_on(session.remove_wallet(id, grant)).unwrap();
        assert_eq!(import(&engine, &session, phrase), id);
        assert_eq!(range(&session, id), None);
        wait_until("its backup", || session.backups.settled());
    };
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    for (id, old) in ids.iter().zip(&old) {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        appdb
            .set_setting(&id.to_string(), crate::compat::ISSUED_SETTING, Some(RANGE))
            .unwrap();
        for b in engine
            .block_on(session.automatic_backups(Some(*id)))
            .unwrap()
        {
            std::fs::remove_file(b.path).unwrap();
        }
        run_automatic(&engine, &session, *id);
        let made = engine
            .block_on(session.automatic_backups(Some(*id)))
            .unwrap();
        std::fs::rename(&made[0].path, old).unwrap();
    }
    let read = || -> Vec<_> { old.iter().map(|p| std::fs::read(p).ok()).collect() };
    let before = read();

    add_again(ids[0], PHRASE, VAULT_PASSPHRASE);
    engine
        .block_on(session.recover_vault(
            ids[0].0,
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            Zeroizing::new(b"new pw".to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 2);
    add_again(ids[1], OTHER_PHRASE, b"new pw");
    // A later change makes over the new vault's own backups alone.
    engine
        .block_on(session.change_passphrase(
            Zeroizing::new(b"new pw".to_vec()),
            Zeroizing::new(b"newer pw".to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 3);

    assert!(!old_copies_wait(&session));
    assert!(read() == before, "a replaced vault's backup changed");
    assert_eq!(session.vault().status().replaced_vault_copies, 1);
    for (id, old) in ids.iter().zip(&old) {
        let folder = tempfile::tempdir_in(dir.path()).unwrap();
        let (other, restored) = open(folder.path().join("data"), Arc::new(Notices::default()));
        let passphrase = Zeroizing::new(VAULT_PASSPHRASE.to_vec());
        other
            .block_on(restored.restore_backup(old.clone(), Some(passphrase)))
            .unwrap();
        assert_eq!(range(&restored, *id).as_deref(), Some(RANGE));
    }
}

/// A vault relaunched with one wallet, automatic backups off and the backup
/// from before at its 2020 name, unlocked, with that backup's bytes.
fn with_an_old_copy(root: &Path) -> (Engine, Arc<NetworkSession>, WalletId, PathBuf, Vec<u8>) {
    let (engine, session, ids) =
        relaunched_locked(root, &[PHRASE], 0, Arc::new(Notices::default()));
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let old = (session.backup_directory()).join(format!("{}.2020-01-01-00-00.{EXTENSION}", ids[0]));
    let bytes = std::fs::read(&old).unwrap();
    (engine, session, ids[0], old, bytes)
}

/// What a passphrase change must not make over keeps every byte: a file the
/// user saved among the automatic ones under a name like theirs, a link with
/// such a name, and one that names another wallet. The one beside them
/// follows.
#[test]
fn a_passphrase_change_makes_over_only_what_is_an_automatic_backup() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, old, _) = with_an_old_copy(&dir.path().join("a"));
    let at = |id: WalletId, year: u32| {
        (session.backup_directory()).join(format!("{id}.{year}-01-01-00-00.{EXTENSION}"))
    };
    let left = [at(id, 2017), at(WalletId([9; 32]), 2018)];
    engine
        .block_on(session.backup_wallet(id, left[0].clone(), None))
        .unwrap();
    std::fs::copy(&old, &left[1]).unwrap();
    #[cfg(unix)]
    let left = {
        let outside = dir.path().join("outside.dwbackup");
        std::fs::copy(&old, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, at(id, 2019)).unwrap();
        let [saved, other] = left;
        [saved, other, outside, at(id, 2019)]
    };
    let read = || -> Vec<_> { left.iter().map(|p| std::fs::read(p).unwrap()).collect() };
    let before = read();

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);

    assert!(!old_copies_wait(&session));
    assert!(read() == before, "a file that is not the app's changed");
    #[cfg(unix)]
    assert!(at(id, 2019).is_symlink());
    assert_eq!(
        restores(dir.path(), &left[0], VAULT_PASSPHRASE).unwrap(),
        [id]
    );
    assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);

    // Nor does the count of automatic backups take the saved one.
    engine.block_on(session.set_backup_policy(1)).unwrap();
    run_automatic(&engine, &session, id);
    assert!(!old.exists());
    assert!(std::fs::read(&left[0]).unwrap() == before[0]);
    let listed = engine.block_on(session.automatic_backups(None)).unwrap();
    assert!(listed.iter().all(|b| b.path != left[0]), "{listed:?}");
}

/// Behind a link that stands in the place of the backups' folder nothing is
/// made over. Once the folder is there again, the next run does it.
#[cfg(unix)]
#[test]
fn a_linked_backup_folder_keeps_what_is_behind_it() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, old, bytes) = with_an_old_copy(&dir.path().join("a"));
    let folder = session.backup_directory();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::rename(&folder, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);
    assert!(old_copies_wait(&session));
    assert!(std::fs::read(&old).unwrap() == bytes);

    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&elsewhere, &folder).unwrap();
    engine.block_on(session.make_old_copies_over());
    assert!(!old_copies_wait(&session));
    assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);
}

/// A copy that can't be read for now waits, and the others go on. Unix only:
/// it takes read permission away.
#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_read_waits_alone() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, old, bytes) = with_an_old_copy(&dir.path().join("a"));
    let shut = old.with_file_name(format!("{id}.2019-01-01-00-00.{EXTENSION}"));
    std::fs::copy(&old, &shut).unwrap();
    set_mode(&shut, 0o000);
    let readable = std::fs::File::open(&shut).is_ok();

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);

    assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);
    set_mode(&shut, 0o600);
    if !readable {
        assert!(old_copies_wait(&session));
        assert!(std::fs::read(&shut).unwrap() == bytes);
        engine.block_on(session.make_old_copies_over());
    }
    assert!(!old_copies_wait(&session));
    assert_eq!(restores(dir.path(), &shut, b"new pw").unwrap(), [id]);
}

/// A new file that could not be made durable (its folder's sync failed), or
/// could not take the old one's place: the old one is there byte for byte,
/// with nothing beside it, and the next run makes it over.
#[test]
fn a_copy_whose_replacement_is_not_durable_stays_as_it_was() {
    use dw_appdb::fault::{Stage, arm};
    for (point, stage) in [
        ("backup.publish", Stage::After),
        ("backup.replace", Stage::Before),
    ] {
        let dir = dw_testutil::private_tempdir();
        let (engine, session, id, old, bytes) = with_an_old_copy(&dir.path().join("a"));
        let names = file_names(&session.backup_directory());
        arm(&session.backup_directory(), point, stage);

        change(&engine, &session, b"new pw");
        wait_for_runs(&session, 2);
        assert!(old_copies_wait(&session), "{point}");
        assert!(std::fs::read(&old).unwrap() == bytes, "{point}");
        assert_eq!(file_names(&session.backup_directory()), names, "{point}");

        engine.block_on(session.make_old_copies_over());
        assert!(!old_copies_wait(&session), "{point}");
        assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);
    }
}

/// Killed right before or right after the new file takes the old one's
/// place: the name holds the one or the other, whole, and the next unlock
/// leaves it opening with the new passphrase.
#[test]
fn a_kill_while_a_copy_is_made_over_leaves_the_old_or_the_new_one() {
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        let (engine, session) = launch(
            root.into(),
            Arc::new(Notices::default()),
            &Arc::new(MemoryOsStore::new()),
        );
        unlock(&engine, &session);
        wait_for_runs(&session, 1);
        change(&engine, &session, b"new pw");
        wait_for_runs(&session, 2);
        return;
    }
    for (point, opens) in [
        ("backup.after_publish", VAULT_PASSPHRASE),
        ("backup.before_replace", VAULT_PASSPHRASE),
        ("backup.after_replace", b"new pw"),
    ] {
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("a");
        let (engine, session, id, old, _) = with_an_old_copy(&root);
        engine.block_on(engine.shutdown()).unwrap();
        drop((session, engine));

        stopped_at(
            point,
            "backup::backup_tests::a_kill_while_a_copy_is_made_over_leaves_the_old_or_the_new_one",
            &root,
        )
        .unwrap();

        assert_eq!(restores(dir.path(), &old, opens).unwrap(), [id], "{point}");
        let (engine, session) = launch(
            root,
            Arc::new(Notices::default()),
            &Arc::new(MemoryOsStore::new()),
        );
        engine
            .block_on(session.vault_op(|v| v.unlock(b"new pw", UnlockScope::Full)))
            .unwrap();
        wait_for_runs(&session, 1);
        assert!(!old_copies_wait(&session), "{point}");
        assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);
    }
}

/// A biometric unlock comes first, which lacks the key a copy is made over
/// with: the passphrase given later in the same session does it, though
/// automatic backups are off and no wallet waited for that key.
#[test]
fn copies_left_by_a_biometric_unlock_follow_at_the_passphrase() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, old, bytes) = with_an_old_copy(&dir.path().join("a"));
    // The copy could not be made over at the change.
    dw_appdb::fault::arm(
        &session.backup_directory(),
        "backup.replace",
        dw_appdb::fault::Stage::Before,
    );
    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);
    let key = enroll_biometric(&session, b"new pw");
    engine.block_on(session.lock_vault()).unwrap();
    // As after a new start.
    session.backups.started.store(false, Ordering::SeqCst);

    unlock_with_biometric(&engine, &session, &key);
    wait_for_runs(&session, 3);
    assert!(old_copies_wait(&session));
    assert!(std::fs::read(&old).unwrap() == bytes);

    engine
        .block_on(session.vault_op(|v| v.unlock(b"new pw", UnlockScope::Full)))
        .unwrap();
    wait_for_runs(&session, 4);
    assert!(!old_copies_wait(&session));
    assert_eq!(restores(dir.path(), &old, b"new pw").unwrap(), [id]);
}

/// A removed wallet's notes and labels are in none of the app database's
/// files once the removal returned.
#[test]
fn a_removed_wallets_rows_leave_the_app_database() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let (id, other) = (
        import(&engine, &session, PHRASE),
        import(&engine, &session, OTHER_PHRASE),
    );
    wait_for_listed(&engine, &session, 2);
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    for n in 0..200 {
        let txid = format!("{n:064x}");
        appdb
            .set_tx_message(&id.to_string(), &txid, Some("zeppelin rental"), 1)
            .unwrap();
        appdb
            .set_tx_message(&other.to_string(), &txid, Some("kept as it was"), 1)
            .unwrap();
    }
    let holds = |text: &str| {
        ["app.sqlite", "app.sqlite-wal"].iter().any(|name| {
            let bytes = std::fs::read(session.data_dir().join(name)).unwrap_or_default();
            bytes.windows(text.len()).any(|w| w == text.as_bytes())
        })
    };
    assert!(holds("zeppelin rental"));
    let wipe = wipe_grant(&session, id);
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert!(!holds("zeppelin rental"));
    assert!(!holds(&id.to_string()) || app_db_names(&session, id));
    assert!(holds("kept as it was"));
}

/// Whether the app database still names `id` on purpose: the record that it
/// was removed, and settings of the computer's own about it.
fn app_db_names(session: &NetworkSession, id: WalletId) -> bool {
    let id = id.to_string();
    let db = app_db(session);
    let count = |sql: &str| db.query_row(sql, [&id], |r| r.get::<_, i64>(0)).unwrap();
    count("SELECT count(*) FROM removed_wallets WHERE wallet_id = ?1") > 0
        || count("SELECT count(*) FROM settings_kv WHERE instr(scope || value, ?1) > 0") > 0
}

/// A wallet removed while its automatic backup waits gets nothing written,
/// recorded or announced after the removal returned.
#[test]
fn a_wallet_removed_during_its_automatic_backup_gets_nothing_after_the_removal() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(b.path).unwrap();
    }
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    let s = Arc::clone(&session);
    let backup = session.rt.spawn(async move {
        s.automatic_backup(id, false).await;
    });
    assert!(pause.wait_reached(Duration::from_secs(60)));
    let wipe = wipe_grant(&session, id);
    let (s, n, backups) = (
        Arc::clone(&session),
        notices.clone(),
        session.backup_directory(),
    );
    let removal = session.rt.spawn(async move {
        s.remove_wallet(id, wipe).await.unwrap();
        let files = list_automatic(&backups, "regtest", None).unwrap().len();
        (files, n.written(), n.backup_failed())
    });
    wait_finished_or_held(&session, &removal);

    pause.release.notify_one();
    engine.block_on(backup).unwrap();
    let (files, written, failed) = engine.block_on(removal).unwrap();

    assert_eq!(
        list_automatic(&session.backup_directory(), "regtest", None)
            .unwrap()
            .len(),
        files
    );
    assert_eq!(notices.written(), written);
    assert_eq!((failed, notices.backup_failed()), (0, 0));
    assert_eq!(failures(&engine, &session), []);
}

/// An automatic backup of a wallet whose keys a restore attached and then
/// rolled back writes nothing: it waits for the restore to end.
#[test]
fn a_restore_rolled_back_during_an_automatic_backup_leaves_none() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let a = import(&engine, &session, PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    wait_for_listed(&engine, &session, 2);
    for f in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(f.path).unwrap();
    }
    let file = dir.path().join("two.dwbackup");
    write_two_wallet_backup(&session, a, b, &file);
    assert!(session.vault().delete_wallet_secret(&a.0).unwrap());
    let pause = Arc::new(TestPause::default());
    *session.backups.pause_restore.lock().unwrap() = Some(pause.clone());
    let s = Arc::clone(&session);
    let restore = session.rt.spawn(async move {
        s.restore_backup(file, Some(Zeroizing::new(b"bk".to_vec())))
            .await
    });
    assert!(pause.wait_reached(Duration::from_secs(60)));
    assert!(session.vault().has_wallet_secret(&a.0), "attached");
    let s = Arc::clone(&session);
    let backup = session.rt.spawn(async move {
        s.automatic_backup(a, false).await;
    });
    wait_finished_or_held(&session, &backup);

    pause.release.notify_one();
    let restored = engine.block_on(restore).unwrap();
    engine.block_on(backup).unwrap();

    assert!(
        matches!(restored, Err(EngineError::Backup(BackupFailure::AlreadyExists(id))) if id == b),
        "{restored:?}"
    );
    assert!(!session.vault().has_wallet_secret(&a.0), "rolled back");
    assert_eq!(
        engine.block_on(session.automatic_backups(None)).unwrap(),
        []
    );
    assert_eq!(notices.backup_failed(), 0);
    assert_eq!(failures(&engine, &session), []);
}

/// A lock while the first unlock's backups run ends them; the next unlock
/// starts them over and backs every wallet up.
#[test]
fn a_lock_during_the_first_unlocks_backups_lets_the_next_unlock_finish_them() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, _) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    unlock(&engine, &session);
    assert!(pause.wait_reached(Duration::from_secs(60)));

    session.lock_vault_sync().unwrap();
    pause.release.notify_one();
    wait_until("the first run ends", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 1
    });
    assert_eq!(notices.written(), 0);
    unlock(&engine, &session);

    notices.wait_for_written(2);
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 2);
    assert_eq!(notices.backup_failed(), 0);
}

/// A vault that gets a secret only the device keeps, as a phone's PIN sets
/// one, while its automatic backup is on the way: no file is sealed under that
/// secret, and the ones its passphrase opens stay.
#[test]
fn a_switch_to_a_device_secret_during_an_automatic_backup_writes_no_file() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, ids) = relaunched_locked(dir.path(), &[PHRASE], 1, notices.clone());
    let files = || {
        let mut names = file_names(&session.backup_directory());
        names.retain(|n| n.ends_with(EXTENSION));
        names
    };
    let before = files();
    assert_eq!(before.len(), 1, "{before:?}");
    let slot = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let written = Arc::clone(&slot);
    // How many backups had been sealed at each time the slot was asked for.
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (times, of) = (Arc::clone(&asked), Arc::downgrade(&session));
    session.set_device_bound(Arc::new(move |_| {
        if let Some(session) = of.upgrade() {
            let sealed = session.backups.sealed.load(Ordering::SeqCst);
            times.lock().unwrap().push(sealed);
        }
        written.load(Ordering::SeqCst)
    }));
    record_failure_at(&session, ids[0], "1");
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    unlock(&engine, &session);
    assert!(pause.wait_reached(Duration::from_secs(60)));

    // The phone writes its slot, then the vault's key changes.
    slot.store(true, Ordering::SeqCst);
    engine
        .block_on(session.change_to_device_secret(
            Zeroizing::new(VAULT_PASSPHRASE.to_vec()),
            Zeroizing::new(b"a secret of the device".to_vec()),
        ))
        .unwrap();
    pause.release.notify_one();
    wait_until("both runs end", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 2
    });

    assert_eq!(files(), before);
    // Before the seal, after it, and once for the change's own run; each run
    // asks again before it looks at older copies.
    assert_eq!(*asked.lock().unwrap(), [0, 1, 1, 1, 1]);
    assert_eq!(notices.backup_failed(), 0);
    assert_eq!(failures(&engine, &session), []);
}

/// An unlock that comes while a run that found the vault locked is ending
/// still gets every wallet backed up.
#[test]
fn an_unlock_while_a_locked_run_ends_backs_every_wallet_up() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, _) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    let ending = Arc::new(TestPause::default());
    *session.backups.pause_locked.lock().unwrap() = Some(ending.clone());
    unlock(&engine, &session);
    assert!(pause.wait_reached(Duration::from_secs(60)));
    session.lock_vault_sync().unwrap();
    pause.release.notify_one();
    assert!(ending.wait_reached(Duration::from_secs(60)));

    unlock(&engine, &session);
    ending.release.notify_one();

    notices.wait_for_written(2);
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 2);
    assert_eq!(notices.backup_failed(), 0);
}

/// The key of a biometric enrolled on the vault, unlocked with its
/// passphrase; the vault is locked again, with nothing backed up yet since.
fn enrolled_biometric(engine: &Engine, session: &Arc<NetworkSession>) -> Zeroizing<Vec<u8>> {
    let vault = session.vault();
    vault.unlock(VAULT_PASSPHRASE, UnlockScope::Full).unwrap();
    let key = enroll_biometric(session, VAULT_PASSPHRASE);
    engine.block_on(session.lock_vault()).unwrap();
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 0);
    key
}

fn enroll_biometric(session: &NetworkSession, passphrase: &[u8]) -> Zeroizing<Vec<u8>> {
    let grant = (session.vault())
        .authorize(
            GrantPurpose::ChangeCredential,
            None,
            Credential::Passphrase(passphrase),
        )
        .unwrap();
    session.vault().enroll_quick_unlock(&grant.id).unwrap()
}

fn unlock_with_biometric(engine: &Engine, session: &Arc<NetworkSession>, key: &[u8]) {
    let key = key.to_vec();
    engine
        .block_on(session.vault_op(move |v| v.unlock_quick(&key, UnlockScope::Full)))
        .unwrap();
}

/// A phone's biometric unlock opens the vault without the key a backup is
/// sealed with: the run it starts ends, once, without a backup or a failure.
/// The next unlock with the passphrase backs every wallet up.
#[test]
fn a_biometric_unlock_runs_the_backups_once_and_the_passphrase_makes_them() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, _) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    let key = enrolled_biometric(&engine, &session);
    let runs = || session.backups.runs.load(Ordering::SeqCst);

    unlock_with_biometric(&engine, &session, &key);
    wait_until("the run to end", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 1
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(runs(), 1);
    assert_eq!((notices.written(), notices.backup_failed()), (0, 0));
    assert_eq!(failures(&engine, &session), []);

    engine.block_on(session.lock_vault()).unwrap();
    unlock(&engine, &session);
    notices.wait_for_written(2);
    assert_eq!(runs(), 2);
    assert_eq!(notices.backup_failed(), 0);
}

/// The passphrase brings the key to a vault that a biometric opened and that
/// was not locked since (the console's `walletpassphrase`): every wallet is
/// backed up then, and once.
#[test]
fn the_passphrase_backs_up_a_vault_a_biometric_opened_without_a_lock_between() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, _) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    let key = enrolled_biometric(&engine, &session);
    unlock_with_biometric(&engine, &session, &key);
    wait_until("the run without the key to end", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 1
    });

    unlock(&engine, &session);
    notices.wait_for_written(2);
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 2);

    unlock(&engine, &session);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 2);
    assert_eq!((notices.written(), notices.backup_failed()), (2, 0));
}

/// Locked and unlocked again with the biometric while a run is under way:
/// it is started over once, and ends there.
#[test]
fn a_biometric_unlock_while_a_locked_run_ends_starts_it_over_once() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, _) =
        relaunched_locked(dir.path(), &[PHRASE, OTHER_PHRASE], 10, notices.clone());
    let key = enrolled_biometric(&engine, &session);
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    unlock(&engine, &session);
    assert!(pause.wait_reached(Duration::from_secs(60)));
    session.lock_vault_sync().unwrap();
    unlock_with_biometric(&engine, &session, &key);
    pause.release.notify_one();

    wait_until("both runs to end", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 2
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 2);
    assert_eq!((notices.written(), notices.backup_failed()), (0, 0));
    assert_eq!(failures(&engine, &session), []);
}

/// Touch ID and Windows Hello bring the backup key: the first unlock with
/// one backs every wallet up, once.
#[test]
fn a_desktops_device_unlock_backs_every_wallet_up_once() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let os_store = Arc::new(MemoryOsStore::new());
    let start = || launch_with_device(dir.path().to_path_buf(), notices.clone(), &os_store);
    let (engine, session) = start();
    engine
        .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
        .unwrap();
    import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    engine
        .block_on(session.vault_op(|v| crate::device_auth::enroll(v, VAULT_PASSPHRASE)))
        .unwrap();
    for b in engine.block_on(session.automatic_backups(None)).unwrap() {
        std::fs::remove_file(b.path).unwrap();
    }
    engine.block_on(engine.shutdown()).unwrap();
    drop((session, engine));

    let (engine, session) = start();
    engine
        .block_on(session.vault_op(Vault::unlock_device))
        .unwrap();
    wait_for_listed(&engine, &session, 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session.backups.runs.load(Ordering::SeqCst), 1);
    assert_eq!(notices.backup_failed(), 0);
}

// Issue 357: a backup appears under its name only once complete, and a file
// that is not a complete backup is never listed, counted or taken for one.

/// The bytes of a complete automatic backup of a new wallet, its id and the
/// session, its automatic backups deleted.
fn automatic_bytes(dir: &Path, phrase: &[u8]) -> (Engine, Arc<NetworkSession>, WalletId, Vec<u8>) {
    let (engine, session) = open(dir.join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, phrase);
    wait_for_listed(&engine, &session, 1);
    let listed = list_automatic(&session.backup_directory(), "regtest", None).unwrap();
    let bytes = std::fs::read(&listed[0].path).unwrap();
    for b in listed {
        std::fs::remove_file(b.path).unwrap();
    }
    (engine, session, id, bytes)
}

/// The length of the magic and header lines of `bytes`.
fn header_end(bytes: &[u8]) -> usize {
    let first = bytes.iter().position(|b| *b == b'\n').unwrap();
    first + 1 + bytes[first + 1..].iter().position(|b| *b == b'\n').unwrap() + 1
}

fn at_minute(id: WalletId, minute: u32) -> String {
    format!("{id}.2020-01-01-00-{minute:02}.{EXTENSION}")
}

fn private_dir(path: &Path) -> PathBuf {
    std::fs::create_dir(path).unwrap();
    #[cfg(unix)]
    set_mode(path, 0o700);
    path.to_path_buf()
}

/// Cut at 0, in the magic line, in the header, just after the header line,
/// mid-body and just before the body's last `}`, a backup is not listed;
/// without just its final newline it is.
#[test]
fn only_a_complete_file_is_listed_as_an_automatic_backup() {
    let dir = dw_testutil::private_tempdir();
    let (_engine, _session, id, bytes) = automatic_bytes(dir.path(), PHRASE);
    let end = header_end(&bytes);
    let cuts = [
        ("empty", 0),
        ("in the magic line", 4),
        ("in the header", 20),
        ("after the header", end),
        ("mid-body", (end + bytes.len()) / 2),
        ("before the last brace", bytes.len() - 2),
    ];
    for (i, (what, cut)) in cuts.into_iter().enumerate() {
        let folder = private_dir(&dir.path().join(format!("cut{i}")));
        std::fs::write(folder.join(at_minute(id, 0)), &bytes[..cut]).unwrap();
        assert!(
            list_automatic(&folder, "regtest", None).unwrap().is_empty(),
            "{what}"
        );
    }
    let folder = private_dir(&dir.path().join("no-newline"));
    std::fs::write(folder.join(at_minute(id, 0)), &bytes[..bytes.len() - 1]).unwrap();
    assert_eq!(list_automatic(&folder, "regtest", None).unwrap().len(), 1);
}

/// Swaps the header line of `bytes` for `edit` of it; the body is left as
/// it is (completeness is checked without the passphrase).
fn with_header(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let first = bytes.iter().position(|b| *b == b'\n').unwrap() + 1;
    let end = header_end(bytes);
    let mut header: serde_json::Value = serde_json::from_slice(&bytes[first..end - 1]).unwrap();
    edit(&mut header);
    let mut out = bytes[..first].to_vec();
    out.extend(serde_json::to_vec(&header).unwrap());
    out.push(b'\n');
    out.extend_from_slice(&bytes[end..]);
    out
}

/// A version 2 automatic backup is listed and rotated. A file whose body
/// is whole JSON is not a backup when it holds a bundle more than its
/// header names, a bundle of another wallet or of a version this build
/// does not read, or anything after the body; nor is a complete backup
/// under another wallet's name, or of another network. Both v0.3.0 release
/// backups are.
#[test]
fn an_automatic_backup_must_be_of_the_wallet_and_network_it_is_listed_for() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let a = import(&engine, &session, PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    wait_for_listed(&engine, &session, 2);
    let backups = session.backup_directory();
    let mut of_b = Vec::new();
    for f in list_automatic(&backups, "regtest", None).unwrap() {
        if f.wallet_id == b {
            of_b = std::fs::read(&f.path).unwrap();
        }
        std::fs::remove_file(f.path).unwrap();
    }
    store_damaged_row(&session, a);
    let s = Arc::clone(&session);
    engine
        .block_on(
            session
                .rt
                .spawn(async move { s.automatic_backup(a, false).await }),
        )
        .unwrap();
    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    let bytes = std::fs::read(&listed[0].path).unwrap();
    assert!(bytes.starts_with(b"DWBACKUP 2\n"));
    prune(&backups, "regtest", None, 0, None).unwrap();
    assert!(!listed[0].path.exists(), "a version 2 backup is rotated");

    let folder = private_dir(&dir.path().join("files"));
    let listed_as = |id: WalletId, file: &[u8], network: &str| {
        let path = folder.join(at_minute(id, 0));
        std::fs::write(&path, file).unwrap();
        let n = list_automatic(&folder, network, None).unwrap().len();
        std::fs::remove_file(path).unwrap();
        n
    };
    assert_eq!(listed_as(a, &bytes, "regtest"), 1);

    let end = header_end(&bytes);
    let mut body: serde_json::Value = serde_json::from_slice(&bytes[end..]).unwrap();
    let of_b_body: serde_json::Value = serde_json::from_slice(&of_b[header_end(&of_b)..]).unwrap();
    body["bundles"]
        .as_array_mut()
        .unwrap()
        .push(of_b_body["bundles"][0].clone());
    let mut one_more = bytes[..end].to_vec();
    one_more.extend(serde_json::to_vec(&body).unwrap());
    one_more.push(b'\n');
    assert_eq!(listed_as(a, &one_more, "regtest"), 0, "a bundle more");

    let mut trailing = bytes.clone();
    trailing.extend(b"{}\n");
    assert_eq!(
        listed_as(a, &trailing, "regtest"),
        0,
        "something after the body"
    );
    let mut v3: serde_json::Value = serde_json::from_slice(&bytes[end..]).unwrap();
    v3["bundles"][0]["version"] = 3.into();
    let mut version_3 = bytes[..end].to_vec();
    version_3.extend(serde_json::to_vec(&v3).unwrap());
    version_3.push(b'\n');
    assert_eq!(
        listed_as(a, &version_3, "regtest"),
        0,
        "a bundle version this build does not read"
    );

    let names_b = with_header(&bytes, |h| {
        h["wallet_ids"] = serde_json::json!([b.to_string()])
    });
    assert_eq!(
        listed_as(b, &names_b, "regtest"),
        0,
        "a bundle of another wallet"
    );
    assert_eq!(listed_as(b, &bytes, "regtest"), 0, "another wallet's name");
    let testnet = with_header(&bytes, |h| h["network"] = "testnet".into());
    assert_eq!(listed_as(a, &testnet, "regtest"), 0, "another network");
    assert_eq!(
        listed_as(a, &bytes, "testnet"),
        0,
        "listed for another network"
    );

    let release = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../testdata/upgrade/v0.3.0/data/regtest/backups");
    assert_eq!(list_automatic(&release, "regtest", None).unwrap().len(), 2);
}

/// "Backups to keep" 2 with three cut-off backups newer than the one
/// complete backup keeps the complete one, and deletes none of the others.
#[test]
fn pruning_keeps_the_newest_complete_backup_whatever_incomplete_files_there_are() {
    let dir = dw_testutil::private_tempdir();
    let (_engine, session, id, bytes) = automatic_bytes(dir.path(), PHRASE);
    let backups = session.backup_directory();
    let cut = &bytes[..(header_end(&bytes) + bytes.len()) / 2];
    std::fs::write(backups.join(at_minute(id, 0)), &bytes).unwrap();
    for minute in 1..=3 {
        std::fs::write(backups.join(at_minute(id, minute)), cut).unwrap();
    }

    prune(&backups, "regtest", None, 2, None).unwrap();

    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, backups.join(at_minute(id, 0)));
    for minute in 1..=3 {
        assert_eq!(
            std::fs::read(backups.join(at_minute(id, minute))).unwrap(),
            cut
        );
    }
}

/// "Keep" counts and deletes automatic backups only; the list shows both
/// kinds, says which is which, and leaves out what is not whole, not the
/// app's own file or not named as it was made.
#[test]
fn keep_never_touches_the_backups_the_user_made() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = automatic_bytes(dir.path(), PHRASE);
    let backups = session.backup_directory();
    for minute in 0..=3 {
        std::fs::write(backups.join(at_minute(id, minute)), &bytes).unwrap();
    }
    let made: Vec<_> = (0..3)
        .map(|n| backups.join(format!("Main-{n}.dwbackup")))
        .collect();
    for path in &made {
        let passphrase = Some(Zeroizing::new(b"mine".to_vec()));
        engine
            .block_on(session.backup_wallet(id, path.clone(), passphrase))
            .unwrap();
    }
    std::fs::write(backups.join("cut.dwbackup"), &bytes[..bytes.len() / 2]).unwrap();
    std::fs::write(backups.join("renamed.dwbackup"), &bytes).unwrap();
    std::fs::write(backups.join(".half.dwbackup"), &bytes).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&made[0], backups.join("link.dwbackup")).unwrap();

    let of = |automatic: bool| {
        let listed = engine.block_on(session.backups()).unwrap();
        let mut paths: Vec<_> = listed
            .into_iter()
            .inspect(|b| assert_eq!(b.wallet_id, id))
            .filter(|b| b.automatic == automatic)
            .map(|b| b.path)
            .collect();
        paths.sort();
        paths
    };
    assert!(of(true).len() >= 4);
    assert_eq!(of(false), made);

    prune(&backups, "regtest", None, 1, None).unwrap();
    assert_eq!(of(true).len(), 1);
    assert_eq!(of(false), made);
    prune(&backups, "regtest", Some(id), 0, None).unwrap();
    assert!(of(true).is_empty());
    assert_eq!(of(false), made);
}

/// Waits until the current minute has at least 15 seconds left.
fn not_at_a_minute_end() {
    wait_until("a minute with time left", || unix_now() % 60 < 45);
}

/// A cut-off file at this minute's name is set aside as `.incomplete`
/// (kept) and that minute's backup is written; where it cannot be set
/// aside, the backup's failure is recorded and announced. Unix only: it
/// stops the setting aside by taking write permission away.
#[cfg(unix)]
#[test]
fn an_incomplete_file_at_this_minutes_name_neither_stops_its_backup_nor_hides_its_failure() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    let backups = session.backup_directory();
    let listed = list_automatic(&backups, "regtest", None).unwrap();
    let bytes = std::fs::read(&listed[0].path).unwrap();
    std::fs::remove_file(&listed[0].path).unwrap();
    let cut = &bytes[..(header_end(&bytes) + bytes.len()) / 2];
    let run = || {
        let s = Arc::clone(&session);
        engine
            .block_on(
                session
                    .rt
                    .spawn(async move { s.automatic_backup(id, false).await }),
            )
            .unwrap();
    };

    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::write(&name, cut).unwrap();
    run();

    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, name);
    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    assert_eq!(std::fs::read(&aside).unwrap(), cut);
    assert!(failures(&engine, &session).is_empty());

    not_at_a_minute_end();
    std::fs::remove_file(&listed[0].path).unwrap();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::write(&name, cut).unwrap();
    set_mode(&backups, 0o500);
    run();
    set_mode(&backups, 0o700);

    assert_eq!(failures(&engine, &session).len(), 1);
    notices.wait_for_backup_failed(1);
    assert_eq!(std::fs::read(&name).unwrap(), cut);
    assert_eq!(std::fs::read(&aside).unwrap(), cut);
}

/// [`stopped_at`] the point between a backup's sync and its publish.
fn stopped_in_child(name: &str, dir: &Path) -> Result<(), String> {
    stopped_at("backup.before_publish", name, dir)
}

/// Runs this test binary's `name` in a child with `CHILD_DIR` set to `dir`
/// and `DW_FAULT` naming `point`; `Err` with its standard error unless it was
/// stopped there.
fn stopped_at(point: &str, name: &str, dir: &Path) -> Result<(), String> {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD_DIR, dir)
        .env("DW_FAULT", point)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    match out.status.success() {
        false if stderr.contains(&format!("DW_FAULT={point}: aborting")) => Ok(()),
        _ => Err(stderr),
    }
}

const CHILD_DIR: &str = "DW_BACKUP_CHILD_DIR";

fn file_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// A user backup stopped between its sync and its publish leaves nothing
/// at the path the user chose, only a hidden temporary file beside it.
#[test]
fn a_user_backup_stopped_before_its_publish_leaves_nothing_at_its_path() {
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        let root = PathBuf::from(root);
        let (engine, session) = open(root.join("data"), Arc::new(Notices::default()));
        engine.block_on(session.set_backup_policy(0)).unwrap();
        let id = import(&engine, &session, PHRASE);
        backup(&engine, &session, id, &root.join("chosen/w.dwbackup"));
        return;
    }
    let dir = dw_testutil::private_tempdir();
    let chosen = private_dir(&dir.path().join("chosen"));

    let stopped = stopped_in_child(
        "backup::backup_tests::a_user_backup_stopped_before_its_publish_leaves_nothing_at_its_path",
        dir.path(),
    );

    let names = file_names(&chosen);
    assert!(!names.contains(&"w.dwbackup".to_owned()), "{names:?}");
    stopped.unwrap();
    assert_eq!(names.len(), 1);
    assert!(
        names[0].starts_with(".dash-wallet-backup.tmp-"),
        "{names:?}"
    );
}

/// An automatic backup stopped between its sync and its publish leaves no
/// backup and its failure recorded: the next start shows it while the
/// vault is locked, and the backup its unlock writes clears it.
#[test]
fn an_automatic_backup_stopped_before_its_publish_shows_its_failure_until_the_next_one() {
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        let root = PathBuf::from(root);
        let (engine, session) = launch(
            root,
            Arc::new(Notices::default()),
            &Arc::new(MemoryOsStore::new()),
        );
        engine
            .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
            .unwrap();
        import(&engine, &session, PHRASE);
        wait_for_listed(&engine, &session, 1);
        return;
    }
    let dir = dw_testutil::private_tempdir();

    let stopped = stopped_in_child(
        "backup::backup_tests::an_automatic_backup_stopped_before_its_publish_shows_its_failure_until_the_next_one",
        dir.path(),
    );

    let backups = dir.path().join("regtest").join(BACKUP_DIR);
    let names = file_names(&backups);
    assert!(
        !names.iter().any(|n| n.ends_with(&format!(".{EXTENSION}"))),
        "{names:?}"
    );
    stopped.unwrap();
    let notices = Arc::new(Notices::default());
    let (engine, session) = launch(
        dir.path().to_path_buf(),
        notices.clone(),
        &Arc::new(MemoryOsStore::new()),
    );
    assert_eq!(session.vault().lock_state(), LockState::Locked);
    let failed = failures(&engine, &session);
    assert_eq!(failed.len(), 1);

    unlock(&engine, &session);
    notices.wait_for_written(1);

    assert!(failures(&engine, &session).is_empty());
    assert_eq!(
        engine
            .block_on(session.automatic_backups(Some(failed[0].0)))
            .unwrap()
            .len(),
        1
    );
}

/// While an automatic backup is being written its failure is already
/// recorded (a stop would leave it) but not listed.
#[test]
fn a_backup_being_written_shows_no_failure() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, _) = automatic_bytes(dir.path(), PHRASE);
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    let s = Arc::clone(&session);
    let backup = session
        .rt
        .spawn(async move { s.automatic_backup(id, false).await });
    assert!(pause.wait_reached(Duration::from_secs(60)));
    let recorded = || {
        session
            .live()
            .unwrap()
            .appdb
            .setting(&dw_appdb::local_scope(&id.to_string()), AUTO_FAILED_SETTING)
            .unwrap()
    };

    assert!(recorded().is_some());
    assert!(failures(&engine, &session).is_empty());

    pause.release.notify_one();
    engine.block_on(backup).unwrap();
    assert_eq!(recorded(), None);
    assert!(failures(&engine, &session).is_empty());
    assert_eq!(
        list_automatic(&session.backup_directory(), "regtest", None)
            .unwrap()
            .len(),
        1
    );
}

/// Sets `path`'s modification time to `ago` before now.
fn written_ago(path: &Path, ago: Duration) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - ago)
        .unwrap();
}

/// In the automatic backups folder, a temporary file over an hour old goes
/// once a complete backup of its wallet is newer than it; every other
/// temporary file is kept.
#[test]
fn a_stale_temporary_file_goes_only_once_a_newer_backup_of_its_wallet_is_there() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, a, bytes) = automatic_bytes(dir.path(), PHRASE);
    let b = import(&engine, &session, OTHER_PHRASE);
    wait_for_listed(&engine, &session, 1);
    let backups = session.backup_directory();
    for f in list_automatic(&backups, "regtest", None).unwrap() {
        std::fs::remove_file(f.path).unwrap();
    }
    let hour = Duration::from_secs(60 * 60);
    let end = header_end(&bytes);
    let mut header: serde_json::Value = serde_json::from_slice(
        &bytes[bytes.iter().position(|b| *b == b'\n').unwrap() + 1..end - 1],
    )
    .unwrap();
    header["created_at"] = (unix_now() - 3 * hour.as_secs()).into();
    let mut three_hours_old = bytes[..bytes.iter().position(|b| *b == b'\n').unwrap() + 1].to_vec();
    three_hours_old.extend(serde_json::to_vec(&header).unwrap());
    three_hours_old.push(b'\n');
    three_hours_old.extend_from_slice(&bytes[end..]);
    std::fs::write(backups.join(at_minute(a, 0)), three_hours_old).unwrap();
    assert_eq!(list_automatic(&backups, "regtest", None).unwrap().len(), 1);
    let temp = |id: WalletId, minute: u32, ago: Duration| {
        let path = backups.join(format!(".{id}.tmp-1-{minute:016x}"));
        std::fs::write(&path, &bytes).unwrap();
        written_ago(&path, ago);
        path
    };
    let older = temp(a, 1, 4 * hour);
    let newer = temp(a, 2, 2 * hour);
    let recent = temp(a, 3, hour / 2);
    let no_backup = temp(b, 4, 4 * hour);

    prune(&backups, "regtest", None, 10, None).unwrap();

    assert!(!older.exists());
    assert!(newer.exists() && recent.exists() && no_backup.exists());
}

/// Restoring a cut-off backup fails `backup.corrupt` before anything is
/// imported.
#[test]
fn restoring_a_cut_off_backup_fails_corrupt_and_imports_nothing() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    let file = dir.path().join("w.dwbackup");
    backup(&engine, &session, id, &file);
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, &bytes[..(header_end(&bytes) + bytes.len()) / 2]).unwrap();

    let (engine_b, session_b) = open(dir.path().join("b"), Arc::new(Notices::default()));
    let restored =
        engine_b.block_on(session_b.restore_backup(file, Some(Zeroizing::new(b"bk".to_vec()))));

    assert!(
        matches!(
            restored,
            Err(EngineError::Backup(BackupFailure::Corrupt(_)))
        ),
        "{restored:?}"
    );
    assert!(
        session_b
            .manager()
            .unwrap()
            .list_wallet_ids_blocking()
            .is_empty()
    );
    assert!(
        engine_b
            .block_on(session_b.automatic_backups(None))
            .unwrap()
            .is_empty()
    );
}

/// The session, one wallet, the bytes of its complete automatic backup,
/// and its backups folder emptied.
fn emptied(dir: &Path, notices: Arc<Notices>) -> (Engine, Arc<NetworkSession>, WalletId, Vec<u8>) {
    let (engine, session) = open(dir.join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    // The backup is listed before its event is sent.
    notices.wait_for_written(1);
    let listed = list_automatic(&session.backup_directory(), "regtest", None).unwrap();
    let bytes = std::fs::read(&listed[0].path).unwrap();
    std::fs::remove_file(&listed[0].path).unwrap();
    (engine, session, id, bytes)
}

fn run_automatic(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) -> AutomaticRun {
    let s = Arc::clone(session);
    engine
        .block_on(
            session
                .rt
                .spawn(async move { s.automatic_backup(id, false).await }),
        )
        .unwrap()
}

/// A file at this minute's name that cannot be read fails the backup: it
/// is neither set aside nor taken for a backup. Unix only: it takes read
/// permission away.
#[cfg(unix)]
#[test]
fn an_unreadable_file_at_this_minutes_name_fails_the_backup() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::write(&name, &bytes).unwrap();
    set_mode(&name, 0o000);

    let readable = std::fs::File::open(&name).is_ok();
    run_automatic(&engine, &session, id);
    set_mode(&name, 0o600);

    if readable {
        assert!(failures(&engine, &session).is_empty());
    } else {
        assert_eq!(failures(&engine, &session).len(), 1);
        notices.wait_for_backup_failed(1);
    }
    assert_eq!(std::fs::read(&name).unwrap(), bytes);
    let own = name.file_name().unwrap().to_string_lossy().into_owned();
    let ours: Vec<_> = file_names(&backups)
        .into_iter()
        .filter(|n| n.contains(&own))
        .collect();
    assert_eq!(ours, [own]);
}

/// A failure is settled only by a backup written after it, though one that
/// opens is at this minute's name already, older or newer than the failure or
/// than a record that does not read as a time: what failed may have had
/// something that one has not.
#[test]
fn a_recorded_failure_is_settled_by_a_new_backup_alone() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    not_at_a_minute_end();
    let backups = session.backup_directory();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::write(&name, &bytes).unwrap();
    let count = || list_automatic(&backups, "regtest", None).unwrap().len();
    run_automatic(&engine, &session, id);
    assert_eq!(count(), 1);
    let now = unix_now().to_string();
    for (n, failed_at) in ["1000", now.as_str(), "not a time"].into_iter().enumerate() {
        record_failure_at(&session, id, failed_at);
        run_automatic(&engine, &session, id);
        assert_eq!(recorded(&session, id), None, "{failed_at}");
        assert_eq!(count(), n + 2, "{failed_at}");
    }
    run_automatic(&engine, &session, id);
    assert_eq!(count(), 4);
    assert_eq!(std::fs::read(&name).unwrap(), bytes);
}

/// A backup that finds the vault locked while it is built puts back the
/// failure recorded before it.
#[test]
fn a_backup_the_vault_lock_ends_puts_back_an_earlier_failure() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, ids) = relaunched_locked(dir.path(), &[PHRASE], 10, notices.clone());
    record_failure_at(&session, ids[0], "1000");
    let pause = Arc::new(TestPause::default());
    *session.backups.pause.lock().unwrap() = Some(pause.clone());
    unlock(&engine, &session);
    assert!(pause.wait_reached(Duration::from_secs(60)));

    session.lock_vault_sync().unwrap();
    pause.release.notify_one();
    wait_until("the run ends", || {
        session.backups.runs_done.load(Ordering::SeqCst) == 1
    });

    assert_eq!(failures(&engine, &session), [(ids[0], 1000)]);
    assert_eq!(notices.backup_failed(), 0);
}

/// An incomplete file at this minute's name that cannot be set aside (every
/// `.incomplete` name is taken) fails the backup, and every file is kept.
#[test]
fn an_incomplete_file_that_cannot_be_set_aside_fails_the_backup() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    let cut = &bytes[..(header_end(&bytes) + bytes.len()) / 2];
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::write(&name, cut).unwrap();
    for n in 1..=100 {
        let mut aside = name.clone().into_os_string();
        aside.push(if n == 1 {
            ".incomplete".to_owned()
        } else {
            format!(".incomplete-{n}")
        });
        std::fs::write(aside, b"aside").unwrap();
    }

    run_automatic(&engine, &session, id);

    assert_eq!(failures(&engine, &session).len(), 1);
    notices.wait_for_backup_failed(1);
    assert_eq!(std::fs::read(&name).unwrap(), cut);
    let own = name.file_name().unwrap().to_string_lossy().into_owned();
    let ours = file_names(&backups)
        .into_iter()
        .filter(|n| n.contains(&own))
        .count();
    assert_eq!(ours, 101);
}

/// A backup whose header time is later than now (written while the clock
/// was ahead) does not push out the backups written after it: with
/// "Backups to keep" 1 the new backup is kept and the future-dated one
/// goes.
#[test]
fn a_backup_dated_in_the_future_does_not_push_out_new_ones() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    engine.block_on(session.set_backup_policy(1)).unwrap();
    let backups = session.backup_directory();
    let future = backups.join(at_minute(id, 0));
    std::fs::write(
        &future,
        with_header(&bytes, |h| h["created_at"] = (unix_now() + 86_400).into()),
    )
    .unwrap();
    assert_eq!(list_automatic(&backups, "regtest", None).unwrap().len(), 1);

    run_automatic(&engine, &session, id);

    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_ne!(listed[0].path, future);
    assert!(!future.exists());
}

/// Runs `fut` on the session's runtime. If it takes over a minute, opens
/// each of `fifos` for writing, which ends an open blocked on it, and fails.
#[cfg(unix)]
fn unless_stuck_on<T: Send + 'static>(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    fifos: &[&Path],
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    use std::os::unix::fs::OpenOptionsExt;
    let task = session.rt.spawn(fut);
    match engine.block_on(async { tokio::time::timeout(Duration::from_secs(60), task).await }) {
        Ok(out) => out.unwrap(),
        Err(_) => {
            for fifo in fifos {
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(fifo);
            }
            panic!("blocked on a FIFO");
        }
    }
}

#[cfg(unix)]
fn mkfifo(path: &Path) {
    let status = std::process::Command::new("mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

/// A FIFO under an automatic backup's name is never opened: listing skips
/// it, and one at this minute's name is set aside and that minute's backup
/// written.
#[cfg(unix)]
#[test]
fn a_fifo_at_a_backups_name_neither_hangs_nor_stops_a_backup() {
    use std::os::unix::fs::FileTypeExt;
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, _) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    let old = backups.join(at_minute(id, 0));
    mkfifo(&old);
    let s = Arc::clone(&session);
    let listed = unless_stuck_on(&engine, &session, &[&old], async move {
        s.automatic_backups(None).await
    });
    assert!(listed.unwrap().is_empty());

    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    mkfifo(&name);
    let s = Arc::clone(&session);
    unless_stuck_on(&engine, &session, &[&old, &name], async move {
        s.automatic_backup(id, false).await
    });

    assert!(failures(&engine, &session).is_empty());
    assert_eq!(notices.backup_failed(), 0);
    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, name);
    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    assert!(std::fs::metadata(aside).unwrap().file_type().is_fifo());
    assert!(std::fs::metadata(&old).unwrap().file_type().is_fifo());
}

/// With "Backups to keep" 2, a backup dated in the future ranks below an
/// older one: the new and the older backups are kept, the future-dated one
/// goes.
#[test]
fn a_backup_dated_in_the_future_ranks_below_an_older_one() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    engine.block_on(session.set_backup_policy(2)).unwrap();
    let backups = session.backup_directory();
    let older = backups.join(at_minute(id, 1));
    std::fs::write(&older, &bytes).unwrap();
    let future = backups.join(at_minute(id, 0));
    std::fs::write(
        &future,
        with_header(&bytes, |h| h["created_at"] = (unix_now() + 86_400).into()),
    )
    .unwrap();
    assert_eq!(list_automatic(&backups, "regtest", None).unwrap().len(), 2);

    run_automatic(&engine, &session, id);

    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|b| b.path == older));
    assert!(!future.exists());
}

fn recorded(session: &NetworkSession, id: WalletId) -> Option<String> {
    session
        .live()
        .unwrap()
        .appdb
        .setting(&dw_appdb::local_scope(&id.to_string()), AUTO_FAILED_SETTING)
        .unwrap()
}

/// A directory at this minute's name is set aside as `.incomplete` and
/// that minute's backup is written.
#[test]
fn a_directory_at_this_minutes_name_is_set_aside() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, _) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::fs::create_dir(&name).unwrap();

    run_automatic(&engine, &session, id);

    assert!(failures(&engine, &session).is_empty());
    assert_eq!(notices.backup_failed(), 0);
    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, name);
    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    assert!(std::fs::metadata(aside).unwrap().is_dir());
}

/// A symlink to a FIFO at this minute's name is followed and never
/// opened: it is set aside and that minute's backup is written.
#[cfg(unix)]
#[test]
fn a_symlink_to_a_fifo_at_this_minutes_name_is_set_aside() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, _) = emptied(dir.path(), Arc::new(Notices::default()));
    let backups = session.backup_directory();
    let fifo = dir.path().join("fifo");
    mkfifo(&fifo);
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::os::unix::fs::symlink(&fifo, &name).unwrap();

    let s = Arc::clone(&session);
    unless_stuck_on(&engine, &session, &[&fifo], async move {
        s.automatic_backup(id, false).await
    });

    assert!(failures(&engine, &session).is_empty());
    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, name);
    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    assert!(
        std::fs::symlink_metadata(aside)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

/// `bytes`, a complete backup, with its bundle's sealed payload taken out:
/// its metadata still matches, but restore refuses it.
fn without_payload(bytes: &[u8]) -> Vec<u8> {
    let end = header_end(bytes);
    let mut body: serde_json::Value = serde_json::from_slice(&bytes[end..]).unwrap();
    body["bundles"][0]
        .as_object_mut()
        .unwrap()
        .remove("payload")
        .unwrap();
    let mut out = bytes[..end].to_vec();
    out.extend(serde_json::to_vec(&body).unwrap());
    out.push(b'\n');
    out
}

/// A newer file missing its payload, which restore refuses, is neither
/// counted as a backup nor deleted, and with one kept the older restorable
/// backup stays.
#[test]
fn a_newer_backup_missing_its_payload_costs_no_restorable_one() {
    let dir = dw_testutil::private_tempdir();
    let (_engine, session, id, bytes) = automatic_bytes(dir.path(), PHRASE);
    let backups = session.backup_directory();
    let older = backups.join(at_minute(id, 1));
    std::fs::write(&older, &bytes).unwrap();
    let damaged = backups.join(at_minute(id, 2));
    std::fs::write(&damaged, without_payload(&bytes)).unwrap();

    let listed = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, older);
    prune(&backups, "regtest", None, 1, None).unwrap();

    assert_eq!(std::fs::read(&older).unwrap(), bytes);
    assert!(damaged.exists());
}

/// A file missing its payload at this minute's name does not stand for
/// that minute's backup or clear a failure: it is set aside and the backup
/// written.
#[test]
fn a_backup_missing_its_payload_at_this_minutes_name_is_set_aside() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    record_failure_at(&session, id, "5");
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    let damaged = without_payload(&bytes);
    std::fs::write(&name, &damaged).unwrap();

    run_automatic(&engine, &session, id);

    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    assert_eq!(std::fs::read(&aside).unwrap(), damaged);
    assert!(matches!(
        check_automatic(&name, id, "regtest").unwrap(),
        AtName::Complete(_)
    ));
    assert!(failures(&engine, &session).is_empty());
}

/// A backup published but whose folder could not be synced fails: the
/// older copy is not pruned and the failure stays recorded, until a retry in
/// the same minute has written one that is durable.
#[test]
fn a_backup_not_made_durable_keeps_the_older_copy_and_its_failure() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    engine.block_on(session.set_backup_policy(1)).unwrap();
    wait_until("no backup in flight", || {
        session.backups.in_flight().is_empty()
    });
    let backups = session.backup_directory();
    for f in list_automatic(&backups, "regtest", None).unwrap() {
        std::fs::remove_file(f.path).unwrap();
    }
    let older = backups.join(at_minute(id, 1));
    std::fs::write(&older, &bytes).unwrap();
    not_at_a_minute_end();
    let publish_after = || {
        dw_appdb::fault::arm(&backups, "backup.publish", dw_appdb::fault::Stage::After);
    };

    publish_after();
    run_automatic(&engine, &session, id);

    let name = backups.join(automatic_name(&id, unix_now()));
    assert!(name.exists());
    assert_eq!(std::fs::read(&older).unwrap(), bytes);
    assert_eq!(failures(&engine, &session).len(), 1);
    notices.wait_for_backup_failed(1);

    publish_after();
    run_automatic(&engine, &session, id);
    assert_eq!(failures(&engine, &session).len(), 1);
    assert_eq!(std::fs::read(&older).unwrap(), bytes);

    run_automatic(&engine, &session, id);
    assert!(failures(&engine, &session).is_empty());
    assert_eq!(list_automatic(&backups, "regtest", None).unwrap().len(), 1);
}

/// The failure record an automatic backup writes as it starts is durable:
/// after a power loss, a backup that had started still shows as failed.
#[test]
fn a_started_automatic_backup_is_recorded_through_a_power_loss() {
    use dw_appdb::durability_sim::{arm, power_loss};
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, _) = emptied(dir.path(), Arc::new(Notices::default()));
    let db = session.data_dir().join(dw_appdb::APP_DB_FILE);
    drop(session);
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    arm(&db, false);
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    wait_for_listed(&engine, &session, 1);
    drop(session);
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    power_loss(&db);

    let recorded: Option<String> = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
            [
                dw_appdb::local_scope(&id.to_string()).as_str(),
                AUTO_FAILED_SETTING,
            ],
            |r| r.get(0),
        )
        .ok();
    assert!(recorded.is_some());
}

/// A dangling symlink at this minute's name is there: it is set aside and
/// the backup written.
#[cfg(unix)]
#[test]
fn a_dangling_symlink_at_this_minutes_name_is_set_aside() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, _) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    not_at_a_minute_end();
    let name = backups.join(automatic_name(&id, unix_now()));
    std::os::unix::fs::symlink(dir.path().join("missing"), &name).unwrap();

    run_automatic(&engine, &session, id);

    let mut aside = name.clone().into_os_string();
    aside.push(".incomplete");
    let aside = PathBuf::from(aside);
    assert!(aside.symlink_metadata().unwrap().file_type().is_symlink());
    assert!(matches!(
        check_automatic(&name, id, "regtest").unwrap(),
        AtName::Complete(_)
    ));
    assert!(failures(&engine, &session).is_empty());
}

/// A failure record cleared without a backup written (one already at this
/// minute's name, or backups off) still sends `Backups`.
#[test]
fn clearing_a_failure_sends_backups() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    let backups = session.backup_directory();
    not_at_a_minute_end();
    std::fs::write(backups.join(automatic_name(&id, unix_now())), &bytes).unwrap();
    record_failure_at(&session, id, "5");
    let before = notices.written();
    run_automatic(&engine, &session, id);
    assert!(failures(&engine, &session).is_empty());
    assert_eq!(notices.written(), before + 1);

    engine.block_on(session.set_backup_policy(0)).unwrap();
    record_failure_at(&session, id, "6");
    let before = notices.written();
    run_automatic(&engine, &session, id);
    assert!(failures(&engine, &session).is_empty());
    assert_eq!(notices.written(), before + 1);
}

fn export_notices(notices: &Notices) -> Vec<(NoticeCode, String)> {
    let seen = notices.notices.lock().unwrap();
    seen.iter()
        .filter(|(c, _)| {
            matches!(
                c,
                NoticeCode::ExportStagingDeleted | NoticeCode::ExportStagingNotDeleted
            )
        })
        .cloned()
        .collect()
}

/// A Dash Core export stopped between its staging file's sync and its
/// publish leaves only that file, which holds keys in the clear; the next
/// start deletes it and says so.
#[test]
fn an_export_stopped_before_its_publish_is_cleaned_up_at_the_next_start() {
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        let root = PathBuf::from(root);
        let (engine, session) = launch(
            root.join("data"),
            Arc::new(Notices::default()),
            &Arc::new(MemoryOsStore::new()),
        );
        engine
            .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
            .unwrap();
        engine.block_on(session.set_backup_policy(0)).unwrap();
        let id = import(&engine, &session, PHRASE);
        let grant = session
            .vault()
            .authorize(
                dw_vault::GrantPurpose::RevealSecret,
                Some(&id.0),
                dw_vault::Credential::Passphrase(VAULT_PASSPHRASE),
            )
            .unwrap()
            .id;
        let _ = engine.block_on(session.export_for_core(
            id,
            crate::compat::CoreExportFormat::DumpWallet,
            root.join("chosen/wallet.txt"),
            grant,
        ));
        return;
    }
    let dir = dw_testutil::private_tempdir();
    let chosen = private_dir(&dir.path().join("chosen"));
    let stopped = stopped_in_child(
        "backup::backup_tests::an_export_stopped_before_its_publish_is_cleaned_up_at_the_next_start",
        dir.path(),
    );
    let names = file_names(&chosen);
    stopped.unwrap();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(
        names[0].starts_with(".dash-wallet-export.tmp-"),
        "{names:?}"
    );

    let notices = Arc::new(Notices::default());
    let (_engine, _session) = launch(
        dir.path().join("data"),
        notices.clone(),
        &Arc::new(MemoryOsStore::new()),
    );

    assert!(file_names(&chosen).is_empty());
    assert_eq!(
        export_notices(&notices),
        [(
            NoticeCode::ExportStagingDeleted,
            chosen.join(&names[0]).display().to_string()
        )]
    );
}

/// An export staging file the start cannot delete keeps its record and is
/// named in a notice at every start while it is there (the renderer's card;
/// a dismissal there changes nothing here); once it is gone, the next start
/// clears the record and sends nothing.
#[test]
fn an_export_staging_file_the_start_cannot_delete_is_named_at_every_start_until_it_is_gone() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("a");
    let os_store = Arc::new(MemoryOsStore::new());
    let records = |session: &NetworkSession| {
        session
            .live()
            .unwrap()
            .appdb
            .settings_with_prefix(dw_appdb::GLOBAL_SCOPE, crate::compat::EXPORT_STAGING_PREFIX)
            .unwrap()
            .len()
    };
    let restart = |engine: Engine, session: Arc<NetworkSession>| {
        engine.block_on(engine.shutdown()).unwrap();
        drop(session);
        drop(engine);
        let notices = Arc::new(Notices::default());
        let (engine, session) = launch(root.clone(), notices.clone(), &os_store);
        (engine, session, notices)
    };
    let (engine, session) = launch(root.clone(), Arc::new(Notices::default()), &os_store);
    engine
        .block_on(session.vault_op(|v| v.create(None)))
        .unwrap();
    let chosen = private_dir(&dir.path().join("chosen"));
    let dest = chosen.join("wallet.txt");
    let stuck = crate::compat::staging_path(&dest, crate::compat::EXPORT_STAGING_TAG).unwrap();
    std::fs::create_dir(&stuck).unwrap();
    std::fs::write(stuck.join("x"), b"").unwrap();
    crate::compat::record_export_staging(&session.live().unwrap().appdb, &stuck, &dest).unwrap();
    let named = [(
        NoticeCode::ExportStagingNotDeleted,
        stuck.display().to_string(),
    )];

    let (engine, session, notices) = restart(engine, session);
    assert_eq!(export_notices(&notices), named);
    assert_eq!(records(&session), 1);

    let (engine, session, notices) = restart(engine, session);
    assert_eq!(export_notices(&notices), named);
    assert_eq!(records(&session), 1);

    std::fs::remove_dir_all(&stuck).unwrap();
    let (engine, session, notices) = restart(engine, session);
    assert_eq!(export_notices(&notices), []);
    assert_eq!(records(&session), 0);

    let (_engine, _session, notices) = restart(engine, session);
    assert_eq!(export_notices(&notices), []);
}

/// Gift card rows are sealed to the wallet's seed and live in its scope: a
/// backup restored into another data folder, with another vault, brings
/// them back readable, and removing the wallet deletes them.
#[test]
fn gift_card_rows_travel_with_the_wallet_backup_and_go_with_its_removal() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    let other = import(&engine, &session, OTHER_PHRASE);
    let sealed = session
        .vault()
        .seal_wallet_data(&id.0, "giftcards.piggy.account", b"fixture-password")
        .unwrap();
    let sealed = String::from_utf8(sealed).unwrap();
    engine
        .block_on(session.write_gift_card_rows(vec![
            (id, "giftcards.piggy.account.a".into(), Some(sealed.clone())),
            (other, "giftcards.piggy.active".into(), Some("b".into())),
        ]))
        .unwrap();
    assert!(
        engine
            .block_on(session.write_gift_card_rows(vec![(
                id,
                "backup.keep".into(),
                Some("1".into())
            )]))
            .is_err()
    );
    let file = dir.path().join("w.dwbackup");
    backup(&engine, &session, id, &file);

    let (engine_b, session_b) = open(dir.path().join("b"), Arc::new(Notices::default()));
    let restored = engine_b
        .block_on(session_b.restore_backup(file, Some(Zeroizing::new(b"bk".to_vec()))))
        .unwrap();
    assert_eq!(restored, [id]);
    let rows = engine_b.block_on(session_b.gift_card_rows(id)).unwrap();
    assert_eq!(
        rows,
        [("giftcards.piggy.account.a".to_string(), sealed.clone())]
    );
    let opened = session_b
        .vault()
        .open_wallet_data(&id.0, "giftcards.piggy.account", sealed.as_bytes())
        .unwrap();
    assert_eq!(&opened[..], b"fixture-password");

    let wipe = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert!(engine.block_on(session.gift_card_rows(id)).is_err());
    let left = app_db(&session)
        .query_row(
            "SELECT count(*) FROM settings_kv WHERE scope = ?1",
            [id.to_string()],
            |r| r.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(
        engine.block_on(session.gift_card_rows(other)).unwrap(),
        [("giftcards.piggy.active".to_string(), "b".to_string())]
    );
}

#[test]
fn read_header_refuses_a_directory_as_not_a_regular_file() {
    let dir = dw_testutil::private_tempdir();
    let err = read_header(dir.path()).unwrap_err();
    assert!(
        matches!(&err, EngineError::Backup(BackupFailure::Corrupt(msg)) if msg.contains("not a regular file")),
        "expected non-regular-file refusal, got {err:?}"
    );
}

#[cfg(unix)]
#[test]
fn read_header_refuses_fifo_without_blocking() {
    use std::os::unix::fs::OpenOptionsExt;

    let dir = dw_testutil::private_tempdir();
    let fifo = dir.path().join("pipe.dwbackup");
    mkfifo(&fifo);
    let link = dir.path().join("link.dwbackup");
    std::os::unix::fs::symlink(&fifo, &link).unwrap();

    for target in [fifo.clone(), link] {
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = target.clone();
        let handle = std::thread::spawn(move || {
            let _ = tx.send(read_header(&probe));
        });
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(res) => {
                handle.join().unwrap();
                assert!(
                    matches!(&res, Err(EngineError::Backup(BackupFailure::Corrupt(msg))) if msg.contains("not a regular file")),
                    "expected non-regular-file refusal for {}, got {res:?}",
                    target.display()
                );
            }
            Err(_) => {
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&fifo);
                let _ = handle.join();
                panic!("read_header blocked on FIFO {}", target.display());
            }
        }
    }
}

/// The automatic backups of `id`, newest first, each with whether `pw` restores
/// it on another device.
fn open_elsewhere(
    root: &Path,
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    pw: &[u8],
) -> Vec<(PathBuf, bool)> {
    let listed = engine.block_on(session.automatic_backups(Some(id)));
    (listed.unwrap().into_iter())
        .map(|b| {
            let opens = restores(root, &b.path, pw).is_ok_and(|ids| ids == [id]);
            (b.path, opens)
        })
        .collect()
}

fn encrypt(engine: &Engine, session: &Arc<NetworkSession>) {
    let grant = (session.vault())
        .authorize(GrantPurpose::ChangeCredential, None, Credential::None)
        .unwrap();
    let new = Zeroizing::new(VAULT_PASSPHRASE.to_vec());
    engine
        .block_on(session.encrypt_vault(new, grant.id))
        .unwrap();
}

/// A wallet made without a passphrase and given one within the minute of its
/// first backup gets another, which that passphrase opens elsewhere. The first
/// stays, unless the count of backups to keep leaves it no room.
#[test]
fn a_wallet_encrypted_in_the_minute_of_its_backup_gets_one_its_passphrase_opens() {
    for (keep, kept) in [(10, 2), (1, 1)] {
        not_at_a_minute_end();
        let dir = dw_testutil::private_tempdir();
        let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
        engine.block_on(session.set_backup_policy(keep)).unwrap();
        let id = import(&engine, &session, PHRASE);
        wait_for_listed(&engine, &session, 1);
        let first = engine.block_on(session.automatic_backups(None)).unwrap();
        let bytes = std::fs::read(&first[0].path).unwrap();

        encrypt(&engine, &session);
        unlock(&engine, &session);
        wait_for_runs(&session, 1);

        let found = open_elsewhere(dir.path(), &engine, &session, id, VAULT_PASSPHRASE);
        assert_eq!(found.len(), kept, "{found:?}");
        assert_eq!(found.iter().filter(|(_, opens)| *opens).count(), 1);
        if kept == 2 {
            assert_eq!(std::fs::read(&first[0].path).unwrap(), bytes);
        }
        // One of the minute that opens is enough.
        engine.block_on(session.automatic_backup(id, false));
        let again = open_elsewhere(dir.path(), &engine, &session, id, VAULT_PASSPHRASE);
        assert_eq!(again, found);
    }
}

/// "Forgot passphrase" in the minute of a backup: another one opens with the
/// new passphrase, and the one under the forgotten passphrase keeps its bytes.
#[test]
fn a_recovery_in_the_minute_of_a_backup_gets_one_the_new_passphrase_opens() {
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let bytes = |session: &NetworkSession| -> Vec<_> {
        (list_automatic(&session.backup_directory(), "regtest", None).unwrap())
            .into_iter()
            .map(|b| (b.path.clone(), std::fs::read(&b.path).unwrap()))
            .collect()
    };
    let before = bytes(&session);
    session.vault().lock();

    engine
        .block_on(session.recover_vault(
            ids[0].0,
            Zeroizing::new(PHRASE.to_vec()),
            Zeroizing::new(Vec::new()),
            Zeroizing::new(b"new pw".to_vec()),
        ))
        .unwrap();
    wait_for_runs(&session, 2);

    let found = open_elsewhere(dir.path(), &engine, &session, ids[0], b"new pw");
    assert_eq!(found.len(), before.len() + 1);
    assert_eq!(found.iter().filter(|(_, opens)| *opens).count(), 1);
    let after = bytes(&session);
    assert!(before.iter().all(|file| after.contains(file)));
}

/// A passphrase changed in the minute of a backup, and a secret that nobody
/// types set in its place: each gets a backup of its own at once.
#[test]
fn each_change_of_what_opens_the_vault_writes_a_backup_in_the_same_minute() {
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE],
        10,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let count = || {
        let all = engine.block_on(session.automatic_backups(None));
        all.unwrap().len()
    };
    let before = count();

    change(&engine, &session, b"new pw");
    wait_for_runs(&session, 2);
    assert_eq!(count(), before + 1);
    let found = open_elsewhere(dir.path(), &engine, &session, ids[0], b"new pw");
    assert!(
        found.iter().all(|(_, opens)| *opens),
        "the older ones follow"
    );

    engine
        .block_on(session.vault_op(|v| v.change_passphrase(b"new pw", b"nobody types this")))
        .unwrap();
    session.back_up_after_credential_change();
    wait_for_runs(&session, 3);
    assert_eq!(count(), before + 2);
    let found = open_elsewhere(dir.path(), &engine, &session, ids[0], b"nobody types this");
    assert_eq!(found.iter().filter(|(_, opens)| *opens).count(), 1);

    // A device's secret that is opened nowhere else gets none, and costs none.
    session.set_device_bound(Arc::new(|_| true));
    engine
        .block_on(session.vault_op(|v| v.change_passphrase(b"nobody types this", b"the device's")))
        .unwrap();
    session.back_up_after_credential_change();
    wait_for_runs(&session, 4);
    assert_eq!(count(), before + 2);
}

/// The backup after a change that can't be written is said to have failed, and
/// the clean-up takes none of those that are there, whatever their number. The
/// next one is written beside them, and then they go.
#[test]
fn a_backup_that_fails_after_a_change_is_told_and_costs_no_older_one() {
    use dw_appdb::fault::{Stage, arm};
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session) = open(dir.path().join("a"), notices.clone());
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    engine.block_on(session.set_backup_policy(1)).unwrap();
    let backups = session.backup_directory();
    let first = list_automatic(&backups, "regtest", None).unwrap();
    for minute in [1, 2] {
        std::fs::copy(&first[0].path, backups.join(at_minute(id, minute))).unwrap();
    }
    let before = list_automatic(&backups, "regtest", None).unwrap();

    arm(&backups, "backup.publish", Stage::After);
    encrypt(&engine, &session);
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    notices.wait_for_backup_failed(1);
    assert_eq!(failures(&engine, &session).len(), 1);
    let after = list_automatic(&backups, "regtest", None).unwrap();
    assert!(before.iter().all(|old| after.contains(old)), "{after:?}");

    engine.block_on(session.automatic_backup(id, false));
    assert!(failures(&engine, &session).is_empty());
    let found = open_elsewhere(dir.path(), &engine, &session, id, VAULT_PASSPHRASE);
    assert!(matches!(&found[..], [(_, true)]), "{found:?}");
}

/// A backup sealed before the passphrase changed and written after it deletes
/// none: it does not open today. The next one does, and deletes the others.
#[test]
fn a_backup_sealed_before_a_change_costs_no_older_one() {
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let (engine, session, ids) = relaunched_locked(
        &dir.path().join("a"),
        &[PHRASE],
        1,
        Arc::new(Notices::default()),
    );
    unlock(&engine, &session);
    wait_for_runs(&session, 1);
    let backups = session.backup_directory();
    let before = list_automatic(&backups, "regtest", None).unwrap();
    let (vault, asked) = (session.vault().clone(), AtomicUsize::new(0));
    // Asked before the backup is sealed, and again after it.
    session.set_device_bound(Arc::new(move |_| {
        if asked.fetch_add(1, Ordering::SeqCst) == 1 {
            vault
                .change_passphrase(VAULT_PASSPHRASE, b"new pw")
                .unwrap();
        }
        false
    }));
    engine.block_on(session.automatic_backup(ids[0], true));
    let after = list_automatic(&backups, "regtest", None).unwrap();
    assert_eq!(after.len(), before.len() + 1);
    assert!(before.iter().all(|old| after.contains(old)), "{after:?}");

    engine.block_on(session.automatic_backup(ids[0], false));
    let found = open_elsewhere(dir.path(), &engine, &session, ids[0], b"new pw");
    assert!(matches!(&found[..], [(_, true)]), "{found:?}");
}

/// Backups with something new to keep that are asked for at once are written one
/// after the other, and the last ones stay, whatever number is kept: none takes
/// a name that the clean-up freed.
#[test]
fn of_backups_asked_for_at_once_the_last_ones_stay() {
    for keep in [1, 2, 3] {
        last_ones_stay(keep);
    }
}

fn last_ones_stay(keep: usize) {
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, _) = emptied(dir.path(), Arc::new(Notices::default()));
    (engine.block_on(session.set_backup_policy(keep as u32))).unwrap();
    let runs: Vec<_> = (0..6)
        .map(|_| {
            let s = Arc::clone(&session);
            session
                .rt
                .spawn(async move { s.automatic_backup(id, true).await })
        })
        .collect();
    for run in runs {
        engine.block_on(run).unwrap();
    }
    let listed = list_automatic(&session.backup_directory(), "regtest", None).unwrap();
    let written: Vec<_> = automatic_names(&id, unix_now()).take(6).collect();
    assert_eq!(listed.len(), keep, "{listed:?}");
    for (found, name) in listed.iter().zip(written.iter().rev()) {
        assert!(found.path.ends_with(name), "{keep}: {listed:?}");
    }
}

/// Whatever is at the highest name of the minute, a lower free one is not used:
/// after a backup the user saved there comes the next number, and an incomplete
/// file is set aside for the backup to take its name.
#[test]
fn no_name_below_the_highest_of_the_minute_is_used() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    let backups = session.backup_directory();
    let saved = with_header(&bytes, |h| h["automatic"] = false.into());
    let cut = &bytes[..bytes.len() / 2];
    for (at, file, lands) in [(4, &saved[..], 5), (4, cut, 4)] {
        not_at_a_minute_end();
        let names: Vec<_> = automatic_names(&id, unix_now()).take(6).collect();
        std::fs::write(backups.join(&names[at]), file).unwrap();
        engine.block_on(session.automatic_backup(id, false));
        let listed = list_automatic(&backups, "regtest", None).unwrap();
        assert!(matches!(&listed[..], [_]), "{listed:?}");
        assert!(listed[0].path.ends_with(&names[lands]), "{listed:?}");
        for name in file_names(&backups) {
            if name.contains(&id.to_string()) {
                std::fs::remove_file(backups.join(name)).unwrap();
            }
        }
    }
}

/// With the last name of a minute taken the backup fails, and is told. Nothing
/// is deleted or left behind, and the next minute's is written.
#[test]
fn a_minute_without_a_free_name_fails_the_backup_and_the_next_one_works() {
    let dir = dw_testutil::private_tempdir();
    let notices = Arc::new(Notices::default());
    let (engine, session, id, bytes) = emptied(dir.path(), notices.clone());
    engine.block_on(session.set_backup_policy(1)).unwrap();
    let backups = session.backup_directory();
    std::fs::write(backups.join(at_minute(id, 1)), &bytes).unwrap();
    not_at_a_minute_end();
    let last = automatic_names(&id, unix_now()).last().unwrap();
    assert!(last.ends_with("-99.dwbackup"), "{last}");
    std::fs::write(backups.join(&last), &bytes).unwrap();
    let before = file_names(&backups);

    engine.block_on(session.automatic_backup(id, true));
    notices.wait_for_backup_failed(1);
    assert_eq!(failures(&engine, &session).len(), 1);
    assert_eq!(file_names(&backups), before);

    std::fs::rename(backups.join(last), backups.join(at_minute(id, 2))).unwrap();
    engine.block_on(session.automatic_backup(id, true));
    assert!(failures(&engine, &session).is_empty());
    assert_eq!(list_automatic(&backups, "regtest", None).unwrap().len(), 1);
}

/// A full disk leaves neither a backup nor a temporary file. The child process
/// may write no file larger than a few bytes.
#[cfg(unix)]
#[test]
fn a_backup_that_does_not_fit_leaves_no_file() {
    const NAME: &str = "backup::backup_tests::a_backup_that_does_not_fit_leaves_no_file";
    if let Some(root) = std::env::var_os(CHILD_DIR) {
        // SAFETY: both calls change this child process alone.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let limit = libc::rlimit {
                rlim_cur: 8,
                rlim_max: 8,
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        let to = PathBuf::from(root).join("w.dwbackup");
        publish_portable(&to, b"eight by", "t").unwrap();
        std::fs::remove_file(&to).unwrap();
        publish_portable(&to, b"more than that", "t").unwrap_err();
        stage_private(&to, b"more than that", "t").unwrap_err();
        return;
    }
    let dir = dw_testutil::private_tempdir();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--test-threads=1"])
        .env(CHILD_DIR, dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(child.success());
    assert!(file_names(dir.path()).is_empty());
}

/// Backups of one second are listed by the order they were written in, and a
/// name the app never gives is not one of them.
#[test]
fn backups_of_one_minute_go_by_their_order() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id, bytes) = emptied(dir.path(), Arc::new(Notices::default()));
    let backups = session.backup_directory();
    let stem = at_minute(id, 1);
    let stem = stem.trim_end_matches(".dwbackup");
    for more in ["", "-2", "-10", "-1", "-02", "-+3", "-100", "-"] {
        std::fs::write(backups.join(format!("{stem}{more}.dwbackup")), &bytes).unwrap();
    }
    let listed = engine
        .block_on(session.automatic_backups(Some(id)))
        .unwrap();
    let names: Vec<_> = (listed.iter())
        .map(|b| {
            b.path
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .replace(stem, "")
        })
        .collect();
    assert_eq!(names, ["-10", "-2", ""]);
}

/// A backup that has something new to keep is written beside the one of the
/// same minute, though that one opens.
#[test]
fn a_backup_with_something_new_to_keep_is_written_in_the_same_minute() {
    not_at_a_minute_end();
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = open(dir.path().join("a"), Arc::new(Notices::default()));
    let id = import(&engine, &session, PHRASE);
    wait_for_listed(&engine, &session, 1);
    for (anew, count) in [(false, 1), (true, 2), (false, 2), (true, 3)] {
        engine.block_on(session.automatic_backup(id, anew));
        let all = engine.block_on(session.automatic_backups(Some(id)));
        assert_eq!(all.unwrap().len(), count, "{anew}");
    }
}
