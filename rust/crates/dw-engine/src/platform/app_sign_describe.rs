//! Plain-language description and complete decoded field extraction for
//! `dashpay://sign` state transitions (DIP pasta-app-connect, "Transition
//! Signing" #5).
//!
//! Every identity-signed `StateTransition` variant is described in plain words
//! along with structured fields, key/batch items, explicit warnings (MASTER
//! key, non-zero `userFeeIncrease`, funds/token movement, partial description),
//! and the full decoded JSON so nothing is ever hidden behind a summary line.

use std::collections::BTreeMap;

use dpp::data_contract::DataContract;
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::data_contract::document_type::accessors::DocumentTypeV0Getters;
use dpp::data_contract::document_type::array::ArrayItemType;
use dpp::data_contract::document_type::DocumentPropertyType;
use dpp::document::Document;
use dpp::data_contract::accessors::v1::DataContractV1Getters;
use dpp::data_contract::associated_token::token_configuration::accessors::v0::TokenConfigurationV0Getters;
use dpp::data_contract::associated_token::token_configuration_convention::accessors::v0::TokenConfigurationConventionV0Getters;
use dpp::data_contract::associated_token::token_configuration_localization::accessors::v0::TokenConfigurationLocalizationV0Getters;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::accessors::v1::IdentityPublicKeyGettersV1;
use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
use dpp::identity::{Identity, IdentityPublicKey, KeyID, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::Value;
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::state_transition::StateTransition;
use dpp::state_transition::batch_transition::accessors::DocumentsBatchTransitionAccessorsV0;
use dpp::state_transition::batch_transition::batched_transition::BatchedTransitionRef;
use dpp::state_transition::batch_transition::batched_transition::share_transition::{ShareTransition, ShareTransitionV0Methods};
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v0::v0_methods::DocumentBaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v1::v1_methods::DocumentBaseTransitionV1Methods;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v2::v2_methods::DocumentBaseTransitionV2Methods;
use dpp::state_transition::batch_transition::batched_transition::document_create_transition::v0::v0_methods::DocumentCreateTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::DocumentBaseTransition;
use dpp::state_transition::batch_transition::batched_transition::document_purchase_transition::v0::v0_methods::DocumentPurchaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_replace_transition::v0::v0_methods::DocumentReplaceTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_transfer_transition::v0::v0_methods::DocumentTransferTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_transition::{
    DocumentTransition, DocumentTransitionV0Methods,
};
use dpp::state_transition::batch_transition::batched_transition::document_update_price_transition::v0::v0_methods::DocumentUpdatePriceTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_base_transition::v0::v0_methods::TokenBaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransitionV0Methods;
use dpp::state_transition::contract_fee_claim_transition::accessors::ContractFeeClaimTransitionAccessorsV0;
use dpp::state_transition::contract_user_moderation_transition::accessors::ContractUserModerationTransitionAccessorsV0;
use dpp::state_transition::data_contract_create_transition::accessors::DataContractCreateTransitionAccessorsV0;
use dpp::state_transition::data_contract_update_transition::accessors::DataContractUpdateTransitionAccessorsV0;
use dpp::state_transition::identity_credit_transfer_to_addresses_transition::accessors::IdentityCreditTransferToAddressesTransitionAccessorsV0;
use dpp::state_transition::identity_credit_transfer_transition::accessors::IdentityCreditTransferTransitionAccessorsV0;
use dpp::state_transition::identity_credit_withdrawal_transition::accessors::IdentityCreditWithdrawalTransitionAccessorsV0;
use dpp::state_transition::identity_key_limits_update_transition::accessors::IdentityKeyLimitsUpdateTransitionAccessorsV0;
use dpp::state_transition::identity_update_transition::accessors::IdentityUpdateTransitionAccessorsV0;
use dpp::state_transition::masternode_vote_transition::accessors::MasternodeVoteTransitionAccessorsV0;
use dpp::state_transition::public_key_in_creation::IdentityPublicKeyInCreation;
use dpp::state_transition::public_key_in_creation::accessors::{
    IdentityPublicKeyInCreationV0Getters, IdentityPublicKeyInCreationV1Getters,
};
use dpp::state_transition::shield_from_identity_transition::accessors::ShieldFromIdentityTransitionAccessorsV0;
use dpp::system_data_contracts::{dashpay_contract, dpns_contract};
use dw_uri::text::mark_unseen;
use serde::{Deserialize, Serialize};

use super::{app_sign_system, app_sign_tokens};
use crate::DashNetwork;

/// High-visibility warning flags rendered on the approval sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignWarning {
    /// Uses or modifies a MASTER key (can take over or disable all keys on the
    /// identity).
    MasterKey,
    /// Non-zero `userFeeIncrease` multiplier on processing fees.
    FeeIncrease,
    /// Moves, sells or redirects something of value: credits, tokens, a
    /// username, or where payments to it go.
    MovesFunds,
    /// Some fields or transition semantics are shown via the full decoded
    /// fields view rather than plain-language rows alone.
    PartialDescription,
}

