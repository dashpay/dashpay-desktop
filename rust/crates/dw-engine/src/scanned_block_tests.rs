//! What is stored of the block a wallet was scanned to, and what is not.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use dash_spv::{BlockHeadersProgress, EventHandler, SyncProgress, SyncState};
use dashcore::BlockHash;

use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, foreign, fresh_address, funding, header_chain, wait_stored,
};
use super::{BIRTH, balances, engine_wallet, mined, reopen};
use crate::off_chain::{Entry, Thing};
use crate::scanned_block::{Block, ScannedBlock};
use crate::session::NetworkSession;
use crate::{Engine, WalletId};

fn hash(byte: u8) -> BlockHash {
    BlockHash::from_byte_array([byte; 32])
}

fn block(height: u32, byte: u8) -> Block {
    let hash = hash(byte);
    Block { height, hash }
}

pub(super) fn headers(session: &NetworkSession, state: SyncState) {
    headers_up_to(session, state, TIP);
}

pub(super) fn headers_up_to(session: &NetworkSession, state: SyncState, tip: u32) {
    let mut headers = BlockHeadersProgress::default();
    headers.set_state(state);
    headers.update_tip_height(tip);
    headers.update_target_height(tip);
    let mut progress = SyncProgress::default();
    progress.update_headers(headers);
    session.hub.tracker().set_running(true);
    session.hub.on_progress(&progress);
}

/// Writes now what the session's own loop writes as the scan moves on.
fn stored(engine: &Engine, session: &NetworkSession, id: WalletId) -> Option<ScannedBlock> {
    engine.block_on(session.write_scanned_blocks());
    engine.block_on(session.scanned_block(id)).unwrap()
}

fn noted(engine: &Engine, session: &NetworkSession, id: WalletId) -> Vec<Entry> {
    engine.block_on(session.replaced_blocks(id)).unwrap()
}

fn only(block: Block) -> Option<ScannedBlock> {
    Some(ScannedBlock {
        block,
        chain_lock: None,
    })
}

#[test]
fn the_block_a_scan_reached_is_stored_once_the_headers_are_synced() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    header_chain(&session, &[(TIP, hash(1)), (TIP - 2, hash(2))]);
    headers(&session, SyncState::Syncing);
    assert_eq!(stored(&engine, &session, id), None, "on their way");
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));

    // It outlives the session, and a header that is gone proves nothing.
    let session = reopen(&engine, session);
    header_chain(&session, &[]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
}

#[test]
fn a_replaced_block_is_noted_before_the_next_one_is_stored() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    header_chain(&session, &[(TIP, hash(1))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));

    header_chain(&session, &[(TIP, hash(4)), (TIP + 1, hash(5))]);
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    assert_eq!(stored(&engine, &session, id), only(block(TIP + 1, 5)));
    let noted = noted(&engine, &session, id);
    let [entry] = &noted[..] else {
        panic!("{noted:?}");
    };
    assert_eq!((entry.block(), entry.chain), (block(TIP, 1), hash(4)));
    assert!(matches!(entry.thing, Thing::Scanned { .. }), "{entry:?}");
}

/// The network replaces the stored block between two reads of the headers,
/// whichever they are: either nothing is stored or the old one is noted.
#[test]
fn a_block_replaced_between_two_reads_is_never_lost() {
    for switch in 1..=6 {
        let (_dir, engine, session, id) = engine_wallet();
        mined(&engine, &session, id, TIP, vec![foreign()]);
        header_chain(&session, &[(TIP, hash(1))]);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));

        // The wallet has the next block of the old chain, and then of the new.
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let read = Arc::clone(&reads);
        session.hub.attach_headers(Arc::new(move |height| {
            let new = read.fetch_add(1, SeqCst) >= switch;
            let hash = match (new, height) {
                (false, TIP) => Some(hash(1)),
                (false, _) => Some(hash(2)),
                (true, TIP) => Some(hash(4)),
                (true, _) => Some(hash(5)),
            };
            Box::pin(async move { hash })
        }));
        mined(&engine, &session, id, TIP + 1, vec![foreign()]);
        engine.block_on(session.write_scanned_blocks());
        reads.fetch_max(switch, SeqCst);
        engine.block_on(session.write_scanned_blocks());
        engine.block_on(session.write_scanned_blocks());
        let now = engine.block_on(session.scanned_block(id)).unwrap();
        let noted = noted(&engine, &session, id);
        assert_eq!(now, only(block(TIP + 1, 5)), "{switch}");
        let old = |e: &Entry| e.block() == block(TIP, 1) || e.block() == block(TIP + 1, 2);
        assert!(noted.iter().any(old), "{switch}: {noted:?}");
    }
}

/// Only a scan that starts as low as the replaced block takes the wallet back
/// says already what that does; one that starts higher does not. What is stored
/// is never above where it stands.
#[test]
fn a_replay_covers_a_replaced_block_only_from_as_low() {
    for (from, covers) in [(TIP - 1, false), (BIRTH - 1, true)] {
        let (_dir, engine, session, id) = engine_wallet();
        mined(&engine, &session, id, TIP, vec![foreign()]);
        header_chain(&session, &[(TIP, hash(1))]);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));

        let replay = Arc::clone(&session.live().unwrap().replay);
        engine
            .block_on(replay.note_rewind(id, from, TIP + 9, 0))
            .unwrap();
        header_chain(&session, &[(from, hash(3)), (TIP, hash(4))]);
        assert_eq!(stored(&engine, &session, id), only(block(from, 3)));
        let noted = noted(&engine, &session, id);
        assert_eq!(noted.is_empty(), covers, "{from}: {noted:?}");
    }
}

/// A payment the wallet's store has in a block the network replaced is noted, in
/// an open wallet and in a closed one, and nothing about the wallet changes. It
/// goes from the note once its block is back.
#[test]
fn a_payment_in_a_replaced_block_is_noted_and_the_wallet_stays_as_it_is() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    wait_stored(&session, id, &[paid.txid()]);
    let there = (session.hub.history).read_wallet(&id, |h| {
        h.txs[&paid.txid()]
            .context
            .block_info()
            .unwrap()
            .block_hash()
    });
    let check = |chain: &[(u32, BlockHash)]| {
        header_chain(&session, chain);
        engine.block_on(session.note_replaced_blocks());
        noted(&engine, &session, id)
    };
    assert_eq!(check(&[(FUNDED_AT, there)]), [], "on the chain");
    assert_eq!(check(&[]), [], "no header there");
    let replaced = Entry {
        thing: Thing::Held,
        height: FUNDED_AT,
        stored: there,
        chain: hash(9),
        followed: false,
    };
    let before = balances(&session, id);
    let only = std::slice::from_ref(&replaced);
    assert_eq!(check(&[(FUNDED_AT, hash(9))]), only);
    assert_eq!(balances(&session, id), before);
    assert_eq!(check(&[]), only, "nothing is known now");
    assert_eq!(check(&[(FUNDED_AT, there)]), [], "back on the chain");

    engine.block_on(session.unload_wallet(id)).unwrap();
    assert_eq!(check(&[(FUNDED_AT, hash(9))]), only, "closed");
}

/// A block is replaced while its hash is read.
#[test]
fn a_header_that_changes_while_it_is_read_is_not_stored() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let read = Arc::new(AtomicBool::new(false));
    session.hub.attach_headers(Arc::new(move |_| {
        let again = read.swap(true, SeqCst);
        Box::pin(async move { Some(hash(if again { 7 } else { 6 })) })
    }));
    headers(&session, SyncState::Synced);
    engine.block_on(session.write_scanned_blocks());
    let first = engine.block_on(session.scanned_block(id)).unwrap();
    assert_ne!(first, only(block(TIP, 6)));
}

#[test]
fn the_highest_chain_lock_up_to_the_block_is_stored_with_it() {
    for (lock, on_chain, with) in [
        (TIP - 3, true, Some(block(TIP - 3, 2))),
        (TIP - 3, false, None),
        (TIP + 1, true, Some(block(TIP, 1))),
    ] {
        let (_dir, engine, session, id) = engine_wallet();
        mined(&engine, &session, id, TIP, vec![foreign()]);
        let there = if on_chain { hash(2) } else { hash(9) };
        header_chain(&session, &[(lock, there), (TIP, hash(1))]);
        session.hub.note_chainlock(lock, hash(2));
        headers(&session, SyncState::Synced);
        let written = stored(&engine, &session, id).unwrap();
        assert_eq!((written.block, written.chain_lock), (block(TIP, 1), with));
    }
}

/// What the headers saved on the device say at a start: a wallet above the last
/// one is scanned again from there. Without one, or with one that does not read,
/// nothing is known and nothing changes; and a rescan under way keeps its place.
#[test]
fn a_start_takes_a_wallet_back_only_to_a_saved_header() {
    use crate::chain_gaps::tests::write_headers;
    let at = TIP + 200;
    for (saved, under_way, reached) in [
        ("none", None, None),
        ("unreadable", None, None),
        ("up to the wallet", None, None),
        ("below the wallet", None, Some(at - 5)),
        ("below the wallet", Some(at - 50), Some(at - 50)),
        ("none", Some(at - 50), Some(at - 50)),
    ] {
        let case = format!("{saved}, {under_way:?}");
        let (_dir, engine, session, id) = engine_wallet();
        mined(&engine, &session, id, at, vec![foreign()]);
        let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
        let stored = || crate::store::stored_heights(&db, &id.0).unwrap().0;
        super::own_spend_disk_tests::eventually("it is stored", || stored() == Some(at));
        let replay = Arc::clone(&session.live().unwrap().replay);
        if let Some(from) = under_way {
            engine
                .block_on(replay.note_rewind(id, from, at + 9, 0))
                .unwrap();
        }
        let before = engine.block_on(replay.get(id)).unwrap();
        drop(replay);
        let data = session.data_dir().to_path_buf();
        match saved {
            "up to the wallet" => write_headers(&data, 0, |place| place <= at),
            "below the wallet" => write_headers(&data, 0, |place| place <= at - 5),
            "unreadable" => {
                write_headers(&data, 0, |place| place <= at - 5);
                let file = data.join("spv/block_headers/segment_000000.dat");
                std::fs::write(file, b"another form").unwrap();
            }
            _ => assert!(!data.join("spv/block_headers").exists()),
        }
        let session = reopen(&engine, session);
        let record = engine
            .block_on(session.live().unwrap().replay.get(id))
            .unwrap();
        assert_eq!(record.map(|r| r.reached), reached, "{case}");
        if under_way.is_some() {
            assert_eq!(record, before, "{case}");
        }
    }
}

/// The hash [`crate::chain_gaps::tests::write_headers`] saves everywhere.
const SAVED: u8 = 0xff;

/// A wallet with a payment in a block the chain replaced, as a session found it.
fn left_over() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    dashcore::Txid,
) {
    let (dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &[(FUNDED_AT, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 1);
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    (dir, engine, session, id, paid.txid())
}

fn reached(engine: &Engine, session: &NetworkSession, id: WalletId) -> Option<u32> {
    let replay = Arc::clone(&session.live().unwrap().replay);
    let record = engine.block_on(replay.get(id)).unwrap();
    record.map(|record| record.reached)
}

/// A payment that is in no block any more does not count after the next start.
/// Until its blocks are scanned again nothing abandons or sends it; after that it
/// has its normal choices, and no later start scans for it.
#[test]
fn a_left_over_payment_goes_at_the_next_start_and_only_once() {
    let (_dir, engine, session, id, txid) = left_over();
    assert_eq!(balances(&session, id).confirmed, COIN, "as before");

    let session = reopen(&engine, session);
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    let now = balances(&session, id);
    assert_eq!((now.confirmed, now.withheld), (0, COIN));
    let offers = |session: &Arc<NetworkSession>| {
        let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
        (extras.can_abandon, extras.can_resend)
    };
    assert_eq!(offers(&session), (false, false), "its scan is not back");
    let session = reopen(&engine, session);
    assert_eq!(offers(&session), (false, false), "nor after another start");
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));

    for height in FUNDED_AT..=TIP + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    assert!(!offers(&session).0, "not at the tip yet");
    headers(&session, SyncState::Synced);
    header_chain(
        &session,
        &[(FUNDED_AT, hash(SAVED)), (TIP + 1, hash(SAVED))],
    );
    engine.block_on(session.write_scanned_blocks());
    assert!(offers(&session).0, "Abandon is offered");
    // A later rescan has nothing to do with it.
    let replay = Arc::clone(&session.live().unwrap().replay);
    engine
        .block_on(replay.note_rewind(id, FUNDED_AT - 1, TIP + 9, 0))
        .unwrap();
    assert!(offers(&session).0, "nor hides it");
    engine.block_on(replay.settled());
    drop(replay);
    for height in FUNDED_AT..=TIP + 10 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("that is back too", || {
        reached(&engine, &session, id).is_none()
    });
    header_chain(&session, &[(FUNDED_AT, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id), [], "found only once");
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), None);
    assert_eq!(balances(&session, id).confirmed, 0);
}

/// A wallet can't be taken back, the only one at a start and one opened later: it
/// is loaded as it was, the note stays, and the next load takes it back.
#[test]
fn a_wallet_that_can_not_be_taken_back_is_loaded_as_it_was() {
    let (_dir, engine, session, id, txid) = left_over();
    let before = noted(&engine, &session, id);
    let as_it_was = |session: &Arc<NetworkSession>, case: &str| {
        assert_eq!(noted(&engine, session, id), before, "{case}");
        assert_eq!(reached(&engine, session, id), None, "{case}");
        assert_eq!(balances(session, id).confirmed, COIN, "{case}");
        let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
        assert!(!extras.can_abandon, "{case}: it is in a block");
    };
    // A wallet beside it, which knows of no replaced block, sends all the time.
    let (other, beside) = second_wallet(&engine, &session);
    let paid = (session.hub.history).read_wallet(&id, |h| h.txs[&txid].tx.clone());
    let sends = |session: &Arc<NetworkSession>, case: &str| {
        let answers = pays_and_signs(&engine, session, other, &beside);
        assert_eq!(answers, [Ok(()), Ok(())], "{case}: the other wallet");
        pays_and_signs(&engine, session, id, &paid)
    };
    let refused = [Err("storage"), Err("storage")];
    assert_eq!(sends(&session, "before"), [Ok(()), Ok(())]);
    let data = session.data_dir().to_path_buf();
    dw_appdb::fault::arm(&data, "off_chain.back", dw_appdb::fault::Stage::After);
    let session = reopen(&engine, session);
    as_it_was(&session, "a start");
    assert_eq!(sends(&session, "a start"), refused);

    engine.block_on(session.unload_wallet(id)).unwrap();
    let replay = Arc::clone(&session.live().unwrap().replay);
    replay.fail_writes.store(true, SeqCst);
    engine.block_on(session.load_wallet(id)).unwrap();
    replay.fail_writes.store(false, SeqCst);
    drop(replay);
    as_it_was(&session, "opened later");
    assert_eq!(sends(&session, "opened later"), refused);

    // Opened once more, it is taken back, and waits for its scan as always.
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    assert_eq!(balances(&session, id).confirmed, 0);
    let waits = [Err("rescan_in_progress"), Err("rescan_in_progress")];
    assert_eq!(sends(&session, "taken back"), waits);
    let to = fresh_address(&engine, &session, id);
    let new = funding(9, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![new.clone()]);
    for height in FUNDED_AT + 1..=TIP + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    let answers = pays_and_signs(&engine, &session, id, &new);
    assert_eq!(answers, [Ok(()), Ok(())], "scanned again");
}

