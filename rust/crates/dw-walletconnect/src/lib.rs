//! Experimental WalletConnect v2 Sign wallet core for DashPay Desktop.
//!
//! Reown's `yttrium` (`sign_client`) was evaluated first and rejected: its
//! dependency graph pulls in the Alloy, Solana, Sui and native-TLS stacks,
//! conflicting with this workspace's dependency and audit policy. This crate
//! instead implements the minimal wallet-side Sign v2 subset directly using
//! crates already in the workspace lockfile (plus `x25519-dalek` and
//! `tokio-tungstenite`): X25519 + HKDF-SHA256 + ChaCha20-Poly1305 Type-0/Type-1
//! envelopes, Ed25519 `did:key` JWT relay auth, `irn_*` JSON-RPC transport,
//! session proposal/settlement/request/delete/ping handling, and zeroizing
//! encrypted persistence.
//!
//! This crate intentionally contains no identity or wallet-key signer.
//! `dashevo_appConnect` routes requests into DashPay Desktop's existing App
//! Connect inbox and `dw-vault` `SignerScope::AppConnect` approval flow.

pub mod client;
pub mod crypto;
pub mod persistence;
pub mod protocol;
pub mod relay;
mod requests;
pub mod uri;

use thiserror::Error;

pub use client::{
    ClientConfig, WalletConnectClient, WalletEvent, WalletEventReceiver, unix_seconds,
};
pub use crypto::{
    RelayAuthKey, decrypt_envelope, decrypt_type0, decrypt_type1, derive_sym_key, encrypt_type0,
    encrypt_type1, generate_x25519_keypair, topic_from_sym_key, verify_relay_jwt,
};
pub use persistence::{PersistedPairing, PersistedSession, PersistedState};
pub use protocol::{
    AppConnectParams, AppConnectResult, ApprovedNamespace, ApprovedPlan, GetIdentitiesResult,
    IdentityInfo, JsonRpcError, JsonRpcFailure, JsonRpcMessage, JsonRpcRequest, JsonRpcResult,
    Metadata, NamespaceProposal, Proposer, RelayProtocol, SessionDeleteParams, SessionProposal,
    SessionProposeParams, SessionProposeResult, SessionRequest, SessionRequestParams,
    SessionRequestPayload, SessionSettleParams, SessionSummary, VerifyStatus, WC_ERR_EXPIRED,
    WC_ERR_UNSUPPORTED_CHAINS, WC_ERR_UNSUPPORTED_EVENTS, WC_ERR_UNSUPPORTED_METHODS,
    WC_ERR_USER_DISCONNECTED, WC_ERR_USER_REJECTED, build_approved_namespaces,
    validate_proposal_for, validate_session_request_for,
};
pub use relay::{RelayClient, RelayEventReceiver, RelaySubscriptionData};
pub use uri::PairingUri;

pub const DEFAULT_RELAY_URL: &str = "wss://relay.walletconnect.org";
pub const PROJECT_ID_ENV: &str = "DW_WALLETCONNECT_PROJECT_ID";

pub const DASHEVO_NAMESPACE: &str = "dashevo";
pub const DASHEVO_TESTNET_CHAIN: &str = "dashevo:dash-testnet-51";
pub const DASHEVO_MAINNET_CHAIN: &str = "dashevo:evo1";

pub const BIP122_NAMESPACE: &str = "bip122";
pub const BIP122_TESTNET_CHAIN: &str = "bip122:00000bafbc94add76cb75e2ec9289483";
pub const BIP122_MAINNET_CHAIN: &str = "bip122:00000ffd590b1485b3caadc19b22e637";

pub const METHOD_GET_IDENTITIES: &str = "dashevo_getIdentities";
pub const METHOD_APP_CONNECT: &str = "dashevo_appConnect";

/// Network policy for a WalletConnect v2 client instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WalletConnectNetwork {
    #[default]
    Testnet,
    Mainnet,
}

impl WalletConnectNetwork {
    pub const fn dashevo_chain(self) -> &'static str {
        match self {
            Self::Testnet => DASHEVO_TESTNET_CHAIN,
            Self::Mainnet => DASHEVO_MAINNET_CHAIN,
        }
    }

    pub const fn bip122_chain(self) -> &'static str {
        match self {
            Self::Testnet => BIP122_TESTNET_CHAIN,
            Self::Mainnet => BIP122_MAINNET_CHAIN,
        }
    }
}

pub fn wallet_metadata_for(network: WalletConnectNetwork) -> Metadata {
    let label = match network {
        WalletConnectNetwork::Testnet => "testnet",
        WalletConnectNetwork::Mainnet => "mainnet",
    };
    Metadata {
        name: "DashPay Desktop".into(),
        description: format!("DashPay Desktop experimental WalletConnect v2 wallet ({label})"),
        url: "https://www.dash.org/".into(),
        icons: vec!["https://www.dash.org/favicon.ico".into()],
    }
}

pub fn wallet_metadata() -> Metadata {
    wallet_metadata_for(WalletConnectNetwork::Testnet)
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("WalletConnect is disabled")]
    Disabled,
    #[error("WalletConnect is not configured")]
    MissingProjectId,
    #[error("invalid WalletConnect URI: {0}")]
    InvalidUri(String),
    #[error("unsupported namespace or chain: {0}")]
    UnsupportedNamespace(String),
    #[error("method not supported: {0}")]
    UnsupportedMethod(String),
    #[error("unsupported events: {0}")]
    UnsupportedEvents(String),
    #[error("mainnet is not supported")]
    MainnetNotSupported,
    #[error("User rejected")]
    UserRejected,
    #[error("request expired")]
    Expired,
    #[error("invalid or tampered envelope")]
    TamperedEnvelope,
    #[error("relay error: {0}")]
    Relay(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("storage error: {0}")]
    Storage(String),
}

impl Error {
    pub fn wc_code(&self) -> i64 {
        match self {
            Error::UserRejected => WC_ERR_USER_REJECTED,
            Error::MainnetNotSupported | Error::UnsupportedNamespace(_) => {
                WC_ERR_UNSUPPORTED_CHAINS
            }
            Error::UnsupportedMethod(_) => WC_ERR_UNSUPPORTED_METHODS,
            Error::UnsupportedEvents(_) => WC_ERR_UNSUPPORTED_EVENTS,
            Error::Expired => WC_ERR_EXPIRED,
            _ => WC_ERR_USER_REJECTED,
        }
    }
}
