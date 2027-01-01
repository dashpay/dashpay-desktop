//! The check before an open refuses a file with a broken link between two
//! tables (`dw-store-upgrade`'s `precheck.rs`), but never one that opens: the
//! store repair writes some tables first, and makes links of them whole.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dw_store_upgrade::{Precheck, REPAIRED_TABLES};
use platform_wallet_storage::SqlitePersister;

use super::*;

fn sql(dir: &Path, sql: &str, params: impl rusqlite::Params) -> rusqlite::Result<usize> {
    let conn = rusqlite::Connection::open(dir.join(WALLET_DB_FILE)).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    conn.execute(sql, params)
}

/// `(table, parent)` of every broken link of a file that is otherwise sound.
fn broken(dir: &Path) -> Vec<(String, String)> {
    let conn = rusqlite::Connection::open(dir.join(WALLET_DB_FILE)).unwrap();
    let sound: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sound, "ok");
    let mut links = conn.prepare("PRAGMA foreign_key_check").unwrap();
    let found = links.query_map([], |r| Ok((r.get(0)?, r.get(2)?)));
    found.unwrap().collect::<rusqlite::Result<_>>().unwrap()
}

/// Every link of the file's schema: its table, column and parent.
fn links(dir: &Path) -> Vec<(String, String, String)> {
    let conn = rusqlite::Connection::open(dir.join(WALLET_DB_FILE)).unwrap();
    let mut all = conn
        .prepare(
            "SELECT m.name, l.\"from\", l.\"table\" \
             FROM sqlite_master m, pragma_foreign_key_list(m.name) l \
             WHERE m.type = 'table' ORDER BY 1, 2, 3",
        )
        .unwrap();
    let all = all.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
    all.unwrap().collect::<rusqlite::Result<_>>().unwrap()
}

fn copy(from: &Path) -> tempfile::TempDir {
    let to = dw_testutil::private_tempdir();
    let net = to.path().join("regtest");
    std::fs::create_dir(&net).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, net.join(path.file_name().unwrap())).unwrap();
        }
    }
    to
}

/// Whether the store's own open takes it after the repair, without the check. A
/// repair that fails changes nothing, and the open goes on.
fn opens_unchecked(dir: &Path) -> bool {
    let copy = copy(dir);
    let net = copy.path().join("regtest");
    let appdb = dw_appdb::AppDb::open(&net.join(dw_appdb::APP_DB_FILE)).unwrap();
    let _ = repair(&net, &appdb);
    SqlitePersister::open(crate::store_upgrade::persister_config(&net)).is_ok()
}

fn refused(dir: &Path) -> bool {
    matches!(
        dw_store_upgrade::precheck(dir).unwrap(),
        Precheck::Refuse { .. }
    )
}

/// The closed store of a wallet with a claim the repair drops.
fn with_a_claim_to_drop() -> (tempfile::TempDir, Engine, PathBuf, WalletId, Transaction) {
    let (dir, engine, session, id) = engine_wallet();
    let (session, _, claim) = claim_on_a_held_coin(&engine, session, id, &[]);
    let network = close(&engine, session);
    (dir, engine, network, id, claim)
}

/// The closed store of a wallet with a claim the repair puts back.
fn with_a_claim_to_put_back() -> (tempfile::TempDir, Engine, PathBuf, WalletId, Transaction) {
    let (dir, engine, id, _, claim, network) = non_push_only_claim_the_fork_dropped(Pin::Dev1387);
    (dir, engine, network, id, claim)
}

/// A row of a transaction that the repair puts back.
#[test]
fn a_link_whole_again_once_the_repair_puts_its_row_back_opens() {
    let (_dir, engine, network, id, claim) = with_a_claim_to_put_back();
    sql(
        &network,
        "INSERT INTO core_transaction_inputs (wallet_id, txid, outpoint) VALUES (?1, ?2, ?3)",
        rusqlite::params![
            id.0.as_slice(),
            claim.txid().as_byte_array().as_slice(),
            encode_outpoint(&claim.input[0].previous_output)
        ],
    )
    .unwrap();
    assert_eq!(broken(&network).len(), 1);
    close(&engine, open(&engine));
    assert_eq!(broken(&network), []);
}

/// A copy of a claim that the repair drops, under a wallet that isn't there.
#[test]
fn a_link_gone_once_the_repair_drops_its_row_opens() {
    let (_dir, engine, network, id, claim) = with_a_claim_to_drop();
    let copied = copy_of_a_transaction(&network, [7; 32], id, &claim.txid().to_byte_array());
    assert_eq!(copied.unwrap(), 1);
    assert_eq!(broken(&network).len(), 1);
    close(&engine, open(&engine));
    assert_eq!(broken(&network), []);
}

/// A row the repair settles and deletes, of a wallet that isn't there.
#[test]
fn a_link_gone_once_the_repair_settles_its_row_opens() {
    let (_dir, engine, network, ..) = with_a_claim_to_put_back();
    let added = sql(
        &network,
        "INSERT INTO core_dropped_unsigned_spends \
            (wallet_id, txid, record_blob, deleted_outputs, released_coins) \
         VALUES (?1, ?2, x'00', '[]', '[]')",
        [[7u8; 32].as_slice(), [8u8; 32].as_slice()],
    );
    assert_eq!(added.unwrap(), 1);
    assert_eq!(broken(&network).len(), 1);
    close(&engine, open(&engine));
    assert_eq!(broken(&network), []);
}

