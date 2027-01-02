//! App Connect v2 transition signing (`dashpay://sign`, DIP pasta-app-connect):
//! decoding, verifying, describing, signing as given with an unbound identity
//! key, and broadcasting Platform state transitions.
//!
//! Nothing is derived or signed before explicit user approval under an
//! `AppSign` grant bound to `(identity, transition_hash, key_id)`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use dashcore::hashes::sha256;
use dpp::ProtocolError;
use dpp::data_contract::DataContract;
use dpp::data_contract::accessors::v0::DataContractV0Getters;
use dpp::data_contract::document_type::accessors::DocumentTypeV0Getters;
use dpp::document::Document;
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_nonce::IDENTITY_NONCE_VALUE_FILTER;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::identity_public_key::accessors::v1::IdentityPublicKeyGettersV1;
use dpp::identity::{Identity, IdentityPublicKey, KeyID, KeyType, Purpose, SecurityLevel};
use dpp::platform_value::string_encoding::Encoding;
use dpp::prelude::Identifier;
use dpp::serialization::{PlatformDeserializableUntrusted, PlatformSerializable, Signable};
use dpp::state_transition::StateTransition;
use dpp::state_transition::batch_transition::accessors::DocumentsBatchTransitionAccessorsV0;
use dpp::state_transition::batch_transition::batched_transition::BatchedTransitionRef;
use dpp::state_transition::batch_transition::batched_transition::document_base_transition::v0::v0_methods::DocumentBaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::document_transition::DocumentTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_base_transition::v0::v0_methods::TokenBaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransitionV0Methods;
use dpp::state_transition::batch_transition::methods::v0::DocumentsBatchTransitionMethodsV0;
use dpp::state_transition::batch_transition::resolvers::v0::BatchTransitionResolversV0;
use dpp::state_transition::data_contract_create_transition::accessors::DataContractCreateTransitionAccessorsV0;
use dpp::state_transition::identity_credit_transfer_to_addresses_transition::accessors::IdentityCreditTransferToAddressesTransitionAccessorsV0;
use dpp::state_transition::identity_credit_transfer_transition::accessors::IdentityCreditTransferTransitionAccessorsV0;
use dpp::state_transition::identity_credit_withdrawal_transition::accessors::IdentityCreditWithdrawalTransitionAccessorsV0;
use dpp::state_transition::identity_key_limits_update_transition::accessors::IdentityKeyLimitsUpdateTransitionAccessorsV0;
use dpp::state_transition::identity_update_transition::accessors::IdentityUpdateTransitionAccessorsV0;
use dpp::state_transition::masternode_vote_transition::accessors::MasternodeVoteTransitionAccessorsV0;
use dpp::state_transition::shield_from_identity_transition::accessors::ShieldFromIdentityTransitionAccessorsV0;
use dw_uri::sign::{SignAge, SignUri};
use dw_vault::{GrantKind, GrantPurpose};
use serde::{Deserialize, Serialize};

use super::app_sign_describe::{
    SignField, SignItem, SignWarning, describe_transition, key_type_name, level_name, purpose_name,
};
use super::app_sign_net::{SdkSign, SignBroadcastError, SignNet};
use super::app_sign_system;
use super::dashpay::DashPay;
use super::errors::{PlatformError, SignError};
use super::flows::FlowKind;
use super::identity_writes::identity_locks;
use super::keys_policy::key_paths;
use super::lease::LeaseError;
use super::lease::session::HeldKey;
use crate::{DashNetwork, NetworkSession, WalletId};

/// Maximum nesting depth allowed when decoding untrusted `platform_value::Value`
/// fields inside a `dashpay://sign` transition.
const UNTRUSTED_VALUE_DEPTH_LIMIT: usize = 64;
/// The most `userFeeIncrease` (percent on top of the processing fee) the
/// wallet signs: twice the standard fee.
pub(crate) const MAX_FEE_INCREASE: u16 = 100;
/// Maximum parked signed transitions kept in memory for idempotent broadcast
/// retry per session.
const MAX_PENDING_SIGN: usize = 8;
const MAX_AMBIGUOUS_SIGN: usize = 64;

/// Description of the unbound identity key selected to sign a transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignKeyInfo {
    pub key_id: KeyID,
    pub purpose: String,
    pub security_level: String,
    pub key_type: String,
}

