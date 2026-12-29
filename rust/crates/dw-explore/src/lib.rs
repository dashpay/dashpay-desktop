//! Explore: the merchant and ATM directory the official DashPay wallets show
//! under "Where to Spend", read from Dash Core Group's published database.
//!
//! The database is one object per network in DCG's Firebase Storage bucket: a
//! WinZip AES-256 archive holding `explore.db` (SQLite), whose comment is
//! `<timestamp>#<checksum>` and whose password is the checksum. The object's
//! metadata carries the same `Data-Timestamp` and `Data-Checksum`, its byte
//! size and an MD5. This crate does no networking: the host fetches the
//! metadata and the archive, and [`Store::install`] checks every one of those
//! facts before the database replaces the one in use. Queries open the
//! installed file read-only.

mod query;
#[cfg(test)]
mod tests;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use md5::{Digest, Md5};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use query::*;

/// The largest archive accepted (the mainnet one is about 14 MB).
pub const MAX_ARCHIVE_BYTES: u64 = 64 << 20;
/// The largest database an archive may unpack to (mainnet: about 58 MB).
pub const MAX_DB_BYTES: u64 = 256 << 20;
/// The Firebase Storage REST endpoint for objects in the bucket the official
/// wallets read.
pub const OBJECT_BASE: &str =
    "https://firebasestorage.googleapis.com/v0/b/dash-wallet-firebase.appspot.com/o/";

/// Which published database: mainnet's, or the test one every other network uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExploreNet {
    Mainnet,
    Testnet,
}

impl ExploreNet {
    /// The object's path in the bucket.
    pub fn object(self) -> &'static str {
        match self {
            Self::Mainnet => "explore/explore-v4.db",
            Self::Testnet => "explore/explore-v4-testnet.db",
        }
    }

    /// The metadata URL (JSON) and the download URL (`alt=media`).
    pub fn urls(self, base: &str) -> (String, String) {
        let object = self.object().replace('/', "%2F");
        (
            format!("{base}{object}"),
            format!("{base}{object}?alt=media"),
        )
    }

    /// The network's name, as file names and the app's records use it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mainnet => "mainnet",
            Self::Testnet => "testnet",
        }
    }
}

/// The published object's facts, from its metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMeta {
    /// `Data-Timestamp`: when DCG built the database (UNIX milliseconds).
    pub timestamp: u64,
    /// `Data-Checksum`: the archive's password, also in its comment.
    pub checksum: String,
    /// The archive's size in bytes.
    pub size: u64,
    /// The archive's MD5, when the metadata gives one.
    pub md5: Option<[u8; 16]>,
}

/// Why a sync did not install a database. The one in use, if any, stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SyncError {
    /// No answer: offline, or the server could not be reached.
    Offline,
    /// The server answered with an error status.
    Refused,
    /// The metadata is not what the official wallets publish.
    BadMetadata,
    /// The archive or the database inside is larger than this app accepts.
    TooLarge,
    /// The download ended early.
    Truncated,
    /// The bytes do not match the published MD5, or the archive does not unpack.
    Corrupt,
    /// The archive's comment or password does not match the metadata.
    Checksum,
    /// The database lacks a table or column this app reads.
    Schema,
    /// The file could not be written on this device.
    Storage,
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SyncError {}

/// Parses the Firebase Storage object metadata (`GET …/o/<object>`).
pub fn parse_metadata(bytes: &[u8]) -> Result<RemoteMeta, SyncError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Object {
        size: String,
        md5_hash: Option<String>,
        metadata: Custom,
    }
    #[derive(Deserialize)]
    struct Custom {
        #[serde(rename = "Data-Timestamp")]
        timestamp: String,
        #[serde(rename = "Data-Checksum")]
        checksum: String,
    }
    let o: Object = serde_json::from_slice(bytes).map_err(|_| SyncError::BadMetadata)?;
    let size = o.size.parse::<u64>().map_err(|_| SyncError::BadMetadata)?;
    let timestamp = o
        .metadata
        .timestamp
        .trim()
        .parse::<u64>()
        .map_err(|_| SyncError::BadMetadata)?;
    let checksum = o.metadata.checksum.trim().to_owned();
    if checksum.is_empty()
        || checksum.len() > 64
        || !checksum.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(SyncError::BadMetadata);
    }
    let md5 = match o.md5_hash {
        Some(b64) => {
            let raw = STANDARD
                .decode(b64.trim())
                .map_err(|_| SyncError::BadMetadata)?;
            Some(<[u8; 16]>::try_from(raw.as_slice()).map_err(|_| SyncError::BadMetadata)?)
        }
        None => None,
    };
    if size > MAX_ARCHIVE_BYTES {
        return Err(SyncError::TooLarge);
    }
    Ok(RemoteMeta {
        timestamp,
        checksum,
        size,
        md5,
    })
}

