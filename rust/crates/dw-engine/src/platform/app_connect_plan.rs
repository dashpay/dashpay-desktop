//! App Connect's rules over proved facts, without a network or a key: what
//! a request may ask for, who must own what it names, the terms a user may
//! set, how the funding limit splits into key budgets, the keys a grant
//! registers and the digest a grant is bound to. Not part of the facade.

use std::collections::{BTreeMap, BTreeSet};

use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::data_contract::accessors::v1::DataContractV1Getters;
use dpp::data_contract::associated_token::token_configuration::accessors::v0::TokenConfigurationV0Getters;
use dpp::data_contract::associated_token::token_configuration_convention::accessors::v0::TokenConfigurationConventionV0Getters;
use dpp::data_contract::associated_token::token_configuration_localization::accessors::v0::TokenConfigurationLocalizationV0Getters;
use dpp::data_contract::config::v0::DataContractConfigGettersV0;
use dpp::data_contract::document_type::DocumentType;
use dpp::data_contract::document_type::accessors::{DocumentTypeV0Getters, DocumentTypeV1Getters};
use dpp::data_contract::{DataContract, TokenConfiguration};
use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::identity_public_key::v1::IdentityPublicKeyV1;
use dpp::identity::{IdentityPublicKey, KeyID, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::{BinaryData, Value};
use dpp::prelude::Identifier;
use dpp::system_data_contracts::dashpay_contract;
use dw_uri::connect::{AppConnectRequest, Bounds, EncPurpose, Level};
use key_wallet::dip9::ApplicationKeyPurpose;

use super::app_connect::{ConnectTerms, ConnectTokenCharge, ConnectTokenCost};
use sha2::{Digest, Sha256};

/// Platform's credits per DASH.
pub(crate) const CREDITS_PER_DASH: u64 = 100_000_000_000;
/// The most a connection may spend (iOS and Android: 5 DASH).
pub(crate) const MAX_FUNDING: u64 = 5 * CREDITS_PER_DASH;
/// A DashPay profile key's share of the limit: about five profile updates.
pub(crate) const PROFILE_SHARE: u64 = CREDITS_PER_DASH / 500;
/// The limit offered when the app asks for no budget.
pub(crate) const DEFAULT_FUNDING: u64 = CREDITS_PER_DASH / 2;
pub(crate) const DAY_MS: u64 = 24 * 60 * 60 * 1000;
pub(crate) const HOUR_MS: u64 = 60 * 60 * 1000;
pub(crate) const MAX_LIFETIME_MS: u64 = 365 * DAY_MS;
pub(crate) const DEFAULT_LIFETIME_MS: u64 = 90 * DAY_MS;
/// App Connect's system contract and its response's lowest protocol.
pub(crate) const MIN_PROTOCOL_VERSION: u32 = 14;
pub(crate) const RESPONSE_TYPE: &str = "loginKeyResponse";
/// The one foreign document type an app may ask a key for.
pub(crate) const PROFILE_TYPE: &str = "profile";
/// The most group members a consent lists; a larger group is refused.
pub(crate) const MAX_GROUP_MEMBERS: usize = 200;

/// What the ownership rules refuse a request for (DIP "Owner
/// consistency"), before anything is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectRefusal {
    /// A binding this wallet does not grant (a group too large to list, the
    /// DashPay profile as the primary key).
    Unsupported,
    /// A contract or document type that does not exist, a system contract
    /// as the app's, a contract that did not opt in to encryption.
    Invalid,
    /// A key would cover a contract or group the app's owner does not own.
    Owner,
}

/// Display metadata for one token defined on a contract, from its
/// `TokenConfiguration::conventions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TokenDisplayFacts {
    pub(crate) singular: Option<String>,
    pub(crate) plural: Option<String>,
    pub(crate) decimals: u8,
}

/// One token cost declared on a document type action (`create`, `replace`,
/// `delete`, `transfer`, `update_price`, `purchase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DocumentTokenCostFact {
    /// Target token contract (`None` means the document's own contract).
    pub(crate) contract_id: Option<Identifier>,
    pub(crate) token_position: u16,
    pub(crate) amount: u64,
}

