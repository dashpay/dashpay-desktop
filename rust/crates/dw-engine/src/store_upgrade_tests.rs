use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};

use super::order::{Step, steps};
use super::*;
use crate::{DashNetwork, Engine, EngineConfig, EngineEvent, EventSink, SessionOptions};

/// One error of every `StoreUpgradeError` variant this crate's build has.
fn every_variant(dir: &Path) -> Vec<StoreUpgradeError> {
    use StoreUpgradeError as E;
    let io = || std::io::Error::other("disk full");
    vec![
        E::ForkStoreUnsupported {
            versions: [1, 6].into(),
        },
        E::ForkStoreShapeMismatch {
            object: "core_address_pool_retired".into(),
        },
        E::RetiredPoolWithoutAdopter { rows: 1 },
        E::P9aBroken {
            detail: "control FAILED".into(),
        },
        E::UpgradeRehearsalFailed {
            detail: "upstream open".into(),
        },
        E::PreHistoryFork,
        E::SchemaTooNew {
            found: 99,
            supported: 31,
        },
        E::SchemaHistoryMismatch {
            version: 1,
            detail: "checksum".into(),
        },
        E::SnapshotInvalid {
            dir: dir.into(),
            detail: "x".into(),
        },
        E::SnapshotFailed { detail: "x".into() },
        E::RestorePending { dir: dir.into() },
        E::RestoreRefused {
            cause: RefusalCause::GarbledMarker,
        },
        E::RestoreNoSpace {
            needed: Some(1 << 31),
        },
        E::RestoreIncomplete {
            cause: IncompleteCause::PermissionDenied,
            journal_written: true,
            detail: "rename".into(),
        },
        E::RestoreAfterOpen,
        E::UpgradeCopyUnwritable {
            detail: "readonly".into(),
        },
        E::SnapshotSourceDamaged {
            store: "wallet.sqlite".into(),
            detail: "corrupt".into(),
        },
        E::WalletFileUnsupported {
            detail: "is a symbolic link".into(),
        },
        E::StoreHeld { path: dir.into() },
        E::NonStrictOpen {
            policy: "Recovery".into(),
        },
        E::OpenConfigUnsupported { detail: "x".into() },
        E::ProbeNotRun,
        E::PersisterOpen {
            dir: dir.into(),
            source: Box::new(
                platform_wallet_storage::WalletStorageError::SchemaVersionUnsupported {
                    found: 99,
                    max_supported: 31,
                },
            ),
        },
        E::Sqlite {
            context: "commit the reconcile",
            unchanged: false,
            source: rusqlite::Error::InvalidQuery,
        },
        E::Io {
            context: "rehearse the upgrade on a copy",
            unchanged: true,
            source: io(),
        },
    ]
}

/// Every variant is in [`every_variant`] once: [`variant_name`]'s match is
/// exhaustive, so a new variant fails to compile until it is named there.
#[test]
fn every_variant_is_listed_once() {
    let dir = dw_testutil::private_tempdir();
    let mut names: Vec<&str> = every_variant(dir.path()).iter().map(variant_name).collect();
    let listed = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), listed, "a variant is listed twice");
    assert_eq!(listed, 25, "a variant is missing from every_variant");
}

/// Every state the engine may prove of a refused folder.
fn proved_states() -> Vec<ProvedState> {
    use dw_store_upgrade::copy::BackupState as B;
    let mut out = Vec::new();
    for migrated in [None, Some(false), Some(true)] {
        for backup in [None, Some(B::None), Some(B::Unverified), Some(B::Verified)] {
            for unchanged in [None, Some(false), Some(true)] {
                out.push(ProvedState {
                    migrated,
                    backup,
                    unchanged,
                });
            }
        }
    }
    out
}

/// Q98 98-2: every refusal has the store upgrade's own screen, whatever the
/// folder's proved state. No generic screen stands in: this stays red
/// until dw-store-upgrade's `screen_for` covers every refusal.
#[test]
fn every_refusal_has_a_screen() {
    let dir = dw_testutil::private_tempdir();
    let mut missing = Vec::new();
    for e in every_variant(dir.path()) {
        if !e.is_refusal() {
            continue;
        }
        for state in proved_states() {
            if screen_for(&e, state).is_none() {
                missing.push(format!("{} ({state:?})", variant_name(&e)));
            }
        }
    }
    assert!(missing.is_empty(), "refusals without a screen: {missing:?}");
}

/// Each crate error's engine error: a refusal with a screen as
/// `storage_refused`, one without as `internal` naming it (never a generic
/// screen); a held store as `storage_in_use`; the machine's failures (the
/// rehearsal's I/O included) as `storage_retry` while the open upgrades,
/// or as retryable `io` when the crate names no retry screen for them;
/// upstream's open error by its own mapping; the rest as `internal`.
#[test]
fn crate_errors_map_to_their_engine_errors() {
    let dir = dw_testutil::private_tempdir();
    for e in every_variant(dir.path()) {
        let name = variant_name(&e);
        let refusal = e.is_refusal();
        let screen = screen_for(&e, ProvedState::read(dir.path(), false));
        let mapped = map_error(dir.path(), StoreUpgradeStage::Prepare, e, false);
        match (&mapped, name) {
            (EngineError::StoreRefused(r), _) if refusal => {
                assert_eq!(Some(&r.screen), screen.as_ref(), "{name}");
                assert_eq!((r.cause, r.folder.as_path()), (name, dir.path()));
            }
            (EngineError::StoreRestore(r), "RestoreRefused") => assert_eq!(
                (r.state, r.cause, r.needed_bytes),
                (RestoreState::Refused, "garbledMarker", None)
            ),
            (EngineError::StoreRestore(r), "RestoreNoSpace") => assert_eq!(
                (r.state, r.cause, r.needed_bytes),
                (RestoreState::NoSpace, "diskFull", Some(1 << 31))
            ),
            (EngineError::StoreRestore(r), "RestoreIncomplete") => assert_eq!(
                (r.state, r.cause, r.needed_bytes, r.folder.as_path()),
                (
                    RestoreState::Incomplete,
                    "permissionDenied",
                    None,
                    dir.path()
                )
            ),
            (EngineError::Internal(m), _) if refusal => {
                assert!(screen.is_none(), "{name}");
                assert_eq!(m, &format!("{NO_SCREEN}{name}"));
            }
            (
                EngineError::StorageInUse {
                    retryable: true, ..
                },
                "StoreHeld",
            ) => {}
            (EngineError::StoreRetry(r), "SnapshotFailed" | "Io") => {
                assert_eq!(r.folder, dir.path())
            }
            (EngineError::RetryableIo(_), "Sqlite") => {}
            (EngineError::StorageTooNew(_), "PersisterOpen") => {}
            (
                EngineError::Internal(m),
                "NonStrictOpen"
                | "ProbeNotRun"
                | "OpenConfigUnsupported"
                | "SnapshotInvalid"
                | "RestorePending"
                | "RestoreAfterOpen",
            ) => assert!(m.contains(name), "{m}"),
            (other, _) => panic!("{name}: {other:?}"),
        }
    }
}

