//! What the fork builds wrote: their history table, the three migrations
//! every published pin carries (SQL copied verbatim from fork c5917e6bd5,
//! byte-identical at all 17 pins), and the accepted version sets (Q78 R4).

use std::collections::BTreeSet;

pub(crate) const FORK_HISTORY: &str = "dw_fork_schema_history";
pub(crate) const FORK_HISTORY_RETIRED: &str = "dw_fork_schema_history_retired";

/// refinery's history DDL as the fork wrote it.
pub(crate) const FORK_HISTORY_SQL: &str = "CREATE TABLE dw_fork_schema_history(\
     version int4 PRIMARY KEY, name VARCHAR(255), applied_on VARCHAR(255), checksum VARCHAR(255))";

pub(crate) const V1_SQL: &str =
    include_str!("../data/fork-c5917e6bd5/V1__dashpay_external_rotation.sql");
#[cfg(test)]
pub(crate) const V2_SQL: &str =
    include_str!("../data/fork-c5917e6bd5/V2__verified_instant_locks.sql");
pub(crate) const V3_SQL: &str =
    include_str!("../data/fork-c5917e6bd5/V3__dropped_unsigned_spends_recovery_record.sql");

pub(crate) const RETIRED_POOL: &str = "core_address_pool_retired";
pub(crate) const DROPPED_SPENDS: &str = "core_dropped_unsigned_spends";
pub(crate) const CONTACTS: &str = "contacts";
pub(crate) const EXTERNAL_REF: &str = "external_account_reference";
pub(crate) const INSTANT_LOCKS: &str = "core_instant_locks";
pub(crate) const VERIFIED: &str = "verified";

/// The refinery version every release before 1.0 wrote, beside the fork's
/// own history.
pub(crate) const FORK_REFINERY_MAX: i64 = 18;

/// Tables later fork versions create (dev builds only; never released in a
/// file with the fork's own history).
pub(crate) const UNRELEASED_TABLES: &[(u32, &str)] =
    &[(4, "core_dismissed_txids"), (5, "core_block_spends")];

/// The versions both numberings share: upstream's V001 to V020 are the
/// fork's, byte for byte.
pub(crate) const SHARED_MAX: i64 = 20;
/// Upstream's version of the last 1.0 migration it also has.
pub(crate) const RENUMBERED_MAX: i64 = 23;

/// The tables of a 1.0 file that upstream's V035 or its open creates only
/// where they are missing.
pub(crate) const ADOPTED_TABLES: &[&str] = &[
    RETIRED_POOL,
    "core_block_spends",
    "core_block_spends_migrated",
    "core_dismissed_txids",
];

/// The first refinery version this app ships in upstream's numbering: a
/// file of upstream's that stops earlier is none of ours.
pub(crate) const UPSTREAM_MIN: i64 = 36;

/// A migration of the 1.0 releases past [`SHARED_MAX`], as their files
/// record it.
pub(crate) struct ReleaseMigration {
    pub version: i64,
    pub name: &'static str,
    pub checksum: &'static str,
    /// Upstream's number of the same SQL (refinery's checksum covers the
    /// number, so the row takes upstream's). `None`: upstream has no such
    /// numbered migration. V024's table is upstream's V035, which keeps one
    /// already there; V025's and V026's are created without a number at
    /// every open; V023's column goes once upstream has migrated.
    pub upstream: Option<i64>,
}

/// What the 1.0 releases recorded past [`SHARED_MAX`]. Every tag from
/// v1.0.0-rc.1 to v1.0.3-rc.2 embeds the same 27 migrations, applied in one
/// transaction, so no released build left a file between 18 and 27.
pub(crate) const RELEASE_1_0: &[ReleaseMigration] = &[
    ReleaseMigration {
        version: 21,
        name: "core_transaction_accounting",
        checksum: "15819999530864711245",
        upstream: Some(22),
    },
    ReleaseMigration {
        version: 22,
        name: "core_locked_outpoints",
        checksum: "1974845921780884922",
        upstream: Some(23),
    },
    ReleaseMigration {
        version: 23,
        name: "instant_lock_verified",
        checksum: "11829837546467351397",
        upstream: None,
    },
    ReleaseMigration {
        version: 24,
        name: "core_address_pool_retired",
        checksum: "10764514290919977260",
        upstream: None,
    },
    ReleaseMigration {
        version: 25,
        name: "core_block_spends",
        checksum: "8080625038982396940",
        upstream: None,
    },
    ReleaseMigration {
        version: 26,
        name: "core_dismissed_txids",
        checksum: "15089418453000098780",
        upstream: None,
    },
    ReleaseMigration {
        version: 27,
        name: "profile_address_encoding",
        checksum: "16776383553215235281",
        upstream: Some(21),
    },
];

/// Every schema object of a store a 1.0 release created, in `sqlite_master`
/// order: `SELECT sql || ';' FROM sqlite_master WHERE sql IS NOT NULL` on the
/// v1.0.1 fixture's `wallet.sqlite`.
pub(crate) const RELEASE_1_0_SCHEMA: &str = include_str!("../data/release-1.0/schema.sql");

/// The row the conversion adds to [`FORK_HISTORY`], which it creates when the
/// file has none. It marks a file that upstream may not have migrated yet:
/// its refinery history alone would let a 1.0 build try to open it, while
/// every released build refuses a fork version it doesn't know, with a
/// screen and nothing written.
pub(crate) const GUARD: KnownForkMigration = KnownForkMigration {
    version: 100,
    name: "upstream_numbering",
    checksum: "0",
};

/// The name the fork recorded in `dw_fork_schema_history`, and its checksum.
pub(crate) struct KnownForkMigration {
    pub version: u32,
    pub name: &'static str,
    pub checksum: &'static str,
}

impl KnownForkMigration {
    pub(crate) fn is(&self, version: i64, name: &str, checksum: &str) -> bool {
        i64::from(self.version) == version && self.name == name && self.checksum == checksum
    }
}

pub(crate) const KNOWN: &[KnownForkMigration] = &[
    KnownForkMigration {
        version: 1,
        name: "dashpay_external_rotation",
        checksum: "13037568497809321770",
    },
    KnownForkMigration {
        version: 2,
        name: "verified_instant_locks",
        checksum: "7947297170294142560",
    },
    KnownForkMigration {
        version: 3,
        name: "dropped_unsigned_spends_recovery_record",
        checksum: "14354827916965344210",
    },
];

/// Names builds before the fork history table recorded fork V1 under, as
/// refinery version 19. Such a file is refused (R4).
pub(crate) const PRE_HISTORY_V19_NAMES: &[&str] = &[
    "dashpay_external_rotation",
    "contact_external_account_reference",
];

pub(crate) const PUBLISHED_PINS: &str = include_str!("../data/published-pins.md");

/// The fork version sets of every published desktop build, read from
/// `data/published-pins.md` (Q78 R4: the accepted sets come from that table).
pub(crate) fn published_sets() -> BTreeSet<BTreeSet<u32>> {
    PUBLISHED_PINS
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let pin = cells.get(1)?;
            if pin.len() != 40 || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let set = cells.get(4)?.strip_prefix('{')?.strip_suffix('}')?;
            set.split(',').map(|v| v.trim().parse().ok()).collect()
        })
        .collect()
}

/// The pin rows of `data/published-pins.md`.
#[cfg(test)]
pub(crate) fn published_pin_count() -> usize {
    PUBLISHED_PINS
        .lines()
        .filter(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            cells
                .get(1)
                .is_some_and(|p| p.len() == 40 && p.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .count()
}
