//! What Drive meters for the address and identity transitions the wallet signs
//! (#2276, #2705), against the fee bounds their grants carry. Built only with
//! Drive's own storage: `cargo test -p dw-engine --lib --features fee-meter
//! fee_bound`.
//!
//! Each shape runs the operations Drive converts its action into
//! (`action_convert_to_operations` at the pin) on a fresh state, both as
//! drive-abci's fee check estimates them (`apply_drive_operations` with
//! `apply = false`, the layer estimates) and as block execution charges
//! them (`apply = true`), and takes the larger. It adds the validation
//! operations drive-abci charges besides (`ValidationOperation`): the
//! inputs' nonce and balance fetch, each P2PKH witness (an ECDSA check, the
//! signable bytes' double SHA-256 at the most a transition may carry, the
//! public key's Hash160) and, for a create, each key's proof of possession
//! and the unique-key fetch of each key bound to a contract. Identity spends
//! pay for the nonce, key, balance and signature checks, and a withdrawal
//! from an identity pays for threshold signing. A shield also pays for
//! proof verification. The engine signs with no fee increase.

use std::collections::BTreeMap;

use dpp::address_funds::{AddressFundsFeeStrategyStep, PlatformAddress};
use dpp::block::block_info::BlockInfo;
use dpp::block::epoch::Epoch;
use dpp::document::Document;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::v0::IdentityV0;
use dpp::identity::{Identity, IdentityPublicKey, KeyType};
use dpp::prelude::Identifier;
use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
use dpp::version::PlatformVersion;
use drive::drive::Drive;
use drive::drive::identity::key::fetch::{
    IdentityKeysRequest, KeyKindRequestType, KeyRequestType, OptionalSingleIdentityPublicKeyOutcome,
};
use drive::state_transition_action::action_convert_to_operations::DriveHighLevelOperationConverter;
use drive::util::batch::drive_op_batch::AddressFundsOperationType;
use drive::util::batch::{DriveOperation, IdentityOperationType};
use drive::util::test_helpers::setup::setup_drive_with_initial_state_structure;

use super::super::credit_transfer::TransferRules;
use super::super::credits::WithdrawAmount;
use super::super::keys_policy::registration_specs;
use super::super::platform_moves::{self, Limits, Plan};
use super::super::registration_platform::{register_fee, register_keep, register_metered};
use super::super::{shielded, shielded_pool, withdrawal};

const DASH: u64 = 100_000_000_000;
const INPUT_BALANCE: u64 = 10 * DASH;

/// Transfers, top-ups and creates keep extra headroom. Their bounds are
/// at least `metered × (1 + 1/HEADROOM_DIVISOR)`.
const HEADROOM_DIVISOR: u64 = 2;

fn address(n: u8) -> PlatformAddress {
    PlatformAddress::P2pkh([n; 20])
}

fn input_counts(version: &PlatformVersion) -> Vec<usize> {
    let max = version.dpp.state_transitions.max_address_inputs as usize;
    let mut counts = vec![1, 2, 3, 4, 8, max];
    counts.retain(|c| *c <= max);
    counts.dedup();
    counts
}

/// The wallet's registration keys on an identity `seed` names.
fn registration_identity(seed: u8, balance: u64) -> Identity {
    let public_keys: BTreeMap<_, _> = (registration_specs().into_iter())
        .map(|spec| {
            let mut secret = [seed; 32];
            secret[0] = spec.id as u8 + 1;
            let secret = dpp::secp256k1::SecretKey::from_secret_bytes(secret).unwrap();
            let data = dpp::secp256k1::PublicKey::from_secret_key(&secret)
                .serialize()
                .to_vec();
            let key = IdentityPublicKey::V0(IdentityPublicKeyV0 {
                id: spec.id,
                purpose: spec.purpose,
                security_level: spec.security_level,
                contract_bounds: spec.contract_bounds,
                key_type: KeyType::ECDSA_SECP256K1,
                read_only: false,
                data: data.into(),
                disabled_at: None,
            });
            (spec.id, key)
        })
        .collect();
    Identity::V0(IdentityV0 {
        id: [seed; 32].into(),
        public_keys,
        balance,
        revision: 0,
    })
}