/// A wallet file that isn't a database, or is corrupt, is `storage` (no
/// retry helps); a disk or I/O fault while the open upgrades is the retry
/// screen, and any other SQLite failure stays retryable `io`.
#[test]
fn a_damaged_wallet_file_is_storage_not_retryable_io() {
    let dir = dw_testutil::private_tempdir();
    let sqlite = |code| StoreUpgradeError::Sqlite {
        context: "read the wallet file's tables",
        unchanged: true,
        source: rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None),
    };
    let map = |e| map_error(dir.path(), StoreUpgradeStage::Prepare, e, false);
    for code in [rusqlite::ffi::SQLITE_NOTADB, rusqlite::ffi::SQLITE_CORRUPT] {
        assert!(
            matches!(map(sqlite(code)), EngineError::Storage(_)),
            "{code}"
        );
    }
    for code in [rusqlite::ffi::SQLITE_IOERR, rusqlite::ffi::SQLITE_FULL] {
        assert!(
            matches!(map(sqlite(code)), EngineError::StoreRetry(_)),
            "{code}"
        );
    }
    assert!(matches!(
        map(sqlite(rusqlite::ffi::SQLITE_MISUSE)),
        EngineError::RetryableIo(_)
    ));
}

/// The retry screen is the open's alone: the same machine fault in a
/// restore command (request, keep, cancel) or the restore step stays a
/// retryable io error, never "couldn't finish upgrading".
#[test]
fn a_machine_fault_is_the_retry_screen_only_while_the_open_upgrades() {
    let dir = dw_testutil::private_tempdir();
    let io = || StoreUpgradeError::Io {
        context: "write the snapshot",
        unchanged: true,
        source: std::io::Error::from(std::io::ErrorKind::StorageFull),
    };
    for stage in [
        StoreUpgradeStage::Prepare,
        StoreUpgradeStage::Reconcile,
        StoreUpgradeStage::Open,
    ] {
        assert!(
            matches!(
                map_error(dir.path(), stage, io(), false),
                EngineError::StoreRetry(_)
            ),
            "{stage:?}"
        );
    }
    assert!(matches!(
        map_error(dir.path(), StoreUpgradeStage::Restore, io(), false),
        EngineError::RetryableIo(_)
    ));
}

/// The persister's open failing to write (its auto-backup directory) is the
/// retry screen while the open upgrades, and keeps upstream's own mapping in
/// the restore commands; one that read a newer schema stays `StorageTooNew`.
#[test]
fn a_persister_open_that_cannot_write_is_the_retry_screen_only_while_the_open_upgrades() {
    let dir = dw_testutil::private_tempdir();
    let unwritable = || StoreUpgradeError::PersisterOpen {
        dir: dir.path().into(),
        source: Box::new(
            platform_wallet_storage::WalletStorageError::AutoBackupDirUnwritable {
                dir: dir.path().join("backups"),
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            },
        ),
    };
    for stage in [StoreUpgradeStage::Open, StoreUpgradeStage::Prepare] {
        match map_error(dir.path(), stage, unwritable(), false) {
            EngineError::StoreRetry(r) => assert_eq!(r.folder, dir.path(), "{stage:?}"),
            other => panic!("{stage:?}: {other:?}"),
        }
    }
    assert!(!matches!(
        map_error(dir.path(), StoreUpgradeStage::Restore, unwritable(), false),
        EngineError::StoreRetry(_)
    ));
    let newer = StoreUpgradeError::PersisterOpen {
        dir: dir.path().into(),
        source: Box::new(
            platform_wallet_storage::WalletStorageError::SchemaVersionUnsupported {
                found: 99,
                max_supported: 31,
            },
        ),
    };
    assert!(matches!(
        map_error(dir.path(), StoreUpgradeStage::Open, newer, false),
        EngineError::StorageTooNew(_)
    ));
}

/// The way out a refusal of `dir` offers, and whether it has Restore earlier
/// data.
fn way_out(dir: &Path, e: StoreUpgradeError) -> (dw_store_upgrade::copy::WayOut, bool) {
    match map_error(dir, StoreUpgradeStage::Prepare, e, false) {
        EngineError::StoreRefused(r) => (
            r.screen.way_out,
            (r.screen.buttons.iter()).any(|b| b.key == "storeUpgrade.refused.restore"),
        ),
        other => panic!("{other:?}"),
    }
}

