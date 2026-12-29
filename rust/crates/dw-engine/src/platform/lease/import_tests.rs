//! The session's open of a schema 10 dispatch journal: its shielded spends
//! are imported and read against the wallets the session knows (loaded,
//! unloaded, or listed in the app database); only those of a wallet it
//! knows by none of these are archived.

use std::path::Path;
use std::sync::Arc;

use dw_vault::{Credential, GrantPurpose, KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use rusqlite::{Connection, params};
use zeroize::Zeroizing;

use crate::{DashNetwork, Engine, EngineConfig, ImportOptions, NetworkSession, WalletId};

const PHRASE_A: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const PHRASE_B: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

struct NullSink;
impl crate::EventSink for NullSink {
    fn emit(&self, _: crate::EngineEvent) {}
}

fn options() -> crate::SessionOptions {
    crate::SessionOptions {
        dapi_addresses: vec!["http://127.0.0.1:1".into()],
        quorum_url: Some("http://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        ..Default::default()
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
}

fn engine_at(data_root: &Path) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: data_root.to_path_buf(),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..VaultConfig::default()
            },
        },
        Arc::new(NullSink),
    )
    .unwrap()
}

impl Fixture {
    fn new() -> Self {
        let dir = dw_testutil::private_tempdir();
        let engine = engine_at(&dir.path().join("data"));
        let session = engine
            .block_on(engine.open_network(DashNetwork::Regtest, options()))
            .unwrap();
        engine
            .block_on(session.vault_op(|v| v.create(None)))
            .unwrap();
        Self {
            _dir: dir,
            engine,
            session,
        }
    }

    fn import(&self, phrase: &str) -> WalletId {
        self.engine
            .block_on(self.session.import_wallet(
                Zeroizing::new(phrase.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions {
                    birth_height: Some(0),
                    core_compat: false,
                    ..Default::default()
                },
            ))
            .unwrap()
    }

    fn close(&self) -> std::path::PathBuf {
        let data_dir = self.session.data_dir().to_path_buf();
        self.engine
            .block_on(self.engine.close_network(DashNetwork::Regtest))
            .unwrap();
        data_dir
    }

    fn open(&mut self) {
        self.session = self
            .engine
            .block_on(self.engine.open_network(DashNetwork::Regtest, options()))
            .unwrap();
        assert!(self.session.leases.journal_ready());
    }
}

/// A 0.1 marker: `(wallet, activity, anchor, nullifiers)`.
type Marker<'a> = ([u8; 32], [u8; 32], [u8; 32], &'a [[u8; 32]]);

/// The closed session's journal as a schema 10 build leaves it, holding
/// the redrive rows `redrives` `(wallet, activity, transition)` and the
/// markers `markers` `(wallet, activity, anchor, nullifiers)`.
fn as_schema_10(
    data_dir: &Path,
    redrives: &[([u8; 32], [u8; 32], [u8; 32])],
    markers: &[Marker<'_>],
) {
    let conn = Connection::open(data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE)).unwrap();
    conn.execute_batch(
        "DROP TABLE IF EXISTS shielded_artifact; DROP TABLE IF EXISTS shielded_artifact_note;
         DROP TABLE IF EXISTS shielded_artifact_published;
         UPDATE meta SET v = 10 WHERE k = 'schema';",
    )
    .unwrap();
    for (wallet, activity, transition) in redrives {
        conn.execute(
            "INSERT INTO shielded_redrive (wallet, activity, transition, at) VALUES (?1, ?2, ?3, 1)",
            params![&wallet[..], &activity[..], &transition[..]],
        )
        .unwrap();
    }
    for (wallet, activity, anchor, nullifiers) in markers {
        conn.execute(
            "INSERT INTO shielded_unrecorded (wallet, activity, anchor, at) VALUES (?1, ?2, ?3, 1)",
            params![&wallet[..], &activity[..], &anchor[..]],
        )
        .unwrap();
        for nullifier in *nullifiers {
            conn.execute(
                "INSERT INTO shielded_unrecorded_nullifier (wallet, activity, nullifier) \
                 VALUES (?1, ?2, ?3)",
                params![&wallet[..], &activity[..], &nullifier[..]],
            )
            .unwrap();
        }
    }
}

/// The open session's shielded artifacts, `(wallet, activity, origin,
/// st_hash, status, status_reason)`, read from its journal file.
type ArtifactRow = (
    [u8; 32],
    [u8; 32],
    String,
    Option<Vec<u8>>,
    String,
    Option<String>,
);