/// Everything the approval sheet shows for a `dashpay://sign` request before
/// the user decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignSheet {
    /// Raw 32-byte owner identity id (for binding `GrantPurpose::AppSign`).
    pub identity_id: [u8; 32],
    /// Base58 owner identity id.
    pub identity: String,
    /// DPNS username of the signing identity, if known locally.
    pub username: Option<String>,
    /// Raw SHA-256 digest of the unsigned transition's `signable_bytes()`.
    pub transition_hash_bytes: [u8; 32],
    /// Hex SHA-256 digest of `signable_bytes()`.
    pub transition_hash: String,
    /// Selected unbound signing key.
    pub signing_key: SignKeyInfo,
    /// Optional app contract id from the URI (`app=`), display only.
    pub app_id: Option<String>,
    /// Optional owner of `app_id`, if fetched from Platform, display only.
    pub app_owner: Option<String>,
    /// Request expiry timestamp from `exp=` (Unix seconds).
    pub expires_at_secs: u64,
    /// Proved Platform block time when the sheet was read (Unix ms).
    pub block_time_ms: u64,
    /// Machine-readable transition kind (e.g. `identity_credit_transfer`, `batch`).
    pub kind: String,
    /// Plain-language summary of what the transition does.
    pub summary: String,
    /// Engine-formatted DASH amount within `summary`, if any, so the PIN step
    /// never highlights contract-supplied text as an amount.
    pub summary_amount: Option<String>,
    /// High-visibility warnings (MASTER key, fee increase, funds, partial description).
    pub warnings: Vec<SignWarning>,
    /// Structured labeled fields.
    pub fields: Vec<SignField>,
    /// Structured sub-items (batch actions, added/disabled keys, address outputs).
    pub items: Vec<SignItem>,
    /// Complete decoded transition fields as pretty-printed JSON so nothing is hidden.
    pub raw_fields_json: String,
    /// `false` when the UI must display the full decoded fields expanded rather
    /// than relying on summary rows alone.
    pub description_complete: bool,
    /// `userFeeIncrease` multiplier (0 means standard fee).
    pub user_fee_increase: u16,
}

/// The confirmed outcome of signing and broadcasting a `dashpay://sign` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignDone {
    /// Base58 identity that signed the transition.
    pub identity: String,
    /// Key ID used to sign.
    pub key_id: KeyID,
    /// Hex SHA-256 transaction id of the signed transition.
    pub transaction_id: String,
}

/// The identity nonce of a signed transition a person can still send again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HeldNonce {
    pub(super) transition_hash: [u8; 32],
    pub(super) nonce: u64,
    /// The revision it gives the identity, for a change of its keys.
    pub(super) revision: Option<u64>,
}

impl HeldNonce {
    /// `None` for a transition without an identity nonce (a batch and the
    /// changes of a contract take one of the contract's), or with one that Platform
    /// never takes, whatever its newest.
    fn of(st: &StateTransition, transition_hash: [u8; 32]) -> Option<Self> {
        let nonce = match st {
            StateTransition::IdentityCreditTransfer(t) => t.nonce(),
            StateTransition::IdentityCreditTransferToAddresses(t) => t.nonce(),
            StateTransition::IdentityCreditWithdrawal(t) => t.nonce(),
            StateTransition::IdentityUpdate(t) => t.nonce(),
            StateTransition::IdentityKeyLimitsUpdate(t) => t.nonce(),
            StateTransition::ShieldFromIdentity(t) => t.nonce(),
            StateTransition::DataContractCreate(t) => t.identity_nonce(),
            StateTransition::MasternodeVote(t) => t.nonce(),
            _ => return None,
        };
        (1..=IDENTITY_NONCE_VALUE_FILTER)
            .contains(&nonce)
            .then(|| Self {
                transition_hash,
                nonce,
                revision: match st {
                    StateTransition::IdentityUpdate(t) => Some(t.revision()),
                    _ => None,
                },
            })
    }
}

#[derive(Clone)]
struct PendingSign {
    wallet: WalletId,
    transition_hash: [u8; 32],
    owner: Identifier,
    key_id: KeyID,
    transaction_id: String,
    signed_bytes: Vec<u8>,
    /// The identity nonce it takes, if it takes one.
    nonce: Option<HeldNonce>,
    /// True once at least one broadcast attempt ended with an ambiguous /
    /// unconfirmed outcome (timeout, network error, unconfirmed wait), meaning
    /// the transition may already have committed on Platform.
    may_have_landed: bool,
}

#[derive(Default)]
struct PendingSignState {
    pending: Vec<PendingSign>,
    /// `(wallet, transition_hash)` pairs that entered an ambiguous broadcast
    /// state (`Retryable` / `OutcomeUnknown`). Kept across `OutcomeUnknown` so
    /// a re-sent identical URI cannot later return `ac=stale` or `ac=failed`
    /// for a transition that may already have landed.
    ambiguous: Vec<(WalletId, [u8; 32])>,
}

/// In-memory cache of signed transitions whose broadcast failed with a
/// retryable network error, so "Retry broadcast" re-sends the exact identical
/// bytes (DIP "Transition Signing" #7).
#[derive(Default)]
pub(crate) struct PendingSignBroadcasts(Mutex<PendingSignState>);