/// No backup is claimed without a verified snapshot (98-5): an incomplete
/// or torn `before-upgrade-*` directory reads as no backup, and no screen
/// offers Restore earlier data for it.
#[test]
fn a_refusal_offers_no_restore_without_a_verified_snapshot() {
    use dw_store_upgrade::copy::WayOut;
    let shape = || StoreUpgradeError::ForkStoreShapeMismatch {
        object: "contacts".into(),
    };
    let dir = dw_testutil::private_tempdir();
    assert_eq!(way_out(dir.path(), shape()), (WayOut::Support, false));
    let torn = dir
        .path()
        .join("upgrade-backups/before-upgrade-20261125T000000Z");
    fs::create_dir_all(&torn).unwrap();
    fs::write(
        torn.join("SNAPSHOT-COMPLETE"),
        b"dw-store-upgrade snapshot\nformat 1\n",
    )
    .unwrap();
    assert_eq!(way_out(dir.path(), shape()), (WayOut::Support, false));
}

/// `wrote`: a refusal after this start changed the files (a restore it
/// finished) says Dash Wallet had started changing them, never that it
/// changed nothing.
#[test]
fn a_refusal_after_this_start_wrote_never_says_nothing_changed() {
    let dir = dw_testutil::private_tempdir();
    let unchanged = |wrote| match map_error(
        dir.path(),
        StoreUpgradeStage::Prepare,
        StoreUpgradeError::RetiredPoolWithoutAdopter { rows: 1 },
        wrote,
    ) {
        EngineError::StoreRefused(r) => r.screen.unchanged.key,
        other => panic!("{other:?}"),
    };
    assert_eq!(unchanged(false), "storeUpgrade.refused.keep");
    assert_eq!(unchanged(true), "storeUpgrade.refused.changedByUpgrade");
}

/// Every error with a restore screen, and the state its screen is for.
fn restore_errors() -> Vec<StoreUpgradeError> {
    use StoreUpgradeError as E;
    let mut v: Vec<E> = [
        RefusalCause::MissingBackup,
        RefusalCause::MismatchedBackup,
        RefusalCause::GarbledMarker,
    ]
    .into_iter()
    .map(|cause| E::RestoreRefused { cause })
    .collect();
    v.push(E::RestoreNoSpace { needed: Some(7) });
    v.push(E::RestoreNoSpace { needed: None });
    for cause in [
        IncompleteCause::DiskFull,
        IncompleteCause::PermissionDenied,
        IncompleteCause::FileVanished,
        IncompleteCause::S4OldBuildWrote,
        IncompleteCause::S4OtherLineage,
        IncompleteCause::Other,
    ] {
        for journal_written in [false, true] {
            v.push(E::RestoreIncomplete {
                cause,
                journal_written,
                detail: "x".into(),
            });
        }
    }
    for (cause, journal_written) in [
        (IncompleteCause::HoldsOpen, false),
        (IncompleteCause::HoldsUnchecked, true),
    ] {
        v.push(E::RestoreIncomplete {
            cause,
            journal_written,
            detail: "x".into(),
        });
    }
    v
}

fn state_key(s: RestoreState) -> &'static str {
    match s {
        RestoreState::Refused => "refused",
        RestoreState::NoSpace => "noSpace",
        RestoreState::NotStarted => "notStarted",
        RestoreState::Incomplete => "incomplete",
        RestoreState::Foreign => "foreign",
    }
}

/// Every restore screen (`copy::all_screens`, less the confirm the renderer
/// opens itself) is reached, each as `storage_restore` with the state its
/// keys name: the screen is `copy::restore_screen_for`'s, the foreign
/// lineage's included. Causes are the DTO's.
#[test]
fn every_restore_screen_is_storage_restore_by_its_state() {
    use dw_store_upgrade::copy::{all_screens, restore_confirm, restore_screen_for};
    let dir = dw_testutil::private_tempdir();
    let mut reached = Vec::new();
    for e in restore_errors() {
        let screen = restore_screen_for(&e).expect("a restore screen");
        let detail = format!("{e:?}");
        match map_error(dir.path(), StoreUpgradeStage::Restore, e, false) {
            EngineError::StoreRestore(r) => {
                let state = state_key(r.state);
                assert_eq!(
                    screen.title_key,
                    format!("storeUpgrade.restore.{state}.title"),
                    "{detail}"
                );
                let causes: &[&str] = match r.state {
                    RestoreState::Refused => {
                        &["missingBackup", "mismatchedBackup", "garbledMarker"]
                    }
                    RestoreState::NoSpace => &["diskFull"],
                    RestoreState::Foreign => &["otherLineage", "oldBuildWrote"],
                    RestoreState::NotStarted => &[
                        "diskFull",
                        "permissionDenied",
                        "fileVanished",
                        "other",
                        "shieldedSpendCarriedOver",
                    ],
                    RestoreState::Incomplete => &[
                        "diskFull",
                        "permissionDenied",
                        "fileVanished",
                        "other",
                        "holdsUnchecked",
                    ],
                };
                assert!(causes.contains(&r.cause), "{detail}: {}", r.cause);
                assert_eq!(r.folder, dir.path());
                if !reached.contains(&screen) {
                    reached.push(screen);
                }
            }
            other => panic!("{detail}: {other:?}"),
        }
    }
    let mut every = all_screens();
    every.retain(|s| *s != restore_confirm());
    assert_eq!(reached.len(), every.len());
    for s in every {
        assert!(reached.contains(&s), "{} is never reached", s.title_key);
    }
    assert!(matches!(
        map_error(
            dir.path(),
            StoreUpgradeStage::Restore,
            StoreUpgradeError::RestoreIncomplete {
                cause: IncompleteCause::S4OtherLineage,
                journal_written: true,
                detail: "x".into(),
            },
            false
        ),
        EngineError::StoreRestore(r) if r.state == RestoreState::Foreign && r.cause == "otherLineage"
    ));
}