/// Parsed token-cost status of one document type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DocumentTypeTokenCosts {
    /// Inspected every known action and verified the raw schema carries no
    /// unrecognized or malformed `tokenCost` entries. Empty means no token
    /// costs.
    Parsed(Vec<DocumentTokenCostFact>),
    /// The document type's `tokenCost` schema could not be parsed or declared
    /// an unrecognized action: fail safe and treat as capable of charging
    /// tokens.
    Unknown,
}

/// A contract as the proved read found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContractFacts {
    pub(crate) owner: Identifier,
    pub(crate) document_types: BTreeSet<String>,
    /// `requiresIdentityEncryptionBoundedKey` / `…DecryptionBoundedKey`.
    pub(crate) encryption_requirement: Option<u8>,
    pub(crate) decryption_requirement: Option<u8>,
    pub(crate) has_tokens: bool,
    /// No update can change it, so it can never gain tokens or new document types.
    pub(crate) readonly: bool,
    /// Serialized contract size in bytes at the network's protocol version,
    /// used to bound the real contract lookup Drive meters when disabling a
    /// contract-bound key.
    pub(crate) serialized_bytes: usize,
    /// Display metadata for tokens defined on this contract, by position.
    pub(crate) token_display: BTreeMap<u16, TokenDisplayFacts>,
    /// Parsed token-cost status for each document type in this contract.
    /// Any document type absent from this map is treated as `Unknown` (fail safe).
    pub(crate) document_type_token_costs: BTreeMap<String, DocumentTypeTokenCosts>,
}

/// A contract group's metadata only (`ContractGroupInfo`), fetched without
/// enumerating its members (used to price group-bound key revocation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GroupInfoFacts {
    pub(crate) owner: Identifier,
    pub(crate) admins: Vec<Identifier>,
    /// Exact serialized byte length of `ContractGroupInfo` (owner, admins,
    /// name and description) as stored by Drive.
    pub(crate) serialized_bytes: usize,
}

/// A contract group as the proved reads found it: owner, admins and every
/// member.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct GroupFacts {
    pub(crate) owner: Identifier,
    pub(crate) admins: Vec<Identifier>,
    pub(crate) contracts: Vec<Identifier>,
    pub(crate) document_types: Vec<(Identifier, String)>,
    pub(crate) tokens: Vec<(Identifier, u16)>,
}

impl GroupFacts {
    pub(crate) fn member_count(&self) -> usize {
        self.contracts.len() + self.document_types.len() + self.tokens.len()
    }
}

/// What the wallet does for an encryption binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum EncPlan {
    /// No key of that purpose for the contract: register rotation 0.
    Register,
    /// The identity's current key for the contract, which this wallet
    /// derives at `rotation` (`None`: the legacy path): shared, not
    /// registered again.
    Share {
        key_id: KeyID,
        rotation: Option<key_wallet::ChildIndex>,
    },
    /// Keys exist but none is current, or another wallet's: no slot.
    Omit,
}

pub(crate) fn id(bytes: &[u8; 32]) -> Identifier {
    Identifier::from(*bytes)
}

pub(crate) fn is_profile(bounds: &Bounds) -> bool {
    matches!(bounds, Bounds::DocumentType(c, name) if id(c) == dashpay_contract::ID && name == PROFILE_TYPE)
}

/// System contracts an app may not claim as its own.
pub(crate) fn is_system_contract(contract: &Identifier) -> bool {
    use dpp::system_data_contracts::SystemDataContract as S;
    [
        S::Withdrawals,
        S::MasternodeRewards,
        S::FeatureFlags,
        S::DPNS,
        S::Dashpay,
        S::WalletUtils,
        S::TokenHistory,
        S::KeywordSearch,
        S::DocumentHistory,
        S::AppConnect,
        S::ModerationCharters,
    ]
    .into_iter()
    .any(|s| s.id() == *contract)
}