/// A load that fails for a wallet that knows of nothing replaced holds nothing. One
/// that was cut short before does, though nothing is left of what it found.
#[test]
fn only_a_wallet_that_knows_a_replaced_block_waits_for_its_repair() {
    let (_dir, engine, session, id, txid) = left_over();
    let paid = (session.hub.history).read_wallet(&id, |h| h.txs[&txid].tx.clone());
    let fails_to_open = |change: &dyn Fn(&dw_appdb::AppDb)| {
        change(&session.live().unwrap().appdb);
        engine.block_on(session.unload_wallet(id)).unwrap();
        let replay = Arc::clone(&session.live().unwrap().replay);
        replay.fail_writes.store(true, SeqCst);
        engine.block_on(session.load_wallet(id)).unwrap();
        replay.fail_writes.store(false, SeqCst);
        pays_and_signs(&engine, &session, id, &paid)
    };
    let scope = dw_appdb::local_scope(&id.to_string());
    let note = |value: &str| {
        let (scope, value) = (scope.clone(), value.to_owned());
        move |db: &dw_appdb::AppDb| {
            db.set_setting(&scope, crate::off_chain::KEY, Some(&value))
                .unwrap()
        }
    };
    let empty = r#""replaced":[],"done":[],"compared":null,"awaited":[],"closed":null"#;
    let nothing = note(&format!(r#"[1,{{{empty},"started":null}}]"#));
    assert_eq!(fails_to_open(&nothing), [Ok(()), Ok(())]);
    let began = note(&format!(r#"[1,{{{empty},"started":{BIRTH}}}]"#));
    assert_eq!(fails_to_open(&began), [Err("storage"), Err("storage")]);
    // Something of it that is not stored meanwhile, as on a full disk, ends nothing.
    use platform_wallet::changeset::{PlatformWalletChangeSet, PlatformWalletPersistence};
    let store = Arc::clone(&session.live().unwrap().store);
    *store.fail_store.lock().unwrap() = Some(Box::new(|_| true));
    let changes = PlatformWalletChangeSet {
        core: Some(platform_wallet::changeset::CoreChangeSet {
            synced_height: Some(TIP + 1),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(store.store(id.0, changes).is_err());
    *store.fail_store.lock().unwrap() = None;
    drop(store);
    let answers = pays_and_signs(&engine, &session, id, &paid);
    assert_eq!(answers, [Err("storage"), Err("storage")], "still held");

    // Removed, nothing of it is left for a wallet of the same phrase.
    let wipe = session.vault().authorize(
        dw_vault::GrantPurpose::Wipe,
        Some(&id.0),
        dw_vault::Credential::None,
    );
    let removed = session.remove_wallet(id, wipe.unwrap().id);
    engine.block_on(removed).unwrap();
    let live = session.live().unwrap();
    assert!(!live.store.forks.followed.not_taken_back(id));
}

/// What a load can't tell neither ends a hold nor begins one: that it fails before it
/// has read anything, or that the headers it needs do not read. The next one that can
/// ends it, and so does another start of the app.
#[test]
fn a_load_that_can_not_tell_leaves_the_hold_as_it_was() {
    let (_dir, engine, session, id, _) = left_over();
    let held = |session: &NetworkSession| {
        (session.live().unwrap().store.forks.followed).not_taken_back(id)
    };
    let opens = |session: &Arc<NetworkSession>, stores: bool| {
        engine.block_on(session.unload_wallet(id)).unwrap();
        let replay = Arc::clone(&session.live().unwrap().replay);
        replay.fail_writes.store(!stores, SeqCst);
        engine.block_on(session.load_wallet(id)).unwrap();
        replay.fail_writes.store(false, SeqCst);
        held(session)
    };
    // The first read of the load fails.
    let fails_to_read = |session: &Arc<NetworkSession>| {
        let db = rusqlite::Connection::open(session.data_dir().join("app.sqlite")).unwrap();
        let scope = dw_appdb::local_scope(&id.to_string());
        let key = (scope, crate::scanned_block::KEY);
        let bytes =
            "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, CAST(x'ff' AS TEXT))";
        db.execute(bytes, (&key.0, key.1)).unwrap();
        let held = opens(session, true);
        let gone = "DELETE FROM settings_kv WHERE scope = ?1 AND key = ?2";
        assert_eq!(db.execute(gone, (&key.0, key.1)).unwrap(), 1);
        held
    };
    let folder = |session: &NetworkSession| session.data_dir().join("spv/block_headers");
    let hidden = |session: &NetworkSession| session.data_dir().join("spv/elsewhere");
    let unread = |session: &Arc<NetworkSession>| {
        std::fs::rename(folder(session), hidden(session)).unwrap();
        let held = opens(session, true);
        std::fs::rename(hidden(session), folder(session)).unwrap();
        held
    };
    assert!(!fails_to_read(&session), "never held");
    assert!(!unread(&session), "never held");
    assert_eq!(noted(&engine, &session, id).len(), 1, "it is still known");

    assert!(opens(&session, false), "its repair is not stored");
    assert!(fails_to_read(&session));
    assert!(unread(&session));
    assert!(!opens(&session, true), "taken back");
    assert_eq!(noted(&engine, &session, id), []);

    // The chain has the noted block back. Saved headers say so too, but can be older.
    let (_dir, engine, session, id, _) = left_over();
    let note = crate::off_chain::Note {
        replaced: vec![crate::off_chain::Entry {
            thing: crate::off_chain::Thing::Scanned { from: BIRTH },
            height: FUNDED_AT,
            stored: hash(SAVED),
            chain: hash(1),
            followed: false,
        }],
        ..Default::default()
    };
    let live = session.live().unwrap();
    let scope = dw_appdb::local_scope(&id.to_string());
    let value = serde_json::to_string(&(1, note)).unwrap();
    (live
        .appdb
        .set_setting(&scope, crate::off_chain::KEY, Some(&value)))
    .unwrap();
    live.store.forks.followed.set_not_taken_back(id, true);
    let opens = || {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        live.store.forks.followed.not_taken_back(id)
    };
    assert!(opens(), "by saved headers");
    // Also at the height it was taken back to: a close stores the block there.
    let there = [BIRTH - 1, FUNDED_AT, TIP].map(|height| (height, hash(SAVED)));
    header_chain(&session, &there);
    headers(&session, SyncState::Synced);
    assert!(!opens(), "nothing is owed");
    // One this build can't read says nothing of what was noted.
    let other = Some("[2,{\"of\":\"another version\"}]");
    (live.appdb.set_setting(&scope, crate::off_chain::KEY, other)).unwrap();
    live.store.forks.followed.set_not_taken_back(id, true);
    assert!(opens(), "not known");
    assert!(!opens(), "compared anew");

    // The block it was scanned to was replaced while it was closed, and not even that
    // could be stored.
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    header_chain(&session, &[(at, hash(1))]);
    headers_up_to(&session, SyncState::Synced, at);
    assert_eq!(stored(&engine, &session, id), only(block(at, 1)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let live = session.live().unwrap();
    let loads = || {
        let closed = crate::off_chain::Closed {
            appdb: &live.appdb,
            persister: &live.persister,
            replay: &live.replay,
            forks: &live.store.forks,
            data_dir: session.data_dir(),
            synced: None,
        };
        engine.block_on(closed.take_back_or_log(id));
        live.store.forks.followed.not_taken_back(id)
    };
    refuse_notes(&session, true);
    assert!(loads());
    refuse_notes(&session, false);
    std::fs::rename(folder(&session), hidden(&session)).unwrap();
    assert!(loads());
    std::fs::rename(hidden(&session), folder(&session)).unwrap();
    // As every load of a closed wallet begins.
    engine.block_on(session.mark_closed(id)).unwrap();
    assert!(!loads());

    // Another start begins with what it finds itself.
    let (_dir, engine, session, id, _) = left_over();
    (session.live().unwrap().store.forks.followed).set_not_taken_back(id, true);
    std::fs::remove_dir_all(session.data_dir().join("spv/block_headers")).unwrap();
    let session = reopen(&engine, session);
    assert!(!(session.live().unwrap().store.forks.followed).not_taken_back(id));
}

/// What an earlier session noted holds the wallet, too, where its load fails before
/// it could compare that; without anything noted it does not.
#[test]
fn a_load_that_fails_before_it_compares_holds_what_was_noted() {
    let (_dir, engine, session, id, _) = left_over();
    let live = session.live().unwrap();
    let nowhere = tempfile::tempdir().unwrap();
    let loads = |wallet: WalletId| {
        let closed = crate::off_chain::Closed {
            appdb: &live.appdb,
            persister: &live.persister,
            replay: &live.replay,
            forks: &live.store.forks,
            // No wallet store to read there.
            data_dir: nowhere.path(),
            synced: None,
        };
        engine.block_on(closed.take_back_or_log(wallet));
        live.store.forks.followed.not_taken_back(wallet)
    };
    assert!(loads(id));
    assert!(!loads(WalletId([9; 32])));
}

/// The network's chain ends below the height the wallet was taken back from:
/// scanned to its tip, the wallet sends again.
#[test]
fn a_wallet_taken_back_sends_again_at_the_tip_of_a_shorter_chain() {
    let (_dir, engine, session, id, txid) = left_over();
    let session = reopen(&engine, session);
    let waits = || {
        let state = session.hub.wallet_state(&id).unwrap();
        state.replaying_at(state.synced_height)
    };
    let end = TIP - 2;
    for height in FUNDED_AT..=end {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    header_chain(&session, &[(end, hash(SAVED))]);
    engine.block_on(session.write_scanned_blocks());
    assert!(waits(), "not known to be the tip");
    // Saved headers that end there too, and no network.
    for (state, waited) in [
        (SyncState::WaitingForConnections, true),
        (SyncState::Syncing, true),
        (SyncState::Synced, false),
    ] {
        let mut progress = BlockHeadersProgress::default();
        progress.set_state(state);
        progress.update_tip_height(end);
        progress.update_target_height(end);
        let mut at_the_end = SyncProgress::default();
        at_the_end.update_headers(progress);
        session.hub.tracker().set_running(true);
        session.hub.on_progress(&at_the_end);
        engine.block_on(session.write_scanned_blocks());
        assert_eq!(waits(), waited, "{state:?}");
    }
    assert!(!waits(), "scanned to the tip");
    assert!(!session.rescan_running(), "nor is a rescan shown");
    let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
    assert!(extras.can_abandon, "the payment has its choices");
    // A start does not hold it again.
    let session = reopen(&engine, session);
    let state = session.hub.wallet_state(&id).unwrap();
    assert!(!state.replaying_at(state.synced_height));
}

/// Until the scan is back where the wallet was, nothing is sent, also when another
/// rescan was under way.
#[test]
fn nothing_is_sent_until_a_wallet_taken_back_is_scanned_again() {
    use super::own_spend_disk_tests::spendable_for;
    for under_way in [None, Some(TIP)] {
        let (_dir, engine, session, id, _) = left_over();
        let to = fresh_address(&engine, &session, id);
        let kept = funding(8, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, TIP + 1, vec![kept.clone()]);
        wait_stored(&session, id, &[kept.txid()]);
        let coin = dashcore::OutPoint::new(kept.txid(), 0);
        assert!(spendable_for(&engine, &session, id, coin, COIN / 2));
        if let Some(target) = under_way {
            let replay = Arc::clone(&session.live().unwrap().replay);
            engine
                .block_on(replay.note_rewind(id, TIP - 1, target, 0))
                .unwrap();
        }
        let session = reopen(&engine, session);
        let record = engine
            .block_on(session.live().unwrap().replay.get(id))
            .unwrap()
            .unwrap();
        assert_eq!((record.reached, record.target), (BIRTH - 1, TIP + 1));
        assert!(!spendable_for(&engine, &session, id, coin, COIN / 2));
        for height in FUNDED_AT..=TIP {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        assert!(!spendable_for(&engine, &session, id, coin, COIN / 2));
        mined(&engine, &session, id, TIP + 1, vec![kept.clone()]);
        mined(&engine, &session, id, TIP + 2, vec![foreign()]);
        super::own_spend_disk_tests::eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        assert!(spendable_for(&engine, &session, id, coin, COIN / 2));
    }
}

/// The payment was mined again between the note and the load: nothing of the
/// wallet is in the replaced block any more, and nothing is scanned again.
#[test]
fn a_note_with_nothing_left_in_its_block_takes_no_wallet_back() {
    let (_dir, engine, session, id, txid) = left_over();
    let paid = (session.hub.history).read_wallet(&id, |h| h.txs[&txid].tx.clone());
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(FUNDED_AT - 1).unwrap();
        })
    });
    mined(&engine, &session, id, FUNDED_AT, vec![foreign()]);
    mined(&engine, &session, id, FUNDED_AT + 1, vec![foreign(), paid]);
    for height in FUNDED_AT + 2..=TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    // Its record goes with a stored block above the old height.
    let mut heights = TIP + 1..;
    super::own_spend_disk_tests::eventually("the scan is back", || {
        let height = heights.next().unwrap();
        mined(&engine, &session, id, height, vec![foreign()]);
        reached(&engine, &session, id).is_none()
    });
    assert_eq!(noted(&engine, &session, id).len(), 1);
    let session = reopen(&engine, session);
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), None);
}

/// A real sync without a network: its headers end below the wallet, and the wallet
/// goes on waiting.
#[test]
fn a_wallet_taken_back_waits_while_there_is_no_network() {
    let (_dir, engine, session, id, _) = left_over();
    let session = reopen(&engine, session);
    std::fs::remove_dir_all(session.data_dir().join(crate::session::SPV_DIR)).unwrap();
    super::own_spend_disk_tests::start_offline_spv(&engine, &session);
    for height in FUNDED_AT..TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < until {
        engine.block_on(session.write_scanned_blocks());
        let state = session.hub.wallet_state(&id).unwrap();
        assert!(state.replaying_at(state.synced_height));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    engine.block_on(session.stop_spv()).unwrap();
}

/// A payment's block has no header at the first comparison: that says nothing
/// yet, and the next one finds that it was replaced.
#[test]
fn a_block_without_a_header_is_compared_again() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &[(TIP, hash(1))]);
    headers(&session, SyncState::Synced);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id), []);
    header_chain(&session, &[(FUNDED_AT, hash(9)), (TIP, hash(1))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 1);
}

/// What a note that does not read had named is found again, also far below the
/// last blocks the load takes the wallet back over.
#[test]
fn what_an_unreadable_note_named_is_found_again() {
    let (_dir, engine, session, id, _) = left_over();
    let far = FUNDED_AT + 400;
    mined(&engine, &session, id, far, vec![foreign()]);
    let chain = [FUNDED_AT, TIP, far].map(|height| (height, hash(SAVED)));
    header_chain(&session, &chain);
    let mut progress = BlockHeadersProgress::default();
    progress.set_state(SyncState::Synced);
    progress.update_tip_height(far);
    progress.update_target_height(far);
    let mut synced = SyncProgress::default();
    synced.update_headers(progress);
    session.hub.tracker().set_running(true);
    session.hub.on_progress(&synced);
    engine.block_on(session.note_replaced_blocks());
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let write = Some("of another form");
    let scope = dw_appdb::local_scope(&id.to_string());
    (appdb.set_setting(&scope, crate::off_chain::KEY, write)).unwrap();
    drop(appdb);

    let session = reopen(&engine, session);
    assert_eq!(noted(&engine, &session, id), []);
    let back = reached(&engine, &session, id);
    assert!(back.is_some_and(|back| back > FUNDED_AT), "{back:?}");
    header_chain(&session, &chain);
    engine.block_on(session.note_replaced_blocks());
    let found = noted(&engine, &session, id);
    assert!(found.iter().any(|e| e.height == FUNDED_AT), "{found:?}");
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
}

/// A wallet is loaded and its history is not read yet: that lists no payment, and
/// says nothing of those the store has.
#[test]
fn a_history_that_is_not_read_yet_hides_no_payment() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &[(FUNDED_AT, hash(9)), (TIP, hash(1))]);
    headers(&session, SyncState::Synced);
    (session.hub.history).with_wallet(id, |h| {
        h.loaded = false;
        h.txs.clear();
    });
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 1);
}

