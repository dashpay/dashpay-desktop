//! What the open says of a wallet file that SQLite reads while a value in it does not.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use dw_store_upgrade::copy::{RefusedCause, WayOut};
use rusqlite::Connection;

use super::{engine_wallet, offline};
use crate::error::EngineError;
use crate::session::{FAIL_LOAD_IN, NetworkSession, WALLET_DB_FILE};
use crate::store_upgrade::StoreRefusal;
use crate::{DashNetwork, Engine, WalletId};

/// The app.sqlite settings that say which version opened the data: the highest one, and the
/// last development build.
const NEWEST: &str = "opened-by:newest";
const LAST_DEV: &str = "opened-by:dev";

/// The tables of a wallet with values that a start decodes and stops at.
const TABLES: [&str; 12] = [
    "account_registrations",
    "asset_locks",
    "contacts",
    "core_dismissed_txids",
    "core_instant_locks",
    "core_locked_outpoints",
    "core_sync_state",
    "core_transactions",
    "identities",
    "identity_keys",
    "platform_addresses",
    "shielded_viewing_keys",
];

struct Closed {
    _dir: tempfile::TempDir,
    engine: Engine,
    id: WalletId,
    net: std::path::PathBuf,
}

fn closed() -> Closed {
    let (dir, engine, session, id) = engine_wallet();
    let net = session.data_dir().to_path_buf();
    let closed = Closed {
        _dir: dir,
        engine,
        id,
        net,
    };
    closed.close(session);
    closed
}

impl Closed {
    fn close(&self, session: Arc<NetworkSession>) {
        drop(session);
        let close = self.engine.close_network(DashNetwork::Regtest);
        assert!(self.engine.block_on(close).unwrap());
    }

    fn open(&self) -> Result<Arc<NetworkSession>, EngineError> {
        let open = self.engine.open_network(DashNetwork::Regtest, offline());
        self.engine.block_on(open)
    }

    fn refused(&self, when: &str) -> Box<StoreRefusal> {
        match self.open() {
            Err(EngineError::StoreRefused(r)) => r,
            other => panic!("{when}: {:?}", other.map(drop)),
        }
    }

    fn wallet_db(&self) -> Connection {
        let conn = Connection::open(self.net.join(WALLET_DB_FILE)).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        conn
    }

    fn setting(&self, key: &str) -> Option<String> {
        let db = dw_appdb::AppDb::open(&self.net.join(dw_appdb::APP_DB_FILE)).unwrap();
        db.setting(dw_appdb::GLOBAL_SCOPE, key).unwrap()
    }

    fn set(&self, key: &str, value: &str) {
        let db = dw_appdb::AppDb::open(&self.net.join(dw_appdb::APP_DB_FILE)).unwrap();
        db.set_setting(dw_appdb::GLOBAL_SCOPE, key, Some(value))
            .unwrap();
    }

    /// The columns of `table` that hold encoded values, with a row of this wallet there.
    fn encoded(&self, table: &str) -> Vec<String> {
        let conn = self.wallet_db();
        let mut columns = conn
            .prepare("SELECT name, upper(type) FROM pragma_table_info(?1)")
            .unwrap();
        let columns: Vec<(String, String)> = columns
            .query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!columns.is_empty(), "{table} is no table");
        let count = format!("SELECT count(*) FROM {table}");
        if conn.query_row(&count, [], |r| r.get::<_, i64>(0)).unwrap() == 0 {
            let value = |(name, kind): &(String, String)| match (name.as_str(), kind.as_str()) {
                ("wallet_id", _) => format!("x'{}'", hex::encode(self.id.0)),
                ("status", _) => "'built'".into(),
                ("state", _) => "'established'".into(),
                ("operation_id" | "shielded_recipient", _) => "NULL".into(),
                (_, "BLOB") => format!("x'{}'", "07".repeat(32)),
                (_, "TEXT") => "'x'".into(),
                _ => "1".into(),
            };
            let values: Vec<String> = columns.iter().map(value).collect();
            let row = format!("INSERT INTO {table} VALUES ({})", values.join(", "));
            conn.execute(&row, []).unwrap();
        }
        (columns.into_iter())
            .filter(|(name, kind)| kind == "BLOB" && name != "wallet_id")
            .map(|(name, _)| name)
            .collect()
    }

    /// The value `column` of one row of `table` does not read any more. False where the store
    /// itself lets none change.
    fn unread(&self, table: &str, column: &str) -> bool {
        let row = format!(
            "UPDATE {table} SET {column} = x'00' WHERE rowid = (SELECT min(rowid) FROM {table})"
        );
        match self.wallet_db().execute(&row, []) {
            Ok(changed) => changed == 1,
            Err(e) => {
                use rusqlite::ffi::{SQLITE_CONSTRAINT_CHECK, SQLITE_CONSTRAINT_TRIGGER};
                let code = e.sqlite_error().map(|e| e.extended_code);
                let kept = [
                    Some(SQLITE_CONSTRAINT_CHECK),
                    Some(SQLITE_CONSTRAINT_TRIGGER),
                ];
                assert!(kept.contains(&code), "{table}.{column}: {e}");
                false
            }
        }
    }

    fn a_lock_does_not_read(&self) {
        self.encoded("core_instant_locks");
        assert!(self.unread("core_instant_locks", "islock_blob"));
    }
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(p).unwrap())
        })
        .collect()
}