/// The contracts a request's bindings name, the app's included.
pub(crate) fn named_contracts(request: &AppConnectRequest) -> BTreeSet<Identifier> {
    let mut out: BTreeSet<_> = [id(&request.app_id)].into();
    for b in &request.auth_bindings {
        match &b.bounds {
            Bounds::Contract(c) | Bounds::DocumentType(c, _) => {
                out.insert(id(c));
            }
            Bounds::Group(_) => {}
        }
    }
    out
}

pub(crate) fn named_groups(request: &AppConnectRequest) -> BTreeSet<Identifier> {
    (request.auth_bindings.iter())
        .filter_map(|b| match &b.bounds {
            Bounds::Group(g) => Some(id(g)),
            _ => None,
        })
        .collect()
}

/// DIP §"Owner consistency": the app's contract exists and is no system
/// contract; every group and single contract is the app owner's; a
/// document type is the app owner's or DashPay's `profile`, and exists;
/// every encryption binding's contract opted in (0 or 2). The primary
/// binding is one of the app's own.
pub(crate) fn check_ownership(
    request: &AppConnectRequest,
    contracts: &BTreeMap<Identifier, Option<ContractFacts>>,
    groups: &BTreeMap<Identifier, Option<GroupFacts>>,
) -> Result<(), ConnectRefusal> {
    let app_id = id(&request.app_id);
    if is_system_contract(&app_id) {
        return Err(ConnectRefusal::Invalid);
    }
    // The primary binding is what a sign-in cannot go without; the profile is
    // the user's to add, so it is only ever a second key.
    if (request.auth_bindings.first()).is_some_and(|b| is_profile(&b.bounds)) {
        return Err(ConnectRefusal::Unsupported);
    }
    let fact = |c: &Identifier| {
        contracts
            .get(c)
            .cloned()
            .flatten()
            .ok_or(ConnectRefusal::Invalid)
    };
    let app = fact(&app_id)?;
    if app.owner == Identifier::default() {
        return Err(ConnectRefusal::Invalid);
    }
    for binding in &request.auth_bindings {
        match &binding.bounds {
            Bounds::Group(g) => {
                let group = groups.get(&id(g)).cloned().flatten();
                let group = group.ok_or(ConnectRefusal::Invalid)?;
                if group.owner != app.owner {
                    return Err(ConnectRefusal::Owner);
                }
                if group.member_count() > MAX_GROUP_MEMBERS {
                    return Err(ConnectRefusal::Unsupported);
                }
            }
            Bounds::Contract(c) => {
                if fact(&id(c))?.owner != app.owner {
                    return Err(ConnectRefusal::Owner);
                }
            }
            bounds @ Bounds::DocumentType(c, name) => {
                let contract = fact(&id(c))?;
                if !contract.document_types.contains(name) {
                    return Err(ConnectRefusal::Invalid);
                }
                if !is_profile(bounds) && contract.owner != app.owner {
                    return Err(ConnectRefusal::Owner);
                }
            }
        }
    }
    for binding in &request.enc_bindings {
        let contract = fact(&id(&binding.contract))?;
        let requirement = match binding.purpose {
            EncPurpose::Encryption => contract.encryption_requirement,
            EncPurpose::Decryption => contract.decryption_requirement,
        };
        if !matches!(requirement, Some(0 | 2)) {
            return Err(ConnectRefusal::Invalid);
        }
    }
    Ok(())
}

/// The terms the sheet opens with: the app's total ask capped at 5 DASH
/// (half a DASH when it asks for none), and its earliest expiry capped at a
/// year (90 days when it asks for none).
pub(crate) fn default_terms(request: &AppConnectRequest, block_time_ms: u64) -> ConnectTerms {
    let asked: u64 = (request.auth_bindings.iter())
        .map(|b| b.budget.unwrap_or(0).min(MAX_FUNDING))
        .fold(0u64, u64::saturating_add);
    let funding_limit = if asked == 0 {
        DEFAULT_FUNDING
    } else {
        asked.min(MAX_FUNDING)
    };
    let cap = block_time_ms.saturating_add(MAX_LIFETIME_MS);
    let expires_at_ms = (request.auth_bindings.iter())
        .filter_map(|b| b.expires_at_ms)
        .min()
        .unwrap_or(block_time_ms.saturating_add(DEFAULT_LIFETIME_MS))
        .clamp(block_time_ms.saturating_add(DAY_MS), cap);
    ConnectTerms {
        funding_limit,
        expires_at_ms,
    }
}