/// The wallet's own payment fell out with its block, and the scan passes the
/// block its coin came in again: the coin stays with the payment, which may still
/// be mined, until the payment is abandoned.
#[test]
fn a_coin_stays_with_a_payment_that_fell_out_until_it_is_abandoned() {
    use super::own_spend_disk_tests::{abandon, eventually, send, spendable_for};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let funded = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let any = crate::send::CoinSource::Any;
    let paid = send(&engine, &session, id, any, COIN / 2, false);
    super::mempool(&engine, &session, id, &paid);
    mined(&engine, &session, id, TIP + 1, vec![paid.clone()]);
    wait_stored(&session, id, &[funded.txid(), paid.txid()]);
    let persister = Arc::clone(&session.live().unwrap().persister);
    eventually("the payment is stored in its block", || {
        use platform_wallet::changeset::PlatformWalletPersistence;
        persister.flush(id.0).unwrap();
        let record = persister.get_core_tx_record(id.0, &paid.txid()).unwrap();
        record.is_some_and(|record| record.context.block_info().is_some())
    });
    drop(persister);
    let block_of = |txid| {
        (session.hub.history).read_wallet(&id, |h| {
            let context = &h.txs[&txid].context;
            context.block_info().unwrap().block_hash()
        })
    };
    let there = (FUNDED_AT, block_of(funded.txid()));
    header_chain(&session, &[there, (TIP + 1, block_of(paid.txid()))]);
    headers(&session, SyncState::Synced);
    engine.block_on(session.write_scanned_blocks());
    header_chain(&session, &[there, (TIP + 1, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 2);
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);

    let session = reopen(&engine, session);
    let below = reached(&engine, &session, id);
    assert!(below.is_some_and(|height| height < FUNDED_AT), "{below:?}");
    let coin = dashcore::OutPoint::new(funded.txid(), 0);
    let offered = || spendable_for(&engine, &session, id, coin, COIN / 2);
    let scan = || {
        mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
        for height in FUNDED_AT + 1..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        let mut heights = TIP + 2..;
        eventually("the scan is back", || {
            let height = heights.next().unwrap();
            mined(&engine, &session, id, height, vec![foreign()]);
            reached(&engine, &session, id).is_none()
        });
    };
    scan();
    let state = session.hub.wallet_state(&id).unwrap();
    assert!(!state.replaying_at(state.synced_height), "it sends again");
    assert!(!offered(), "the coin of a payment that may be mined");
    let tip = (TIP + 1, hash(SAVED));
    header_chain(&session, &[there, tip]);
    headers(&session, SyncState::Synced);
    engine.block_on(session.write_scanned_blocks());
    abandon(&engine, &session, id, paid.txid());
    scan();
    eventually("the coin is back", offered);
}

/// Two payments in replaced blocks, and saved headers that end between them: the
/// lower one goes, the higher one stays noted until its header is saved too.
#[test]
fn only_a_payment_whose_header_is_saved_goes() {
    use crate::chain_gaps::tests::write_headers;
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let [lower, upper] = [(7, FUNDED_AT), (8, TIP)].map(|(from, height)| {
        let paid = funding(from, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, height, vec![paid.clone()]);
        paid.txid()
    });
    wait_stored(&session, id, &[lower, upper]);
    header_chain(&session, &[FUNDED_AT, TIP].map(|h| (h, hash(SAVED))));
    engine.block_on(session.note_replaced_blocks());
    let both = noted(&engine, &session, id);
    assert_eq!(both.len(), 2);
    write_headers(session.data_dir(), 0, |place| place <= FUNDED_AT);

    let session = reopen(&engine, session);
    let left: Vec<Entry> = (both.into_iter()).filter(|e| e.height == TIP).collect();
    assert_eq!(noted(&engine, &session, id), left);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    let out = |session: &Arc<NetworkSession>| {
        (session.hub.history).read_wallet(&id, |h| {
            [lower, upper].map(|txid| h.fork_replaced.contains_key(&txid))
        })
    };
    assert_eq!(out(&session), [true, false]);

    write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    assert_eq!(out(&session), [true, true]);
    assert_eq!(balances(&session, id).confirmed, 0);
}

/// A wallet is taken back under a rescan the user had cancelled, and the scan it
/// is taken back for is cancelled: neither goes on by itself, so the payment has
/// its choices at once, and nothing is sent until the user rescans.
#[test]
fn a_cancelled_rescan_hides_no_choice_and_goes_on_holding_payments() {
    use super::own_spend_disk_tests::spendable_for;
    for before in [Some(TIP - 1), None] {
        let (_dir, engine, session, id, txid) = left_over();
        let to = fresh_address(&engine, &session, id);
        let kept = funding(8, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, TIP + 1, vec![kept.clone()]);
        wait_stored(&session, id, &[kept.txid()]);
        let cancel = |session: &NetworkSession, at| {
            let replay = Arc::clone(&session.live().unwrap().replay);
            let cancelled = engine.block_on(replay.note_cancel(id, at, TIP + 1));
            cancelled.unwrap();
        };
        if let Some(at) = before {
            cancel(&session, at);
        }
        let session = reopen(&engine, session);
        if before.is_none() {
            cancel(&session, BIRTH - 1);
        }
        let record = engine
            .block_on(session.live().unwrap().replay.get(id))
            .unwrap()
            .unwrap();
        assert_eq!(
            (record.reached, record.target, record.cancelled),
            (BIRTH - 1, TIP + 1, true),
            "{before:?}"
        );
        let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
        assert!(extras.can_abandon, "{before:?}");
        let coin = dashcore::OutPoint::new(kept.txid(), 0);
        assert!(
            !spendable_for(&engine, &session, id, coin, COIN / 2),
            "{before:?}"
        );
    }
}

/// A wallet opened before the headers are synced goes back to its stored block.
/// That this one was replaced is found once they are, and the next start goes
/// back below it.
#[test]
fn a_wallet_opened_before_the_headers_are_synced_is_compared_later() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    header_chain(&session, &[(TIP, hash(1))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
    let session = reopen(&engine, session);
    let ahead = TIP + 5;
    mined(&engine, &session, id, ahead, vec![foreign()]);
    let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
    let height = || crate::store::stored_heights(&db, &id.0).unwrap().0;
    super::own_spend_disk_tests::eventually("it is stored", || height() == Some(ahead));

    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(TIP));
    assert_eq!(noted(&engine, &session, id), []);

    header_chain(&session, &[(TIP, hash(SAVED)), (ahead, hash(SAVED))]);
    headers(&session, SyncState::Synced);
    engine.block_on(session.note_replaced_blocks());
    let from = TIP.saturating_sub(100).max(BIRTH - 1);
    let replaced = Entry {
        thing: Thing::Scanned { from },
        height: TIP,
        stored: hash(1),
        chain: hash(SAVED),
        followed: false,
    };
    assert_eq!(noted(&engine, &session, id), [replaced]);
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(from));
    assert_eq!(noted(&engine, &session, id), []);
}

/// A payment can be in a lower block than the one that was replaced: a wallet far
/// above its birth is scanned from well below it.
#[test]
fn a_wallet_is_scanned_from_well_below_its_payment() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    let at = TIP + 300;
    mined(&engine, &session, id, at, vec![paid.clone()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &[(at, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
    let now = balances(&session, id);
    assert_eq!((now.confirmed, now.withheld), (0, COIN));
}

/// One store of the wallet fails while it is scanned again. What the next start
/// has to scan stays known, and this session holds nothing for it: at the tip the
/// wallet sends, and the payment has its choices.
#[test]
fn a_store_that_failed_once_holds_nothing_at_the_tip() {
    use super::own_spend_disk_tests::{eventually, spendable_for};
    let (_dir, engine, session, id, txid) = left_over();
    let to = fresh_address(&engine, &session, id);
    let kept = funding(8, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, TIP + 1, vec![kept.clone()]);
    wait_stored(&session, id, &[kept.txid()]);
    let session = reopen(&engine, session);
    let coin = dashcore::OutPoint::new(kept.txid(), 0);
    let sends = |session: &Arc<NetworkSession>| {
        let spendable = spendable_for(&engine, session, id, coin, COIN / 2);
        let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
        (spendable, extras.can_abandon)
    };
    assert_eq!(sends(&session), (false, false));

    let failed = Arc::new(AtomicBool::new(false));
    let live = session.live().unwrap();
    let fails = Arc::clone(&failed);
    *live.store.fail_store.lock().unwrap() = Some(Box::new(move |changes| {
        changes.core.is_some() && !fails.swap(true, SeqCst)
    }));
    mined(&engine, &session, id, FUNDED_AT, vec![foreign()]);
    eventually("a store fails", || failed.load(SeqCst));
    *live.store.fail_store.lock().unwrap() = None;
    drop(live);
    let scan_on = |session: &Arc<NetworkSession>| {
        for height in FUNDED_AT + 1..=TIP {
            mined(&engine, session, id, height, vec![foreign()]);
        }
        mined(&engine, session, id, TIP + 1, vec![kept.clone()]);
        mined(&engine, session, id, TIP + 2, vec![foreign()]);
        let there = (session.hub.history).read_wallet(&id, |h| {
            let context = &h.txs[&kept.txid()].context;
            context.block_info().unwrap().block_hash()
        });
        header_chain(session, &[(TIP + 1, there), (TIP + 2, hash(SAVED))]);
        headers(session, SyncState::Synced);
        engine.block_on(session.write_scanned_blocks());
    };
    scan_on(&session);
    eventually("it sends", || sends(&session) == (true, true));
    assert!(
        reached(&engine, &session, id).is_some(),
        "the next start scans"
    );
    assert_eq!(
        noted(&engine, &session, id),
        [],
        "only for the failed store"
    );

    let session = reopen(&engine, session);
    assert_eq!(sends(&session), (false, false), "until its scan is back");
    mined(&engine, &session, id, FUNDED_AT, vec![foreign()]);
    scan_on(&session);
    eventually("it sends again", || sends(&session) == (true, true));
    eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
}

/// The marks, the scan and the note of a wallet that is taken back are stored
/// together: when one write is refused, all stay as they were, and the next start
/// does it again.
#[test]
fn a_wallet_is_taken_back_in_one_write() {
    for refused in ["replay", crate::off_chain::KEY] {
        let (_dir, engine, session, id, _) = left_over();
        let before = noted(&engine, &session, id);
        let marks = |session: &NetworkSession| {
            let appdb = Arc::clone(&session.live().unwrap().appdb);
            crate::fork_marks::load(&appdb, id).unwrap().len()
        };
        let file = session.data_dir().join(dw_appdb::APP_DB_FILE);
        let run = |sql: &str| {
            let db = rusqlite::Connection::open(&file).unwrap();
            db.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
            db.execute_batch(sql).unwrap();
        };
        run(&format!(
            "CREATE TRIGGER refuse BEFORE INSERT ON settings_kv WHEN NEW.key = '{refused}'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        ));
        let session = reopen(&engine, session);
        assert_eq!(noted(&engine, &session, id), before, "{refused}");
        assert_eq!(reached(&engine, &session, id), None, "{refused}");
        assert_eq!(marks(&session), 0, "{refused}");
        run("DROP TRIGGER refuse;");
        let session = reopen(&engine, session);
        assert_eq!(noted(&engine, &session, id), [], "{refused}");
        assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1), "{refused}");
        assert_eq!(marks(&session), 1, "{refused}");
    }
}

/// An older version stored a contact's payments with the wallet's, and nobody
/// knows them apart while the wallet is closed: one in a replaced block has the
/// wallet scanned again. Once it is open, that payment shows nowhere, holds back
/// nothing, and its mark goes.
#[test]
fn a_contacts_payment_in_a_replaced_block_holds_nothing() {
    use super::own_spend_disk_tests::{eventually, spendable_for, store_raw};
    use key_wallet::account::AccountType;
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext, TransactionType};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let own = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![own.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[own.txid()]);
    let theirs = TransactionRecord::new(
        foreign(),
        AccountType::DashpayExternalAccount {
            index: 0,
            user_identity_id: [1; 32],
            friend_identity_id: [2; 32],
        },
        TransactionContext::InBlock(BlockInfo::new(TIP, hash(1), 0)),
        TransactionType::Standard,
        TransactionDirection::Incoming,
        Vec::new(),
        Vec::new(),
        0,
    );
    let records = vec![theirs.clone()];
    let core = platform_wallet::changeset::CoreChangeSet {
        records,
        ..Default::default()
    };
    store_raw(&session, id, core);
    engine.block_on(session.unload_wallet(id)).unwrap();
    header_chain(&session, &[(TIP, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 1);
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);

    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    (session.hub.history).read_wallet(&id, |h| {
        assert!(!h.txs.contains_key(&theirs.txid));
        assert!(h.fork_replaced.is_empty(), "{:?}", h.fork_replaced);
    });
    let now = balances(&session, id);
    assert_eq!((now.confirmed, now.withheld), (COIN, 0));
    let waits = engine.block_on(session.awaiting_their_scan(id)).unwrap();
    assert!(waits.is_empty(), "{waits:?}");
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    eventually("its mark goes", || {
        crate::fork_marks::load(&appdb, id).unwrap().is_empty()
    });
    drop(appdb);
    mined(&engine, &session, id, FUNDED_AT, vec![own.clone()]);
    for height in FUNDED_AT + 1..=TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    let coin = dashcore::OutPoint::new(own.txid(), 0);
    eventually("the wallet sends", || {
        spendable_for(&engine, &session, id, coin, COIN / 2)
    });
}

const TAKEN_BACK_ROOT: &str = "DWD_TAKEN_BACK_ROOT";

/// An engine and its session on what [`engine_wallet`] left in `root`.
pub(super) fn opened_again(root: &std::path::Path) -> (Engine, Arc<NetworkSession>) {
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
    let engine = Engine::new(
        crate::EngineConfig {
            data_root: root.join("data"),
            worker_threads: Some(2),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                ..Default::default()
            },
        },
        Arc::new(super::Recorder::default()),
    )
    .unwrap();
    // The vault's key stays with the store it was made in.
    let options = crate::SessionOptions {
        no_platform: true,
        ..super::offline()
    };
    let session = engine.block_on(engine.open_network(super::DashNetwork::Regtest, options));
    (engine, session.unwrap())
}

/// Opens the wallet of the test below, where it is ended.
#[test]
#[ignore = "the child process of the test below"]
fn take_back_child() {
    if let Some(root) = std::env::var_os(TAKEN_BACK_ROOT) {
        opened_again(std::path::Path::new(&root));
    }
}

/// The app ends at each step of taking a wallet back: the next start finishes it,
/// and the coin counts again. The start after that has nothing left to do.
#[test]
fn a_wallet_is_taken_back_wherever_the_app_ends() {
    use super::own_spend_disk_tests::eventually;
    use std::process::{Command, Stdio};
    for step in ["started", "back", "stored"] {
        let (dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let funded = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
        let coin = dashcore::OutPoint::new(funded.txid(), 0);
        let mut paid = foreign();
        paid.input[0].previous_output = coin;
        mined(&engine, &session, id, TIP, vec![paid.clone()]);
        wait_stored(&session, id, &[funded.txid(), paid.txid()]);
        engine.block_on(session.unload_wallet(id)).unwrap();
        let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
        let db = rusqlite::Connection::open(db).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
        let txid: &[u8] = &dashcore::hashes::Hash::to_byte_array(paid.txid());
        let gone = db.execute("DELETE FROM core_transactions WHERE txid = ?1", [txid]);
        assert_eq!(gone.unwrap(), 1);
        drop(db);
        header_chain(&session, &[(TIP, hash(SAVED))]);
        engine.block_on(session.note_replaced_blocks());
        assert_eq!(noted(&engine, &session, id).len(), 1, "{step}: the spend");
        let data = session.data_dir().to_path_buf();
        crate::chain_gaps::tests::write_headers(&data, 0, |_| true);
        drop(session);
        engine.block_on(engine.shutdown()).unwrap();
        drop(engine);

        let point = format!("off_chain.after_{step}");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "mempool_sync_tests::scanned_block_tests::take_back_child",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(TAKEN_BACK_ROOT, dir.path())
            .env("DW_FAULT", &point)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stderr);
        assert!(said.contains(&format!("{point}: aborting")), "{said}");

        let (engine, session) = opened_again(dir.path());
        assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1), "{step}");
        assert_eq!(noted(&engine, &session, id), [], "{step}");
        mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
        for height in FUNDED_AT + 1..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        eventually("the coin counts again", || {
            balances(&session, id).confirmed == COIN
        });
        eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        drop(session);
        engine.block_on(engine.shutdown()).unwrap();
        drop(engine);
        let (engine, session) = opened_again(dir.path());
        assert_eq!(reached(&engine, &session, id), None, "{step}: finished");
    }
}

/// Another payment in the same block has the wallet taken back: the lock an
/// earlier session knew of the first one stays known.
#[test]
fn a_payment_known_to_be_locked_stays_so() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let [locked, other] = [7, 8].map(|from| funding(from, std::slice::from_ref(&to), COIN));
    let both = vec![locked.clone(), other.clone()];
    mined(&engine, &session, id, TIP, both);
    let txids = [locked.txid(), other.txid()];
    wait_stored(&session, id, &txids);
    let block = (session.hub.history).read_wallet(&id, |h| {
        let context = &h.txs[&txids[0]].context;
        context.block_info().unwrap().block_hash()
    });
    let marks = |session: &NetworkSession| {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        crate::fork_marks::load(&appdb, id).unwrap()
    };
    // The end of the payments' own store clears their marks.
    let session = reopen(&engine, session);
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let key = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, txids[0]);
    let mark = format!("{block} locked");
    (appdb.set_setting(&id.to_string(), &key, Some(&mark))).unwrap();
    drop(appdb);
    header_chain(&session, &[(TIP, hash(SAVED))]);
    engine.block_on(session.note_replaced_blocks());
    assert_eq!(noted(&engine, &session, id).len(), 1);
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    let marks = marks(&session);
    assert_eq!(txids.map(|txid| marks[&txid].locked), [true, false]);
}

/// The headers are synced and a wallet is being opened: until its scan is resumed
/// it stands at its old height, which does not say that the scan is done.
#[test]
fn a_wallet_being_opened_is_not_taken_for_scanned() {
    use super::own_spend_disk_tests::eventually;
    let (_dir, engine, session, id, txid) = left_over();
    engine.block_on(session.unload_wallet(id)).unwrap();
    headers(&session, SyncState::Synced);
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_load.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the load's pause", || pause.reached.load(SeqCst));
    engine.block_on(session.write_scanned_blocks());
    pause.release.notify_one();
    engine.block_on(load).unwrap().unwrap();
    engine.block_on(session.write_scanned_blocks());
    let waits = engine.block_on(session.awaiting_their_scan(id)).unwrap();
    assert!(waits.contains(&txid), "{waits:?}");
}

