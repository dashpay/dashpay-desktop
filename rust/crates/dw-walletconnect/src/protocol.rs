//! WalletConnect v2 Sign protocol wire types, namespace validation, and
//! DashPay method definitions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto::decode_hex_32;
use crate::{
    BIP122_MAINNET_CHAIN, BIP122_NAMESPACE, DASHEVO_MAINNET_CHAIN, DASHEVO_NAMESPACE, Error,
    METHOD_APP_CONNECT, METHOD_GET_IDENTITIES, WalletConnectNetwork,
};
#[cfg(test)]
use crate::{BIP122_TESTNET_CHAIN, DASHEVO_TESTNET_CHAIN};

// Tags and TTLs matching `@walletconnect/core` (`PAIRING_RPC_OPTS`) and
// `@walletconnect/sign-client@2.26.1` (`ENGINE_RPC_OPTS`).
pub const MIN_RPC_ID: u64 = 1_000_000_000;

/// Seed for a JSON-RPC id counter in the reference WalletConnect style
/// (`now_ms * 1000 + random`), always at least [`MIN_RPC_ID`].
pub fn rpc_id_seed() -> u64 {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let jitter = crate::crypto::random_bytes::<2>()
        .map(|b| u64::from(u16::from_le_bytes(*b)) % 1000)
        .unwrap_or(0);
    now_ms
        .saturating_mul(1000)
        .saturating_add(jitter)
        .max(MIN_RPC_ID)
}

pub const TAG_PAIRING_DELETE: u32 = 1000;
pub const TAG_PAIRING_DELETE_RESP: u32 = 1001;
pub const TAG_PAIRING_PING: u32 = 1002;
pub const TAG_PAIRING_PING_RESP: u32 = 1003;

pub const TAG_SESSION_PROPOSE: u32 = 1100;
pub const TAG_SESSION_PROPOSE_RESP: u32 = 1101;
pub const TAG_SESSION_SETTLE: u32 = 1102;
pub const TAG_SESSION_SETTLE_RESP: u32 = 1103;
pub const TAG_SESSION_REQUEST: u32 = 1108;
pub const TAG_SESSION_REQUEST_RESP: u32 = 1109;
pub const TAG_SESSION_DELETE: u32 = 1112;
pub const TAG_SESSION_DELETE_RESP: u32 = 1113;
pub const TAG_SESSION_PING: u32 = 1114;
pub const TAG_SESSION_PING_RESP: u32 = 1115;
pub const TAG_SESSION_PROPOSE_REJECT: u32 = 1120;
pub const TAG_SESSION_PROPOSE_AUTO_REJECT: u32 = 1121;

pub const TTL_PAIRING_DELETE: u64 = 86_400;
pub const TTL_PAIRING_PING: u64 = 30;
pub const TTL_PROPOSE: u64 = 300;
pub const TTL_SETTLE: u64 = 300;
pub const TTL_REQUEST: u64 = 900;
pub const TTL_SESSION_DELETE: u64 = 86_400;
pub const TTL_SESSION_PING: u64 = 86_400;
pub const TTL_PING: u64 = TTL_SESSION_PING;

pub const DEFAULT_PAIRING_EXPIRY_SECS: u64 = 30 * 86_400;
pub const DEFAULT_SESSION_EXPIRY_SECS: u64 = 7 * 86_400;
pub const DEFAULT_PROPOSAL_EXPIRY_SECS: u64 = 300;

pub const WC_ERR_USER_REJECTED: i64 = 5000;
pub const WC_ERR_UNSUPPORTED_CHAINS: i64 = 5100;
pub const WC_ERR_UNSUPPORTED_METHODS: i64 = 5101;
pub const WC_ERR_UNSUPPORTED_EVENTS: i64 = 5102;
pub const WC_ERR_USER_DISCONNECTED: i64 = 6000;
pub const WC_ERR_EXPIRED: i64 = 8000;

pub const SUPPORTED_DASHEVO_METHODS: &[&str] = &[METHOD_GET_IDENTITIES, METHOD_APP_CONNECT];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest<T> {
    pub id: u64,
    pub jsonrpc: String,
    pub method: String,
    pub params: T,
}