/// Terms a user may set at `block_time_ms`: a limit above 0 and at most
/// 5 DASH; an expiry more than an hour after block time and at most a year.
pub(crate) fn terms_allowed(terms: &ConnectTerms, block_time_ms: u64) -> bool {
    terms.funding_limit > 0
        && terms.funding_limit <= MAX_FUNDING
        && terms.expires_at_ms > block_time_ms.saturating_add(HOUR_MS)
        && terms.expires_at_ms <= block_time_ms.saturating_add(MAX_LIFETIME_MS)
}

/// Each selected binding's budget, in selection order, for `limit`: the
/// DashPay profile keys share [`PROFILE_SHARE`] (half the limit below
/// twice that, all of it up to the share with no app key); the app's keys
/// share the rest in proportion to their asks, one credit each first, the
/// remainder to the first. `None` when a key would get nothing.
pub(crate) fn key_budgets(
    request: &AppConnectRequest,
    selection: &[u8],
    limit: u64,
) -> Option<Vec<u64>> {
    let bindings: Vec<_> = (selection.iter())
        .map(|&i| request.auth_bindings.get(usize::from(i)))
        .collect::<Option<_>>()?;
    let profile: Vec<usize> = (0..bindings.len())
        .filter(|&i| is_profile(&bindings[i].bounds))
        .collect();
    let app: Vec<usize> = (0..bindings.len())
        .filter(|&i| !is_profile(&bindings[i].bounds))
        .collect();
    let profile_total = match (profile.is_empty(), app.is_empty()) {
        (true, _) => 0,
        (false, true) => limit.min(PROFILE_SHARE),
        (false, false) if limit < 2 * PROFILE_SHARE => limit / 2,
        (false, false) => PROFILE_SHARE,
    };
    let mut budgets = vec![0u64; bindings.len()];
    for (slot, share) in profile
        .iter()
        .zip(even_shares(profile_total, profile.len()))
    {
        budgets[*slot] = share;
    }
    let asks: Vec<u64> = (app.iter())
        .map(|&i| bindings[i].budget.unwrap_or(0).min(MAX_FUNDING))
        .collect();
    for (slot, share) in app
        .iter()
        .zip(weighted_shares(limit - profile_total, &asks))
    {
        budgets[*slot] = share;
    }
    (!budgets.contains(&0)).then_some(budgets)
}

fn even_shares(total: u64, count: usize) -> Vec<u64> {
    if count == 0 {
        return Vec::new();
    }
    let n = count as u64;
    let mut out = vec![total / n; count];
    out[0] += total % n;
    out
}

fn weighted_shares(total: u64, asks: &[u64]) -> Vec<u64> {
    let n = asks.len() as u64;
    if n == 0 || total < n {
        return vec![0; asks.len()];
    }
    let floor = asks.iter().copied().filter(|&a| a > 0).min().unwrap_or(1);
    let weights: Vec<u128> = asks
        .iter()
        .map(|&a| u128::from(if a == 0 { floor } else { a }))
        .collect();
    let sum: u128 = weights.iter().sum();
    let rest = u128::from(total - n);
    let mut out: Vec<u64> = (weights.iter())
        .map(|w| 1 + u64::try_from(rest * w / sum).unwrap_or(0))
        .collect();
    let given: u64 = out.iter().sum();
    out[0] += total - given;
    out
}

