//! The nonces known to be used, merged from what Platform proved.

use rand::{Rng, SeedableRng};

use super::*;
use crate::platform::withdrawal::takes;

const ME: Identifier = Identifier::new([7; 32]);

/// What Platform's state is after `nonce` ran, where it takes it
/// (`merge_identity_nonce_operations_v0`).
fn after(state: u64, nonce: u64) -> u64 {
    assert!(takes(state, nonce, ME));
    let ahead = nonce.checked_sub(newest(state)).filter(|n| *n > 0);
    match ahead {
        Some(n) => (below(state) << n | ((1 << (n - 1)) - 1)) << NEWEST_BITS | nonce,
        None => state & !(1 << (newest(state) - nonce - 1 + u64::from(NEWEST_BITS))),
    }
}

/// The states of an identity whose nonces are used in a random order, the first one
/// that of none.
fn states(random: &mut impl Rng) -> Vec<u64> {
    let mut all = vec![0];
    for _ in 0..40 {
        let state = *all.last().unwrap();
        let from = newest(state).saturating_sub(25).max(1);
        let open: Vec<_> = (from..=newest(state) + 24)
            .filter(|n| takes(state, *n, ME))
            .collect();
        // Near the newest one, or as far off it as Platform goes.
        let next = match random.gen_range(0..4) {
            0 => open[0],
            1 => *open.last().unwrap(),
            _ => open[random.gen_range(0..open.len())],
        };
        all.push(after(state, next));
    }
    all
}

/// In whatever order Platform's answers come, what is known is the newest of them, no
/// answer after it is from before, and every one before it is. Nothing that one of them
/// showed used is open. Mutants: keep the last one; keep the newest nonce alone; shift
/// by one less; drop the last bit.
#[test]
fn an_answer_is_from_before_exactly_when_it_is() {
    let mut random = rand::rngs::StdRng::seed_from_u64(994);
    for _ in 0..300 {
        let states = states(&mut random);
        let mut known = 0;
        let mut seen = 0;
        for _ in 0..60 {
            let i = random.gen_range(0..states.len());
            known = merged(known, states[i]);
            seen = seen.max(i);
            assert_eq!(known, states[seen]);
            for (j, state) in states.iter().enumerate() {
                assert_eq!(merged(known, *state) != *state, j < seen, "{j} of {seen}");
            }
            for n in 1..=newest(known) + 1 {
                let used = states[..=seen].iter().any(|s| shows_used(*s, n, ME));
                assert_eq!(takes(known, n, ME), !used && n + 24 > newest(known));
            }
        }
    }
}

/// Two answers that each know of a nonce the other doesn't, and a write's own nonce: all
/// of them are used. Mutant: take the newer answer alone.
#[test]
fn what_only_the_older_one_knows_is_kept() {
    let open = |state: u64| -> Vec<u64> {
        let at = newest(state);
        (1..=at + 1).filter(|n| takes(state, *n, ME)).collect()
    };
    assert_eq!(open(only(7)), [1, 2, 3, 4, 5, 6, 8]);
    assert_eq!(open(merged(only(7), only(5))), [1, 2, 3, 4, 6, 8]);
    assert_eq!(open(merged(only(5), only(7))), [1, 2, 3, 4, 6, 8]);
    assert_eq!(merged(0, only(7)), only(7));
    assert_eq!(merged(only(7), 0), only(7));
    assert_eq!(only(1), 1);
}

/// As far apart as the 24 below the newest reach, and one further: the older one's
/// nonce is the last of them, or out of reach.
#[test]
fn a_jump_as_long_as_the_window_keeps_what_is_in_it() {
    let old = 30;
    for (ahead, open) in [(22, 21), (23, 22), (24, 23), (25, 23), (400, 23)] {
        let (known, tip) = (merged(old, only(old + ahead)), old + ahead);
        let taken = (1..tip).filter(|n| takes(known, *n, ME)).count();
        assert_eq!(taken, open, "{ahead} ahead");
        assert!(!takes(known, old, ME));
        assert_ne!(merged(known, old), old, "the old one is from before");
        // The one 24 below is never stored, so an answer that shows it open is as good.
        assert!(!takes(known, tip - 24, ME));
    }
}

fn place(network: Network, wallet: &str, identity: &str) -> Place {
    Place {
        network,
        scope: dw_appdb::local_scope(wallet),
        key: format!("{PREFIX}{identity}"),
    }
}

/// What can't be a state of Platform's counts as unreadable.
#[test]
fn an_impossible_state_is_unreadable() {
    let own = place(Network::Mainnet, "a", "b");
    let bit = |n: u32| 1u64 << (NEWEST_BITS + n);
    for state in [1, 3 | bit(1), 25 | bit(23), only(25), u64::MAX] {
        assert!(own.read(&own.value(state, 1)).is_some(), "{state}");
    }
    for state in [0, bit(0), 1 | bit(0), 3 | bit(2), 24 | bit(23)] {
        assert!(own.read(&own.value(state, 1)).is_none(), "{state}");
    }
    let later = own.value(5, 1).replace("\"v\":1", "\"v\":2");
    for other in [&later, "", "{}", r#"{"v":1,"state":5,"at":1}"#] {
        assert!(own.read(other).is_none(), "{other}");
    }
}

/// A value of which anything changed, or that is at another place, is unreadable: each
/// digit of it, its time, and the value of another wallet, identity or network. Mutant:
/// leave out any of them.
#[test]
fn a_damaged_or_misplaced_value_is_unreadable() {
    let own = place(Network::Mainnet, "a", "b");
    let value = own.value(only(1_234), 1_700_000_000);
    let digits = value.char_indices().filter(|(_, c)| c.is_ascii_hexdigit());
    for (at, was) in digits {
        for new in "0123456789abcdef".chars().filter(|c| *c != was) {
            let mut damaged = value.clone();
            damaged.replace_range(at..=at, &new.to_string());
            assert!(own.read(&damaged).is_none(), "{damaged}");
        }
    }
    for other in [
        place(Network::Testnet, "a", "b"),
        place(Network::Mainnet, "c", "b"),
        place(Network::Mainnet, "a", "c"),
    ] {
        assert!(other.read(&value).is_none());
    }
    assert!(own.read(&value).is_some());
}