/// It gets the screen of a damaged file, and may start over in a new folder. The old one
/// stays as it is.
#[test]
fn a_wallet_with_a_value_that_does_not_read_gets_the_ways_out() {
    let wallet = closed();
    wallet.a_lock_does_not_read();
    for time in 1..=2 {
        let refused = wallet.refused(&format!("time {time}"));
        assert_eq!(refused.screen.cause, RefusedCause::Damaged);
        assert_eq!(refused.screen.way_out, WayOut::Damaged);
        assert!(refused.screen.offers_recover());
        assert_eq!(refused.screen.unchanged.key, "storeUpgrade.refused.keep");
        assert_eq!(refused.folder, wallet.net);
    }
    let old = files(&wallet.net);
    let fresh = wallet.engine.recover_in_fresh_folder(DashNetwork::Regtest);
    let fresh = wallet.engine.block_on(fresh).unwrap();
    assert_ne!(fresh, wallet.net);
    let session = wallet.open().unwrap();
    assert_eq!(session.data_dir(), fresh);
    wallet.close(session);
    assert!(files(&wallet.net) == old, "the old folder changed");
}

/// So it does for a value of each table that a start decodes, and no column of one fails in
/// another way.
#[test]
fn a_value_of_each_table_is_told() {
    let wallet = closed();
    let sound = std::fs::read(wallet.net.join(WALLET_DB_FILE)).unwrap();
    let restore = || {
        for log in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(wallet.net.join(format!("{WALLET_DB_FILE}{log}")));
        }
        std::fs::write(wallet.net.join(WALLET_DB_FILE), &sound).unwrap();
    };
    for table in TABLES {
        restore();
        let mut told = Vec::new();
        for column in wallet.encoded(table) {
            restore();
            wallet.encoded(table);
            if !wallet.unread(table, &column) {
                continue;
            }
            match wallet.open() {
                Ok(session) => wallet.close(session),
                Err(EngineError::StoreRefused(r)) if r.screen.way_out == WayOut::Damaged => {
                    told.push(column);
                }
                Err(e) => panic!("{table}.{column}: {e:?}"),
            }
        }
        eprintln!("{table}: {told:?}");
        assert!(!told.is_empty(), "{table}");
    }
}

/// No status: a row with it breaks a rule of its table, and the store refuses the file.
const WORD: &str = "no-such-word";

impl Closed {
    fn a_rule_is_broken(&self) {
        self.encoded("asset_locks");
        let conn = self.wallet_db();
        conn.execute_batch("PRAGMA ignore_check_constraints = ON")
            .unwrap();
        let changed = conn.execute("UPDATE asset_locks SET status = ?1", [WORD]);
        assert_eq!(changed.unwrap(), 1);
    }
}

/// A file with a broken rule gets the same screen. What is said of it names the table, not
/// the value, and starting over leaves the file where it is.
#[test]
fn a_file_with_a_broken_rule_gets_the_ways_out() {
    let wallet = closed();
    wallet.a_rule_is_broken();
    for time in 1..=2 {
        let refused = wallet.refused(&format!("time {time}"));
        assert_eq!(refused.screen.cause, RefusedCause::Damaged);
        assert!(refused.screen.offers_recover());
        assert_eq!(refused.screen.unchanged.key, "storeUpgrade.refused.keep");
        assert!(refused.detail.contains("asset_locks"), "{}", refused.detail);
        assert!(!refused.detail.contains(WORD), "{}", refused.detail);
    }
    let old = files(&wallet.net);
    let fresh = wallet.engine.recover_in_fresh_folder(DashNetwork::Regtest);
    assert_ne!(wallet.engine.block_on(fresh).unwrap(), wallet.net);
    wallet.close(wallet.open().unwrap());
    assert!(files(&wallet.net) == old, "the old folder changed");
}