fn apply(drive: &Drive, operations: Vec<DriveOperation<'static>>, version: &PlatformVersion) {
    drive
        .apply_drive_operations(operations, true, &BlockInfo::default(), None, version)
        .unwrap();
}

/// The larger of Drive's estimate and its charge for `operations`.
fn drive_fee(
    drive: &Drive,
    operations: impl Fn() -> Vec<DriveOperation<'static>>,
    version: &PlatformVersion,
) -> u64 {
    let block = BlockInfo::default();
    let estimated = drive
        .apply_drive_operations(operations(), false, &block, None, version)
        .unwrap()
        .total_base_fee();
    let charged = drive
        .apply_drive_operations(operations(), true, &block, None, version)
        .unwrap()
        .total_base_fee();
    estimated.max(charged)
}

/// What drive-abci charges besides the operations for `inputs` P2PKH
/// inputs.
fn witnesses(inputs: usize, version: &PlatformVersion) -> u64 {
    let fees = &version.fee_version;
    let hashing = &fees.hashing;
    let n = inputs as u64;
    let blocks = (version.system_limits.max_state_transition_size + 9).div_ceil(64) + 1;
    let ecdsa = KeyType::ECDSA_SECP256K1
        .signature_verify_cost(version)
        .unwrap();
    n * fees.processing.fetch_key_with_type_nonce_and_balance_cost
        + n * ecdsa
        + (hashing.single_sha256_base + hashing.sha256_per_block * n * blocks)
        + (hashing.single_sha256_base + hashing.sha256_per_block * n)
        + hashing.ripemd160_per_block * n
}

fn with_dashpay(version: &PlatformVersion) -> Drive {
    let drive = setup_drive_with_initial_state_structure(Some(version));
    let dashpay = load_system_data_contract(SystemDataContract::Dashpay, version).unwrap();
    drive
        .apply_contract(&dashpay, BlockInfo::default(), true, None, None, version)
        .unwrap();
    drive
}

fn balances(inputs: usize) -> BTreeMap<PlatformAddress, u64> {
    (1..=inputs as u8)
        .map(|i| (address(i), INPUT_BALANCE))
        .collect()
}

/// A fresh state with the DashPay contract (the registration keys' bounds)
/// whose `inputs` addresses hold 10 DASH each.
fn funded(inputs: usize, version: &PlatformVersion) -> Drive {
    let drive = with_dashpay(version);
    let seed = balances(inputs)
        .into_iter()
        .map(|(address, balance_to_add)| {
            DriveOperation::AddressFundsOperation(AddressFundsOperationType::AddBalanceToAddress {
                address,
                balance_to_add,
            })
        })
        .collect();
    apply(&drive, seed, version);
    drive
}

fn spend_inputs(inputs: usize) -> Vec<DriveOperation<'static>> {
    (1..=inputs as u8)
        .map(|i| {
            DriveOperation::AddressFundsOperation(AddressFundsOperationType::SetBalanceToAddress {
                address: address(i),
                nonce: 1,
                balance: INPUT_BALANCE - DASH,
            })
        })
        .collect()
}

/// An address funds transfer of `inputs` to one output, new or already
/// funded.
fn transfer_metered(inputs: usize, new_output: bool, version: &PlatformVersion) -> u64 {
    let drive = funded(inputs, version);
    let output = address(200);
    if !new_output {
        let seed =
            DriveOperation::AddressFundsOperation(AddressFundsOperationType::AddBalanceToAddress {
                address: output,
                balance_to_add: DASH,
            });
        apply(&drive, vec![seed], version);
    }
    let operations = || {
        let mut ops = spend_inputs(inputs);
        ops.push(DriveOperation::AddressFundsOperation(
            AddressFundsOperationType::AddBalanceToAddress {
                address: output,
                balance_to_add: inputs as u64 * DASH,
            },
        ));
        ops
    };
    drive_fee(&drive, operations, version) + witnesses(inputs, version)
}

