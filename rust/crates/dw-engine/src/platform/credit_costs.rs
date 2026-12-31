//! The credits cost table (DP1-06, DASHPAY F8): what each DashPay action
//! costs at the network's protocol version, and the low-credit levels it
//! sets.
//!
//! Every price is the network's. The protocol version is the one the SDK
//! last proved (each verified response's metadata ratchets it;
//! `refresh_protocol_version` asks for it), and its `FeeVersion` prices:
//!
//! - a document action at an upper bound built on Drive's own estimate of
//!   creating the document (`drive::drive::document::cost`, the estimator
//!   wasm-sdk exposes), for the document at the largest sizes the DashPay
//!   contract allows, every index value new. The estimate's storage (every
//!   element the insert writes at the version's per-byte rates), its exact
//!   processing parts and the contract's action fees are Drive's own
//!   figures. Its other processing (the seeks and hashing of the paths the
//!   insert walks) depends on how full the trees are, so it is taken at
//!   [`MAX_TREE_ENTRIES`] in every tree and doubled: Drive's estimator
//!   holds that part within a factor of two of what Drive charges. The
//!   estimator follows protocol version 14's insert methods; below that it
//!   prices version 14's layout at the network's `FeeVersion` (the DashPay
//!   documents use no index feature version 14 added, so the elements are
//!   the same);
//! - the key upgrade at the version's `identity_update` minimum plus its
//!   two keys' stored bytes at the version's per-byte rates (no estimator
//!   prices an identity update; the byte bound is the engine's);
//! - the top-up fee at dpp's own minimum for an `IdentityTopUp`;
//! - a withdrawal's metered fee (DP6-02) at the bound on its `withdrawal`
//!   document of the withdrawals contract, the same way, plus the
//!   network's threshold-signing charge and [`WITHDRAWAL_IDENTITY_OPS`];
//! - a transfer to a Platform address's metered fee (C-routes C6-5) at the
//!   version's `identity_update` minimum and [`WITHDRAWAL_IDENTITY_OPS`],
//!   plus [`ADDRESS_ENTRY_STORED_BYTES`] at the version's per-byte rates,
//!   the processing doubled (Drive's address-balance estimator is
//!   server-only, so the byte bound is the engine's);
//! - an address credit withdrawal's metered fee (#467) at a withdrawal's
//!   document, threshold signing and [`WITHDRAWAL_IDENTITY_OPS`], plus for
//!   each input [`ADDRESS_ENTRY_STORED_BYTES`] stored, loaded and
//!   processed (doubled) at the version's per-byte rates and the dearest
//!   witness check.
//!
//! From protocol version 16 Platform also charges for keeping a transition's
//! bytes ([`archived`]). Every bound here has that in it, at a size no
//! transition of its kind reaches.
//!
//! The write paths' grants (`flows.rs`) stay bounds above these figures;
//! a test holds them above the table at every known protocol version.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, PoisonError};

use dpp::balances::credits::CREDITS_PER_DUFF;
use dpp::data_contract::DataContract;
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::fee::archive_fee::{ArchiveBytes, archive_fee};
use dpp::state_transition::StateTransitionEstimatedFeeValidation;
use dpp::state_transition::identity_create_transition::IdentityCreateTransition;
use dpp::state_transition::identity_create_transition::v0::IdentityCreateTransitionV0;
use dpp::state_transition::identity_topup_transition::IdentityTopUpTransition;
use dpp::state_transition::identity_topup_transition::v0::IdentityTopUpTransitionV0;
use dpp::system_data_contracts::withdrawals_contract::v1::document_types::withdrawal::NAME as WITHDRAWAL;
use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
use dpp::version::PlatformVersion;
use drive::drive::document::cost::{
    CostAssumptions, DocumentCreateCostWithArchive, FieldChoice, document_type_create_cost,
    document_type_create_cost_with_archive,
};
use platform_wallet::{AssetLockFundingType, TrackedAssetLock};

use super::credits::{CostTable, CreditLevel};
use super::errors::PlatformError;
use super::platform_moves::Limits;
use crate::NetworkSession;