/// One labeled detail row on the approval sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignField {
    pub label: String,
    pub value: String,
    pub mono: bool,
}

/// One structured item inside a batch or identity update (key added, key
/// disabled, document action, token action).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignItem {
    pub heading: String,
    pub fields: Vec<SignField>,
    pub warning: Option<String>,
}

/// Complete description produced for an unsigned identity-signed transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransitionDescription {
    pub kind: String,
    pub summary: String,
    pub summary_amount: Option<String>,
    pub warnings: Vec<SignWarning>,
    pub fields: Vec<SignField>,
    pub items: Vec<SignItem>,
    pub raw_fields_json: String,
    pub description_complete: bool,
    pub user_fee_increase: u16,
}

pub(crate) fn b58(id: &Identifier) -> String {
    id.to_string(Encoding::Base58)
}

pub(super) fn field(label: impl Into<String>, value: impl Into<String>, mono: bool) -> SignField {
    SignField {
        label: label.into(),
        value: value.into(),
        mono,
    }
}

pub(crate) fn format_credits_dash(credits: u64) -> String {
    const CREDITS_PER_DASH: u64 = 100_000_000_000;
    let whole = credits / CREDITS_PER_DASH;
    let frac = credits % CREDITS_PER_DASH;
    if frac == 0 {
        format!("{whole} DASH")
    } else {
        let frac_str = format!("{frac:011}");
        let trimmed = frac_str.trim_end_matches('0');
        format!("{whole}.{trimmed} DASH")
    }
}

/// Formats credits as DASH (1 DASH = 100,000,000,000 credits = 1e11 credits)
/// alongside the exact raw credit count so nothing is rounded away.
pub(super) fn format_credits(credits: u64) -> String {
    format!("{} ({credits} credits)", format_credits_dash(credits))
}

/// A token's name in quotes, as its contract gives it. `token_meta` shows a
/// name that holds a quotation mark as base units.
pub(super) fn quoted(name: &str) -> String {
    format!("“{name}”")
}

pub(super) fn format_token_amount(
    amount: u64,
    token_name: Option<&str>,
    decimals: Option<u8>,
) -> String {
    let formatted = match decimals {
        Some(0) | None => amount.to_string(),
        Some(d) if d <= 18 => {
            let scale = 10u128.pow(u32::from(d));
            let val = u128::from(amount);
            let whole = val / scale;
            let frac = val % scale;
            if frac == 0 {
                whole.to_string()
            } else {
                let width = usize::from(d);
                let frac_str = format!("{frac:0width$}");
                format!("{whole}.{}", frac_str.trim_end_matches('0'))
            }
        }
        Some(_) => amount.to_string(),
    };
    match token_name {
        Some(name) => format!("{formatted} {} ({amount} base units)", quoted(name)),
        None => format!("{amount} base units"),
    }
}

fn token_meta(
    contracts: &BTreeMap<Identifier, DataContract>,
    contract_id: &Identifier,
    position: u16,
) -> (Option<String>, Option<u8>) {
    let Some(contract) = contracts.get(contract_id) else {
        return (None, None);
    };
    let Some(cfg) = contract.tokens().get(&position) else {
        return (None, None);
    };
    let conv = cfg.conventions();
    let decimals = conv.decimals();
    let name = conv
        .localizations()
        .get("en")
        .or_else(|| conv.localizations().values().next())
        .and_then(|loc| dw_uri::text::quotable_name(loc.singular_form()));
    (name, Some(decimals))
}

/// The name of a document type or an index, with a sign for what can't be
/// shown and for a cut.
fn clean_doc_type(raw: &str) -> String {
    let (name, _) = mark_unseen(raw);
    let mut shown: String = name
        .chars()
        .take(dw_uri::text::MAX_UNTRUSTED_TEXT_CHARS)
        .collect();
    if shown.len() < name.len() {
        shown.push('…');
    }
    let sign = |c: char| c.is_whitespace() || c == '\u{FFFD}';
    match shown.trim_matches(sign).is_empty() {
        true => "(invalid)".to_owned(),
        false => shown,
    }
}