fn copy_of_a_transaction(
    dir: &Path,
    to: [u8; 32],
    of: WalletId,
    txid: &[u8],
) -> rusqlite::Result<usize> {
    sql(
        dir,
        "INSERT INTO core_transactions \
            (wallet_id, txid, height, block_hash, block_time, finalized, record_blob) \
         SELECT ?1, txid, height, block_hash, block_time, finalized, record_blob \
         FROM core_transactions WHERE wallet_id = ?2 AND txid = ?3",
        rusqlite::params![to.as_slice(), of.0.as_slice(), txid],
    )
}

/// Rows removed that others name, rows that name nobody, and copies under no
/// wallet, anywhere in stores the repair changes and one it doesn't: a file
/// that opens without the check opens with it.
#[test]
fn a_file_that_opens_is_not_refused_whatever_links_are_broken() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    let plain = || {
        let (dir, engine, session, id) = engine_wallet();
        let network = close(&engine, session);
        (dir, engine, network, id)
    };
    let stores = [with_a_claim_to_drop(), with_a_claim_to_put_back(), {
        let (dir, engine, network, id) = plain();
        (dir, engine, network, id, foreign())
    }];
    let (mut opened, mut opened_broken, mut caught, mut left) = (0, 0, 0, 0);
    for (n, (_dir, engine, network, id, claim)) in stores.iter().enumerate() {
        let whole = copy(network);
        let whole = whole.path().join("regtest");
        let links = links(&whole);
        for i in 0..50 {
            for side in ["", "-wal", "-shm"] {
                for file in [WALLET_DB_FILE, dw_appdb::APP_DB_FILE] {
                    let name = format!("{file}{side}");
                    let _ = std::fs::remove_file(network.join(&name));
                    let _ = std::fs::copy(whole.join(&name), network.join(&name));
                }
            }
            for change in 0..1 + below(2) {
                let (table, column, parent) = &links[below(links.len())];
                let row = |of: &str, n: usize| {
                    format!(
                        "rowid = (SELECT rowid FROM {of} ORDER BY rowid LIMIT 1 OFFSET (SELECT {n} % max(1, count(*)) FROM {of}))"
                    )
                };
                let (at, nobody) = (below(1_000), [below(200) as u8; 32]);
                // One that another change has made impossible changes nothing.
                let _ = match below(4) {
                    0 => sql(
                        network,
                        &format!("DELETE FROM {parent} WHERE {}", row(parent, at)),
                        [],
                    ),
                    1 if n == 0 && i % 2 == 0 => {
                        let txid = claim.txid().to_byte_array();
                        let to = [100 + (2 * i + change) as u8; 32];
                        copy_of_a_transaction(network, to, *id, &txid)
                    }
                    _ => sql(
                        network,
                        &format!(
                            "UPDATE OR IGNORE {table} SET {column} = ?1 WHERE {}",
                            row(table, at)
                        ),
                        [nobody.as_slice()],
                    ),
                };
            }
            let found = broken(network);
            let (opens, refused) = (opens_unchecked(network), refused(network));
            assert!(!(opens && refused), "store {n}, {i}: {found:?}");
            if opens {
                close(engine, open(engine));
                opened += 1;
                opened_broken += usize::from(!found.is_empty());
            } else if refused {
                caught += 1;
            } else {
                left += 1;
            }
        }
    }
    eprintln!(
        "opens {opened}, {opened_broken} of them with a broken link; refused {caught}, left {left}"
    );
    assert!(opened > 20 && opened_broken > 3 && caught > 20);
}

/// The tables that `sql` writes, in whatever case it is written.
fn written(sql: &str) -> BTreeSet<String> {
    let sql = sql.lines().filter(|l| !l.trim_start().starts_with("//"));
    let words: Vec<String> = sql
        .flat_map(|line| line.split(|c: char| !(c.is_alphanumeric() || "_{}".contains(c))))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut tables = BTreeSet::new();
    for at in 0..words.len() {
        let word = |n: usize| words.get(at + n).map_or("", String::as_str);
        // "INSERT OR IGNORE INTO", "UPDATE OR IGNORE"
        let or = if word(1) == "or" { 2 } else { 0 };
        let table = match word(0) {
            "insert" | "replace" if word(1 + or) == "into" => word(2 + or),
            "delete" if word(1) == "from" => word(2),
            // "UPDATE main.t SET", "UPDATE t AS a SET"
            "update" if (2..5).any(|n| word(n + or) == "set") => word(1 + or),
            _ => continue,
        };
        tables.insert(table.to_owned());
    }
    tables
}