/// The session key of the selected binding `index` at key id `key_id`:
/// AUTHENTICATION at the binding's level, `ECDSA_HASH160` of
/// `public_key`, bound as the binding is, with its budget and the expiry.
pub(crate) fn session_key(
    request: &AppConnectRequest,
    index: u8,
    key_id: KeyID,
    public_key: &[u8; 33],
    budget: u64,
    expires_at_ms: u64,
) -> Option<IdentityPublicKey> {
    use dashcore::hashes::hash160;
    let binding = request.auth_bindings.get(usize::from(index))?;
    let security_level = match binding.level {
        Level::Critical => SecurityLevel::CRITICAL,
        Level::High => SecurityLevel::HIGH,
    };
    let contract_bounds = Some(match &binding.bounds {
        Bounds::Contract(c) => ContractBounds::SingleContract { id: id(c) },
        Bounds::DocumentType(c, name) => ContractBounds::SingleContractDocumentType {
            id: id(c),
            document_type_name: name.clone(),
        },
        Bounds::Group(g) => ContractBounds::ContractGroup { id: id(g) },
    });
    let v0 = IdentityPublicKeyV0 {
        id: key_id,
        purpose: Purpose::AUTHENTICATION,
        security_level,
        contract_bounds,
        key_type: KeyType::ECDSA_HASH160,
        read_only: false,
        data: BinaryData::new(hash160::Hash::hash(public_key).to_byte_array().to_vec()),
        disabled_at: None,
    };
    Some(IdentityPublicKey::V1(
        IdentityPublicKeyV1::from_v0_with_limits(v0, Some(budget), Some(expires_at_ms)),
    ))
}

pub(crate) fn enc_purpose(p: EncPurpose) -> (Purpose, ApplicationKeyPurpose) {
    match p {
        EncPurpose::Encryption => (Purpose::ENCRYPTION, ApplicationKeyPurpose::Encryption),
        EncPurpose::Decryption => (Purpose::DECRYPTION, ApplicationKeyPurpose::Decryption),
    }
}

/// A new shared encryption key: MEDIUM, `ECDSA_SECP256K1`, bound to the
/// app's contract, no limits.
pub(crate) fn encryption_key(
    contract: &[u8; 32],
    purpose: EncPurpose,
    key_id: KeyID,
    public_key: &[u8; 33],
) -> IdentityPublicKey {
    IdentityPublicKey::V0(IdentityPublicKeyV0 {
        id: key_id,
        purpose: enc_purpose(purpose).0,
        security_level: SecurityLevel::MEDIUM,
        contract_bounds: Some(ContractBounds::SingleContract { id: id(contract) }),
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: BinaryData::new(public_key.to_vec()),
        disabled_at: None,
    })
}

/// What one approval commits to, and so what its grant names: the request,
/// the identity, the selection and terms, every fact consent showed, and
/// what is done for each encryption binding.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Commitment<'a> {
    pub(crate) request: &'a [u8],
    pub(crate) identity: Identifier,
    pub(crate) selection: &'a [u8],
    pub(crate) terms: ConnectTerms,
    pub(crate) budgets: &'a [u64],
    pub(crate) app_owner: Identifier,
    pub(crate) groups: &'a BTreeMap<Identifier, Option<GroupFacts>>,
    pub(crate) encryption: &'a [EncPlan],
}

impl Commitment<'_> {
    pub(crate) fn digest(&self) -> Option<[u8; 32]> {
        let bytes = serde_json::to_vec(self).ok()?;
        let mut h = Sha256::new();
        h.update(b"dashwallet-desktop app-connect plan v1\0");
        h.update(&bytes);
        Some(h.finalize().into())
    }
}

/// The digest of the group facts one read found, so the sheet that shows
/// them can tell a quote that read others.
pub(crate) fn groups_digest(groups: &BTreeMap<Identifier, Option<GroupFacts>>) -> Option<[u8; 32]> {
    let bytes = serde_json::to_vec(groups).ok()?;
    let mut h = Sha256::new();
    h.update(b"dashwallet-desktop app-connect groups v1\0");
    h.update(&bytes);
    Some(h.finalize().into())
}

fn token_display_from_config(cfg: &TokenConfiguration) -> TokenDisplayFacts {
    let conventions = cfg.conventions();
    let localizations = conventions.localizations();
    let loc = localizations
        .get("en")
        .or_else(|| localizations.values().next());
    TokenDisplayFacts {
        singular: loc.and_then(|l| dw_uri::text::quotable_name(l.singular_form())),
        plural: loc.and_then(|l| dw_uri::text::quotable_name(l.plural_form())),
        decimals: conventions.decimals(),
    }
}

