//! Username marketplace: browse, buy, list and transfer DPNS names.
//!
//! The SDK (`platform_wallet::dpns_marketplace`) does the DPNS queries and
//! document-history assembly. This module wraps those into the `DashPay`
//! facade, converting SDK types to the engine's public records.

use dpp::fee::Credits;
use dpp::prelude::Identifier;
use platform_wallet::PlatformWalletError;
use platform_wallet::wallet::identity::network::{
    DpnsDomainState, DpnsNameHistoryEvent, DpnsNameHistoryEventKind,
};

use super::dashpay::DashPay;
use super::errors::{IdentityError, PlatformError};
use super::flows::{BudgetPurpose, DOCUMENT_10K_CREDITS};
use super::lease::CallQuote;
use super::registration_flow::parse_identity;
use crate::bounded_read::{abortable, bounded, read_budget, read_handles};

type NameError = super::errors::NameError;

fn pw(e: PlatformWalletError) -> NameError {
    NameError::from(PlatformError::from(e))
}

/// A DPNS name with its marketplace state, returned by browse and detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceName {
    pub document_id: String,
    pub label: String,
    pub normalized_label: String,
    pub owner_id: String,
    pub price: Option<Credits>,
    pub created_at_ms: Option<u64>,
    pub updated_at_ms: Option<u64>,
    pub transferred_at_ms: Option<u64>,
}

impl From<DpnsDomainState> for MarketplaceName {
    fn from(d: DpnsDomainState) -> Self {
        Self {
            document_id: d
                .document_id
                .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
            label: d.label,
            normalized_label: d.normalized_label,
            owner_id: d
                .owner_id
                .to_string(dpp::platform_value::string_encoding::Encoding::Base58),
            price: d.price,
            created_at_ms: d.created_at_ms,
            updated_at_ms: d.updated_at_ms,
            transferred_at_ms: d.transferred_at_ms,
        }
    }
}

/// One event in a name's trade history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceHistoryEvent {
    pub kind: MarketplaceHistoryKind,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceHistoryKind {
    Registered,
    PriceSet {
        price: Credits,
    },
    Purchased {
        price: Credits,
        seller: String,
        buyer: String,
    },
    Transferred {
        from: String,
        to: String,
    },
}

fn id_str(id: &Identifier) -> String {
    id.to_string(dpp::platform_value::string_encoding::Encoding::Base58)
}

impl From<DpnsNameHistoryEvent> for MarketplaceHistoryEvent {
    fn from(e: DpnsNameHistoryEvent) -> Self {
        Self {
            at_ms: e.at_ms,
            kind: match e.kind {
                DpnsNameHistoryEventKind::Registered => MarketplaceHistoryKind::Registered,
                DpnsNameHistoryEventKind::PriceSet { price } => {
                    MarketplaceHistoryKind::PriceSet { price }
                }
                DpnsNameHistoryEventKind::Purchased {
                    price,
                    seller,
                    buyer,
                } => MarketplaceHistoryKind::Purchased {
                    price,
                    seller: id_str(&seller),
                    buyer: id_str(&buyer),
                },
                DpnsNameHistoryEventKind::Transferred { from, to } => {
                    MarketplaceHistoryKind::Transferred {
                        from: id_str(&from),
                        to: id_str(&to),
                    }
                }
            },
        }
    }
}

/// What a purchase at `price` may charge: the price plus one document
/// transition's fee reserve. `grant_request` sizes the grant with it.
pub(super) fn purchase_credits(price: Credits) -> Result<Credits, PlatformError> {
    price
        .checked_add(DOCUMENT_10K_CREDITS)
        .ok_or(PlatformError::InvalidArgument {
            detail: "price overflow".into(),
        })
}

async fn verify_username_refresh(
    has_main_name: bool,
    owns_name: impl Future<Output = Result<bool, PlatformWalletError>>,
) -> Result<(), NameError> {
    if !has_main_name && owns_name.await.map_err(pw)? {
        return Err(PlatformError::Unavailable.into());
    }
    Ok(())
}