/// The rows of a text the request carries: `limit` characters of it, a sign
/// for each control, and a row that says how much is shown where it is longer.
/// `false` when not all of it is.
pub(super) fn text_rows(
    label: &str,
    raw: &str,
    limit: usize,
    mono: bool,
) -> (Vec<SignField>, bool) {
    let (text, unseen) = mark_unseen(raw);
    let total = text.chars().count();
    let count = total.min(limit);
    let mut rows = vec![field(
        label,
        text.chars().take(limit).collect::<String>(),
        mono,
    )];
    if count < total {
        rows.push(field(
            "Characters shown",
            format!("{count} of {total}"),
            false,
        ));
    }
    (rows, count == total && !unseen)
}

pub(crate) fn purpose_name(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::AUTHENTICATION => "AUTHENTICATION",
        Purpose::ENCRYPTION => "ENCRYPTION",
        Purpose::DECRYPTION => "DECRYPTION",
        Purpose::TRANSFER => "TRANSFER",
        Purpose::SYSTEM => "SYSTEM",
        Purpose::VOTING => "VOTING",
        Purpose::OWNER => "OWNER",
    }
}

pub(crate) fn level_name(level: SecurityLevel) -> &'static str {
    match level {
        SecurityLevel::MASTER => "MASTER",
        SecurityLevel::CRITICAL => "CRITICAL",
        SecurityLevel::HIGH => "HIGH",
        SecurityLevel::MEDIUM => "MEDIUM",
    }
}

pub(crate) fn key_type_name(kt: KeyType) -> &'static str {
    match kt {
        KeyType::ECDSA_SECP256K1 => "ECDSA_SECP256K1",
        KeyType::BLS12_381 => "BLS12_381",
        KeyType::ECDSA_HASH160 => "ECDSA_HASH160",
        KeyType::BIP13_SCRIPT_HASH => "BIP13_SCRIPT_HASH",
        KeyType::EDDSA_25519_HASH160 => "EDDSA_25519_HASH160",
        KeyType::ML_DSA_44 => "ML_DSA_44",
        KeyType::ML_DSA_65 => "ML_DSA_65",
        KeyType::ML_DSA_65_HASH256 => "ML_DSA_65_HASH256",
        KeyType::ML_DSA_65_ECDSA_P384 => "ML_DSA_65_ECDSA_P384",
        KeyType::ML_DSA_65_ECDSA_P384_HASH256 => "ML_DSA_65_ECDSA_P384_HASH256",
        KeyType::SLH_DSA_SHA2_128S => "SLH_DSA_SHA2_128S",
        KeyType::ECDSA_P384 => "ECDSA_P384",
        KeyType::ML_KEM_768 => "ML_KEM_768",
        KeyType::ML_KEM_1024 => "ML_KEM_1024",
        KeyType::ML_KEM_768_ECDH_P384 => "ML_KEM_768_ECDH_P384",
    }
}

fn format_bounds(bounds: Option<&ContractBounds>) -> String {
    match bounds {
        None => "Unbounded (all contracts)".into(),
        Some(ContractBounds::SingleContract { id }) => format!("Contract {}", b58(id)),
        Some(ContractBounds::SingleContractDocumentType {
            id,
            document_type_name,
        }) => format!(
            "Document type {} in contract {}",
            clean_doc_type(document_type_name),
            b58(id)
        ),
        Some(ContractBounds::ContractGroup { id }) => format!("Contract group {}", b58(id)),
    }
}

/// What a key can do with the user's balance, usernames, DashPay profile,
/// contacts or tokens, after "a key that can "; `None` for one that reaches
/// none of them. A MASTER key signs none of this itself.
fn key_can(
    purpose: Purpose,
    level: SecurityLevel,
    bounds: Option<&ContractBounds>,
) -> Option<&'static str> {
    let Some(bounds) = bounds else {
        // These documents take a HIGH key, and a token action a CRITICAL one.
        return match (purpose, level) {
            (Purpose::AUTHENTICATION, SecurityLevel::CRITICAL) => Some(
                "spend your DashPay balance, change your DashPay profile and the addresses people pay you at, sell or give away your usernames, send your tokens, and act as you in other apps",
            ),
            (Purpose::AUTHENTICATION, SecurityLevel::HIGH) => Some(
                "spend your DashPay balance, change your DashPay profile and the addresses people pay you at, sell or give away your usernames, and act as you in other apps",
            ),
            _ => None,
        };
    };
    system_key(purpose, bounds)
}

/// [`key_can`] for a key with bounds. A contract joins a group only in the
/// transition that creates it, so no group holds the DashPay or DPNS contract.
fn system_key(purpose: Purpose, bounds: &ContractBounds) -> Option<&'static str> {
    let (id, doc_type) = match bounds {
        ContractBounds::SingleContract { id } => (id, None),
        ContractBounds::SingleContractDocumentType {
            id,
            document_type_name,
        } => (id, Some(document_type_name.as_str())),
        ContractBounds::ContractGroup { .. } => return None,
    };
    if *id == dashpay_contract::ID {
        Some(match (purpose, doc_type) {
            (Purpose::AUTHENTICATION, None | Some("profile")) => {
                "change your DashPay profile and the addresses people pay you at"
            }
            (Purpose::AUTHENTICATION, Some(_)) => "act on your DashPay contacts as you",
            _ => "read what your DashPay contacts share with you",
        })
    } else if *id == dpns_contract::ID {
        Some("register usernames, or sell or give away yours")
    } else {
        None
    }
}

