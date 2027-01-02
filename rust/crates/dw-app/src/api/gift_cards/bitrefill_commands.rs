//! Bitrefill gift card commands: guest browsing, OAuth 2.1 PKCE browser sign-in,
//! multi-country/multi-currency catalog, Dash checkout, and order tracking.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use dashcore::hashes::sha256;
#[cfg(not(test))]
use dw_engine::DashNetwork;
use dw_engine::{NetworkSession, WalletId};
use dw_vault::LockState;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::bitrefill::{
    ApiError, Bitrefill, InvoiceOrderCard, InvoiceStatusData, PkceFlow, TokenError,
    await_loopback_callback,
};
use super::payments::Bought;
use super::store::{AccessToken, WalletScope, WalletStore};
use super::{
    BitrefillAccount, BitrefillCardSecret, BitrefillMerchant, BitrefillMerchantDetails,
    BitrefillOrder, BitrefillOrderDetails, BitrefillOrderStatus, BitrefillPurchase, GiftInvoice,
    GiftCardSeller,
    checked_id, claim_url, fail, logo_cache_dir, now, redeem_page,
};
use crate::error::AppError;
use crate::settings;
use crate::state::{AppState, parse_wallet_id};

const SESSION: &str = "giftcards.session.bitrefill";
const BITREFILL_AUTH: &str = "giftcards.bitrefill.auth";
const BITREFILL_ORDER: &str = "giftcards.bitrefill.order.";
const BITREFILL_AUTH_PURPOSE: &str = "giftcards.bitrefill.auth";
const BITREFILL_ORDER_PURPOSE: &str = "giftcards.bitrefill.order";
const CATALOG_TTL: Duration = Duration::from_secs(600);
const OAUTH_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Default, Serialize, Deserialize)]
struct StoredAuth {
    client_id: Option<String>,
    #[serde(default)]
    guest_client_id: Option<String>,
    redirect_uri: Option<String>,
    refresh_token: Option<Zeroizing<String>>,
    guest_email: Option<String>,
    #[serde(default)]
    access: Option<AccessToken>,
    #[serde(default)]
    sign_in_cancelled: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredOrder {
    view: BitrefillOrder,
    access_token: Option<Zeroizing<String>>,
    #[serde(default)]
    is_guest: bool,
    #[serde(default)]
    payment_link: Option<String>,
    /// Where the seller serves the merchant's logo; `None` for an order an
    /// earlier version kept.
    #[serde(default)]
    logo: Option<String>,
}

impl StoredOrder {
    fn invoice_key(&self) -> [u8; 32] {
        bitrefill_invoice_key(&self.view.id)
    }
}

/// The order in the row `key`, when it is one of Bitrefill's.
pub(super) fn bought(store: &WalletStore, key: &str, value: &str) -> Option<Bought> {
    let order: StoredOrder = key.starts_with(BITREFILL_ORDER).then(|| store.open_ctx(BITREFILL_ORDER_PURPOSE, value).ok()).flatten()?;
    Some(Bought {
        seller: GiftCardSeller::Bitrefill,
        key: order.invoice_key(),
        order_id: order.view.id,
        merchant_name: order.view.merchant_name,
        merchant_id: Some(order.view.merchant_id),
        logo: order.logo,
        minor: Some(order.view.face_minor),
        currency: order.view.currency,
        cards: 1,
        txid: order.view.txid,
    })
}

pub(in crate::api) struct CachedCatalog {
    pub merchants: Vec<BitrefillMerchant>,
    pub fetched: tokio::time::Instant,
}

fn check_bitrefill_enabled(
    state: &AppState,
    session: &Arc<NetworkSession>,
) -> Result<(), AppError> {
    super::check_session(state, session)?;
    let dir_name = session.network().dir_name();
    if !settings::read(&state.data_root)
        .bitrefill_gift_cards_networks
        .contains(&dir_name)
    {
        return Err(fail(
            "Enable experimental Bitrefill gift cards in Settings first.",
        ));
    }
    #[cfg(not(test))]
    if !matches!(session.network(), DashNetwork::Mainnet) {
        return Err(fail("Bitrefill gift cards are available on mainnet only."));
    }
    if !matches!(
        session.vault().status().state,
        LockState::Unlocked | LockState::Unencrypted
    ) {
        return Err(fail("Unlock the wallet to use Bitrefill gift cards."));
    }
    Ok(())
}

async fn bitrefill_session(state: &AppState) -> Result<(Arc<NetworkSession>, u64), AppError> {
    let (session, epoch) = state.session_and_epoch().await?;
    check_bitrefill_enabled(state, &session)?;
    Ok((session, epoch))
}

fn bitrefill_client(state: &AppState) -> Result<&Bitrefill, AppError> {
    #[cfg(test)]
    if let Some(injected) = state.gift_cards.bitrefill_test.get() {
        return injected.as_ref().map_err(Clone::clone);
    }
    state
        .gift_cards
        .bitrefill
        .get_or_init(Bitrefill::new)
        .as_ref()
        .map_err(Clone::clone)
}

pub(super) fn bitrefill_invoice_key(order_id: &str) -> [u8; 32] {
    sha256::Hash::hash(format!("bitrefill.v1:{order_id}").as_bytes()).to_byte_array()
}

fn normalize_country(raw: &str) -> Result<String, AppError> {
    let code = raw.trim().to_ascii_uppercase();
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(fail("Choose a valid 2-letter country code."));
    }
    Ok(code)
}

fn validate_email(raw: &str) -> Result<String, AppError> {
    let email = raw.trim();
    let mut parts = email.split('@');
    let local = parts.next().unwrap_or("");
    let domain = parts.next().unwrap_or("");
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || parts.next().is_some()
        || email.len() > 254
        || email.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(fail("Enter a valid email address for your receipt."));
    }
    Ok(email.to_owned())
}

fn parse_exact_package_value(raw: &str) -> Result<(String, u32), AppError> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 32
        || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err(fail("Choose a valid gift card amount."));
    }
    let mut parts = s.split('.');
    let whole_str = parts.next().unwrap_or("");
    let frac_str = parts.next();
    if parts.next().is_some() || (whole_str.is_empty() && frac_str.is_none_or(str::is_empty)) {
        return Err(fail("Choose a valid gift card amount."));
    }
    let whole: u64 = if whole_str.is_empty() {
        0
    } else {
        whole_str
            .parse()
            .map_err(|_| fail("Choose a valid gift card amount."))?
    };
    let frac: u64 = match frac_str {
        None => 0,
        Some(f) => {
            let trimmed = f.trim_end_matches('0');
            if trimmed.len() > 2 {
                return Err(fail("Choose a valid gift card amount."));
            }
            match trimmed.len() {
                0 => 0,
                1 => trimmed
                    .parse::<u64>()
                    .map_err(|_| fail("Choose a valid gift card amount."))?
                    * 10,
                2 => trimmed
                    .parse::<u64>()
                    .map_err(|_| fail("Choose a valid gift card amount."))?,
                _ => return Err(fail("Choose a valid gift card amount.")),
            }
        }
    };
    let minor = whole
        .checked_mul(100)
        .and_then(|w| w.checked_add(frac))
        .filter(|&m| (1..=2_000_000_000).contains(&m))
        .ok_or_else(|| fail("Choose a valid gift card amount."))?;
    Ok((s.to_owned(), minor as u32))
}

fn format_exact_minor(minor: u32) -> String {
    let whole = minor / 100;
    let frac = minor % 100;
    if frac == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{frac:02}")
    }
}

fn map_status(s: &str) -> BitrefillOrderStatus {
    match s.trim().to_ascii_lowercase().as_str() {
        "unpaid" | "awaiting_payment" => BitrefillOrderStatus::Unpaid,
        "payment_detected" | "payment_confirmed" | "processing" | "paid" => {
            BitrefillOrderStatus::Processing
        }
        "complete" | "completed" | "delivered" => BitrefillOrderStatus::Complete,
        "expired" | "blocked" | "refunded" | "cancelled" | "canceled" | "failed" | "error" => {
            BitrefillOrderStatus::Failed
        }
        _ => BitrefillOrderStatus::Unknown,
    }
}

/// Terminal Bitrefill order states where the provider no longer owes a card or
/// refund for a recorded payment. Deliberately excludes `"expired"`, `"blocked"`,
/// and `"failed"`, because an expired/blocked/failed paid order may still need
/// compliance resolution, support, or a refund.
fn bitrefill_finished(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "complete" | "completed" | "delivered" | "refunded" | "cancelled" | "canceled"
    )
}

fn verify_bitrefill_quote(
    data: &InvoiceStatusData,
    invoice: &GiftInvoice,
    network: dashcore::Network,
) -> Result<(), AppError> {
    if !matches!(map_status(&data.status), BitrefillOrderStatus::Unpaid) {
        return Err(fail("This Bitrefill order is no longer awaiting payment."));
    }
    let Some(uri) = &data.payment_uri else {
        return Err(fail(
            "Bitrefill did not confirm payment instructions for this order. Create a new order before paying.",
        ));
    };
    let fresh = GiftInvoice::parse(uri, network)?;
    if fresh.address() != invoice.address() || fresh.duffs() != invoice.duffs() {
        return Err(fail(
            "The Bitrefill invoice changed. Create a new order before paying.",
        ));
    }
    Ok(())
}

struct BitrefillContext<'a> {
    session: Arc<NetworkSession>,
    epoch: u64,
    store: WalletStore,
    state: &'a AppState,
    _guard: tokio::sync::MutexGuard<'a, ()>,
}

impl<'a> BitrefillContext<'a> {
    async fn open(state: &'a AppState, wallet_id: &str) -> Result<Self, AppError> {
        Self::open_wallet(state, parse_wallet_id(wallet_id)?).await
    }

    async fn open_wallet(state: &'a AppState, wallet: WalletId) -> Result<Self, AppError> {
        let guard = state.gift_cards.bitrefill_serial.lock().await;
        let (session, epoch) = bitrefill_session(state).await?;
        if session.wallet_info(&wallet).is_err() || !session.vault().has_wallet_secret(&wallet.0) {
            return Err(fail("Choose a wallet that can send DASH to buy a gift card."));
        }
        Ok(Self {
            store: WalletStore::new(Arc::clone(&session), wallet),
            session,
            epoch,
            state,
            _guard: guard,
        })
    }

    async fn read_auth(&self) -> Result<StoredAuth, AppError> {
        let rows = self
            .session
            .gift_card_rows(self.store.wallet())
            .await
            .map_err(|_| super::store::storage_error())?;
        let store = self.store.clone();
        let had_auth = rows
            .iter()
            .any(|(key, _)| key == SESSION || key == BITREFILL_AUTH);
        let auth = super::store::blocking(move || {
            if let Some((_, sealed)) = rows.iter().find(|(k, _)| k == SESSION) {
                return store.open_session(SESSION, sealed);
            }
            if let Some((_, sealed)) = rows.iter().find(|(k, _)| k == BITREFILL_AUTH) {
                return store.open_legacy_session(BITREFILL_AUTH_PURPOSE, sealed);
            }
            Ok(None)
        })
        .await?;
        if had_auth && auth.is_none() {
            let wallet = self.store.wallet();
            self.session
                .write_gift_card_rows(vec![
                    (wallet, SESSION.to_owned(), None),
                    (wallet, BITREFILL_AUTH.to_owned(), None),
                ])
                .await
                .map_err(|_| super::store::storage_error())?;
        }
        Ok(auth.unwrap_or_default())
    }

    async fn write_auth(&self, auth: &StoredAuth) -> Result<(), AppError> {
        let store = self.store.clone();
        let data = auth.clone();
        let sealed = super::store::blocking(move || store.seal_session(SESSION, &data)).await?;
        let wallet = self.store.wallet();
        self.session
            .write_gift_card_rows(vec![
                (wallet, SESSION.to_owned(), Some(sealed)),
                (wallet, BITREFILL_AUTH.to_owned(), None),
            ])
            .await
            .map_err(|_| super::store::storage_error())
    }