impl PendingSignBroadcasts {
    fn put(&self, entry: PendingSign) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (entry.wallet, entry.transition_hash);
        if entry.may_have_landed && !guard.ambiguous.contains(&key) {
            if guard.ambiguous.len() >= MAX_AMBIGUOUS_SIGN {
                guard.ambiguous.remove(0);
            }
            guard.ambiguous.push(key);
        }
        guard
            .pending
            .retain(|e| !(e.wallet == entry.wallet && e.transition_hash == entry.transition_hash));
        if guard.pending.len() >= MAX_PENDING_SIGN {
            guard.pending.remove(0);
        }
        guard.pending.push(entry);
    }

    fn get(&self, wallet: WalletId, transition_hash: [u8; 32]) -> Option<PendingSign> {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .pending
            .iter()
            .find(|e| e.wallet == wallet && e.transition_hash == transition_hash)
            .cloned()
    }

    fn take(&self, wallet: WalletId, transition_hash: [u8; 32]) -> Option<PendingSign> {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let pos = guard
            .pending
            .iter()
            .position(|e| e.wallet == wallet && e.transition_hash == transition_hash)?;
        Some(guard.pending.remove(pos))
    }

    fn clear_confirmed(&self, wallet: WalletId, transition_hash: [u8; 32]) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .pending
            .retain(|e| !(e.wallet == wallet && e.transition_hash == transition_hash));
        guard
            .ambiguous
            .retain(|&(w, h)| !(w == wallet && h == transition_hash));
    }

    fn is_ambiguous(&self, wallet: WalletId, transition_hash: [u8; 32]) -> bool {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard.ambiguous.contains(&(wallet, transition_hash))
    }

    /// The identity nonces of `owner`'s transitions that can still be sent.
    pub(super) fn held_nonces(&self, wallet: WalletId, owner: Identifier) -> Vec<HeldNonce> {
        let guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (guard.pending.iter())
            .filter(|e| e.wallet == wallet && e.owner == owner)
            .filter_map(|e| e.nonce)
            .collect()
    }

    /// Keeps a transition of `owner` holding `nonce`, as one that could not be
    /// sent is kept.
    #[cfg(test)]
    pub(super) fn keep(&self, wallet: WalletId, owner: Identifier, nonce: HeldNonce) {
        self.put(PendingSign {
            wallet,
            transition_hash: nonce.transition_hash,
            owner,
            key_id: 0,
            transaction_id: String::new(),
            signed_bytes: Vec::new(),
            nonce: Some(nonce),
            may_have_landed: true,
        });
    }

    pub(crate) fn clear_wallet(&self, wallet: WalletId) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard.pending.retain(|e| e.wallet != wallet);
        guard.ambiguous.retain(|&(w, _)| w != wallet);
    }
}

fn b58(id: &Identifier) -> String {
    id.to_string(Encoding::Base58)
}

/// Checks network match before any network read (DIP "URIs").
fn check_network(network: DashNetwork, link: &SignUri) -> Result<(), SignError> {
    if !link.network.matches(network.core_network()) {
        return Err(SignError::Network);
    }
    Ok(())
}

/// Checks `exp` against a timestamp in Unix seconds.
fn check_freshness(link: &SignUri, now_secs: u64) -> Result<(), SignError> {
    match link.age(now_secs) {
        SignAge::Fresh => Ok(()),
        SignAge::Expired | SignAge::TooFarAhead => Err(SignError::Stale),
    }
}

/// Checks `exp` for a decoded transition hash, returning `OutcomeUnknown`
/// instead of `Stale` whenever that transition already entered an ambiguous
/// broadcast state (so the app is never answered `ac=stale` for a transition
/// that may already have landed on Platform).
fn check_freshness_for_hash(
    session: &NetworkSession,
    wallet_id: WalletId,
    transition_hash: [u8; 32],
    link: &SignUri,
    now_secs: u64,
) -> Result<(), SignError> {
    match check_freshness(link, now_secs) {
        Ok(()) => Ok(()),
        Err(SignError::Stale)
            if session
                .platform
                .app_sign
                .is_ambiguous(wallet_id, transition_hash) =>
        {
            Err(SignError::OutcomeUnknown)
        }
        Err(e) => Err(e),
    }
}

async fn resolve_expired_ambiguous(
    net: &impl SignNet,
    session: &NetworkSession,
    wallet_id: WalletId,
    transition_hash: [u8; 32],
    approved_key_id: KeyID,
) -> Result<SignDone, SignError> {
    if let Some(mut parked) = session
        .platform
        .app_sign
        .get(wallet_id, transition_hash)
        .filter(|e| e.key_id == approved_key_id)
    {
        parked.may_have_landed = true;
        return broadcast_or_park(net, session, parked).await;
    }
    Err(SignError::OutcomeUnknown)
}

