//! Issue 283: a Core -> Shielded -> Core round trip reads the same after a
//! restore or a restart as on the device that made it. The amounts are the
//! testnet round trip's: 0.2 locked, 0.1983586 added, all of it moved back
//! for 0.1960938 (0.1960919 on Core).

use dashcore::Txid;
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind as Kind, ShieldedActivityStatus as Status,
    ShieldedDirection as Direction, ShieldedNote, compute_activity_id,
};

use super::shielded_restored::{
    CoreLeg, CoreLegs, Fees, Restored, TimeBound, paid_from_core, paying_locks, restore,
};

const LOCK: u64 = 20_000_000_000;
const POOL_FEE: u64 = 164_140_000;
const TRANSFER_FEE: u64 = 211_000_000;
const ADDED: u64 = LOCK - POOL_FEE;
const WITHDRAW_FEE: u64 = 226_480_000;
const CARVE: u64 = 190_000;
const WITHDRAWN: u64 = ADDED - WITHDRAW_FEE;
const UNLOCKED: u64 = WITHDRAWN - CARVE;
const LOCKED_AT: u64 = 1_796_361_900;
const UNLOCKED_AT: u64 = 1_796_362_020;

/// The testnet round trip's fees, a withdrawal's the same for any number
/// of spends.
struct Testnet;

impl Fees for Testnet {
    fn shield(&self) -> u64 {
        POOL_FEE
    }

    fn withdrawal(&self, out: u64, _spends: usize) -> Option<(u64, u64)> {
        Some((WITHDRAW_FEE, out.checked_sub(WITHDRAW_FEE + CARVE)?))
    }

    fn transfer(&self, spends: usize) -> Option<u64> {
        Some(TRANSFER_FEE + u64::try_from(spends.saturating_sub(2)).ok()? * 50_000_000)
    }
}

fn txid(n: u8) -> Txid {
    Txid::from_byte_array([n; 32])
}

fn nullifier(n: u8) -> [u8; 32] {
    [n + 100; 32]
}

/// Note `n` of `value`, its `rho` the nullifier of the note it is change of.
fn note(n: u8, value: u64, spent: bool, change_of: Option<u8>) -> ShieldedNote {
    let mut note_data = vec![0; 115];
    note_data[51..83].copy_from_slice(&change_of.map_or([n + 200; 32], nullifier));
    ShieldedNote {
        position: u64::from(n),
        cmx: [n; 32],
        nullifier: nullifier(n),
        block_height: 9,
        is_spent: spent,
        value,
        note_data,
    }
}

/// A row the scan derived over `notes`, spending `spent`.
fn scanned(
    kind: Kind,
    direction: Direction,
    amount: u64,
    notes: &[u8],
    spent: &[u8],
) -> ShieldedActivityEntry {
    let note_cmxs: Vec<[u8; 32]> = notes.iter().map(|n| [*n; 32]).collect();
    ShieldedActivityEntry {
        id: compute_activity_id(&note_cmxs),
        kind,
        direction,
        amount,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: None,
        status: Status::Confirmed,
        created_at_ms: 0,
        min_note_position: notes.iter().map(|n| u64::from(*n)).min(),
        note_cmxs,
        spent_nullifiers: spent.iter().map(|n| nullifier(*n)).collect(),
    }
}

fn shield_leg(n: u8, credits: u64, at: u64) -> CoreLeg {
    CoreLeg {
        txid: txid(n),
        credits,
        at,
        script: Vec::new(),
    }
}

fn unlock_leg(n: u8, credits: u64, at: u64) -> CoreLeg {
    CoreLeg {
        txid: txid(n),
        credits,
        at,
        script: vec![0x76, 0xa9, n],
    }
}

fn round_trip_legs() -> CoreLegs {
    CoreLegs {
        shields: vec![shield_leg(1, LOCK, LOCKED_AT)],
        unlocks: vec![unlock_leg(2, UNLOCKED, UNLOCKED_AT)],
    }
}

type Shown = (Kind, Direction, u64, u64, Option<Txid>);

/// Each row as (kind, direction, amount, created at, Core txid).
fn shown(r: &Restored) -> Vec<Shown> {
    (r.rows.iter())
        .map(|e| {
            let txid = r.legs.get(&e.id).copied();
            (e.kind.clone(), e.direction, e.amount, e.created_at_ms, txid)
        })
        .collect()
}

fn the_original() -> Vec<Shown> {
    vec![
        (
            Kind::Withdrawal,
            Direction::Out,
            WITHDRAWN,
            UNLOCKED_AT * 1000,
            Some(txid(2)),
        ),
        (
            Kind::ShieldFromAssetLock,
            Direction::In,
            ADDED,
            LOCKED_AT * 1000,
            Some(txid(1)),
        ),
    ]
}

#[test]
fn a_rescanned_round_trip_reads_as_its_shield_and_its_withdrawal() {
    // The restart on testnet: one batch found the shield's note and the
    // withdrawal's zero-value change, so the scan made one undated spend of
    // nothing ("Paid from Shielded 0.00").
    let notes = [note(10, ADDED, true, None), note(11, 0, false, Some(10))];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        0,
        &[10, 11],
        &[10],
    )];
    let r = restore(rows, &notes, &round_trip_legs(), &Testnet);
    assert_eq!(shown(&r), the_original());
    let (withdrawal, shield) = (&r.rows[0], &r.rows[1]);
    assert_eq!(withdrawal.counterparty, Some(vec![0x76, 0xa9, 2]));
    assert_eq!(withdrawal.fee, Some(WITHDRAW_FEE));
    assert_eq!(withdrawal.status, Status::Confirmed);
    // The ids the device that made them records: the change, the note.
    assert_eq!(withdrawal.id, compute_activity_id(&[[11; 32]]));
    assert_eq!(shield.id, compute_activity_id(&[[10; 32]]));
}