/// The chain got shorter while a wallet was closed: opened in the same session it
/// is scanned again from the chain's tip.
#[test]
fn a_wallet_above_the_tip_goes_back_to_it_when_it_is_opened() {
    let (_dir, engine, session, id) = engine_wallet();
    let above = TIP + 3;
    mined(&engine, &session, id, above, vec![foreign()]);
    header_chain(&session, &[(above, hash(1))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(above, 1)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    header_chain(&session, &[(TIP, hash(SAVED))]);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(TIP));
    headers(&session, SyncState::Synced);
    engine.block_on(session.write_scanned_blocks());
    assert!(!session.rescan_running(), "it is at the tip already");
}

/// As above, with a rescan of the wallet under way from below: that ends at the
/// shorter chain's tip too.
#[test]
fn a_rescan_under_way_ends_at_the_tip_of_a_chain_that_got_shorter() {
    let (_dir, engine, session, id) = engine_wallet();
    let above = TIP + 3;
    mined(&engine, &session, id, above, vec![foreign()]);
    header_chain(&session, &[(above, hash(1))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(above, 1)));
    let replay = Arc::clone(&session.live().unwrap().replay);
    engine
        .block_on(replay.note_rewind(id, TIP - 2, above, 0))
        .unwrap();
    drop(replay);
    engine.block_on(session.unload_wallet(id)).unwrap();
    header_chain(&session, &[(TIP, hash(SAVED))]);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(TIP - 2));
    for height in TIP - 1..=TIP {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    headers(&session, SyncState::Synced);
    engine.block_on(session.write_scanned_blocks());
    let state = session.hub.wallet_state(&id).unwrap();
    assert!(!state.replaying_at(state.synced_height), "it sends again");
    assert!(!session.rescan_running());
}

/// A wallet at a height whose block is not stored, with saved headers beyond it,
/// and that height.
fn without_a_scanned_block() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    u32,
) {
    let (dir, engine, session, id) = engine_wallet();
    let at = TIP + 300;
    mined(&engine, &session, id, at, vec![foreign()]);
    let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
    let height = || crate::store::stored_heights(&db, &id.0).unwrap().0;
    super::own_spend_disk_tests::eventually("it is stored", || height() == Some(at));
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    (dir, engine, session, id, at)
}

/// What an earlier version left: nothing says how far a wallet was scanned before.
fn forget_the_first_start(session: &NetworkSession) {
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let noted = crate::scanned_before::NOTED;
    (appdb.set_setting(dw_appdb::GLOBAL_SCOPE, noted, None)).unwrap();
}

fn scanned_before(session: &NetworkSession, id: WalletId) -> Option<String> {
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let scope = dw_appdb::local_scope(&id.to_string());
    appdb.setting(&scope, crate::scanned_before::KEY).unwrap()
}

/// The first start notes how far a wallet of an earlier version was scanned, before
/// it has a block of its own. Later ones leave that alone, however far it goes, and
/// so do a rescan and closing the wallet; a chain data reset takes it away.
#[test]
fn how_far_an_earlier_version_scanned_a_wallet_is_noted_once() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    assert_eq!(scanned_before(&session, id), None);
    forget_the_first_start(&session);
    let mut session = reopen(&engine, session);
    let noted = Some(format!("1:{at}"));
    assert_eq!(scanned_before(&session, id), noted);
    assert_eq!(engine.block_on(session.scanned_block(id)).unwrap(), None);
    // The app ends before a block is stored, though the wallet was scanned on, and
    // then after one is.
    mined(&engine, &session, id, at + 3, vec![foreign()]);
    let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
    super::own_spend_disk_tests::eventually("it is stored", || {
        crate::store::stored_heights(&db, &id.0).unwrap().0 == Some(at + 3)
    });
    session = reopen(&engine, session);
    assert_eq!(scanned_before(&session, id), noted);
    let blocks = [7, 400].map(|more| (at + more, hash(SAVED)));
    for (at, _) in blocks {
        mined(&engine, &session, id, at, vec![foreign()]);
        header_chain(&session, &blocks);
        headers_up_to(&session, SyncState::Synced, at);
        super::own_spend_disk_tests::eventually("its block is stored", || {
            stored(&engine, &session, id) == only(block_at(at))
        });
        session = reopen(&engine, session);
        assert_eq!(scanned_before(&session, id), noted, "at {at}");
    }
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(scanned_before(&session, id), noted, "closed and opened");
    let (this, from) = (Arc::clone(&session), BIRTH);
    let rescan = async move { this.start_rescan(vec![id], from, |_| from).await };
    engine.block_on(session.on_runtime(rescan)).unwrap();
    assert_eq!(scanned_before(&session, id), noted, "a rescan");
    engine.block_on(session.reset_chain_data()).unwrap();
    assert_eq!(scanned_before(&session, id), None, "a reset");
    let session = reopen(&engine, session);
    assert_eq!(scanned_before(&session, id), None);
}

/// Only a wallet that was there and open at that start has it: not one that came
/// since, though its first scan was cut short, nor one that was closed.
#[test]
fn only_an_open_wallet_of_an_earlier_version_has_its_height_noted() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), None);
    assert_eq!(scanned_before(&session, id), None, "it came since");

    forget_the_first_start(&session);
    let (other, _) = second_wallet(&engine, &session);
    engine.block_on(session.unload_wallet(id)).unwrap();
    (engine.block_on(session.set_load_on_startup(id, false))).unwrap();
    let session = reopen(&engine, session);
    assert!(session.live().unwrap().store.is_unloaded(&id.0));
    assert!(scanned_before(&session, other).is_some(), "one beside it");
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(scanned_before(&session, id), None, "it was closed");
    let looks_back = reached(&engine, &session, id);
    assert_eq!(looks_back, Some(at - 100), "opened, it is looked through");

    let (_dir, engine, session, id) = engine_wallet();
    forget_the_first_start(&session);
    let session = reopen(&engine, session);
    assert_eq!(scanned_before(&session, id), None, "never scanned");
}

/// A scan the earlier version had under way starts lower, and goes on: what is noted
/// is how far the wallet was.
#[test]
fn a_scan_under_way_does_not_lower_the_height_that_is_noted() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let replay = Arc::clone(&session.live().unwrap().replay);
    // To a target it has not reached yet, so the close leaves it.
    (engine.block_on(replay.note_rewind(id, at - 50, at + 9, 0))).unwrap();
    drop(replay);
    forget_the_first_start(&session);
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 50));
    assert_eq!(scanned_before(&session, id), Some(format!("1:{at}")));
}

/// A height that can't be stored changes nothing for the wallet, and the next start
/// tries again as long as it has no block.
#[test]
fn a_height_that_can_not_be_noted_is_tried_again_without_a_block() {
    for scanned_since in [false, true] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        let to = fresh_address(&engine, &session, id);
        let paid = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, at + 1, vec![paid.clone()]);
        wait_stored(&session, id, &[paid.txid()]);
        forget_the_first_start(&session);
        refuse_setting(&session, crate::scanned_before::KEY, true);
        let session = reopen(&engine, session);
        assert_eq!(scanned_before(&session, id), None);
        assert_eq!(reached(&engine, &session, id), None);
        let sends = pays_and_signs(&engine, &session, id, &paid);
        assert_eq!(sends, [Ok(()), Ok(())]);
        refuse_setting(&session, crate::scanned_before::KEY, false);
        if scanned_since {
            header_chain(&session, &[(at + 1, hash(SAVED))]);
            headers_up_to(&session, SyncState::Synced, at + 1);
            assert_eq!(stored(&engine, &session, id), only(block_at(at + 1)));
        }
        let session = reopen(&engine, session);
        let expected = (!scanned_since).then(|| format!("1:{}", at + 1));
        assert_eq!(scanned_before(&session, id), expected);
    }
}

/// Nothing is stored of the block a wallet was scanned to. Closed until now, it is
/// scanned again over its last blocks, until it has one; open at a start, it is
/// not. A scan under way that has read some of them does not count for them, one
/// that starts below them does.
#[test]
fn a_wallet_without_a_scanned_block_is_looked_through_until_it_has_one() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), None, "open at the start");

    let open_again = || {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        reached(&engine, &session, id)
    };
    assert_eq!(open_again(), Some(at - 100));
    let mut heights = at - 99..at;
    super::own_spend_disk_tests::eventually("its scan gets on", || {
        let height = heights.next().unwrap();
        mined(&engine, &session, id, height, vec![foreign()]);
        reached(&engine, &session, id).is_some_and(|reached| reached > at - 100)
    });
    assert!(open_again().is_some_and(|reached| reached <= at - 100));

    let from = reached(&engine, &session, id).unwrap();
    for height in from + 1..=at + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    header_chain(&session, &[(at + 1, hash(SAVED))]);
    headers_up_to(&session, SyncState::Synced, at + 1);
    let stored = stored(&engine, &session, id);
    assert_eq!(stored, only(block(at + 1, SAVED)));
    assert_eq!(open_again(), None);
}

#[test]
fn a_scan_from_below_a_wallets_last_blocks_keeps_its_place() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let replay = Arc::clone(&session.live().unwrap().replay);
    engine
        .block_on(replay.note_rewind(id, at - 250, at, 0))
        .unwrap();
    drop(replay);
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(at - 250));
}

/// Without a network a wallet has no scanned block, and each opening looks back
/// again, also where no header is known: it finds its scan where the first one
/// left it, and there is only one.
#[test]
fn a_wallet_opened_often_without_a_network_keeps_one_scan() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let mut first = None;
    for time in 0..6 {
        if time == 3 {
            let spv = session.data_dir().join(crate::session::SPV_DIR);
            std::fs::remove_dir_all(spv).unwrap();
        }
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        let replay = Arc::clone(&session.live().unwrap().replay);
        let record = engine.block_on(replay.get(id)).unwrap().unwrap();
        assert_eq!((record.reached, record.target), (at - 100, at), "{time}");
        assert_eq!(*first.get_or_insert(record), record, "{time}");
    }
    let db = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let records = rusqlite::Connection::open(db).unwrap().query_row(
        "SELECT count(*) FROM settings_kv WHERE key = 'replay'",
        [],
        |row| row.get::<_, u32>(0),
    );
    assert_eq!(records.unwrap(), 1);
}

/// Signs a PSBT of the wallet that spends the first output of `paid`.
fn sign(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &dashcore::Transaction,
) -> Result<(), crate::EngineError> {
    let mut spend = foreign();
    spend.input[0].previous_output = dashcore::OutPoint::new(paid.txid(), 0);
    spend.output[0].value = COIN - 1_000;
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(spend).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(paid.clone());
    let grant = session.vault().authorize(
        dw_vault::GrantPurpose::Spend { max_duffs: COIN },
        Some(&id.0),
        dw_vault::Credential::None,
    );
    let signed = engine.block_on(session.sign_psbt(id, psbt, grant.unwrap().id))?;
    assert!(!signed.inputs[0].partial_sigs.is_empty(), "it is signed");
    Ok(())
}

/// Prepares a payment from the first output of `paid` and signs a PSBT that spends
/// it: the code of each refusal.
fn pays_and_signs(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &dashcore::Transaction,
) -> [Result<(), &'static str>; 2] {
    use super::own_spend_disk_tests::{Accept, prepare};
    let coin = dashcore::OutPoint::new(paid.txid(), 0);
    let source = crate::send::CoinSource::Outpoints(vec![coin]);
    let accept = Arc::new(Accept::default());
    let sent = prepare(engine, session, id, source, COIN / 2, false, &accept).1;
    let answers = [sent.map(drop), sign(engine, session, id, paid)];
    answers.map(|answer| answer.map_err(|e| e.code()))
}

/// Another wallet of the session, with one coin in a block, and what paid it.
pub(super) fn second_wallet(
    engine: &Engine,
    session: &Arc<NetworkSession>,
) -> (WalletId, dashcore::Transaction) {
    let phrase = b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong".to_vec();
    let id = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(phrase),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(BIRTH),
                ..Default::default()
            },
        ))
        .unwrap();
    let to = fresh_address(engine, session, id);
    let paid = funding(8, std::slice::from_ref(&to), COIN);
    mined(engine, session, id, FUNDED_AT, vec![paid.clone()]);
    mined(engine, session, id, TIP, vec![foreign()]);
    wait_stored(session, id, &[paid.txid()]);
    (id, paid)
}

/// A wallet without a scanned block is opened without a network. It shows its
/// balance and history; sending and signing wait, after a restart too, until it was
/// scanned online. From then on nothing waits, without a network either.
#[test]
fn a_wallet_opened_without_a_network_waits_until_it_was_online_once() {
    use super::own_spend_disk_tests::{Accept, eventually, prepare};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    let coin = dashcore::OutPoint::new(paid.txid(), 0);
    let both = |session: &Arc<NetworkSession>| {
        let source = crate::send::CoinSource::Outpoints(vec![coin]);
        let accept = Arc::new(Accept::default());
        let sent = prepare(&engine, session, id, source, COIN / 2, false, &accept).1;
        let answers = [sent.map(drop), sign(&engine, session, id, &paid)];
        answers.map(|answer| match answer {
            Ok(()) => true,
            Err(crate::EngineError::RescanInProgress) => false,
            Err(other) => panic!("{other:?}"),
        })
    };
    let open_again = |session: &Arc<NetworkSession>| {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
    };
    let is_shown = |session: &NetworkSession| {
        assert_eq!(balances(session, id).confirmed, COIN);
        let listed = |h: &crate::history::WalletHistory| h.txs.contains_key(&paid.txid());
        assert!((session.hub.history).read_wallet(&id, listed));
    };
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    assert_eq!(both(&session), [true, true]);

    open_again(&session);
    is_shown(&session);
    assert_eq!(both(&session), [false, false]);
    let session = reopen(&engine, session);
    is_shown(&session);
    assert_eq!(both(&session), [false, false], "after a restart");

    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    let mut height = FUNDED_AT;
    eventually("the scan is back", || {
        height += 1;
        mined(&engine, &session, id, height, vec![foreign()]);
        height > TIP && reached(&engine, &session, id).is_none()
    });
    header_chain(&session, &[(height, hash(SAVED))]);
    headers_up_to(&session, SyncState::Synced, height);
    let last = stored(&engine, &session, id);
    assert_eq!(last, only(block(height, SAVED)));
    is_shown(&session);
    assert_eq!(both(&session), [true, true], "online");

    let session = reopen(&engine, session);
    is_shown(&session);
    assert_eq!(both(&session), [true, true], "without a network again");
    open_again(&session);
    is_shown(&session);
    assert_eq!(both(&session), [true, true], "closed and opened again");
}

/// A wallet that was never synced has nothing to scan again: opened on a computer
/// that is never online, it signs.
#[test]
fn a_wallet_that_was_never_synced_signs_without_a_network() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    sign(&engine, &session, id, &paid).unwrap();
    for _ in 0..2 {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        assert_eq!(reached(&engine, &session, id), None);
        sign(&engine, &session, id, &paid).unwrap();
    }
    let session = reopen(&engine, session);
    sign(&engine, &session, id, &paid).unwrap();
}

/// The last blocks of a wallet are scanned again twice, from its birth and no
/// lower: each payment counts once, an abandoned one stays abandoned, and one that
/// fell out stays out and known to be locked.
#[test]
fn looking_through_a_wallet_again_changes_nothing() {
    use super::own_spend_disk_tests::{abandon, eventually, send};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let [kept, gone] = [7, 8].map(|from| funding(from, std::slice::from_ref(&to), COIN));
    mined(&engine, &session, id, FUNDED_AT, vec![kept.clone()]);
    mined(&engine, &session, id, FUNDED_AT + 1, vec![gone.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[kept.txid(), gone.txid()]);
    let coin = dashcore::OutPoint::new(kept.txid(), 0);
    let source = crate::send::CoinSource::Outpoints(vec![coin]);
    let paid = send(&engine, &session, id, source, COIN / 2, false);
    super::mempool(&engine, &session, id, &paid);
    wait_stored(&session, id, &[paid.txid()]);
    let paid = paid.txid();
    abandon(&engine, &session, id, paid);
    let scan = |session: &Arc<NetworkSession>, second: &dashcore::Transaction| {
        mined(&engine, session, id, FUNDED_AT, vec![kept.clone()]);
        mined(&engine, session, id, FUNDED_AT + 1, vec![second.clone()]);
        for height in FUNDED_AT + 2..=TIP {
            mined(&engine, session, id, height, vec![foreign()]);
        }
        let mut heights = TIP + 1..;
        eventually("the scan is back", || {
            let height = heights.next().unwrap();
            mined(&engine, session, id, height, vec![foreign()]);
            reached(&engine, session, id).is_none()
        });
    };
    scan(&session, &gone);
    let block = (session.hub.history).read_wallet(&id, |h| {
        let context = &h.txs[&gone.txid()].context;
        context.block_info().unwrap().block_hash()
    });
    let session = reopen(&engine, session);
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let key = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, gone.txid());
    let mark = format!("{block} locked");
    (appdb.set_setting(&id.to_string(), &key, Some(&mark))).unwrap();
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let is_as_it_was = |when: &str| {
        let now = balances(&session, id);
        assert_eq!((now.confirmed, now.withheld), (COIN, COIN), "{when}");
        let marks = crate::fork_marks::load(&appdb, id).unwrap();
        assert!(marks[&gone.txid()].locked, "{when}");
        let abandoned = crate::tx_actions::abandoned_txids(&appdb, id).unwrap();
        assert!(abandoned.contains(&paid), "{when}");
    };
    for time in ["once", "twice"] {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1), "{time}");
        is_as_it_was(time);
        scan(&session, &foreign());
        eventually("both coins are read", || {
            balances(&session, id).confirmed == COIN
        });
        is_as_it_was(time);
    }
}

