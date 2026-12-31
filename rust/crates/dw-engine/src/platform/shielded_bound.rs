//! How many notes one shielded spend can carry (#550).
//!
//! Every node and DAPI refuse a transition over the protocol's
//! `max_state_transition_size` (20,480 bytes at protocol 14 and 15), and the
//! SDK refuses one locally before sending. An Orchard proof grows by 2,272
//! bytes per action, so a spend of 7 notes no longer fits at protocol 14
//! (measured on testnet, dashpay/platform#5573), well below the 16-action
//! consensus cap. The bound comes from DPP's own wire form of each spend at
//! the protocol version, every variable field at its largest, as the
//! library bounds its token pool spends (`TokenPoolSpendKind::max_token_notes`).

use dash_sdk::grovedb_commitment_tree::Proof;
use dpp::address_funds::PlatformAddress;
use dpp::identity::core_script::CoreScript;
use dpp::serialization::PlatformSerializable;
use dpp::shielded::builder::pricing::{PoolSpend, SpendAmount};
use dpp::shielded::{
    SerializedAction, compute_minimum_shielded_fee, compute_shielded_unshield_fee,
    compute_shielded_withdrawal_fee,
};
use dpp::state_transition::shielded_transfer_transition::ShieldedTransferTransition;
use dpp::state_transition::shielded_transfer_transition::methods::ShieldedTransferTransitionMethodsV0;
use dpp::state_transition::shielded_withdrawal_transition::ShieldedWithdrawalTransition;
use dpp::state_transition::shielded_withdrawal_transition::methods::ShieldedWithdrawalTransitionMethodsV0;
use dpp::state_transition::split_form::StateTransitionForm;
use dpp::state_transition::state_transitions::shielded::common_validation::ENCRYPTED_NOTE_SIZE;
use dpp::state_transition::unshield_transition::UnshieldTransition;
use dpp::state_transition::unshield_transition::methods::UnshieldTransitionMethodsV0;
use dpp::state_transition::validate_state_transition_size;
use dpp::version::PlatformVersion;
use dpp::withdrawal::Pooling;
use platform_wallet::PlatformWalletError;
use platform_wallet::wallet::shielded::ShieldedNote;
use platform_wallet::wallet::shielded::note_selection::{ShieldedFeeKind, select_notes_with_fee};

use super::credit_costs;
use super::errors::{PlatformError, ShieldedError};
use super::shielded_pool::MIN_ACTIONS;

/// The most notes a spend of `kind` (a shielded transfer, an unshield to a
/// Platform address or a withdrawal to Core) spends in one transition at
/// `version`: it has `max(notes, 2)` actions, at most
/// `max_shielded_transition_actions`, and must fit `max_state_transition_size`.
pub(crate) fn max_notes(
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
) -> Result<usize, ShieldedError> {
    let cap = usize::from(version.system_limits.max_shielded_transition_actions);
    let mut fitting = 0;
    for notes in 1..=cap {
        if validate_state_transition_size(wire_size(kind, notes, version)?, version).is_err() {
            break;
        }
        fitting = notes;
    }
    Ok(fitting)
}

/// The most a spend of `kind` moves in one transition from `notes`: the
/// largest `max` of them or fewer, less Platform's fee for their actions.
pub(crate) fn most_in_one_move(
    notes: &[ShieldedNote],
    max: usize,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    let mut values: Vec<u64> = (notes.iter())
        .filter(|n| !n.is_spent)
        .map(|n| n.value)
        .collect();
    values.sort_unstable_by(|a, b| b.cmp(a));
    let (mut sum, mut most) = (0u64, 0u64);
    for (taken, value) in values.into_iter().take(max).enumerate() {
        sum = sum.saturating_add(value);
        most = most.max(sum.saturating_sub(fee(kind, taken + 1, sum, version)?));
    }
    Ok(most)
}

/// Platform's fee for a spend of `kind` of `notes` notes that takes `gross`
/// credits out of the pool, its fee in it: from protocol version 16 the fee
/// follows the transition's size, and so the amount.
pub(super) fn fee(
    kind: ShieldedFeeKind,
    notes: usize,
    gross: u64,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    priced(kind, notes, SpendAmount::Gross(gross), version)
}

