//! What the check says of a `wallet.sqlite` or a log that is damaged: with
//! the log a killed app leaves beside the file, as without it. It changes
//! neither file.

use super::copy_table::{assert_damaged_screen, damage_header};
use super::review_fixes::hot_wal;
use super::*;
use crate::classify::Classification;
use crate::copy::ProvedState;
use crate::error::StoreUpgradeError;
use crate::precheck::{
    Precheck, READ_IN_ORDER, classify_file, finding, precheck_locked_with, precheck_with,
};
use crate::sql::{integrity_ok, integrity_report, open_existing, open_immutable};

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

/// A rule is the file's own, also one that this version doesn't know: a row that keeps it is
/// no damage, and one that breaks it is. A log beside the file has the check see both.
#[test]
fn a_rule_of_another_version_is_no_damage() {
    for keeps in [true, false] {
        let f = current();
        let word = if keeps { "new-word" } else { "no-such-word" };
        hot_wal(
            &f,
            &format!(
                "PRAGMA ignore_check_constraints = ON;
                 ALTER TABLE wallets ADD COLUMN later TEXT CHECK (later IN ('new-word'));
                 INSERT INTO wallets (wallet_id, network, birth_height, later)
                 VALUES (zeroblob(32), 'regtest', 0, '{word}')"
            ),
        );
        assert!(log(&f).is_file());
        if keeps {
            assert_opens(&f, word);
        } else {
            assert_damaged(&f, word);
        }
    }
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
    let err = classify_file("open the wallet.sqlite copy", failed, build(), None).unwrap_err();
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

/// The read before the checks says nothing: where it fails, they answer as
/// without it.
#[test]
fn a_file_that_can_not_be_read_in_order_is_checked_all_the_same() {
    let missing = PathBuf::from("nowhere").join("wallet.sqlite");
    for damage in [false, true] {
        let f = current();
        if damage {
            damage_page(&f, "table");
        }
        let folder = f.net.clone();
        for first in [None, Some(&*missing), Some(&*folder), Some(&*f.wallet())] {
            let found = classify_file("open", open_immutable(&f.wallet()), build(), first);
            let refused = matches!(found.unwrap(), Classification::Refuse(_));
            assert_eq!(refused, damage, "{first:?}");
        }
    }
}

/// Only this process's first look at a folder reads the file in order: not one
/// after an earlier check, nor one after a store that was open there. What the
/// check says stays the same.
#[test]
fn only_the_first_look_at_a_folder_reads_its_file_in_order() {
    let reads = |f: &Fixture, at: &str| {
        let before = READ_IN_ORDER.get();
        assert!(matches!(checked(f), Ok(Precheck::NotForked)), "{at}");
        READ_IN_ORDER.get() - before
    };
    let f = current();
    assert_eq!(reads(&f, "first"), 1);
    assert_eq!(reads(&f, "again"), 0);
    drop(PersisterOpened::open(config(&f.net)).unwrap());
    assert_eq!(reads(&f, "after a store"), 0);

    let other = current();
    drop(PersisterOpened::open(config(&other.net)).unwrap());
    assert_eq!(reads(&other, "opened unchecked"), 0);
    damage_page(&other, "table");
    assert_damaged(&other, "damaged since");

    let damaged = current();
    damage_page(&damaged, "table");
    let before = READ_IN_ORDER.get();
    assert_damaged(&damaged, "damaged");
    assert_eq!(READ_IN_ORDER.get() - before, 1);
}

/// A `wallet.sqlite` that is a link is not read in order, and is checked as it
/// was: what it links to, whole or damaged.
#[cfg(unix)]
#[test]
fn a_linked_file_is_not_read_in_order() {
    for damage in [false, true] {
        let f = current();
        if damage {
            damage_page(&f, "table");
        }
        let target = f.root.join("elsewhere.sqlite");
        fs::rename(f.wallet(), &target).unwrap();
        std::os::unix::fs::symlink(&target, f.wallet()).unwrap();
        let before = READ_IN_ORDER.get();
        match damage {
            true => assert_damaged(&f, "linked"),
            false => assert!(matches!(checked(&f), Ok(Precheck::NotForked))),
        }
        assert_eq!(READ_IN_ORDER.get(), before, "damage {damage}");
    }
}

/// Nor is anything that is no file, which could keep the start waiting.
#[cfg(unix)]
#[test]
fn a_pipe_is_not_read_in_order() {
    let f = current();
    let pipe = f.root.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let found = classify_file("open", open_immutable(&f.wallet()), build(), Some(&*pipe));
        let as_ever = matches!(found, Ok(Classification::NotForked));
        done.send((as_ever, READ_IN_ORDER.get())).unwrap();
    });
    let found = ended.recv_timeout(std::time::Duration::from_secs(30));
    assert_eq!(found, Ok((true, 0)), "the check waits for it");
}

/// Some bytes that no wallet and no transaction of the file has.
const NOBODY: &str = "x'0707070707070707070707070707070707070707070707070707070707070707'";