/// The way back can't be stored, and the session goes on: it stores no scanned
/// block, and the next start still has the wallet scanned again.
#[test]
fn a_way_back_that_is_not_stored_is_owed_to_the_next_start() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    engine.block_on(session.unload_wallet(id)).unwrap();
    let replay = Arc::clone(&session.live().unwrap().replay);
    replay.fail_writes.store(true, SeqCst);
    engine.block_on(session.load_wallet(id)).unwrap();
    replay.fail_writes.store(false, SeqCst);
    drop(replay);
    assert_eq!(reached(&engine, &session, id), None);
    header_chain(&session, &[(at, hash(SAVED))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), None);
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
}

/// A payment counts only in a block the headers have, sent or received, after a start and
/// after the wallet was closed. An abandoned one without a block stays abandoned.
#[test]
fn a_payment_counts_only_in_a_block_the_headers_have() {
    counts_only_in_a_block_of_the_headers(false);
}

/// So it is in a wallet that counted it before.
#[test]
fn a_wallet_that_counted_such_a_payment_before_is_put_right() {
    counts_only_in_a_block_of_the_headers(true);
}

fn counts_only_in_a_block_of_the_headers(counted_before: bool) {
    use super::own_spend_disk_tests::{abandon, send, spendable};
    use crate::history::TxStatusKind;
    for (closed, sent) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("sent {sent}, closed {closed}");
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let kept = funding(7, &[to.clone(), fresh_address(&engine, &session, id)], COIN);
        let coins = [0, 1].map(|n| dashcore::OutPoint::new(kept.txid(), n));
        let pay = |coin| {
            let source = crate::send::CoinSource::Outpoints(vec![coin]);
            send(&engine, &session, id, source, COIN / 2, false)
        };
        let before = |session: &NetworkSession| {
            mined(&engine, session, id, FUNDED_AT, vec![kept.clone()]);
            mined(&engine, session, id, TIP, vec![foreign()]);
        };
        before(&session);
        let p = match sent {
            true => pay(coins[0]),
            false => funding(8, std::slice::from_ref(&to), COIN / 2),
        };
        let received = funding(9, std::slice::from_ref(&to), COIN / 4);
        let never = [received, pay(coins[1])];
        for tx in std::iter::once(&p).chain(&never) {
            super::mempool(&engine, &session, id, tx);
            wait_stored(&session, id, &[tx.txid()]);
            abandon(&engine, &session, id, tx.txid());
        }
        before(&session);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        let first = super::block_with(vec![p.clone()]).block_hash();
        let next = super::block_with(vec![foreign()]).block_hash();
        let mut chain = vec![(TIP + 1, first)];
        if counted_before {
            mined(&engine, &session, id, TIP + 2, vec![foreign()]);
            chain.push((TIP + 2, next));
        }
        session.hub.settle_rereads();
        header_chain(&session, &chain);
        let tip = chain.last().unwrap().0;
        headers_up_to(&session, SyncState::Synced, tip);
        engine.block_on(session.write_scanned_blocks());
        engine.block_on(session.note_replaced_blocks());
        let session = reopen(&engine, session);
        if counted_before {
            let compared = Block {
                height: tip,
                hash: next,
            };
            let appdb = Arc::clone(&session.live().unwrap().appdb);
            let scope = dw_appdb::local_scope(&id.to_string());
            let key = crate::off_chain::KEY;
            let note = crate::off_chain::Note {
                compared: Some(compared),
                ..Default::default()
            };
            let note = serde_json::to_string(&(crate::off_chain::VERSION, note)).unwrap();
            (appdb.set_setting(&scope, key, Some(&note))).unwrap();
        }
        let status = |tx: &dashcore::Transaction| {
            (super::rows(&engine, &session, id).into_iter())
                .find(|r| r.0 == tx.txid().to_string())
                .map(|r| r.1)
        };
        if closed {
            engine.block_on(session.unload_wallet(id)).unwrap();
            let only = |place| place == TIP + 1;
            crate::chain_gaps::tests::write_headers(session.data_dir(), 0, only);
            engine.block_on(session.load_wallet(id)).unwrap();
            // Without a header for the block it was scanned to nothing is known yet.
            if !counted_before {
                assert_eq!(status(&p), Some(TxStatusKind::Unconfirmed), "{case}: open");
            }
        }
        chain[0].1 = hash(SAVED);
        header_chain(&session, &chain);
        headers_up_to(&session, SyncState::Synced, tip);
        engine.block_on(session.note_replaced_blocks());
        session.hub.settle_rereads();
        assert_eq!(status(&p), Some(TxStatusKind::Unconfirmed), "{case}");
        for tx in &never {
            assert_eq!(status(tx), Some(TxStatusKind::Abandoned), "{case}");
        }
        let left = if sent { COIN } else { 2 * COIN };
        assert_eq!(balances(&session, id).total, left, "{case}");
        // A wallet taken back offers nothing before its scan.
        let offered = spendable(&engine, &session, id, coins[1]);
        assert_eq!(offered, counted_before || !closed, "{case}");
    }
}

/// A closed wallet's abandoned payment that lost its block does not count once the wallet is
/// opened, also where that block is far below the one it was scanned to.
#[test]
fn an_abandoned_payment_far_below_the_scanned_block_does_not_count_once_opened() {
    use super::own_spend_disk_tests::abandon;
    use crate::history::TxStatusKind;
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let got = funding(8, std::slice::from_ref(&to), COIN);
    super::mempool(&engine, &session, id, &got);
    wait_stored(&session, id, &[got.txid()]);
    abandon(&engine, &session, id, got.txid());
    let far = TIP + crate::scanned_block::REPLACED_AT_MOST + 10;
    mined(&engine, &session, id, TIP, vec![got.clone()]);
    mined(&engine, &session, id, far, vec![foreign()]);
    wait_stored(&session, id, &[got.txid()]);
    let chain = [(TIP, got.clone()), (far, foreign())]
        .map(|(at, tx)| (at, super::block_with(vec![tx]).block_hash()));
    header_chain(&session, &chain);
    headers_up_to(&session, SyncState::Synced, far);
    assert_eq!(stored(&engine, &session, id).unwrap().block.height, far);
    let session = reopen(&engine, session);
    assert_eq!(balances(&session, id).total, COIN);
    engine.block_on(session.unload_wallet(id)).unwrap();
    let there = |place| place == TIP || place == far;
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, there);
    engine.block_on(session.load_wallet(id)).unwrap();
    session.hub.settle_rereads();
    let row = (super::rows(&engine, &session, id).into_iter())
        .find(|r| r.0 == got.txid().to_string())
        .map(|r| r.1);
    assert_eq!(row, Some(TxStatusKind::Unconfirmed));
    assert_eq!(balances(&session, id).total, 0);
}

/// The repair of a Platform funding asks the same as Activity: it abandons no
/// payment whose blocks are scanned again, and none in a block of the stored chain.
#[test]
fn the_repair_of_a_platform_funding_leaves_a_payment_that_may_be_in_a_block() {
    let (_dir, engine, session, id, txid) = left_over();
    let session = reopen(&engine, session);
    let repair = |session: &Arc<NetworkSession>| {
        let s = Arc::clone(session);
        engine.block_on(session.on_runtime(async move {
            let own = std::collections::BTreeSet::from([txid]);
            let manager = s.manager()?;
            s.abandon_inner_funding(&manager, id, txid, &own, None, None)
                .await
        }))
    };
    let refused = repair(&session);
    assert!(
        matches!(refused, Err(crate::EngineError::RescanInProgress)),
        "{refused:?}"
    );
    for height in FUNDED_AT..=TIP + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    headers(&session, SyncState::Synced);
    let demoted = (session.hub.history).read_wallet(&id, |h| h.fork_demoted_blocks());
    let [(_, height, stored)] = demoted[..] else {
        panic!("{demoted:?}");
    };
    engine.block_on(session.write_scanned_blocks());
    header_chain(&session, &[(height, stored)]);
    let refused = repair(&session);
    use crate::TxActionRefusal::Confirmed;
    assert!(
        matches!(refused, Err(crate::EngineError::TxActionRefused(Confirmed))),
        "{refused:?}"
    );
    // The payment is in its block while the headers have it.
    engine.block_on(session.reread_balances(id));
    // Its old mark is not cleared yet when it leaves the block again.
    let old = crate::fork_marks::writes(&[(txid, stored)], &Default::default());
    let old = [(old[0].0.as_str(), old[0].1.as_deref())];
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    appdb.set_settings_durable(&id.to_string(), &old).unwrap();
    drop(appdb);
    header_chain(&session, &[(height, hash(SAVED))]);
    let refused = repair(&session);
    assert!(
        matches!(refused, Err(crate::EngineError::TxActionRefused(Confirmed))),
        "not compared yet: {refused:?}"
    );
    engine.block_on(session.note_replaced_blocks());
    session.hub.settle_rereads();
    assert!(repair(&session).unwrap().contains(&txid));
}

/// A payment that leaves its block again while it is being put back, or right after, shows as
/// Pending after a restart; one that stays does not.
#[test]
fn a_payment_that_leaves_its_block_again_is_pending_after_a_restart() {
    for (leaves_again, already_back) in [(true, false), (true, true), (false, false)] {
        put_back(leaves_again, already_back, false);
    }
}

/// So does one of which a comparison finds that meanwhile.
#[test]
fn a_payment_compared_while_it_is_put_back_is_pending_after_a_restart() {
    for already_back in [false, true] {
        put_back(true, already_back, true);
    }
}

fn put_back(leaves_again: bool, already_back: bool, compared: bool) {
    use platform_wallet::changeset::{CoreChangeSet, PlatformWalletChangeSet};
    let (_dir, engine, session, id, txid) = left_over();
    let session = reopen(&engine, session);
    for height in FUNDED_AT..=TIP + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    super::own_spend_disk_tests::eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    headers(&session, SyncState::Synced);
    let demoted = (session.hub.history).read_wallet(&id, |h| h.fork_demoted_blocks());
    let [(_, height, stored)] = demoted[..] else {
        panic!("{demoted:?}");
    };
    let marked = |session: &NetworkSession| {
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        (crate::fork_marks::load(&appdb, id).unwrap()).contains_key(&txid)
    };
    let block = |session: &NetworkSession| {
        let entry = session.hub.history.get(&id, &txid).unwrap();
        entry.context.block_info().map(|b| b.height())
    };
    assert!(marked(&session));
    let leave = |session: &NetworkSession| {
        if compared {
            header_chain(session, &[(height, hash(SAVED))]);
            engine.block_on(session.note_replaced_blocks());
            return;
        }
        let core = CoreChangeSet {
            block_spends_truncated_above: Some(height - 1),
            ..Default::default()
        };
        let cut = PlatformWalletChangeSet {
            core: Some(core),
            ..Default::default()
        };
        let live = session.live().unwrap();
        live.store.forks.before_store(id.0, &cut).unwrap();
    };
    if already_back {
        header_chain(&session, &[(height, stored)]);
        engine.block_on(session.reread_balances(id));
        session.hub.settle_rereads();
        assert_eq!(block(&session), Some(height), "it is back");
        assert!(!marked(&session));
        leave(&session);
    } else {
        // The chain holds the block for the held run alone: the session's own never comes first.
        (session.hub).attach_headers(Arc::new(move |at| {
            let held = crate::coins::HOLD_APPDB_JOB.try_with(|_| ()).is_ok();
            let hash = (held && at == height).then_some(stored);
            Box::pin(async move { hash })
        }));
        let pause = Arc::new(crate::coins::TestPause::default());
        let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
        let s = Arc::clone(&session);
        let settles = async move { s.settle_fork_marks(id).await };
        let settles =
            (session.rt).spawn(crate::coins::HOLD_APPDB_JOB.scope(Arc::clone(&pause), settles));
        assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
        assert_eq!(block(&session), Some(height), "it is back");
        if leaves_again {
            leave(&session);
        }
        pause.release.notify_one();
        assert!(engine.block_on(settles).unwrap());
    }
    assert_eq!(marked(&session), leaves_again);
    let session = reopen(&engine, session);
    let left = (!leaves_again).then_some(height);
    let case =
        format!("leaves again {leaves_again}, already back {already_back}, compared {compared}");
    assert_eq!(block(&session), left, "{case}");
}

/// A wallet of an earlier version that went on showing a payment as confirmed which isn't any
/// more.
struct WronglyConfirmed {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    txid: dashcore::Txid,
    height: u32,
    /// The block the payment shows in.
    stored: BlockHash,
    /// The headers there are now.
    chain: Vec<(u32, BlockHash)>,
}

impl WronglyConfirmed {
    fn new() -> Self {
        let (dir, engine, session, id, txid) = left_over();
        let session = reopen(&engine, session);
        for height in FUNDED_AT..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        super::own_spend_disk_tests::eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        headers(&session, SyncState::Synced);
        let demoted = (session.hub.history).read_wallet(&id, |h| h.fork_demoted_blocks());
        let [(_, height, stored)] = demoted[..] else {
            panic!("{demoted:?}");
        };
        header_chain(&session, &[(height, stored)]);
        engine.block_on(session.reread_balances(id));
        super::own_spend_disk_tests::eventually("its mark is cleared", || {
            let appdb = Arc::clone(&session.live().unwrap().appdb);
            crate::fork_marks::load(&appdb, id).unwrap().is_empty()
        });
        // The session does not compare on its own from here on.
        headers(&session, SyncState::Syncing);
        drop(engine.block_on(session.scanned_blocks.lock()));
        session.hub.settle_rereads();
        // It compared up to a block of the new chain.
        let tip = Block {
            height: height + 4,
            hash: hash(77),
        };
        let note = crate::off_chain::Note {
            compared: Some(tip),
            ..Default::default()
        };
        let note = serde_json::to_string(&(crate::off_chain::VERSION, note)).unwrap();
        let note = note.replace("compared_all", "compared");
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        let scope = dw_appdb::local_scope(&id.to_string());
        (appdb.set_setting(&scope, crate::off_chain::KEY, Some(&note))).unwrap();
        drop(appdb);
        let mut chain: Vec<(u32, BlockHash)> = session.hub.history.read(&id, |txs| {
            (txs.iter().filter(|(t, _)| **t != txid))
                .filter_map(|(_, e)| e.context.block_info())
                .map(|b| (b.height(), b.block_hash()))
                .collect()
        });
        chain.extend([(height, hash(SAVED)), (tip.height, tip.hash)]);
        let wallet = Self {
            _dir: dir,
            engine,
            session,
            id,
            txid,
            height,
            stored,
            chain,
        };
        assert!(wallet.is_as_before());
        wallet
    }

    /// The payment was put right once, and shows as confirmed again since.
    fn was_put_right_before(&self) {
        let appdb = Arc::clone(&self.session.live().unwrap().appdb);
        let scope = dw_appdb::local_scope(&self.id.to_string());
        let note = appdb.setting(&scope, crate::off_chain::KEY).unwrap();
        let (version, mut note): (u32, crate::off_chain::Note) =
            serde_json::from_str(&note.unwrap()).unwrap();
        note.done.insert(Block {
            height: self.height,
            hash: self.stored,
        });
        let note = serde_json::to_string(&(version, note)).unwrap();
        (appdb.set_setting(&scope, crate::off_chain::KEY, Some(&note))).unwrap();
    }

    fn restart(self) -> Self {
        let session = reopen(&self.engine, self.session);
        headers(&session, SyncState::Synced);
        Self { session, ..self }
    }

    fn compare(&self, chain: &[(u32, BlockHash)]) {
        header_chain(&self.session, chain);
        self.engine.block_on(self.session.note_replaced_blocks());
        self.session.hub.settle_rereads();
    }

    /// The payment shows as before, and all is still to be compared.
    fn is_as_before(&self) -> bool {
        let entry = (self.session.hub.history).get(&self.id, &self.txid);
        let block = entry.unwrap().context.block_info().map(|b| b.height());
        block == Some(self.height) && !self.is_compared()
    }