/// Extracts every document-action token cost declared on `dt` (`create`,
/// `replace`, `delete`, `transfer`, `update_price`, `purchase`) and cross-checks
/// both `all_document_token_costs()` and the raw `tokenCost` schema object.
/// Any unrecognized action or malformed schema fails safe to
/// [`DocumentTypeTokenCosts::Unknown`].
pub(crate) fn extract_document_type_token_costs(dt: &DocumentType) -> DocumentTypeTokenCosts {
    let create = dt.document_creation_token_cost();
    let replace = dt.document_replacement_token_cost();
    let delete = dt.document_deletion_token_cost();
    let transfer = dt.document_transfer_token_cost();
    let update_price = dt.document_update_price_token_cost();
    let purchase = dt.document_purchase_token_cost();

    let known_slots = [
        ("create", create),
        ("replace", replace),
        ("delete", delete),
        ("transfer", transfer),
        ("update_price", update_price),
        ("purchase", purchase),
    ];

    let parsed_count = known_slots.iter().filter(|(_, c)| c.is_some()).count();
    if dt.all_document_token_costs().len() != parsed_count {
        return DocumentTypeTokenCosts::Unknown;
    }

    let Value::Map(schema_map) = dt.schema() else {
        return DocumentTypeTokenCosts::Unknown;
    };
    if let Some((_, tc_val)) = schema_map
        .iter()
        .find(|(k, _)| matches!(k, Value::Text(s) if s == "tokenCost"))
    {
        match tc_val {
            Value::Null => {}
            Value::Map(tc_map) => {
                for (k, v) in tc_map {
                    let Value::Text(action) = k else {
                        return DocumentTypeTokenCosts::Unknown;
                    };
                    let Some((_, slot)) = known_slots.iter().find(|(name, _)| *name == action)
                    else {
                        return DocumentTypeTokenCosts::Unknown;
                    };
                    if !v.is_null() && slot.is_none() {
                        return DocumentTypeTokenCosts::Unknown;
                    }
                }
            }
            _ => return DocumentTypeTokenCosts::Unknown,
        }
    }

    let costs = known_slots
        .into_iter()
        .filter_map(|(_, cost)| {
            cost.map(|c| DocumentTokenCostFact {
                contract_id: c.contract_id,
                token_position: c.token_contract_position,
                amount: c.token_amount,
            })
        })
        .collect();
    DocumentTypeTokenCosts::Parsed(costs)
}

/// Extracts [`ContractFacts`] from a fetched [`DataContract`], including token
/// display conventions and per-document-type token costs.
pub(crate) fn contract_facts_from_data_contract(
    contract: &DataContract,
    serialized_bytes: usize,
) -> ContractFacts {
    let config = contract.config();
    let token_display = contract
        .tokens()
        .iter()
        .map(|(&pos, cfg)| (pos, token_display_from_config(cfg)))
        .collect();
    let document_type_token_costs = contract
        .document_types()
        .iter()
        .map(|(name, dt)| (name.clone(), extract_document_type_token_costs(dt)))
        .collect();
    ContractFacts {
        owner: contract.owner_id(),
        document_types: contract.document_types().keys().cloned().collect(),
        encryption_requirement: config
            .requires_identity_encryption_bounded_key()
            .map(|r| r as u8),
        decryption_requirement: config
            .requires_identity_decryption_bounded_key()
            .map(|r| r as u8),
        has_tokens: !contract.tokens().is_empty(),
        readonly: config.readonly(),
        serialized_bytes,
        token_display,
        document_type_token_costs,
    }
}

fn is_one_whole_token(amount: u64, decimals: u8) -> bool {
    10u64
        .checked_pow(u32::from(decimals))
        .is_some_and(|unit| amount == unit)
}