impl DashPay {
    pub async fn refresh_usernames(&self, identity: String) -> Result<(), NameError> {
        let wallet_id = self.wallet_id();
        self.on_wallet(move |session, _, wallet| async move {
            let owner = parse_identity(&identity)?;
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                wallet
                    .identity()
                    .sync_dpns_marketplace()
                    .await
                    .map_err(pw)?;
                let current = session
                    .identity_summaries_live(wallet_id)
                    .await
                    .map_err(PlatformError::from)?
                    .into_iter()
                    .find(|summary| summary.identity == identity)
                    .ok_or(PlatformError::Identity(IdentityError::NotFound))?;
                verify_username_refresh(current.main_name.is_some(), async {
                    let states = wallet
                        .identity()
                        .dpns_domain_states_for_identity(&owner, Some(1))
                        .await?;
                    Ok(!states.is_empty())
                })
                .await
            })
            .await
            .map_err(|_| PlatformError::Timeout)?
        })
        .await
    }

    /// Browse DPNS names by prefix, returning marketplace state.
    /// An empty prefix browses alphabetically. `start_after` is the last
    /// returned document id for cursor pagination.
    pub async fn search_marketplace_names(
        &self,
        prefix: String,
        limit: u32,
        start_after: Option<String>,
    ) -> Result<Vec<MarketplaceName>, NameError> {
        let limit = limit.min(100);
        let start_after_id = start_after
            .map(|s| {
                Identifier::from_string(&s, dpp::platform_value::string_encoding::Encoding::Base58)
                    .map_err(|_| {
                        NameError::from(PlatformError::InvalidArgument {
                            detail: "invalid start_after document id".into(),
                        })
                    })
            })
            .transpose()?;
        self.on_wallet(move |_, _, wallet| async move {
            let states = wallet
                .identity()
                .search_dpns_names_with_state(&prefix, Some(limit), start_after_id)
                .await
                .map_err(pw)?;
            Ok(states.into_iter().map(MarketplaceName::from).collect())
        })
        .await
    }

    /// Fetch the marketplace state of a single DPNS name, within
    /// `READ_BUDGET` (`platform.timeout`).
    pub async fn marketplace_name_state(
        &self,
        name: String,
    ) -> Result<Option<MarketplaceName>, NameError> {
        let (cancel, start) = read_handles();
        let read = self.on_wallet(move |_, _, wallet| {
            abortable(start, async move {
                let state = wallet.identity().dpns_name_state(&name).await.map_err(pw)?;
                Ok(state.map(MarketplaceName::from))
            })
        });
        bounded(read_budget(&self.session), &cancel, read).await
    }

    /// The trade history of a DPNS name: registrations, price changes,
    /// purchases and transfers, ordered by block time.
    pub async fn marketplace_name_history(
        &self,
        name: String,
    ) -> Result<Vec<MarketplaceHistoryEvent>, NameError> {
        self.on_wallet(move |_, _, wallet| async move {
            let events = wallet
                .identity()
                .dpns_name_history(&name)
                .await
                .map_err(pw)?;
            Ok(events
                .into_iter()
                .map(MarketplaceHistoryEvent::from)
                .collect())
        })
        .await
    }

    /// List a DPNS name for sale at `price` credits. Needs a grant the user
    /// gave a credential for: whoever pays the price owns the name.
    pub async fn set_name_price(
        &self,
        identity: String,
        name: String,
        price: Credits,
        grant: String,
    ) -> Result<MarketplaceName, NameError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let identity_id = parse_identity(&identity)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, _, wallet| async move {
            let (index, _) = super::withdrawal::own(&wallet, identity_id)
                .await
                .map_err(NameError::from)?;
            let lease = session
                .begin_asked_lease(wallet_id, super::flows::FlowKind::MarketplaceTrade, grant)
                .await
                .map_err(PlatformError::from)?;
            let quote = CallQuote {
                purpose: BudgetPurpose::Credits,
                amount: DOCUMENT_10K_CREDITS,
            };
            let permit = lease
                .call_permit("set_name_price", Some(quote))
                .map_err(PlatformError::from)?;
            let signer = permit
                .identity_signer(&[index])
                .map_err(PlatformError::from)?;
            let result = wallet
                .identity()
                .set_dpns_name_price(&identity_id, &name, price, &signer)
                .await;
            drop(signer);
            permit.finish(result.is_ok());
            drop(lease);
            Ok(MarketplaceName::from(result.map_err(pw)?.value))
        })
        .await
    }

    /// Remove a DPNS name from sale.
    pub async fn delist_name(
        &self,
        identity: String,
        name: String,
        grant: String,
    ) -> Result<MarketplaceName, NameError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let identity_id = parse_identity(&identity)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, _, wallet| async move {
            let (index, _) = super::withdrawal::own(&wallet, identity_id)
                .await
                .map_err(NameError::from)?;
            let lease = session
                .begin_lease(
                    wallet_id,
                    super::flows::FlowKind::MarketplaceTrade,
                    &[grant],
                )
                .await
                .map_err(PlatformError::from)?;
            let quote = CallQuote {
                purpose: BudgetPurpose::Credits,
                amount: DOCUMENT_10K_CREDITS,
            };
            let permit = lease
                .call_permit("delist_name", Some(quote))
                .map_err(PlatformError::from)?;
            let signer = permit
                .identity_signer(&[index])
                .map_err(PlatformError::from)?;
            let result = wallet
                .identity()
                .delist_dpns_name(&identity_id, &name, &signer)
                .await;
            drop(signer);
            permit.finish(result.is_ok());
            drop(lease);
            Ok(MarketplaceName::from(result.map_err(pw)?.value))
        })
        .await
    }

    /// Purchase a DPNS name at `expected_price` credits.
    pub async fn purchase_name(
        &self,
        identity: String,
        name: String,
        expected_price: Credits,
        grant: String,
    ) -> Result<MarketplaceName, NameError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let identity_id = parse_identity(&identity)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, _, wallet| async move {
            let (index, _) = super::withdrawal::own(&wallet, identity_id)
                .await
                .map_err(NameError::from)?;
            let total = purchase_credits(expected_price)?;
            let lease = session
                .begin_lease(
                    wallet_id,
                    super::flows::FlowKind::MarketplaceTrade,
                    &[grant],
                )
                .await
                .map_err(PlatformError::from)?;
            let quote = CallQuote {
                purpose: BudgetPurpose::Credits,
                amount: total,
            };
            let permit = lease
                .call_permit("purchase_name", Some(quote))
                .map_err(PlatformError::from)?;
            let signer = permit
                .identity_signer(&[index])
                .map_err(PlatformError::from)?;
            let result = wallet
                .identity()
                .purchase_dpns_name(&identity_id, &name, expected_price, &signer)
                .await;
            drop(signer);
            permit.finish(result.is_ok());
            drop(lease);
            Ok(MarketplaceName::from(result.map_err(pw)?.value))
        })
        .await
    }

    /// Transfer a DPNS name to another identity. Needs a grant the user gave
    /// a credential for.
    pub async fn transfer_name(
        &self,
        identity: String,
        name: String,
        recipient: String,
        grant: String,
    ) -> Result<MarketplaceName, NameError> {
        self.session.refuse_platform_funds(self.wallet_id)?;
        let identity_id = parse_identity(&identity)?;
        let recipient_id = parse_identity(&recipient)?;
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, _, wallet| async move {
            let (index, _) = super::withdrawal::own(&wallet, identity_id)
                .await
                .map_err(NameError::from)?;
            let lease = session
                .begin_asked_lease(wallet_id, super::flows::FlowKind::MarketplaceTrade, grant)
                .await
                .map_err(PlatformError::from)?;
            let quote = CallQuote {
                purpose: BudgetPurpose::Credits,
                amount: DOCUMENT_10K_CREDITS,
            };
            let permit = lease
                .call_permit("transfer_name", Some(quote))
                .map_err(PlatformError::from)?;
            let signer = permit
                .identity_signer(&[index])
                .map_err(PlatformError::from)?;
            let result = wallet
                .identity()
                .transfer_dpns_name(&identity_id, &name, &recipient_id, &signer)
                .await;
            drop(signer);
            permit.finish(result.is_ok());
            drop(lease);
            Ok(MarketplaceName::from(result.map_err(pw)?.value))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_skipped_marketplace_page_is_not_evidence_of_an_empty_identity() {
        use std::future::ready;

        let failed = PlatformWalletError::InvalidIdentityData("page unavailable".into());
        assert!(
            verify_username_refresh(false, ready(Err(failed)))
                .await
                .is_err()
        );
        assert!(
            verify_username_refresh(false, ready(Ok(true)))
                .await
                .is_err()
        );
        verify_username_refresh(false, ready(Ok(false)))
            .await
            .unwrap();
        verify_username_refresh(true, async { panic!("name is already visible") })
            .await
            .unwrap();
    }

    /// Giving a username away and offering it for sale ask for a credential
    /// although their fee is far under the signing window's limit; buying
    /// one and taking an offer down do not. Without Platform here, a write
    /// past its grant fails on the network.
    #[test]
    fn a_username_leaves_only_under_a_grant_a_credential_was_given_for() {
        use crate::platform::lease::session_tests::{PASS, fixture};
        use dpp::identity::Identity;
        use dpp::identity::v0::IdentityV0;
        use dpp::platform_value::string_encoding::Encoding;
        use dw_vault::{Credential, GrantKind, GrantPurpose};

        let f = fixture(true);
        let (wallet, me) = (f.wallet, Identifier::new([7; 32]));
        let manager = f.session.manager().unwrap();
        f.engine.block_on(async move {
            let w = manager.get_wallet(&wallet.0).await.unwrap();
            let mut state = w.state_mut().await;
            let identity = Identity::V0(IdentityV0 {
                id: me,
                public_keys: Default::default(),
                balance: 0,
                revision: 0,
            });
            (state.identity_manager)
                .add_identity(identity, 0, wallet.0, w.persister())
                .unwrap();
        });
        let dp = f.session.dashpay(wallet);
        let id = me.to_string(Encoding::Base58);
        let to = Identifier::new([8; 32]).to_string(Encoding::Base58);
        let live = |g: &str| {
            (f.session.vault())
                .check_grant(g, GrantKind::PlatformOp, Some(&wallet.0))
                .is_ok()
        };
        let give = |g: String| {
            let r = dp.transfer_name(id.clone(), "alice".into(), to.clone(), g);
            f.engine.block_on(r).unwrap_err()
        };
        let offer = |g: String| {
            let r = dp.set_name_price(id.clone(), "alice".into(), 1, g);
            f.engine.block_on(r).unwrap_err()
        };
        let asks = NameError::Platform(PlatformError::NeedsGrant {
            purpose: BudgetPurpose::Credits,
        });
        let window = f.platform_op(0, DOCUMENT_10K_CREDITS);
        assert_eq!(give(window.clone()), asks);
        assert_eq!(offer(window.clone()), asks);
        assert!(live(&window), "a refusal keeps the grant");
        for hand_over in [&give as &dyn Fn(String) -> NameError, &offer] {
            let typed = f.grant(
                GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits: DOCUMENT_10K_CREDITS,
                },
                Credential::Passphrase(PASS),
            );
            assert_ne!(hand_over(typed.clone()), asks);
            assert!(!live(&typed), "used by the write");
        }
        let taken_down = dp.delist_name(id.clone(), "alice".into(), window.clone());
        assert_ne!(f.engine.block_on(taken_down).unwrap_err(), asks);
        assert!(!live(&window), "used by the write");
        let window = f.platform_op(0, purchase_credits(1).unwrap());
        let bought = dp.purchase_name(id, "alice".into(), 1, window.clone());
        assert_ne!(f.engine.block_on(bought).unwrap_err(), asks);
        assert!(!live(&window), "used by the write");
    }

    #[test]
    fn a_purchase_charges_the_price_plus_one_document_reserve() {
        assert_eq!(purchase_credits(0), Ok(DOCUMENT_10K_CREDITS));
        assert_eq!(
            purchase_credits(5_000_000_000),
            Ok(5_000_000_000 + DOCUMENT_10K_CREDITS)
        );
        assert!(matches!(
            purchase_credits(Credits::MAX),
            Err(PlatformError::InvalidArgument { .. })
        ));
    }
}