/// The least a top-up funds, in duffs: iOS's custom minimum, 0.01 DASH
/// (DASHPAY F8, IOS-131), unless the network's own floor is higher.
const TOP_UP_MIN_DUFFS: u64 = 1_000_000;
/// One identity key's stored bytes, bounded generously: its serialization,
/// its entries in the identity's key trees and its key-hash reference
/// (E0-04 §4.2's 3.5 KiB for a two-key update).
const KEY_STORED_BYTES: u64 = 1_792;
/// The keys `enable_dashpay_keys` adds: DIP-15's encryption and
/// decryption keys.
const DASHPAY_KEYS: u64 = 2;
/// Android's ratio (`CreditBalanceInfo`): the balance is low at ten of the
/// dearest action.
const LOW_ACTIONS: u64 = 10;
/// The entries every tree a document insert walks is priced at: 2^48. A
/// Merk tree is an AVL tree, at most 1.44·log2(n + 2) high, so this
/// height (48) bounds every tree of up to 2^33 entries, past any DashPay
/// document type's (module doc).
pub(super) const MAX_TREE_ENTRIES: u64 = 1 << 48;
/// What a withdrawal's identity operations cost at most besides its
/// document, in credits: the balance and nonce replacements, the system
/// credits update, the key fetch and the signature check. Each replaces
/// or reads a fixed-size item of an existing tree; this bounds them at
/// about 730 stored bytes at the rates of every known fee version, far
/// past what they write (`withdrawal_tests.rs` holds the whole bound under
/// dpp's minimum fee).
const WITHDRAWAL_IDENTITY_OPS: u64 = 20_000_000;
/// One new Platform address entry's stored bytes, bounded generously: its
/// 21-byte key, its nonce and balance item with the sum it carries, and its
/// Merk node's hashes and links. Platform's own per-output price
/// (`address_funds_transfer_output_cost`) is about 220 bytes at its rates.
const ADDRESS_ENTRY_STORED_BYTES: u64 = 1_024;
/// Drive's estimator holds the processing it estimates within this factor
/// of Drive's charge (its `…within_a_factor_of_two` test).
const ESTIMATED_PROCESSING_FACTOR: u64 = 2;
/// A new identity's own stored bytes besides its keys, bounded generously:
/// its root tree, its balance, revision and nonce items and its key trees,
/// with their Merk nodes and the sums they carry.
const IDENTITY_STORED_BYTES: u64 = 4_096;
/// What one key's unique-key check may cost besides its signature: the
/// lookup of its hash and, for a key bound to a contract, the fetch of the
/// identity's current key of that kind, in credits (about 70 stored bytes
/// at the rates of every known fee version).
const KEY_LOOKUP_OPS: u64 = 2_000_000;
/// What the tree walks of an address-paid transition cost at most besides
/// its entries, in credits: the seeks and node hashes of the address
/// balance tree and the root, and the sum-tree updates above them.
const TRANSITION_OPS: u64 = 10_000_000;

/// A transition's bytes at most, besides its address inputs, new keys,
/// documents, asset lock proof and Orchard bundle.
const TRANSITION_BYTES: u64 = 512;
/// One P2PKH input's bytes at most: its address, nonce, amount and witness.
const INPUT_BYTES: u64 = 128;
/// One new key's bytes at most, with its contract bounds and its proof of
/// possession.
const NEW_KEY_BYTES: u64 = 256;

/// What Platform charges to keep a transition of `bytes` bytes: nothing before
/// protocol version 16.
pub(super) fn archived(bytes: u64, network: &PlatformVersion) -> u64 {
    archive_fee(ArchiveBytes::legacy(bytes), network).unwrap_or(u64::MAX)
}

/// [`archived`] of a transition with nothing in it whose size varies, or that
/// makes `keys` new keys.
pub(super) fn transition_archived(keys: usize, network: &PlatformVersion) -> u64 {
    let keys = NEW_KEY_BYTES.saturating_mul(keys as u64);
    archived(TRANSITION_BYTES.saturating_add(keys), network)
}

/// The cost table at `protocol_version`, computed once per version.
pub(crate) fn cost_table(protocol_version: u32) -> Result<CostTable, PlatformError> {
    static TABLES: LazyLock<Mutex<HashMap<u32, CostTable>>> = LazyLock::new(Mutex::default);
    let mut tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(table) = tables.get(&protocol_version) {
        return Ok(*table);
    }
    let table = compute(PlatformVersion::get(protocol_version).map_err(internal)?)?;
    tables.insert(protocol_version, table);
    Ok(table)
}

/// Where `balance` stands against `table` (Android `CreditBalanceInfo`):
/// empty below one of the dearest action, low at or below ten of them.
pub(crate) fn credit_level(balance: u64, table: &CostTable) -> CreditLevel {
    if balance < table.empty_credits {
        CreditLevel::Empty
    } else if balance <= table.low_credits {
        CreditLevel::Low
    } else {
        CreditLevel::Ok
    }
}

impl NetworkSession {
    /// The cost table at the network's protocol version, as the SDK last
    /// proved it.
    pub(crate) fn cost_table(&self) -> Result<CostTable, PlatformError> {
        let _op = self.try_enter()?;
        cost_table(self.manager()?.sdk_arc().protocol_version_number())
    }
}

