//! Which unmined asset unlocks are the wallet's own
//! (`shielded_kept::own_unlocks`): dash-spv checks no unlock's quorum
//! signature, so a peer may relay a copy of a real unlock under its index
//! or a forgery under another, paying the same script and amount. Neither
//! may make a payment spend money that is not there.

use std::collections::HashSet;

use dashcore::{OutPoint, PubkeyHash, ScriptBuf, Txid};

use super::shielded_kept::{Awaited, Standing, UNLOCK_FEE, Unlock, own_unlocks};

const DUFFS: u64 = 100_000_000;
const AT: u64 = 1_800_000_000;

fn script(n: u8) -> ScriptBuf {
    ScriptBuf::new_p2pkh(&PubkeyHash::from_byte_array([n; 20]))
}

fn unlock(txid: u8, index: u64, to: u8, time: u64) -> Unlock {
    Unlock {
        outpoint: OutPoint::new(Txid::from_byte_array([txid; 32]), 0),
        index,
        script: script(to),
        value: DUFFS - UNLOCK_FEE,
        fee: UNLOCK_FEE,
        time: Some(time),
    }
}

/// The wallet's own Shielded withdrawal of [`DUFFS`] to script `to`.
fn withdrawal(to: u8) -> Awaited {
    Awaited {
        script: script(to),
        duffs: DUFFS,
        withdrawn: true,
        at: Some(AT),
    }
}

fn txids(unlocks: &[&Unlock]) -> HashSet<Txid> {
    unlocks.iter().map(|u| u.outpoint.txid).collect()
}

#[test]
fn the_real_unlock_alone_is_the_wallets_own() {
    let real = unlock(1, 42, 7, AT + 60);
    let own = own_unlocks(&[withdrawal(7)], vec![(real.clone(), Standing::Minable)]);
    assert_eq!(own, txids(&[&real]));
}

/// Review F2 SF2 (PoC `poc_forged_copy_with_the_real_index_pairs_as_own`):
/// a copy under the real unlock's index, whatever order they arrive in.
/// Two unmined copies of one payout: neither is spent before a lock or a
/// block tells them apart.
#[test]
fn a_copy_under_the_real_index_makes_neither_own() {
    let real = unlock(1, 42, 7, AT + 60);
    let forged = unlock(2, 42, 7, AT + 120);
    for order in [
        vec![
            (real.clone(), Standing::Minable),
            (forged.clone(), Standing::Minable),
        ],
        vec![
            (forged.clone(), Standing::Minable),
            (real.clone(), Standing::Minable),
        ],
    ] {
        assert!(own_unlocks(&[withdrawal(7)], order).is_empty());
    }
}

/// Review F2 SF2 (PoC `poc_forgery_first_takes_the_claim`): a forgery
/// under another index that arrives first and pays the same script and
/// amount. Two payouts may pay the one move: neither is own.
#[test]
fn a_forgery_under_another_index_makes_neither_own() {
    let forged = unlock(2, 999, 7, AT + 30);
    let real = unlock(1, 42, 7, AT + 60);
    let own = own_unlocks(
        &[withdrawal(7)],
        vec![(real, Standing::Minable), (forged, Standing::Minable)],
    );
    assert!(own.is_empty(), "{own:?}");
}

/// Review F2 SF2 (PoC `poc_forged_copy_stays_own_after_the_real_one_is_mined`):
/// once the real unlock is mined, the move is paid; a copy under its index
/// or a forgery under another never becomes the wallet's own.
#[test]
fn once_the_real_unlock_settles_no_copy_or_forgery_is_own() {
    let real = unlock(1, 42, 7, AT + 60);
    let copy = unlock(2, 42, 7, AT + 120);
    let forged = unlock(3, 999, 7, AT + 30);
    for other in [copy, forged] {
        let own = own_unlocks(
            &[withdrawal(7)],
            vec![
                (real.clone(), Standing::Settled),
                (other, Standing::Minable),
            ],
        );
        assert!(own.is_empty(), "{own:?}");
    }
}

/// A copy no block can mine any more (a version 1 unlock past its window,
/// or one abandoned) contests nothing.
#[test]
fn a_dead_copy_contests_nothing() {
    let real = unlock(1, 42, 7, AT + 60);
    let stale = unlock(2, 42, 7, AT + 10);
    let other = unlock(3, 999, 7, AT + 20);
    let own = own_unlocks(
        &[withdrawal(7)],
        vec![
            (real.clone(), Standing::Minable),
            (stale, Standing::Dead),
            (other, Standing::Dead),
        ],
    );
    assert_eq!(own, txids(&[&real]));
}

/// Two moves to two addresses: each unlock pays its own and is own; one
/// contested move does not take the other's.
#[test]
fn moves_to_other_addresses_are_judged_apart() {
    let a = unlock(1, 42, 7, AT + 60);
    let b = unlock(2, 43, 8, AT + 60);
    let b_forged = unlock(3, 44, 8, AT + 70);
    let own = own_unlocks(
        &[withdrawal(7), withdrawal(8)],
        vec![
            (a.clone(), Standing::Minable),
            (b.clone(), Standing::Minable),
        ],
    );
    assert_eq!(own, txids(&[&a, &b]));
    let own = own_unlocks(
        &[withdrawal(7), withdrawal(8)],
        vec![
            (a.clone(), Standing::Minable),
            (b, Standing::Minable),
            (b_forged, Standing::Minable),
        ],
    );
    assert_eq!(own, txids(&[&a]));
}

/// No move recorded: nothing is own.
#[test]
fn an_unlock_no_move_names_is_not_own() {
    let u = unlock(1, 42, 7, AT + 60);
    assert!(own_unlocks(&[], vec![(u, Standing::Minable)]).is_empty());
}

/// A move whose payout is known by its address alone, not by the time, is held
/// to the same: two payouts that may still settle name none, whenever they were
/// seen, and with the real one settled no other is the wallet's own.
#[test]
fn a_forgery_is_not_the_payout_of_an_undated_move() {
    let undated = [Awaited {
        at: None,
        ..withdrawal(7)
    }];
    let real = unlock(1, 42, 7, AT + 60);
    let own = own_unlocks(&undated, vec![(real.clone(), Standing::Minable)]);
    assert_eq!(own, txids(&[&real]));
    for seen in [AT - 86_400, AT + 30, AT + 86_400] {
        let forged = unlock(2, 43, 7, seen);
        for standing in [Standing::Minable, Standing::Settled] {
            let unlocks = vec![
                (real.clone(), standing),
                (forged.clone(), Standing::Minable),
            ];
            assert!(
                own_unlocks(&undated, unlocks).is_empty(),
                "{seen} {standing:?}"
            );
        }
    }
}