/// The installed database, as its sidecar file records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    /// `Data-Timestamp` of the installed database (UNIX milliseconds).
    pub timestamp: u64,
    /// When this device installed it (UNIX seconds).
    pub synced_at: u64,
    /// Active merchant locations.
    pub merchants: u32,
    pub atms: u32,
    /// The database's size on disk.
    pub bytes: u64,
}

/// One network's installed database and its read-only connection.
pub struct Store {
    dir: PathBuf,
    net: ExploreNet,
    conn: Mutex<Option<Connection>>,
}

const REQUIRED: &[(&str, &[&str])] = &[
    (
        "merchant",
        &[
            "id",
            "active",
            "name",
            "merchantId",
            "paymentMethod",
            "type",
            "redeemType",
            "savingsPercentage",
            "address1",
            "address2",
            "address3",
            "address4",
            "city",
            "territory",
            "latitude",
            "longitude",
            "website",
            "phone",
            "logoLocation",
            "denominationsType",
            "source",
        ],
    ),
    (
        "atm",
        &[
            "id",
            "active",
            "name",
            "manufacturer",
            "address1",
            "address2",
            "city",
            "territory",
            "postcode",
            "latitude",
            "longitude",
            "website",
            "phone",
            "type",
        ],
    ),
    (
        "gift_card_providers",
        &[
            "merchantId",
            "provider",
            "savingsPercentage",
            "active",
            "denominationsType",
        ],
    ),
    ("merchant_fts", &["name"]),
    ("atm_fts", &["name", "manufacturer"]),
];

impl Store {
    /// The store for `net` in `dir` (created owner-only on first install).
    pub fn new(dir: PathBuf, net: ExploreNet) -> Self {
        Self {
            dir,
            net,
            conn: Mutex::new(None),
        }
    }

    fn path(&self, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", self.net.name()))
    }

    /// Where the host writes the archive it downloads.
    pub fn download_path(&self) -> PathBuf {
        self.path("download")
    }

    /// Creates the store's directory, owner-only.
    pub fn prepare_dir(&self) -> Result<(), SyncError> {
        dw_fs::create_private_dir(&self.dir).map_err(|_| SyncError::Storage)
    }

    /// The installed database, if there is one that opens.
    pub fn installed(&self) -> Option<Installed> {
        let text = fs::read(self.path("json")).ok()?;
        let info: Installed = serde_json::from_slice(&text).ok()?;
        self.path("db").is_file().then_some(info)
    }

    /// Whether the installed database is at least as new as `remote`.
    pub fn is_current(&self, remote: &RemoteMeta) -> bool {
        self.installed()
            .is_some_and(|i| i.timestamp >= remote.timestamp)
    }

    /// Checks the downloaded `archive` against `remote` and, when every check
    /// passes, replaces the installed database with the one inside. `now` is
    /// UNIX seconds. The archive is removed either way.
    pub fn install(
        &self,
        archive: &Path,
        remote: &RemoteMeta,
        now: u64,
    ) -> Result<Installed, SyncError> {
        let result = self.install_inner(archive, remote, now);
        let _ = fs::remove_file(archive);
        self.clear_staged();
        result
    }

    fn install_inner(
        &self,
        archive: &Path,
        remote: &RemoteMeta,
        now: u64,
    ) -> Result<Installed, SyncError> {
        let len = fs::metadata(archive).map_err(|_| SyncError::Storage)?.len();
        if len > MAX_ARCHIVE_BYTES || len > remote.size {
            return Err(SyncError::TooLarge);
        }
        if len < remote.size {
            return Err(SyncError::Truncated);
        }
        let mut file = File::open(archive).map_err(|_| SyncError::Storage)?;
        if let Some(expected) = remote.md5 {
            let mut hasher = Md5::new();
            io::copy(&mut file, &mut hasher).map_err(|_| SyncError::Storage)?;
            if hasher.finalize().as_slice() != expected {
                return Err(SyncError::Corrupt);
            }
        }
        let mut zip = zip::ZipArchive::new(File::open(archive).map_err(|_| SyncError::Storage)?)
            .map_err(|_| SyncError::Corrupt)?;
        let comment = std::str::from_utf8(zip.comment()).map_err(|_| SyncError::Checksum)?;
        let (stamp, checksum) = comment.trim().split_once('#').ok_or(SyncError::Checksum)?;
        if stamp.parse::<u64>().ok() != Some(remote.timestamp) || checksum != remote.checksum {
            return Err(SyncError::Checksum);
        }
        if zip.len() != 1 {
            return Err(SyncError::Corrupt);
        }
        let staged = self.path("db.new");
        self.clear_staged();
        {
            let mut entry = match zip.by_name_decrypt("explore.db", remote.checksum.as_bytes()) {
                Ok(entry) => entry,
                Err(zip::result::ZipError::InvalidPassword) => return Err(SyncError::Checksum),
                Err(_) => return Err(SyncError::Corrupt),
            };
            if !entry.encrypted() {
                return Err(SyncError::Checksum);
            }
            if entry.size() > MAX_DB_BYTES {
                return Err(SyncError::TooLarge);
            }
            let mut out = dw_fs::create_new_owner_only(&staged).map_err(|_| SyncError::Storage)?;
            let copied = copy_capped(&mut entry, &mut out, MAX_DB_BYTES)?;
            if copied != entry.size() {
                return Err(SyncError::Corrupt);
            }
            out.sync_all().map_err(|_| SyncError::Storage)?;
        }
        let (merchants, atms) = validate(&staged)?;
        let bytes = fs::metadata(&staged).map_err(|_| SyncError::Storage)?.len();
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        *conn = None;
        replace(&staged, &self.path("db")).map_err(|_| SyncError::Storage)?;
        let info = Installed {
            timestamp: remote.timestamp,
            synced_at: now,
            merchants,
            atms,
            bytes,
        };
        write_atomic(
            &self.path("json"),
            &serde_json::to_vec(&info).map_err(|_| SyncError::Storage)?,
        )?;
        Ok(info)
    }