/// The table at `network`, the network's version.
fn compute(network: &PlatformVersion) -> Result<CostTable, PlatformError> {
    let contract =
        load_system_data_contract(SystemDataContract::Dashpay, network).map_err(internal)?;
    let pricing = pricing_version(&contract, "profile", network)?;
    let document = |name| document_cost(&contract, name, &pricing);
    let (contact_request, profile_update, contact_info) = (
        document("contactRequest")?,
        document("profile")?,
        document("contactInfo")?,
    );
    let fees = &network.fee_version;
    let per_byte = fees.storage.storage_disk_usage_credit_per_byte
        + fees.storage.storage_processing_credit_per_byte;
    let enable_dashpay_keys = fees.state_transition_min_fees.identity_update
        + DASHPAY_KEYS * KEY_STORED_BYTES * per_byte
        + transition_archived(DASHPAY_KEYS as usize, network);
    let top_up_fee = IdentityTopUpTransition::V0(IdentityTopUpTransitionV0::default())
        .calculate_min_required_fee(network)
        .map_err(internal)?;
    let dearest = contact_request.max(profile_update);
    Ok(CostTable {
        protocol_version: network.protocol_version,
        contact_request,
        profile_update,
        contact_info,
        enable_dashpay_keys,
        credits_per_duff: CREDITS_PER_DUFF,
        top_up_fee,
        // A lock always holds what Drive needs to process it.
        top_up_min_duffs: TOP_UP_MIN_DUFFS.max(top_up_fee.div_ceil(CREDITS_PER_DUFF)),
        platform_top_up_reserve: Limits::top_up_at(network).keep(1),
        low_credits: LOW_ACTIONS * dearest,
        empty_credits: dearest,
    })
}

/// What Drive requires a registration's lock to hold before it creates the
/// identity, with `keys` keys, in duffs.
pub(crate) fn registration_floor_duffs(
    network: &PlatformVersion,
    keys: usize,
) -> Result<u64, PlatformError> {
    let floor = IdentityCreateTransition::V0(IdentityCreateTransitionV0::default())
        .calculate_min_required_fee(network)
        .map_err(internal)?;
    let per_key = (network.fee_version.state_transition_min_fees).identity_key_in_creation_cost;
    Ok(floor
        .saturating_add(per_key.saturating_mul(keys as u64))
        .div_ceil(CREDITS_PER_DUFF))
}

/// [`registration_floor_duffs`] of this app's registrations on the session's
/// network. `None` when it can't be told: no lock is then taken for too small.
pub(crate) fn registration_least(session: &NetworkSession) -> Option<u64> {
    let keys = super::keys_policy::registration_specs().len();
    registration_floor_duffs(session.manager().ok()?.sdk_arc().version(), keys).ok()
}

/// Whether `lock` is a registration's this app can make no identity from: it
/// holds less than `least` ([`registration_least`]), or its credit is not the
/// transaction's first, the only one whose key the library signs with.
pub(crate) fn makes_no_identity(lock: &TrackedAssetLock, least: Option<u64>) -> bool {
    lock.funding_type == AssetLockFundingType::IdentityRegistration
        && (lock.out_point.vout != 0 || least.is_some_and(|least| lock.amount < least))
}

/// A bound on the fee Platform meters for a withdrawal at `network`
/// (module doc): its document, the threshold signing and the identity
/// operations.
pub(crate) fn withdrawal_metered_bound(network: &PlatformVersion) -> Result<u64, PlatformError> {
    let contract =
        load_system_data_contract(SystemDataContract::Withdrawals, network).map_err(internal)?;
    let pricing = pricing_version(&contract, WITHDRAWAL, network)?;
    let document = document_cost(&contract, WITHDRAWAL, &pricing)?;
    Ok(document
        .saturating_add(
            network
                .fee_version
                .processing
                .perform_network_threshold_signing,
        )
        .saturating_add(WITHDRAWAL_IDENTITY_OPS)
        .saturating_add(transition_archived(0, network)))
}

/// A bound on the fee Platform meters for an address credit withdrawal at
/// `network` (module doc): `(base, per input)`, computed once per version.
/// `DeductFromInput` takes the metered fee from the fee source, as much as
/// it holds (dpp `deduct_fee_from_inputs_and_outputs`), so a fee source
/// that keeps this bound keeps the debit within the claims and it.
pub(crate) fn address_withdrawal_metered_bound(
    network: &PlatformVersion,
) -> Result<(u64, u64), PlatformError> {
    static BOUNDS: LazyLock<Mutex<HashMap<u32, (u64, u64)>>> = LazyLock::new(Mutex::default);
    let key = network.protocol_version;
    if let Some(b) = (BOUNDS.lock().unwrap_or_else(PoisonError::into_inner)).get(&key) {
        return Ok(*b);
    }
    let fees = &network.fee_version;
    let per_byte = fees.storage.storage_disk_usage_credit_per_byte
        + ESTIMATED_PROCESSING_FACTOR * fees.storage.storage_processing_credit_per_byte
        + fees.storage.storage_load_credit_per_byte;
    let signature = &fees.signature;
    let witness = (signature.verify_signature_ecdsa_hash160)
        .max(signature.verify_signature_ecdsa_secp256k1)
        .max(signature.verify_signature_bip13_script_hash);
    let per_input = (ADDRESS_ENTRY_STORED_BYTES * per_byte)
        .saturating_add(witness)
        .saturating_add(archived(INPUT_BYTES, network));
    let bound = (withdrawal_metered_bound(network)?, per_input);
    (BOUNDS.lock().unwrap_or_else(PoisonError::into_inner)).insert(key, bound);
    Ok(bound)
}