/// Which version wrote the file comes first, also where a rule is broken in it.
#[test]
fn a_broken_rule_in_a_file_of_a_newer_version_is_no_damage() {
    let wallet = closed();
    wallet.a_rule_is_broken();
    for (noted, starts_over) in [("999.0.0", false), ("not a version", true)] {
        wallet.set(NEWEST, noted);
        let refused = wallet.refused(noted);
        assert_eq!(refused.screen.cause, RefusedCause::TooNew, "{noted}");
        assert_eq!(refused.screen.way_out, WayOut::Newer, "{noted}");
        assert_eq!(refused.screen.offers_recover(), starts_over, "{noted}");
    }
}

/// So is a number that no such value can have.
#[test]
fn a_number_out_of_range_is_told() {
    let wallet = closed();
    wallet.encoded("core_sync_state");
    let changed = wallet
        .wallet_db()
        .execute("UPDATE core_sync_state SET synced_height = -1", [])
        .unwrap();
    assert_eq!(changed, 1);
    let refused = wallet.refused("a height below none");
    assert_eq!(refused.screen.way_out, WayOut::Damaged);
}

/// What was sent is known by its mark, also by one that does not read.
#[test]
fn a_sent_mark_that_does_not_read_is_one() {
    let (_dir, _engine, session, id) = engine_wallet();
    let txid = dashcore::Txid::from_byte_array([1; 32]);
    let db = session.live().unwrap().appdb;
    let marked = || crate::tx_actions::has_sent_mark(&db, id, txid).unwrap();
    assert!(!marked());
    super::sent_marks_do_not_read(&session, id, txid);
    assert!(marked());
}

impl Closed {
    /// Every row of both databases, and the names of all files but their logs.
    fn stored(&self) -> BTreeMap<String, Vec<String>> {
        let mut stored = BTreeMap::new();
        for name in [WALLET_DB_FILE, dw_appdb::APP_DB_FILE] {
            let conn = Connection::open(self.net.join(name)).unwrap();
            let mut tables = conn
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            let tables = tables.query_map([], |r| r.get::<_, String>(0)).unwrap();
            for table in tables.map(Result::unwrap) {
                let mut rows = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
                let columns = rows.column_count();
                let rows = rows.query_map([], |r| {
                    let row = (0..columns).map(|at| r.get::<_, rusqlite::types::Value>(at));
                    row.collect::<Result<Vec<_>, _>>()
                });
                let mut rows: Vec<_> = rows.unwrap().map(|r| format!("{:?}", r.unwrap())).collect();
                rows.sort();
                stored.insert(format!("{name} {table}"), rows);
            }
        }
        let (mut names, mut folders) = (Vec::new(), vec![self.net.clone()]);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.to_string_lossy().into_owned();
                if path.is_dir() {
                    folders.push(path);
                } else if !name.ends_with("-wal") && !name.ends_with("-shm") {
                    names.push(name);
                }
            }
        }
        names.sort();
        stored.insert("files".into(), names);
        stored
    }
}

/// One that reads at the next look is no damage: the start fails as before, and it and the
/// looks leave everything as it was. Only three in a row are told, and that is stored nowhere.
#[test]
fn a_load_that_failed_once_is_no_damage() {
    use crate::stored_value::FAIL_LOOK_IN;
    let wallet = closed();
    wallet.close(wallet.open().unwrap());
    let before = wallet.stored();
    for looks in 0..=2 {
        FAIL_LOAD_IN.lock().unwrap().push(wallet.net.clone());
        (FAIL_LOOK_IN.lock().unwrap()).extend(std::iter::repeat_n(wallet.net.clone(), looks));
        let failed = wallet.open().map(drop);
        match looks {
            2 => assert!(
                matches!(&failed, Err(EngineError::StoreRefused(r)) if r.screen.offers_recover()),
                "{failed:?}"
            ),
            _ => assert!(
                matches!(failed, Err(EngineError::Storage(_))),
                "{looks}: {failed:?}"
            ),
        }
        let after = wallet.stored();
        for (what, rows) in &before {
            assert_eq!(after.get(what), Some(rows), "{looks}: {what}");
        }
        assert_eq!(before.len(), after.len(), "{looks}");
        assert!(
            !FAIL_LOOK_IN.lock().unwrap().contains(&wallet.net),
            "{looks}"
        );
    }
    wallet.close(wallet.open().unwrap());
    assert!(
        wallet.stored() == before,
        "the next start changes nothing either"
    );
}

