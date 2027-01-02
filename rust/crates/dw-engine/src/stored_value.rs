//! A wallet file that SQLite reads while a value stored in it does not, or breaks a rule of
//! its table.
//!
//! The load of a start reads every wallet of the file as one, so one such value keeps all of
//! them from opening, however often the person tries. So does a broken rule, for which the
//! store refuses the file: the check before the open only reads, and SQLite then leaves the
//! rules out. It is told from a disk that fails for a
//! moment and from data that a newer version wrote, and then gets the screen of a damaged file.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use dw_appdb::{AppDb, GLOBAL_SCOPE};
use dw_store_upgrade::copy::{ProvedState, RefusedCause, RefusedScreen};
use dw_store_upgrade::{PersisterOpened, StoreUpgradeError};
use platform_wallet::changeset::{PersistenceError, PlatformWalletPersistence};
use platform_wallet_storage::WalletStorageError;
use semver::Version;

use crate::error::EngineError;
use crate::store_upgrade::{StoreRefusal, StoreUpgradeStage, persister_config};

/// The app.sqlite setting with the highest version that opened the data. Versions before it
/// know neither this one nor [`LAST_DEV_KEY`], and leave both.
pub(crate) const NEWEST_KEY: &str = "opened-by:newest";

/// The same with the last development build. One of a version sorts below that version's
/// release candidates, also where it was built after them.
pub(crate) const LAST_DEV_KEY: &str = "opened-by:dev";

/// Whether a version newer than this one opened the data before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Newer {
    No,
    Yes,
    /// Nobody can tell.
    Unknown,
}

enum Note {
    None,
    Version(Version),
    Unread,
}

impl Note {
    fn read(kept: Option<Option<String>>) -> Self {
        match kept.map(|value| value.and_then(|v| Version::parse(&v).ok())) {
            None => Self::None,
            Some(None) => Self::Unread,
            Some(Some(version)) => Self::Version(version),
        }
    }
}

fn is_dev(version: &Version) -> bool {
    version.pre.split('.').next() == Some("dev")
}

fn newer(ours: Option<&Version>, newest: &Note, last_dev: &Note) -> Newer {
    let Some(ours) = ours else {
        return Newer::Unknown;
    };
    let release = |v: &Version| (v.major, v.minor, v.patch);
    match (newest, last_dev) {
        (Note::Version(newest), _) if newest > ours => Newer::Yes,
        (Note::Unread, _) | (_, Note::Unread) => Newer::Unknown,
        (_, Note::Version(dev)) if dev != ours && release(dev) >= release(ours) => Newer::Unknown,
        _ => Newer::No,
    }
}

/// Notes that the version `ours` opens the data, and says whether a newer one did before. A
/// higher note stays, and so does one that does not read.
fn note_version(db: &AppDb, ours: &str) -> Result<Newer, dw_appdb::AppDbError> {
    let read = |key| db.setting_kept(GLOBAL_SCOPE, key).map(Note::read);
    let (newest, last_dev) = (read(NEWEST_KEY)?, read(LAST_DEV_KEY)?);
    let version = Version::parse(ours).ok();
    let verdict = newer(version.as_ref(), &newest, &last_dev);
    let mut writes = Vec::new();
    if let Some(version) = &version {
        let replaces = |note: &Note, over: fn(&Version, &Version) -> bool| match note {
            Note::None => true,
            Note::Version(noted) => over(version, noted),
            Note::Unread => false,
        };
        if replaces(&newest, |ours, noted| ours > noted) {
            writes.push((NEWEST_KEY, Some(ours)));
        }
        if is_dev(version) && replaces(&last_dev, |ours, noted| ours != noted) {
            writes.push((LAST_DEV_KEY, Some(ours)));
        }
    }
    if !writes.is_empty() {
        db.set_settings_durable(GLOBAL_SCOPE, &writes)?;
    }
    Ok(verdict)
}

/// [`note_version`] of this build. A start goes on without it.
pub(crate) fn opened_by_this_version(db: &AppDb) -> Newer {
    note_version(db, crate::BUILD_VERSION).unwrap_or_else(|error| {
        tracing::warn!(%error, "which version opened the data is not noted");
        Newer::Unknown
    })
}

/// A stored value that does not read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Unread {
    /// The store refuses the file: what SQLite finds in it, by table and rule. Never a value.
    File(String),
    /// What the store made of it. Never the value.
    Value(&'static str),
    /// It names a format this version doesn't know.
    Format,
}

