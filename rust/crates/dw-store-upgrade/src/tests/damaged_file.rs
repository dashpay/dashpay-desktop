//! What the check says of a `wallet.sqlite` or a log that is damaged: with
//! the log a killed app leaves beside the file, as without it. It changes
//! neither file.

use super::copy_table::{assert_damaged_screen, damage_header};
use super::review_fixes::hot_wal;
use super::*;
use crate::copy::ProvedState;
use crate::error::StoreUpgradeError;
use crate::precheck::{Precheck, classify_file, finding, precheck_locked_with, precheck_with};
use crate::sql::{integrity_ok, open_existing, open_immutable};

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

fn stores() -> [(&'static str, Fixture); 2] {
    [("v0.1.0", fixture("v0.1.0")), ("current", current())]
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

/// Overwrites the first page of one table, or of one index, that no check of
/// the schema reads.
fn damage_page(f: &Fixture, kind: &str) {
    let page: i64 = Connection::open(f.wallet())
        .unwrap()
        .query_row(
            "SELECT rootpage FROM sqlite_master WHERE type = ?1 AND rootpage > 0 \
             AND tbl_name NOT LIKE '%schema_history%' ORDER BY rootpage LIMIT 1",
            [kind],
            |r| r.get(0),
        )
        .unwrap();
    let mut bytes = fs::read(f.wallet()).unwrap();
    let end = usize::try_from(page).unwrap() * 4096;
    bytes[end - 4096..end].fill(0x5a);
    fs::write(f.wallet(), bytes).unwrap();
}

#[test]
fn a_page_damaged_inside_the_file_is_refused_with_its_log_as_without() {
    for with_log in [false, true] {
        for kind in ["table", "index"] {
            for (name, f) in stores() {
                damage_page(&f, kind);
                if with_log {
                    hot_wal(&f, ONE_ROW);
                }
                assert_damaged(&f, &format!("{name}, {kind}, log {with_log}"));
            }
        }
    }
}

/// Upstream opens a file without a schema history unasked, so it is not asked
/// about here either.
#[test]
fn a_file_without_a_schema_history_is_not_read_through() {
    let f = current();
    fs::remove_file(f.wallet()).unwrap();
    exec(
        &f.wallet(),
        "CREATE TABLE other (a TEXT); INSERT INTO other VALUES ('x')",
    );
    damage_page(&f, "table");
    assert!(!integrity_ok(&open_immutable(&f.wallet()).unwrap()).unwrap_or(false));
    assert!(matches!(checked(&f).unwrap(), Precheck::NotForked));
}

/// SQLite reports a page it could not read as a line of its answer, in one row
/// with the lines that follow from it.
#[test]
fn what_the_machine_could_not_read_is_no_damage() {
    use rusqlite::ffi;
    let row = |line: &str| {
        vec![format!(
            "*** in database main ***\n{line}\nPage 12: never used"
        )]
    };
    let unread = |code| {
        row(&format!(
            "Tree 8 page 9: unable to get the page. error code={code}"
        ))
    };
    for code in [
        ffi::SQLITE_IOERR,
        ffi::SQLITE_IOERR_READ,
        ffi::SQLITE_NOMEM,
        ffi::SQLITE_FULL,
        ffi::SQLITE_BUSY,
        ffi::SQLITE_PERM,
        ffi::SQLITE_CANTOPEN,
        ffi::SQLITE_INTERRUPT,
    ] {
        assert_eq!(finding(Ok(unread(code))), None, "{code}");
        let failed = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
        assert_eq!(finding(Err(failed)), None, "{code}");
    }
    assert_eq!(finding(Ok(row("Freelist: failed to get page 7"))), None);
    for code in [ffi::SQLITE_CORRUPT, ffi::SQLITE_NOTADB] {
        assert!(finding(Ok(unread(code))).is_some(), "{code}");
        let failed = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
        assert!(finding(Err(failed)).is_some(), "{code}");
    }
    assert!(finding(Ok(row("Tree 8 page 9 cell 0: invalid page number 977"))).is_some());
    assert_eq!(finding(Ok(vec!["ok".into()])), None);
}

/// Damage anywhere behind the header's page: a file that upstream still opens is
/// never refused, and one that SQLite finds damaged always is.
#[test]
fn a_file_that_opens_is_not_refused_whatever_random_damage_it_has() {
    let f = current();
    let whole = fs::read(f.wallet()).unwrap();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    let (mut refused, mut opened) = (0, 0);
    for i in 0..200 {
        for side in ["-wal", "-shm"] {
            let _ = fs::remove_file(f.net.join(format!("wallet.sqlite{side}")));
        }
        let mut bytes = whole.clone();
        let at = 4096 + below(bytes.len() - 4096 - 16);
        match i % 4 {
            0 => bytes[at / 4096 * 4096..][..4096].fill(0),
            1 => bytes[at..at + 16].fill_with(|| below(256) as u8),
            2 => bytes[at] ^= 1 << below(8),
            _ => bytes.truncate(at / 4096 * 4096),
        }
        fs::write(f.wallet(), &bytes).unwrap();
        let sound = integrity_ok(&open_immutable(&f.wallet()).unwrap()).unwrap_or(false);
        let damaged = matches!(checked(&f), Ok(Precheck::Refuse { .. }));
        let opens = SqlitePersister::open(config(&f.net)).is_ok();
        assert!(!(opens && damaged), "damage {i} at {at} opens");
        assert!(sound || damaged, "damage {i} at {at} is not refused");
        opened += usize::from(opens);
        refused += usize::from(damaged);
    }
    assert!(
        refused > 20 && opened > 20,
        "{refused} refused, {opened} opened"
    );
}
