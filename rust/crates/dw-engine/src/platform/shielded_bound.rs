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
use dpp::shielded::{
    SerializedAction, compute_minimum_shielded_fee, compute_shielded_unshield_fee,
    compute_shielded_withdrawal_fee,
};
use dpp::state_transition::shielded_transfer_transition::ShieldedTransferTransition;
use dpp::state_transition::shielded_transfer_transition::methods::ShieldedTransferTransitionMethodsV0;
use dpp::state_transition::shielded_withdrawal_transition::ShieldedWithdrawalTransition;
use dpp::state_transition::shielded_withdrawal_transition::methods::ShieldedWithdrawalTransitionMethodsV0;
use dpp::state_transition::state_transitions::shielded::common_validation::ENCRYPTED_NOTE_SIZE;
use dpp::state_transition::unshield_transition::UnshieldTransition;
use dpp::state_transition::unshield_transition::methods::UnshieldTransitionMethodsV0;
use dpp::state_transition::validate_state_transition_size;
use dpp::version::PlatformVersion;
use dpp::withdrawal::Pooling;
use platform_wallet::wallet::shielded::ShieldedNote;
use platform_wallet::wallet::shielded::note_selection::ShieldedFeeKind;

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
        most = most.max(sum.saturating_sub(fee(kind, taken + 1, version)?));
    }
    Ok(most)
}

pub(super) fn fee(
    kind: ShieldedFeeKind,
    notes: usize,
    version: &PlatformVersion,
) -> Result<u64, ShieldedError> {
    let actions = notes.max(MIN_ACTIONS);
    match kind {
        ShieldedFeeKind::Base => compute_minimum_shielded_fee(actions, version),
        ShieldedFeeKind::Unshield => compute_shielded_unshield_fee(actions, version),
        ShieldedFeeKind::Withdrawal => compute_shielded_withdrawal_fee(actions, version),
        _ => return Err(not_a_spend(kind)),
    }
    .map_err(internal)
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
