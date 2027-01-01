//! What the check says of a `wallet.sqlite` or a log that is damaged: with
//! the log a killed app leaves beside the file, as without it. It changes
//! neither file.

use super::copy_table::{assert_damaged_screen, damage_header};
use super::review_fixes::hot_wal;
use super::*;
use crate::copy::ProvedState;
use crate::error::StoreUpgradeError;
use crate::precheck::{Precheck, classify_file, precheck_locked_with, precheck_with};
use crate::sql::open_existing;

/// Writes to one table's page and no other: never to page 1, the file's header.
const ONE_ROW: &str = "UPDATE refinery_schema_history SET applied_on = '2001-02-03T04:05:06Z' \
    WHERE version = (SELECT MIN(version) FROM refinery_schema_history)";
const IN_THE_LOG: &str = "2001-02-03T04:05:06Z";

fn current() -> Fixture {
    let tmp = private_tempdir();
    let root = tmp.path().join("data");
    let net = root.join("regtest");
    crate::fsx::create_private_dir(&root).unwrap();
    crate::fsx::create_private_dir(&net).unwrap();
    fs::copy(fresh_store().1, net.join("wallet.sqlite")).unwrap();
    Fixture {
        _tmp: tmp,
        root,
        net,
    }
}

fn stores() -> [(&'static str, Fixture); 3] {
    [
        ("v0.1.0", fixture("v0.1.0")),
        ("v1.0.1", fixture("v1.0.1")),
        ("current", current()),
    ]
}

fn log(f: &Fixture) -> PathBuf {
    f.net.join("wallet.sqlite-wal")
}

fn checked(f: &Fixture) -> crate::Result<Precheck> {
    let before = tree(&f.root);
    let found = match precheck_with(&f.net, build()) {
        Ok(Precheck::NeedsLockedCheck) => precheck_locked_with(&f.net, build()),
        found => found,
    };
    assert_eq!(tree(&f.root), before, "the check changed a file");
    found
}

fn assert_damaged(f: &Fixture, at: &str) {
    for _ in 0..2 {
        match checked(f) {
            Ok(Precheck::Refuse { reason }) => {
                assert!(
                    matches!(&reason, StoreUpgradeError::SnapshotSourceDamaged { store, .. } if store == "wallet.sqlite"),
                    "{at}: {reason:?}"
                );
                assert_damaged_screen(&reason, ProvedState::read(&f.net, false));
            }
            other => panic!("{at}: {other:?}"),
        }
    }
}

fn assert_opens(f: &Fixture, at: &str) {
    assert!(
        matches!(checked(f), Ok(Precheck::NotForked | Precheck::Fork { .. })),
        "{at}: {:?}",
        checked(f)
    );
}

fn first_applied(f: &Fixture) -> String {
    Connection::open(f.wallet())
        .unwrap()
        .query_row(
            "SELECT applied_on FROM refinery_schema_history ORDER BY version LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn a_damaged_file_is_refused_with_its_log_as_without() {
    for with_log in [false, true] {
        for (name, f) in stores() {
            let at = format!("{name}, log {with_log}");
            if with_log {
                hot_wal(&f, ONE_ROW);
            }
            damage_header(&f, "wallet.sqlite");
            assert_damaged(&f, &format!("{at}, no database"));
        }
        for (name, f) in stores() {
            if with_log {
                hot_wal(&f, ONE_ROW);
            }
            let mut bytes = fs::read(f.wallet()).unwrap();
            bytes[100..4096].fill(0x5a);
            fs::write(f.wallet(), bytes).unwrap();
            assert_damaged(&f, &format!("{name}, log {with_log}, corrupt"));
        }
    }
}

/// A release 1.0 store with the log its killed app left: its last payment.
#[test]
fn a_damaged_1_0_file_is_refused_with_the_log_of_a_payment() {
    let f = fixture("v1.0.1");
    let killed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/release-1.0")
        .join("v1.0.1-killed.sqlite-wal");
    fs::copy(killed, log(&f)).unwrap();
    assert!(matches!(
        precheck_with(&f.net, build()),
        Ok(Precheck::NeedsLockedCheck)
    ));
    assert!(matches!(checked(&f), Ok(Precheck::Fork { .. })));
    damage_header(&f, "wallet.sqlite");
    assert_damaged(&f, "v1.0.1, killed");
}

#[test]
fn a_file_whose_log_holds_its_damaged_page_opens() {
    let f = current();
    hot_wal(&f, "CREATE TABLE from_the_log (a INTEGER)");
    damage_header(&f, "wallet.sqlite");
    assert_opens(&f, "the log holds page 1");
}

#[test]
fn a_whole_file_opens_with_what_its_log_holds() {
    for (name, f) in stores() {
        hot_wal(&f, ONE_ROW);
        assert_opens(&f, name);
        assert_eq!(first_applied(&f), IN_THE_LOG, "{name}");
    }
}

/// SQLite reads a log up to its first frame that doesn't check out.
#[test]
fn a_whole_file_opens_when_its_log_is_damaged_or_cut_short() {
    for (name, f) in stores() {
        hot_wal(&f, ONE_ROW);
        let whole = fs::read(log(&f)).unwrap();
        let mut header = whole.clone();
        header[..32].fill(0x5a);
        let mut frame = whole.clone();
        frame[32 + 24 + 100] ^= 0xff;
        for (what, bytes) in [
            ("its header damaged", header),
            ("a frame damaged", frame),
            ("cut in a frame", whole[..whole.len() - 1000].to_vec()),
            ("cut in its header", whole[..20].to_vec()),
        ] {
            fs::write(log(&f), bytes).unwrap();
            assert_opens(&f, &format!("{name}, {what}"));
        }
        assert_ne!(first_applied(&f), IN_THE_LOG, "{name}");
    }
}

#[test]
fn a_log_without_its_file_is_no_damaged_file() {
    let f = current();
    hot_wal(&f, ONE_ROW);
    fs::remove_file(f.wallet()).unwrap();
    assert!(matches!(checked(&f).unwrap(), Precheck::NotForked));
}

/// `code` from the open of a whole file is today's error, which offers Try
/// again, and the next check opens the file.
fn assert_tries_again(code: i32) {
    let f = current();
    hot_wal(&f, ONE_ROW);
    let failed = Err(rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(code),
        None,
    ));
    let err = classify_file("open the wallet.sqlite copy", failed, build()).unwrap_err();
    assert!(
        matches!(err, StoreUpgradeError::Sqlite { .. }) && !err.is_refusal(),
        "{err:?}"
    );
    assert_opens(&f, "the next check");
}

#[test]
fn a_busy_file_is_no_damaged_file() {
    assert_tries_again(rusqlite::ffi::SQLITE_BUSY);
}

#[test]
fn a_full_disk_is_no_damaged_file() {
    assert_tries_again(rusqlite::ffi::SQLITE_FULL);
}

#[test]
fn an_io_error_that_passes_is_no_damaged_file() {
    assert_tries_again(rusqlite::ffi::SQLITE_IOERR);
}

#[test]
fn a_file_another_app_holds_locked_is_no_damaged_file() {
    for (name, f) in stores() {
        hot_wal(&f, ONE_ROW);
        let other = open_existing(&f.wallet()).unwrap();
        other
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE")
            .unwrap();
        #[cfg(unix)]
        assert_opens(&f, name);
        #[cfg(not(unix))]
        match precheck_locked_with(&f.net, build()) {
            Ok(Precheck::NotForked | Precheck::Fork { .. }) => {}
            Err(e) if !e.is_refusal() => {}
            other => panic!("{name}: {other:?}"),
        }
        drop(other);
        assert_opens(&f, name);
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_may_not_be_read_is_no_damaged_file() {
    use std::os::unix::fs::PermissionsExt;
    let set = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    for (name, f) in stores() {
        hot_wal(&f, ONE_ROW);
        for path in [f.wallet(), log(&f)] {
            set(&path, 0o000);
            if fs::File::open(&path).is_ok() {
                eprintln!("skipped: this process can read a mode-000 file");
                return;
            }
            let found = precheck_locked_with(&f.net, build());
            set(&path, 0o600);
            let err = found.unwrap_err();
            assert!(
                matches!(&err, StoreUpgradeError::Io { source, .. }
                    if source.kind() == std::io::ErrorKind::PermissionDenied)
                    && !err.is_refusal(),
                "{name}: {err:?}"
            );
            assert_opens(&f, name);
        }
    }
}
