//! App metadata store: one `app.sqlite` per network directory (DESIGN-opus §1.7).
//!
//! Holds what the wallet database (`wallet.sqlite`, platform-wallet's
//! `SqlitePersister`) does not: wallet names, the dash-qt address book,
//! address and transaction labels, transaction messages, receive requests,
//! user and dust UTXO locks, and engine settings.
//!
//! The schema is created by refinery migrations embedded from `migrations/`.
//! Migrations are append-only and named `V<yyyymmddnn>__<name>.sql`; refinery
//! refuses a database whose applied history diverges from the embedded set
//! and a build with two migrations of the same version.
//!
//! Every method is a short synchronous SQLite call on one connection behind a
//! mutex. Async callers run them off their executor (`spawn_blocking`).

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

mod avatar;
mod dashpay_journal;
pub mod dispatch;
#[cfg(all(debug_assertions, any(test, feature = "durability-sim")))]
pub mod durability_sim;
#[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
pub mod fault;
mod fault_points;
mod holds;
mod mn_withdrawals;
mod payout_barriers;
mod proposals;
mod protx_ops;
mod provenance;
mod registration;
mod rows;
mod shared_sessions;
mod shared_standby;
mod tx_notes;
pub use avatar::AvatarRow;
pub use tx_notes::{NoteImport, TaxCategory, TxNoteRow};

/// A `tx_fiat` row: the price a transaction was first seen at (MP-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxFiat {
    pub txid: String,
    /// ISO 4217.
    pub currency: String,
    /// Fiat per 1 DASH, an exact decimal string.
    pub price: String,
    /// UNIX seconds the price is from.
    pub rate_at: u64,
    /// `ctx` or `bitPayDashCentral`.
    pub source: String,
}
pub use dashpay_journal::{ContestWatch, JournalEntry, JournalPage, JournalRow};
pub use holds::Holder;
pub use mn_withdrawals::{
    NotExecutedEvidence, ProvedDocument, SignedWithdrawal, WithdrawalKeyKind, WithdrawalMark,
    WithdrawalNote, WithdrawalProof, WithdrawalRow, WithdrawalState,
};
pub use payout_barriers::{NewPayoutBarrier, PAYOUT_BARRIERS_BACKFILLED, PayoutBarrierRow};
pub use proposals::ProposalRow;
pub use protx_ops::{AttemptEnd, MasternodeOpRow};
pub use registration::{
    Adoption, LockOutpoint, NewRegistration, RegistrationChange, RegistrationRow,
    RegistrationUpdate,
};
pub use rows::{SqlValue, TableRows};
pub use shared_sessions::{
    AbandonOutcome, INHERITED_REFUSED_CODES, RESEND_IN_PROGRESS, SharedSessionRow,
    SharedSessionUpdate,
};
pub use shared_standby::StandbyRow;

mod embedded {
    refinery::embed_migrations!("./migrations");
}

#[cfg(test)]
mod migration_tests;

/// File name of the metadata database inside a network directory.
pub const APP_DB_FILE: &str = "app.sqlite";

/// File name of its lock file ([`AppDb::open`]), next to it.
pub const APP_DB_LOCK_FILE: &str = "app.sqlite.lock";

/// Settings scope for network-wide values (`settings_kv.scope`).
pub const GLOBAL_SCOPE: &str = "";
pub const CUSTOM_WALLET_NAME: &str = "wallet.custom_name";

/// Settings scope for a wallet's values that describe this installation
/// rather than the wallet (for example "created here"): deleted with the
/// wallet, but not exported to a `.dwbackup`, which carries only the scope
/// equal to the wallet id.
pub fn local_scope(wallet_id: &str) -> String {
    format!("local:{wallet_id}")
}

/// Settings scope for the marks of a wallet's payments to Shielded addresses,
/// which stay when the wallet is removed, as the dispatch journal's do.
pub fn dispatch_scope(wallet_id: &str) -> String {
    format!("shield-dispatch:{wallet_id}")
}

/// The keys, in [`dispatch_scope`], of whom each send from the Shielded balance
/// paid by username, sealed by the vault.
pub const SHIELDED_PAYEE_PREFIX: &str = "shielded_payee/";

/// The `local:` key [`AppDb::insert_dp_contact_payout_durable`] writes
/// beside a payout's row: a row without it was not written on this install
/// (a `.dwbackup` restore), so its source record's absence proves nothing.
pub fn dp_payout_marker(reference: &str) -> String {
    format!("dp_payout/{reference}")
}

/// The `local:` key written with a Shielded-funded registration's created
/// identity (`AppDb::set_registration_funding_durable`): a row naming an
/// identity without it was not named on this install (a `.dwbackup`
/// restore), so the journal's silence about it proves nothing. Its value is
/// the height of the Platform address activity's baseline when it was
/// written, before the create could execute.
pub fn dp_registration_named(identity: &str) -> String {
    format!("dp_registration_named/{identity}")
}

/// The `local:` key the shielded dispatch hook writes, durably, once a
/// Shielded-funded registration's create artifact is in the journal and
/// before the library may send it: with it, a missing artifact proves
/// nothing (a lost or older journal), so the row waits (C-funding F12).
pub fn dp_registration_dispatched(identity: &str) -> String {
    format!("dp_registration_dispatched/{identity}")
}

/// The `local:` key holding the highest height of a proved read that saw
/// the anchor of a Shielded-funded registration's create, by the hex of its
/// transition hash, still recorded: only an absence read above it proves
/// the anchor pruned (C-funding F12). By transition, not identity: a create
/// signed again over the same notes names the same identity.
pub fn dp_registration_anchor_seen(st_hash: &str) -> String {
    format!("dp_registration_anchor_seen/{st_hash}")
}

/// The `local:` key the engine writes, durably and before it settles the
/// journal, once it proves what a Shielded-funded registration's create,
/// by the hex of its transition hash, did: `executed`, `consumed` (its notes
/// are spent, by it or by another spend of them), or that it never executes
/// (`pruned`, `conflicted` or `failed`). This is the engine's own proof; the journal's disposition columns hold only the
/// library's strings (C-funding F12).
pub fn dp_registration_proved(st_hash: &str) -> String {
    format!("dp_registration_proved/{st_hash}")
}

/// The `local:` keys, by address (bech32m), of the fallbacks the wallet's
/// Shielded-funded registrations were given (C-funding F13), each valued
/// its index in the Platform payment account: written durably before its
/// registration may name it, and kept after the registration is gone, so
/// the address is never handed out as a receive address. One no row names
/// and never published ([`DP_REGISTRATION_PUBLISHED_PREFIX`]) is given to
/// the next registration again.
pub const DP_REGISTRATION_FALLBACK_PREFIX: &str = "dp_registration_fallback/";

/// The `local:` keys, by address (bech32m), of the fallbacks a create named
/// (C-funding F13): written durably by the dispatch hook before it names
/// the create in its row, so before the create may leave. Such a fallback
/// is never given to a registration again.
pub const DP_REGISTRATION_PUBLISHED_PREFIX: &str = "dp_registration_published/";

/// [`DP_REGISTRATION_PUBLISHED_PREFIX`]'s key of `address`.
pub fn dp_registration_published(address: &str) -> String {
    format!("{DP_REGISTRATION_PUBLISHED_PREFIX}{address}")
}

/// The `local:` key of the highest index of the Platform payment account
/// the wallet handed out as a receive address (C-funding F13), written
/// durably before the address is: no fallback is taken at or below it.
pub const DP_PLATFORM_RECEIVE_HANDED_OUT: &str = "dp_platform_receive_handed_out";

/// [`DP_REGISTRATION_FALLBACK_PREFIX`]'s key of `address`.
pub fn dp_registration_fallback(address: &str) -> String {
    format!("{DP_REGISTRATION_FALLBACK_PREFIX}{address}")
}

/// The `local:` key the shielded dispatch hook writes, durably, once a
/// payout's artifact is in the journal and before the library may send
/// it: with it, a missing artifact proves nothing (a lost or older
/// journal), so the payout stays held (C-funding P6).
pub fn dp_payout_dispatched(reference: &str) -> String {
    format!("dp_payout_dispatched/{reference}")
}

/// The lock file next to the database at `path` (`<file>.lock`), never the
/// database itself, whose bytes SQLite locks by range.
fn lock_path(path: &Path) -> PathBuf {
    let mut lock = OsString::from(path.as_os_str());
    lock.push(".lock");
    lock.into()
}

/// Opens the lock file without following a final symlink: a second name
/// would be a second lock (DEC-210 (3b)).
fn open_lock_file(path: &Path) -> Result<File> {
    dw_fs::open_sole_file(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidInput => refused(path, &e.to_string()),
        _ => file_error(path, e),
    })
}

fn file_error(path: &Path, source: std::io::Error) -> AppDbError {
    AppDbError::File {
        path: path.to_owned(),
        source,
    }
}

fn refused(path: &Path, what: &str) -> AppDbError {
    file_error(
        path,
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "{what}; the app database and its lock file must each be a regular file with one name"
            ),
        ),
    )
}

/// Which file a database or lock file is: (device, inode). `None` where the
/// platform has no stable id in std (Windows: the gap DEC-210 (3b) accepts
/// there, with symlinks still refused).
type FileId = Option<(u64, u64)>;

#[cfg(unix)]
fn file_id(meta: &std::fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id(_: &std::fs::Metadata) -> FileId {
    None
}

fn lock_id(path: &Path, lock: &File) -> Result<FileId> {
    Ok(file_id(&lock.metadata().map_err(|e| file_error(path, e))?))
}

/// What is at the database's path, not following a final symlink: nothing
/// yet (SQLite creates it), or the one name of a regular file and its id.
fn sole_database(path: &Path) -> Result<Option<FileId>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => match dw_fs::not_sole(&meta) {
            Some(why) => Err(refused(path, &why)),
            None => Ok(Some(file_id(&meta))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(path, e)),
    }
}

/// `path` with its directory resolved: SQLite's `SQLITE_OPEN_NOFOLLOW`
/// refuses a symlink anywhere in the name, and a symlinked directory leads
/// to the same lock file anyway. The file name is kept, so a final symlink
/// is still refused.
#[cfg(unix)]
fn resolve_directory(path: &Path) -> Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| {
        file_error(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "names no file"),
        )
    })?;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = dir.canonicalize().map_err(|e| file_error(dir, e))?;
    Ok(dir.join(name))
}

/// Windows: the name is kept.
#[cfg(not(unix))]
fn resolve_directory(path: &Path) -> Result<PathBuf> {
    Ok(path.to_owned())
}

/// SQLite reads a name starting with `file:` as a URI (the bundled build
/// sets `SQLITE_USE_URI`, whatever the open flags say), which can name the
/// database another way; such a path is refused.
fn refuse_uri(path: &Path) -> Result<()> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"file:"))
    {
        return Err(refused(path, "reads as a SQLite URI"));
    }
    Ok(())
}

/// The lock file is not the database itself: one file with one name at
/// each path is still possible under two mounts of it.
fn refuse_same_file(lock_path: &Path, lock: FileId, database: FileId) -> Result<()> {
    if database.is_some() && lock == database {
        return Err(refused(lock_path, "is the database itself"));
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests: runs once between the database's check and SQLite's open.
    static BEFORE_SQLITE_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
    /// Tests: runs once between the lock file's two opens.
    static BEFORE_SHARED_LOCK: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// Tests: held shared by an open's exclusive probe of the lock file, and
/// exclusively by a test from starting a child process until the child runs.
/// A child being started holds a copy of every descriptor of this process,
/// close-on-exec ones included, until its exec closes them (glibc's
/// `posix_spawn` child; XNU's copies the table the same way). The shared
/// lock of an instance dropped meanwhile lives on in that copy, so a probe
/// in the gap finds the file busy and keeps the removed wallets recorded:
/// safe, but a test expecting them forgotten failed (macOS CI 38570533549,
/// `a_removal_is_kept_while_another_instance_is_open`; 7 of 144 loaded runs
/// of `migration_tests` on Linux).
#[cfg(test)]
pub(crate) static CHILD_STARTS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// The tables keyed by `wallet_id` that [`AppDb::delete_wallet`] clears, each
/// with an insert trigger that skips rows of a removed wallet (migration
/// `V2026101302`, DEC-210). Settings are cleared by scope.
pub(crate) const WALLET_TABLES: [&str; 21] = [
    "wallets",
    "address_book",
    "labels",
    "tx_meta",
    "receive_requests",
    "utxo_locks",
    "dp_main_identity",
    "dp_registration",
    "dp_contest_watch",
    "dp_events",
    "dp_payment_lock",
    "dp_contact_payout",
    "dp_trust_unverified",
    "dp_prefs",
    "dp_contact_info",
    "mg_proposals",
    "masternode_ops",
    "shared_mn_sessions",
    "shared_mn_standby",
    "tx_fiat",
    "tx_notes",
];

#[derive(Debug, thiserror::Error)]
pub enum AppDbError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migration: {0}")]
    Migration(refinery::Error),
    /// A newer build wrote the database: its history has a migration this
    /// build does not. Nothing was changed.
    #[error("migration {migration}, this build supports up to {supported}")]
    SchemaTooNew { migration: String, supported: i64 },
    /// The database or its lock file could not be opened or locked, or was
    /// refused: another name for the file (a symlink, a hard link, a SQLite
    /// URI) or not a regular file.
    #[error("{}: {source}", path.display())]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A value read from the database is outside its schema domain.
    #[error("corrupt row: {0}")]
    Corrupt(String),
    /// The wallet was removed (and not readmitted): the row was not written.
    #[error("wallet {0} was removed")]
    WalletRemoved(String),
    /// The wallet's rows, left by a removal that failed part-way, could not
    /// be deleted: it stays removed and is not readmitted.
    #[error("the removal of wallet {wallet} could not be finished: {source}")]
    RemovalUnfinished {
        wallet: String,
        source: rusqlite::Error,
    },
    /// MG-13 P6: the identity already has an open withdrawal record (the
    /// partial unique index `mn_withdrawals_open`, across processes): the
    /// record was not written. The engine's `withdrawal_pending`.
    #[error("identity {0} has an open withdrawal")]
    WithdrawalPending(String),
    /// MG-13 P4 (b), r4 n1: a payout-change barrier for the masternode
    /// exists: the withdrawal record was not written.
    #[error("a payout change of masternode {0} is pending")]
    PayoutChangePending(String),
    /// MG-13 P6: a state change outside the table (a final state left, a
    /// record that is not open moved into the open set), or one only its own
    /// method makes. Nothing was written.
    #[error("withdrawal state change {from} -> {to} is not allowed here")]
    TransitionRefused {
        from: &'static str,
        to: &'static str,
    },
    /// A caller's argument outside what the write allows; nothing written.
    #[error("invalid write: {0}")]
    Invalid(String),
    /// An armed fault point (debug builds with `fault-inject` only, MG-13
    /// §3): `before_*` with nothing committed, `after_*` with the write
    /// committed.
    #[error("injected fault {0}")]
    Fault(String),
}

pub type Result<T> = std::result::Result<T, AppDbError>;

/// refinery reports one `MissingVersion` both for an applied migration this
/// build does not have and for one of its own that was skipped; only the
/// first is a newer build's database.
fn migration_error(e: refinery::Error) -> AppDbError {
    if let refinery::error::Kind::MissingVersion(missing) = e.kind() {
        let runner = embedded::migrations::runner();
        let known = || runner.get_migrations().iter().map(|m| m.version());
        if known().all(|version| version != missing.version()) {
            return AppDbError::SchemaTooNew {
                migration: missing.to_string(),
                supported: known().max().unwrap_or_default().into(),
            };
        }
    }
    AppDbError::Migration(e)
}

/// A `u64` as SQLite's INTEGER, saturating at `i64::MAX`.
pub(crate) fn sql_u64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// [`AppDb::unfinished`]; a poisoned lock is still a usable set (each
/// change is one insert or removal).
fn unfinished(set: &Mutex<HashSet<String>>) -> MutexGuard<'_, HashSet<String>> {
    set.lock().unwrap_or_else(|p| p.into_inner())
}