    fn is_compared(&self) -> bool {
        let appdb = Arc::clone(&self.session.live().unwrap().appdb);
        let scope = dw_appdb::local_scope(&self.id.to_string());
        let note = appdb.setting(&scope, crate::off_chain::KEY).unwrap();
        note.is_some_and(|note| {
            let (_, note): (u32, crate::off_chain::Note) = serde_json::from_str(&note).unwrap();
            note.compared.is_some()
        })
    }

    fn assert_put_right(&self) {
        let entry = (self.session.hub.history).get(&self.id, &self.txid);
        assert_eq!(entry.unwrap().context.block_info(), None);
        assert!(self.is_compared());
    }

    fn is_marked(&self) -> bool {
        let appdb = Arc::clone(&self.session.live().unwrap().appdb);
        (crate::fork_marks::load(&appdb, self.id).unwrap()).contains_key(&self.txid)
    }
}

/// A payment that isn't confirmed any more shows as Pending, also where an earlier version went
/// on showing it as confirmed.
#[test]
fn a_payment_an_earlier_version_went_on_showing_as_confirmed_is_put_right() {
    let mut wallet = WronglyConfirmed::new();
    for when in ["at once", "a start", "another start"] {
        wallet.compare(&wallet.chain);
        wallet.assert_put_right();
        assert!(wallet.is_marked(), "{when}");
        wallet = wallet.restart();
    }
}

/// A closed wallet with such a payment is not done before it is open.
#[test]
fn a_payment_of_a_closed_wallet_is_put_right_once_it_is_open() {
    let wallet = WronglyConfirmed::new();
    let (engine, session, id) = (&wallet.engine, &wallet.session, wallet.id);
    engine.block_on(session.unload_wallet(id)).unwrap();
    wallet.was_put_right_before();
    wallet.compare(&wallet.chain);
    assert!(!wallet.is_compared(), "closed");
    engine.block_on(session.load_wallet(id)).unwrap();
    wallet.compare(&wallet.chain);
    wallet.assert_put_right();
}

/// Until all is compared nothing changes: not while a header is not there, nor when the app
/// ends before. The next start begins again.
#[test]
fn a_comparison_that_did_not_end_changes_nothing_and_begins_again() {
    let wallet = WronglyConfirmed::new();
    let known: Vec<_> = (wallet.chain.iter().copied())
        .filter(|(height, _)| *height != wallet.height)
        .collect();
    wallet.compare(&known);
    assert!(wallet.is_as_before(), "a header is not there");
    let pause = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
    *wallet.session.hub.pause_comparison.lock().unwrap() = Some(Arc::clone(&pause));
    header_chain(&wallet.session, &wallet.chain);
    let session = Arc::clone(&wallet.session);
    let compares = (wallet.session.rt).spawn(async move { session.note_replaced_blocks().await });
    assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
    assert!(wallet.is_as_before(), "before it is stored");
    compares.abort();
    let _ = wallet.engine.block_on(compares);
    assert!(wallet.is_as_before(), "cut off");
    let wallet = wallet.restart();
    assert!(wallet.is_as_before(), "a start later");
    wallet.compare(&wallet.chain);
    wallet.assert_put_right();
}

/// When a session compares a wallet's blocks once those above [`FORK`] were
/// replaced: before anything but the new headers tells of dash-spv's step back,
/// between that and the new blocks, while they are being stored, or after them.
#[derive(Debug, Clone, Copy)]
enum Compared {
    Before,
    Between,
    Meanwhile,
    After,
}

const FORK: u32 = FUNDED_AT + 2;

/// An open wallet follows a fork: dash-spv takes it back to the fork and it is
/// scanned from there. Whenever its blocks are compared meanwhile, the next start
/// has nothing to do, also without a network: a payment that fell out can be
/// abandoned, and the wallet sends and signs. What is noted of a block below the
/// fork stays.
#[test]
fn an_open_wallet_that_followed_a_fork_has_nothing_left_to_scan() {
    use super::own_spend_disk_tests::{Accept, eventually, prepare, send};
    use Compared::*;
    let cases = [Before, Between, Meanwhile, After];
    for (compared, below) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        let case = format!("{compared:?}, one below: {below}");
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let [kept, spent, low] = [7, 8, 9].map(|n| funding(n, std::slice::from_ref(&to), COIN));
        let first = vec![kept.clone(), spent.clone()];
        mined(&engine, &session, id, FUNDED_AT, first);
        mined(&engine, &session, id, FORK, vec![low.clone()]);
        let coin = |tx: &dashcore::Transaction| dashcore::OutPoint::new(tx.txid(), 0);
        let source = crate::send::CoinSource::Outpoints(vec![coin(&spent)]);
        let paid = send(&engine, &session, id, source, COIN / 2, false);
        super::mempool(&engine, &session, id, &paid);
        mined(&engine, &session, id, TIP, vec![paid.clone()]);
        let persister = Arc::clone(&session.live().unwrap().persister);
        let stored_there = |tx: &dashcore::Transaction| {
            use platform_wallet::changeset::PlatformWalletPersistence;
            persister.flush(id.0).unwrap();
            let record = persister.get_core_tx_record(id.0, &tx.txid()).unwrap();
            record.and_then(|r| r.context.block_info().map(|b| b.block_hash()))
        };
        eventually("the payments are stored in their blocks", || {
            [&kept, &low, &paid]
                .iter()
                .all(|tx| stored_there(tx).is_some())
        });
        let [block, low_block, paid_block] =
            [&kept, &low, &paid].map(|tx| stored_there(tx).unwrap());
        let old = [(FUNDED_AT, block), (FORK, low_block), (TIP, paid_block)];
        header_chain(&session, &old);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id).unwrap().block.height, TIP);

        let low_block = if below { hash(9) } else { low_block };
        let mut chain = vec![(FUNDED_AT, block), (FORK, low_block)];
        chain.extend((FORK + 1..=TIP + 9).map(|height| (height, hash(SAVED))));
        header_chain(&session, &chain);
        let compare = || engine.block_on(session.note_replaced_blocks());
        let cut = || {
            super::deliver(&engine, &session, id, |wm| {
                Box::pin(async move {
                    use platform_wallet::key_wallet_manager::WalletInterface;
                    wm.truncate_above(FORK).unwrap();
                })
            });
            let appdb = Arc::clone(&session.live().unwrap().appdb);
            eventually("the step back is stored", || {
                let marks = crate::fork_marks::load(&appdb, id).unwrap();
                marks.contains_key(&paid.txid())
            });
            engine.block_on(session.live().unwrap().replay.settled());
        };
        let new_blocks = || {
            for height in FORK + 1..=TIP + 1 {
                mined(&engine, &session, id, height, vec![foreign()]);
            }
            let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
            eventually("the new blocks are stored", || {
                crate::store::stored_heights(&db, &id.0).unwrap().0 == Some(TIP + 1)
            });
        };
        match compared {
            Before => {
                compare();
                assert!(!noted(&engine, &session, id).is_empty(), "{case}");
                cut();
                new_blocks();
            }
            Between => {
                cut();
                compare();
                assert!(!noted(&engine, &session, id).is_empty(), "{case}");
                new_blocks();
            }
            Meanwhile => {
                let pause = Arc::new(crate::coins::TestPause::default());
                *session.hub.pause_comparison.lock().unwrap() = Some(Arc::clone(&pause));
                let comparison = {
                    let s = Arc::clone(&session);
                    session
                        .rt
                        .spawn(async move { s.note_replaced_blocks().await })
                };
                eventually("a comparison is about to note", || {
                    pause.reached.load(SeqCst)
                });
                cut();
                new_blocks();
                pause.release.notify_one();
                engine.block_on(comparison).unwrap();
            }
            After => {
                cut();
                new_blocks();
                compare();
            }
        }
        let low_entry: Vec<u32> = below.then_some(FORK).into_iter().collect();
        eventually("only what is below the fork is noted", || {
            let left = noted(&engine, &session, id);
            left.iter().map(|e| e.height).collect::<Vec<_>>() == low_entry
        });
        headers_up_to(&session, SyncState::Synced, TIP + 1);
        eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        let last = stored(&engine, &session, id);
        assert_eq!(last, only(block_at(TIP + 1)), "{case}");
        compare();
        assert_eq!(
            noted(&engine, &session, id).len(),
            low_entry.len(),
            "{case}"
        );
        drop(persister);
        crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
        if below {
            continue;
        }

        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), None, "{case}");
        let extras = engine.block_on(session.tx_detail_extras(id, paid.txid()));
        assert!(extras.unwrap().can_abandon, "{case}");
        let source = crate::send::CoinSource::Outpoints(vec![coin(&kept)]);
        let accept = Arc::new(Accept::default());
        let sent = prepare(&engine, &session, id, source, COIN / 2, false, &accept).1;
        drop(sent.unwrap());
        sign(&engine, &session, id, &kept).unwrap();
    }
}

fn block_at(height: u32) -> Block {
    block(height, SAVED)
}

/// Where the chains part in the tests below, and how far the wallet was scanned on
/// the old one.
const PART: u32 = BIRTH + 10;
const TOP: u32 = BIRTH + 20;

/// An open wallet with payments in blocks at [`PART`] - 4, + 2, + 6 and [`TOP`], all
/// of them replaced, and noted with the block it was scanned to.
struct Replaced {
    dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
}

impl Replaced {
    fn new() -> Self {
        let (dir, engine, session, id) = engine_wallet();
        let new = Self {
            dir,
            engine,
            session,
            id,
        };
        let to = fresh_address(&new.engine, &new.session, id);
        let mut txids = Vec::new();
        let mut top = hash(0);
        for height in BIRTH + 1..=TOP {
            let paid = Self::HEIGHTS.contains(&height).then(|| {
                let n = u8::try_from(height - BIRTH + 40).unwrap();
                funding(n, std::slice::from_ref(&to), COIN)
            });
            txids.extend(paid.iter().map(|paid| paid.txid()));
            let txs = paid.map_or_else(|| vec![foreign()], |paid| vec![paid]);
            top = super::block_with(txs.clone()).block_hash();
            mined(&new.engine, &new.session, id, height, txs);
        }
        wait_stored(&new.session, id, &txids);
        new.is_stored(TOP);
        header_chain(&new.session, &[(TOP, top)]);
        headers_up_to(&new.session, SyncState::Synced, TOP);
        let last = stored(&new.engine, &new.session, id);
        let top = Block {
            height: TOP,
            hash: top,
        };
        assert_eq!(last, only(top));
        let chain: Vec<_> = (BIRTH + 1..=TOP + 9).map(|h| (h, hash(SAVED))).collect();
        header_chain(&new.session, &chain);
        new.engine.block_on(new.session.note_replaced_blocks());
        new
    }

    const HEIGHTS: [u32; 4] = [PART - 4, PART + 2, PART + 6, TOP];

    /// The heights noted, each once.
    fn noted(&self) -> std::collections::BTreeSet<u32> {
        let noted = noted(&self.engine, &self.session, self.id);
        noted.iter().map(|e| e.height).collect()
    }

    fn all(&self) -> bool {
        self.noted() == Self::HEIGHTS.into()
    }

    fn is_stored(&self, height: u32) {
        let live = self.session.live().unwrap();
        super::own_spend_disk_tests::eventually("the height is stored", || {
            live.replay.last_commit(self.id) == Some(height)
        });
        self.engine.block_on(live.replay.settled());
    }

    /// dash-spv takes the wallet back to `fork`, and that is stored.
    fn cut(&self, fork: u32) {
        super::deliver(&self.engine, &self.session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(fork).unwrap();
            })
        });
        let live = self.session.live().unwrap();
        super::own_spend_disk_tests::eventually("the step back is stored", || {
            live.store
                .forks
                .followed
                .fork(self.id)
                .is_some_and(|known| known <= fork)
        });
    }

    fn scan(&self, heights: std::ops::RangeInclusive<u32>) {
        for height in heights {
            mined(
                &self.engine,
                &self.session,
                self.id,
                height,
                vec![foreign()],
            );
        }
    }

    /// Scans up to `to`, and that is stored. The old chain can have stored `to` too:
    /// the height before it tells the two apart.
    fn scan_stored(&self, from: u32, to: u32) {
        if from < to {
            self.scan(from..=to - 1);
            self.is_stored(to - 1);
        }
        self.scan(to..=to);
        self.is_stored(to);
    }

    /// A store of the wallet at `height`, past key-wallet.
    fn store_at(&self, height: u32) {
        use platform_wallet::changeset::{PlatformWalletChangeSet, PlatformWalletPersistence};
        let core = platform_wallet::changeset::CoreChangeSet {
            synced_height: Some(height),
            last_processed_height: Some(height),
            ..Default::default()
        };
        let changeset = PlatformWalletChangeSet {
            core: Some(core),
            ..Default::default()
        };
        let live = self.session.live().unwrap();
        live.store.store(self.id.0, changeset).unwrap();
    }

    fn settles_to(&self, left: &[u32]) {
        super::own_spend_disk_tests::eventually("what is done goes", || {
            self.noted() == left.iter().copied().collect()
        });
    }

    /// The app is killed now: its data as the next start finds it.
    fn killed(&self) -> tempfile::TempDir {
        let copy = tempfile::tempdir().unwrap();
        dw_testutil::copy_dir(&self.dir.path().join("data"), &copy.path().join("data"));
        copy
    }
}

/// A store of the old chain that comes after the step back, up to the height the
/// wallet had there, is not taken for the new one.
#[test]
fn a_late_store_of_the_old_chain_settles_nothing() {
    let w = Replaced::new();
    assert!(w.all(), "{:?}", w.noted());
    w.cut(PART);
    for height in [PART + 3, TOP] {
        w.store_at(height);
        assert!(w.all(), "{height}: {:?}", w.noted());
    }
    w.scan(PART + 1..=TOP + 1);
    w.settles_to(&[PART - 4]);
}

/// Part of the way up nothing goes, whether the scan is above a noted block or not.
#[test]
fn a_scan_part_of_the_way_up_settles_nothing() {
    let w = Replaced::new();
    w.cut(PART);
    for height in PART + 1..=TOP {
        w.scan_stored(height, height);
        assert!(w.all(), "{height}: {:?}", w.noted());
    }
    w.scan(TOP + 1..=TOP + 1);
    w.settles_to(&[PART - 4]);
}

/// Something of the new blocks is not stored: what is noted stays.
#[test]
fn a_store_that_failed_settles_nothing() {
    let w = Replaced::new();
    w.cut(PART);
    let failed = Arc::new(AtomicBool::new(false));
    let live = w.session.live().unwrap();
    let fails = Arc::clone(&failed);
    *live.store.fail_store.lock().unwrap() = Some(Box::new(move |changes| {
        changes.core.is_some() && !fails.swap(true, SeqCst)
    }));
    w.scan(PART + 1..=PART + 1);
    super::own_spend_disk_tests::eventually("a store fails", || failed.load(SeqCst));
    *live.store.fail_store.lock().unwrap() = None;
    drop(live);
    w.scan(PART + 2..=TOP + 2);
    let to = fresh_address(&w.engine, &w.session, w.id);
    let last = funding(77, std::slice::from_ref(&to), COIN);
    mined(&w.engine, &w.session, w.id, TOP + 3, vec![last.clone()]);
    wait_stored(&w.session, w.id, &[last.txid()]);
    // The last payment's block is not on the chain either, and may be noted.
    let all = Replaced::HEIGHTS.into();
    assert!(w.noted().is_superset(&all), "{:?}", w.noted());
    w.store_at(TOP + 3);
    assert!(w.noted().is_superset(&all), "{:?}", w.noted());
}

/// The chain is replaced once more before the scan is back: from below the first
/// fork, everything above the lower one was scanned again; from above it, nothing
/// below the first. What the chain in between had reached settles nothing.
#[test]
fn a_second_fork_settles_only_what_was_scanned_again() {
    for (second, left) in [(PART - 5, vec![]), (PART + 3, vec![PART - 4])] {
        let w = Replaced::new();
        w.cut(PART);
        w.scan_stored(PART + 1, PART + 5);
        w.cut(second);
        w.store_at(TOP);
        assert!(w.all(), "{second}: {:?}", w.noted());
        w.scan_stored(second + 1, TOP);
        assert!(w.all(), "{second}: {:?}", w.noted());
        w.scan(TOP + 1..=TOP + 1);
        w.settles_to(&left);

        // Once more, with the chain in between above the first one.
        w.scan_stored(TOP + 2, TOP + 5);
        w.cut(TOP);
        let before = w.noted();
        w.store_at(TOP + 5);
        assert_eq!(w.noted(), before, "{second}");
    }
}