/// Decodes an untrusted unsigned identity-signed `StateTransition`, enforcing
/// DIP "Transition Signing" rules #1 (bounded decode + unsigned) and #2 (scope:
/// identity-signed only).
pub(crate) fn decode_unsigned_identity_transition(
    bytes: &[u8],
) -> Result<(StateTransition, Identifier, [u8; 32]), SignError> {
    #[allow(clippy::result_large_err)]
    let st = dpp::platform_value::with_value_decode_depth_limit(
        Some(UNTRUSTED_VALUE_DEPTH_LIMIT),
        || StateTransition::deserialize_from_bytes_untrusted_exact(bytes),
    )
    .map_err(|_| SignError::Invalid)?;

    // Scope: only transitions signed by an identity key (all 12 variants where
    // `signature_public_key_id`, `purpose_requirement`, and `owner_id` exist).
    let Some(owner_id) = st.owner_id() else {
        return Err(SignError::Unsupported);
    };
    if st.signature_public_key_id().is_none() || st.purpose_requirement().is_none() {
        return Err(SignError::Unsupported);
    }

    // Already-signed check: the transition's own signature field must be empty.
    // Signatures carried inside `IdentityUpdate.public_keys_to_add` are NOT
    // the transition's own signature and remain permitted.
    let Some(sig) = st.signature() else {
        return Err(SignError::Unsupported);
    };
    if !sig.is_empty() {
        return Err(SignError::Invalid);
    }
    if st.user_fee_increase() > MAX_FEE_INCREASE {
        return Err(SignError::FeeTooHigh);
    }

    let signable = st.signable_bytes().map_err(|_| SignError::Invalid)?;
    let transition_hash = sha256::Hash::hash(&signable).to_byte_array();
    Ok((st, owner_id, transition_hash))
}

/// Distinct data contract ids referenced by a `Batch` transition (for security
/// level resolution and token display enrichment).
fn batch_contract_ids(st: &StateTransition) -> BTreeSet<Identifier> {
    let mut ids = BTreeSet::new();
    if let StateTransition::Batch(batch) = st {
        for member in batch.transitions_iter() {
            match member {
                BatchedTransitionRef::Document(doc) => {
                    ids.insert(doc.base().data_contract_id());
                }
                BatchedTransitionRef::Token(tok) => {
                    ids.insert(tok.base().data_contract_id());
                }
            }
        }
    }
    ids
}

type KeyRequirements = (Vec<Purpose>, BTreeMap<Purpose, Vec<SecurityLevel>>);

#[allow(clippy::result_large_err)]
fn lookup_doc_security_level(
    contracts: &BTreeMap<Identifier, DataContract>,
    cid: Identifier,
    doc_type: &str,
) -> Result<SecurityLevel, ProtocolError> {
    let contract = contracts
        .get(&cid)
        .ok_or_else(|| ProtocolError::Generic(format!("contract {} not found", b58(&cid))))?;
    let dt = contract.document_type_for_name(doc_type)?;
    Ok(dt.security_level_requirement())
}

/// Computes the `(allowed_purposes, required_levels_for_purpose)` for `st`,
/// matching `dpp::StateTransition::sign_external_with_options` verbatim.
fn key_requirements(
    st: &StateTransition,
    contracts: &BTreeMap<Identifier, DataContract>,
) -> Result<KeyRequirements, SignError> {
    match st {
        StateTransition::Batch(batch) => {
            let allow_token_transfer_keys = batch.transitions_len() == 1
                && batch.first_transition().is_some_and(|first| {
                    first.as_transition_token_claim().is_some()
                        || first.as_transition_token_transfer().is_some()
                });
            let purposes = if allow_token_transfer_keys {
                vec![Purpose::AUTHENTICATION, Purpose::TRANSFER]
            } else {
                vec![Purpose::AUTHENTICATION]
            };
            #[allow(clippy::result_large_err)]
            let levels = batch
                .combined_security_level_requirement(Some(|cid: Identifier, doc_type: String| {
                    lookup_doc_security_level(contracts, cid, &doc_type)
                }))
                .map_err(|_| SignError::Invalid)?;
            let mut by_purpose = BTreeMap::new();
            for &p in &purposes {
                by_purpose.insert(p, levels.clone());
            }
            Ok((purposes, by_purpose))
        }
        other => {
            let purposes = other.purpose_requirement().ok_or(SignError::Unsupported)?;
            let mut by_purpose = BTreeMap::new();
            for &p in &purposes {
                if let Some(levels) = other.security_level_requirement(p) {
                    by_purpose.insert(p, levels);
                }
            }
            Ok((purposes, by_purpose))
        }
    }
}

/// Whether `key` is an eligible unbound key for `st` (DIP "Transition Signing" #6):
/// enabled, no contract bounds, no budget or expiry, supported ECDSA key type,
/// and matching Platform's required purpose & security level.
pub(crate) fn is_eligible_signing_key(
    key: &IdentityPublicKey,
    purposes: &[Purpose],
    levels_by_purpose: &BTreeMap<Purpose, Vec<SecurityLevel>>,
) -> bool {
    !key.is_disabled()
        && key.contract_bounds().is_none()
        && !key.has_limits()
        && matches!(
            key.key_type(),
            KeyType::ECDSA_SECP256K1 | KeyType::ECDSA_HASH160
        )
        && purposes.contains(&key.purpose())
        && levels_by_purpose
            .get(&key.purpose())
            .is_some_and(|levels| levels.contains(&key.security_level()))
}

