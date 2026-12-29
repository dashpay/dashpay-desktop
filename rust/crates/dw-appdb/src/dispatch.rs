//! The dispatch journal: `dispatch.sqlite`, one per network directory
//! (E0-04 design §6). Only the engine's dispatch fence writes it.
//!
//! - `dispatch` holds registered artifacts (asset locks, Mode A) with their
//!   recovery payload. On disk a row moves 0 (`Unsent`) → 1 (`Dispatching`)
//!   only; 2 (`PreFence`) is written only by the seeding. No statement sets
//!   `state` to 0, and the only delete is [`DispatchJournal::erase_wallet`].
//! - `step_log` is append-only (DEC-154): the write-ahead markers of
//!   resumable row-less steps (§7.6), each "possibly dispatched", and the
//!   artifacts' resolutions (`NotSent`, `Sent`, `MaybeSent`), in one
//!   sequence. A `NotSent` row supersedes the artifact's earlier markers; a
//!   `Sent` or `MaybeSent` row is final, so no later `NotSent` revokes them
//!   ([`standing`]). No row is changed. Rows are deleted under one
//!   predicate only (DEC-160): an artifact's rows go once it has no standing
//!   marker and no `Sent` or `MaybeSent` row ([`compactable`]). The sweep at
//!   open and [`DispatchJournal::erase_wallet`] evaluate it inside their
//!   `DELETE`; whatever it keeps outlives a wallet's removal.
//! - `funding_marker` and `self_spend` (schema 3, Mode B, §2a.3) are
//!   append-only too. A funding step's marker row is written with its
//!   `funding_marker` row (the funding key) in one transaction, which shares
//!   the marker row's `seq`, so it stands exactly while that marker stands
//!   ([`standing_calls`]). A `self_spend` row records Repair's self-spend of
//!   a funding against the marker standing when it was written (its
//!   `marker`). Both tables' rows of an artifact go exactly when its
//!   `step_log` rows are compacted, in the same `DELETE`'s transaction.
//! - `signed_lock` (schema 4, Mode B, §2a.6) records an asset lock a
//!   funding call signed: its txid and inputs, against the marker standing
//!   when it was written, before the library broadcasts it. It is
//!   append-only, stands while that marker does, and goes with the
//!   artifact's rows like the other two.
//! - Schema 5 gives each `self_spend` row its provenance: written since,
//!   it lists the signed locks it was checked to spend an input of (its
//!   `conflicts`); written before, it is legacy and lists none
//!   ([`SelfSpendProvenance`], review P2b r3 R3-01).
//! - Schema 6 gives each `funding_marker` row written since its
//!   `durable_record` flag: the engine that wrote it records every asset
//!   lock the step's calls sign in `signed_lock` before the library may
//!   send it, or stops the process (E0-04 §2a.7). So a flagged marker with
//!   no `signed_lock` row and no running call has nothing on the wire; an
//!   unflagged one (written before) cannot say so. No shipped build wrote
//!   a funding marker (they stop at schema 2): unflagged markers exist in
//!   development journals only. Schema 6 adds `funding_tombstone` too: a
//!   funding step Repair resolved (its self-spend, ChainLocked, takes an
//!   input of every lock the step's call signed), against the marker it
//!   answers. Its signed locks are dead for good (a ChainLock is final);
//!   the marker keeps standing, so the step's rows outlive the sweep and a
//!   wallet's removal ([`compactable`]), and no call of the step runs
//!   again.
//! - Schema 7 adds `funding_release` (review R6-01): a funding call
//!   under a marker was about to release its first signature, written
//!   before the vault signs. A store before the library's send cannot be
//!   relied on (a producer may send a lock it never stored), so the flag
//!   now means: a flagged marker with no `funding_release` row has nothing
//!   signed under it, and one with a row but no `signed_lock` row may have
//!   a lock out. Schema 6 wrote no releases, so 6 → 7 clears every flag.
//! - Schema 8 adds `top_up_settled` (DP1-06, review Sol r1): a top-up's
//!   asset lock settled for good, by Platform's proved apply or by the
//!   user. It is keyed by the lock, not by an artifact: no sweep and no
//!   removal deletes it, so it outlives the wallet's own store (whose
//!   `Consumed` mark a removal erases) as long as the `signed_lock` row of
//!   the top-up's `Sent` step does.
//! - Schema 9 adds `shielded_redrive` (0.1 E1, E0-04 Q15 ruling (c),
//!   DEC-1032): the audit of shielded spends whose broadcast the library
//!   could not confirm, one row per spend (its activity row's id) with
//!   Platform's hash of the signed transition the library persisted to
//!   re-send. No sweep and no removal deletes it.
//! - Schema 10 adds `shielded_unrecorded` and its nullifiers (0.1 E1
//!   R3-1, DEC-1057): a shielded spend whose broadcast the library could
//!   not confirm and whose record it failed to store, so nothing of the
//!   library's keeps it past the session. The engine's marker: the wallet,
//!   the spend's activity id, its anchor and the nullifiers it spent, each
//!   flagged once a proved scan (or a proved result) shows it spent. The
//!   marker goes when all are, or with the wallet's removal; nothing else
//!   deletes it.
//! - Schema 11 adds `shielded_artifact` and its two nullifier tables: one
//!   row per shielded spend (its activity id) the engine answers for, with
//!   Platform's hash of its signed transition (`st_hash`), its kind, its
//!   anchor, the nullifiers of the notes it selected and those it
//!   published, where it came from (`origin`), its state, the library's
//!   disposition of it and whether that was acknowledged. Only an imported
//!   marker may lack an `st_hash`, which the table and the writer both
//!   refuse otherwise. The 10 → 11 step imports every `shielded_redrive`
//!   row (`st_hash` = its transition) and every marker with its
//!   nullifiers (no `st_hash`), each `unclassified` until the engine's
//!   classification ([`DispatchJournal::classify_shielded_imports`]) reads
//!   it as `unresolved` or, its wallet unknown, `archived` for good. The
//!   0.1 tables stay as they were.
//! - Schema 12 adds the drained fork tables (the `drain` module) and,
//!   since, `shielded_create_consumed`: a Shielded create the engine proved
//!   consumed, which outlives its wallet's app rows
//!   ([`DispatchJournal::mark_create_consumed`]).
//! - `meta` holds the schema version, the creation time and the per-wallet
//!   `seeded:<wallet hex>` marks.
//!
//! The file is separate from `app.sqlite` (§6.2): it runs
//! `synchronous=FULL` (and `fullfsync` on Apple platforms), it stays out of
//! `.dwbackup`'s row export, and its rows outlive the wallet rows they
//! describe. A schema newer than this build is reported as
//! [`JournalOpen::NewerSchema`] instead of failing a CHECK later; the
//! engine then disables its fence (§6.4).
//!
//! Like [`crate::AppDb`], every method is a short synchronous SQLite call on
//! one connection behind a mutex; async callers run them on the blocking
//! pool.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{AppDbError, Result};

mod drain;
pub use drain::{
    DrainedDisposition, DrainedOutcome, DrainedReleaseCandidate, NeverSentSpend, ShieldedDrainPlan,
    ShieldedDrainState,
};

/// File name of the journal inside a network directory.
pub const DISPATCH_DB_FILE: &str = "dispatch.sqlite";

/// The schema this build reads and writes. Version 1 (a `step` table whose
/// rows a definite resolution deleted) is migrated at open (DEC-154), and
/// so are version 2 (no Mode B tables), 3 (no `signed_lock`), 4 (no
/// self-spend provenance), 5 (no `durable_record` flag) and 6 (no
/// `funding_release`); every migration only adds, except that 6 → 7 clears
/// the flags schema 6 set. Version 12 adds the tables a fork-written
/// shielded store drains into (the `drain` module).
/// Version 13 records the source Orchard account of each shielded spend.
pub const DISPATCH_SCHEMA: u32 = 13;

const ADD_SOURCE_ACCOUNT: &str = "ALTER TABLE shielded_artifact ADD COLUMN
    source_account INTEGER NOT NULL DEFAULT 0 CHECK (source_account BETWEEN 0 AND 2147483647)";

const SCHEMA_BASE: &str = "
CREATE TABLE meta (k TEXT PRIMARY KEY, v BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE dispatch (
  wallet        BLOB NOT NULL CHECK (length(wallet) = 32),
  txid          BLOB NOT NULL CHECK (length(txid) = 32),
  origin_lease  BLOB CHECK (origin_lease IS NULL OR length(origin_lease) = 16),
  process       BLOB CHECK (process IS NULL OR length(process) = 16),
  state         INTEGER NOT NULL CHECK (state IN (0, 1, 2)),
  payload       BLOB NOT NULL,
  registered_at INTEGER NOT NULL,
  dispatched_at INTEGER,
  PRIMARY KEY (wallet, txid)
) WITHOUT ROWID;
";

/// Version 1's marker table, for the migration's tests.
#[cfg(test)]
const STEP_V1: &str = "
CREATE TABLE step (
  wallet    BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id   TEXT NOT NULL,
  artifact  BLOB NOT NULL CHECK (length(artifact) = 32),
  state     INTEGER NOT NULL CHECK (state = 1),
  at        INTEGER NOT NULL,
  PRIMARY KEY (wallet, step_id, artifact)
) WITHOUT ROWID;
";

/// `kind`: 0 a marker of `step_id`, 1 `NotSent`, 2 `Sent`, 3 `MaybeSent`.
const STEP_LOG: &str = "
CREATE TABLE step_log (
  seq       INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet    BLOB NOT NULL CHECK (length(wallet) = 32),
  artifact  BLOB NOT NULL CHECK (length(artifact) = 32),
  kind      INTEGER NOT NULL CHECK (kind IN (0, 1, 2, 3)),
  step_id   TEXT CHECK ((kind = 0) = (step_id IS NOT NULL)),
  at        INTEGER NOT NULL
);
CREATE INDEX step_log_artifact ON step_log (wallet, artifact, seq);
";

/// Version 1 → 2: the markers move to `step_log` in a stable order. A
/// version 1 file holds no resolution (its definite resolutions deleted
/// their markers), so every marker stands.
const MIGRATE_V1: &str = "
INSERT INTO step_log (wallet, artifact, kind, step_id, at)
  SELECT wallet, artifact, 0, step_id, at FROM step ORDER BY at, wallet, step_id, artifact;
DROP TABLE step;
UPDATE meta SET v = 2 WHERE k = 'schema';
";

/// Version 3 (Mode B, E0-04 P2b): a funding step's key, and Repair's
/// self-spends (§2a.3, §2a.5). Both append-only. A `funding_marker` row's
/// `seq` is the `seq` of the `step_log` marker row written with it; a
/// `self_spend` row's `marker` is the `seq` of the marker it answers.
const MODE_B: &str = "
CREATE TABLE funding_marker (
  seq            INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet         BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id        TEXT NOT NULL,
  artifact       BLOB NOT NULL CHECK (length(artifact) = 32),
  funding_type   INTEGER NOT NULL CHECK (funding_type BETWEEN 0 AND 255),
  identity_index INTEGER NOT NULL CHECK (identity_index BETWEEN 0 AND 4294967295),
  account        INTEGER NOT NULL CHECK (account BETWEEN 0 AND 4294967295),
  at             INTEGER NOT NULL
);
CREATE INDEX funding_marker_artifact ON funding_marker (wallet, artifact);
CREATE TABLE self_spend (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet   BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id  TEXT NOT NULL,
  artifact BLOB NOT NULL CHECK (length(artifact) = 32),
  txid     BLOB NOT NULL CHECK (length(txid) = 32),
  marker   INTEGER NOT NULL,
  at       INTEGER NOT NULL
);
CREATE INDEX self_spend_artifact ON self_spend (wallet, artifact);
";

/// Version 2 → 3: the Mode B tables are new and empty.
const MIGRATE_V2: &str = "UPDATE meta SET v = 3 WHERE k = 'schema';";

/// Version 4 (E0-04 P2b r2): the asset locks funding calls signed. A row's
/// `marker` is the `seq` of the marker it answers; `inputs` is the lock's
/// input outpoints, 36 bytes each (txid, then vout little-endian).
const SIGNED_LOCK: &str = "
CREATE TABLE signed_lock (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet   BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id  TEXT NOT NULL,
  artifact BLOB NOT NULL CHECK (length(artifact) = 32),
  txid     BLOB NOT NULL CHECK (length(txid) = 32),
  inputs   BLOB NOT NULL CHECK (length(inputs) > 0 AND length(inputs) % 36 = 0),
  marker   INTEGER NOT NULL,
  at       INTEGER NOT NULL
);
CREATE INDEX signed_lock_artifact ON signed_lock (wallet, artifact);
";

/// Version 3 → 4: `signed_lock` is new and empty.
const MIGRATE_V3: &str = "UPDATE meta SET v = 4 WHERE k = 'schema';";

/// Version 5 (E0-04 P2b r3, review R3-01): a self-spend's provenance. `0`
/// is legacy (written before version 5, by an engine that did not check
/// what it conflicts with); `1` was written with `conflicts`, one 68-byte
/// entry per signed lock it was checked to spend an input of (the lock's
/// txid, then that input: txid, vout little-endian; both txids in internal
/// byte order, like `signed_lock`'s, while `self_spend.txid` is in display
/// order). A row of `1` with none was written only by the P2b r3 build
/// (admitted on a complete recovery); it shows nothing, like a legacy one
/// (review P2b r4 R4-01). A legacy row keeps its txid's row: a later record
/// of the same txid adds nothing.
const SELF_SPEND_PROVENANCE: &str = "
ALTER TABLE self_spend ADD COLUMN provenance INTEGER NOT NULL DEFAULT 0
  CHECK (provenance IN (0, 1));
ALTER TABLE self_spend ADD COLUMN conflicts BLOB NOT NULL DEFAULT x''
  CHECK (length(conflicts) % 68 = 0);
";

/// Version 4 → 5: every self-spend already written is legacy.
const MIGRATE_V4: &str = "UPDATE meta SET v = 5 WHERE k = 'schema';";

/// Version 6 (E0-04 P2b, PA-2, review OD-02): `durable_record` is `1` on
/// a funding marker written by an engine that records every asset lock
/// the step's calls sign durably before the library may send it (§2a.7),
/// set when the marker is created; `0` on one written before, whose calls'
/// locks may have gone out with no record.
const DURABLE_RECORD: &str = "
ALTER TABLE funding_marker ADD COLUMN durable_record INTEGER NOT NULL DEFAULT 0
  CHECK (durable_record IN (0, 1));
";

/// Version 6 (E0-04 P2b, DP1-02 PA-3, review OD-06): a funding step
/// Repair resolved, one row per marker. `self_spend` is the ChainLocked
/// self-spend's txid (display order, like `self_spend.txid`); `marker` the
/// `seq` of the marker it answers, whose signed locks are the step's dead
/// ones.
const TOMBSTONE: &str = "
CREATE TABLE funding_tombstone (
  seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet     BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id    TEXT NOT NULL,
  artifact   BLOB NOT NULL CHECK (length(artifact) = 32),
  self_spend BLOB NOT NULL CHECK (length(self_spend) = 32),
  marker     INTEGER NOT NULL UNIQUE,
  at         INTEGER NOT NULL
);
CREATE INDEX funding_tombstone_artifact ON funding_tombstone (wallet, artifact);
";

/// Version 5 → 6: every funding marker already written is unflagged, and
/// `funding_tombstone` is new and empty.
const MIGRATE_V5: &str = "UPDATE meta SET v = 6 WHERE k = 'schema';";

/// Version 7 (E0-04 P2b r6, review R6-01): a funding call under `marker`
/// was about to release its first signature, one row per marker, written
/// before the vault signs. A flagged marker with none has nothing signed
/// under it, so nothing on the wire, whatever any producer did after
/// signing; one with a row and no `signed_lock` row may have a lock out.
const RELEASE: &str = "
CREATE TABLE funding_release (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,
  wallet   BLOB NOT NULL CHECK (length(wallet) = 32),
  step_id  TEXT NOT NULL,
  artifact BLOB NOT NULL CHECK (length(artifact) = 32),
  marker   INTEGER NOT NULL UNIQUE,
  at       INTEGER NOT NULL
);
CREATE INDEX funding_release_artifact ON funding_release (wallet, artifact);
";

/// Version 6 → 7: `funding_release` is new and empty, and every marker is
/// unflagged: schema 6 wrote no release, so its flag cannot say that
/// nothing was signed (review R6-01).
const MIGRATE_V6: &str = "
UPDATE funding_marker SET durable_record = 0;
UPDATE meta SET v = 7 WHERE k = 'schema';
";

/// Version 8 (DP1-06, review Sol r1): the top-up locks settled for good,
/// one row per lock (the first write's). `how`: 0 Platform's proved apply,
/// 1 the user's word. `txid` in internal byte order, like `signed_lock`'s.
const TOP_UP_SETTLED: &str = "
CREATE TABLE top_up_settled (
  wallet BLOB NOT NULL CHECK (length(wallet) = 32),
  txid   BLOB NOT NULL CHECK (length(txid) = 32),
  how    INTEGER NOT NULL CHECK (how IN (0, 1)),
  at     INTEGER NOT NULL,
  PRIMARY KEY (wallet, txid)
) WITHOUT ROWID;
";

/// Version 7 → 8: `top_up_settled` is new and empty.
const MIGRATE_V7: &str = "UPDATE meta SET v = 8 WHERE k = 'schema';";

/// Version 9 (0.1 E1, DEC-1032): each shielded spend the library holds to
/// re-send, by its activity row's id, with Platform's hash of the signed
/// transition (SHA-256 of its bytes); the first write's stands. `IF NOT
/// EXISTS`: a journal taken back to an older schema version by hand (as
/// the migration tests do) may still hold it.
const SHIELDED_REDRIVE: &str = "
CREATE TABLE IF NOT EXISTS shielded_redrive (
  wallet     BLOB NOT NULL CHECK (length(wallet) = 32),
  activity   BLOB NOT NULL CHECK (length(activity) = 32),
  transition BLOB NOT NULL CHECK (length(transition) = 32),
  at         INTEGER NOT NULL,
  PRIMARY KEY (wallet, activity)
) WITHOUT ROWID;
";

/// Version 8 → 9: `shielded_redrive` is new and empty.
const MIGRATE_V8: &str = "UPDATE meta SET v = 9 WHERE k = 'schema';";

/// Version 10 (0.1 E1 R3-1, DEC-1057): the engine's marker of each
/// shielded spend of unknown result the library kept no record of, by its
/// activity row's id, with the anchor it was built on and one row per
/// nullifier it spent (`spent` once a proved scan or result shows it
/// spent). `IF NOT EXISTS`, as `shielded_redrive`.
const SHIELDED_UNRECORDED: &str = "
CREATE TABLE IF NOT EXISTS shielded_unrecorded (
  wallet   BLOB NOT NULL CHECK (length(wallet) = 32),
  activity BLOB NOT NULL CHECK (length(activity) = 32),
  anchor   BLOB NOT NULL CHECK (length(anchor) = 32),
  at       INTEGER NOT NULL,
  PRIMARY KEY (wallet, activity)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS shielded_unrecorded_nullifier (
  wallet    BLOB NOT NULL CHECK (length(wallet) = 32),
  activity  BLOB NOT NULL CHECK (length(activity) = 32),
  nullifier BLOB NOT NULL CHECK (length(nullifier) = 32),
  spent     INTEGER NOT NULL DEFAULT 0 CHECK (spent IN (0, 1)),
  PRIMARY KEY (wallet, activity, nullifier)
) WITHOUT ROWID;
";

/// Version 9 → 10: the markers are new and empty.
const MIGRATE_V9: &str = "UPDATE meta SET v = 10 WHERE k = 'schema';";

/// Version 11: each shielded spend the engine answers for, by its activity
/// row's id. `st_hash` is Platform's hash of its signed transition, absent
/// only for an imported marker (whose transition no one kept). `status`
/// is the engine's reading: `unclassified` (imported, not read yet),
/// `registered`, `unresolved` (`status_reason` `unrecorded` for a marker),
/// `archived` (its wallet was gone when it was read: never shown, never
/// gating, reserving nothing) or settled. `disposition_kind` and
/// `disposition_reason` are the library's stored strings, in the
/// combinations it decodes; no combination reads as unknown to the CHECK.
/// `identity_id` is a top-up's identity, or the one a create makes. A note's `spent` is set once a
/// proved scan or result shows it spent. `IF NOT EXISTS`, as
/// `shielded_redrive`.
const SHIELDED_ARTIFACT: &str = "
CREATE TABLE IF NOT EXISTS shielded_artifact (
  wallet             BLOB NOT NULL CHECK (length(wallet) = 32),
  activity           BLOB NOT NULL CHECK (length(activity) = 32),
  origin             TEXT NOT NULL
    CHECK (origin IN ('dispatched', 'imported_redrive', 'imported_marker')),
  st_hash            BLOB CHECK (st_hash IS NULL OR length(st_hash) = 32),
  kind               TEXT CHECK (kind IS NULL OR kind IN
    ('transfer', 'unshield', 'withdraw', 'identity_top_up', 'identity_create')),
  anchor             BLOB CHECK (anchor IS NULL OR length(anchor) = 32),
  identity_id        BLOB CHECK (identity_id IS NULL OR length(identity_id) = 32),
  status             TEXT NOT NULL CHECK (status IN
    ('unclassified', 'registered', 'unresolved', 'archived', 'executed', 'not_executed')),
  status_reason      TEXT CHECK (status_reason IS NULL
    OR (status_reason = 'unrecorded' AND status = 'unresolved')),
  disposition_kind   TEXT,
  disposition_reason TEXT,
  acked              INTEGER NOT NULL DEFAULT 0 CHECK (acked IN (0, 1)),
  at                 INTEGER NOT NULL,
  PRIMARY KEY (wallet, activity),
  CHECK (st_hash IS NOT NULL OR origin = 'imported_marker'),
  CHECK (origin <> 'dispatched' OR (kind IS NOT NULL AND anchor IS NOT NULL)),
  CHECK ((disposition_kind IS NULL AND disposition_reason IS NULL)
    OR (disposition_kind = 'executed' AND disposition_reason IS NULL)
    OR (disposition_kind IS NOT NULL AND disposition_reason IS NOT NULL
        AND ((disposition_kind = 'not_executed'
              AND disposition_reason IN ('refused', 'abandoned', 'rejected', 'pruned'))
          OR (disposition_kind = 'unresolved' AND disposition_reason IN
              ('deserialize_dropped', 'purged', 'unattributable', 'cancelled')))))
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS shielded_artifact_note (
  wallet    BLOB NOT NULL CHECK (length(wallet) = 32),
  activity  BLOB NOT NULL CHECK (length(activity) = 32),
  nullifier BLOB NOT NULL CHECK (length(nullifier) = 32),
  spent     INTEGER NOT NULL DEFAULT 0 CHECK (spent IN (0, 1)),
  PRIMARY KEY (wallet, activity, nullifier)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS shielded_artifact_published (
  wallet    BLOB NOT NULL CHECK (length(wallet) = 32),
  activity  BLOB NOT NULL CHECK (length(activity) = 32),
  position  INTEGER NOT NULL CHECK (position >= 0),
  nullifier BLOB NOT NULL CHECK (length(nullifier) = 32),
  PRIMARY KEY (wallet, activity, position)
) WITHOUT ROWID;
";

/// Version 10 → 11: every shielded spend of the 0.1 tables becomes an
/// artifact, `unclassified`: a `shielded_redrive` row with its transition
/// as `st_hash`, a marker with its anchor and nullifiers and no `st_hash`.
/// A spend in both keeps the redrive row's `st_hash` and gains the
/// marker's anchor and nullifiers. Each note keeps its `spent` flag. The
/// 0.1 rows are left as they were. Only a key conflict is skipped: a row
/// any CHECK refuses fails the step.
const MIGRATE_V10: &str = "
INSERT INTO shielded_artifact (wallet, activity, origin, st_hash, status, at)
  SELECT wallet, activity, 'imported_redrive', transition, 'unclassified', at
  FROM shielded_redrive WHERE true
  ON CONFLICT (wallet, activity) DO NOTHING;
INSERT INTO shielded_artifact (wallet, activity, origin, anchor, status, at)
  SELECT wallet, activity, 'imported_marker', anchor, 'unclassified', at
  FROM shielded_unrecorded WHERE true
  ON CONFLICT (wallet, activity) DO UPDATE SET anchor = excluded.anchor
  WHERE shielded_artifact.anchor IS NULL;
INSERT INTO shielded_artifact_note (wallet, activity, nullifier, spent)
  SELECT wallet, activity, nullifier, spent FROM shielded_unrecorded_nullifier WHERE true
  ON CONFLICT (wallet, activity, nullifier) DO NOTHING;
UPDATE meta SET v = 11 WHERE k = 'schema';
";

/// Version 12, added since its first build and run at every open of one
/// (`IF NOT EXISTS`): each Shielded identity create the engine proved
/// consumed (its notes spent with no identity, nothing owed), by its
/// wallet and transition hash. It is the journal's copy of `app.sqlite`'s
/// `dp_registration_proved` proof reading consumed, which a wallet's
/// removal deletes before it archives the wallet's artifacts. No sweep and
/// no removal deletes it.
const SHIELDED_CREATE_CONSUMED: &str = "
CREATE TABLE IF NOT EXISTS shielded_create_consumed (
  wallet  BLOB NOT NULL CHECK (length(wallet) = 32),
  st_hash BLOB NOT NULL CHECK (length(st_hash) = 32),
  at      INTEGER NOT NULL,
  PRIMARY KEY (wallet, st_hash)
) WITHOUT ROWID;
";

/// Which of `wallet`'s creates `st_hashes` the journal open on `conn`
/// marks consumed ([`DispatchJournal::mark_create_consumed`]); none in a
/// journal with no such table.
pub fn consumed_creates_in(
    conn: &Connection,
    wallet: &[u8; 32],
    st_hashes: &[[u8; 32]],
) -> Result<BTreeSet<[u8; 32]>> {
    let table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master \
         WHERE type = 'table' AND name = 'shielded_create_consumed')",
        [],
        |r| r.get(0),
    )?;
    let mut marked = BTreeSet::new();
    if !table {
        return Ok(marked);
    }
    let mut stmt = conn.prepare(
        "SELECT EXISTS (SELECT 1 FROM shielded_create_consumed \
         WHERE wallet = ?1 AND st_hash = ?2)",
    )?;
    for st_hash in st_hashes {
        if stmt.query_row(params![&wallet[..], &st_hash[..]], |r| r.get::<_, bool>(0))? {
            marked.insert(*st_hash);
        }
    }
    Ok(marked)
}

/// [`DispatchJournal::record_shielded_artifact`]'s insert. Only a key
/// conflict is skipped: a row any CHECK refuses is an error.
const INSERT_ARTIFACT: &str = "
INSERT INTO shielded_artifact
  (wallet, activity, origin, st_hash, kind, anchor, identity_id, status, at, source_account)
  VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
  ON CONFLICT (wallet, activity) DO NOTHING";

/// How a top-up's lock was settled ([`DispatchJournal::settle_top_up`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopUpSettled {
    /// Platform's proved apply.
    Applied,
    /// The user said its credits arrived.
    Resolved,
}

/// The Mode B side tables, whose rows go with their artifact's `step_log`
/// rows ([`compact`]).
const SIDE_TABLES: [&str; 5] = [
    "funding_marker",
    "self_spend",
    "signed_lock",
    "funding_tombstone",
    "funding_release",
];

/// A registered artifact's state on disk (§6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    /// 0: registered, never possibly sent.
    Unsent,
    /// 1: possibly sent; only Resends from now on.
    Dispatching,
    /// 2: the row predates the journal; possibly sent.
    PreFence,
}