/// A closed wallet has the same payments. dash-spv takes only the open one back:
/// the closed one keeps what is noted and the block it was scanned to.
#[test]
fn a_closed_wallet_keeps_what_is_noted_when_the_open_one_is_done() {
    let w = Replaced::new();
    let other = super::own_spend_disk_tests::second_wallet(&w.engine, &w.session);
    let to = fresh_address(&w.engine, &w.session, other);
    let paid = funding(99, std::slice::from_ref(&to), COIN);
    mined(&w.engine, &w.session, other, TOP, vec![paid.clone()]);
    wait_stored(&w.session, other, &[paid.txid()]);
    let top = Block {
        height: TOP,
        hash: super::block_with(vec![paid.clone()]).block_hash(),
    };
    header_chain(&w.session, &[(TOP, top.hash)]);
    w.engine.block_on(w.session.store_scanned_block(other));
    w.engine.block_on(w.session.unload_wallet(other)).unwrap();
    let chain: Vec<_> = (BIRTH + 1..=TOP + 9).map(|h| (h, hash(SAVED))).collect();
    header_chain(&w.session, &chain);
    w.engine.block_on(w.session.note_replaced_blocks());
    let state = || {
        let last = w.engine.block_on(w.session.scanned_block(other)).unwrap();
        (noted(&w.engine, &w.session, other), last)
    };
    let before = state();
    assert_eq!((before.0.len(), before.1), (2, only(top)));
    w.cut(PART);
    w.scan(PART + 1..=TOP + 1);
    w.settles_to(&[PART - 4]);
    assert_eq!(state(), before);
}

/// The app is killed between the step back and the end of the scan, or just after
/// what was noted went: the next start scans too much rather than too little, and a
/// payment of the new blocks is there.
#[test]
fn a_kill_while_a_fork_is_followed_loses_no_payment() {
    let w = Replaced::new();
    let to = fresh_address(&w.engine, &w.session, w.id);
    let new = funding(77, std::slice::from_ref(&to), COIN);
    let again = |copy: &tempfile::TempDir| {
        let saved = copy.path().join("data");
        assert!(saved.exists());
        let (engine, session) = opened_again(copy.path());
        let from = reached(&engine, &session, w.id);
        let stored = (session.hub.history).read_wallet(&w.id, |h| h.txs.contains_key(&new.txid()));
        (from, stored)
    };
    crate::chain_gaps::tests::write_headers(w.session.data_dir(), 0, |_| true);
    let (from, _) = again(&w.killed());
    assert!(from.is_some_and(|from| from <= PART), "before: {from:?}");
    w.cut(PART);
    let (from, _) = again(&w.killed());
    assert!(
        from.is_some_and(|from| from <= PART),
        "stepped back: {from:?}"
    );
    mined(&w.engine, &w.session, w.id, PART + 1, vec![new.clone()]);
    let its_block = (w.session.hub.history).read_wallet(&w.id, |h| {
        let context = &h.txs[&new.txid()].context;
        context.block_info().unwrap().block_hash()
    });
    let mut chain: Vec<_> = (BIRTH + 1..=TOP + 9).map(|h| (h, hash(SAVED))).collect();
    chain.retain(|(height, _)| *height != PART + 1);
    chain.push((PART + 1, its_block));
    header_chain(&w.session, &chain);
    w.scan_stored(PART + 2, TOP);
    let (from, stored) = again(&w.killed());
    assert!(from.is_some_and(|from| from <= PART) && stored, "{from:?}");
    w.scan(TOP + 1..=TOP + 1);
    w.settles_to(&[PART - 4]);
    let (_, stored) = again(&w.killed());
    assert!(
        stored,
        "what was noted went only after the new blocks were stored"
    );
}

/// The chain is shorter when a closed wallet is opened, which says nothing of where it
/// parts from the wallet's. The wallet's old block stays stored over a restart, until
/// the chain has one there and it is noted.
#[test]
fn a_wallet_taken_back_to_the_end_of_the_chain_keeps_its_old_block() {
    use super::own_spend_disk_tests::eventually;
    use crate::chain_gaps::tests::write_headers;
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    header_chain(&session, &[(TIP, hash(1))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
    engine.block_on(session.unload_wallet(id)).unwrap();

    let end = TIP - 1;
    let chain = |to: u32| -> Vec<_> { (FUNDED_AT..=to).map(|h| (h, hash(SAVED))).collect() };
    header_chain(&session, &chain(end));
    headers_up_to(&session, SyncState::Synced, end);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(end));
    stored(&engine, &session, id);
    write_headers(session.data_dir(), 0, |height| height <= end);

    let session = reopen(&engine, session);
    let last = engine.block_on(session.scanned_block(id)).unwrap();
    assert_eq!(last, only(block(TIP, 1)));
    for height in TIP..=TIP + 1 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    header_chain(&session, &chain(TIP + 9));
    headers_up_to(&session, SyncState::Synced, TIP + 1);
    eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
    assert_eq!(stored(&engine, &session, id), only(block_at(TIP + 1)));
    assert_eq!(noted(&engine, &session, id).len(), 1);
    write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    let from = reached(&engine, &session, id);
    assert!(from.is_some_and(|from| from < FUNDED_AT), "{from:?}");
}

/// A wallet opened in a running session counts as on the chain once its block was
/// found there, not for the headers saved on the device.
#[test]
fn a_wallet_opened_later_is_on_the_chain_only_once_that_was_seen() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(&engine, &session, id, TIP, vec![foreign()]);
    header_chain(&session, &[(TIP, hash(SAVED))]);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block_at(TIP)));
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    headers(&session, SyncState::Syncing);
    for seen in [false, true] {
        engine.block_on(session.unload_wallet(id)).unwrap();
        engine.block_on(session.load_wallet(id)).unwrap();
        if seen {
            headers(&session, SyncState::Synced);
            stored(&engine, &session, id);
            headers(&session, SyncState::Syncing);
        }
        header_chain(&session, &[(TIP, hash(3))]);
        engine.block_on(session.note_replaced_blocks());
        let noted = noted(&engine, &session, id);
        assert_eq!(noted.len(), 1);
        assert_eq!(noted[0].followed, seen);
        header_chain(&session, &[(TIP, hash(SAVED))]);
        engine.block_on(session.note_replaced_blocks());
    }
}

/// A block dash-spv did not take the wallet back for stays noted when a later fork
/// begins above it, in the session and after a restart in the middle of the scan,
/// until a start has the wallet scanned from below it. So does the wallet's old block
/// when it can't be noted.
#[test]
fn a_second_fork_above_the_first_leaves_what_was_noted_for_the_first() {
    use super::own_spend_disk_tests::eventually;
    use crate::chain_gaps::tests::write_headers;
    for (restarted, refused) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("restarted {restarted}, the first note refused {refused}");
        let (_dir, engine, session, id) = engine_wallet();
        mined(&engine, &session, id, TIP, vec![foreign()]);
        header_chain(&session, &[(TIP, hash(1))]);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
        write_headers(session.data_dir(), 0, |height| height < FUNDED_AT);

        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), None);
        follow_forks(&engine, &session);
        let first: Vec<_> = (FUNDED_AT..=TIP + 9).map(|h| (h, hash(3))).collect();
        header_chain(&session, &first);
        if refused {
            refuse_notes(&session, true);
        }
        engine.block_on(session.note_replaced_blocks());
        let of_the_first = noted(&engine, &session, id);
        assert_eq!(of_the_first.len(), usize::from(!refused));
        assert!(of_the_first.iter().all(|e| !e.followed));

        super::deliver(&engine, &session, id, |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(FORK).unwrap();
            })
        });
        let live = session.live().unwrap();
        eventually("the step back is stored", || {
            live.store.forks.followed.fork(id) == Some(FORK)
        });
        drop(live);
        let kept = first.into_iter().filter(|(height, _)| *height <= FORK);
        let above = (FORK + 1..=TIP + 9).map(|height| (height, hash(SAVED)));
        let second: Vec<_> = kept.chain(above).collect();
        header_chain(&session, &second);
        write_headers(session.data_dir(), 0, |_| true);
        let session = if restarted {
            let session = reopen(&engine, session);
            assert_eq!(reached(&engine, &session, id), Some(FORK));
            assert_eq!(noted(&engine, &session, id), of_the_first);
            header_chain(&session, &second);
            session
        } else {
            session
        };
        for height in FORK + 1..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        if refused {
            refuse_notes(&session, false);
        }
        headers_up_to(&session, SyncState::Synced, TIP + 1);
        eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        assert_eq!(stored(&engine, &session, id), only(block_at(TIP + 1)));
        engine.block_on(session.note_replaced_blocks());
        assert_eq!(noted(&engine, &session, id).len(), 1, "{case}");

        let session = reopen(&engine, session);
        let from = reached(&engine, &session, id);
        assert!(from.is_some_and(|from| from < FUNDED_AT), "{from:?}");
        assert_eq!(noted(&engine, &session, id), []);
    }
}

/// As a start of dash-spv does for the open wallets.
fn follow_forks(engine: &Engine, session: &NetworkSession) {
    let manager = Arc::clone(&session.live().unwrap().manager);
    engine.block_on(session.follow_forks(&manager));
}

/// What is noted of replaced blocks can't be stored, or can again.
fn refuse_notes(session: &NetworkSession, refused: bool) {
    refuse_setting(session, crate::off_chain::KEY, refused);
}

pub(super) fn refuse_setting(session: &NetworkSession, key: &str, refused: bool) {
    let db = rusqlite::Connection::open(session.data_dir().join("app.sqlite")).unwrap();
    db.execute_batch(&if refused {
        format!(
            "CREATE TRIGGER \"refuse_{key}\" BEFORE INSERT ON settings_kv \
             WHEN NEW.key = '{key}' BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        )
    } else {
        format!("DROP TRIGGER \"refuse_{key}\";")
    })
    .unwrap();
}

/// A wallet without a stored block gets one only once its payments were compared. A
/// payment that is noted then stays noted, also when the note could not be stored at
/// first, and when a fork above it is followed.
#[test]
fn a_wallet_without_a_stored_block_is_compared_before_it_has_one() {
    use super::own_spend_disk_tests::eventually;
    for refused in [false, true] {
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let paid = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        wait_stored(&session, id, &[paid.txid()]);

        let session = reopen(&engine, session);
        follow_forks(&engine, &session);
        if refused {
            refuse_notes(&session, true);
        }
        let first: Vec<_> = (FUNDED_AT..=TIP + 9).map(|h| (h, hash(3))).collect();
        header_chain(&session, &first);
        headers(&session, SyncState::Synced);
        engine.block_on(session.note_replaced_blocks());
        if refused {
            assert_eq!(noted(&engine, &session, id), []);
            assert_eq!(stored(&engine, &session, id), None);
            refuse_notes(&session, false);
        }
        let is_noted = |when: &str| {
            engine.block_on(session.note_replaced_blocks());
            let noted = noted(&engine, &session, id);
            assert_eq!(noted.len(), 1, "{when}, {refused}: {noted:?}");
            assert_eq!(noted[0].height, FUNDED_AT, "{when}, {refused}");
            assert!(!noted[0].followed, "{when}, {refused}");
        };
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 3)));
        is_noted("the tip is stored");

        super::deliver(&engine, &session, id, |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(FORK).unwrap();
            })
        });
        let live = session.live().unwrap();
        eventually("the step back is stored", || {
            live.store.forks.followed.fork(id) == Some(FORK)
        });
        drop(live);
        let kept = first.into_iter().filter(|(height, _)| *height <= FORK);
        let above = (FORK + 1..=TIP + 9).map(|height| (height, hash(SAVED)));
        header_chain(&session, &kept.chain(above).collect::<Vec<_>>());
        for height in FORK + 1..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        headers_up_to(&session, SyncState::Synced, TIP + 1);
        eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        assert_eq!(stored(&engine, &session, id), only(block_at(TIP + 1)));
        is_noted("replaced above it");
    }
}

/// A wallet above the saved headers stays where it is, sends and signs. If its last
/// block is not on the chain once the headers are synced, that is noted, and the next
/// start has the wallet scanned again from below it.
#[test]
fn a_wallet_above_the_saved_headers_is_compared_once_they_are_synced() {
    use super::own_spend_disk_tests::{Accept, prepare};
    use crate::chain_gaps::tests::write_headers;
    for replaced in [false, true] {
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let paid = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        wait_stored(&session, id, &[paid.txid()]);
        header_chain(&session, &[(TIP, hash(1))]);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
        write_headers(session.data_dir(), 0, |height| height < TIP);

        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), None, "{replaced}");
        let coin = dashcore::OutPoint::new(paid.txid(), 0);
        let source = crate::send::CoinSource::Outpoints(vec![coin]);
        let accept = Arc::new(Accept::default());
        let sent = prepare(&engine, &session, id, source, COIN / 2, false, &accept).1;
        drop(sent.unwrap());
        sign(&engine, &session, id, &paid).unwrap();

        let now = if replaced { SAVED } else { 1 };
        header_chain(&session, &[(TIP, hash(now)), (TIP + 1, hash(SAVED))]);
        mined(&engine, &session, id, TIP + 1, vec![foreign()]);
        headers_up_to(&session, SyncState::Synced, TIP + 1);
        assert_eq!(stored(&engine, &session, id), only(block_at(TIP + 1)));
        let heights: Vec<u32> = noted(&engine, &session, id)
            .iter()
            .map(|e| e.height)
            .collect();
        assert_eq!(
            heights,
            replaced.then_some(TIP).into_iter().collect::<Vec<_>>()
        );
        write_headers(session.data_dir(), 0, |_| true);
        let session = reopen(&engine, session);
        let from = reached(&engine, &session, id);
        assert_eq!(from.is_some_and(|from| from < TIP), replaced, "{from:?}");
    }
}

fn is_closed(engine: &Engine, session: &NetworkSession, id: WalletId) -> bool {
    engine.block_on(session.is_owed_a_look_back(id)).unwrap()
}

/// Closes a wallet, and nothing says so.
fn closed_without_a_mark(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) {
    engine.block_on(session.unload_wallet(id)).unwrap();
    assert!(is_closed(engine, session, id));
    engine.block_on(session.unmark_closed(id, None)).unwrap();
}

fn listed(session: &NetworkSession) -> Option<std::collections::BTreeSet<WalletId>> {
    let db = Arc::clone(&session.live().unwrap().appdb);
    crate::multiwallet::read_startup_list(&db).unwrap()
}

/// `id` is scanned up to its height again, online: it has a stored block and is a
/// wallet like any other, over two more starts too.
fn is_ordinary_again(
    engine: &Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    at: u32,
) -> Arc<NetworkSession> {
    use super::own_spend_disk_tests::eventually;
    for height in reached(engine, &session, id).unwrap_or(at) + 1..=at + 1 {
        mined(engine, &session, id, height, vec![foreign()]);
    }
    eventually("the scan is back", || {
        reached(engine, &session, id).is_none()
    });
    let tip = at + 2;
    mined(engine, &session, id, tip, vec![foreign()]);
    header_chain(&session, &[at, tip].map(|height| (height, hash(SAVED))));
    headers_up_to(&session, SyncState::Synced, tip);
    assert_eq!(stored(engine, &session, id), only(block_at(tip)));
    let mut session = session;
    for start in 0..2 {
        session = reopen(engine, session);
        assert!(!is_closed(engine, &session, id), "{start}");
        assert_eq!(reached(engine, &session, id), None, "{start}");
        let last = engine.block_on(session.scanned_block(id)).unwrap();
        assert_eq!(last, only(block_at(tip)), "{start}");
    }
    session
}

/// A wallet is closed and opened by the next start: that looks through its last
/// blocks once, whether it stayed on the list, or had no mark until it was put on it.
/// One that stayed open is not.
#[test]
fn a_closed_wallet_a_start_opens_is_looked_through_once() {
    for listed_later in [false, true] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        let open = super::own_spend_disk_tests::second_wallet(&engine, &session);
        if listed_later {
            engine
                .block_on(session.set_load_on_startup(id, false))
                .unwrap();
            closed_without_a_mark(&engine, &session, id);
            let session = &session;
            engine
                .block_on(session.set_load_on_startup(id, true))
                .unwrap();
        } else {
            engine.block_on(session.unload_wallet(id)).unwrap();
        }
        assert!(is_closed(&engine, &session, id), "{listed_later}");
        let session = reopen(&engine, session);
        assert_eq!(
            reached(&engine, &session, id),
            Some(at - 100),
            "{listed_later}"
        );
        assert!(!is_closed(&engine, &session, id), "{listed_later}");
        assert!(!is_closed(&engine, &session, open), "{listed_later}");
        assert_eq!(reached(&engine, &session, open), None, "{listed_later}");
        is_ordinary_again(&engine, session, id, at);
    }
}

/// The app ends with its wallets open, however often: none counts as closed, and the
/// app ends also when nothing can be noted.
#[test]
fn the_end_of_the_app_closes_no_wallet() {
    for refused in [false, true] {
        let (_dir, engine, session, id, _) = without_a_scanned_block();
        let mut session = session;
        if refused {
            refuse_notes(&session, true);
        }
        for start in 0..3 {
            session = reopen(&engine, session);
            assert!(!is_closed(&engine, &session, id), "{refused}, {start}");
            assert_eq!(reached(&engine, &session, id), None, "{refused}, {start}");
        }
    }
}