fn describe_key_in_creation(k: &IdentityPublicKeyInCreation) -> SignItem {
    let mut fields = vec![
        field("Key ID", k.id().to_string(), true),
        field("Purpose", purpose_name(k.purpose()), true),
        field("Security level", level_name(k.security_level()), true),
        field("Key type", key_type_name(k.key_type()), true),
        field("Bounds", format_bounds(k.contract_bounds()), true),
        field(
            "Budget",
            k.total_budget()
                .map(format_credits)
                .unwrap_or_else(|| "No limit".into()),
            false,
        ),
        field(
            "Expires at (ms)",
            k.expires_at()
                .map(|t| t.to_string())
                .unwrap_or_else(|| "No expiry".into()),
            true,
        ),
        field("Read-only", if k.read_only() { "Yes" } else { "No" }, false),
    ];
    if !k.signature().is_empty() {
        fields.push(field("Proof of possession", "Included", false));
    }
    let warning = if k.security_level() == SecurityLevel::MASTER {
        Some("Adds a MASTER key with full control over this identity.".into())
    } else if let Some(does) = key_can(k.purpose(), k.security_level(), k.contract_bounds()) {
        Some(format!("Adds a key that can {does}."))
    } else if k.purpose() == Purpose::TRANSFER {
        Some("Adds a TRANSFER key that can transfer or withdraw credits from this identity, and send your tokens.".into())
    } else {
        None
    };
    SignItem {
        heading: format!("Add key #{}", k.id()),
        fields,
        warning,
    }
}

/// One of the identity's own keys as it is now; the warning is what
/// changing it means, by its level and bounds.
fn describe_held_key(
    heading: String,
    key_id: KeyID,
    identity: &Identity,
    warn: impl Fn(&IdentityPublicKey) -> Option<String>,
) -> SignItem {
    let existing = identity.public_keys().get(&key_id);
    let mut fields = vec![field("Key ID", key_id.to_string(), true)];
    let mut warning = None;
    if let Some(k) = existing {
        fields.push(field("Purpose", purpose_name(k.purpose()), true));
        fields.push(field(
            "Security level",
            level_name(k.security_level()),
            true,
        ));
        fields.push(field("Key type", key_type_name(k.key_type()), true));
        fields.push(field("Bounds", format_bounds(k.contract_bounds()), true));
        if let Some(budget) = k.total_budget() {
            fields.push(field("Budget", format_credits(budget), false));
        }
        if let Some(exp) = k.expires_at() {
            fields.push(field("Expires at (ms)", exp.to_string(), true));
        }
        warning = warn(k);
    } else {
        fields.push(field(
            "Status",
            "Not found on current identity snapshot",
            false,
        ));
    }
    SignItem {
        heading,
        fields,
        warning,
    }
}

fn describe_disabled_key(key_id: KeyID, identity: &Identity) -> SignItem {
    describe_held_key(format!("Disable key #{key_id}"), key_id, identity, |k| {
        (k.security_level() == SecurityLevel::MASTER)
            .then(|| "Disables a MASTER key on this identity.".into())
    })
}

fn is_identifier_type(t: &DocumentPropertyType) -> bool {
    match t {
        DocumentPropertyType::Identifier | DocumentPropertyType::IdentifierWithReference(_) => true,
        DocumentPropertyType::Array(ArrayItemType::Identifier) => true,
        DocumentPropertyType::TypedArray(a) => is_identifier_type(&a.item_type),
        _ => false,
    }
}

/// One document property's value in plain words: text as written, ids
/// (by the contract's schema) in base58, other bytes in hex. An array keeps
/// its brackets and quotes its text, so `["a, b"]` never reads as `["a", "b"]`.
pub(crate) fn document_value_text(value: &Value, as_id: bool) -> String {
    match value {
        Value::Text(text) => mark_unseen(text).0,
        Value::Identifier(bytes) | Value::Bytes32(bytes) if as_id => b58(&Identifier::new(*bytes)),
        Value::Bytes(bytes) if as_id && bytes.len() == 32 => {
            Identifier::from_bytes(bytes).map_or_else(|_| hex::encode(bytes), |id| b58(&id))
        }
        Value::Identifier(bytes) | Value::Bytes32(bytes) => hex::encode(bytes),
        Value::Bytes20(bytes) => hex::encode(bytes),
        Value::Bytes36(bytes) => hex::encode(bytes),
        Value::Bytes(bytes) => hex::encode(bytes),
        Value::Array(items) => {
            let shown: Vec<String> = items
                .iter()
                .map(|item| match item {
                    Value::Text(text) => {
                        serde_json::to_string(&mark_unseen(text).0).unwrap_or_default()
                    }
                    other => document_value_text(other, as_id),
                })
                .collect();
            format!("[{}]", shown.join(", "))
        }
        other => {
            let raw = serde_json::to_string(other).unwrap_or_else(|_| format!("{other:?}"));
            mark_unseen(&raw).0
        }
    }
}