/// A store the restore step finds held is held until a restart; the
/// persister's own open keeps its retryable `storage_in_use`.
#[test]
fn a_store_the_restore_finds_held_needs_a_restart() {
    let dir = dw_testutil::private_tempdir();
    let held = || StoreUpgradeError::StoreHeld {
        path: dir.path().into(),
    };
    for (stage, retry) in [
        (StoreUpgradeStage::Restore, false),
        (StoreUpgradeStage::Open, true),
    ] {
        match map_error(dir.path(), stage, held(), false) {
            EngineError::StorageInUse { retryable, .. } => {
                assert_eq!(retryable, retry, "{stage:?}")
            }
            other => panic!("{other:?}"),
        }
    }
}

/// Restore earlier data is asked for only with a verified snapshot: with
/// none, or an unverified one, `storage_restore` refused (missingBackup) and
/// nothing is written.
#[test]
fn a_restore_request_without_a_verified_snapshot_is_refused() {
    let dir = dw_testutil::private_tempdir();
    let refused = |dir: &Path| match request_restore(dir) {
        Err(EngineError::StoreRestore(r)) => (r.state, r.cause),
        other => panic!("{other:?}"),
    };
    assert!(!restore_available(dir.path()).unwrap());
    assert_eq!(
        refused(dir.path()),
        (RestoreState::Refused, "missingBackup")
    );
    let torn = dir
        .path()
        .join("upgrade-backups/before-upgrade-20261125T000000Z");
    fs::create_dir_all(&torn).unwrap();
    fs::write(
        torn.join("SNAPSHOT-COMPLETE"),
        b"dw-store-upgrade snapshot\nformat 1\n",
    )
    .unwrap();
    assert!(!restore_available(dir.path()).unwrap());
    assert_eq!(
        refused(dir.path()),
        (RestoreState::Refused, "missingBackup")
    );
    assert_eq!(dw_store_upgrade::pending_restore(dir.path()).unwrap(), None);
}

struct NoEvents;

impl EventSink for NoEvents {
    fn emit(&self, _: EngineEvent) {}
}

pub(crate) fn engine(root: &Path) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: root.to_path_buf(),
            worker_threads: Some(2),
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

pub(crate) fn open(engine: &Engine) -> Result<Arc<crate::NetworkSession>, EngineError> {
    engine.block_on(engine.open_network(
        DashNetwork::Regtest,
        SessionOptions {
            dapi_addresses: vec!["http://127.0.0.1:1".into()],
            quorum_url: Some("http://127.0.0.1:1".into()),
            spv_peers: vec!["127.0.0.1:1".into()],
            ..Default::default()
        },
    ))
}

fn copy_tree(src: &Path, dest: &Path) {
    fs::create_dir(dest).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
    }
}

/// A 0700 data root holding a copy of a released fixture's `regtest`.
pub(crate) fn fixture_root(version: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = dw_testutil::private_tempdir();
    let root = tmp.path().join("data");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../testdata/upgrade")
            .join(version)
            .join("data"),
        &root,
    );
    (tmp, root)
}