/// That a wallet was closed can't be stored: it stays open, an unlisted one stays
/// off the list, and a closed one stays closed.
#[test]
fn without_its_mark_no_wallet_is_closed_listed_or_opened() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let other = super::own_spend_disk_tests::second_wallet(&engine, &session);
    let live = session.live().unwrap();
    let refused = |result: Result<(), crate::EngineError>| {
        assert!(
            matches!(result, Err(crate::EngineError::Storage(_))),
            "{result:?}"
        );
    };
    refuse_notes(&session, true);
    refused(engine.block_on(session.unload_wallet(id)));
    assert!(!live.store.is_unloaded(&id.0));
    mined(&engine, &session, id, at + 1, vec![foreign()]);
    refuse_notes(&session, false);

    engine
        .block_on(session.set_load_on_startup(id, false))
        .unwrap();
    closed_without_a_mark(&engine, &session, id);
    refuse_notes(&session, true);
    refused(engine.block_on(session.set_load_on_startup(id, true)));
    assert_eq!(listed(&session), Some([other].into()));
    refused(engine.block_on(session.load_wallet(id)));
    assert!(live.store.is_unloaded(&id.0));
    refuse_notes(&session, false);

    engine
        .block_on(session.set_load_on_startup(id, true))
        .unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(reached(&engine, &session, id), Some(at + 1 - 100));
    assert!(!is_closed(&engine, &session, id));
}

/// A start can't store the look back, neither that it begins nor what it changes.
/// The session goes on without one and stores no scanned block, and the next start
/// looks back.
#[test]
fn a_look_back_a_start_can_not_store_is_owed_to_the_next_one() {
    for key in [crate::off_chain::KEY, "replay"] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        engine.block_on(session.unload_wallet(id)).unwrap();
        refuse_setting(&session, key, true);
        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), None, "{key}");
        assert!(is_closed(&engine, &session, id), "{key}");
        header_chain(&session, &[(at, hash(SAVED))]);
        headers_up_to(&session, SyncState::Synced, at);
        assert_eq!(stored(&engine, &session, id), None, "{key}");
        refuse_setting(&session, key, false);
        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), Some(at - 100), "{key}");
        is_ordinary_again(&engine, session, id, at);
    }
}

/// The block a wallet was scanned to was replaced, and nothing is noted of it. A
/// start puts a closed wallet right at once. It leaves an open one as it is, which
/// goes on sending.
#[test]
fn a_start_compares_only_a_closed_wallet_with_the_saved_headers() {
    use super::own_spend_disk_tests::{Accept, prepare};
    for closed in [true, false] {
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let paid = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        wait_stored(&session, id, &[paid.txid()]);
        header_chain(&session, &[(TIP, hash(1))]);
        headers(&session, SyncState::Synced);
        assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
        if closed {
            engine.block_on(session.unload_wallet(id)).unwrap();
        }
        crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
        assert_eq!(noted(&engine, &session, id), []);

        let session = reopen(&engine, session);
        let last = engine.block_on(session.scanned_block(id)).unwrap();
        let now = balances(&session, id);
        if closed {
            assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
            assert_eq!((now.confirmed, now.withheld), (0, COIN));
            assert_eq!(last, None);
            assert_eq!(noted(&engine, &session, id), []);
        } else {
            assert_eq!(reached(&engine, &session, id), None);
            assert_eq!(now.confirmed, COIN);
            assert_eq!(last, only(block(TIP, 1)));
            let coin = dashcore::OutPoint::new(paid.txid(), 0);
            let source = crate::send::CoinSource::Outpoints(vec![coin]);
            let accept = Arc::new(Accept::default());
            let sent = prepare(&engine, &session, id, source, COIN / 2, false, &accept).1;
            drop(sent.unwrap());
        }
    }
}

/// Closed while its blocks are compared, a wallet counts as closed.
#[test]
fn a_comparison_keeps_that_a_wallet_was_closed_meanwhile() {
    use super::own_spend_disk_tests::eventually;
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &[(FUNDED_AT, hash(SAVED))]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_comparison.lock().unwrap() = Some(Arc::clone(&pause));
    let comparison = {
        let s = Arc::clone(&session);
        session
            .rt
            .spawn(async move { s.note_replaced_blocks().await })
    };
    eventually("the comparison's pause", || pause.reached.load(SeqCst));
    assert_eq!(engine.block_on(session.mark_closed(id)).unwrap(), None);
    pause.release.notify_one();
    engine.block_on(comparison).unwrap();
    assert_eq!(noted(&engine, &session, id).len(), 1);
    assert!(is_closed(&engine, &session, id));
}

/// The closing of a wallet failed, and so did taking its mark back: one look back
/// at the next start, and it is a wallet like any other.
#[test]
fn a_mark_left_on_an_open_wallet_ends_with_the_next_start() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    engine.block_on(session.mark_closed(id)).unwrap();
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
    is_ordinary_again(&engine, session, id, at);
}

/// Nothing to look back for: a closed wallet at its stored block, which is on the
/// chain, is opened by a start without a scan.
#[test]
fn a_closed_wallet_at_its_stored_block_has_no_mark_after_a_start() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    header_chain(&session, &[(at, hash(SAVED))]);
    headers_up_to(&session, SyncState::Synced, at);
    assert_eq!(stored(&engine, &session, id), only(block_at(at)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), None);
    assert!(!is_closed(&engine, &session, id));
    is_ordinary_again(&engine, session, id, at);
}

/// The removal of the last listed wallet puts a closed one on the list, and the next
/// start looks through that.
#[test]
fn a_closed_wallet_a_removal_lists_is_looked_through() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let listed_one = super::own_spend_disk_tests::second_wallet(&engine, &session);
    engine
        .block_on(session.set_load_on_startup(id, false))
        .unwrap();
    closed_without_a_mark(&engine, &session, id);
    let grant = session.vault().authorize(
        dw_vault::GrantPurpose::Wipe,
        Some(&listed_one.0),
        dw_vault::Credential::None,
    );
    engine
        .block_on(session.remove_wallet(listed_one, grant.unwrap().id))
        .unwrap();
    assert_eq!(listed(&session), Some([id].into()));
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
}

/// A start opens every wallet when none it knows is on the list. They were closed
/// where the list names others that are gone, and not where it is empty, as the
/// removal of an only wallet leaves it, or where there is none.
#[test]
fn a_start_that_opens_every_wallet_looks_through_those_that_were_closed() {
    let gone = WalletId([7; 32]);
    for (list, closed) in [
        (Some(vec![gone]), true),
        (Some(vec![]), false),
        (None, false),
    ] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        if let Some(list) = &list {
            let db = Arc::clone(&session.live().unwrap().appdb);
            let names = list.iter().copied().collect();
            crate::multiwallet::write_startup_list(&db, &names).unwrap();
        }
        let session = reopen(&engine, session);
        let from = closed.then_some(at - 100);
        assert_eq!(reached(&engine, &session, id), from, "{list:?}");
        assert!(!is_closed(&engine, &session, id), "{list:?}");
    }
}

/// A note this build can't read stays as it is when the wallet is closed, and has the
/// wallet looked through as before.
#[test]
fn closing_a_wallet_leaves_a_note_that_does_not_read() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let scope = dw_appdb::local_scope(&id.to_string());
    let other = Some("[2,{\"of\":\"another version\"}]");
    (appdb.set_setting(&scope, crate::off_chain::KEY, other)).unwrap();
    engine.block_on(session.unload_wallet(id)).unwrap();
    let kept = appdb.setting(&scope, crate::off_chain::KEY).unwrap();
    assert_eq!(kept.as_deref(), other);
    drop(appdb);
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
}

/// Nothing was to look back for, and then the wallet does not open: it is closed as
/// before, and a later start looks back over what is replaced from there on.
#[test]
fn a_wallet_that_does_not_open_stays_closed() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    header_chain(&session, &[(at, hash(SAVED))]);
    headers_up_to(&session, SyncState::Synced, at);
    assert_eq!(stored(&engine, &session, id), only(block_at(at)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    let fault = (session.data_dir().to_path_buf(), id.0);
    let faults = &crate::keys::FAIL_WIDE_SCAN_IO;
    faults.lock().unwrap().push(fault.clone());
    let failed = engine.block_on(session.load_wallet(id));
    faults.lock().unwrap().retain(|known| *known != fault);
    assert!(failed.is_err());
    assert!(session.live().unwrap().store.is_unloaded(&id.0));
    assert!(is_closed(&engine, &session, id));
    engine.block_on(session.load_wallet(id)).unwrap();
    assert!(!is_closed(&engine, &session, id));
}

/// The look back a closed wallet is owed could not be stored, and the wallet was
/// scanned far on since: the next start looks back from where it was closed, also when
/// it was closed again higher up.
#[test]
fn a_look_back_starts_from_where_the_wallet_was_closed() {
    for again in [false, true] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        engine.block_on(session.unload_wallet(id)).unwrap();
        refuse_notes(&session, true);
        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), None, "{again}");
        refuse_notes(&session, false);
        let far = at + 400;
        mined(&engine, &session, id, far, vec![foreign()]);
        let live = session.live().unwrap();
        super::own_spend_disk_tests::eventually("it is stored", || {
            live.replay.last_commit(id) == Some(far)
        });
        drop(live);
        if again {
            engine.block_on(session.unload_wallet(id)).unwrap();
        }
        let session = reopen(&engine, session);
        assert_eq!(reached(&engine, &session, id), Some(at - 100), "{again}");
        is_ordinary_again(&engine, session, id, far);
    }
}

/// What was noted of a closed wallet names a header that is gone since: a start goes by
/// the header that is there now, and puts the wallet right at once.
#[test]
fn a_start_compares_a_closed_wallet_with_the_header_that_is_there_now() {
    let (_dir, engine, session, id, at) = without_a_scanned_block();
    header_chain(&session, &[(at, hash(1))]);
    headers_up_to(&session, SyncState::Synced, at);
    assert_eq!(stored(&engine, &session, id), only(block(at, 1)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    header_chain(&session, &[(at, hash(2))]);
    engine.block_on(session.note_replaced_blocks());
    let noted_before = noted(&engine, &session, id);
    assert_eq!(noted_before.len(), 1);
    assert_eq!(noted_before[0].chain, hash(2));
    let session = reopen(&engine, session);
    assert_eq!(reached(&engine, &session, id), Some(at - 100));
    assert_eq!(noted(&engine, &session, id), []);
    is_ordinary_again(&engine, session, id, at);
}

/// A mark that can't be used blocks no wallet and spares it no look back: with a height
/// above the chain, or one that is no height, the wallet is looked through over its
/// last blocks, once.
#[test]
fn a_mark_with_an_impossible_height_costs_no_look_back() {
    for height in [
        "805",
        "4294967295",
        "4294967296",
        "-1",
        "1.5",
        "true",
        "\"x\"",
    ] {
        let (_dir, engine, session, id, at) = without_a_scanned_block();
        engine.block_on(session.unload_wallet(id)).unwrap();
        let appdb = Arc::clone(&session.live().unwrap().appdb);
        let scope = dw_appdb::local_scope(&id.to_string());
        let note = appdb.setting(&scope, crate::off_chain::KEY).unwrap();
        let marked = format!("\"closed\":{at}");
        let note = note
            .unwrap()
            .replace(&marked, &format!("\"closed\":{height}"));
        assert!(note.contains(&format!("\"closed\":{height}")), "{note}");
        (appdb.set_setting(&scope, crate::off_chain::KEY, Some(&note))).unwrap();
        drop(appdb);

        let session = reopen(&engine, session);
        let from = reached(&engine, &session, id);
        assert_eq!(from, Some(at - 100), "{height}");
        assert!(!is_closed(&engine, &session, id), "{height}");
        is_ordinary_again(&engine, session, id, at);
    }
}

/// The saved headers are older than the block a closed wallet was scanned to, which is
/// on the chain: a start looks back without need. Its payment and its sending wait
/// until it was online once, and then nothing waits any more.
#[test]
fn a_needless_look_back_ends_once_the_wallet_was_online() {
    use super::own_spend_disk_tests::{Accept, eventually, prepare};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    let coin = dashcore::OutPoint::new(paid.txid(), 0);
    let sends = |session: &Arc<NetworkSession>| {
        let source = crate::send::CoinSource::Outpoints(vec![coin]);
        let accept = Arc::new(Accept::default());
        prepare(&engine, session, id, source, COIN / 2, false, &accept)
            .1
            .map(drop)
    };
    let paid_in = super::block_with(vec![paid.clone()]).block_hash();
    let chain = [(FUNDED_AT, paid_in), (TIP, hash(1))];
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    header_chain(&session, &chain);
    headers(&session, SyncState::Synced);
    assert_eq!(stored(&engine, &session, id), only(block(TIP, 1)));
    engine.block_on(session.unload_wallet(id)).unwrap();
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);

    let mut session = session;
    for start in 0..2 {
        session = reopen(&engine, session);
        let now = balances(&session, id);
        assert_eq!((now.confirmed, now.withheld), (0, COIN), "{start}");
        let refused = sends(&session);
        assert!(refused.is_err(), "{start}");
        assert!(reached(&engine, &session, id).is_some(), "{start}");
    }

    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    let mut height = FUNDED_AT;
    eventually("the scan is back", || {
        height += 1;
        mined(&engine, &session, id, height, vec![foreign()]);
        height > TIP && reached(&engine, &session, id).is_none()
    });
    header_chain(&session, &[chain[0], chain[1], (height, hash(1))]);
    headers_up_to(&session, SyncState::Synced, height);
    assert_eq!(stored(&engine, &session, id), only(block(height, 1)));
    let is_right = |session: &Arc<NetworkSession>, when: &str| {
        let now = balances(session, id);
        assert_eq!((now.confirmed, now.withheld), (COIN, 0), "{when}");
        sends(session).unwrap();
        assert_eq!(noted(&engine, session, id), [], "{when}");
    };
    is_right(&session, "online");
    let session = reopen(&engine, session);
    is_right(&session, "without a network again");
}

/// A closed wallet is opened, by a start or in a running session, while there is no
/// header at all. With its stored block at its own height nothing is compared and
/// nothing waits, without one its last blocks are looked through. Either way its mark
/// is gone, and once it was online the next start takes out a payment whose block was
/// replaced.
#[test]
fn a_closed_wallet_opened_without_any_header_is_right_after_it_was_online() {
    for (by_start, with_block) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("by a start {by_start}, with a stored block {with_block}");
        let (_dir, engine, session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let paid = funding(7, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        wait_stored(&session, id, &[paid.txid()]);
        if with_block {
            header_chain(&session, &[(TIP, hash(1))]);
            headers(&session, SyncState::Synced);
            let last = stored(&engine, &session, id);
            assert_eq!(last, only(block(TIP, 1)), "{case}");
        }
        engine.block_on(session.unload_wallet(id)).unwrap();
        assert!(is_closed(&engine, &session, id), "{case}");
        let session = if by_start {
            reopen(&engine, session)
        } else {
            header_chain(&session, &[]);
            headers(&session, SyncState::Syncing);
            engine.block_on(session.load_wallet(id)).unwrap();
            session
        };
        let none = std::collections::BTreeSet::from([FUNDED_AT, TIP]);
        let saved = crate::chain_gaps::saved_headers(session.data_dir(), &none);
        assert_eq!(saved.unwrap().last, None, "{case}");
        assert!(!is_closed(&engine, &session, id), "{case}");
        assert_eq!(noted(&engine, &session, id), [], "{case}");
        let from = (!with_block).then_some(BIRTH - 1);
        assert_eq!(reached(&engine, &session, id), from, "{case}");
        assert_eq!(balances(&session, id).confirmed, COIN, "{case}");

        for height in from.unwrap_or(TIP) + 1..=TIP + 1 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        super::own_spend_disk_tests::eventually("the scan is back", || {
            reached(&engine, &session, id).is_none()
        });
        let chain = [FUNDED_AT, TIP, TIP + 1].map(|height| (height, hash(SAVED)));
        header_chain(&session, &chain);
        headers_up_to(&session, SyncState::Synced, TIP + 1);
        engine.block_on(session.note_replaced_blocks());
        let heights: std::collections::BTreeSet<u32> = (noted(&engine, &session, id).iter())
            .map(|e| e.height)
            .collect();
        let expected = [FUNDED_AT].into_iter().chain(with_block.then_some(TIP));
        assert_eq!(heights, expected.collect(), "{case}");
        let last = stored(&engine, &session, id);
        assert_eq!(last, only(block_at(TIP + 1)), "{case}");

        crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
        let session = reopen(&engine, session);
        let now = balances(&session, id);
        assert_eq!((now.confirmed, now.withheld), (0, COIN), "{case}");
        assert_eq!(noted(&engine, &session, id), [], "{case}");
        assert!(!is_closed(&engine, &session, id), "{case}");
    }
}