impl DiskState {
    pub fn from_db(v: i64) -> Result<Self> {
        match v {
            0 => Ok(Self::Unsent),
            1 => Ok(Self::Dispatching),
            2 => Ok(Self::PreFence),
            other => Err(AppDbError::Corrupt(format!("dispatch.state {other}"))),
        }
    }
}

/// One `dispatch` row.
/// A shielded spend's marker (schema 10, DEC-1057): its result is not
/// known and the library kept no record of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnrecordedSpend {
    /// The spend's activity row's id.
    pub activity: [u8; 32],
    /// The anchor it was built on.
    pub anchor: [u8; 32],
    /// Unix seconds of the marker's write.
    pub at: u64,
    /// Each nullifier it spent, by nullifier, `true` once seen spent.
    pub nullifiers: Vec<([u8; 32], bool)>,
}

/// A spend the fork's shielded store held notes for until it was
/// acknowledged (its `shielded_spend_dispositions` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkHold {
    pub wallet: [u8; 32],
    pub st_hash: [u8; 32],
    pub activity: [u8; 32],
    pub nullifiers: Vec<[u8; 32]>,
}

/// Where a shielded artifact (schema 11) came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactOrigin {
    /// Registered by the engine before the library sent it.
    Dispatched,
    /// A 0.1 `shielded_redrive` row.
    ImportedRedrive,
    /// A 0.1 marker: no transition was kept, so it has no `st_hash`.
    ImportedMarker,
}

impl ArtifactOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Dispatched => "dispatched",
            Self::ImportedRedrive => "imported_redrive",
            Self::ImportedMarker => "imported_marker",
        }
    }

    fn from_db(v: &str) -> Result<Self> {
        match v {
            "dispatched" => Ok(Self::Dispatched),
            "imported_redrive" => Ok(Self::ImportedRedrive),
            "imported_marker" => Ok(Self::ImportedMarker),
            other => Err(AppDbError::Corrupt(format!(
                "shielded_artifact.origin {other:?}"
            ))),
        }
    }
}

/// A shielded artifact's kind (schema 11), as the library's dispatch
/// payload names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    Transfer,
    Unshield,
    Withdraw,
    IdentityTopUp,
    IdentityCreate,
}

impl ArtifactKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Transfer => "transfer",
            Self::Unshield => "unshield",
            Self::Withdraw => "withdraw",
            Self::IdentityTopUp => "identity_top_up",
            Self::IdentityCreate => "identity_create",
        }
    }

    fn from_db(v: &str) -> Result<Self> {
        match v {
            "transfer" => Ok(Self::Transfer),
            "unshield" => Ok(Self::Unshield),
            "withdraw" => Ok(Self::Withdraw),
            "identity_top_up" => Ok(Self::IdentityTopUp),
            "identity_create" => Ok(Self::IdentityCreate),
            other => Err(AppDbError::Corrupt(format!(
                "shielded_artifact.kind {other:?}"
            ))),
        }
    }
}

/// The engine's reading of a shielded artifact (schema 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactStatus {
    /// Imported, not read against the session's wallets yet.
    Unclassified,
    Registered,
    /// Its result is not known; `unrecorded` for an imported marker.
    Unresolved {
        unrecorded: bool,
    },
    /// Its wallet was gone when it was read: never shown, never gating,
    /// reserving nothing, for good.
    Archived,
    Executed,
    NotExecuted,
}

impl ArtifactStatus {
    fn from_db(status: &str, reason: Option<&str>) -> Result<Self> {
        match (status, reason) {
            ("unclassified", None) => Ok(Self::Unclassified),
            ("registered", None) => Ok(Self::Registered),
            ("unresolved", None) => Ok(Self::Unresolved { unrecorded: false }),
            ("unresolved", Some("unrecorded")) => Ok(Self::Unresolved { unrecorded: true }),
            ("archived", None) => Ok(Self::Archived),
            ("executed", None) => Ok(Self::Executed),
            ("not_executed", None) => Ok(Self::NotExecuted),
            (status, reason) => Err(AppDbError::Corrupt(format!(
                "shielded_artifact.status {status:?} ({reason:?})"
            ))),
        }
    }

    /// Whether the artifact holds its wallet (and its notes) until it is
    /// settled: everything but an archived or settled one. An unclassified
    /// one holds (fail closed).
    pub fn holds(self) -> bool {
        matches!(
            self,
            Self::Unclassified | Self::Registered | Self::Unresolved { .. }
        )
    }
}

/// A new shielded artifact for [`DispatchJournal::record_shielded_artifact`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewShieldedArtifact {
    pub source_account: u32,
    pub activity: [u8; 32],
    pub origin: ArtifactOrigin,
    /// Required but for an imported marker.
    pub st_hash: Option<[u8; 32]>,
    /// Required for a dispatched one, as is `anchor`.
    pub kind: Option<ArtifactKind>,
    pub anchor: Option<[u8; 32]>,
    /// A top-up's identity, or the one a create makes.
    pub identity_id: Option<[u8; 32]>,
    /// The nullifiers of the wallet's own notes it spends.
    pub selected: Vec<[u8; 32]>,
    /// Every nullifier the transition publishes, in action order.
    pub published: Vec<[u8; 32]>,
}

/// One shielded artifact (schema 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShieldedArtifact {
    pub source_account: u32,
    pub activity: [u8; 32],
    pub origin: ArtifactOrigin,
    pub st_hash: Option<[u8; 32]>,
    pub kind: Option<ArtifactKind>,
    pub anchor: Option<[u8; 32]>,
    pub identity_id: Option<[u8; 32]>,
    pub status: ArtifactStatus,
    /// The library's disposition, as its `kind_str` and `reason_str`.
    pub disposition: Option<(String, Option<String>)>,
    /// The engine settled it for acknowledgement. The library may still list
    /// its outcome until that acknowledgement lands (a crash between the two
    /// repeats both).
    pub acked: bool,
    pub at: u64,
    /// The nullifiers of the notes it selected, by nullifier, `true` once
    /// seen spent.
    pub selected: Vec<([u8; 32], bool)>,
    /// The nullifiers it published, in action order.
    pub published: Vec<[u8; 32]>,
}

/// Journal evidence for a dispatched spend displayed in Shielded Activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShieldedHistoryRefusal {
    CheckHold,
    DrainedHold,
    Released,
}

/// What [`DispatchJournal::settle_shielded_artifact`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactSettled {
    /// No artifact of the wallet but archived ones has the transition.
    Absent,
    /// One is not classified yet: nothing was written.
    Unclassified,
    Settled,
}

/// What [`DispatchJournal::classify_shielded_imports`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportsClassified {
    pub unresolved: usize,
    pub archived: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchRow {
    pub wallet: [u8; 32],
    pub txid: [u8; 32],
    /// `None` for `PreFence`.
    pub origin_lease: Option<[u8; 16]>,
    pub process: Option<[u8; 16]>,
    pub state: DiskState,
    pub payload: Vec<u8>,
    pub registered_at: u64,
    pub dispatched_at: Option<u64>,
}

/// One standing step marker, as recovery reads it ([`standing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    pub at: u64,
    /// The artifact has a `Sent` row: it was seen sent (DEC-154).
    pub sent: bool,
}

/// An artifact's resolution, appended to `step_log` (DEC-154).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Definitely unsent: supersedes the artifact's earlier markers.
    NotSent,
    /// Seen sent: final.
    Sent,
    /// Possibly sent: final. Nothing in P2a writes it.
    MaybeSent,
}

impl Resolution {
    fn kind(self) -> i64 {
        match self {
            Self::NotSent => 1,
            Self::Sent => 2,
            Self::MaybeSent => 3,
        }
    }
}

/// One `step_log` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEvent {
    Marked(String),
    Resolved(Resolution),
}

/// One `step_log` row, in sequence order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepLogRow {
    /// The row's `seq`: what a `funding_marker` or `self_spend` row links.
    pub seq: u64,
    pub wallet: [u8; 32],
    pub artifact: [u8; 32],
    pub event: StepEvent,
    pub at: u64,
}

/// A funding step's key as stored (§2a.3): the funding type's stable code
/// (the engine owns the mapping), the identity index and the account, as
/// platform-wallet's tracked asset-lock rows carry them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StoredFundingKey {
    pub funding_type: u8,
    pub identity_index: u32,
    pub account: u32,
}

/// One `funding_marker` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingRow {
    /// The `seq` of the `step_log` marker row it was written with.
    pub seq: u64,
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    pub key: StoredFundingKey,
    pub at: u64,
    /// Written since schema 6 (§2a.7): every lock the step's calls signed
    /// was recorded durably before it could be sent.
    pub durable_record: bool,
}

/// One `self_spend` row: Repair's self-spend `txid` of a funding (§6.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfSpendRow {
    pub seq: u64,
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    pub txid: [u8; 32],
    /// The `seq` of the marker that stood when it was written.
    pub marker: u64,
    pub provenance: SelfSpendProvenance,
    pub at: u64,
}

/// What a self-spend was shown to conflict with when it was recorded
/// (schema 5, review P2b r3 R3-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfSpendProvenance {
    /// Written before schema 5: nothing shows what it conflicts with.
    Legacy,
    /// Each signed lock of the step it spends an input of, with that
    /// input. None only from the P2b r3 build, which admitted one on a
    /// complete recovery: it shows nothing (review P2b r4 R4-01).
    Conflicts(Vec<SelfSpendConflict>),
}

/// A signed lock (`lock`, its txid) a self-spend spends `input` of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SelfSpendConflict {
    pub lock: [u8; 32],
    pub input: StoredOutPoint,
}

/// A transaction input's outpoint, as `signed_lock` stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StoredOutPoint {
    pub txid: [u8; 32],
    pub vout: u32,
}

/// One `signed_lock` row: an asset lock `txid` a funding call signed, with
/// its inputs (§2a.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedLockRow {
    pub seq: u64,
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    pub txid: [u8; 32],
    pub inputs: Vec<StoredOutPoint>,
    /// The `seq` of the marker that stood when it was written.
    pub marker: u64,
    pub at: u64,
}

/// One `funding_tombstone` row: Repair resolved funding `step_id`, its
/// ChainLocked `self_spend` taking an input of every lock signed under
/// `marker` (schema 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TombstoneRow {
    pub seq: u64,
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    pub self_spend: [u8; 32],
    /// The `seq` of the marker it answers.
    pub marker: u64,
    pub at: u64,
}

/// One `funding_release` row: a funding call of `step_id` under `marker`
/// was about to release its first signature (schema 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseRow {
    pub seq: u64,
    pub wallet: [u8; 32],
    pub step_id: String,
    pub artifact: [u8; 32],
    /// The `seq` of the marker it answers.
    pub marker: u64,
    pub at: u64,
}

/// The Mode B rows recovery reads ([`standing_calls`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallRows {
    pub funding: Vec<FundingRow>,
    pub self_spends: Vec<SelfSpendRow>,
    pub signed_locks: Vec<SignedLockRow>,
    pub tombstones: Vec<TombstoneRow>,
    pub releases: Vec<ReleaseRow>,
}

/// The Mode B side rows [`compact_in_memory`] deletes with their
/// artifacts'.
#[derive(Debug)]
pub struct SideRows<'a> {
    pub funding: &'a mut Vec<FundingRow>,
    pub self_spends: &'a mut Vec<SelfSpendRow>,
    pub signed_locks: &'a mut Vec<SignedLockRow>,
    pub tombstones: &'a mut Vec<TombstoneRow>,
    pub releases: &'a mut Vec<ReleaseRow>,
}

/// The (wallet, artifact) pairs whose `step_log` rows may be deleted
/// (DEC-160): no standing marker and no `Sent` or `MaybeSent` row. The
/// journal evaluates the same predicate in SQL ([`COMPACTABLE`]); this is
/// its reading for in-memory journals and the tests that hold them equal.
pub fn compactable(log: &[StepLogRow]) -> HashSet<([u8; 32], [u8; 32])> {
    let keep: HashSet<_> = standing(log)
        .into_iter()
        .map(|s| (s.wallet, s.artifact))
        .chain(log.iter().filter_map(|r| {
            matches!(
                r.event,
                StepEvent::Resolved(Resolution::Sent | Resolution::MaybeSent)
            )
            .then_some((r.wallet, r.artifact))
        }))
        .collect();
    log.iter()
        .map(|r| (r.wallet, r.artifact))
        .filter(|k| !keep.contains(k))
        .collect()
}

/// The in-memory reading of [`compact`] (DEC-160): deletes the rows of
/// every artifact [`compactable`] selects (of `wallet`, or of all wallets),
/// its Mode B side rows with them, and returns the pairs it erased. For
/// in-memory journals and the tests that hold it equal to the SQL.
pub fn compact_in_memory(
    log: &mut Vec<StepLogRow>,
    side: SideRows<'_>,
    wallet: Option<&[u8; 32]>,
) -> BTreeSet<([u8; 32], [u8; 32])> {
    let gone: BTreeSet<_> = compactable(log)
        .into_iter()
        .filter(|(w, _)| wallet.is_none_or(|x| x == w))
        .collect();
    log.retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    side.funding
        .retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    side.self_spends
        .retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    side.signed_locks
        .retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    side.tombstones
        .retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    side.releases
        .retain(|r| !gone.contains(&(r.wallet, r.artifact)));
    gone
}

/// A step's marker, appended unless one of the same step already stands.
const APPEND_MARKER: &str = "
INSERT INTO step_log (wallet, artifact, kind, step_id, at)
SELECT ?1, ?2, 0, ?3, ?4 WHERE NOT EXISTS (
  SELECT 1 FROM step_log m WHERE m.wallet = ?1 AND m.artifact = ?2
    AND m.kind = 0 AND m.step_id = ?3
    AND (EXISTS (SELECT 1 FROM step_log f WHERE f.wallet = ?1
           AND f.artifact = ?2 AND f.kind IN (2, 3))
         OR m.seq > (SELECT coalesce(max(n.seq), 0) FROM step_log n
           WHERE n.wallet = ?1 AND n.artifact = ?2 AND n.kind = 1)))";

/// A resolution of kind ?3: a `NotSent` row unless it is already the
/// artifact's latest, a final row once.
const APPEND_RESOLUTION: &str = "
INSERT INTO step_log (wallet, artifact, kind, step_id, at)
SELECT ?1, ?2, ?3, NULL, ?4 WHERE CASE WHEN ?3 = 1
  THEN coalesce((SELECT kind FROM step_log WHERE wallet = ?1 AND artifact = ?2
                 ORDER BY seq DESC LIMIT 1), -1) <> 1
  ELSE NOT EXISTS (SELECT 1 FROM step_log
                   WHERE wallet = ?1 AND artifact = ?2 AND kind = ?3) END";

fn append_marker(
    c: &Connection,
    wallet: &[u8; 32],
    artifact: &[u8; 32],
    step_id: &str,
    now: u64,
) -> Result<()> {
    c.execute(
        APPEND_MARKER,
        params![&wallet[..], &artifact[..], step_id, now as i64],
    )?;
    Ok(())
}

fn append_resolution(
    c: &Connection,
    wallet: &[u8; 32],
    artifact: &[u8; 32],
    r: Resolution,
    now: u64,
) -> Result<()> {
    c.execute(
        APPEND_RESOLUTION,
        params![&wallet[..], &artifact[..], r.kind(), now as i64],
    )?;
    Ok(())
}

/// The `seq` of the latest marker of a step (?1 wallet, ?2 artifact, ?3
/// step), if it stands: a marker of the step stands exactly when its latest
/// one does.
const LATEST_STANDING: &str = "
SELECT m.seq FROM step_log m
WHERE m.seq = (SELECT max(seq) FROM step_log
               WHERE wallet = ?1 AND artifact = ?2 AND kind = 0 AND step_id = ?3)
  AND (EXISTS (SELECT 1 FROM step_log f WHERE f.wallet = ?1
         AND f.artifact = ?2 AND f.kind IN (2, 3))
       OR m.seq > (SELECT coalesce(max(n.seq), 0) FROM step_log n
         WHERE n.wallet = ?1 AND n.artifact = ?2 AND n.kind = 1))";

fn latest_standing(
    c: &Connection,
    wallet: &[u8; 32],
    artifact: &[u8; 32],
    step_id: &str,
) -> Result<Option<i64>> {
    Ok(c.query_row(
        LATEST_STANDING,
        params![&wallet[..], &artifact[..], step_id],
        |r| r.get(0),
    )
    .optional()?)
}

/// A funding step's key, with the standing marker of the step that has
/// none yet (the one the caller just appended, or one that stood already).
/// Its `seq` is the marker row's, so the two stand and go together. The
/// caller runs it right after the marker statement, in its transaction.
fn append_funding(
    c: &Connection,
    wallet: &[u8; 32],
    artifact: &[u8; 32],
    step_id: &str,
    key: &StoredFundingKey,
    now: u64,
) -> Result<()> {
    let Some(marker) = latest_standing(c, wallet, artifact, step_id)? else {
        return Ok(());
    };
    c.execute(
        "INSERT INTO funding_marker
           (seq, wallet, step_id, artifact, funding_type, identity_index, account, at, durable_record)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1
         WHERE NOT EXISTS (SELECT 1 FROM funding_marker WHERE seq = ?1)",
        params![
            marker,
            &wallet[..],
            step_id,
            &artifact[..],
            key.funding_type,
            key.identity_index,
            key.account,
            now as i64
        ],
    )?;
    Ok(())
}

/// DEC-160's predicate over `step_log l`, in SQL: [`compactable`].
const COMPACTABLE: &str = "
  NOT EXISTS (SELECT 1 FROM step_log f
              WHERE f.wallet = l.wallet AND f.artifact = l.artifact AND f.kind IN (2, 3))
  AND NOT EXISTS (SELECT 1 FROM step_log m
                  WHERE m.wallet = l.wallet AND m.artifact = l.artifact AND m.kind = 0
                    AND NOT EXISTS (SELECT 1 FROM step_log n
                                    WHERE n.wallet = m.wallet AND n.artifact = m.artifact
                                      AND n.kind = 1 AND n.seq > m.seq))";

/// Deletes the rows of every compactable artifact (of `wallet`, or of all
/// wallets) in one statement, so the predicate and the delete see the same
/// rows, and then those artifacts' Mode B side rows ([`SIDE_TABLES`]);
/// returns the artifacts it erased. [`compact_in_memory`] is its reading.
fn compact(conn: &Connection, wallet: Option<&[u8; 32]>) -> Result<Vec<([u8; 32], [u8; 32])>> {
    let sql = format!(
        "DELETE FROM step_log WHERE seq IN (
           SELECT l.seq FROM step_log l WHERE (?1 IS NULL OR l.wallet = ?1) AND {COMPACTABLE})
         RETURNING wallet, artifact"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![wallet.map(|w| &w[..])], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut out = BTreeSet::new();
    for r in rows {
        let (w, a) = r?;
        out.insert((fixed(w, "step_log.wallet")?, fixed(a, "step_log.artifact")?));
    }
    drop(stmt);
    // The artifact's Mode B rows go exactly with its `step_log` rows, in
    // the caller's transaction.
    for (w, a) in &out {
        for table in SIDE_TABLES {
            conn.execute(
                &format!("DELETE FROM {table} WHERE wallet = ?1 AND artifact = ?2"),
                params![&w[..], &a[..]],
            )?;
        }
    }
    Ok(out.into_iter().collect())
}

/// Per row of `log`: whether it is a marker that stands (DEC-154). A
/// marker stands unless a later `NotSent` row of its artifact supersedes
/// it; any `Sent` or `MaybeSent` row of the artifact is final, so all its
/// markers stand whatever follows.
fn marker_stands(log: &[StepLogRow]) -> Vec<bool> {
    use std::collections::HashMap;
    type Key = ([u8; 32], [u8; 32]);
    let mut last_not_sent: HashMap<Key, usize> = HashMap::new();
    let mut final_: HashSet<Key> = HashSet::new();
    for (n, r) in log.iter().enumerate() {
        let key = (r.wallet, r.artifact);
        match r.event {
            StepEvent::Resolved(Resolution::NotSent) => {
                last_not_sent.insert(key, n);
            }
            StepEvent::Resolved(Resolution::Sent | Resolution::MaybeSent) => {
                final_.insert(key);
            }
            StepEvent::Marked(_) => {}
        }
    }
    log.iter()
        .enumerate()
        .map(|(n, r)| {
            let key = (r.wallet, r.artifact);
            matches!(r.event, StepEvent::Marked(_))
                && (final_.contains(&key) || last_not_sent.get(&key).is_none_or(|&m| n > m))
        })
        .collect()
}

/// Recovery's reading of `step_log` (DEC-154): the markers that stand, one
/// per (wallet, step, artifact), earliest first ([`marker_stands`]).
pub fn standing(log: &[StepLogRow]) -> Vec<StepRow> {
    let sent: HashSet<([u8; 32], [u8; 32])> = log
        .iter()
        .filter(|r| r.event == StepEvent::Resolved(Resolution::Sent))
        .map(|r| (r.wallet, r.artifact))
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (r, stands) in log.iter().zip(marker_stands(log)) {
        let StepEvent::Marked(step) = &r.event else {
            continue;
        };
        let key = (r.wallet, r.artifact);
        if stands && seen.insert((key, step.clone())) {
            out.push(StepRow {
                wallet: r.wallet,
                step_id: step.clone(),
                artifact: r.artifact,
                at: r.at,
                sent: sent.contains(&key),
            });
        }
    }
    out
}

/// Recovery's reading of the Mode B rows (§2a.3): a `funding_marker` row
/// stands exactly while the marker row it was written with stands, and a
/// `self_spend`, `signed_lock`, `funding_tombstone` or `funding_release`
/// row while the marker it answers does. A row whose marker is gone, or
/// names another step, does not stand. Of a step funded again after a lock
/// that was never sent, the signed locks are the last marker's: its `Sent`
/// row makes the earlier marker stand, not the lock.
pub fn standing_calls(
    log: &[StepLogRow],
    funding: &[FundingRow],
    self_spends: &[SelfSpendRow],
    signed_locks: &[SignedLockRow],
    tombstones: &[TombstoneRow],
    releases: &[ReleaseRow],
) -> CallRows {
    use std::collections::HashMap;
    let stands: HashMap<u64, (&[u8; 32], &[u8; 32], &str)> = log
        .iter()
        .zip(marker_stands(log))
        .filter_map(|(r, stands)| match &r.event {
            StepEvent::Marked(step) if stands => {
                Some((r.seq, (&r.wallet, &r.artifact, step.as_str())))
            }
            _ => None,
        })
        .collect();
    let mut last: HashMap<(&[u8; 32], &[u8; 32], &str), u64> = HashMap::new();
    for (seq, step) in &stands {
        let latest = last.entry(*step).or_default();
        *latest = (*latest).max(*seq);
    }
    let of = |seq: u64, wallet: &[u8; 32], artifact: &[u8; 32], step: &str| {
        stands.get(&seq) == Some(&(wallet, artifact, step))
    };
    CallRows {
        funding: funding
            .iter()
            .filter(|f| of(f.seq, &f.wallet, &f.artifact, &f.step_id))
            .cloned()
            .collect(),
        self_spends: self_spends
            .iter()
            .filter(|s| of(s.marker, &s.wallet, &s.artifact, &s.step_id))
            .cloned()
            .collect(),
        signed_locks: signed_locks
            .iter()
            .filter(|s| of(s.marker, &s.wallet, &s.artifact, &s.step_id))
            .filter(|s| last.get(&(&s.wallet, &s.artifact, s.step_id.as_str())) == Some(&s.marker))
            .cloned()
            .collect(),
        tombstones: tombstones
            .iter()
            .filter(|t| of(t.marker, &t.wallet, &t.artifact, &t.step_id))
            .cloned()
            .collect(),
        releases: releases
            .iter()
            .filter(|r| of(r.marker, &r.wallet, &r.artifact, &r.step_id))
            .cloned()
            .collect(),
    }
}