    async fn live_stored_access(&self) -> Result<Option<Zeroizing<String>>, AppError> {
        Ok(self
            .read_auth()
            .await?
            .access
            .as_ref()
            .and_then(AccessToken::live))
    }

    async fn forget_access(&self, is_user: bool, token: &str) -> Result<(), AppError> {
        if !is_user {
            self.state
                .gift_cards
                .bitrefill_forget_guest_token(&self.store.scope(), Some(token));
            return Ok(());
        }
        let mut auth = self.read_auth().await?;
        if auth
            .access
            .as_ref()
            .is_some_and(|access| access.value.as_str() == token)
        {
            auth.access = None;
            self.write_auth(&auth).await?;
        }
        Ok(())
    }

    async fn read_orders(&self) -> Result<Vec<StoredOrder>, AppError> {
        let rows = self
            .session
            .gift_card_rows(self.store.wallet())
            .await
            .map_err(|_| super::store::storage_error())?;
        let store = self.store.clone();
        let mut orders: Vec<StoredOrder> = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for (k, v) in rows {
                if k.starts_with(BITREFILL_ORDER)
                    && let Ok(order) = store.open_ctx::<StoredOrder>(BITREFILL_ORDER_PURPOSE, &v)
                {
                    out.push(order);
                }
            }
            out
        })
        .await
        .map_err(|_| super::store::storage_error())?;
        orders.sort_by_key(|o| std::cmp::Reverse(o.view.created_at));
        Ok(orders)
    }

    async fn read_order_by_key(&self, key: [u8; 32]) -> Result<Option<StoredOrder>, AppError> {
        let row_key = format!("{BITREFILL_ORDER}{}", hex::encode(key));
        let rows = self
            .session
            .gift_card_rows(self.store.wallet())
            .await
            .map_err(|_| super::store::storage_error())?;
        let Some((_, sealed)) = rows.into_iter().find(|(k, _)| k == &row_key) else {
            return Ok(None);
        };
        let store = self.store.clone();
        let order = tokio::task::spawn_blocking(move || {
            store.open_ctx::<StoredOrder>(BITREFILL_ORDER_PURPOSE, &sealed)
        })
        .await
        .map_err(|_| super::store::storage_error())??;
        if order.invoice_key() != key {
            return Err(super::store::storage_error());
        }
        Ok(Some(order))
    }

    async fn read_order_by_id(&self, order_id: &str) -> Result<Option<StoredOrder>, AppError> {
        let Some(order) = self
            .read_order_by_key(bitrefill_invoice_key(order_id))
            .await?
        else {
            return Ok(None);
        };
        if order.view.id != order_id {
            return Err(super::store::storage_error());
        }
        Ok(Some(order))
    }

    async fn write_order(&self, order: &StoredOrder) -> Result<(), AppError> {
        let key = format!("{BITREFILL_ORDER}{}", hex::encode(order.invoice_key()));
        let store = self.store.clone();
        let data = order.clone();
        let sealed =
            tokio::task::spawn_blocking(move || store.seal_ctx(BITREFILL_ORDER_PURPOSE, &data))
                .await
                .map_err(|_| super::store::storage_error())??;
        self.session
            .write_gift_card_rows(vec![(self.store.wallet(), key, Some(sealed))])
            .await
            .map_err(|_| super::store::storage_error())
    }

    async fn delete_order_row(&self, key: [u8; 32]) -> Result<(), AppError> {
        let row_key = format!("{BITREFILL_ORDER}{}", hex::encode(key));
        self.session
            .write_gift_card_rows(vec![(self.store.wallet(), row_key, None)])
            .await
            .map_err(|_| super::store::storage_error())
    }

    fn ensure_ready(&self) -> Result<(), AppError> {
        check_bitrefill_enabled(self.state, &self.session)?;
        let wallet = self.store.wallet();
        if self.session.wallet_info(&wallet).is_err()
            || !self.session.vault().has_wallet_secret(&wallet.0)
        {
            return Err(fail(
                "Choose a wallet that can send DASH to buy a gift card.",
            ));
        }
        Ok(())
    }

    /// Ensures we have a dedicated registered OAuth client_id for guest
    /// `client_credentials` tokens, completely independent from the PKCE user
    /// sign-in `client_id` / `redirect_uri`.
    async fn ensure_guest_client_id(
        &self,
        start_gen: u64,
        force_register: bool,
    ) -> Result<String, AppError> {
        let wallet = self.store.wallet();
        if !force_register {
            let auth = self.read_auth().await?;
            if let Some(cid) = auth.guest_client_id {
                return Ok(cid);
            }
        }
        let client = bitrefill_client(self.state)?;
        let redirect_uri = "http://127.0.0.1:8098/callback";
        let cid = client.register_client(redirect_uri).await?;
        let _commit = self.state.gift_cards.bitrefill_auth_commit.lock().await;
        if !self.session.is_open()
            || self
                .state
                .gift_cards
                .bitrefill_wallet_generation(&self.store.scope())
                != start_gen
            || self.session.wallet_info(&wallet).is_err()
        {
            return Err(fail("This wallet is no longer available."));
        }
        let mut latest = self.read_auth().await?;
        latest.guest_client_id = Some(cid.clone());
        self.write_auth(&latest).await?;
        Ok(cid)
    }

    async fn refresh_user_session(&self) -> Result<Option<Zeroizing<String>>, AppError> {
        self.refresh_user_session_for(None).await
    }

    /// Refreshes a signed-in user session using the sealed single-use refresh token,
    /// atomically persisting the rotated refresh token before returning.
    /// Background refreshes (`pending == None`) only clear stored credentials on
    /// explicit OAuth `invalid_grant` / `invalid_client` rejection. Explicit sign-in
    /// (`pending == Some(_)`) also clears and falls through to fresh registration on
    /// non-retryable token-endpoint rejections (`TokenError::Rejected`), while
    /// preserving the token and propagating outages (`TokenError::Transient`).
    async fn refresh_user_session_for(
        &self,
        pending: Option<&Arc<watch::Sender<bool>>>,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        let wallet = self.store.wallet();
        let start_gen = self
            .state
            .gift_cards
            .bitrefill_wallet_generation(&self.store.scope());
        let auth = self.read_auth().await?;
        if pending.is_none() && auth.sign_in_cancelled {
            return Ok(None);
        }
        let (Some(client_id), Some(refresh)) =
            (auth.client_id.clone(), auth.refresh_token.clone())
        else {
            return Ok(None);
        };
        let client = bitrefill_client(self.state)?;
        match client.refresh_token(&client_id, &refresh).await {
            Ok(tok) => {
                let _commit = self.state.gift_cards.bitrefill_auth_commit.lock().await;
                if self
                    .state
                    .gift_cards
                    .bitrefill_wallet_generation(&self.store.scope())
                    != start_gen
                    || self.session.wallet_info(&wallet).is_err()
                {
                    return Err(fail("This wallet is no longer available."));
                }
                let mut latest = self.read_auth().await?;
                if latest.client_id.as_deref() != Some(client_id.as_str())
                    || latest.refresh_token.as_deref().map(String::as_str)
                        != Some(refresh.as_str())
                {
                    return Ok(None);
                }
                if let Some(rotated) = tok.refresh_token {
                    latest.refresh_token = Some(rotated);
                }
                let cancelled = pending.is_some_and(|tx| {
                    !self
                        .state
                        .gift_cards
                        .bitrefill_is_pending_auth_current(&self.store.scope(), tx)
                });
                latest.sign_in_cancelled = cancelled;
                latest.access = (!cancelled)
                    .then(|| AccessToken::new(tok.access_token.clone(), tok.expires_in, 30));
                self.write_auth(&latest).await?;
                if cancelled {
                    return Err(fail("Bitrefill sign-in was cancelled."));
                }
                Ok(Some(tok.access_token))
            }
            Err(error)
                if matches!(
                    error,
                    TokenError::InvalidGrant(_) | TokenError::InvalidClient(_)
                ) || (pending.is_some() && matches!(error, TokenError::Rejected(_))) =>
            {
                let _commit = self.state.gift_cards.bitrefill_auth_commit.lock().await;
                if self
                    .state
                    .gift_cards
                    .bitrefill_wallet_generation(&self.store.scope())
                    == start_gen
                    && self.session.wallet_info(&wallet).is_ok()
                    && let Ok(mut latest) = self.read_auth().await
                    && latest.client_id.as_deref() == Some(client_id.as_str())
                    && latest.refresh_token.as_deref().map(String::as_str)
                        == Some(refresh.as_str())
                {
                    if matches!(error, TokenError::InvalidClient(_) | TokenError::Rejected(_)) {
                        latest.client_id = None;
                        latest.redirect_uri = None;
                    }
                    latest.refresh_token = None;
                    latest.access = None;
                    let _ = self.write_auth(&latest).await;
                }
                Ok(None)
            }
            Err(err) => Err(err.into_app()),
        }
    }

    async fn live_guest_access(&self) -> Result<Zeroizing<String>, AppError> {
        let wallet = self.store.wallet();
        let start_gen = self
            .state
            .gift_cards
            .bitrefill_wallet_generation(&self.store.scope());
        if let Some(tok) = self
            .state
            .gift_cards
            .bitrefill_live_guest_token(&self.store.scope())
        {
            return Ok(tok);
        }
        let cid = self.ensure_guest_client_id(start_gen, false).await?;
        let client = bitrefill_client(self.state)?;
        let tok = match client.mint_guest_token(&cid).await {
            Ok(tok) => tok,
            Err(TokenError::InvalidClient(_)) => {
                let fresh_cid = self.ensure_guest_client_id(start_gen, true).await?;
                client
                    .mint_guest_token(&fresh_cid)
                    .await
                    .map_err(TokenError::into_app)?
            }
            Err(err) => return Err(err.into_app()),
        };
        let access = tok.access_token.clone();
        let _commit = self.state.gift_cards.bitrefill_auth_commit.lock().await;
        if !self.session.is_open()
            || self
                .state
                .gift_cards
                .bitrefill_wallet_generation(&self.store.scope())
                != start_gen
            || self.session.wallet_info(&wallet).is_err()
        {
            return Err(fail("This wallet is no longer available."));
        }
        self.state.gift_cards.bitrefill_keep_guest_token(
            &self.store.scope(),
            tok.access_token,
            tok.expires_in,
        );
        Ok(access)
    }

    async fn live_user_access(&self) -> Result<Zeroizing<String>, AppError> {
        if let Some(tok) = self.live_stored_access().await? {
            return Ok(tok);
        }
        if let Some(user_tok) = self.refresh_user_session().await? {
            return Ok(user_tok);
        }
        Err(fail(
            "Sign in with Bitrefill or check out as guest with a receipt email.",
        ))
    }

    /// Returns `(access_token, is_signed_in_user)`. Uses live user token if signed in,
    /// otherwise mints/reuses a 6-hour guest `client_credentials` token (re-registering
    /// the dynamic client once if Bitrefill returns `invalid_client`).
    async fn live_access(&self) -> Result<(Zeroizing<String>, bool), AppError> {
        if let Some(tok) = self.live_stored_access().await? {
            return Ok((tok, true));
        }
        if let Some(user_tok) = self.refresh_user_session().await? {
            return Ok((user_tok, true));
        }
        let guest_tok = self.live_guest_access().await?;
        Ok((guest_tok, false))
    }

    async fn run_mcp<T, F, Fut>(&self, f: F) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>, bool) -> Fut,
        Fut: std::future::Future<Output = Result<T, ApiError>>,
    {
        self.run_mcp_mode(McpAuthMode::Auto, f).await
    }

    async fn run_mcp_mode<T, F, Fut>(&self, mode: McpAuthMode, mut f: F) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>, bool) -> Fut,
        Fut: std::future::Future<Output = Result<T, ApiError>>,
    {
        let (tok, is_user) = match mode {
            McpAuthMode::Auto => self.live_access().await?,
            McpAuthMode::GuestOnly => (self.live_guest_access().await?, false),
            McpAuthMode::UserOnly => (self.live_user_access().await?, true),
        };
        match f(tok.clone(), is_user).await {
            Ok(v) => Ok(v),
            Err(ApiError::Unauthorized) => {
                self.forget_access(is_user, &tok).await?;
                let (fresh, fresh_user) = match mode {
                    McpAuthMode::Auto => self.live_access().await?,
                    McpAuthMode::GuestOnly => (self.live_guest_access().await?, false),
                    McpAuthMode::UserOnly => (self.live_user_access().await?, true),
                };
                f(fresh, fresh_user).await.map_err(ApiError::into_app)
            }
            Err(ApiError::App(e)) => Err(e),
        }
    }

    async fn fetch_invoice_status(
        &self,
        order_id: &str,
        access_token: Option<&str>,
        mode: McpAuthMode,
        network: dashcore::Network,
    ) -> Result<InvoiceStatusData, AppError> {
        let client = bitrefill_client(self.state)?;
        let id = order_id.to_owned();
        let at = access_token.map(str::to_owned);
        self.run_mcp_mode(mode, |tok, _| {
            let id = id.clone();
            let at = at.clone();
            async move {
                self.ensure_ready().map_err(ApiError::App)?;
                client.invoice_status(&tok, &id, at.as_deref(), network).await
            }
        })
        .await
    }
}

