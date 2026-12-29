//! Issue 2551: a payment the Dash wallet made to someone else's shielded
//! address shows in Shielded's history as paid from Core, naming the lock
//! that paid it, whether or not this install kept its link: after a link
//! that failed when it was paid, after a stop before its mark, and on a
//! restored wallet or another install, where only the chain says so. Its
//! amounts are the testnet shield's, to the credit, at Platform's fees now.

use std::sync::{Arc, Mutex};

use dashcore::Txid;
use platform_wallet::wallet::shielded::compute_activity_id;

use super::*;

const LOCK: u64 = 20_000_000_000;
const PAID: u64 = 19_835_860_000;
const LOCKED_AT: u64 = 1_796_361_900;

fn lock(n: u8, credits: u64) -> CoreLeg {
    CoreLeg {
        txid: Txid::from_byte_array([n; 32]),
        credits,
        at: LOCKED_AT,
        script: Vec::new(),
    }
}

fn txid(n: u8) -> Option<String> {
    Some(Txid::from_byte_array([n; 32]).to_string())
}

/// A send of `PAID` in the one note `cmx` to someone else's address that
/// spent none of the wallet's notes, recorded at `created_at_ms` (0: the
/// scan's).
fn sent(cmx: u8, created_at_ms: u64) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        id: compute_activity_id(&[[cmx; 32]]),
        counterparty: Some(vec![9; 43]),
        note_cmxs: vec![[cmx; 32]],
        created_at_ms,
        ..entry(Kind::Sent, PAID, Status::Confirmed)
    }
}

/// Each row Shielded's history shows: (id, Core txid, paid from Core).
fn shown(lib: FakeShielded) -> Vec<(String, Option<String>, bool)> {
    let fx = Fixture::new(0);
    let lib = Arc::new(lib);
    let rows = run(&fx, &lib, |_, lib| async move {
        pool::history(&*lib, 0, 500).await.unwrap()
    });
    let mut rows: Vec<_> = (rows.into_iter())
        .map(|a| (a.id, a.core_txid, a.paid_from_core))
        .collect();
    rows.sort();
    rows
}

/// `rows` in [`shown`]'s order.
fn sorted(mut rows: Vec<(String, Option<String>, bool)>) -> Vec<(String, Option<String>, bool)> {
    rows.sort();
    rows
}

fn id(cmx: u8) -> String {
    hex::encode(compute_activity_id(&[[cmx; 32]]))
}

/// The link could not be made when the payment was made: the library's
/// row reads as a shield, and the row the engine kept was relabelled Sent
/// by a later pass, with no mark. With no lock that may have paid it, it
/// reads as before.
#[test]
fn a_payment_whose_link_failed_when_it_was_made_reads_as_paid_from_core() {
    let live = ShieldedActivityEntry {
        kind: Kind::ShieldFromAssetLock,
        direction: Direction::In,
        counterparty: None,
        ..sent(0xa0, LOCKED_AT * 1000)
    };
    let lib = |paying: Vec<CoreLeg>| FakeShielded {
        activity: vec![live.clone()],
        kept: vec![sent(0xa0, LOCKED_AT * 1000)],
        paying,
        ..FakeShielded::default()
    };
    assert_eq!(shown(lib(vec![lock(1, LOCK)])), [(id(0xa0), txid(1), true)]);
    assert_eq!(shown(lib(Vec::new())), [(id(0xa0), None, false)]);
}

/// The app stopped after the payment was made and before its mark: after
/// the restart the scan rebuilds its row as Sent, which nothing kept.
#[test]
fn a_payment_the_app_stopped_before_marking_reads_as_paid_from_core() {
    let lib = FakeShielded {
        activity: vec![sent(0xa0, 0)],
        all_notes: Mutex::new(Some(Vec::new())),
        legs: CoreLegs {
            shields: vec![lock(1, LOCK)],
            unlocks: Vec::new(),
        },
        paying: vec![lock(1, LOCK)],
        ..FakeShielded::default()
    };
    assert_eq!(shown(lib), [(id(0xa0), txid(1), true)]);
}