fn add_identity(drive: &Drive, balance: u64, version: &PlatformVersion) -> Identifier {
    let identity = registration_identity(7, balance);
    let id = identity.id();
    let create = DriveOperation::IdentityOperation(IdentityOperationType::AddNewIdentity {
        identity,
        is_masternode_identity: false,
    });
    apply(drive, vec![create], version);
    id
}

/// A top-up of an existing identity from `inputs`, no output.
fn top_up_metered(inputs: usize, version: &PlatformVersion) -> u64 {
    let drive = funded(inputs, version);
    let id = add_identity(&drive, DASH, version).to_buffer();
    let operations = || {
        let mut ops = vec![DriveOperation::IdentityOperation(
            IdentityOperationType::AddToIdentityBalance {
                identity_id: id,
                added_balance: inputs as u64 * DASH,
            },
        )];
        ops.extend(spend_inputs(inputs));
        ops
    };
    drive_fee(&drive, operations, version) + witnesses(inputs, version)
}

/// An identity create from `inputs` with the wallet's registration keys,
/// no output.
fn create_metered(inputs: usize, version: &PlatformVersion) -> u64 {
    let drive = funded(inputs, version);
    let identity = registration_identity(9, inputs as u64 * DASH);
    let id = identity.id().to_buffer();
    let ecdsa = KeyType::ECDSA_SECP256K1
        .signature_verify_cost(version)
        .unwrap();
    let mut keys = 0;
    for key in identity.public_keys().values() {
        keys += ecdsa;
        if let Some(bounds) = key.contract_bounds() {
            let contract = bounds.contract_id().expect("a contract bound").to_buffer();
            let request_type = match bounds.document_type() {
                Some(name) => KeyRequestType::ContractDocumentTypeBoundKey(
                    contract,
                    name.clone(),
                    key.purpose(),
                    KeyKindRequestType::CurrentKeyOfKindRequest,
                ),
                None => KeyRequestType::ContractBoundKey(
                    contract,
                    key.purpose(),
                    KeyKindRequestType::CurrentKeyOfKindRequest,
                ),
            };
            let request = IdentityKeysRequest {
                identity_id: id,
                request_type,
                limit: None,
                offset: None,
            };
            let (_, fee) = drive
                .fetch_identity_keys_with_costs::<OptionalSingleIdentityPublicKeyOutcome>(
                    request,
                    &Epoch::new(0).unwrap(),
                    None,
                    version,
                )
                .unwrap();
            keys += fee.total_base_fee();
        }
    }
    let operations = || {
        let mut ops = vec![DriveOperation::IdentityOperation(
            IdentityOperationType::AddNewIdentity {
                identity: identity.clone(),
                is_masternode_identity: false,
            },
        )];
        ops.extend(spend_inputs(inputs));
        ops
    };
    drive_fee(&drive, operations, version) + witnesses(inputs, version) + keys
}

/// Holds `bound` at least [`HEADROOM_DIVISOR`]'s headroom over `metered`.
fn covers(what: &str, protocol: u32, inputs: usize, bound: u64, metered: u64) {
    println!(
        "protocol {protocol} {what} inputs {inputs}: metered {metered}, bound {bound} ({:.2}x)",
        bound as f64 / metered as f64
    );
    assert!(
        bound >= metered + metered / HEADROOM_DIVISOR,
        "protocol {protocol} {what} with {inputs} inputs: bound {bound} \
         keeps less than half again over the metered {metered}"
    );
}

fn address_versions() -> impl Iterator<Item = &'static PlatformVersion> {
    (11..=PlatformVersion::latest().protocol_version).map(|v| PlatformVersion::get(v).unwrap())
}