/// A start notes its version before it writes to the wallet file, and never a lower one.
#[test]
fn a_start_notes_its_version() {
    let ours = Some(crate::BUILD_VERSION.to_owned());
    let wallet = closed();
    assert_eq!(wallet.setting(NEWEST), ours);
    assert_eq!(
        wallet.setting(LAST_DEV),
        ours,
        "a test build is a dev build"
    );
    for (newer, left) in [("0.0.1", ours.as_deref().unwrap()), ("999.0.0", "999.0.0")] {
        wallet.set(NEWEST, newer);
        wallet.close(wallet.open().unwrap());
        assert_eq!(
            wallet.setting(NEWEST).as_deref(),
            Some(left),
            "after {newer}"
        );
    }
}

/// A value that a newer version may have written is no damage.
#[test]
fn a_value_of_a_newer_version_is_no_damage() {
    let wallet = closed();
    wallet.a_lock_does_not_read();
    wallet.set(NEWEST, "999.0.0");
    let refused = wallet.refused("a newer version");
    assert_eq!(refused.screen.cause, RefusedCause::TooNew);
    assert_eq!(refused.screen.way_out, WayOut::Newer);
    assert!(!refused.screen.offers_recover(), "that version opens it");
}

/// Where nobody can tell which version it was, the screen names a newer one, and the person
/// may report it and start over all the same.
#[test]
fn a_version_that_does_not_read_leaves_the_ways_out() {
    let wallet = closed();
    wallet.a_lock_does_not_read();
    wallet.set(NEWEST, "not a version");
    let refused = wallet.refused("no version");
    assert_eq!(refused.screen.cause, RefusedCause::TooNew);
    assert!(refused.screen.offers_recover());
    let buttons: Vec<_> = refused.screen.buttons.iter().map(|b| b.key).collect();
    assert!(
        buttons.contains(&"storeUpgrade.refused.report"),
        "{buttons:?}"
    );
    let text = refused.screen.text("F");
    assert!(
        text.contains("it may have been written by a newer version"),
        "{text}"
    );
    let (first, second) = text.split_once("\n\n").unwrap();
    for (paragraph, way_out) in [(first, WayOut::Newer), (second, WayOut::Damaged)] {
        let line = way_out.line().text.replace("{folder}", "F");
        assert!(paragraph.ends_with(&line), "{paragraph}");
    }
    assert!(
        second.starts_with("If the newer version can't open it either"),
        "{second}"
    );
    assert_eq!(
        wallet.setting(NEWEST).as_deref(),
        Some("not a version"),
        "it stays"
    );
    let fresh = wallet.engine.recover_in_fresh_folder(DashNetwork::Regtest);
    assert_ne!(wallet.engine.block_on(fresh).unwrap(), wallet.net);
    wallet.close(wallet.open().unwrap());
}

/// While another program holds the file, or it may not be read, nobody can tell: it says so as
/// before, and tells the value once it can look.
#[test]
fn a_file_that_cannot_be_looked_at_is_no_damage() {
    let wallet = closed();
    wallet.a_lock_does_not_read();
    let held = wallet.wallet_db();
    held.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE")
        .unwrap();
    let busy = wallet.open().map(drop);
    assert!(
        !matches!(&busy, Err(EngineError::StoreRefused(r)) if r.screen.offers_recover()),
        "{busy:?}"
    );
    assert!(busy.is_err());
    drop(held);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = wallet.net.join(WALLET_DB_FILE);
        let mode =
            |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        if std::fs::read(&file).is_err() {
            let unread = wallet.open().map(drop);
            assert!(
                !matches!(&unread, Err(EngineError::StoreRefused(r)) if r.screen.offers_recover()),
                "{unread:?}"
            );
            assert!(unread.is_err());
        }
        mode(0o600);
    }
    wallet.refused("it can look again");
}
