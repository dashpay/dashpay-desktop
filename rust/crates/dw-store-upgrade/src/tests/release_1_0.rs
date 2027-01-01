//! The stores the 1.0 releases wrote, through the conversion to upstream's
//! numbering: what they hold reads the same afterwards as the release's own
//! library read it, a file no release wrote is refused untouched, a start
//! stopped anywhere goes on, and the way back returns the release's files.

use std::collections::BTreeSet;

use platform_wallet::wallet::shielded::FileBackedShieldedStore;
use platform_wallet::wallet::shielded::store::{ShieldedStore, SubwalletId};

use super::load_dump::{loaded, managed as managed_dump};
use super::*;
use crate::copy::{ProvedState, RefusedCause, WayOut, migrated, screen_for};
use crate::error::StoreUpgradeError;
use crate::fork::{self, RELEASE_1_0};
use crate::fsx::{arm_fault, disarm_fault};
use crate::precheck::{LOAD_FOR_TEST, Precheck, precheck_with};
use crate::reconcile::{Outcome, reconcile_fork_store};
use crate::restore::{RESTORED_MARK, request_restore, restored_mark, run_pending_restore};
use crate::snapshot::{
    STORE_FILES, SnapshotInfo, SnapshotState, UPGRADE_BACKUPS_DIR, snapshot_state, take_snapshot,
};
use crate::sql::{has_column, has_table, open_immutable, sha256_file};

/// Stores the release binaries wrote (`testdata/upgrade`). v1.0.2 was never
/// published; its last candidate has the same sources.
const RELEASES: [&str; 4] = ["v1.0.0", "v1.0.1", "v1.0.2-rc.4", "v1.0.3-rc.1"];
/// Stores in `data/release-1.0`: `extended` holds what no release writes
/// without a Platform network, the others were brought from 0.x by a 1.0
/// release, before and after it retired the fork's history.
const MADE: [&str; 3] = ["extended", "from-v0.1.0-retired", "from-v0.3.0-pending"];

fn made(name: &str) -> Fixture {
    let tmp = private_tempdir();
    let root = tmp.path().join("data");
    crate::fsx::create_private_dir(&root).unwrap();
    let net = root.join("regtest");
    copy_tree(&data().join(name), &net);
    Fixture {
        _tmp: tmp,
        root,
        net,
    }
}

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release-1.0")
}

fn store(name: &str) -> Fixture {
    match MADE.contains(&name) {
        true => made(name),
        false => fixture(name),
    }
}

fn every_store() -> impl Iterator<Item = &'static str> {
    RELEASES.into_iter().chain(MADE)
}

fn convert_only(f: &Fixture, at: SystemTime) -> crate::Result<(SnapshotInfo, Outcome)> {
    match crate::prepare_with(&f.net, build(), at)? {
        crate::Prepared {
            precheck: Precheck::Fork { .. },
            snapshot: Some(snapshot),
            ..
        } => {
            let outcome = reconcile_fork_store(&config(&f.net), &snapshot, build())?;
            Ok((snapshot, outcome))
        }
        other => panic!("expected a file to upgrade, got {other:?}"),
    }
}

fn start(f: &Fixture, at: SystemTime) -> crate::Result<(SnapshotInfo, Outcome)> {
    let done = convert_only(f, at)?;
    drop(open_and_load(&f.net));
    Ok(done)
}

/// Starts until the file is upstream's own, at most three.
fn finish(f: &Fixture) {
    for n in 0..3 {
        if matches!(precheck_with(&f.net, build()).unwrap(), Precheck::NotForked) {
            return drop(open_and_load(&f.net));
        }
        start(f, later(300 + n)).unwrap();
    }
    panic!("not finished after three starts");
}

