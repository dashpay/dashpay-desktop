//! What the token reads ask of Platform, behind a seam (as
//! `names_net.rs`): [`SdkTokens`] asks the SDK, every answer proved;
//! `tokens_tests.rs` scripts it. Not part of the facade.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use dash_sdk::drive::query::{OrderClause, WhereClause, WhereOperator};
use dash_sdk::platform::tokens::identity_token_balances::{
    IdentityTokenBalances, IdentityTokenBalancesQuery,
};
use dash_sdk::platform::{DocumentQuery, Fetch, FetchMany};
use dpp::balances::credits::TokenAmount;
use dpp::data_contract::DataContract;
use dpp::data_contract::accessors::v1::DataContractV1Getters;
use dpp::data_contract::associated_token::token_configuration::TokenConfiguration;
use dpp::data_contract::associated_token::token_configuration::accessors::v0::TokenConfigurationV0Getters;
use dpp::data_contract::associated_token::token_configuration::accessors::v1::TokenConfigurationV1Getters;
use dpp::data_contract::associated_token::token_configuration_convention::accessors::v0::TokenConfigurationConventionV0Getters;
use dpp::data_contract::associated_token::token_configuration_localization::accessors::v0::TokenConfigurationLocalizationV0Getters;
use dpp::data_contract::associated_token::token_keeps_history_rules::accessors::v0::TokenKeepsHistoryRulesV0Getters;
use dpp::document::{Document, DocumentV0Getters};
use dpp::platform_value::Value;
use dpp::platform_value::btreemap_extensions::BTreeValueMapHelper;
use dpp::prelude::Identifier;
use dpp::system_data_contracts::token_history_contract;
use dpp::tokens::contract_info::TokenContractInfo;
use dpp::tokens::contract_info::v0::TokenContractInfoV0Accessors;

use super::errors::PlatformError;

/// The token-history contract's document type for transfers.
const TRANSFER: &str = "transfer";

/// What the wallet shows of a token's configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TokenConfig {
    pub(crate) singular: String,
    pub(crate) plural: String,
    pub(crate) decimals: u8,
    pub(crate) keeps_transfer_history: bool,
    pub(crate) has_shielded_pool: bool,
    pub(crate) transferable: bool,
}

/// One transfer document of the token-history contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawTransfer {
    pub(crate) document: Identifier,
    pub(crate) sender: Identifier,
    pub(crate) recipient: Identifier,
    pub(crate) amount: u64,
    pub(crate) created_at_ms: Option<u64>,
    pub(crate) public_note: Option<String>,
}

pub(crate) trait TokenNet: Send + Sync {
    /// The token's contract and position, proved; `None` when Platform
    /// has no such token.
    fn contract_info(
        &self,
        token: Identifier,
    ) -> impl Future<Output = Result<Option<(Identifier, u16)>, PlatformError>> + Send;
    /// The configuration at `position` of `contract`, proved; `None` when
    /// the contract or the position is absent.
    fn token_config(
        &self,
        contract: Identifier,
        position: u16,
    ) -> impl Future<Output = Result<Option<TokenConfig>, PlatformError>> + Send;
    /// The identity's balance of each of `tokens`, proved: `Some(None)` is
    /// a proved absence, a missing key an answer Platform did not give.
    fn balances(
        &self,
        identity: Identifier,
        tokens: Vec<Identifier>,
    ) -> impl Future<Output = Result<BTreeMap<Identifier, Option<u64>>, PlatformError>> + Send;
    /// The token's transfers to (`incoming`) or from the identity, newest
    /// first, at most `limit`, proved.
    fn transfers(
        &self,
        token: Identifier,
        identity: Identifier,
        incoming: bool,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<RawTransfer>, PlatformError>> + Send;
}

/// The wallet's view of `config`: its English names (the first
/// localization without one, empty without any or for one that can't stand in
/// a sentence; dpp's own `_or_default` accessors panic then), decimals and whether Platform keeps its transfer
/// history.
pub(crate) fn config_of(config: &TokenConfiguration) -> TokenConfig {
    let conventions = config.conventions();
    let localizations = conventions.localizations();
    let names = (localizations.get("en"))
        .or_else(|| localizations.values().next())
        .map(|l| {
            let name = |raw| dw_uri::text::quotable_name(raw).unwrap_or_default();
            (name(l.singular_form()), name(l.plural_form()))
        });
    let (singular, plural) = names.unwrap_or_default();
    TokenConfig {
        singular,
        plural,
        decimals: conventions.decimals(),
        has_shielded_pool: config.has_shielded_pool(),
        transferable: config.is_transferable(),
        keeps_transfer_history: config.keeps_history().keeps_transfer_history(),
    }
}

/// A transfer document's fields; `None` for one that lacks them.
pub(crate) fn transfer_of(d: &Document) -> Option<RawTransfer> {
    let p = d.properties();
    Some(RawTransfer {
        document: d.id(),
        sender: d.owner_id(),
        recipient: p.get_identifier("toIdentityId").ok()?,
        amount: p.get_integer::<u64>("amount").ok()?,
        created_at_ms: d.created_at(),
        public_note: p.get_optional_string("publicNote").ok().flatten(),
    })
}

pub(crate) struct SdkTokens(pub(crate) Arc<dash_sdk::Sdk>);

impl TokenNet for SdkTokens {
    async fn contract_info(
        &self,
        token: Identifier,
    ) -> Result<Option<(Identifier, u16)>, PlatformError> {
        let info = TokenContractInfo::fetch(&self.0, token).await?;
        Ok(info.map(|i| (i.contract_id(), i.token_contract_position())))
    }

    async fn token_config(
        &self,
        contract: Identifier,
        position: u16,
    ) -> Result<Option<TokenConfig>, PlatformError> {
        let Some(contract) = DataContract::fetch(&self.0, contract).await? else {
            return Ok(None);
        };
        Ok(contract.tokens().get(&position).map(config_of))
    }

    async fn balances(
        &self,
        identity: Identifier,
        tokens: Vec<Identifier>,
    ) -> Result<BTreeMap<Identifier, Option<u64>>, PlatformError> {
        let query = IdentityTokenBalancesQuery {
            identity_id: identity,
            token_ids: tokens,
        };
        let found: IdentityTokenBalances = TokenAmount::fetch_many(&self.0, query).await?;
        Ok(found.0.into_iter().collect())
    }

    async fn transfers(
        &self,
        token: Identifier,
        identity: Identifier,
        incoming: bool,
        limit: u32,
    ) -> Result<Vec<RawTransfer>, PlatformError> {
        let contract = DataContract::fetch(&self.0, token_history_contract::ID)
            .await?
            .ok_or(PlatformError::Unavailable)?;
        let party = if incoming { "toIdentityId" } else { "$ownerId" };
        let mut query = DocumentQuery::new(Arc::new(contract), TRANSFER)
            .map_err(|e| PlatformError::from(dash_sdk::Error::from(e)))?
            .with_where(WhereClause {
                field: "tokenId".into(),
                operator: WhereOperator::Equal,
                value: Value::Identifier(token.to_buffer()),
            })
            .with_where(WhereClause {
                field: party.into(),
                operator: WhereOperator::Equal,
                value: Value::Identifier(identity.to_buffer()),
            })
            .with_order_by(OrderClause {
                field: "$createdAt".into(),
                ascending: false,
            });
        query.limit = limit;
        let found = Document::fetch_many(&self.0, query).await?;
        Ok(found
            .into_values()
            .flatten()
            .filter_map(|d| transfer_of(&d))
            .collect())
    }
}