/// What SQLite says of the links of the file with its log applied.
fn links(f: &Fixture) -> rusqlite::Result<usize> {
    let copy = private_tempdir();
    for side in ["", "-wal"] {
        let name = format!("wallet.sqlite{side}");
        let _ = fs::copy(f.net.join(&name), copy.path().join(&name));
    }
    let conn = open_existing(&copy.path().join("wallet.sqlite"))?;
    assert!(integrity_ok(&conn)?);
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let mut rows = stmt.query([])?;
    let mut n = 0;
    while rows.next()?.is_some() {
        n += 1;
    }
    Ok(n)
}

/// A row that names a wallet the file doesn't have: upstream refuses it at
/// every open.
#[test]
fn a_row_without_its_wallet_is_refused_with_its_log_as_without() {
    for with_log in [false, true] {
        let f = current();
        let row =
            format!("INSERT INTO core_dismissed_txids (wallet_id, txid) VALUES ({NOBODY}, x'08')");
        let row = format!("PRAGMA foreign_keys = OFF; {row}");
        match with_log {
            true => hot_wal(&f, &row),
            false => exec(&f.wallet(), &row),
        }
        assert_eq!(links(&f).unwrap(), 1);
        assert_damaged(&f, &format!("log {with_log}"));
        assert!(SqlitePersister::open(config(&f.net)).is_err());
    }
}

/// A link of a table the store repair writes, one reported without its row or
/// for a table that isn't there, and a question SQLite can't answer.
#[test]
fn a_link_that_says_nothing_sure_is_left_to_the_open() {
    let repaired = [
        "core_instant_locks (wallet_id, txid, islock_blob) VALUES (NOBODY, x'08', x'00')",
        "core_transactions (wallet_id, txid, finalized) VALUES (NOBODY, x'08', 0)",
        "core_transaction_inputs (wallet_id, txid, outpoint) VALUES (NOBODY, x'08', x'09')",
        "core_utxos (wallet_id, outpoint, value, script, spent) VALUES (NOBODY, x'09', 1, x'00', 0)",
    ];
    let more = [
        "CREATE TABLE more (w BLOB, t BLOB, FOREIGN KEY (w, t) REFERENCES core_transactions(wallet_id, txid)); \
         INSERT INTO more VALUES (NOBODY, x'08')",
        "CREATE TABLE more (w BLOB PRIMARY KEY REFERENCES wallets(wallet_id)) WITHOUT ROWID; \
         INSERT INTO more VALUES (NOBODY)",
        "CREATE TABLE more (w BLOB REFERENCES nowhere(w)); INSERT INTO more VALUES (NOBODY)",
    ];
    let unanswered = "CREATE TABLE of (w BLOB); CREATE TABLE more (w BLOB REFERENCES of(w)); \
         INSERT INTO more VALUES (NOBODY)";
    let dropped = format!(
        "{}; INSERT INTO core_dropped_unsigned_spends \
            (wallet_id, txid, record_blob, deleted_outputs, released_coins) \
         VALUES (NOBODY, x'08', x'00', '[]', '[]')",
        include_str!("../../data/fork-c5917e6bd5/V3__dropped_unsigned_spends_recovery_record.sql")
    );
    let written = (repaired.iter().map(|row| format!("INSERT INTO {row}")))
        .chain([dropped])
        .chain(more.iter().map(ToString::to_string));
    for sql in written.chain([unanswered.to_owned()]) {
        let f = current();
        let sql = sql.replace("NOBODY", NOBODY);
        exec(&f.wallet(), &format!("PRAGMA foreign_keys = OFF; {sql}"));
        match sql.contains(" of(") {
            true => assert!(links(&f).is_err(), "{sql}"),
            false => assert_eq!(links(&f).unwrap(), 1, "{sql}"),
        }
        assert_opens(&f, &sql);
    }
}

/// A file this build upgrades is opened by the rehearsal, which says more.
#[test]
fn the_links_of_a_file_to_upgrade_are_left_to_its_rehearsal() {
    let f = fixture("v0.1.0");
    exec(
        &f.wallet(),
        "PRAGMA foreign_keys = OFF; DELETE FROM wallets",
    );
    assert!(links(&f).unwrap() > 0);
    let found = checked(&f);
    assert!(
        !matches!(
            &found,
            Ok(Precheck::Refuse {
                reason: StoreUpgradeError::SnapshotSourceDamaged { .. }
            })
        ),
        "{found:?}"
    );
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
/// never refused, and one that SQLite finds damaged always is, unless it names
/// a page it could not read.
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
        let report = integrity_report(&open_immutable(&f.wallet()).unwrap());
        let sound = report.as_ref().is_ok_and(|rows| rows == &["ok"]);
        let unread = finding(report).is_none();
        let damaged = matches!(checked(&f), Ok(Precheck::Refuse { .. }));
        let opens = SqlitePersister::open(config(&f.net)).is_ok();
        assert!(!(opens && damaged), "damage {i} at {at} opens");
        assert!(
            sound || damaged || unread,
            "damage {i} at {at} is not refused"
        );
        opened += usize::from(opens);
        refused += usize::from(damaged);
    }
    assert!(
        refused > 20 && opened > 20,
        "{refused} refused, {opened} opened"
    );
}