/// Chooses the signing key for `st` on `identity` (DIP "Transition Signing" #6):
/// prefers the lowest security level Platform accepts (highest numeric
/// `SecurityLevel` discriminant: MEDIUM > HIGH > CRITICAL > MASTER), then the
/// lowest key id.
pub(crate) fn select_signing_key<'a>(
    st: &StateTransition,
    identity: &'a Identity,
    contracts: &BTreeMap<Identifier, DataContract>,
) -> Result<&'a IdentityPublicKey, SignError> {
    let (purposes, levels_by_purpose) = key_requirements(st, contracts)?;
    let mut eligible: Vec<&IdentityPublicKey> = identity
        .public_keys()
        .values()
        .filter(|k| is_eligible_signing_key(k, &purposes, &levels_by_purpose))
        .collect();
    // SecurityLevel: MASTER = 0, CRITICAL = 1, HIGH = 2, MEDIUM = 3.
    // "Lowest level Platform accepts" = least privileged = largest numeric value.
    eligible.sort_by_key(|k| (std::cmp::Reverse(k.security_level() as u8), k.id()));
    eligible.into_iter().next().ok_or(SignError::NoEligibleKey)
}

async fn find_identity_in_wallet(
    session: &NetworkSession,
    wallet_id: WalletId,
    target: &str,
) -> Result<Option<(u32, Option<String>)>, SignError> {
    let summaries = session
        .identity_summaries_live(wallet_id)
        .await
        .map_err(PlatformError::from)?;
    for s in summaries {
        if s.identity == target {
            let username = s.main_name.or_else(|| s.names.into_iter().next());
            return Ok(Some((s.index, username)));
        }
    }
    Ok(None)
}

/// Finds `owner_id` in `active_wallet`, or checks every other wallet in
/// `session` so the UI can name the other wallet and ask the user to switch
/// without ever switching silently (DIP "Transition Signing" #3).
async fn locate_identity_in_session(
    session: &NetworkSession,
    active_wallet: WalletId,
    owner_id: Identifier,
) -> Result<(u32, Option<String>), SignError> {
    let target = b58(&owner_id);
    if let Some(found) = find_identity_in_wallet(session, active_wallet, &target).await? {
        return Ok(found);
    }

    // Check all other wallets in this network session.
    if let Ok(wallets) = session.wallet_infos() {
        for other in wallets {
            if other.wallet_id == active_wallet {
                continue;
            }
            if let Ok(Some((_, username))) =
                find_identity_in_wallet(session, other.wallet_id, &target).await
            {
                return Err(SignError::WrongWallet {
                    wallet_id: hex::encode(other.wallet_id.0),
                    wallet_name: other.name,
                    identity: target,
                    username,
                });
            }
        }
    }

    Err(SignError::UnknownIdentity { identity: target })
}

async fn fetch_contracts(
    net: &impl SignNet,
    ids: &BTreeSet<Identifier>,
) -> Result<BTreeMap<Identifier, DataContract>, SignError> {
    let mut map = BTreeMap::new();
    for &id in ids {
        if let Some(contract) = net.data_contract(id).await? {
            map.insert(id, contract);
        }
    }
    Ok(map)
}

/// The usernames' and DashPay documents `st` names, as Platform holds them:
/// what [`describe_transition`] says an action does comes from them.
async fn fetch_documents(
    net: &impl SignNet,
    st: &StateTransition,
    contracts: &BTreeMap<Identifier, DataContract>,
) -> Result<BTreeMap<Identifier, Document>, SignError> {
    let mut found = BTreeMap::new();
    let StateTransition::Batch(batch) = st else {
        return Ok(found);
    };
    let named = batch.transitions_iter().filter_map(|member| match member {
        BatchedTransitionRef::Document(doc) if app_sign_system::reads_document(doc) => Some(doc),
        _ => None,
    });
    for doc in named.take(app_sign_system::MAX_READS) {
        let base = doc.base();
        let Some(contract) = contracts.get(&base.data_contract_id()) else {
            continue;
        };
        if let Some(document) = net
            .document(contract, base.document_type_name(), base.id())
            .await?
        {
            found.insert(base.id(), document);
        }
    }
    Ok(found)
}

async fn check_sign_grant(
    session: &NetworkSession,
    wallet_id: WalletId,
    grant: &str,
    expected_identity: [u8; 32],
    expected_hash: [u8; 32],
) -> Result<KeyID, SignError> {
    let vault = session.vault.clone();
    let g = grant.to_owned();
    let purpose = tokio::task::spawn_blocking(move || {
        vault.grant_purpose(&g, GrantKind::AppSign, Some(&wallet_id.0))
    })
    .await
    .map_err(|e| PlatformError::from(crate::EngineError::from(e)))?
    .map_err(PlatformError::from)?;

    let GrantPurpose::AppSign {
        identity,
        transition_hash,
        key_id,
    } = purpose
    else {
        return Err(PlatformError::GrantInvalid.into());
    };
    if identity != expected_identity || transition_hash != expected_hash {
        return Err(PlatformError::GrantInvalid.into());
    }
    Ok(key_id)
}