fn priced(
    kind: ShieldedFeeKind,
    notes: usize,
    amount: SpendAmount,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    let actions = notes.max(MIN_ACTIONS);
    let script = CoreScript::new_p2pkh([0; 20]);
    let (flat, spend, amount) = match kind {
        // Its transition carries the fee alone.
        ShieldedFeeKind::Base => (
            compute_minimum_shielded_fee(actions, version),
            PoolSpend::Transfer,
            SpendAmount::Net(0),
        ),
        ShieldedFeeKind::Unshield => (
            compute_shielded_unshield_fee(actions, version),
            PoolSpend::Unshield(PlatformAddress::P2pkh([0; 20])),
            amount,
        ),
        ShieldedFeeKind::Withdrawal => (
            compute_shielded_withdrawal_fee(actions, version),
            PoolSpend::Withdrawal {
                script: &script,
                rate: super::withdrawal::CORE_FEE_PER_BYTE,
                pooling: Pooling::Never,
            },
            amount,
        ),
        _ => return Err(not_a_spend(kind)),
    };
    let flat = flat.map_err(internal)?;
    let quote = spend.quote(actions, flat, amount, StateTransitionForm::Legacy, version);
    Ok(quote.map_err(internal)?.fee)
}

/// The notes the library spends for `credits` by a spend of `kind`, their total
/// and the fee.
///
/// Its own preview prices an unshield to the largest kind of Platform address,
/// from protocol version 16 on. The wallet pays its P2PKH ones: at the
/// preview's fee a Max would leave the difference behind.
#[expect(clippy::result_large_err, reason = "the library's own error")]
pub(super) fn select<'a>(
    notes: &'a [ShieldedNote],
    credits: u64,
    kind: ShieldedFeeKind,
    version: &PlatformVersion,
) -> Result<(Vec<&'a ShieldedNote>, u64, u64), PlatformWalletError> {
    let preview = select_notes_with_fee(notes, credits, MIN_ACTIONS, kind, version);
    if version.dpp.methods.archive_fee.is_none() || kind != ShieldedFeeKind::Unshield {
        return preview;
    }
    let mut largest: Vec<&'a ShieldedNote> = notes.iter().filter(|n| !n.is_spent).collect();
    // The library's order: which of two notes of one value it spends matters.
    largest.sort_by(|a, b| b.value.cmp(&a.value).then(a.nullifier.cmp(&b.nullifier)));
    let max = usize::from(version.system_limits.max_shielded_transition_actions);
    let mut total = 0u64;
    for taken in 1..=largest.len().min(max) {
        total = total.saturating_add(largest[taken - 1].value);
        let price = |amount| priced(kind, taken, amount, version).ok();
        let whole =
            price(SpendAmount::Gross(total)).filter(|fee| total == credits.saturating_add(*fee));
        let Some(fee) = whole.or_else(|| price(SpendAmount::Net(credits))) else {
            break;
        };
        if total >= credits.saturating_add(fee) {
            largest.truncate(taken);
            return Ok((largest, total, fee));
        }
    }
    preview
}

/// What Platform charges to keep the transition that makes an identity with
/// `keys` keys from `notes` notes, at most.
pub(super) fn identity_create_archived(
    notes: usize,
    keys: usize,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    let bundle = wire_size(ShieldedFeeKind::Unshield, notes, version)?;
    Ok(credit_costs::archived(bundle, version)
        .saturating_add(credit_costs::transition_archived(keys, version)))
}

/// The serialized size of a spend of `kind` of `notes` notes at `version`:
/// its actions, its proof at the length Orchard gives one over them, and
/// every amount, address and script at its largest.
fn wire_size(
    kind: ShieldedFeeKind,
    notes: usize,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    let actions = notes.max(MIN_ACTIONS);
    let action = SerializedAction {
        nullifier: [0xFF; 32],
        rk: [0xFF; 32],
        cmx: [0xFF; 32],
        encrypted_note: vec![0xFF; ENCRYPTED_NOTE_SIZE],
        cv_net: [0xFF; 32],
        spend_auth_sig: [0xFF; 64],
    };
    let actions_of = || vec![action.clone(); actions];
    let proof = vec![0xFF; Proof::expected_proof_size(actions)];
    let transition = match kind {
        ShieldedFeeKind::Base => ShieldedTransferTransition::try_from_bundle(
            actions_of(),
            u64::MAX,
            [0xFF; 32],
            proof,
            [0xFF; 64],
            version,
        ),
        ShieldedFeeKind::Unshield => UnshieldTransition::try_from_bundle(
            PlatformAddress::P2sh([0xFF; 20]),
            actions_of(),
            u64::MAX,
            [0xFF; 32],
            proof,
            [0xFF; 64],
            version,
        ),
        ShieldedFeeKind::Withdrawal => ShieldedWithdrawalTransition::try_from_bundle(
            actions_of(),
            u64::MAX,
            [0xFF; 32],
            proof,
            [0xFF; 64],
            u32::MAX,
            Pooling::Standard,
            CoreScript::new_p2pkh([0xFF; 20]),
            version,
        ),
        _ => return Err(not_a_spend(kind)),
    }
    .map_err(internal)?;
    let bytes = transition.serialize_to_bytes().map_err(internal)?;
    Ok(bytes.len() as u64)
}

fn not_a_spend(kind: ShieldedFeeKind) -> ShieldedError {
    internal(format!(
        "{kind:?} is not a shielded transfer, unshield or withdrawal"
    ))
}

