use super::{engine, mirror_enum};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MnWithdrawalKey {
    Owner,
    Payout,
}
mirror_both!(engine::WithdrawalKeyChoice => MnWithdrawalKey { Owner, Payout });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MnWithdrawalMark {
    Received,
    NotReceived,
}
mirror_both!(engine::WithdrawalMark => MnWithdrawalMark { Received, NotReceived });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MnWithdrawalState {
    Signed,
    Sent,
    Refused,
    Superseded,
    CouldntConfirm,
    MarkedReceived,
    MarkedNotReceived,
    Done,
    SiblingPaid,
    NotExecuted,
}
mirror_enum!(engine::CreditWithdrawalState => MnWithdrawalState {
    Signed, Sent, Refused, Superseded, CouldntConfirm, MarkedReceived, MarkedNotReceived,
    Done, SiblingPaid, NotExecuted,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MnDocumentStatus {
    Queued,
    Pooled,
    Broadcasted,
    Complete,
    Expired,
    Failed,
    Unknown,
}
mirror_enum!(dw_engine::platform::WithdrawalStatus => MnDocumentStatus {
    Queued, Pooled, Broadcasted, Complete, Expired, Failed, Unknown,
});

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MnWithdrawal {
    pub id: String,
    pub pro_tx_hash: String,
    pub key: MnWithdrawalKey,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub credits: u64,
    pub expected_duffs: u64,
    pub destination: Option<String>,
    pub paid_to: Option<String>,
    pub state: MnWithdrawalState,
    pub state_reason: Option<String>,
    pub document_status: Option<MnDocumentStatus>,
    pub late_proof_link: Option<String>,
}

impl From<engine::CreditWithdrawal> for MnWithdrawal {
    fn from(record: engine::CreditWithdrawal) -> Self {
        Self {
            id: record.id,
            pro_tx_hash: record.pro_tx_hash,
            key: record.key.into(),
            credits: record.credits,
            expected_duffs: record.expected_duffs,
            destination: record.destination.or(record.expected_destination),
            paid_to: record.paid_to,
            state: record.state.into(),
            state_reason: record.state_reason,
            document_status: record.document_status.map(Into::into),
            late_proof_link: record.late_proof_link,
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MnCheckingReason {
    PlatformBehind,
    PayoutChangePending,
    PayoutChangeAbandoned,
    PayoutChangeUnconfirmed,
    OwnerPayoutP2sh,
    UnknownProtocol,
    Unverified,
    SpvUnsynced,
}
mirror_enum!(engine::WithdrawalCheckingReason => MnCheckingReason {
    PlatformBehind, PayoutChangePending, PayoutChangeAbandoned, PayoutChangeUnconfirmed,
    OwnerPayoutP2sh, UnknownProtocol, Unverified, SpvUnsynced,
});

#[derive(Debug, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MnDestination {
    Fixed { address: String },
    Checking { reason: MnCheckingReason },
}

impl From<engine::WithdrawalDestinationCheck> for MnDestination {
    fn from(check: engine::WithdrawalDestinationCheck) -> Self {
        match check {
            engine::WithdrawalDestinationCheck::Fixed { address, .. } => Self::Fixed { address },
            engine::WithdrawalDestinationCheck::Checking { reason } => Self::Checking {
                reason: reason.into(),
            },
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MnKeySource {
    KeychainOwner { index: u32 },
    AttachedOwner,
    WalletPayout { path: String },
    AttachedPayout,
}

impl From<engine::WithdrawalKeySource> for MnKeySource {
    fn from(source: engine::WithdrawalKeySource) -> Self {
        use engine::WithdrawalKeySource as Source;
        match source {
            Source::KeychainOwner { index } => Self::KeychainOwner { index },
            Source::AttachedOwner => Self::AttachedOwner,
            Source::WalletPayout { path } => Self::WalletPayout { path },
            Source::AttachedPayout => Self::AttachedPayout,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MnHeldKey {
    pub source: MnKeySource,
    pub identity_key_id: u32,
}

impl From<engine::HeldWithdrawalKey> for MnHeldKey {
    fn from(key: engine::HeldWithdrawalKey) -> Self {
        Self {
            source: key.source.into(),
            identity_key_id: key.identity_key_id,
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MnWithdrawalQuote {
    pub pro_tx_hash: String,
    pub owner_key: Option<MnHeldKey>,
    pub payout_key: Option<MnHeldKey>,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub claimable_credits: u64,
    pub expected_duffs: Option<u64>,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub min_credits: u64,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub fee_credits: u64,
    pub owner_destination: Option<MnDestination>,
    pub payout_destination: Option<MnDestination>,
    pub open: Option<MnWithdrawal>,
}

impl From<engine::WithdrawalQuote> for MnWithdrawalQuote {
    fn from(quote: engine::WithdrawalQuote) -> Self {
        Self {
            pro_tx_hash: quote.pro_tx_hash,
            owner_key: quote.owner_key.map(Into::into),
            payout_key: quote.payout_keys.into_iter().next().map(Into::into),
            claimable_credits: quote.claimable_credits,
            expected_duffs: quote.expected_duffs,
            min_credits: quote.rules.min_credits,
            fee_credits: quote.rules.fee_credits,
            owner_destination: quote.owner_destination.map(Into::into),
            payout_destination: quote.payout_destination.map(Into::into),
            open: quote.open.map(Into::into),
        }
    }
}

#[derive(Deserialize, TS)]
#[serde(
    tag = "key",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum MnWithdrawalTarget {
    Owner {
        reviewed_address: String,
    },
    Payout {
        destination: String,
        reviewed_key: MnHeldKey,
    },
}

impl MnWithdrawalTarget {
    pub(crate) fn into_signing_args(
        self,
    ) -> Result<(engine::WithdrawalReview, Option<String>), crate::error::AppError> {
        match self {
            Self::Owner { reviewed_address } => Ok((
                engine::WithdrawalReview::Owner {
                    address: reviewed_address,
                },
                None,
            )),
            Self::Payout {
                destination,
                reviewed_key,
            } => {
                let source = match reviewed_key.source {
                    MnKeySource::WalletPayout { path } => {
                        engine::WithdrawalKeySource::WalletPayout { path }
                    }
                    MnKeySource::AttachedPayout => engine::WithdrawalKeySource::AttachedPayout,
                    _ => {
                        return Err(dw_engine::EngineError::InvalidArgument(
                            "expected a payout key".into(),
                        )
                        .into());
                    }
                };
                Ok((
                    engine::WithdrawalReview::Payout {
                        identity_key_id: reviewed_key.identity_key_id,
                        source,
                    },
                    Some(destination),
                ))
            }
        }
    }
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MnWithdrawalReview {
    pub purpose: crate::api::vault::GrantPurposeSpec,
    pub expected_duffs: u64,
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MnWithdrawalRequest {
    pub pro_tx_hash: String,
    pub target: MnWithdrawalTarget,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub credits: u64,
    #[serde(with = "crate::dto::credits")]
    #[ts(type = "string")]
    pub fee_credits: u64,
}