#[test]
fn a_restored_round_trip_has_no_undated_spend_left() {
    // The issue's restore: the shield's note alone, as an undated
    // self-transfer ("Paid from Shielded 0.1983586"), and a withdrawal
    // whose change the scan did not link.
    let notes = [note(10, ADDED, true, None), note(11, 0, false, None)];
    let rows = vec![
        scanned(
            Kind::ShieldedSpend,
            Direction::SelfTransfer,
            ADDED,
            &[10],
            &[],
        ),
        scanned(Kind::Received, Direction::In, 0, &[11], &[]),
    ];
    let r = restore(rows, &notes, &round_trip_legs(), &Testnet);
    assert_eq!(shown(&r), the_original());
    assert!(r.rows.iter().all(|e| e.created_at_ms != 0));
}

#[test]
fn the_scans_rows_stay_as_they_are_when_no_leg_matches() {
    let notes = [note(10, ADDED, true, None), note(11, 0, false, Some(10))];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        0,
        &[10, 11],
        &[10],
    )];
    for legs in [
        CoreLegs::default(),
        // A credit off either way is another transaction.
        CoreLegs {
            shields: vec![shield_leg(1, LOCK + 1, LOCKED_AT)],
            unlocks: vec![unlock_leg(2, UNLOCKED - 1, UNLOCKED_AT)],
        },
    ] {
        let r = restore(rows.clone(), &notes, &legs, &Testnet);
        assert_eq!(r.rows, rows);
        assert!(r.legs.is_empty());
    }
}

#[test]
fn an_unlock_from_platform_is_not_taken_for_a_shielded_spend() {
    // Moved 0.1 to the wallet's Platform address, then to Core: the
    // unlock is a few thousandths below the spend, but not by the
    // withdrawal's fees.
    let out = 10_000_000_000 + 200_000_000;
    let notes = [
        note(10, ADDED, true, None),
        note(11, ADDED - out, false, Some(10)),
    ];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        out,
        &[10, 11],
        &[10],
    )];
    let legs = CoreLegs {
        shields: Vec::new(),
        unlocks: vec![unlock_leg(2, 10_000_000_000 - 2_000_000, UNLOCKED_AT)],
    };
    let r = restore(rows.clone(), &notes, &legs, &Testnet);
    assert_eq!(r.rows, rows);
}

#[test]
fn rows_the_device_recorded_keep_their_notes_and_legs() {
    let recorded =
        |kind, direction, amount, notes: &[u8], spent: &[u8], at| ShieldedActivityEntry {
            created_at_ms: at,
            ..scanned(kind, direction, amount, notes, spent)
        };
    let mut withdrawal = recorded(Kind::Withdrawal, Direction::Out, WITHDRAWN, &[11], &[10], 3);
    withdrawal.counterparty = Some(vec![0x76, 0xa9, 2]);
    let rows = vec![
        withdrawal,
        recorded(
            Kind::ShieldFromAssetLock,
            Direction::In,
            ADDED,
            &[10],
            &[],
            2,
        ),
        // Another wallet's payment of the same value, found after the
        // first scan.
        scanned(Kind::Received, Direction::In, ADDED, &[12], &[]),
    ];
    let notes = [
        note(10, ADDED, true, None),
        note(11, 0, false, Some(10)),
        note(12, ADDED, false, None),
    ];
    let r = restore(rows.clone(), &notes, &round_trip_legs(), &Testnet);
    assert_eq!(r.rows, rows);
    assert!(r.legs.is_empty());
}

#[test]
fn a_payment_from_someone_else_is_not_taken_for_the_shield() {
    // Another wallet paid in 0.1999 beside the shield's 0.1983586: nearer
    // the lock, but only the pool fee says which note the lock paid in.
    let other = LOCK - 10_000_000;
    let notes = [note(10, ADDED, false, None), note(12, other, false, None)];
    let rows = vec![scanned(
        Kind::Received,
        Direction::In,
        ADDED + other,
        &[10, 12],
        &[],
    )];
    let legs = CoreLegs {
        shields: vec![shield_leg(1, LOCK, LOCKED_AT)],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert_eq!(
        shown(&r),
        [
            (
                Kind::ShieldFromAssetLock,
                Direction::In,
                ADDED,
                LOCKED_AT * 1000,
                Some(txid(1))
            ),
            (Kind::Received, Direction::In, other, 0, None),
        ]
    );
    assert_eq!(r.rows[1].note_cmxs, [[12; 32]]);
}

#[test]
fn a_note_found_with_a_withdrawals_change_reads_as_the_library_reads_it() {
    // One batch found a withdrawal's change and a note no spend links:
    // another wallet's payment or another spend's change, the library
    // cannot tell, so it is a self-transfer, never money arriving.
    let paid = 3_000_000_000;
    let notes = [
        note(10, ADDED, true, None),
        note(11, 0, false, Some(10)),
        note(12, paid, false, None),
    ];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        ADDED - paid,
        &[10, 11, 12],
        &[10],
    )];
    let r = restore(rows, &notes, &round_trip_legs(), &Testnet);
    let mut want = the_original();
    want.push((Kind::ShieldedSpend, Direction::SelfTransfer, paid, 0, None));
    assert_eq!(shown(&r), want);
    assert!(r.rows[2].spent_nullifiers.is_empty());
}

