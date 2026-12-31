//! CTX gift card commands: email login, merchant browse, purchase and
//! order tracking.  Separated from the PiggyCards flow; both share the
//! `gift_cards` domain and IPC namespace.

use std::collections::HashMap;
use std::sync::Arc;

use dashcore::hashes::sha256;
use dw_engine::{DashNetwork, NetworkSession, WalletId};
use dw_vault::LockState;
use zeroize::Zeroizing;

use super::ctx::{ACCESS_REFUSED, Ctx, GiftCardResponse, TokenPair};
use super::payments::Bought;
use super::store::{AccessToken, WalletScope, WalletStore};
use super::{
    CtxAccount, CtxMerchant, CtxOrder, CtxOrderDetails, CtxOrderStatus, CtxPaymentRetry, GiftInvoice,
    GiftCardSeller,
    INVOICE_WINDOW_SECS, checked_id, fail, logo_cache_dir, now, refuse_if_paid,
};
use crate::error::AppError;
use crate::settings;
use crate::state::{AppState, parse_wallet_id};

#[path = "ctx_request.rs"]
mod request;
pub(super) use request::{check_fresh as check_request_fresh, ctx_open_request, ctx_request_broadcast};

const SESSION: &str = "giftcards.session.ctx";
const CTX_ACCOUNT: &str = "giftcards.ctx.tokens.";
const CTX_STAGING_ACCOUNT: &str = "giftcards.ctx.staging.tokens.";
const CTX_ORDER: &str = "giftcards.ctx.order.";
const CTX_ACTIVE: &str = "giftcards.ctx.active";
const CTX_STAGING_ACTIVE: &str = "giftcards.ctx.staging.active";
const CTX_ACCOUNT_PURPOSE: &str = "giftcards.ctx.tokens";
const CTX_STAGING_ACCOUNT_PURPOSE: &str = "giftcards.ctx.staging.tokens";
const CTX_ORDER_PURPOSE: &str = "giftcards.ctx.order";

fn ctx_account_prefix(staging: bool) -> &'static str {
    if staging {
        CTX_STAGING_ACCOUNT
    } else {
        CTX_ACCOUNT
    }
}

fn ctx_active_key(staging: bool) -> &'static str {
    if staging {
        CTX_STAGING_ACTIVE
    } else {
        CTX_ACTIVE
    }
}

fn ctx_account_purpose(staging: bool) -> &'static str {
    if staging {
        CTX_STAGING_ACCOUNT_PURPOSE
    } else {
        CTX_ACCOUNT_PURPOSE
    }
}

pub(super) fn check_ctx_enabled(
    state: &AppState,
    session: &Arc<NetworkSession>,
) -> Result<(), AppError> {
    super::check_session(state, session)?;
    let dir_name = session.network().dir_name();
    if !settings::read(&state.data_root)
        .ctx_gift_cards_networks
        .contains(&dir_name)
    {
        return Err(fail(
            "Enable experimental CTX gift cards in Settings first.",
        ));
    }
    if !matches!(
        session.vault().status().state,
        LockState::Unlocked | LockState::Unencrypted
    ) {
        return Err(fail("Unlock the wallet to use CTX gift cards."));
    }
    Ok(())
}

async fn ctx_session(
    state: &AppState,
) -> Result<(Arc<NetworkSession>, u64), AppError> {
    let (session, epoch) = state.session_and_epoch().await?;
    check_ctx_enabled(state, &session)?;
    Ok((session, epoch))
}

fn is_staging(session: &NetworkSession) -> bool {
    !matches!(session.network(), DashNetwork::Mainnet)
}

pub(super) fn ctx_logos<'a>(state: &'a AppState, session: &NetworkSession) -> &'a super::logo::Logos {
    if is_staging(session) {
        &state.gift_cards.ctx_staging_logos
    } else {
        &state.gift_cards.ctx_logos
    }
}

fn ctx_client<'a>(state: &'a AppState, session: &NetworkSession) -> Result<&'a Ctx, AppError> {
    #[cfg(test)]
    if let Some(injected) = state.gift_cards.ctx_test.get() {
        return injected.as_ref().map_err(Clone::clone);
    }
    if !is_staging(session) {
        state
            .gift_cards
            .ctx
            .get_or_init(|| Ctx::new(false))
            .as_ref()
            .map_err(Clone::clone)
    } else {
        state
            .gift_cards
            .ctx_staging
            .get_or_init(|| Ctx::new(true))
            .as_ref()
            .map_err(Clone::clone)
    }
}

pub(super) fn ctx_invoice_key(order_id: &str) -> [u8; 32] {
    sha256::Hash::hash(format!("ctx.v1:{order_id}").as_bytes()).to_byte_array()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSession {
    email: String,
    refresh: Zeroizing<String>,
    access: Option<AccessToken>,
}

pub(super) struct CtxContext<'a> {
    pub session: Arc<NetworkSession>,
    pub epoch: u64,
    pub store: WalletStore,
    pub state: &'a AppState,
    _guard: tokio::sync::MutexGuard<'a, ()>,
}

impl<'a> CtxContext<'a> {
    pub async fn open(state: &'a AppState, wallet_id: &str) -> Result<Self, AppError> {
        Self::open_wallet(state, parse_wallet_id(wallet_id)?).await
    }

    pub async fn open_wallet(state: &'a AppState, wallet: WalletId) -> Result<Self, AppError> {
        let cards = &state.gift_cards;
        let guard = cards.ctx_serial.lock().await;
        let (session, epoch) = ctx_session(state).await?;
        if session.wallet_info(&wallet).is_err()
            || !session.vault().has_wallet_secret(&wallet.0)
        {
            return Err(fail(
                "Choose a wallet that can send DASH to buy a gift card.",
            ));
        }
        Ok(Self {
            store: WalletStore::new(Arc::clone(&session), wallet),
            session,
            epoch,
            state,
            _guard: guard,
        })
    }

    async fn signed_in_session(&self) -> Result<StoredSession, AppError> {
        self.read_session()
            .await?
            .ok_or_else(|| fail("Sign in to CTX first."))
    }

    async fn resume(&self, saved: &StoredSession) -> Result<Zeroizing<String>, AppError> {
        if let Some(access) = saved.access.as_ref().and_then(AccessToken::live) {
            return Ok(access);
        }
        let ctx = ctx_client(self.state, &self.session)?;
        let pair = ctx.refresh_token(&saved.refresh).await?;
        self.save_tokens(&saved.email, &pair).await?;
        Ok(pair.access_token)
    }

    async fn with_access<T, F, Fut>(&self, mut request: F) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, AppError>>,
    {
        let saved = self.signed_in_session().await?;
        let access = self.resume(&saved).await?;
        let result = request(access.clone()).await;
        if result.as_ref().is_err_and(|error| error.message == ACCESS_REFUSED) {
            return self.retry_rejected(&saved.email, &access, request).await;
        }
        result
    }

    async fn retry_rejected<T, F, Fut>(
        &self,
        email: &str,
        rejected: &str,
        mut request: F,
    ) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, AppError>>,
    {
        let saved = self.invalidate_access(email, rejected).await?;
        let access = self.resume(&saved).await.map_err(|_| fail(ACCESS_REFUSED))?;
        let result = request(access.clone()).await;
        if result.as_ref().is_err_and(|error| error.message == ACCESS_REFUSED) {
            self.invalidate_access(email, &access).await?;
        }
        result
    }

    async fn invalidate_access(&self, email: &str, rejected: &str) -> Result<StoredSession, AppError> {
        let mut saved = self.read_session().await?
            .filter(|saved| saved.email == email)
            .ok_or_else(|| fail(ACCESS_REFUSED))?;
        if saved.access.as_ref().is_some_and(|access| access.value.as_str() == rejected) {
            saved.access = None;
            self.write_session(Some(&saved)).await?;
        }
        Ok(saved)
    }

    async fn order_status(&self, order_id: &str) -> Result<GiftCardResponse, AppError> {
        let ctx = ctx_client(self.state, &self.session)?;
        self.with_access(|access| async move { ctx.order_status(order_id, &access).await })
            .await
    }

    async fn active_email(&self) -> Result<String, AppError> {
        self.read_session()
            .await?
            .map(|saved| saved.email)
            .ok_or_else(|| fail("Sign in to CTX first."))
    }

    async fn read_session(&self) -> Result<Option<StoredSession>, AppError> {
        let rows = self
            .session
            .gift_card_rows(self.store.wallet())
            .await
            .map_err(|_| super::store::storage_error())?;
        if let Some((_, sealed)) = rows.iter().find(|(key, _)| key == SESSION) {
            let saved = self.store.open_session(SESSION, sealed)?;
            if saved.is_none() {
                self.write_session(None).await?;
            }
            return Ok(saved);
        }

        let staging = is_staging(&self.session);
        let Some((_, email)) = rows.iter().find(|(key, _)| key == ctx_active_key(staging)) else {
            return Ok(None);
        };
        let key = format!("{}{}", ctx_account_prefix(staging), email_key(email));
        let Some((_, sealed)) = rows.iter().find(|(k, _)| *k == key) else {
            self.write_session(None).await?;
            return Ok(None);
        };
        let Some(pair): Option<TokenPair> = self
            .store
            .open_legacy_session(ctx_account_purpose(staging), sealed)?
        else {
            self.write_session(None).await?;
            return Ok(None);
        };
        let saved = StoredSession {
            email: email.clone(),
            refresh: pair.refresh_token,
            access: None,
        };
        self.write_session(Some(&saved)).await?;
        Ok(Some(saved))
    }

    async fn write_session(&self, saved: Option<&StoredSession>) -> Result<(), AppError> {
        let wallet = self.store.wallet();
        let rows = self
            .session
            .gift_card_rows(wallet)
            .await
            .map_err(|_| super::store::storage_error())?;
        let staging = is_staging(&self.session);
        let mut writes: Vec<_> = rows
            .into_iter()
            .filter(|(key, _)| {
                key == ctx_active_key(staging) || key.starts_with(ctx_account_prefix(staging))
            })
            .map(|(key, _)| (wallet, key, None))
            .collect();
        let sealed = saved
            .map(|saved| self.store.seal_session(SESSION, saved))
            .transpose()?;
        writes.push((wallet, SESSION.to_owned(), sealed));
        self.session
            .write_gift_card_rows(writes)
            .await
            .map_err(|_| super::store::storage_error())
    }

    pub async fn save_tokens(&self, email: &str, pair: &TokenPair) -> Result<(), AppError> {
        self.write_session(Some(&StoredSession {
            email: email.to_owned(),
            refresh: pair.refresh_token.clone(),
            access: Some(AccessToken::new(pair.access_token.clone(), 3600, 30)),
        }))
        .await
    }

    pub async fn read_ctx_orders(&self) -> Result<Vec<CtxStoredOrder>, AppError> {
        let rows = self
            .session
            .gift_card_rows(self.store.wallet())
            .await
            .map_err(|_| fail("Could not read CTX orders."))?;
        let mut orders = Vec::new();
        for (key, value) in &rows {
            if key.starts_with(CTX_ORDER)
                && let Ok(order) = self.store.open_ctx::<CtxStoredOrder>(CTX_ORDER_PURPOSE, value)
            {
                orders.push(order);
            }
        }
        orders.sort_by_key(|o| std::cmp::Reverse(o.created_at));
        Ok(orders)
    }

    pub async fn save_ctx_order(&self, order: &CtxStoredOrder) -> Result<(), AppError> {
        #[cfg(test)]
        if self.state.gift_cards.ctx_saves_fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(fail("Could not save the CTX order."));
        }
        #[cfg(test)]
        {
            let waits = self.state.gift_cards.ctx_save_waits.lock().unwrap().take();
            if let Some(waits) = waits {
                waits.wait().await;
                waits.wait().await;
            }
        }
        let key = format!("{CTX_ORDER}{}", order.view.id);
        let sealed = self.store.seal_ctx(CTX_ORDER_PURPOSE, order)?;
        let writes = vec![(self.store.wallet(), key, Some(sealed))];
        self.session
            .write_gift_card_rows(writes)
            .await
            .map_err(|_| fail("Could not save the CTX order."))
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct CtxStoredOrder {
    pub view: CtxOrder,
    pub email: String,
    pub created_at: u64,
    /// A request payment's `Payment` CTX has not acknowledged yet.
    #[serde(default)]
    pub pending_payment: Option<request::PendingPayment>,
    /// Where the seller serves the merchant's logo; `None` for an order an
    /// earlier version kept.
    #[serde(default)]
    pub logo: Option<String>,
}

/// The order in the row `key`, when it is one of CTX's.
pub(super) fn bought(store: &WalletStore, key: &str, value: &str) -> Option<Bought> {
    let order: CtxStoredOrder = key.starts_with(CTX_ORDER).then(|| store.open_ctx(CTX_ORDER_PURPOSE, value).ok()).flatten()?;
    Some(Bought {
        seller: GiftCardSeller::Ctx,
        key: order.invoice_key(),
        order_id: order.view.id,
        merchant_name: order.view.merchant_name,
        merchant_id: None,
        logo: order.logo,
        minor: order.view.cents,
        currency: "USD".to_owned(),
        cards: 1,
        txid: order.view.txid,
    })
}

impl CtxStoredOrder {
    pub fn invoice_key(&self) -> [u8; 32] {
        ctx_invoice_key(&self.view.id)
    }
}

impl GiftCardResponse {
    fn verify_ctx_quote(
        &self,
        invoice: &GiftInvoice,
        cents: Option<u32>,
        network: dashcore::Network,
    ) -> Result<(), AppError> {
        if !matches!(ctx_order_status(&self.status), CtxOrderStatus::Unpaid) {
            return Err(fail(
                "This CTX order is no longer awaiting payment. Refresh its status.",
            ));
        }
        self.still_for(cents)?;
        let uri = self.dash_payment_uri().ok_or_else(|| {
            fail("CTX has not returned a payable invoice. Refresh the order before paying.")
        })?;
        let current = GiftInvoice::parse(uri, network)?;
        if current.address() != invoice.address() || current.duffs() != invoice.duffs() {
            return Err(fail(
                "The CTX invoice changed. Get a new quote before paying.",
            ));
        }
        Ok(())
    }
}

pub(super) async fn ctx_check_before_prepare(
    state: &AppState,
    key: [u8; 32],
    wallet: WalletId,
) -> Result<(String, u64, tokio::time::Instant), AppError> {
    let context = CtxContext::open_wallet(state, wallet).await?;
    let orders = context.read_ctx_orders().await?;
    let stored = orders
        .iter()
        .find(|o| o.invoice_key() == key)
        .ok_or_else(|| fail("Refresh the CTX order before paying."))?;
    let invoice = stored
        .view
        .invoice
        .as_ref()
        .ok_or_else(|| fail("The CTX invoice is unavailable."))?;
    if context.session.invoice_payment(key).await?.is_some() {
        return Err(fail(
            "A payment was already started for this CTX order.",
        ));
    }
    let data = context.order_status(&stored.view.id).await?;
    data.verify_ctx_quote(invoice, stored.view.cents, context.session.network().core_network())?;
    super::check_worth(state, "CTX", invoice.duffs(), stored.view.cents.unwrap_or(0), "USD").await?;
    let deadline = state.gift_cards.open_quote(&key)?;
    check_ctx_enabled(state, &context.session)?;
    Ok((invoice.address().to_owned(), invoice.duffs(), deadline))
}

fn email_key(email: &str) -> String {
    sha256::Hash::hash(email.as_bytes()).to_string()
}

fn ctx_order_status(s: &str) -> CtxOrderStatus {
    match s.trim().to_ascii_lowercase().as_str() {
        "unpaid" => CtxOrderStatus::Unpaid,
        "paid" => CtxOrderStatus::Paid,
        "fulfilled" => CtxOrderStatus::Fulfilled,
        "rejected" | "expired" => CtxOrderStatus::Rejected,
        _ => CtxOrderStatus::Unknown,
    }
}

/// Whether CTX settled a paid order: fulfilled, or refunded. A rejected or
/// expired order this wallet paid keeps its order (and its support line).
fn ctx_settled(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "fulfilled" | "refunded")
}

/// Whether CTX has finished with an order: fulfilled, refunded or
/// rejected. An expired order may still receive a late payment that needs a
/// refund.
fn ctx_finished(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "fulfilled" | "refunded" | "rejected")
}

pub(super) async fn ctx_login(state: &AppState, email: String) -> Result<(), AppError> {
    let (session, _) = ctx_session(state).await?;
    let ctx = ctx_client(state, &session)?;
    ctx.login(&email).await
}

pub(super) async fn ctx_verify(
    state: &AppState,
    wallet_id: &str,
    email: String,
    code: String,
) -> Result<CtxAccount, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    let ctx = ctx_client(state, &context.session)?;
    let pair = ctx.verify_email(&email, &code).await?;
    context.save_tokens(&email, &pair).await?;
    Ok(CtxAccount::SignedIn {
        email,
    })
}

pub(super) async fn ctx_account_status(
    state: &AppState,
    wallet_id: &str,
) -> Result<CtxAccount, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    let Some(saved) = context.read_session().await? else {
        return Ok(CtxAccount::SignedOut);
    };
    if context.resume(&saved).await.is_ok() {
        Ok(CtxAccount::SignedIn { email: saved.email })
    } else {
        Ok(CtxAccount::CanSignIn { email: saved.email })
    }
}

pub(super) async fn ctx_sign_out(
    state: &AppState,
    wallet_id: &str,
) -> Result<CtxAccount, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    context.write_session(None).await?;
    Ok(CtxAccount::SignedOut)
}

pub(super) async fn ctx_sign_in(
    state: &AppState,
    wallet_id: &str,
) -> Result<CtxAccount, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    let saved = context
        .read_session()
        .await?
        .ok_or_else(|| fail("Sign in to CTX first."))?;
    context.resume(&saved).await?;
    Ok(CtxAccount::SignedIn { email: saved.email })
}

pub(super) async fn ctx_merchants(state: &AppState) -> Result<Vec<CtxMerchant>, AppError> {
    let (session, _) = ctx_session(state).await?;
    let ctx = ctx_client(state, &session)?;
    let raw = ctx.merchants().await?;
    let mut merchants = Vec::with_capacity(raw.len());
    let mut logo_sources = HashMap::new();
    let mut logo_names = Vec::new();
    for details in raw {
        let (merchant, logo_url) = details.to_ctx_merchant();
        if let Some(url) = logo_url {
            logo_names.push((merchant.name.clone(), url.clone()));
            logo_sources.insert(merchant.id.clone(), url);
        }
        merchants.push(merchant);
    }
    check_ctx_enabled(state, &session)?;
    let logos = ctx_logos(state, &session);
    logos.set_sources(logo_sources).await;
    logos.remember_names(logo_names, &logo_cache_dir(&state.data_root)).await;
    Ok(merchants)
}