#[derive(Clone, Copy)]
enum McpAuthMode {
    Auto,
    GuestOnly,
    UserOnly,
}

pub(super) async fn bitrefill_account_status(
    state: &AppState,
    wallet_id: &str,
) -> Result<BitrefillAccount, AppError> {
    let context = BitrefillContext::open(state, wallet_id).await?;
    let auth = context.read_auth().await?;
    if auth.access.as_ref().and_then(AccessToken::live).is_some() {
        return Ok(BitrefillAccount::SignedIn { guest_email: auth.guest_email });
    }
    if auth.refresh_token.is_some() && auth.client_id.is_some() {
        if matches!(context.refresh_user_session().await, Ok(Some(_))) {
            return Ok(BitrefillAccount::SignedIn { guest_email: auth.guest_email });
        }
        let auth = context.read_auth().await?;
        if auth.refresh_token.is_some() && auth.client_id.is_some() {
            return Ok(BitrefillAccount::CanSignIn { guest_email: auth.guest_email });
        }
    }
    Ok(BitrefillAccount::Guest { guest_email: auth.guest_email })
}

pub(super) async fn bitrefill_resume(
    state: &AppState,
    wallet_id: &str,
) -> Result<BitrefillAccount, AppError> {
    bitrefill_account_status(state, wallet_id).await
}

struct PendingAuthGuard<'a> {
    state: &'a AppState,
    scope: WalletScope,
    cancel_tx: Arc<watch::Sender<bool>>,
}

impl Drop for PendingAuthGuard<'_> {
    fn drop(&mut self) {
        self.state
            .gift_cards
            .bitrefill_clear_pending_auth(&self.scope, &self.cancel_tx);
    }
}

/// Signs in to Bitrefill. Tries silent refresh if a refresh token is stored;
/// otherwise launches OAuth 2.1 PKCE in the system browser and waits for the
/// loopback callback (cancellable via `bitrefill_cancel_sign_in`).
pub(super) async fn bitrefill_sign_in(
    state: &AppState,
    wallet_id: &str,
) -> Result<BitrefillAccount, AppError> {
    let wallet = parse_wallet_id(wallet_id)?;
    let (session, _) = bitrefill_session(state).await?;
    let scope = (session.network().clone(), wallet);
    let (tx, mut cancel_rx) = watch::channel(false);
    let cancel_tx = Arc::new(tx);
    let start_gen = {
        let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
        state
            .gift_cards
            .bitrefill_set_pending_auth(&scope, Arc::clone(&cancel_tx));
        state.gift_cards.bitrefill_wallet_generation(&scope)
    };
    let _pending_guard = PendingAuthGuard {
        state,
        scope: scope.clone(),
        cancel_tx: Arc::clone(&cancel_tx),
    };

    let (client_id, redirect_uri, listener, pkce, auth_url, issuer) = {
        let context = BitrefillContext::open_wallet(state, wallet).await?;
        if !state
            .gift_cards
            .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
        {
            return Err(fail("Bitrefill sign-in was cancelled."));
        }
        super::check_session(state, &session)?;
        if context.live_stored_access().await?.is_some()
            || context
                .refresh_user_session_for(Some(&cancel_tx))
                .await?
                .is_some()
        {
            let auth = context.read_auth().await?;
            return Ok(BitrefillAccount::SignedIn {
                guest_email: auth.guest_email,
            });
        }
        if !state
            .gift_cards
            .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
        {
            return Err(fail("Bitrefill sign-in was cancelled."));
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| fail("Could not open local sign-in listener."))?;
        let port = listener
            .local_addr()
            .map_err(|_| fail("Could not determine local sign-in port."))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");
        let client = bitrefill_client(state)?;
        let client_id = tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return Err(fail("Bitrefill sign-in was cancelled."));
                }
                client.register_client(&redirect_uri).await?
            }
            res = client.register_client(&redirect_uri) => res?,
        };
        if !state
            .gift_cards
            .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
        {
            return Err(fail("Bitrefill sign-in was cancelled."));
        }
        let pkce = PkceFlow::generate()?;
        let auth_url = client.authorize_url(&client_id, &redirect_uri, &pkce)?;
        let issuer = client.oauth_issuer();
        (client_id, redirect_uri, listener, pkce, auth_url, issuer)
    };

    #[cfg(not(test))]
    {
        if !state
            .gift_cards
            .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
        {
            return Err(fail("Bitrefill sign-in was cancelled."));
        }
        let open_url = auth_url.as_str().to_owned();
        let open_ok = tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(open_url))
            .await
            .is_ok_and(|res| res.is_ok());
        if !open_ok {
            return Err(fail("Could not open Bitrefill sign-in in your browser."));
        }
    }
    #[cfg(test)]
    let _ = auth_url;

    let code =
        await_loopback_callback(listener, &pkce.state, &issuer, cancel_rx, OAUTH_TIMEOUT).await?;

    let context = BitrefillContext::open_wallet(state, wallet).await?;
    if !state
        .gift_cards
        .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
    {
        return Err(fail("Bitrefill sign-in was cancelled."));
    }
    super::check_session(state, &session)?;
    let client = bitrefill_client(state)?;
    let tok = client
        .exchange_code(&client_id, &code, &pkce.verifier, &redirect_uri)
        .await?;
    let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
    if !state
        .gift_cards
        .bitrefill_is_pending_auth_current(&scope, &cancel_tx)
        || state.gift_cards.bitrefill_wallet_generation(&scope) != start_gen
        || context.session.wallet_info(&wallet).is_err()
    {
        return Err(fail("Bitrefill sign-in was cancelled."));
    }
    let mut auth = context.read_auth().await?;
    auth.client_id = Some(client_id);
    auth.redirect_uri = Some(redirect_uri);
    auth.refresh_token = tok.refresh_token;
    auth.access = Some(AccessToken::new(tok.access_token, tok.expires_in, 30));
    auth.sign_in_cancelled = false;
    context.write_auth(&auth).await?;
    state.gift_cards.forget_bitrefill_catalog(&scope);
    Ok(BitrefillAccount::SignedIn {
        guest_email: auth.guest_email,
    })
}

pub(super) async fn bitrefill_cancel_sign_in(
    state: &AppState,
    wallet_id: &str,
) -> Result<(), AppError> {
    let wallet = parse_wallet_id(wallet_id)?;
    let session = state.session().await?;
    let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
    state
        .gift_cards
        .bitrefill_cancel_pending_auth(&(session.network().clone(), wallet));
    Ok(())
}

pub(super) async fn bitrefill_sign_out(
    state: &AppState,
    wallet_id: &str,
) -> Result<BitrefillAccount, AppError> {
    let context = BitrefillContext::open(state, wallet_id).await?;
    let wallet = context.store.wallet();
    let scope = context.store.scope();
    let start_gen = state.gift_cards.bitrefill_wallet_generation(&scope);
    {
        let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
        state.gift_cards.bitrefill_cancel_pending_auth(&scope);
    }
    let auth = context.read_auth().await?;
    if let (Some(cid), Some(refresh)) = (auth.client_id.as_deref(), auth.refresh_token.as_deref())
        && let Ok(client) = bitrefill_client(state)
    {
        let _ = client.revoke_token(cid, refresh, "refresh_token").await;
    }
    let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
    state.gift_cards.bitrefill_cancel_pending_auth(&scope);
    if state.gift_cards.bitrefill_wallet_generation(&scope) != start_gen
        || context.session.wallet_info(&wallet).is_err()
    {
        return Err(fail("This wallet is no longer available."));
    }
    let mut latest = context.read_auth().await?;
    latest.client_id = None;
    latest.redirect_uri = None;
    latest.refresh_token = None;
    latest.access = None;
    latest.sign_in_cancelled = false;
    context.write_auth(&latest).await?;
    state.gift_cards.forget_bitrefill_catalog(&scope);
    Ok(BitrefillAccount::Guest {
        guest_email: latest.guest_email,
    })
}

pub(super) async fn bitrefill_merchants(
    state: &AppState,
    wallet_id: &str,
    country: String,
) -> Result<Vec<BitrefillMerchant>, AppError> {
    let country = normalize_country(&country)?;
    let wallet = parse_wallet_id(wallet_id)?;
    let (session, _) = bitrefill_session(state).await?;
    if session.wallet_info(&wallet).is_err() || !session.vault().has_wallet_secret(&wallet.0) {
        return Err(fail("Choose a wallet that can send DASH to buy a gift card."));
    }
    let cache_key = ((session.network().clone(), wallet), country.clone());
    // Serve from in-memory per-country cache if fresh (only after session/settings/wallet gates pass).
    {
        let cache = state.gift_cards.bitrefill_catalog();
        if let Some(entry) = cache.get(&cache_key)
            && entry.fetched.elapsed() < CATALOG_TTL
        {
            return Ok(entry.merchants.clone());
        }
    }
    let client = bitrefill_client(state)?;
    let (tok, is_user) = {
        let context = BitrefillContext::open_wallet(state, wallet).await?;
        super::check_session(state, &session)?;
        context.live_access().await?
    };
    let pairs = match client.search_gift_cards(&tok, &country).await {
        Ok(pairs) => pairs,
        Err(ApiError::Unauthorized) => {
            let (fresh, _) = {
                let context = BitrefillContext::open_wallet(state, wallet).await?;
                super::check_session(state, &session)?;
                context.forget_access(is_user, &tok).await?;
                context.live_access().await?
            };
            client
                .search_gift_cards(&fresh, &country)
                .await
                .map_err(ApiError::into_app)?
        }
        Err(ApiError::App(err)) => return Err(err),
    };

    let mut logo_sources = HashMap::new();
    let mut merchants = Vec::with_capacity(pairs.len());
    for (m, logo) in pairs {
        if let Some(url) = logo {
            logo_sources.insert(m.id.clone(), url);
        }
        merchants.push(m);
    }
    merchants.sort_by_key(|a| a.name.to_lowercase());
    check_bitrefill_enabled(state, &session)?;
    state
        .gift_cards
        .bitrefill_logos
        .merge_sources(logo_sources)
        .await;
    {
        let mut cache = state.gift_cards.bitrefill_catalog();
        cache.insert(
            cache_key,
            CachedCatalog {
                merchants: merchants.clone(),
                fetched: tokio::time::Instant::now(),
            },
        );
    }
    Ok(merchants)
}

pub(super) async fn bitrefill_logo(
    state: &AppState,
    merchant_id: String,
) -> Result<Option<String>, AppError> {
    checked_id(&merchant_id)?;
    let (session, _) = bitrefill_session(state).await?;
    let client = bitrefill_client(state)?;
    let dir = logo_cache_dir(&state.data_root);
    Ok(state
        .gift_cards
        .bitrefill_logos
        .logo_cached(client.client(), &merchant_id, Some(&dir), || {
            check_bitrefill_enabled(state, &session).is_ok()
        })
        .await)
}