#[test]
fn moving_two_shields_back_at_once_is_one_withdrawal() {
    let half = ADDED / 2;
    let notes = [
        note(10, ADDED, true, None),
        note(20, half, true, None),
        note(21, 0, false, Some(20)),
    ];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        ADDED,
        &[10, 20, 21],
        &[20],
    )];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT),
            shield_leg(3, half + POOL_FEE, LOCKED_AT + 60),
        ],
        unlocks: vec![unlock_leg(2, UNLOCKED + half, UNLOCKED_AT)],
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert_eq!(
        shown(&r),
        [
            (
                Kind::Withdrawal,
                Direction::Out,
                WITHDRAWN + half,
                UNLOCKED_AT * 1000,
                Some(txid(2))
            ),
            (
                Kind::ShieldFromAssetLock,
                Direction::In,
                half,
                (LOCKED_AT + 60) * 1000,
                Some(txid(3))
            ),
            (
                Kind::ShieldFromAssetLock,
                Direction::In,
                ADDED,
                LOCKED_AT * 1000,
                Some(txid(1))
            ),
        ]
    );
    assert_eq!(r.rows[0].spent_nullifiers, [nullifier(10), nullifier(20)]);
}

#[test]
fn a_spend_no_unlock_paid_keeps_its_row() {
    // Moved part of the shield to someone's shielded address: the shield
    // is dated by its lock; the spend's own row stays, less the shield.
    let change = 5_000_000_000;
    let notes = [
        note(10, ADDED, true, None),
        note(11, change, false, Some(10)),
    ];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        0,
        &[10, 11],
        &[10],
    )];
    let legs = CoreLegs {
        shields: vec![shield_leg(1, LOCK, LOCKED_AT)],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert_eq!(
        shown(&r),
        [
            (
                Kind::ShieldFromAssetLock,
                Direction::In,
                ADDED,
                LOCKED_AT * 1000,
                Some(txid(1))
            ),
            (Kind::ShieldedSpend, Direction::Out, ADDED - change, 0, None),
        ]
    );
    assert_eq!(r.legs.len(), 1);
}

#[test]
fn rows_no_leg_explains_stay_as_they_are_beside_a_match() {
    // A self-transfer the scan found with a zero-value note, beside the
    // round trip.
    let notes = [
        note(10, ADDED, true, None),
        note(11, 0, false, Some(10)),
        note(30, 7_000, false, None),
        note(31, 0, false, None),
    ];
    let other = scanned(
        Kind::ShieldedSpend,
        Direction::SelfTransfer,
        7_000,
        &[30, 31],
        &[],
    );
    let rows = vec![
        scanned(Kind::ShieldedSpend, Direction::Out, 0, &[10, 11], &[10]),
        other.clone(),
    ];
    let r = restore(rows, &notes, &round_trip_legs(), &Testnet);
    assert_eq!(r.rows.len(), 3);
    assert!(r.rows.contains(&other));
    assert!(!r.legs.contains_key(&other.id));
}

/// The issue's restore of the shield alone: its note as an undated
/// self-transfer.
fn a_restored_shield(n: u8) -> ShieldedActivityEntry {
    scanned(
        Kind::ShieldedSpend,
        Direction::SelfTransfer,
        ADDED,
        &[n],
        &[],
    )
}

#[test]
fn a_top_up_of_the_shields_amount_leaves_the_shield_as_it_was() {
    // An identity top-up locked 0.2 an hour before the shield's 0.2: either
    // lock could have paid the note in, so neither reads as the shield.
    let notes = [note(10, ADDED, false, None)];
    let rows = vec![a_restored_shield(10)];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT - 3600),
            shield_leg(5, LOCK, LOCKED_AT),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows.clone(), &notes, &legs, &Testnet);
    assert_eq!(r.rows, rows);
    assert!(r.legs.is_empty());
}

#[test]
fn two_shields_of_one_amount_take_their_locks_in_order() {
    let notes = [note(10, ADDED, false, None), note(12, ADDED, false, None)];
    let rows = vec![a_restored_shield(10), a_restored_shield(12)];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT + 60),
            shield_leg(5, LOCK, LOCKED_AT),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let shield = |at: u64, n: u8| {
        (
            Kind::ShieldFromAssetLock,
            Direction::In,
            ADDED,
            at * 1000,
            Some(txid(n)),
        )
    };
    assert_eq!(shown(&r), [shield(LOCKED_AT + 60, 1), shield(LOCKED_AT, 5)]);
    assert_eq!(r.rows[0].note_cmxs, [[12; 32]]);
    assert_eq!(r.rows[1].note_cmxs, [[10; 32]]);
}

#[test]
fn a_shield_the_device_recorded_keeps_the_earlier_lock_of_its_amount() {
    let mut recorded = a_restored_shield(10);
    recorded.kind = Kind::ShieldFromAssetLock;
    recorded.direction = Direction::In;
    recorded.created_at_ms = LOCKED_AT * 1000;
    // The library records no position; its note has one.
    recorded.min_note_position = None;
    let notes = [note(10, ADDED, false, None), note(12, ADDED, false, None)];
    let rows = vec![recorded.clone(), a_restored_shield(12)];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT + 60),
            shield_leg(5, LOCK, LOCKED_AT),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert_eq!(r.rows.len(), 2);
    assert!(r.rows.contains(&recorded));
    assert_eq!(r.legs.len(), 1);
    let made = r.rows.iter().find(|e| e.id != recorded.id).unwrap();
    assert_eq!(made.created_at_ms, (LOCKED_AT + 60) * 1000);
    assert_eq!(r.legs[&made.id], txid(1));
}