/// A document create's or replace's own properties, one row each, so the
/// sheet shows what will be written rather than only the raw fields.
fn document_data_fields(
    contracts: &BTreeMap<Identifier, DataContract>,
    base: &DocumentBaseTransition,
    data: &BTreeMap<String, Value>,
    network: DashNetwork,
) -> Vec<SignField> {
    let core = network.core_network();
    let properties = contracts
        .get(&base.data_contract_id())
        .and_then(|c| c.document_type_for_name(base.document_type_name()).ok())
        .map(|dt| dt.flattened_properties().clone())
        .unwrap_or_default();
    data.iter()
        .map(|(name, value)| {
            if let Some(address) = app_sign_system::profile_address(
                &base.data_contract_id(),
                base.document_type_name(),
                name,
                value,
                core,
            ) {
                return field(clean_doc_type(name), address, true);
            }
            let as_id = properties
                .get(name)
                .is_some_and(|p| is_identifier_type(&p.property_type));
            let mono = !matches!(value, Value::Text(_));
            field(
                clean_doc_type(name),
                document_value_text(value, as_id),
                mono,
            )
        })
        .collect()
}

fn raw_json(st: &StateTransition) -> (String, bool) {
    // Format the decoded StateTransition into human-readable JSON (falling back
    // to structured Debug if JSON conversion is unavailable for any variant).
    let text = serde_json::to_string_pretty(st).unwrap_or_else(|_| format!("{st:#?}"));
    let text = dw_uri::text::escape_unseen(&text);
    const MAX_RAW_CHARS: usize = 262_144;
    if text.len() > MAX_RAW_CHARS {
        let mut end = MAX_RAW_CHARS;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        (format!("{}\n… (truncated)", &text[..end]), true)
    } else {
        (text, false)
    }
}

fn network_core_address(network: DashNetwork, script_bytes: &[u8]) -> String {
    let script = dashcore::ScriptBuf::from_bytes(script_bytes.to_vec());
    dashcore::Address::from_script(&script, network.core_network())
        .map(|a| a.to_string())
        .unwrap_or_else(|_| format!("script:{}", hex::encode(script_bytes)))
}