/// Whether the journal still holds an asset lock a Mode B call could send.
pub fn unresolved_signed_locks_in(conn: &Connection) -> Result<bool> {
    let has_table = |table: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get(0),
        )
    };
    if !has_table("signed_lock")? {
        return Ok(false);
    }
    let signed_locks = signed_lock_rows(conn)?;
    if signed_locks.is_empty() {
        return Ok(false);
    }
    let log = step_log(conn)?;
    let tombstones = if has_table("funding_tombstone")? {
        tombstone_rows(conn)?
    } else {
        Vec::new()
    };
    let calls = standing_calls(&log, &[], &[], &signed_locks, &tombstones, &[]);
    let sent: HashSet<_> = standing(&log)
        .into_iter()
        .filter(|step| step.sent)
        .map(|step| (step.wallet, step.artifact))
        .collect();
    let resolved: HashSet<_> = calls.tombstones.iter().map(|row| row.marker).collect();
    Ok(calls
        .signed_locks
        .iter()
        .any(|row| !sent.contains(&(row.wallet, row.artifact)) && !resolved.contains(&row.marker)))
}

/// What `register` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registered {
    /// The row was written now, or already existed with the same origin.
    Ok,
    /// A row for this txid exists with another origin (§5.5).
    OtherOrigin,
}

/// The result of opening the journal.
pub enum JournalOpen {
    Ready(DispatchJournal),
    /// The file's schema is newer than this build: the fence is disabled
    /// rather than failing a CHECK on an unknown state (§6.2).
    NewerSchema(u32),
}

/// The pragmas in effect, read back after opening (§12 "Journal").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalPragmas {
    pub journal_mode: String,
    /// 2 = FULL.
    pub synchronous: i64,
    pub secure_delete: i64,
    /// 1 on Apple platforms; not set elsewhere.
    pub fullfsync: i64,
}

pub struct DispatchJournal {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for DispatchJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DispatchJournal")
    }
}

impl DispatchJournal {
    /// Opens (creating if needed) the journal at `path`. The caller creates
    /// the file owner-only first.
    pub fn open(path: &Path, now: u64) -> Result<JournalOpen> {
        Self::init(Connection::open(path)?, now, DISPATCH_SCHEMA)
    }

    /// A private in-memory journal (tests).
    pub fn open_in_memory(now: u64) -> Result<JournalOpen> {
        Self::init(Connection::open_in_memory()?, now, DISPATCH_SCHEMA)
    }

    /// Opens `path` as a build whose schema is `schema` would (tests).
    #[cfg(test)]
    fn open_as_schema(path: &Path, now: u64, schema: u32) -> Result<JournalOpen> {
        Self::init(Connection::open(path)?, now, schema)
    }

    fn init(mut conn: Connection, now: u64, schema_read: u32) -> Result<JournalOpen> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        if cfg!(target_vendor = "apple") {
            // macOS fsync does not flush the disk cache.
            conn.pragma_update(None, "fullfsync", "ON")?;
            conn.pragma_update(None, "checkpoint_fullfsync", "ON")?;
        }
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        // IMMEDIATE: the migration and the sweep see rows no other writer
        // can change meanwhile (review Opus O-8c).
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_meta: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
            [],
            |r| r.get(0),
        )?;
        if has_meta {
            let schema: Option<i64> = tx
                .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
                .optional()?;
            match schema {
                // Version 12's tables are `IF NOT EXISTS`; one added to
                // them since its first build reaches a journal made then.
                Some(12 | 13) if schema_read == 13 => {
                    tx.execute_batch(drain::SHIELDED_DRAIN)?;
                    tx.execute_batch(SHIELDED_CREATE_CONSUMED)?;
                }
                Some(v) if v == i64::from(schema_read) => {}
                Some(v @ 1..=11) if v < i64::from(schema_read) => {
                    if v <= 10 {
                        migrate_to_11(&tx, v)?;
                    }
                    tx.execute_batch(drain::SHIELDED_DRAIN)?;
                    tx.execute_batch(SHIELDED_CREATE_CONSUMED)?;
                    tx.execute_batch(drain::MIGRATE_V11)?;
                }
                Some(v) if v > i64::from(schema_read) => {
                    return Ok(JournalOpen::NewerSchema(
                        u32::try_from(v).unwrap_or(u32::MAX),
                    ));
                }
                other => {
                    return Err(AppDbError::Corrupt(format!(
                        "dispatch meta.schema {other:?}"
                    )));
                }
            }
            if schema_read == 13 && schema.is_some_and(|v| v < 13) {
                if !tx.column_exists(None, "shielded_artifact", "source_account")? {
                    tx.execute_batch(ADD_SOURCE_ACCOUNT)?;
                }
                tx.execute("UPDATE meta SET v = 13 WHERE k = 'schema'", [])?;
            }
        } else {
            tx.execute_batch(SCHEMA_BASE)?;
            tx.execute_batch(STEP_LOG)?;
            tx.execute_batch(MODE_B)?;
            tx.execute_batch(SIGNED_LOCK)?;
            tx.execute_batch(SELF_SPEND_PROVENANCE)?;
            tx.execute_batch(DURABLE_RECORD)?;
            tx.execute_batch(TOMBSTONE)?;
            tx.execute_batch(RELEASE)?;
            tx.execute_batch(TOP_UP_SETTLED)?;
            tx.execute_batch(SHIELDED_REDRIVE)?;
            tx.execute_batch(SHIELDED_UNRECORDED)?;
            tx.execute_batch(SHIELDED_ARTIFACT)?;
            tx.execute_batch(ADD_SOURCE_ACCOUNT)?;
            tx.execute_batch(drain::SHIELDED_DRAIN)?;
            tx.execute_batch(SHIELDED_CREATE_CONSUMED)?;
            tx.execute(
                "INSERT INTO meta (k, v) VALUES ('schema', ?1), ('created_at', ?2)",
                params![i64::from(DISPATCH_SCHEMA), now as i64],
            )?;
        }
        sweep(&tx)?;
        tx.commit()?;
        Ok(JournalOpen::Ready(Self {
            conn: Mutex::new(conn),
        }))
    }
}

/// Schema `v` (1 to 10) → 11, in the open's transaction.
fn migrate_to_11(tx: &rusqlite::Transaction<'_>, v: i64) -> Result<()> {
    if v == 1 {
        tx.execute_batch(STEP_LOG)?;
        tx.execute_batch(MIGRATE_V1)?;
    }
    if v <= 2 {
        tx.execute_batch(MODE_B)?;
        tx.execute_batch(MIGRATE_V2)?;
    }
    if v <= 3 {
        tx.execute_batch(SIGNED_LOCK)?;
        tx.execute_batch(MIGRATE_V3)?;
    }
    if v <= 4 {
        tx.execute_batch(SELF_SPEND_PROVENANCE)?;
        tx.execute_batch(MIGRATE_V4)?;
    }
    if v <= 5 {
        tx.execute_batch(DURABLE_RECORD)?;
        tx.execute_batch(TOMBSTONE)?;
        tx.execute_batch(MIGRATE_V5)?;
    }
    if v <= 6 {
        tx.execute_batch(RELEASE)?;
        tx.execute_batch(MIGRATE_V6)?;
    }
    if v <= 7 {
        tx.execute_batch(TOP_UP_SETTLED)?;
        tx.execute_batch(MIGRATE_V7)?;
    }
    if v <= 8 {
        tx.execute_batch(SHIELDED_REDRIVE)?;
        tx.execute_batch(MIGRATE_V8)?;
    }
    if v <= 9 {
        tx.execute_batch(SHIELDED_UNRECORDED)?;
        tx.execute_batch(MIGRATE_V9)?;
    }
    tx.execute_batch(SHIELDED_ARTIFACT)?;
    tx.execute_batch(MIGRATE_V10)?;
    Ok(())
}

impl DispatchJournal {
    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn pragmas(&self) -> Result<JournalPragmas> {
        let conn = self.conn();
        let get = |name: &str| conn.pragma_query_value(None, name, |r| r.get::<_, i64>(0));
        Ok(JournalPragmas {
            journal_mode: conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?,
            synchronous: get("synchronous")?,
            secure_delete: get("secure_delete")?,
            fullfsync: get("fullfsync")?,
        })
    }