/// Q98 98-4: the open's order is instance lock → sweep →
/// run_pending_restore → prepare → reconcile → note_stores_opening → vault
/// → app.sqlite → store repair → persister, for a fork file the reconcile
/// writes. The restore runs before the refusal check (which refuses while
/// one is pending) and before any store opens (after which it refuses). A
/// vault, app.sqlite or store open moved ahead of the reconcile fails here;
/// a write between prepare and reconcile also changes the four-store
/// fingerprint, and the reconcile refuses. The store repair writes
/// app.sqlite, so it follows that open, and wallet.sqlite before the
/// persister holds it.
#[test]
fn the_open_runs_the_store_upgrade_before_any_store_opens() {
    let (_tmp, root) = fixture_root("v0.1.0");
    let engine = engine(&root);
    let session = open(&engine).expect("a v0.1.0 fork file upgrades and opens");
    assert_eq!(
        steps(&root),
        [
            Step::Instance,
            Step::Sweep,
            Step::Restore,
            Step::Prepare,
            Step::Reconcile,
            Step::StoresOpening,
            Step::Vault,
            Step::AppDb,
            Step::StoreRepair,
            Step::Persister,
        ]
    );
    let net = session.data_dir().to_path_buf();
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
    assert!(dw_store_upgrade::latest_snapshot(&net).unwrap().is_some());

    use dw_store_upgrade::copy::WayOut;
    let shape = || StoreUpgradeError::ForkStoreShapeMismatch {
        object: "contacts".into(),
    };
    assert!(restore_available(&net).unwrap());
    assert_eq!(way_out(&net, shape()), (WayOut::Restore, true));
    let snapshot = dw_store_upgrade::latest_snapshot(&net).unwrap().unwrap();
    let torn = snapshot.dir().join(dw_store_upgrade::STORE_FILES[0]);
    fs::write(&torn, b"torn").unwrap();
    assert!(!restore_available(&net).unwrap());
    assert_eq!(way_out(&net, shape()), (WayOut::Unverified, false));

    let fresh = dw_testutil::private_tempdir();
    let engine = self::engine(fresh.path());
    drop(open(&engine).expect("a fresh directory opens"));
    assert_eq!(
        steps(fresh.path()),
        [
            Step::Instance,
            Step::Sweep,
            Step::Restore,
            Step::Prepare,
            Step::StoresOpening,
            Step::Vault,
            Step::AppDb,
            Step::StoreRepair,
            Step::Persister,
        ]
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// A second engine on a root this process already swept shares the
/// instance lock, so it must not sweep: the copy a check of the first engine
/// is using stays.
#[test]
fn a_second_engine_on_a_swept_root_does_not_sweep() {
    let tmp = dw_testutil::private_tempdir();
    let stale = tmp.path().join(".store-upgrade-precheck-stale");
    fs::create_dir(&stale).unwrap();
    let first = engine(tmp.path());
    assert!(
        !stale.exists(),
        "the first engine sweeps a crashed check's copy"
    );
    let running = tmp.path().join(".store-upgrade-precheck-running");
    fs::create_dir(&running).unwrap();
    let second = engine(tmp.path());
    assert!(
        running.exists(),
        "the second engine swept a running check's copy"
    );
    assert_eq!(
        steps(tmp.path()),
        [Step::Instance, Step::Sweep, Step::Instance, Step::Sweep]
    );
    drop(second);
    first.block_on(first.shutdown()).unwrap();
}

const LOCKED_IN: &str = "7b36ef1982f8d7489d60511ddb05fdf29f8b7813e5f98c1c6c5026f74b602dbb";
const LOCKED: &str = "8b5aa901484c37e60c3448b6dc1bfdc27ec0fd5912462ddbd93f0fec2a71b6e6";

/// The 1.0 folder whose payment [`LOCKED`], sent and in no block, has an
/// InstantSend lock: its root, the payment, the lock.
fn folder_with_a_locked_payment(
    verified: bool,
) -> (
    tempfile::TempDir,
    PathBuf,
    dashcore::Transaction,
    dashcore::InstantLock,
) {
    folder_of_release("v1.0.1", LOCKED, verified)
}

/// [`folder_with_a_locked_payment`] of `release`, whose payment `txid` is in no block.
fn folder_of_release(
    release: &str,
    txid: &str,
    verified: bool,
) -> (
    tempfile::TempDir,
    PathBuf,
    dashcore::Transaction,
    dashcore::InstantLock,
) {
    use key_wallet::managed_account::transaction_record::TransactionRecord;
    use key_wallet::transaction_checking::TransactionContext;

    let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
    let txid: dashcore::Txid = txid.parse().unwrap();
    let (tmp, root) = fixture_root(release);
    let conn = rusqlite::Connection::open(root.join("regtest").join("wallet.sqlite")).unwrap();
    let key = rusqlite::params![wallet.0.as_slice(), txid.as_byte_array().as_slice()];
    let config = bincode::config::standard();
    let blob: Vec<u8> = conn
        .query_row(
            "SELECT record_blob FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
            key,
            |r| r.get(0),
        )
        .unwrap();
    let (mut record, _): (TransactionRecord, usize) =
        bincode::serde::decode_from_slice(&blob, config).unwrap();
    let lock = dashcore::InstantLock {
        txid,
        inputs: (record.transaction.input.iter())
            .map(|i| i.previous_output)
            .collect(),
        ..Default::default()
    };
    if verified {
        record.context = TransactionContext::InstantSend(lock.clone());
    }
    conn.execute(
        "UPDATE core_transactions SET record_blob = ?3 WHERE wallet_id = ?1 AND txid = ?2",
        rusqlite::params![
            wallet.0.as_slice(),
            txid.as_byte_array().as_slice(),
            bincode::serde::encode_to_vec(&record, config).unwrap()
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO core_instant_locks (wallet_id, txid, islock_blob, verified) \
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            wallet.0.as_slice(),
            txid.as_byte_array().as_slice(),
            bincode::serde::encode_to_vec(&lock, config).unwrap(),
            verified
        ],
    )
    .unwrap();
    (tmp, root, record.transaction, lock)
}

/// A payment that was InstantSend-locked and in no block when its 1.0 folder
/// was upgraded offline: its lock is not carried over, so it is unconfirmed
/// again, still sent, its coin neither offered nor given back, on every
/// offline start. It can't be abandoned, before its lock comes again or after.
#[test]
fn a_locked_payment_stays_sent_and_waits_for_its_lock_again_after_the_upgrade() {
    use platform_wallet::key_wallet_manager::WalletEvent;

    use crate::history::TxStatusKind;
    use crate::tx_actions::{ActivityRefusal, TxActionRefusal};

    let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
    let (_tmp, root, sent, lock) = folder_with_a_locked_payment(true);
    let (txid, spent) = (sent.txid(), lock.inputs.clone());

    let engine = engine(&root);
    let mut session = open(&engine).expect("the 1.0 folder upgrades and opens");
    for start in 1..=2 {
        if start == 2 {
            drop(session);
            assert!(
                engine
                    .block_on(engine.close_network(DashNetwork::Regtest))
                    .unwrap()
            );
            session = open(&engine).expect("the second start");
        }
        let filter = crate::CoinFilter {
            include_locked: true,
            fully_mixed_only: false,
            min_confirmations: None,
        };
        let coins = engine.block_on(session.utxos(wallet, filter)).unwrap();
        assert!(
            coins.iter().all(|c| !spent.contains(&c.outpoint)),
            "start {start}: a coin it spent is offered: {coins:?}"
        );
        let own_change = coins.iter().find(|c| c.outpoint.txid == txid);
        assert!(
            own_change.is_some_and(|c| !c.spendable),
            "start {start}: its change waits: {own_change:?}"
        );
        let detail = (engine.block_on(session.tx_detail(wallet, LOCKED.into()))).unwrap();
        assert_eq!(detail.status.kind, TxStatusKind::Unconfirmed);
        assert!(!detail.status.instant_locked, "start {start}");

        let refused = engine.block_on(session.abandon_transaction(wallet, txid));
        assert!(
            matches!(refused, Err(EngineError::SpvNotRunning)),
            "start {start}: offline: {refused:?}"
        );
    }

    let abandon = || {
        (engine.block_on(session.activity_exits(wallet, txid, true, 1)))
            .unwrap()
            .unwrap()
            .abandon
    };
    let refusal = |r| Some(ActivityRefusal::Tx(r));
    let waits = || {
        engine
            .block_on(session.tx_detail_extras(wallet, txid))
            .unwrap()
            .lock_awaited
    };
    assert_eq!(
        abandon(),
        refusal(TxActionRefusal::LockAwaited),
        "connected, before its lock comes again"
    );
    assert!(waits());
    let manager = session.manager().unwrap();
    let refused = engine.block_on({
        let (s, m) = (session.clone(), manager.clone());
        async move { s.abandon_inner(&m, wallet, txid).await }
    });
    assert!(
        matches!(
            refused,
            Err(EngineError::TxActionRefused(TxActionRefusal::InstantLocked))
        ),
        "{refused:?}"
    );
    assert!(waits_for_its_lock(&session, wallet));
    let (balance, account_balances) = engine.block_on(async move {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = &wm.get_wallet_info(&wallet.0).unwrap().core_wallet;
        (info.balance(), info.account_balances())
    });
    (session.hub).apply_wallet_event(&WalletEvent::TransactionInstantLocked {
        wallet_id: wallet.0,
        txid,
        instant_lock: lock,
        balance,
        account_balances,
    });
    assert_eq!(
        abandon(),
        refusal(TxActionRefusal::InstantLocked),
        "its lock came again"
    );
    assert!(!waits());
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
}

/// The change of a payment that waits for its lock again after the upgrade, kept or given up
/// before, is out of the total until that lock is heard.
#[test]
fn the_change_of_a_payment_that_waits_for_its_lock_is_pending_after_the_upgrade() {
    use platform_wallet::key_wallet_manager::WalletEvent;

    let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
    for given_up in [false, true] {
        let (_tmp, root, sent, lock) = folder_with_a_locked_payment(true);
        if given_up {
            let app = rusqlite::Connection::open(root.join("regtest").join("app.sqlite")).unwrap();
            app.execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)",
                [
                    wallet.to_string(),
                    format!("abandoned:{}", sent.txid()),
                    dashcore::consensus::encode::serialize_hex(&sent),
                ],
            )
            .unwrap();
        }
        let engine = engine(&root);
        let session = open(&engine).expect("the 1.0 folder upgrades and opens");
        let shown = || {
            session.hub.settle_rereads();
            let b = session.balances(&wallet).unwrap().unwrap();
            (b.total, b.withheld)
        };
        let (rest, change) = (200_000_000, 59_977_400);
        assert_eq!(shown(), (rest, change), "given up: {given_up}");
        let manager = session.manager().unwrap();
        let (balance, account_balances) = engine.block_on(async move {
            use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = &wm.get_wallet_info(&wallet.0).unwrap().core_wallet;
            (info.balance(), info.account_balances())
        });
        (session.hub).apply_wallet_event(&WalletEvent::TransactionInstantLocked {
            wallet_id: wallet.0,
            txid: sent.txid(),
            instant_lock: lock,
            balance,
            account_balances,
        });
        assert_eq!(shown(), (rest + change, 0), "given up: {given_up}");
        drop(session);
        engine.block_on(engine.shutdown()).unwrap();
    }
}