#[test]
fn two_unlocks_of_the_withdrawals_amount_leave_its_spend_as_it_was() {
    // A Platform withdrawal paid the same credits to the wallet: either
    // unlock could be the round trip's, so neither reads as its withdrawal.
    let notes = [note(10, ADDED, true, None), note(11, 0, false, Some(10))];
    let rows = vec![scanned(
        Kind::ShieldedSpend,
        Direction::Out,
        0,
        &[10, 11],
        &[10],
    )];
    let legs = CoreLegs {
        unlocks: vec![
            unlock_leg(2, UNLOCKED, UNLOCKED_AT),
            unlock_leg(4, UNLOCKED, UNLOCKED_AT - 600),
        ],
        ..round_trip_legs()
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert!(r.rows.iter().all(|e| e.kind != Kind::Withdrawal));
    assert_eq!(r.legs.values().collect::<Vec<_>>(), [&txid(1)]);
}

#[test]
fn two_spends_either_of_which_paid_the_unlock_leave_both_as_they_were() {
    let notes = [note(10, ADDED, true, None), note(12, ADDED, true, None)];
    let rows = vec![a_restored_shield(10), a_restored_shield(12)];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT),
            shield_leg(3, LOCK, LOCKED_AT + 60),
        ],
        unlocks: vec![unlock_leg(2, UNLOCKED, UNLOCKED_AT)],
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert!(r.rows.iter().all(|e| e.kind == Kind::ShieldFromAssetLock));
    let mut matched: Vec<Txid> = r.legs.values().copied().collect();
    matched.sort();
    assert_eq!(matched, [txid(1), txid(3)]);
}

/// A withdrawal of note 30's `value` the device recorded, to the round
/// trip's address.
fn a_recorded_withdrawal(value: u64) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        fee: Some(WITHDRAW_FEE),
        counterparty: Some(vec![0x76, 0xa9, 2]),
        created_at_ms: (UNLOCKED_AT + 600) * 1000,
        ..scanned(
            Kind::Withdrawal,
            Direction::Out,
            value - WITHDRAW_FEE,
            &[],
            &[30],
        )
    }
}

/// The round trip's legs, and a second unlock to its address of `credits`.
fn legs_beside_an_unlock_of(credits: u64) -> CoreLegs {
    let mut legs = round_trip_legs();
    legs.unlocks.push(CoreLeg {
        txid: txid(6),
        ..unlock_leg(2, credits, UNLOCKED_AT + 600)
    });
    legs
}

fn round_trip_beside(
    recorded: &ShieldedActivityEntry,
    value: u64,
) -> (Vec<ShieldedActivityEntry>, [ShieldedNote; 3]) {
    let notes = [
        note(10, ADDED, true, None),
        note(11, 0, false, Some(10)),
        note(30, value, true, None),
    ];
    let rows = vec![
        recorded.clone(),
        scanned(Kind::ShieldedSpend, Direction::Out, 0, &[10, 11], &[10]),
    ];
    (rows, notes)
}

#[test]
fn a_withdrawal_the_device_recorded_keeps_its_own_unlock() {
    // Moved 0.1 back this session to the round trip's address: its unlock
    // sorts after the round trip's, which stays the round trip's.
    let value = 10_000_000_000;
    let recorded = a_recorded_withdrawal(value);
    let (rows, notes) = round_trip_beside(&recorded, value);
    let legs = legs_beside_an_unlock_of(value - WITHDRAW_FEE - CARVE);
    let r = restore(rows, &notes, &legs, &Testnet);
    assert!(r.rows.contains(&recorded));
    let [first, round_trip @ ..] = &shown(&r)[..] else {
        panic!("no rows");
    };
    assert_eq!(
        first,
        &(
            Kind::Withdrawal,
            Direction::Out,
            value - WITHDRAW_FEE,
            (UNLOCKED_AT + 600) * 1000,
            None
        )
    );
    assert_eq!(round_trip, the_original());
}

#[test]
fn a_withdrawal_the_device_recorded_of_the_same_amount_keeps_both_unlocks() {
    // The same 0.1983586 moved back this session to the same address:
    // either unlock could be the round trip's, so neither is.
    let recorded = a_recorded_withdrawal(ADDED);
    let (rows, notes) = round_trip_beside(&recorded, ADDED);
    let mut legs = legs_beside_an_unlock_of(UNLOCKED);
    legs.shields.push(shield_leg(3, LOCK, LOCKED_AT + 300));
    let r = restore(rows, &notes, &legs, &Testnet);
    assert!(r.rows.contains(&recorded));
    assert_eq!(
        (r.rows.iter())
            .filter(|e| e.kind == Kind::Withdrawal)
            .count(),
        1
    );
    let mut matched: Vec<Txid> = r.legs.values().copied().collect();
    matched.sort();
    assert_eq!(matched, [txid(1), txid(3)]);
}

#[test]
fn a_withdrawal_the_device_recorded_with_no_fee_keeps_every_unlock_to_its_address() {
    let value = 10_000_000_000;
    let mut recorded = a_recorded_withdrawal(value);
    recorded.fee = None;
    let (rows, notes) = round_trip_beside(&recorded, value);
    let legs = legs_beside_an_unlock_of(value - WITHDRAW_FEE - CARVE);
    let r = restore(rows, &notes, &legs, &Testnet);
    assert!(r.rows.contains(&recorded));
    assert_eq!(r.legs.values().collect::<Vec<_>>(), [&txid(1)]);
}

#[test]
fn a_spend_two_unlocks_could_have_taken_leaves_both_as_they_were() {
    // Note 10 alone would pay one unlock, notes 10 and 20 the other: which
    // withdrawal spent note 10 is a guess.
    let more = 3_000_000_000;
    let notes = [note(10, ADDED, true, None), note(20, more, true, None)];
    let rows = vec![
        scanned(Kind::ShieldedSpend, Direction::Out, ADDED, &[], &[10]),
        scanned(Kind::ShieldedSpend, Direction::Out, more, &[], &[20]),
    ];
    let legs = CoreLegs {
        shields: Vec::new(),
        unlocks: vec![
            unlock_leg(2, UNLOCKED, UNLOCKED_AT),
            unlock_leg(4, UNLOCKED + more, UNLOCKED_AT + 600),
        ],
    };
    let r = restore(rows.clone(), &notes, &legs, &Testnet);
    assert_eq!(r.rows, rows);
    assert!(r.legs.is_empty());
}