pub(super) async fn bitrefill_merchant_details(
    state: &AppState,
    wallet_id: &str,
    merchant_id: String,
    currency: String,
) -> Result<BitrefillMerchantDetails, AppError> {
    checked_id(&merchant_id)?;
    let context = BitrefillContext::open(state, wallet_id).await?;
    let client = bitrefill_client(state)?;
    context
        .run_mcp(|tok, _| {
            let id = merchant_id.clone();
            let cur = currency.clone();
            async move { client.product_details(&tok, &id, &cur).await }
        })
        .await
        .map(|details| BitrefillMerchantDetails {
            links: state.gift_cards.links.give([details.instructions.as_deref(), None]),
            ..details
        })
}

pub(super) async fn bitrefill_purchase(
    state: &AppState,
    wallet_id: &str,
    purchase: BitrefillPurchase,
) -> Result<BitrefillOrder, AppError> {
    let BitrefillPurchase {
        merchant_id,
        merchant_name,
        currency,
        package_value,
        face_minor,
        payment_minor,
        email,
        guest,
    } = purchase;
    checked_id(&merchant_id)?;
    let (pkg_val, derived_face_minor) = parse_exact_package_value(&package_value)?;
    if face_minor == 0 || face_minor != derived_face_minor || payment_minor == Some(0) {
        return Err(fail("Choose a valid gift card amount."));
    }
    let clean_currency = currency.trim().to_ascii_uppercase();
    if clean_currency.len() != 3 || !clean_currency.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(fail("Invalid gift card currency."));
    }
    let clean_name = merchant_name.trim().to_owned();
    if clean_name.is_empty() || clean_name.len() > 160 {
        return Err(fail("Invalid merchant name."));
    }

    let context = BitrefillContext::open(state, wallet_id).await?;
    let wallet = context.store.wallet();
    let start_gen = state
        .gift_cards
        .bitrefill_wallet_generation(&context.store.scope());
    let client = bitrefill_client(state)?;
    let network = context.session.network().core_network();
    let validated_email = match email.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => Some(validate_email(e)?),
        None => None,
    };
    if guest && validated_email.is_none() {
        return Err(fail(
            "Enter an email address for your Bitrefill receipt, or sign in with Bitrefill.",
        ));
    }

    let auth_mode = if guest {
        McpAuthMode::GuestOnly
    } else {
        McpAuthMode::UserOnly
    };
    let product = context
        .run_mcp_mode(auth_mode, |tok, _| {
            let id = merchant_id.clone();
            let cur = clean_currency.clone();
            async move { client.product_details(&tok, &id, &cur).await }
        })
        .await?;
    if !product.in_stock || !product.supports_dash {
        return Err(fail(
            "This Bitrefill gift card is not currently available for Dash payment.",
        ));
    }
    let (verified_package_value, verified_face_minor, verified_payment_minor) = if let Some(pkg) =
        product
            .packages
            .iter()
            .find(|p| p.package_value == pkg_val && p.face_minor == derived_face_minor)
    {
        (pkg.package_value.clone(), pkg.face_minor, pkg.payment_minor)
    } else if let (Some(min), Some(max)) = (product.min_minor, product.max_minor)
        && derived_face_minor >= min
        && derived_face_minor <= max
        && (derived_face_minor - min).is_multiple_of(product.step_minor.unwrap_or(100).max(1))
    {
        (format_exact_minor(derived_face_minor), derived_face_minor, None)
    } else {
        return Err(fail("Choose an available gift card amount."));
    };
    let verified_name = if product.name.trim().is_empty() {
        clean_name
    } else {
        product.name.trim().to_owned()
    };
    let verified_currency = product.currency;

    let buy = context
        .run_mcp_mode(auth_mode, |tok, is_user| {
            let id = merchant_id.clone();
            let pv = verified_package_value.clone();
            let em = if guest { validated_email.clone() } else { None };
            let ready = context.ensure_ready();
            async move {
                ready.map_err(ApiError::App)?;
                if guest && is_user {
                    return Err(ApiError::App(fail(
                        "Guest checkout cannot use a Bitrefill account token.",
                    )));
                }
                if !guest && !is_user {
                    return Err(ApiError::App(fail(
                        "Sign in with Bitrefill or check out as guest with a receipt email.",
                    )));
                }
                if guest && em.is_none() {
                    return Err(ApiError::App(fail(
                        "Enter an email address for your Bitrefill receipt, or sign in with Bitrefill.",
                    )));
                }
                client.buy_product(&tok, &id, &pv, em.as_deref(), network).await
            }
        })
        .await?;
    let is_guest = guest;

    checked_id(&buy.invoice_id)?;
    let invoice = GiftInvoice::parse(&buy.payment_uri, network)?;
    if super::costs_far_over(state, invoice.duffs(), verified_face_minor, &verified_currency).await {
        return Err(fail("Bitrefill returned an order that differs from the one asked for."));
    }
    let window_secs = (buy.expiration_minutes * 60)
        .clamp(60, 900)
        .saturating_sub(30)
        .max(30);
    let ts = now();
    let order = BitrefillOrder {
        id: buy.invoice_id,
        merchant_id,
        merchant_name: verified_name,
        currency: verified_currency,
        face_minor: verified_face_minor,
        payment_minor: verified_payment_minor,
        status: BitrefillOrderStatus::Unpaid,
        invoice: Some(invoice),
        txid: None,
        payment_unknown: false,
        country: normalize_country(&product.country).ok(),
        created_at: ts,
        expires_at: ts.saturating_add(window_secs),
    };
    let stored = StoredOrder {
        view: order.clone(),
        access_token: buy.invoice_access_token,
        is_guest,
        payment_link: buy.payment_link,
        logo: state.gift_cards.bitrefill_logos.address(&order.merchant_id),
    };
    let key = stored.invoice_key();
    context.write_order(&stored).await?;
    state.gift_cards.start_quote_for(key, window_secs);

    if is_guest && let Some(em) = validated_email {
        let _commit = state.gift_cards.bitrefill_auth_commit.lock().await;
        if state
            .gift_cards
            .bitrefill_wallet_generation(&context.store.scope())
            == start_gen
            && context.session.wallet_info(&wallet).is_ok()
            && let Ok(mut auth) = context.read_auth().await
            && auth.guest_email.as_deref() != Some(em.as_str())
        {
            auth.guest_email = Some(em);
            let _ = context.write_auth(&auth).await;
        }
    }

    Ok(order)
}

pub(super) async fn bitrefill_orders(
    state: &AppState,
    wallet_id: &str,
) -> Result<Vec<BitrefillOrder>, AppError> {
    let context = BitrefillContext::open(state, wallet_id).await?;
    let mut local = context.read_orders().await?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut persisted: HashSet<String> = HashSet::new();
    for (i, o) in local.iter().enumerate() {
        seen.insert(o.view.id.clone(), i);
        persisted.insert(o.view.id.clone());
    }

    // If signed in (or holding a refreshable user session), also merge recent account invoices.
    let has_user_session = context.read_auth().await.ok().is_some_and(|auth| {
        auth.access.as_ref().and_then(AccessToken::live).is_some()
            || (auth.refresh_token.is_some() && auth.client_id.is_some())
    });
    if has_user_session
        && let Ok(client) = bitrefill_client(state)
        && let Ok(remote) = context
            .run_mcp(|tok, is_user| async move {
                if !is_user {
                    return Ok(Vec::new());
                }
                client.list_invoices(&tok, 25).await
            })
            .await
    {
        for item in remote {
            if let Some(&idx) = seen.get(&item.invoice_id) {
                let fresh = map_status(&item.status);
                if !matches!(fresh, BitrefillOrderStatus::Unknown)
                    && local[idx].view.status != fresh
                {
                    local[idx].view.status = fresh;
                    if persisted.contains(&item.invoice_id) {
                        let _ = context.write_order(&local[idx]).await;
                    }
                }
                continue;
            }
            if checked_id(&item.invoice_id).is_err() {
                continue;
            }
            seen.insert(item.invoice_id.clone(), local.len());
            local.push(StoredOrder {
                view: BitrefillOrder {
                    id: item.invoice_id,
                    merchant_id: String::new(),
                    merchant_name: item.merchant_name,
                    currency: item.currency,
                    face_minor: item.face_minor,
                    payment_minor: None,
                    status: map_status(&item.status),
                    invoice: None,
                    txid: None,
                    payment_unknown: false,
                    country: None,
                    created_at: item.created_at,
                    expires_at: 0,
                },
                access_token: None,
                is_guest: false,
                payment_link: None,
                logo: None,
            });
        }
    }

    local.sort_by_key(|o| std::cmp::Reverse(o.view.created_at));
    let keys: Vec<[u8; 32]> = local
        .iter()
        .filter(|o| o.view.txid.is_none())
        .map(|o| bitrefill_invoice_key(&o.view.id))
        .collect();
    let payments = context.session.invoice_payments(&keys).await;
    let mut views = Vec::with_capacity(local.len());
    for o in local {
        let mut view = o.view;
        let key = bitrefill_invoice_key(&view.id);
        if view.txid.is_none() {
            match &payments {
                Ok(map) => {
                    if let Some(txid) = map.get(&key) {
                        view.txid = Some(txid.clone());
                    }
                    view.payment_unknown = false;
                }
                Err(_) => {
                    view.payment_unknown = true;
                }
            }
        }
        if state.gift_cards.quote_deadline(&key).is_none() {
            view.invoice = None;
            view.expires_at = 0;
        }
        views.push(view);
    }
    Ok(views)
}

fn local_order_auth_mode(stored: &StoredOrder) -> McpAuthMode {
    if stored.is_guest {
        McpAuthMode::GuestOnly
    } else {
        McpAuthMode::UserOnly
    }
}