/// A wallet restored from its phrase, or opened in a second install, has
/// no dispatch journal and no marks: its scan finds the payment and an own
/// shield, each paid by one of the wallet's shield locks. The shield takes
/// its lock and the payment the other.
#[test]
fn a_payment_on_a_restored_wallet_reads_as_paid_from_core() {
    let shield = ShieldedNote {
        position: 3,
        cmx: [0xb0; 32],
        nullifier: [0xb1; 32],
        block_height: 1,
        is_spent: false,
        value: PAID - 1_000_000,
        note_data: Vec::new(),
    };
    let received = ShieldedActivityEntry {
        id: compute_activity_id(&[shield.cmx]),
        direction: Direction::In,
        note_cmxs: vec![shield.cmx],
        min_note_position: Some(3),
        ..entry(Kind::Received, shield.value, Status::Confirmed)
    };
    let locks = vec![lock(1, LOCK), lock(2, LOCK - 1_000_000)];
    let lib = FakeShielded {
        activity: vec![sent(0xa0, 0), received],
        all_notes: Mutex::new(Some(vec![shield])),
        legs: CoreLegs {
            shields: locks.clone(),
            unlocks: Vec::new(),
        },
        paying: locks,
        ..FakeShielded::default()
    };
    let rows = shown(lib);
    assert!(rows.contains(&(id(0xa0), txid(1), true)), "{rows:?}");
    assert!(
        rows.iter().any(|r| r.1 == txid(2) && !r.2),
        "the shield keeps its own lock: {rows:?}"
    );
}

/// Two payments of one amount and one lock that may have paid either:
/// neither is tied to it, and both rows read as before.
#[test]
fn an_ambiguous_payment_from_core_stays_as_it_is() {
    let lib = FakeShielded {
        activity: vec![sent(0xa0, 0), sent(0xa1, 0)],
        all_notes: Mutex::new(Some(Vec::new())),
        paying: vec![lock(1, LOCK)],
        ..FakeShielded::default()
    };
    assert_eq!(
        shown(lib),
        sorted(vec![(id(0xa0), None, false), (id(0xa1), None, false)])
    );
}

/// A send from the pool to the same address, of the same amount, spent
/// the wallet's notes: it is shown as Shielded's own beside the payment.
#[test]
fn a_shielded_send_to_the_same_address_and_amount_stays_shielded() {
    let send = ShieldedActivityEntry {
        spent_nullifiers: vec![[0xc1; 32]],
        ..sent(0xc0, LOCKED_AT * 1000 + 60_000)
    };
    let lib = FakeShielded {
        activity: vec![send, sent(0xa0, LOCKED_AT * 1000)],
        paying: vec![lock(1, LOCK)],
        ..FakeShielded::default()
    };
    assert_eq!(
        shown(lib),
        sorted(vec![(id(0xa0), txid(1), true), (id(0xc0), None, false)])
    );
}

/// While the notes cannot be read, nothing says which of the wallet's notes
/// a scanned send spent: no row is tied.
#[test]
fn no_payment_is_tied_while_the_notes_cannot_be_read() {
    let lib = FakeShielded {
        activity: vec![sent(0xa0, 0)],
        notes_unreadable: AtomicBool::new(true),
        paying: vec![lock(1, LOCK)],
        ..FakeShielded::default()
    };
    assert_eq!(shown(lib), [(id(0xa0), None, false)]);
}

/// A scanned send of no change whose spends the scan could not link names
/// none of the wallet's notes spent, yet a spent note no row names could
/// have paid it: it may be a send from the pool, and stays Shielded's.
#[test]
fn a_send_whose_spends_the_scan_left_unknown_is_never_tied() {
    let spent = ShieldedNote {
        position: 4,
        cmx: [0xd0; 32],
        nullifier: [0xd1; 32],
        block_height: 1,
        is_spent: true,
        value: PAID + 123_456_789,
        note_data: Vec::new(),
    };
    let lib = FakeShielded {
        activity: vec![sent(0xa0, 0)],
        all_notes: Mutex::new(Some(vec![spent])),
        paying: vec![lock(1, LOCK)],
        ..FakeShielded::default()
    };
    assert_eq!(shown(lib), [(id(0xa0), None, false)]);
}