/// Builds a complete plain-language + decoded-fields description of `st`.
pub(crate) fn describe_transition(
    st: &StateTransition,
    identity: &Identity,
    signing_key: &IdentityPublicKey,
    contracts: &BTreeMap<Identifier, DataContract>,
    documents: &BTreeMap<Identifier, Document>,
    network: DashNetwork,
) -> TransitionDescription {
    let mut warnings = Vec::new();
    let mut fields = Vec::new();
    let mut items = Vec::new();
    let mut description_complete = true;

    let user_fee_increase = st.user_fee_increase();
    if signing_key.security_level() == SecurityLevel::MASTER {
        warnings.push(SignWarning::MasterKey);
    }
    if user_fee_increase > 0 {
        warnings.push(SignWarning::FeeIncrease);
    }

    let (kind, summary, summary_amount) = match st {
        StateTransition::IdentityCreditTransfer(t) => {
            warnings.push(SignWarning::MovesFunds);
            let recipient = b58(&t.recipient_id());
            let amount = format_credits(t.amount());
            fields.push(field("Recipient identity", &recipient, true));
            fields.push(field("Amount", &amount, false));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            (
                "identity_credit_transfer".to_owned(),
                format!("Transfer {amount} to identity {recipient}"),
                Some(format_credits_dash(t.amount())),
            )
        }
        StateTransition::IdentityCreditWithdrawal(t) => {
            warnings.push(SignWarning::MovesFunds);
            let amount = format_credits(t.amount());
            let dest = t
                .output_script()
                .map(|s| network_core_address(network, s.as_bytes()))
                .unwrap_or_else(|| "Registered payout address".into());
            fields.push(field("Destination address", &dest, true));
            fields.push(field("Amount", &amount, false));
            fields.push(field(
                "Core fee per byte",
                t.core_fee_per_byte().to_string(),
                true,
            ));
            fields.push(field("Pooling", format!("{:?}", t.pooling()), false));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            (
                "identity_credit_withdrawal".to_owned(),
                format!("Withdraw {amount} to {dest}"),
                Some(format_credits_dash(t.amount())),
            )
        }
        StateTransition::IdentityCreditTransferToAddresses(t) => {
            warnings.push(SignWarning::MovesFunds);
            let mut total: u64 = 0;
            for (addr, credits) in t.recipient_addresses() {
                total = total.saturating_add(*credits);
                let addr_str = addr.to_bech32m_string(network.core_network());
                items.push(SignItem {
                    heading: format!("Pay {addr_str}"),
                    fields: vec![
                        field("Platform address", addr_str, true),
                        field("Amount", format_credits(*credits), false),
                    ],
                    warning: None,
                });
            }
            let total_fmt = format_credits(total);
            fields.push(field("Total amount", &total_fmt, false));
            fields.push(field(
                "Recipients",
                t.recipient_addresses().len().to_string(),
                false,
            ));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            (
                "identity_credit_transfer_to_addresses".to_owned(),
                format!(
                    "Transfer {total_fmt} to {} Platform address(es)",
                    t.recipient_addresses().len()
                ),
                Some(format_credits_dash(total)),
            )
        }
        StateTransition::IdentityUpdate(t) => {
            if !warnings.contains(&SignWarning::MasterKey) {
                warnings.push(SignWarning::MasterKey);
            }
            fields.push(field("New revision", t.revision().to_string(), true));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            fields.push(field(
                "Keys to add",
                t.public_keys_to_add().len().to_string(),
                false,
            ));
            fields.push(field(
                "Keys to disable",
                t.public_key_ids_to_disable().len().to_string(),
                false,
            ));
            for key in t.public_keys_to_add() {
                items.push(describe_key_in_creation(key));
            }
            for &key_id in t.public_key_ids_to_disable() {
                items.push(describe_disabled_key(key_id, identity));
            }
            (
                "identity_update".to_owned(),
                format!(
                    "Update identity: add {} key(s), disable {} key(s)",
                    t.public_keys_to_add().len(),
                    t.public_key_ids_to_disable().len()
                ),
                None,
            )
        }
        StateTransition::IdentityKeyLimitsUpdate(t) => {
            if !warnings.contains(&SignWarning::MasterKey) {
                warnings.push(SignWarning::MasterKey);
            }
            fields.push(field("Target key ID", t.key_id().to_string(), true));
            fields.push(field(
                "New budget",
                t.total_budget()
                    .map(format_credits)
                    .unwrap_or_else(|| "Unchanged".into()),
                false,
            ));
            fields.push(field(
                "New expiry (ms)",
                t.expires_at()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "Unchanged".into()),
                true,
            ));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            // New limits can bring back a key that expired or spent its budget.
            items.push(describe_held_key(
                format!("Key #{} now", t.key_id()),
                t.key_id(),
                identity,
                |k| {
                    let does = key_can(k.purpose(), k.security_level(), k.contract_bounds())?;
                    Some(format!("This key can {does}."))
                },
            ));
            (
                "identity_key_limits_update".to_owned(),
                format!("Update limits for key #{}", t.key_id()),
                None,
            )
        }
        StateTransition::DataContractCreate(t) => {
            description_complete = false;
            let contract = t.data_contract();
            let contract_id = b58(&contract.id());
            fields.push(field("Contract ID", &contract_id, true));
            fields.push(field(
                "Identity nonce",
                t.identity_nonce().to_string(),
                true,
            ));
            (
                "data_contract_create".to_owned(),
                format!("Create data contract {contract_id}"),
                None,
            )
        }
        StateTransition::DataContractUpdate(t) => {
            description_complete = false;
            let contract = t.data_contract();
            let contract_id = b58(&contract.id());
            fields.push(field("Contract ID", &contract_id, true));
            fields.push(field("New version", contract.version().to_string(), true));
            fields.push(field(
                "Identity nonce",
                t.identity_contract_nonce().to_string(),
                true,
            ));
            (
                "data_contract_update".to_owned(),
                format!(
                    "Update data contract {contract_id} to version {}",
                    contract.version()
                ),
                None,
            )
        }
        StateTransition::Batch(batch) => {
            let count = batch.transitions_len();
            let mut single_summary_amount: Option<String> = None;
            fields.push(field("Actions in batch", count.to_string(), false));
            for (idx, member) in batch.transitions_iter().enumerate() {
                match member {
                    BatchedTransitionRef::Document(doc) => {
                        let base = doc.base();
                        let contract_id = b58(&base.data_contract_id());
                        let doc_type = clean_doc_type(base.document_type_name());
                        let doc_id = b58(&base.id());
                        let mut mfields = vec![
                            field("Contract ID", contract_id, true),
                            field("Document type", &doc_type, true),
                            field("Document ID", doc_id, true),
                            field(
                                "Contract nonce",
                                base.identity_contract_nonce().to_string(),
                                true,
                            ),
                        ];
                        if let Some(payment) = base.token_payment_info_ref().as_ref() {
                            warnings.push(SignWarning::MovesFunds);
                            description_complete = false;
                            mfields.push(field("Token payment", format!("{payment:?}"), true));
                        }
                        if let Some(fee) = base.action_fee_agreement() {
                            warnings.push(SignWarning::MovesFunds);
                            description_complete = false;
                            mfields.push(field("Action fee agreement", format!("{fee:?}"), true));
                        }
                        let mut item_warning = None;
                        let mut deposit = String::new();
                        let action = match doc {
                            DocumentTransition::Create(create) => {
                                description_complete = false;
                                if let Some((index_name, credits)) =
                                    create.prefunded_voting_balance()
                                {
                                    warnings.push(SignWarning::MovesFunds);
                                    let paid = format_credits(*credits);
                                    if count == 1 {
                                        single_summary_amount = Some(format_credits_dash(*credits));
                                    }
                                    mfields.push(field("Contest deposit", &paid, false));
                                    mfields.push(field(
                                        "Contested index",
                                        clean_doc_type(index_name),
                                        true,
                                    ));
                                    item_warning = Some(format!(
                                        "Pays a {paid} contest deposit from this identity's credits. It is not refunded."
                                    ));
                                    deposit = format!(" with a {paid} contest deposit");
                                }
                                mfields.extend(document_data_fields(
                                    contracts,
                                    base,
                                    create.data(),
                                    network.clone(),
                                ));
                                format!("Create {doc_type} document")
                            }
                            DocumentTransition::Replace(replace) => {
                                description_complete = false;
                                mfields.extend(document_data_fields(
                                    contracts,
                                    base,
                                    replace.data(),
                                    network.clone(),
                                ));
                                format!("Replace {doc_type} document")
                            }
                            DocumentTransition::Delete(_) => format!("Delete {doc_type} document"),
                            DocumentTransition::Erase(_) => format!("Erase {doc_type} document"),
                            DocumentTransition::IndexOnlyDelete(_) => {
                                description_complete = false;
                                format!("Delete {doc_type} index-only document")
                            }
                            DocumentTransition::Transfer(tr) => {
                                let recipient = tr.recipient_owner_id();
                                mfields.push(field("Recipient identity", b58(&recipient), true));
                                if recipient == identity.id() {
                                    format!("Take {doc_type} document off sale")
                                } else {
                                    warnings.push(SignWarning::MovesFunds);
                                    format!("Transfer {doc_type} document")
                                }
                            }
                            DocumentTransition::UpdatePrice(up) => {
                                warnings.push(SignWarning::MovesFunds);
                                if count == 1 {
                                    single_summary_amount = Some(format_credits_dash(up.price()));
                                }
                                let price = format_credits(up.price());
                                item_warning =
                                    Some("Anyone can buy it from you at this price.".to_owned());
                                mfields.push(field("Price", &price, false));
                                format!("List {doc_type} document for sale for {price}")
                            }
                            DocumentTransition::Purchase(p) => {
                                warnings.push(SignWarning::MovesFunds);
                                mfields.push(field("Price", format_credits(p.price()), false));
                                format!("Purchase {doc_type} document")
                            }
                        };
                        let action = match app_sign_system::describe(
                            doc,
                            identity.id(),
                            documents.get(&base.id()),
                            network.core_network(),
                        ) {
                            None => action,
                            Some(system) => {
                                if system.moves_value {
                                    warnings.push(SignWarning::MovesFunds);
                                }
                                description_complete &= system.described;
                                item_warning = system.warning.or(item_warning);
                                if count == 1 && system.amount.is_some() {
                                    single_summary_amount = system.amount;
                                }
                                system.heading
                            }
                        };
                        items.push(SignItem {
                            heading: format!("#{}: {action}{deposit}", idx + 1),
                            fields: mfields,
                            warning: item_warning,
                        });
                    }
                    BatchedTransitionRef::Token(tok) => {
                        let base = tok.base();
                        let contract_id = base.data_contract_id();
                        let pos = base.token_contract_position();
                        let (tok_name, decimals) = token_meta(contracts, &contract_id, pos);
                        let mut mfields = vec![
                            field("Contract ID", b58(&contract_id), true),
                            field("Token ID", b58(&base.token_id()), true),
                            field("Token position", pos.to_string(), true),
                            field(
                                "Contract nonce",
                                base.identity_contract_nonce().to_string(),
                                true,
                            ),
                        ];
                        if let Some(group) = base.using_group_info() {
                            description_complete = false;
                            mfields.push(field("Group action", format!("{group:?}"), true));
                        }
                        let (does, shown) = app_sign_tokens::describe(
                            tok,
                            identity.id(),
                            tok_name.as_deref(),
                            decimals,
                        );
                        mfields.extend(shown);
                        if does.moves_value {
                            warnings.push(SignWarning::MovesFunds);
                        }
                        description_complete &= does.described;
                        if count == 1 && does.amount.is_some() {
                            single_summary_amount = does.amount;
                        }
                        items.push(SignItem {
                            heading: format!("#{}: {}", idx + 1, does.heading),
                            fields: mfields,
                            warning: does.warning,
                        });
                    }
                    // The engine has no reading of these: the terms are shown
                    // as they are, and the request as not fully described.
                    BatchedTransitionRef::Share(share) => {
                        warnings.push(SignWarning::MovesFunds);
                        description_complete = false;
                        let action = match share {
                            ShareTransition::Transfer(_) => "Transfer a contract's fee shares",
                            ShareTransition::SetPrice(_) => {
                                "Change your offer of a contract's fee shares"
                            }
                            ShareTransition::Purchase(_) => "Buy a contract's fee shares",
                        };
                        items.push(SignItem {
                            heading: format!("#{}: {action}", idx + 1),
                            fields: vec![
                                field("Contract ID", b58(&share.data_contract_id()), true),
                                field(
                                    "Contract nonce",
                                    share.identity_contract_nonce().to_string(),
                                    true,
                                ),
                                field("Terms", format!("{share:?}"), true),
                            ],
                            warning: None,
                        });
                    }
                }
            }
            (
                "batch".to_owned(),
                if count == 1 {
                    items
                        .first()
                        .map(|i| i.heading.clone())
                        .unwrap_or_else(|| st.name())
                } else {
                    format!("Batch of {count} Platform actions")
                },
                if count == 1 {
                    single_summary_amount
                } else {
                    None
                },
            )
        }
        StateTransition::ContractUserModeration(t) => {
            description_complete = false;
            let contract_id = b58(&t.data_contract_id());
            fields.push(field("Contract ID", &contract_id, true));
            if let Some(target) = t.target_identity_id() {
                fields.push(field("Target identity", b58(&target), true));
            }
            fields.push(field(
                "Contract nonce",
                t.identity_contract_nonce().to_string(),
                true,
            ));
            (
                "contract_user_moderation".to_owned(),
                format!("Moderate user on contract {contract_id}"),
                None,
            )
        }
        StateTransition::ContractFeeClaim(t) => {
            let contract_id = b58(&t.data_contract_id());
            fields.push(field("Contract ID", &contract_id, true));
            fields.push(field("Fee pot", format!("{:?}", t.pot()), false));
            fields.push(field(
                "Contract nonce",
                t.identity_contract_nonce().to_string(),
                true,
            ));
            (
                "contract_fee_claim".to_owned(),
                format!("Claim contract fees from {contract_id}"),
                None,
            )
        }
        StateTransition::MasternodeVote(t) => {
            description_complete = false;
            let pro_tx = b58(&t.pro_tx_hash());
            fields.push(field("Masternode ProTxHash", &pro_tx, true));
            fields.push(field("Voter identity", b58(&t.voter_identity_id()), true));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            (
                "masternode_vote".to_owned(),
                format!("Cast masternode vote for {pro_tx}"),
                None,
            )
        }
        StateTransition::ShieldFromIdentity(t) => {
            warnings.push(SignWarning::MovesFunds);
            description_complete = false;
            let amt = format_credits(t.amount());
            fields.push(field("Amount to shield", &amt, false));
            fields.push(field(
                "Shielded recipient",
                "Opaque (encrypted Orchard output)",
                false,
            ));
            fields.push(field(
                "Orchard actions",
                t.actions().len().to_string(),
                false,
            ));
            fields.push(field("Nonce", t.nonce().to_string(), true));
            (
                "shield_from_identity".to_owned(),
                format!("Shield {amt} from identity"),
                Some(format_credits_dash(t.amount())),
            )
        }
        other => {
            description_complete = false;
            (other.name(), other.name(), None)
        }
    };

    let (raw_fields_json, raw_truncated) = raw_json(st);
    if raw_truncated {
        description_complete = false;
    }
    if !description_complete {
        warnings.push(SignWarning::PartialDescription);
    }
    warnings.sort();
    warnings.dedup();

    TransitionDescription {
        kind,
        summary,
        summary_amount,
        warnings,
        fields,
        items,
        raw_fields_json,
        description_complete,
        user_fee_increase,
    }
}
