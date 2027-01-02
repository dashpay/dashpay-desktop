//! The refusal check: what a wallet.sqlite is, read without writing.

use std::collections::BTreeSet;

use rusqlite::Connection;

use crate::adopters::{Adopters, P9aStatus};
use crate::error::{Result, StoreUpgradeError};
use crate::fork::{self, KNOWN};
use crate::sql::{count_rows, has_column, has_table, map_sqlite, normalize_sql, objects_on};

#[derive(Debug)]
pub(crate) enum Classification {
    NotForked,
    Fork(ForkState),
    Refuse(StoreUpgradeError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForkState {
    /// The fork's own history, without [`fork::GUARD`]. Empty for a store a
    /// 1.0 release created.
    pub versions: BTreeSet<u32>,
    pub stage: Stage,
}

/// How far a file of ours is on its way to upstream's numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// As a release before 1.0 wrote it, or, with
    /// `contacts.external_account_reference` dropped, as a 1.0 release left
    /// it when it stopped before its migrations.
    Before10 { column_present: bool },
    /// As a 1.0 release wrote it.
    Release10,
    /// Converted, and not yet migrated by upstream.
    Converted,
    /// Converted and migrated: [`fork::GUARD`] is still to go.
    Migrated,
}

pub(crate) const REFINERY: &str = "refinery_schema_history";

struct HistoryRow {
    version: i64,
    name: String,
    checksum: String,
}

fn read_history(conn: &Connection, table: &str) -> Result<Vec<HistoryRow>> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT version, name, checksum FROM \"{table}\" ORDER BY version"
        ))
        .map_err(map_sqlite("read history"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(HistoryRow {
                version: r.get(0)?,
                name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                checksum: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .map_err(map_sqlite("read history"))?;
    rows.collect::<rusqlite::Result<_>>()
        .map_err(map_sqlite("read history"))
}

/// A file recorded in the 1.0 releases' numbering, wherever it stops.
fn is_release_1_0_numbering(history: &[HistoryRow]) -> bool {
    let first = &fork::RELEASE_1_0[0];
    (history.iter()).any(|r| r.version == first.version && r.name == first.name)
}

/// The first row of a [`is_release_1_0_numbering`] history that is not
/// exactly what every 1.0 release wrote, or that this build can't renumber.
fn release_1_0_mismatch(history: &[HistoryRow], adopters: &Adopters) -> Option<StoreUpgradeError> {
    let refuse = |version, detail: String| {
        Some(StoreUpgradeError::SchemaHistoryMismatch { version, detail })
    };
    let shared = history.partition_point(|r| r.version <= fork::SHARED_MAX);
    if let Some(refusal) = history_mismatch(&history[..shared], adopters) {
        return Some(refusal);
    }
    if shared as i64 != fork::SHARED_MAX {
        return refuse(shared as i64 + 1, "missing before a later version".into());
    }
    let mut own = history[shared..].iter();
    for want in fork::RELEASE_1_0 {
        match own.next() {
            Some(row) if row.version == want.version => {
                if row.name != want.name || row.checksum != want.checksum {
                    return refuse(row.version, format!("not the released {}", want.name));
                }
            }
            _ => return refuse(want.version, format!("{} is missing", want.name)),
        }
        if let Some(version) = want.upstream
            && adopters.embedded_as(version, want.name).is_none()
        {
            return refuse(version, format!("this build has no {}", want.name));
        }
    }
    own.next()
        .and_then(|row| refuse(row.version, "no released build wrote it".into()))
}

fn mismatch(object: impl Into<String>) -> Classification {
    Classification::Refuse(StoreUpgradeError::ForkStoreShapeMismatch {
        object: object.into(),
    })
}

/// Classify `conn` for this build. Reads only. Every refusal the reconciler
/// can meet is decided here, so a refusal never follows a write.
pub(crate) fn classify(conn: &Connection, adopters: &Adopters) -> Result<Classification> {
    if let P9aStatus::Broken { detail } = &adopters.p9a {
        return Ok(Classification::Refuse(StoreUpgradeError::P9aBroken {
            detail: detail.clone(),
        }));
    }
    let q = map_sqlite("read schema");
    let has_fork = has_table(conn, fork::FORK_HISTORY).map_err(&q)?;
    let has_retired_history = has_table(conn, fork::FORK_HISTORY_RETIRED).map_err(&q)?;
    if !has_table(conn, REFINERY).map_err(&q)? {
        return Ok(if has_fork || has_retired_history {
            mismatch("refinery_schema_history (missing beside the fork history)")
        } else {
            Classification::NotForked
        });
    }
    let history = read_history(conn, REFINERY)?;
    if history
        .iter()
        .any(|r| r.version == 19 && fork::PRE_HISTORY_V19_NAMES.contains(&r.name.as_str()))
    {
        return Ok(Classification::Refuse(StoreUpgradeError::PreHistoryFork));
    }
    let found = history.iter().map(|r| r.version).max().unwrap_or(0);
    let supported = adopters.max_version();
    if found > supported {
        return Ok(Classification::Refuse(StoreUpgradeError::SchemaTooNew {
            found,
            supported,
        }));
    }
    let release_1_0 = is_release_1_0_numbering(&history);
    let refusal = if release_1_0 {
        release_1_0_mismatch(&history, adopters)
    } else {
        history_mismatch(&history, adopters)
    };
    if let Some(refusal) = refusal {
        return Ok(Classification::Refuse(refusal));
    }
    if has_fork && has_retired_history {
        return Ok(mismatch(fork::FORK_HISTORY_RETIRED));
    }
    if !has_fork && !release_1_0 {
        // Upstream's own file. One that stops before the first numbering
        // this app shipped was never one of ours to open.
        return Ok(match found {
            1..fork::UPSTREAM_MIN => {
                Classification::Refuse(StoreUpgradeError::SchemaHistoryMismatch {
                    version: found,
                    detail: "no released build stopped here".into(),
                })
            }
            _ => Classification::NotForked,
        });
    }
    let versions = if has_fork {
        match fork_history(conn, fork::FORK_HISTORY)? {
            Ok(versions) => versions,
            Err(refused) => return Ok(refused),
        }
    } else if has_retired_history {
        match fork_history(conn, fork::FORK_HISTORY_RETIRED)? {
            Ok(versions) => versions,
            Err(refused) => return Ok(refused),
        }
    } else {
        BTreeSet::new()
    };
    let guarded = has_fork && has_guard(conn)?;
    // The guard goes on with the renumbering, and nothing else leaves the
    // table without a version.
    if has_fork
        && if guarded {
            release_1_0
        } else {
            versions.is_empty()
        }
    {
        return Ok(mismatch(fork::FORK_HISTORY));
    }
    if !versions.is_empty() && !version_set_accepted(&versions) {
        return Ok(Classification::Refuse(
            StoreUpgradeError::ForkStoreUnsupported { versions },
        ));
    }
    if guarded && found >= fork::UPSTREAM_MIN {
        // A later build may still have migrations of its own to add.
        if history.len() == adopters.embedded.len()
            && let Some(object) = crate::shapes::check_migrated(conn, &versions, adopters)?
        {
            return Ok(mismatch(object));
        }
        return Ok(Classification::Fork(ForkState {
            versions,
            stage: Stage::Migrated,
        }));
    }
    let before_1_0 = !release_1_0 && found == fork::FORK_REFINERY_MAX;
    if !release_1_0 && !before_1_0 && !(guarded && found == fork::RENUMBERED_MAX) {
        return Ok(Classification::Refuse(
            StoreUpgradeError::SchemaHistoryMismatch {
                version: found,
                detail: "no released build stopped here".into(),
            },
        ));
    }
    if let Some(object) = crate::shapes::check_adopted(adopters)? {
        return Ok(mismatch(object));
    }
    let shape = if before_1_0 {
        crate::shapes::check_before_1_0(conn, &versions)?
    } else {
        crate::shapes::check_release_1_0(conn, &versions)?
    };
    if let Some(object) = shape {
        return Ok(mismatch(object));
    }
    let retired_rows = count_rows(conn, fork::RETIRED_POOL).map_err(&q)?;
    if retired_rows > 0 && adopters.p9a != P9aStatus::Present {
        return Ok(Classification::Refuse(
            StoreUpgradeError::RetiredPoolWithoutAdopter { rows: retired_rows },
        ));
    }
    let stage = if guarded {
        Stage::Converted
    } else if release_1_0 {
        Stage::Release10
    } else {
        Stage::Before10 {
            column_present: has_column(conn, fork::CONTACTS, fork::EXTERNAL_REF).map_err(&q)?,
        }
    };
    Ok(Classification::Fork(ForkState { versions, stage }))
}

fn has_guard(conn: &Connection) -> Result<bool> {
    Ok(read_history(conn, fork::FORK_HISTORY)?
        .iter()
        .any(|r| fork::GUARD.is(r.version, &r.name, &r.checksum)))
}

/// The fork versions `table` ([`fork::FORK_HISTORY`] or its retired name)
/// records, without [`fork::GUARD`], or why the table isn't one of ours.
fn fork_history(
    conn: &Connection,
    table: &'static str,
) -> Result<std::result::Result<BTreeSet<u32>, Classification>> {
    let found = objects_on(conn, table).map_err(map_sqlite("read schema"))?;
    // The rename to the retired name quotes it.
    let sql = |name: &str| normalize_sql(&fork::FORK_HISTORY_SQL.replace(fork::FORK_HISTORY, name));
    let accepted = [sql(table), sql(&format!("\"{table}\""))];
    let index = format!("sqlite_autoindex_{table}_1");
    let known = matches!(&found[..], [(i, name, None), (t, _, Some(sql))]
        if i == "index" && *name == index && t == "table" && accepted.contains(sql));
    if !known {
        return Ok(Err(mismatch(table)));
    }
    let mut versions = BTreeSet::new();
    let mut unknown = None;
    for row in read_history(conn, table)? {
        if fork::GUARD.is(row.version, &row.name, &row.checksum) {
            continue;
        }
        if !(KNOWN.iter()).any(|k| k.is(row.version, &row.name, &row.checksum)) {
            unknown.get_or_insert(row.version);
        }
        if !versions.insert(u32::try_from(row.version).unwrap_or(u32::MAX)) {
            return Ok(Err(mismatch(format!("{table} (duplicate versions)"))));
        }
    }
    // A set no release wrote is named as such before a row of it that isn't.
    Ok(match unknown {
        Some(version) if versions.is_empty() || version_set_accepted(&versions) => {
            Err(mismatch(format!("{table} version {version}")))
        }
        _ => Ok(versions),
    })
}

/// Applied refinery rows must be exactly a prefix `1..=n` of this build's
/// embedded migrations, names and checksums included.
fn history_mismatch(history: &[HistoryRow], adopters: &Adopters) -> Option<StoreUpgradeError> {
    for (i, row) in history.iter().enumerate() {
        let detail = match adopters.embedded.get(i) {
            Some(e) if e.version != row.version => format!("expected version {}", e.version),
            Some(e) if e.name != row.name => format!("name {} is {} here", row.name, e.name),
            Some(e) if e.checksum != row.checksum => "checksum differs from this build's".into(),
            Some(_) => continue,
            None => "not embedded in this build".into(),
        };
        return Some(StoreUpgradeError::SchemaHistoryMismatch {
            version: row.version,
            detail,
        });
    }
    None
}

/// Q78 R4: exactly the published sets. Fork V1's column is dropped (R1) and
/// its table kept; V2's column goes once upstream has migrated; V3's table is
/// kept as found, never written, until P8 adopts its rows (Q93 T1-T4). Files
/// with fork version 4 or 5 were never released and stay refused.
pub(crate) fn version_set_accepted(versions: &BTreeSet<u32>) -> bool {
    fork::published_sets().contains(versions) && versions.iter().all(|v| *v < 4)
}