/// Whether the settings still name [`LOCKED`] as waiting for its lock.
fn waits_for_its_lock(session: &crate::session::NetworkSession, wallet: crate::WalletId) -> bool {
    let db = Arc::clone(&session.live().unwrap().appdb);
    let txid: dashcore::Txid = LOCKED.parse().unwrap();
    crate::dropped_locks::awaited(&db, wallet)
        .unwrap()
        .contains(&txid)
}

/// The payments that wait for their lock again are those with a verified one
/// that no ChainLocked block has.
#[test]
fn only_a_verified_lock_on_an_unsettled_payment_is_waited_for() {
    let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
    let txid: dashcore::Txid = LOCKED.parse().unwrap();
    let mark = |net: &Path| {
        let app = rusqlite::Connection::open(net.join("app.sqlite")).unwrap();
        app.execute(
            "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, '')",
            [
                wallet.to_string(),
                format!("{}{txid}", crate::fork_marks::FORK_MARK_PREFIX),
            ],
        )
        .unwrap();
    };
    for (name, verified, height, forked, waits) in [
        ("out of a block", true, None, false, true),
        ("unverified", false, None, false, false),
        ("above the ChainLock", true, Some(101), false, true),
        ("under the ChainLock", true, Some(100), false, false),
        ("in a replaced block", true, Some(100), true, true),
    ] {
        let (_tmp, root, ..) = folder_with_a_locked_payment(verified);
        let net = root.join("regtest");
        let conn = rusqlite::Connection::open(net.join("wallet.sqlite")).unwrap();
        conn.execute(
            "UPDATE core_transactions SET height = ?3 WHERE wallet_id = ?1 AND txid = ?2",
            rusqlite::params![wallet.0.as_slice(), txid.as_byte_array().as_slice(), height],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO core_sync_state (wallet_id, chainlock_height) VALUES (?1, 100) \
             ON CONFLICT (wallet_id) DO UPDATE SET chainlock_height = 100",
            [wallet.0.as_slice()],
        )
        .unwrap();
        drop(conn);
        if forked {
            mark(&net);
        }
        let app = dw_appdb::AppDb::open(&net.join("app.sqlite")).unwrap();
        crate::dropped_locks::note(&net, &app).unwrap();
        let awaited = crate::dropped_locks::awaited(&app, wallet).unwrap();
        assert_eq!(awaited.contains(&txid), waits, "{name}");
    }
}