pub(super) async fn ctx_logo(
    state: &AppState,
    merchant_id: String,
) -> Result<Option<String>, AppError> {
    checked_id(&merchant_id)?;
    let (session, _) = ctx_session(state).await?;
    let ctx = ctx_client(state, &session)?;
    let cache_dir = logo_cache_dir(&state.data_root);
    let still_allowed = || check_ctx_enabled(state, &session).is_ok();
    Ok(ctx_logos(state, &session)
        .logo_cached(ctx.client(), &merchant_id, Some(&cache_dir), still_allowed)
        .await)
}

pub(super) async fn ctx_merchant_details(
    state: &AppState,
    wallet_id: &str,
    merchant_id: String,
) -> Result<CtxMerchant, AppError> {
    checked_id(&merchant_id)?;
    let (session, email, access, ctx) = {
        let context = CtxContext::open(state, wallet_id).await?;
        let saved = context.signed_in_session().await?;
        let access = context.resume(&saved).await?;
        let ctx = ctx_client(state, &context.session)?;
        (Arc::clone(&context.session), saved.email, access, ctx)
    };
    let _permit = state
        .gift_cards
        .ctx_detail_slots
        .acquire()
        .await
        .map_err(|_| fail("CTX merchant details are unavailable."))?;
    check_ctx_enabled(state, &session)?;
    let merchant_id = merchant_id.as_str();
    let details = match ctx.merchant(merchant_id, &access).await {
        Err(error) if error.message == ACCESS_REFUSED => {
            let context = CtxContext::open(state, wallet_id).await?;
            check_ctx_enabled(state, &session)?;
            context.retry_rejected(&email, &access, |access| async move {
                ctx.merchant(merchant_id, &access).await
            }).await?
        }
        result => result?,
    };
    check_ctx_enabled(state, &session)?;
    if !details.enabled {
        return Err(fail("This CTX merchant is currently unavailable."));
    }
    let (merchant, _) = details.to_ctx_merchant();
    Ok(merchant)
}

pub(super) async fn ctx_purchase(
    state: &AppState,
    wallet_id: &str,
    merchant_id: String,
    cents: u32,
) -> Result<CtxOrder, AppError> {
    checked_id(&merchant_id)?;
    if cents == 0 || cents > 250_000 {
        return Err(fail("Choose a valid gift card amount."));
    }
    let context = CtxContext::open(state, wallet_id).await?;
    let email = context.active_email().await?;
    let ctx = ctx_client(state, &context.session)?;
    let fiat_amount = f64::from(cents) / 100.0;
    let merchant_id = merchant_id.as_str();
    let created = context
        .with_access(|access| async move { ctx.purchase(&access, merchant_id, fiat_amount, super::ctx::CARD_CURRENCY).await })
        .await?;
    checked_id(&created.id)?;
    if !created.is_for(cents) {
        return Err(fail("CTX returned an order that differs from the one asked for."));
    }
    let network = context.session.network().core_network();
    let payment_request = request::request_quote(&created, &request::requests(state, context.session.network()))
        .ok()
        .flatten()
        .map(|(quoted, _)| quoted);
    let invoice = created
        .dash_payment_uri()
        .filter(|_| payment_request.is_none())
        .and_then(|uri| GiftInvoice::parse(uri, network).ok());
    let asked = (payment_request.as_ref().map(|r| r.duffs)).or(invoice.as_ref().map(GiftInvoice::duffs));
    if let Some(duffs) = asked
        && super::costs_far_over(state, duffs, cents, "USD").await
    {
        return Err(fail("CTX returned an order that differs from the one asked for."));
    }
    let merchant_name = created.merchant_name.clone().unwrap_or_default();
    let created_at = now();
    let view = CtxOrder {
        id: created.id.clone(),
        merchant_name,
        cents: Some(cents),
        status: ctx_order_status(&created.status),
        invoice: invoice.clone(),
        request: payment_request,
        txid: None,
        payment_unknown: false,
        created_at,
        expires_at: created_at + INVOICE_WINDOW_SECS,
    };
    let stored = CtxStoredOrder {
        view: view.clone(),
        email,
        created_at,
        pending_payment: None,
        logo: ctx_logos(state, &context.session).address(merchant_id),
    };
    context.save_ctx_order(&stored).await?;
    let key = stored.invoice_key();
    state.gift_cards.start_quote(key);
    Ok(view)
}

pub(super) async fn ctx_delete_order(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<(), AppError> {
    checked_id(&order_id)?;
    let context = CtxContext::open(state, wallet_id).await?;
    let orders = context.read_ctx_orders().await?;
    let stored = orders
        .iter()
        .find(|o| o.view.id == order_id)
        .ok_or_else(|| fail("This CTX order is unavailable."))?;
    let key = stored.invoice_key();
    let Some(deletion) = state.sends.reserve_invoice_deletion(key) else {
        return Err(fail(
            "Finish or cancel the active payment before deleting this order.",
        ));
    };
    refuse_if_paid(&context.session, key, || async {
        context.order_status(&order_id)
            .await.is_ok_and(|data| ctx_settled(&data.status))
    })
    .await?;
    check_ctx_enabled(state, &context.session)?;
    let writes = vec![(context.store.wallet(), format!("{CTX_ORDER}{order_id}"), None)];
    context
        .session
        .write_gift_card_rows(writes)
        .await
        .map_err(|_| fail("Could not delete the CTX order."))?;
    deletion.commit();
    state.gift_cards.forget_quote(&key);
    state.gift_cards.forget_ctx_key(&key);
    Ok(())
}

pub(super) async fn ctx_order_details(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<CtxOrderDetails, AppError> {
    checked_id(&order_id)?;
    let context = CtxContext::open(state, wallet_id).await?;
    let data = context.order_status(&order_id).await?;
    let status = ctx_order_status(&data.status);
    let orders = context.read_ctx_orders().await?;
    let stored = orders.iter().find(|o| o.view.id == order_id);
    let key = ctx_invoice_key(&order_id);
    let payment = context.session.invoice_payment(key).await?;
    let mut view = stored
        .map(|s| s.view.clone())
        .unwrap_or_else(|| CtxOrder {
            id: order_id.clone(),
            merchant_name: data.merchant_name.clone().unwrap_or_default(),
            cents: data
                .card_fiat_amount
                .or(data.payment_fiat_amount)
                .and_then(super::ctx::f64_to_exact_cents),
            status: status.clone(),
            invoice: None,
            request: None,
            txid: None,
            payment_unknown: false,
            created_at: 0,
            expires_at: 0,
        });
    view.status = status.clone();
    view.txid = payment;
    view.payment_unknown = false;
    if let Some(stored) = stored
        && matches!(status, CtxOrderStatus::Unpaid)
        && view.txid.is_none()
        && stored.view.created_at > 0
    {
        state.gift_cards.resume_quote(key, stored.view.expires_at);
    }
    if state.gift_cards.quote_deadline(&key).is_none() {
        view.expires_at = 0;
    }
    let network = context.session.network().core_network();
    let requests = request::requests(state, context.session.network());
    let derived_invoice = view.invoice.is_none()
        && view.request.is_none()
        && matches!(status, CtxOrderStatus::Unpaid)
        && view.expires_at > 0
        && data.still_for(view.cents).is_ok();
    if derived_invoice {
        view.request = request::request_quote(&data, &requests)
            .ok()
            .flatten()
            .map(|(quoted, _)| quoted);
        if view.request.is_none() {
            view.invoice = data
                .dash_payment_uri()
                .and_then(|uri| GiftInvoice::parse(uri, network).ok());
        }
    }
    let asked = (view.request.as_ref().map(|r| r.duffs)).or(view.invoice.as_ref().map(GiftInvoice::duffs));
    let far_over = matches!(status, CtxOrderStatus::Unpaid)
        && view.txid.is_none()
        && view.expires_at > 0
        && match asked.zip(view.cents) {
            Some((duffs, cents)) => super::costs_far_over(state, duffs, cents, "USD").await,
            None => false,
        };
    if far_over && derived_invoice {
        view.request = None;
        view.invoice = None;
    }
    let invoice_verifiable = matches!(status, CtxOrderStatus::Unpaid)
        && !far_over
        && match (&view.request, &view.invoice) {
            (Some(quoted), _) => request::current_link(&data, &requests, quoted, view.cents).is_ok(),
            (None, Some(inv)) => data.verify_ctx_quote(inv, view.cents, network).is_ok(),
            (None, None) => false,
        };
    let invoice_problem = (matches!(status, CtxOrderStatus::Unpaid)
        && !invoice_verifiable
        && view.txid.is_none()
        && view.expires_at > 0)
        .then(|| if far_over { Some(super::CtxInvoiceProblem::Changed) } else { ctx_invoice_problem(&data, &view, &requests) })
        .flatten();
    let mut pending = stored.and_then(|s| s.pending_payment.clone());
    if let Some(stored) = stored {
        let mut updated = stored.clone();
        let mut invoice_changed = false;
        if !matches!(status, CtxOrderStatus::Unknown) {
            updated.view.status = status.clone();
        }
        if view.txid.is_none() || ctx_settled(&data.status) || matches!(status, CtxOrderStatus::Paid | CtxOrderStatus::Fulfilled) {
            updated.pending_payment = None;
            pending = None;
        }
        if updated.view.invoice.is_none() && view.invoice.is_some() {
            updated.view.invoice = view.invoice.clone();
            invoice_changed = true;
        }
        if updated.view.request.is_none() && view.request.is_some() {
            updated.view.request = view.request.clone();
            invoice_changed = true;
        }
        if updated.view != stored.view || updated.pending_payment != stored.pending_payment {
            if invoice_changed {
                context.save_ctx_order(&updated).await?;
            } else {
                let _ = context.save_ctx_order(&updated).await;
            }
        }
    }
    check_ctx_enabled(state, &context.session)?;
    drop(context);
    if matches!(status, CtxOrderStatus::Unpaid)
        && view.txid.is_some()
        && let Some(p) = pending.as_mut()
        && let Some((ack, posts)) = request::post_pending(state, wallet_id, &order_id).await
    {
        match ack {
            crate::api::bip70::Bip70Ack::Acknowledged { .. } => pending = None,
            _ => p.posts = posts,
        }
    }
    let payment_unacknowledged = request::untold(pending.as_ref(), &status, view.txid.as_deref());
    let card_number = if matches!(status, CtxOrderStatus::Fulfilled) {
        data.card_number.clone()
    } else {
        None
    };
    let card_pin = if matches!(status, CtxOrderStatus::Fulfilled) {
        data.card_pin.clone()
    } else {
        None
    };
    let redeem_url = if matches!(status, CtxOrderStatus::Fulfilled) {
        super::redeem_page(data.redeem_url.as_deref(), data.card_number.as_deref())
            .and_then(|u| u.domain().map(str::to_owned))
    } else {
        None
    };
    let fulfilled = matches!(status, CtxOrderStatus::Fulfilled);
    let barcode = match (fulfilled, data.barcode_type.as_deref(), data.barcode_content.as_deref()) {
        (true, kind, Some(content)) => super::GiftBarcode::new(kind.unwrap_or(""), content),
        _ => None,
    };
    let extras = (data.redeem_url_challenge.filter(|_| fulfilled))
        .map(|value| super::GiftCardField { label: "Redeem page challenge".to_owned(), value: value.trim().to_owned() })
        .filter(|f| !f.value.is_empty())
        .into_iter()
        .collect();
    Ok(CtxOrderDetails {
        order: view,
        invoice_verifiable,
        finished: ctx_finished(&data.status),
        card_number,
        card_pin,
        redeem_url,
        barcode,
        extras,
        invoice_problem,
        payment_unacknowledged,
    })
}

/// Why CTX's answer gives no payable invoice matching the one shown.
fn ctx_invoice_problem(
    data: &GiftCardResponse,
    shown: &CtxOrder,
    requests: &request::Requests,
) -> Option<super::CtxInvoiceProblem> {
    use super::CtxInvoiceProblem as Problem;
    let Some(uri) = data.dash_payment_uri() else {
        return Some(Problem::NoInvoice);
    };
    if data.still_for(shown.cents).is_err() {
        return Some(Problem::Changed);
    }
    match request::request_quote(data, requests) {
        Err(problem) => return Some(problem),
        Ok(Some((now, _))) => {
            return match &shown.request {
                Some(quoted) if quoted.duffs == now.duffs => None,
                Some(_) => Some(Problem::Changed),
                None if shown.invoice.is_some() => Some(Problem::Changed),
                None => None,
            };
        }
        Ok(None) => {}
    }
    let Ok(current) = GiftInvoice::parse(uri, requests.network) else {
        return Some(Problem::Unreadable);
    };
    shown
        .invoice
        .as_ref()
        .filter(|inv| inv.address() != current.address() || inv.duffs() != current.duffs())
        .map(|_| Problem::Changed)
        .or_else(|| shown.request.as_ref().map(|_| Problem::Changed))
}

pub(super) async fn ctx_open_claim(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
    host: String,
) -> Result<(), AppError> {
    checked_id(&order_id)?;
    let context = CtxContext::open(state, wallet_id).await?;
    let data = context.order_status(&order_id).await?;
    if !matches!(ctx_order_status(&data.status), CtxOrderStatus::Fulfilled) {
        return Err(fail("CTX has not completed this gift card."));
    }
    let url = super::redeem_page(data.redeem_url.as_deref(), data.card_number.as_deref())
        .filter(|url| url.domain() == Some(host.as_str()))
        .ok_or_else(|| {
            fail("The redemption link changed or is unavailable. Refresh the order.")
        })?;
    check_ctx_enabled(state, &context.session)?;
    let open_failed = || fail("Could not open the gift card redemption link.");
    tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url.as_str()))
        .await
        .map_err(|_| open_failed())?
        .map_err(|_| open_failed())
}

pub(super) async fn ctx_orders(
    state: &AppState,
    wallet_id: &str,
) -> Result<Vec<CtxOrder>, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    context.resume(&context.signed_in_session().await?).await?;
    let orders = context.read_ctx_orders().await?;
    let keys: Vec<[u8; 32]> = orders
        .iter()
        .filter(|o| o.view.txid.is_none())
        .map(CtxStoredOrder::invoice_key)
        .collect();
    let payments = context.session.invoice_payments(&keys).await;
    let mut views = Vec::with_capacity(orders.len());
    let mut unsent = Vec::new();
    for o in &orders {
        let mut view = o.view.clone();
        let key = o.invoice_key();
        if view.txid.is_none() {
            match &payments {
                Ok(map) => {
                    if let Some(txid) = map.get(&key) {
                        view.txid = Some(txid.clone());
                    }
                    view.payment_unknown = false;
                    if view.txid.is_none() && o.pending_payment.is_some() {
                        unsent.push(o.clone());
                    }
                }
                Err(_) => {
                    view.payment_unknown = true;
                }
            }
        }
        if view.txid.is_none()
            && !view.payment_unknown
            && matches!(view.status, CtxOrderStatus::Unpaid)
            && view.created_at > 0
        {
            state.gift_cards.resume_quote(key, view.expires_at);
        }
        if state.gift_cards.quote_deadline(&key).is_none() {
            view.invoice = None;
            view.expires_at = 0;
        }
        views.push(view);
    }
    for mut stored in unsent {
        if let Err(e) = request::drop_unsent(&context, &mut stored).await {
            tracing::warn!(code = e.code_str(), "a CTX Payment that never left could not be dropped");
        }
    }
    Ok(views)
}

/// Posts the wallet's CTX `Payment`s that are due, then says when the next
/// kept one is. Nothing is contacted unless one is due: the kept orders and
/// the sign-in are read from the wallet only. CTX off for this network (the
/// provider, in Settings) posts nothing. One run per wallet at a time,
/// claimed before anything waits on the CTX lock: a call meanwhile returns
/// at once, and a `Payment` claimed by a running post is not due
/// (`request::post_pending`). A due one counts as handled only when the run
/// changed what the order keeps (its `Payment` claimed, answered or
/// forgotten, or its status); one left as it was (its claim not kept, a
/// status CTX gave that the wallet does not read, a read that failed) is not
/// handled, stays due, and the run reports a failure, so the caller backs off.
/// Only the orders of the CTX account signed in now are posted for: another
/// account's wait until it signs in again. An order whose payment is abandoned
/// is looked at again now and then ([`request::LOOK_AGAIN`]), here only.
pub(super) async fn ctx_post_due(state: &AppState, wallet_id: &str) -> Result<CtxPaymentRetry, AppError> {
    let wallet = parse_wallet_id(wallet_id)?;
    let (session, _) = state.session_and_epoch().await?;
    let Some(_run) = PostingRun::claim(state, (session.network().clone(), wallet)) else {
        return Ok(CtxPaymentRetry::new(0, None, true));
    };
    drop(session);
    let (email, due) = {
        let context = CtxContext::open_wallet(state, wallet).await?;
        if check_ctx_enabled(state, &context.session).is_err() {
            return Ok(CtxPaymentRetry::default());
        }
        let Some(signed_in) = context.read_session().await? else {
            return Ok(CtxPaymentRetry::default());
        };
        let orders = context.read_ctx_orders().await?;
        let abandoned = context.session.abandoned_payments(wallet).await?;
        let due: Vec<(String, Option<request::PendingPayment>, CtxOrderStatus)> = (orders.iter())
            .filter(|o| o.email == signed_in.email && retried(o, &abandoned) && o.pending_payment.as_ref().is_some_and(request::due))
            .map(|o| (o.view.id.clone(), o.pending_payment.clone(), o.view.status.clone()))
            .collect();
        (signed_in.email, due)
    };
    let mut failed = false;
    for (order_id, _, _) in &due {
        failed |= ctx_order_details(state, wallet_id, order_id.clone()).await.is_err();
    }
    let context = CtxContext::open_wallet(state, wallet).await?;
    let orders = context.read_ctx_orders().await?;
    let changed = |(id, pending, status): &(String, Option<request::PendingPayment>, CtxOrderStatus)| {
        (orders.iter())
            .find(|o| &o.view.id == id)
            .is_none_or(|o| &o.pending_payment != pending || &o.view.status != status)
    };
    let handled = due.iter().filter(|d| changed(d)).count() as u32;
    let abandoned = context.session.abandoned_payments(wallet).await?;
    let next_at = (orders.iter())
        .filter(|o| o.email == email && matches!(o.view.status, CtxOrderStatus::Unpaid))
        .filter_map(|o| o.pending_payment.as_ref().map(|p| (o.created_at, p)))
        .filter_map(|(created_at, p)| match abandoned.get(&p.txid) {
            Some(false) => (now() < created_at + request::LOOK_FOR).then(|| now() + request::LOOK_AGAIN),
            _ => request::left(p, &abandoned).then_some(p.next_at),
        })
        .min();
    let failed = failed || next_at.is_some_and(|at| at <= now());
    Ok(CtxPaymentRetry::new(handled, next_at, failed))
}