fn internal(e: impl std::fmt::Display) -> ShieldedError {
    PlatformError::Internal {
        detail: e.to_string(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [ShieldedFeeKind; 3] = [
        ShieldedFeeKind::Base,
        ShieldedFeeKind::Unshield,
        ShieldedFeeKind::Withdrawal,
    ];
    const DASH: u64 = 100_000_000_000;

    fn version(n: u32) -> &'static PlatformVersion {
        PlatformVersion::get(n).unwrap()
    }

    fn notes(values: &[u64]) -> Vec<ShieldedNote> {
        let note = |(n, value): (usize, &u64)| ShieldedNote {
            position: n as u64,
            cmx: [n as u8; 32],
            nullifier: [n as u8; 32],
            block_height: 1,
            is_spent: false,
            value: *value,
            note_data: Vec::new(),
        };
        values.iter().enumerate().map(note).collect()
    }

    /// Max spends every note at its fee and leaves nothing, also where the fee
    /// follows the transition's size and the amount's length (2^32 credits).
    #[test]
    fn the_most_in_one_move_leaves_no_change() {
        let large = u64::from(u32::MAX) + 1;
        for v in [15, 16] {
            for kind in KINDS {
                for values in [
                    vec![DASH],
                    vec![DASH, DASH / 2, DASH / 3],
                    vec![DASH; 6],
                    vec![large],
                    vec![large + 400_000_000],
                    vec![large - 1],
                ] {
                    let (notes, total) = (notes(&values), values.iter().sum::<u64>());
                    let most = most_in_one_move(&notes, notes.len(), kind, version(v)).unwrap();
                    let (taken, sum, fee) = select(&notes, most, kind, version(v)).unwrap();
                    let what = format!("{v} {kind:?} {values:?}");
                    assert_eq!((taken.len(), sum), (notes.len(), total), "{what}");
                    assert_eq!(most + fee, total, "{what}");
                    assert_eq!(
                        super::fee(kind, taken.len(), most + fee, version(v)).unwrap(),
                        fee,
                        "{what}"
                    );
                }
            }
        }
    }

    /// The library reserves at these fees: its own preview is the same, but for
    /// an unshield, which it prices to an address twelve bytes longer.
    #[test]
    fn the_selection_is_the_librarys() {
        let all = notes(&[DASH, DASH / 2, DASH / 4, DASH / 8]);
        for v in [15, 16] {
            for kind in KINDS {
                for credits in [1, DASH / 3, DASH, 3 * DASH / 2, 18 * DASH / 10] {
                    let own = select(&all, credits, kind, version(v)).unwrap();
                    let (taken, sum, fee) =
                        select_notes_with_fee(&all, credits, MIN_ACTIONS, kind, version(v))
                            .unwrap();
                    let longer = match (v, kind) {
                        (16, ShieldedFeeKind::Unshield) => 12 * 6_750,
                        _ => 0,
                    };
                    let what = format!("{v} {kind:?} {credits}");
                    assert_eq!(own.0.len(), taken.len(), "{what}");
                    assert_eq!((own.1, own.2 + longer), (sum, fee), "{what}");
                }
            }
        }
        let equal: Vec<_> = notes(&[DASH; 5]).into_iter().rev().collect();
        for kind in KINDS {
            let ids = |notes: Vec<&ShieldedNote>| -> Vec<_> {
                notes.iter().map(|n| n.nullifier).collect()
            };
            let own = select(&equal, DASH, kind, version(16)).unwrap().0;
            let theirs = select_notes_with_fee(&equal, DASH, MIN_ACTIONS, kind, version(16));
            assert_eq!(ids(own), ids(theirs.unwrap().0), "{kind:?}");
        }
        let none = select(&all, 10 * DASH, ShieldedFeeKind::Unshield, version(16));
        assert!(matches!(
            none,
            Err(PlatformWalletError::ShieldedInsufficientBalance { .. })
        ));
    }

    /// From version 16 on a spend also pays for its bytes: about 8 KB with two
    /// actions.
    #[test]
    fn a_spend_pays_for_its_bytes_from_version_16() {
        for kind in KINDS {
            let flat = |v: u32| {
                let mut free = version(v).clone();
                free.dpp.methods.archive_fee = None;
                fee(kind, 2, DASH, &free).unwrap()
            };
            assert_eq!(fee(kind, 2, DASH, version(15)).unwrap(), flat(15));
            let bytes = (fee(kind, 2, DASH, version(16)).unwrap() - flat(16)) / 6_750;
            let largest = wire_size(kind, 2, version(16)).unwrap();
            assert!(
                bytes <= largest && largest - bytes < 32,
                "{kind:?}: {bytes} of {largest}"
            );
        }
    }
}