fn scanned_sent(
    ext_cmx: u8,
    amount: u64,
    change: &[u8],
    spent: &[u8],
    fee: Option<u64>,
) -> ShieldedActivityEntry {
    let mut note_cmxs: Vec<[u8; 32]> = change.iter().map(|n| [*n; 32]).collect();
    note_cmxs.push([ext_cmx; 32]);
    ShieldedActivityEntry {
        id: compute_activity_id(&note_cmxs),
        kind: Kind::Sent,
        direction: Direction::Out,
        amount,
        fee,
        counterparty: Some(vec![0xaa; 43]),
        memo: None,
        block_height: None,
        status: Status::Confirmed,
        created_at_ms: 0,
        min_note_position: change.iter().map(|n| u64::from(*n)).min(),
        note_cmxs,
        spent_nullifiers: spent.iter().map(|n| nullifier(*n)).collect(),
    }
}

#[test]
fn a_max_sent_matches_its_spent_notes_by_value_and_bounds_after_the_newest() {
    // Reproduces: Nov 1 shield -> Nov 1 partial unshield (leaving change) ->
    // Nov 24 shield -> undated change-less Max send draining both remaining notes.
    let nov1_lock: u64 = 1_000_000_000;
    let nov1_added = nov1_lock - POOL_FEE;
    let unshield_out: u64 = 500_000_000 + WITHDRAW_FEE;
    let unshield_unlocked = unshield_out - WITHDRAW_FEE - CARVE;
    let nov1_change = nov1_added - unshield_out;
    let nov24_lock: u64 = 1_498_594_000;
    let nov24_added = nov24_lock - POOL_FEE;
    let sent_amount = nov1_change + nov24_added - TRANSFER_FEE;

    let nov1_at = 1_793_530_860;
    let nov1_unshield_at = 1_793_530_920;
    let nov24_at = 1_795_536_000;

    let notes = [
        note(10, nov1_added, true, None),
        note(11, nov1_change, true, Some(10)),
        note(20, nov24_added, true, None),
    ];
    let sent = scanned_sent(99, sent_amount, &[], &[], None);
    let sent_id = sent.id;
    let rows = vec![
        scanned(Kind::ShieldedSpend, Direction::Out, 0, &[10, 11, 20], &[10]),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, nov1_lock, nov1_at),
            shield_leg(2, nov24_lock, nov24_at),
        ],
        unlocks: vec![unlock_leg(3, unshield_unlocked, nov1_unshield_at)],
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found_sent = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found_sent.fee, Some(TRANSFER_FEE));
    assert!(found_sent.spent_nullifiers.contains(&nullifier(11)));
    assert!(found_sent.spent_nullifiers.contains(&nullifier(20)));
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(nov24_at),
            not_after: None,
        })
    );
}

#[test]
fn a_partial_rho_sent_completes_its_inputs_and_fee_by_value() {
    // 2 inputs spent with 1 change output: rho linked only input 20, leaving
    // fee None until input 10 is matched by value.
    let a = 400_000_000;
    let b = 600_000_000;
    let change = 150_000_000;
    let amount = a + b - change - TRANSFER_FEE;
    let notes = [
        note(10, a, true, None),
        note(20, b, true, None),
        note(25, change, false, Some(20)),
    ];
    let sent = scanned_sent(99, amount, &[25], &[20], None);
    let sent_id = sent.id;
    let rows = vec![
        scanned(Kind::Received, Direction::In, a + b, &[10, 20], &[]),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, a + POOL_FEE, LOCKED_AT),
            shield_leg(2, b + POOL_FEE, LOCKED_AT + 3_600),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, Some(TRANSFER_FEE));
    assert_eq!(found.spent_nullifiers, [nullifier(20), nullifier(10)]);
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(LOCKED_AT + 3_600),
            not_after: None,
        })
    );
}

#[test]
fn an_undated_row_between_two_dated_anchors_is_bracketed_both_ways() {
    let change = 200_000_000;
    let sent_amount = ADDED - change - TRANSFER_FEE;
    let later_received = 500_000_000;
    let later_at = LOCKED_AT + 86_400 * 10;

    let notes = [
        note(10, ADDED, true, None),
        note(20, change, false, Some(10)),
        note(50, later_received, false, None),
    ];
    let sent = scanned_sent(99, sent_amount, &[20], &[10], Some(TRANSFER_FEE));
    let sent_id = sent.id;
    let recorded_later = ShieldedActivityEntry {
        id: compute_activity_id(&[[50; 32]]),
        kind: Kind::Received,
        direction: Direction::In,
        amount: later_received,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: Some(25),
        status: Status::Confirmed,
        created_at_ms: later_at * 1000,
        min_note_position: Some(50),
        note_cmxs: vec![[50; 32]],
        spent_nullifiers: Vec::new(),
    };
    let rows = vec![
        scanned(Kind::Received, Direction::In, ADDED, &[10], &[]),
        recorded_later,
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![shield_leg(1, LOCK, LOCKED_AT)],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(LOCKED_AT),
            not_after: Some(later_at),
        })
    );
}