/// A kept `Payment` that is posted again: posts left ([`request::left`]), on an order CTX last
/// showed unpaid.
fn retried(order: &CtxStoredOrder, abandoned: &HashMap<String, bool>) -> bool {
    matches!(order.view.status, CtxOrderStatus::Unpaid)
        && (order.pending_payment.as_ref()).is_some_and(|p| request::left(p, abandoned))
}

/// The claim of one wallet's posting run, given up when dropped.
struct PostingRun<'a> {
    state: &'a AppState,
    scope: WalletScope,
}

impl<'a> PostingRun<'a> {
    fn claim(state: &'a AppState, scope: WalletScope) -> Option<Self> {
        let claimed = (state.gift_cards.ctx_posting.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(scope.clone());
        claimed.then(|| Self { state, scope })
    }
}

impl Drop for PostingRun<'_> {
    fn drop(&mut self) {
        let mut running = self.state.gift_cards.ctx_posting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        running.remove(&self.scope);
    }
}

pub(super) async fn ctx_draft(
    state: &AppState,
    wallet_id: &str,
    order_id: String,
) -> Result<u64, AppError> {
    let context = CtxContext::open(state, wallet_id).await?;
    let orders = context.read_ctx_orders().await?;
    let stored = orders
        .iter()
        .find(|o| o.view.id == order_id)
        .ok_or_else(|| fail("This CTX order is unavailable."))?;
    let key = stored.invoice_key();
    if state.gift_cards.quote_deadline(&key).is_none() || stored.view.invoice.is_none() {
        return Err(fail("The CTX invoice is unavailable or has expired."));
    }
    if context.session.invoice_payment(key).await?.is_some() {
        return Err(fail(
            "A payment was already started for this CTX order.",
        ));
    }
    check_ctx_enabled(state, &context.session)?;
    let draft = context
        .session
        .new_tx_draft(context.store.wallet())?;
    draft.keep_out_of_address_book();
    draft.small_change_to_fee();
    let id = state
        .sends
        .insert_send_draft(context.epoch, draft, Some(key))?;
    state
        .gift_cards
        .mark_ctx_key(key, |k| state.sends.has_invoice_draft(k));
    Ok(id)
}

