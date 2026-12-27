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

fn headers(session: &NetworkSession, state: SyncState) {
    let mut headers = BlockHeadersProgress::default();
    headers.set_state(state);
    headers.update_tip_height(TIP);
    headers.update_target_height(TIP);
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
    let data = session.data_dir().to_path_buf();
    dw_appdb::fault::arm(&data, "off_chain.back", dw_appdb::fault::Stage::After);
    let session = reopen(&engine, session);
    as_it_was(&session, "a start");

    engine.block_on(session.unload_wallet(id)).unwrap();
    let replay = Arc::clone(&session.live().unwrap().replay);
    replay.fail_writes.store(true, SeqCst);
    engine.block_on(session.load_wallet(id)).unwrap();
    replay.fail_writes.store(false, SeqCst);
    drop(replay);
    as_it_was(&session, "opened later");

    let session = reopen(&engine, session);
    assert_eq!(noted(&engine, &session, id), []);
    assert_eq!(reached(&engine, &session, id), Some(BIRTH - 1));
    assert_eq!(balances(&session, id).confirmed, 0);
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
    (appdb.set_setting(&id.to_string(), crate::off_chain::KEY, write)).unwrap();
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
    assert!(!sends(&session).0, "until its scan is back");
    mined(&engine, &session, id, FUNDED_AT, vec![foreign()]);
    scan_on(&session);
    eventually("it sends again", || sends(&session) == (true, true));
    eventually("the scan is back", || {
        reached(&engine, &session, id).is_none()
    });
}
