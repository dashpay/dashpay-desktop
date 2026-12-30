//! Exact shape checks (Q78 R1a, N1), compared as normalized `sqlite_master`
//! rows (columns, types, NOT NULL, defaults, CHECKs, keys, FKs, indexes,
//! triggers): every object of a 1.0 file, and every fork object of a file
//! from before 1.0.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use rusqlite::Connection;

use crate::adopters::Adopters;
use crate::error::Result;
use crate::fork;
use crate::sql::{SchemaObject, has_table, map_sqlite, normalize_sql, objects_on, table_sql};

/// The schema every 1.0 release creates ([`fork::RELEASE_1_0_SCHEMA`]) and,
/// from it, the shapes of the fork's own objects before 1.0: neither
/// `contacts` nor the rest of `core_instant_locks` changed between them.
struct Reference {
    /// Every object by table, as [`SchemaObject`]s.
    release_1_0: Vec<(String, SchemaObject)>,
    dropped_spends: Vec<SchemaObject>,
    contacts_with_column: Option<String>,
    contacts: Option<String>,
    instant_locks_before_v2: Option<String>,
    instant_locks: Option<String>,
}

fn reference() -> Result<&'static Reference> {
    static REFERENCE: OnceLock<Reference> = OnceLock::new();
    if let Some(built) = REFERENCE.get() {
        return Ok(built);
    }
    let built = Reference::build().map_err(map_sqlite("build the release shape reference"))?;
    Ok(REFERENCE.get_or_init(|| built))
}

impl Reference {
    fn build() -> rusqlite::Result<Self> {
        let mem = Connection::open_in_memory()?;
        mem.execute_batch(fork::RELEASE_1_0_SCHEMA)?;
        let release_1_0 = every_object(&mem)?;
        let contacts = table_sql(&mem, fork::CONTACTS)?;
        let instant_locks = table_sql(&mem, fork::INSTANT_LOCKS)?;
        mem.execute_batch(&format!(
            "DROP TABLE {}; ALTER TABLE {} DROP COLUMN {}; {}",
            fork::RETIRED_POOL,
            fork::INSTANT_LOCKS,
            fork::VERIFIED,
            fork::V1_SQL
        ))?;
        mem.execute_batch(fork::V3_SQL)?;
        Ok(Self {
            release_1_0,
            dropped_spends: objects_on(&mem, fork::DROPPED_SPENDS)?,
            contacts_with_column: table_sql(&mem, fork::CONTACTS)?,
            contacts,
            instant_locks_before_v2: table_sql(&mem, fork::INSTANT_LOCKS)?,
            instant_locks,
        })
    }

    fn of(&self, table: &str) -> Vec<SchemaObject> {
        (self.release_1_0.iter())
            .filter(|(t, _)| t == table)
            .map(|(_, o)| o.clone())
            .collect()
    }
}