    /// The staged database and any journal SQLite left beside it: a crash
    /// mid-install must not leave a journal that the next install's file
    /// would be rolled back from.
    fn clear_staged(&self) {
        for ext in STAGED {
            let _ = fs::remove_file(self.path(ext));
        }
    }

    /// Deletes the installed database.
    pub fn remove(&self) -> io::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        *conn = None;
        for ext in ["json", "db", "download"].into_iter().chain(STAGED) {
            match fs::remove_file(self.path(ext)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Runs `f` on the installed database. `None` when nothing is installed.
    pub(crate) fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Option<rusqlite::Result<T>> {
        let mut guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            self.installed()?;
            match open_read_only(&self.path("db")) {
                Ok(c) => *guard = Some(c),
                Err(e) => return Some(Err(e)),
            }
        }
        guard.as_ref().map(f)
    }
}

fn copy_capped(from: &mut impl Read, to: &mut impl Write, cap: u64) -> Result<u64, SyncError> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(SyncError::Corrupt),
        };
        total += n as u64;
        if total > cap {
            return Err(SyncError::TooLarge);
        }
        to.write_all(&buf[..n]).map_err(|_| SyncError::Storage)?;
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    let tmp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    let mut f = dw_fs::create_new_owner_only(&tmp).map_err(|_| SyncError::Storage)?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| SyncError::Storage)?;
    drop(f);
    replace(&tmp, path).map_err(|_| SyncError::Storage)
}

/// Moves `from` over `to`, written through on Windows, which refuses to move a
/// file still open without delete sharing (as `create_new_owner_only` and
/// SQLite open theirs): the caller closes every handle on either first.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return dw_fs::rename_write_through(from, to, true);
    #[cfg(not(windows))]
    fs::rename(from, to)
}

const STAGED: [&str; 4] = ["db.new", "db.new-journal", "db.new-wal", "db.new-shm"];

/// The file is downloaded, so its schema is not trusted: no functions with
/// side effects from views or triggers, and no writes to the schema itself.
fn harden(conn: &Connection) -> rusqlite::Result<()> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.pragma_update(None, "trusted_schema", false)
}

fn open_read_only(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    harden(&conn)?;
    conn.pragma_update(None, "query_only", true)?;
    Ok(conn)
}

/// Opens the staged database once read-write to leave WAL mode (the published
/// file is in WAL mode, which a read-only connection could not open without a
/// writable `-shm`) and add the indexes the queries need, then checks its
/// integrity and schema. Returns the active
/// merchant and ATM counts.
fn validate(path: &Path) -> Result<(u32, u32), SyncError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| SyncError::Corrupt)?;
    harden(&conn).map_err(|_| SyncError::Corrupt)?;
    let mode: String = conn
        .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
        .map_err(|_| SyncError::Corrupt)?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(SyncError::Corrupt);
    }
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|_| SyncError::Corrupt)?;
    if check != "ok" {
        return Err(SyncError::Corrupt);
    }
    for (table, columns) in REQUIRED {
        let mut stmt = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .map_err(|_| SyncError::Schema)?;
        let have: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .and_then(|rows| rows.collect())
            .map_err(|_| SyncError::Schema)?;
        if columns.iter().any(|c| !have.iter().any(|h| h == c)) {
            return Err(SyncError::Schema);
        }
    }
    // Brands group and join on merchantId, which the published file does not index.
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS dw_merchant_brand ON merchant (merchantId, active);
         CREATE INDEX IF NOT EXISTS dw_gift_card_brand ON gift_card_providers (merchantId);",
    )
    .map_err(|_| SyncError::Storage)?;
    let count = |sql: &str| {
        conn.query_row(sql, [], |r| r.get::<_, u32>(0))
            .map_err(|_| SyncError::Schema)
    };
    let merchants = count("SELECT COUNT(*) FROM merchant WHERE active = 1")?;
    let atms = count("SELECT COUNT(*) FROM atm WHERE active = 1")?;
    count("SELECT COUNT(*) FROM merchant_fts WHERE merchant_fts MATCH 'a*'")?;
    Ok((merchants, atms))
}