/// The library failing to open the store it was just upgraded for: the
/// screen offers the backup, which checks out, and the restore commands run.
/// A failure the next start gets past keeps its own answer, and so does one
/// in a folder this start did not upgrade.
#[test]
fn a_failed_open_right_after_the_upgrade_offers_the_backup() {
    use dw_store_upgrade::copy::WayOut;
    use platform_wallet_storage::WalletStorageError as W;
    let (_tmp, root) = fixture_root("v1.0.1");
    let net = root.join("regtest");
    let failed = |source: W| {
        map_error(
            &net,
            StoreUpgradeStage::Open,
            StoreUpgradeError::PersisterOpen {
                dir: net.clone(),
                source: Box::new(source),
            },
            false,
        )
    };
    let _engine = engine(&root);
    let lasting = || W::SchemaHistoryMissing;
    assert!(matches!(failed(lasting()), EngineError::Storage(_)));

    prepare_and_reconcile(&net, &persister_config(&net)).unwrap();
    let EngineError::StoreRefused(refused) = failed(lasting()) else {
        panic!("no screen");
    };
    assert_eq!(refused.screen.way_out, WayOut::Restore);
    assert_eq!(
        refused.screen.unchanged.key,
        "storeUpgrade.refused.changedByUpgrade"
    );
    assert_eq!(
        (refused.cause, refused.stage),
        ("PersisterOpen", StoreUpgradeStage::Open)
    );
    request_restore(&net).unwrap();
    cancel_restore(&net).unwrap();

    assert!(matches!(
        failed(W::BackupDestinationExists { path: net.clone() }),
        EngineError::RetryableIo(_)
    ));
    assert!(matches!(
        failed(W::SchemaVersionUnsupported {
            found: 99,
            max_supported: 36
        }),
        EngineError::StorageTooNew(_)
    ));
    let busy = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY);
    assert!(matches!(
        failed(W::Sqlite(rusqlite::Error::SqliteFailure(busy, None))),
        EngineError::Storage(_)
    ));
}

/// A payment abandoned in 1.0 that the network locked afterwards, in no block
/// when the folder was upgraded: the lock goes with the upgrade, but the load
/// doesn't finish the abandon. The payment stays sent, its coins are not
/// offered, and it can be abandoned again only when the lock was unverified.
#[test]
fn an_abandoned_payment_the_network_locked_stays_sent_through_the_upgrade() {
    use crate::tx_actions::{ActivityRefusal, TxActionRefusal};

    for verified in [true, false] {
        let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
        let (_tmp, root, sent, lock) = folder_with_a_locked_payment(verified);
        let (txid, spent) = (sent.txid(), lock.inputs);
        let scope = wallet.to_string();
        let marks = [
            (
                format!("abandoned:{txid}"),
                dashcore::consensus::encode::serialize_hex(&sent),
            ),
            (format!("abandon_release:{txid}"), {
                let coins: Vec<String> = spent.iter().map(ToString::to_string).collect();
                coins.join(",")
            }),
        ];
        let app = rusqlite::Connection::open(root.join("regtest").join("app.sqlite")).unwrap();
        for (key, value) in &marks {
            app.execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)",
                [&scope, key, value],
            )
            .unwrap();
        }
        drop(app);

        let engine = engine(&root);
        let mut session = open(&engine).expect("the 1.0 folder upgrades and opens");
        for start in 1..=2 {
            let case = format!("verified {verified}, start {start}");
            if start == 2 {
                drop(session);
                assert!(
                    engine
                        .block_on(engine.close_network(DashNetwork::Regtest))
                        .unwrap()
                );
                session = open(&engine).expect("the second start");
            }
            let filter = crate::CoinFilter {
                include_locked: true,
                fully_mixed_only: false,
                min_confirmations: None,
            };
            let coins = engine.block_on(session.utxos(wallet, filter)).unwrap();
            assert!(
                coins.iter().all(|c| !spent.contains(&c.outpoint)),
                "{case}: a coin it spent is offered: {coins:?}"
            );
            let detail = (engine.block_on(session.tx_detail(wallet, LOCKED.into()))).unwrap();
            assert_eq!(
                detail.status.kind,
                crate::history::TxStatusKind::Unconfirmed,
                "{case}"
            );
            let db = Arc::clone(&session.live().unwrap().appdb);
            for prefix in ["abandoned:", "abandon_release:", "dropped_lock:"] {
                let left = db.settings_with_prefix_lossy(&scope, prefix).unwrap();
                assert!(
                    left.iter().all(|(key, _)| !key.ends_with(LOCKED)),
                    "{case}: {left:?}"
                );
            }
            let exits = (engine.block_on(session.activity_exits(wallet, txid, true, 1)))
                .unwrap()
                .unwrap();
            let locked = ActivityRefusal::Tx(TxActionRefusal::LockAwaited);
            assert_eq!(exits.abandon, verified.then_some(locked), "{case}");
            assert_eq!(waits_for_its_lock(&session, wallet), verified, "{case}");
        }
        drop(session);
        engine.block_on(engine.shutdown()).unwrap();
    }
}