/// A Platform send's grant ("Pay from Platform", not Max): the transfer's
/// bound covers what Drive meters for one to four inputs and the most a
/// transition takes, to a new output or a funded one, at every protocol
/// version with address funds; so does what the fee source keeps, which
/// Platform takes the fee from.
#[test]
fn fee_bound_covers_a_transfer() {
    for version in address_versions() {
        let limits = Limits::transfer_at(version);
        for inputs in input_counts(version) {
            let bound = limits.fee_bound(inputs);
            for new_output in [true, false] {
                let metered = transfer_metered(inputs, new_output, version);
                let what = if new_output {
                    "transfer to a new address"
                } else {
                    "transfer to a funded address"
                };
                covers(what, version.protocol_version, inputs, bound, metered);
                let keep = limits.keep(inputs);
                covers(
                    "transfer's fee source keeps",
                    version.protocol_version,
                    inputs,
                    keep,
                    metered,
                );
            }
        }
    }
}

/// A top-up from Platform's grant: the top-up's bound covers what Drive
/// meters for each input count, no output; so does what input 0 keeps,
/// which Platform takes the fee from (a Max keeps no more).
#[test]
fn fee_bound_covers_a_top_up() {
    for version in address_versions() {
        let limits = Limits::top_up_at(version);
        for inputs in input_counts(version) {
            let metered = top_up_metered(inputs, version);
            let bound = limits.fee_bound(inputs);
            covers("top-up", version.protocol_version, inputs, bound, metered);
            let keep = limits.keep(inputs);
            covers(
                "top-up's input 0 keeps",
                version.protocol_version,
                inputs,
                keep,
                metered,
            );
        }
    }
}

/// A Platform-funded registration's grant: the create's bound for the
/// wallet's six keys covers what Drive meters for each input count, no
/// output, and it is never below dpp's minimum fee for the shape; so does
/// what input 0 keeps, which Platform takes the fee from.
#[test]
fn fee_bound_covers_an_identity_create() {
    let keys = registration_specs().len();
    for version in address_versions() {
        for inputs in input_counts(version) {
            let metered = create_metered(inputs, version);
            let bound = register_metered(version, inputs, keys);
            assert!(bound >= register_fee(version, inputs, keys));
            covers(
                "identity create",
                version.protocol_version,
                inputs,
                bound,
                metered,
            );
            let keep = register_keep(version, inputs, keys);
            covers(
                "create's input 0 keeps",
                version.protocol_version,
                inputs,
                keep,
                metered,
            );
        }
    }
}

fn action_fee(
    drive: &Drive,
    action: impl DriveHighLevelOperationConverter + Clone,
    version: &PlatformVersion,
) -> u64 {
    drive_fee(
        drive,
        || {
            action
                .clone()
                .into_high_level_drive_operations(&BlockInfo::default().epoch, version)
                .unwrap()
        },
        version,
    )
}

fn within_grant(what: &str, version: &PlatformVersion, bound: u64, metered: u64) {
    let protocol = version.protocol_version;
    println!(
        "protocol {protocol} {what}: metered {metered}, bound {bound} ({:.2}% left)",
        100.0 * (1.0 - metered as f64 / bound as f64)
    );
    assert!(
        metered <= bound,
        "protocol {protocol} {what}: metered {metered} exceeds the grant's fee bound {bound}"
    );
}

fn remaining(plan: &Plan) -> BTreeMap<PlatformAddress, (u32, u64)> {
    plan.inputs
        .iter()
        .map(|(&address, &amount)| (address, (1, INPUT_BALANCE - amount)))
        .collect()
}