pub(crate) async fn sheet_with_net(
    net: &impl SignNet,
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    link: &SignUri,
) -> Result<SignSheet, SignError> {
    check_network(session.network.clone(), link)?;
    let (st, owner_id, transition_hash) =
        decode_unsigned_identity_transition(&link.transition_bytes)?;
    if let Some(now) = net.wallet_now_secs() {
        check_freshness_for_hash(session, wallet_id, transition_hash, link, now)?;
    }

    let (_index, username) = locate_identity_in_session(session, wallet_id, owner_id).await?;

    let protocol_version = net.protocol_version().await?;
    if !st.active_version_range().contains(&protocol_version) {
        return Err(SignError::Unsupported);
    }

    let (maybe_identity, block_time_ms, _height) = net.identity(owner_id).await?;
    let identity = maybe_identity.ok_or_else(|| SignError::UnknownIdentity {
        identity: b58(&owner_id),
    })?;
    check_freshness_for_hash(
        session,
        wallet_id,
        transition_hash,
        link,
        block_time_ms / 1000,
    )?;

    let contract_ids = batch_contract_ids(&st);
    let contracts = fetch_contracts(net, &contract_ids).await?;

    let chosen_key = select_signing_key(&st, &identity, &contracts)?;
    let documents = fetch_documents(net, &st, &contracts).await?;
    let desc = describe_transition(
        &st,
        &identity,
        chosen_key,
        &contracts,
        &documents,
        session.network.clone(),
    );

    let (app_id, app_owner) = match link.app_id {
        None => (None, None),
        Some(raw) => {
            let id = Identifier::from(raw);
            let owner = net
                .data_contract(id)
                .await
                .ok()
                .flatten()
                .map(|c| b58(&c.owner_id()));
            (Some(b58(&id)), owner)
        }
    };

    Ok(SignSheet {
        identity_id: owner_id.to_buffer(),
        identity: b58(&owner_id),
        username,
        transition_hash_bytes: transition_hash,
        transition_hash: hex::encode(transition_hash),
        signing_key: SignKeyInfo {
            key_id: chosen_key.id(),
            purpose: purpose_name(chosen_key.purpose()).to_owned(),
            security_level: level_name(chosen_key.security_level()).to_owned(),
            key_type: key_type_name(chosen_key.key_type()).to_owned(),
        },
        app_id,
        app_owner,
        expires_at_secs: link.expires_at_secs,
        block_time_ms,
        kind: desc.kind,
        summary: desc.summary,
        summary_amount: desc.summary_amount,
        warnings: desc.warnings,
        fields: desc.fields,
        items: desc.items,
        raw_fields_json: desc.raw_fields_json,
        description_complete: desc.description_complete,
        user_fee_increase: desc.user_fee_increase,
    })
}