#[test]
fn a_restored_core_shield_is_not_used_as_an_upper_position_anchor() {
    // A Core asset lock funded at T1 can be applied later via `resume_shield`
    // at a higher tree position than a payment received at T2 > T1: the Core
    // lock time must not become `not_after` for the earlier-position payment.
    let payment_value = 300_000_000;
    let notes = [
        note(10, payment_value, false, None),
        note(50, ADDED, false, None),
    ];
    let payment = scanned(Kind::Received, Direction::In, payment_value, &[10], &[]);
    let payment_id = payment.id;
    let resumed_shield = scanned(Kind::Received, Direction::In, ADDED, &[50], &[]);
    let legs = CoreLegs {
        shields: vec![shield_leg(1, LOCK, LOCKED_AT)],
        unlocks: Vec::new(),
    };
    let r = restore(vec![payment, resumed_shield], &notes, &legs, &Testnet);
    assert_eq!(r.bounds.get(&payment_id), None);
}

#[test]
fn a_partial_rho_sent_with_understated_scanned_fee_still_completes_its_inputs() {
    // Scanner computed fee = 900M - 700M - 89M = 111M from only the rho-linked
    // 900M input; the real spend also consumed 100M for the 211M consensus fee.
    let a = 900_000_000;
    let b = 100_000_000;
    let sent_amount = 700_000_000;
    let change = 89_000_000;
    let understated_fee = a - sent_amount - change;
    assert_ne!(understated_fee, TRANSFER_FEE);

    let notes = [
        note(10, a, true, None),
        note(20, b, true, None),
        note(25, change, false, Some(10)),
    ];
    let sent = scanned_sent(99, sent_amount, &[25], &[10], Some(understated_fee));
    let sent_id = sent.id;
    let rows = vec![
        scanned(Kind::Received, Direction::In, a + b, &[10, 20], &[]),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, a + POOL_FEE, LOCKED_AT),
            shield_leg(2, b + POOL_FEE, LOCKED_AT + 7_200),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, Some(TRANSFER_FEE));
    assert_eq!(found.spent_nullifiers, [nullifier(10), nullifier(20)]);
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(LOCKED_AT + 7_200),
            not_after: None,
        })
    );
}

#[test]
fn a_truncated_search_over_too_many_free_notes_does_not_pick_a_false_singleton() {
    // 21 unexplained spent notes (> MAX_SPENDS_SEARCHED): the true pair
    // (300M + 400M) and a later singleton (700M) both cover 489M + 211M.
    // Because pair search would be truncated, leave the inputs unknown.
    let sent_amount = 489_000_000;
    let mut notes = vec![
        note(1, 300_000_000, true, None),
        note(2, 400_000_000, true, None),
        note(3, 700_000_000, true, None),
    ];
    for i in 4u8..=21 {
        notes.push(note(i, 10_000_000 + u64::from(i), true, None));
    }
    let sent = scanned_sent(99, sent_amount, &[], &[], None);
    let sent_id = sent.id;
    let all_cmxs: Vec<u8> = (1u8..=21).collect();
    let rows = vec![
        scanned(
            Kind::Received,
            Direction::In,
            notes.iter().map(|n| n.value).sum(),
            &all_cmxs,
            &[],
        ),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![shield_leg(3, 700_000_000 + POOL_FEE, LOCKED_AT + 86_400)],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, None);
    assert!(found.spent_nullifiers.is_empty());
    assert_eq!(r.bounds.get(&sent_id), None);
}

#[test]
fn an_undated_receipt_spent_by_a_dated_withdrawal_gets_an_upper_bound() {
    let notes = [note(5, ADDED, true, None)];
    let receipt = scanned(Kind::Received, Direction::In, ADDED, &[5], &[]);
    let receipt_id = receipt.id;
    let legs = CoreLegs {
        shields: Vec::new(),
        unlocks: vec![unlock_leg(2, UNLOCKED, UNLOCKED_AT)],
    };
    let r = restore(vec![receipt], &notes, &legs, &Testnet);
    assert_eq!(
        r.bounds.get(&receipt_id),
        Some(&TimeBound {
            not_before: None,
            not_after: Some(UNLOCKED_AT),
        })
    );
}

#[test]
fn ambiguous_spent_notes_of_the_same_value_are_not_guessed_for_sent() {
    // Two spent notes of equal value: either one could have funded the send,
    // so neither is attached and no false lower bound is invented.
    let amount = ADDED - TRANSFER_FEE;
    let notes = [note(10, ADDED, true, None), note(20, ADDED, true, None)];
    let sent = scanned_sent(99, amount, &[], &[], None);
    let sent_id = sent.id;
    let rows = vec![
        scanned(Kind::Received, Direction::In, ADDED * 2, &[10, 20], &[]),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, LOCK, LOCKED_AT),
            shield_leg(2, LOCK, LOCKED_AT + 86_400),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, None);
    assert!(found.spent_nullifiers.is_empty());
    assert_eq!(r.bounds.get(&sent_id), None);
}

#[test]
fn sent_matching_and_bounds_run_even_when_shield_was_already_recorded() {
    // When the shield row was kept (already dated, so `made` is empty), a
    // scan-derived Max send still matches its spent note and gets `not_before`.
    let amount = ADDED - TRANSFER_FEE;
    let notes = [note(10, ADDED, true, None)];
    let recorded_shield = ShieldedActivityEntry {
        id: compute_activity_id(&[[10; 32]]),
        kind: Kind::ShieldFromAssetLock,
        direction: Direction::In,
        amount: ADDED,
        fee: None,
        counterparty: None,
        memo: None,
        block_height: Some(12),
        status: Status::Confirmed,
        created_at_ms: LOCKED_AT * 1000,
        min_note_position: Some(10),
        note_cmxs: vec![[10; 32]],
        spent_nullifiers: Vec::new(),
    };
    let sent = scanned_sent(99, amount, &[], &[], None);
    let sent_id = sent.id;
    let r = restore(
        vec![recorded_shield, sent],
        &notes,
        &CoreLegs::default(),
        &Testnet,
    );
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, Some(TRANSFER_FEE));
    assert_eq!(found.spent_nullifiers, [nullifier(10)]);
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(LOCKED_AT),
            not_after: None,
        })
    );
}