fn artifacts(session: &NetworkSession) -> Vec<ArtifactRow> {
    artifacts_at(session.data_dir())
}

fn artifacts_at(data_dir: &Path) -> Vec<ArtifactRow> {
    let conn = Connection::open(data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE)).unwrap();
    let schema: i64 = conn
        .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(schema, 13);
    let mut stmt = conn
        .prepare(
            "SELECT wallet, activity, origin, st_hash, status, status_reason \
             FROM shielded_artifact ORDER BY activity",
        )
        .unwrap();
    stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?.try_into().unwrap(),
            r.get::<_, Vec<u8>>(1)?.try_into().unwrap(),
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn unresolved(wallet: WalletId, activity: [u8; 32], transition: [u8; 32]) -> ArtifactRow {
    (
        wallet.0,
        activity,
        "imported_redrive".into(),
        Some(transition.to_vec()),
        "unresolved".into(),
        None,
    )
}

/// The session opens over a schema 10 journal: a loaded wallet's redrive
/// row reads unresolved and its marker unresolved (unrecorded), with no
/// `st_hash`; a wallet the session does not know has its row archived. The
/// loaded wallet has no app database row, so only the loaded set knows it.
#[test]
fn a_v10_journal_opens_with_its_imported_rows_classified() {
    let mut f = Fixture::new();
    let a = f.import(PHRASE_A);
    let gone = [0x77; 32];
    let data_dir = f.close();
    forget_name(&data_dir, a);
    as_schema_10(
        &data_dir,
        &[(a.0, [1; 32], [10; 32]), (gone, [2; 32], [20; 32])],
        &[(a.0, [3; 32], [30; 32], &[[31; 32]])],
    );
    f.open();
    assert_eq!(
        artifacts(&f.session),
        [
            unresolved(a, [1; 32], [10; 32]),
            (
                gone,
                [2; 32],
                "imported_redrive".into(),
                Some([20; 32].to_vec()),
                "archived".into(),
                None
            ),
            (
                a.0,
                [3; 32],
                "imported_marker".into(),
                None,
                "unresolved".into(),
                Some("unrecorded".into())
            ),
        ]
    );
    // The 0.1 marker still refuses the close.
    assert!(matches!(
        f.engine
            .block_on(f.engine.close_network(DashNetwork::Regtest)),
        Err(crate::EngineError::ShieldedSpendUnresolved)
    ));
}

/// Deletes `wallet`'s app database row, which names it.
fn forget_name(data_dir: &Path, wallet: WalletId) {
    Connection::open(data_dir.join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute(
            "DELETE FROM wallets WHERE wallet_id = ?1",
            [wallet.to_string()],
        )
        .unwrap();
}

/// A wallet off the load-on-startup list is in the session's unloaded
/// set: its imported rows stay unresolved, even with no app database row
/// naming it.
#[test]
fn an_unloaded_wallets_imported_rows_stay_unresolved() {
    let mut f = Fixture::new();
    f.import(PHRASE_A);
    let b = f.import(PHRASE_B);
    f.engine
        .block_on(f.session.set_load_on_startup(b, false))
        .unwrap();
    let data_dir = f.close();
    forget_name(&data_dir, b);
    as_schema_10(&data_dir, &[(b.0, [1; 32], [10; 32])], &[]);
    f.open();
    assert!(f.session.live().unwrap().store.is_unloaded(&b.0));
    assert_eq!(artifacts(&f.session), [unresolved(b, [1; 32], [10; 32])]);
}

/// A wallet neither loaded nor unloaded but listed in the app database
/// keeps its imported rows unresolved.
#[test]
fn a_wallet_listed_only_in_the_app_db_keeps_its_rows_unresolved() {
    let mut f = Fixture::new();
    f.import(PHRASE_A);
    let listed = WalletId([0x5a; 32]);
    let data_dir = f.close();
    Connection::open(data_dir.join(dw_appdb::APP_DB_FILE))
        .unwrap()
        .execute(
            "INSERT INTO wallets (wallet_id, name, created_at) VALUES (?1, 'listed', 1)",
            [listed.to_string()],
        )
        .unwrap();
    as_schema_10(&data_dir, &[(listed.0, [1; 32], [10; 32])], &[]);
    f.open();
    let live = f.session.live().unwrap();
    assert!(!live.store.is_unloaded(&listed.0));
    assert!(!live.manager.list_wallet_ids_blocking().contains(&listed.0));
    assert_eq!(
        artifacts(&f.session),
        [unresolved(listed, [1; 32], [10; 32])]
    );
}

/// A failed read of the imported spends fails the session's open: no
/// session is returned and the rows stay unclassified. The open unloads
/// no wallet, and the next open in this process opens with the wallet as
/// it was and reads the rows.
#[test]
fn a_failed_classification_fails_the_open_and_leaves_the_rows_unclassified() {
    let mut f = Fixture::new();
    let a = f.import(PHRASE_A);
    let before = crate::failed_open_tests::shown(&f.engine, &f.session, a);
    let data_dir = f.close();
    let rows = crate::failed_open_tests::stored_rows(&data_dir, a);
    as_schema_10(&data_dir, &[(a.0, [1; 32], [10; 32])], &[]);
    let journal = data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    dw_appdb::fault::arm_fault(&journal, dw_appdb::fault::Fault::ClassifyWrite);
    let failed = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()));
    assert!(
        matches!(failed, Err(crate::EngineError::Storage(_))),
        "{:?}",
        failed.err()
    );
    assert_eq!(statuses(artifacts_at(&data_dir)), ["unclassified"]);
    f.session =
        crate::failed_open_tests::assert_kept_and_reopened(&f.engine, &data_dir, a, &rows, &before);
    assert!(f.session.leases.journal_ready());
    assert_eq!(artifacts(&f.session), [unresolved(a, [1; 32], [10; 32])]);
}

