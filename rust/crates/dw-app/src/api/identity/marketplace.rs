//! Username marketplace: browse, name details and trade history (IPC layer).

use dw_engine::platform as engine;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceName {
    pub document_id: String,
    pub label: String,
    pub normalized_label: String,
    pub owner_id: String,
    /// Listed sale price in credits; `null` = not for sale.
    pub price: Option<String>,
    pub created_at_ms: Option<u64>,
    pub updated_at_ms: Option<u64>,
    pub transferred_at_ms: Option<u64>,
}

impl From<engine::MarketplaceName> for MarketplaceName {
    fn from(m: engine::MarketplaceName) -> Self {
        Self {
            document_id: m.document_id,
            label: m.label,
            normalized_label: m.normalized_label,
            owner_id: m.owner_id,
            price: m.price.map(|p| p.to_string()),
            created_at_ms: m.created_at_ms,
            updated_at_ms: m.updated_at_ms,
            transferred_at_ms: m.transferred_at_ms,
        }
    }
}

/// What a pasted private key of another identity can do for its usernames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OldIdentityCheck {
    NotAKey,
    WrongNetwork,
    NoIdentity,
    /// The key is of the identity the username would move to.
    SameIdentity,
    MasterKey {
        identity: String,
    },
    KeyCannotSign {
        identity: String,
    },
    NoUsernames {
        identity: String,
    },
    /// `names` (at least one) can move with this key.
    Ready {
        identity: String,
        names: Vec<String>,
    },
}

impl From<engine::OldIdentityCheck> for OldIdentityCheck {
    fn from(c: engine::OldIdentityCheck) -> Self {
        use engine::OldIdentityCheck as E;
        match c {
            E::NotAKey => Self::NotAKey,
            E::WrongNetwork => Self::WrongNetwork,
            E::NoIdentity => Self::NoIdentity,
            E::SameIdentity => Self::SameIdentity,
            E::MasterKey { identity } => Self::MasterKey { identity },
            E::KeyCannotSign { identity } => Self::KeyCannotSign { identity },
            E::NoUsernames { identity } => Self::NoUsernames { identity },
            E::Ready { identity, names } => Self::Ready { identity, names },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceHistoryEvent {
    pub kind: MarketplaceHistoryKindName,
    pub at_ms: u64,
    /// For `priceSet` and `purchased`: the credit amount as a decimal string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
    /// For `purchased`: the seller's identity id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seller: Option<String>,
    /// For `purchased`: the buyer's identity id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buyer: Option<String>,
    /// For `transferred`: the sender's identity id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// For `transferred`: the recipient's identity id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MarketplaceHistoryKindName {
    Registered,
    PriceSet,
    Purchased,
    Transferred,
}

impl From<engine::MarketplaceHistoryEvent> for MarketplaceHistoryEvent {
    fn from(e: engine::MarketplaceHistoryEvent) -> Self {
        use engine::MarketplaceHistoryKind as K;
        match e.kind {
            K::Registered => Self {
                kind: MarketplaceHistoryKindName::Registered,
                at_ms: e.at_ms,
                price: None,
                seller: None,
                buyer: None,
                from: None,
                to: None,
            },
            K::PriceSet { price } => Self {
                kind: MarketplaceHistoryKindName::PriceSet,
                at_ms: e.at_ms,
                price: Some(price.to_string()),
                seller: None,
                buyer: None,
                from: None,
                to: None,
            },
            K::Purchased {
                price,
                seller,
                buyer,
            } => Self {
                kind: MarketplaceHistoryKindName::Purchased,
                at_ms: e.at_ms,
                price: Some(price.to_string()),
                seller: Some(seller),
                buyer: Some(buyer),
                from: None,
                to: None,
            },
            K::Transferred { from, to } => Self {
                kind: MarketplaceHistoryKindName::Transferred,
                at_ms: e.at_ms,
                price: None,
                seller: None,
                buyer: None,
                from: Some(from),
                to: Some(to),
            },
        }
    }
}