fn summarize_token_costs(
    contract_id: Identifier,
    costs: &[DocumentTokenCostFact],
    contracts: &BTreeMap<Identifier, Option<ContractFacts>>,
    mutable: bool,
) -> ConnectTokenCost {
    let mut max_by_token: BTreeMap<(Identifier, u16), u64> = BTreeMap::new();
    for cost in costs {
        let target = cost.contract_id.unwrap_or(contract_id);
        max_by_token
            .entry((target, cost.token_position))
            .and_modify(|max| *max = (*max).max(cost.amount))
            .or_insert(cost.amount);
    }
    let mut charges = Vec::with_capacity(max_by_token.len());
    for ((target_id, pos), max_amount) in max_by_token {
        let Some(target) = contracts.get(&target_id).and_then(Option::as_ref) else {
            return ConnectTokenCost::Unknown;
        };
        let Some(display) = target.token_display.get(&pos) else {
            return ConnectTokenCost::Unknown;
        };
        let name = if is_one_whole_token(max_amount, display.decimals) {
            display.singular.as_deref().or(display.plural.as_deref())
        } else {
            display.plural.as_deref().or(display.singular.as_deref())
        };
        let Some(token_name) = name else {
            return ConnectTokenCost::Unknown;
        };
        charges.push(ConnectTokenCharge {
            token_name: token_name.to_owned(),
            max_amount,
            decimals: display.decimals,
        });
    }
    ConnectTokenCost::Known { charges, mutable }
}

/// Computes whether saving documents with a binding's key can spend tokens,
/// failing safe to [`ConnectTokenCost::Unknown`] whenever the contract or its
/// token-cost schema could not be fetched or parsed, or when a future update
/// could add token costs to the binding's scope.
///
/// Protocol invariants relied on (Dash Platform / `rs-dpp`):
/// - Existing document types' `tokenCost` entries are immutable once published
///   (`DocumentType::validate_token_costs_unchanged`), so a `DocumentType`
///   binding with no current token costs can never gain any, even on a
///   non-read-only contract.
/// - A non-read-only contract CAN gain new document types with token costs via
///   `DataContractUpdateTransition`, so a whole-contract (`Bounds::Contract`)
///   binding on a non-read-only contract fails safe (`Unknown` when no current
///   costs exist, or `Known { mutable: true, .. }` when current costs exist).
/// - A `Bounds::Group` binding's owner/admins can add contracts later (and
///   member contracts are not fetched), so it fails safe to `Unknown`.
pub(crate) fn binding_token_cost(
    bounds: &Bounds,
    contracts: &BTreeMap<Identifier, Option<ContractFacts>>,
) -> ConnectTokenCost {
    match bounds {
        b if is_profile(b) => ConnectTokenCost::None,
        Bounds::Group(_) => ConnectTokenCost::Unknown,
        Bounds::DocumentType(c, name) => {
            let cid = id(c);
            let Some(contract) = contracts.get(&cid).and_then(Option::as_ref) else {
                return ConnectTokenCost::Unknown;
            };
            match contract.document_type_token_costs.get(name) {
                None | Some(DocumentTypeTokenCosts::Unknown) => ConnectTokenCost::Unknown,
                Some(DocumentTypeTokenCosts::Parsed(costs)) if costs.is_empty() => {
                    ConnectTokenCost::None
                }
                Some(DocumentTypeTokenCosts::Parsed(costs)) => {
                    summarize_token_costs(cid, costs, contracts, false)
                }
            }
        }
        Bounds::Contract(c) => {
            let cid = id(c);
            let Some(contract) = contracts.get(&cid).and_then(Option::as_ref) else {
                return ConnectTokenCost::Unknown;
            };
            if contract
                .document_types
                .iter()
                .any(|name| !contract.document_type_token_costs.contains_key(name))
            {
                return ConnectTokenCost::Unknown;
            }
            let mut all_costs = Vec::new();
            for dt_costs in contract.document_type_token_costs.values() {
                match dt_costs {
                    DocumentTypeTokenCosts::Unknown => return ConnectTokenCost::Unknown,
                    DocumentTypeTokenCosts::Parsed(costs) => all_costs.extend_from_slice(costs),
                }
            }
            if all_costs.is_empty() {
                if contract.readonly {
                    ConnectTokenCost::None
                } else {
                    ConnectTokenCost::Unknown
                }
            } else {
                summarize_token_costs(cid, &all_costs, contracts, !contract.readonly)
            }
        }
    }
}