const FAILED_CLASSIFICATION_ROOT: &str = "DW_FAILED_CLASSIFICATION_ROOT";
const VAULT_PASSPHRASE: &[u8] = b"pw";

/// The child of [`the_open_after_a_failed_classification_reads_the_rows`]:
/// loaded A, removed B, and an open whose read of their imported rows
/// fails, leaving them unclassified.
#[test]
#[ignore = "run by the_open_after_a_failed_classification_reads_the_rows"]
fn failed_classification_child() {
    let Ok(root) = std::env::var(FAILED_CLASSIFICATION_ROOT) else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let engine = engine_at(&root.join("data"));
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    engine
        .block_on(session.vault_op(|v| v.create(Some(VAULT_PASSPHRASE))))
        .unwrap();
    let f = Fixture {
        _dir: tempfile::tempdir_in(&root).unwrap(),
        engine,
        session,
    };
    let a = f.import(PHRASE_A);
    let b = f.import(PHRASE_B);
    let wipe = (f.session.vault())
        .authorize(
            GrantPurpose::Wipe,
            Some(&b.0),
            Credential::Passphrase(VAULT_PASSPHRASE),
        )
        .unwrap()
        .id;
    f.engine.block_on(f.session.remove_wallet(b, wipe)).unwrap();
    let data_dir = f.close();
    as_schema_10(
        &data_dir,
        &[(a.0, [1; 32], [10; 32]), (b.0, [2; 32], [20; 32])],
        &[],
    );
    let journal = data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    dw_appdb::fault::arm_fault(&journal, dw_appdb::fault::Fault::ClassifyWrite);
    let failed = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()));
    assert!(
        matches!(failed, Err(crate::EngineError::Storage(_))),
        "{:?}",
        failed.err()
    );
    assert_eq!(
        statuses(artifacts_at(&data_dir)),
        ["unclassified", "unclassified"]
    );
    std::fs::write(root.join("b"), b.to_string()).unwrap();
    f.engine.block_on(f.engine.shutdown()).unwrap();
}

/// The open after a failed read of the imported spends, in the next
/// process, reads them against the wallet set as it is, and a restore of
/// the archived wallet's id afterwards leaves its row archived.
#[test]
fn the_open_after_a_failed_classification_reads_the_rows() {
    let dir = dw_testutil::private_tempdir();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "platform::lease::import_tests::failed_classification_child",
            "--exact",
            "--ignored",
            "--test-threads=1",
        ])
        .env(FAILED_CLASSIFICATION_ROOT, dir.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "the failed open's process failed: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    let b: WalletId = (std::fs::read_to_string(dir.path().join("b")).unwrap())
        .parse()
        .unwrap();
    let engine = engine_at(&dir.path().join("data"));
    let session = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    let mut f = Fixture {
        _dir: dir,
        engine,
        session,
    };
    assert!(f.session.leases.journal_ready());
    assert_eq!(statuses(artifacts(&f.session)), ["unresolved", "archived"]);
    (f.engine)
        .block_on((f.session).vault_op(|v| v.unlock(VAULT_PASSPHRASE, dw_vault::UnlockScope::Full)))
        .unwrap();
    assert_eq!(f.import(PHRASE_B), b, "the same id, restored");
    f.close();
    f.open();
    assert_eq!(statuses(artifacts(&f.session)), ["unresolved", "archived"]);
}