/// The value that failed a load with `e`; `None` where the disk, another program or a
/// contradiction between values did.
fn unread(e: &PersistenceError) -> Option<Unread> {
    use WalletStorageError as W;
    use rusqlite::Error as S;
    let error = std::iter::successors(Some(e as &(dyn std::error::Error + 'static)), |e| {
        e.source()
    });
    let stored = error.filter_map(|e| e.downcast_ref::<W>()).next()?;
    Some(Unread::Value(match stored {
        W::UnknownBlobFormat { .. } => return Some(Unread::Format),
        W::BlobTooLarge { .. } => "a length",
        W::Sqlite(S::FromSqlConversionFailure(..)) => "a column's text or number",
        W::Sqlite(S::InvalidColumnType(..)) => "a column of another type",
        W::Sqlite(S::IntegralValueOutOfRange(..)) | W::IntegerOverflow { .. } => {
            "a number out of range"
        }
        W::InvalidWalletIdLength { .. } => "an id of another length",
        W::Sqlite(S::Utf8Error(..)) => "a text",
        stored if dw_store_upgrade::decode_defect(stored) => "an encoded value",
        _ => return None,
    }))
}

/// What the store names in a file it refuses; `None` where it could not look.
fn refused_file(e: &WalletStorageError) -> Option<Unread> {
    let WalletStorageError::IntegrityCheckFailed { report } = e else {
        return None;
    };
    let mut named = dw_store_upgrade::named_damage(report);
    named.truncate(3);
    (!named.is_empty()).then(|| Unread::File(named.join("; ")))
}

/// Tests: network directories, each for one [`load_alone`] that meets a value that does not
/// read.
#[cfg(test)]
pub(crate) static FAIL_LOOK_IN: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Opens and loads the closed network's wallets alone, on a connection of its own.
fn load_alone(network_dir: &Path) -> Option<Unread> {
    #[cfg(test)]
    {
        let mut fails = FAIL_LOOK_IN.lock().unwrap();
        if let Some(at) = fails.iter().position(|dir| dir == network_dir) {
            fails.swap_remove(at);
            return Some(Unread::Value("a test's"));
        }
    }
    match PersisterOpened::open(persister_config(network_dir)) {
        Ok((persister, _opened)) => persister.load().err().as_ref().and_then(unread),
        Err(StoreUpgradeError::PersisterOpen { source, .. }) => refused_file(&source),
        Err(_) => None,
    }
}

/// How far a start came, for what it says once it failed.
#[derive(Default)]
pub(crate) struct Start {
    newer: OnceLock<Newer>,
    /// The wallets are read from here on, or the store refused the file.
    looks: AtomicBool,
}

impl Start {
    /// [`opened_by_this_version`], before anything is written to wallet.sqlite: a failed start
    /// can have written too.
    pub(crate) fn newer(&self, newer: Newer) {
        let _ = self.newer.set(newer);
    }

    pub(crate) fn reads_wallets(&self) {
        self.looks.store(true, Ordering::SeqCst);
    }

    /// The open failed with `e`.
    pub(crate) fn file_refused(&self, e: &StoreUpgradeError) {
        if matches!(e, StoreUpgradeError::PersisterOpen { source, .. } if refused_file(source).is_some())
        {
            self.looks.store(true, Ordering::SeqCst);
        }
    }

    /// `failed`, the error of a start that is closed again, or the screen of a value that does
    /// not read: two loads, each on its own, both fail with the same.
    pub(crate) async fn told(&self, network_dir: &Path, failed: EngineError) -> EngineError {
        if !matches!(failed, EngineError::Storage(_)) || !self.looks.load(Ordering::SeqCst) {
            return failed;
        }
        let dir = network_dir.to_path_buf();
        let twice =
            move || load_alone(&dir).filter(|first| load_alone(&dir).as_ref() == Some(first));
        let Ok(Some(what)) = tokio::task::spawn_blocking(twice).await else {
            return failed;
        };
        let newer = self.newer.get().copied().unwrap_or(Newer::Unknown);
        tracing::error!(?what, ?newer, "a stored value of the wallets does not read");
        // The start wrote to the file before it failed.
        let screen = |cause| RefusedScreen::new(cause, ProvedState::default());
        let screen = match (&what, newer) {
            (_, Newer::Yes) => screen(RefusedCause::TooNew),
            (Unread::Value(_) | Unread::File(_), Newer::No) => screen(RefusedCause::Damaged),
            _ => {
                let mut screen = screen(RefusedCause::TooNew);
                screen.offer_to_start_over();
                screen
            }
        };
        EngineError::StoreRefused(Box::new(StoreRefusal {
            screen,
            folder: network_dir.to_path_buf(),
            cause: "StoredValueUnread",
            stage: StoreUpgradeStage::Open,
            detail: format!("{what:?}, a newer version before: {newer:?}"),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noted(ours: &str, newest: Option<&str>, last_dev: Option<&str>) -> Newer {
        let note = |kept: Option<&str>| Note::read(kept.map(|v| Some(v.to_owned())));
        let ours = Version::parse(ours).ok();
        newer(ours.as_ref(), &note(newest), &note(last_dev))
    }

    /// Only what the store says of a value counts. The disk, another program and a
    /// contradiction between values keep the error they had.
    #[test]
    fn only_a_value_that_does_not_decode_is_told() {
        use WalletStorageError as W;
        let sqlite = |code| {
            W::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        for (e, expected) in [
            (
                W::BlobDecode { reason: "x" },
                Some(Unread::Value("an encoded value")),
            ),
            (
                W::BlobTooLarge {
                    len_bytes: 2,
                    limit_bytes: 1,
                },
                Some(Unread::Value("a length")),
            ),
            (
                W::UnknownBlobFormat {
                    column: "x",
                    format: 9,
                },
                Some(Unread::Format),
            ),
            (
                W::Sqlite(rusqlite::Error::IntegralValueOutOfRange(0, -1)),
                Some(Unread::Value("a number out of range")),
            ),
            (
                W::InvalidWalletIdLength {
                    column: "x",
                    actual: 1,
                },
                Some(Unread::Value("an id of another length")),
            ),
            (sqlite(rusqlite::ffi::SQLITE_BUSY), None),
            (sqlite(rusqlite::ffi::SQLITE_FULL), None),
            (sqlite(rusqlite::ffi::SQLITE_IOERR), None),
            (sqlite(rusqlite::ffi::SQLITE_CANTOPEN), None),
            (sqlite(rusqlite::ffi::SQLITE_READONLY), None),
            (W::Io(std::io::Error::other("x")), None),
            (W::LockPoisoned, None),
            (W::IdentityKeyEntryMismatch, None),
        ] {
            let what = format!("{e:?}");
            assert_eq!(unread(&PersistenceError::from(e)), expected, "{what}");
        }
    }

    /// So does what it names in a file it refuses, unless the machine could not read a page.
    #[test]
    fn only_what_the_store_names_in_a_file_is_told() {
        use WalletStorageError as W;
        let failed = |report: &str| W::IntegrityCheckFailed {
            report: report.into(),
        };
        let rule = "CHECK constraint failed in asset_locks";
        assert_eq!(refused_file(&failed(rule)), Some(Unread::File(rule.into())));
        let busy = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY);
        for e in [
            failed("Tree 8 page 9: unable to get the page. error code=266"),
            W::IntegrityCheckRunFailed {
                source: rusqlite::Error::SqliteFailure(busy, None),
            },
            W::BlobDecode { reason: "x" },
        ] {
            assert_eq!(refused_file(&e), None, "{e:?}");
        }
    }

    /// The store gives broken links the same type, and names some of them. The next start can
    /// repair those. It looks for them last: a broken rule is named however many there are.
    #[test]
    fn broken_links_alone_are_not_told() {
        let dir = dw_testutil::private_tempdir();
        let open = || {
            let config = persister_config(dir.path());
            platform_wallet_storage::SqlitePersister::open(config).map(drop)
        };
        open().unwrap();
        let change = |sql: &str| {
            let file = dir.path().join(crate::session::WALLET_DB_FILE);
            let conn = rusqlite::Connection::open(file).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON")
                .unwrap();
            conn.execute_batch(sql).unwrap();
        };
        let refused = |named: &str| {
            let e = open().unwrap_err();
            assert!(
                matches!(&e, WalletStorageError::IntegrityCheckFailed { report }
                    if report.contains(named)),
                "{e:?}"
            );
            refused_file(&e)
        };
        change("INSERT INTO core_sync_state (wallet_id) VALUES (zeroblob(32))");
        assert_eq!(refused("core_sync_state"), None);
        change(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
             INSERT INTO core_sync_state (wallet_id) SELECT randomblob(32) FROM n",
        );
        assert_eq!(refused("201 further"), None);
        change(
            "INSERT INTO wallets (wallet_id, network, birth_height)
             VALUES (randomblob(32), 'no-such-word', 0)",
        );
        let Some(Unread::File(named)) = refused("CHECK constraint failed in wallets") else {
            panic!("a broken rule is told");
        };
        assert!(!named.contains("no-such-word"), "{named}");
        // Were they named in one report, the rule is what is kept of it.
        let links = "foreign_key_check: a row 1 violates FK #0 into b\n".repeat(301);
        let rule = "CHECK constraint failed in a";
        for (report, told) in [
            (links.clone(), None),
            (format!("{links}{rule}"), Some(Unread::File(rule.into()))),
            (format!("{rule}\n{links}"), Some(Unread::File(rule.into()))),
        ] {
            let e = WalletStorageError::IntegrityCheckFailed { report };
            assert_eq!(refused_file(&e), told);
        }
    }

    #[test]
    fn a_newer_version_is_told_by_its_release_order() {
        for (ours, newest, expected) in [
            ("1.0.4", None, Newer::No),
            ("1.0.4", Some("1.0.4"), Newer::No),
            ("1.0.4", Some("1.0.4-rc.10"), Newer::No),
            ("1.0.10", Some("1.0.9"), Newer::No),
            ("1.0.4-rc.2", Some("1.0.4-rc.10"), Newer::Yes),
            ("1.0.4-rc.2", Some("1.0.4"), Newer::Yes),
            ("1.0.4-dev.57.g1a2b3c4", Some("1.0.4-rc.1"), Newer::Yes),
            ("1.0.4", Some("1.1.0-rc.1"), Newer::Yes),
            ("1.0.4", Some("1.0"), Newer::Unknown),
            ("odd", None, Newer::Unknown),
        ] {
            assert_eq!(noted(ours, newest, None), expected, "{ours}, {newest:?}");
        }
    }

    /// 1.0.3 doesn't know the notes and 1.0.4 doesn't lower them, so a newer version that comes
    /// back finds its own.
    #[test]
    fn an_older_version_in_between_leaves_the_notes() {
        let dir = tempfile::tempdir().unwrap();
        let db = AppDb::open(&dir.path().join("app.sqlite")).unwrap();
        let dev = "1.0.6-dev.3.g1a2b3c4";
        for (ours, expected, newest, last_dev) in [
            ("1.0.4", Newer::No, "1.0.4", None),
            ("1.0.3", Newer::No, "1.0.4", None),
            ("1.0.4", Newer::No, "1.0.4", None),
            ("1.0.5", Newer::No, "1.0.5", None),
            ("1.0.4", Newer::Yes, "1.0.5", None),
            ("1.0.5", Newer::No, "1.0.5", None),
            (dev, Newer::No, dev, Some(dev)),
            ("1.0.5", Newer::Yes, dev, Some(dev)),
            (dev, Newer::No, dev, Some(dev)),
        ] {
            if ours == "1.0.3" {
                db.set_setting(GLOBAL_SCOPE, "another", Some("1")).unwrap();
            } else {
                assert_eq!(note_version(&db, ours).unwrap(), expected, "{ours}");
            }
            let noted = |key| db.setting(GLOBAL_SCOPE, key).unwrap();
            assert_eq!(noted(NEWEST_KEY).as_deref(), Some(newest), "after {ours}");
            assert_eq!(noted(LAST_DEV_KEY).as_deref(), last_dev, "after {ours}");
        }
    }

    /// One built after a release candidate of its version sorts below that.
    #[test]
    fn a_development_build_of_the_same_version_may_be_newer() {
        for (ours, last_dev, expected) in [
            ("1.0.4-rc.1", "1.0.4-dev.57.g1a2b3c4", Newer::Unknown),
            ("1.0.4", "1.0.5-dev.3.g1a2b3c4", Newer::Unknown),
            ("1.0.5-rc.1", "1.0.4-dev.57.g1a2b3c4", Newer::No),
            ("1.0.4-dev.57.g1a2b3c4", "1.0.4-dev.57.g1a2b3c4", Newer::No),
            ("1.0.4", "-", Newer::Unknown),
        ] {
            let found = noted(ours, Some("1.0.0"), Some(last_dev));
            assert_eq!(found, expected, "{ours}, {last_dev}");
        }
    }
}