/// A bound on the fee Platform meters for a transfer of an identity's
/// credits to one new Platform address at `network` (module doc).
pub(crate) fn transfer_to_address_metered_bound(network: &PlatformVersion) -> u64 {
    let fees = &network.fee_version;
    let per_byte = fees.storage.storage_disk_usage_credit_per_byte
        + ESTIMATED_PROCESSING_FACTOR * fees.storage.storage_processing_credit_per_byte;
    (fees.state_transition_min_fees.identity_update)
        .saturating_add(WITHDRAWAL_IDENTITY_OPS)
        .saturating_add(ADDRESS_ENTRY_STORED_BYTES * per_byte)
        .saturating_add(transition_archived(0, network))
}

/// What one input adds at most to the fee Platform meters for an address
/// funds transfer, a top-up of an identity from addresses or an identity
/// create from addresses at `network` (#2276): its address entry stored,
/// loaded and processed (doubled) as [`address_withdrawal_metered_bound`]
/// prices it, the dearest witness check, the nonce and balance fetch, the
/// public key's hash, and one double SHA-256 of signable bytes as long as a
/// transition may be.
fn address_input_metered_bound(network: &PlatformVersion) -> u64 {
    let fees = &network.fee_version;
    let signature = &fees.signature;
    let witness = (signature.verify_signature_ecdsa_hash160)
        .max(signature.verify_signature_ecdsa_secp256k1)
        .max(signature.verify_signature_bip13_script_hash);
    let hashing = &fees.hashing;
    let blocks = (network.system_limits.max_state_transition_size + 9).div_ceil(64) + 1;
    let signable = (hashing.single_sha256_base).saturating_add(hashing.sha256_per_block * blocks);
    let pubkey = (hashing.single_sha256_base)
        .saturating_add(hashing.sha256_per_block * 2)
        .saturating_add(hashing.ripemd160_per_block);
    (ADDRESS_ENTRY_STORED_BYTES * address_entry_per_byte(network))
        .saturating_add(witness)
        .saturating_add(fees.processing.fetch_key_with_type_nonce_and_balance_cost)
        .saturating_add(signable)
        .saturating_add(pubkey)
        .saturating_add(archived(INPUT_BYTES, network))
}

/// What one stored byte of an address entry or an identity costs at most:
/// written to disk, processed (doubled, Drive's estimator factor) and
/// loaded.
fn address_entry_per_byte(network: &PlatformVersion) -> u64 {
    let storage = &network.fee_version.storage;
    storage.storage_disk_usage_credit_per_byte
        + ESTIMATED_PROCESSING_FACTOR * storage.storage_processing_credit_per_byte
        + storage.storage_load_credit_per_byte
}

/// A bound on the fee Platform meters for an address funds transfer to one
/// output at `network` (#2276): `(base, per input)`. The base stores the
/// output's entry, new or not, and [`TRANSITION_OPS`].
pub(crate) fn transfer_metered_bound(network: &PlatformVersion) -> (u64, u64) {
    let base = (ADDRESS_ENTRY_STORED_BYTES * address_entry_per_byte(network))
        .saturating_add(TRANSITION_OPS)
        .saturating_add(transition_archived(0, network));
    (base, address_input_metered_bound(network))
}

/// A bound on the fee Platform meters for a top-up of an identity from
/// addresses with no output at `network` (#2276): `(base, per input)`. The
/// base is the identity's balance update, bounded as a withdrawal's
/// identity operations ([`WITHDRAWAL_IDENTITY_OPS`]), and
/// [`TRANSITION_OPS`].
pub(crate) fn top_up_metered_bound(network: &PlatformVersion) -> (u64, u64) {
    let base = (WITHDRAWAL_IDENTITY_OPS.saturating_add(TRANSITION_OPS))
        .saturating_add(transition_archived(0, network));
    (base, address_input_metered_bound(network))
}

/// A bound on the fee Platform meters for an identity create from
/// addresses with `keys` ECDSA keys and no output at `network` (#2276):
/// `(base, per input)`. Platform has no estimator for it, so the base is
/// built from the fee version: the identity's own entries
/// ([`IDENTITY_STORED_BYTES`]), each key's stored bytes
/// ([`KEY_STORED_BYTES`]), its proof of possession and its unique-key
/// lookup ([`KEY_LOOKUP_OPS`]), and [`TRANSITION_OPS`].
pub(crate) fn create_metered_bound(network: &PlatformVersion, keys: usize) -> (u64, u64) {
    let per_byte = address_entry_per_byte(network);
    let per_key = (KEY_STORED_BYTES * per_byte)
        .saturating_add(
            network
                .fee_version
                .signature
                .verify_signature_ecdsa_secp256k1,
        )
        .saturating_add(KEY_LOOKUP_OPS);
    let base = (IDENTITY_STORED_BYTES * per_byte)
        .saturating_add(per_key.saturating_mul(keys as u64))
        .saturating_add(TRANSITION_OPS)
        .saturating_add(transition_archived(keys, network));
    (base, address_input_metered_bound(network))
}