pub(crate) async fn approve_with_net(
    net: &impl SignNet,
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    link: &SignUri,
    grant: String,
) -> Result<SignDone, SignError> {
    check_network(session.network.clone(), link)?;
    let (mut st, owner_id, transition_hash) =
        decode_unsigned_identity_transition(&link.transition_bytes)?;
    let ambiguous_at_entry = session
        .platform
        .app_sign
        .is_ambiguous(wallet_id, transition_hash);
    let expired_at_entry = net
        .wallet_now_secs()
        .is_some_and(|now| check_freshness(link, now).is_err());
    if expired_at_entry && !ambiguous_at_entry {
        return Err(SignError::Stale);
    }

    // Verify grant matches this exact (identity, transition_hash) before any
    // write lock or redemption.
    let approved_key_id = check_sign_grant(
        session,
        wallet_id,
        &grant,
        owner_id.to_buffer(),
        transition_hash,
    )
    .await?;

    // Check funds gate (restored wallets wait for first full sync).
    session
        .check_funds_gate(wallet_id, FlowKind::AppSign)
        .map_err(PlatformError::from)?;

    // DIP #3: check again after user authenticates that the identity is held
    // by the active wallet.
    let (identity_index, _username) =
        locate_identity_in_session(session, wallet_id, owner_id).await?;

    let _refresh = session.after_spend(wallet_id, owner_id);
    let locks = identity_locks(wallet_id, owner_id);
    let _write_guard = locks.write.lock().await;

    // Re-check `exp` right before signing (DIP "sign URI"). If this transition
    // already entered an ambiguous broadcast state, never answer `ac=stale`:
    // resolve parked bytes without signing, or return `OutcomeUnknown`.
    if expired_at_entry
        || net
            .wallet_now_secs()
            .is_some_and(|now| check_freshness(link, now).is_err())
    {
        if session
            .platform
            .app_sign
            .is_ambiguous(wallet_id, transition_hash)
        {
            return resolve_expired_ambiguous(
                net,
                session,
                wallet_id,
                transition_hash,
                approved_key_id,
            )
            .await;
        }
        return Err(SignError::Stale);
    }

    let protocol_version = net.protocol_version().await?;
    if !st.active_version_range().contains(&protocol_version) {
        return Err(SignError::Unsupported);
    }

    let (maybe_identity, block_time_ms, _height) = net.identity(owner_id).await?;
    let identity = maybe_identity.ok_or_else(|| SignError::UnknownIdentity {
        identity: b58(&owner_id),
    })?;
    if check_freshness(link, block_time_ms / 1000).is_err() {
        if session
            .platform
            .app_sign
            .is_ambiguous(wallet_id, transition_hash)
        {
            return resolve_expired_ambiguous(
                net,
                session,
                wallet_id,
                transition_hash,
                approved_key_id,
            )
            .await;
        }
        return Err(SignError::Stale);
    }

    let contract_ids = batch_contract_ids(&st);
    let contracts = fetch_contracts(net, &contract_ids).await?;
    net.register_contracts(&contracts);
    let (purposes, levels_by_purpose) = key_requirements(&st, &contracts)?;

    let key = identity
        .public_keys()
        .get(&approved_key_id)
        .ok_or(SignError::NoEligibleKey)?;
    if !is_eligible_signing_key(key, &purposes, &levels_by_purpose) {
        return Err(SignError::NoEligibleKey);
    }
    let selected = select_signing_key(&st, &identity, &contracts)?;
    if selected.id() != approved_key_id {
        return Err(PlatformError::GrantInvalid.into());
    }

    // Redeem the AppSign grant only if the vault actually holds this exact key.
    let held: Vec<HeldKey> = key_paths(session.vault.network(), identity_index, key)
        .map(|path| (path, key.data().to_vec()))
        .collect();
    let lease = session
        .begin_lease_holding(wallet_id, FlowKind::AppSign, &[grant], held)
        .await
        .map_err(|e| match e {
            LeaseError::KeysNotHeld => SignError::NoEligibleKey,
            other => SignError::Platform(PlatformError::from(other)),
        })?;

    let prior_ambiguous = session
        .platform
        .app_sign
        .is_ambiguous(wallet_id, transition_hash);
    if let Some(mut parked) = session
        .platform
        .app_sign
        .get(wallet_id, transition_hash)
        .filter(|e| e.key_id == key.id())
    {
        session.leases.end(&lease.id());
        parked.may_have_landed |= prior_ambiguous;
        return broadcast_or_park(net, session, parked).await;
    }

    // Sign the exact transition bytes as given with ONLY the approved key id.
    let permit = lease
        .call_permit("app_sign", None)
        .map_err(PlatformError::from)?;
    let signer = permit
        .identity_signer(&[identity_index])
        .map_err(PlatformError::from)?
        .only_keys([key.id()]);

    #[allow(clippy::result_large_err)]
    let sign_result = st
        .sign_external(
            key,
            &signer,
            Some(|cid: Identifier, doc_type: String| {
                lookup_doc_security_level(&contracts, cid, &doc_type)
            }),
        )
        .await;
    permit.finish(false);
    session.leases.end(&lease.id());

    sign_result.map_err(|e| {
        tracing::warn!(error = %e, "dashpay://sign signing failed");
        SignError::Platform(PlatformError::Internal {
            detail: "sign state transition".into(),
        })
    })?;

    let signed_bytes = st
        .serialize_to_bytes()
        .map_err(|e| PlatformError::Internal {
            detail: format!("serialize signed transition: {e}"),
        })?;
    let tx_id = st
        .transaction_id()
        .map(hex::encode)
        .map_err(|e| PlatformError::Internal {
            detail: format!("transition id: {e}"),
        })?;

    broadcast_or_park(
        net,
        session,
        PendingSign {
            wallet: wallet_id,
            transition_hash,
            owner: owner_id,
            key_id: key.id(),
            transaction_id: tx_id,
            signed_bytes,
            nonce: HeldNonce::of(&st, transition_hash),
            may_have_landed: prior_ambiguous,
        },
    )
    .await
}

pub(crate) async fn retry_broadcast_with_net(
    net: &impl SignNet,
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    link: &SignUri,
) -> Result<SignDone, SignError> {
    check_network(session.network.clone(), link)?;
    // Do NOT refuse a retry for `exp`: `exp` bounds signing, not resolving or
    // re-broadcasting exact bytes the user already approved.
    let (_st, owner_id, transition_hash) =
        decode_unsigned_identity_transition(&link.transition_bytes)?;
    let _refresh = session.after_spend(wallet_id, owner_id);
    let locks = identity_locks(wallet_id, owner_id);
    let _write_guard = locks.write.lock().await;
    let pending = session
        .platform
        .app_sign
        .get(wallet_id, transition_hash)
        .ok_or(SignError::NothingToRetry)?;
    broadcast_or_park(net, session, pending).await
}