/// Two stopped payments out of a block, in one 1.0.3 folder: one with an InstantSend lock the
/// app verified, one with a lock it did not. The upgrade drops both locks, so neither counts
/// as settled by the network, on every start; the verified one waits for its lock. Once the
/// network's lock of one is heard, that one is settled and the other is not.
#[test]
fn an_unverified_lock_settles_nothing_after_the_upgrade() {
    use key_wallet::managed_account::transaction_record::TransactionRecord;
    use key_wallet::transaction_checking::TransactionContext;

    let wallet: crate::WalletId = LOCKED_IN.parse().unwrap();
    const UNLOCKED: &str = "e2ac91d9f5637dfc6e1264170f286aefd7701e108590058a67e908250e84c509";
    let (_tmp, root, sent, mut lock) = folder_of_release("v1.0.3-rc.1", UNLOCKED, false);
    let unverified = sent.txid();
    let net = root.join("regtest");
    let conn = rusqlite::Connection::open(net.join("wallet.sqlite")).unwrap();
    let config = bincode::config::standard();
    let key = rusqlite::params![wallet.0.as_slice(), unverified.as_byte_array().as_slice()];
    let blob: Vec<u8> = conn
        .query_row(
            "SELECT record_blob FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
            key,
            |r| r.get(0),
        )
        .unwrap();
    let (mut record, _): (TransactionRecord, usize) =
        bincode::serde::decode_from_slice(&blob, config).unwrap();
    let coin = dashcore::OutPoint::new(dashcore::Txid::from_byte_array([7; 32]), 0);
    record.transaction.input[0].previous_output = coin;
    let verified = record.transaction.txid();
    record.txid = verified;
    (lock.txid, lock.inputs) = (verified, vec![coin]);
    record.context = TransactionContext::InstantSend(lock.clone());
    conn.execute_batch(
        "CREATE TEMP TABLE copied AS SELECT * FROM core_transactions; DELETE FROM copied;",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO copied SELECT * FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
        key,
    )
    .unwrap();
    conn.execute(
        "UPDATE copied SET txid = ?1, record_blob = ?2",
        rusqlite::params![
            verified.as_byte_array().as_slice(),
            bincode::serde::encode_to_vec(&record, config).unwrap()
        ],
    )
    .unwrap();
    conn.execute_batch("INSERT INTO core_transactions SELECT * FROM copied;")
        .unwrap();
    conn.execute(
        "INSERT INTO core_instant_locks (wallet_id, txid, islock_blob, verified) \
         VALUES (?1, ?2, ?3, 1)",
        rusqlite::params![
            wallet.0.as_slice(),
            verified.as_byte_array().as_slice(),
            bincode::serde::encode_to_vec(&lock, config).unwrap()
        ],
    )
    .unwrap();
    drop(conn);
    let app = rusqlite::Connection::open(net.join("app.sqlite")).unwrap();
    for tx in [&sent, &record.transaction] {
        app.execute(
            "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)",
            [
                wallet.to_string(),
                format!("abandoned:{}", tx.txid()),
                dashcore::consensus::encode::serialize_hex(tx),
            ],
        )
        .unwrap();
    }
    drop(app);

    let engine = engine(&root);
    let mut session = open(&engine).expect("the 1.0.3 folder upgrades and opens");
    let settled = |session: &crate::session::NetworkSession| {
        [unverified, verified].map(|txid| engine.block_on(session.network_settled(wallet, txid)))
    };
    for start in 1..=2 {
        if start == 2 {
            drop(session);
            let closed = engine.block_on(engine.close_network(DashNetwork::Regtest));
            assert!(closed.unwrap());
            session = open(&engine).expect("the second start");
        }
        for txid in [unverified, verified] {
            let listed = session.hub.history.get(&wallet, &txid);
            assert!(listed.is_some(), "start {start}: {txid} is listed");
        }
        assert_eq!(settled(&session), [false, false], "start {start}");
        let db = Arc::clone(&session.live().unwrap().appdb);
        let awaited = crate::dropped_locks::awaited(&db, wallet).unwrap();
        assert_eq!(awaited, [verified].into(), "start {start}");
        let locks: i64 = rusqlite::Connection::open(net.join("wallet.sqlite"))
            .unwrap()
            .query_row("SELECT count(*) FROM core_instant_locks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(locks, 0, "start {start}");
    }
    let heard = |h: &mut crate::history::WalletHistory| h.session_locks.insert(verified);
    assert!(session.hub.history.with_wallet(wallet, heard));
    assert_eq!(settled(&session), [false, true]);
    drop(session);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A damaged file is refused before anything is written, its header damaged or a
/// page inside, with the log a killed app leaves as without. Setting up anew
/// keeps the file and its log as they are.
#[test]
fn a_damaged_wallet_file_and_its_log_are_refused_and_kept_unchanged() {
    use dw_store_upgrade::copy::WayOut;
    for what in ["header", "table", "index"] {
        for logged in [false, true] {
            let at = format!("{what}, log {logged}");
            let tmp = dw_testutil::private_tempdir();
            let net = tmp.path().join("regtest");
            let (wallet, log) = (net.join("wallet.sqlite"), net.join("wallet.sqlite-wal"));
            let app = engine(tmp.path());
            drop(open(&app).unwrap());
            app.block_on(app.shutdown()).unwrap();
            drop(app);

            let conn = rusqlite::Connection::open(&wallet).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA wal_checkpoint(TRUNCATE); \
                 UPDATE refinery_schema_history SET applied_on = '2001-02-03T04:05:06Z' WHERE version = 1",
            )
            .unwrap();
            let held = fs::read(&log).unwrap();
            assert!(!held.is_empty());
            let mut bytes = fs::read(&wallet).unwrap();
            if what == "header" {
                bytes[..23].copy_from_slice(b"not a database any more");
            } else {
                let page: i64 = conn
                    .query_row(
                        "SELECT rootpage FROM sqlite_master WHERE type = ?1 AND rootpage > 0 \
                         AND tbl_name NOT LIKE '%schema_history%' ORDER BY rootpage LIMIT 1",
                        [what],
                        |r| r.get(0),
                    )
                    .unwrap();
                let end = usize::try_from(page).unwrap() * 4096;
                bytes[end - 4096..end].fill(0x5a);
            }
            drop(conn);
            fs::write(&wallet, &bytes).unwrap();
            if logged {
                fs::write(&log, &held).unwrap();
            }

            let unchanged = || {
                assert!(fs::read(&wallet).unwrap() == bytes, "{at}: the old file");
                let left = logged.then(|| held.clone());
                assert!(fs::read(&log).ok() == left, "{at}: the old log");
            };
            let app = engine(tmp.path());
            for _ in 0..2 {
                match open(&app).map(drop) {
                    Err(EngineError::StoreRefused(r)) => {
                        assert_eq!(r.screen.way_out, WayOut::Damaged, "{at}: {r:?}");
                    }
                    other => panic!("{at}: {other:?}"),
                }
                unchanged();
            }
            let fresh = app
                .block_on(app.recover_in_fresh_folder(DashNetwork::Regtest))
                .unwrap();
            assert_ne!(fresh, net);
            drop(open(&app).unwrap());
            app.block_on(app.shutdown()).unwrap();
            unchanged();
        }
    }
}