/// The keys, in [`local_scope`], of an identity's withdrawals and transfers whose
/// outcome is not known. Only they tell the next one that an earlier one may still
/// execute, and no backup holds them: a restore over what is left of the wallet
/// keeps them. A removal deletes them.
pub const UNCONFIRMED_PREFIX: &str = "platform_identity/unconfirmed/";

/// Deletes every row of `wallet_id`: the tables [`WALLET_TABLES`] and its
/// two settings scopes. Whom its sends paid ([`SHIELDED_PAYEE_PREFIX`]) stays,
/// sealed, with its dispatch marks: versions up to 1.0.2 kept that in its
/// `local:` scope.
fn delete_wallet_rows(tx: &rusqlite::Transaction<'_>, wallet_id: &str) -> rusqlite::Result<()> {
    delete_wallet_rows_but(tx, wallet_id, None)
}

/// [`delete_wallet_rows`] without the `local:` keys under `kept`.
fn delete_wallet_rows_but(
    tx: &rusqlite::Transaction<'_>,
    wallet_id: &str,
    kept: Option<&str>,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE OR IGNORE settings_kv SET scope = ?1 WHERE scope = ?2 AND key GLOB ?3 || '*'",
        params![
            dispatch_scope(wallet_id),
            local_scope(wallet_id),
            SHIELDED_PAYEE_PREFIX
        ],
    )?;
    for table in WALLET_TABLES {
        tx.execute(
            &format!("DELETE FROM {table} WHERE wallet_id = ?1"),
            [wallet_id],
        )?;
    }
    tx.execute(
        "DELETE FROM settings_kv
         WHERE scope = ?1 OR (scope = ?2 AND (?3 IS NULL OR key NOT GLOB ?3 || '*'))",
        params![wallet_id, local_scope(wallet_id), kept],
    )?;
    Ok(())
}

/// `point`'s before-commit fault, inside the write's transaction (MG-13 §3).
#[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
fn fault_before(conn: &Connection, point: &'static str) -> Result<()> {
    fault::hit_on(conn, point, fault::Stage::Before)
}

#[cfg(not(all(debug_assertions, any(test, feature = "fault-inject"))))]
#[inline(always)]
fn fault_before(_conn: &Connection, _point: &'static str) -> Result<()> {
    Ok(())
}

/// A write transaction that takes the write lock at its start (waiting up to
/// the busy timeout), so a read in it can't be overtaken by another
/// connection's commit before its own write (MG-13 P6, P16).
fn write_transaction(conn: &Connection) -> rusqlite::Result<rusqlite::Transaction<'_>> {
    rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
}

/// Address-book page an entry belongs to (dash-qt `AddressTableModel` purpose).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BookPurpose {
    Send,
    Receive,
}

impl BookPurpose {
    fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Receive => "receive",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "send" => Ok(Self::Send),
            "receive" => Ok(Self::Receive),
            other => Err(AppDbError::Corrupt(format!(
                "address_book.purpose {other:?}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookEntry {
    pub address: String,
    /// `None` when the address has no label (dash-qt shows "(no label)").
    pub label: Option<String>,
    pub purpose: BookPurpose,
    pub created_at: u64,
}

/// What a label is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelKind {
    Address,
    Tx,
}

impl LabelKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Tx => "tx",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveRequestRow {
    pub include_username: Option<bool>,
    pub id: i64,
    pub created_at: u64,
    pub address: String,
    pub amount: Option<u64>,
    pub label: Option<String>,
    pub message: Option<String>,
}

/// Why an outpoint is excluded from automatic coin selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockReason {
    /// "Lock unspent" (QT-070).
    Manual,
    /// Dust attack protection (QT-075).
    Dust,
}

impl LockReason {
    fn parse(s: &str) -> Result<Self> {
        match s {
            "manual" => Ok(Self::Manual),
            "dust" => Ok(Self::Dust),
            other => Err(AppDbError::Corrupt(format!("utxo_locks.reason {other:?}"))),
        }
    }
}

/// A `dp_payment_lock` row (DP3-01): payments from `identity` to `contact`
/// wait for `txid`'s outcome, locked at `since`; `inputs` are its
/// comma-separated `txid:vout` outpoints, with dw-engine's own entries around
/// them (`payment_locks.rs`, `Locked`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpPaymentLockRow {
    pub identity: String,
    pub contact: String,
    pub txid: String,
    pub since: u64,
    pub inputs: String,
}

/// What holds a pair's payments: a `dp_payment_lock` row's txid, or a
/// `pending` payout's reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairHolder {
    Core(String),
    Payout {
        reference: String,
        source: String,
        since: u64,
    },
}

impl PairHolder {
    /// The holder's txid or reference.
    pub fn id(&self) -> &str {
        match self {
            Self::Core(txid) => txid,
            Self::Payout { reference, .. } => reference,
        }
    }
}

/// A `dp_contact_payout` row (C-funding D-C5, P6): a contact payment from
/// the Shielded or Platform balance; `pending` locks the pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpContactPayoutRow {
    pub reference: String,
    pub identity: String,
    pub contact: String,
    /// `shielded` or `platform`.
    pub source: String,
    pub st_hash: Option<String>,
    pub address: String,
    pub credits: u64,
    pub expected_duffs: u64,
    pub note: Option<String>,
    /// `pending`, `sent` or `not_sent`.
    pub state: String,
    pub since: u64,
}

/// Settings and lock rows of one wallet as they were before
/// [`AppDb::write_settings_and_locks`] replaced them, and the settings rows
/// a backup's rows added, which putting them back deletes.
#[derive(Debug, Clone, PartialEq)]
pub struct PriorRows {
    wallet_id: String,
    settings: Vec<(String, Option<String>)>,
    locks: Vec<PriorLock>,
    /// Settings rows a backup's rows added (rowids).
    added_settings: Vec<i64>,
}

/// A backup's rows of one wallet, for [`AppDb::write_settings_and_locks`].
#[derive(Debug, Clone, Copy)]
pub struct BackupRows<'a> {
    pub tables: &'a [TableRows],
    /// The wallet's rows stored already (an interrupted restore's, of a
    /// wallet not registered) are deleted first, as [`AppDb::readmit_wallet`]
    /// deletes a removed wallet's: the proposals its removal kept stay.
    pub replace: bool,
}

/// An outpoint and its lock row (reason, created, released), if it had one.
type PriorLock = (String, u32, Option<(String, i64, Option<i64>)>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockRow {
    pub txid: String,
    pub vout: u32,
    pub reason: LockReason,
    pub created_at: u64,
    /// Set when the user unlocked a dust lock. A released row does not lock
    /// the coin; it only stops dust protection from locking it again.
    pub released_at: Option<u64>,
}

impl LockRow {
    /// Whether the lock is not released. A dust lock holds its coin only while
    /// the engine's limit says so.
    pub fn is_locked(&self) -> bool {
        self.released_at.is_none()
    }
}

pub struct AppDb {
    conn: Mutex<Connection>,
    /// A shared lock on the database's lock file for as long as this
    /// instance lives, a job still holding it after its session closed
    /// included: while it is held, no open forgets the removed wallets
    /// (DEC-210). With it, the id of the database file the lock is for.
    /// `None` in memory.
    _alive: Option<(File, FileId)>,
    /// Wallets whose [`Self::delete_wallet`] failed in this instance, even
    /// before it could record them as removed: their readmission deletes
    /// their rows first. Used with `conn` held.
    unfinished: Mutex<HashSet<String>>,
}

/// The largest database a wallet's removal rebuilds: about a second's work.
const MAX_REBUILD_BYTES: i64 = 32 * 1024 * 1024;

/// Empties the write-ahead log into the database; fails while a reader holds
/// it.
fn truncate_wal(conn: &Connection) -> Result<()> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(AppDbError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some("the WAL could not be truncated".into()),
        )));
    }
    Ok(())
}