pub(super) async fn ctx_broadcast(
    state: &AppState,
    order_id: String,
    draft: u64,
    prepared: u64,
) -> Result<super::send::BroadcastOutcome, AppError> {
    let key = state
        .sends
        .invoice_key(draft)?
        .ok_or_else(|| fail("This draft belongs to a different payment flow."))?;
    let wallet = state.sends.for_payment(draft, Some(key))?.wallet_id();
    let context = CtxContext::open_wallet(state, wallet).await?;
    let orders = context.read_ctx_orders().await?;
    let stored = orders
        .iter()
        .find(|o| o.view.id == order_id)
        .ok_or_else(|| fail("This CTX order is unavailable."))?;
    if stored.invoice_key() != key {
        return Err(fail("This draft belongs to a different payment flow."));
    }
    let invoice = stored
        .view
        .invoice
        .as_ref()
        .ok_or_else(|| fail("The CTX invoice is unavailable."))?;
    let tx = super::send::prepared_of(state, draft, prepared)?;
    let previous = context.session.invoice_payment(key).await?;
    if previous
        .as_deref()
        .is_some_and(|id| id != tx.summary().txid)
    {
        return Err(fail(
            "A payment was already started for this CTX order.",
        ));
    }
    // A retry of the transaction already handed over spends nothing new.
    if previous.is_none() {
        let data = context.order_status(&order_id).await?;
        data.verify_ctx_quote(invoice, stored.view.cents, context.session.network().core_network())?;
    }
    let deadline = state
        .gift_cards
        .first_dispatch_deadline(&key, previous.as_deref())?;
    check_ctx_enabled(state, &context.session)?;
    let d = state.sends.for_payment(draft, Some(key))?;
    let tx = super::send::prepared_of(state, draft, prepared)?;
    invoice.verify(&tx.summary().outputs)?;
    let outcome = match deadline {
        Some(deadline) => {
            super::send::broadcast_before(state, d, tx, prepared, key, deadline).await?
        }
        None => super::send::broadcast(state, d, tx, prepared, Some(key)).await?,
    };
    Ok(outcome.into())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use reqwest::Url;
    use serde_json::json;
    use zeroize::Zeroizing;

    use super::*;
    use crate::ipc_tests::Demo;

    const EMAIL: &str = "buyer@example.com";
    /// A regtest address, for the demo session's network.
    const REGTEST_ADDR: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
    const ORDER: &str = "order-1";

    const ADDR: &str = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
    const URI: &str = "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678";

    fn make_response(status: &str, uri: Option<&str>) -> GiftCardResponse {
        let mut payment_urls = HashMap::new();
        if let Some(u) = uri {
            payment_urls.insert("DASH.DASH".to_owned(), u.to_owned());
        }
        GiftCardResponse {
            id: "order-1".into(),
            status: status.into(),
            payment_urls,
            merchant_name: Some("Test".into()),
            card_number: None,
            card_pin: None,
            barcode_type: None,
            barcode_content: None,
            redeem_url_challenge: None,
            redeem_url: None,
            card_fiat_amount: None,
            payment_fiat_amount: Some(25.0),
            payment_crypto_amount: None,
            payment_crypto_currency: None,
            card_fiat_currency: None,
            payment_fiat_currency: None,
        }
    }

    fn make_invoice() -> GiftInvoice {
        GiftInvoice::parse(URI, dashcore::Network::Mainnet).unwrap()
    }

    #[test]
    fn verify_ctx_quote_accepts_matching_unpaid_order() {
        let resp = make_response("unpaid", Some(URI));
        let invoice = make_invoice();
        assert!(resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).is_ok());
    }

    #[test]
    fn verify_ctx_quote_rejects_paid_order() {
        let resp = make_response("paid", Some(URI));
        let invoice = make_invoice();
        let err = resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).unwrap_err();
        assert!(
            err.message.contains("no longer awaiting"),
            "expected status rejection, got: {}", err.message
        );
    }

    #[test]
    fn verify_ctx_quote_rejects_fulfilled_order() {
        let resp = make_response("fulfilled", Some(URI));
        let invoice = make_invoice();
        assert!(resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).is_err());
    }

    #[test]
    fn verify_ctx_quote_rejects_missing_payment_uri() {
        let resp = make_response("unpaid", None);
        let invoice = make_invoice();
        let err = resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).unwrap_err();
        assert!(
            err.message.contains("not returned a payable"),
            "expected missing URI error, got: {}", err.message
        );
    }

    #[test]
    fn verify_ctx_quote_rejects_changed_address() {
        let different_uri = "dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg?amount=0.12345678";
        let resp = make_response("unpaid", Some(different_uri));
        let invoice = make_invoice();
        let err = resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).unwrap_err();
        assert!(
            err.message.contains("invoice changed"),
            "expected address mismatch, got: {}", err.message
        );
    }

    #[test]
    fn verify_ctx_quote_rejects_changed_amount() {
        let different_amount =
            format!("dash:{ADDR}?amount=0.99999999");
        let resp = make_response("unpaid", Some(&different_amount));
        let invoice = make_invoice();
        let err = resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet).unwrap_err();
        assert!(
            err.message.contains("invoice changed"),
            "expected amount mismatch, got: {}", err.message
        );
    }

    #[test]
    fn verify_ctx_quote_checks_the_session_network() {
        let resp = make_response("unpaid", Some(URI));
        let invoice = make_invoice();
        assert!(resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Testnet).is_err());
    }

    #[test]
    fn ctx_draft_keys_are_remembered() {
        let cards = super::super::GiftCards::default();
        let key = ctx_invoice_key("order-1");
        assert!(!cards.is_ctx_key(&key));
        cards.mark_ctx_key(key, |_| false);
        assert!(cards.is_ctx_key(&key));
        assert!(!cards.is_ctx_key(&ctx_invoice_key("order-2")));
    }

    #[test]
    fn verify_ctx_quote_reads_the_status_regardless_of_case_and_spacing() {
        let invoice = make_invoice();
        for status in ["Unpaid", " UNPAID ", "unpaid\n"] {
            let resp = make_response(status, Some(URI));
            assert!(
                resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet)
                    .is_ok(),
                "{status:?}"
            );
        }
        for status in ["Paid", " paid", "unpaid-later", ""] {
            let resp = make_response(status, Some(URI));
            assert!(
                resp.verify_ctx_quote(&invoice, Some(2500), dashcore::Network::Mainnet)
                    .is_err(),
                "{status:?}"
            );
        }
        assert!(matches!(ctx_order_status(" Fulfilled"), CtxOrderStatus::Fulfilled));
    }

    #[test]
    fn marking_a_ctx_key_forgets_keys_whose_quote_closed() {
        let cards = super::super::GiftCards::default();
        let (closed, open) = (ctx_invoice_key("old"), ctx_invoice_key("new"));
        cards.quotes().insert(closed, tokio::time::Instant::now());
        cards.mark_ctx_key(closed, |_| false);
        cards.start_quote(open);
        cards.mark_ctx_key(open, |_| false);
        assert!(!cards.is_ctx_key(&closed));
        assert!(cards.is_ctx_key(&open));
        cards.mark_ctx_key(closed, |_| false);
        cards.mark_ctx_key(open, |k| *k == closed);
        assert!(cards.is_ctx_key(&closed), "a key still in use is kept");
    }

    /// Serves `responses` in order, one connection each, and returns the
    /// request lines it saw.
    fn mock_ctx(responses: Vec<&'static str>) -> (Url, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            let mut seen = Vec::new();
            for body in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                seen.push(line.trim_end().to_owned());
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut request_body = vec![0; length];
                reader.read_exact(&mut request_body).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            seen
        });
        (url, server)
    }

    fn order_json(status: &str, uri: &str) -> String {
        json!({ "id": ORDER, "status": status, "paymentUrls": { "DASH.DASH": uri } }).to_string()
    }

    /// A wallet with CTX enabled on its network, signed in to CTX and
    /// holding one unpaid order with an open quote.
    fn ctx_wallet(base: Url) -> (Demo, WalletId, [u8; 32]) {
        ctx_wallet_with(Ctx::at(base))
    }

    fn ctx_wallet_with(ctx: Result<Ctx, AppError>) -> (Demo, WalletId, [u8; 32]) {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
        let state = demo.state();
        assert!(state.gift_cards.ctx_test.set(ctx).is_ok());
        let key = tauri::async_runtime::block_on(async {
            let (session, _) = state.session_and_epoch().await.unwrap();
            let mut ui = settings::read(&state.data_root);
            ui.ctx_gift_cards_networks.push(session.network().dir_name());
            settings::write(&state.data_root, &ui).unwrap();
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let pair = TokenPair {
                access_token: Zeroizing::new("access".into()),
                refresh_token: Zeroizing::new("refresh".into()),
            };
            context.save_tokens(EMAIL, &pair).await.unwrap();
            let network = session.network().core_network();
            let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
            let stored = CtxStoredOrder {
                view: CtxOrder {
                    id: ORDER.into(),
                    merchant_name: "Fixture".into(),
                    cents: Some(2500),
                    status: CtxOrderStatus::Unpaid,
                    invoice: Some(GiftInvoice::parse(&uri, network).unwrap()),
                    request: None,
                    txid: None,
                    payment_unknown: false,
                    created_at: 1,
                    expires_at: 121,
                },
                email: EMAIL.into(),
                created_at: 1,
                pending_payment: None,
                logo: None,
            };
            context.save_ctx_order(&stored).await.unwrap();
            stored.invoice_key()
        });
        state.gift_cards.start_quote(key);
        (demo, wallet, key)
    }

    #[test]
    fn a_ctx_prepare_rereads_the_order_and_refuses_unless_ctx_awaits_that_payment() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let bodies: Vec<&'static str> = vec![
            order_json("unpaid", &uri).leak(),
            order_json("paid", &uri).leak(),
            order_json("unpaid", &format!("dash:{REGTEST_ADDR}?amount=0.2")).leak(),
            order_json("unpaid", &uri).leak(),
        ];
        let (base, server) = mock_ctx(bodies);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        let prepare = || {
            let draft = tauri::async_runtime::block_on(ctx_draft(
                &state,
                &wallet.to_string(),
                ORDER.into(),
            ))
            .unwrap();
            tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
        };
        let (address, duffs, _) = prepare().unwrap().expect("a CTX draft is checked");
        assert_eq!((address.as_str(), duffs), (REGTEST_ADDR, 12_345_678));
        let paid = prepare().err().unwrap();
        assert!(paid.message.contains("no longer awaiting"), "{}", paid.message);
        let changed = prepare().err().unwrap();
        assert!(changed.message.contains("invoice changed"), "{}", changed.message);
        let draft = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into()))
            .unwrap();
        state.gift_cards.quotes().insert(key, tokio::time::Instant::now());
        let expired = tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
            .err()
            .unwrap();
        assert!(expired.message.contains("quote expired"), "{}", expired.message);
        let seen = server.join().unwrap();
        assert_eq!(seen, vec![format!("GET /gift-cards/{ORDER} HTTP/1.1"); 4]);
    }

    #[test]
    fn only_a_ctx_draft_key_reaches_the_ctx_check() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, _) = ctx_wallet(base);
        let state = demo.state();
        let (session, epoch) =
            tauri::async_runtime::block_on(state.session_and_epoch()).unwrap();
        let untagged = ctx_invoice_key("not-a-ctx-draft");
        let draft = state
            .sends
            .insert_send_draft(epoch, session.new_tx_draft(wallet).unwrap(), Some(untagged))
            .unwrap();
        let err = tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
            .err()
            .unwrap();
        assert!(!err.message.contains("CTX"), "reached the CTX check: {}", err.message);
        state.gift_cards.mark_ctx_key(untagged, |_| false);
        let err = tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
            .err()
            .unwrap();
        assert!(err.message.contains("CTX"), "skipped the CTX check: {}", err.message);
    }

    #[test]
    fn an_open_ctx_draft_keeps_its_key_after_the_quote_closes() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        let draft = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into()))
            .unwrap();
        state.gift_cards.quotes().insert(key, tokio::time::Instant::now());
        let later = ctx_invoice_key("order-2");
        state.gift_cards.start_quote(later);
        state
            .gift_cards
            .mark_ctx_key(later, |k| state.sends.has_invoice_draft(k));
        assert!(state.gift_cards.is_ctx_key(&key), "an open draft keeps its key");
        assert!(state.sends.close_draft(draft));
        state
            .gift_cards
            .mark_ctx_key(later, |k| state.sends.has_invoice_draft(k));
        assert!(!state.gift_cards.is_ctx_key(&key));
    }

    #[test]
    fn ctx_invoice_key_is_deterministic() {
        let k1 = ctx_invoice_key("order-abc");
        let k2 = ctx_invoice_key("order-abc");
        assert_eq!(k1, k2);
        let k3 = ctx_invoice_key("order-xyz");
        assert_ne!(k1, k3);
    }

    const PAID_TXID: &str = "abababababababababababababababababababababababababababababababab";

    fn record_payment(demo: &Demo, key: [u8; 32]) {
        let (session, _) = tauri::async_runtime::block_on(demo.state().session_and_epoch()).unwrap();
        dw_engine::test_support::bind_invoice_payment(&session, key, PAID_TXID);
    }

    /// A paid order with no card yet, then one whose broadcast outcome is
    /// unknown (CTX still unpaid, a txid recorded), stay; once CTX reports
    /// it fulfilled the order can go.
    #[test]
    fn a_ctx_order_with_a_recorded_payment_stays_until_it_is_finished() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, server) = mock_ctx(vec![
            order_json("paid", &uri).leak(),
            order_json("unpaid", &uri).leak(),
            order_json("fulfilled", &uri).leak(),
        ]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        record_payment(&demo, key);
        let delete = || tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into()));
        for case in ["paid, no card yet", "outcome unknown"] {
            let err = delete().unwrap_err();
            assert!(err.message.contains("payment was recorded"), "{case}: {}", err.message);
            let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
            assert_eq!(orders.len(), 1, "{case}");
        }
        delete().unwrap();
        let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(orders.is_empty());
        assert_eq!(server.join().unwrap(), vec![format!("GET /gift-cards/{ORDER} HTTP/1.1"); 3]);
    }

    #[test]
    fn a_paid_ctx_order_stays_when_ctx_cannot_be_reached() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        record_payment(&demo, key);
        let err = tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into()))
            .unwrap_err();
        assert!(err.message.contains("payment was recorded"), "{}", err.message);
    }

    #[test]
    fn a_paid_ctx_order_lists_as_paid_after_its_quote_closes() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        record_payment(&demo, key);
        state.gift_cards.quotes().insert(key, tokio::time::Instant::now());
        let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert_eq!(orders[0].txid.as_deref(), Some(PAID_TXID));
        assert!(matches!(orders[0].status, CtxOrderStatus::Unpaid));
    }

    #[test]
    fn a_ctx_orders_latest_status_reaches_the_list() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, server) = mock_ctx(vec![order_json("fulfilled", &uri).leak()]);
        let (demo, wallet, _) = ctx_wallet(base);
        let state = demo.state();
        let details =
            tauri::async_runtime::block_on(ctx_order_details(&state, &wallet.to_string(), ORDER.into())).unwrap();
        assert!(matches!(details.order.status, CtxOrderStatus::Fulfilled));
        let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(matches!(orders[0].status, CtxOrderStatus::Fulfilled));
        server.join().unwrap();
    }

    #[test]
    fn deleting_a_ctx_order_removes_it_and_respects_active_prepares() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        let draft = tauri::async_runtime::block_on(ctx_draft(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap();
        let slot = state.sends.reserve_prepared(draft).unwrap();
        let busy = tauri::async_runtime::block_on(ctx_delete_order(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap_err();
        assert!(busy.message.contains("active payment"), "{}", busy.message);
        drop(slot);
        let deleting = state.sends.reserve_invoice_deletion(key).unwrap();
        let again = tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into()))
            .unwrap_err();
        assert!(again.message.contains("active payment"), "{}", again.message);
        let blocked = state.sends.reserve_prepared(draft).err().unwrap();
        assert!(blocked.message.contains("being deleted"), "{}", blocked.message);
        drop(deleting);
        assert!(state.sends.has_invoice_draft(&key), "an abandoned deletion keeps the draft");
        tauri::async_runtime::block_on(ctx_delete_order(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap();
        assert!(!state.sends.has_invoice_draft(&key));
        assert!(state.gift_cards.quote_deadline(&key).is_none());
        assert!(!state.gift_cards.is_ctx_key(&key));
        let remaining = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(remaining.is_empty());
        let missing = tauri::async_runtime::block_on(ctx_delete_order(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap_err();
        assert!(missing.message.contains("unavailable"), "{}", missing.message);
    }

    #[test]
    fn staging_ignores_legacy_production_ctx_tokens() {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
        let state = demo.state();
        let (base, _server) = mock_ctx(Vec::new());
        assert!(state.gift_cards.ctx_test.set(Ctx::at(base)).is_ok());
        tauri::async_runtime::block_on(async {
            let (session, _) = state.session_and_epoch().await.unwrap();
            assert!(is_staging(&session));
            let mut ui = settings::read(&state.data_root);
            ui.ctx_gift_cards_networks.push(session.network().dir_name());
            settings::write(&state.data_root, &ui).unwrap();
            let store = WalletStore::new(Arc::clone(&session), wallet);
            let legacy_pair = TokenPair {
                access_token: Zeroizing::new("prod-access".into()),
                refresh_token: Zeroizing::new("prod-refresh".into()),
            };
            let sealed = store.seal_ctx(CTX_ACCOUNT_PURPOSE, &legacy_pair).unwrap();
            session
                .write_gift_card_rows(vec![
                    (wallet, format!("{CTX_ACCOUNT}{}", email_key(EMAIL)), Some(sealed)),
                    (wallet, CTX_ACTIVE.to_owned(), Some(EMAIL.to_owned())),
                ])
                .await
                .unwrap();

            let account = ctx_account_status(&state, &wallet.to_string()).await.unwrap();
            assert!(matches!(account, CtxAccount::SignedOut));
            let Err(err) = ctx_sign_in(&state, &wallet.to_string()).await else {
                panic!("staging must not sign in using legacy production CTX tokens");
            };
            assert!(err.message.contains("Sign in to CTX first"), "{}", err.message);
        });
    }

    #[test]
    fn ctx_order_details_marks_omitted_payment_uri_unverifiable() {
        let missing_uri = json!({ "id": ORDER, "status": "unpaid" }).to_string().leak();
        let (base, server) = mock_ctx(vec![missing_uri]);
        let (demo, wallet, _) = ctx_wallet(base);
        let state = demo.state();
        let details = tauri::async_runtime::block_on(ctx_order_details(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap();
        assert!(details.order.invoice.is_some());
        assert!(!details.invoice_verifiable);
        server.join().unwrap();
    }

    /// The order view takes "finished" from the same rule as delete, so a
    /// paid order CTX marks expired keeps polling and offers no Delete.
    #[test]
    fn ctx_order_details_report_an_expired_order_unfinished() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, server) = mock_ctx(vec![
            order_json("expired", &uri).leak(),
            order_json("rejected", &uri).leak(),
            order_json("fulfilled", &uri).leak(),
        ]);
        let (demo, wallet, _) = ctx_wallet(base);
        let state = demo.state();
        let details = || {
            tauri::async_runtime::block_on(ctx_order_details(&state, &wallet.to_string(), ORDER.into())).unwrap()
        };
        let expired = details();
        assert!(matches!(expired.order.status, CtxOrderStatus::Rejected));
        assert!(!expired.finished);
        assert!(details().finished, "rejected");
        assert!(details().finished, "fulfilled");
        server.join().unwrap();
    }

    #[test]
    fn mismatched_ctx_order_id_cannot_authorize_paid_deletion() {
        let wrong_id = json!({ "id": "other-ctx-order", "status": "fulfilled" })
            .to_string()
            .leak();
        let (base, server) = mock_ctx(vec![wrong_id]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        record_payment(&demo, key);
        let err = tauri::async_runtime::block_on(ctx_delete_order(
            &state,
            &wallet.to_string(),
            ORDER.into(),
        ))
        .unwrap_err();
        assert!(err.message.contains("payment was recorded"), "{}", err.message);
        server.join().unwrap();
    }

    /// CTX may still receive a late payment for an order it marked
    /// expired or rejected, and the order id is what a refund claim needs:
    /// a paid order goes only once CTX fulfilled or refunded it.
    #[test]
    fn a_paid_ctx_order_that_ctx_marks_expired_or_rejected_stays() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, server) = mock_ctx(vec![
            order_json("expired", &uri).leak(),
            order_json("rejected", &uri).leak(),
            order_json("refunded", &uri).leak(),
        ]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        record_payment(&demo, key);
        let delete = || tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into()));
        for status in ["expired", "rejected"] {
            let err = delete().unwrap_err();
            assert!(err.message.contains("payment was recorded"), "{status}: {}", err.message);
        }
        delete().unwrap();
        server.join().unwrap();
    }

    /// The deletion is reserved before the recorded payment is read, so no
    /// payment can start between the two.
    #[test]
    fn a_ctx_delete_reserves_the_order_before_it_reads_the_payment() {
        let (base, _server) = mock_ctx(Vec::new());
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        let draft = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into()))
            .unwrap();
        let _slot = state.sends.reserve_prepared(draft).unwrap();
        record_payment(&demo, key);
        let err = tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into()))
            .unwrap_err();
        assert!(err.message.contains("active payment"), "{}", err.message);
    }

    /// An access token past its hour is refreshed with the stored refresh
    /// token before the account is reported; only a failed refresh leaves
    /// it to sign in again.
    #[test]
    fn an_expired_ctx_token_is_refreshed_before_the_account_is_reported() {
        let refreshed = json!({ "accessToken": "access-2", "refreshToken": "refresh-2" })
            .to_string()
            .leak();
        let (base, server) = mock_ctx(vec![refreshed]);
        let (demo, wallet, _) = ctx_wallet(base);
        let state = demo.state();
        let forget = || {
            tauri::async_runtime::block_on(async {
                let ctx = CtxContext::open_wallet(&state, wallet).await.unwrap();
                let mut saved = ctx.read_session().await.unwrap().unwrap();
                saved.access = None;
                ctx.write_session(Some(&saved)).await.unwrap();
            })
        };
        let status = || {
            tauri::async_runtime::block_on(ctx_account_status(&state, &wallet.to_string())).unwrap()
        };
        forget();
        assert!(matches!(status(), CtxAccount::SignedIn { email } if email == EMAIL));
        assert_eq!(server.join().unwrap(), vec!["POST /refresh-token HTTP/1.1".to_owned()]);
        assert!(matches!(status(), CtxAccount::SignedIn { .. }), "the refreshed token is kept");
        forget();
        assert!(matches!(status(), CtxAccount::CanSignIn { email } if email == EMAIL));
    }

    /// Rewrites the fixture order so its stored quote window, by the wall
    /// clock, is still open, as right after it was created.
    fn reopen_stored_quote(demo: &Demo, wallet: WalletId, invoice: Option<GiftInvoice>) {
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            let created_at = super::super::now() - 10;
            stored.view.created_at = created_at;
            stored.view.expires_at = created_at + super::super::INVOICE_WINDOW_SECS;
            stored.view.invoice = invoice;
            stored.created_at = created_at;
            context.save_ctx_order(&stored).await.unwrap();
        });
    }

    fn details_json(demo: &Demo, wallet: WalletId) -> Result<serde_json::Value, AppError> {
        let state = demo.state();
        tauri::async_runtime::block_on(ctx_order_details(&state, &wallet.to_string(), ORDER.into()))
            .map(|d| serde_json::to_value(d).unwrap())
    }

    fn regtest_invoice(amount: &str) -> GiftInvoice {
        GiftInvoice::parse(&format!("dash:{REGTEST_ADDR}?amount={amount}"), dashcore::Network::Regtest).unwrap()
    }

    /// The app restarted inside the order's quote window: the in-memory
    /// deadline is gone but the stored order is unexpired, so it still
    /// reaches the pay step instead of reading as expired.
    #[test]
    fn an_unexpired_ctx_order_reaches_pay_after_a_restart() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &uri).leak()]);
        let (demo, wallet, key) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));
        demo.state().gift_cards.forget_run();
        assert!(demo.state().gift_cards.quote_deadline(&key).is_none());
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], true);
        assert!(details["order"]["expiresAt"].as_u64().unwrap() > super::super::now(), "{details}");
        let state = demo.state();
        tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into()))
            .expect("the pay step opens");
    }

    /// A restart after the stored window closed reopens nothing; a resumed
    /// quote never outlasts the stored expiry or a fresh window; a key this
    /// run already quoted (a wall clock stepped back) is never reopened.
    #[test]
    fn a_resumed_ctx_quote_never_outlasts_the_stored_window() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &uri).leak()]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        state.gift_cards.forget_run();
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["order"]["expiresAt"], 0, "the stored window closed long ago: {details}");
        assert!(state.gift_cards.quote_deadline(&key).is_none());
        let err = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into()))
            .err()
            .unwrap();
        assert!(err.message.contains("expired"), "{}", err.message);

        let window = std::time::Duration::from_secs(super::super::INVOICE_WINDOW_SECS);
        let far = ctx_invoice_key("order-far");
        state.gift_cards.resume_quote(far, super::super::now() + 10_000);
        let deadline = state.gift_cards.quote_deadline(&far).unwrap();
        assert!(deadline <= tokio::time::Instant::now() + window);
        let near = ctx_invoice_key("order-near");
        state.gift_cards.resume_quote(near, super::super::now() + 30);
        let deadline = state.gift_cards.quote_deadline(&near).unwrap();
        assert!(deadline <= tokio::time::Instant::now() + std::time::Duration::from_secs(30));

        let again = ctx_invoice_key("order-again");
        state.gift_cards.start_quote(again);
        state.gift_cards.quotes().insert(again, tokio::time::Instant::now());
        state.gift_cards.resume_quote(again, super::super::now() + 100);
        assert!(state.gift_cards.quote_deadline(&again).is_none(), "a closed quote of this run stays closed");
    }

    /// No resume for an order with a recorded payment or one CTX no longer
    /// reports unpaid.
    #[test]
    fn a_ctx_quote_is_not_resumed_once_paid_or_no_longer_unpaid() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &uri).leak()]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));

        record_payment(&demo, key);
        state.gift_cards.forget_run();
        let details = details_json(&demo, wallet).unwrap();
        assert!(state.gift_cards.quote_deadline(&key).is_none(), "{details}");
        let views = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert_eq!(views[0].expires_at, 0);
        assert!(state.gift_cards.quote_deadline(&key).is_none());

        let (base, _server) = mock_ctx(vec![order_json("paid", &uri).leak()]);
        let (demo, wallet, key) = ctx_wallet(base);
        let state = demo.state();
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));
        state.gift_cards.forget_run();
        let details = details_json(&demo, wallet).unwrap();
        assert!(state.gift_cards.quote_deadline(&key).is_none(), "{details}");
    }

    /// CTX answered the order read with no Dash payment URL: no pay step,
    /// and the reason is the one CTX's answer gives.
    #[test]
    fn a_ctx_read_without_a_payment_url_says_so() {
        let body = json!({ "id": ORDER, "status": "unpaid" }).to_string();
        let (base, _server) = mock_ctx(vec![body.leak()]);
        let (demo, wallet, _) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], false);
        assert_eq!(details["invoiceProblem"], "noInvoice", "{details}");
    }

    /// CTX re-quoted the order (another amount): never paid, and the user
    /// is told the price changed.
    #[test]
    fn a_ctx_requote_is_reported_and_never_paid() {
        let changed = format!("dash:{REGTEST_ADDR}?amount=0.2");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &changed).leak()]);
        let (demo, wallet, _) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], false);
        assert_eq!(details["order"]["invoice"]["duffs"], 12_345_678, "the shown invoice is the stored one");
        assert_eq!(details["invoiceProblem"], "changed", "{details}");
    }

    /// The same DASH price for another card: a kept price is not paid either,
    /// from an address or a payment request.
    #[test]
    fn a_kept_ctx_price_is_not_paid_once_the_order_is_for_another_amount() {
        let answer = |uri: &str, card: &str, paid: &str| -> &'static str {
            json!({
                "id": ORDER, "status": "unpaid", "paymentUrls": { "DASH.DASH": uri },
                "paymentCryptoAmount": "0.0015", "paymentCryptoCurrency": "DASH",
                "cardFiatAmount": card, "paymentFiatAmount": paid,
            })
            .to_string()
            .leak()
        };
        let direct = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, _server) = mock_ctx(vec![answer(&direct, "2.50", "2.50"), answer(&direct, "25.00", "250.00"), answer(&direct, "25.00", "25.00")]);
        let (demo, wallet, _) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, Some(regtest_invoice("0.12345678")));
        let state = demo.state();
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!((&details["invoiceVerifiable"], &details["invoiceProblem"]), (&json!(false), &json!("changed")), "{details}");
        let prepare = || {
            let draft = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into())).unwrap();
            tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
        };
        assert_eq!(prepare().unwrap_err().message, "CTX changed this order's price.");
        assert!(prepare().is_ok());

        let pki = TestPki::new("CTX");
        let link = "dash:?r=http://127.0.0.1:9/pr/1";
        let (base, _server) = mock_ctx(vec![answer(link, "2.50", "2.50"), answer(link, "25.00", "250.00")]);
        let (demo, wallet, _) = request_wallet(base, &pki);
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!((&details["invoiceVerifiable"], &details["invoiceProblem"]), (&json!(false), &json!("changed")), "{details}");
        assert_eq!(open_request(&demo, wallet).unwrap_err()["message"], "CTX changed this order's price.");
    }

    /// CTX says $25 but asks for DASH worth over twice that at the wallet's
    /// own price: refused on ordering, on a late price, and before a price
    /// kept without one is signed or its request opened.
    #[test]
    fn a_ctx_order_worth_far_more_than_the_card_is_refused() {
        let refusal = "CTX asks for far more DASH than this card is worth. Get a new price.";
        let direct = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let link = "dash:?r=http://127.0.0.1:9/pr/1";
        for (uri, request) in [(direct.as_str(), false), (link, true)] {
            let answer = || -> &'static str {
                json!({
                    "id": ORDER, "status": "unpaid", "paymentUrls": { "DASH.DASH": uri },
                    "paymentCryptoAmount": "0.12345678", "paymentCryptoCurrency": "DASH",
                    "cardFiatAmount": "25.00", "paymentFiatAmount": "25.00",
                })
                .to_string()
                .leak()
            };
            let pki = TestPki::new("CTX");
            let (base, _server) = mock_ctx((0..6).map(|_| answer()).collect());
            let (demo, wallet, _) = request_wallet(base, &pki);
            let state = demo.state();
            let id = wallet.to_string();
            state.gift_cards.price_dash("USD", 500.0);
            let bought = tauri::async_runtime::block_on(ctx_purchase(&state, &id, "merchant-1".into(), 2500));
            assert_eq!(bought.err().unwrap().message, "CTX returned an order that differs from the one asked for.");

            tauri::async_runtime::block_on(async {
                let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
                let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
                stored.view.request = None;
                stored.view.invoice = None;
                context.save_ctx_order(&stored).await.unwrap();
            });
            let late = details_json(&demo, wallet).unwrap();
            assert_eq!((&late["invoiceVerifiable"], &late["invoiceProblem"]), (&json!(false), &json!("changed")), "{late}");
            let kept = stored_order(&demo, wallet).view;
            assert!(kept.invoice.is_none() && kept.request.is_none(), "{uri}");

            state.gift_cards.price_dash("USD", 400.0);
            assert_eq!(details_json(&demo, wallet).unwrap()["invoiceVerifiable"], true, "{uri}");
            state.gift_cards.price_dash("USD", 500.0);
            let shown = details_json(&demo, wallet).unwrap();
            assert_eq!((&shown["invoiceVerifiable"], &shown["invoiceProblem"]), (&json!(false), &json!("changed")), "{shown}");
            let kept = stored_order(&demo, wallet).view;
            assert!(kept.invoice.is_some() || kept.request.is_some(), "a kept price stays: {uri}");
            if request {
                assert_eq!(open_request(&demo, wallet).unwrap_err()["message"], refusal);
            } else {
                let prepare = || {
                    let draft = tauri::async_runtime::block_on(ctx_draft(&state, &id, ORDER.into())).unwrap();
                    tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
                };
                assert_eq!(prepare().unwrap_err().message, refusal);
                state.gift_cards.price_dash("USD", 400.0);
                assert!(prepare().is_ok());
            }
        }
    }

    /// CTX sent a payment URL this wallet does not pay (a BIP70 `r=`).
    #[test]
    fn an_unreadable_ctx_payment_url_is_reported() {
        let bip70 = format!("dash:{REGTEST_ADDR}?amount=0.1&r=https://pay.example/i/1");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &bip70).leak()]);
        let (demo, wallet, _) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, None);
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], false);
        assert_eq!(details["invoiceProblem"], "unreadable", "{details}");
    }

    /// The purchase answer had no payment URL; a later read inside the
    /// window carries one, which is adopted, kept, and payable.
    #[test]
    fn a_late_ctx_payment_url_is_adopted_inside_the_window() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (base, _server) = mock_ctx(vec![order_json("unpaid", &uri).leak(), order_json("unpaid", &uri).leak()]);
        let (demo, wallet, _) = ctx_wallet(base);
        reopen_stored_quote(&demo, wallet, None);
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], true, "{details}");
        assert!(details["invoiceProblem"].is_null(), "{details}");
        let state = demo.state();
        let draft = tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into())).unwrap();
        let (address, duffs, _) = tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft))
            .unwrap()
            .expect("a CTX draft is checked");
        assert_eq!((address.as_str(), duffs), (REGTEST_ADDR, 12_345_678));
    }

    /// A price that arrives after the purchase is held to the amount asked
    /// for too, whether CTX sends an address or a payment request.
    #[test]
    fn a_late_ctx_price_for_another_amount_is_not_kept_or_payable() {
        let direct = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        for uri in [direct.as_str(), "dash:?r=https://pay.ctx.com/pr/1"] {
            let answer = |paid: &str| -> &'static str {
                json!({
                    "id": ORDER, "status": "unpaid", "paymentUrls": { "DASH.DASH": uri },
                    "paymentCryptoAmount": "0.12345678", "paymentCryptoCurrency": "DASH",
                    "cardFiatAmount": "25.00", "paymentFiatAmount": paid,
                })
                .to_string()
                .leak()
            };
            let (base, _server) = mock_ctx(vec![answer("250.00"), answer("250.00"), answer("25.00")]);
            let (demo, wallet, _) = ctx_wallet(base);
            reopen_stored_quote(&demo, wallet, None);
            for _ in 0..2 {
                let details = details_json(&demo, wallet).unwrap();
                assert_eq!(details["invoiceVerifiable"], false, "{details}");
                assert_eq!(details["invoiceProblem"], "changed", "{details}");
                let kept = stored_order(&demo, wallet).view;
                assert!(kept.invoice.is_none() && kept.request.is_none(), "{uri}");
            }
            assert_eq!(details_json(&demo, wallet).unwrap()["invoiceVerifiable"], true, "{uri}");
            let kept = stored_order(&demo, wallet).view;
            assert_eq!((kept.invoice.is_some(), kept.request.is_some()), (uri == direct, uri != direct));
        }
    }

    /// A CTX answer that cannot be read is an error, not a waiting state.
    #[test]
    fn an_unreadable_ctx_order_read_is_an_error() {
        let (base, _server) = mock_ctx(vec![r#"{"id": "order-1"}"#, "not json"]);
        let (demo, wallet, _) = ctx_wallet(base);
        assert!(details_json(&demo, wallet).is_err());
        assert!(details_json(&demo, wallet).is_err());
    }

    // --- Orders paid through a payment request (BIP70) ---

    use dw_bip70::Message as _;
    use dw_bip70::testkit::{TestPki, details};

    /// What `serve` answers one connection with.
    struct Answer {
        content_type: &'static str,
        body: Vec<u8>,
        status: u16,
        location: Option<String>,
    }

    impl Answer {
        fn ok(content_type: &'static str, body: Vec<u8>) -> Answer {
            Answer { content_type, body, status: 200, location: None }
        }
    }

    /// A loopback server answering connections in order; the request
    /// lines and bodies it saw.
    /// The request lines and bodies a server saw.
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

    fn serve(answers: Vec<Answer>) -> (String, Seen) {
        serve_on("127.0.0.1", answers).unwrap()
    }

    /// A server on `ip`, when it can be bound there: `answers` in order,
    /// then 503 to any further request, every request kept.
    fn serve_on(ip: &str, answers: Vec<Answer>) -> Option<(String, Seen)> {
        serve_after(ip, answers.into_iter().map(|a| (std::time::Duration::ZERO, a)).collect())
    }

    /// As [`serve_on`], each answer after its time.
    fn serve_after(ip: &str, answers: Vec<(std::time::Duration, Answer)>) -> Option<(String, Seen)> {
        let listener = TcpListener::bind(format!("{ip}:0")).ok()?;
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&seen);
        thread::spawn(move || {
            let mut answers = answers.into_iter();
            loop {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let (after, answer) = answers.next().unwrap_or((
                    std::time::Duration::ZERO,
                    Answer { content_type: "text/plain", body: b"no answer".to_vec(), status: 503, location: None },
                ));
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                log.lock().unwrap().push((line.trim_end().to_owned(), body));
                thread::sleep(after);
                let mut head = format!(
                    "HTTP/1.1 {} X\r\ncontent-type: {}\r\ncontent-length: {}\r\nconnection: close\r\n",
                    answer.status,
                    answer.content_type,
                    answer.body.len()
                );
                if let Some(location) = &answer.location {
                    head.push_str(&format!("location: {location}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&answer.body);
            }
        });
        Some((base, seen))
    }

    const PRICE: u64 = 150_000;
    /// A payment URL nothing listens on (a request must name one).
    const NOWHERE: &str = "http://127.0.0.1:9/ack";

    fn request_order_json(status: &str, link: &str, price: &str) -> &'static str {
        json!({
            "id": ORDER,
            "status": status,
            "paymentUrls": { "DASH.DASH": link },
            "paymentCryptoAmount": price,
            "paymentCryptoCurrency": "DASH",
        })
        .to_string()
        .leak()
    }

    fn signed(pki: &TestPki, outputs: &[(&str, u64)], expires: Option<u64>, payment_url: Option<&str>) -> Vec<u8> {
        let addresses: Vec<dashcore::Address> = outputs
            .iter()
            .map(|(a, _)| a.parse::<dashcore::Address<_>>().unwrap().require_network(dashcore::Network::Regtest).unwrap())
            .collect();
        let pairs: Vec<(&dashcore::Address, u64)> = addresses.iter().zip(outputs).map(|(a, (_, n))| (a, *n)).collect();
        pki.sign(&details("test", &pairs, expires, payment_url))
    }

    fn ack() -> Vec<u8> {
        dw_bip70::PaymentAck { payment: dw_bip70::Payment::default(), memo: Some("Paid.".into()) }.encode_to_vec()
    }

    /// The fixture order as one CTX asks to be paid through the request
    /// `link`, at `PRICE`, its quote window open; `pki`'s root trusted.
    fn request_wallet(ctx: Url, pki: &TestPki) -> (Demo, WalletId, [u8; 32]) {
        let (demo, wallet, key) = ctx_wallet(ctx);
        let state = demo.state();
        state.bip70.trust_for_tests(vec![pki.root_der().to_vec()]);
        reopen_stored_quote(&demo, wallet, None);
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.view.request = Some(super::super::CtxPaymentRequest { duffs: PRICE, host: "127.0.0.1".into() });
            context.save_ctx_order(&stored).await.unwrap();
            let session = state.session().await.unwrap();
            dw_engine::test_support::credit_confirmed_coin(&session, wallet, 1, 100_000_000).await.unwrap();
        });
        (demo, wallet, key)
    }

    fn open_request(demo: &Demo, wallet: WalletId) -> Result<serde_json::Value, serde_json::Value> {
        demo.call("ctx_gift_card_open_request", json!({ "walletId": wallet.to_string(), "orderId": ORDER }))
    }

    /// Drafts and prepares the opened request `id`; the draft and prepared
    /// handles and the txid, with the engine's network call stood in for.
    fn prepare(demo: &Demo, wallet: WalletId, id: &str) -> (u64, u64, String) {
        try_prepare(demo, wallet, id).unwrap()
    }

    /// `prepare`, with the prepare's refusal.
    fn try_prepare(demo: &Demo, wallet: WalletId, id: &str) -> Result<(u64, u64, String), serde_json::Value> {
        let draft = demo.ok("bip70_draft", json!({ "walletId": wallet.to_string(), "requestId": id })).as_u64().unwrap();
        let grant = demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "payment", "maxDuffs": 1_000_000, "to": { "kind": "draft", "draft": draft, "receivedDuffs": PRICE } },
                "walletId": wallet.to_string(),
                "credential": { "kind": "unencrypted" },
            }),
        );
        let prepared = demo.call("draft_prepare", json!({ "draft": draft, "grantId": grant["id"] }))?;
        let state = demo.state();
        let d = state.sends.draft(draft).unwrap();
        let _ = dw_engine::test_support::accept_broadcasts(&d);
        Ok((draft, prepared["handle"].as_u64().unwrap(), prepared["summary"]["txid"].as_str().unwrap().to_owned()))
    }

    fn broadcast(demo: &Demo, id: &str, draft: u64, prepared: u64) -> Result<serde_json::Value, serde_json::Value> {
        demo.call(
            "ctx_gift_card_request_broadcast",
            json!({ "orderId": ORDER, "requestId": id, "draft": draft, "prepared": prepared }),
        )
    }

    fn bound(demo: &Demo, key: [u8; 32]) -> Option<String> {
        let state = demo.state();
        tauri::async_runtime::block_on(async { state.session().await.unwrap().invoice_payment(key).await.unwrap() })
    }

    fn stored_order(demo: &Demo, wallet: WalletId) -> CtxStoredOrder {
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            CtxContext::open_wallet(&state, wallet).await.unwrap().read_ctx_orders().await.unwrap().remove(0)
        })
    }

    /// The order CTX asks to be paid through a request: the request is
    /// fetched, matches the order's price, is paid with exactly its outputs
    /// under the order's key, and CTX acknowledges the `Payment`.
    #[test]
    fn a_ctx_request_order_is_paid_through_its_request_and_acknowledged() {
        let pki = TestPki::new("CTX");
        let (ack_base, posted) = serve(vec![Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack())]);
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let link = format!("dash:?r={pr_base}/pr/1");
        let order = request_order_json("unpaid", &link, "0.0015");
        let (ctx, _server) = mock_ctx(vec![order, order]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened["kind"], "ready", "{opened}");
        assert_eq!(opened["request"]["total"], PRICE);
        let id = opened["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, txid) = prepare(&demo, wallet, &id);
        let sent = broadcast(&demo, &id, draft, prepared).unwrap();
        assert_eq!(sent["ack"], json!({ "kind": "acknowledged", "memo": "Paid." }), "{sent}");
        assert_eq!(bound(&demo, key).as_deref(), Some(txid.as_str()));
        let posted = posted.lock().unwrap();
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0].0, "POST /ack HTTP/1.1");
        let payment = dw_bip70::Payment::decode(posted[0].1.as_slice()).unwrap();
        assert_eq!(payment.transactions.len(), 1);
        assert!(stored_order(&demo, wallet).pending_payment.is_none(), "an acknowledged Payment is not kept");
    }

    /// A request whose total is not the order's price is never drafted: it
    /// fails as `invalidAmount` (a new price is the way out).
    #[test]
    fn a_ctx_request_for_another_amount_is_refused() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE + 1)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened, json!({ "kind": "failed", "reason": { "kind": "invalidAmount" }, "fallback": null }));
    }

    /// The link's own address must be the request's one output.
    #[test]
    fn a_ctx_request_to_another_address_than_its_link_is_refused() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[("yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A", PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:{REGTEST_ADDR}?amount=0.0015&r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened, json!({ "kind": "failed", "reason": { "kind": "invalidAmount" }, "fallback": null }));
    }

    /// CTX's price changed since the order was shown: nothing is fetched.
    #[test]
    fn a_ctx_order_repriced_since_it_was_shown_is_not_opened() {
        let pki = TestPki::new("CTX");
        let (pr_base, seen) = serve(vec![]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.002");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let refused = open_request(&demo, wallet).unwrap_err();
        assert!(refused["message"].as_str().unwrap().contains("CTX changed this order's price"), "{refused}");
        assert!(seen.lock().unwrap().is_empty());
    }

    /// An expired request is not opened.
    #[test]
    fn an_expired_ctx_request_is_refused() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() - 60), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened, json!({ "kind": "failed", "reason": { "kind": "expired" }, "fallback": null }));
    }

    /// A request host off CTX's domains, an IP literal or plain http is
    /// never contacted: the order reads as one this wallet can't pay.
    #[test]
    fn a_ctx_request_off_ctxs_domains_is_never_fetched() {
        let transport = crate::api::bip70::transport::Transport::guarded(dw_bip70::UrlPolicy::HttpsOnly, request::CTX_REQUEST_DOMAINS);
        let allowed = |u: &str| transport.allows(&Url::parse(u).unwrap());
        assert!(allowed("https://pay.ctx.com/i/1"));
        assert!(allowed("https://ctx.com/i/1"));
        assert!(allowed("https://PAY.CTX.COM./i/1"));
        for refused in [
            "http://pay.ctx.com/i/1",
            "https://ctx.com.evil.example/i/1",
            "https://evilctx.com/i/1",
            "https://10.0.0.1/i/1",
            "https://127.0.0.1/i/1",
            "https://[::1]/i/1",
            "https://0x7f000001/i/1",
            "https://user@pay.ctx.com/i/1",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
        let network = dashcore::Network::Regtest;
        let r = request::Requests { network, transport: transport.clone(), paid: true };
        for link in ["dash:?r=https://pay.example/i/1", "dash:?r=https://10.0.0.1/i/1", "dash:?r=http://pay.ctx.com/i/1"] {
            let data: GiftCardResponse = serde_json::from_str(request_order_json("unpaid", link, "0.0015")).unwrap();
            assert!(
                matches!(request::request_quote(&data, &r), Err(super::super::CtxInvoiceProblem::Unreadable)),
                "{link}"
            );
        }
        let ok: GiftCardResponse = serde_json::from_str(request_order_json("unpaid", "dash:?r=https://pay.ctx.com/i/1", "0.0015")).unwrap();
        let (quoted, _) = request::request_quote(&ok, &r).unwrap().unwrap();
        assert_eq!(quoted, super::super::CtxPaymentRequest { duffs: PRICE, host: "pay.ctx.com".into() });
        let mainnet = request::Requests { network: dashcore::Network::Mainnet, transport: transport.clone(), paid: true };
        assert_eq!(request::request_quote(&ok, &mainnet).unwrap().unwrap().0, quoted, "paid on mainnet too");
        let off = request::Requests { network: dashcore::Network::Mainnet, transport: transport.clone(), paid: false };
        assert!(matches!(request::request_quote(&ok, &off), Err(super::super::CtxInvoiceProblem::Unreadable)));
        // No DASH price, or a link that names another amount: not paid.
        let mut no_price = ok;
        no_price.payment_crypto_amount = None;
        assert!(request::request_quote(&no_price, &r).is_err());
        let mut other_currency: GiftCardResponse =
            serde_json::from_str(request_order_json("unpaid", "dash:?r=https://pay.ctx.com/i/1", "0.0015")).unwrap();
        other_currency.payment_crypto_currency = Some("BTC".into());
        assert!(request::request_quote(&other_currency, &r).is_err());
        let both: GiftCardResponse = serde_json::from_str(request_order_json("unpaid", &format!("dash:{REGTEST_ADDR}?amount=0.002&r=https://pay.ctx.com/i/1"), "0.0015")).unwrap();
        assert!(request::request_quote(&both, &r).is_err());
        // Other providers' links keep the plain parser's refusal of `r=`.
        assert!(GiftInvoice::parse(&format!("dash:{REGTEST_ADDR}?amount=0.1&r=https://pay.ctx.com/i/1"), network).is_err());
    }

    /// A redirect off CTX's domains is not followed, even to a server that
    /// would answer with a valid request (on 127.0.0.2 where it can be
    /// bound, as on Linux; elsewhere an unbound port there, still refused).
    #[test]
    fn a_ctx_request_redirected_off_ctxs_domains_is_not_followed() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let target = serve_on("127.0.0.2", vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        #[cfg(target_os = "linux")]
        assert!(target.is_some(), "127.0.0.2 must be bindable on Linux");
        let elsewhere = target.as_ref().map_or_else(|| "http://127.0.0.2:9".to_owned(), |(base, _)| base.clone());
        let (pr_base, _) = serve(vec![Answer {
            content_type: "text/plain",
            body: Vec::new(),
            status: 302,
            location: Some(format!("{elsewhere}/pr")),
        }]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened["kind"], "failed", "{opened}");
        assert_eq!(opened["fallback"], serde_json::Value::Null);
        if let Some((_, reached)) = &target {
            assert!(reached.lock().unwrap().is_empty(), "the redirect target is never contacted");
        }
    }

    /// The public-address rule, against IANA's IPv4 and IPv6
    /// special-purpose registries (and multicast): every block refused,
    /// global unicast outside them allowed; 6to4 and NAT64 by the address
    /// inside.
    #[test]
    fn only_public_addresses_are_connected_to() {
        use crate::api::bip70::transport::is_public;
        let refused = [
            "0.0.0.0", "0.1.2.3", "10.1.2.3", "100.64.0.1", "100.127.255.254", "127.0.0.1", "169.254.169.254",
            "172.16.0.1", "172.31.255.254", "192.0.0.1", "192.0.0.9", "192.0.0.10", "192.0.0.170", "192.0.2.1",
            "192.31.196.1", "192.52.193.1", "192.88.99.1", "192.168.1.1", "192.175.48.1", "198.18.0.1",
            "198.19.255.254", "198.51.100.1", "203.0.113.1", "224.0.0.1", "239.255.255.250", "240.0.0.1",
            "255.255.255.255",
            "::", "::1", "::ffff:8.8.8.8", "::ffff:10.0.0.1", "::ffff:0:808:808", "::8.8.8.8", "64:ff9b::a00:1",
            "64:ff9b::7f00:1", "64:ff9b:1::808:808", "100::1", "100:0:0:1::1", "2001::1", "2001:0:4136:e378::1",
            "2001:1::1", "2001:2::1", "2001:3::1", "2001:4:112::1", "2001:10::1", "2001:20::1", "2001:30::1",
            "2001:1ff::1", "2001:db8::1", "2002:a00:1::1", "2002:c0a8:101::1", "2002:7f00:1::1", "3fff::1",
            "3fff:fff::1", "5f00::1", "fc00::1", "fd12::1", "fe80::1", "fec0::1", "ff02::1", "4000::1", "1fff::1",
        ];
        for ip in refused {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        let allowed = [
            "1.1.1.1", "8.8.8.8", "100.63.255.255", "100.128.0.1", "104.18.1.1", "172.15.255.255", "172.32.0.1",
            "192.0.1.1", "192.88.98.1", "198.17.255.255", "198.20.0.1", "223.255.255.254",
            "2001:200::1", "2001:4860::8888", "2606:4700::1111", "2620:4f:8000::1", "2a00:1450::1",
            "3ffe:ffff::1", "3fff:1000::1", "2002:808:808::1", "64:ff9b::808:808",
        ];
        for ip in allowed {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Resolves names under CTX's domains to loopback, a proxy's to
    /// loopback too.
    fn loopback(_: &str) -> Vec<std::net::IpAddr> {
        vec!["127.0.0.1".parse().unwrap()]
    }

    /// A listener keeping the first request line it is sent, stored before
    /// the connection closes: a client sees the close only once it is kept.
    fn watch() -> (u16, std::sync::Arc<std::sync::Mutex<Option<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let log = std::sync::Arc::clone(&seen);
        thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                *log.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(line.trim_end().to_owned());
                drop(reader);
            }
        });
        (port, seen)
    }

    /// What `watch` was sent, waited for up to `WATCHED_WITHIN`: none means
    /// nothing arrived in that time.
    fn watched(seen: &std::sync::Mutex<Option<String>>) -> Option<String> {
        let deadline = std::time::Instant::now() + WATCHED_WITHIN;
        loop {
            let line = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if line.is_some() || std::time::Instant::now() >= deadline {
                return line;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    const WATCHED_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

    /// Through the real guard (https only, CTX's domains): a CTX name that
    /// resolves to a private address is never connected to.
    #[test]
    fn a_ctx_name_resolving_to_a_private_address_is_never_connected_to() {
        use crate::api::bip70::transport::{FetchFailure, Transport};
        let (port, seen) = watch();
        let transport = Transport::guarded(dw_bip70::UrlPolicy::HttpsOnly, request::CTX_REQUEST_DOMAINS).for_tests(loopback, None);
        let url = Url::parse(&format!("https://pay.ctx.com:{port}/pr/1")).unwrap();
        let fetched = tauri::async_runtime::block_on(transport.fetch_request(&url));
        assert_eq!(fetched.unwrap_err(), FetchFailure::Unreachable);
        assert_eq!(watched(&seen), None, "nothing connects");
    }

    /// With a proxy configured, the guard goes through it as CTX's other
    /// calls do: the proxy's own name resolves (to a private address, here)
    /// and the proxy is asked for the CTX host by name.
    #[test]
    fn a_proxy_is_reached_by_its_own_name_and_asked_for_ctxs_host() {
        use crate::api::bip70::transport::Transport;
        let (port, seen) = watch();
        let proxy = Url::parse(&format!("http://proxy.test:{port}")).unwrap();
        let transport = Transport::guarded(dw_bip70::UrlPolicy::HttpsOnly, request::CTX_REQUEST_DOMAINS).for_tests(loopback, Some(proxy));
        let url = Url::parse("https://pay.ctx.com/pr/1").unwrap();
        let _ = tauri::async_runtime::block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), transport.fetch_request(&url)).await
        });
        assert_eq!(watched(&seen).as_deref(), Some("CONNECT pay.ctx.com:443 HTTP/1.1"));
    }

    /// A request paid once is not opened again (refused before anything is
    /// fetched: the order's own key is bound), and its draft cannot be sent
    /// through the plain request broadcast that skips CTX's read.
    #[test]
    fn a_paid_ctx_request_order_is_not_paid_again() {
        let pki = TestPki::new("CTX");
        let (ack_base, _) = serve(vec![Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack())]);
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, fetched) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw.clone()), Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order, order, order]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        let id = opened["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, txid) = prepare(&demo, wallet, &id);
        let plain = demo.call("bip70_broadcast", json!({ "requestId": id, "draft": draft, "prepared": prepared })).unwrap_err();
        assert_eq!(plain["code"], "uri.payment_request_changed", "{plain}");
        assert_eq!(bound(&demo, key), None, "{plain}");
        broadcast(&demo, &id, draft, prepared).unwrap();
        assert_eq!(bound(&demo, key).as_deref(), Some(txid.as_str()));
        let again = open_request(&demo, wallet).unwrap_err();
        assert_eq!(again["code"], "uri.payment_request_paid", "{again}");
        assert_eq!(fetched.lock().unwrap().len(), 1, "refused before anything is fetched");
    }

    /// Lets the order's pending `Payment` go again now.
    fn due_now(demo: &Demo, wallet: WalletId) {
        change_order(demo, wallet, |order| order.pending_payment.as_mut().unwrap().next_at = 0);
    }

    fn change_order(demo: &Demo, wallet: WalletId, change: impl FnOnce(&mut CtxStoredOrder)) {
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            change(&mut stored);
            context.save_ctx_order(&stored).await.unwrap();
        });
    }

    /// CTX never acknowledges: the payment stays sent, its `Payment` is
    /// kept with the order and posted again on later reads, each only once
    /// its interval passed, while CTX shows the order unpaid; after the last
    /// post (or once CTX gives up on the order) it says CTX was never told;
    /// once CTX shows it paid, the `Payment` is forgotten.
    #[test]
    fn an_unacknowledged_ctx_payment_is_kept_retried_and_reported() {
        let pki = TestPki::new("CTX");
        let refused = || Answer { content_type: "text/plain", body: b"down".to_vec(), status: 502, location: None };
        let (ack_base, posted) = serve((0..6).map(|_| refused()).collect());
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let link = format!("dash:?r={pr_base}/pr/1");
        let unpaid = request_order_json("unpaid", &link, "0.0015");
        let mut reads = vec![unpaid; 9];
        reads.push(request_order_json("expired", &link, "0.0015"));
        reads.push(request_order_json("paid", &link, "0.0015"));
        let (ctx, _server) = mock_ctx(reads);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        let id = opened["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, txid) = prepare(&demo, wallet, &id);
        let sent = broadcast(&demo, &id, draft, prepared).unwrap();
        assert_eq!(sent["ack"]["kind"], "notAcknowledged", "{sent}");
        assert_eq!(bound(&demo, key).as_deref(), Some(txid.as_str()), "sent, never unpaid");
        let posts = || posted.lock().unwrap().len();
        assert_eq!(posts(), 1);
        let kept = stored_order(&demo, wallet).pending_payment.expect("the Payment is kept");
        assert_eq!(kept.posts, 1);
        assert!(kept.next_at > super::super::now(), "the next post waits");
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!((posts(), details["paymentUnacknowledged"].clone()), (1, json!(false)));
        assert_eq!(details["order"]["txid"], txid.as_str());
        for post in 2..=6 {
            due_now(&demo, wallet);
            let details = details_json(&demo, wallet).unwrap();
            assert_eq!(posts(), post);
            assert_eq!(details["paymentUnacknowledged"], post == 6, "post {post}: {details}");
        }
        let bodies: Vec<Vec<u8>> = posted.lock().unwrap().iter().map(|(_, b)| b.clone()).collect();
        assert!(bodies.windows(2).all(|w| w[0] == w[1]), "the same Payment each time");
        due_now(&demo, wallet);
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!((posts(), details["paymentUnacknowledged"].clone()), (6, json!(true)), "no post past the last");
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!((posts(), details["paymentUnacknowledged"].clone()), (6, json!(true)), "{details}");
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["paymentUnacknowledged"], false, "{details}");
        assert!(stored_order(&demo, wallet).pending_payment.is_none(), "CTX shows it paid");
        assert_eq!(posts(), 6);
    }

    /// CTX acknowledges the last post while it still shows the order
    /// unpaid: told, not untold, and nothing kept.
    #[test]
    fn an_acknowledgement_on_the_last_post_is_told() {
        let pki = TestPki::new("CTX");
        let refused = || Answer { content_type: "text/plain", body: b"down".to_vec(), status: 502, location: None };
        let mut answers: Vec<Answer> = (0..5).map(|_| refused()).collect();
        answers.push(Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()));
        let (ack_base, posted) = serve(answers);
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let unpaid = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![unpaid; 7]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        let id = opened["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, _) = prepare(&demo, wallet, &id);
        broadcast(&demo, &id, draft, prepared).unwrap();
        for post in 2..=6 {
            due_now(&demo, wallet);
            let details = details_json(&demo, wallet).unwrap();
            assert_eq!(details["paymentUnacknowledged"], false, "post {post}: {details}");
        }
        assert_eq!(posted.lock().unwrap().len(), 6);
        assert!(stored_order(&demo, wallet).pending_payment.is_none());
    }

    /// A request order is never paid through the plain invoice draft.
    #[test]
    fn a_ctx_request_order_has_no_plain_draft() {
        let pki = TestPki::new("CTX");
        let (ctx, _server) = mock_ctx(vec![]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        assert!(tauri::async_runtime::block_on(ctx_draft(&state, &wallet.to_string(), ORDER.into())).is_err());
    }

    /// Opens the order's request (CTX answering `open_read` first) and
    /// prepares its payment, with `then_read` as CTX's answer at broadcast.
    fn opened_then(then_read: &'static str, link_path: &str) -> (Demo, WalletId, [u8; 32], String, u64, u64) {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let open_read = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let then_read = then_read.replace("{PR}", &format!("{pr_base}{link_path}")).leak();
        let (ctx, _server) = mock_ctx(vec![open_read, then_read]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        let id = opened["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, _) = prepare(&demo, wallet, &id);
        (demo, wallet, key, id, draft, prepared)
    }

    /// Between the open and the broadcast CTX repriced the order, changed its
    /// card, saw it paid, named another request, or gave its link another address:
    /// nothing is sent.
    #[test]
    fn a_ctx_order_changed_after_its_request_was_opened_is_not_paid() {
        for (read, path, refusal) in [
            (r#"{"id":"order-1","status":"unpaid","paymentUrls":{"DASH.DASH":"dash:?r={PR}"},"paymentCryptoAmount":"0.002","paymentCryptoCurrency":"DASH"}"#, "/pr/1", "price"),
            (r#"{"id":"order-1","status":"unpaid","paymentUrls":{"DASH.DASH":"dash:?r={PR}"},"paymentCryptoAmount":"0.0015","paymentCryptoCurrency":"DASH","cardFiatAmount":"2.50"}"#, "/pr/1", "price"),
            (r#"{"id":"order-1","status":"paid","paymentUrls":{"DASH.DASH":"dash:?r={PR}"},"paymentCryptoAmount":"0.0015","paymentCryptoCurrency":"DASH"}"#, "/pr/1", "no longer awaiting payment"),
            (r#"{"id":"order-1","status":"unpaid","paymentUrls":{"DASH.DASH":"dash:?r={PR}"},"paymentCryptoAmount":"0.0015","paymentCryptoCurrency":"DASH"}"#, "/pr/2", "payment request"),
            (r#"{"id":"order-1","status":"unpaid","paymentUrls":{"DASH.DASH":"dash:yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A?r={PR}"},"paymentCryptoAmount":"0.0015","paymentCryptoCurrency":"DASH"}"#, "/pr/1", "payment request"),
        ] {
            let (demo, _, key, id, draft, prepared) = opened_then(read, path);
            let refused = broadcast(&demo, &id, draft, prepared).unwrap_err();
            assert!(refused["message"].as_str().unwrap().contains(refusal), "{refusal}: {refused}");
            assert_eq!(bound(&demo, key), None);
        }
    }

    /// The order's quote window closed after the request was opened.
    #[test]
    fn a_ctx_request_past_the_quote_window_is_not_sent() {
        let read = r#"{"id":"order-1","status":"unpaid","paymentUrls":{"DASH.DASH":"dash:?r={PR}"},"paymentCryptoAmount":"0.0015","paymentCryptoCurrency":"DASH"}"#;
        let (demo, _, key, id, draft, prepared) = opened_then(read, "/pr/1");
        demo.state().gift_cards.forget_quote(&key);
        let refused = broadcast(&demo, &id, draft, prepared).unwrap_err();
        assert!(refused["message"].as_str().unwrap().contains("quote expired"), "{refused}");
        assert_eq!(bound(&demo, key), None);
    }

    /// A request whose payment URL is off CTX's domains is not opened.
    #[test]
    fn a_ctx_request_telling_another_host_is_refused() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some("https://pay.example/ack"));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened, json!({ "kind": "failed", "reason": { "kind": "insecureUrl" }, "fallback": null }));
    }

    /// A read of an order stored without a payment step adopts CTX's
    /// request; a repriced one reads as changed, one off CTX's domains as
    /// one this wallet can't pay.
    #[test]
    fn a_ctx_order_read_adopts_checks_and_explains_its_request() {
        let pki = TestPki::new("CTX");
        let ok_link = "dash:?r=http://127.0.0.1:9/pr/1";
        let (ctx, _server) = mock_ctx(vec![
            request_order_json("unpaid", ok_link, "0.0015"),
            request_order_json("unpaid", ok_link, "0.002"),
            request_order_json("unpaid", "dash:?r=https://pay.example/pr/1", "0.0015"),
        ]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.view.request = None;
            context.save_ctx_order(&stored).await.unwrap();
        });
        let adopted = details_json(&demo, wallet).unwrap();
        assert_eq!(adopted["order"]["request"], json!({ "duffs": PRICE, "host": "127.0.0.1" }), "{adopted}");
        assert_eq!(adopted["invoiceVerifiable"], true);
        assert_eq!(stored_order(&demo, wallet).view.request.map(|r| r.duffs), Some(PRICE), "kept");
        let repriced = details_json(&demo, wallet).unwrap();
        assert_eq!((repriced["invoiceVerifiable"].clone(), repriced["invoiceProblem"].clone()), (json!(false), json!("changed")));
        let elsewhere = details_json(&demo, wallet).unwrap();
        assert_eq!(elsewhere["invoiceProblem"], "unreadable", "{elsewhere}");
    }

    /// A purchase CTX answers with a request keeps the order's DASH price.
    #[test]
    fn a_ctx_purchase_answered_with_a_request_keeps_its_price() {
        let pki = TestPki::new("CTX");
        let (ctx, _server) = mock_ctx(vec![request_order_json("unpaid", "dash:?r=http://127.0.0.1:9/pr/1", "0.0015")]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        let order = tauri::async_runtime::block_on(ctx_purchase(&state, &wallet.to_string(), "merchant-1".into(), 2500)).unwrap();
        assert_eq!(order.request, Some(super::super::CtxPaymentRequest { duffs: PRICE, host: "127.0.0.1".into() }));
        assert!(order.invoice.is_none());
        assert_eq!(stored_order(&demo, wallet).view.request.map(|r| r.duffs), Some(PRICE));
    }

    /// An order for another amount than the one asked for is not kept, so
    /// nothing can pay it.
    #[test]
    fn a_ctx_purchase_for_another_amount_is_refused_and_not_kept() {
        let pki = TestPki::new("CTX");
        let answer = |id: &str, card: &str, paid: &str| -> &'static str {
            json!({
                "id": id, "status": "unpaid", "paymentUrls": { "DASH.DASH": "dash:?r=http://127.0.0.1:9/pr/1" },
                "paymentCryptoAmount": "0.0015", "paymentCryptoCurrency": "DASH",
                "cardFiatAmount": card, "paymentFiatAmount": paid,
            })
            .to_string()
            .leak()
        };
        let (ctx, _server) = mock_ctx(vec![answer("dearer", "25.00", "250.00"), answer("smaller", "2.50", "2.50"), answer("discounted", "25.00", "23.75")]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        let buy = || tauri::async_runtime::block_on(ctx_purchase(&state, &wallet.to_string(), "merchant-1".into(), 2500));
        for _ in 0..2 {
            assert_eq!(buy().err().unwrap().message, "CTX returned an order that differs from the one asked for.");
        }
        assert_eq!(buy().unwrap().cents, Some(2500));
        let kept = tauri::async_runtime::block_on(async {
            CtxContext::open_wallet(&state, wallet).await.unwrap().read_ctx_orders().await.unwrap()
        });
        let ids: Vec<&str> = kept.iter().map(|o| o.view.id.as_str()).collect();
        assert!(ids.contains(&"discounted") && !ids.contains(&"dearer") && !ids.contains(&"smaller"), "{ids:?}");
    }

    #[test]
    fn ctx_request_pay_honors_settings_override() {
        let demo = crate::ipc_tests::Demo::new();
        let state = demo.state();
        assert!(request::requests(&state, &DashNetwork::Mainnet).paid);
        assert!(request::requests(&state, &DashNetwork::Testnet).paid);

        let mut ui = settings::read(&state.data_root);
        ui.experimental_overrides.insert(
            "mainnet".into(),
            std::collections::BTreeMap::from([("ctxRequestPay".into(), false)]),
        );
        ui.experimental_overrides.insert(
            "testnet".into(),
            std::collections::BTreeMap::from([("ctxRequestPay".into(), false)]),
        );
        settings::write(&state.data_root, &ui).unwrap();

        assert!(!request::requests(&state, &DashNetwork::Mainnet).paid);
        assert!(!request::requests(&state, &DashNetwork::Testnet).paid);
    }

    /// Turned off in Settings: a request order reads as one this wallet can't
    /// pay, is not opened, a purchase keeps no request, and nothing is fetched
    /// from the request's host.
    #[test]
    fn with_ctx_requests_off_nothing_is_fetched_and_the_order_reads_unpayable() {
        let pki = TestPki::new("CTX");
        let (pr_base, fetched) = serve(vec![]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order, order, order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        let mut ui = settings::read(&state.data_root);
        ui.experimental_overrides.insert(
            "regtest".into(),
            std::collections::BTreeMap::from([("ctxRequestPay".into(), false)]),
        );
        settings::write(&state.data_root, &ui).unwrap();
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["invoiceVerifiable"], false, "{details}");
        assert_eq!(details["invoiceProblem"], "unreadable", "{details}");
        let refused = open_request(&demo, wallet).unwrap_err();
        assert!(refused["message"].as_str().unwrap().contains("payable invoice"), "{refused}");
        let bought = tauri::async_runtime::block_on(ctx_purchase(&state, &wallet.to_string(), "merchant-1".into(), 2500)).unwrap();
        assert!(bought.request.is_none() && bought.invoice.is_none());
        assert!(fetched.lock().unwrap().is_empty());
    }
    /// CTX answered for the request over `PROVIDER_FRESH` ago: before
    /// signing, the order is read again (unpaid, same price, the same
    /// request link); the request itself is not fetched again. CTX out of
    /// reach, repriced or naming another request: nothing is signed.
    #[test]
    fn a_ctx_order_is_read_again_before_signing_once_ctx_answered_long_ago() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        for (case, then, refusal) in [
            ("CTX out of reach", None, Some("Can't reach CTX. Nothing was paid.")),
            ("another request", Some(("", "/pr/2", "0.0015")), Some("payment request")),
            ("another address", Some(("yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A", "/pr/1", "0.0015")), Some("payment request")),
            ("repriced", Some(("", "/pr/1", "0.002")), Some("price")),
            ("worth far more than the card", Some(("", "/pr/1", "0.0015")), Some("far more DASH")),
            ("the same order", Some(("", "/pr/1", "0.0015")), None),
        ] {
            let (pr_base, fetched) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw.clone())]);
            let mut reads = vec![request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015")];
            if let Some((address, path, price)) = then {
                reads.push(request_order_json("unpaid", &format!("dash:{address}?r={pr_base}{path}"), price));
            }
            let (ctx, _server) = mock_ctx(reads);
            let (demo, wallet, _) = request_wallet(ctx, &pki);
            let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
            demo.state().bip70.answered_for_tests(&id, crate::api::bip70::PROVIDER_FRESH + std::time::Duration::from_secs(1));
            // The wallet's own price arrives after the request was opened.
            demo.state().gift_cards.price_dash("USD", if case.starts_with("worth") { 40_000.0 } else { 30_000.0 });
            match (try_prepare(&demo, wallet, &id), refusal) {
                (Err(e), Some(refusal)) => assert!(e["message"].as_str().unwrap().contains(refusal), "{case}: {e}"),
                (Ok(_), None) => {}
                (other, _) => panic!("{case}: {other:?}"),
            }
            assert_eq!(fetched.lock().unwrap().len(), 1, "{case}: the request is fetched once");
        }
    }

    /// The request shown expired before it is signed: refused, and the
    /// order needs a new price.
    #[test]
    fn a_ctx_request_past_its_expiry_is_not_signed() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
        let draft = demo.ok("bip70_draft", json!({ "walletId": wallet.to_string(), "requestId": id })).as_u64().unwrap();
        let state = demo.state();
        state.bip70.clock_ahead_for_tests(601);
        let refused = tauri::async_runtime::block_on(super::super::check_before_prepare(&state, draft)).unwrap_err();
        assert_eq!(refused.code_str(), "uri.payment_request_expired", "{}", refused.message);
        assert_eq!(bound(&demo, key), None);
    }

    /// The `Payment` is kept with the order before the broadcast: one whose
    /// outcome is unknown keeps it (the engine keeps the transaction's
    /// record; later reads post it); one refused before it left drops it.
    /// Neither posts.
    #[test]
    fn a_ctx_payment_is_kept_before_its_broadcast() {
        for maybe_sent in [true, false] {
            let pki = TestPki::new("CTX");
            let (ack_base, posted) = serve(vec![]);
            let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
            let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
            let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
            let (ctx, _server) = mock_ctx(vec![order, order]);
            let (demo, wallet, key) = request_wallet(ctx, &pki);
            let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
            let (draft, prepared, txid) = prepare(&demo, wallet, &id);
            dw_engine::test_support::fail_broadcasts(&demo.state().sends.draft(draft).unwrap(), maybe_sent);
            assert!(broadcast(&demo, &id, draft, prepared).is_err());
            let kept = stored_order(&demo, wallet).pending_payment.map(|p| (p.txid, p.posts));
            match maybe_sent {
                true => {
                    assert_eq!(bound(&demo, key).as_deref(), Some(txid.as_str()));
                    assert_eq!(kept, Some((txid, 0)), "kept for later posts");
                    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
                    assert_eq!(dw_engine::test_support::route_settings(&session, wallet), 0, "no two-step payment");
                }
                false => {
                    assert_eq!(bound(&demo, key), None);
                    assert_eq!(kept, None, "nothing left: nothing kept");
                }
            }
            assert!(posted.lock().unwrap().is_empty());
        }
    }

    /// Opens and prepares the order's request, then broadcasts it with
    /// the hand-off stopped for good (`before_mark`: before the engine's
    /// mark, else after it) and the call dropped, as when the app stops.
    /// CTX answers `reads` (the open and the broadcast first); the request
    /// is served `fetches` times; Payments post to the returned log.
    fn stopped_mid_broadcast(before_mark: bool, reads: usize, fetches: usize) -> (Demo, WalletId, [u8; 32], String, Seen) {
        let pki = TestPki::new("CTX");
        let (ack_base, posted) = serve(vec![]);
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve((0..fetches).map(|_| Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw.clone())).collect());
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order; reads]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, txid) = prepare(&demo, wallet, &id);
        let stopped = {
            let state = demo.state();
            dw_engine::test_support::hang_broadcasts(&state.sends.draft(draft).unwrap(), before_mark);
            tauri::async_runtime::block_on(async {
                let send = ctx_request_broadcast(&state, ORDER.into(), id, draft, prepared);
                tokio::time::timeout(std::time::Duration::from_secs(3), send).await
            })
        };
        assert!(stopped.is_err(), "still broadcasting when the app stops");
        (demo, wallet, key, txid, posted)
    }

    /// The app stops after the engine's mark, at the hand-off: the
    /// `Payment` is already kept for the recorded transaction. Read again,
    /// the order is sent (maybe on the network): never offered for payment.
    #[test]
    fn a_ctx_payment_is_kept_when_the_app_stops_mid_hand_off() {
        let (demo, wallet, key, txid, _) = stopped_mid_broadcast(false, 3, 1);
        assert_eq!(bound(&demo, key).as_deref(), Some(txid.as_str()));
        let kept = stored_order(&demo, wallet).pending_payment.map(|p| p.txid);
        assert_eq!(kept.as_deref(), Some(txid.as_str()));
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["order"]["txid"], txid.as_str(), "{details}");
        assert_eq!(open_request(&demo, wallet).unwrap_err()["code"], "uri.payment_request_paid");
    }

    /// The app stops after the `Payment` was kept and before the engine's
    /// mark: nothing was handed off. Read again, the kept `Payment` is
    /// dropped (never posted) and the order is payable as before.
    #[test]
    fn a_payment_kept_before_the_mark_never_left_and_is_dropped() {
        let (demo, wallet, key, txid, posted) = stopped_mid_broadcast(true, 4, 2);
        assert_eq!(bound(&demo, key), None, "no mark");
        let kept = stored_order(&demo, wallet).pending_payment.map(|p| p.txid);
        assert_eq!(kept.as_deref(), Some(txid.as_str()), "kept before the mark");
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["order"]["txid"], serde_json::Value::Null, "{details}");
        assert_eq!(details["order"]["paymentUnknown"], false);
        assert_eq!(details["invoiceVerifiable"], true);
        assert!(stored_order(&demo, wallet).pending_payment.is_none(), "dropped");
        let state = demo.state();
        let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(!orders[0].payment_unknown);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened["kind"], "ready", "payable again: {opened}");
        assert!(posted.lock().unwrap().is_empty());
    }

    /// A `Payment` kept for an order with no mark, written by an earlier
    /// run, is dropped on the order list's read too.
    #[test]
    fn the_order_list_drops_a_payment_that_never_left() {
        let pki = TestPki::new("CTX");
        let (ack_base, posted) = serve(vec![]);
        let (ctx, _server) = mock_ctx(vec![]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.pending_payment = Some(request::PendingPayment {
                url: format!("{ack_base}/ack"),
                body: "00".into(),
                txid: PAID_TXID.into(),
                posts: 0,
                next_at: 0,
            });
            context.save_ctx_order(&stored).await.unwrap();
        });
        let orders = tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(!orders[0].payment_unknown && orders[0].txid.is_none());
        assert!(stored_order(&demo, wallet).pending_payment.is_none());
        tauri::async_runtime::block_on(ctx_delete_order(&state, &wallet.to_string(), ORDER.into())).unwrap();
        assert!(posted.lock().unwrap().is_empty());
    }

    /// A kept `Payment` whose transaction is not the one the engine recorded
    /// for the order is never posted.
    #[test]
    fn a_kept_payment_for_another_transaction_is_never_posted() {
        let pki = TestPki::new("CTX");
        let (ack_base, posted) = serve(vec![Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack())]);
        let order = request_order_json("unpaid", "dash:?r=http://127.0.0.1:9/pr/1", "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, key) = request_wallet(ctx, &pki);
        record_payment(&demo, key);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.pending_payment = Some(request::PendingPayment {
                url: format!("{ack_base}/ack"),
                body: "00".into(),
                txid: "cd".repeat(32),
                posts: 0,
                next_at: 0,
            });
            context.save_ctx_order(&stored).await.unwrap();
        });
        let details = details_json(&demo, wallet).unwrap();
        assert_eq!(details["order"]["txid"], PAID_TXID);
        tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert!(posted.lock().unwrap().is_empty());
    }

    /// The request was already paid through Send (under the request's own
    /// key): the order does not open it.
    #[test]
    fn a_request_paid_through_send_is_not_opened_for_its_order() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw.clone())]);
        let url = format!("{pr_base}/pr/1");
        let order = request_order_json("unpaid", &format!("dash:?r={url}"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        let own_key = state.bip70.verify(&raw, dashcore::Network::Regtest).unwrap().order_key(&url);
        let (session, _) = tauri::async_runtime::block_on(state.session_and_epoch()).unwrap();
        dw_engine::test_support::bind_invoice_payment(&session, own_key, PAID_TXID);
        let refused = open_request(&demo, wallet).unwrap_err();
        assert_eq!(refused["code"], "uri.payment_request_paid", "{refused}");
    }

    /// A request fetch that stalls holds no lock: another read of the order
    /// returns meanwhile.
    #[test]
    fn a_ctx_read_returns_while_a_request_fetch_stalls() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let pki = TestPki::new("CTX");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pr_base = format!("http://{}", listener.local_addr().unwrap());
        let accepted = std::sync::Arc::new(AtomicBool::new(false));
        let (release, released) = std::sync::mpsc::channel::<()>();
        let stalled = std::sync::Arc::clone(&accepted);
        thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                stalled.store(true, Ordering::SeqCst);
                let _ = released.recv();
                drop(stream);
            }
        });
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order, order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let state = demo.state();
        let id = wallet.to_string();
        let (opened, read) = tauri::async_runtime::block_on(async {
            let open = ctx_open_request(&state, &id, ORDER.into());
            let probe = async {
                for _ in 0..500 {
                    if accepted.load(Ordering::SeqCst) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                let read = tokio::time::timeout(std::time::Duration::from_secs(5), ctx_order_details(&state, &id, ORDER.into())).await;
                release.send(()).unwrap();
                read
            };
            tokio::join!(open, probe)
        });
        assert!(accepted.load(Ordering::SeqCst), "the fetch reached the request host");
        assert!(matches!(read, Ok(Ok(_))), "the read returned while the fetch stalled");
        assert!(
            matches!(opened, Ok(crate::api::bip70::Bip70Open::Failed { reason: crate::api::bip70::Bip70Failure::FetchFailed, .. })),
            "{opened:?}"
        );
    }

    fn post_due(demo: &Demo, wallet: WalletId) -> CtxPaymentRetry {
        tauri::async_runtime::block_on(ctx_post_due(&demo.state(), &wallet.to_string())).unwrap()
    }

    fn keep_payment(demo: &Demo, wallet: WalletId, url: &str, posts: u32, next_at: u64) {
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.pending_payment = Some(request::PendingPayment {
                url: url.into(),
                body: "00".into(),
                txid: PAID_TXID.into(),
                posts,
                next_at,
            });
            context.save_ctx_order(&stored).await.unwrap();
        });
    }

    /// A `Payment` CTX did not acknowledge is posted again once due by the
    /// wallet's retry, with no order list read (the list does not post):
    /// before that the retry only says when it is due.
    #[test]
    fn a_payment_due_later_is_posted_by_the_retry_not_the_order_list() {
        let pki = TestPki::new("CTX");
        let refused = || Answer { content_type: "text/plain", body: b"down".to_vec(), status: 502, location: None };
        let (ack_base, posted) = serve(vec![refused(), Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack())]);
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, server) = mock_ctx(vec![order, order, order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, _) = prepare(&demo, wallet, &id);
        broadcast(&demo, &id, draft, prepared).unwrap();
        let state = demo.state();
        let kept = stored_order(&demo, wallet).pending_payment.unwrap();
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::new(0, Some(kept.next_at), false), "not due yet");
        due_now(&demo, wallet);
        tauri::async_runtime::block_on(ctx_orders(&state, &wallet.to_string())).unwrap();
        assert_eq!(posted.lock().unwrap().len(), 1, "the order list does not post");
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::new(1, None, false));
        assert_eq!(posted.lock().unwrap().len(), 2);
        assert!(stored_order(&demo, wallet).pending_payment.is_none(), "acknowledged");
        assert_eq!(server.join().unwrap().len(), 3, "the order read once for the retry");
    }

    /// An order paid through its request that CTX did not acknowledge, with the wallet open
    /// again and its sync running; what CTX was sent, and the payment's id. `next` is CTX's
    /// answer to the next post, a second after it.
    fn unacknowledged(next: Answer) -> (Demo, WalletId, Seen, String) {
        unacknowledged_then(std::time::Duration::from_secs(1), next)
    }

    /// [`unacknowledged`], with CTX's next answer `after` that long.
    fn unacknowledged_then(after: std::time::Duration, next: Answer) -> (Demo, WalletId, Seen, String) {
        let pki = TestPki::new("CTX");
        let now = std::time::Duration::ZERO;
        let (ack_base, posted) = serve_after("127.0.0.1", vec![(now, not_acknowledged()), (after, next)]).unwrap();
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(&format!("{ack_base}/ack")));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order; 6]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
        let (draft, prepared, txid) = prepare(&demo, wallet, &id);
        broadcast(&demo, &id, draft, prepared).unwrap();
        assert_eq!(posted.lock().unwrap().len(), 1);
        opened_again(&demo);
        (demo, wallet, posted, txid)
    }

    fn not_acknowledged() -> Answer {
        Answer { content_type: "text/plain", body: b"down".to_vec(), status: 502, location: None }
    }

    fn opened_again(demo: &Demo) {
        demo.ok("close_network", json!({}));
        demo.open();
        demo.ok("start_spv", json!({}));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while demo.ok("spv_state", json!({})) != "running" {
            assert!(std::time::Instant::now() < until, "the sync doesn't run");
            thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Abandons `txid` once the sync runs.
    fn abandon(demo: &Demo, wallet: WalletId, txid: &str) -> Result<serde_json::Value, serde_json::Value> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let done = demo.call("abandon_transaction", json!({ "walletId": wallet.to_string(), "txid": txid }));
            let starts = done.as_ref().is_err_and(|e| e["code"] == "spv_not_running");
            if !starts || std::time::Instant::now() > until {
                return done;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn is_abandoned(demo: &Demo, wallet: WalletId, txid: &str) -> bool {
        let extras = demo.ok("tx_detail_extras", json!({ "walletId": wallet.to_string(), "txid": txid }));
        extras["abandoned"].as_bool().unwrap()
    }

    /// The network locks the abandoned payment `raw`, which Activity then shows.
    fn the_network_has(demo: &Demo, wallet: WalletId, txid: &str, raw: &[u8]) {
        let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
        tauri::async_runtime::block_on(dw_engine::test_support::see_locked(&session, raw)).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while is_abandoned(demo, wallet, txid) {
            assert!(std::time::Instant::now() < until, "the payment stays abandoned");
            thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Once the payment is abandoned its `Payment` is posted no more, also after a restart.
    #[test]
    fn an_abandoned_payment_is_posted_no_more() {
        for again in [false, true] {
            let (demo, wallet, posted, txid) = unacknowledged(Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()));
            abandon(&demo, wallet, &txid).unwrap();
            if again {
                opened_again(&demo);
            }
            due_now(&demo, wallet);
            change_order(&demo, wallet, |order| order.created_at = now());
            let kept = stored_order(&demo, wallet).pending_payment;
            let looks_again = post_due(&demo, wallet);
            assert_eq!((looks_again.handled, looks_again.failed), (0, false), "again {again}");
            assert!(looks_again.next_at.unwrap() > now(), "again {again}");
            change_order(&demo, wallet, |order| order.created_at = now() - request::LOOK_FOR);
            assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default(), "again {again}");
            let details = details_json(&demo, wallet).unwrap();
            assert_eq!(details["order"]["txid"], json!(txid), "{details}");
            assert_eq!(posted.lock().unwrap().len(), 1, "again {again}");
            assert_eq!(stored_order(&demo, wallet).pending_payment, kept, "no post is counted, again {again}");
            assert!(is_abandoned(&demo, wallet, &txid), "again {again}");
        }
    }

    /// A payment abandoned while its order is being saved for the next post, however long that
    /// takes, is not posted; its order stays as it was, or has one post less where that can't
    /// be saved. Once the network has the payment all the same, it is posted.
    #[test]
    fn a_payment_abandoned_while_its_order_is_saved_is_not_posted() {
        for taken_back in [true, false] {
            let (demo, wallet, posted, txid) = unacknowledged(Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()));
            let demo: &'static Demo = Box::leak(Box::new(demo));
            due_now(demo, wallet);
            let kept = stored_order(demo, wallet).pending_payment.unwrap();
            let shared: &'static crate::state::AppState = demo.state().inner();
            let saves = std::sync::Arc::new(tokio::sync::Barrier::new(2));
            *shared.gift_cards.ctx_save_waits.lock().unwrap() = Some(std::sync::Arc::clone(&saves));
            let post = thread::spawn(move || tauri::async_runtime::block_on(request::post_pending(shared, &wallet.to_string(), ORDER)));
            let save_waits = || {
                let waited = async { tokio::time::timeout(std::time::Duration::from_secs(30), saves.wait()).await };
                tauri::async_runtime::block_on(waited).expect("the order is saved");
            };
            save_waits();
            let detail = demo.ok("tx_detail", json!({ "walletId": wallet.to_string(), "txid": txid }));
            abandon(demo, wallet, &txid).unwrap();
            shared.gift_cards.ctx_saves_fail.store(!taken_back, std::sync::atomic::Ordering::SeqCst);
            save_waits();
            assert!(post.join().unwrap().is_none(), "taken back {taken_back}");
            shared.gift_cards.ctx_saves_fail.store(false, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(posted.lock().unwrap().len(), 1, "taken back {taken_back}");
            assert!(is_abandoned(demo, wallet, &txid));
            let now_kept = stored_order(demo, wallet).pending_payment.unwrap();
            assert_eq!(now_kept == kept, taken_back, "{now_kept:?}");
            assert_eq!(now_kept.posts, kept.posts + u32::from(!taken_back));

            let raw = hex::decode(detail["rawHex"].as_str().unwrap()).unwrap();
            the_network_has(demo, wallet, &txid, &raw);
            due_now(demo, wallet);
            assert_eq!(post_due(demo, wallet), CtxPaymentRetry::new(1, None, false), "taken back {taken_back}");
            assert_eq!(posted.lock().unwrap().len(), 2, "taken back {taken_back}");
            assert!(stored_order(demo, wallet).pending_payment.is_none(), "acknowledged");
        }
    }

    /// An abandoned payment the network has all the same gets one more post where all were made.
    #[test]
    fn a_payment_the_network_has_after_its_last_post_gets_one_more() {
        for acknowledged in [true, false] {
            let next = if acknowledged { Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()) } else { not_acknowledged() };
            let (demo, wallet, posted, txid) = unacknowledged(next);
            change_order(&demo, wallet, |order| order.pending_payment.as_mut().unwrap().posts = request::MAX_POSTS);
            due_now(&demo, wallet);
            assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default(), "all were made");
            let detail = demo.ok("tx_detail", json!({ "walletId": wallet.to_string(), "txid": txid }));
            let raw = hex::decode(detail["rawHex"].as_str().unwrap()).unwrap();
            abandon(&demo, wallet, &txid).unwrap();
            assert_eq!(post_due(&demo, wallet).handled, 0);
            the_network_has(&demo, wallet, &txid, &raw);
            assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::new(1, None, false), "acknowledged {acknowledged}");
            for again in [false, true] {
                if again {
                    opened_again(&demo);
                }
                if !acknowledged {
                    due_now(&demo, wallet);
                }
                assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default(), "acknowledged {acknowledged}, again {again}");
            }
            assert_eq!(posted.lock().unwrap().len(), 2, "acknowledged {acknowledged}");
            assert_eq!(stored_order(&demo, wallet).pending_payment.is_none(), acknowledged);
        }
    }

    /// The retry and two reads of the order at once make one post of it.
    #[test]
    fn a_payment_the_network_has_is_posted_once_by_all_at_once() {
        let (demo, wallet, posted, txid) = unacknowledged(not_acknowledged());
        let demo: &'static Demo = Box::leak(Box::new(demo));
        let detail = demo.ok("tx_detail", json!({ "walletId": wallet.to_string(), "txid": txid }));
        let raw = hex::decode(detail["rawHex"].as_str().unwrap()).unwrap();
        abandon(demo, wallet, &txid).unwrap();
        the_network_has(demo, wallet, &txid, &raw);
        change_order(demo, wallet, |order| order.pending_payment.as_mut().unwrap().posts = request::MAX_POSTS);
        due_now(demo, wallet);
        let shared: &'static crate::state::AppState = demo.state().inner();
        let read = move || tauri::async_runtime::block_on(ctx_order_details(shared, &wallet.to_string(), ORDER.into())).unwrap();
        let reads = [(); 2].map(|()| thread::spawn(read));
        let retry = thread::spawn(move || tauri::async_runtime::block_on(ctx_post_due(shared, &wallet.to_string())).unwrap());
        retry.join().unwrap();
        for read in reads {
            read.join().unwrap();
        }
        assert_eq!(posted.lock().unwrap().len(), 2);
        assert_eq!(stored_order(demo, wallet).pending_payment.unwrap().posts, request::MAX_POSTS + 1);
    }

    /// Abandon while a post is under way waits for CTX's answer: a payment CTX acknowledges then
    /// stays, one it does not is abandoned.
    #[test]
    fn an_abandon_beside_a_post_follows_ctxs_answer() {
        for acknowledged in [true, false] {
            let next = if acknowledged { Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()) } else { not_acknowledged() };
            let (demo, wallet, posted, txid) = unacknowledged(next);
            let demo: &'static Demo = Box::leak(Box::new(demo));
            due_now(demo, wallet);
            let shared: &'static crate::state::AppState = demo.state().inner();
            let post = thread::spawn(move || tauri::async_runtime::block_on(ctx_post_due(shared, &wallet.to_string())).unwrap());
            let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while posted.lock().unwrap().len() < 2 {
                assert!(std::time::Instant::now() < until, "CTX is not posted to");
                thread::sleep(std::time::Duration::from_millis(10));
            }
            let done = abandon(demo, wallet, &txid);
            if acknowledged {
                let refused = done.unwrap_err();
                assert_eq!(refused["data"]["refusal"], "withSeller", "{refused}");
            } else {
                done.unwrap();
            }
            post.join().unwrap();
            assert_eq!(is_abandoned(demo, wallet, &txid), !acknowledged);
            assert_eq!(stored_order(demo, wallet).pending_payment.is_none(), acknowledged);
        }
    }

    /// A post takes all its time, and the next is due meanwhile: that one waits for it, so an
    /// abandon chosen early in the first ends with one post made.
    #[test]
    fn a_post_due_beside_another_waits_for_it() {
        let never = std::time::Duration::from_secs(120);
        let (demo, wallet, posted, txid) = unacknowledged_then(never, Answer::ok(dw_bip70::ACK_MEDIA_TYPE, ack()));
        let demo: &'static Demo = Box::leak(Box::new(demo));
        due_now(demo, wallet);
        let shared: &'static crate::state::AppState = demo.state().inner();
        let post = move || tauri::async_runtime::block_on(request::post_pending(shared, &wallet.to_string(), ORDER));
        let first = thread::spawn(post);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while posted.lock().unwrap().len() < 2 {
            assert!(std::time::Instant::now() < until, "CTX is not posted to");
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let id = txid.clone();
        let abandoned = thread::spawn(move || {
            let session = tauri::async_runtime::block_on(shared.session()).unwrap();
            loop {
                let abandon = session.abandon_transaction(wallet, id.parse().unwrap());
                match tauri::async_runtime::block_on(abandon) {
                    Err(dw_engine::EngineError::SpvNotRunning) => thread::sleep(std::time::Duration::from_millis(50)),
                    done => return done.is_ok(),
                }
            }
        });
        thread::sleep(std::time::Duration::from_millis(500));
        assert!(!abandoned.is_finished(), "it waits for the first");
        due_now(demo, wallet);
        let kept = stored_order(demo, wallet).pending_payment.unwrap();
        assert!(post().is_none(), "one at a time");
        assert_eq!(stored_order(demo, wallet).pending_payment.unwrap(), kept, "no post is counted");
        assert!(!first.is_finished());
        assert!(first.join().unwrap().is_some_and(|(ack, _)| matches!(ack, crate::api::bip70::Bip70Ack::NotAcknowledged)));
        assert!(abandoned.join().unwrap());
        assert!(is_abandoned(demo, wallet, &txid));
        assert!(post().is_none(), "abandoned");
        assert_eq!(posted.lock().unwrap().len(), 2, "the first payment's and one more");
    }

    /// Counts the lookups of the CTX API's test name, answering loopback.
    #[derive(Default)]
    struct CountedLookups(std::sync::atomic::AtomicUsize);

    impl reqwest::dns::Resolve for CountedLookups {
        fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                let loopback = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
                Ok(Box::new(std::iter::once(loopback)) as reqwest::dns::Addrs)
            })
        }
    }

    /// With no kept `Payment` due, the wallet's retry contacts nothing: no
    /// lookup of CTX's API name, no connection to it (not for a sign-in
    /// refresh either), nothing to a payment URL. Once one is due, the same
    /// observers see CTX's API asked.
    #[test]
    fn unlock_contacts_nothing_unless_a_payment_is_due() {
        let (ctx_port, ctx_seen) = watch();
        let lookups = std::sync::Arc::new(CountedLookups::default());
        let base = Url::parse(&format!("http://ctx-api.test:{ctx_port}/")).unwrap();
        let (demo, wallet, key) = ctx_wallet_with(Ctx::at_resolving(base, std::sync::Arc::clone(&lookups)));
        let (ack_base, posted) = serve(vec![]);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let saved = context.read_session().await.unwrap().unwrap();
            context.write_session(Some(&StoredSession { access: None, ..saved })).await.unwrap();
        });
        let asked = || {
            let seen = watched(&ctx_seen);
            (lookups.0.load(std::sync::atomic::Ordering::SeqCst), seen, posted.lock().unwrap().len())
        };
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default(), "nothing kept");
        record_payment(&demo, key);
        let later = super::super::now() + 600;
        keep_payment(&demo, wallet, &format!("{ack_base}/ack"), 1, later);
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::new(0, Some(later), false), "kept, not due");
        assert_eq!(asked(), (0, None, 0), "nothing looked up or connected to");
        due_now(&demo, wallet);
        assert!(post_due(&demo, wallet).failed, "CTX's API did not answer");
        let (looked_up, seen, _) = asked();
        assert!(looked_up > 0 && seen.is_some(), "the observers see a due one's read: {looked_up} {seen:?}");
    }

    /// One retry run per wallet: a call while another runs returns at once
    /// (saying to try later), contacts nothing, and leaves the running
    /// one's claim in place.
    #[test]
    fn a_retry_while_another_runs_does_nothing() {
        let (ctx_port, ctx_seen) = watch();
        let (demo, wallet, key) = ctx_wallet(Url::parse(&format!("http://127.0.0.1:{ctx_port}/")).unwrap());
        let demo: &'static Demo = Box::leak(Box::new(demo));
        let (ack_base, posted) = serve(vec![]);
        record_payment(demo, key);
        keep_payment(demo, wallet, &format!("{ack_base}/ack"), 1, 0);
        let state = demo.state();
        let scope = tauri::async_runtime::block_on(async { CtxContext::open_wallet(&state, wallet).await.unwrap().store.scope() });
        let running = PostingRun::claim(&state, scope.clone()).unwrap();
        let (answered, answer) = std::sync::mpsc::channel();
        let again = scope.clone();
        let shared: &'static crate::state::AppState = demo.state().inner();
        thread::spawn(move || {
            let claimed = PostingRun::claim(shared, again).is_some();
            let retry = tauri::async_runtime::block_on(ctx_post_due(shared, &wallet.to_string())).unwrap();
            answered.send((claimed, retry)).unwrap();
        });
        let Ok((claimed, answer)) = answer.recv_timeout(std::time::Duration::from_secs(10)) else {
            std::mem::forget(running);
            panic!("a retry while another runs returns at once, not waiting on the running one");
        };
        assert!(!claimed, "one claim per wallet");
        assert_eq!(answer, CtxPaymentRetry::new(0, None, true));
        assert!(PostingRun::claim(&state, scope.clone()).is_none(), "the running one's claim stays");
        assert_eq!((watched(&ctx_seen), posted.lock().unwrap().len()), (None, 0));
        drop(running);
        assert!(PostingRun::claim(&state, scope).is_some(), "given up when dropped");
    }

    /// A due `Payment` the run leaves as it was is not handled, whatever left
    /// it: its claim not kept (the wallet cannot save), a status CTX gives that
    /// the wallet does not read, or an order read that fails (as one of the
    /// engine's would). Nothing is posted, it stays due, and the run reports a
    /// failure so the caller backs off instead of refreshing the list again.
    #[test]
    fn a_retry_that_changes_nothing_is_not_handled() {
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let unmapped = json!({ "id": ORDER, "status": "on_hold", "paymentUrls": { "DASH.DASH": uri } }).to_string();
        for case in ["claim not kept", "status the wallet does not read", "order read fails", "post stops early"] {
            let ctx = match case {
                "claim not kept" => mock_ctx(vec![order_json("unpaid", &uri).leak()]).0,
                "status the wallet does not read" => mock_ctx(vec![unmapped.clone().leak()]).0,
                "post stops early" => mock_ctx(vec![order_json("unpaid", &uri).leak()]).0,
                _ => {
                    let refused = Answer { content_type: "application/json", body: br#"{"message":"down"}"#.to_vec(), status: 500, location: None };
                    Url::parse(&format!("{}/", serve(vec![refused]).0)).unwrap()
                }
            };
            let (demo, wallet, key) = ctx_wallet(ctx);
            let (ack_base, posted) = serve(vec![]);
            record_payment(&demo, key);
            keep_payment(&demo, wallet, &format!("{ack_base}/ack"), 1, 0);
            let state = demo.state();
            if case == "post stops early" {
                tauri::async_runtime::block_on(async {
                    let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
                    let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
                    stored.pending_payment.as_mut().unwrap().txid = "cd".repeat(32);
                    context.save_ctx_order(&stored).await.unwrap();
                });
            }
            state.gift_cards.ctx_saves_fail.store(case == "claim not kept", std::sync::atomic::Ordering::SeqCst);
            let retry = post_due(&demo, wallet);
            state.gift_cards.ctx_saves_fail.store(false, std::sync::atomic::Ordering::SeqCst);
            assert_eq!((retry.handled, retry.failed), (0, true), "{case}: {retry:?}");
            assert!(request::due(&stored_order(&demo, wallet).pending_payment.unwrap()), "{case}: still due");
            assert_eq!(posted.lock().unwrap().len(), 0, "{case}: nothing posted");
        }
    }

    /// Signed in to CTX as another account than the one that made the order,
    /// its due `Payment` waits: nothing is read or posted under the other
    /// account, and the retry does not wait for it.
    #[test]
    fn a_retry_posts_only_for_the_account_signed_in() {
        let (ctx_port, ctx_seen) = watch();
        let (demo, wallet, key) = ctx_wallet(Url::parse(&format!("http://127.0.0.1:{ctx_port}/")).unwrap());
        let (ack_base, posted) = serve(vec![]);
        record_payment(&demo, key);
        keep_payment(&demo, wallet, &format!("{ack_base}/ack"), 1, 0);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let saved = context.read_session().await.unwrap().unwrap();
            context.write_session(Some(&StoredSession { email: "other@example.invalid".into(), ..saved })).await.unwrap();
        });
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default());
        assert_eq!((watched(&ctx_seen), posted.lock().unwrap().len()), (None, 0), "nothing under another account");
        assert!(request::due(&stored_order(&demo, wallet).pending_payment.unwrap()), "kept for its own account");
    }

    /// A retry while another one waits on CTX (its order read stalled, the
    /// CTX lock held) returns at once instead of queueing behind it.
    #[test]
    fn a_retry_while_another_waits_on_ctx_returns_at_once() {
        let stall = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", stall.local_addr().unwrap())).unwrap();
        let (accepted, reading) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            if let Ok((stream, _)) = stall.accept() {
                accepted.send(()).unwrap();
                let _ = released.recv();
                drop(stream);
            }
        });
        let (demo, wallet, key) = ctx_wallet(base);
        let demo: &'static Demo = Box::leak(Box::new(demo));
        let (ack_base, _) = serve(vec![]);
        record_payment(demo, key);
        keep_payment(demo, wallet, &format!("{ack_base}/ack"), 1, 0);
        let shared: &'static crate::state::AppState = demo.state().inner();
        let first = thread::spawn(move || tauri::async_runtime::block_on(ctx_post_due(shared, &wallet.to_string())).unwrap());
        reading.recv_timeout(std::time::Duration::from_secs(10)).expect("the first retry reads the order from CTX");
        let (answered, answer) = std::sync::mpsc::channel();
        thread::spawn(move || answered.send(tauri::async_runtime::block_on(ctx_post_due(shared, &wallet.to_string())).unwrap()).unwrap());
        let second = answer.recv_timeout(std::time::Duration::from_secs(5));
        release.send(()).unwrap();
        let second = second.expect("a retry while another waits on CTX returns at once");
        assert_eq!(second, CtxPaymentRetry::new(0, None, true));
        assert!(first.join().unwrap().failed, "the first one's read was cut off");
    }

    /// A post is claimed and counted before it is sent: one cut short (the
    /// caller gave up on it) is not due again until its interval passed.
    #[test]
    fn a_post_cut_short_still_counts() {
        let (demo, wallet, key) = ctx_wallet(Url::parse("http://127.0.0.1:9/").unwrap());
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        record_payment(&demo, key);
        keep_payment(&demo, wallet, &format!("http://{}/ack", silent.local_addr().unwrap()), 1, 0);
        let state = demo.state();
        state.bip70.trust_for_tests(vec![TestPki::new("CTX").root_der().to_vec()]);
        let wallet_id = wallet.to_string();
        let cut = tauri::async_runtime::block_on(async {
            tokio::time::timeout(std::time::Duration::from_millis(500), request::post_pending(&state, &wallet_id, ORDER)).await
        });
        assert!(cut.is_err(), "the post was still waiting on its answer");
        let kept = stored_order(&demo, wallet).pending_payment.unwrap();
        assert_eq!(kept.posts, 2);
        assert!(!request::due(&kept), "claimed: not due again yet");
    }

    /// A refusal of the order read before signing that is not a lost
    /// connection comes as it was given (here: signed out), not as "Can't
    /// reach CTX".
    #[test]
    fn a_refused_order_read_before_signing_is_not_called_unreachable() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), Some(NOWHERE));
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let id = open_request(&demo, wallet).unwrap()["request"]["id"].as_str().unwrap().to_owned();
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            CtxContext::open_wallet(&state, wallet).await.unwrap().write_session(None).await.unwrap();
        });
        state.bip70.answered_for_tests(&id, crate::api::bip70::PROVIDER_FRESH + std::time::Duration::from_secs(1));
        let refused = try_prepare(&demo, wallet, &id).unwrap_err();
        let message = refused["message"].as_str().unwrap();
        assert!(message.contains("Sign in to CTX"), "{refused}");
        assert!(!message.contains("reach CTX"), "{refused}");
    }

    /// A CTX request that names no payment URL is not opened: once paid,
    /// CTX could never be told. It reads as one this wallet can't pay.
    #[test]
    fn a_ctx_request_with_nowhere_to_tell_ctx_is_not_opened() {
        let pki = TestPki::new("CTX");
        let raw = signed(&pki, &[(REGTEST_ADDR, PRICE)], Some(super::super::now() + 600), None);
        let (pr_base, _) = serve(vec![Answer::ok(dw_bip70::REQUEST_MEDIA_TYPE, raw)]);
        let order = request_order_json("unpaid", &format!("dash:?r={pr_base}/pr/1"), "0.0015");
        let (ctx, _server) = mock_ctx(vec![order]);
        let (demo, wallet, _) = request_wallet(ctx, &pki);
        let opened = open_request(&demo, wallet).unwrap();
        assert_eq!(opened, json!({ "kind": "failed", "reason": { "kind": "noPaymentUrl" }, "fallback": null }));
    }

    /// CTX shows a paid order refunded: its kept `Payment` is forgotten and
    /// never posted again.
    #[test]
    fn a_refunded_ctx_order_forgets_its_payment() {
        let (ack_base, posted) = serve(vec![]);
        let uri = format!("dash:{REGTEST_ADDR}?amount=0.12345678");
        let (ctx, _server) = mock_ctx(vec![order_json("refunded", &uri).leak()]);
        let (demo, wallet, key) = ctx_wallet(ctx);
        record_payment(&demo, key);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let context = CtxContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.read_ctx_orders().await.unwrap().remove(0);
            stored.pending_payment = Some(request::PendingPayment {
                url: format!("{ack_base}/ack"),
                body: "00".into(),
                txid: PAID_TXID.into(),
                posts: 1,
                next_at: 0,
            });
            context.save_ctx_order(&stored).await.unwrap();
        });
        details_json(&demo, wallet).unwrap();
        assert!(stored_order(&demo, wallet).pending_payment.is_none(), "forgotten once refunded");
        assert_eq!(post_due(&demo, wallet), CtxPaymentRetry::default());
        assert!(posted.lock().unwrap().is_empty());
    }

    /// A DASH amount reads exactly, or not at all.
    #[test]
    fn dash_amounts_read_exactly() {
        use super::super::ctx::dash_text_to_duffs as duffs;
        assert_eq!(duffs("0.0015"), Some(150_000));
        assert_eq!(duffs("1"), Some(100_000_000));
        assert_eq!(duffs("1."), Some(100_000_000));
        assert_eq!(duffs("12.34567891"), Some(1_234_567_891));
        for refused in ["", "0", "0.000000000", "1e-5", "-1", "+1", " 1", "1.123456789", ".5", "1,5", "0x1"] {
            assert_eq!(duffs(refused), None, "{refused:?}");
        }
    }

    /// The link's own address and amount are read, whatever the request's
    /// URL: a link whose amount or address cannot be read is not paid.
    #[test]
    fn a_ctx_links_own_address_and_amount_must_be_readable() {
        let transport = crate::api::bip70::transport::Transport::guarded(dw_bip70::UrlPolicy::HttpsOnly, request::CTX_REQUEST_DOMAINS);
        let network = dashcore::Network::Regtest;
        let read = |link: &str| request::request_link(link, network, &transport);
        let plain = read("dash:?amount=0.0015&r=https://pay.ctx.com/i/1").unwrap().unwrap();
        assert_eq!((plain.address, plain.duffs), (None, Some(PRICE)));
        let with_address = read(&format!("dash:{REGTEST_ADDR}?amount=0.0015&r=https://pay.ctx.com/i/1")).unwrap().unwrap();
        assert_eq!(with_address.address.as_deref(), Some(REGTEST_ADDR));
        for unreadable in [
            "dash:?amount=1e-5&r=https://pay.ctx.com/i/1",
            "dash:?amount=0.1&amount=0.2&r=https://pay.ctx.com/i/1",
            "dash:XpESxaUmonkq8RaLLp46Brx2K39ggQe226?amount=0.0015&r=https://pay.ctx.com/i/1",
            "dash:notanaddress?r=https://pay.ctx.com/i/1",
        ] {
            assert!(read(unreadable).is_err(), "{unreadable}");
        }
        assert!(matches!(read(&format!("dash:{REGTEST_ADDR}?amount=0.1")), Ok(None)), "no request: the plain path");
    }
}