#[test]
fn fee_bound_covers_a_shield_into_a_new_pool_with_16_inputs() {
    use dpp::shielded::compute_shielded_verification_fee;
    use dpp::state_transition::state_transitions::shielded::common_validation::ENCRYPTED_NOTE_SIZE;
    use drive::state_transition_action::shielded::{
        ShieldedActionNote,
        shield::{ShieldTransitionAction, v0::ShieldTransitionActionV0},
    };

    for version in
        address_versions().filter(|v| v.protocol_version >= shielded::SHIELDED_ACTIVATION_VERSION)
    {
        let limits = Limits::shield_at(version).unwrap();
        let plan =
            platform_moves::shield_plan(&balances(16), WithdrawAmount::All, &limits).unwrap();
        assert_eq!(plan.inputs.len(), 16);
        let drive = funded(16, version);
        let action = ShieldTransitionAction::V0(ShieldTransitionActionV0 {
            inputs_with_remaining_balance: remaining(&plan),
            shield_amount: plan.credits(),
            notes: (1..=shielded_pool::MIN_ACTIONS)
                .map(|i| ShieldedActionNote {
                    nullifier: [i as u8; 32],
                    cmx: [i as u8; 32],
                    cv_net: [i as u8; 32],
                    encrypted_note: vec![0; ENCRYPTED_NOTE_SIZE],
                })
                .collect(),
            fee_strategy: vec![AddressFundsFeeStrategyStep::DeductFromInput(0)],
            user_fee_increase: 0,
            current_total_balance: 0,
        });
        let verification =
            compute_shielded_verification_fee(action.notes().len(), version).unwrap();
        let metered = action_fee(&drive, action, version) + witnesses(16, version) + verification;
        within_grant(
            "shield into a new pool, 16 inputs",
            version,
            plan.reserve,
            metered,
        );
    }
}

fn prepare_withdrawal(drive: &Drive, amount: u64, version: &PlatformVersion) {
    let contract = load_system_data_contract(SystemDataContract::Withdrawals, version).unwrap();
    drive
        .apply_contract(&contract, BlockInfo::default(), true, None, None, version)
        .unwrap();
    drive.add_to_system_credits(amount, None, version).unwrap();
}

fn stamp_withdrawal(document: &mut Document, version: &PlatformVersion, transform: u16) {
    if transform >= 1 {
        let Document::V0(doc) = document;
        doc.contract_version = Some(u32::from(version.system_data_contracts.withdrawals));
    }
}

fn check_address_withdrawal(inputs: usize) {
    use dpp::state_transition::address_credit_withdrawal_transition::v0::AddressCreditWithdrawalTransitionV0;
    use drive::state_transition_action::address_funds::address_credit_withdrawal::{
        AddressCreditWithdrawalTransitionAction, v0::AddressCreditWithdrawalTransitionActionV0,
    };

    for version in address_versions() {
        let limits = Limits::at(version).unwrap();
        let plan = platform_moves::plan(&balances(inputs), WithdrawAmount::All, &limits).unwrap();
        assert_eq!(plan.inputs.len(), inputs);
        let drive = funded(inputs, version);
        prepare_withdrawal(&drive, plan.credits(), version);
        let transition = AddressCreditWithdrawalTransitionV0 {
            inputs: plan
                .inputs
                .iter()
                .map(|(&addr, &amount)| (addr, (1, amount)))
                .collect(),
            output_script: withdrawal::p2pkh_probe(),
            core_fee_per_byte: withdrawal::CORE_FEE_PER_BYTE,
            fee_strategy: vec![AddressFundsFeeStrategyStep::DeductFromInput(0)],
            ..Default::default()
        };
        let mut action = AddressCreditWithdrawalTransitionActionV0::try_from_transition(
            &transition,
            remaining(&plan),
            BlockInfo::default().time_ms,
        )
        .into_data()
        .unwrap();
        let transitions = &version
            .drive_abci
            .validation_and_processing
            .state_transitions;
        stamp_withdrawal(
            &mut action.prepared_withdrawal_document,
            version,
            transitions.address_credit_withdrawal.transform_into_action,
        );
        let action = AddressCreditWithdrawalTransitionAction::V0(action);
        let metered = action_fee(&drive, action, version) + witnesses(inputs, version);
        within_grant(
            &format!("Platform to Dash wallet, inputs {inputs}"),
            version,
            plan.reserve,
            metered,
        );
    }
}