/// `text` without the modules of a source that only its tests have.
fn without_test_modules(text: &str) -> String {
    let mut kept = String::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let module = |next: &&str| next.contains("mod ") && next.ends_with('{');
        if line == "#[cfg(test)]" && lines.peek().is_some_and(module) {
            lines.by_ref().find(|line| *line == "}");
        } else {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// The sources that run with the app, without their tests.
fn sources(dir: &Path, into: &mut BTreeMap<PathBuf, String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let tests = name.trim_end_matches(".rs");
        if tests == "tests" || tests.ends_with("_tests") || tests == "test_support" {
            continue;
        } else if path.is_dir() {
            sources(&path, into);
        } else if name.ends_with(".rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            into.insert(path, without_test_modules(&text));
        }
    }
}

/// Another table with links that the repair writes belongs in
/// [`REPAIRED_TABLES`]. So does one that another source of the engine writes
/// before the store opens: today none writes the file itself.
#[test]
fn the_repair_writes_the_tables_the_check_leaves_out() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all = BTreeMap::new();
    sources(&crates.join("src"), &mut all);
    let repair = &all[&crates.join("src").join("store_repair.rs")];
    assert!(repair.contains("const LEGACY: &str = \"core_dropped_unsigned_spends\";"));
    let writers: BTreeMap<_, _> = (all.iter())
        .map(|(path, text)| (path.strip_prefix(crates).unwrap(), written(text)))
        .filter(|(_, tables)| !tables.is_empty())
        .collect();
    let expected: BTreeSet<String> = (REPAIRED_TABLES.iter().copied())
        .map(|table| match table {
            "core_dropped_unsigned_spends" => "{legacy}",
            table => table,
        })
        .chain(["meta_data_versions"])
        .map(str::to_owned)
        .collect();
    let source = Path::new("src").join("store_repair.rs");
    assert_eq!(writers, BTreeMap::from([(&*source, expected)]));
}

/// No other table has a link to one that the repair writes, which a delete
/// would follow, and no trigger of theirs writes one with links.
#[test]
fn no_other_table_follows_what_the_repair_writes() {
    for (_dir, _engine, network, ..) in [with_a_claim_to_drop(), with_a_claim_to_put_back()] {
        let linked = linked(&network);
        for (table, _, parent) in links(&network) {
            let repaired = |table: &str| REPAIRED_TABLES.contains(&table);
            assert!(
                repaired(&table) || !repaired(&parent),
                "{table} to {parent}"
            );
        }
        let conn = rusqlite::Connection::open(network.join(WALLET_DB_FILE)).unwrap();
        let mut triggers = conn
            .prepare("SELECT tbl_name, sql FROM sqlite_master WHERE type = 'trigger'")
            .unwrap();
        let triggers = triggers.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
        for trigger in triggers.unwrap() {
            let (table, sql): (String, String) = trigger.unwrap();
            if REPAIRED_TABLES.contains(&&*table) || !linked.contains(&table) {
                let other: Vec<_> = (written(sql.split_once("BEGIN").unwrap().1).into_iter())
                    .filter(|t| linked.contains(t) && !REPAIRED_TABLES.contains(&&**t))
                    .collect();
                assert!(other.is_empty(), "a trigger of {table} writes {other:?}");
            }
        }
    }
}

/// The tables of the file with a link, from or to them.
fn linked(dir: &Path) -> BTreeSet<String> {
    (links(dir).into_iter())
        .flat_map(|(table, _, parent)| [table, parent])
        .collect()
}

/// What the repair writes as the file sees it, whichever function does it.
#[test]
fn the_repair_writes_no_other_table_with_links() {
    for (_dir, _engine, network, ..) in [with_a_claim_to_drop(), with_a_claim_to_put_back()] {
        let linked = linked(&network);
        let conn = rusqlite::Connection::open(network.join(WALLET_DB_FILE)).unwrap();
        let tables: Vec<String> = {
            let mut names = conn
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
                .unwrap();
            let names = names.query_map([], |r| r.get(0)).unwrap();
            names.collect::<rusqlite::Result<_>>().unwrap()
        };
        conn.execute_batch("CREATE TABLE seen (name TEXT PRIMARY KEY)")
            .unwrap();
        for table in &tables {
            for op in ["INSERT", "UPDATE", "DELETE"] {
                let trigger = format!(
                    "CREATE TRIGGER seen_{table}_{op} AFTER {op} ON {table} \
                     BEGIN INSERT OR IGNORE INTO seen VALUES ('{table}'); END"
                );
                conn.execute_batch(&trigger).unwrap();
            }
        }
        drop(conn);
        let outcome = repair_closed(&network);
        assert_eq!(outcome.dropped.len() + outcome.restored.len(), 1);
        let conn = rusqlite::Connection::open(network.join(WALLET_DB_FILE)).unwrap();
        let mut seen = conn.prepare("SELECT name FROM seen ORDER BY 1").unwrap();
        let seen = seen.query_map([], |r| r.get(0)).unwrap();
        let seen: Vec<String> = seen.collect::<rusqlite::Result<_>>().unwrap();
        assert!(seen.iter().any(|t| t == "core_transactions"), "{seen:?}");
        for table in seen {
            let known = REPAIRED_TABLES.contains(&&*table) || !linked.contains(&table);
            assert!(known, "{table}");
        }
    }
}