/// A bound on the fee Platform meters for an update that gives an identity a
/// new identity's keys and disables the ones it had (`takeover.rs`): that of
/// creating it ([`create_metered_bound`]), whose own stored bytes stand for
/// the disabled keys', and the update's minimum.
pub(crate) fn takeover_metered_bound(network: &PlatformVersion) -> u64 {
    let keys = super::keys_policy::registration_specs().len();
    (create_metered_bound(network, keys).0).saturating_add(
        network
            .fee_version
            .state_transition_min_fees
            .identity_update,
    )
}

/// `base + per_input × inputs` of a `(base, per input)` bound.
pub(crate) fn metered_for(bound: (u64, u64), inputs: usize) -> u64 {
    (bound.1.saturating_mul(inputs as u64)).saturating_add(bound.0)
}

/// The version the estimator prices with: `network` when it follows its
/// insert methods (asked of `contract`'s `probe` document type), else the
/// first later version that does, carrying `network`'s `FeeVersion`
/// (module doc).
fn pricing_version(
    contract: &DataContract,
    probe: &str,
    network: &PlatformVersion,
) -> Result<PlatformVersion, PlatformError> {
    let probe = contract.document_type_for_name(probe).map_err(internal)?;
    let accepts = |v: &PlatformVersion| {
        document_type_create_cost(
            contract,
            probe,
            &BTreeMap::new(),
            &CostAssumptions::new(v),
            v,
        )
        .is_ok()
    };
    if accepts(network) {
        return Ok(network.clone());
    }
    let latest = PlatformVersion::latest().protocol_version;
    for later in network.protocol_version + 1..=latest {
        let layout = PlatformVersion::get(later).map_err(internal)?;
        if accepts(layout) {
            let mut pricing = layout.clone();
            pricing.fee_version = network.fee_version.clone();
            return Ok(pricing);
        }
    }
    Err(PlatformError::Internal {
        detail: format!(
            "no protocol version prices documents at protocol version {}",
            network.protocol_version
        ),
    })
}

/// The bound on creating a `name` document at the largest sizes the
/// contract allows, every optional field present and every index value
/// new, in trees of [`MAX_TREE_ENTRIES`] (module doc).
fn document_cost(
    contract: &DataContract,
    name: &str,
    version: &PlatformVersion,
) -> Result<u64, PlatformError> {
    let mut assumptions = CostAssumptions::new(version);
    assumptions.existing_documents = MAX_TREE_ENTRIES;
    let DocumentCreateCostWithArchive {
        cost,
        archive_credits,
    } = document_estimate(contract, name, &assumptions, version)?;
    let archive = archive_credits.ok_or_else(|| internal("no archive fee"))?;
    let estimated: u64 = (cost.processing.iter())
        .filter(|part| !part.exact)
        .map(|part| part.credits.new_values)
        .sum();
    Ok((cost.total_credits().new_values)
        .saturating_add(estimated.saturating_mul(ESTIMATED_PROCESSING_FACTOR - 1))
        .saturating_add(archive))
}

/// Drive's estimate of creating a `name` document at the largest sizes the
/// contract allows under `assumptions`.
fn document_estimate(
    contract: &DataContract,
    name: &str,
    assumptions: &CostAssumptions,
    version: &PlatformVersion,
) -> Result<DocumentCreateCostWithArchive, PlatformError> {
    let document_type = contract.document_type_for_name(name).map_err(internal)?;
    let estimate = |choices: &BTreeMap<String, FieldChoice>| {
        document_type_create_cost_with_archive(
            contract,
            document_type,
            choices,
            assumptions,
            version,
        )
        .map_err(internal)
    };
    let largest = estimate(&BTreeMap::new())?
        .cost
        .fields
        .into_iter()
        .map(|f| {
            let choice = FieldChoice {
                present: Some(true),
                length: f.max_length,
            };
            (f.path, choice)
        })
        .collect();
    estimate(&largest)
}

fn internal(e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Internal {
        detail: format!("the cost table: {e}"),
    }
}

#[cfg(all(test, feature = "fee-meter"))]
#[path = "fee_bound_tests.rs"]
mod fee_bound_tests;

#[cfg(test)]
mod tests {
    use super::super::flows::{CONTACT_REQUEST_CREDITS, DOCUMENT_10K_CREDITS, KEY_UPDATE_CREDITS};
    use super::*;

    #[test]
    fn contact_request_price_follows_the_dashpay_contract_version() {
        assert_eq!(cost_table(14).unwrap().contact_request, 139_638_280);
        assert_eq!(cost_table(15).unwrap().contact_request, 145_293_000);
    }

    fn known_versions() -> impl Iterator<Item = u32> {
        PlatformVersion::first().protocol_version..=PlatformVersion::latest().protocol_version
    }

    #[test]
    fn every_known_protocol_version_has_a_table() {
        for v in known_versions() {
            let table = cost_table(v).unwrap_or_else(|e| panic!("protocol version {v}: {e}"));
            assert_eq!(table.protocol_version, v);
            assert!(table.contact_request > 0 && table.contact_info > 0);
            assert_eq!(
                table.empty_credits,
                table.contact_request.max(table.profile_update)
            );
            assert_eq!(table.low_credits, 10 * table.empty_credits);
        }
    }