#[test]
fn fee_bound_covers_a_move_to_dash_wallet_with_1_input() {
    check_address_withdrawal(1);
}

#[test]
fn fee_bound_covers_a_move_to_dash_wallet_with_16_inputs() {
    check_address_withdrawal(16);
}

fn funded_identity(version: &PlatformVersion) -> (Drive, Identifier, u64) {
    let drive = with_dashpay(version);
    let id = add_identity(&drive, 10 * DASH, version);
    let (_, nonce_fee) = drive
        .fetch_identity_nonce_with_fees(id.to_buffer(), &BlockInfo::default(), true, None, version)
        .unwrap();
    let processing = &version.fee_version.processing;
    // drive-abci prices RetrieveIdentity(one_key_and_balance) at the revision rate.
    let validation = nonce_fee.total_base_fee()
        + processing.fetch_identity_revision_processing_cost
        + processing.fetch_identity_cost_per_look_up_key_by_id
        + KeyType::ECDSA_SECP256K1
            .signature_verify_cost(version)
            .unwrap();
    (drive, id, validation)
}

#[test]
fn fee_bound_covers_dashpay_to_core() {
    use dpp::state_transition::identity_credit_withdrawal_transition::v1::IdentityCreditWithdrawalTransitionV1;
    use drive::state_transition_action::identity::identity_credit_withdrawal::{
        IdentityCreditWithdrawalTransitionAction, v0::IdentityCreditWithdrawalTransitionActionV0,
    };

    for version in address_versions() {
        let (drive, identity_id, validation) = funded_identity(version);
        prepare_withdrawal(&drive, DASH, version);
        let transition = IdentityCreditWithdrawalTransitionV1 {
            identity_id,
            amount: DASH,
            nonce: 1,
            core_fee_per_byte: withdrawal::CORE_FEE_PER_BYTE,
            output_script: Some(withdrawal::p2pkh_probe()),
            ..Default::default()
        };
        let mut action =
            IdentityCreditWithdrawalTransitionActionV0::try_from_identity_credit_withdrawal_v1(
                &drive,
                None,
                &transition,
                &BlockInfo::default(),
                version,
            )
            .unwrap()
            .into_data()
            .unwrap();
        let transitions = &version
            .drive_abci
            .validation_and_processing
            .state_transitions;
        stamp_withdrawal(
            &mut action.prepared_withdrawal_document,
            version,
            transitions
                .identity_credit_withdrawal_state_transition
                .transform_into_action,
        );
        let signing = version
            .fee_version
            .processing
            .perform_network_threshold_signing;
        let action = IdentityCreditWithdrawalTransitionAction::V0(action);
        let metered = action_fee(&drive, action, version) + validation + signing;
        within_grant(
            "DashPay to Core",
            version,
            withdrawal::Rules::at(version).unwrap().fee,
            metered,
        );
    }
}

#[test]
fn fee_bound_covers_dashpay_to_a_new_platform_address() {
    use drive::state_transition_action::identity::identity_credit_transfer_to_addresses::{
        IdentityCreditTransferToAddressesTransitionAction,
        v0::IdentityCreditTransferToAddressesTransitionActionV0,
    };

    for version in address_versions() {
        let (drive, identity_id, validation) = funded_identity(version);
        let action = IdentityCreditTransferToAddressesTransitionAction::V0(
            IdentityCreditTransferToAddressesTransitionActionV0 {
                identity_id,
                nonce: 1,
                recipient_addresses: BTreeMap::from([(address(200), DASH)]),
                user_fee_increase: 0,
            },
        );
        let metered = action_fee(&drive, action, version) + validation;
        within_grant(
            "DashPay to a new Platform address",
            version,
            TransferRules::at(version).unwrap().fee,
            metered,
        );
    }
}
