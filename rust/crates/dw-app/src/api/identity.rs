//! DashPay identities, registration, names, credits, invitations and leases.
//!
//! dw-ffi does not bind DashPay, so these records are designed here from
//! the engine's (`dw-engine/src/platform`): camelCase mirrors with
//! exhaustive `From`s, credits as decimal strings, duffs as numbers. A
//! `grant` argument is a vault grant id or a lease id (`beginFlow`'s result);
//! neither is a secret. Invitation links are bearer secrets: they are wrapped
//! the moment they arrive and never logged.

pub(crate) mod credits;
pub(crate) mod flows;
mod invitations;
mod keys;
mod marketplace;
mod names;
mod platform_addresses;
mod registration;
pub(crate) mod send_route;
mod shielded;
mod startup;
mod tokens;
mod unfinished;

use dw_engine::platform::{BearerSecret, FlowKind};

use self::credits::{
    CostTable, PendingTopUp, StuckTopUpFunding, TopUpFromPlatformOutcome, TopUpFromPlatformQuote,
    TopUpOutcome, TopUpQuote, WithdrawAmount, WithdrawOutcome, WithdrawQuote,
    WithdrawToPlatformOutcome, WithdrawToPlatformQuote, Withdrawal,
};
use self::flows::{GrantAction, GrantRequest};
use self::invitations::InvitationStatus;
use self::keys::{FoundIdentity, IdentityDetail, IdentityRefresh, IdentitySummary};
use self::marketplace::{MarketplaceHistoryEvent, MarketplaceName, OldIdentityCheck, TakeoverCheck};
use self::names::{ContestStatus, NameAvailability, NameOutcome, UserHit, UsernameCheck};
use self::platform_addresses::{
    IncomingTransfer, MoveToCoreOutcome, MoveToCoreQuote, PendingPlatformFund, PlatformActivity,
    PlatformAddressBalance, PlatformAddressRow, PlatformCancelQuote, PlatformFundOutcome,
    PlatformFundQuote, PlatformReceiveAddress, PlatformSendOutcome, PlatformSendQuote,
    PlatformShieldOutcome, PlatformShieldQuote, PurchaseIntent, PurchaseMove, TipBinding,
    TopUpIntent,
};
use self::registration::{
    FaucetLockKey, FinishReport, RegistrationQuote, RegistrationRequest, RegistrationStatus,
};
use self::send_route::{SendRouteQuote, SendRouteSource, SendRouteView};
pub(crate) use self::shielded::{FinishReviewData, KnownPayee, PaidFrom};
use self::shielded::{
    EarlierPayment, FundAmount, MixedShieldQuote, MovePurposeName, PaymentArrival, ReviewedMove, ShieldOutcome, ShieldPayee, ShieldQuote, ShieldedActivity,
    ShieldedAddress, ShieldedFundraising,
    ShieldedMost, ShieldedMoveOutcome, ShieldedMoveTo, ShieldedMoveView, ShieldedSpendKind,
    ShieldedSpendOutcome, ShieldedSpendQuote, ShieldedStatus, ShieldedSyncInfo, ShieldedViewingKey, StuckShieldFunding,
    UnshieldToPlatformOutcome,
};
use self::startup::{
    DashPayStatus, DashPaySyncStatus, ProtocolCompatibility, QuorumSource, SyncPassReport,
};
use self::tokens::{
    TokenBalance, TokenHistory, TokenInfo, TokenTransferOutcome, TokenTransferSource,
    TokenTransferState,
};
use self::unfinished::{LockFinish, LockKind, RecoverQuote, UnfinishedTransfers};
use crate::api::send::{AbandonedPayment, BroadcastOutcome};
use crate::api::social::PaymentSourceName;
use crate::dto::OutPoint;
use crate::dto::platform::{DispatchStateName, FlowKindName, Lease};
use crate::ipc::commands;
use crate::state::parse_wallet_id;

pub(crate) const EXCLUDED: &[(&str, &str)] = &[
    (
        "NetworkSession::route_auto_finish",
        "event-driven: the engine-event observer (state.rs) runs a two-step payment's automatic step 2; no command",
    ),
    (
        "NetworkSession::fund_platform_addresses_for_test",
        "test only: dwcli's testnet smoke funds a Platform address; the 0.1 app has no receive or fund path",
    ),
    (
        "NetworkSession::quote_send_for_test",
        "test only: dw-app's IPC tests quote a send without the network to authorize its grant",
    ),
    (
        "NetworkSession::forget_send_for_test",
        "test only: dw-app's IPC tests drop a quoted send between a grant's issue and its bind",
    ),
    (
        "NetworkSession::dashpay",
        "internal: every DashPay command obtains it via state.dashpay",
    ),
    (
        "DashPay::wallet_id",
        "internal: the renderer passes the wallet id it already holds",
    ),
    (
        "NetworkSession::lease_table",
        "internal: the engine's lease table; the renderer reads `leases` and its views",
    ),
    (
        "NetworkSession::coin_fence",
        "internal: the wallet's coin fence, which the engine's own flows take and pass to `funding_call_permit`; a host never holds it",
    ),
    (
        "NetworkSession::funding_call_permit",
        "internal: Mode B funding calls take their permit inside the engine (E0-04 P2b); it takes the engine's owning `Lease` and a `CoinFence`, which a host never holds",
    ),
    (
        "NetworkSession::rebind_lease",
        "internal: takes the engine's owning `Lease`, which a host never holds (`beginFlow` returns only its id); a host recovers a `needsGrant` lease with `endFlow` and `beginFlow` (m4 §1)",
    ),
];

