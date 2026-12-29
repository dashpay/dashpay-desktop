//! Platform tokens of the wallet's identities (IPC layer): the watch list
//! with proved balances, and a token's transfers. Amounts are decimal
//! strings in the token's smallest unit; `decimals` places the point.

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub(super) fn parse_amount(amount: &str) -> Result<u64, crate::error::AppError> {
    amount.parse::<u64>().ok().filter(|v| *v > 0 && v.to_string() == amount)
        .ok_or_else(|| crate::error::AppError::invalid_argument("invalid token amount"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TokenTransferSource {
    Identity,
    Shielded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TokenTransferState {
    Done,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TokenTransferOutcome {
    /// The proved transfer document id, empty when execution has not been proved.
    pub id: String,
    pub token_id: String,
    pub amount: String,
    pub source: TokenTransferSource,
    pub recipient: String,
    pub state: TokenTransferState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TokenSourceName {
    /// This build's shortlist for the network; it cannot be removed.
    Default,
    /// Added by the user.
    Added,
}

impl From<engine::TokenSource> for TokenSourceName {
    fn from(s: engine::TokenSource) -> Self {
        match s {
            engine::TokenSource::Default => Self::Default,
            engine::TokenSource::Added => Self::Added,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TokenInfo {
    pub token_id: String,
    pub contract_id: String,
    pub position: u16,
    /// The contract's English singular name; empty when it has none.
    pub name: String,
    pub plural_name: String,
    pub decimals: u8,
    pub keeps_transfer_history: bool,
    pub has_shielded_pool: bool,
    pub transferable: bool,
    pub source: TokenSourceName,
}

impl From<engine::TokenInfo> for TokenInfo {
    fn from(t: engine::TokenInfo) -> Self {
        let engine::TokenInfo {
            token_id,
            contract_id,
            position,
            name,
            plural_name,
            decimals,
            keeps_transfer_history,
        has_shielded_pool,
        transferable,
            source,
        } = t;
        Self {
            token_id,
            contract_id,
            position,
            name,
            plural_name,
            decimals,
            keeps_transfer_history,
        has_shielded_pool,
        transferable,
            source: source.into(),
        }
    }
}

/// Why a listed token could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TokenUnreadableName {
    /// Platform proved it has no such token.
    NotFound,
    /// Platform's answer did not verify.
    Unverified,
}

impl From<engine::TokenUnreadable> for TokenUnreadableName {
    fn from(u: engine::TokenUnreadable) -> Self {
        match u {
            engine::TokenUnreadable::NotFound => Self::NotFound,
            engine::TokenUnreadable::Unverified => Self::Unverified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TokenBalance {
    pub token_id: String,
    pub source: TokenSourceName,
    /// The token as its contract configures it; `null` when it is
    /// unreadable (the row stays so the user can remove it).
    pub token: Option<TokenInfo>,
    /// Why `token` is `null`; `null` when the token was read.
    pub unreadable: Option<TokenUnreadableName>,
    /// Proved, in the token's smallest unit; `null` when the token is
    /// unreadable or Platform gave no proved answer.
    pub balance: Option<String>,
    pub shielded_balance: Option<String>,
    pub shielded_reserved: String,
}

impl From<engine::TokenBalance> for TokenBalance {
    fn from(b: engine::TokenBalance) -> Self {
        Self {
            token_id: b.token_id,
            source: b.source.into(),
            token: b.token.map(Into::into),
            unreadable: b.unreadable.map(Into::into),
            shielded_balance: b.shielded_balance.map(|v| v.to_string()),
            shielded_reserved: b.shielded_reserved.to_string(),
            balance: b.balance.map(|v| v.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TokenDirectionName {
    Received,
    Sent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TokenTransfer {
    pub id: String,
    pub direction: TokenDirectionName,
    /// The recipient of a send, the sender of a receipt.
    pub counterparty: String,
    pub amount: String,
    pub created_at_ms: Option<u64>,
    pub public_note: Option<String>,
}

impl From<engine::TokenTransfer> for TokenTransfer {
    fn from(t: engine::TokenTransfer) -> Self {
        Self {
            id: t.id,
            direction: match t.direction {
                engine::TokenDirection::Received => TokenDirectionName::Received,
                engine::TokenDirection::Sent => TokenDirectionName::Sent,
            },
            counterparty: t.counterparty,
            amount: t.amount.to_string(),
            created_at_ms: t.created_at_ms,
            public_note: t.public_note,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TokenHistory {
    pub token: TokenInfo,
    /// Whether Platform keeps this token's transfer history.
    pub kept: bool,
    pub transfers: Vec<TokenTransfer>,
}

impl From<engine::TokenHistory> for TokenHistory {
    fn from(h: engine::TokenHistory) -> Self {
        Self {
            token: h.token.into(),
            kept: h.kept,
            transfers: h.transfers.into_iter().map(Into::into).collect(),
        }
    }
}