    /// The grants a write asks for (`flows.rs`) cover what the network
    /// charges for it, at every version the SDK may meet. From version 16 on a
    /// contact request and a key upgrade ask for the table's own price.
    #[test]
    fn the_grant_bounds_cover_the_table() {
        for v in known_versions() {
            let t = cost_table(v).unwrap();
            if v < 16 {
                assert!(t.contact_request <= CONTACT_REQUEST_CREDITS, "{v}: {t:?}");
                assert!(t.enable_dashpay_keys <= KEY_UPDATE_CREDITS, "{v}: {t:?}");
            }
            assert!(t.profile_update <= DOCUMENT_10K_CREDITS, "{v}: {t:?}");
            assert!(t.contact_info <= DOCUMENT_10K_CREDITS, "{v}: {t:?}");
        }
    }

    /// A version below the estimator's own is priced at its own fees: the
    /// same as the estimator's version where the fee versions agree, and
    /// following the fee version where they differ.
    #[test]
    fn a_version_below_the_estimator_is_priced_at_its_own_fees() {
        let (v13, v14) = (
            PlatformVersion::get(13).unwrap(),
            PlatformVersion::get(14).unwrap(),
        );
        let contract = load_system_data_contract(SystemDataContract::Dashpay, v13).unwrap();
        let priced = pricing_version(&contract, "profile", v13).unwrap();
        assert_eq!(priced.fee_version, v13.fee_version);
        let cost = |v: &PlatformVersion| document_cost(&contract, "contactRequest", v).unwrap();
        if v13.fee_version.storage == v14.fee_version.storage
            && v13.fee_version.processing == v14.fee_version.processing
            && v13.fee_version.signature == v14.fee_version.signature
            && v13.fee_version.hashing == v14.fee_version.hashing
        {
            assert_eq!(cost(&priced), cost(v14));
        }
        let mut dearer = priced.clone();
        dearer
            .fee_version
            .storage
            .storage_disk_usage_credit_per_byte *= 2;
        assert!(cost(&dearer) > cost(&priced));
    }

    /// Every price follows the fee version: none is a constant in disguise.
    #[test]
    fn the_table_follows_the_fee_version() {
        let v = PlatformVersion::latest();
        let contract = load_system_data_contract(SystemDataContract::Dashpay, v).unwrap();
        let base = document_cost(&contract, "profile", v).unwrap();
        let mut processing = v.clone();
        processing
            .fee_version
            .storage
            .storage_processing_credit_per_byte += 1;
        let mut storage = v.clone();
        storage
            .fee_version
            .storage
            .storage_disk_usage_credit_per_byte += 1;
        let mut signature = v.clone();
        signature
            .fee_version
            .signature
            .verify_signature_ecdsa_secp256k1 += 1_000_000;
        for changed in [processing, storage, signature] {
            assert!(document_cost(&contract, "profile", &changed).unwrap() > base);
        }
        let mut key = v.clone();
        key.fee_version.state_transition_min_fees.identity_update += 1;
        let table = |v: &PlatformVersion| compute(v).unwrap();
        assert!(table(&key).enable_dashpay_keys > table(v).enable_dashpay_keys);
    }

    /// The table prices documents at their largest: a profile with a full
    /// avatar URL costs more than the estimator's middle sizes.
    #[test]
    fn documents_are_priced_at_their_largest() {
        let v = PlatformVersion::latest();
        let contract = load_system_data_contract(SystemDataContract::Dashpay, v).unwrap();
        let document_type = contract.document_type_for_name("profile").unwrap();
        let middle = document_type_create_cost(
            &contract,
            document_type,
            &BTreeMap::new(),
            &CostAssumptions::new(v),
            v,
        )
        .unwrap()
        .total_credits()
        .new_values;
        assert!(document_cost(&contract, "profile", v).unwrap() > middle);
    }

    /// Each document price bounds Drive's estimate at any fill of the
    /// trees, a million documents of the type and far past (review Sol r1:
    /// at 1,000 documents a price fell below the estimate at 1,000,000),
    /// and at protocol version 13's fees (testnet's).
    #[test]
    fn the_document_prices_bound_the_estimate_in_full_trees() {
        for v in known_versions() {
            let network = PlatformVersion::get(v).unwrap();
            let contract = load_system_data_contract(SystemDataContract::Dashpay, network).unwrap();
            let pricing = pricing_version(&contract, "profile", network).unwrap();
            let t = cost_table(v).unwrap();
            for (name, price) in [
                ("contactRequest", t.contact_request),
                ("profile", t.profile_update),
                ("contactInfo", t.contact_info),
            ] {
                for entries in [1_000, 1_000_000, 1 << 32, MAX_TREE_ENTRIES] {
                    let mut assumptions = CostAssumptions::new(&pricing);
                    assumptions.existing_documents = entries;
                    let estimate = document_estimate(&contract, name, &assumptions, &pricing)
                        .unwrap()
                        .total_credits()
                        .new_values;
                    assert!(
                        estimate <= price,
                        "{v} {name} at {entries} entries: estimate {estimate} > price {price}"
                    );
                }
            }
        }
    }