/// Every schema object but SQLite's own tables and refinery's history, with
/// its table, sorted.
fn every_object(conn: &Connection) -> rusqlite::Result<Vec<(String, SchemaObject)>> {
    let mut objects: Vec<(String, SchemaObject)> = conn
        .prepare(
            "SELECT tbl_name, type, name, sql FROM sqlite_master \
             WHERE tbl_name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND tbl_name <> 'refinery_schema_history'",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                (
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, Option<String>>(3)?.map(|s| normalize_sql(&s)),
                ),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    objects.sort();
    Ok(objects)
}

fn without_table(objects: Vec<SchemaObject>) -> Vec<SchemaObject> {
    objects.into_iter().filter(|o| o.0 != "table").collect()
}

/// This build's own schema, as [`every_object`] reads one.
fn fresh(adopters: &Adopters) -> BTreeSet<(String, SchemaObject)> {
    (adopters.fresh.iter())
        .filter(|o| !o.table.starts_with("sqlite_") && o.table != "refinery_schema_history")
        .map(|o| {
            let sql = o.sql.as_deref().map(normalize_sql);
            (o.table.clone(), (o.kind.clone(), o.name.clone(), sql))
        })
        .collect()
}

/// The tables a 1.0 file brings that this build creates only where they are
/// missing: the first whose shape here is not the released one, so a file's
/// own would stay and not be what this build reads.
pub(crate) fn check_adopted(adopters: &Adopters) -> Result<Option<String>> {
    let (reference, fresh) = (reference()?, fresh(adopters));
    Ok(fork::ADOPTED_TABLES
        .iter()
        .find(|table| {
            let here: Vec<_> = (fresh.iter().filter(|(t, _)| t == *table))
                .map(|(_, o)| o.clone())
                .collect();
            here != reference.of(table)
        })
        .map(|table| format!("this build's {table} (differs from the released one)")))
}

/// The first object of this build's own schema that a file upstream has
/// migrated lacks or has otherwise, or `None`.
/// `core_instant_locks.verified` stays until the fork history is retired.
pub(crate) fn check_migrated(
    conn: &Connection,
    versions: &BTreeSet<u32>,
    adopters: &Adopters,
) -> Result<Option<String>> {
    let q = map_sqlite("read schema");
    let reference = reference()?;
    if let Some(object) = check_dropped_spends(conn, versions, reference).map_err(&q)? {
        return Ok(Some(object));
    }
    let mut found: BTreeSet<_> = every_object(conn).map_err(&q)?.into_iter().collect();
    let locks = |sql: &Option<String>| {
        let name = fork::INSTANT_LOCKS.to_string();
        (name.clone(), ("table".to_string(), name, sql.clone()))
    };
    if found.remove(&locks(&reference.instant_locks)) {
        found.insert(locks(&reference.instant_locks_before_v2));
    }
    Ok(fresh(adopters).difference(&found).next().map(describe))
}

fn first_difference(
    want: &BTreeSet<(String, SchemaObject)>,
    found: &BTreeSet<(String, SchemaObject)>,
) -> Option<String> {
    want.symmetric_difference(found).next().map(describe)
}

fn describe((table, (kind, name, _)): &(String, SchemaObject)) -> String {
    format!("{kind} {name} of {table}")
}

/// Every object but the fork's own tables.
fn without_ours(conn: &Connection) -> rusqlite::Result<BTreeSet<(String, SchemaObject)>> {
    let ours = [
        fork::FORK_HISTORY,
        fork::FORK_HISTORY_RETIRED,
        fork::DROPPED_SPENDS,
    ];
    Ok(every_object(conn)?
        .into_iter()
        .filter(|(table, _)| !ours.contains(&table.as_str()))
        .collect())
}

/// Whether the `contacts` table is the 1.0 releases', so R1's drop left
/// nothing of its column.
pub(crate) fn contacts_is_release_1_0(conn: &Connection) -> Result<bool> {
    let found = table_sql(conn, fork::CONTACTS).map_err(map_sqlite("read contacts"))?;
    Ok(found.is_some() && found == reference()?.contacts)
}

/// The V3 table exactly with fork version 3, none without.
fn check_dropped_spends(
    conn: &Connection,
    versions: &BTreeSet<u32>,
    reference: &Reference,
) -> rusqlite::Result<Option<String>> {
    if versions.contains(&3) {
        if objects_on(conn, fork::DROPPED_SPENDS)? != reference.dropped_spends {
            return Ok(Some(fork::DROPPED_SPENDS.into()));
        }
    } else if has_table(conn, fork::DROPPED_SPENDS)? {
        return Ok(Some(format!(
            "{} without fork version 3",
            fork::DROPPED_SPENDS
        )));
    }
    Ok(None)
}

/// The first object of a file in the 1.0 releases' schema that is not theirs
/// exactly, or `None`. A file a 1.0 release brought there from an earlier one
/// keeps the fork's history table and, with fork version 3, V3's table;
/// nothing else may be added.
pub(crate) fn check_release_1_0(
    conn: &Connection,
    versions: &BTreeSet<u32>,
) -> Result<Option<String>> {
    let q = map_sqlite("read schema");
    let reference = reference()?;
    if let Some(object) = check_dropped_spends(conn, versions, reference).map_err(&q)? {
        return Ok(Some(object));
    }
    let want = reference.release_1_0.iter().cloned().collect();
    Ok(first_difference(&want, &without_ours(conn).map_err(&q)?))
}

/// The first fork object of a file from before 1.0 that is not exactly the
/// reference shape, or a fork table present without its history version.
/// `None` when all match. `contacts` may already be without R1's column.
pub(crate) fn check_before_1_0(
    conn: &Connection,
    versions: &BTreeSet<u32>,
) -> Result<Option<String>> {
    let q = map_sqlite("read schema");
    let reference = reference()?;
    if objects_on(conn, fork::RETIRED_POOL).map_err(&q)? != reference.of(fork::RETIRED_POOL) {
        return Ok(Some(fork::RETIRED_POOL.into()));
    }
    let contacts = table_sql(conn, fork::CONTACTS).map_err(&q)?;
    let contacts_ok = contacts.is_some()
        && (contacts == reference.contacts_with_column || contacts == reference.contacts);
    if !contacts_ok {
        return Ok(Some(format!("{} table", fork::CONTACTS)));
    }
    if without_table(objects_on(conn, fork::CONTACTS).map_err(&q)?)
        != without_table(reference.of(fork::CONTACTS))
    {
        return Ok(Some(format!("{} indexes and triggers", fork::CONTACTS)));
    }
    let mut refs = conn
        .prepare(
            "SELECT type, name FROM sqlite_master WHERE sql LIKE '%external\\_account\\_reference%' \
             ESCAPE '\\' AND NOT (type = 'table' AND name = 'contacts') ORDER BY type, name",
        )
        .map_err(&q)?;
    let referrers: Vec<String> = refs
        .query_map([], |r| {
            Ok(format!(
                "{} {}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?
            ))
        })
        .map_err(&q)?
        .collect::<rusqlite::Result<_>>()
        .map_err(&q)?;
    if let Some(first) = referrers.first() {
        return Ok(Some(format!(
            "{}.{} is referenced by {first}",
            fork::CONTACTS,
            fork::EXTERNAL_REF
        )));
    }
    let locks = table_sql(conn, fork::INSTANT_LOCKS).map_err(&q)?;
    let (want, of) = if versions.contains(&2) {
        (&reference.instant_locks, "")
    } else {
        (
            &reference.instant_locks_before_v2,
            " without fork version 2",
        )
    };
    let others = without_table(objects_on(conn, fork::INSTANT_LOCKS).map_err(&q)?);
    if locks.is_none()
        || locks != *want
        || others != without_table(reference.of(fork::INSTANT_LOCKS))
    {
        return Ok(Some(format!(
            "{}.{}{of}",
            fork::INSTANT_LOCKS,
            fork::VERIFIED
        )));
    }
    if let Some(object) = check_dropped_spends(conn, versions, reference).map_err(&q)? {
        return Ok(Some(object));
    }
    for (version, table) in fork::UNRELEASED_TABLES {
        if has_table(conn, table).map_err(&q)? {
            return Ok(Some(format!("{table} without fork version {version}")));
        }
    }
    Ok(None)
}