fn statuses(rows: Vec<ArtifactRow>) -> Vec<String> {
    rows.into_iter().map(|r| r.4).collect()
}

/// While the dispatch journal is unavailable (here unopenable), nothing
/// changes which wallets the session knows, as no leased First starts: a
/// removal, an import of a seed or of a watch-only xpub and a restore are
/// refused (`storage`) before anything of them is stored or deleted (a
/// restore before a bundle's passphrase is checked). So no removal skips
/// archiving its wallet's rows, and no import waits for a classification
/// of its rows that cannot run.
#[test]
fn import_restore_and_remove_are_refused_while_the_journal_is_unavailable() {
    let mut f = Fixture::new();
    let a = f.import(PHRASE_A);
    let b = f.import(PHRASE_B);
    let backup = f._dir.path().join("b.dwbackup");
    let pass = || Some(Zeroizing::new(b"bk".to_vec()));
    (f.engine)
        .block_on(f.session.backup_wallet(b, backup.clone(), pass()))
        .unwrap();
    // Another vault's bundle opens only with its passphrase.
    let foreign = f._dir.path().join("foreign.dwbackup");
    let other = Fixture::new();
    let theirs = other.import(PHRASE_B);
    (other.engine)
        .block_on(other.session.backup_wallet(theirs, foreign.clone(), pass()))
        .unwrap();
    drop(other);
    let wipe = |f: &Fixture, w: WalletId| {
        (f.session.vault())
            .authorize(GrantPurpose::Wipe, Some(&w.0), Credential::None)
            .unwrap()
            .id
    };
    f.engine
        .block_on(f.session.remove_wallet(b, wipe(&f, b)))
        .unwrap();
    let xpub = (f.engine.block_on(f.session.account_xpub(a, 0)))
        .unwrap()
        .xpub;

    let data_dir = f.close();
    let journal = data_dir.join(dw_appdb::dispatch::DISPATCH_DB_FILE);
    for suffix in ["-wal", "-shm"] {
        let mut side = journal.clone().into_os_string();
        side.push(suffix);
        let _ = std::fs::remove_file(side);
    }
    std::fs::write(&journal, b"not a journal").unwrap();
    f.session = f
        .engine
        .block_on(f.engine.open_network(DashNetwork::Regtest, options()))
        .unwrap();
    assert!(!f.session.leases.journal_ready());
    let refused = |r: Result<(), crate::EngineError>| {
        assert!(
            matches!(&r, Err(crate::EngineError::Storage(e)) if e.contains("dispatch journal")),
            "{r:?}"
        );
    };

    refused(f.engine.block_on(f.session.remove_wallet(a, wipe(&f, a))));
    assert!(f.session.require_wallet(&a).is_ok());
    assert!(f.session.vault().has_wallet_secret(&a.0));
    refused(
        (f.engine)
            .block_on(f.session.import_wallet(
                Zeroizing::new(PHRASE_B.as_bytes().to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions::default(),
            ))
            .map(drop),
    );
    refused(
        (f.engine)
            .block_on(
                f.session
                    .import_watch_only(xpub, crate::WatchOnlyOptions::default()),
            )
            .map(drop),
    );
    refused(
        (f.engine)
            .block_on(
                f.session
                    .restore_backup(foreign, Some(Zeroizing::new(b"wrong".to_vec()))),
            )
            .map(drop),
    );
    refused(
        (f.engine)
            .block_on(f.session.restore_backup(backup, pass()))
            .map(drop),
    );
    let listed: Vec<WalletId> = (f.session.wallet_infos().unwrap().into_iter())
        .map(|w| w.wallet_id)
        .collect();
    assert_eq!(listed, [a]);
    assert!(!f.session.vault().has_wallet_secret(&b.0));
}