#[test]
fn a_four_note_max_send_matches_the_full_unexplained_pool() {
    // Exceeds MAX_SPENDS (3): the single full-pool candidate still matches.
    let v = [100_000_000, 200_000_000, 300_000_000, 400_000_000];
    let fee = Testnet.transfer(4).unwrap();
    let amount = v.iter().sum::<u64>() - fee;
    let notes = [
        note(1, v[0], true, None),
        note(2, v[1], true, None),
        note(3, v[2], true, None),
        note(4, v[3], true, None),
    ];
    let sent = scanned_sent(99, amount, &[], &[], None);
    let sent_id = sent.id;
    let rows = vec![
        scanned(
            Kind::Received,
            Direction::In,
            v.iter().sum(),
            &[1, 2, 3, 4],
            &[],
        ),
        sent,
    ];
    let legs = CoreLegs {
        shields: vec![
            shield_leg(1, v[0] + POOL_FEE, LOCKED_AT),
            shield_leg(2, v[1] + POOL_FEE, LOCKED_AT + 100),
            shield_leg(3, v[2] + POOL_FEE, LOCKED_AT + 200),
            shield_leg(4, v[3] + POOL_FEE, LOCKED_AT + 300),
        ],
        unlocks: Vec::new(),
    };
    let r = restore(rows, &notes, &legs, &Testnet);
    let found = r.rows.iter().find(|e| e.id == sent_id).unwrap();
    assert_eq!(found.fee, Some(fee));
    assert_eq!(found.spent_nullifiers.len(), 4);
    assert_eq!(
        r.bounds.get(&sent_id),
        Some(&TimeBound {
            not_before: Some(LOCKED_AT + 300),
            not_after: None,
        })
    );
}

/// Issue 2551: a payment the Dash wallet made to someone else's shielded
/// address, as a scan or a kept row shows it: a send of `ADDED` in note
/// `n` that spent none of the wallet's notes.
fn payment(n: u8) -> ShieldedActivityEntry {
    ShieldedActivityEntry {
        counterparty: Some(vec![9; 43]),
        ..scanned(Kind::Sent, Direction::Out, ADDED, &[n], &[])
    }
}

fn tied(rows: &[ShieldedActivityEntry], locks: &[CoreLeg]) -> Vec<([u8; 32], Txid)> {
    let mut paid: Vec<_> = paid_from_core(rows, locks, &Default::default(), &[], POOL_FEE)
        .into_iter()
        .collect();
    paid.sort();
    paid
}

#[test]
fn a_payment_from_core_is_tied_to_the_one_lock_that_paid_it() {
    let paid = payment(20);
    let locks = [
        shield_leg(1, LOCK, LOCKED_AT),
        shield_leg(2, LOCK + 1_000, LOCKED_AT),
    ];
    assert_eq!(
        tied(std::slice::from_ref(&paid), &locks),
        [(paid.id, txid(1))]
    );
    // A row the device recorded reads the same as the scan's.
    let recorded = ShieldedActivityEntry {
        created_at_ms: LOCKED_AT * 1000,
        ..paid.clone()
    };
    assert_eq!(tied(&[recorded], &locks), [(paid.id, txid(1))]);
    // No lock of its amount, or one only pending: nothing.
    assert!(tied(std::slice::from_ref(&paid), &locks[1..]).is_empty());
    let pending = ShieldedActivityEntry {
        status: Status::Pending,
        ..paid
    };
    assert!(tied(&[pending], &locks).is_empty());
}

#[test]
fn a_lock_a_shield_already_took_pays_no_payment() {
    let paid = payment(20);
    let matched = [([5; 32], txid(1))].into_iter().collect();
    let found = paid_from_core(
        &[paid],
        &[shield_leg(1, LOCK, LOCKED_AT)],
        &matched,
        &[],
        POOL_FEE,
    );
    assert!(found.is_empty());
}

/// Recovery ties a row to exactly one payment: with two locks that may
/// have paid it, two rows one lock may have paid, or a row of the wallet's
/// own notes of that amount (an own shield of it), nothing is tied and
/// every row stays as it is.
#[test]
fn an_ambiguous_payment_from_core_is_left_as_it_is() {
    let paid = payment(20);
    let lock = shield_leg(1, LOCK, LOCKED_AT);
    let two_locks = [lock.clone(), shield_leg(2, LOCK, LOCKED_AT + 60)];
    assert!(tied(std::slice::from_ref(&paid), &two_locks).is_empty());
    let two_payments = [paid.clone(), payment(21)];
    assert!(tied(&two_payments, std::slice::from_ref(&lock)).is_empty());
    let own_shield = scanned(Kind::Received, Direction::In, ADDED, &[22], &[]);
    assert!(tied(&[paid.clone(), own_shield], std::slice::from_ref(&lock)).is_empty());
    let recorded_shield = ShieldedActivityEntry {
        created_at_ms: LOCKED_AT * 1000,
        ..scanned(Kind::ShieldFromAssetLock, Direction::In, ADDED, &[23], &[])
    };
    assert!(tied(&[paid, recorded_shield], &[lock]).is_empty());
}