    /// `register` (§6.2): inserts an `Unsent` row, or finds the one already
    /// there. Same origin: a no-op. Another origin: [`Registered::OtherOrigin`].
    pub fn register(
        &self,
        wallet: &[u8; 32],
        txid: &[u8; 32],
        origin: &[u8; 16],
        process: &[u8; 16],
        payload: &[u8],
        now: u64,
    ) -> Result<Registered> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO dispatch (wallet, txid, origin_lease, process, state, payload, registered_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6) ON CONFLICT DO NOTHING",
            params![&wallet[..], &txid[..], &origin[..], &process[..], payload, now as i64],
        )?;
        let stored: Option<Vec<u8>> = conn.query_row(
            "SELECT origin_lease FROM dispatch WHERE wallet = ?1 AND txid = ?2",
            params![&wallet[..], &txid[..]],
            |r| r.get(0),
        )?;
        Ok(if stored.as_deref() == Some(&origin[..]) {
            Registered::Ok
        } else {
            Registered::OtherOrigin
        })
    }

    /// The `Dispatching` write: `Unsent` → `Dispatching`. `Ok(true)` when the
    /// row is (now or already) at 1 or 2; `Ok(false)` when there is no row.
    pub fn mark_dispatching(&self, wallet: &[u8; 32], txid: &[u8; 32], now: u64) -> Result<bool> {
        let conn = self.conn();
        conn.execute(
            "UPDATE dispatch SET state = 1, dispatched_at = ?3
             WHERE wallet = ?1 AND txid = ?2 AND state = 0",
            params![&wallet[..], &txid[..], now as i64],
        )?;
        let state: Option<i64> = conn
            .query_row(
                "SELECT state FROM dispatch WHERE wallet = ?1 AND txid = ?2",
                params![&wallet[..], &txid[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(matches!(state, Some(1 | 2)))
    }

    /// A resumable step's write-ahead marker (§7.6), appended unless one of
    /// the same step already stands (after a `NotSent` row, a later First
    /// of the same bytes appends it again). Idempotent.
    pub fn insert_step(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        now: u64,
    ) -> Result<()> {
        append_marker(&self.conn(), wallet, artifact, step_id, now)
    }

    /// A funding step's write-ahead marker with its funding key (§2a.3), in
    /// one transaction: the `step_log` marker, appended unless one of the
    /// step stands, and its `funding_marker` row, unless the standing
    /// marker has one already (the first key recorded under a marker
    /// stays). Idempotent. Returns the standing marker's `seq`, which a
    /// release of a call under it names ([`Self::insert_release`]).
    pub fn insert_funding_step(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        key: &StoredFundingKey,
        now: u64,
    ) -> Result<u64> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        append_marker(&tx, wallet, artifact, step_id, now)?;
        append_funding(&tx, wallet, artifact, step_id, key, now)?;
        // The marker just appended, or one that stood: it stands.
        let marker = latest_standing(&tx, wallet, artifact, step_id)?
            .ok_or_else(|| AppDbError::Corrupt(format!("{step_id}: no marker stands")))?;
        tx.commit()?;
        Ok(marker as u64)
    }

    /// Repair's self-spend `txid` of the funding marked by `step_id`
    /// (§6.5, §2a.5), recorded against the step's standing marker before
    /// the spend is broadcast, with the signed locks it was checked to
    /// spend an input of (`conflicts`, its provenance). The engine writes
    /// no `NotSent` row for it: the step derives `NotSent` from this row
    /// once the wallet sees the spend ChainLocked, if its provenance shows
    /// the conflict.
    /// `Ok(false)`: no marker of the step stands, so nothing is recorded.
    /// Idempotent.
    pub fn insert_self_spend(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        txid: &[u8; 32],
        conflicts: &[SelfSpendConflict],
        now: u64,
    ) -> Result<bool> {
        // One that shows no conflict could never resolve its step (review
        // P2b r4 R4-01); the engine writes none (review Opus O-8a).
        if conflicts.is_empty() {
            return Err(AppDbError::Corrupt("self_spend: no conflicts".into()));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(marker) = latest_standing(&tx, wallet, artifact, step_id)? else {
            return Ok(false);
        };
        tx.execute(
            "INSERT INTO self_spend (wallet, step_id, artifact, txid, marker, at,
                                     provenance, conflicts)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, 1, ?7
             WHERE NOT EXISTS (SELECT 1 FROM self_spend WHERE marker = ?5 AND txid = ?4)",
            params![
                &wallet[..],
                step_id,
                &artifact[..],
                &txid[..],
                marker,
                now as i64,
                encode_conflicts(conflicts),
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// An asset lock `txid` (with its `inputs`) that a call of funding
    /// `step_id` signed (§2a.6), recorded against the step's standing
    /// marker while the call runs, before the library broadcasts the lock.
    /// `Ok(false)`: no marker of the step stands, so nothing is recorded.
    /// Idempotent per marker and txid.
    pub fn insert_signed_lock(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        txid: &[u8; 32],
        inputs: &[StoredOutPoint],
        now: u64,
    ) -> Result<bool> {
        if inputs.is_empty() {
            return Err(AppDbError::Corrupt("signed_lock: no inputs".into()));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(marker) = latest_standing(&tx, wallet, artifact, step_id)? else {
            return Ok(false);
        };
        tx.execute(
            "INSERT INTO signed_lock (wallet, step_id, artifact, txid, inputs, marker, at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE NOT EXISTS (SELECT 1 FROM signed_lock WHERE marker = ?6 AND txid = ?4)",
            params![
                &wallet[..],
                step_id,
                &artifact[..],
                &txid[..],
                encode_outpoints(inputs),
                marker,
                now as i64
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Funding `step_id` was resolved by Repair (schema 6): its ChainLocked
    /// self-spend `self_spend` takes an input of every lock signed under
    /// the step's standing marker, which the row answers. `Ok(false)`: no
    /// marker of the step stands, so nothing is recorded. Idempotent per
    /// marker.
    pub fn insert_tombstone(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        self_spend: &[u8; 32],
        now: u64,
    ) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(marker) = latest_standing(&tx, wallet, artifact, step_id)? else {
            return Ok(false);
        };
        tx.execute(
            "INSERT INTO funding_tombstone (wallet, step_id, artifact, self_spend, marker, at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE NOT EXISTS (SELECT 1 FROM funding_tombstone WHERE marker = ?5)",
            params![
                &wallet[..],
                step_id,
                &artifact[..],
                &self_spend[..],
                marker,
                now as i64
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// A funding call of `step_id` under the marker `marker` (its `seq`,
    /// as [`Self::insert_funding_step`] returned it) is about to release its
    /// first signature (schema 7, review R6-01): recorded against that
    /// marker before the vault signs, in one transaction, only while it is
    /// the step's standing marker. A write that lands after the marker was
    /// superseded and the step marked again never answers the new marker
    /// (DP1-02 f1): that call released nothing. Returns the row's `at`,
    /// the first write's under the marker (idempotent per marker); `None`:
    /// `marker` does not stand, so nothing is recorded (the call must not
    /// sign).
    pub fn insert_release(
        &self,
        wallet: &[u8; 32],
        step_id: &str,
        artifact: &[u8; 32],
        marker: u64,
        now: u64,
    ) -> Result<Option<u64>> {
        // A `seq` past i64 names no row.
        let Ok(marker) = i64::try_from(marker) else {
            return Ok(None);
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if latest_standing(&tx, wallet, artifact, step_id)? != Some(marker) {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO funding_release (wallet, step_id, artifact, marker, at)
             SELECT ?1, ?2, ?3, ?4, ?5
             WHERE NOT EXISTS (SELECT 1 FROM funding_release WHERE marker = ?4)",
            params![&wallet[..], step_id, &artifact[..], marker, now as i64],
        )?;
        let at: i64 = tx.query_row(
            "SELECT at FROM funding_release WHERE marker = ?1",
            [marker],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(Some(at as u64))
    }

    /// Records the top-up lock `txid` of `wallet` settled (schema 8,
    /// DP1-06): the first record stands, a later one adds nothing.
    pub fn settle_top_up(
        &self,
        wallet: &[u8; 32],
        txid: &[u8; 32],
        how: TopUpSettled,
        now: u64,
    ) -> Result<()> {
        let how = match how {
            TopUpSettled::Applied => 0,
            TopUpSettled::Resolved => 1,
        };
        self.conn().execute(
            "INSERT OR IGNORE INTO top_up_settled (wallet, txid, how, at) VALUES (?1, ?2, ?3, ?4)",
            params![&wallet[..], &txid[..], how, now as i64],
        )?;
        Ok(())
    }

    /// The top-up locks of `wallet` recorded settled, with how.
    pub fn top_ups_settled(&self, wallet: &[u8; 32]) -> Result<Vec<([u8; 32], TopUpSettled)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT txid, how FROM top_up_settled WHERE wallet = ?1")?;
        let rows = stmt
            .query_map(params![&wallet[..]], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
            })?
            .map(|row| {
                let (txid, how) = row?;
                let how = match how {
                    0 => TopUpSettled::Applied,
                    1 => TopUpSettled::Resolved,
                    h => return Err(AppDbError::Corrupt(format!("top_up_settled.how {h}"))),
                };
                Ok((fixed(txid, "top_up_settled.txid")?, how))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Records that the library holds the shielded spend `activity` of
    /// `wallet` to re-send as the transition whose hash is `transition`
    /// (schema 9). The first record stands; `true` when this one was new.
    pub fn record_shielded_redrive(
        &self,
        wallet: &[u8; 32],
        activity: &[u8; 32],
        transition: &[u8; 32],
        now: u64,
    ) -> Result<bool> {
        let added = self.conn().execute(
            "INSERT OR IGNORE INTO shielded_redrive (wallet, activity, transition, at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![&wallet[..], &activity[..], &transition[..], now as i64],
        )?;
        Ok(added == 1)
    }

    /// The shielded spends of `wallet` on record (schema 9), as
    /// `(activity, transition)`, by activity.
    pub fn shielded_redrives(&self, wallet: &[u8; 32]) -> Result<Vec<([u8; 32], [u8; 32])>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT activity, transition FROM shielded_redrive WHERE wallet = ?1 ORDER BY activity",
        )?;
        let rows = stmt
            .query_map(params![&wallet[..]], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
            .map(|row| {
                let (activity, transition) = row?;
                Ok((
                    fixed(activity, "shielded_redrive.activity")?,
                    fixed(transition, "shielded_redrive.transition")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Marks the shielded spend `activity` of `wallet`, whose result is
    /// not known and which the library kept no record of, built on
    /// `anchor` and spending `nullifiers` (schema 10, DEC-1057), in one
    /// transaction. The first marker stands; `true` when this one was new.
    /// A marker spends at least one nullifier.
    pub fn record_unrecorded_spend(
        &self,
        wallet: &[u8; 32],
        activity: &[u8; 32],
        anchor: &[u8; 32],
        nullifiers: &[[u8; 32]],
        now: u64,
    ) -> Result<bool> {
        if nullifiers.is_empty() {
            return Err(AppDbError::Corrupt(
                "a shielded spend marker spends no nullifier".into(),
            ));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = tx.execute(
            "INSERT OR IGNORE INTO shielded_unrecorded (wallet, activity, anchor, at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![&wallet[..], &activity[..], &anchor[..], now as i64],
        )? == 1;
        if added {
            for nullifier in nullifiers {
                tx.execute(
                    "INSERT OR IGNORE INTO shielded_unrecorded_nullifier \
                     (wallet, activity, nullifier) VALUES (?1, ?2, ?3)",
                    params![&wallet[..], &activity[..], &nullifier[..]],
                )?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// Marks each fork hold once (DEC-1057), in one transaction; the number
    /// marked now. A hold seen before is skipped, even if its marker was
    /// cleared. Nullifiers already seen spent on an artifact's note are
    /// marked spent; a hold whose nullifiers are all spent marks nothing. A
    /// standing marker of the same activity gains the hold's nullifiers.
    /// The fork kept no anchor, so a new marker's anchor is zero.
    pub fn import_fork_holds(&self, holds: &[ForkHold], now: u64) -> Result<usize> {
        if holds.iter().any(|h| h.nullifiers.is_empty()) {
            return Err(AppDbError::Corrupt(
                "a fork-held shielded spend holds no nullifier".into(),
            ));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut imported = 0;
        for hold in holds {
            let seen = tx.execute(
                "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![fork_hold_key(&hold.wallet, &hold.st_hash), now as i64],
            )? == 0;
            if seen {
                continue;
            }
            let mut notes = Vec::with_capacity(hold.nullifiers.len());
            for nullifier in &hold.nullifiers {
                let spent: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM shielded_artifact_note \
                     WHERE wallet = ?1 AND nullifier = ?2 AND spent = 1)",
                    params![&hold.wallet[..], &nullifier[..]],
                    |r| r.get(0),
                )?;
                notes.push((nullifier, spent));
            }
            if notes.iter().all(|(_, spent)| *spent) {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO shielded_unrecorded (wallet, activity, anchor, at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    &hold.wallet[..],
                    &hold.activity[..],
                    &[0u8; 32][..],
                    now as i64
                ],
            )?;
            for (nullifier, spent) in notes {
                tx.execute(
                    "INSERT OR IGNORE INTO shielded_unrecorded_nullifier \
                     (wallet, activity, nullifier, spent) VALUES (?1, ?2, ?3, ?4)",
                    params![&hold.wallet[..], &hold.activity[..], &nullifier[..], spent],
                )?;
            }
            imported += 1;
        }
        tx.commit()?;
        Ok(imported)
    }

    /// The marked shielded spends of `wallet` (schema 10), by activity.
    pub fn unrecorded_spends(&self, wallet: &[u8; 32]) -> Result<Vec<UnrecordedSpend>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT activity, anchor, at FROM shielded_unrecorded WHERE wallet = ?1 \
             ORDER BY activity",
        )?;
        let markers = stmt
            .query_map(params![&wallet[..]], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut nullifiers = conn.prepare(
            "SELECT nullifier, spent FROM shielded_unrecorded_nullifier \
             WHERE wallet = ?1 AND activity = ?2 ORDER BY nullifier",
        )?;
        markers
            .into_iter()
            .map(|(activity, anchor, at)| {
                let rows = nullifiers
                    .query_map(params![&wallet[..], &activity], |r| {
                        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)? != 0))
                    })?
                    .map(|row| {
                        let (nullifier, spent) = row?;
                        Ok((
                            fixed(nullifier, "shielded_unrecorded_nullifier.nullifier")?,
                            spent,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(UnrecordedSpend {
                    activity: fixed(activity, "shielded_unrecorded.activity")?,
                    anchor: fixed(anchor, "shielded_unrecorded.anchor")?,
                    at: at as u64,
                    nullifiers: rows,
                })
            })
            .collect()
    }

    /// Flags `nullifiers` of `wallet` spent in its markers (schema 10),
    /// from a proved scan or a proved result, then deletes each marker all
    /// of whose nullifiers are; returns their activity ids. A partial set
    /// keeps the marker, its flags recorded.
    pub fn note_spent_nullifiers(
        &self,
        wallet: &[u8; 32],
        nullifiers: &[[u8; 32]],
    ) -> Result<Vec<[u8; 32]>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (mut flagged, mut mirrored) = (0, 0);
        for nullifier in nullifiers {
            flagged += tx.execute(
                "UPDATE shielded_unrecorded_nullifier SET spent = 1 \
                 WHERE wallet = ?1 AND nullifier = ?2 AND spent = 0",
                params![&wallet[..], &nullifier[..]],
            )?;
            // The artifacts' notes keep the flag (schema 11), which outlives
            // the marker's delete below; nothing else of them changes.
            mirrored += tx.execute(
                "UPDATE shielded_artifact_note SET spent = 1 \
                 WHERE wallet = ?1 AND nullifier = ?2 AND spent = 0",
                params![&wallet[..], &nullifier[..]],
            )?;
            // A drained fork hold lifts on the same flag (schema 12).
            mirrored += tx.execute(
                "UPDATE shielded_drained_hold SET spent = 1 \
                 WHERE wallet = ?1 AND nullifier = ?2 AND spent = 0",
                params![&wallet[..], &nullifier[..]],
            )?;
        }
        if flagged == 0 {
            if mirrored > 0 {
                tx.commit()?;
            }
            return Ok(Vec::new());
        }
        let cleared = {
            let mut stmt = tx.prepare(
                "SELECT activity FROM shielded_unrecorded u WHERE wallet = ?1 AND NOT EXISTS ( \
                 SELECT 1 FROM shielded_unrecorded_nullifier n \
                 WHERE n.wallet = u.wallet AND n.activity = u.activity AND n.spent = 0)",
            )?;
            stmt.query_map(params![&wallet[..]], |r| r.get::<_, Vec<u8>>(0))?
                .map(|row| fixed(row?, "shielded_unrecorded.activity"))
                .collect::<Result<Vec<_>>>()?
        };
        for activity in &cleared {
            for table in ["shielded_unrecorded", "shielded_unrecorded_nullifier"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE wallet = ?1 AND activity = ?2"),
                    params![&wallet[..], &activity[..]],
                )?;
            }
        }
        tx.commit()?;
        Ok(cleared)
    }

    /// Records the shielded artifact `artifact` of `wallet` (schema 11), with
    /// its nullifiers, in one transaction: `registered` when dispatched,
    /// `unclassified` when imported. Only an imported marker may lack an
    /// `st_hash`, and a dispatched one needs its kind and anchor; any other
    /// is refused before anything is written. The first record stands:
    /// `true` when this one was new, `false` when the same one stands, and
    /// an error when one with another origin, hash, kind, anchor, identity,
    /// set of selected notes or sequence of published nullifiers does (the
    /// notes' `spent` flags and the status are not compared). Only a top-up
    /// names an identity, and a dispatched top-up must.
    pub fn record_shielded_artifact(
        &self,
        wallet: &[u8; 32],
        artifact: &NewShieldedArtifact,
        now: u64,
    ) -> Result<bool> {
        if artifact.st_hash.is_none() && artifact.origin != ArtifactOrigin::ImportedMarker {
            return Err(AppDbError::Corrupt(format!(
                "a {} shielded artifact has no st_hash",
                artifact.origin.as_str()
            )));
        }
        if artifact.origin == ArtifactOrigin::Dispatched
            && (artifact.kind.is_none() || artifact.anchor.is_none())
        {
            return Err(AppDbError::Corrupt(
                "a dispatched shielded artifact has no kind or no anchor".into(),
            ));
        }
        let names = matches!(
            artifact.kind,
            Some(ArtifactKind::IdentityTopUp | ArtifactKind::IdentityCreate)
        );
        if (artifact.identity_id.is_some() && !names)
            || (names
                && artifact.origin == ArtifactOrigin::Dispatched
                && artifact.identity_id.is_none())
        {
            return Err(AppDbError::Corrupt(
                "only a top-up or a create names an identity, and a dispatched one must".into(),
            ));
        }
        let status = match artifact.origin {
            ArtifactOrigin::Dispatched => "registered",
            ArtifactOrigin::ImportedRedrive | ArtifactOrigin::ImportedMarker => "unclassified",
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = tx.execute(
            INSERT_ARTIFACT,
            params![
                &wallet[..],
                &artifact.activity[..],
                artifact.origin.as_str(),
                artifact.st_hash.as_ref().map(|h| &h[..]),
                artifact.kind.map(ArtifactKind::as_str),
                artifact.anchor.as_ref().map(|a| &a[..]),
                artifact.identity_id.as_ref().map(|i| &i[..]),
                status,
                now as i64,
                artifact.source_account
            ],
        )? == 1;
        if !added {
            let standing = tx.query_row(
                "SELECT origin, st_hash, kind, anchor, identity_id, source_account FROM shielded_artifact \
                 WHERE wallet = ?1 AND activity = ?2",
                params![&wallet[..], &artifact.activity[..]],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<Vec<u8>>>(3)?,
                        r.get::<_, Option<Vec<u8>>>(4)?,
                        r.get::<_, u32>(5)?,
                    ))
                },
            )?;
            let new = (
                artifact.origin.as_str().to_owned(),
                artifact.st_hash.map(|h| h.to_vec()),
                artifact.kind.map(|k| k.as_str().to_owned()),
                artifact.anchor.map(|a| a.to_vec()),
                artifact.identity_id.map(|i| i.to_vec()),
                artifact.source_account,
            );
            let selected = {
                let mut stmt = tx.prepare(
                    "SELECT nullifier FROM shielded_artifact_note \
                     WHERE wallet = ?1 AND activity = ?2",
                )?;
                stmt.query_map(params![&wallet[..], &artifact.activity[..]], |r| {
                    r.get::<_, Vec<u8>>(0)
                })?
                .map(|row| fixed(row?, "shielded_artifact_note.nullifier"))
                .collect::<Result<BTreeSet<[u8; 32]>>>()?
            };
            let published = {
                let mut stmt = tx.prepare(
                    "SELECT nullifier FROM shielded_artifact_published \
                     WHERE wallet = ?1 AND activity = ?2 ORDER BY position",
                )?;
                stmt.query_map(params![&wallet[..], &artifact.activity[..]], |r| {
                    r.get::<_, Vec<u8>>(0)
                })?
                .map(|row| fixed(row?, "shielded_artifact_published.nullifier"))
                .collect::<Result<Vec<[u8; 32]>>>()?
            };
            let same_parent = standing == new;
            let same_selected =
                selected == artifact.selected.iter().copied().collect::<BTreeSet<_>>();
            let same_published = published == artifact.published;
            if !(same_parent && same_selected && same_published) {
                return Err(AppDbError::Corrupt(
                    "another shielded artifact stands for this activity".into(),
                ));
            }
        }
        if added {
            for nullifier in &artifact.selected {
                tx.execute(
                    "INSERT INTO shielded_artifact_note (wallet, activity, nullifier) \
                     VALUES (?1, ?2, ?3) ON CONFLICT (wallet, activity, nullifier) DO NOTHING",
                    params![&wallet[..], &artifact.activity[..], &nullifier[..]],
                )?;
            }
            for (position, nullifier) in (0i64..).zip(&artifact.published) {
                tx.execute(
                    "INSERT INTO shielded_artifact_published \
                     (wallet, activity, position, nullifier) VALUES (?1, ?2, ?3, ?4)",
                    params![
                        &wallet[..],
                        &artifact.activity[..],
                        position,
                        &nullifier[..]
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// Settles `wallet`'s shielded artifacts of transition `st_hash`
    /// (schema 11, archived ones aside) from the outcome the library
    /// reports of it, in one transaction: `status` (`Executed`, `NotExecuted`
    /// or `Unresolved`), the outcome's stored strings (`None` when the
    /// outcome does not say why, or for a disposition the library could not
    /// read) and `acked`, which is only ever raised (by a fork-era
    /// acknowledgement; the engine passes `false`). A
    /// registered or unresolved artifact takes any of them; a settled one
    /// only its own status again (a replay), and anything else is refused.
    /// Nothing is written while one is unclassified.
    pub fn settle_shielded_artifact(
        &self,
        wallet: &[u8; 32],
        st_hash: &[u8; 32],
        status: ArtifactStatus,
        disposition: Option<(&str, Option<&str>)>,
        acked: bool,
    ) -> Result<ArtifactSettled> {
        let new = match status {
            ArtifactStatus::Executed => "executed",
            ArtifactStatus::NotExecuted => "not_executed",
            ArtifactStatus::Unresolved { unrecorded: false } => "unresolved",
            other => {
                return Err(AppDbError::Corrupt(format!(
                    "a shielded artifact is not settled as {other:?}"
                )));
            }
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let standing = {
            let mut stmt = tx.prepare(
                "SELECT status FROM shielded_artifact \
                 WHERE wallet = ?1 AND st_hash = ?2 AND status <> 'archived'",
            )?;
            stmt.query_map(params![&wallet[..], &st_hash[..]], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        if standing.is_empty() {
            return Ok(ArtifactSettled::Absent);
        }
        if standing.iter().any(|s| s == "unclassified") {
            return Ok(ArtifactSettled::Unclassified);
        }
        if let Some(other) = (standing.iter())
            .find(|s| !matches!(s.as_str(), "registered" | "unresolved") && *s != new)
        {
            return Err(AppDbError::Corrupt(format!(
                "a shielded artifact settled {other} is not {new}"
            )));
        }
        if disposition == Some(("not_executed", Some("pruned"))) {
            let no_unspent_inputs = tx.query_row(
                "SELECT COALESCE(MIN(n.spent), 0) = 1
                 FROM shielded_artifact a
                 JOIN shielded_artifact_note n USING (wallet, activity)
                 WHERE a.wallet = ?1 AND a.st_hash = ?2 AND a.status <> 'archived'",
                params![&wallet[..], &st_hash[..]],
                |row| row.get::<_, bool>(0),
            )?;
            if no_unspent_inputs {
                return Err(AppDbError::Corrupt(
                    "the pruned dispatch has every input marked spent".into(),
                ));
            }
        }
        let (kind, reason) = disposition.unzip();
        tx.execute(
            "UPDATE shielded_artifact SET status = ?3, status_reason = NULL, \
             disposition_kind = ?4, disposition_reason = ?5, acked = max(acked, ?6) \
             WHERE wallet = ?1 AND st_hash = ?2 AND status <> 'archived'",
            params![
                &wallet[..],
                &st_hash[..],
                new,
                kind,
                reason.flatten(),
                acked
            ],
        )?;
        tx.commit()?;
        Ok(ArtifactSettled::Settled)
    }

    /// Marks `wallet`'s Shielded create `st_hash` consumed, durably, while
    /// an unresolved `identity_create` artifact of the wallet has that
    /// transition; `false` when none has. The first mark stands.
    pub fn mark_create_consumed(
        &self,
        wallet: &[u8; 32],
        st_hash: &[u8; 32],
        now: u64,
    ) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let create: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM shielded_artifact WHERE wallet = ?1 AND st_hash = ?2 \
             AND kind = 'identity_create' AND status = 'unresolved' AND status_reason IS NULL)",
            params![&wallet[..], &st_hash[..]],
            |r| r.get(0),
        )?;
        if !create {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO shielded_create_consumed (wallet, st_hash, at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (wallet, st_hash) DO NOTHING",
            params![&wallet[..], &st_hash[..], now as i64],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Which of `wallet`'s creates `st_hashes` are marked consumed
    /// ([`Self::mark_create_consumed`]).
    pub fn consumed_creates(
        &self,
        wallet: &[u8; 32],
        st_hashes: &[[u8; 32]],
    ) -> Result<BTreeSet<[u8; 32]>> {
        consumed_creates_in(&self.conn(), wallet, st_hashes)
    }

    /// The shielded artifacts of `wallet` (schema 11) but the archived ones,
    /// by activity.
    pub fn shielded_artifacts(&self, wallet: &[u8; 32]) -> Result<Vec<ShieldedArtifact>> {
        self.read_shielded_artifacts(wallet, false)
    }

    /// Whether an unsettled artifact or a migrated disposition of `wallet`, from
    /// any of its accounts, holds an unspent note.
    pub fn shielded_spend_pending(&self, wallet: &[u8; 32]) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (
                SELECT 1 FROM shielded_artifact a
                JOIN shielded_artifact_note n ON n.wallet = a.wallet AND n.activity = a.activity
                WHERE a.wallet = ?1 AND n.spent = 0
                  AND a.status IN ('unclassified', 'registered', 'unresolved')
             ) OR EXISTS (
                SELECT 1 FROM shielded_drained_hold h
                WHERE h.wallet = ?1 AND h.spent = 0
                  AND h.origin IN ('unresolved', 'unreadable')
                  AND NOT EXISTS (SELECT 1 FROM shielded_drained_release r
                    WHERE r.wallet = h.wallet AND r.st_hash = h.st_hash AND r.released_at IS NOT NULL)
             )",
            params![&wallet[..]],
            |row| row.get(0),
        )?)
    }

    /// Whether `wallet` has a shielded artifact that holds it
    /// ([`ArtifactStatus::holds`]).
    pub fn holds_shielded_artifacts(&self, wallet: &[u8; 32]) -> Result<bool> {
        Ok(self
            .all_shielded_artifacts(wallet)?
            .iter()
            .any(|a| a.status.holds()))
    }

    /// The selected-note nullifiers of `wallet`'s shielded artifacts that
    /// hold it.
    pub fn shielded_artifact_nullifiers(&self, wallet: &[u8; 32]) -> Result<BTreeSet<[u8; 32]>> {
        Ok(self
            .all_shielded_artifacts(wallet)?
            .into_iter()
            .filter(|a| a.status.holds())
            .flat_map(|a| a.selected.into_iter().map(|(n, _)| n))
            .collect())
    }

    /// Activity IDs to check when dispatching a spend alongside open imports.
    pub fn open_shielded_import_activity(&self, wallet: &[u8; 32]) -> Result<Vec<[u8; 32]>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT activity FROM shielded_artifact
             WHERE wallet = ?1 AND origin = 'imported_redrive'
               AND status IN ('registered', 'unresolved')
               AND st_hash IS NOT NULL AND disposition_kind IS NULL",
        )?;
        stmt.query_map(params![&wallet[..]], |r| r.get::<_, Vec<u8>>(0))?
            .map(|row| fixed(row?, "shielded_artifact.activity"))
            .collect()
    }

    /// Refusal evidence keyed by displayed activity ID.
    pub fn shielded_refusal_activity(
        &self,
        wallet: &[u8; 32],
        activities: &[[u8; 32]],
    ) -> Result<BTreeMap<[u8; 32], ShieldedHistoryRefusal>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT CASE
                WHEN a.status = 'not_executed' THEN 2
                WHEN EXISTS (SELECT 1 FROM shielded_drained_hold h
                    WHERE h.wallet = a.wallet AND h.st_hash = a.st_hash AND h.spent = 0
                      AND h.origin IN ('unresolved', 'unreadable')
                      AND NOT EXISTS (SELECT 1 FROM shielded_drained_release r
                        WHERE r.wallet = h.wallet AND r.st_hash = h.st_hash
                          AND r.released_at IS NOT NULL)) THEN 1
                ELSE 0 END
             FROM shielded_artifact a
             WHERE a.wallet = ?1 AND a.activity = ?2 AND a.origin = 'dispatched'
               AND (a.status = 'not_executed' OR (a.acked = 0
                 AND (a.status = 'registered' OR (
                   a.status = 'unresolved' AND a.status_reason IS NULL AND a.st_hash IS NOT NULL
                   AND a.disposition_kind = 'unresolved' AND a.disposition_reason = 'cancelled'
                 ))))",
        )?;
        let mut eligible = BTreeMap::new();
        for activity in activities {
            if let Some(evidence) = stmt
                .query_row(params![&wallet[..], &activity[..]], |r| {
                    Ok(match r.get::<_, i32>(0)? {
                        2 => ShieldedHistoryRefusal::Released,
                        1 => ShieldedHistoryRefusal::DrainedHold,
                        _ => ShieldedHistoryRefusal::CheckHold,
                    })
                })
                .optional()?
            {
                eligible.insert(*activity, evidence);
            }
        }
        Ok(eligible)
    }

    /// Selected notes that may have been spent by a local dispatch.
    /// Keep the evidence across scans because the note store is rebuilt
    /// after a restart and a lagging node may omit a known spend.
    pub fn shielded_dispatch_holds(
        &self,
        wallet: &[u8; 32],
    ) -> Result<BTreeMap<u32, BTreeSet<[u8; 32]>>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT a.source_account, n.nullifier FROM shielded_artifact a
             JOIN shielded_artifact_note n USING (wallet, activity)
             WHERE a.wallet = ?1 AND a.origin = 'dispatched' AND a.status <> 'archived'
               AND (a.status <> 'not_executed' OR n.spent = 1)",
        )?;
        let mut holds = BTreeMap::<u32, BTreeSet<[u8; 32]>>::new();
        let mut rows = stmt.query(params![&wallet[..]])?;
        while let Some(row) = rows.next()? {
            holds
                .entry(row.get(0)?)
                .or_default()
                .insert(fixed(row.get(1)?, "shielded_artifact_note.nullifier")?);
        }
        Ok(holds)
    }

    /// Every shielded artifact of `wallet`, archived ones included, by
    /// activity.
    pub fn all_shielded_artifacts(&self, wallet: &[u8; 32]) -> Result<Vec<ShieldedArtifact>> {
        self.read_shielded_artifacts(wallet, true)
    }

    fn read_shielded_artifacts(
        &self,
        wallet: &[u8; 32],
        include_archived: bool,
    ) -> Result<Vec<ShieldedArtifact>> {
        type Row = (
            Vec<u8>,
            String,
            Option<Vec<u8>>,
            Option<String>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            i64,
            u32,
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT activity, origin, st_hash, kind, anchor, identity_id, status, status_reason, \
             disposition_kind, disposition_reason, acked, at, source_account \
             FROM shielded_artifact WHERE wallet = ?1 AND (?2 OR status <> 'archived')
             ORDER BY activity",
        )?;
        let rows = stmt
            .query_map(params![&wallet[..], include_archived], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                ))
            })?
            .collect::<std::result::Result<Vec<Row>, _>>()?;
        let mut selected = conn.prepare(
            "SELECT nullifier, spent FROM shielded_artifact_note \
             WHERE wallet = ?1 AND activity = ?2 ORDER BY nullifier",
        )?;
        let mut published = conn.prepare(
            "SELECT nullifier FROM shielded_artifact_published \
             WHERE wallet = ?1 AND activity = ?2 ORDER BY position",
        )?;
        rows.into_iter()
            .map(
                |(
                    activity,
                    origin,
                    st_hash,
                    kind,
                    anchor,
                    identity_id,
                    status,
                    reason,
                    d_kind,
                    d_reason,
                    acked,
                    at,
                    source_account,
                )| {
                    let notes = selected
                        .query_map(params![&wallet[..], &activity], |r| {
                            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)? != 0))
                        })?
                        .map(|n| {
                            let (nullifier, spent) = n?;
                            Ok((fixed(nullifier, "shielded_artifact_note.nullifier")?, spent))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let published = published
                        .query_map(params![&wallet[..], &activity], |r| r.get::<_, Vec<u8>>(0))?
                        .map(|n| fixed(n?, "shielded_artifact_published.nullifier"))
                        .collect::<Result<Vec<[u8; 32]>>>()?;
                    let disposition = match (d_kind, d_reason) {
                        (None, None) => None,
                        (Some(kind), reason) => Some((kind, reason)),
                        (None, Some(reason)) => {
                            return Err(AppDbError::Corrupt(format!(
                                "shielded_artifact.disposition_reason {reason:?} without a kind"
                            )));
                        }
                    };
                    Ok(ShieldedArtifact {
                        source_account,
                        activity: fixed(activity, "shielded_artifact.activity")?,
                        origin: ArtifactOrigin::from_db(&origin)?,
                        st_hash: st_hash
                            .map(|h| fixed(h, "shielded_artifact.st_hash"))
                            .transpose()?,
                        kind: kind.as_deref().map(ArtifactKind::from_db).transpose()?,
                        anchor: anchor
                            .map(|a| fixed(a, "shielded_artifact.anchor"))
                            .transpose()?,
                        identity_id: identity_id
                            .map(|i| fixed(i, "shielded_artifact.identity_id"))
                            .transpose()?,
                        status: ArtifactStatus::from_db(&status, reason.as_deref())?,
                        disposition,
                        acked: acked != 0,
                        at: at as u64,
                        selected: notes,
                        published,
                    })
                },
            )
            .collect()
    }

    /// Reads each `unclassified` shielded artifact once, in one
    /// transaction: `archived` for good when `known` says its wallet does
    /// not exist, else `unresolved` (`unrecorded` for an imported marker).
    /// A classified artifact is never read again, so a wallet restored
    /// later under the same id finds its archived rows archived. Until
    /// this runs (a crash after the open), the artifacts stay
    /// `unclassified` and the next open reads them.
    pub fn classify_shielded_imports(
        &self,
        known: impl Fn(&[u8; 32]) -> bool,
    ) -> Result<ImportsClassified> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pending = {
            let mut stmt = tx.prepare(
                "SELECT wallet, activity, origin FROM shielded_artifact \
                 WHERE status = 'unclassified'",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
        if !pending.is_empty()
            && crate::fault::take_fault(tx.path(), crate::fault::Fault::ClassifyWrite)
        {
            return Err(AppDbError::Corrupt(
                "injected failure of the classification write".into(),
            ));
        }
        let mut done = ImportsClassified::default();
        #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
        let mut first = true;
        for (wallet, activity, origin) in pending {
            let id: [u8; 32] = fixed(wallet.clone(), "shielded_artifact.wallet")?;
            let (status, reason) = if !known(&id) {
                done.archived += 1;
                ("archived", None)
            } else {
                done.unresolved += 1;
                match ArtifactOrigin::from_db(&origin)? {
                    ArtifactOrigin::ImportedMarker => ("unresolved", Some("unrecorded")),
                    _ => ("unresolved", None),
                }
            };
            tx.execute(
                "UPDATE shielded_artifact SET status = ?3, status_reason = ?4 \
                 WHERE wallet = ?1 AND activity = ?2 AND status = 'unclassified'",
                params![wallet, activity, status, reason],
            )?;
            #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
            if std::mem::take(&mut first)
                && crate::fault::take_fault(tx.path(), crate::fault::Fault::ClassifyAfterFirstWrite)
            {
                return Err(AppDbError::Corrupt(
                    "injected failure after the first classification write".into(),
                ));
            }
        }
        tx.commit()?;
        Ok(done)
    }

    /// Appends `artifact`'s resolution (DEC-154). `NotSent` supersedes its
    /// markers so far: the engine refunds and reports it only after this
    /// returned (review P2a r1 F2). `Sent` is written once; a repeated
    /// `NotSent` with nothing in between is not written again. The engine
    /// writes a marked artifact's `Sent` row with [`Self::resolve_sent`].
    pub fn resolve(
        &self,
        wallet: &[u8; 32],
        artifact: &[u8; 32],
        resolution: Resolution,
        now: u64,
    ) -> Result<()> {
        append_resolution(&self.conn(), wallet, artifact, resolution, now)
    }

    /// A marked artifact's `Sent` row with its complete marker set (DEC-163):
    /// each of `steps` appended unless it stands, with its funding key from
    /// `funding` for a funding step (§2a.3), then the row, in one
    /// transaction. Whatever order it takes against a `NotSent` row or a
    /// removal's compaction, the row never stands on disk without them.
    pub fn resolve_sent(
        &self,
        wallet: &[u8; 32],
        artifact: &[u8; 32],
        steps: &[String],
        funding: &[(String, StoredFundingKey)],
        now: u64,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for step_id in steps {
            append_marker(&tx, wallet, artifact, step_id, now)?;
            if let Some((_, key)) = funding.iter().find(|(s, _)| s == step_id) {
                append_funding(&tx, wallet, artifact, step_id, key, now)?;
            }
        }
        append_resolution(&tx, wallet, artifact, Resolution::Sent, now)?;
        tx.commit()?;
        Ok(())
    }

    /// The seeding (§6.5, Mode A): a `PreFence` row per pre-fence asset lock
    /// of `wallet`, and its `seeded:` mark, in one transaction. Existing rows
    /// are kept as they are.
    pub fn seed_wallet(
        &self,
        wallet: &[u8; 32],
        rows: &[([u8; 32], Vec<u8>)],
        now: u64,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (txid, payload) in rows {
            tx.execute(
                "INSERT INTO dispatch (wallet, txid, origin_lease, process, state, payload, registered_at)
                 VALUES (?1, ?2, NULL, NULL, 2, ?3, ?4) ON CONFLICT DO NOTHING",
                params![&wallet[..], &txid[..], payload, now as i64],
            )?;
        }
        tx.execute(
            "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![seeded_key(wallet), now as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn is_seeded(&self, wallet: &[u8; 32]) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM meta WHERE k = ?1)",
            params![seeded_key(wallet)],
            |r| r.get(0),
        )?)
    }

    /// Every row, for the load (§6.5).
    pub fn load(&self) -> Result<(Vec<DispatchRow>, Vec<StepRow>)> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT wallet, txid, origin_lease, process, state, payload, registered_at, dispatched_at
             FROM dispatch",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Vec<u8>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                ))
            })?
            .map(|row| {
                let (wallet, txid, origin, process, state, payload, at, dispatched) = row?;
                Ok(DispatchRow {
                    wallet: fixed(wallet, "dispatch.wallet")?,
                    txid: fixed(txid, "dispatch.txid")?,
                    origin_lease: origin
                        .map(|o| fixed(o, "dispatch.origin_lease"))
                        .transpose()?,
                    process: process.map(|p| fixed(p, "dispatch.process")).transpose()?,
                    state: DiskState::from_db(state)?,
                    payload,
                    registered_at: at as u64,
                    dispatched_at: dispatched.map(|d| d as u64),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((rows, standing(&step_log(&conn)?)))
    }

    /// The Mode B rows that stand, for the load (§2a.3, [`standing_calls`]).
    pub fn load_calls(&self) -> Result<CallRows> {
        let conn = self.conn();
        Ok(standing_calls(
            &step_log(&conn)?,
            &funding_rows(&conn)?,
            &self_spend_rows(&conn)?,
            &signed_lock_rows(&conn)?,
            &tombstone_rows(&conn)?,
            &release_rows(&conn)?,
        ))
    }

    /// `step_log` in sequence order (tests and the sweep).
    pub fn step_log(&self) -> Result<Vec<StepLogRow>> {
        step_log(&self.conn())
    }

    /// Every `funding_marker` row, in sequence order (tests).
    #[cfg(test)]
    pub fn funding_rows(&self) -> Result<Vec<FundingRow>> {
        funding_rows(&self.conn())
    }

    /// Every `self_spend` row, in sequence order (tests).
    #[cfg(test)]
    pub fn self_spend_rows(&self) -> Result<Vec<SelfSpendRow>> {
        self_spend_rows(&self.conn())
    }

    /// Every `signed_lock` row, in sequence order (tests).
    #[cfg(test)]
    pub fn signed_lock_rows(&self) -> Result<Vec<SignedLockRow>> {
        signed_lock_rows(&self.conn())
    }

    /// Every `funding_tombstone` row, in sequence order (tests).
    #[cfg(test)]
    pub fn tombstone_rows(&self) -> Result<Vec<TombstoneRow>> {
        tombstone_rows(&self.conn())
    }

    /// Every `funding_release` row, in sequence order (tests).
    #[cfg(test)]
    pub fn release_rows(&self) -> Result<Vec<ReleaseRow>> {
        release_rows(&self.conn())
    }

    /// A wallet's removal (§6.5), with `secure_delete` on, then a WAL
    /// truncation. With `dispatch` (the caller found no possibly sent
    /// entry) its `dispatch` rows and `seeded:` mark go. Of its `step_log`
    /// only the compactable artifacts' rows go, the predicate evaluated in
    /// the same transaction as the delete (DEC-160); the rest is evidence of
    /// something possibly on the wire and stays. Returns the artifacts whose
    /// rows were erased.
    pub fn erase_wallet(&self, wallet: &[u8; 32], dispatch: bool) -> Result<Vec<[u8; 32]>> {
        let mut conn = self.conn();
        // IMMEDIATE: the predicate and the delete see the rows no append
        // can slip between (DEC-160).
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if dispatch {
            tx.execute(
                "DELETE FROM dispatch WHERE wallet = ?1",
                params![&wallet[..]],
            )?;
            tx.execute("DELETE FROM meta WHERE k = ?1", params![seeded_key(wallet)])?;
        }
        let erased = compact(&tx, Some(wallet))?;
        // Its shielded artifacts are archived for good (schema 11): kept
        // with their notes, they never hold a wallet restored under the same
        // id.
        tx.execute(
            "UPDATE shielded_artifact SET status = 'archived', status_reason = NULL \
             WHERE wallet = ?1 AND status IN ('unclassified', 'registered', 'unresolved')",
            params![&wallet[..]],
        )?;
        // The wallet's shielded spend markers go with it (DEC-1057): its
        // notes and keys are deleted, so nothing is left to send them.
        for table in ["shielded_unrecorded", "shielded_unrecorded_nullifier"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE wallet = ?1"),
                params![&wallet[..]],
            )?;
        }
        tx.commit()?;
        // Best effort: the delete committed, and the caller forgets what it
        // erased, so no checkpoint error may report it as failed.
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        Ok(erased.into_iter().map(|(_, a)| a).collect())
    }

    /// The unconditional delete DEC-160 removed, for the engine's `EraseAll`
    /// mutation test only.
    #[cfg(feature = "test-mutations")]
    #[doc(hidden)]
    pub fn erase_wallet_unconditionally(&self, wallet: &[u8; 32]) -> Result<Vec<[u8; 32]>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let erased: BTreeSet<[u8; 32]> = step_log(&tx)?
            .into_iter()
            .filter(|r| r.wallet == *wallet)
            .map(|r| r.artifact)
            .collect();
        for table in ["step_log"].into_iter().chain(SIDE_TABLES) {
            tx.execute(
                &format!("DELETE FROM {table} WHERE wallet = ?1"),
                params![&wallet[..]],
            )?;
        }
        tx.commit()?;
        Ok(erased.into_iter().collect())
    }
}

fn step_log(conn: &Connection) -> Result<Vec<StepLogRow>> {
    let mut stmt =
        conn.prepare("SELECT wallet, artifact, kind, step_id, at, seq FROM step_log ORDER BY seq")?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .map(|row| {
            let (wallet, artifact, kind, step_id, at, seq) = row?;
            let event = match (kind, step_id) {
                (0, Some(s)) => StepEvent::Marked(s),
                (1, None) => StepEvent::Resolved(Resolution::NotSent),
                (2, None) => StepEvent::Resolved(Resolution::Sent),
                (3, None) => StepEvent::Resolved(Resolution::MaybeSent),
                (k, _) => return Err(AppDbError::Corrupt(format!("step_log.kind {k}"))),
            };
            Ok(StepLogRow {
                seq: seq as u64,
                wallet: fixed(wallet, "step_log.wallet")?,
                artifact: fixed(artifact, "step_log.artifact")?,
                event,
                at: at as u64,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn funding_rows(conn: &Connection) -> Result<Vec<FundingRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, wallet, step_id, artifact, funding_type, identity_index, account, at,
                durable_record
         FROM funding_marker ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, bool>(8)?,
            ))
        })?
        .map(|row| {
            let (seq, wallet, step_id, artifact, ty, index, account, at, durable_record) = row?;
            let int = |v: i64, what: &str| {
                u32::try_from(v)
                    .map_err(|_| AppDbError::Corrupt(format!("funding_marker.{what} {v}")))
            };
            Ok(FundingRow {
                seq: seq as u64,
                wallet: fixed(wallet, "funding_marker.wallet")?,
                step_id,
                artifact: fixed(artifact, "funding_marker.artifact")?,
                key: StoredFundingKey {
                    funding_type: u8::try_from(ty).map_err(|_| {
                        AppDbError::Corrupt(format!("funding_marker.funding_type {ty}"))
                    })?,
                    identity_index: int(index, "identity_index")?,
                    account: int(account, "account")?,
                },
                at: at as u64,
                durable_record,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn self_spend_rows(conn: &Connection) -> Result<Vec<SelfSpendRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, wallet, step_id, artifact, txid, marker, at, provenance, conflicts
         FROM self_spend ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                (
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                ),
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Vec<u8>>(8)?,
            ))
        })?
        .map(|row| {
            let ((seq, wallet, step_id, artifact, txid), marker, at, provenance, conflicts) = row?;
            let provenance = match provenance {
                0 => SelfSpendProvenance::Legacy,
                1 => SelfSpendProvenance::Conflicts(decode_conflicts(&conflicts)?),
                other => {
                    return Err(AppDbError::Corrupt(format!(
                        "self_spend.provenance {other}"
                    )));
                }
            };
            Ok(SelfSpendRow {
                seq: seq as u64,
                wallet: fixed(wallet, "self_spend.wallet")?,
                step_id,
                artifact: fixed(artifact, "self_spend.artifact")?,
                txid: fixed(txid, "self_spend.txid")?,
                marker: marker as u64,
                provenance,
                at: at as u64,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn signed_lock_rows(conn: &Connection) -> Result<Vec<SignedLockRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, wallet, step_id, artifact, txid, inputs, marker, at
         FROM signed_lock ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, Vec<u8>>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?
        .map(|row| {
            let (seq, wallet, step_id, artifact, txid, inputs, marker, at) = row?;
            Ok(SignedLockRow {
                seq: seq as u64,
                wallet: fixed(wallet, "signed_lock.wallet")?,
                step_id,
                artifact: fixed(artifact, "signed_lock.artifact")?,
                txid: fixed(txid, "signed_lock.txid")?,
                inputs: decode_outpoints(&inputs)?,
                marker: marker as u64,
                at: at as u64,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn tombstone_rows(conn: &Connection) -> Result<Vec<TombstoneRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, wallet, step_id, artifact, self_spend, marker, at
         FROM funding_tombstone ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?
        .map(|row| {
            let (seq, wallet, step_id, artifact, self_spend, marker, at) = row?;
            Ok(TombstoneRow {
                seq: seq as u64,
                wallet: fixed(wallet, "funding_tombstone.wallet")?,
                step_id,
                artifact: fixed(artifact, "funding_tombstone.artifact")?,
                self_spend: fixed(self_spend, "funding_tombstone.self_spend")?,
                marker: marker as u64,
                at: at as u64,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn release_rows(conn: &Connection) -> Result<Vec<ReleaseRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, wallet, step_id, artifact, marker, at
         FROM funding_release ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Vec<u8>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .map(|row| {
            let (seq, wallet, step_id, artifact, marker, at) = row?;
            Ok(ReleaseRow {
                seq: seq as u64,
                wallet: fixed(wallet, "funding_release.wallet")?,
                step_id,
                artifact: fixed(artifact, "funding_release.artifact")?,
                marker: marker as u64,
                at: at as u64,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

fn encode_outpoints(inputs: &[StoredOutPoint]) -> Vec<u8> {
    let mut out = Vec::with_capacity(inputs.len() * 36);
    for o in inputs {
        out.extend_from_slice(&o.txid);
        out.extend_from_slice(&o.vout.to_le_bytes());
    }
    out
}

fn decode_outpoints(bytes: &[u8]) -> Result<Vec<StoredOutPoint>> {
    let (chunks, rest) = bytes.as_chunks::<36>();
    if chunks.is_empty() || !rest.is_empty() {
        return Err(AppDbError::Corrupt(format!(
            "signed_lock.inputs: {} bytes",
            bytes.len()
        )));
    }
    Ok(chunks
        .iter()
        .map(|c| StoredOutPoint {
            txid: c[..32].try_into().expect("32 bytes"),
            vout: u32::from_le_bytes(c[32..].try_into().expect("4 bytes")),
        })
        .collect())
}

fn encode_conflicts(conflicts: &[SelfSpendConflict]) -> Vec<u8> {
    let mut out = Vec::with_capacity(conflicts.len() * 68);
    for c in conflicts {
        out.extend_from_slice(&c.lock);
        out.extend_from_slice(&encode_outpoints(&[c.input]));
    }
    out
}

fn decode_conflicts(bytes: &[u8]) -> Result<Vec<SelfSpendConflict>> {
    let (chunks, rest) = bytes.as_chunks::<68>();
    if !rest.is_empty() {
        return Err(AppDbError::Corrupt(format!(
            "self_spend.conflicts: {} bytes",
            bytes.len()
        )));
    }
    chunks
        .iter()
        .map(|c| {
            let (txid, vout) = c[32..].split_at(32);
            Ok(SelfSpendConflict {
                lock: c[..32].try_into().expect("32 bytes"),
                input: StoredOutPoint {
                    txid: txid.try_into().expect("32 bytes"),
                    vout: u32::from_le_bytes(vout.try_into().expect("4 bytes")),
                },
            })
        })
        .collect()
}

/// The sweep at open (DEC-154 (4)): nothing of this process is on the
/// wire yet, so an artifact with no standing marker and no final row reads
/// the same with no rows at all; its rows go.
fn sweep(conn: &Connection) -> Result<()> {
    compact(conn, None).map(drop)
}

fn fork_hold_key(wallet: &[u8; 32], st_hash: &[u8; 32]) -> String {
    let mut key = String::with_capacity(10 + 128);
    key.push_str("fork_hold:");
    for b in wallet.iter().chain(st_hash) {
        key.push_str(&format!("{b:02x}"));
    }
    key
}

fn seeded_key(wallet: &[u8; 32]) -> String {
    let mut key = String::with_capacity(7 + 64);
    key.push_str("seeded:");
    for b in wallet {
        key.push_str(&format!("{b:02x}"));
    }
    key
}

fn fixed<const N: usize>(bytes: Vec<u8>, what: &str) -> Result<[u8; N]> {
    bytes
        .try_into()
        .map_err(|b: Vec<u8>| AppDbError::Corrupt(format!("{what}: {} bytes", b.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: [u8; 32] = [1; 32];
    const T: [u8; 32] = [2; 32];
    const L1: [u8; 16] = [3; 16];
    const L2: [u8; 16] = [4; 16];
    const P: [u8; 16] = [5; 16];

    fn journal() -> DispatchJournal {
        match DispatchJournal::open_in_memory(1).unwrap() {
            JournalOpen::Ready(j) => j,
            JournalOpen::NewerSchema(v) => panic!("newer schema {v}"),
        }
    }

    #[test]
    fn register_is_idempotent_and_refuses_another_origin() {
        let j = journal();
        assert_eq!(
            j.register(&W, &T, &L1, &P, b"p", 1).unwrap(),
            Registered::Ok
        );
        assert_eq!(
            j.register(&W, &T, &L1, &P, b"q", 2).unwrap(),
            Registered::Ok
        );
        assert_eq!(
            j.register(&W, &T, &L2, &P, b"p", 3).unwrap(),
            Registered::OtherOrigin
        );
        let (rows, _) = j.load().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, DiskState::Unsent);
        assert_eq!(rows[0].payload, b"p", "the first payload is kept");
        assert_eq!(rows[0].origin_lease, Some(L1));
    }

    #[test]
    fn dispatching_moves_zero_to_one_only() {
        let j = journal();
        assert!(!j.mark_dispatching(&W, &T, 1).unwrap(), "no row");
        j.register(&W, &T, &L1, &P, b"p", 1).unwrap();
        assert!(j.mark_dispatching(&W, &T, 5).unwrap());
        assert!(j.mark_dispatching(&W, &T, 6).unwrap(), "already 1");
        let (rows, _) = j.load().unwrap();
        assert_eq!(rows[0].state, DiskState::Dispatching);
        assert_eq!(rows[0].dispatched_at, Some(5));
        // A re-register of a dispatched row leaves it at 1.
        j.register(&W, &T, &L1, &P, b"p", 7).unwrap();
        assert_eq!(j.load().unwrap().0[0].state, DiskState::Dispatching);
    }

    #[test]
    fn no_statement_moves_a_row_back_to_unsent() {
        // Schema test (§12 "Journal"): every statement that writes `state`
        // in this file writes 1 or 2; only the INSERT of `register` writes 0.
        let src = include_str!("dispatch.rs");
        let code = &src[..src.find("#[cfg(test)]\nmod tests").unwrap()];
        let lower = code.to_ascii_lowercase();
        for (i, _) in lower.match_indices("set state") {
            let rest = &lower[i..i + 16];
            assert!(rest.starts_with("set state = 1"), "{rest}");
        }
        assert_eq!(lower.matches("state, payload, registered_at)").count(), 2);
        assert_eq!(lower.matches("?4, 0, ?5").count(), 1, "one Unsent insert");
        assert!(!lower.contains("state = 0,"));
    }

    #[test]
    fn steps_are_write_once() {
        let j = journal();
        j.insert_step(&W, "registration/d/identity", &T, 1).unwrap();
        j.insert_step(&W, "registration/d/identity", &T, 2).unwrap();
        let (_, steps) = j.load().unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].at, 1);
    }

    fn markers(j: &DispatchJournal) -> Vec<(String, [u8; 32], bool)> {
        j.load()
            .unwrap()
            .1
            .into_iter()
            .map(|s| (s.step_id, s.artifact, s.sent))
            .collect()
    }

    #[test]
    fn a_not_sent_row_supersedes_only_that_artifacts_earlier_markers() {
        let j = journal();
        let other = [9; 32];
        j.insert_step(&W, "registration/d/identity", &T, 1).unwrap();
        j.insert_step(&W, "withdrawal/d/submit", &T, 1).unwrap();
        j.insert_step(&W, "registration/d/identity", &other, 1)
            .unwrap();
        j.resolve(&W, &T, Resolution::NotSent, 2).unwrap();
        j.resolve(&W, &T, Resolution::NotSent, 3).unwrap();
        assert_eq!(
            markers(&j),
            vec![("registration/d/identity".into(), other, false)]
        );
        // DEC-154: nothing was deleted; one NotSent row was appended.
        assert_eq!(j.step_log().unwrap().len(), 4);
        // A later First of the same bytes appends its marker again, and
        // it stands until the next NotSent row.
        j.insert_step(&W, "registration/d/identity", &T, 4).unwrap();
        j.insert_step(&W, "registration/d/identity", &T, 5).unwrap();
        assert_eq!(markers(&j).len(), 2);
        assert_eq!(j.step_log().unwrap().len(), 5);
        j.resolve(&W, &T, Resolution::NotSent, 6).unwrap();
        assert_eq!(markers(&j).len(), 1);
    }

    #[test]
    fn a_sent_row_is_final_whatever_follows() {
        let j = journal();
        j.insert_step(&W, "s", &T, 1).unwrap();
        // Sent overtaking a NotSent resolution (Sol r2 R2-F1).
        j.resolve(&W, &T, Resolution::NotSent, 2).unwrap();
        assert!(markers(&j).is_empty());
        j.resolve(&W, &T, Resolution::Sent, 3).unwrap();
        assert_eq!(markers(&j), vec![("s".into(), T, true)]);
        // A later NotSent revokes nothing; Sent is written once.
        j.resolve(&W, &T, Resolution::NotSent, 4).unwrap();
        j.resolve(&W, &T, Resolution::Sent, 5).unwrap();
        assert_eq!(markers(&j), vec![("s".into(), T, true)]);
        assert_eq!(j.step_log().unwrap().len(), 4);
        // MaybeSent is final too, without reading as sent.
        let u = [8; 32];
        j.insert_step(&W, "s", &u, 6).unwrap();
        j.resolve(&W, &u, Resolution::MaybeSent, 7).unwrap();
        j.resolve(&W, &u, Resolution::NotSent, 8).unwrap();
        assert!(markers(&j).contains(&("s".into(), u, false)));
    }

    /// DEC-163: a `Sent` row written with its marker set in one transaction
    /// never stands bare, in any order against a `NotSent` row and the
    /// removal's compaction; written as separate statements, one order
    /// leaves it bare (Sol r4's control).
    #[test]
    fn a_sent_bundle_never_lands_without_its_markers() {
        #[derive(Clone, Copy, Debug)]
        enum Op {
            NotSent,
            Erase,
            Bundle,
            Marker,
            Sent,
        }
        fn orders(ops: &[Op]) -> Vec<Vec<Op>> {
            if ops.len() <= 1 {
                return vec![ops.to_vec()];
            }
            (0..ops.len())
                .flat_map(|i| {
                    let mut rest = ops.to_vec();
                    let op = rest.remove(i);
                    orders(&rest).into_iter().map(move |mut o| {
                        o.insert(0, op);
                        o
                    })
                })
                .collect()
        }
        let bare = |ops: &[Op]| {
            orders(ops)
                .into_iter()
                .filter(|order| {
                    let j = journal();
                    j.insert_step(&W, "s", &T, 1).unwrap();
                    for op in order {
                        match op {
                            Op::NotSent => j.resolve(&W, &T, Resolution::NotSent, 2).unwrap(),
                            Op::Erase => drop(j.erase_wallet(&W, false).unwrap()),
                            Op::Bundle => j.resolve_sent(&W, &T, &["s".into()], &[], 3).unwrap(),
                            Op::Marker => j.insert_step(&W, "s", &T, 3).unwrap(),
                            Op::Sent => j.resolve(&W, &T, Resolution::Sent, 3).unwrap(),
                        }
                    }
                    markers(&j) != vec![("s".into(), T, true)]
                })
                .count()
        };
        assert_eq!(bare(&[Op::NotSent, Op::Erase, Op::Bundle]), 0);
        assert!(bare(&[Op::NotSent, Op::Erase, Op::Marker, Op::Sent]) > 0);
    }

    #[test]
    fn the_sweep_at_open_keeps_every_standing_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let open = |now| match DispatchJournal::open(&path, now).unwrap() {
            JournalOpen::Ready(j) => j,
            JournalOpen::NewerSchema(v) => panic!("newer schema {v}"),
        };
        let j = open(1);
        let (gone, kept, sent) = ([7; 32], [8; 32], [9; 32]);
        for a in [gone, kept, sent] {
            j.insert_step(&W, "s", &a, 1).unwrap();
            j.resolve(&W, &a, Resolution::NotSent, 2).unwrap();
        }
        j.insert_step(&W, "s", &kept, 3).unwrap();
        j.resolve(&W, &sent, Resolution::Sent, 3).unwrap();
        let before = markers(&j);
        drop(j);
        let j = open(2);
        assert_eq!(markers(&j), before);
        let log = j.step_log().unwrap();
        assert!(log.iter().all(|r| r.artifact != gone));
        assert_eq!(log.len(), 6, "kept and sent keep every row");
    }

    #[test]
    fn a_version_1_journal_migrates_with_every_marker_standing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_BASE).unwrap();
        conn.execute_batch(STEP_V1).unwrap();
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('schema', 1), ('created_at', 1)",
            [],
        )
        .unwrap();
        for (step, at) in [("b", 2), ("a", 1)] {
            conn.execute(
                "INSERT INTO step (wallet, step_id, artifact, state, at) VALUES (?1, ?2, ?3, 1, ?4)",
                params![&W[..], step, &T[..], at],
            )
            .unwrap();
        }
        drop(conn);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        assert_eq!(
            markers(&j),
            vec![("a".into(), T, false), ("b".into(), T, false)]
        );
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            schema, 13,
            "through versions 2, 3, 4, 5, 6, 7, 8, 9, 10, 11 and 12 to 13"
        );
        let old: bool = j
            .conn()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'step')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!old);
        assert_mode_b_tables(&j);
    }

    /// `step`'s funding marker row (of marker `seq` 1) as a build before
    /// schema 6 wrote it: no `durable_record` column.
    fn unflagged_funding(conn: &Connection, step: &str) {
        conn.execute(
            "INSERT INTO funding_marker
               (seq, wallet, step_id, artifact, funding_type, identity_index, account, at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, 1)",
            params![
                &W[..],
                step,
                &T[..],
                KEY.funding_type,
                KEY.identity_index,
                KEY.account
            ],
        )
        .unwrap();
    }

    fn assert_mode_b_tables(j: &DispatchJournal) {
        for table in SIDE_TABLES {
            let there: bool = j
                .conn()
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(there, "{table}");
        }
    }

    /// Schemas 3 to 7 add (7 clears flags): a version 2 file keeps every row and
    /// reading.
    #[test]
    fn a_version_2_journal_migrates_to_7_keeping_every_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_BASE).unwrap();
        conn.execute_batch(STEP_LOG).unwrap();
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('schema', 2), ('created_at', 1)",
            [],
        )
        .unwrap();
        for (artifact, kind, step) in [(T, 0, Some("a")), (T, 2, None), ([9; 32], 0, Some("b"))] {
            conn.execute(
                "INSERT INTO step_log (wallet, artifact, kind, step_id, at) VALUES (?1, ?2, ?3, ?4, 1)",
                params![&W[..], &artifact[..], kind, step],
            )
            .unwrap();
        }
        drop(conn);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        assert_eq!(
            markers(&j),
            vec![("a".into(), T, true), ("b".into(), [9; 32], false)]
        );
        assert_eq!(j.step_log().unwrap().len(), 3);
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_mode_b_tables(&j);
        assert_eq!(j.load_calls().unwrap(), CallRows::default());
        // The new tables take writes; a reopen keeps them.
        j.insert_funding_step(&W, "topup/i/funding", &[7; 32], &KEY, 4)
            .unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 5).unwrap() else {
            panic!("newer schema");
        };
        assert_eq!(j.load_calls().unwrap().funding.len(), 1);
    }

    /// Schemas 4 and 5 only add: a version 3 file keeps its Mode B rows, its
    /// self-spends read legacy (review P2b r3 R3-01), and its standing
    /// markers take signed locks and self-spends with their conflicts.
    #[test]
    fn a_version_3_journal_migrates_to_7_keeping_every_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_BASE).unwrap();
        conn.execute_batch(STEP_LOG).unwrap();
        conn.execute_batch(MODE_B).unwrap();
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('schema', 3), ('created_at', 1)",
            [],
        )
        .unwrap();
        drop(conn);
        let step = "registration/d/funding";
        {
            // Rows a schema 3 build wrote, through the same statements.
            let conn = Connection::open(&path).unwrap();
            append_marker(&conn, &W, &T, step, 1).unwrap();
            unflagged_funding(&conn, step);
            conn.execute(
                "INSERT INTO self_spend (wallet, step_id, artifact, txid, marker, at)
                 VALUES (?1, ?2, ?3, ?4, 1, 1)",
                params![&W[..], step, &T[..], &[5u8; 32][..]],
            )
            .unwrap();
        }
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 2).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_mode_b_tables(&j);
        let rows = j.load_calls().unwrap();
        assert_eq!((rows.funding.len(), rows.self_spends.len()), (1, 1));
        assert_eq!(rows.self_spends[0].provenance, SelfSpendProvenance::Legacy);
        assert!(rows.signed_locks.is_empty());
        let inputs = [StoredOutPoint {
            txid: [6; 32],
            vout: 1,
        }];
        assert!(
            j.insert_signed_lock(&W, step, &T, &[7; 32], &inputs, 3)
                .unwrap()
        );
        assert_eq!(j.load_calls().unwrap().signed_locks[0].marker, 1);
        let conflicts = [SelfSpendConflict {
            lock: [7; 32],
            input: inputs[0],
        }];
        assert!(
            j.insert_self_spend(&W, step, &T, &[8; 32], &conflicts, 4)
                .unwrap()
        );
        let spends = j.load_calls().unwrap().self_spends;
        assert_eq!(spends[0].provenance, SelfSpendProvenance::Legacy);
        assert_eq!(
            spends[1].provenance,
            SelfSpendProvenance::Conflicts(conflicts.to_vec())
        );
    }

    /// Schemas 5 and 6 only add: a version 4 file keeps every row, and the
    /// self-spends it holds read legacy, since nothing recorded what they
    /// conflict with (review P2b r3 R3-01).
    #[test]
    fn a_version_4_journal_migrates_to_7_its_self_spends_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_BASE).unwrap();
        conn.execute_batch(STEP_LOG).unwrap();
        conn.execute_batch(MODE_B).unwrap();
        conn.execute_batch(SIGNED_LOCK).unwrap();
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('schema', 4), ('created_at', 1)",
            [],
        )
        .unwrap();
        let step = "registration/d/funding";
        append_marker(&conn, &W, &T, step, 1).unwrap();
        unflagged_funding(&conn, step);
        conn.execute(
            "INSERT INTO self_spend (wallet, step_id, artifact, txid, marker, at)
             VALUES (?1, ?2, ?3, ?4, 1, 1)",
            params![&W[..], step, &T[..], &[5u8; 32][..]],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO signed_lock (wallet, step_id, artifact, txid, inputs, marker, at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, 1)",
            params![&W[..], step, &T[..], &[7u8; 32][..], &[6u8; 36][..]],
        )
        .unwrap();
        drop(conn);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 2).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        let rows = j.load_calls().unwrap();
        assert_eq!(
            (rows.funding.len(), rows.signed_locks.len()),
            (1, 1),
            "every row kept"
        );
        assert_eq!(rows.self_spends.len(), 1);
        assert_eq!(rows.self_spends[0].provenance, SelfSpendProvenance::Legacy);
        assert!(!rows.funding[0].durable_record);
    }

    /// Schema 6 only adds: a version 5 file's funding markers read
    /// unflagged, since their calls' locks may have gone out unrecorded; a
    /// marker written since is flagged (§2a.7, review OD-02).
    #[test]
    fn a_version_5_journal_migrates_to_7_its_markers_unflagged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(SCHEMA_BASE).unwrap();
        conn.execute_batch(STEP_LOG).unwrap();
        conn.execute_batch(MODE_B).unwrap();
        conn.execute_batch(SIGNED_LOCK).unwrap();
        conn.execute_batch(SELF_SPEND_PROVENANCE).unwrap();
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('schema', 5), ('created_at', 1)",
            [],
        )
        .unwrap();
        let step = "registration/d/funding";
        append_marker(&conn, &W, &T, step, 1).unwrap();
        unflagged_funding(&conn, step);
        drop(conn);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 2).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_mode_b_tables(&j);
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.funding.len(), 1);
        assert!(!rows.funding[0].durable_record);
        assert!(rows.tombstones.is_empty());
        let other = "registration/e/funding";
        j.insert_funding_step(&W, other, &[3; 32], &KEY, 3).unwrap();
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.funding.len(), 2);
        assert!(
            rows.funding[1].durable_record,
            "a marker written since is flagged"
        );
    }

    /// Version 6 → 7 (review R6-01): `funding_release` is new and every
    /// marker loses its flag, since schema 6 recorded no release; a marker
    /// written since is flagged.
    #[test]
    fn a_version_6_journal_migrates_to_7_its_markers_unflagged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let step = "registration/d/funding";
        {
            let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
                panic!("newer schema");
            };
            j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
            assert!(j.load_calls().unwrap().funding[0].durable_record);
            j.conn()
                .execute_batch(
                    "DROP TABLE funding_release;
                     DROP TABLE top_up_settled;
                     DROP TABLE shielded_redrive;
                     UPDATE meta SET v = 6 WHERE k = 'schema'",
                )
                .unwrap();
        }
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_mode_b_tables(&j);
        let rows = j.load_calls().unwrap();
        assert!(
            !rows.funding[0].durable_record,
            "schema 6's flag is cleared"
        );
        assert!(rows.releases.is_empty());
        j.insert_funding_step(&W, "registration/e/funding", &[3; 32], &KEY, 4)
            .unwrap();
        assert!(j.load_calls().unwrap().funding[1].durable_record);
    }

    /// DP1-02 f1: a release write begun under one marker that lands after
    /// a `NotSent` row superseded it and the step was marked again answers
    /// no marker, the new one least of all (its call released nothing);
    /// the new marker's own release is written as usual.
    #[test]
    fn a_late_release_never_answers_the_next_marker() {
        let j = journal();
        let step = "registration/d/funding";
        let first = j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
        j.resolve(&W, &T, Resolution::NotSent, 2).unwrap();
        let second = j.insert_funding_step(&W, step, &T, &KEY, 3).unwrap();
        assert_ne!(first, second);
        assert_eq!(j.insert_release(&W, step, &T, first, 4).unwrap(), None);
        assert!(j.release_rows().unwrap().is_empty());
        assert!(j.load_calls().unwrap().releases.is_empty());
        assert_eq!(j.insert_release(&W, step, &T, second, 5).unwrap(), Some(5));
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.releases.len(), 1);
        assert_eq!((rows.releases[0].marker, rows.releases[0].at), (second, 5));
    }

    /// A settled top-up lock (schema 8, DP1-06): the first record stands,
    /// per wallet, and neither the sweep nor a wallet's removal deletes it.
    #[test]
    fn a_settled_top_up_outlives_the_wallet_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
            panic!("newer schema");
        };
        assert!(j.top_ups_settled(&W).unwrap().is_empty());
        j.settle_top_up(&W, &[7; 32], TopUpSettled::Resolved, 2)
            .unwrap();
        j.settle_top_up(&W, &[7; 32], TopUpSettled::Applied, 3)
            .unwrap();
        j.settle_top_up(&W, &[8; 32], TopUpSettled::Applied, 3)
            .unwrap();
        j.erase_wallet(&W, true).unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 4).unwrap() else {
            panic!("newer schema");
        };
        let mut settled = j.top_ups_settled(&W).unwrap();
        settled.sort_by_key(|(txid, _)| *txid);
        assert_eq!(
            settled,
            vec![
                ([7; 32], TopUpSettled::Resolved),
                ([8; 32], TopUpSettled::Applied)
            ]
        );
        assert!(j.top_ups_settled(&[9; 32]).unwrap().is_empty());
    }

    /// Version 7 → 8 adds `top_up_settled`, empty, and keeps every row.
    #[test]
    fn a_version_7_journal_gains_the_settled_top_ups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
            panic!("newer schema");
        };
        let step = "topup/0-0/funding";
        let marker = j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        j.conn()
            .execute_batch(
                "DROP TABLE top_up_settled; DROP TABLE shielded_redrive;
                 UPDATE meta SET v = 7 WHERE k = 'schema';",
            )
            .unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_eq!(j.load_calls().unwrap().funding[0].seq, marker);
        assert!(j.top_ups_settled(&W).unwrap().is_empty());
        j.settle_top_up(&W, &[7; 32], TopUpSettled::Applied, 4)
            .unwrap();
        assert_eq!(j.top_ups_settled(&W).unwrap().len(), 1);
    }

    /// Version 8 → 9 adds `shielded_redrive`, empty, and keeps every row; a
    /// spend's first record stands, and the erasure of its wallet's rows
    /// keeps it.
    #[test]
    fn a_version_8_journal_gains_the_shielded_redrive_audit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
            panic!("newer schema");
        };
        j.settle_top_up(&W, &[7; 32], TopUpSettled::Applied, 2)
            .unwrap();
        j.conn()
            .execute_batch("DROP TABLE shielded_redrive; UPDATE meta SET v = 8 WHERE k = 'schema';")
            .unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_eq!(j.top_ups_settled(&W).unwrap().len(), 1);
        assert!(j.shielded_redrives(&W).unwrap().is_empty());

        assert!(
            j.record_shielded_redrive(&W, &[2; 32], &[20; 32], 4)
                .unwrap()
        );
        assert!(
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 4)
                .unwrap()
        );
        assert!(
            !j.record_shielded_redrive(&W, &[1; 32], &[11; 32], 5)
                .unwrap(),
            "the first record stands"
        );
        j.erase_wallet(&W, true).unwrap();
        assert_eq!(
            j.shielded_redrives(&W).unwrap(),
            [([1; 32], [10; 32]), ([2; 32], [20; 32])]
        );
        assert!(j.shielded_redrives(&[9; 32]).unwrap().is_empty());
    }

    /// Version 9 → 10 adds the shielded spend markers, empty, and keeps
    /// every row. A marker clears only once all of its nullifiers are seen
    /// spent, a partial set keeping it with its flags; the first marker
    /// stands; one without nullifiers is refused; the wallet's erasure
    /// deletes its markers and no other wallet's.
    #[test]
    fn a_version_9_journal_gains_the_unrecorded_spend_markers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
            panic!("newer schema");
        };
        j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
            .unwrap();
        j.conn()
            .execute_batch(
                "DROP TABLE shielded_unrecorded; DROP TABLE shielded_unrecorded_nullifier;
                 UPDATE meta SET v = 9 WHERE k = 'schema';",
            )
            .unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 3).unwrap() else {
            panic!("newer schema");
        };
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_eq!(j.shielded_redrives(&W).unwrap().len(), 1);
        assert!(j.unrecorded_spends(&W).unwrap().is_empty());
        assert_eq!(j.pragmas().unwrap().synchronous, 2, "written FULL");

        let (a, b) = ([5; 32], [6; 32]);
        assert!(
            j.record_unrecorded_spend(&W, &a, &[50; 32], &[[1; 32], [2; 32]], 4)
                .unwrap()
        );
        assert!(
            !j.record_unrecorded_spend(&W, &a, &[51; 32], &[[3; 32]], 5)
                .unwrap(),
            "the first marker stands"
        );
        assert!(
            j.record_unrecorded_spend(&W, &b, &[60; 32], &[[3; 32]], 4)
                .unwrap()
        );
        assert!(
            j.record_unrecorded_spend(&W, &a, &[50; 32], &[], 4)
                .is_err()
        );
        let other = [9; 32];
        assert!(
            j.record_unrecorded_spend(&other, &a, &[50; 32], &[[1; 32], [2; 32]], 4)
                .unwrap()
        );
        assert_eq!(
            j.unrecorded_spends(&W).unwrap()[0],
            UnrecordedSpend {
                activity: a,
                anchor: [50; 32],
                at: 4,
                nullifiers: vec![([1; 32], false), ([2; 32], false)],
            }
        );

        // A partial set keeps the marker, flagged.
        assert!(
            j.note_spent_nullifiers(&W, &[[1; 32], [7; 32]])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            j.unrecorded_spends(&W).unwrap()[0].nullifiers,
            [([1; 32], true), ([2; 32], false)]
        );
        // The rest clears it, across calls; the other wallet's stays.
        assert_eq!(j.note_spent_nullifiers(&W, &[[2; 32]]).unwrap(), [a]);
        assert_eq!(
            j.unrecorded_spends(&W)
                .unwrap()
                .iter()
                .map(|m| m.activity)
                .collect::<Vec<_>>(),
            [b]
        );
        assert_eq!(j.unrecorded_spends(&other).unwrap().len(), 1);
        assert!(j.note_spent_nullifiers(&W, &[[2; 32]]).unwrap().is_empty());

        j.erase_wallet(&W, true).unwrap();
        assert!(j.unrecorded_spends(&W).unwrap().is_empty());
        assert_eq!(j.unrecorded_spends(&other).unwrap().len(), 1);
        let left: i64 = j
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM shielded_unrecorded_nullifier WHERE wallet = ?1",
                params![&W[..]],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }

    /// A fork hold is marked once: imported again, its marker cleared by a
    /// scan or not, it is skipped. One without nullifiers is refused and
    /// nothing of the call is written.
    #[test]
    fn a_fork_hold_is_marked_once() {
        let j = journal();
        let hold = |st: u8, activity: u8, nullifiers: Vec<[u8; 32]>| ForkHold {
            wallet: W,
            st_hash: [st; 32],
            activity: [activity; 32],
            nullifiers,
        };
        let (a, b) = (
            hold(1, 11, vec![[21; 32]]),
            hold(2, 12, vec![[22; 32], [23; 32]]),
        );
        assert_eq!(j.import_fork_holds(&[a.clone(), b.clone()], 4).unwrap(), 2);
        let marked = j.unrecorded_spends(&W).unwrap();
        assert_eq!(
            marked
                .iter()
                .map(|m| (m.activity, m.anchor))
                .collect::<Vec<_>>(),
            [([11; 32], [0; 32]), ([12; 32], [0; 32])]
        );
        assert_eq!(marked[1].nullifiers, [([22; 32], false), ([23; 32], false)]);
        assert_eq!(j.import_fork_holds(&[a.clone(), b.clone()], 5).unwrap(), 0);
        assert_eq!(
            j.note_spent_nullifiers(&W, &[[21; 32]]).unwrap(),
            [[11; 32]]
        );
        assert_eq!(j.import_fork_holds(&[a.clone(), b], 6).unwrap(), 0);
        assert_eq!(
            j.unrecorded_spends(&W).unwrap().len(),
            1,
            "cleared stays cleared"
        );

        let c = hold(3, 13, vec![[24; 32]]);
        assert!(
            j.import_fork_holds(&[c.clone(), hold(4, 14, vec![])], 7)
                .is_err()
        );
        assert_eq!(j.import_fork_holds(&[c], 8).unwrap(), 1);

        // A marker of the activity standing gains the hold's nullifiers.
        assert!(
            j.record_unrecorded_spend(&W, &[15; 32], &[50; 32], &[[25; 32]], 9)
                .unwrap()
        );
        assert_eq!(
            j.import_fork_holds(&[hold(5, 15, vec![[26; 32]])], 9)
                .unwrap(),
            1
        );
        let standing = (j.unrecorded_spends(&W).unwrap().into_iter())
            .find(|m| m.activity == [15; 32])
            .unwrap();
        assert_eq!(
            (standing.anchor, standing.nullifiers),
            ([50; 32], vec![([25; 32], false), ([26; 32], false)])
        );
        assert!(j.note_spent_nullifiers(&W, &[[25; 32]]).unwrap().is_empty());

        // Nullifiers an artifact's notes have seen spent: marked spent, and a
        // hold of those alone marks nothing.
        let artifact = NewShieldedArtifact {
            source_account: 0,
            activity: [16; 32],
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some([16; 32]),
            kind: Some(ArtifactKind::Transfer),
            anchor: Some([2; 32]),
            identity_id: None,
            selected: vec![[27; 32], [28; 32]],
            published: vec![[27; 32], [28; 32]],
        };
        assert!(j.record_shielded_artifact(&W, &artifact, 10).unwrap());
        assert!(
            j.note_spent_nullifiers(&W, &[[27; 32], [28; 32]])
                .unwrap()
                .is_empty()
        );
        let before = j.unrecorded_spends(&W).unwrap().len();
        assert_eq!(
            j.import_fork_holds(&[hold(6, 16, vec![[27; 32], [28; 32]])], 11)
                .unwrap(),
            0
        );
        assert_eq!(j.unrecorded_spends(&W).unwrap().len(), before);
        assert_eq!(
            j.import_fork_holds(&[hold(7, 17, vec![[27; 32], [29; 32]])], 12)
                .unwrap(),
            1
        );
        let partial = (j.unrecorded_spends(&W).unwrap().into_iter())
            .find(|m| m.activity == [17; 32])
            .unwrap();
        assert_eq!(partial.nullifiers, [([27; 32], true), ([29; 32], false)]);
        assert_eq!(
            j.note_spent_nullifiers(&W, &[[29; 32]]).unwrap(),
            [[17; 32]]
        );
    }

    /// A release (schema 7, review R6-01) is written only against a
    /// standing marker of its step, once per marker; it stands with the
    /// marker and goes with its rows.
    #[test]
    fn a_release_answers_its_marker_once() {
        let j = journal();
        let step = "registration/d/funding";
        assert_eq!(
            j.insert_release(&W, step, &T, 1, 1).unwrap(),
            None,
            "no marker"
        );
        assert!(j.release_rows().unwrap().is_empty());
        let marker = j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        assert_eq!(
            j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap(),
            marker
        );
        assert_eq!(j.insert_release(&W, step, &T, marker, 3).unwrap(), Some(3));
        assert_eq!(
            j.insert_release(&W, step, &T, marker, 4).unwrap(),
            Some(3),
            "the first write's time"
        );
        assert_eq!(j.release_rows().unwrap().len(), 1, "once per marker");
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.releases.len(), 1);
        assert_eq!(rows.releases[0].marker, rows.funding[0].seq);
        assert_eq!(rows.funding[0].seq, marker);
        assert_eq!(
            j.insert_release(&W, "registration/e/funding", &T, marker, 5)
                .unwrap(),
            None,
            "another step's marker does not answer"
        );
        // Superseded (definitely unsent), the marker no longer stands, nor
        // its release.
        j.resolve(&W, &T, Resolution::NotSent, 6).unwrap();
        assert!(j.load_calls().unwrap().releases.is_empty());
    }

    /// A self-spend's conflicts read back as written. One with none is
    /// refused (review Opus O-8a): it could never show the conflict.
    #[test]
    fn a_self_spends_conflicts_round_trip() {
        let j = journal();
        let step = "registration/d/funding";
        j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
        let conflicts = [
            SelfSpendConflict {
                lock: [7; 32],
                input: StoredOutPoint {
                    txid: [6; 32],
                    vout: 0x0102_0304,
                },
            },
            SelfSpendConflict {
                lock: [9; 32],
                input: StoredOutPoint {
                    txid: [8; 32],
                    vout: 0,
                },
            },
        ];
        assert!(
            j.insert_self_spend(&W, step, &T, &[1; 32], &conflicts, 2)
                .unwrap()
        );
        assert!(j.insert_self_spend(&W, step, &T, &[2; 32], &[], 2).is_err());
        let provenance: Vec<_> = j
            .load_calls()
            .unwrap()
            .self_spends
            .into_iter()
            .map(|s| s.provenance)
            .collect();
        assert_eq!(
            provenance,
            vec![SelfSpendProvenance::Conflicts(conflicts.to_vec())]
        );
    }

    const KEY: StoredFundingKey = StoredFundingKey {
        funding_type: 1,
        identity_index: 4,
        account: 0,
    };

    /// A self-spend's one conflict (a lock and the input it takes).
    const CONFLICT: [SelfSpendConflict; 1] = [SelfSpendConflict {
        lock: [7; 32],
        input: StoredOutPoint {
            txid: [6; 32],
            vout: 0,
        },
    }];

    fn calls(j: &DispatchJournal) -> Vec<(String, StoredFundingKey)> {
        j.load_calls()
            .unwrap()
            .funding
            .into_iter()
            .map(|f| (f.step_id, f.key))
            .collect()
    }

    /// A funding marker is its `step_log` marker row and its key, written
    /// together, sharing the marker's `seq`; it stands exactly while the
    /// marker does.
    #[test]
    fn a_funding_marker_stands_and_goes_with_its_step_marker() {
        let j = journal();
        let step = "registration/d/funding";
        j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
        j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        let log = j.step_log().unwrap();
        let funding = j.funding_rows().unwrap();
        assert_eq!(log.len(), 1, "one marker");
        assert_eq!(funding.len(), 1, "one key");
        assert_eq!(funding[0].seq, log[0].seq, "linked by seq");
        assert_eq!(calls(&j), vec![(step.into(), KEY)]);
        // While the marker stands, a later call's other key is not added:
        // the first key recorded under the marker stays.
        let other = StoredFundingKey {
            identity_index: 5,
            ..KEY
        };
        j.insert_funding_step(&W, step, &T, &other, 3).unwrap();
        assert_eq!(calls(&j), vec![(step.into(), KEY)]);
        // NotSent supersedes the marker and its key.
        j.resolve(&W, &T, Resolution::NotSent, 4).unwrap();
        assert!(calls(&j).is_empty());
        assert!(markers(&j).is_empty());
        // A new call of the step: a new marker with its own key.
        j.insert_funding_step(&W, step, &T, &other, 5).unwrap();
        assert_eq!(calls(&j), vec![(step.into(), other)]);
        assert_eq!(j.funding_rows().unwrap().len(), 2, "append-only");
        // A plain marker of the step (never written by the engine for a
        // funding step) carries no key and makes no row stand.
        j.insert_step(&W, "s", &[3; 32], 6).unwrap();
        assert_eq!(calls(&j).len(), 1);
    }

    /// DEC-163: a `Sent` bundle re-appends a funding step's key with its
    /// marker, so the row never stands without either, even after a
    /// `NotSent` row and the compaction took them.
    #[test]
    fn a_sent_bundle_carries_the_funding_marker() {
        let j = journal();
        let step = "topup/i/funding";
        j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
        j.resolve(&W, &T, Resolution::NotSent, 2).unwrap();
        assert_eq!(j.erase_wallet(&W, false).unwrap(), vec![T]);
        assert!(j.funding_rows().unwrap().is_empty(), "compacted with it");
        j.resolve_sent(&W, &T, &[step.into()], &[(step.into(), KEY)], 3)
            .unwrap();
        assert_eq!(markers(&j), vec![(step.into(), T, true)]);
        assert_eq!(calls(&j), vec![(step.into(), KEY)]);
        // A bundle over a standing marker adds nothing.
        j.resolve_sent(&W, &T, &[step.into()], &[(step.into(), KEY)], 4)
            .unwrap();
        assert_eq!(j.funding_rows().unwrap().len(), 1);
        assert_eq!(j.step_log().unwrap().len(), 2);
        // Final: a later NotSent revokes neither.
        j.resolve(&W, &T, Resolution::NotSent, 5).unwrap();
        assert_eq!(calls(&j), vec![(step.into(), KEY)]);
    }

    /// A self-spend is recorded only against a standing marker of its
    /// step, and stands only while that marker does.
    #[test]
    fn a_self_spend_answers_the_marker_standing_when_written() {
        let j = journal();
        let step = "registration/d/funding";
        let (tx1, tx2) = ([5; 32], [6; 32]);
        assert!(
            !j.insert_self_spend(&W, step, &T, &tx1, &CONFLICT, 1)
                .unwrap()
        );
        assert!(j.self_spend_rows().unwrap().is_empty(), "no marker");
        j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        assert!(
            j.insert_self_spend(&W, step, &T, &tx1, &CONFLICT, 3)
                .unwrap()
        );
        assert!(
            j.insert_self_spend(&W, step, &T, &tx1, &CONFLICT, 4)
                .unwrap()
        );
        assert!(
            j.insert_self_spend(&W, step, &T, &tx2, &CONFLICT, 4)
                .unwrap()
        );
        let spends = |j: &DispatchJournal| -> Vec<[u8; 32]> {
            j.load_calls()
                .unwrap()
                .self_spends
                .into_iter()
                .map(|s| s.txid)
                .collect()
        };
        assert_eq!(spends(&j), vec![tx1, tx2], "idempotent per txid");
        // A NotSent row (a later call's definite resolution) supersedes
        // the marker, and the self-spends with it. A new call's marker does not inherit them.
        j.resolve(&W, &T, Resolution::NotSent, 5).unwrap();
        assert!(spends(&j).is_empty());
        assert!(
            !j.insert_self_spend(&W, step, &T, &tx1, &CONFLICT, 6)
                .unwrap()
        );
        j.insert_funding_step(&W, step, &T, &KEY, 7).unwrap();
        assert!(spends(&j).is_empty());
        assert_eq!(j.self_spend_rows().unwrap().len(), 2, "append-only");
        // The compaction takes the side rows exactly with the artifact's.
        j.resolve(&W, &T, Resolution::NotSent, 8).unwrap();
        assert_eq!(j.erase_wallet(&W, false).unwrap(), vec![T]);
        assert!(j.self_spend_rows().unwrap().is_empty());
        assert!(j.funding_rows().unwrap().is_empty());
    }

    /// A signed lock is recorded only against a standing marker of its
    /// step, keeps its inputs in order, and stands only while that marker
    /// does.
    #[test]
    fn a_signed_lock_answers_the_marker_standing_when_written() {
        let j = journal();
        let step = "registration/d/funding";
        let inputs = [
            StoredOutPoint {
                txid: [8; 32],
                vout: 7,
            },
            StoredOutPoint {
                txid: [9; 32],
                vout: u32::MAX,
            },
        ];
        let (tx1, tx2) = ([5; 32], [6; 32]);
        assert!(
            !j.insert_signed_lock(&W, step, &T, &tx1, &inputs, 1)
                .unwrap()
        );
        assert!(j.signed_lock_rows().unwrap().is_empty(), "no marker");
        assert!(j.insert_signed_lock(&W, step, &T, &tx1, &[], 1).is_err());
        j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        assert!(
            j.insert_signed_lock(&W, step, &T, &tx1, &inputs, 3)
                .unwrap()
        );
        assert!(
            j.insert_signed_lock(&W, step, &T, &tx1, &inputs, 4)
                .unwrap()
        );
        assert!(
            j.insert_signed_lock(&W, step, &T, &tx2, &inputs[..1], 4)
                .unwrap()
        );
        let locks = j.load_calls().unwrap().signed_locks;
        assert_eq!(locks.len(), 2, "idempotent per txid");
        assert_eq!((locks[0].txid, &locks[0].inputs[..]), (tx1, &inputs[..]));
        assert_eq!((locks[1].txid, &locks[1].inputs[..]), (tx2, &inputs[..1]));
        // A NotSent row supersedes the marker, and the locks with it; a new
        // marker does not inherit them.
        j.resolve(&W, &T, Resolution::NotSent, 5).unwrap();
        assert!(j.load_calls().unwrap().signed_locks.is_empty());
        j.insert_funding_step(&W, step, &T, &KEY, 6).unwrap();
        assert!(j.load_calls().unwrap().signed_locks.is_empty());
        assert_eq!(j.signed_lock_rows().unwrap().len(), 2, "append-only");
        j.resolve(&W, &T, Resolution::NotSent, 7).unwrap();
        assert_eq!(j.erase_wallet(&W, false).unwrap(), vec![T]);
        assert!(j.signed_lock_rows().unwrap().is_empty());
    }

    /// A step funded again after a lock that was never sent has the second
    /// lock only, also once its `Sent` row makes every marker stand.
    #[test]
    fn a_step_funded_again_keeps_the_last_lock_only() {
        let j = journal();
        let step = "registration/d/funding";
        let input = [StoredOutPoint {
            txid: [8; 32],
            vout: 0,
        }];
        for (n, end) in [(1, Resolution::NotSent), (2, Resolution::Sent)] {
            j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
            j.insert_signed_lock(&W, step, &T, &[n; 32], &input, 1)
                .unwrap();
            j.resolve(&W, &T, end, 1).unwrap();
        }
        let locks = j.load_calls().unwrap().signed_locks;
        assert_eq!(locks.iter().map(|l| l.txid).collect::<Vec<_>>(), [[2; 32]]);
    }

    /// A `Sent` row keeps the step's signed locks standing.
    #[test]
    fn a_sent_row_keeps_the_signed_locks() {
        let j = journal();
        let step = "registration/d/funding";
        let inputs = [StoredOutPoint {
            txid: [8; 32],
            vout: 0,
        }];
        j.insert_funding_step(&W, step, &T, &KEY, 1).unwrap();
        assert!(
            j.insert_signed_lock(&W, step, &T, &[5; 32], &inputs, 2)
                .unwrap()
        );
        j.resolve_sent(&W, &T, &[step.to_owned()], &[], 3).unwrap();
        j.resolve(&W, &T, Resolution::NotSent, 4).unwrap();
        assert_eq!(j.load_calls().unwrap().signed_locks.len(), 1);
    }

    /// The sweep never takes a standing funding marker or its self-spend.
    #[test]
    fn the_sweep_keeps_a_standing_funding_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let open = |now| match DispatchJournal::open(&path, now).unwrap() {
            JournalOpen::Ready(j) => j,
            JournalOpen::NewerSchema(v) => panic!("newer schema {v}"),
        };
        let j = open(1);
        let (kept, gone) = ([7; 32], [8; 32]);
        for a in [kept, gone] {
            j.insert_funding_step(&W, "s/funding", &a, &KEY, 1).unwrap();
            assert!(
                j.insert_self_spend(&W, "s/funding", &a, &[1; 32], &CONFLICT, 1)
                    .unwrap()
            );
        }
        j.resolve(&W, &gone, Resolution::NotSent, 2).unwrap();
        drop(j);
        let j = open(2);
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.funding.len(), 1);
        assert_eq!(rows.funding[0].artifact, kept);
        assert_eq!(rows.self_spends.len(), 1);
        assert!(j.funding_rows().unwrap().iter().all(|f| f.artifact == kept));
        assert!(
            j.self_spend_rows()
                .unwrap()
                .iter()
                .all(|f| f.artifact == kept)
        );
    }

    /// A tombstone (DP1-02 PA-3, review OD-06) is written only against a
    /// standing marker of its step, once per marker, and stands with it:
    /// it outlives a reopen's sweep and a wallet's removal, as the marker
    /// and the signed locks it answers do.
    #[test]
    fn a_tombstone_answers_its_marker_and_outlives_the_sweep_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let open = |now| match DispatchJournal::open(&path, now).unwrap() {
            JournalOpen::Ready(j) => j,
            JournalOpen::NewerSchema(v) => panic!("newer schema {v}"),
        };
        let step = "registration/d/funding";
        let j = open(1);
        assert!(
            !j.insert_tombstone(&W, step, &T, &[5; 32], 1).unwrap(),
            "no marker"
        );
        j.insert_funding_step(&W, step, &T, &KEY, 2).unwrap();
        let input = StoredOutPoint {
            txid: [6; 32],
            vout: 0,
        };
        assert!(
            j.insert_signed_lock(&W, step, &T, &[7; 32], &[input], 3)
                .unwrap()
        );
        assert!(
            j.insert_self_spend(&W, step, &T, &[5; 32], &CONFLICT, 4)
                .unwrap()
        );
        assert!(j.insert_tombstone(&W, step, &T, &[5; 32], 5).unwrap());
        assert!(j.insert_tombstone(&W, step, &T, &[9; 32], 6).unwrap());
        assert_eq!(j.tombstone_rows().unwrap().len(), 1, "once per marker");
        drop(j);
        let j = open(7);
        assert!(j.erase_wallet(&W, true).unwrap().is_empty());
        drop(j);
        let j = open(8);
        let rows = j.load_calls().unwrap();
        assert_eq!(rows.tombstones.len(), 1);
        assert_eq!(rows.tombstones[0].self_spend, [5; 32]);
        assert_eq!(rows.tombstones[0].marker, rows.funding[0].seq);
        assert_eq!(rows.signed_locks.len(), 1);
        assert!(rows.funding[0].durable_record);
    }

    #[test]
    fn seeding_writes_prefence_and_the_mark_once() {
        let j = journal();
        j.register(&W, &T, &L1, &P, b"p", 1).unwrap();
        j.mark_dispatching(&W, &T, 1).unwrap();
        assert!(!j.is_seeded(&W).unwrap());
        j.seed_wallet(&W, &[(T, b"x".to_vec()), ([9; 32], b"y".to_vec())], 2)
            .unwrap();
        assert!(j.is_seeded(&W).unwrap());
        let (rows, _) = j.load().unwrap();
        let state = |t: [u8; 32]| rows.iter().find(|r| r.txid == t).unwrap().state;
        assert_eq!(state(T), DiskState::Dispatching, "an existing row is kept");
        assert_eq!(state([9; 32]), DiskState::PreFence);
    }

    #[test]
    fn erase_removes_one_wallet_only() {
        let j = journal();
        let other = [7; 32];
        for w in [W, other] {
            j.register(&w, &T, &L1, &P, b"p", 1).unwrap();
            j.insert_step(&w, "s", &T, 1).unwrap();
            j.seed_wallet(&w, &[], 1).unwrap();
        }
        j.resolve(&W, &T, Resolution::NotSent, 2).unwrap();
        assert_eq!(j.erase_wallet(&W, true).unwrap(), vec![T]);
        let (rows, steps) = j.load().unwrap();
        assert!(rows.iter().all(|r| r.wallet == other) && rows.len() == 1);
        assert!(steps.iter().all(|s| s.wallet == other) && steps.len() == 1);
        assert!(!j.is_seeded(&W).unwrap());
        assert!(j.is_seeded(&other).unwrap());
    }

    /// DEC-160: a removal keeps every artifact with a standing marker or a
    /// final row, whole, and erases only the rest.
    #[test]
    fn erase_keeps_the_evidence_of_anything_possibly_sent() {
        let j = journal();
        let (out, settled, seen, maybe, kept) = ([1; 32], [2; 32], [3; 32], [4; 32], [5; 32]);
        for a in [out, settled, seen, maybe] {
            j.insert_step(&W, "s", &a, 1).unwrap();
        }
        for a in [settled, seen] {
            j.resolve(&W, &a, Resolution::NotSent, 2).unwrap();
        }
        j.resolve(&W, &seen, Resolution::Sent, 3).unwrap();
        j.resolve(&W, &maybe, Resolution::MaybeSent, 3).unwrap();
        j.register(&W, &kept, &L1, &P, b"p", 1).unwrap();
        assert_eq!(j.erase_wallet(&W, false).unwrap(), vec![settled]);
        let log = j.step_log().unwrap();
        assert!(log.iter().all(|r| r.artifact != settled));
        assert_eq!(log.len(), 6, "out, seen and maybe keep every row");
        let stands: Vec<[u8; 32]> = markers(&j).into_iter().map(|(_, a, _)| a).collect();
        assert_eq!(stands, vec![out, seen, maybe]);
        assert_eq!(j.load().unwrap().0.len(), 1, "no dispatch erase asked");
        assert!(j.erase_wallet(&W, false).unwrap().is_empty(), "idempotent");
    }

    /// The SQL predicate (`COMPACTABLE`, used by the sweep and the removal)
    /// and the Rust one (`compactable`, over `standing`) agree on random
    /// logs, including orders the write API would not produce; and so do
    /// their deletes of the Mode B rows (`compact` and
    /// `compact_in_memory`), orphans included.
    #[test]
    fn the_sql_and_rust_compaction_predicates_agree() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..300 {
            let j = journal();
            let rows = next(12);
            for _ in 0..rows {
                let (w, a) = ([next(2) as u8; 32], [next(3) as u8; 32]);
                let kind = next(4) as i64;
                let step = (kind == 0).then(|| format!("s{}", next(2)));
                j.conn()
                    .execute(
                        "INSERT INTO step_log (wallet, artifact, kind, step_id, at) VALUES (?1, ?2, ?3, ?4, 0)",
                        params![&w[..], &a[..], kind, step],
                    )
                    .unwrap();
            }
            let log = j.step_log().unwrap();
            // Side rows: linked to a marker, or orphans of any pair.
            for r in &log {
                if let StepEvent::Marked(step) = &r.event
                    && next(2) == 0
                {
                    j.conn()
                        .execute(
                            "INSERT INTO funding_marker (seq, wallet, step_id, artifact, funding_type, identity_index, account, at)
                             VALUES (?1, ?2, ?3, ?4, 0, 0, 0, 0)",
                            params![r.seq as i64, &r.wallet[..], step, &r.artifact[..]],
                        )
                        .unwrap();
                }
            }
            for n in 0..next(4) {
                let (w, a) = ([next(2) as u8; 32], [next(3) as u8; 32]);
                j.conn()
                    .execute(
                        "INSERT INTO funding_marker (seq, wallet, step_id, artifact, funding_type, identity_index, account, at)
                         VALUES (?1, ?2, 's0', ?3, 0, 0, 0, 0)",
                        params![1000 + n as i64, &w[..], &a[..]],
                    )
                    .unwrap();
                j.conn()
                    .execute(
                        "INSERT INTO self_spend (wallet, step_id, artifact, txid, marker, at)
                         VALUES (?1, 's0', ?2, ?3, ?4, 0)",
                        params![&w[..], &a[..], &[n as u8; 32][..], next(13) as i64],
                    )
                    .unwrap();
                let (w, a) = ([next(2) as u8; 32], [next(3) as u8; 32]);
                j.conn()
                    .execute(
                        "INSERT INTO signed_lock (wallet, step_id, artifact, txid, inputs, marker, at)
                         VALUES (?1, 's0', ?2, ?3, ?4, ?5, 0)",
                        params![&w[..], &a[..], &[n as u8; 32][..], &[0u8; 36][..], next(13) as i64],
                    )
                    .unwrap();
                let (w, a) = ([next(2) as u8; 32], [next(3) as u8; 32]);
                j.conn()
                    .execute(
                        "INSERT INTO funding_tombstone (wallet, step_id, artifact, self_spend, marker, at)
                         VALUES (?1, 's0', ?2, ?3, ?4, 0)",
                        params![&w[..], &a[..], &[n as u8; 32][..], 2000 + n as i64],
                    )
                    .unwrap();
                let (w, a) = ([next(2) as u8; 32], [next(3) as u8; 32]);
                j.conn()
                    .execute(
                        "INSERT INTO funding_release (wallet, step_id, artifact, marker, at)
                         VALUES (?1, 's0', ?2, ?3, 0)",
                        params![&w[..], &a[..], 3000 + n as i64],
                    )
                    .unwrap();
            }
            let (mut funding, mut spends, mut locks) = (
                j.funding_rows().unwrap(),
                j.self_spend_rows().unwrap(),
                j.signed_lock_rows().unwrap(),
            );
            let mut tombstones = j.tombstone_rows().unwrap();
            let mut releases = j.release_rows().unwrap();
            let mut mem_log = log.clone();
            let mut want: Vec<_> = compactable(&log).into_iter().collect();
            want.sort();
            let side = SideRows {
                funding: &mut funding,
                self_spends: &mut spends,
                signed_locks: &mut locks,
                tombstones: &mut tombstones,
                releases: &mut releases,
            };
            let mem = compact_in_memory(&mut mem_log, side, None);
            assert_eq!(mem.into_iter().collect::<Vec<_>>(), want);
            let mut got = compact(&j.conn(), None).unwrap();
            got.sort();
            assert_eq!(got, want, "{log:?}");
            let left = j.step_log().unwrap();
            assert_eq!(left, mem_log);
            assert_eq!(j.funding_rows().unwrap(), funding, "{log:?}");
            assert_eq!(j.self_spend_rows().unwrap(), spends, "{log:?}");
            assert_eq!(j.signed_lock_rows().unwrap(), locks, "{log:?}");
            assert_eq!(j.tombstone_rows().unwrap(), tombstones, "{log:?}");
            assert_eq!(j.release_rows().unwrap(), releases, "{log:?}");
            assert_eq!(
                standing(&left),
                standing(&log),
                "compaction keeps the reading"
            );
            assert!(compactable(&left).is_empty());
        }
    }

    #[test]
    fn pragmas_are_full_and_secure_delete_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 1).unwrap() else {
            panic!("newer schema");
        };
        let p = j.pragmas().unwrap();
        assert_eq!(p.journal_mode, "wal");
        assert_eq!(p.synchronous, 2, "FULL");
        assert_eq!(p.secure_delete, 1);
        if cfg!(target_vendor = "apple") {
            assert_eq!(p.fullfsync, 1);
        }
        // Reopening keeps the rows.
        j.register(&W, &T, &L1, &P, b"p", 1).unwrap();
        drop(j);
        let JournalOpen::Ready(j) = DispatchJournal::open(&path, 2).unwrap() else {
            panic!("newer schema");
        };
        assert_eq!(j.load().unwrap().0.len(), 1);
    }

    #[test]
    fn a_newer_schema_is_reported_not_failed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        drop(DispatchJournal::open(&path, 1).unwrap());
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE meta SET v = 99 WHERE k = 'schema'", [])
            .unwrap();
        match DispatchJournal::open(&path, 2).unwrap() {
            JournalOpen::NewerSchema(v) => assert_eq!(v, 99),
            JournalOpen::Ready(_) => panic!("opened a newer schema"),
        }
    }

    /// A journal at `path` as schema 10 left it: the artifacts' tables
    /// absent, `meta.schema` 10.
    fn as_schema_10(path: &Path) {
        Connection::open(path)
            .unwrap()
            .execute_batch(
                "DROP TABLE shielded_artifact; DROP TABLE shielded_artifact_note;
                 DROP TABLE shielded_artifact_published;
                 UPDATE meta SET v = 10 WHERE k = 'schema';",
            )
            .unwrap();
    }

    fn ready(path: &Path, now: u64) -> DispatchJournal {
        match DispatchJournal::open(path, now).unwrap() {
            JournalOpen::Ready(j) => j,
            JournalOpen::NewerSchema(v) => panic!("newer schema {v}"),
        }
    }

    /// Every row of the 0.1 tables, as stored.
    fn v10_rows(j: &DispatchJournal) -> Vec<Vec<rusqlite::types::Value>> {
        let conn = j.conn();
        let mut out = Vec::new();
        for table in [
            "shielded_redrive",
            "shielded_unrecorded",
            "shielded_unrecorded_nullifier",
        ] {
            let mut stmt = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2, 3"))
                .unwrap();
            let n = stmt.column_count();
            let rows = stmt
                .query_map([], |r| {
                    let mut row = vec![rusqlite::types::Value::Text(table.into())];
                    for i in 0..n {
                        row.push(r.get(i)?);
                    }
                    Ok(row)
                })
                .unwrap();
            out.extend(rows.map(|r| r.unwrap()));
        }
        out
    }

    /// Every row of the artifacts' tables, as stored.
    fn all_artifact_rows(j: &DispatchJournal) -> Vec<Vec<rusqlite::types::Value>> {
        let conn = j.conn();
        let mut out = Vec::new();
        for table in [
            "shielded_artifact",
            "shielded_artifact_note",
            "shielded_artifact_published",
        ] {
            let mut stmt = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2, 3"))
                .unwrap();
            let n = stmt.column_count();
            let rows = stmt
                .query_map([], |r| (0..n).map(|i| r.get(i)).collect())
                .unwrap();
            out.extend(rows.map(|r| r.unwrap()));
        }
        out
    }

    fn dispatched(activity: [u8; 32], st_hash: [u8; 32]) -> NewShieldedArtifact {
        NewShieldedArtifact {
            source_account: 0,
            activity,
            origin: ArtifactOrigin::Dispatched,
            st_hash: Some(st_hash),
            kind: Some(ArtifactKind::Transfer),
            anchor: Some([2; 32]),
            identity_id: None,
            selected: vec![[3; 32]],
            published: vec![[3; 32], [4; 32]],
        }
    }

    fn constraint_violation(r: rusqlite::Result<usize>, what: &str) {
        match r {
            Err(rusqlite::Error::SqliteFailure(e, _)) => {
                assert_eq!(e.code, rusqlite::ErrorCode::ConstraintViolation, "{what}")
            }
            other => panic!("{what}: not refused by the table: {other:?}"),
        }
    }

    fn artifact_count(j: &DispatchJournal) -> [i64; 3] {
        let conn = j.conn();
        [
            "shielded_artifact",
            "shielded_artifact_note",
            "shielded_artifact_published",
        ]
        .map(|table| {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        })
    }

    fn statuses(j: &DispatchJournal, wallet: &[u8; 32]) -> Vec<([u8; 32], ArtifactStatus)> {
        (j.all_shielded_artifacts(wallet).unwrap().into_iter())
            .map(|a| (a.activity, a.status))
            .collect()
    }

    /// Schema 10 → 11 imports every redrive row with its transition as
    /// `st_hash` and every marker with its anchor and nullifiers and no
    /// `st_hash`, unclassified; read against a wallet set that knows their
    /// wallets, each is unresolved, a marker as unrecorded. The 0.1 tables
    /// keep every row as it was.
    #[test]
    fn schema10_journal_imports_redrive_rows_and_markers_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let other = [9; 32];
        let before = {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_shielded_redrive(&W, &[2; 32], &[20; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&W, &[3; 32], &[30; 32], &[[31; 32], [32; 32]], 3)
                .unwrap();
            j.note_spent_nullifiers(&W, &[[31; 32]]).unwrap();
            // A spend in both tables.
            j.record_shielded_redrive(&W, &[4; 32], &[40; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&W, &[4; 32], &[41; 32], &[[42; 32]], 3)
                .unwrap();
            j.record_unrecorded_spend(&other, &[5; 32], &[50; 32], &[[51; 32]], 3)
                .unwrap();
            j.insert_step(&W, "s", &T, 3).unwrap();
            v10_rows(&j)
        };
        as_schema_10(&path);

        let j = ready(&path, 4);
        let schema: i64 = j
            .conn()
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(schema, 13);
        assert_eq!(v10_rows(&j), before, "the 0.1 tables are unchanged");
        assert_eq!(
            j.load().unwrap().1.len(),
            1,
            "the other tables keep their rows"
        );
        assert!(
            (j.all_shielded_artifacts(&W).unwrap().iter())
                .all(|a| a.status == ArtifactStatus::Unclassified)
        );
        assert!(
            j.holds_shielded_artifacts(&W).unwrap(),
            "unclassified holds"
        );

        let read = j.classify_shielded_imports(|_| true).unwrap();
        assert_eq!(
            read,
            ImportsClassified {
                unresolved: 5,
                archived: 0
            }
        );
        let redrive = |activity: [u8; 32], st_hash: [u8; 32]| ShieldedArtifact {
            source_account: 0,
            activity,
            origin: ArtifactOrigin::ImportedRedrive,
            st_hash: Some(st_hash),
            kind: None,
            anchor: None,
            identity_id: None,
            status: ArtifactStatus::Unresolved { unrecorded: false },
            disposition: None,
            acked: false,
            at: 2,
            selected: Vec::new(),
            published: Vec::new(),
        };
        assert_eq!(
            j.shielded_artifacts(&W).unwrap(),
            vec![
                redrive([1; 32], [10; 32]),
                redrive([2; 32], [20; 32]),
                ShieldedArtifact {
                    source_account: 0,
                    activity: [3; 32],
                    origin: ArtifactOrigin::ImportedMarker,
                    st_hash: None,
                    kind: None,
                    anchor: Some([30; 32]),
                    identity_id: None,
                    status: ArtifactStatus::Unresolved { unrecorded: true },
                    disposition: None,
                    acked: false,
                    at: 3,
                    selected: vec![([31; 32], true), ([32; 32], false)],
                    published: Vec::new(),
                },
                ShieldedArtifact {
                    anchor: Some([41; 32]),
                    selected: vec![([42; 32], false)],
                    ..redrive([4; 32], [40; 32])
                },
            ]
        );
        assert_eq!(
            statuses(&j, &other),
            [([5; 32], ArtifactStatus::Unresolved { unrecorded: true })]
        );
        assert_eq!(
            j.shielded_artifact_nullifiers(&W).unwrap(),
            BTreeSet::from([[31; 32], [32; 32], [42; 32]])
        );
        assert_eq!(v10_rows(&j), before, "classifying writes no 0.1 row");
    }

    /// A wallet purged under schema 10 keeps its redrive rows (its markers
    /// went with it); imported and read with the wallet gone, they are
    /// archived: not shown, not holding the wallet, reserving no note. An
    /// unknown wallet's marker is archived the same way.
    #[test]
    fn purge_then_import_archives_the_orphan() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let (gone, kept) = ([7; 32], W);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&gone, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&gone, &[2; 32], &[20; 32], &[[21; 32]], 2)
                .unwrap();
            j.record_unrecorded_spend(&[8; 32], &[3; 32], &[30; 32], &[[31; 32]], 2)
                .unwrap();
            j.record_shielded_redrive(&kept, &[4; 32], &[40; 32], 2)
                .unwrap();
            j.erase_wallet(&gone, true).unwrap();
            assert!(j.unrecorded_spends(&gone).unwrap().is_empty());
            assert_eq!(j.shielded_redrives(&gone).unwrap().len(), 1);
        }
        as_schema_10(&path);
        let j = ready(&path, 3);
        let read = j.classify_shielded_imports(|w| *w == kept).unwrap();
        assert_eq!(
            read,
            ImportsClassified {
                unresolved: 1,
                archived: 2
            }
        );
        assert_eq!(statuses(&j, &gone), [([1; 32], ArtifactStatus::Archived)]);
        assert_eq!(
            statuses(&j, &[8; 32]),
            [([3; 32], ArtifactStatus::Archived)]
        );
        for wallet in [gone, [8; 32]] {
            assert!(
                j.shielded_artifacts(&wallet).unwrap().is_empty(),
                "never shown"
            );
            assert!(
                !j.holds_shielded_artifacts(&wallet).unwrap(),
                "never gating"
            );
            assert!(
                j.shielded_artifact_nullifiers(&wallet).unwrap().is_empty(),
                "reserves nothing"
            );
        }
        assert_eq!(
            j.all_shielded_artifacts(&[8; 32]).unwrap()[0].selected,
            [([31; 32], false)]
        );
        assert_eq!(
            statuses(&j, &kept),
            [([4; 32], ArtifactStatus::Unresolved { unrecorded: false })]
        );
        assert!(j.holds_shielded_artifacts(&kept).unwrap());
    }

    /// An archived row stays archived once its wallet's id is known again
    /// (a restore of the same wallet), in this session and at every later
    /// open: classification never reads a classified row again.
    #[test]
    fn restore_of_the_same_id_after_import_keeps_it_archived() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&W, &[2; 32], &[20; 32], &[[21; 32]], 2)
                .unwrap();
        }
        as_schema_10(&path);
        {
            let j = ready(&path, 3);
            j.classify_shielded_imports(|_| false).unwrap();
            assert_eq!(
                j.classify_shielded_imports(|_| true).unwrap(),
                ImportsClassified::default()
            );
        }
        let j = ready(&path, 4);
        assert_eq!(
            j.classify_shielded_imports(|_| true).unwrap(),
            ImportsClassified::default()
        );
        assert_eq!(
            statuses(&j, &W),
            [
                ([1; 32], ArtifactStatus::Archived),
                ([2; 32], ArtifactStatus::Archived)
            ]
        );
        assert!(j.shielded_artifacts(&W).unwrap().is_empty());
        assert!(!j.holds_shielded_artifacts(&W).unwrap());
        assert!(j.shielded_artifact_nullifiers(&W).unwrap().is_empty());
    }

    /// Only an imported marker may lack an `st_hash`: the writer refuses
    /// any other before writing, and the table's CHECK refuses one written
    /// around the writer.
    #[test]
    fn a_new_artifact_without_st_hash_is_refused() {
        let j = journal();
        let artifact = |origin, st_hash| NewShieldedArtifact {
            source_account: 0,
            activity: [1; 32],
            origin,
            st_hash,
            kind: Some(ArtifactKind::Transfer),
            anchor: Some([2; 32]),
            identity_id: None,
            selected: vec![[3; 32]],
            published: vec![[3; 32], [4; 32]],
        };
        for origin in [ArtifactOrigin::Dispatched, ArtifactOrigin::ImportedRedrive] {
            match j.record_shielded_artifact(&W, &artifact(origin, None), 1) {
                Err(AppDbError::Corrupt(e)) => assert!(e.contains("no st_hash"), "{e}"),
                other => panic!("not refused by the writer: {other:?}"),
            }
        }
        assert_eq!(artifact_count(&j), [0, 0, 0], "nothing written");

        for origin in ["dispatched", "imported_redrive"] {
            let raw = j.conn().execute(
                "INSERT INTO shielded_artifact (wallet, activity, origin, kind, anchor, status, at) \
                 VALUES (?1, ?2, ?3, 'transfer', ?4, 'registered', 1)",
                params![&W[..], &[1u8; 32][..], origin, &[2u8; 32][..]],
            );
            match raw {
                Err(rusqlite::Error::SqliteFailure(e, _)) => {
                    assert_eq!(e.code, rusqlite::ErrorCode::ConstraintViolation)
                }
                other => panic!("{origin} without st_hash not refused by the table: {other:?}"),
            }
        }
        assert_eq!(artifact_count(&j), [0, 0, 0]);

        assert!(
            j.record_shielded_artifact(&W, &artifact(ArtifactOrigin::ImportedMarker, None), 1)
                .unwrap()
        );
        assert!(
            j.record_shielded_artifact(
                &[9; 32],
                &artifact(ArtifactOrigin::Dispatched, Some([5; 32])),
                2
            )
            .unwrap()
        );
        assert!(
            !j.record_shielded_artifact(
                &[9; 32],
                &artifact(ArtifactOrigin::Dispatched, Some([5; 32])),
                3
            )
            .unwrap(),
            "the same record again"
        );
        let a = &j.shielded_artifacts(&[9; 32]).unwrap()[0];
        assert_eq!(
            (a.origin, a.st_hash, a.status, a.kind),
            (
                ArtifactOrigin::Dispatched,
                Some([5; 32]),
                ArtifactStatus::Registered,
                Some(ArtifactKind::Transfer)
            )
        );
        assert_eq!(
            (a.selected.clone(), a.published.clone()),
            (vec![([3; 32], false)], vec![[3; 32], [4; 32]])
        );
        assert_eq!(
            j.shielded_artifacts(&W).unwrap()[0].status,
            ArtifactStatus::Unclassified
        );
    }

    /// A build of schema 10 reads a newer journal as newer and leaves it
    /// as it was.
    #[test]
    fn a_newer_journal_reads_newer_schema_in_a_v10_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
        }
        as_schema_10(&path);
        let (v10, artifacts) = {
            let j = ready(&path, 3);
            (v10_rows(&j), all_artifact_rows(&j))
        };
        match DispatchJournal::open_as_schema(&path, 4, 10).unwrap() {
            JournalOpen::NewerSchema(v) => assert_eq!(v, DISPATCH_SCHEMA),
            JournalOpen::Ready(_) => panic!("a schema 10 build opened a newer journal"),
        }
        let j = ready(&path, 5);
        assert_eq!(artifact_count(&j), [1, 0, 0]);
        assert_eq!(statuses(&j, &W), [([1; 32], ArtifactStatus::Unclassified)]);
        assert_eq!(v10_rows(&j), v10);
        assert_eq!(all_artifact_rows(&j), artifacts);
    }

    /// The import runs once, in the 10 → 11 step: a later open imports
    /// nothing, not even 0.1 rows written since, and changes no artifact.
    #[test]
    fn the_import_runs_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&W, &[2; 32], &[20; 32], &[[21; 32], [22; 32]], 2)
                .unwrap();
        }
        as_schema_10(&path);
        let (counts, artifacts) = {
            let j = ready(&path, 3);
            j.classify_shielded_imports(|_| true).unwrap();
            assert_eq!(artifact_count(&j), [2, 2, 0]);
            j.record_shielded_redrive(&W, &[3; 32], &[30; 32], 4)
                .unwrap();
            j.record_unrecorded_spend(&W, &[4; 32], &[40; 32], &[[41; 32]], 4)
                .unwrap();
            (artifact_count(&j), j.all_shielded_artifacts(&W).unwrap())
        };
        for now in [5, 6] {
            let j = ready(&path, now);
            assert_eq!(artifact_count(&j), counts);
            assert_eq!(j.all_shielded_artifacts(&W).unwrap(), artifacts);
        }
    }

    /// A dispatched artifact needs its kind and its anchor: the writer
    /// refuses one without either before writing, and the writer's own
    /// insert, run past that check, fails the table's CHECK instead of
    /// skipping the row.
    #[test]
    fn a_dispatched_artifact_without_kind_or_anchor_is_refused() {
        let j = journal();
        let no_kind = NewShieldedArtifact {
            kind: None,
            ..dispatched([1; 32], [5; 32])
        };
        let no_anchor = NewShieldedArtifact {
            anchor: None,
            ..dispatched([1; 32], [5; 32])
        };
        for artifact in [no_kind, no_anchor] {
            match j.record_shielded_artifact(&W, &artifact, 1) {
                Err(AppDbError::Corrupt(e)) => assert!(e.contains("no kind or no anchor"), "{e}"),
                other => panic!("not refused by the writer: {other:?}"),
            }
        }
        assert_eq!(artifact_count(&j), [0, 0, 0], "nothing written");
        for (kind, anchor, st_hash, what) in [
            (None, Some(&[2u8; 32][..]), Some(&[5u8; 32][..]), "no kind"),
            (Some("transfer"), None, Some(&[5u8; 32][..]), "no anchor"),
            (Some("transfer"), Some(&[2u8; 32][..]), None, "no st_hash"),
        ] {
            constraint_violation(
                j.conn().execute(
                    INSERT_ARTIFACT,
                    params![
                        &W[..],
                        &[1u8; 32][..],
                        "dispatched",
                        st_hash,
                        kind,
                        anchor,
                        None::<Vec<u8>>,
                        "registered",
                        1,
                        0
                    ],
                ),
                what,
            );
        }
        assert_eq!(artifact_count(&j), [0, 0, 0]);
    }

    /// A standing artifact answers a second record of its activity: the
    /// same record is `false`, also with its selected notes permuted or
    /// repeated and after their spent flags advance; any other (hash, kind,
    /// origin, anchor, identity, selected notes, or published nullifiers in
    /// another order or number) is an error, and every stored row stays as
    /// it was.
    #[test]
    fn a_different_record_for_a_standing_artifact_is_refused() {
        let j = journal();
        let first = dispatched([1; 32], [5; 32]);
        let two_notes = NewShieldedArtifact {
            selected: vec![[3; 32], [6; 32]],
            ..dispatched([2; 32], [7; 32])
        };
        let top_up = NewShieldedArtifact {
            kind: Some(ArtifactKind::IdentityTopUp),
            identity_id: Some([8; 32]),
            ..dispatched([3; 32], [9; 32])
        };
        for artifact in [&first, &two_notes, &top_up] {
            assert!(j.record_shielded_artifact(&W, artifact, 1).unwrap());
        }
        let stored = all_artifact_rows(&j);
        let same = [
            first.clone(),
            NewShieldedArtifact {
                selected: vec![[3; 32], [3; 32]],
                ..first.clone()
            },
            NewShieldedArtifact {
                selected: vec![[6; 32], [3; 32]],
                ..two_notes.clone()
            },
            NewShieldedArtifact {
                selected: vec![[6; 32], [3; 32], [6; 32]],
                ..two_notes.clone()
            },
            top_up.clone(),
        ];
        for artifact in &same {
            assert!(
                !j.record_shielded_artifact(&W, artifact, 2).unwrap(),
                "{artifact:?}"
            );
        }
        assert_eq!(
            all_artifact_rows(&j),
            stored,
            "the same record writes nothing"
        );
        let others = [
            ("hash", dispatched([1; 32], [6; 32])),
            (
                "kind",
                NewShieldedArtifact {
                    kind: Some(ArtifactKind::Withdraw),
                    ..first.clone()
                },
            ),
            (
                "origin",
                NewShieldedArtifact {
                    origin: ArtifactOrigin::ImportedRedrive,
                    ..first.clone()
                },
            ),
            (
                "anchor",
                NewShieldedArtifact {
                    anchor: Some([9; 32]),
                    ..first.clone()
                },
            ),
            (
                "identity",
                NewShieldedArtifact {
                    identity_id: Some([9; 32]),
                    ..top_up.clone()
                },
            ),
            (
                "another selected note",
                NewShieldedArtifact {
                    selected: vec![[4; 32]],
                    ..first.clone()
                },
            ),
            (
                "a selected note less",
                NewShieldedArtifact {
                    selected: vec![[3; 32]],
                    ..two_notes.clone()
                },
            ),
            (
                "published reordered",
                NewShieldedArtifact {
                    published: vec![[4; 32], [3; 32]],
                    ..first.clone()
                },
            ),
            (
                "published appended",
                NewShieldedArtifact {
                    published: vec![[3; 32], [4; 32], [5; 32]],
                    ..first.clone()
                },
            ),
            (
                "published removed",
                NewShieldedArtifact {
                    published: vec![[3; 32]],
                    ..first.clone()
                },
            ),
            (
                "published repeated",
                NewShieldedArtifact {
                    published: vec![[3; 32], [4; 32], [4; 32]],
                    ..first.clone()
                },
            ),
        ];
        for (what, other) in &others {
            match j.record_shielded_artifact(&W, other, 3) {
                Err(AppDbError::Corrupt(e)) => assert!(e.contains("another"), "{what}: {e}"),
                r => panic!("{what}: a different record was not refused: {r:?}"),
            }
            assert_eq!(
                all_artifact_rows(&j),
                stored,
                "{what}: the rows are unchanged"
            );
        }

        assert!(
            j.note_spent_nullifiers(&W, &[[3; 32], [6; 32]])
                .unwrap()
                .is_empty()
        );
        assert_ne!(all_artifact_rows(&j), stored, "the flags advanced");
        for artifact in &same {
            assert!(
                !j.record_shielded_artifact(&W, artifact, 4).unwrap(),
                "after the flags: {artifact:?}"
            );
        }
    }

    /// Only a top-up names an identity, and a dispatched top-up must: the
    /// writer refuses any other before writing. An imported top-up may lack
    /// one.
    #[test]
    fn only_a_top_up_names_an_identity() {
        let j = journal();
        let refused = [
            (
                "a transfer with an identity",
                NewShieldedArtifact {
                    identity_id: Some([7; 32]),
                    ..dispatched([1; 32], [5; 32])
                },
            ),
            (
                "an import without a kind, with an identity",
                NewShieldedArtifact {
                    origin: ArtifactOrigin::ImportedRedrive,
                    kind: None,
                    identity_id: Some([7; 32]),
                    ..dispatched([1; 32], [5; 32])
                },
            ),
            (
                "a dispatched top-up without an identity",
                NewShieldedArtifact {
                    kind: Some(ArtifactKind::IdentityTopUp),
                    ..dispatched([1; 32], [5; 32])
                },
            ),
        ];
        for (what, artifact) in &refused {
            match j.record_shielded_artifact(&W, artifact, 1) {
                Err(AppDbError::Corrupt(e)) => assert!(e.contains("identity"), "{what}: {e}"),
                other => panic!("{what}: not refused by the writer: {other:?}"),
            }
            assert_eq!(artifact_count(&j), [0, 0, 0], "{what}: nothing written");
        }
        let imported_top_up = NewShieldedArtifact {
            origin: ArtifactOrigin::ImportedRedrive,
            kind: Some(ArtifactKind::IdentityTopUp),
            ..dispatched([2; 32], [6; 32])
        };
        assert!(j.record_shielded_artifact(&W, &imported_top_up, 2).unwrap());
    }

    /// The disposition CHECK reads no combination as unknown: a kind
    /// without its reason, or a reason without a kind, is refused, and
    /// every pair the library writes is stored.
    #[test]
    fn the_disposition_check_refuses_every_pair_it_does_not_decode() {
        let j = journal();
        j.record_shielded_artifact(&W, &dispatched([1; 32], [5; 32]), 1)
            .unwrap();
        let set = |kind: Option<&str>, reason: Option<&str>| {
            j.conn().execute(
                "UPDATE shielded_artifact SET disposition_kind = ?1, disposition_reason = ?2",
                params![kind, reason],
            )
        };
        for (kind, reason) in [
            (Some("not_executed"), None),
            (Some("unresolved"), None),
            (None, Some("refused")),
            (Some("executed"), Some("refused")),
            (Some("not_executed"), Some("cancelled")),
            (Some("unresolved"), Some("refused")),
            (Some("other"), Some("refused")),
        ] {
            constraint_violation(set(kind, reason), &format!("{kind:?} {reason:?}"));
        }
        let allowed = [
            ("executed", None),
            ("not_executed", Some("refused")),
            ("not_executed", Some("abandoned")),
            ("not_executed", Some("rejected")),
            ("not_executed", Some("pruned")),
            ("unresolved", Some("deserialize_dropped")),
            ("unresolved", Some("purged")),
            ("unresolved", Some("unattributable")),
            ("unresolved", Some("cancelled")),
        ];
        for (kind, reason) in allowed {
            assert_eq!(set(Some(kind), reason).unwrap(), 1, "{kind} {reason:?}");
            assert_eq!(
                j.shielded_artifacts(&W).unwrap()[0].disposition,
                Some((kind.to_owned(), reason.map(str::to_owned)))
            );
        }
        assert_eq!(set(None, None).unwrap(), 1);
    }

    /// A marker's notes keep their `spent` flags through the import, and a
    /// later scan's flags reach the artifact even once the 0.1 marker is
    /// deleted; the artifact stays unresolved (unrecorded). Another wallet's
    /// note with the same nullifier keeps its flag.
    #[test]
    fn a_marker_keeps_its_spent_flags_through_the_import_and_later_scans() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_unrecorded_spend(&W, &[1; 32], &[10; 32], &[[11; 32], [12; 32], [13; 32]], 2)
                .unwrap();
            j.note_spent_nullifiers(&W, &[[11; 32]]).unwrap();
        }
        as_schema_10(&path);
        let j = ready(&path, 3);
        j.classify_shielded_imports(|_| true).unwrap();
        let other = [9; 32];
        let other_artifact = NewShieldedArtifact {
            selected: vec![[12; 32], [13; 32]],
            ..dispatched([2; 32], [5; 32])
        };
        assert!(
            j.record_shielded_artifact(&other, &other_artifact, 3)
                .unwrap()
        );
        let notes = |j: &DispatchJournal| j.all_shielded_artifacts(&W).unwrap()[0].selected.clone();
        let others_notes = |j: &DispatchJournal| {
            let notes = j.all_shielded_artifacts(&other).unwrap()[0]
                .selected
                .clone();
            assert_eq!(
                notes,
                [([12; 32], false), ([13; 32], false)],
                "another wallet's notes keep their flags"
            );
        };
        assert_eq!(
            notes(&j),
            [([11; 32], true), ([12; 32], false), ([13; 32], false)]
        );

        assert!(j.note_spent_nullifiers(&W, &[[12; 32]]).unwrap().is_empty());
        assert_eq!(
            notes(&j),
            [([11; 32], true), ([12; 32], true), ([13; 32], false)]
        );
        others_notes(&j);
        assert_eq!(j.note_spent_nullifiers(&W, &[[13; 32]]).unwrap(), [[1; 32]]);
        others_notes(&j);
        assert!(
            j.unrecorded_spends(&W).unwrap().is_empty(),
            "the 0.1 marker is gone"
        );
        drop(j);
        let j = ready(&path, 4);
        assert_eq!(
            notes(&j),
            [([11; 32], true), ([12; 32], true), ([13; 32], true)]
        );
        others_notes(&j);
        assert_eq!(
            statuses(&j, &W),
            [([1; 32], ArtifactStatus::Unresolved { unrecorded: true })]
        );
        assert!(j.holds_shielded_artifacts(&W).unwrap());
    }

    /// A wallet's removal archives its artifacts, imported or registered:
    /// kept with their notes, they hold nothing for a wallet restored under
    /// the same id, at every later open.
    #[test]
    fn removing_a_wallet_archives_its_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_unrecorded_spend(&W, &[2; 32], &[20; 32], &[[21; 32]], 2)
                .unwrap();
            j.record_shielded_redrive(&[9; 32], &[3; 32], &[30; 32], 2)
                .unwrap();
        }
        as_schema_10(&path);
        let j = ready(&path, 3);
        j.classify_shielded_imports(|_| true).unwrap();
        j.record_shielded_artifact(&W, &dispatched([4; 32], [40; 32]), 4)
            .unwrap();
        assert!(j.holds_shielded_artifacts(&W).unwrap());
        j.erase_wallet(&W, true).unwrap();
        drop(j);
        let j = ready(&path, 5);
        j.classify_shielded_imports(|_| true).unwrap();
        assert_eq!(
            statuses(&j, &W),
            [
                ([1; 32], ArtifactStatus::Archived),
                ([2; 32], ArtifactStatus::Archived),
                ([4; 32], ArtifactStatus::Archived)
            ]
        );
        assert_eq!(
            artifact_count(&j),
            [4, 2, 2],
            "the rows and their notes stay"
        );
        assert!(j.shielded_artifacts(&W).unwrap().is_empty());
        assert!(!j.holds_shielded_artifacts(&W).unwrap());
        assert!(j.shielded_artifact_nullifiers(&W).unwrap().is_empty());
        assert_eq!(
            statuses(&j, &[9; 32]),
            [([3; 32], ArtifactStatus::Unresolved { unrecorded: false })],
            "another wallet's artifacts are untouched"
        );
    }

    /// A top-up keeps its identity.
    #[test]
    fn a_top_up_keeps_its_identity() {
        let j = journal();
        let top_up = NewShieldedArtifact {
            kind: Some(ArtifactKind::IdentityTopUp),
            identity_id: Some([7; 32]),
            ..dispatched([1; 32], [5; 32])
        };
        assert!(j.record_shielded_artifact(&W, &top_up, 1).unwrap());
        let a = &j.shielded_artifacts(&W).unwrap()[0];
        assert_eq!(
            (a.kind, a.identity_id),
            (Some(ArtifactKind::IdentityTopUp), Some([7; 32]))
        );
        assert!(!j.record_shielded_artifact(&W, &top_up, 2).unwrap());
    }

    /// A create keeps the identity its notes make (C-funding F11); a
    /// dispatched one without it, and a transfer naming one, are refused.
    #[test]
    fn a_create_keeps_its_identity() {
        let j = journal();
        let create = NewShieldedArtifact {
            kind: Some(ArtifactKind::IdentityCreate),
            identity_id: Some([8; 32]),
            ..dispatched([2; 32], [6; 32])
        };
        assert!(j.record_shielded_artifact(&W, &create, 1).unwrap());
        let a = &j.shielded_artifacts(&W).unwrap()[0];
        assert_eq!(
            (a.kind, a.identity_id),
            (Some(ArtifactKind::IdentityCreate), Some([8; 32]))
        );
        let nameless = NewShieldedArtifact {
            kind: Some(ArtifactKind::IdentityCreate),
            ..dispatched([3; 32], [7; 32])
        };
        assert!(j.record_shielded_artifact(&W, &nameless, 2).is_err());
        let transfer = NewShieldedArtifact {
            identity_id: Some([9; 32]),
            ..dispatched([4; 32], [8; 32])
        };
        assert!(j.record_shielded_artifact(&W, &transfer, 3).is_err());
    }

    /// A create is marked consumed only while it is an unresolved create of
    /// the wallet; the mark outlives the wallet's removal and stands at
    /// every later open, and a journal of schema 12 from before the table
    /// gains it at its open.
    #[test]
    fn a_consumed_create_mark_outlives_the_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let unresolved = ArtifactStatus::Unresolved { unrecorded: false };
        let create = |activity, st_hash| NewShieldedArtifact {
            kind: Some(ArtifactKind::IdentityCreate),
            identity_id: Some([8; 32]),
            ..dispatched(activity, st_hash)
        };
        {
            let j = ready(&path, 1);
            j.record_shielded_artifact(&W, &create([1; 32], [10; 32]), 1)
                .unwrap();
            j.record_shielded_artifact(&W, &dispatched([2; 32], [20; 32]), 1)
                .unwrap();
            assert!(
                !j.mark_create_consumed(&W, &[10; 32], 2).unwrap(),
                "registered"
            );
            for st_hash in [[10; 32], [20; 32]] {
                j.settle_shielded_artifact(&W, &st_hash, unresolved, None, false)
                    .unwrap();
            }
            assert!(
                !j.mark_create_consumed(&W, &[20; 32], 2).unwrap(),
                "a transfer"
            );
            assert!(
                !j.mark_create_consumed(&[9; 32], &[10; 32], 2).unwrap(),
                "another wallet"
            );
            assert!(j.consumed_creates(&W, &[[10; 32]]).unwrap().is_empty());
            assert!(j.mark_create_consumed(&W, &[10; 32], 3).unwrap());
            assert!(j.mark_create_consumed(&W, &[10; 32], 4).unwrap());
            j.erase_wallet(&W, true).unwrap();
            assert!(
                !j.mark_create_consumed(&W, &[10; 32], 5).unwrap(),
                "archived"
            );
        }
        let j = ready(&path, 6);
        assert_eq!(
            j.consumed_creates(&W, &[[10; 32], [20; 32]]).unwrap(),
            BTreeSet::from([[10; 32]])
        );
        assert!(
            (j.consumed_creates(&[9; 32], &[[10; 32]]).unwrap()).is_empty(),
            "another wallet's"
        );
        drop(j);
        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE shielded_create_consumed")
            .unwrap();
        let j = ready(&path, 7);
        assert!(j.consumed_creates(&W, &[[10; 32]]).unwrap().is_empty());
        j.record_shielded_artifact(&W, &create([3; 32], [30; 32]), 8)
            .unwrap();
        j.settle_shielded_artifact(&W, &[30; 32], unresolved, None, false)
            .unwrap();
        assert!(j.mark_create_consumed(&W, &[30; 32], 8).unwrap());
        assert_eq!(
            j.consumed_creates(&W, &[[30; 32]]).unwrap(),
            BTreeSet::from([[30; 32]])
        );
    }

    #[test]
    fn tip_account_survives_reopen_and_v12_spends_default_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        let old = dispatched([1; 32], [2; 32]);
        let j = ready(&path, 1);
        j.record_shielded_artifact(&W, &old, 2).unwrap();
        drop(j);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "ALTER TABLE shielded_artifact DROP COLUMN source_account;
             UPDATE meta SET v=12 WHERE k='schema';",
            )
            .unwrap();
        let j = ready(&path, 3);
        let mut tip = dispatched([3; 32], [4; 32]);
        tip.source_account = 0x4000_0002;
        j.record_shielded_artifact(&W, &tip, 4).unwrap();
        drop(j);
        assert!(matches!(
            DispatchJournal::open_as_schema(&path, 5, 12).unwrap(),
            JournalOpen::NewerSchema(13)
        ));
        let j = ready(&path, 6);
        let rows = j.shielded_artifacts(&W).unwrap();
        assert_eq!(rows[0].source_account, 0);
        assert_eq!(rows[1].source_account, tip.source_account);
        tip.source_account = 0;
        assert!(j.record_shielded_artifact(&W, &tip, 7).is_err());
    }

    /// A registered artifact holds its wallet and reserves its notes.
    #[test]
    fn a_registered_artifact_holds_its_wallet_and_notes() {
        let j = journal();
        assert!(!j.holds_shielded_artifacts(&W).unwrap());
        j.record_shielded_artifact(&W, &dispatched([1; 32], [5; 32]), 1)
            .unwrap();
        assert_eq!(statuses(&j, &W), [([1; 32], ArtifactStatus::Registered)]);
        assert!(j.holds_shielded_artifacts(&W).unwrap());
        assert_eq!(
            j.shielded_artifact_nullifiers(&W).unwrap(),
            BTreeSet::from([[3; 32]])
        );
    }

    /// A failed classification write leaves every row unclassified (its
    /// transaction rolls back); the next read classifies them.
    #[test]
    fn a_failed_classification_leaves_the_rows_unclassified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_shielded_redrive(&[9; 32], &[2; 32], &[20; 32], 2)
                .unwrap();
        }
        as_schema_10(&path);
        let j = ready(&path, 3);
        crate::fault::arm_fault(&path, crate::fault::Fault::ClassifyWrite);
        assert!(j.classify_shielded_imports(|w| *w == W).is_err());
        assert_eq!(statuses(&j, &W), [([1; 32], ArtifactStatus::Unclassified)]);
        assert_eq!(
            statuses(&j, &[9; 32]),
            [([2; 32], ArtifactStatus::Unclassified)]
        );
        assert_eq!(
            j.classify_shielded_imports(|w| *w == W).unwrap(),
            ImportsClassified {
                unresolved: 1,
                archived: 1
            }
        );
    }

    /// A classification that fails after its first row's write rolls back
    /// whole: every row is still unclassified, also after a reopen, and the
    /// next classification reads them all.
    #[test]
    fn a_classification_failing_after_a_write_leaves_every_row_unclassified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISPATCH_DB_FILE);
        {
            let j = ready(&path, 1);
            j.record_shielded_redrive(&W, &[1; 32], &[10; 32], 2)
                .unwrap();
            j.record_shielded_redrive(&[9; 32], &[2; 32], &[20; 32], 2)
                .unwrap();
        }
        as_schema_10(&path);
        let unclassified = |j: &DispatchJournal| {
            assert_eq!(statuses(j, &W), [([1; 32], ArtifactStatus::Unclassified)]);
            assert_eq!(
                statuses(j, &[9; 32]),
                [([2; 32], ArtifactStatus::Unclassified)]
            );
        };
        let j = ready(&path, 3);
        crate::fault::arm_fault(&path, crate::fault::Fault::ClassifyAfterFirstWrite);
        match j.classify_shielded_imports(|w| *w == W) {
            Err(AppDbError::Corrupt(e)) => assert!(e.contains("after the first"), "{e}"),
            other => panic!("the classification did not fail: {other:?}"),
        }
        unclassified(&j);
        drop(j);
        let j = ready(&path, 4);
        unclassified(&j);
        assert_eq!(
            j.classify_shielded_imports(|w| *w == W).unwrap(),
            ImportsClassified {
                unresolved: 1,
                archived: 1
            }
        );
        assert_eq!(
            statuses(&j, &W),
            [([1; 32], ArtifactStatus::Unresolved { unrecorded: false })]
        );
        assert_eq!(
            statuses(&j, &[9; 32]),
            [([2; 32], ArtifactStatus::Archived)]
        );
    }
}