fn history(path: &Path) -> Vec<(i64, String, String)> {
    open_immutable(path)
        .unwrap()
        .prepare("SELECT version, name, checksum FROM refinery_schema_history ORDER BY version")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn embedded() -> Vec<(i64, String, String)> {
    (build().embedded().iter())
        .map(|m| (m.version, m.name.clone(), m.checksum.clone()))
        .collect()
}

/// The tables upstream's migrations past the conversion leave alone.
fn untouched(path: &Path) -> BTreeMap<String, String> {
    const CHANGED: [&str; 9] = [
        "refinery_schema_history",
        fork::FORK_HISTORY,
        fork::FORK_HISTORY_RETIRED,
        "contacts",
        "core_instant_locks",
        "core_transactions",
        "asset_locks",
        "account_registrations",
        "core_sync_state",
    ];
    let mut tables = tables(path);
    tables.retain(|name, _| !CHANGED.contains(&name.as_str()));
    tables
}

#[test]
fn the_fork_has_upstreams_first_migrations_and_these_checksums() {
    for f in every_store().map(store) {
        let found = history(&f.wallet());
        assert_eq!(found[..20], embedded()[..20]);
        let own: Vec<_> = (RELEASE_1_0.iter())
            .map(|m| (m.version, m.name.to_string(), m.checksum.to_string()))
            .collect();
        assert_eq!(found[20..], own);
    }
    for m in RELEASE_1_0 {
        match m.upstream {
            Some(version) => assert!(build().embedded_as(version, m.name).is_some(), "{}", m.name),
            None => assert!(m.version < 27, "{}", m.name),
        }
    }
}

/// Every wallet, coin, balance, address, record, dismissal, lock, identity,
/// contact and name of each store loads as the release's own library loaded
/// it (`loaded.txt`), and the wallet manager holds the same coins and asset
/// locks (`managed.txt`), but for what [`read_otherwise`] names.
#[test]
fn every_store_loads_as_the_release_loaded_it() {
    for name in every_store() {
        let f = store(name);
        let before = untouched(&f.wallet());
        let versions = classify_versions(&f);
        let (_, outcome) = start(&f, now()).unwrap();
        assert!(matches!(outcome, Outcome::Pending { .. }), "{name}");
        assert_eq!(history(&f.wallet()), embedded(), "{name}");
        let after = untouched(&f.wallet());
        for (table, digest) in &before {
            assert_eq!(after.get(table), Some(digest), "{name}: {table}");
        }
        let (_, outcome) = start(&f, later(60)).unwrap();
        assert!(matches!(outcome, Outcome::Retired { .. }), "{name}");
        assert!(matches!(
            precheck_with(&f.net, build()).unwrap(),
            Precheck::NotForked
        ));

        let conn = open_immutable(&f.wallet()).unwrap();
        assert!(!has_table(&conn, fork::FORK_HISTORY).unwrap(), "{name}");
        assert_eq!(
            has_table(&conn, fork::FORK_HISTORY_RETIRED).unwrap(),
            !versions.is_empty(),
            "{name}"
        );
        assert!(!has_column(&conn, "core_instant_locks", "verified").unwrap());
        assert_eq!(
            crate::shapes::check_migrated(&conn, &versions, build()).unwrap(),
            None,
            "{name}"
        );
        drop(conn);

        let (persister, _token) = open_and_load(&f.net);
        let found = [loaded(&persister, &f.wallet()), managed_dump(persister)];
        for (what, found) in ["loaded", "managed"].into_iter().zip(found) {
            let want = fs::read_to_string(data().join(format!("{name}.{what}.txt"))).unwrap();
            let want: BTreeSet<String> = want.lines().map(without_lock).collect();
            let found: BTreeSet<String> = found.into_iter().collect();
            let gone: Vec<&str> = want.difference(&found).map(String::as_str).collect();
            let new: Vec<&str> = found.difference(&want).map(String::as_str).collect();
            let (expect_gone, expect_new) = read_otherwise(name, what);
            assert_eq!(gone, expect_gone, "{name} {what}: gone");
            assert_eq!(new, expect_new, "{name} {what}: new");
        }
    }
}

/// The lines of a release's dump that this build's library reads otherwise,
/// and what it reads instead, beside what [`without_lock`] says.
fn read_otherwise(name: &str, what: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match (name, what) {
        // The coins whose lock the release had verified, 0.11 tDASH and the
        // change of four asset locks, count as unconfirmed until their lock
        // comes again; each total stands. The top-up account whose addresses
        // had run out has new ones.
        ("extended", "loaded") => (
            &[
                "0ff35f24 balance 261000000 12000000 0 874977400 1147977400 \
                 birth 0 synced 109 processed 103",
                "da8b3e81 balance 319995792 1998948 0 0 321994740 \
                 birth 0 synced 109 processed 108",
            ],
            &[
                "0ff35f24 balance 250000000 23000000 0 874977400 1147977400 \
                 birth 0 synced 109 processed 103",
                "da8b3e81 address IdentityTopUp { registration_index: 0 } Absent \
                 5 yT1p1N9ARgugFn13iNjMpJWpZSrKipZGP3 Available",
                "da8b3e81 address IdentityTopUp { registration_index: 0 } Absent \
                 6 yeKk2u4jSXq8V7L3qeNmjMpyN6sQamG79E Available",
                "da8b3e81 address IdentityTopUp { registration_index: 0 } Absent \
                 7 yjCZTcW1NUrynvzPQs295xmwfEV1eQf2Su Available",
                "da8b3e81 balance 317996844 3997896 0 0 321994740 \
                 birth 0 synced 109 processed 108",
            ],
        ),
        // And a lock that was built and not seen sent holds its coin over a
        // restart, its change unconfirmed: four coins of 3000000, which the
        // release offered to the next payment again.
        ("extended", "managed") => (
            &[
                "0ff35f24 balance 261000000 12000000 0 874977400 1147977400",
                "da8b3e81 balance 319995792 1998948 0 0 321994740",
                "da8b3e81 coin 0a6947d7ec2a9c6969d323e4815817d0e07560adaaf87032df9e77bdaeffb165:20 \
                 3000000 confirmed true",
                "da8b3e81 coin 0a6947d7ec2a9c6969d323e4815817d0e07560adaaf87032df9e77bdaeffb165:21 \
                 3000000 confirmed true",
                "da8b3e81 coin 0a6947d7ec2a9c6969d323e4815817d0e07560adaaf87032df9e77bdaeffb165:22 \
                 3000000 confirmed true",
                "da8b3e81 coin 0a6947d7ec2a9c6969d323e4815817d0e07560adaaf87032df9e77bdaeffb165:23 \
                 3000000 confirmed true",
                "da8b3e81 pool Standard { index: 0, standard_account_type: BIP44Account } \
                 Internal highest used Some(7)",
            ],
            &[
                "0ff35f24 balance 250000000 23000000 0 874977400 1147977400",
                "da8b3e81 balance 307995792 3997896 0 0 311993688",
                "da8b3e81 coin 47ab75b311ca7a2c958e827f30f94cbf4e3ca857c6094b1b557e6ef0418a82d0:1 \
                 499737 confirmed false",
                "da8b3e81 coin 58bbd98750ebe3ed50f85374d0cc0719f4f92e7468167885bd0a9f80453d36d4:1 \
                 499737 confirmed false",
                "da8b3e81 coin 72899558bb982e92a6448a5aacd230a56942793ec60414091de8e29cac7e0071:1 \
                 499737 confirmed false",
                "da8b3e81 coin 9c9d5366963203aba720d234ba1e3bac689c742770e2fc276017dc86a407890f:1 \
                 499737 confirmed false",
                "da8b3e81 pool Standard { index: 0, standard_account_type: BIP44Account } \
                 Internal highest used Some(8)",
            ],
        ),
        _ => (&[], &[]),
    }
}

/// A line of the release's dump as V032 leaves its transaction: unconfirmed
/// until its lock comes again or a block has it.
fn without_lock(line: &str) -> String {
    match line.find("context InstantSend(") {
        Some(at) => format!("{}context Mempool", &line[..at]),
        None => line.to_string(),
    }
}

fn classify_versions(f: &Fixture) -> BTreeSet<u32> {
    match precheck_with(&f.net, build()).unwrap() {
        Precheck::Fork { versions } => versions,
        other => panic!("{other:?}"),
    }
}

/// V032 can't tell a lock nobody verified from one the release did, and
/// neither is carried over: both transactions wait for their lock again.
#[test]
fn no_stored_instant_lock_is_carried_over() {
    let f = made("extended");
    let count = |sql: &str| -> i64 {
        (Connection::open(f.wallet()).unwrap())
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("SELECT sum(verified) FROM core_instant_locks"), 5);
    assert_eq!(count("SELECT count(*) FROM core_instant_locks"), 6);
    start(&f, now()).unwrap();
    assert_eq!(count("SELECT count(*) FROM core_instant_locks"), 0);
}

/// Every address of the wallets comes along with whether it was paid, a
/// contact's too, and so do those of an account key a contact replaced.
#[test]
fn a_contacts_paid_addresses_stay_marked() {
    let f = made("extended");
    let rows = |table: &str| -> Vec<String> {
        let conn = Connection::open(f.wallet()).unwrap();
        let sql = format!(
            "SELECT concat_ws('|', hex(wallet_id), account_type, account_index, key_class, \
             hex(user_identity_id), hex(friend_identity_id), pool_type, address_index, \
             hex(script), used) FROM {table} ORDER BY 1"
        );
        let mut read = conn.prepare(&sql).unwrap();
        let rows = read.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    let tables = ["core_address_pool", "core_address_pool_retired"];
    for table in tables {
        let conn = Connection::open(f.wallet()).unwrap();
        let sql = format!(
            "UPDATE {table} SET used = 1 \
             WHERE account_type = 'dashpay_external' AND address_index IN (0, 1, 7)"
        );
        assert_eq!(conn.execute(&sql, []).unwrap(), 3, "{table}");
    }
    let before = tables.map(rows);
    start(&f, now()).unwrap();
    assert_eq!(tables.map(rows), before);
}

/// `shielded.sqlite` gains a column and tables at its next open; the notes'
/// tree and an unfinished spend are read as they were, and the snapshot
/// keeps the release's file.
#[test]
fn the_shielded_store_opens_and_the_snapshot_keeps_the_releases() {
    let f = made("extended");
    let path = f.net.join("shielded.sqlite");
    let original = tables(&path);
    let wallet: [u8; 32] = Connection::open(&path)
        .unwrap()
        .query_row("SELECT wallet_id FROM shielded_pending_spends", [], |r| {
            r.get(0)
        })
        .unwrap();
    let (snapshot, _) = start(&f, now()).unwrap();
    let store = FileBackedShieldedStore::open_path(&path, 100).unwrap();
    assert_eq!(store.tree_size().unwrap(), 5);
    let spends = store
        .pending_redrives(SubwalletId {
            wallet_id: wallet,
            account_index: 0,
        })
        .unwrap();
    assert_eq!(spends.len(), 1);
    assert_eq!(spends[0].nullifiers, [[0xc2; 32]]);
    assert_eq!(spends[0].st_bytes, vec![0xc3; 90]);
    assert_eq!(spends[0].anchor, store.tree_anchor().unwrap());
    drop(store);
    let conn = Connection::open(&path).unwrap();
    assert!(has_column(&conn, "shielded_pending_spends", "spend_context").unwrap());
    let recipients: i64 = conn
        .query_row("SELECT count(*) FROM shielded_tip_recipients", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(recipients, 1);
    assert_eq!(tables(&snapshot.dir().join("shielded.sqlite")), original);
}

/// The way back: whatever this version wrote since, each store is the
/// release's file again, byte for byte the snapshot of it.
#[test]
fn a_restore_gives_back_the_releases_files() {
    for name in every_store() {
        let f = store(name);
        let original: Vec<_> = STORE_FILES.iter().map(|s| tables(&f.net.join(s))).collect();
        let (snapshot, _) = start(&f, now()).unwrap();
        start(&f, later(60)).unwrap();
        exec(
            &f.wallet(),
            "UPDATE core_utxos SET value = value + 1; DELETE FROM core_transactions",
        );
        let SnapshotState::Verified(offered) = snapshot_state(&f.net).unwrap() else {
            panic!("{name}: the backup is offered");
        };
        assert_eq!(offered.manifest_sha256(), snapshot.manifest_sha256());
        crate::token::reset_opened_for_test();
        request_restore(&f.net, &offered).unwrap();
        run_pending_restore(&f.net, later(120), &|_, _| Ok(()))
            .unwrap()
            .unwrap();
        for (file, original) in STORE_FILES.iter().zip(&original) {
            assert_eq!(&tables(&f.net.join(file)), original, "{name}: {file}");
        }
        for file in offered.files() {
            assert_eq!(
                sha256_file(&f.net.join(&file.name)).unwrap(),
                file.sha256,
                "{name}: {}",
                file.name
            );
        }
        assert_eq!(migrated(&f.net), Some(false), "{name}");
        assert!(f.net.join(UPGRADE_BACKUPS_DIR).join(RESTORED_MARK).exists());
        assert!(restored_mark(&f.net).unwrap().is_some());
        // Upstream names its own backup by the second it takes it in.
        fs::remove_dir_all(f.net.join("backups/auto")).unwrap();
        finish(&f);
        assert_eq!(history(&f.wallet()), embedded(), "{name}: upgraded again");
        crate::token::reset_opened_for_test();
    }
}

/// A wallet a 1.0 release had upgraded from 0.x still has that upgrade's
/// backup, a file the release itself has moved on from. This upgrade takes
/// its own and offers only that.
#[test]
fn an_earlier_upgrades_backup_is_neither_reused_nor_offered() {
    let f = made("from-v0.1.0-retired");
    let earlier = made_earlier_backup(&f);
    let kept = tree(earlier.dir());
    let (snapshot, _) = start(&f, now()).unwrap();
    assert_ne!(snapshot.dir(), earlier.dir());
    assert_eq!(snapshot.refinery_max(), 27);
    let SnapshotState::Verified(offered) = snapshot_state(&f.net).unwrap() else {
        panic!("this upgrade's backup is offered");
    };
    assert_eq!(offered.dir(), snapshot.dir());
    assert_eq!(tree(earlier.dir()), kept);
}

/// The restore of `f`'s backup, and the release's file read by the next
/// start of this build: refused again, unchanged, with the earlier version
/// named as the one to go on with.
fn goes_back_to_the_release(f: &Fixture, original: &BTreeMap<String, String>) {
    let SnapshotState::Verified(offered) = snapshot_state(&f.net).unwrap() else {
        panic!("the backup is offered");
    };
    crate::token::reset_opened_for_test();
    request_restore(&f.net, &offered).unwrap();
    run_pending_restore(&f.net, later(120), &|_, _| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(&tables(&f.wallet()), original);
    let again = fails_its_rehearsal(f, later(180));
    let screen = screen_for(&again, ProvedState::read(&f.net, true)).unwrap();
    assert_eq!(screen.way_out, WayOut::Previous);
    assert_eq!(&tables(&f.wallet()), original, "still the release's file");
}

/// A start whose rehearsal can't load the wallet.
fn fails_its_rehearsal(f: &Fixture, at: SystemTime) -> StoreUpgradeError {
    LOAD_FOR_TEST.set(Some(|| {
        platform_wallet::changeset::PersistenceError::backend("not readable")
    }));
    match crate::prepare_with(&f.net, build(), at).unwrap().precheck {
        Precheck::Refuse {
            reason: reason @ StoreUpgradeError::UpgradeRehearsalFailed { .. },
        } => reason,
        other => panic!("{other:?}"),
    }
}

/// A converted file that a later start's rehearsal fails on: no released
/// version opens it, so the screen offers the backup, and the restore gives
/// the release's file back.
#[test]
fn a_converted_file_that_fails_a_later_rehearsal_offers_its_backup() {
    for name in ["v1.0.1", "from-v0.3.0-pending"] {
        let f = store(name);
        let original = tables(&f.wallet());
        convert_only(&f, now()).unwrap();
        let before = tree(&f.root);
        let failed = fails_its_rehearsal(&f, later(60));
        assert_eq!(tree(&f.root), before, "{name}: nothing written");
        let way_out = || {
            screen_for(&failed, ProvedState::read(&f.net, false))
                .unwrap()
                .way_out
        };
        assert_eq!(way_out(), WayOut::Restore, "{name}");

        let SnapshotState::Verified(backup) = snapshot_state(&f.net).unwrap() else {
            panic!("{name}: a backup");
        };
        let kept = backup.dir().join(STORE_FILES[0]);
        let bytes = fs::read(&kept).unwrap();
        fs::write(&kept, b"torn").unwrap();
        assert_ne!(way_out(), WayOut::Restore, "{name}: a torn backup");
        fs::write(&kept, bytes).unwrap();
        exec(&f.wallet(), "UPDATE core_utxos SET value = value + 1");
        assert_ne!(way_out(), WayOut::Restore, "{name}: a backup of other data");
        exec(&f.wallet(), "UPDATE core_utxos SET value = value - 1");
        assert_eq!(way_out(), WayOut::Restore, "{name}");
        goes_back_to_the_release(&f, &original);
    }
}

/// The library failing to open the file this start converted offers the
/// backup; nothing else that stops an open does.
#[test]
fn a_failed_open_of_a_file_just_converted_offers_its_backup() {
    use platform_wallet_storage::WalletStorageError as W;
    let error = |f: &Fixture, source: W| StoreUpgradeError::PersisterOpen {
        dir: f.net.clone(),
        source: Box::new(source),
    };
    let way_out = |f: &Fixture, source: W| {
        crate::copy::failed_open_screen(&error(f, source), &f.net).map(|s| s.way_out)
    };
    let f = store("v1.0.1");
    let original = tables(&f.wallet());
    assert_eq!(way_out(&f, W::SchemaHistoryMissing), None, "not upgraded");
    convert_only(&f, now()).unwrap();
    assert_eq!(way_out(&f, W::SchemaHistoryMissing), Some(WayOut::Restore));
    assert_eq!(
        way_out(
            &f,
            W::BackupDestinationExists {
                path: f.net.clone()
            }
        ),
        None
    );
    assert_eq!(
        way_out(
            &f,
            W::SchemaVersionUnsupported {
                found: 99,
                max_supported: 36
            }
        ),
        None
    );
    goes_back_to_the_release(&f, &original);

    let g = store("v1.0.1");
    start(&g, now()).unwrap();
    assert_eq!(
        way_out(&g, W::SchemaHistoryMissing),
        None,
        "it has opened: it may hold more than the backup"
    );
}

/// The app repairs a converted file before upstream migrates it, and the start
/// stops there, more than once. The release's backup stays this wallet's; one
/// more change that nobody noted retires it.
#[test]
fn a_repair_of_a_converted_file_leaves_the_releases_backup_its_own() {
    for f in [store("v1.0.1"), fixture("v0.2.0")] {
        let (backup, _) = convert_only(&f, now()).unwrap();
        let change = |noted: bool| {
            let mut conn = rusqlite::Connection::open(f.wallet()).unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute("UPDATE core_utxos SET value = value + 1", [])
                .unwrap();
            if noted {
                crate::note_repair(&f.net, &tx).unwrap();
                assert_eq!(crate::snapshot::of_live(&f.net, &backup), Some(true));
            }
            tx.commit().unwrap();
            crate::snapshot::of_live(&f.net, &backup)
        };
        assert_eq!(change(true), Some(true));
        assert_eq!(change(true), Some(true));
        let kept = take_snapshot(&f.net, later(30)).unwrap();
        assert_eq!(kept.dir(), backup.dir());
        assert_eq!(change(false), Some(false));
    }
}

/// A copy of a converted file is one no released build opens: under the name
/// of a before-upgrade backup it still doesn't count as one.
#[test]
fn a_copy_of_a_converted_file_never_passes_for_the_releases_backup() {
    for f in [store("v1.0.1"), fixture("v0.2.0")] {
        let (genuine, _) = convert_only(&f, now()).unwrap();
        assert_eq!(crate::snapshot::of_live(&f.net, &genuine), Some(true));
        let backups = genuine.dir().parent().unwrap().to_path_buf();
        let aside = f.root.join("aside");
        std::fs::rename(genuine.dir(), &aside).unwrap();
        let copy = take_snapshot(&f.net, later(30)).unwrap();
        assert!(copy.between());
        let posing = backups.join("before-upgrade-20991231T000000Z");
        std::fs::rename(copy.dir(), &posing).unwrap();
        let posing = crate::snapshot::read_snapshot(&posing, false).unwrap();
        assert_eq!(crate::snapshot::of_live(&f.net, &posing), Some(false));
    }
}

fn made_earlier_backup(f: &Fixture) -> SnapshotInfo {
    let g = fixture("v0.1.0");
    let of = take_snapshot(&g.net, now() - Duration::from_secs(86_400)).unwrap();
    let to = f.net.join(UPGRADE_BACKUPS_DIR);
    if !to.exists() {
        crate::fsx::create_private_dir(&to).unwrap();
    }
    let dir = to.join(of.dir().file_name().unwrap());
    copy_tree(of.dir(), &dir);
    crate::snapshot::read_snapshot(&dir, false).unwrap()
}

/// Between the conversion and upstream's migration the file carries a row
/// every released build refuses by: a fork version none of them published,
/// in a history table exactly as they expect it.
#[test]
fn a_converted_file_is_one_every_released_build_refuses() {
    for name in every_store() {
        let f = store(name);
        let versions = classify_versions(&f);
        convert_only(&f, now()).unwrap();
        let conn = Connection::open(f.wallet()).unwrap();
        assert_eq!(history(&f.wallet()), embedded()[..23], "{name}");
        let objects = crate::sql::objects_on(&conn, fork::FORK_HISTORY).unwrap();
        assert_eq!(
            objects[1].2,
            Some(crate::sql::normalize_sql(fork::FORK_HISTORY_SQL)),
            "{name}"
        );
        assert!(!has_table(&conn, fork::FORK_HISTORY_RETIRED).unwrap());
        let mut guarded = versions.clone();
        guarded.insert(fork::GUARD.version);
        assert!(!fork::published_sets().contains(&guarded), "{name}");
        assert_eq!(migrated(&f.net), Some(true), "{name}");
        assert_eq!(
            classify_versions(&f),
            versions,
            "{name}: this build goes on"
        );
    }
}

#[test]
fn a_start_stopped_at_any_step_goes_on_to_the_same_store() {
    let steps = [
        ("snapshot.after_file", 0),
        ("snapshot.after_file", 2),
        ("snapshot.before_marker", 0),
        ("reconcile.after_lineage", 0),
        ("reconcile.after_drop", 0),
    ];
    for name in ["v1.0.3-rc.1", "extended", "from-v0.3.0-pending"] {
        let whole = store(name);
        finish(&whole);
        let want = tables(&whole.wallet());
        for (point, after) in steps {
            let f = store(name);
            let original = tables(&f.wallet());
            arm_fault(point, after);
            let stopped = start(&f, now()).unwrap_err();
            disarm_fault();
            assert!(
                matches!(stopped, StoreUpgradeError::InjectedFault(p) if p == point),
                "{stopped:?}"
            );
            assert_eq!(tables(&f.wallet()), original, "{name} {point}: rolled back");
            assert_eq!(migrated(&f.net), Some(false), "{name} {point}");
            finish(&f);
            assert_eq!(tables(&f.wallet()), want, "{name} {point}");
        }
        let f = store(name);
        let (snapshot, _) = convert_only(&f, now()).unwrap();
        let (again, outcome) = start(&f, later(60)).unwrap();
        assert!(matches!(outcome, Outcome::Pending { notice: None, .. }));
        assert_eq!(
            again.dir(),
            snapshot.dir(),
            "{name}: the one backup is kept"
        );
        arm_fault("reconcile.after_retire", 0);
        start(&f, later(120)).unwrap_err();
        disarm_fault();
        finish(&f);
        assert_eq!(
            tables(&f.wallet()),
            want,
            "{name}: stopped at the last step"
        );
    }
}

/// `change` makes a file no release wrote: refused with `cause`, nothing in
/// the data root written, and the version used before stays the way out.
fn refuses(name: &str, change: &str, cause: RefusedCause) {
    let f = store(name);
    exec(&f.wallet(), change);
    let before = tree(&f.root);
    let found = precheck_with(&f.net, build()).unwrap();
    let Precheck::Refuse { reason } = found else {
        panic!("{change}: {found:?}");
    };
    assert_eq!(RefusedCause::of(&reason), Some(cause), "{change}: {reason}");
    let prepared = crate::prepare_with(&f.net, build(), now()).unwrap();
    assert!(prepared.snapshot.is_none());
    let screen = screen_for(&reason, ProvedState::read(&f.net, false)).unwrap();
    assert_ne!(screen.way_out, WayOut::Restore, "{change}");
    assert_eq!(tree(&f.root), before, "{change}");
}

#[test]
fn refuses_a_history_no_release_wrote() {
    use RefusedCause::*;
    let row = |v: i64, name: &str| {
        format!(
            "INSERT INTO refinery_schema_history VALUES ({v}, '{name}', '2026-12-01T00:00:00Z', '1')"
        )
    };
    for last in 20..27 {
        refuses(
            "v1.0.1",
            &format!("DELETE FROM refinery_schema_history WHERE version > {last}"),
            HistoryMismatch,
        );
    }
    for gone in [3, 20, 21, 24] {
        refuses(
            "v1.0.1",
            &format!("DELETE FROM refinery_schema_history WHERE version = {gone}"),
            HistoryMismatch,
        );
    }
    for changed in [
        "SET checksum = '1' WHERE version = 9",
        "SET checksum = '1' WHERE version = 25",
        "SET name = 'other' WHERE version = 23",
        "SET name = 'other' WHERE version = 27",
    ] {
        refuses(
            "v1.0.1",
            &format!("UPDATE refinery_schema_history {changed}"),
            HistoryMismatch,
        );
    }
    refuses("v1.0.1", &row(28, "later"), HistoryMismatch);
    refuses("v1.0.1", &row(99, "later"), TooNew);
}

#[test]
fn refuses_a_schema_no_release_wrote() {
    use RefusedCause::ShapeMismatch;
    for change in [
        "CREATE TABLE extra (a INTEGER)",
        "CREATE INDEX extra ON core_utxos(value)",
        "CREATE VIEW extra AS SELECT * FROM wallets",
        "CREATE TRIGGER extra AFTER DELETE ON wallets BEGIN SELECT 1; END",
        "ALTER TABLE contacts ADD COLUMN extra INTEGER",
        "ALTER TABLE core_instant_locks DROP COLUMN verified",
        "DROP INDEX idx_core_block_spends_height",
        "DROP TABLE core_dismissed_txids",
        "DROP TABLE core_block_spends_migrated",
        "CREATE TABLE core_dropped_unsigned_spends (id INTEGER PRIMARY KEY)",
        "CREATE TABLE dw_fork_schema_history (version int4 PRIMARY KEY)",
    ] {
        refuses("v1.0.1", change, ShapeMismatch);
    }
    refuses(
        "from-v0.3.0-pending",
        "DROP TABLE core_dropped_unsigned_spends",
        ShapeMismatch,
    );
    refuses(
        "from-v0.3.0-pending",
        "UPDATE dw_fork_schema_history SET checksum = '1' WHERE version = 2",
        ShapeMismatch,
    );
    refuses(
        "from-v0.1.0-retired",
        "INSERT INTO dw_fork_schema_history_retired VALUES (6, 'later', '2026-12-01T00:00:00Z', '1')",
        RefusedCause::ForkUnsupported,
    );
}

/// A 1.0 app that was killed leaves its last writes in the store's log: they
/// are converted, are in the backup, and come back with it.
#[test]
fn a_store_whose_app_was_killed_keeps_its_last_writes() {
    let killed = || {
        let f = fixture("v1.0.1");
        let log = data().join("v1.0.1-killed.sqlite-wal");
        fs::copy(log, f.net.join("wallet.sqlite-wal")).unwrap();
        let (app, open) = (f.net.join("app.sqlite"), f.root.join("open.sqlite"));
        fs::copy(&app, &open).unwrap();
        let conn = Connection::open(&open).unwrap();
        conn.execute_batch(
            "INSERT INTO settings_kv (scope, key, value) VALUES ('test', 'last write', '1')",
        )
        .unwrap();
        assert_eq!(fs::read(&open).unwrap(), fs::read(&app).unwrap());
        fs::copy(f.root.join("open.sqlite-wal"), f.net.join("app.sqlite-wal")).unwrap();
        f
    };
    let app_kept = |f: &Fixture| {
        let conn = Connection::open(f.net.join("app.sqlite")).unwrap();
        let sql = "SELECT EXISTS (SELECT 1 FROM settings_kv WHERE key = 'last write')";
        conn.query_row(sql, [], |r| r.get::<_, bool>(0)).unwrap()
    };
    let dump = |file: &str| -> Vec<String> {
        let text = fs::read_to_string(data().join(file)).unwrap();
        text.lines().map(str::to_string).collect()
    };
    let want = dump("v1.0.1-killed.loaded.txt");
    assert_ne!(want, dump("v1.0.1.loaded.txt"), "the log holds a payment");

    let f = killed();
    let (snapshot, _) = start(&f, now()).unwrap();
    start(&f, later(60)).unwrap();
    let (persister, _token) = open_and_load(&f.net);
    assert_eq!(loaded(&persister, &f.wallet()), want);
    drop(persister);
    assert!(app_kept(&f));

    crate::token::reset_opened_for_test();
    request_restore(&f.net, &snapshot).unwrap();
    run_pending_restore(&f.net, later(120), &|_, _| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(tables(&f.wallet()), tables(&killed().wallet()));
    assert!(app_kept(&f), "in the backup too");
}

/// SQLite's own statistics, as a database tool's ANALYZE leaves them, are no
/// change of the schema.
#[test]
fn an_analyzed_file_is_converted() {
    let f = store("v1.0.1");
    exec(&f.wallet(), "ANALYZE");
    assert!(has_table(&Connection::open(f.wallet()).unwrap(), "sqlite_stat1").unwrap());
    let (_, outcome) = start(&f, now()).unwrap();
    assert!(matches!(outcome, Outcome::Pending { .. }));
    finish(&f);
}

/// The one guard row on a file that was not converted is not ours.
#[test]
fn refuses_a_guard_beside_the_release_numbering() {
    let row = format!(
        "INSERT INTO dw_fork_schema_history VALUES ({}, '{}', '2026-12-01T00:00:00Z', '{}')",
        fork::GUARD.version,
        fork::GUARD.name,
        fork::GUARD.checksum
    );
    refuses("from-v0.3.0-pending", &row, RefusedCause::ShapeMismatch);
}

#[test]
fn a_write_protected_file_is_refused_unchanged() {
    let f = store("v1.0.1");
    let as_before = fs::metadata(f.wallet()).unwrap().permissions();
    let mut protected = as_before.clone();
    protected.set_readonly(true);
    fs::set_permissions(f.wallet(), protected).unwrap();
    let before = tree(&f.root);
    let found = precheck_with(&f.net, build()).unwrap();
    assert!(
        matches!(
            &found,
            Precheck::Refuse {
                reason: StoreUpgradeError::UpgradeCopyUnwritable { .. }
            }
        ),
        "{found:?}"
    );
    assert_eq!(tree(&f.root), before);
    // Windows deletes no protected file.
    fs::set_permissions(f.wallet(), as_before).unwrap();
}

/// Another program holds the file: nothing is written, and the start after
/// it lets go upgrades.
#[test]
fn a_file_in_use_is_left_alone_until_it_is_free() {
    let f = store("v1.0.1");
    let snapshot = crate::prepare_with(&f.net, build(), now())
        .unwrap()
        .snapshot
        .unwrap();
    let original = tables(&f.wallet());
    let other = Connection::open(f.wallet()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let held = reconcile_fork_store(&config(&f.net), &snapshot, build()).unwrap_err();
    assert!(held.file_unchanged(), "{held:?}");
    assert_eq!(RefusedCause::of(&held), None, "{held:?}: retried");
    other.execute_batch("ROLLBACK").unwrap();
    drop(other);
    assert_eq!(tables(&f.wallet()), original);
    finish(&f);
}

/// The file changed after its snapshot: no conversion against a backup of
/// other data.
#[test]
fn a_snapshot_of_other_data_stops_the_conversion() {
    let f = store("v1.0.1");
    let snapshot = take_snapshot(&f.net, now()).unwrap();
    exec(&f.wallet(), "UPDATE core_utxos SET value = value + 1");
    let original = tables(&f.wallet());
    let err = reconcile_fork_store(&config(&f.net), &snapshot, build()).unwrap_err();
    assert!(
        matches!(err, StoreUpgradeError::SnapshotInvalid { .. }),
        "{err:?}"
    );
    assert_eq!(tables(&f.wallet()), original);
    let fresh = take_snapshot(&f.net, later(1)).unwrap();
    assert_ne!(fresh.dir(), snapshot.dir());
}

/// A kill during a write of a store that isn't in WAL mode, as a restored
/// folder's: the next start puts the data before that write back and goes on.
#[test]
fn a_write_cut_short_outside_wal_mode_is_undone() {
    for name in ["wallet.sqlite", "app.sqlite"] {
        let f = store("extended");
        let path = f.net.join(name);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 1; PRAGMA cache_spill = 1;",
        )
        .unwrap();
        let original = tables(&path);
        let fill = "CREATE TABLE cut (a); INSERT INTO cut \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000) \
             SELECT randomblob(1000) FROM n;";
        conn.execute_batch(&format!("BEGIN IMMEDIATE; {fill}"))
            .unwrap();
        let journal = f.net.join(format!("{name}-journal"));
        let (db, log) = (std::fs::read(&path), std::fs::read(&journal));
        conn.execute_batch("ROLLBACK").unwrap();
        drop(conn);
        std::fs::write(&path, db.unwrap()).unwrap();
        std::fs::write(&journal, log.unwrap()).unwrap();

        let snapshot = take_snapshot(&f.net, now()).unwrap();
        assert_eq!(tables(&path), original, "{name}");
        assert_eq!(tables(&snapshot.dir().join(name)), original, "{name}");
        finish(&f);
    }
}

const CHILD: &str = "DWSU_START_CHILD";

fn at(root: &Path) -> Fixture {
    Fixture {
        _tmp: private_tempdir(),
        root: root.to_path_buf(),
        net: root.join("regtest"),
    }
}

/// A whole start in a process of its own, killed at moments spread over the
/// time it takes: whatever it had done, the starts after it end in the store
/// an undisturbed upgrade ends in, and a file not yet converted still is the
/// release's.
#[test]
fn a_start_killed_at_any_moment_goes_on_to_the_same_store() {
    if let Some(root) = std::env::var_os(CHILD) {
        start(&at(Path::new(&root)), later(30)).unwrap();
        return;
    }
    let whole = store("extended");
    let original = tables(&whole.wallet());
    let run = |f: &Fixture| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::release_1_0::a_start_killed_at_any_moment_goes_on_to_the_same_store",
            ])
            .env(CHILD, &f.root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let begun = std::time::Instant::now();
    assert!(run(&whole).wait().unwrap().success());
    let takes = begun.elapsed();
    finish(&whole);
    let want = tables(&whole.wallet());
    const KILLS: u32 = 16;
    std::thread::scope(|s| {
        for lane in 0..4 {
            let (run, want, original) = (&run, &want, &original);
            s.spawn(move || {
                for k in (lane..KILLS).step_by(4) {
                    let f = store("extended");
                    let mut child = run(&f);
                    std::thread::sleep(takes * (k + 1) / (KILLS + 1));
                    child.kill().unwrap();
                    child.wait().unwrap();
                    if migrated(&f.net) == Some(false) {
                        assert_eq!(&tables(&f.wallet()), original, "kill {k}");
                    }
                    finish(&f);
                    assert_eq!(&tables(&f.wallet()), want, "kill {k}");
                    assert!(matches!(
                        snapshot_state(&f.net).unwrap(),
                        SnapshotState::Verified(_)
                    ));
                }
            });
        }
    });
}

/// Each store as the upgrade leaves it at its stages, for the released code
/// to be run on (`data/release-1.0/generator.rs`, `conv_old_app`).
#[test]
#[ignore = "writes to DWSU_STAGES_OUT; run by hand beside a released build's tests"]
fn write_each_stage() {
    let out = PathBuf::from(std::env::var_os("DWSU_STAGES_OUT").unwrap());
    crate::fsx::create_private_dir(&out).unwrap();
    for name in every_store() {
        let f = store(name);
        let keep = |stage: &str| {
            exec(&f.wallet(), "PRAGMA wal_checkpoint(TRUNCATE)");
            copy_tree(&f.net, &out.join(format!("{name}--{stage}")));
        };
        let (snapshot, _) = convert_only(&f, now()).unwrap();
        keep("converted");
        start(&f, later(30)).unwrap();
        keep("migrated");
        finish(&f);
        keep("retired");
        crate::token::reset_opened_for_test();
        request_restore(&f.net, &snapshot).unwrap();
        run_pending_restore(&f.net, later(120), &|_, _| Ok(()))
            .unwrap()
            .unwrap();
        copy_tree(&f.net, &out.join(format!("{name}--restored")));
    }
}