impl<T> JsonRpcRequest<T> {
    pub fn new(id: u64, method: impl Into<String>, params: T) -> Self {
        Self {
            id,
            jsonrpc: "2.0".into(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResult<T> {
    pub id: u64,
    pub jsonrpc: String,
    pub result: T,
}

impl<T> JsonRpcResult<T> {
    pub fn new(id: u64, result: T) -> Self {
        Self {
            id,
            jsonrpc: "2.0".into(),
            result,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcFailure {
    pub id: u64,
    pub jsonrpc: String,
    pub error: JsonRpcError,
}

impl JsonRpcFailure {
    pub fn new(id: u64, code: i64, message: impl Into<String>) -> Self {
        Self {
            id,
            jsonrpc: "2.0".into(),
            error: JsonRpcError {
                code,
                message: message.into(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub enum JsonRpcMessage {
    Request {
        id: u64,
        method: String,
        params: Value,
    },
    Result {
        id: u64,
        result: Value,
    },
    Error {
        id: u64,
        error: JsonRpcError,
    },
}

impl JsonRpcMessage {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| Error::Protocol(format!("bad json: {e}")))?;
        let obj = v
            .as_object()
            .ok_or_else(|| Error::Protocol("JSON-RPC message must be an object".into()))?;
        let id = obj
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| Error::Protocol("missing numeric JSON-RPC id".into()))?;
        if let Some(method) = obj.get("method").and_then(Value::as_str) {
            let params = obj.get("params").cloned().unwrap_or(Value::Null);
            Ok(Self::Request {
                id,
                method: method.to_owned(),
                params,
            })
        } else if let Some(err) = obj.get("error") {
            let error: JsonRpcError = serde_json::from_value(err.clone())
                .map_err(|e| Error::Protocol(format!("bad json-rpc error: {e}")))?;
            Ok(Self::Error { id, error })
        } else if let Some(result) = obj.get("result") {
            Ok(Self::Result {
                id,
                result: result.clone(),
            })
        } else {
            Err(Error::Protocol(
                "JSON-RPC message missing method, result, and error".into(),
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayProtocol {
    pub protocol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

impl RelayProtocol {
    pub fn irn() -> Self {
        Self {
            protocol: "irn".into(),
            data: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub icons: Vec<String>,
}

pub const MAX_METADATA_NAME: usize = 128;
pub const MAX_METADATA_TEXT: usize = 512;
pub const MAX_METADATA_ICONS: usize = 4;

fn clip(s: &mut String, max: usize) {
    if let Some((cut, _)) = s.char_indices().nth(max) {
        s.truncate(cut);
    }
}

impl Metadata {
    /// The peer metadata the wallet keeps: every field clipped, so stored
    /// sessions and pairings stay well under the state file limit.
    pub fn bounded(mut self) -> Self {
        clip(&mut self.name, MAX_METADATA_NAME);
        clip(&mut self.description, MAX_METADATA_TEXT);
        clip(&mut self.url, MAX_METADATA_TEXT);
        self.icons.truncate(MAX_METADATA_ICONS);
        for icon in &mut self.icons {
            clip(icon, MAX_METADATA_TEXT);
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposer {
    #[serde(rename = "publicKey")]
    pub public_key: String,
    pub metadata: Metadata,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceProposal {
    #[serde(default)]
    pub chains: Vec<String>,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedNamespace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chains: Vec<String>,
    pub accounts: Vec<String>,
    pub methods: Vec<String>,
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerifyStatus {
    #[default]
    Unverified,
    Verified,
    DomainMismatch,
    Scam,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProposeParams {
    #[serde(rename = "requiredNamespaces", default)]
    pub required_namespaces: BTreeMap<String, NamespaceProposal>,
    #[serde(rename = "optionalNamespaces", default)]
    pub optional_namespaces: BTreeMap<String, NamespaceProposal>,
    #[serde(default)]
    pub relays: Vec<RelayProtocol>,
    pub proposer: Proposer,
    #[serde(rename = "expiryTimestamp", alias = "expiry", default)]
    pub expiry_timestamp: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProposal {
    #[serde(skip)]
    pub handle: u64,
    pub id: u64,
    pub pairing_topic: String,
    pub required_namespaces: BTreeMap<String, NamespaceProposal>,
    pub optional_namespaces: BTreeMap<String, NamespaceProposal>,
    pub relays: Vec<RelayProtocol>,
    pub proposer: Proposer,
    pub expiry_timestamp: u64,
    pub verify_status: VerifyStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProposeResult {
    pub relay: RelayProtocol,
    #[serde(rename = "responderPublicKey")]
    pub responder_public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSettleParams {
    pub relay: RelayProtocol,
    pub controller: Proposer,
    pub namespaces: BTreeMap<String, ApprovedNamespace>,
    pub expiry: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRequestPayload {
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(
        rename = "expiryTimestamp",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub expiry_timestamp: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRequestParams {
    pub request: SessionRequestPayload,
    #[serde(rename = "chainId")]
    pub chain_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDeleteParams {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub topic: String,
    pub peer: Metadata,
    pub namespaces: BTreeMap<String, ApprovedNamespace>,
    pub expiry: u64,
    #[serde(default)]
    pub wallet_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRequest {
    pub id: u64,
    pub topic: String,
    pub chain_id: String,
    pub method: String,
    pub params: Value,
    pub peer: Metadata,
    pub expires_at: u64,
}

/// Public DashPay identity record returned by `dashevo_getIdentities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityInfo {
    pub identity_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

/// JSON-RPC result of `dashevo_getIdentities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetIdentitiesResult {
    pub identities: Vec<IdentityInfo>,
}

/// JSON-RPC params of `dashevo_appConnect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConnectParams {
    pub uri: String,
}

/// JSON-RPC result of `dashevo_appConnect` upon user approval.
/// Mirrors the deep-link `ac=ok` status plus `ConnectDone` fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConnectResult {
    pub status: String,
    pub identity: String,
    pub keys_added: Vec<u32>,
}

/// A validated subset of chains/methods that the wallet will approve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedPlan {
    pub network: WalletConnectNetwork,
    pub dashevo_methods: Option<Vec<String>>,
    pub include_bip122: bool,
}

impl ApprovedPlan {
    pub fn chains(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.dashevo_methods.is_some() {
            out.push(self.network.dashevo_chain().into());
        }
        if self.include_bip122 {
            out.push(self.network.bip122_chain().into());
        }
        out
    }

    pub fn methods(&self) -> Vec<String> {
        self.dashevo_methods.clone().unwrap_or_default()
    }
}

fn is_mainnet_id(id: &str) -> bool {
    id == DASHEVO_MAINNET_CHAIN || id == BIP122_MAINNET_CHAIN
}

/// Validates a session proposal against the testnet policy (test helper).
#[cfg(test)]
pub fn validate_proposal(proposal: &SessionProposal, now_secs: u64) -> Result<ApprovedPlan, Error> {
    validate_proposal_for(proposal, now_secs, WalletConnectNetwork::Testnet)
}

/// Validates a session proposal against `network`'s chain allowlist and
/// computes the approved namespaces plan.
pub fn validate_proposal_for(
    proposal: &SessionProposal,
    now_secs: u64,
    network: WalletConnectNetwork,
) -> Result<ApprovedPlan, Error> {
    if proposal.expiry_timestamp <= now_secs {
        return Err(Error::Expired);
    }
    if !proposal.relays.is_empty() && !proposal.relays.iter().any(|r| r.protocol == "irn") {
        return Err(Error::Protocol("only irn relay is supported".into()));
    }
    decode_hex_32(&proposal.proposer.public_key)
        .map_err(|_| Error::Protocol("invalid proposer publicKey".into()))?;

    let dashevo_chain = network.dashevo_chain();
    let bip122_chain = network.bip122_chain();
    let reject_chain = |chain: &str| {
        if network == WalletConnectNetwork::Testnet && is_mainnet_id(chain) {
            Error::MainnetNotSupported
        } else {
            Error::UnsupportedNamespace(chain.to_owned())
        }
    };

    let mut dashevo_methods: Option<Vec<String>> = None;
    let mut include_bip122 = false;

    for (ns_key, req) in &proposal.required_namespaces {
        if network == WalletConnectNetwork::Testnet && is_mainnet_id(ns_key) {
            return Err(Error::MainnetNotSupported);
        }
        if ns_key == DASHEVO_NAMESPACE || ns_key == dashevo_chain {
            let chains = if ns_key == dashevo_chain && req.chains.is_empty() {
                vec![dashevo_chain.to_owned()]
            } else {
                req.chains.clone()
            };
            if chains.is_empty() {
                return Err(Error::UnsupportedNamespace(ns_key.clone()));
            }
            for chain in &chains {
                if chain != dashevo_chain {
                    return Err(reject_chain(chain));
                }
            }
            for method in &req.methods {
                if !SUPPORTED_DASHEVO_METHODS.contains(&method.as_str()) {
                    return Err(Error::UnsupportedMethod(method.clone()));
                }
            }
            if let Some(ev) = req.events.first() {
                return Err(Error::UnsupportedEvents(ev.clone()));
            }
            let entry = dashevo_methods.get_or_insert_with(Vec::new);
            for method in &req.methods {
                if !entry.contains(method) {
                    entry.push(method.clone());
                }
            }
        } else if ns_key == BIP122_NAMESPACE || ns_key == bip122_chain {
            let chains = if ns_key == bip122_chain && req.chains.is_empty() {
                vec![bip122_chain.to_owned()]
            } else {
                req.chains.clone()
            };
            if chains.is_empty() {
                return Err(Error::UnsupportedNamespace(ns_key.clone()));
            }
            for chain in &chains {
                if chain != bip122_chain {
                    return Err(reject_chain(chain));
                }
            }
            if let Some(method) = req.methods.first() {
                return Err(Error::UnsupportedMethod(method.clone()));
            }
            if let Some(ev) = req.events.first() {
                return Err(Error::UnsupportedEvents(ev.clone()));
            }
            include_bip122 = true;
        } else {
            return Err(Error::UnsupportedNamespace(ns_key.clone()));
        }
    }

    for (ns_key, opt) in &proposal.optional_namespaces {
        if ns_key == DASHEVO_NAMESPACE || ns_key == dashevo_chain {
            let has_chain =
                ns_key == dashevo_chain || opt.chains.iter().any(|c| c == dashevo_chain);
            if has_chain {
                let entry = dashevo_methods.get_or_insert_with(Vec::new);
                for method in &opt.methods {
                    if SUPPORTED_DASHEVO_METHODS.contains(&method.as_str())
                        && !entry.contains(method)
                    {
                        entry.push(method.clone());
                    }
                }
            }
        } else if ns_key == BIP122_NAMESPACE || ns_key == bip122_chain {
            let has_chain = ns_key == bip122_chain || opt.chains.iter().any(|c| c == bip122_chain);
            if has_chain {
                include_bip122 = true;
            }
        }
    }

    if dashevo_methods.is_none() && !include_bip122 {
        let label = match network {
            WalletConnectNetwork::Testnet => "testnet",
            WalletConnectNetwork::Mainnet => "mainnet",
        };
        return Err(Error::UnsupportedNamespace(format!(
            "no supported {label} namespace requested"
        )));
    }

    Ok(ApprovedPlan {
        network,
        dashevo_methods,
        include_bip122,
    })
}

/// Builds the settled CAIP-2/CAIP-10 namespaces map from a validated plan.
pub fn build_approved_namespaces(
    plan: &ApprovedPlan,
    identity_ids: &[String],
    core_addresses: &[String],
) -> BTreeMap<String, ApprovedNamespace> {
    let mut out = BTreeMap::new();
    let dashevo_chain = plan.network.dashevo_chain();
    let bip122_chain = plan.network.bip122_chain();
    if let Some(methods) = &plan.dashevo_methods {
        let accounts = if identity_ids.is_empty() {
            vec![format!("{dashevo_chain}:none")]
        } else {
            identity_ids
                .iter()
                .map(|id| format!("{dashevo_chain}:{id}"))
                .collect()
        };
        out.insert(
            DASHEVO_NAMESPACE.into(),
            ApprovedNamespace {
                chains: vec![dashevo_chain.into()],
                accounts,
                methods: methods.clone(),
                events: Vec::new(),
            },
        );
    }
    if plan.include_bip122 {
        let accounts = if core_addresses.is_empty() {
            vec![format!("{bip122_chain}:none")]
        } else {
            core_addresses
                .iter()
                .map(|addr| format!("{bip122_chain}:{addr}"))
                .collect()
        };
        out.insert(
            BIP122_NAMESPACE.into(),
            ApprovedNamespace {
                chains: vec![bip122_chain.into()],
                accounts,
                methods: Vec::new(),
                events: Vec::new(),
            },
        );
    }
    out
}

/// Validates an incoming `wc_sessionRequest` against the testnet allowlist (test helper).
#[cfg(test)]
pub fn validate_session_request(
    session_namespaces: &BTreeMap<String, ApprovedNamespace>,
    chain_id: &str,
    method: &str,
) -> Result<(), Error> {
    validate_session_request_for(
        session_namespaces,
        chain_id,
        method,
        WalletConnectNetwork::Testnet,
    )
}

/// Validates an incoming `wc_sessionRequest` against the session's approved
/// namespaces and `network`'s allowlist.
pub fn validate_session_request_for(
    session_namespaces: &BTreeMap<String, ApprovedNamespace>,
    chain_id: &str,
    method: &str,
    network: WalletConnectNetwork,
) -> Result<(), Error> {
    let dashevo_chain = network.dashevo_chain();
    if network == WalletConnectNetwork::Testnet && is_mainnet_id(chain_id) {
        return Err(Error::MainnetNotSupported);
    }
    if chain_id != dashevo_chain {
        return Err(Error::UnsupportedNamespace(chain_id.to_owned()));
    }
    if !SUPPORTED_DASHEVO_METHODS.contains(&method) {
        return Err(Error::UnsupportedMethod(method.to_owned()));
    }
    let Some(ns) = session_namespaces.get(DASHEVO_NAMESPACE) else {
        return Err(Error::UnsupportedNamespace(chain_id.to_owned()));
    };
    if !ns.chains.iter().any(|c| c == chain_id) {
        return Err(Error::UnsupportedNamespace(chain_id.to_owned()));
    }
    if !ns.methods.iter().any(|m| m == method) {
        return Err(Error::UnsupportedMethod(method.to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_metadata_is_bounded() {
        let m = Metadata {
            name: "n".repeat(10_000),
            description: "d".repeat(10_000),
            url: "u".repeat(10_000),
            icons: vec!["i".repeat(10_000); 50],
        }
        .bounded();
        assert_eq!(m.name.chars().count(), MAX_METADATA_NAME);
        assert_eq!(m.description.chars().count(), MAX_METADATA_TEXT);
        assert_eq!(m.url.chars().count(), MAX_METADATA_TEXT);
        assert_eq!(m.icons.len(), MAX_METADATA_ICONS);
        assert!(
            m.icons
                .iter()
                .all(|i| i.chars().count() == MAX_METADATA_TEXT)
        );
    }

    #[test]
    fn rpc_ids_meet_the_relay_minimum() {
        for _ in 0..32 {
            assert!(rpc_id_seed() >= MIN_RPC_ID);
        }
    }

    fn sample_proposal(
        required: BTreeMap<String, NamespaceProposal>,
        optional: BTreeMap<String, NamespaceProposal>,
        expiry_timestamp: u64,
    ) -> SessionProposal {
        SessionProposal {
            handle: 0,
            id: 42,
            pairing_topic: "ab".repeat(32),
            required_namespaces: required,
            optional_namespaces: optional,
            relays: vec![RelayProtocol::irn()],
            proposer: Proposer {
                public_key: "11".repeat(32),
                metadata: crate::wallet_metadata(),
            },
            expiry_timestamp,
            verify_status: VerifyStatus::Unverified,
        }
    }

    #[test]
    fn accepts_testnet_and_optional_bip122_filters_optional_mainnet() {
        let required = BTreeMap::from([(
            DASHEVO_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                methods: vec![METHOD_GET_IDENTITIES.into(), METHOD_APP_CONNECT.into()],
                events: vec![],
            },
        )]);
        let optional = BTreeMap::from([
            (
                BIP122_NAMESPACE.into(),
                NamespaceProposal {
                    chains: vec![BIP122_MAINNET_CHAIN.into(), BIP122_TESTNET_CHAIN.into()],
                    methods: vec!["bip122_sign".into()],
                    events: vec![],
                },
            ),
            (
                "eip155".into(),
                NamespaceProposal {
                    chains: vec!["eip155:1".into()],
                    methods: vec!["eth_sendTransaction".into()],
                    events: vec![],
                },
            ),
        ]);
        let plan = validate_proposal(
            &sample_proposal(required, optional, 2_000_000_000),
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(
            plan.dashevo_methods.as_deref(),
            Some(
                &[
                    METHOD_GET_IDENTITIES.to_owned(),
                    METHOD_APP_CONNECT.to_owned()
                ][..]
            )
        );
        assert!(plan.include_bip122);
        let settled = build_approved_namespaces(&plan, &["id123".into()], &[]);
        assert_eq!(
            settled[DASHEVO_NAMESPACE].accounts,
            vec!["dashevo:dash-testnet-51:id123"]
        );
        assert!(settled[BIP122_NAMESPACE].methods.is_empty());
        assert!(!settled.contains_key("eip155"));
    }

    #[test]
    fn refuses_required_mainnet_and_signing_methods() {
        let mainnet = BTreeMap::from([(
            DASHEVO_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![DASHEVO_MAINNET_CHAIN.into()],
                methods: vec![METHOD_GET_IDENTITIES.into()],
                events: vec![],
            },
        )]);
        assert_eq!(
            validate_proposal(
                &sample_proposal(mainnet, BTreeMap::new(), 2_000_000_000),
                1_700_000_000
            ),
            Err(Error::MainnetNotSupported)
        );

        for forbidden in [
            "dashevo_signStateTransition",
            "dashevo_signAndBroadcastStateTransition",
        ] {
            let bad_method = BTreeMap::from([(
                DASHEVO_NAMESPACE.into(),
                NamespaceProposal {
                    chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                    methods: vec![forbidden.into()],
                    events: vec![],
                },
            )]);
            assert_eq!(
                validate_proposal(
                    &sample_proposal(bad_method, BTreeMap::new(), 2_000_000_000),
                    1_700_000_000
                ),
                Err(Error::UnsupportedMethod(forbidden.into()))
            );
        }

        let bip122_method = BTreeMap::from([(
            BIP122_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![BIP122_TESTNET_CHAIN.into()],
                methods: vec!["dash_sign".into()],
                events: vec![],
            },
        )]);
        assert_eq!(
            validate_proposal(
                &sample_proposal(bip122_method, BTreeMap::new(), 2_000_000_000),
                1_700_000_000
            ),
            Err(Error::UnsupportedMethod("dash_sign".into()))
        );
    }

    #[test]
    fn refuses_expired_proposal() {
        let required = BTreeMap::from([(
            DASHEVO_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                methods: vec![METHOD_GET_IDENTITIES.into()],
                events: vec![],
            },
        )]);
        assert_eq!(
            validate_proposal(&sample_proposal(required, BTreeMap::new(), 100), 200),
            Err(Error::Expired)
        );
    }

    /// Asserts our `irn_publish` tag and TTL constants match Reown's
    /// `@walletconnect/core` (`PAIRING_RPC_OPTS`) and
    /// `@walletconnect/sign-client@2.26.1` (`ENGINE_RPC_OPTS`).
    #[test]
    fn reown_sign_client_rpc_opts_match() {
        assert_eq!((TAG_PAIRING_DELETE, TTL_PAIRING_DELETE), (1000, 86_400));
        assert_eq!(
            (TAG_PAIRING_DELETE_RESP, TTL_PAIRING_DELETE),
            (1001, 86_400)
        );
        assert_eq!((TAG_PAIRING_PING, TTL_PAIRING_PING), (1002, 30));
        assert_eq!((TAG_PAIRING_PING_RESP, TTL_PAIRING_PING), (1003, 30));

        assert_eq!((TAG_SESSION_PROPOSE, TTL_PROPOSE), (1100, 300));
        assert_eq!((TAG_SESSION_PROPOSE_RESP, TTL_PROPOSE), (1101, 300));
        assert_eq!((TAG_SESSION_PROPOSE_REJECT, TTL_PROPOSE), (1120, 300));
        assert_eq!((TAG_SESSION_PROPOSE_AUTO_REJECT, TTL_PROPOSE), (1121, 300));

        assert_eq!((TAG_SESSION_SETTLE, TTL_SETTLE), (1102, 300));
        assert_eq!((TAG_SESSION_SETTLE_RESP, TTL_SETTLE), (1103, 300));
        assert_eq!((TAG_SESSION_REQUEST, TTL_REQUEST), (1108, 900));
        assert_eq!((TAG_SESSION_REQUEST_RESP, TTL_REQUEST), (1109, 900));
        assert_eq!((TAG_SESSION_DELETE, TTL_SESSION_DELETE), (1112, 86_400));
        assert_eq!(
            (TAG_SESSION_DELETE_RESP, TTL_SESSION_DELETE),
            (1113, 86_400)
        );
        assert_eq!((TAG_SESSION_PING, TTL_SESSION_PING), (1114, 86_400));
        assert_eq!((TAG_SESSION_PING_RESP, TTL_SESSION_PING), (1115, 86_400));
    }

    #[test]
    fn mainnet_policy_accepts_mainnet_chains_and_rejects_testnet() {
        let required = BTreeMap::from([(
            DASHEVO_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![DASHEVO_MAINNET_CHAIN.into()],
                methods: vec![METHOD_GET_IDENTITIES.into(), METHOD_APP_CONNECT.into()],
                events: vec![],
            },
        )]);
        let optional = BTreeMap::from([(
            BIP122_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![BIP122_MAINNET_CHAIN.into(), BIP122_TESTNET_CHAIN.into()],
                methods: vec![],
                events: vec![],
            },
        )]);
        let plan = validate_proposal_for(
            &sample_proposal(required, optional, 2_000_000_000),
            1_000_000_000,
            WalletConnectNetwork::Mainnet,
        )
        .expect("mainnet proposal accepted");
        assert_eq!(
            plan.chains(),
            vec![DASHEVO_MAINNET_CHAIN, BIP122_MAINNET_CHAIN]
        );
        let settled = build_approved_namespaces(&plan, &["idMain".into()], &["Xmain".into()]);
        assert_eq!(
            settled[DASHEVO_NAMESPACE].accounts,
            vec![format!("{DASHEVO_MAINNET_CHAIN}:idMain")]
        );
        assert_eq!(
            settled[BIP122_NAMESPACE].accounts,
            vec![format!("{BIP122_MAINNET_CHAIN}:Xmain")]
        );
        assert!(
            validate_session_request_for(
                &settled,
                DASHEVO_MAINNET_CHAIN,
                METHOD_GET_IDENTITIES,
                WalletConnectNetwork::Mainnet,
            )
            .is_ok()
        );
        assert_eq!(
            validate_session_request_for(
                &settled,
                DASHEVO_TESTNET_CHAIN,
                METHOD_GET_IDENTITIES,
                WalletConnectNetwork::Mainnet,
            ),
            Err(Error::UnsupportedNamespace(DASHEVO_TESTNET_CHAIN.into()))
        );
        let testnet_required = BTreeMap::from([(
            DASHEVO_NAMESPACE.into(),
            NamespaceProposal {
                chains: vec![DASHEVO_TESTNET_CHAIN.into()],
                methods: vec![METHOD_GET_IDENTITIES.into()],
                events: vec![],
            },
        )]);
        assert_eq!(
            validate_proposal_for(
                &sample_proposal(testnet_required, BTreeMap::new(), 2_000_000_000),
                1_000_000_000,
                WalletConnectNetwork::Mainnet,
            ),
            Err(Error::UnsupportedNamespace(DASHEVO_TESTNET_CHAIN.into()))
        );
    }
}