pub(super) async fn bitrefill_order_details(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<BitrefillOrderDetails, AppError> {
    checked_id(&order_id)?;
    let context = BitrefillContext::open(state, wallet_id).await?;
    let local_stored = context.read_order_by_id(&order_id).await?;
    let auth_mode = local_stored
        .as_ref()
        .map_or(McpAuthMode::UserOnly, local_order_auth_mode);
    let mut stored = local_stored.unwrap_or_else(|| StoredOrder {
        view: BitrefillOrder {
            id: order_id.clone(),
            merchant_id: String::new(),
            merchant_name: "Bitrefill Gift Card".to_owned(),
            currency: "USD".to_owned(),
            face_minor: 0,
            payment_minor: None,
            status: BitrefillOrderStatus::Unknown,
            invoice: None,
            txid: None,
            payment_unknown: false,
            country: None,
            created_at: 0,
            expires_at: 0,
        },
        access_token: None,
        is_guest: false,
        payment_link: None,
        logo: None,
    });

    let network = context.session.network().core_network();
    let data = context
        .fetch_invoice_status(
            &order_id,
            stored.access_token.as_deref().map(String::as_str),
            auth_mode,
            network,
        )
        .await?;

    let key = stored.invoice_key();
    let txid = context.session.invoice_payment(key).await?;
    let status = map_status(&data.status);
    let finished = bitrefill_finished(&data.status);
    let mut view = stored.view.clone();
    view.status = status.clone();
    if view.created_at == 0 {
        if let Some(name) = data.merchant_name.as_ref() {
            view.merchant_name = name.clone();
        }
        if let Some(cur) = data.currency.as_ref() {
            view.currency = cur.clone();
        }
        if let Some(face) = data.face_minor {
            view.face_minor = face;
            view.payment_minor = None;
        }
    }
    view.txid = txid;
    view.payment_unknown = false;
    if state.gift_cards.quote_deadline(&key).is_none() {
        view.expires_at = 0;
    }
    let invoice_verifiable = matches!(status, BitrefillOrderStatus::Unpaid)
        && view.expires_at > 0
        && view
            .invoice
            .as_ref()
            .is_some_and(|inv| verify_bitrefill_quote(&data, inv, network).is_ok());
    if stored.view.created_at > 0 {
        let mut changed = false;
        if !matches!(status, BitrefillOrderStatus::Unknown) && stored.view.status != status {
            stored.view.status = status.clone();
            changed = true;
        }
        if view.txid.is_some() && stored.view.txid != view.txid {
            stored.view.txid = view.txid.clone();
            changed = true;
        }
        if (view.expires_at == 0
            || !matches!(
                status,
                BitrefillOrderStatus::Unpaid | BitrefillOrderStatus::Unknown
            ))
            && stored.view.expires_at != 0
        {
            stored.view.expires_at = 0;
            changed = true;
        }
        if changed {
            let _ = context.write_order(&stored).await;
        }
    }
    check_bitrefill_enabled(state, &context.session)?;

    let cards = if matches!(status, BitrefillOrderStatus::Complete) {
        data.cards
            .into_iter()
            .map(|c: InvoiceOrderCard| {
                let claim_host = redeem_page(c.claim_link.as_deref(), c.code.as_deref())
                    .and_then(|u| u.domain().map(str::to_owned));
                let mut extras = c.extras;
                // A link the wallet does not open is still shown as text.
                if let Some(link) = c.claim_link.filter(|link| claim_url(link).is_none()) {
                    extras.push(super::GiftCardField {
                        label: "Link".to_owned(),
                        value: link,
                    });
                }
                BitrefillCardSecret {
                    code: c.code,
                    pin: c.pin,
                    claim_host,
                    links: state.gift_cards.links.give([c.instructions.as_deref(), None]),
                    instructions: c.instructions,
                    barcode: c.barcode,
                    expires: c.expires,
                    extras,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(BitrefillOrderDetails {
        order: view,
        invoice_verifiable,
        finished,
        cards,
    })
}

pub(super) async fn bitrefill_open_claim(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
    card: u32,
    host: String,
) -> Result<(), AppError> {
    checked_id(&order_id)?;
    let context = BitrefillContext::open(state, wallet_id).await?;
    let matched = context.read_order_by_id(&order_id).await?;
    let access_token = matched
        .as_ref()
        .and_then(|o| o.access_token.as_deref().map(String::as_str));
    let auth_mode = matched
        .as_ref()
        .map_or(McpAuthMode::UserOnly, local_order_auth_mode);
    let network = context.session.network().core_network();
    let data = context
        .fetch_invoice_status(&order_id, access_token, auth_mode, network)
        .await?;
    if !matches!(map_status(&data.status), BitrefillOrderStatus::Complete) {
        return Err(fail("This Bitrefill gift card is not ready to redeem yet."));
    }
    let url = data
        .cards
        .get(card as usize)
        .and_then(|c| redeem_page(c.claim_link.as_deref(), c.code.as_deref()))
        .filter(|u| u.domain() == Some(host.as_str()))
        .ok_or_else(|| {
            fail("The redemption link changed or is unavailable. Refresh the order.")
        })?;
    check_bitrefill_enabled(state, &context.session)?;
    let open_failed = || fail("Could not open the Bitrefill redemption link.");
    tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url.as_str()))
        .await
        .map_err(|_| open_failed())?
        .map_err(|_| open_failed())
}

pub(super) async fn bitrefill_delete_order(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<(), AppError> {
    checked_id(&order_id)?;
    let context = BitrefillContext::open(state, wallet_id).await?;
    let stored = context
        .read_order_by_id(&order_id)
        .await?
        .ok_or_else(|| fail("This Bitrefill order is unavailable."))?;
    let key = stored.invoice_key();
    let Some(deletion) = state.sends.reserve_invoice_deletion(key) else {
        return Err(fail(
            "Finish or cancel the active payment before removing this order.",
        ));
    };
    let access_token = stored.access_token.as_deref().cloned();
    let auth_mode = local_order_auth_mode(&stored);
    let network = context.session.network().core_network();
    super::refuse_if_paid(&context.session, key, || async {
        context
            .fetch_invoice_status(&order_id, access_token.as_deref(), auth_mode, network)
            .await
            .is_ok_and(|data| bitrefill_finished(&data.status))
    })
    .await?;
    check_bitrefill_enabled(state, &context.session)?;
    context.delete_order_row(key).await?;
    deletion.commit();
    state.gift_cards.forget_quote(&key);
    state.gift_cards.forget_bitrefill_key(&key);
    Ok(())
}

pub(super) async fn bitrefill_check_before_prepare(
    state: &AppState,
    key: [u8; 32],
    wallet: WalletId,
) -> Result<(String, u64, tokio::time::Instant), AppError> {
    let context = BitrefillContext::open_wallet(state, wallet).await?;
    let stored = context
        .read_order_by_key(key)
        .await?
        .ok_or_else(|| fail("Refresh the Bitrefill order before paying."))?;
    let invoice = stored
        .view
        .invoice
        .as_ref()
        .ok_or_else(|| fail("The Bitrefill invoice is unavailable."))?;
    if context.session.invoice_payment(key).await?.is_some() {
        return Err(fail(
            "A payment was already started for this Bitrefill order.",
        ));
    }
    let network = context.session.network().core_network();
    let data = context
        .fetch_invoice_status(
            &stored.view.id,
            stored.access_token.as_deref().map(String::as_str),
            local_order_auth_mode(&stored),
            network,
        )
        .await?;
    verify_bitrefill_quote(&data, invoice, network)?;
    super::check_worth(state, "Bitrefill", invoice.duffs(), stored.view.face_minor, &stored.view.currency).await?;
    let deadline = state.gift_cards.open_quote(&key)?;
    check_bitrefill_enabled(state, &context.session)?;
    Ok((invoice.address().to_owned(), invoice.duffs(), deadline))
}

pub(super) async fn bitrefill_draft(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<u64, AppError> {
    checked_id(&order_id)?;
    let context = BitrefillContext::open(state, wallet_id).await?;
    let stored = context
        .read_order_by_id(&order_id)
        .await?
        .ok_or_else(|| fail("This Bitrefill order is unavailable."))?;
    let key = stored.invoice_key();
    let invoice = stored
        .view
        .invoice
        .as_ref()
        .ok_or_else(|| fail("The Bitrefill invoice is unavailable or has expired."))?;
    if state.gift_cards.quote_deadline(&key).is_none() {
        return Err(fail("The Bitrefill invoice is unavailable or has expired."));
    }
    if context.session.invoice_payment(key).await?.is_some() {
        return Err(fail(
            "A payment was already started for this Bitrefill order.",
        ));
    }
    let network = context.session.network().core_network();
    let data = context
        .fetch_invoice_status(
            &order_id,
            stored.access_token.as_deref().map(String::as_str),
            local_order_auth_mode(&stored),
            network,
        )
        .await?;
    verify_bitrefill_quote(&data, invoice, network)?;
    state.gift_cards.open_quote(&key)?;
    check_bitrefill_enabled(state, &context.session)?;
    let draft = context.session.new_tx_draft(context.store.wallet())?;
    draft.keep_out_of_address_book();
    draft.small_change_to_fee();
    let id = state
        .sends
        .insert_send_draft(context.epoch, draft, Some(key))?;
    state
        .gift_cards
        .mark_bitrefill_key(key, |k| state.sends.has_invoice_draft(k));
    Ok(id)
}

pub(super) async fn bitrefill_broadcast(
    state: &AppState,
    order_id: String,
    draft: u64,
    prepared: u64,
) -> Result<super::send::BroadcastOutcome, AppError> {
    checked_id(&order_id)?;
    let key = state
        .sends
        .invoice_key(draft)?
        .ok_or_else(|| fail("This draft belongs to a different payment flow."))?;
    let wallet = state.sends.for_payment(draft, Some(key))?.wallet_id();
    let context = BitrefillContext::open_wallet(state, wallet).await?;
    let stored = context
        .read_order_by_id(&order_id)
        .await?
        .ok_or_else(|| fail("This Bitrefill order is unavailable."))?;
    if stored.invoice_key() != key {
        return Err(fail("This draft belongs to a different payment flow."));
    }
    let invoice = stored
        .view
        .invoice
        .as_ref()
        .ok_or_else(|| fail("The Bitrefill invoice is unavailable."))?;
    let tx = super::send::prepared_of(state, draft, prepared)?;
    let previous = context.session.invoice_payment(key).await?;
    if previous
        .as_deref()
        .is_some_and(|id| id != tx.summary().txid)
    {
        return Err(fail(
            "A payment was already started for this Bitrefill order.",
        ));
    }
    let network = context.session.network().core_network();
    let data = context
        .fetch_invoice_status(
            &order_id,
            stored.access_token.as_deref().map(String::as_str),
            local_order_auth_mode(&stored),
            network,
        )
        .await?;
    verify_bitrefill_quote(&data, invoice, network)?;
    let deadline = state.gift_cards.open_quote(&key)?;
    check_bitrefill_enabled(state, &context.session)?;
    let d = state.sends.for_payment(draft, Some(key))?;
    let tx = super::send::prepared_of(state, draft, prepared)?;
    invoice.verify(&tx.summary().outputs)?;
    Ok(
        super::send::broadcast_before(state, d, tx, prepared, key, deadline)
            .await?
            .into(),
    )
}

#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener as StdTcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use reqwest::Url;
    use serde_json::json;

    use super::*;
    use crate::ipc_tests::Demo;

    const ADDR: &str = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
    const URI: &str = "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678";
    const REGTEST_ADDR: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";

    async fn seed_user_access(state: &AppState, wallet: &str, value: Option<&str>) {
        let context = BitrefillContext::open(state, wallet).await.unwrap();
        let mut auth = context.read_auth().await.unwrap();
        auth.access =
            value.map(|value| AccessToken::new(Zeroizing::new(value.to_owned()), 3600, 30));
        context.write_auth(&auth).await.unwrap();
    }

    #[test]
    fn bitrefill_invoice_key_is_namespaced_and_deterministic() {
        let a = bitrefill_invoice_key("inv-123");
        let b = bitrefill_invoice_key("inv-123");
        let c = bitrefill_invoice_key("inv-456");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn verify_bitrefill_quote_enforces_status_address_amount_and_network() {
        let inv = GiftInvoice::parse(URI, dashcore::Network::Mainnet).unwrap();
        let ok = InvoiceStatusData {
            status: "unpaid".into(),
            payment_uri: Some(URI.into()),
            merchant_name: None,
            currency: None,
            face_minor: None,
            cards: vec![],
        };
        assert!(verify_bitrefill_quote(&ok, &inv, dashcore::Network::Mainnet).is_ok());
        assert!(verify_bitrefill_quote(&ok, &inv, dashcore::Network::Testnet).is_err());

        let missing = InvoiceStatusData {
            payment_uri: None,
            ..ok.clone()
        };
        assert!(verify_bitrefill_quote(&missing, &inv, dashcore::Network::Mainnet).is_err());

        let paid = InvoiceStatusData {
            status: "complete".into(),
            ..ok.clone()
        };
        assert!(verify_bitrefill_quote(&paid, &inv, dashcore::Network::Mainnet).is_err());

        let changed = InvoiceStatusData {
            payment_uri: Some(format!("dash:{ADDR}?amount=0.99999999")),
            ..ok
        };
        assert!(verify_bitrefill_quote(&changed, &inv, dashcore::Network::Mainnet).is_err());
    }

    #[test]
    fn validate_email_and_country_enforce_shape() {
        assert_eq!(normalize_country("de").unwrap(), "DE");
        assert!(normalize_country("USA").is_err());
        assert!(normalize_country("12").is_err());
        assert_eq!(validate_email(" user@example.com ").unwrap(), "user@example.com");
        assert!(validate_email("not-an-email").is_err());
        assert!(validate_email("a@b").is_err());
    }

    #[test]
    fn loopback_oauth_callback_validates_state_and_issuer() {
        tauri::async_runtime::block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let (_tx, rx) = watch::channel(false);
            let handle = tokio::spawn(async move {
                await_loopback_callback(
                    listener,
                    "expected-state",
                    "https://api.bitrefill.com/oauth/mcp",
                    rx,
                    Duration::from_secs(5),
                )
                .await
            });

            // Wrong state (even with ?error=) and loose path /callbackfoo are ignored; then valid state + issuer succeeds.
            let mut s0 = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tokio::io::AsyncWriteExt::write_all(
                &mut s0,
                b"GET /callback?error=access_denied&state=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
            drop(s0);

            let mut s1 = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tokio::io::AsyncWriteExt::write_all(
                &mut s1,
                b"GET /callbackfoo?code=bad&state=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
            drop(s1);

            let mut s2 = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tokio::io::AsyncWriteExt::write_all(
                &mut s2,
                b"GET /callback?code=auth-code-42&state=expected-state&iss=https%3A%2F%2Fapi.bitrefill.com%2Foauth%2Fmcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .unwrap();
            drop(s2);

            assert_eq!(handle.await.unwrap().unwrap(), "auth-code-42");
        });
    }

    #[test]
    fn guest_purchase_draft_prepare_and_delete_follow_bitrefill_contract() {
        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let invoice_status_calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&invoice_status_calls);
        let regtest_uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let regtest_uri_server = regtest_uri.clone();

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let mut content_len = 0usize;
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok() {
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);
                let body_str = String::from_utf8_lossy(&body).into_owned();

                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let resp_json = if path.starts_with("/oauth/mcp/register") {
                    json!({ "client_id": "mock-client-1" })
                } else if path.starts_with("/oauth/mcp/token") {
                    json!({ "access_token": "guest-tok-1", "expires_in": 21600, "token_type": "bearer" })
                } else if path.starts_with("/mcp") {
                    let rpc: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
                    let tool = rpc["params"]["name"].as_str().unwrap_or("");
                    let text = match tool {
                        "search-products" => {
                            "products[1]:\n  - _id: amazon_de-germany\n    countries[1]: DE\n    currency: EUR\n    in_stock: true\n    name: Amazon.de Germany\n    slug: amazon_de-germany\nfound: 1\npage: 1\nper_page: 250".to_owned()
                        }
                        "get-product-details" => json!({
                            "id": "amazon_de-germany",
                            "name": "Amazon.de Germany",
                            "country": "DE",
                            "currency": "EUR",
                            "in_stock": true,
                            "recipient_type": "none",
                            "payment_methods": { "address_based": ["dash"] },
                            "packages": [{
                                "package_value": "25",
                                "package_currency": "EUR",
                                "payment_currency": "EUR",
                                "payment_price": "26.25"
                            }]
                        })
                        .to_string(),
                        "buy-products" => json!({
                            "response": {
                                "invoice_id": "inv-br-1",
                                "invoice_access_token": "secret-access-token",
                                "expiration_minutes": 15,
                                "payment_info": {
                                    "BIP21": regtest_uri_server,
                                    "address": REGTEST_ADDR,
                                    "altcoinPrice": "0.12345678",
                                }
                            }
                        })
                        .to_string(),
                        "get-invoice-by-id" => {
                            let n = calls_ref.fetch_add(1, Ordering::SeqCst);
                            let args = &rpc["params"]["arguments"];
                            assert_eq!(args["invoice_access_token"].as_str(), Some("secret-access-token"));
                            let status = if n <= 2 { "unpaid" } else { "complete" };
                            json!({
                                "invoice_id": "inv-br-1",
                                "invoice_status": status,
                                "payment_info": { "BIP21": regtest_uri_server },
                                "orders": if status == "complete" {
                                    json!([{
                                        "id": "ord-1",
                                        "status": "delivered",
                                        "redemption_info": { "code": "DE-CODE-99", "pin": "7777" }
                                    }])
                                } else {
                                    json!([])
                                }
                            })
                            .to_string()
                        }
                        _ => "{}".to_owned(),
                    };
                    json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": text }] } })
                } else {
                    json!({})
                };

                let payload = resp_json.to_string();
                let mut w = stream;
                let _ = write!(
                    w,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let wallet: WalletId = wallet_id.parse().unwrap();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();

        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            let merchants = bitrefill_merchants(&state, &wallet_id, "de".into()).await.unwrap();
            assert_eq!(merchants.len(), 1);
            assert_eq!(merchants[0].currency, "EUR");

            // Mismatched face_minor vs package_value is rejected before hitting Bitrefill.
            assert!(
                bitrefill_purchase(
                    &state,
                    &wallet_id,
                    BitrefillPurchase {
                        merchant_id: "amazon_de-germany".into(),
                        merchant_name: "Amazon.de".into(),
                        currency: "EUR".into(),
                        package_value: "25".into(),
                        face_minor: 5000,
                        payment_minor: Some(5000),
                        email: Some("buyer@example.com".into()),
                        guest: true,
                    },
                )
                .await
                .is_err()
            );

            // Extra sub-cent precision like "25.001" is rejected before hitting Bitrefill.
            assert!(
                bitrefill_purchase(
                    &state,
                    &wallet_id,
                    BitrefillPurchase {
                        merchant_id: "amazon_de-germany".into(),
                        merchant_name: "Amazon.de".into(),
                        currency: "EUR".into(),
                        package_value: "25.001".into(),
                        face_minor: 2500,
                        payment_minor: None,
                        email: Some("buyer@example.com".into()),
                        guest: true,
                    },
                )
                .await
                .is_err()
            );

            // Asking for DASH worth over twice the card is refused and not kept.
            // The €25 card is $27.50 here: 0.12345678 DASH is $61.73, then
            // $53.09, which is under twice the card only in its own currency.
            let far_over = |usd: f64| {
                state.gift_cards.price_dash("USD", usd);
                state.gift_cards.price_dash("EUR", usd / 1.1);
            };
            far_over(500.0);
            let refused = bitrefill_purchase(
                &state,
                &wallet_id,
                BitrefillPurchase {
                    merchant_id: "amazon_de-germany".into(),
                    merchant_name: "Amazon.de".into(),
                    currency: "EUR".into(),
                    package_value: "25".into(),
                    face_minor: 2500,
                    payment_minor: Some(2625),
                    email: Some("buyer@example.com".into()),
                    guest: true,
                },
            )
            .await;
            assert_eq!(refused.err().unwrap().message, "Bitrefill returned an order that differs from the one asked for.");
            assert!(bitrefill_orders(&state, &wallet_id).await.unwrap().is_empty());
            far_over(430.0);

            let order = bitrefill_purchase(
                &state,
                &wallet_id,
                BitrefillPurchase {
                    merchant_id: "amazon_de-germany".into(),
                    merchant_name: "Spoofed Name".into(),
                    currency: "EUR".into(),
                    package_value: "25".into(),
                    face_minor: 2500,
                    payment_minor: Some(2625),
                    email: Some("buyer@example.com".into()),
                    guest: true,
                },
            )
            .await
            .unwrap();
            assert_eq!(order.id, "inv-br-1");
            assert_eq!(order.merchant_name, "Amazon.de Germany");
            assert_eq!(order.payment_minor, Some(2625));
            assert_eq!(order.currency, "EUR");

            let draft_id = bitrefill_draft(&state, &wallet_id, order.id.clone()).await.unwrap();
            let key = bitrefill_invoice_key(&order.id);
            assert!(state.gift_cards.is_bitrefill_key(&key));
            // Ordinary broadcast / PSBT paths cannot hijack a Bitrefill draft.
            assert!(state.sends.for_payment(draft_id, None).is_err());

            far_over(500.0);
            let refused = bitrefill_check_before_prepare(&state, key, wallet).await.err().unwrap();
            assert_eq!(refused.message, "Bitrefill asks for far more DASH than this card is worth. Get a new price.");
            far_over(430.0);

            // First check_before_prepare sees unpaid & matching URI -> succeeds.
            let (addr, duffs, _) =
                bitrefill_check_before_prepare(&state, key, wallet)
                    .await
                    .unwrap();
            assert_eq!(addr, REGTEST_ADDR);
            assert_eq!(duffs, 12_345_678);

            // Second check_before_prepare sees status=complete -> refuses to sign.
            assert!(
                bitrefill_check_before_prepare(&state, key, wallet)
                    .await
                    .is_err()
            );

            // Active prepare guard blocks deletion; once released, deleting an order with an idle open draft succeeds and closes the draft.
            let active_prepare = state.sends.reserve_prepared(draft_id).unwrap();
            assert!(bitrefill_delete_order(&state, &wallet_id, order.id.clone()).await.is_err());
            drop(active_prepare);

            bitrefill_delete_order(&state, &wallet_id, order.id).await.unwrap();
            assert!(!state.sends.has_invoice_draft(&key));
            assert!(bitrefill_orders(&state, &wallet_id).await.unwrap().is_empty());

            // Disabling Bitrefill in Settings prevents serving cached merchants.
            let mut ui_off = settings::read(&state.data_root);
            ui_off.bitrefill_gift_cards_networks.clear();
            settings::write(&state.data_root, &ui_off).unwrap();
            assert!(bitrefill_merchants(&state, &wallet_id, "de".into()).await.is_err());
        });
    }

    #[test]
    fn refresh_user_session_preserves_token_on_transient_error_and_clears_on_400() {
        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let mut content_len = 0usize;
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok() {
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);

                let n = calls_ref.fetch_add(1, Ordering::SeqCst);
                let (status, payload) = match n {
                    0 => ("503 Service Unavailable", r#"{"error":"temporarily_unavailable"}"#),
                    1 => ("503 Service Unavailable", r#"{"error":"invalid_grant"}"#),
                    _ => ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
                };
                let mut w = stream;
                let _ = write!(
                    w,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();
        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            let ctx = BitrefillContext::open(&state, &wallet_id).await.unwrap();
            ctx.write_auth(&StoredAuth {
                client_id: Some("cid-1".into()),
                guest_client_id: None,
                redirect_uri: Some("http://127.0.0.1:9999/callback".into()),
                refresh_token: Some(Zeroizing::new("rt-secret".into())),
                guest_email: None,
                ..Default::default()
            })
            .await
            .unwrap();

            // 503 transient failure returns Err AND keeps the sealed refresh token (even if body says invalid_grant).
            assert!(ctx.refresh_user_session().await.is_err());
            assert_eq!(
                ctx.read_auth().await.unwrap().refresh_token.as_deref().map(String::as_str),
                Some("rt-secret")
            );
            assert!(ctx.refresh_user_session().await.is_err());
            assert_eq!(
                ctx.read_auth().await.unwrap().refresh_token.as_deref().map(String::as_str),
                Some("rt-secret")
            );

            // 400 invalid_grant clears the refresh token and falls back cleanly.
            assert_eq!(ctx.refresh_user_session().await.unwrap(), None);
            assert!(ctx.read_auth().await.unwrap().refresh_token.is_none());
        });
    }

    #[test]
    fn bitrefill_paid_order_stays_until_finished_and_details_gates_pay() {
        assert!(!bitrefill_finished("unpaid"));
        assert!(!bitrefill_finished("processing"));
        assert!(!bitrefill_finished("expired"));
        assert!(!bitrefill_finished("blocked"));
        assert!(!bitrefill_finished("failed"));
        assert!(bitrefill_finished("complete"));
        assert!(bitrefill_finished("delivered"));
        assert!(bitrefill_finished("refunded"));
        assert!(bitrefill_finished("cancelled"));

        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let status_calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&status_calls);
        let regtest_uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let regtest_uri_server = regtest_uri.clone();

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let mut content_len = 0usize;
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok() {
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                    line.clear();
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);
                let body_str = String::from_utf8_lossy(&body).into_owned();
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let resp_json = if path.starts_with("/oauth/mcp/register") {
                    json!({ "client_id": "mock-client-2" })
                } else if path.starts_with("/oauth/mcp/token") {
                    json!({ "access_token": "guest-tok-2", "expires_in": 21600, "token_type": "bearer" })
                } else if path.starts_with("/mcp") {
                    let rpc: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
                    let tool = rpc["params"]["name"].as_str().unwrap_or("");
                    let text = match tool {
                        "get-product-details" => json!({
                            "id": "amazon_com-usa",
                            "name": "Amazon.com",
                            "country_code": "US",
                            "currency": "USD",
                            "in_stock": true,
                            "recipient_type": "none",
                            "payment_methods": { "address_based": ["dash"] },
                            "packages": [{
                                "package_value": "5",
                                "package_currency": "USD",
                                "payment_currency": "USD",
                                "payment_price": "5.25"
                            }]
                        })
                        .to_string(),
                        "buy-products" => json!({
                            "response": {
                                "invoice_id": "inv-br-1617",
                                "invoice_access_token": "tok-1617",
                                "expiration_minutes": 15,
                                "payment_info": { "BIP21": regtest_uri_server }
                            }
                        })
                        .to_string(),
                        "get-invoice-by-id" => {
                            let n = calls_ref.fetch_add(1, Ordering::SeqCst);
                            match n {
                                // 0: matching unpaid -> invoice_verifiable = true
                                0 => json!({
                                    "invoice_id": "inv-br-1617",
                                    "invoice_status": "unpaid",
                                    "payment_info": { "BIP21": regtest_uri_server },
                                    "orders": []
                                })
                                .to_string(),
                                // 1: unpaid with changed amount -> invoice_verifiable = false
                                1 => json!({
                                    "invoice_id": "inv-br-1617",
                                    "invoice_status": "unpaid",
                                    "payment_info": { "BIP21": format!("dash:{REGTEST_ADDR}?amount=0.99999999") },
                                    "orders": []
                                })
                                .to_string(),
                                // 2 & 3: expired after payment recorded -> finished = false, delete refused
                                2 | 3 => json!({
                                    "invoice_id": "inv-br-1617",
                                    "invoice_status": "expired",
                                    "orders": []
                                })
                                .to_string(),
                                // 4+: complete -> finished = true, delete allowed
                                _ => json!({
                                    "invoice_id": "inv-br-1617",
                                    "invoice_status": "complete",
                                    "orders": [{ "id": "o1", "status": "delivered", "redemption_info": { "pin": "CODE-1617" } }]
                                })
                                .to_string(),
                            }
                        }
                        _ => "{}".to_owned(),
                    };
                    json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": text }] } })
                } else {
                    json!({})
                };
                let payload = resp_json.to_string();
                let mut w = stream;
                let _ = write!(
                    w,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();
        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            let order = bitrefill_purchase(
                &state,
                &wallet_id,
                BitrefillPurchase {
                    merchant_id: "amazon_com-usa".into(),
                    merchant_name: "Amazon".into(),
                    currency: "USD".into(),
                    package_value: "5".into(),
                    face_minor: 500,
                    payment_minor: Some(525),
                    email: Some("buyer@example.com".into()),
                    guest: true,
                },
            )
            .await
            .unwrap();
            assert_eq!(order.country.as_deref(), Some("US"), "the country Bitrefill gives the product");
            let key = bitrefill_invoice_key(&order.id);

            let d0 = bitrefill_order_details(&state, &wallet_id, order.id.clone()).await.unwrap();
            assert!(d0.invoice_verifiable);
            assert!(!d0.finished);

            let d1 = bitrefill_order_details(&state, &wallet_id, order.id.clone()).await.unwrap();
            assert!(!d1.invoice_verifiable);
            assert!(!d1.finished);

            // Record a payment on this order; expired is NOT finished, so delete must be refused.
            let (session, _) = state.session_and_epoch().await.unwrap();
            dw_engine::test_support::bind_invoice_payment(
                &session,
                key,
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            );
            let d2 = bitrefill_order_details(&state, &wallet_id, order.id.clone()).await.unwrap();
            assert!(!d2.finished);
            let err = bitrefill_delete_order(&state, &wallet_id, order.id.clone())
                .await
                .unwrap_err();
            assert!(err.message.contains("payment was recorded"), "{}", err.message);

            // Once Bitrefill reports complete, delete succeeds.
            bitrefill_delete_order(&state, &wallet_id, order.id).await.unwrap();
            assert!(bitrefill_orders(&state, &wallet_id).await.unwrap().is_empty());
        });
    }

    #[test]
    fn loopback_callback_handles_split_tcp_request_line() {
        tauri::async_runtime::block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (_tx, rx) = watch::channel(false);
            let writer = tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
                stream
                    .write_all(b"GET /callback?code=split-code&sta")
                    .await
                    .unwrap();
                stream.flush().await.unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                stream
                    .write_all(b"te=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                    .await
                    .unwrap();
            });
            let code = await_loopback_callback(
                listener,
                "expected-state",
                "https://api.bitrefill.com/oauth/mcp",
                rx,
                std::time::Duration::from_secs(5),
            )
            .await
            .unwrap();
            assert_eq!(code, "split-code");
            writer.await.unwrap();
        });
    }

    /// A removal that was refused leaves the sign-in of what stays, also of a
    /// named account that isn't listed and has its keys here.
    #[test]
    fn a_refused_removal_keeps_the_gift_card_session() {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let other = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
        let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
        let words = b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let secret = dw_vault::mnemonic::derive_secret(words, b"", false).unwrap();
        let unlisted = [7; 32];
        session.vault().store_wallet_secret(&unlisted, &secret).unwrap();
        let unlisted = WalletId(unlisted);

        let gift_cards = &demo.state().gift_cards;
        let scopes = [wallet_id.parse().unwrap(), unlisted].map(|id| (dw_engine::DashNetwork::Regtest, id));
        for scope in &scopes {
            gift_cards.bitrefill_keep_guest_token(scope, Zeroizing::new("guest-token-secret".into()), 3600);
        }
        let wipe = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "wipe" }, "walletId": wallet_id, "credential": { "kind": "unencrypted" } }),
        );
        let refused = demo.caller()(
            "remove_wallet",
            json!({ "walletId": wallet_id, "grantId": wipe["id"], "accounts": [other, unlisted.to_string()] }),
        );
        assert!(refused.is_err(), "{refused:?}");
        for scope in &scopes {
            assert!(gift_cards.bitrefill_live_guest_token(scope).is_some());
        }
    }

    #[test]
    fn forget_wallet_invalidates_cached_bitrefill_session_and_generation() {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let wallet: WalletId = wallet_id.parse().unwrap();
        let state = demo.state();

        tauri::async_runtime::block_on(async {
            let scope = (dw_engine::DashNetwork::Regtest, wallet);
            let gen0 = state.gift_cards.bitrefill_wallet_generation(&scope);
            state.gift_cards.bitrefill_keep_guest_token(
                &scope,
                Zeroizing::new("guest-token-secret".into()),
                3600,
            );
            assert!(
                state
                    .gift_cards
                    .bitrefill_live_guest_token(&scope)
                    .is_some()
            );

            state.gift_cards.forget_wallet(&scope.0, wallet).await;
            assert!(
                state
                    .gift_cards
                    .bitrefill_live_guest_token(&scope)
                    .is_none()
            );
            assert_ne!(state.gift_cards.bitrefill_wallet_generation(&scope), gen0);
        });
    }

    #[test]
    fn guest_purchase_while_signed_in_enforces_guest_token_and_orders_merge_fresh_status() {
        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let regtest_uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let regtest_uri_server = regtest_uri.clone();
        let buy_attempts = Arc::new(AtomicUsize::new(0));
        let buy_attempts_srv = Arc::clone(&buy_attempts);
        let guest_tokens_minted = Arc::new(AtomicUsize::new(0));
        let guest_tokens_minted_srv = Arc::clone(&guest_tokens_minted);
        let saw_guest_tokens = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let saw_guest_tokens_srv = Arc::clone(&saw_guest_tokens);

        let _server = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let mut content_len = 0usize;
                let mut auth_header = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        content_len = v.trim().parse().unwrap_or(0);
                    } else if let Some(v) = lower.strip_prefix("authorization:") {
                        auth_header = v.trim().to_owned();
                    }
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);
                let body_str = String::from_utf8_lossy(&body).into_owned();

                let mut w = stream;
                if path.contains("register") {
                    let payload = json!({ "client_id": "guest-cid-1" }).to_string();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                } else if path.contains("token") {
                    let guest_counter = guest_tokens_minted_srv.fetch_add(1, Ordering::SeqCst) + 1;
                    let payload = json!({
                        "access_token": format!("guest-tok-{guest_counter}"),
                        "expires_in": 3600
                    })
                    .to_string();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                } else if path.contains("/mcp") {
                    let rpc: serde_json::Value = serde_json::from_str(&body_str).unwrap_or_default();
                    let tool = rpc["params"]["name"].as_str().unwrap_or("");
                    if tool == "buy-products" {
                        saw_guest_tokens_srv.lock().unwrap().push(auth_header.clone());
                        assert!(
                            !auth_header.contains("user-secret-token"),
                            "guest checkout must never send user token: {auth_header}"
                        );
                        let attempt = buy_attempts_srv.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            let _ = write!(
                                w,
                                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            continue;
                        }
                        let args = &rpc["params"]["arguments"];
                        assert_eq!(args["email"].as_str(), Some("guest@example.com"));
                        let text = json!({
                            "invoice_id": "inv-guest-1",
                            "invoice_access_token": "guest-at-1",
                            "expiration_minutes": 15,
                            "payment_info": { "BIP21": regtest_uri_server }
                        })
                        .to_string();
                        let payload = json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": { "content": [{ "type": "text", "text": text }] }
                        })
                        .to_string();
                        let _ = write!(
                            w,
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        continue;
                    }
                    let text = match tool {
                        "get-product-details" => {
                            assert!(
                                !auth_header.contains("user-secret-token"),
                                "guest product lookup must never send user token: {auth_header}"
                            );
                            json!({
                                "id": "amazon_com-usa",
                                "name": "Amazon US",
                                "country": "US",
                                "currency": "USD",
                                "in_stock": true,
                                "payment_methods": { "address_based": ["dash"] },
                                "recipient_type": "none",
                                "packages": [{
                                    "package_value": "50",
                                    "package_currency": "USD",
                                    "payment_currency": "USD",
                                    "payment_price": "52.50"
                                }],
                                "range": { "min": 5, "max": 50, "step": 1 }
                            })
                            .to_string()
                        }
                        "get-invoice-by-id" => {
                            assert!(
                                !auth_header.contains("user-secret-token"),
                                "guest invoice lookup must never send user token: {auth_header}"
                            );
                            json!({
                                "invoice_id": "inv-guest-1",
                                "invoice_status": "unpaid",
                                "payment_info": { "BIP21": regtest_uri_server },
                                "orders": []
                            })
                            .to_string()
                        }
                        "list-invoices" => json!({
                            "invoices": [
                                {
                                    "id": "inv-guest-1",
                                    "status": "complete",
                                    "created_time": 1_735_779_845,
                                    "orders": [{ "product": { "name": "Amazon US", "currency": "USD", "value": "50" } }]
                                },
                                {
                                    "id": "inv-remote-dup",
                                    "status": "processing",
                                    "created_time": 1_735_779_844,
                                    "orders": [{ "product": { "name": "Remote Card", "currency": "USD", "value": "10" } }]
                                },
                                {
                                    "id": "inv-remote-dup",
                                    "status": "complete",
                                    "created_time": 1_735_779_844,
                                    "orders": [{ "product": { "name": "Remote Card", "currency": "USD", "value": "10" } }]
                                }
                            ]
                        })
                        .to_string(),
                        _ => "{}".to_owned(),
                    };
                    let payload = json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": { "content": [{ "type": "text", "text": text }] }
                    })
                    .to_string();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                }
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();
        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            // Sign the wallet in to Bitrefill first.
            seed_user_access(&state, &wallet_id, Some("user-secret-token")).await;
            // Over-precision range denomination "25.001" is rejected even though product has range 5..=50 step 1.
            assert!(
                bitrefill_purchase(
                    &state,
                    &wallet_id,
                    BitrefillPurchase {
                        merchant_id: "amazon_com-usa".into(),
                        merchant_name: "Amazon US".into(),
                        currency: "USD".into(),
                        package_value: "25.001".into(),
                        face_minor: 2500,
                        payment_minor: None,
                        email: Some("guest@example.com".into()),
                        guest: true,
                    },
                )
                .await
                .is_err()
            );

            let order = bitrefill_purchase(
                &state,
                &wallet_id,
                BitrefillPurchase {
                    merchant_id: "amazon_com-usa".into(),
                    merchant_name: "Amazon US".into(),
                    currency: "USD".into(),
                    package_value: "50".into(),
                    face_minor: 5000,
                    payment_minor: Some(5250),
                    email: Some("guest@example.com".into()),
                    guest: true,
                },
            )
            .await
            .unwrap();
            assert_eq!(order.id, "inv-guest-1");
            assert_eq!(order.status, BitrefillOrderStatus::Unpaid);
            // Both initial attempt and 401 retry used guest tokens, never the user token.
            assert_eq!(buy_attempts.load(Ordering::SeqCst), 2);
            assert_eq!(
                *saw_guest_tokens.lock().unwrap(),
                vec!["bearer guest-tok-1".to_owned(), "bearer guest-tok-2".to_owned()]
            );
            assert_eq!(guest_tokens_minted.load(Ordering::SeqCst), 2);
            // User session remained intact.
            assert!(matches!(
                bitrefill_account_status(&state, &wallet_id).await.unwrap(),
                BitrefillAccount::SignedIn { .. }
            ));

            // Checking order details repeatedly and opening a Pay draft for a stored guest order
            // while signed in reuses the cached guest token (no extra /token mints) and never
            // discloses the guest invoice under the user bearer.
            let details = bitrefill_order_details(&state, &wallet_id, order.id.clone())
                .await
                .unwrap();
            assert!(details.invoice_verifiable);
            let details_poll = bitrefill_order_details(&state, &wallet_id, order.id.clone())
                .await
                .unwrap();
            assert!(details_poll.invoice_verifiable);
            let _draft_id = bitrefill_draft(&state, &wallet_id, order.id.clone())
                .await
                .unwrap();
            assert_eq!(guest_tokens_minted.load(Ordering::SeqCst), 2);

            // bitrefill_orders merges fresh status from list-invoices into the existing local order
            // while preserving local metadata (merchant_id and invoice), and updates duplicate
            // remote-only invoices in memory without persisting them across sign-out.
            let orders = bitrefill_orders(&state, &wallet_id).await.unwrap();
            assert_eq!(orders.len(), 2);
            let local_order = orders.iter().find(|o| o.id == "inv-guest-1").unwrap();
            assert_eq!(local_order.status, BitrefillOrderStatus::Complete);
            assert_eq!(local_order.merchant_id, "amazon_com-usa");
            assert!(local_order.invoice.is_some());
            let remote_order = orders.iter().find(|o| o.id == "inv-remote-dup").unwrap();
            assert_eq!(remote_order.status, BitrefillOrderStatus::Complete);

            // After sign-out, remote-only duplicate is gone while the persisted local order remains.
            bitrefill_sign_out(&state, &wallet_id).await.unwrap();
            let after_signout = bitrefill_orders(&state, &wallet_id).await.unwrap();
            assert_eq!(after_signout.len(), 1);
            assert_eq!(after_signout[0].id, "inv-guest-1");
        });
    }

    #[test]
    fn guest_checkout_after_sign_out_never_reuses_pkce_client_id() {
        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let token_bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let token_bodies_srv = Arc::clone(&token_bodies);
        let registrations = Arc::new(AtomicUsize::new(0));
        let registrations_srv = Arc::clone(&registrations);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        let server = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop_srv.load(Ordering::SeqCst) {
                    break;
                }
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                let _ = reader.read_exact(&mut body);
                let body_str = String::from_utf8_lossy(&body).into_owned();

                let mut w = stream;
                if path.contains("register") {
                    let n = registrations_srv.fetch_add(1, Ordering::SeqCst) + 1;
                    let payload = json!({ "client_id": format!("guest-only-cid-{n}") }).to_string();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                } else if path.contains("token") {
                    token_bodies_srv.lock().unwrap().push(body_str);
                    let payload = json!({
                        "access_token": "guest-tok-dedicated",
                        "expires_in": 3600
                    })
                    .to_string();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                } else {
                    let payload = "{}".to_owned();
                    let _ = write!(
                        w,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                }
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();
        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            {
                let ctx = BitrefillContext::open(&state, &wallet_id).await.unwrap();
                ctx.write_auth(&StoredAuth {
                    client_id: Some("pkce-user-cid".into()),
                    guest_client_id: None,
                    redirect_uri: Some("http://127.0.0.1:42424/callback".into()),
                    refresh_token: Some(Zeroizing::new("rt-old".into())),
                    guest_email: Some("buyer@example.com".into()),
                    ..Default::default()
                })
                .await
                .unwrap();
            }

            // Sign out clears PKCE client_id, redirect_uri, and refresh_token.
            bitrefill_sign_out(&state, &wallet_id).await.unwrap();

            let ctx = BitrefillContext::open(&state, &wallet_id).await.unwrap();
            let after = ctx.read_auth().await.unwrap();
            assert!(after.client_id.is_none());
            assert!(after.redirect_uri.is_none());
            assert!(after.refresh_token.is_none());
            assert_eq!(after.guest_email.as_deref(), Some("buyer@example.com"));

            // Even if a legacy wallet retained a PKCE client_id without guest_client_id,
            // minting a guest token registers a fresh guest_client_id instead of reusing it.
            ctx.write_auth(&StoredAuth {
                client_id: Some("legacy-pkce-cid".into()),
                guest_client_id: None,
                redirect_uri: Some("http://127.0.0.1:42424/callback".into()),
                refresh_token: None,
                guest_email: None,
                ..Default::default()
            })
            .await
            .unwrap();

            let tok = ctx.live_guest_access().await.unwrap();
            assert_eq!(tok.as_str(), "guest-tok-dedicated");
            assert_eq!(registrations.load(Ordering::SeqCst), 1);
            {
                let bodies = token_bodies.lock().unwrap();
                assert_eq!(bodies.len(), 1);
                assert!(bodies[0].contains("client_id=guest-only-cid-1"), "{}", bodies[0]);
                assert!(!bodies[0].contains("legacy-pkce-cid"), "{}", bodies[0]);
                assert!(!bodies[0].contains("pkce-user-cid"), "{}", bodies[0]);
            }
            let stored = ctx.read_auth().await.unwrap();
            assert_eq!(stored.guest_client_id.as_deref(), Some("guest-only-cid-1"));
            assert_eq!(stored.client_id.as_deref(), Some("legacy-pkce-cid"));
        });
        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", port));
        server.join().unwrap();
    }

    #[test]
    fn unreadable_local_order_row_fails_closed_without_network_calls() {
        let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let http_calls = Arc::new(AtomicUsize::new(0));
        let http_calls_srv = Arc::clone(&http_calls);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        let server = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop_srv.load(Ordering::SeqCst) {
                    break;
                }
                http_calls_srv.fetch_add(1, Ordering::SeqCst);
                let mut w = stream;
                let _ = write!(
                    w,
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });

        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet_id = created["walletId"].as_str().unwrap().to_owned();
        let wallet: WalletId = wallet_id.parse().unwrap();
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        let dir_name = tauri::async_runtime::block_on(async {
            state.session_and_epoch().await.unwrap().0.network().dir_name()
        });
        ui.bitrefill_gift_cards_networks.push(dir_name);
        settings::write(&state.data_root, &ui).unwrap();
        let _ = state.gift_cards.bitrefill_test.set(Bitrefill::at(
            Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        ));

        tauri::async_runtime::block_on(async {
            // Even when signed in, a corrupted/unreadable local order row MUST fail closed
            // without sending the invoice ID under the user's bearer token.
            seed_user_access(&state, &wallet_id, Some("user-secret-token")).await;
            let (session, _) = state.session_and_epoch().await.unwrap();
            let row_key = format!(
                "{BITREFILL_ORDER}{}",
                hex::encode(bitrefill_invoice_key("inv-corrupt-1"))
            );
            session
                .write_gift_card_rows(vec![(
                    wallet,
                    row_key,
                    Some("not-valid-ciphertext".to_owned()),
                )])
                .await
                .unwrap();

            assert!(
                bitrefill_order_details(&state, &wallet_id, "inv-corrupt-1".into())
                    .await
                    .is_err()
            );
            assert!(
                bitrefill_open_claim(
                    &state,
                    &wallet_id,
                    "inv-corrupt-1".into(),
                    0,
                    "bitrefill.com".into()
                )
                .await
                .is_err()
            );
            assert_eq!(http_calls.load(Ordering::SeqCst), 0);

            // A saved account order (is_guest = false) reopened while signed out with a live
            // guest bearer MUST fail with UserOnly and send zero invoice lookups.
            {
                let ctx = BitrefillContext::open(&state, &wallet_id).await.unwrap();
                ctx.write_order(&StoredOrder {
                    view: BitrefillOrder {
                        id: "inv-acct-1".into(),
                        merchant_id: "amazon_com-usa".into(),
                        merchant_name: "Amazon US".into(),
                        currency: "USD".into(),
                        face_minor: 5000,
                        payment_minor: None,
                        status: BitrefillOrderStatus::Complete,
                        invoice: None,
                        txid: None,
                        payment_unknown: false,
                        country: None,
                        created_at: 1_735_779_845,
                        expires_at: 0,
                    },
                    access_token: Some(Zeroizing::new("acct-at-1".into())),
                    is_guest: false,
                    payment_link: None,
                    logo: None,
                })
                .await
                .unwrap();
            }
            seed_user_access(&state, &wallet_id, None).await;
            state.gift_cards.bitrefill_keep_guest_token(
                &(dw_engine::DashNetwork::Regtest, wallet),
                Zeroizing::new("guest-live-token".into()),
                3600,
            );
            assert!(
                bitrefill_order_details(&state, &wallet_id, "inv-acct-1".into())
                    .await
                    .is_err()
            );
            assert!(
                bitrefill_open_claim(
                    &state,
                    &wallet_id,
                    "inv-acct-1".into(),
                    0,
                    "bitrefill.com".into()
                )
                .await
                .is_err()
            );
            assert_eq!(http_calls.load(Ordering::SeqCst), 0);

            // Transposing a sealed order value under another order's row key MUST fail closed
            // without sending network calls or deleting the original order.
            seed_user_access(&state, &wallet_id, Some("user-secret-token")).await;
            let acct_row_key = format!(
                "{BITREFILL_ORDER}{}",
                hex::encode(bitrefill_invoice_key("inv-acct-1"))
            );
            let other_row_key = format!(
                "{BITREFILL_ORDER}{}",
                hex::encode(bitrefill_invoice_key("inv-other-1"))
            );
            let sealed_acct = session
                .gift_card_rows(wallet)
                .await
                .unwrap()
                .into_iter()
                .find(|(k, _)| k == &acct_row_key)
                .map(|(_, v)| v)
                .unwrap();
            session
                .write_gift_card_rows(vec![(wallet, other_row_key, Some(sealed_acct))])
                .await
                .unwrap();
            assert!(
                bitrefill_order_details(&state, &wallet_id, "inv-other-1".into())
                    .await
                    .is_err()
            );
            assert!(
                bitrefill_open_claim(
                    &state,
                    &wallet_id,
                    "inv-other-1".into(),
                    0,
                    "bitrefill.com".into()
                )
                .await
                .is_err()
            );
            assert!(
                bitrefill_delete_order(&state, &wallet_id, "inv-other-1".into())
                    .await
                    .is_err()
            );
            assert_eq!(http_calls.load(Ordering::SeqCst), 0);
            let remaining = session.gift_card_rows(wallet).await.unwrap();
            assert!(remaining.iter().any(|(k, _)| k == &acct_row_key));

            // And a missing local row while signed out requires a user session (UserOnly)
            // rather than making a guest lookup.
            seed_user_access(&state, &wallet_id, None).await;
            assert!(
                bitrefill_order_details(&state, &wallet_id, "inv-remote-only-1".into())
                    .await
                    .is_err()
            );
            assert!(
                bitrefill_open_claim(
                    &state,
                    &wallet_id,
                    "inv-remote-only-1".into(),
                    0,
                    "bitrefill.com".into()
                )
                .await
                .is_err()
            );
            assert_eq!(http_calls.load(Ordering::SeqCst), 0);
        });
        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", port));
        server.join().unwrap();
    }
}