impl AppDb {
    /// Opens (creating if needed) the database at `path` and applies pending
    /// migrations. When no other instance of the file is open, in this
    /// process or another, it forgets the removed wallets: no write of
    /// theirs can still be running (DEC-210). Rows a removal that failed
    /// part-way left are deleted first.
    ///
    /// Needs a file system whose advisory locks work per open file (local
    /// disks, as SQLite's WAL mode does): without lock support the open
    /// fails, and an NFS emulation of `flock` does not keep the removed
    /// wallets of instances in the same process.
    ///
    /// The lock file is named after `path`, so the database must have no
    /// other name that leads to another lock file: a symlink, a second hard
    /// link or a `file:` URI is refused (DEC-210 (3b)). Symlinked
    /// directories above it are fine; they lead to the same lock file.
    pub fn open(path: &Path) -> Result<Self> {
        refuse_uri(path)?;
        let path = &resolve_directory(path)?;
        let before = sole_database(path)?;
        let lock_path = lock_path(path);
        // Exclusive, on a handle of its own and before this instance's
        // shared lock: granted only while no instance holds one. Never
        // waited for; without it the removed wallets stay recorded.
        let sole = open_lock_file(&lock_path)?;
        let lock = lock_id(&lock_path, &sole)?;
        #[cfg(test)]
        let starts = CHILD_STARTS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let alone = match sole.try_lock() {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!(error = %e, "app database open elsewhere: the removed wallets stay recorded");
                false
            }
        };
        #[cfg(test)]
        drop(starts);
        #[cfg(test)]
        if let Some(hook) = BEFORE_SQLITE_OPEN.take() {
            hook();
        }
        // No URI and no symlink. The database file itself is never opened
        // here: closing a descriptor of it would drop SQLite's POSIX locks.
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        // SQLite opened the file checked, or created it just now.
        let database = match sole_database(path)? {
            Some(id) if before.is_none_or(|before| before == id) => id,
            _ => return Err(refused(path, "changed while it was opened")),
        };
        refuse_same_file(&lock_path, lock, database)?;
        let mut db = Self::init(conn)?;
        if alone {
            db.forget_removals();
        }
        // Released before the shared lock is taken, on a handle of its own:
        // a shared lock of a second handle would wait for this one (on
        // Windows, and with `flock` the conversion is not atomic either).
        // An open in the gap may forget the removals again, which is safe:
        // this instance has written nothing yet. The handle stays open
        // until the second one is compared: a file still open keeps its
        // inode, so a replacement cannot reuse it (ext4 hands a freed inode
        // number straight back) and pass for the file checked.
        // (Windows refuses to unlock a handle that holds no lock.)
        if alone {
            sole.unlock().map_err(|e| file_error(&lock_path, e))?;
        }
        #[cfg(test)]
        if let Some(hook) = BEFORE_SHARED_LOCK.take() {
            hook();
        }
        let alive = open_lock_file(&lock_path)?;
        if lock_id(&lock_path, &alive)? != lock {
            return Err(refused(&lock_path, "changed while it was opened"));
        }
        drop(sole);
        alive.lock_shared().map_err(|e| file_error(&lock_path, e))?;
        // Deleting or replacing the lock file from outside after this
        // returns leaves the lock on a file later opens no longer see (an
        // accepted residual, m4 item 42); nothing here removes it.
        db._alive = Some((alive, database));
        Ok(db)
    }

    /// A private in-memory database (tests, fixture tooling).
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // A deleted row is overwritten, not only unlinked: a removed wallet's
        // notes and labels leave the file.
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        embedded::migrations::runner()
            .set_abort_divergent(true)
            .set_abort_missing(true)
            .set_grouped(true)
            .run(&mut conn)
            .map_err(migration_error)?;
        Ok(Self {
            conn: Mutex::new(conn),
            _alive: None,
            unfinished: Mutex::default(),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the guard cannot leave SQLite half-written
        // (each statement or transaction is atomic), so a poisoned lock is
        // still a usable connection.
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A fault point at `stage` of `point` on this database (debug builds
    /// with `fault-inject`; [`fault`]): the engine's own points (MG-13 §3).
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    pub fn fault_point(&self, point: &str, stage: fault::Stage) -> Result<()> {
        fault::hit_on(&self.conn(), point, stage)
    }

    /// `point`'s after-commit fault, once the write's transaction committed
    /// and the connection is released.
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    fn fault_after(&self, point: &'static str) -> Result<()> {
        self.fault_point(point, fault::Stage::After)
    }

    #[cfg(not(all(debug_assertions, any(test, feature = "fault-inject"))))]
    #[inline(always)]
    fn fault_after(&self, _point: &'static str) -> Result<()> {
        Ok(())
    }

    /// Highest applied migration version.
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT MAX(version) FROM refinery_schema_history",
            [],
            |r| r.get(0),
        )?)
    }

    // ---- wallets ----

    /// Sets the display name of a wallet, creating the row on first use.
    pub fn set_wallet_name(&self, wallet_id: &str, name: &str, now: u64) -> Result<()> {
        Self::put_wallet_name(&self.conn(), wallet_id, name, now)
    }

    pub fn set_wallet_name_with_custom(
        &self,
        wallet_id: &str,
        name: &str,
        now: u64,
        custom_name: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        Self::put_wallet_name(&tx, wallet_id, name, now)?;
        Self::put_setting(&tx, wallet_id, CUSTOM_WALLET_NAME, custom_name)?;
        tx.commit()?;
        Ok(())
    }

    fn put_wallet_name(conn: &Connection, wallet_id: &str, name: &str, now: u64) -> Result<()> {
        conn.execute(
            "INSERT INTO wallets (wallet_id, name, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (wallet_id) DO UPDATE SET name = excluded.name",
            params![wallet_id, name, now as i64],
        )?;
        Ok(())
    }

    /// `(wallet_id, name)` for every named wallet, oldest first.
    pub fn wallet_names(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT wallet_id, name FROM wallets ORDER BY created_at, wallet_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `(wallet_id, name, created_at)` for every named wallet, in the order
    /// the rows were added (oldest first, insertion order within a second).
    pub fn wallets(&self) -> Result<Vec<(String, String, u64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT wallet_id, name, created_at FROM wallets ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes every row that belongs to `wallet_id` (wallet removal) and
    /// records the wallet as removed: until [`Self::readmit_wallet`], or an
    /// open with no other instance of the file alive ([`Self::open`]),
    /// inserts of its rows are skipped (DEC-210), so a write still under way
    /// when the wallet was removed leaves nothing behind.
    ///
    /// The record is committed first, on its own (the migration's "in the
    /// transaction that deletes its rows" predates this): if deleting the
    /// rows then fails, the wallet stays recorded as removed, and its
    /// readmission or the next such open deletes them before anything else.
    /// Whatever failed, this instance remembers the wallet, so its
    /// readmission deletes the rows even if the record could not be written.
    pub fn delete_wallet(&self, wallet_id: &str) -> Result<()> {
        self.delete_wallet_and_set(wallet_id, None)
    }

    /// [`Self::delete_wallet`], writing `setting` (scope, key, value) in the
    /// transaction that deletes the wallet's rows: both or neither.
    pub fn delete_wallet_and_set(
        &self,
        wallet_id: &str,
        setting: Option<(&str, &str, &str)>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let delete = |conn: &mut Connection| -> Result<()> {
            conn.execute(
                "INSERT OR IGNORE INTO removed_wallets (wallet_id) VALUES (?1)",
                [wallet_id],
            )?;
            let tx = conn.transaction()?;
            delete_wallet_rows(&tx, wallet_id)?;
            if let Some((scope, key, value)) = setting {
                Self::put_setting(&tx, scope, key, Some(value))?;
            }
            tx.commit()?;
            Ok(())
        };
        let deleted = delete(&mut conn);
        let mut failed = unfinished(&self.unfinished);
        match deleted {
            Ok(()) => failed.remove(wallet_id),
            Err(_) => failed.insert(wallet_id.to_owned()),
        };
        deleted
    }

    /// Forgets every wallet recorded as removed (an open with no other
    /// instance alive: no write of it can be under way), deleting first the
    /// rows a removal that failed part-way left. If they cannot be deleted
    /// the records stay, so the wallets' readmission deletes them.
    fn forget_removals(&self) {
        let mut conn = self.conn();
        let forget = |conn: &mut Connection| -> rusqlite::Result<()> {
            let tx = conn.transaction()?;
            let removed = tx
                .prepare("SELECT wallet_id FROM removed_wallets")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for wallet_id in &removed {
                delete_wallet_rows(&tx, wallet_id)?;
            }
            tx.execute("DELETE FROM removed_wallets", [])?;
            tx.commit()
        };
        if let Err(e) = forget(&mut conn) {
            tracing::warn!(error = %e, "kept the removed wallets' records: their rows could not be deleted");
        }
    }

    /// Lets rows of `wallet_id` be written again after
    /// [`Self::delete_wallet`]: an import of the wallet calls it before its
    /// first write. Whether the wallet was removed (recorded, or its
    /// removal failed in this instance).
    ///
    /// Rows a removal that failed part-way left are deleted in the same
    /// transaction; if they cannot be, the wallet stays removed and the call
    /// fails ([`AppDbError::RemovalUnfinished`]). Then the proposals its
    /// last removal kept are back ([`Self::keep_proposals`]).
    pub fn readmit_wallet(&self, wallet_id: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM removed_wallets WHERE wallet_id = ?1",
            [wallet_id],
        )? > 0;
        if !(removed || unfinished(&self.unfinished).contains(wallet_id)) {
            proposals::restore_kept(&tx, wallet_id)?;
            tx.commit()?;
            return Ok(false);
        }
        let unfinished_by = |source| AppDbError::RemovalUnfinished {
            wallet: wallet_id.to_owned(),
            source,
        };
        delete_wallet_rows(&tx, wallet_id).map_err(unfinished_by)?;
        // Its own error, not `RemovalUnfinished`: the dropped transaction
        // brings the rows and the removal record back, so the wallet stays
        // removed and the import fails closed.
        proposals::restore_kept(&tx, wallet_id)?;
        tx.commit().map_err(unfinished_by)?;
        unfinished(&self.unfinished).remove(wallet_id);
        Ok(true)
    }

    // ---- address book ----

    /// Entries of one wallet, optionally of one purpose, ordered by label
    /// (case-insensitive, unlabelled last) then address, as dash-qt sorts.
    pub fn address_book(
        &self,
        wallet_id: &str,
        purpose: Option<BookPurpose>,
    ) -> Result<Vec<BookEntry>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT b.address, l.label, b.purpose, b.created_at
             FROM address_book b
             LEFT JOIN labels l
               ON l.wallet_id = b.wallet_id AND l.kind = 'address' AND l.target = b.address
             WHERE b.wallet_id = ?1 AND (?2 IS NULL OR b.purpose = ?2)
             ORDER BY l.label IS NULL, l.label COLLATE NOCASE, b.address",
        )?;
        let rows = stmt.query_map(params![wallet_id, purpose.map(BookPurpose::as_str)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (address, label, purpose, created_at) = row?;
            Ok(BookEntry {
                address,
                label,
                purpose: BookPurpose::parse(&purpose)?,
                created_at: created_at as u64,
            })
        })
        .collect()
    }

    pub fn book_entry(&self, wallet_id: &str, address: &str) -> Result<Option<BookEntry>> {
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT b.purpose, b.created_at, l.label
                 FROM address_book b
                 LEFT JOIN labels l
                   ON l.wallet_id = b.wallet_id AND l.kind = 'address' AND l.target = b.address
                 WHERE b.wallet_id = ?1 AND b.address = ?2",
                params![wallet_id, address],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(purpose, created_at, label)| {
            Ok(BookEntry {
                address: address.to_string(),
                label,
                purpose: BookPurpose::parse(&purpose)?,
                created_at: created_at as u64,
            })
        })
        .transpose()
    }

    /// Inserts or updates an address-book entry and its label in one
    /// transaction. An existing row keeps its `created_at`. An empty label
    /// clears the label (dash-qt stores "" and shows "(no label)").
    pub fn upsert_book_entry(
        &self,
        wallet_id: &str,
        address: &str,
        purpose: BookPurpose,
        label: &str,
        now: u64,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO address_book (wallet_id, address, purpose, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (wallet_id, address) DO UPDATE SET purpose = excluded.purpose",
            params![wallet_id, address, purpose.as_str(), now as i64],
        )?;
        write_label(
            &tx,
            wallet_id,
            LabelKind::Address,
            address,
            Some(label),
            now,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Removes an entry and its address label. Returns whether it existed.
    pub fn delete_book_entry(&self, wallet_id: &str, address: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "DELETE FROM address_book WHERE wallet_id = ?1 AND address = ?2",
            params![wallet_id, address],
        )?;
        if n > 0 {
            write_label(&tx, wallet_id, LabelKind::Address, address, None, 0)?;
        }
        tx.commit()?;
        Ok(n > 0)
    }

    // ---- labels ----

    /// Sets (`Some`, non-empty) or clears (`None` or empty) a label.
    pub fn set_label(
        &self,
        wallet_id: &str,
        kind: LabelKind,
        target: &str,
        label: Option<&str>,
        now: u64,
    ) -> Result<()> {
        write_label(&self.conn(), wallet_id, kind, target, label, now)
    }

    pub fn label(&self, wallet_id: &str, kind: LabelKind, target: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT label FROM labels WHERE wallet_id = ?1 AND kind = ?2 AND target = ?3",
                params![wallet_id, kind.as_str(), target],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Every label of one kind as `(target, label)`.
    pub fn labels(&self, wallet_id: &str, kind: LabelKind) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT target, label FROM labels WHERE wallet_id = ?1 AND kind = ?2")?;
        let rows = stmt.query_map(params![wallet_id, kind.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- transaction metadata ----

    /// Stores the payment message(s) of a sent transaction. `None` clears it.
    pub fn set_tx_message(
        &self,
        wallet_id: &str,
        txid: &str,
        message: Option<&str>,
        now: u64,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO tx_meta (wallet_id, txid, message, created_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (wallet_id, txid) DO UPDATE SET message = excluded.message",
            params![wallet_id, txid, message, now as i64],
        )?;
        Ok(())
    }

    /// Records `now` as the first-seen time of each txid that has no
    /// `tx_meta` row yet. Existing rows (and their messages) are untouched.
    pub fn note_txs_seen(&self, wallet_id: &str, txids: &[String], now: u64) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO tx_meta (wallet_id, txid, message, created_at) VALUES (?1, ?2, NULL, ?3)
                 ON CONFLICT (wallet_id, txid) DO NOTHING",
            )?;
            for txid in txids {
                stmt.execute(params![wallet_id, txid, now as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Stamps each transaction with the price it was first seen at
    /// (`tx_fiat`, MP-01): a transaction that has a stamp keeps it.
    pub fn stamp_tx_fiat(&self, wallet_id: &str, stamps: &[TxFiat], now: u64) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO tx_fiat (wallet_id, txid, currency, price, rate_at, source, stamped_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (wallet_id, txid) DO NOTHING",
            )?;
            for s in stamps {
                stmt.execute(params![
                    wallet_id,
                    s.txid,
                    s.currency,
                    s.price,
                    s.rate_at as i64,
                    s.source,
                    now as i64
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every `tx_fiat` stamp of a wallet.
    pub fn tx_fiat(&self, wallet_id: &str) -> Result<Vec<TxFiat>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT txid, currency, price, rate_at, source FROM tx_fiat WHERE wallet_id = ?1",
        )?;
        let rows = stmt.query_map([wallet_id], |r| {
            Ok(TxFiat {
                txid: r.get(0)?,
                currency: r.get(1)?,
                price: r.get(2)?,
                rate_at: r.get::<_, i64>(3)? as u64,
                source: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `(txid, created_at)` of every `tx_meta` row of a wallet: when this
    /// device first saw (or sent) the transaction.
    pub fn tx_seen_times(&self, wallet_id: &str) -> Result<Vec<(String, u64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT txid, created_at FROM tx_meta WHERE wallet_id = ?1")?;
        let rows = stmt.query_map([wallet_id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn tx_message(&self, wallet_id: &str, txid: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT message FROM tx_meta WHERE wallet_id = ?1 AND txid = ?2",
                params![wallet_id, txid],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    // ---- receive requests ----

    /// Stores a request and returns its id (`WalletRemoved` once the wallet
    /// was removed, DEC-210).
    pub fn add_receive_request(
        &self,
        wallet_id: &str,
        created_at: u64,
        address: &str,
        amount: Option<u64>,
        label: Option<&str>,
        message: Option<&str>,
    ) -> Result<i64> {
        self.add_receive_request_with_username(
            wallet_id, created_at, address, amount, label, message, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_receive_request_with_username(
        &self,
        wallet_id: &str,
        created_at: u64,
        address: &str,
        amount: Option<u64>,
        label: Option<&str>,
        message: Option<&str>,
        include_username: Option<bool>,
    ) -> Result<i64> {
        let amount = amount
            .map(|a| i64::try_from(a).map_err(|_| AppDbError::Corrupt(format!("amount {a}"))))
            .transpose()?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO receive_requests (wallet_id, created_at, address, amount, label, message, include_username)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                wallet_id,
                created_at as i64,
                address,
                amount,
                label,
                message,
                include_username
            ],
        )?;
        if conn.changes() == 0 {
            return Err(AppDbError::WalletRemoved(wallet_id.to_owned()));
        }
        Ok(conn.last_insert_rowid())
    }

    /// Requests of one wallet, newest first.
    pub fn receive_requests(&self, wallet_id: &str) -> Result<Vec<ReceiveRequestRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, created_at, address, amount, label, message, include_username FROM receive_requests
             WHERE wallet_id = ?1 ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([wallet_id], |r| {
            Ok(ReceiveRequestRow {
                id: r.get(0)?,
                created_at: r.get::<_, i64>(1)? as u64,
                address: r.get(2)?,
                amount: r.get::<_, Option<i64>>(3)?.map(|a| a as u64),
                label: r.get(4)?,
                message: r.get(5)?,
                include_username: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns whether the request existed.
    pub fn delete_receive_request(&self, wallet_id: &str, id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "DELETE FROM receive_requests WHERE wallet_id = ?1 AND id = ?2",
            params![wallet_id, id],
        )? > 0)
    }

    // ---- UTXO locks ----

    /// Locks an outpoint by the user. Replaces a dust row (released or not).
    pub fn lock_manual(&self, wallet_id: &str, txid: &str, vout: u32, now: u64) -> Result<()> {
        Self::lock_manual_on(&self.conn(), wallet_id, txid, vout, now)
    }

    /// Sets `settings` in wallet scope `wallet_id` and a manual lock on each
    /// of `locks`, then inserts `backup`'s rows as
    /// [`Self::import_wallet_rows`] does, all in one transaction, and returns
    /// what the settings and locks replaced, and the settings rows the
    /// backup's rows added, for [`Self::restore_settings_and_locks`]. Where a key already has a
    /// value, `merge(key, stored, new)` is what is stored, read and written
    /// in the same transaction.
    pub fn write_settings_and_locks(
        &self,
        wallet_id: &str,
        settings: &[(&str, String)],
        merge: &dyn Fn(&str, &str, &str) -> String,
        locks: &[(String, u32)],
        now: u64,
        backup: Option<BackupRows<'_>>,
    ) -> Result<PriorRows> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(BackupRows { replace: true, .. }) = backup {
            delete_wallet_rows_but(&tx, wallet_id, Some(UNCONFIRMED_PREFIX))?;
            proposals::restore_kept(&tx, wallet_id)?;
        }
        let mut prior = PriorRows {
            wallet_id: wallet_id.to_owned(),
            settings: Vec::with_capacity(settings.len()),
            locks: Vec::with_capacity(locks.len()),
            added_settings: Vec::new(),
        };
        for (key, value) in settings {
            let old = tx
                .query_row(
                    "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
                    params![wallet_id, key],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            let value = match &old {
                Some(stored) => merge(key, stored, value),
                None => value.clone(),
            };
            Self::put_setting(&tx, wallet_id, key, Some(&value))?;
            prior.settings.push(((*key).to_owned(), old));
        }
        for (txid, vout) in locks {
            let old = tx
                .query_row(
                    "SELECT reason, created_at, released_at FROM utxo_locks
                     WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3",
                    params![wallet_id, txid, vout],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Self::lock_manual_on(&tx, wallet_id, txid, *vout, now)?;
            prior.locks.push((txid.clone(), *vout, old));
        }
        if let Some(backup) = backup {
            // The settings rows it adds (by rowid: a key need not be
            // UTF-8), deleted again by the put-back.
            let rowids = |tx: &rusqlite::Transaction<'_>| -> Result<HashSet<i64>> {
                let mut stmt = tx.prepare("SELECT rowid FROM settings_kv WHERE scope = ?1")?;
                let ids = stmt.query_map([wallet_id], |r| r.get(0))?;
                Ok(ids.collect::<rusqlite::Result<_>>()?)
            };
            let before = rowids(&tx)?;
            rows::insert_rows(&tx, wallet_id, backup.tables)?;
            let added = rowids(&tx)?.into_iter().filter(|id| !before.contains(id));
            prior.added_settings.extend(added);
        }
        tx.commit()?;
        Ok(prior)
    }

    /// What `keys` hold in wallet scope `wallet_id` now, for
    /// [`Self::restore_settings_and_locks`] to put back after later writes.
    pub fn prior_settings(&self, wallet_id: &str, keys: &[String]) -> Result<PriorRows> {
        let conn = self.conn();
        let mut settings = Vec::with_capacity(keys.len());
        for key in keys {
            let old = conn
                .query_row(
                    "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
                    params![wallet_id, key],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            settings.push((key.clone(), old));
        }
        Ok(PriorRows {
            wallet_id: wallet_id.to_owned(),
            settings,
            locks: Vec::new(),
            added_settings: Vec::new(),
        })
    }

    /// Puts back, in one transaction, what
    /// [`Self::write_settings_and_locks`] replaced.
    pub fn restore_settings_and_locks(&self, prior: &PriorRows) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let id = &prior.wallet_id;
        for rowid in &prior.added_settings {
            tx.execute(
                "DELETE FROM settings_kv WHERE rowid = ?1 AND scope = ?2",
                params![rowid, id],
            )?;
        }
        // Newest first, so a key or outpoint written twice ends as it began.
        for (key, value) in prior.settings.iter().rev() {
            Self::put_setting(&tx, id, key, value.as_deref())?;
        }
        for (txid, vout, old) in prior.locks.iter().rev() {
            match old {
                Some((reason, created_at, released_at)) => tx.execute(
                    "UPDATE utxo_locks SET reason = ?4, created_at = ?5, released_at = ?6
                     WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3",
                    params![id, txid, vout, reason, created_at, released_at],
                )?,
                None => tx.execute(
                    "DELETE FROM utxo_locks WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3",
                    params![id, txid, vout],
                )?,
            };
        }
        tx.commit()?;
        Ok(())
    }

    /// [`Self::lock_manual`] on `conn`, inside a caller's transaction.
    pub(crate) fn lock_manual_on(
        conn: &Connection,
        wallet_id: &str,
        txid: &str,
        vout: u32,
        now: u64,
    ) -> Result<()> {
        conn.execute(
            "INSERT INTO utxo_locks (wallet_id, txid, vout, reason, created_at, released_at)
             VALUES (?1, ?2, ?3, 'manual', ?4, NULL)
             ON CONFLICT (wallet_id, txid, vout)
             DO UPDATE SET reason = 'manual', created_at = excluded.created_at, released_at = NULL",
            params![wallet_id, txid, vout, now as i64],
        )?;
        Ok(())
    }

    /// Dust-locks an outpoint unless a row already exists for it: a manual
    /// lock stays manual and a released dust lock stays released. Returns
    /// whether a new lock was written.
    pub fn lock_dust(&self, wallet_id: &str, txid: &str, vout: u32, now: u64) -> Result<bool> {
        Ok(self.conn().execute(
            "INSERT OR IGNORE INTO utxo_locks (wallet_id, txid, vout, reason, created_at)
             VALUES (?1, ?2, ?3, 'dust', ?4)",
            params![wallet_id, txid, vout, now as i64],
        )? > 0)
    }

    /// Unlocks an outpoint: deletes a manual lock, marks a dust lock released.
    /// Returns whether a lock was active.
    pub fn unlock(&self, wallet_id: &str, txid: &str, vout: u32, now: u64) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let active = Self::unlock_on(&tx, wallet_id, txid, vout, now)?;
        tx.commit()?;
        Ok(active)
    }

    /// [`Self::unlock`] on `conn`, inside a caller's transaction.
    pub(crate) fn unlock_on(
        tx: &Connection,
        wallet_id: &str,
        txid: &str,
        vout: u32,
        now: u64,
    ) -> Result<bool> {
        let deleted = tx.execute(
            "DELETE FROM utxo_locks
             WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3 AND reason = 'manual'",
            params![wallet_id, txid, vout],
        )?;
        let released = tx.execute(
            "UPDATE utxo_locks SET released_at = ?4
             WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3 AND reason = 'dust'
               AND released_at IS NULL",
            params![wallet_id, txid, vout, now as i64],
        )?;
        Ok(deleted + released > 0)
    }

    /// Every lock row of a wallet, released dust rows included.
    pub fn locks(&self, wallet_id: &str) -> Result<Vec<LockRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT txid, vout, reason, created_at, released_at FROM utxo_locks
             WHERE wallet_id = ?1 ORDER BY created_at, txid, vout",
        )?;
        let rows = stmt.query_map([wallet_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (txid, vout, reason, created_at, released_at) = row?;
            Ok(LockRow {
                txid,
                vout,
                reason: LockReason::parse(&reason)?,
                created_at: created_at as u64,
                released_at: released_at.map(|t| t as u64),
            })
        })
        .collect()
    }

    /// Drops lock rows whose outpoint is no longer unspent (`keep` returns
    /// `false`). Returns how many rows were removed.
    pub fn prune_locks(&self, wallet_id: &str, keep: impl Fn(&str, u32) -> bool) -> Result<usize> {
        let stale: Vec<(String, u32)> = self
            .locks(wallet_id)?
            .into_iter()
            .filter(|row| !keep(&row.txid, row.vout))
            .map(|row| (row.txid, row.vout))
            .collect();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (txid, vout) in &stale {
            tx.execute(
                "DELETE FROM utxo_locks WHERE wallet_id = ?1 AND txid = ?2 AND vout = ?3",
                params![wallet_id, txid, vout],
            )?;
        }
        tx.commit()?;
        Ok(stale.len())
    }

    // ---- governance registrations (MG-02 D80) ----

    /// Every stored `(proTxHash, ProRegTx bytes)`, unchecked: the caller
    /// verifies each and deletes the ones that fail.
    pub fn governance_registrations(&self) -> Result<Vec<([u8; 32], Vec<u8>)>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT pro_tx_hash, registration FROM governance_registrations")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (key, bytes) = row?;
            // The CHECK keeps every key 32 bytes long.
            if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                out.push((key, bytes));
            }
        }
        Ok(out)
    }

    /// Stores (or replaces) registrations and deletes `remove`, in one
    /// transaction.
    pub fn update_governance_registrations(
        &self,
        put: &[([u8; 32], Vec<u8>)],
        remove: &[[u8; 32]],
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (key, bytes) in put {
            tx.execute(
                "INSERT OR REPLACE INTO governance_registrations (pro_tx_hash, registration)
                 VALUES (?1, ?2)",
                params![key.as_slice(), bytes],
            )?;
        }
        for key in remove {
            tx.execute(
                "DELETE FROM governance_registrations WHERE pro_tx_hash = ?1",
                params![key.as_slice()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---- settings ----

    pub fn setting(&self, scope: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
                params![scope, key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The values of `key` in every wallet's `local:` scope
    /// ([`local_scope`]), as `(wallet id, value)` in wallet id order. A row
    /// whose scope or value is not UTF-8 text is skipped.
    pub fn local_settings_of_key(&self, key: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT scope, value FROM settings_kv
             WHERE key = ?1 AND scope >= 'local:' AND scope < 'local;' ORDER BY scope",
        )?;
        let mut rows = stmt.query([key])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let text = |i: usize| r.get_ref(i).ok().and_then(|v| v.as_str().ok());
            if let (Some(scope), Some(value)) = (text(0), text(1))
                && let Some(wallet) = scope.strip_prefix("local:")
            {
                out.push((wallet.to_owned(), value.to_owned()));
            }
        }
        Ok(out)
    }

    /// The wallets with a value for `key` in their `local:` scope, in scope
    /// order, whatever the value is: also one that is not UTF-8 text.
    pub fn local_wallets_with_key(&self, key: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT scope FROM settings_kv
             WHERE key = ?1 AND scope >= 'local:' AND scope < 'local;' ORDER BY scope",
        )?;
        let mut rows = stmt.query([key])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let scope = r.get_ref(0).ok().and_then(|v| v.as_str().ok());
            out.extend((scope.and_then(|s| s.strip_prefix("local:"))).map(str::to_owned));
        }
        Ok(out)
    }

    /// The settings whose key starts with `prefix` in every wallet's `local:`
    /// scope ([`local_scope`]), as `(wallet id, key, value)` in scope and key
    /// order. A row whose scope, key or value is not UTF-8 text is skipped.
    pub fn local_settings_with_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, String, String)>> {
        let conn = self.conn();
        #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
        fault::hit_on(
            &conn,
            &format!("local_settings.read_{prefix}"),
            fault::Stage::Before,
        )?;
        let mut stmt = conn.prepare(
            "SELECT scope, key, value FROM settings_kv
             WHERE scope >= 'local:' AND scope < 'local;' AND substr(key, 1, ?2) = ?1
             ORDER BY scope, key",
        )?;
        let mut rows = stmt.query(params![prefix, prefix.chars().count() as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let text = |i: usize| r.get_ref(i).ok().and_then(|v| v.as_str().ok());
            if let (Some(scope), Some(key), Some(value)) = (text(0), text(1), text(2))
                && let Some(wallet) = scope.strip_prefix("local:")
            {
                out.push((wallet.to_owned(), key.to_owned(), value.to_owned()));
            }
        }
        Ok(out)
    }

    /// Sets `key` of `scope` (`None` deletes it) and deletes `cleared` from
    /// every wallet's `local:` scope, in one transaction.
    pub fn set_setting_clearing_local(
        &self,
        scope: &str,
        key: &str,
        value: Option<&str>,
        cleared: &str,
    ) -> Result<()> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        Self::put_setting(&tx, scope, key, value)?;
        tx.execute(
            "DELETE FROM settings_kv WHERE key = ?1 AND scope >= 'local:' AND scope < 'local;'",
            [cleared],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Sets a value, or deletes the key for `None`.
    pub fn set_setting(&self, scope: &str, key: &str, value: Option<&str>) -> Result<()> {
        Self::put_setting(&self.conn(), scope, key, value)
    }

    /// [`Self::set_setting`], durable against power loss when it returns
    /// `Ok` (as [`Self::set_dp_payment_lock_durable`]): for a setting a
    /// later write elsewhere relies on, such as an id that must be gone
    /// before another store holds a different key (MG-03 D34).
    pub fn set_setting_durable(&self, scope: &str, key: &str, value: Option<&str>) -> Result<()> {
        self.durably(|conn| Self::put_setting(conn, scope, key, value))
    }

    /// Several settings of `scope` (a `None` value deletes its key) in one
    /// transaction, durable as [`Self::set_setting_durable`] when it returns
    /// `Ok`: all of them or none.
    pub fn set_settings_durable(&self, scope: &str, writes: &[(&str, Option<&str>)]) -> Result<()> {
        let writes: Vec<_> = writes
            .iter()
            .map(|(key, value)| (scope, *key, *value))
            .collect();
        self.set_scoped_settings_durable(&writes)
    }

    /// [`Self::set_settings_durable`] across scopes: each `(scope, key,
    /// value)` in one transaction, all of them or none.
    pub fn set_scoped_settings_durable(&self, writes: &[(&str, &str, Option<&str>)]) -> Result<()> {
        self.set_scoped_settings_if_durable(None, writes).map(drop)
    }

    /// Writes settings atomically only if the guard's value still matches.
    pub fn set_scoped_settings_if_durable(
        &self,
        guard: Option<(&str, &str, Option<&str>)>,
        writes: &[(&str, &str, Option<&str>)],
    ) -> Result<bool> {
        self.set_scoped_settings_guarded_durable(guard.as_slice(), writes)
    }

    /// Writes the batch only if all guarded values still match.
    pub fn set_scoped_settings_guarded_durable(
        &self,
        guards: &[(&str, &str, Option<&str>)],
        writes: &[(&str, &str, Option<&str>)],
    ) -> Result<bool> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            for &(scope, key, expected) in guards {
                let current: Option<String> = tx
                    .query_row(
                        "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
                        params![scope, key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if current.as_deref() != expected {
                    return Ok(false);
                }
            }
            for (scope, key, value) in writes {
                Self::put_setting(&tx, scope, key, *value)?;
            }
            tx.commit()?;
            Ok(true)
        })
    }

    /// Adds the absent keys of `scope` (a key already there keeps its
    /// value), durably in one transaction as [`Self::set_settings_durable`]:
    /// each `(key, value, guarded)` takes `guarded` when `guard` was set in
    /// `scope` as the transaction began.
    pub fn add_settings_durable(
        &self,
        scope: &str,
        guard: &str,
        writes: &[(&str, &str, &str)],
    ) -> Result<()> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let guarded = (tx.query_row(
                "SELECT 1 FROM settings_kv WHERE scope = ?1 AND key = ?2",
                params![scope, guard],
                |_| Ok(()),
            ))
            .optional()?
            .is_some();
            for (key, value, alt) in writes {
                tx.execute(
                    "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)
                     ON CONFLICT (scope, key) DO NOTHING",
                    params![scope, key, if guarded { alt } else { value }],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    fn put_setting(conn: &Connection, scope: &str, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => conn.execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (scope, key) DO UPDATE SET value = excluded.value",
                params![scope, key, v],
            )?,
            None => conn.execute(
                "DELETE FROM settings_kv WHERE scope = ?1 AND key = ?2",
                params![scope, key],
            )?,
        };
        Ok(())
    }

    /// Raises a numeric setting to `value` in one statement and returns what
    /// is stored afterwards: the stored value when it is a number at least
    /// `value`, or when it is not a number at all (left for the caller to
    /// report), else `value`. With `keep_existing`, any stored value stays
    /// (the first write wins). Concurrent callers cannot lower it. `Ok` only
    /// once the write has committed: the upsert runs in an explicit
    /// transaction, because a lone `RETURNING` statement commits when it is
    /// reset, where `query_row` would drop a commit failure.
    pub fn raise_setting(
        &self,
        scope: &str,
        key: &str,
        value: u64,
        keep_existing: bool,
    ) -> Result<String> {
        Self::raise_in(&self.conn(), scope, key, value, keep_existing)
    }

    /// [`Self::raise_setting`] without `keep_existing`, returning once the
    /// write is durable.
    pub fn raise_setting_durable(&self, scope: &str, key: &str, value: u64) -> Result<String> {
        self.durably(|conn| Self::raise_in(conn, scope, key, value, false))
    }

    fn raise_in(
        conn: &Connection,
        scope: &str,
        key: &str,
        value: u64,
        keep_existing: bool,
    ) -> Result<String> {
        let tx = conn.unchecked_transaction()?;
        let stored = tx.query_row(
            "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (scope, key) DO UPDATE SET value = CASE
                 WHEN ?4 OR value = '' OR value GLOB '*[^0-9]*'
                     OR CAST(value AS INTEGER) >= ?5 THEN value
                 ELSE excluded.value
             END
             RETURNING value",
            params![scope, key, value.to_string(), keep_existing, value as i64],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(stored)
    }

    /// Makes every committed write durable against power loss: a full WAL
    /// checkpoint, which syncs the WAL, copies it into the database file and
    /// syncs that (the connection runs `synchronous=NORMAL`, under which a
    /// commit alone is not synced). `Err` (`SQLITE_BUSY`) when another
    /// connection kept the checkpoint from completing.
    pub fn checkpoint_full(&self) -> Result<()> {
        let busy: i64 = self
            .conn()
            .query_row("PRAGMA wal_checkpoint(FULL)", [], |r| r.get(0))?;
        if busy != 0 {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("the WAL checkpoint did not complete".into()),
            )
            .into());
        }
        Ok(())
    }

    /// Rebuilds the database and truncates the WAL so previously deleted
    /// values no longer occupy SQLite pages. A reader pinning the WAL leaves
    /// cleanup incomplete and the caller can retry.
    pub fn compact_and_truncate_wal(&self) -> Result<()> {
        self.durably(|conn| {
            conn.execute_batch("VACUUM")?;
            truncate_wal(conn)
        })
    }

    /// Takes what a removed wallet left out of the files: the log that still
    /// holds its rows is emptied, and a database of at most
    /// [`MAX_REBUILD_BYTES`] is rebuilt, which also drops what builds without
    /// `secure_delete` left in its pages. A larger one is not: that would
    /// hold every other read up, and the rows deleted from it were
    /// overwritten as they went. Not while a restore may be rolled back (the
    /// caller holds the wallet lifecycle): a rebuild may renumber rows.
    pub fn clear_deleted_rows(&self) -> Result<()> {
        self.clear_deleted_rows_up_to(MAX_REBUILD_BYTES)
    }

    fn clear_deleted_rows_up_to(&self, most: i64) -> Result<()> {
        self.durably(|conn| {
            let pragma = |name| conn.query_row(name, [], |r| r.get::<_, i64>(0));
            let bytes = pragma("PRAGMA page_count")?.saturating_mul(pragma("PRAGMA page_size")?);
            let rebuilt = if bytes <= most {
                conn.execute_batch("VACUUM")
            } else {
                Ok(())
            };
            truncate_wal(conn)?;
            Ok(rebuilt?)
        })
    }

    /// Every `(key, value)` of `scope` whose key starts with `prefix`, by
    /// key.
    pub fn settings_with_prefix(&self, scope: &str, prefix: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
        fault::hit_on(
            &conn,
            &format!("settings.read_{prefix}"),
            fault::Stage::Before,
        )?;
        let mut stmt = conn.prepare(
            "SELECT key, value FROM settings_kv WHERE scope = ?1 AND substr(key, 1, ?3) = ?2
             ORDER BY key",
        )?;
        let rows = stmt.query_map(params![scope, prefix, prefix.chars().count() as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// [`Self::settings_with_prefix`] that no stored row can fail: a row whose
    /// key is not text is left out, and a value that is not text reads as
    /// `None`. Only the query itself (I/O, a locked or damaged database)
    /// fails the read.
    pub fn settings_with_prefix_lossy(
        &self,
        scope: &str,
        prefix: &str,
    ) -> Result<Vec<(String, Option<String>)>> {
        let conn = self.conn();
        #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
        fault::hit_on(
            &conn,
            &format!("settings.read_{prefix}"),
            fault::Stage::Before,
        )?;
        let mut stmt = conn.prepare(
            "SELECT key, value FROM settings_kv WHERE scope = ?1 AND substr(key, 1, ?3) = ?2
             ORDER BY key",
        )?;
        let text = |v: rusqlite::types::ValueRef<'_>| v.as_str().ok().map(str::to_owned);
        let rows = stmt.query_map(params![scope, prefix, prefix.chars().count() as i64], |r| {
            Ok((text(r.get_ref(0)?), text(r.get_ref(1)?)))
        })?;
        let mut out = Vec::new();
        for row in rows {
            if let (Some(key), value) = row? {
                out.push((key, value));
            }
        }
        Ok(out)
    }

    /// `key`'s value in `scope`, `None` when there is none or it isn't
    /// text: only a failed query is an error.
    pub fn setting_lossy(&self, scope: &str, key: &str) -> Result<Option<String>> {
        Ok(self.setting_kept(scope, key)?.flatten())
    }

    /// [`Self::setting_lossy`] that tells a value that isn't text (`Some(None)`)
    /// from none.
    pub fn setting_kept(&self, scope: &str, key: &str) -> Result<Option<Option<String>>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM settings_kv WHERE scope = ?1 AND key = ?2",
                params![scope, key],
                |r| Ok(r.get_ref(0)?.as_str().ok().map(str::to_owned)),
            )
            .optional()?)
    }

    // ---- DashPay identity choices ----

    /// The wallet's chosen main identity (DASHPAY §3.4 `dp_main_identity`).
    pub fn main_identity(&self, wallet_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT identity FROM dp_main_identity WHERE wallet_id = ?1",
                [wallet_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_main_identity(&self, wallet_id: &str, identity: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO dp_main_identity (wallet_id, identity) VALUES (?1, ?2)
             ON CONFLICT (wallet_id) DO UPDATE SET identity = excluded.identity",
            params![wallet_id, identity],
        )?;
        Ok(())
    }

    // ---- DashPay payment locks (DP3-01) ----

    /// Every lock of the wallet, by identity and contact.
    pub fn dp_payment_locks(&self, wallet_id: &str) -> Result<Vec<DpPaymentLockRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT identity, contact, txid, since, inputs FROM dp_payment_lock
             WHERE wallet_id = ?1 ORDER BY identity, contact",
        )?;
        let rows = stmt.query_map([wallet_id], |r| {
            Ok(DpPaymentLockRow {
                identity: r.get(0)?,
                contact: r.get(1)?,
                txid: r.get(2)?,
                since: r.get::<_, i64>(3)? as u64,
                inputs: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Locks payments from `row.identity` to `row.contact` behind
    /// `row.txid`, unless another payment holds the pair: then nothing is
    /// written and that payment's txid is returned. Writing `row.txid`'s
    /// lock again keeps its `since` and takes `row.inputs`.
    pub fn set_dp_payment_lock(
        &self,
        wallet_id: &str,
        row: &DpPaymentLockRow,
    ) -> Result<Option<String>> {
        let held = Self::upsert_payment_lock(&self.conn(), wallet_id, row)?;
        Ok(held.map(|h| h.id().to_owned()))
    }

    /// [`Self::set_dp_payment_lock`], durable against power loss when it
    /// returns `Ok`: the write commits under `synchronous=FULL`, which syncs
    /// the WAL at the commit (the connection otherwise runs `NORMAL`, under
    /// which a commit is not synced), and a failed sync is an error. On
    /// Apple platforms also `fullfsync`, as the dispatch journal's: their
    /// fsync does not flush the disk cache. One WAL sync, not a checkpoint:
    /// no other connection can make it busy. The connection is back to
    /// `NORMAL` afterwards (DP3-01 D27).
    pub fn set_dp_payment_lock_durable(
        &self,
        wallet_id: &str,
        row: &DpPaymentLockRow,
    ) -> Result<Option<PairHolder>> {
        self.durably(|conn| Self::upsert_payment_lock(conn, wallet_id, row))
    }

    /// Runs `write` on the connection with its commits synced (`synchronous=
    /// FULL`, plus `fullfsync` on Apple platforms), then back to `NORMAL` on
    /// every exit, a panic included: the connection outlives a poisoned
    /// mutex (Sol r3). The write's error comes before the restore's.
    fn durably<T>(&self, write: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        /// Puts the connection back to `NORMAL` when dropped, unless
        /// `restore` already did.
        struct Synced<'c>(Option<&'c Connection>);
        impl Synced<'_> {
            fn restore(&mut self) -> rusqlite::Result<()> {
                match self.0.take() {
                    Some(conn) => set_synced(conn, false),
                    None => Ok(()),
                }
            }
        }
        impl Drop for Synced<'_> {
            fn drop(&mut self) {
                let _ = self.restore();
            }
        }
        fn set_synced(conn: &Connection, on: bool) -> rusqlite::Result<()> {
            conn.pragma_update(None, "synchronous", if on { "FULL" } else { "NORMAL" })?;
            if cfg!(target_vendor = "apple") {
                conn.pragma_update(None, "fullfsync", on)?;
            }
            Ok(())
        }

        let conn = self.conn();
        #[cfg(all(debug_assertions, any(test, feature = "durability-sim")))]
        if durability_sim::skips_barrier(&conn) {
            return write(&conn);
        }
        let mut synced = Synced(Some(&conn));
        let written = set_synced(&conn, true)
            .map_err(Into::into)
            .and_then(|()| write(&conn));
        let normal = synced.restore();
        let written = written?;
        normal?;
        #[cfg(all(debug_assertions, any(test, feature = "durability-sim")))]
        durability_sim::synced(&conn);
        Ok(written)
    }

    fn upsert_payment_lock(
        conn: &Connection,
        wallet_id: &str,
        row: &DpPaymentLockRow,
    ) -> Result<Option<PairHolder>> {
        if let Some(payout) = Self::pending_payout(conn, wallet_id, &row.identity, &row.contact)? {
            return Ok(Some(payout));
        }
        conn.execute(
            "INSERT INTO dp_payment_lock (wallet_id, identity, contact, txid, since, inputs)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (wallet_id, identity, contact)
             DO UPDATE SET inputs = excluded.inputs WHERE txid = excluded.txid",
            params![
                wallet_id,
                row.identity,
                row.contact,
                row.txid,
                row.since as i64,
                row.inputs
            ],
        )?;
        let held: String = conn.query_row(
            "SELECT txid FROM dp_payment_lock
             WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3",
            params![wallet_id, row.identity, row.contact],
            |r| r.get(0),
        )?;
        Ok((held != row.txid).then_some(PairHolder::Core(held)))
    }

    /// Removes the pair's lock if it is still `txid`'s; whether one went.
    pub fn clear_dp_payment_lock(
        &self,
        wallet_id: &str,
        identity: &str,
        contact: &str,
        txid: &str,
    ) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM dp_payment_lock
             WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3 AND txid = ?4",
            params![wallet_id, identity, contact, txid],
        )?;
        Ok(n > 0)
    }

    // ---- DashPay contact payouts (C-funding D-C5) ----

    /// The pair's `pending` payout, if any.
    fn pending_payout(
        conn: &Connection,
        wallet_id: &str,
        identity: &str,
        contact: &str,
    ) -> Result<Option<PairHolder>> {
        Ok(conn
            .query_row(
                "SELECT reference, source, since FROM dp_contact_payout
                 WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3 AND state = 'pending'",
                params![wallet_id, identity, contact],
                |r| {
                    Ok(PairHolder::Payout {
                        reference: r.get(0)?,
                        source: r.get(1)?,
                        since: r.get::<_, i64>(2)? as u64,
                    })
                },
            )
            .optional()?)
    }

    /// Every payout row of the wallet, oldest first.
    pub fn dp_contact_payouts(&self, wallet_id: &str) -> Result<Vec<DpContactPayoutRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT reference, identity, contact, source, st_hash, address, credits,
                    expected_duffs, note, state, since
             FROM dp_contact_payout WHERE wallet_id = ?1 ORDER BY since, reference",
        )?;
        let rows = stmt.query_map([wallet_id], |r| {
            Ok(DpContactPayoutRow {
                reference: r.get(0)?,
                identity: r.get(1)?,
                contact: r.get(2)?,
                source: r.get(3)?,
                st_hash: r.get(4)?,
                address: r.get(5)?,
                credits: r.get::<_, i64>(6)? as u64,
                expected_duffs: r.get::<_, i64>(7)? as u64,
                note: r.get(8)?,
                state: r.get(9)?,
                since: r.get::<_, i64>(10)? as u64,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Writes `row` as the pair's payout, with its
    /// [`dp_payout_marker`] in the wallet's `local:` scope, durable as
    /// [`Self::set_dp_payment_lock_durable`], unless another payment holds
    /// the pair (a `dp_payment_lock` row, or another `pending` payout):
    /// then nothing is written and that holder is returned. Writing
    /// `row.reference`'s pending row again changes nothing; a reference
    /// some other row already has (settled, or another pair's) is returned
    /// as its own holder, and nothing is written.
    pub fn insert_dp_contact_payout_durable(
        &self,
        wallet_id: &str,
        row: &DpContactPayoutRow,
    ) -> Result<Option<PairHolder>> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let core: Option<String> = tx
                .query_row(
                    "SELECT txid FROM dp_payment_lock
                     WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3",
                    params![wallet_id, row.identity, row.contact],
                    |r| r.get(0),
                )
                .optional()?;
            let mut held = match core {
                Some(txid) => Some(PairHolder::Core(txid)),
                None => Self::pending_payout(&tx, wallet_id, &row.identity, &row.contact)?
                    .filter(|h| h.id() != row.reference),
            };
            if held.is_none() {
                tx.execute(
                    "INSERT INTO dp_contact_payout (wallet_id, reference, identity, contact,
                         source, st_hash, address, credits, expected_duffs, note, state, since)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                     ON CONFLICT (wallet_id, reference) DO NOTHING",
                    params![
                        wallet_id,
                        row.reference,
                        row.identity,
                        row.contact,
                        row.source,
                        row.st_hash,
                        row.address,
                        row.credits as i64,
                        row.expected_duffs as i64,
                        row.note,
                        row.state,
                        row.since as i64
                    ],
                )?;
                let stored: Option<(bool, String, i64)> = tx
                    .query_row(
                        "SELECT state = 'pending' AND identity = ?3 AND contact = ?4
                             AND source = ?5 AND address = ?6 AND credits = ?7, source, since
                         FROM dp_contact_payout WHERE wallet_id = ?1 AND reference = ?2",
                        params![
                            wallet_id,
                            row.reference,
                            row.identity,
                            row.contact,
                            row.source,
                            row.address,
                            row.credits as i64
                        ],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                match stored {
                    Some((true, _, _)) => {
                        let marker = dp_payout_marker(&row.reference);
                        Self::put_setting(&tx, &local_scope(wallet_id), &marker, Some("1"))?;
                    }
                    Some((false, source, since)) => {
                        held = Some(PairHolder::Payout {
                            reference: row.reference.clone(),
                            source,
                            since: since as u64,
                        });
                    }
                    None => {
                        held = Some(PairHolder::Payout {
                            reference: row.reference.clone(),
                            source: row.source.clone(),
                            since: row.since,
                        });
                    }
                }
            }
            tx.commit()?;
            Ok(held)
        })
    }

    /// Names `st_hash` (hex) as the transition of the `pending` shielded
    /// payout `reference`, durable as
    /// [`Self::insert_dp_contact_payout_durable`] (C-funding P6): whether
    /// the row now names it. A row that is not pending, not shielded, or
    /// names another transition is left as it is (`false`).
    pub fn set_dp_contact_payout_st_hash_durable(
        &self,
        wallet_id: &str,
        reference: &str,
        st_hash: &str,
    ) -> Result<bool> {
        self.durably(|conn| {
            let n = conn.execute(
                "UPDATE dp_contact_payout SET st_hash = ?3
                 WHERE wallet_id = ?1 AND reference = ?2 AND state = 'pending'
                     AND source = 'shielded' AND (st_hash IS NULL OR st_hash = ?3)",
                params![wallet_id, reference, st_hash],
            )?;
            Ok(n > 0)
        })
    }

    /// Settles a `pending` payout as `state` (`sent` or `not_sent`);
    /// whether it was pending.
    pub fn settle_dp_contact_payout(
        &self,
        wallet_id: &str,
        reference: &str,
        state: &str,
    ) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE dp_contact_payout SET state = ?3
             WHERE wallet_id = ?1 AND reference = ?2 AND state = 'pending'",
            params![wallet_id, reference, state],
        )?;
        Ok(n > 0)
    }

    /// Every `(identity, key, value)` of the wallet's `dp_prefs` rows, by
    /// identity and key, from one statement: one snapshot of the rows, so a
    /// write between two reads cannot mix their generations.
    pub fn wallet_dp_prefs(&self, wallet_id: &str) -> Result<Vec<(String, String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT identity, key, value FROM dp_prefs WHERE wallet_id = ?1 ORDER BY identity, key",
        )?;
        let rows = stmt.query_map([wallet_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Every `(identity, value)` of the wallet's `dp_prefs` rows for `key`,
    /// by identity.
    pub fn dp_prefs(&self, wallet_id: &str, key: &str) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT identity, value FROM dp_prefs WHERE wallet_id = ?1 AND key = ?2
             ORDER BY identity",
        )?;
        let rows = stmt.query_map(params![wallet_id, key], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The digest `dp_contact_info` holds for `identity`'s details of
    /// `contact` (DP2-04), if any.
    pub fn contact_info_digest(
        &self,
        wallet_id: &str,
        identity: &str,
        contact: &str,
    ) -> Result<Option<[u8; 32]>> {
        let digest: Option<Vec<u8>> = self
            .conn()
            .query_row(
                "SELECT digest FROM dp_contact_info
                 WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3",
                params![wallet_id, identity, contact],
                |r| r.get(0),
            )
            .optional()?;
        digest
            .map(|d| {
                <[u8; 32]>::try_from(d.as_slice())
                    .map_err(|_| AppDbError::Corrupt("dp_contact_info.digest".into()))
            })
            .transpose()
    }

    /// Records what Platform holds of `identity`'s details of `contact`;
    /// whether that changed the row (`recorded_at` is when its digest was
    /// first recorded).
    pub fn set_contact_info_digest(
        &self,
        wallet_id: &str,
        identity: &str,
        contact: &str,
        digest: &[u8; 32],
        now: u64,
    ) -> Result<bool> {
        let changed = self.conn().execute(
            "INSERT INTO dp_contact_info (wallet_id, identity, contact, digest, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (wallet_id, identity, contact)
             DO UPDATE SET digest = excluded.digest, recorded_at = excluded.recorded_at
             WHERE digest != excluded.digest",
            params![wallet_id, identity, contact, &digest[..], now as i64],
        )?;
        Ok(changed > 0)
    }

    /// Forgets the digest of `identity`'s details of `contact`: Platform
    /// holds none. Whether there was one.
    pub fn forget_contact_info_digest(
        &self,
        wallet_id: &str,
        identity: &str,
        contact: &str,
    ) -> Result<bool> {
        let changed = self.conn().execute(
            "DELETE FROM dp_contact_info WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3",
            params![wallet_id, identity, contact],
        )?;
        Ok(changed > 0)
    }

    /// Every digest `dp_contact_info` holds for the wallet, as (identity,
    /// contact, digest): what the engine keeps in memory for its sync reads.
    pub fn contact_info_digests(&self, wallet_id: &str) -> Result<Vec<(String, String, [u8; 32])>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT identity, contact, digest FROM dp_contact_info WHERE wallet_id = ?1
             ORDER BY identity, contact",
        )?;
        let rows = stmt
            .query_map([wallet_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(identity, contact, digest)| {
                let digest = <[u8; 32]>::try_from(digest.as_slice())
                    .map_err(|_| AppDbError::Corrupt("dp_contact_info.digest".into()))?;
                Ok((identity, contact, digest))
            })
            .collect()
    }

    /// Forgets the digests of `identity`'s details of every contact not in
    /// `keep` (no longer established); the contacts it forgot.
    pub fn forget_contact_infos_except(
        &self,
        wallet_id: &str,
        identity: &str,
        keep: &[String],
    ) -> Result<Vec<String>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let held = {
            let mut stmt = tx.prepare(
                "SELECT contact FROM dp_contact_info WHERE wallet_id = ?1 AND identity = ?2",
            )?;
            stmt.query_map(params![wallet_id, identity], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let gone: Vec<String> = held.into_iter().filter(|c| !keep.contains(c)).collect();
        for contact in &gone {
            tx.execute(
                "DELETE FROM dp_contact_info WHERE wallet_id = ?1 AND identity = ?2 AND contact = ?3",
                params![wallet_id, identity, contact],
            )?;
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Sets an identity's preference, or deletes it for `None`.
    pub fn set_dp_pref(
        &self,
        wallet_id: &str,
        identity: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn();
        match value {
            Some(v) => conn.execute(
                "INSERT INTO dp_prefs (wallet_id, identity, key, value) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (wallet_id, identity, key) DO UPDATE SET value = excluded.value",
                params![wallet_id, identity, key, v],
            )?,
            None => conn.execute(
                "DELETE FROM dp_prefs WHERE wallet_id = ?1 AND identity = ?2 AND key = ?3",
                params![wallet_id, identity, key],
            )?,
        };
        Ok(())
    }
}

fn write_label(
    conn: &Connection,
    wallet_id: &str,
    kind: LabelKind,
    target: &str,
    label: Option<&str>,
    now: u64,
) -> Result<()> {
    match label.filter(|l| !l.is_empty()) {
        Some(label) => conn.execute(
            "INSERT INTO labels (wallet_id, kind, target, label, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (wallet_id, kind, target)
             DO UPDATE SET label = excluded.label, updated_at = excluded.updated_at",
            params![wallet_id, kind.as_str(), target, label, now as i64],
        )?,
        None => conn.execute(
            "DELETE FROM labels WHERE wallet_id = ?1 AND kind = ?2 AND target = ?3",
            params![wallet_id, kind.as_str(), target],
        )?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "aa";
    const W2: &str = "bb";

    #[test]
    fn migrations_apply_once_and_reopen_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        let db = AppDb::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2026121101);
        db.set_wallet_name(W, "Main", 1).unwrap();
        drop(db);
        let db = AppDb::open(&path).unwrap();
        assert_eq!(db.wallet_names().unwrap(), vec![(W.into(), "Main".into())]);
    }

    /// A removed wallet's text is in no file of the database once its rows
    /// are cleared, with the database rebuilt or (a big one) not, and the
    /// other wallets' rows and their order are as they were.
    #[test]
    fn a_removed_wallets_text_leaves_the_files() {
        for most in [MAX_REBUILD_BYTES, 0] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(APP_DB_FILE);
            let db = AppDb::open(&path).unwrap();
            for w in [W, W2, "cc"] {
                db.set_wallet_name(w, &format!("wallet {w}"), 1).unwrap();
            }
            for n in 0..300 {
                for (w, text) in [(W, "zeppelin rental"), (W2, "kept as it was")] {
                    let txid = format!("{n:064x}");
                    db.set_tx_message(w, &txid, Some("first words, replaced"), 1)
                        .unwrap();
                    db.set_tx_message(w, &txid, Some(text), 2).unwrap();
                }
            }
            let holds = |text: &str| {
                [path.clone(), dir.path().join(format!("{APP_DB_FILE}-wal"))]
                    .iter()
                    .filter_map(|p| std::fs::read(p).ok())
                    .any(|b| b.windows(text.len()).any(|w| w == text.as_bytes()))
            };
            assert!(holds("zeppelin rental"));
            db.delete_wallet(W).unwrap();
            assert!(holds("zeppelin rental"), "the log still has it");
            db.clear_deleted_rows_up_to(most).unwrap();
            assert!(!holds("zeppelin rental"), "{most}");
            assert!(!holds("wallet aa"), "{most}");
            assert!(holds("kept as it was"));
            assert_eq!(
                (db.wallets().unwrap().into_iter())
                    .map(|w| w.0)
                    .collect::<Vec<_>>(),
                [W2, "cc"]
            );
            assert_eq!(
                db.tx_message(W2, &format!("{:064x}", 299))
                    .unwrap()
                    .as_deref(),
                Some("kept as it was")
            );
        }
    }

    /// A reader that pins the log leaves it, and says so.
    #[test]
    fn clearing_deleted_rows_fails_while_a_reader_holds_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        let db = AppDb::open(&path).unwrap();
        db.set_wallet_name(W, "Main", 1).unwrap();
        db.conn()
            .busy_timeout(std::time::Duration::from_millis(50))
            .unwrap();
        let reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT * FROM wallets;")
            .unwrap();
        db.set_wallet_name(W, "Other", 1).unwrap();
        assert!(db.clear_deleted_rows_up_to(0).is_err());
        reader.execute_batch("COMMIT").unwrap();
        db.clear_deleted_rows().unwrap();
    }

    #[test]
    fn payment_locks_keep_their_payment_and_clear_only_their_txid() {
        let db = AppDb::open_in_memory().unwrap();
        let row = |c: &str, t: &str, since| DpPaymentLockRow {
            identity: "me".into(),
            contact: c.into(),
            txid: t.into(),
            since,
            inputs: format!("{t}:0"),
        };
        assert_eq!(
            db.set_dp_payment_lock(W, &row("bob", "t1", 10)).unwrap(),
            None
        );
        // Another payment never replaces the pair's lock.
        assert_eq!(
            db.set_dp_payment_lock(W, &row("bob", "t2", 20)).unwrap(),
            Some("t1".into())
        );
        // The same payment's again keeps its `since`, takes its inputs.
        let again = DpPaymentLockRow {
            inputs: "t1:1".into(),
            ..row("bob", "t1", 15)
        };
        assert_eq!(db.set_dp_payment_lock(W, &again).unwrap(), None);
        db.set_dp_payment_lock(W, &row("carol", "t3", 30)).unwrap();
        db.set_dp_payment_lock(W2, &row("bob", "t4", 40)).unwrap();
        let first = DpPaymentLockRow {
            inputs: "t1:1".into(),
            ..row("bob", "t1", 10)
        };
        assert_eq!(
            db.dp_payment_locks(W).unwrap(),
            vec![first, row("carol", "t3", 30)]
        );
        assert!(!db.clear_dp_payment_lock(W, "me", "bob", "t2").unwrap());
        assert!(db.clear_dp_payment_lock(W, "me", "bob", "t1").unwrap());
        assert_eq!(
            db.dp_payment_locks(W).unwrap(),
            vec![row("carol", "t3", 30)]
        );
        assert_eq!(db.dp_payment_locks(W2).unwrap(), vec![row("bob", "t4", 40)]);
    }

    /// C-funding P6: one lock per pair across every source, on disk.
    #[test]
    fn a_pending_payout_and_a_core_lock_hold_the_pair_against_each_other() {
        let db = AppDb::open_in_memory().unwrap();
        let payout = |c: &str, reference: &str| DpContactPayoutRow {
            reference: reference.into(),
            identity: "me".into(),
            contact: c.into(),
            source: "platform".into(),
            st_hash: None,
            address: "yaddr".into(),
            credits: 5_000,
            expected_duffs: 4,
            note: Some("lunch".into()),
            state: "pending".into(),
            since: 10,
        };
        let core = |c: &str, t: &str| DpPaymentLockRow {
            identity: "me".into(),
            contact: c.into(),
            txid: t.into(),
            since: 20,
            inputs: String::new(),
        };
        let holds = |reference: &str| {
            Some(PairHolder::Payout {
                reference: reference.into(),
                source: "platform".into(),
                since: 10,
            })
        };
        let marked = |reference: &str| {
            (db.setting(&local_scope(W), &dp_payout_marker(reference)))
                .unwrap()
                .is_some()
        };
        let bob = payout("bob", "move-1");
        assert_eq!(db.insert_dp_contact_payout_durable(W, &bob).unwrap(), None);
        assert!(marked("move-1"), "this install wrote it");
        assert_eq!(db.insert_dp_contact_payout_durable(W, &bob).unwrap(), None);
        assert_eq!(
            db.insert_dp_contact_payout_durable(W, &payout("bob", "move-2"))
                .unwrap(),
            holds("move-1")
        );
        assert_eq!(
            db.set_dp_payment_lock_durable(W, &core("bob", "t1"))
                .unwrap(),
            holds("move-1")
        );
        assert_eq!(
            db.set_dp_payment_lock(W, &core("bob", "t1")).unwrap(),
            Some("move-1".into())
        );
        assert!(db.dp_payment_locks(W).unwrap().is_empty());

        db.set_dp_payment_lock(W, &core("carol", "t2")).unwrap();
        assert_eq!(
            db.insert_dp_contact_payout_durable(W, &payout("carol", "move-3"))
                .unwrap(),
            Some(PairHolder::Core("t2".into()))
        );
        let dave = DpContactPayoutRow {
            source: "shielded".into(),
            since: 99,
            ..payout("dave", "move-1")
        };
        assert_eq!(
            db.insert_dp_contact_payout_durable(W, &dave).unwrap(),
            holds("move-1"),
            "another pair's reference, as stored"
        );
        assert_eq!(db.dp_contact_payouts(W).unwrap(), vec![bob.clone()]);
        assert!(!marked("move-3"));

        assert!(
            db.settle_dp_contact_payout(W, "move-1", "not_sent")
                .unwrap()
        );
        assert!(!db.settle_dp_contact_payout(W, "move-1", "sent").unwrap());
        assert_eq!(
            db.insert_dp_contact_payout_durable(W, &bob).unwrap(),
            holds("move-1"),
            "a settled reference is not written again"
        );
        assert_eq!(db.set_dp_payment_lock(W, &core("bob", "t1")).unwrap(), None);
        let settled = DpContactPayoutRow {
            state: "not_sent".into(),
            ..bob
        };
        assert_eq!(db.dp_contact_payouts(W).unwrap(), vec![settled]);
    }

    /// C-funding P6: the hook names a pending shielded payout's transition
    /// once; never another transition, a settled row or a Platform one.
    #[test]
    fn a_shielded_payout_names_one_transition_while_pending() {
        let db = AppDb::open_in_memory().unwrap();
        let row = |c: &str, reference: &str, source: &str| DpContactPayoutRow {
            reference: reference.into(),
            identity: "me".into(),
            contact: c.into(),
            source: source.into(),
            st_hash: None,
            address: "yaddr".into(),
            credits: 5_000,
            expected_duffs: 4,
            note: None,
            state: "pending".into(),
            since: 10,
        };
        let st_hash = |reference: &str| {
            (db.dp_contact_payouts(W).unwrap().into_iter())
                .find(|r| r.reference == reference)
                .and_then(|r| r.st_hash)
        };
        let hash = |digit: &str| digit.repeat(64);
        let name = |reference: &str, digit: &str| {
            db.set_dp_contact_payout_st_hash_durable(W, reference, &hash(digit))
                .unwrap()
        };
        db.insert_dp_contact_payout_durable(W, &row("bob", "sh-1", "shielded"))
            .unwrap();
        db.insert_dp_contact_payout_durable(W, &row("carol", "move-1", "platform"))
            .unwrap();
        assert!(!name("sh-0", "a"), "no such payout");
        assert!(!name("move-1", "a"), "a Platform payout has no st_hash");
        assert!(name("sh-1", "a"));
        assert!(name("sh-1", "a"), "the same transition again");
        assert!(!name("sh-1", "b"), "never a second transition");
        assert_eq!(st_hash("sh-1"), Some(hash("a")));
        db.settle_dp_contact_payout(W, "sh-1", "sent").unwrap();
        db.insert_dp_contact_payout_durable(W, &row("dave", "sh-2", "shielded"))
            .unwrap();
        db.settle_dp_contact_payout(W, "sh-2", "not_sent").unwrap();
        assert!(!name("sh-2", "c"), "a settled payout");
        assert_eq!(st_hash("sh-2"), None);
    }

    /// MG-03 D34: a durable setting survives power loss, with every commit
    /// before it; a plain one after it doesn't; with the barrier skipped
    /// the durable one doesn't either. Debug builds only, as the simulator
    /// (D38).
    #[cfg(all(test, debug_assertions))]
    #[test]
    fn a_durable_setting_survives_power_loss() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        drop(AppDb::open(&path).unwrap());
        let value = |key: &str| AppDb::open(&path).unwrap().setting("g", key).unwrap();

        durability_sim::arm(&path, false);
        let db = AppDb::open(&path).unwrap();
        db.set_setting("g", "before", Some("1")).unwrap();
        db.set_setting_durable("g", "durable", Some("2")).unwrap();
        db.set_setting("g", "after", Some("3")).unwrap();
        drop(db);
        durability_sim::power_loss(&path);
        assert_eq!(value("before").as_deref(), Some("1"), "synced with it");
        assert_eq!(value("durable").as_deref(), Some("2"));
        assert_eq!(value("after"), None, "never synced");

        durability_sim::arm(&path, true);
        let db = AppDb::open(&path).unwrap();
        db.set_setting_durable("g", "durable", None).unwrap();
        drop(db);
        durability_sim::power_loss(&path);
        assert_eq!(value("durable").as_deref(), Some("2"), "the delete is lost");
    }

    #[test]
    fn a_lossy_setting_reads_only_its_key_and_skips_a_value_that_is_not_text() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting("g", "a", Some("1")).unwrap();
        db.set_setting("g", "ab", Some("2")).unwrap();
        db.conn()
            .execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES ('g', 'bin', CAST(X'ff' AS TEXT)),
                     ('g', CAST(X'61ff' AS TEXT), 'x')",
                [],
            )
            .unwrap();
        assert_eq!(db.setting_lossy("g", "a").unwrap().as_deref(), Some("1"));
        assert_eq!(db.setting_lossy("g", "bin").unwrap(), None);
        assert_eq!(db.setting_lossy("g", "none").unwrap(), None);
        assert_eq!(db.setting_lossy("h", "a").unwrap(), None);
        assert!(db.setting("g", "bin").is_err(), "the strict read takes it");
    }

    /// Several settings commit together or not at all, durably.
    #[test]
    fn settings_in_one_batch_commit_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        drop(AppDb::open(&path).unwrap());
        let value = |key: &str| AppDb::open(&path).unwrap().setting("g", key).unwrap();

        durability_sim::arm(&path, false);
        let db = AppDb::open(&path).unwrap();
        db.set_setting("g", "gone", Some("0")).unwrap();
        db.set_settings_durable("g", &[("a", Some("1")), ("b", Some("2")), ("gone", None)])
            .unwrap();
        drop(db);
        durability_sim::power_loss(&path);
        assert_eq!(value("a").as_deref(), Some("1"));
        assert_eq!(value("b").as_deref(), Some("2"));
        assert_eq!(value("gone"), None);

        // A refused write in the batch leaves every one of them unwritten.
        let db = AppDb::open(&path).unwrap();
        db.conn()
            .execute_batch(
                "CREATE TRIGGER no_bad BEFORE INSERT ON settings_kv WHEN NEW.key = 'bad'
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
            .unwrap();
        let refused = db.set_settings_durable("g", &[("a", Some("9")), ("bad", Some("x"))]);
        assert!(refused.is_err());
        assert_eq!(db.setting("g", "a").unwrap().as_deref(), Some("1"));
        assert_eq!(db.setting("g", "bad").unwrap(), None);
    }

    /// Settings of two scopes commit together or not at all, durably.
    #[test]
    fn settings_of_several_scopes_commit_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        drop(AppDb::open(&path).unwrap());
        let value =
            |scope: &str, key: &str| AppDb::open(&path).unwrap().setting(scope, key).unwrap();

        durability_sim::arm(&path, false);
        let db = AppDb::open(&path).unwrap();
        db.set_scoped_settings_durable(&[("w", "a", Some("1")), ("local:w", "b", Some("2"))])
            .unwrap();
        drop(db);
        durability_sim::power_loss(&path);
        assert_eq!(value("w", "a").as_deref(), Some("1"));
        assert_eq!(value("local:w", "b").as_deref(), Some("2"));

        let db = AppDb::open(&path).unwrap();
        db.conn()
            .execute_batch(
                "CREATE TRIGGER no_bad BEFORE UPDATE ON settings_kv WHEN NEW.scope = 'local:w'
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
            .unwrap();
        let refused =
            db.set_scoped_settings_durable(&[("w", "a", Some("9")), ("local:w", "b", Some("8"))]);
        assert!(refused.is_err());
        assert_eq!(db.setting("w", "a").unwrap().as_deref(), Some("1"));
        assert_eq!(db.setting("local:w", "b").unwrap().as_deref(), Some("2"));
    }

    /// D27: the durable write commits under `synchronous=FULL` (a trigger
    /// refusing any other commit sees it), the plain one does not, and the
    /// connection is back to `NORMAL` after either outcome.
    #[test]
    fn the_durable_payment_lock_commits_synced() {
        let dir = tempfile::tempdir().unwrap();
        let db = AppDb::open(&dir.path().join(APP_DB_FILE)).unwrap();
        let row = DpPaymentLockRow {
            identity: "me".into(),
            contact: "bob".into(),
            txid: "t1".into(),
            since: 1,
            inputs: String::new(),
        };
        // Apple platforms also need `fullfsync` for a sync that survives
        // power loss.
        let synchronous = |db: &AppDb| -> i64 {
            let conn = db.conn();
            let level: i64 = conn
                .query_row("PRAGMA synchronous", [], |r| r.get(0))
                .unwrap();
            let full: i64 = conn
                .query_row("PRAGMA fullfsync", [], |r| r.get(0))
                .unwrap();
            assert_eq!(full, 0, "fullfsync is back off");
            level
        };
        let apple = if cfg!(target_vendor = "apple") {
            " OR (SELECT fullfsync FROM pragma_fullfsync) = 0"
        } else {
            ""
        };
        db.conn()
            .execute_batch(&format!(
                "CREATE TRIGGER need_full BEFORE INSERT ON dp_payment_lock BEGIN
                 SELECT RAISE(FAIL, 'not synced')
                 WHERE (SELECT synchronous FROM pragma_synchronous) < 2{apple}; END;"
            ))
            .unwrap();
        assert!(db.set_dp_payment_lock(W, &row).is_err());
        assert_eq!(synchronous(&db), 1);
        assert_eq!(db.set_dp_payment_lock_durable(W, &row).unwrap(), None);
        assert_eq!(synchronous(&db), 1, "back to NORMAL");
        db.conn()
            .execute_batch(
                "DROP TRIGGER need_full;
                 CREATE TRIGGER fail_lock BEFORE UPDATE ON dp_payment_lock BEGIN
                 SELECT RAISE(FAIL, 'injected'); END;",
            )
            .unwrap();
        assert!(db.set_dp_payment_lock_durable(W, &row).is_err());
        assert_eq!(synchronous(&db), 1, "back to NORMAL after an error");
        assert_eq!(db.dp_payment_locks(W).unwrap(), vec![row]);

        // A panic in the synced section (Sol r3): the reused connection is
        // back to NORMAL.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            db.durably(|conn| -> Result<()> {
                let level: i64 = conn.query_row("PRAGMA synchronous", [], |r| r.get(0))?;
                assert_eq!(level, 2, "FULL inside");
                panic!("injected panic");
            })
        }));
        assert!(panicked.is_err());
        assert_eq!(synchronous(&db), 1, "back to NORMAL after a panic");
    }

    #[test]
    fn identity_choices_round_trip_per_wallet() {
        let db = AppDb::open_in_memory().unwrap();
        assert_eq!(db.main_identity(W).unwrap(), None);
        db.set_main_identity(W, "id1").unwrap();
        db.set_main_identity(W, "id2").unwrap();
        db.set_main_identity(W2, "other").unwrap();
        assert_eq!(db.main_identity(W).unwrap().as_deref(), Some("id2"));

        db.set_dp_pref(W, "id2", "main_name", Some("alice"))
            .unwrap();
        db.set_dp_pref(W, "id1", "main_name", Some("bob")).unwrap();
        db.set_dp_pref(W, "id1", "main_name", Some("bobby"))
            .unwrap();
        db.set_dp_pref(W, "id1", "other", Some("x")).unwrap();
        db.set_dp_pref(W2, "id1", "main_name", Some("carol"))
            .unwrap();
        let prefs = |w| db.dp_prefs(w, "main_name").unwrap();
        assert_eq!(
            prefs(W),
            vec![
                ("id1".into(), "bobby".into()),
                ("id2".into(), "alice".into())
            ]
        );
        db.set_dp_pref(W, "id2", "main_name", None).unwrap();
        assert_eq!(prefs(W), vec![("id1".into(), "bobby".into())]);

        assert_eq!(
            db.wallet_dp_prefs(W).unwrap(),
            vec![
                ("id1".into(), "main_name".into(), "bobby".into()),
                ("id1".into(), "other".into(), "x".into()),
            ]
        );

        db.delete_wallet(W).unwrap();
        assert_eq!(db.main_identity(W).unwrap(), None);
        assert!(prefs(W).is_empty());
        assert!(db.wallet_dp_prefs(W).unwrap().is_empty());
        assert_eq!(prefs(W2), vec![("id1".into(), "carol".into())]);
    }

    #[test]
    fn wallet_names_update_in_place_and_keep_creation_order() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_wallet_name(W2, "Second", 2).unwrap();
        db.set_wallet_name(W, "First", 1).unwrap();
        db.set_wallet_name(W2, "Renamed", 9).unwrap();
        assert_eq!(
            db.wallet_names().unwrap(),
            vec![(W.into(), "First".into()), (W2.into(), "Renamed".into())]
        );
    }

    #[test]
    fn address_book_round_trip_sorted_by_label() {
        let db = AppDb::open_in_memory().unwrap();
        db.upsert_book_entry(W, "addr-b", BookPurpose::Send, "bob", 1)
            .unwrap();
        db.upsert_book_entry(W, "addr-a", BookPurpose::Send, "Alice", 2)
            .unwrap();
        db.upsert_book_entry(W, "addr-c", BookPurpose::Receive, "", 3)
            .unwrap();
        db.upsert_book_entry(W2, "addr-x", BookPurpose::Send, "other wallet", 3)
            .unwrap();

        let all = db.address_book(W, None).unwrap();
        let order: Vec<_> = all.iter().map(|e| e.address.as_str()).collect();
        assert_eq!(order, ["addr-a", "addr-b", "addr-c"]);
        assert_eq!(all[2].label, None);

        let send = db.address_book(W, Some(BookPurpose::Send)).unwrap();
        assert_eq!(send.len(), 2);

        // Relabel keeps created_at.
        db.upsert_book_entry(W, "addr-b", BookPurpose::Send, "Bob", 50)
            .unwrap();
        let bob = db.book_entry(W, "addr-b").unwrap().unwrap();
        assert_eq!(bob.label.as_deref(), Some("Bob"));
        assert_eq!(bob.created_at, 1);

        assert!(db.delete_book_entry(W, "addr-b").unwrap());
        assert!(!db.delete_book_entry(W, "addr-b").unwrap());
        assert_eq!(db.book_entry(W, "addr-b").unwrap(), None);
        assert_eq!(db.label(W, LabelKind::Address, "addr-b").unwrap(), None);
    }

    #[test]
    fn tx_labels_and_messages() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_label(W, LabelKind::Tx, "t1", Some("rent"), 1)
            .unwrap();
        assert_eq!(
            db.label(W, LabelKind::Tx, "t1").unwrap().as_deref(),
            Some("rent")
        );
        assert_eq!(db.label(W, LabelKind::Address, "t1").unwrap(), None);
        db.set_label(W, LabelKind::Tx, "t1", None, 2).unwrap();
        assert_eq!(db.label(W, LabelKind::Tx, "t1").unwrap(), None);

        db.set_tx_message(W, "t1", Some("order 42"), 1).unwrap();
        assert_eq!(db.tx_message(W, "t1").unwrap().as_deref(), Some("order 42"));
        assert_eq!(db.tx_message(W2, "t1").unwrap(), None);
    }

    #[test]
    fn first_seen_times_keep_the_first_and_the_message() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_tx_message(W, "t1", Some("order 42"), 5).unwrap();
        db.note_txs_seen(W, &["t1".into(), "t2".into()], 9).unwrap();
        db.note_txs_seen(W, &["t2".into()], 20).unwrap();
        let mut seen = db.tx_seen_times(W).unwrap();
        seen.sort();
        assert_eq!(seen, vec![("t1".into(), 5), ("t2".into(), 9)]);
        assert_eq!(db.tx_message(W, "t1").unwrap().as_deref(), Some("order 42"));
        assert!(db.tx_seen_times(W2).unwrap().is_empty());

        db.set_wallet_name(W, "Savings", 3).unwrap();
        assert_eq!(
            db.wallets().unwrap(),
            vec![(W.to_string(), "Savings".to_string(), 3)]
        );
    }

    #[test]
    fn a_fiat_stamp_is_written_once() {
        let db = AppDb::open_in_memory().unwrap();
        let t1 = "a".repeat(64);
        let stamp = |price: &str, currency: &str| TxFiat {
            txid: t1.clone(),
            currency: currency.into(),
            price: price.into(),
            rate_at: 100,
            source: "ctx".into(),
        };
        db.stamp_tx_fiat(W, &[stamp("49.0967", "USD")], 110)
            .unwrap();
        // A later price, or another currency, never replaces it.
        db.stamp_tx_fiat(W, &[stamp("52.1", "EUR")], 500).unwrap();
        assert_eq!(db.tx_fiat(W).unwrap(), vec![stamp("49.0967", "USD")]);
        assert!(db.tx_fiat(W2).unwrap().is_empty());
        // The schema refuses what is not a stamp: a price that is not the
        // engine's decimal (1 to 15 digits, a dot and 1 to 12 more, above
        // zero) among them.
        for price in [
            ".",
            "1.2.3",
            "1.",
            ".5",
            "0",
            "0.000",
            "1234567890123456",
            "1.1234567890123",
            "1e3",
            "",
        ] {
            assert!(
                db.stamp_tx_fiat(
                    W,
                    &[TxFiat {
                        txid: "c".repeat(64),
                        ..stamp(price, "USD")
                    }],
                    1
                )
                .is_err(),
                "{price:?}"
            );
        }
        for (i, price) in ["123456789012345", "0.000000000001", "1.123456789012"]
            .into_iter()
            .enumerate()
        {
            let txid = format!("{i:0>64}");
            db.stamp_tx_fiat(
                W,
                &[TxFiat {
                    txid,
                    ..stamp(price, "USD")
                }],
                1,
            )
            .unwrap();
        }
        assert!(
            db.stamp_tx_fiat(
                W,
                &[TxFiat {
                    txid: "b".repeat(64),
                    ..stamp("-1", "USD")
                }],
                1
            )
            .is_err()
        );
        assert!(
            db.stamp_tx_fiat(
                W,
                &[TxFiat {
                    txid: "b".repeat(64),
                    ..stamp("1", "usd")
                }],
                1
            )
            .is_err()
        );
        assert!(
            db.stamp_tx_fiat(
                W,
                &[TxFiat {
                    txid: "short".into(),
                    ..stamp("1", "USD")
                }],
                1
            )
            .is_err()
        );
    }

    #[test]
    fn receive_requests_newest_first() {
        let db = AppDb::open_in_memory().unwrap();
        let a = db
            .add_receive_request(W, 10, "a1", Some(5), Some("l"), None)
            .unwrap();
        let b = db
            .add_receive_request(W, 20, "a2", None, None, Some("m"))
            .unwrap();
        let rows = db.receive_requests(W).unwrap();
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [b, a]);
        assert_eq!(rows[1].amount, Some(5));
        assert!(db.delete_receive_request(W, a).unwrap());
        assert!(!db.delete_receive_request(W2, b).unwrap());
        assert_eq!(db.receive_requests(W).unwrap().len(), 1);
    }

    #[test]
    fn zero_amount_request_is_refused_by_the_schema() {
        let db = AppDb::open_in_memory().unwrap();
        assert!(
            db.add_receive_request(W, 1, "a", Some(0), None, None)
                .is_err()
        );
    }

    /// Written settings and locks are put back as they were: a changed
    /// value, a released lock, a key and a lock that did not exist.
    #[test]
    fn written_settings_and_locks_are_put_back() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(W, "a", Some("old")).unwrap();
        assert!(db.lock_dust(W, "d", 1, 4).unwrap());
        assert!(db.unlock(W, "d", 1, 5).unwrap());
        let before = (db.setting(W, "a").unwrap(), db.locks(W).unwrap());
        let locks = [
            ("d".to_owned(), 1),
            ("n".to_owned(), 2),
            ("n".to_owned(), 2),
        ];
        let settings = [("a", "new".to_owned()), ("b", "x".to_owned())];
        let prior = db
            .write_settings_and_locks(W, &settings, &|_, _, new| new.to_owned(), &locks, 9, None)
            .unwrap();
        assert_eq!(db.setting(W, "a").unwrap().as_deref(), Some("new"));
        assert_eq!(db.setting(W, "b").unwrap().as_deref(), Some("x"));
        assert_eq!(
            db.locks(W)
                .unwrap()
                .iter()
                .filter(|r| r.is_locked())
                .count(),
            2
        );
        db.restore_settings_and_locks(&prior).unwrap();
        assert_eq!((db.setting(W, "a").unwrap(), db.locks(W).unwrap()), before);
        assert_eq!(db.setting(W, "b").unwrap(), None);
    }

    /// A stored value is merged with the written one; putting back restores
    /// the stored value, not the merged one.
    #[test]
    fn written_settings_merge_with_stored_ones_and_are_put_back() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(W, "a", Some("old")).unwrap();
        let merge = |key: &str, stored: &str, new: &str| format!("{key}:{stored}+{new}");
        let settings = [("a", "new".to_owned()), ("b", "x".to_owned())];
        let prior = db
            .write_settings_and_locks(W, &settings, &merge, &[], 9, None)
            .unwrap();
        assert_eq!(db.setting(W, "a").unwrap().as_deref(), Some("a:old+new"));
        assert_eq!(db.setting(W, "b").unwrap().as_deref(), Some("x"));
        db.restore_settings_and_locks(&prior).unwrap();
        assert_eq!(db.setting(W, "a").unwrap().as_deref(), Some("old"));
        assert_eq!(db.setting(W, "b").unwrap(), None);
    }

    /// Settings read before later writes are put back: a changed value and
    /// a key that did not exist.
    #[test]
    fn prior_settings_are_put_back() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(W, "a", Some("old")).unwrap();
        let prior = db
            .prior_settings(W, &["a".to_owned(), "b".to_owned()])
            .unwrap();
        db.set_setting(W, "a", Some("new")).unwrap();
        db.set_setting(W, "b", Some("x")).unwrap();
        db.restore_settings_and_locks(&prior).unwrap();
        assert_eq!(db.setting(W, "a").unwrap().as_deref(), Some("old"));
        assert_eq!(db.setting(W, "b").unwrap(), None);
    }

    /// A backup's settings rows a restore added, a non-UTF-8 key among
    /// them, are deleted again by the put-back; the wallet's own stay.
    #[test]
    fn settings_a_backup_added_are_deleted_by_the_put_back() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(W, "own", Some("mine")).unwrap();
        let row = |key: SqlValue| vec![SqlValue::Text(W.into()), key, SqlValue::Text("v".into())];
        let tables = [TableRows {
            table: "settings_kv".into(),
            columns: vec!["scope".into(), "key".into(), "value".into()],
            rows: vec![
                row(SqlValue::Text("own".into())),
                row(SqlValue::NonUtf8Text(b"k\xff".to_vec())),
            ],
        }];
        let backup = BackupRows {
            tables: &tables,
            replace: false,
        };
        let keep = |_: &str, _: &str, new: &str| new.to_owned();
        let prior = (db.write_settings_and_locks(W, &[], &keep, &[], 1, Some(backup))).unwrap();
        let count = || db.export_wallet_rows(W).unwrap()[0].rows.len();
        assert_eq!(count(), 2);

        db.restore_settings_and_locks(&prior).unwrap();

        assert_eq!(count(), 1);
        assert_eq!(db.setting(W, "own").unwrap().as_deref(), Some("mine"));
    }

    #[test]
    fn manual_and_dust_lock_lifecycle() {
        let db = AppDb::open_in_memory().unwrap();
        db.lock_manual(W, "t", 0, 1).unwrap();
        // A dust pass never downgrades a manual lock.
        assert!(!db.lock_dust(W, "t", 0, 2).unwrap());
        assert_eq!(db.locks(W).unwrap()[0].reason, LockReason::Manual);
        assert!(db.unlock(W, "t", 0, 3).unwrap());
        assert!(db.locks(W).unwrap().is_empty());

        // Dust lock, released by the user, is not re-locked by later passes.
        assert!(db.lock_dust(W, "d", 1, 4).unwrap());
        assert!(db.locks(W).unwrap()[0].is_locked());
        assert!(db.unlock(W, "d", 1, 5).unwrap());
        assert!(!db.unlock(W, "d", 1, 6).unwrap());
        assert!(!db.lock_dust(W, "d", 1, 7).unwrap());
        let row = &db.locks(W).unwrap()[0];
        assert_eq!(row.reason, LockReason::Dust);
        assert_eq!(row.released_at, Some(5));
        assert!(!row.is_locked());

        // The user can still lock it by hand.
        db.lock_manual(W, "d", 1, 8).unwrap();
        let row = &db.locks(W).unwrap()[0];
        assert_eq!(row.reason, LockReason::Manual);
        assert!(row.is_locked());
    }

    #[test]
    fn prune_drops_rows_of_spent_outpoints() {
        let db = AppDb::open_in_memory().unwrap();
        db.lock_manual(W, "keep", 0, 1).unwrap();
        db.lock_dust(W, "gone", 0, 1).unwrap();
        assert_eq!(db.prune_locks(W, |txid, _| txid == "keep").unwrap(), 1);
        assert_eq!(db.locks(W).unwrap().len(), 1);
    }

    #[test]
    fn settings_set_get_delete() {
        let db = AppDb::open_in_memory().unwrap();
        assert_eq!(db.setting(GLOBAL_SCOPE, "k").unwrap(), None);
        db.set_setting(GLOBAL_SCOPE, "k", Some("1")).unwrap();
        db.set_setting(GLOBAL_SCOPE, "k", Some("2")).unwrap();
        db.set_setting(W, "k", Some("w")).unwrap();
        assert_eq!(db.setting(GLOBAL_SCOPE, "k").unwrap().as_deref(), Some("2"));
        assert_eq!(db.setting(W, "k").unwrap().as_deref(), Some("w"));
        db.set_setting(GLOBAL_SCOPE, "k", None).unwrap();
        assert_eq!(db.setting(GLOBAL_SCOPE, "k").unwrap(), None);
    }

    /// After a full checkpoint the write is in the database file itself:
    /// a copy of that file alone (no `-wal`) has it; an ordinary commit is
    /// only in the WAL.
    #[test]
    fn a_full_checkpoint_puts_committed_writes_in_the_database_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APP_DB_FILE);
        let db = AppDb::open(&path).unwrap();
        // Migrations leave a WAL; start from a checkpointed file.
        db.checkpoint_full().unwrap();
        let in_file_alone = |key: &str| {
            let copy = dir.path().join("copy.sqlite");
            std::fs::copy(&path, &copy).unwrap();
            let conn = Connection::open_with_flags(&copy, OpenFlags::default()).unwrap();
            let found: Option<String> = conn
                .query_row("SELECT value FROM settings_kv WHERE key = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()
                .unwrap();
            drop(conn);
            std::fs::remove_file(&copy).unwrap();
            found.is_some()
        };
        db.set_setting(GLOBAL_SCOPE, "wal_only", Some("1")).unwrap();
        assert!(!in_file_alone("wal_only"));
        db.checkpoint_full().unwrap();
        assert!(in_file_alone("wal_only"));

        let reader = Connection::open_with_flags(&path, OpenFlags::default()).unwrap();
        reader
            .execute_batch("BEGIN; SELECT * FROM settings_kv;")
            .unwrap();
        db.set_setting(GLOBAL_SCOPE, "later", Some("1")).unwrap();
        assert!(db.checkpoint_full().is_err(), "a reader pins the WAL");
    }

    #[test]
    fn a_raised_setting_never_goes_down() {
        let db = AppDb::open_in_memory().unwrap();
        let raise = |v, keep| db.raise_setting(GLOBAL_SCOPE, "b", v, keep).unwrap();
        assert_eq!(raise(900, true), "900");
        assert_eq!(raise(2000, true), "900", "kept");
        assert_eq!(raise(2000, false), "2000");
        assert_eq!(raise(1000, false), "2000", "a stale caller");
        assert_eq!(raise(10_000, false), "10000", "numeric, not text, order");
        db.set_setting(GLOBAL_SCOPE, "b", Some("garbled")).unwrap();
        assert_eq!(raise(20_000, false), "garbled");
        assert_eq!(
            db.setting(GLOBAL_SCOPE, "b").unwrap().as_deref(),
            Some("garbled")
        );
    }

    #[test]
    fn governance_registrations_put_replace_and_remove() {
        let db = AppDb::open_in_memory().unwrap();
        assert!(db.governance_registrations().unwrap().is_empty());
        db.update_governance_registrations(&[([1; 32], vec![1]), ([2; 32], vec![2])], &[])
            .unwrap();
        db.update_governance_registrations(&[([2; 32], vec![2, 2])], &[[1; 32], [9; 32]])
            .unwrap();
        assert_eq!(
            db.governance_registrations().unwrap(),
            vec![([2; 32], vec![2, 2])]
        );
        // A key of another length never comes back.
        db.conn()
            .execute(
                "INSERT INTO governance_registrations VALUES (x'01', x'02')",
                [],
            )
            .unwrap_err();
    }

    #[test]
    fn settings_with_prefix_lists_one_scope() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(W, "abandoned:b", Some("2")).unwrap();
        db.set_setting(W, "abandoned:a", Some("1")).unwrap();
        db.set_setting(W, "other", Some("x")).unwrap();
        db.set_setting(W2, "abandoned:c", Some("3")).unwrap();
        assert_eq!(
            db.settings_with_prefix(W, "abandoned:").unwrap(),
            vec![
                ("abandoned:a".to_string(), "1".to_string()),
                ("abandoned:b".to_string(), "2".to_string())
            ]
        );
        assert!(db.settings_with_prefix(W, "none").unwrap().is_empty());
    }

    #[test]
    fn local_settings_with_a_prefix_read_every_wallets_local_scope_only() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(&local_scope(W2), "p.b", Some("2")).unwrap();
        db.set_setting(&local_scope(W), "p.a", Some("1")).unwrap();
        db.set_setting(&local_scope(W), "q.a", Some("x")).unwrap();
        db.set_setting(W, "p.a", Some("wallet")).unwrap();
        db.set_setting("", "p.a", Some("app")).unwrap();
        db.conn()
            .execute(
                "INSERT INTO settings_kv (scope, key, value) VALUES ('local:cc', 'p.c', CAST(?1 AS TEXT))",
                params![b"\xff".to_vec()],
            )
            .unwrap();
        assert_eq!(
            db.local_settings_with_prefix("p.").unwrap(),
            vec![
                (W.to_string(), "p.a".to_string(), "1".to_string()),
                (W2.to_string(), "p.b".to_string(), "2".to_string())
            ]
        );
    }

    #[test]
    fn local_settings_of_a_key_skip_unreadable_rows_and_clear_with_a_write() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(&local_scope(W2), "k", Some("2")).unwrap();
        db.set_setting(&local_scope(W), "k", Some("1")).unwrap();
        db.set_setting(W, "k", Some("wallet")).unwrap();
        db.set_setting("", "k", Some("app")).unwrap();
        db.set_setting(&local_scope(W), "other", Some("x")).unwrap();
        let insert = "INSERT INTO settings_kv (scope, key, value) VALUES (CAST(?1 AS TEXT), 'k', CAST(?2 AS TEXT))";
        db.conn()
            .execute(insert, params![b"local:cc".to_vec(), b"\xff".to_vec()])
            .unwrap();
        db.conn()
            .execute(insert, params![b"local:\xfe".to_vec(), b"3".to_vec()])
            .unwrap();
        assert_eq!(
            db.local_settings_of_key("k").unwrap(),
            vec![
                (W.to_string(), "1".to_string()),
                (W2.to_string(), "2".to_string())
            ]
        );
        assert_eq!(db.local_wallets_with_key("k").unwrap(), [W, W2, "cc"]);

        db.set_setting_clearing_local("", "keep", Some("0"), "k")
            .unwrap();
        assert!(db.local_settings_of_key("k").unwrap().is_empty());
        let left: i64 = db
            .conn()
            .query_row(
                "SELECT count(*) FROM settings_kv WHERE key = 'k' AND scope >= 'local:' AND scope < 'local;'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        assert_eq!(db.setting("", "keep").unwrap().as_deref(), Some("0"));
        assert_eq!(db.setting(W, "k").unwrap().as_deref(), Some("wallet"));
        assert_eq!(db.setting("", "k").unwrap().as_deref(), Some("app"));
        assert_eq!(
            db.setting(&local_scope(W), "other").unwrap().as_deref(),
            Some("x")
        );
    }

    #[test]
    fn delete_wallet_removes_only_that_wallets_rows() {
        let db = AppDb::open_in_memory().unwrap();
        for w in [W, W2] {
            db.set_wallet_name(w, "n", 1).unwrap();
            db.upsert_book_entry(w, "a", BookPurpose::Send, "l", 1)
                .unwrap();
            db.set_label(w, LabelKind::Tx, "t", Some("x"), 1).unwrap();
            db.set_tx_message(w, "t", Some("m"), 1).unwrap();
            db.add_receive_request(w, 1, "a", None, None, None).unwrap();
            db.lock_manual(w, "t", 0, 1).unwrap();
            db.set_setting(w, "k", Some("v")).unwrap();
            db.set_setting(&local_scope(w), "k", Some("v")).unwrap();
        }
        // The local scope stays out of a backup.
        let exported = db.export_wallet_rows(W).unwrap();
        let settings = exported.iter().find(|t| t.table == "settings_kv").unwrap();
        assert_eq!(settings.rows.len(), 1);
        db.delete_wallet(W).unwrap();
        assert_eq!(db.setting(&local_scope(W), "k").unwrap(), None);
        assert_eq!(db.setting(&local_scope(W2), "k").unwrap(), Some("v".into()));
        assert!(db.address_book(W, None).unwrap().is_empty());
        assert!(db.labels(W, LabelKind::Tx).unwrap().is_empty());
        assert_eq!(db.tx_message(W, "t").unwrap(), None);
        assert!(db.receive_requests(W).unwrap().is_empty());
        assert!(db.locks(W).unwrap().is_empty());
        assert_eq!(db.setting(W, "k").unwrap(), None);
        assert_eq!(db.wallet_names().unwrap(), vec![(W2.into(), "n".into())]);
        assert_eq!(db.address_book(W2, None).unwrap().len(), 1);
        assert_eq!(db.locks(W2).unwrap().len(), 1);
    }

    #[test]
    fn a_removed_wallet_keeps_whom_its_sends_paid() {
        let db = AppDb::open_in_memory().unwrap();
        let (old, now) = (local_scope(W), dispatch_scope(W));
        let key = |id: &str| format!("{SHIELDED_PAYEE_PREFIX}{id}");
        for (scope, id, value) in [
            (&old, "1", "as 1.0.2 kept it"),
            (&old, "2", "older"),
            (&now, "2", "newer"),
            (&local_scope(W2), "1", "another's"),
        ] {
            db.set_setting(scope, &key(id), Some(value)).unwrap();
        }
        db.set_setting(&old, "k", Some("v")).unwrap();
        db.delete_wallet(W).unwrap();
        // The removal may be finished later, too.
        db.readmit_wallet(W).unwrap();
        assert_eq!(db.settings_with_prefix(&old, "").unwrap(), []);
        assert_eq!(
            db.settings_with_prefix(&now, "").unwrap(),
            [
                (key("1"), "as 1.0.2 kept it".into()),
                (key("2"), "newer".into())
            ]
        );
        assert_eq!(
            db.setting(&local_scope(W2), &key("1")).unwrap().as_deref(),
            Some("another's")
        );
        assert_eq!(
            db.settings_with_prefix(&dispatch_scope(W2), "").unwrap(),
            []
        );
    }

    #[test]
    fn the_linked_sqlite_has_the_wal_close_deadlock_fix() {
        assert!(
            rusqlite::version_number() >= 3_051_002,
            "SQLite {} can deadlock closing a WAL database (#105); 3.51.2 fixes it",
            rusqlite::version()
        );
    }
}