commands! {
    // Identities.

    /// Same-seed discovery past the highest identity index on file; the
    /// number of identities found. `grant` is an identity-scan grant id (a
    /// lease id is `platform.grant_invalid`).
    #[facade("DashPay::discover_identities")]
    fn discover_identities(state, wallet_id: String, grant: String) -> u32 {
        Ok(state.dashpay(&wallet_id).await?.discover_identities(grant).await?)
    }

    /// The wallet's identities by index, from memory.
    #[facade("DashPay::identities")]
    fn identities(state, wallet_id: String) -> Vec<IdentitySummary> {
        let list = state.dashpay(&wallet_id).await?.identities()?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    /// One identity with its public keys.
    #[facade("DashPay::identity_detail")]
    fn identity_detail(state, wallet_id: String, identity: String) -> IdentityDetail {
        Ok(state.dashpay(&wallet_id).await?.identity_detail(identity).await?.into())
    }

    /// Re-reads the identity's keys and revision from Platform, then its
    /// balance; the detail after.
    #[facade("DashPay::refresh_identity")]
    fn identity_refresh(state, wallet_id: String, identity: String) -> IdentityDetail {
        Ok(state.dashpay(&wallet_id).await?.refresh_identity(identity).await?.into())
    }

    /// `identityRefresh` for each of the wallet's identities, one at a time.
    #[facade("DashPay::refresh_identities")]
    fn identity_refresh_all(state, wallet_id: String) -> Vec<IdentityRefresh> {
        let outcomes = state.dashpay(&wallet_id).await?.refresh_identities().await?;
        Ok(outcomes.into_iter().map(Into::into).collect())
    }

    /// Any identity by its id or a username, read-only; `null` when Platform
    /// has none.
    #[facade("DashPay::find_identity")]
    fn identity_find(state, wallet_id: String, query: String) -> Option<FoundIdentity> {
        let found = state.dashpay(&wallet_id).await?.find_identity(query).await?;
        Ok(found.map(Into::into))
    }

    /// Re-reads the identity's credit balance from Platform, as a decimal
    /// string; `null` when unknown.
    #[facade("DashPay::refresh_balance")]
    fn identity_refresh_balance(
        state,
        wallet_id: String,
        identity: String,
    ) -> Option<String> {
        let balance = state.dashpay(&wallet_id).await?.refresh_balance(identity).await?;
        Ok(balance.map(|credits| credits.to_string()))
    }

    /// Chooses the main identity: one of the wallet's, else `identity.not_found`.
    #[facade("DashPay::set_main_identity")]
    fn set_main_identity(state, wallet_id: String, identity: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.set_main_identity(identity).await?)
    }

    // Registration.

    /// What a registration costs and the grant it needs.
    #[facade("DashPay::registration_quote")]
    fn registration_quote(
        state,
        wallet_id: String,
        request: RegistrationRequest,
    ) -> RegistrationQuote {
        let quote = state
            .dashpay(&wallet_id)
            .await?
            .registration_quote(request.into())
            .await?;
        Ok(quote.into())
    }

    /// An invitation claim row's or a Platform-funded row's resume grant:
    /// no duffs, and the credits of the steps it has left, from the row
    /// (DP5-03 D20).
    #[facade("DashPay::registration_resume_grant")]
    fn registration_resume_grant(state, wallet_id: String, draft: String) -> GrantRequest {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.registration_resume_grant(draft).await?.into())
    }

    /// Starts a registration under `grant` (a grant id or a lease id); the
    /// draft id. Progress is `registrations`.
    #[facade("DashPay::start_registration")]
    fn start_registration(
        state,
        wallet_id: String,
        request: RegistrationRequest,
        grant: String,
    ) -> String {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.start_registration(request.into(), grant).await?)
    }

    /// `startRegistration` past the earlier registrations `past` (as
    /// `registration.in_progress` names them) whose funding is unknown.
    /// Call it only after the user confirmed that each one's payment may
    /// still confirm and then shows up as a lock to recover later.
    #[facade("DashPay::start_registration_past_unknown_funding")]
    fn start_registration_past_unknown_funding(
        state,
        wallet_id: String,
        request: RegistrationRequest,
        grant: String,
        past: Vec<String>,
    ) -> String {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay
            .start_registration_past_unknown_funding(request.into(), grant, past)
            .await?)
    }

    /// Every registration on file, with what it waits for.
    #[facade("DashPay::registrations")]
    fn registrations(state, wallet_id: String) -> Vec<RegistrationStatus> {
        let list = state.dashpay(&wallet_id).await?.registrations().await?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    /// Resumes a parked registration. `grant` is needed exactly when its
    /// `waiting` is `unlock` or `authorize`.
    #[facade("DashPay::resume_registration")]
    fn resume_registration(
        state,
        wallet_id: String,
        draft: String,
        grant: Option<String>,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resume_registration(draft, grant).await?)
    }

    /// Discards a registration that has not committed funds.
    #[facade("DashPay::discard_registration")]
    fn discard_registration(state, wallet_id: String, draft: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.discard_registration(draft).await?)
    }

    /// Tools ▸ Repair "Finish transfers": completes stranded asset locks.
    #[facade("DashPay::finish_asset_locks")]
    fn finish_asset_locks(state, wallet_id: String, grant: String) -> FinishReport {
        Ok(state.dashpay(&wallet_id).await?.finish_asset_locks(grant).await?.into())
    }

    /// Developer builds: derives the asset-lock key for the faucet's
    /// `POST /api/asset-lock-proof`.
    #[facade("DashPay::prepare_faucet_lock")]
    fn prepare_faucet_lock(state, wallet_id: String, grant: String) -> FaucetLockKey {
        Ok(state.dashpay(&wallet_id).await?.prepare_faucet_lock(grant).await?.into())
    }

    // Names.

    /// Validates a username label offline; needs no session.
    #[facade("dw_engine::check_username")]
    fn check_username(state, label: String) -> UsernameCheck {
        Ok(dw_engine::platform::check_username(&label)?.into())
    }

    /// The label's checklist verdict, then the network's.
    #[facade("DashPay::name_availability")]
    fn name_availability(state, wallet_id: String, label: String) -> NameAvailability {
        Ok(state.dashpay(&wallet_id).await?.name_availability(label).await?.into())
    }

    /// Registers `label` for `identity`, paid from its credits under `grant`.
    #[facade("DashPay::register_name")]
    fn register_name(
        state,
        wallet_id: String,
        identity: String,
        label: String,
        grant: String,
    ) -> NameOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.register_name(identity, label, grant).await?.into())
    }

    /// Picks `label` as the identity's main name, or clears the pick with `null`.
    #[facade("DashPay::set_main_name")]
    fn set_main_name(
        state,
        wallet_id: String,
        identity: String,
        label: Option<String>,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.set_main_name(identity, label).await?)
    }

    /// The identity's main name; `null` while it owns none.
    #[facade("DashPay::main_name")]
    fn main_name(state, wallet_id: String, identity: String) -> Option<String> {
        Ok(state.dashpay(&wallet_id).await?.main_name(identity).await?)
    }

    /// The identity's contest for `label`.
    #[facade("DashPay::contest_status")]
    fn contest_status(
        state,
        wallet_id: String,
        identity: String,
        label: String,
    ) -> ContestStatus {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.contest_status(identity, label).await?.into())
    }

    /// Users whose username starts with `prefix`.
    #[facade("DashPay::search_users")]
    fn search_users(
        state,
        wallet_id: String,
        prefix: String,
        limit: u32,
    ) -> Vec<UserHit> {
        let hits = state.dashpay(&wallet_id).await?.search_users(prefix, limit).await?;
        Ok(hits.into_iter().map(Into::into).collect())
    }

    /// The user with exactly this username, if any.
    #[facade("DashPay::resolve_user")]
    fn resolve_user(state, wallet_id: String, username: String) -> Option<UserHit> {
        // An earlier answer stands for nothing while this one is out, or if it fails.
        state.proved_names.note_lookup(&username, None);
        let hit = state.dashpay(&wallet_id).await?.resolve_user(username.clone()).await?;
        state.proved_names.note_lookup(&username, hit.as_ref().map(|h| h.identity.as_str()));
        Ok(hit.map(Into::into))
    }

    // Marketplace (browse).

    #[facade("DashPay::refresh_usernames")]
    fn refresh_usernames(state, wallet_id: String, identity: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.refresh_usernames(identity).await?)
    }

    /// DPNS names with their sale state, ordered by normalized label.
    /// An empty prefix browses the marketplace alphabetically. `start_after`
    /// is the last returned document id for cursor pagination.
    #[facade("DashPay::search_marketplace_names")]
    fn search_marketplace_names(
        state,
        wallet_id: String,
        prefix: String,
        limit: u32,
        start_after: Option<String>,
    ) -> Vec<MarketplaceName> {
        let names = state
            .dashpay(&wallet_id)
            .await?
            .search_marketplace_names(prefix, limit, start_after)
            .await?;
        Ok(names.into_iter().map(Into::into).collect())
    }

    /// The marketplace state of a single DPNS name.
    #[facade("DashPay::marketplace_name_state")]
    fn marketplace_name_state(
        state,
        wallet_id: String,
        name: String,
    ) -> Option<MarketplaceName> {
        let state_opt = state
            .dashpay(&wallet_id)
            .await?
            .marketplace_name_state(name)
            .await?;
        Ok(state_opt.map(Into::into))
    }

    /// The trade history of a DPNS name: registrations, price changes,
    /// purchases and transfers, ordered by block time.
    #[facade("DashPay::marketplace_name_history")]
    fn marketplace_name_history(
        state,
        wallet_id: String,
        name: String,
    ) -> Vec<MarketplaceHistoryEvent> {
        let events = state
            .dashpay(&wallet_id)
            .await?
            .marketplace_name_history(name)
            .await?;
        Ok(events.into_iter().map(Into::into).collect())
    }

    // Tokens.

    /// Each token on the wallet's list (this build's shortlist for the
    /// network, then the user's) with `identity`'s proved balance.
    #[facade("DashPay::token_balances")]
    fn token_balances(state, wallet_id: String, identity: Option<String>) -> Vec<TokenBalance> {
        let rows = state.dashpay(&wallet_id).await?.token_balances(identity).await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// `identity`'s transfers of `token`, newest first, proved.
    #[facade("DashPay::token_history")]
    fn token_history(
        state,
        wallet_id: String,
        identity: String,
        token: String,
    ) -> TokenHistory {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.token_history(identity, token).await?.into())
    }

    /// Adds a token to the wallet's list once Platform proves it exists.
    /// `add_id` is this add's own id, which a cancel names.
    #[facade("DashPay::add_token")]
    fn token_add(state, wallet_id: String, token: String, add_id: String) -> TokenInfo {
        Ok(state.dashpay(&wallet_id).await?.add_token(token, add_id).await?.into())
    }

    /// Drops the add `add_id` of a token still checking: its add sheet was
    /// left or its ID edited. Other adds go on.
    #[facade("DashPay::cancel_add_token")]
    fn token_add_cancel(state, wallet_id: String, token: String, add_id: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.cancel_add_token(token, add_id).await?)
    }

    /// Removes a token the user added.
    #[facade("DashPay::remove_token")]
    fn token_remove(state, wallet_id: String, token: String) -> () {
        Ok(state.dashpay(&wallet_id).await?.remove_token(token).await?)
    }

    /// The credit pool fee for a transfer within a shielded token pool.
    #[facade("DashPay::shielded_token_quote")]
    fn shielded_token_quote(state, wallet_id: String, token: String, amount: String, recipient: String) -> ShieldedSpendQuote {
        let value = tokens::parse_amount(&amount)?;
        Ok(state.dashpay(&wallet_id).await?.shielded_token_quote(token, value, recipient).await?.into())
    }

    /// Sends a listed token. A pending payment must not be retried automatically.
    #[facade("DashPay::token_transfer", "DashPay::shielded_token_transfer")]
    fn token_transfer(
        state,
        wallet_id: String,
        identity: Option<String>,
        token: String,
        amount: String,
        recipient: String,
        source: TokenTransferSource,
        note: Option<String>,
        grant: String,
    ) -> TokenTransferOutcome {
        let value = tokens::parse_amount(&amount)?;
        let token_id = token.trim().to_owned();
        let recipient = recipient.trim().to_owned();
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        let id = match source {
            TokenTransferSource::Identity => {
                let sender = identity.ok_or_else(|| crate::error::AppError::invalid_argument("missing sender identity"))?;
                dashpay.token_transfer(sender, token_id.clone(), value, recipient.clone(), note, grant).await?
            }
            TokenTransferSource::Shielded => {
                if note.is_some() || identity.is_some() {
                    return Err(crate::error::AppError::invalid_argument("a shielded token transfer has no identity or public note"));
                }
                dashpay.shielded_token_transfer(token_id.clone(), value, recipient.clone(), grant).await?;
                None
            }
        };
        Ok(TokenTransferOutcome {
            state: if id.is_some() { TokenTransferState::Done } else { TokenTransferState::Pending },
            id: id.unwrap_or_default(),
            token_id,
            amount,
            source,
            recipient,
        })
    }

    // Marketplace (write).

    /// List a DPNS name for sale at `price` credits (decimal string).
    #[facade("DashPay::set_name_price")]
    fn marketplace_set_price(
        state,
        wallet_id: String,
        identity: String,
        name: String,
        price: String,
        grant: String,
    ) -> MarketplaceName {
        let credits: u64 = price.parse().map_err(|_| crate::error::AppError::invalid_argument("invalid price"))?;
        let result = state
            .dashpay(&wallet_id)
            .await?
            .set_name_price(identity, name, credits, grant)
            .await?;
        Ok(result.into())
    }

    /// Remove a DPNS name from sale.
    #[facade("DashPay::delist_name")]
    fn marketplace_delist(
        state,
        wallet_id: String,
        identity: String,
        name: String,
        grant: String,
    ) -> MarketplaceName {
        let result = state
            .dashpay(&wallet_id)
            .await?
            .delist_name(identity, name, grant)
            .await?;
        Ok(result.into())
    }

    /// Purchase a DPNS name at `expected_price` credits (decimal string).
    #[facade("DashPay::purchase_name")]
    fn marketplace_purchase(
        state,
        wallet_id: String,
        identity: String,
        name: String,
        expected_price: String,
        grant: String,
    ) -> MarketplaceName {
        let credits: u64 = expected_price.parse().map_err(|_| crate::error::AppError::invalid_argument("invalid price"))?;
        let result = state
            .dashpay(&wallet_id)
            .await?
            .purchase_name(identity, name, credits, grant)
            .await?;
        Ok(result.into())
    }

    /// Transfer a DPNS name to another identity.
    #[facade("DashPay::transfer_name")]
    fn marketplace_transfer(
        state,
        wallet_id: String,
        identity: String,
        name: String,
        recipient: String,
        grant: String,
    ) -> MarketplaceName {
        let result = state
            .dashpay(&wallet_id)
            .await?
            .transfer_name(identity, name, recipient, grant)
            .await?;
        Ok(result.into())
    }

    /// What a private key of another identity can do for that identity's
    /// usernames. The key is a secret: used for this call, never stored.
    #[facade("DashPay::old_identity_check")]
    fn old_identity_check(
        state,
        wallet_id: String,
        identity: String,
        key: String,
    ) -> OldIdentityCheck {
        let key = BearerSecret::new(key);
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.old_identity_check(identity, key).await?.into())
    }

    /// Moves a username to this wallet's `identity` from `from`, the identity
    /// the check named, signed with a private key of it.
    #[facade("DashPay::old_identity_transfer")]
    fn old_identity_transfer(
        state,
        wallet_id: String,
        identity: String,
        from: String,
        name: String,
        key: String,
    ) -> () {
        let key = BearerSecret::new(key);
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay
            .old_identity_transfer(identity, from, name, key)
            .await?)
    }

    /// What a private key can do to bring its identity into this wallet. The
    /// key is a secret: used for this call, never stored.
    #[facade("DashPay::takeover_check")]
    fn takeover_check(state, wallet_id: String, key: String) -> TakeoverCheck {
        let key = BearerSecret::new(key);
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.takeover_check(key).await?.into())
    }

    /// Replaces the keys of `identity`, which the check named, with this
    /// wallet's, signed with its MASTER key.
    #[facade("DashPay::take_over_identity")]
    fn take_over_identity(
        state,
        wallet_id: String,
        identity: String,
        key: String,
        grant: String,
    ) -> () {
        let key = BearerSecret::new(key);
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.take_over_identity(identity, key, grant).await?)
    }

    // Credits.

    /// Credit costs of the DashPay actions, for "about N contact requests"
    /// and the low-credit warnings.
    #[facade("DashPay::cost_table")]
    fn credits_cost_table(state, wallet_id: String) -> CostTable {
        Ok(state.dashpay(&wallet_id).await?.cost_table()?.into())
    }

    /// What a top-up of `duffs` costs and buys.
    #[facade("DashPay::top_up_quote")]
    fn credits_top_up_quote(
        state,
        wallet_id: String,
        identity: String,
        duffs: u64,
    ) -> TopUpQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.top_up_quote(identity, duffs).await?.into())
    }

    /// Tops the identity up with `duffs` from the Core balance under `grant`.
    #[facade("DashPay::top_up")]
    fn credits_top_up(
        state,
        wallet_id: String,
        identity: String,
        duffs: u64,
        grant: String,
    ) -> TopUpOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.top_up(identity, duffs, grant).await?.into())
    }

    /// The wallet's top-up locks Platform has not taken.
    #[facade("DashPay::pending_top_ups")]
    fn credits_pending_top_ups(state, wallet_id: String) -> Vec<PendingTopUp> {
        let pending = state.dashpay(&wallet_id).await?.pending_top_ups().await?;
        Ok(pending.into_iter().map(Into::into).collect())
    }

    /// The wallet's top-up fundings whose outcome is unknown: Tools ▸ Repair
    /// resolves each by its `step`.
    #[facade("DashPay::stuck_top_up_fundings")]
    fn credits_stuck_top_up_fundings(state, wallet_id: String) -> Vec<StuckTopUpFunding> {
        let stuck = state.dashpay(&wallet_id).await?.stuck_top_up_fundings().await?;
        Ok(stuck.into_iter().map(Into::into).collect())
    }

    /// Applies the pending top-up lock `txid` under `grant`.
    #[facade("DashPay::resume_top_up")]
    fn credits_resume_top_up(
        state,
        wallet_id: String,
        txid: String,
        grant: String,
    ) -> TopUpOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resume_top_up(txid, grant).await?.into())
    }

    /// Settles the pending top-up `txid`, whose credits the user saw arrive,
    /// once Platform proves it used: it no longer blocks the identity's
    /// top-ups.
    #[facade("DashPay::resolve_top_up")]
    fn credits_resolve_top_up(state, wallet_id: String, txid: String) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resolve_top_up(txid).await?)
    }

    /// What a withdrawal takes and pays out.
    #[facade("DashPay::withdraw_quote")]
    fn credits_withdraw_quote(
        state,
        wallet_id: String,
        identity: String,
        amount: WithdrawAmount,
    ) -> WithdrawQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.withdraw_quote(identity, amount.into()).await?.into())
    }

    /// Withdraws credits to the Core address `to` under `grant`.
    #[facade("DashPay::withdraw")]
    fn credits_withdraw(
        state,
        wallet_id: String,
        identity: String,
        to: String,
        amount: WithdrawAmount,
        grant: String,
    ) -> WithdrawOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let out = dashpay.withdraw(identity, to, amount.into(), grant).await?;
        Ok(out.with_receipt().into())
    }

    /// The page has the answer with `receipt`: a withdrawal, or a transfer to an own
    /// Platform address, that went through. Until then the next start tells it once.
    #[facade("DashPay::withdrawal_delivered")]
    fn credits_withdrawal_received(state, wallet_id: String, receipt: String) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.withdrawal_delivered(receipt).await?)
    }

    /// What moving credits to the wallet's own Platform address takes.
    #[facade("DashPay::withdraw_to_platform_quote")]
    fn credits_withdraw_to_platform_quote(
        state,
        wallet_id: String,
        identity: String,
        amount: WithdrawAmount,
    ) -> WithdrawToPlatformQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay
            .withdraw_to_platform_quote(identity, amount.into())
            .await?
            .into())
    }

    /// Moves credits to `to`, one of the wallet's own Platform addresses,
    /// under `grant`.
    #[facade("DashPay::withdraw_to_platform")]
    fn credits_withdraw_to_platform(
        state,
        wallet_id: String,
        identity: String,
        to: String,
        amount: WithdrawAmount,
        grant: String,
    ) -> WithdrawToPlatformOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let out = dashpay
            .withdraw_to_platform(identity, to, amount.into(), grant)
            .await?;
        Ok(out.with_receipt().into())
    }

    /// What topping the identity up with `amount` of the Platform
    /// addresses' credits takes.
    #[facade("DashPay::top_up_from_platform_quote")]
    fn credits_top_up_from_platform_quote(
        state,
        wallet_id: String,
        identity: String,
        amount: WithdrawAmount,
    ) -> TopUpFromPlatformQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay
            .top_up_from_platform_quote(identity, amount.into())
            .await?
            .into())
    }

    /// Tops the identity up with `amount` of the Platform addresses'
    /// credits under `grant`. `fee_input`: the quote's input 0; a plan
    /// with another fee source or claim is `credits.quote_changed`.
    #[facade("DashPay::top_up_from_platform")]
    fn credits_top_up_from_platform(
        state,
        wallet_id: String,
        identity: String,
        amount: WithdrawAmount,
        fee_input: Option<PlatformAddressRow>,
        grant: String,
    ) -> TopUpFromPlatformOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        let out = dashpay
            .top_up_from_platform(identity, amount.into(), fee_input.map(Into::into), grant)
            .await?;
        Ok(out.into())
    }

    /// The identity's recent withdrawals on Platform, the most recently
    /// updated first (at most 20).
    #[facade("DashPay::withdrawals")]
    fn credits_withdrawals(state, wallet_id: String, identity: String) -> Vec<Withdrawal> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let list = dashpay.withdrawals(identity).await?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    // Platform addresses (m4 §2.12).

    /// The Platform addresses' balance as the last sync pass left them.
    #[facade("DashPay::platform_addresses")]
    fn platform_addresses(state, wallet_id: String) -> PlatformAddressBalance {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_addresses().await?.into())
    }

    /// The Platform addresses' activity, the newest first.
    #[facade("DashPay::platform_activity")]
    fn platform_activity(state, wallet_id: String) -> Vec<PlatformActivity> {
        let rows = state.dashpay(&wallet_id).await?.platform_activity().await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Money on its way between the wallet's own balances, the oldest first:
    /// what Home's total adds to the balances it reads.
    #[facade("DashPay::incoming_transfers")]
    fn incoming_transfers(state, wallet_id: String) -> Vec<IncomingTransfer> {
        let list = state.dashpay(&wallet_id).await?.incoming_transfers().await?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    /// The moves from Shielded made for the payment `order` of
    /// `provider`, the oldest first: a restart in the middle of one goes on
    /// with it.
    #[facade("DashPay::purchase_moves")]
    fn purchase_moves(
        state,
        wallet_id: String,
        provider: String,
        order: String,
    ) -> Vec<PurchaseMove> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let moves = dashpay.purchase_moves(provider, order).await?;
        Ok(moves.into_iter().map(Into::into).collect())
    }

    /// Runs a Platform-address sync pass now and returns the balance after.
    #[facade("DashPay::sync_platform_addresses")]
    fn platform_addresses_sync(state, wallet_id: String) -> PlatformAddressBalance {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.sync_platform_addresses().await?.into())
    }

    /// What "Move to Dash wallet" of `amount` takes and pays out.
    #[facade("DashPay::move_to_core_quote")]
    fn platform_move_to_core_quote(
        state,
        wallet_id: String,
        amount: WithdrawAmount,
    ) -> MoveToCoreQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.move_to_core_quote(amount.into()).await?.into())
    }

    /// What moving `amount` of the Platform addresses' credits into the
    /// wallet's own shielded account takes.
    #[facade("DashPay::platform_shield_quote")]
    fn platform_shield_quote(
        state,
        wallet_id: String,
        amount: WithdrawAmount,
    ) -> PlatformShieldQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_shield_quote(amount.into()).await?.into())
    }

    /// Moves `amount` of the Platform addresses' credits into the wallet's
    /// own shielded account in one step under `grant` (the quote's).
    /// `progress_id`: what `cancel_move_check` names it by.
    #[facade("DashPay::platform_shield")]
    fn platform_shield(
        state,
        wallet_id: String,
        amount: WithdrawAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> PlatformShieldOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        Ok(dashpay.platform_shield(amount.into(), grant, progress_id).await?.into())
    }

    /// Moves `amount` of the Platform addresses' credits to `to` (the
    /// quote's: one of the wallet's Core receiving addresses) under `grant`.
    /// `exit_of`: the quote's, the held record this move is the exit of.
    /// `purpose`: what is not said is a payment, refused while the sync is not
    /// running (`platform.sync_not_ready`) before `grant` is used.
    #[facade("DashPay::move_to_core")]
    fn platform_move_to_core(
        state,
        wallet_id: String,
        amount: WithdrawAmount,
        to: String,
        exit_of: Option<String>,
        grant: String,
        progress_id: Option<u32>,
        purpose: Option<MovePurposeName>,
    ) -> MoveToCoreOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let purpose = MovePurposeName::of(purpose);
        Ok(dashpay
            .move_to_core(amount.into(), to, exit_of, grant, progress_id, purpose)
            .await?
            .into())
    }

    /// Pay ▸ a two-step payment of `amount_duffs` from the Shielded or
    /// Platform balance to the Dash address `recipient`: what step 1 moves
    /// to the wallet's own Dash wallet and what step 2 pays.
    #[facade(
        "NetworkSession::route_check_recipient",
        "NetworkSession::route_refuse_off",
        "DashPay::move_to_core_quote",
        "DashPay::unshield_quote"
    )]
    fn send_route_quote(
        state,
        wallet_id: String,
        source: SendRouteSource,
        recipient: String,
        amount_duffs: u64,
    ) -> SendRouteQuote {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        session.route_refuse_off(wallet)?;
        session.route_check_recipient(&recipient, amount_duffs)?;
        let dashpay = state.dashpay(&wallet_id).await?;
        send_route::quote(&dashpay, source, recipient, amount_duffs).await
    }

    /// Records the two-step payment, then runs step 1 to a fresh receiving
    /// address of the wallet under `grant` (a `platformOp` grant of the
    /// quote's caps). Refused when step 1 would now take more than
    /// `step1_credits`, or while another two-step payment is unfinished.
    #[facade(
        "NetworkSession::payment_sync",
        "NetworkSession::route_refuse_off",
        "NetworkSession::route_records",
        "NetworkSession::route_views",
        "NetworkSession::route_begin",
        "NetworkSession::route_note_step1",
        "Vault::grant_was_asked",
        "DashPay::move_to_core",
        "DashPay::unshield_to_core"
    )]
    fn send_route_start(
        state,
        wallet_id: String,
        source: SendRouteSource,
        recipient: String,
        amount_duffs: u64,
        step1_credits: String,
        spend_grant: String,
        grant: String,
        confirm_unrecorded: bool,
        accept_earlier: Vec<String>,
    ) -> SendRouteView {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&step1_credits)?;
        let _in_flight = state.broadcasting();
        let args = (source, recipient, amount_duffs, credits, accept_earlier);
        send_route::start(&session, &dashpay, wallet, args, spend_grant, grant, confirm_unrecorded).await
    }

    /// The wallet's two-step payments, oldest first, each with its state.
    #[facade("NetworkSession::route_views", "NetworkSession::route_auto_runs")]
    fn send_routes(state, wallet_id: String) -> Vec<SendRouteView> {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        send_route::views(&session, &dashpay, wallet).await
    }

    /// Step 2 of a ready two-step payment: pays the recipient the route's
    /// amount from the Dash wallet under `grant` (a `payment` grant for
    /// the route's payment), at most once. `accept_earlier`: the earlier
    /// payments to them that the user was warned of since Start (txids).
    #[facade("NetworkSession::route_finish", "NetworkSession::route_draft", "NetworkSession::route_send")]
    fn send_route_finish(state, wallet_id: String, id: String, grant: String, accept_earlier: Vec<String>) -> SendRouteView {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        send_route::finish(&session, &dashpay, wallet, &id, grant, accept_earlier).await
    }

    /// Hands the transaction of a two-step payment whose state is `unknown`
    /// to the network again: the same one, so the recipient can't be paid
    /// twice. It reads `sending` until the answer.
    #[facade("NetworkSession::route_resume")]
    fn send_route_resume(state, wallet_id: String, id: String) -> SendRouteView {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        send_route::resume(&session, &dashpay, wallet, &id).await
    }

    /// Cancels an unfinished two-step payment: step 2 never runs, and what
    /// step 1 moved stays in the Dash wallet. One whose state is `unknown` is
    /// abandoned, as `abandonTransaction` does, when `unanswered` is the
    /// transaction that state named as the user was asked; refused otherwise.
    #[facade("NetworkSession::route_cancel")]
    fn send_route_cancel(state, wallet_id: String, id: String, unanswered: Option<String>) -> SendRouteView {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        send_route::cancel(&session, &dashpay, wallet, &id, unanswered).await
    }

    /// Forgets a two-step payment that ended.
    #[facade("NetworkSession::route_dismiss")]
    fn send_route_dismiss(state, wallet_id: String, id: String) -> () {
        let wallet = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let dashpay = state.dashpay(&wallet_id).await?;
        send_route::dismiss(&session, &dashpay, wallet, &id).await
    }

    /// What cancelling the held move or contact payment `of` takes: its
    /// inputs at its nonces to one of the wallet's own Platform addresses.
    #[facade("DashPay::platform_cancel_quote")]
    fn platform_cancel_quote(state, wallet_id: String, of: String) -> PlatformCancelQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_cancel_quote(of).await?.into())
    }

    /// Cancels the held move or contact payment `of` to `to` (the quote's,
    /// one of the wallet's own Platform addresses) under `grant`.
    #[facade("DashPay::platform_cancel")]
    fn platform_cancel(
        state,
        wallet_id: String,
        of: String,
        to: String,
        grant: String,
    ) -> PlatformSendOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        Ok(dashpay.platform_cancel(of, to, grant).await?.into())
    }

    /// The wallet's Platform receive address: the lowest unused one.
    #[facade("DashPay::platform_receive_address")]
    fn platform_receive_address(state, wallet_id: String) -> PlatformReceiveAddress {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_receive_address().await?.into())
    }

    /// What sending `amount` to the Platform address `to` takes; `retryOf`
    /// names the send this retries ("Retry this payment"), else `null`.
    #[facade("DashPay::platform_send_quote")]
    fn platform_send_quote(
        state,
        wallet_id: String,
        to: String,
        amount: WithdrawAmount,
        retry_of: Option<String>,
    ) -> PlatformSendQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_send_quote(to, amount.into(), retry_of).await?.into())
    }

    /// Sends the quoted `operation` (its recipient and amount, once) under
    /// `grant`, a fresh `platformOp` grant.
    #[facade("DashPay::platform_send")]
    fn platform_send(
        state,
        wallet_id: String,
        operation: String,
        grant: String,
        tip: Option<TipBinding>,
        payee: Option<KnownPayee>,
        accept_earlier: Vec<String>,
    ) -> PlatformSendOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let _in_flight = state.broadcasting();
        Ok(dashpay.platform_send(operation, grant, tip.map(Into::into), payee.map(Into::into), accept_earlier).await?.into())
    }

    /// What adding `amount` of the Core balance to the wallet's Platform
    /// address costs and adds.
    #[facade("DashPay::platform_fund_quote")]
    fn platform_fund_quote(state, wallet_id: String, amount: FundAmount) -> PlatformFundQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_fund_quote(amount.into()).await?.into())
    }

    /// "Add from Dash wallet": adds `amount` of the Core balance to the
    /// wallet's Platform address under `grant`.
    #[facade("DashPay::platform_fund")]
    fn platform_fund(
        state,
        wallet_id: String,
        amount: FundAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> PlatformFundOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.platform_fund(amount.into(), grant, progress_id).await?.into())
    }

    /// This install's "Add from Dash wallet" locks not applied yet.
    #[facade("DashPay::pending_platform_funds")]
    fn pending_platform_funds(state, wallet_id: String) -> Vec<PendingPlatformFund> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let pending = dashpay.pending_platform_funds().await?;
        Ok(pending.into_iter().map(Into::into).collect())
    }

    /// Applies the pending fund lock `txid` under `grant` ("Pending —
    /// finish", "Check again").
    #[facade("DashPay::resume_platform_fund")]
    fn resume_platform_fund(
        state,
        wallet_id: String,
        txid: String,
        grant: String,
        progress_id: Option<u32>,
    ) -> PlatformFundOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resume_platform_fund(txid, grant, progress_id).await?.into())
    }

    // Grants, flows and leases.

    /// The caps of the grant `action` needs.
    #[facade("DashPay::grant_request")]
    fn grant_request(
        state,
        wallet_id: String,
        identity: String,
        action: GrantAction,
    ) -> GrantRequest {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.grant_request(identity, action.into()).await?.into())
    }

    /// What the engine knows about a handed-off artifact (a txid, a
    /// state-transition hash or a funding step id); `null`: unknown, which the
    /// UI reads like `maybeSent`.
    #[facade("DashPay::dispatch_status")]
    fn dispatch_status(
        state,
        wallet_id: String,
        artifact: String,
    ) -> Option<DispatchStateName> {
        let status = state.dashpay(&wallet_id).await?.dispatch_status(artifact).await?;
        Ok(status.map(Into::into))
    }

    /// Repair's self-payment for a wallet's funding step `step`
    /// (`registration/<draft>/funding` or
    /// `topup/<id>/funding`, as `dispatchStatus` names it; E0-04 §6.5).
    /// `grant` is a `spend` grant or a lease with a Spend budget: the
    /// self-spend's outflow is its fee. Refused
    /// `stuck_funding` with the refusal and whether the same Repair may
    /// succeed later (`retryLater`); on success the step keeps reading
    /// `maybeSent` (or `willBeSent`) until the wallet sees the self-spend
    /// ChainLocked.
    #[facade("NetworkSession::resolve_stuck_funding")]
    fn resolve_stuck_funding(
        state,
        wallet_id: String,
        step: String,
        grant: String,
    ) -> BroadcastOutcome {
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        Ok(session.resolve_stuck_funding(id, step, grant).await?.into())
    }

    /// Redeems `grants` (vault grant ids) into one lease for `flow` and
    /// returns its id, which the wallet's calls accept as their `grant` for
    /// the purposes the lease carries. `endFlow` releases it. `source`: the
    /// payment's, for `acceptAndPay` (`null` is `core`) and
    /// `contactPayFromBalance`; `null` for every other flow.
    #[facade("NetworkSession::begin_flow")]
    fn begin_flow(
        state,
        wallet_id: String,
        flow: FlowKindName,
        grants: Vec<String>,
        source: Option<PaymentSourceName>,
    ) -> String {
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        let source = source.map(Into::into);
        Ok(session.begin_flow(id, FlowKind::from(flow), grants, source).await?)
    }

    /// Releases a lease. Idempotent.
    #[facade("NetworkSession::end_flow")]
    fn end_flow(state, lease: String) -> () {
        Ok(state.session().await?.end_flow(lease)?)
    }

    /// Every live lease of the session.
    #[facade("NetworkSession::leases")]
    fn leases(state) -> Vec<Lease> {
        let views = state.session().await?.leases()?;
        Ok(views.into_iter().map(Into::into).collect())
    }

    // Invitations.

    /// Stores an invitation link in the vault (or beside it before one
    /// exists); its id.
    #[facade("NetworkSession::stash_invitation")]
    fn stash_invitation(state, link: String) -> String {
        let link = BearerSecret::new(link);
        Ok(state.session().await?.stash_invitation(link).await?)
    }

    /// Whether a stashed link can still be claimed.
    #[facade("NetworkSession::invitation_status")]
    fn invitation_status(state, link_id: String) -> InvitationStatus {
        Ok(state.session().await?.invitation_status(link_id).await?.into())
    }

    /// The ids of the stashed links, oldest first.
    #[facade("NetworkSession::pending_invitations")]
    fn pending_invitations(state) -> Vec<String> {
        Ok(state.session().await?.pending_invitations().await?)
    }

    /// Deletes a stashed link: dismissed, or claimed.
    #[facade("NetworkSession::forget_invitation")]
    fn forget_invitation(state, link_id: String) -> () {
        Ok(state.session().await?.forget_invitation(link_id).await?)
    }

    // DashPay status and sync.

    /// The banner state of the Home card, the identity chip and Contacts.
    #[facade("DashPay::status")]
    fn dashpay_status(state, wallet_id: String) -> DashPayStatus {
        Ok(state.dashpay(&wallet_id).await?.status()?.into())
    }

    /// Runs a DashPay sync pass now.
    #[facade("DashPay::sync_now")]
    fn dashpay_sync_now(state, wallet_id: String) -> SyncPassReport {
        Ok(state.dashpay(&wallet_id).await?.sync_now().await?.into())
    }

    /// Tools ▸ Information's DashPay card.
    #[facade("DashPay::sync_status")]
    fn dashpay_sync_status(state, wallet_id: String) -> DashPaySyncStatus {
        Ok(state.dashpay(&wallet_id).await?.sync_status()?.into())
    }

    /// Platform protocol compatibility of the open network (the Home advisory
    /// banner when `networkVersion > supportedVersion`).
    #[facade("NetworkSession::protocol_compatibility")]
    fn protocol_compatibility(state) -> ProtocolCompatibility {
        Ok(state.session().await?.protocol_compatibility()?.into())
    }

    /// Where Platform proofs get their quorum keys now (Tools ▸ Information).
    #[facade("NetworkSession::quorum_source")]
    fn quorum_source(state) -> QuorumSource {
        Ok(state.session().await?.quorum_source()?.into())
    }

    /// The developer toggle: quorum keys from the trusted service only.
    #[facade("NetworkSession::trusted_quorums_only")]
    fn trusted_quorums_only(state) -> bool {
        Ok(state.session().await?.trusted_quorums_only()?)
    }

    /// Sets the developer toggle. It is global (every network, kept across
    /// launches) and turns SPV checks of quorum keys off, so only developer
    /// builds take it (m4 contract); a release build refuses with
    /// `app.not_developer_build`.
    #[facade("NetworkSession::set_trusted_quorums_only")]
    fn set_trusted_quorums_only(state, on: bool) -> () {
        state.developer_build()?;
        Ok(state.session().await?.set_trusted_quorums_only(on).await?)
    }

    // Shielded funds (m4 §2.13).

    /// The wallet's shielded account: whether the network takes shielded
    /// transitions, the balance, pending moves and sync.
    #[facade("DashPay::shielded_status")]
    fn shielded_status(state, wallet_id: String) -> ShieldedStatus {
        Ok(state.dashpay(&wallet_id).await?.shielded_status().await?.into())
    }

    /// Where the wallet's Shielded sync stands, for the status bar, Sync
    /// progress and Receive; answers while a pass runs.
    #[facade("DashPay::shielded_sync_info")]
    fn shielded_sync_info(state, wallet_id: String) -> ShieldedSyncInfo {
        Ok(state.dashpay(&wallet_id).await?.shielded_sync_info().await?.into())
    }

    /// Runs a shielded sync pass now; returns the status after.
    #[facade("DashPay::shielded_sync")]
    fn shielded_sync(state, wallet_id: String) -> ShieldedStatus {
        Ok(state.dashpay(&wallet_id).await?.shielded_sync().await?.into())
    }

    /// The wallet's shielded receive address, for Receive and its QR.
    #[facade("DashPay::shielded_receive_address")]
    fn shielded_receive_address(state, wallet_id: String) -> ShieldedAddress {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_receive_address().await?.into())
    }

    /// The Shielded balance's fundraising address (diversifier index 1)
    /// and how many notes the balance has received (`null` while checking).
    #[facade("DashPay::shielded_fundraising")]
    fn shielded_fundraising(state, wallet_id: String) -> ShieldedFundraising {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_fundraising().await?.into())
    }

    /// The Shielded balance's incoming viewing key. Needs a `revealSecret`
    /// grant, which the call consumes. The result is secret.
    #[facade("DashPay::reveal_shielded_viewing_key", "Vault::reveal_shielded_viewing_key")]
    fn reveal_shielded_viewing_key(
        state,
        wallet_id: String,
        grant: String,
    ) -> ShieldedViewingKey {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.reveal_shielded_viewing_key(grant).await?.into())
    }

    /// Another address of the same Shielded balance, for Receive's New address.
    #[facade("DashPay::shielded_new_address")]
    fn shielded_new_address(state, wallet_id: String) -> ShieldedAddress {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_new_address().await?.into())
    }

    /// What moving `amount` of the Core balance into the pool costs and
    /// buys.
    #[facade("DashPay::shield_quote")]
    fn shield_quote(state, wallet_id: String, amount: FundAmount) -> ShieldQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shield_quote(amount.into()).await?.into())
    }

    /// What paying `amountDuffs` to the Shielded address `to` from the Dash
    /// wallet costs. With `coins` (coin control), from those coins alone.
    #[facade("DashPay::shield_payment_quote")]
    fn shield_payment_quote(
        state,
        wallet_id: String,
        to: String,
        amount_duffs: u64,
        coins: Option<Vec<OutPoint>>,
    ) -> ShieldQuote {
        let coins = coins.as_deref().map(OutPoint::to_core_all).transpose()?;
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shield_payment_quote(to, amount_duffs, coins).await?.into())
    }

    /// Pays the Shielded address `to` from the Dash wallet under `grant`,
    /// with `coins` from those coins alone, as quoted. `payee`: the username
    /// whose published address `to` is; the pending payment and its history
    /// name them. `acceptEarlier`: the `warn` payments of `earlierPayments`
    /// the user was warned of.
    #[facade("DashPay::shield_payment")]
    fn shield_payment(
        state,
        wallet_id: String,
        to: String,
        amount_duffs: u64,
        grant: String,
        coins: Option<Vec<OutPoint>>,
        payee: Option<ShieldPayee>,
        accept_earlier: Vec<String>,
    ) -> ShieldOutcome {
        let coins = coins.as_deref().map(OutPoint::to_core_all).transpose()?;
        let dashpay = state.dashpay(&wallet_id).await?;
        let payee = payee.map(Into::into);
        Ok(dashpay.shield_payment(to, amount_duffs, grant, coins, payee, accept_earlier).await?.into())
    }

    /// The earlier payments of the Dash wallet to the person at the Shielded
    /// address `to` (`payee`: the username it belongs to) that stand between
    /// them and a new payment, oldest first; empty where none does. For one
    /// whose result is not known it asks Platform and scans. That takes 30
    /// seconds at most, once another Shielded payment of the wallet that
    /// runs has ended.
    #[facade("DashPay::earlier_payments")]
    fn earlier_payments(
        state,
        wallet_id: String,
        to: Option<String>,
        payee: Option<ShieldPayee>,
    ) -> Vec<EarlierPayment> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let found = dashpay.earlier_payments(to, payee.map(Into::into)).await?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    /// Whether a payment to `payee` at any address may go now, as each
    /// command that pays them asks again: an error names the earlier payment
    /// in its way. To ask before anything of it is moved or approved.
    /// `acceptEarlier`: the earlier payments the user was warned of, by txid.
    #[facade("DashPay::check_payee")]
    fn check_payee(state, wallet_id: String, payee: KnownPayee, accept_earlier: Vec<String>) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.check_payee(payee.into(), accept_earlier).await?)
    }

    /// The abandoned payments that stand between the user and a new one to the
    /// Dash addresses `to`, or to `payee` at any of theirs, whichever balance
    /// pays (`TxEstimate.earlier` for the coins the Dash wallet picks).
    /// It asks no network.
    #[facade("DashPay::abandoned_payments")]
    fn abandoned_payments(state, wallet_id: String, to: Vec<String>, payee: Option<KnownPayee>) -> Vec<AbandonedPayment> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let found = dashpay.abandoned_payments(to, payee.map(Into::into)).await?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    /// Notes that the user was warned that the payments by locks `txids` to
    /// that person may still go through (`EarlierState` `warn`), whatever they
    /// choose then. Not of one refused or answered; it asks no network.
    #[facade("DashPay::earlier_warned")]
    fn earlier_warned(
        state,
        wallet_id: String,
        to: Option<String>,
        payee: Option<ShieldPayee>,
        txids: Vec<String>,
    ) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.earlier_warned(to, payee.map(Into::into), txids).await?)
    }

    /// Keeps whether the user says that the payment by lock `txid` arrived,
    /// once it is proved used with no sign of its arrival. Sends and settles
    /// nothing; a later answer corrects it.
    #[facade("DashPay::answer_earlier_payment")]
    fn answer_earlier_payment(
        state,
        wallet_id: String,
        txid: String,
        arrived: bool,
    ) -> PaymentArrival {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.answer_earlier_payment(txid, arrived).await?.into())
    }

    /// Core → Shielded: moves `amount` of the Core balance into the pool
    /// under `grant`.
    #[facade("DashPay::shield_from_core")]
    fn shield_from_core(
        state,
        wallet_id: String,
        amount: FundAmount,
        grant: String,
        progress_id: Option<u32>,
    ) -> ShieldOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shield_from_core(amount.into(), grant, progress_id).await?.into())
    }

    /// What "Move mixed coins" to Shielded would move: the CoinJoin
    /// account's coins in one asset lock.
    #[facade("DashPay::shield_mixed_quote")]
    fn shield_mixed_quote(state, wallet_id: String) -> MixedShieldQuote {
        Ok(state.dashpay(&wallet_id).await?.shield_mixed_quote().await?.into())
    }

    /// The wallet's moves into Shielded and to its Platform address whose
    /// payment may have been sent, each with what Tools ▸ Repair would spend
    /// to settle it.
    #[facade("DashPay::stuck_shield_fundings")]
    fn stuck_shield_fundings(state, wallet_id: String) -> Vec<StuckShieldFunding> {
        let stuck = state.dashpay(&wallet_id).await?.stuck_shield_fundings().await?;
        Ok(stuck.into_iter().map(Into::into).collect())
    }

    /// "Move mixed coins" to Shielded under `grant`, a `Spend` grant of the
    /// quote's `totalDuffs`.
    #[facade("DashPay::shield_mixed_coins")]
    fn shield_mixed_coins(state, wallet_id: String, grant: String) -> ShieldOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shield_mixed_coins(grant).await?.into())
    }

    /// Applies the pending Core → Shielded lock `txid` under `grant`, or
    /// checks one of unknown consumption again ("Check again").
    #[facade("DashPay::resume_shield")]
    fn resume_shield(state, wallet_id: String, txid: String, grant: String) -> ShieldOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.resume_shield(txid, grant).await?.into())
    }

    /// What sending `credits` (a decimal string) to the shielded address
    /// `to` costs.
    #[facade("DashPay::shielded_send_quote")]
    fn shielded_send_quote(
        state,
        wallet_id: String,
        to: String,
        credits: String,
    ) -> ShieldedSpendQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay.shielded_send_quote(to, credits).await?.into())
    }

    /// Shielded → Shielded: sends `credits` to `to` under `grant`. `tip`: the
    /// username whose published address `to` is. `acceptEarlier` as for
    /// `shieldPayment`.
    #[facade("DashPay::shielded_send")]
    fn shielded_send(
        state,
        wallet_id: String,
        to: String,
        credits: String,
        memo: Option<String>,
        grant: String,
        confirm_unrecorded: bool,
        tip: Option<ShieldPayee>,
        accept_earlier: Vec<String>,
    ) -> ShieldedSpendOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay
            .shielded_send(to, credits, memo, grant, dw_engine::platform::ShieldedSendOptions { confirm_unrecorded, tip: tip.map(Into::into), invoice: None, accept_earlier }, None)
            .await?
            .into())
    }

    /// What moving `credits` back to Core costs (`to`: a Core address of the
    /// network, `null` for the wallet's next receive address).
    #[facade("DashPay::unshield_quote")]
    fn unshield_quote(
        state,
        wallet_id: String,
        credits: String,
        to: Option<String>,
    ) -> ShieldedSpendQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay.unshield_quote(credits, to).await?.into())
    }

    /// Shielded → Core: withdraws `credits` to `to` under `grant`.
    /// `purpose`: what is not said is a payment, refused while the sync is not
    /// running (`platform.sync_not_ready`) before `grant` is used.
    #[facade("DashPay::unshield_to_core")]
    fn unshield_to_core(
        state,
        wallet_id: String,
        credits: String,
        to: Option<String>,
        grant: String,
        confirm_unrecorded: bool,
        progress_id: Option<u32>,
        purpose: Option<MovePurposeName>,
    ) -> ShieldedSpendOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        let purpose = MovePurposeName::of(purpose);
        Ok(dashpay
            .unshield_to_core(credits, to, grant, confirm_unrecorded, purpose, progress_id)
            .await?
            .into())
    }

    /// What moving `credits` from Shielded to the wallet's own Platform
    /// address `to` costs (`null` for its receive address).
    #[facade("DashPay::unshield_to_platform_quote")]
    fn unshield_to_platform_quote(
        state,
        wallet_id: String,
        credits: String,
        to: Option<String>,
    ) -> ShieldedSpendQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay.unshield_to_platform_quote(credits, to).await?.into())
    }

    /// Shielded → Platform: unshields `credits` to the wallet's own Platform
    /// address `to` under `grant`; `top_up` when it is the first step of an
    /// identity top-up, which its `fromShielded` activity row then names.
    #[facade("DashPay::unshield_to_platform")]
    fn unshield_to_platform(
        state,
        wallet_id: String,
        credits: String,
        to: Option<String>,
        grant: String,
        confirm_unrecorded: bool,
        progress_id: Option<u32>,
        top_up: Option<TopUpIntent>,
    ) -> UnshieldToPlatformOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay
            .unshield_to_platform(
                credits,
                to,
                grant,
                confirm_unrecorded,
                progress_id,
                top_up.map(Into::into),
            )
            .await?
            .into())
    }

    /// What moving `credits` from Shielded to the wallet's own Dash wallet
    /// or Platform address costs, in as many transitions as it takes: the
    /// amount, every transition's fee summed, what reaches Core.
    #[facade("DashPay::shielded_move_quote")]
    fn shielded_move_quote(
        state,
        wallet_id: String,
        to: ShieldedMoveTo,
        credits: String,
    ) -> ShieldedSpendQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        Ok(dashpay.shielded_move_quote(to.into(), credits).await?.into())
    }

    /// The most a spend of `kind` moves out of Shielded now.
    #[facade("DashPay::shielded_most")]
    fn shielded_most(state, wallet_id: String, kind: ShieldedSpendKind) -> ShieldedMost {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_most(kind.into()).await?.into())
    }

    /// Shielded → the wallet's own Dash wallet or Platform address: moves
    /// `credits` as quoted, in one or more transitions, under `grant`.
    /// `purchase`: the payment a move to the Dash wallet is for.
    /// `purpose` of any other: what is not said is a payment, refused while
    /// the sync is not running (`platform.sync_not_ready`) before `grant` is
    /// used, as a gift card's is. `reviewed`: what the user's own move showed,
    /// needed for one; a move that comes to anything else by now is
    /// `shielded.coins_changed`, its `grant` not used.
    #[facade("DashPay::shielded_move")]
    fn shielded_move(
        state,
        wallet_id: String,
        to: ShieldedMoveTo,
        credits: String,
        grant: String,
        confirm_unrecorded: bool,
        progress_id: Option<u32>,
        purchase: Option<PurchaseIntent>,
        purpose: Option<MovePurposeName>,
        reviewed: Option<ReviewedMove>,
    ) -> ShieldedMoveOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        let credits = shielded::parse_credits(&credits)?;
        let what = MovePurposeName::what(purpose, purchase, reviewed)?;
        Ok(dashpay
            .shielded_move(
                to.into(),
                credits,
                grant,
                confirm_unrecorded,
                progress_id,
                what,
            )
            .await?
            .into())
    }

    /// Runs the rest of the unfinished move `id` under `grant`.
    #[facade("DashPay::shielded_move_finish")]
    fn shielded_move_finish(
        state,
        wallet_id: String,
        id: String,
        grant: String,
        progress_id: Option<u32>,
    ) -> ShieldedMoveOutcome {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_move_finish(id, grant, progress_id).await?.into())
    }

    /// Ends the move between balances `progress_id` names while it is still
    /// checked: `true` when nothing of it was signed, and nothing will be.
    #[facade("DashPay::cancel_move_check")]
    fn cancel_move_check(state, wallet_id: String, progress_id: u32) -> bool {
        Ok(state.dashpay(&wallet_id).await?.cancel_move_check(progress_id)?)
    }

    /// Gives up the rest of the move `id`.
    #[facade("DashPay::shielded_move_dismiss")]
    fn shielded_move_dismiss(state, wallet_id: String, id: String) -> ShieldedMoveView {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_move_dismiss(id).await?.into())
    }

    /// Gives up the rest of the moves made for a payment that were
    /// cut off part way, before a payment of the order moves it itself.
    #[facade("DashPay::stop_purchase_moves")]
    fn stop_purchase_moves(state, wallet_id: String, provider: String, order: String) -> () {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.stop_purchase_moves(provider, order).await?)
    }

    /// The wallet's moves out of Shielded of several transitions.
    #[facade("DashPay::shielded_moves")]
    fn shielded_moves(state, wallet_id: String) -> Vec<ShieldedMoveView> {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.shielded_moves().await?.into_iter().map(Into::into).collect())
    }

    /// The wallet's shielded history for Activity, pending first, then
    /// newest first (`limit` at most 500).
    #[facade("DashPay::shielded_history")]
    fn shielded_history(
        state,
        wallet_id: String,
        offset: u32,
        limit: u32,
    ) -> Vec<ShieldedActivity> {
        let dashpay = state.dashpay(&wallet_id).await?;
        let rows = dashpay.shielded_history(offset, limit).await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    // Unfinished transfers (m4 §2.14).

    /// The wallet's funding locks whose Platform side is not known to have
    /// happened (its own and those a restore read back).
    #[facade("DashPay::unfinished_transfers")]
    fn unfinished_transfers(state, wallet_id: String) -> UnfinishedTransfers {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.unfinished_transfers().await?.into())
    }

    /// Finishes the unfinished transfer of `kind` at `txid`:`vout` under
    /// `grant`, on the same lock; only a proved apply finishes it.
    #[facade("DashPay::finish_transfer")]
    fn finish_transfer(
        state,
        wallet_id: String,
        kind: LockKind,
        txid: String,
        vout: u32,
        grant: String,
    ) -> LockFinish {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.finish_transfer(kind.into(), txid, vout, grant).await?.into())
    }

    /// What a recover of the partly used transfer to Shielded at
    /// `txid`:`vout` would move, read from Platform's proved state now.
    #[facade("DashPay::recover_transfer_quote")]
    fn recover_transfer_quote(
        state,
        wallet_id: String,
        txid: String,
        vout: u32,
    ) -> RecoverQuote {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.recover_transfer_quote(txid, vout).await?.into())
    }

    /// Recovers what is left on the partly used transfer to Shielded at
    /// `txid`:`vout` to the wallet's own Platform address under `grant`,
    /// whose credits cap is the quote's `credits`; only a proved apply
    /// finishes it.
    #[facade("DashPay::recover_transfer")]
    fn recover_transfer(
        state,
        wallet_id: String,
        txid: String,
        vout: u32,
        grant: String,
    ) -> LockFinish {
        let dashpay = state.dashpay(&wallet_id).await?;
        Ok(dashpay.recover_transfer(txid, vout, grant).await?.into())
    }
}