/// A send from the pool to the same address, of the same amount, is never
/// taken for the payment: one that spent the wallet's notes is never a
/// payment from Core, and one that shows no spend makes the match
/// ambiguous.
#[test]
fn a_shielded_send_to_the_same_address_and_amount_is_never_tied() {
    let paid = payment(20);
    let lock = shield_leg(1, LOCK, LOCKED_AT);
    let send = ShieldedActivityEntry {
        counterparty: Some(vec![9; 43]),
        ..scanned(Kind::Sent, Direction::Out, ADDED, &[30], &[31])
    };
    assert!(tied(std::slice::from_ref(&send), std::slice::from_ref(&lock)).is_empty());
    assert_eq!(
        tied(&[send.clone(), paid.clone()], std::slice::from_ref(&lock)),
        [(paid.id, txid(1))]
    );
    let with_change = ShieldedActivityEntry {
        counterparty: Some(vec![9; 43]),
        ..scanned(Kind::Sent, Direction::Out, ADDED, &[32, 33], &[])
    };
    assert!(
        tied(
            std::slice::from_ref(&with_change),
            std::slice::from_ref(&lock)
        )
        .is_empty()
    );
    let unlinked = payment(34);
    assert!(tied(&[unlinked, paid], &[lock]).is_empty());
}

/// The locks a payment from Core may be tied to: the wallet's settled
/// asset locks whose credit output pays its shielded funding account, less
/// those the journal or its marks name an own shield. A lock only in the
/// mempool, or one paying another funding account (an identity's, the
/// Platform addresses'), pays no payment.
#[test]
fn only_a_settled_lock_to_the_shielded_funding_account_may_pay_someone_else() {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
    use dashcore::{Address, BlockHash, Network, PubkeyHash, ScriptBuf, Transaction, TxOut};
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};

    use crate::history::{LockFamily, TxEntry};

    let address = |n: u8| {
        Address::new(
            Network::Regtest,
            dashcore::address::Payload::PubkeyHash(PubkeyHash::from_byte_array([n; 20])),
        )
        .script_pubkey()
    };
    let mined = TransactionContext::InBlock(BlockInfo::new(6, BlockHash::all_zeros(), 1_000));
    let lock =
        |n: u8, credits: Vec<ScriptBuf>, context: TransactionContext, instant_locked: bool| {
            let tx = Transaction {
                version: 3,
                lock_time: u32::from(n),
                input: Vec::new(),
                output: Vec::new(),
                special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
                    AssetLockPayload {
                        version: 1,
                        credit_outputs: (credits.into_iter())
                            .map(|script_pubkey| TxOut {
                                value: 20_000_000,
                                script_pubkey,
                            })
                            .collect(),
                    },
                )),
            };
            let entry = TxEntry {
                tx,
                context,
                instant_locked,
                first_seen: Some(900),
                own_inputs: BTreeMap::new(),
                abandoned: false,
            };
            (entry.tx.txid(), entry)
        };
    let funding = BTreeMap::from([
        (address(1), LockFamily::Shield),
        (address(2), LockFamily::Registration),
        (address(3), LockFamily::PlatformTopUp),
    ]);
    let txs: HashMap<Txid, TxEntry> = [
        lock(1, vec![address(1)], mined.clone(), false),
        lock(2, vec![address(1)], TransactionContext::Mempool, true),
        lock(3, vec![address(1)], TransactionContext::Mempool, false),
        lock(4, vec![address(2)], mined.clone(), false),
        lock(5, vec![address(3)], mined.clone(), false),
        lock(6, vec![address(9)], mined.clone(), false),
        lock(7, vec![address(1)], mined.clone(), false),
        // One output to the shielded account beside one to an identity's:
        // the lock's leg is that output's credits alone.
        lock(8, vec![address(2), address(1)], mined, false),
    ]
    .into_iter()
    .collect();
    let txid_of = |n: u32| *txs.iter().find(|(_, e)| e.tx.lock_time == n).unwrap().0;
    let own = HashSet::from([txid_of(7)]);
    let found: HashSet<Txid> = paying_locks(&txs, &funding, &own)
        .into_iter()
        .map(|l| {
            assert_eq!(l.credits, LOCK);
            l.txid
        })
        .collect();
    assert_eq!(found, HashSet::from([txid_of(1), txid_of(2), txid_of(8)]));
}

/// A scanned send that names none of the wallet's notes spent may still
/// have spent some: the scan links a send's spends only when it can. While
/// the spent notes no row names are worth its amount, it may be a send from
/// the pool, and is never tied; once they are not, it is.
#[test]
fn a_scanned_send_whose_spends_may_be_unknown_is_never_tied() {
    let paid = payment(20);
    let lock = [shield_leg(1, LOCK, LOCKED_AT)];
    let unnamed = note(40, ADDED + TRANSFER_FEE, true, None);
    let tie = |rows: &[ShieldedActivityEntry], notes: &[ShieldedNote]| {
        paid_from_core(rows, &lock, &Default::default(), notes, POOL_FEE)
    };
    assert!(tie(std::slice::from_ref(&paid), std::slice::from_ref(&unnamed)).is_empty());
    // A row names that spend: nothing is left that could have paid it.
    let withdrawal = scanned(Kind::ShieldedSpend, Direction::Out, ADDED, &[], &[40]);
    assert_eq!(
        tie(&[paid.clone(), withdrawal], std::slice::from_ref(&unnamed)).len(),
        1
    );
    // Too little is left unnamed to have paid it.
    let small = note(41, ADDED / 2, true, None);
    assert_eq!(tie(std::slice::from_ref(&paid), &[small]).len(), 1);
    // A row the device recorded names every note it spent.
    let recorded = ShieldedActivityEntry {
        created_at_ms: LOCKED_AT * 1000,
        ..paid
    };
    assert_eq!(tie(&[recorded], &[unnamed]).len(), 1);
}