    /// Each document price covers the dearest single insert Drive charged
    /// at protocol version 13 over 64,000 inserts into one tree (a tree
    /// rebalance, past Drive's own estimate; m4 §7 item 44).
    #[test]
    fn the_document_prices_cover_drives_measured_maxima() {
        let t = cost_table(13).unwrap();
        for (name, price, measured) in [
            ("contactRequest", t.contact_request, 103_078_900),
            ("profile", t.profile_update, 133_172_080),
            ("contactInfo", t.contact_info, 146_105_500),
        ] {
            assert!(
                price >= measured,
                "{name}: price {price} < measured {measured}"
            );
        }
    }

    /// The bytes the bounds count cover the largest transition of each kind the
    /// app signs.
    #[test]
    fn the_archived_sizes_cover_what_the_app_signs() {
        use dpp::address_funds::{AddressFundsFeeStrategyStep, AddressWitness, PlatformAddress};
        use dpp::identity::core_script::CoreScript;
        use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
        use dpp::platform_value::BinaryData;
        use dpp::serialization::PlatformSerializable;
        use dpp::state_transition::StateTransition;
        use dpp::state_transition::address_credit_withdrawal_transition::v0::AddressCreditWithdrawalTransitionV0;
        use dpp::state_transition::address_funds_transfer_transition::v0::AddressFundsTransferTransitionV0;
        use dpp::state_transition::identity_create_from_addresses_transition::v0::IdentityCreateFromAddressesTransitionV0;
        use dpp::state_transition::identity_credit_transfer_to_addresses_transition::v0::IdentityCreditTransferToAddressesTransitionV0;
        use dpp::state_transition::identity_credit_withdrawal_transition::v1::IdentityCreditWithdrawalTransitionV1;
        use dpp::state_transition::identity_topup_from_addresses_transition::v0::IdentityTopUpFromAddressesTransitionV0;
        use dpp::state_transition::identity_update_transition::v0::IdentityUpdateTransitionV0;
        use dpp::state_transition::public_key_in_creation::v0::IdentityPublicKeyInCreationV0;
        use dpp::withdrawal::Pooling;

        const INPUTS: u8 = 16;
        let signature = || BinaryData::new(vec![0xFF; 65]);
        let inputs: BTreeMap<_, _> = (0..INPUTS)
            .map(|n| (PlatformAddress::P2pkh([n; 20]), (u32::MAX, u64::MAX)))
            .collect();
        let input_witnesses = vec![
            AddressWitness::P2pkh {
                signature: signature()
            };
            usize::from(INPUTS)
        ];
        let fee_strategy = vec![AddressFundsFeeStrategyStep::DeductFromInput(u16::MAX)];
        let output = BTreeMap::from([(PlatformAddress::P2pqkh([1; 32]), u64::MAX)]);
        let output_script = CoreScript::new_p2pkh([0xFF; 20]);
        let keys: Vec<_> = (super::super::keys_policy::registration_specs().iter())
            .map(|spec| {
                IdentityPublicKeyInCreationV0 {
                    id: u32::MAX,
                    purpose: spec.purpose,
                    security_level: spec.security_level,
                    contract_bounds: Some(ContractBounds::SingleContractDocumentType {
                        id: [0xFF; 32].into(),
                        document_type_name: "contactRequest".into(),
                    }),
                    data: BinaryData::new(vec![2; 33]),
                    signature: signature(),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        let made = keys.len();
        let addresses: [StateTransition; 4] = [
            AddressFundsTransferTransitionV0 {
                inputs: inputs.clone(),
                outputs: output.clone(),
                fee_strategy: fee_strategy.clone(),
                user_fee_increase: u16::MAX,
                input_witnesses: input_witnesses.clone(),
            }
            .into(),
            AddressCreditWithdrawalTransitionV0 {
                inputs: inputs.clone(),
                output: None,
                fee_strategy: fee_strategy.clone(),
                core_fee_per_byte: u32::MAX,
                pooling: Pooling::Never,
                output_script: output_script.clone(),
                user_fee_increase: u16::MAX,
                input_witnesses: input_witnesses.clone(),
            }
            .into(),
            IdentityTopUpFromAddressesTransitionV0 {
                inputs: inputs.clone(),
                output: None,
                identity_id: [0xFF; 32].into(),
                fee_strategy: fee_strategy.clone(),
                user_fee_increase: u16::MAX,
                input_witnesses: input_witnesses.clone(),
            }
            .into(),
            IdentityCreateFromAddressesTransitionV0 {
                public_keys: keys.clone(),
                inputs,
                output: None,
                fee_strategy,
                user_fee_increase: u16::MAX,
                input_witnesses,
            }
            .into(),
        ];
        let identities: [StateTransition; 3] = [
            IdentityCreditWithdrawalTransitionV1 {
                identity_id: [0xFF; 32].into(),
                amount: u64::MAX,
                core_fee_per_byte: u32::MAX,
                pooling: Pooling::Never,
                output_script: Some(output_script),
                nonce: u64::MAX,
                user_fee_increase: u16::MAX,
                signature_public_key_id: u32::MAX,
                signature: signature(),
            }
            .into(),
            IdentityCreditTransferToAddressesTransitionV0 {
                identity_id: [0xFF; 32].into(),
                recipient_addresses: output,
                nonce: u64::MAX,
                user_fee_increase: u16::MAX,
                signature_public_key_id: u32::MAX,
                signature: signature(),
            }
            .into(),
            IdentityUpdateTransitionV0 {
                identity_id: [0xFF; 32].into(),
                revision: u64::MAX,
                nonce: u64::MAX,
                add_public_keys: keys,
                disable_public_keys: vec![u32::MAX; 2 * made],
                user_fee_increase: u16::MAX,
                signature_public_key_id: u32::MAX,
                signature: signature(),
            }
            .into(),
        ];
        let keyed = |t: &StateTransition| match t {
            StateTransition::IdentityCreateFromAddresses(_)
            | StateTransition::IdentityUpdate(_) => NEW_KEY_BYTES * made as u64,
            _ => 0,
        };
        let inputs = u64::from(INPUTS) * INPUT_BYTES;
        for (all, inputs) in [(&addresses[..], inputs), (&identities[..], 0)] {
            for t in all {
                let bytes = t.serialize_to_bytes().unwrap().len() as u64;
                let counted = TRANSITION_BYTES + inputs + keyed(t);
                assert!(bytes <= counted, "{}: {bytes} > {counted}", t.name());
            }
        }
    }

    /// Every bound grows by the charge for keeping its bytes at the version that
    /// brings it, and by nothing before.
    #[test]
    fn the_bounds_hold_the_archive_charge_from_version_16() {
        let v = |n| PlatformVersion::get(n).unwrap();
        assert_eq!(archived(1_000, v(15)), 0);
        assert_eq!(archived(1_000, v(16)), 6_750_000);
        let mut free = v(16).clone();
        free.dpp.methods.archive_fee = None;
        let input = archived(INPUT_BYTES, v(16));
        let base = |keys| transition_archived(keys, v(16));
        for (with, without, keys) in [
            (
                transfer_metered_bound(v(16)),
                transfer_metered_bound(&free),
                0,
            ),
            (top_up_metered_bound(v(16)), top_up_metered_bound(&free), 0),
            (
                create_metered_bound(v(16), 6),
                create_metered_bound(&free, 6),
                6,
            ),
        ] {
            assert_eq!(with, (without.0 + base(keys), without.1 + input));
        }
        assert_eq!(
            transfer_to_address_metered_bound(v(16)),
            transfer_to_address_metered_bound(&free) + base(0)
        );
        assert!(
            withdrawal_metered_bound(v(16)).unwrap()
                >= withdrawal_metered_bound(&free).unwrap() + base(0)
        );
        let (with, without) = (compute(v(16)).unwrap(), compute(&free).unwrap());
        assert!(with.contact_request > without.contact_request);
        assert!(with.profile_update > without.profile_update);
        assert!(with.contact_info > without.contact_info);
    }

    /// Only the estimated processing is doubled: the storage and the
    /// exact processing parts are Drive's own figures (module doc).
    #[test]
    fn only_the_estimated_processing_is_doubled() {
        for v in known_versions() {
            let network = PlatformVersion::get(v).unwrap();
            let contract = load_system_data_contract(SystemDataContract::Dashpay, network).unwrap();
            let pricing = pricing_version(&contract, "profile", network).unwrap();
            let mut assumptions = CostAssumptions::new(&pricing);
            assumptions.existing_documents = MAX_TREE_ENTRIES;
            for name in ["contactRequest", "profile", "contactInfo"] {
                let cost = document_estimate(&contract, name, &assumptions, &pricing).unwrap();
                let (exact, estimated): (Vec<_>, Vec<_>) =
                    cost.cost.processing.iter().partition(|part| part.exact);
                assert!(!exact.is_empty() && !estimated.is_empty(), "{v} {name}");
                let estimated: u64 = estimated.iter().map(|part| part.credits.new_values).sum();
                assert_eq!(
                    document_cost(&contract, name, &pricing).unwrap(),
                    cost.total_credits().new_values + estimated,
                    "{v} {name}"
                );
            }
        }
    }

    #[test]
    fn levels_follow_android() {
        let t = cost_table(PlatformVersion::latest().protocol_version).unwrap();
        assert_eq!(credit_level(t.empty_credits - 1, &t), CreditLevel::Empty);
        assert_eq!(credit_level(t.empty_credits, &t), CreditLevel::Low);
        assert_eq!(credit_level(t.low_credits, &t), CreditLevel::Low);
        assert_eq!(credit_level(t.low_credits + 1, &t), CreditLevel::Ok);
    }

    #[test]
    fn the_top_up_minimum_covers_the_network_floor() {
        for v in known_versions() {
            let t = cost_table(v).unwrap();
            assert!(t.top_up_min_duffs >= TOP_UP_MIN_DUFFS);
            assert!(t.top_up_min_duffs * t.credits_per_duff >= t.top_up_fee);
        }
    }
}