/// The person closed the sheet of `link`: its signed bytes are sent no more, and
/// its nonce is the next write's again. Waits for a send or a retry that runs. A
/// request whose outcome isn't known stays marked so: asked again, it is approved
/// anew and never answered `ac=stale`.
pub(crate) async fn forget(
    session: &NetworkSession,
    wallet_id: WalletId,
    link: &SignUri,
) -> Result<(), SignError> {
    let (_st, owner_id, transition_hash) =
        decode_unsigned_identity_transition(&link.transition_bytes)?;
    let locks = identity_locks(wallet_id, owner_id);
    let _write_guard = locks.write.lock().await;
    session.platform.app_sign.take(wallet_id, transition_hash);
    Ok(())
}

async fn broadcast_or_park(
    net: &impl SignNet,
    session: &NetworkSession,
    mut pending: PendingSign,
) -> Result<SignDone, SignError> {
    match net
        .broadcast_signed(pending.owner, &pending.signed_bytes)
        .await
    {
        Ok(()) => {
            session
                .platform
                .app_sign
                .clear_confirmed(pending.wallet, pending.transition_hash);
            Ok(SignDone {
                identity: b58(&pending.owner),
                key_id: pending.key_id,
                transaction_id: pending.transaction_id,
            })
        }
        Err(SignBroadcastError::Stale) => {
            if pending.may_have_landed {
                if net
                    .wait_signed(pending.owner, &pending.signed_bytes)
                    .await
                    .is_ok()
                {
                    session
                        .platform
                        .app_sign
                        .clear_confirmed(pending.wallet, pending.transition_hash);
                    return Ok(SignDone {
                        identity: b58(&pending.owner),
                        key_id: pending.key_id,
                        transaction_id: pending.transaction_id,
                    });
                }
                session
                    .platform
                    .app_sign
                    .take(pending.wallet, pending.transition_hash);
                return Err(SignError::OutcomeUnknown);
            }
            session
                .platform
                .app_sign
                .take(pending.wallet, pending.transition_hash);
            Err(SignError::Stale)
        }
        Err(SignBroadcastError::InsufficientCredits { needed, available }) => {
            session.platform.app_sign.put(pending);
            Err(SignError::Credits { needed, available })
        }
        Err(SignBroadcastError::Rejected) => {
            if pending.may_have_landed {
                if net
                    .wait_signed(pending.owner, &pending.signed_bytes)
                    .await
                    .is_ok()
                {
                    session
                        .platform
                        .app_sign
                        .clear_confirmed(pending.wallet, pending.transition_hash);
                    return Ok(SignDone {
                        identity: b58(&pending.owner),
                        key_id: pending.key_id,
                        transaction_id: pending.transaction_id,
                    });
                }
                session
                    .platform
                    .app_sign
                    .take(pending.wallet, pending.transition_hash);
                return Err(SignError::OutcomeUnknown);
            }
            session
                .platform
                .app_sign
                .take(pending.wallet, pending.transition_hash);
            Err(SignError::Rejected)
        }
        Err(SignBroadcastError::Retryable(_)) => {
            pending.may_have_landed = true;
            session.platform.app_sign.put(pending);
            Err(SignError::BroadcastFailed)
        }
    }
}

impl DashPay {
    /// Decodes a `dashpay://sign` request, checks network/freshness/identity/
    /// key eligibility against Platform, and returns the approval sheet.
    pub async fn app_sign_sheet(&self, link: SignUri) -> Result<SignSheet, SignError> {
        let wallet_id = self.wallet_id();
        self.on_wallet(move |session, manager, _| async move {
            sheet_with_net(&SdkSign(manager.sdk_arc()), &session, wallet_id, &link).await
        })
        .await
    }

    /// Signs and broadcasts the `dashpay://sign` transition under `grant` (an
    /// `AppSign` grant bound to the sheet's identity, transition hash, and key).
    pub async fn app_sign_approve(
        &self,
        link: SignUri,
        grant: String,
    ) -> Result<SignDone, SignError> {
        let wallet_id = self.wallet_id();
        self.on_wallet(move |session, manager, _| async move {
            approve_with_net(
                &SdkSign(manager.sdk_arc()),
                &session,
                wallet_id,
                &link,
                grant,
            )
            .await
        })
        .await
    }

    /// Re-broadcasts the identical signed bytes of a previously approved
    /// `dashpay://sign` request whose broadcast failed transiently.
    pub async fn app_sign_retry_broadcast(&self, link: SignUri) -> Result<SignDone, SignError> {
        let wallet_id = self.wallet_id();
        self.on_wallet(move |session, manager, _| async move {
            retry_broadcast_with_net(&SdkSign(manager.sdk_arc()), &session, wallet_id, &link).await
        })
        .await
    }

    /// Drops the signed bytes of a `dashpay://sign` request whose sheet the person
    /// closed ([`forget`]).
    pub async fn app_sign_forget(&self, link: SignUri) -> Result<(), SignError> {
        forget(&self.session, self.wallet_id, &link).await
    }
}

#[cfg(test)]
#[path = "app_sign_tests.rs"]
mod tests;
