//! CTX orders paid through a payment request (BIP70/BIP72), as both official
//! DashPay wallets pay them: CTX's `DASH.DASH` link names the request
//! (`r=`), usually with no address or amount of its own.
//!
//! The request is fetched only from a host under `CTX_REQUEST_DOMAINS`, by
//! name, over https, at a public address when the wallet resolves the name
//! itself (`Transport::guarded`; a configured proxy resolves it instead),
//! verified as any request (`dw_bip70`), and paid only when its total is the
//! order's own DASH price (`paymentCryptoAmount`) the user reviewed, and,
//! when the link carries an address or amount, exactly that. No lock is held
//! across a fetch or a post.
//!
//! It is paid through the request draft (`bip70_draft`, prepared with
//! exactly its outputs) under the CTX order's key (`ctx_invoice_key` of the
//! order id, not the request's own BIP70 order key), so an order has one
//! payment at most; a request this wallet already paid through Send (under
//! the request's own key) is refused before it is opened. Right before
//! signing, CTX must have answered within `PROVIDER_FRESH`, else the order
//! is read again (`check_fresh`: unpaid, same price, the same request link);
//! the request itself is fetched once, at the open, and what is signed is
//! that request, refused past its own expiry. CTX is read again before the
//! broadcast (still unpaid, same price, the same request), which must reach
//! the network inside the order's quote window and the request's expiry.
//!
//! The `Payment` is kept with the order before the broadcast. The engine's
//! mark of the order key (with the transaction and its coins) is durable
//! before the hand-off (`mark_sent` precedes `dispatch` and `fenced` in
//! `TxDraft::broadcast_inner_with_invoice`) and is dropped only for a
//! transaction that never left. So a kept `Payment` whose order has no mark
//! never left: it is dropped, on the broadcast's error or on the next read
//! after a restart, and the order is as before. It is posted only for the
//! transaction the engine recorded for the order, right after the broadcast
//! and again on later reads of the order or the order list, at growing
//! intervals, until CTX acknowledges it, shows the order paid, or the payment
//! is abandoned; after the last post an order CTX still shows unpaid (or gave
//! up on) says to contact CTX with the order and the transaction.

use std::sync::Arc;

use dashcore::Network;
use dw_engine::{NetworkSession, WalletId};
use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::super::CtxPaymentRequest;
use super::*;
use crate::api::bip70::transport::{FetchFailure, Transport};
use crate::api::bip70::{self, Bip70Ack, Bip70Failure, Bip70Open, Bip70Payment, OpenRequest};

/// The domains a CTX payment request may be served from (and its `Payment`
/// posted to): CTX's own.
pub(super) const CTX_REQUEST_DOMAINS: &[&str] = &["ctx.com"];

/// Seconds after each unacknowledged post before the next may go.
const RETRY_AFTER: &[u64] = &[30, 120, 600, 1_800, 7_200];
/// Posts in all: the one right after the broadcast and the retries.
pub(super) const MAX_POSTS: u32 = RETRY_AFTER.len() as u32 + 1;

/// Seconds until an abandoned payment is looked at again: the network can have it all the same.
pub(super) const LOOK_AGAIN: u64 = 300;
/// Seconds after its order was made for which that goes on, as long as a node keeps a payment that
/// does not confirm. Later only a start or an unlock looks.
pub(super) const LOOK_FOR: u64 = 14 * 24 * 60 * 60;

/// How CTX payment requests are reached and whether they are paid, on one
/// network.
pub(super) struct Requests {
    pub network: Network,
    pub transport: Transport,
    pub paid: bool,
}

pub(super) fn requests(state: &AppState, dash_network: &dw_engine::DashNetwork) -> Requests {
    let network = dash_network.core_network();
    let paid = settings::read(&state.data_root)
        .experimental_override(&dash_network.dir_name(), "ctxRequestPay")
        .unwrap_or(true);
    Requests {
        network,
        transport: state.bip70.guarded_transport(CTX_REQUEST_DOMAINS),
        paid,
    }
}

/// A `Payment` CTX has not acknowledged yet, kept with its order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in super::super) struct PendingPayment {
    pub url: String,
    /// The `Payment` message, hex: the transaction, CTX's merchant data and
    /// a refund address. Nothing secret.
    pub body: String,
    /// The transaction's id: posted only once the engine recorded it for
    /// the order.
    #[serde(default)]
    pub txid: String,
    pub posts: u32,
    /// UNIX seconds before which it is not posted again.
    #[serde(default)]
    pub next_at: u64,
}

/// A CTX `DASH.DASH` link that names a payment request.
pub(super) struct RequestLink {
    pub url: Url,
    pub address: Option<String>,
    pub duffs: Option<u64>,
}

/// Whether `uri` names a payment request (`r=`), whatever else it says.
fn names_request(uri: &str) -> bool {
    let query = uri.split_once('?').map_or("", |(_, q)| q);
    query
        .split('&')
        .map(|pair| pair.split_once('=').map_or(pair, |(k, _)| k))
        .any(|key| key.eq_ignore_ascii_case("r") || key.eq_ignore_ascii_case("req-r"))
}

/// The payment request `uri` names: `Ok(None)` for a link without one (a
/// plain address and amount), `Err` for one this wallet does not fetch or
/// whose own address or amount it cannot read.
pub(super) fn request_link(uri: &str, network: Network, transport: &Transport) -> Result<Option<RequestLink>, ()> {
    let uri = uri.trim();
    if !names_request(uri) {
        return Ok(None);
    }
    let (r, _) = crate::api::send::uri::request_uri(network, uri).ok_or(())?;
    let url = Url::parse(&r).map_err(|_| ())?;
    if !transport.allows(&url) {
        return Err(());
    }
    let rest = uri
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("dash:"))
        .map(|_| &uri[5..])
        .ok_or(())?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let address = match path {
        "" => None,
        a => {
            let checked = a.parse::<dashcore::Address<_>>().map_err(|_| ())?;
            checked.require_network(network).map_err(|_| ())?;
            Some(a.to_owned())
        }
    };
    let mut duffs = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key.eq_ignore_ascii_case("amount") || key.eq_ignore_ascii_case("req-amount") {
            if duffs.is_some() {
                return Err(());
            }
            duffs = Some(super::super::ctx::dash_text_to_duffs(value).ok_or(())?);
        }
    }
    Ok(Some(RequestLink { url, address, duffs }))
}

/// What CTX's answer asks to be paid through a request: `Ok(None)` for no
/// request, `Err` for one this wallet does not pay (a host off CTX's
/// domains, no DASH price, a link and price that disagree).
pub(super) fn request_quote(
    data: &GiftCardResponse,
    r: &Requests,
) -> Result<Option<(CtxPaymentRequest, RequestLink)>, super::super::CtxInvoiceProblem> {
    use super::super::CtxInvoiceProblem as Problem;
    let Some(uri) = data.dash_payment_uri() else {
        return Ok(None);
    };
    let Some(link) = request_link(uri, r.network, &r.transport).map_err(|_| Problem::Unreadable)? else {
        return Ok(None);
    };
    if !r.paid {
        return Err(Problem::Unreadable);
    }
    let duffs = data.dash_duffs().ok_or(Problem::Unreadable)?;
    if link.duffs.is_some_and(|d| d != duffs) {
        return Err(Problem::Unreadable);
    }
    let host = link.url.host_str().unwrap_or_default().to_owned();
    Ok(Some((CtxPaymentRequest { duffs, host }, link)))
}

/// CTX's answer still asks for the request `quoted`: unpaid, for a card of
/// `cents`, at the same price.
pub(super) fn current_link(
    data: &GiftCardResponse,
    r: &Requests,
    quoted: &CtxPaymentRequest,
    cents: Option<u32>,
) -> Result<RequestLink, AppError> {
    if !matches!(ctx_order_status(&data.status), CtxOrderStatus::Unpaid) {
        return Err(fail("This CTX order is no longer awaiting payment. Refresh its status."));
    }
    data.still_for(cents)?;
    match request_quote(data, r) {
        Ok(Some((now, link))) if now.duffs == quoted.duffs => Ok(link),
        Ok(Some(_)) => Err(fail("CTX changed this order's price.")),
        _ => Err(fail("CTX has not returned a payable invoice. Refresh the order before paying.")),
    }
}

fn changed_request() -> AppError {
    fail("CTX changed this order's payment request. Open the order again.")
}

fn unreachable() -> AppError {
    fail("Can't reach CTX. Nothing was paid.")
}

/// The request's outputs pay the order as the link and CTX's price say.
fn pays_the_order(request: &dw_bip70::VerifiedRequest, quoted: &CtxPaymentRequest, link: &RequestLink) -> bool {
    let total_is_the_price = request.total == quoted.duffs;
    let amount_is_the_links = link.duffs.is_none_or(|d| d == request.total);
    let address_is_the_links = link
        .address
        .as_deref()
        .is_none_or(|a| request.outputs.len() == 1 && request.outputs[0].address.to_string() == a);
    total_is_the_price && amount_is_the_links && address_is_the_links
}

/// An order's request quote and the link CTX names for it now, read under
/// the order lock, which is released before anything is fetched.
struct ReadOrder {
    session: Arc<NetworkSession>,
    key: [u8; 32],
    quoted: CtxPaymentRequest,
    link: RequestLink,
    r: Requests,
    answered_at: tokio::time::Instant,
}

/// Fetches and verifies the payment request of a CTX order inside its quote
/// window, after CTX confirms the order is unpaid at the price shown, and
/// opens it under the order's key for `bip70_draft`. A request whose total
/// is not CTX's price fails as `InvalidAmount`.
pub(in super::super) async fn ctx_open_request(state: &AppState, wallet_id: &str, order_id: String) -> Result<Bip70Open, AppError> {
    checked_id(&order_id)?;
    let read = {
        let context = CtxContext::open(state, wallet_id).await?;
        let orders = context.read_ctx_orders().await?;
        let mut stored = orders
            .into_iter()
            .find(|o| o.view.id == order_id)
            .ok_or_else(|| fail("This CTX order is unavailable."))?;
        let quoted = stored
            .view
            .request
            .clone()
            .ok_or_else(|| fail("The CTX invoice is unavailable."))?;
        let key = stored.invoice_key();
        if state.gift_cards.quote_deadline(&key).is_none() {
            return Err(fail("The CTX invoice is unavailable or has expired."));
        }
        if context.session.invoice_payment(key).await?.is_some() {
            return Err(bip70::paid());
        }
        drop_unsent(&context, &mut stored).await?;
        check_ctx_enabled(state, &context.session)?;
        let r = requests(state, context.session.network());
        let data = context.order_status(&order_id).await?;
        let answered_at = tokio::time::Instant::now();
        let link = current_link(&data, &r, &quoted, stored.view.cents)?;
        super::super::check_worth(state, "CTX", quoted.duffs, stored.view.cents.unwrap_or(0), "USD").await?;
        ReadOrder {
            session: Arc::clone(&context.session),
            key,
            quoted,
            link,
            r,
            answered_at,
        }
    };
    let ReadOrder { session, key, quoted, link, r, answered_at } = read;
    let failed = |reason| Ok(Bip70Open::Failed { reason, fallback: None });
    let (raw, served_by) = match r.transport.fetch_request(&link.url).await {
        Ok(fetched) => fetched,
        Err(FetchFailure::TooLarge) => return failed(Bip70Failure::TooLarge),
        Err(FetchFailure::Insecure) => return failed(Bip70Failure::InsecureUrl),
        Err(e) => {
            tracing::info!(failure = ?e, "a CTX payment request could not be fetched");
            return failed(Bip70Failure::FetchFailed);
        }
    };
    let request = match state.bip70.verify(&raw, r.network) {
        Ok(request) => request,
        Err(e) => return failed(e.into()),
    };
    if !pays_the_order(&request, &quoted, &link) {
        return failed(Bip70Failure::InvalidAmount);
    }
    let Some(payment_url) = request.payment_url.as_ref() else {
        return failed(Bip70Failure::NoPaymentUrl);
    };
    if !r.transport.allows(payment_url) {
        return failed(Bip70Failure::InsecureUrl);
    }
    let paid_through_send = session.invoice_payment(request.order_key(link.url.as_str())).await?;
    if paid_through_send.is_some() || session.invoice_payment(key).await?.is_some() {
        return Err(bip70::paid());
    }
    let id = state.bip70.insert_for_provider(key, r.network, request, link.url.to_string(), answered_at);
    let open = state.bip70.get(&id)?;
    let host = served_by.host_str().unwrap_or_default().to_owned();
    Ok(Bip70Open::Ready { request: bip70::dto(&open, host, None) })
}

/// `draft_prepare`'s check for a CTX order's request draft, before it is
/// signed: CTX answered for it within `PROVIDER_FRESH`, else the order is
/// read again (still unpaid, same price, the same request link). CTX out of
/// reach refuses it as such; any other refusal of the read (a sign-in CTX no
/// longer accepts) comes as it was given. The request is not fetched again:
/// what is signed is the one shown, its expiry checked by
/// `bip70::check_before_prepare`.
pub(in super::super) async fn check_fresh(state: &AppState, wallet: WalletId, open: &OpenRequest) -> Result<(), AppError> {
    if open.answered_recently() {
        return Ok(());
    }
    let key = open.key();
    let context = CtxContext::open_wallet(state, wallet).await?;
    let orders = context.read_ctx_orders().await?;
    let stored = orders
        .iter()
        .find(|o| o.invoice_key() == key)
        .ok_or_else(|| fail("This CTX order is unavailable."))?;
    let quoted = stored
        .view
        .request
        .clone()
        .ok_or_else(|| fail("The CTX invoice is unavailable."))?;
    let r = requests(state, context.session.network());
    let data = context.order_status(&stored.view.id).await.map_err(|e| {
        if e.message == super::super::ctx::UNREACHABLE { unreachable() } else { e }
    })?;
    let answered_at = tokio::time::Instant::now();
    let link = current_link(&data, &r, &quoted, stored.view.cents)?;
    super::super::check_worth(state, "CTX", quoted.duffs, stored.view.cents.unwrap_or(0), "USD").await?;
    if open.provider_link() != Some(link.url.as_str()) || !pays_the_order(open.request(), &quoted, &link) {
        return Err(changed_request());
    }
    state.bip70.answered(open.id(), answered_at);
    Ok(())
}

/// Drops a kept `Payment` whose order has no transaction recorded: it never
/// left (the engine's mark precedes the hand-off). Whether it dropped one.
pub(super) async fn drop_unsent(context: &CtxContext<'_>, stored: &mut CtxStoredOrder) -> Result<bool, AppError> {
    if stored.pending_payment.is_none() || context.session.invoice_payment(stored.invoice_key()).await?.is_some() {
        return Ok(false);
    }
    stored.pending_payment = None;
    context.save_ctx_order(stored).await?;
    Ok(true)
}

/// Broadcasts a CTX order's request payment (CTX read again first: still
/// unpaid, same price, the same request; inside the quote window and the
/// request's expiry), with its `Payment` kept with the order first, then
/// posts it once, outside the order lock.
pub(in super::super) async fn ctx_request_broadcast(
    state: &AppState,
    order_id: String,
    request_id: String,
    draft: u64,
    prepared: u64,
) -> Result<Bip70Payment, AppError> {
    checked_id(&order_id)?;
    let key = ctx_invoice_key(&order_id);
    let wallet: WalletId = state.sends.for_payment(draft, Some(key))?.wallet_id();
    let outcome = {
        let context = CtxContext::open_wallet(state, wallet).await?;
        let open = state.bip70.get(&request_id)?;
        if open.key() != key {
            return Err(bip70::changed());
        }
        let orders = context.read_ctx_orders().await?;
        let mut stored = orders
            .iter()
            .find(|o| o.view.id == order_id)
            .cloned()
            .ok_or_else(|| fail("This CTX order is unavailable."))?;
        let quoted = stored
            .view
            .request
            .clone()
            .ok_or_else(|| fail("The CTX invoice is unavailable."))?;
        let previous = context.session.invoice_payment(key).await?;
        if previous.is_none() {
            let data = context.order_status(&order_id).await?;
            let link = current_link(&data, &requests(state, context.session.network()), &quoted, stored.view.cents)?;
            if open.provider_link() != Some(link.url.as_str()) || !pays_the_order(open.request(), &quoted, &link) {
                return Err(changed_request());
            }
        }
        let cap = state.gift_cards.first_dispatch_deadline(&key, previous.as_deref())?;
        check_ctx_enabled(state, &context.session)?;
        let ready = bip70::ready_request(state, &open, &request_id, draft, prepared, cap).await?;
        let Some((url, body)) = bip70::payment_body(&ready.session, &open, ready.wallet, ready.transaction.clone()).await else {
            let sent = ready.broadcast(state).await?;
            return Ok(Bip70Payment { outcome: sent.outcome, ack: Bip70Ack::NoPaymentUrl });
        };
        let pending = PendingPayment {
            url: url.to_string(),
            body: hex::encode(&body),
            txid: ready.txid.clone(),
            posts: 0,
            next_at: 0,
        };
        if stored.pending_payment.as_ref().is_none_or(|p| p.body != pending.body) {
            stored.pending_payment = Some(pending);
            context.save_ctx_order(&stored).await?;
        }
        let session = Arc::clone(&ready.session);
        match ready.broadcast(state).await {
            Ok(sent) => sent.outcome,
            Err(e) => {
                if session.invoice_payment(key).await.is_ok_and(|p| p.is_none()) {
                    stored.pending_payment = None;
                    if let Err(e) = context.save_ctx_order(&stored).await {
                        tracing::warn!(code = e.code_str(), "a CTX Payment that was never sent could not be dropped");
                    }
                }
                return Err(e);
            }
        }
    };
    let ack = post_pending(state, &wallet.to_string(), &order_id)
        .await
        .map_or(Bip70Ack::NotAcknowledged, |(ack, _)| ack);
    Ok(Bip70Payment { outcome, ack })
}

/// Posts the order's pending `Payment` once when it is due and the engine
/// recorded its transaction for the order and it isn't abandoned, outside the
/// order lock; an abandon waits for the answer. The post
/// is claimed and counted, and the next one scheduled, before it is sent, so
/// a post still running is not due to another caller and one cut short
/// still counts. Nothing waits between the hand-over and the post: a payment
/// abandoned while the claim was saved is not posted, and the claim is taken
/// back, as it is while another post of it runs. An acknowledged one is then
/// forgotten. The answer and the posts made so far; none when nothing was due.
pub(super) async fn post_pending(state: &AppState, wallet_id: &str, order_id: &str) -> Option<(Bip70Ack, u32)> {
    let wait = |posts: u32| RETRY_AFTER[(posts as usize).min(RETRY_AFTER.len() - 1)];
    let (pending, url, body, post) = {
        let context = CtxContext::open(state, wallet_id).await.ok()?;
        let orders = context.read_ctx_orders().await.ok()?;
        let mut stored = orders.into_iter().find(|o| o.view.id == order_id)?;
        let pending = stored.pending_payment.clone()?;
        if !due(&pending) {
            return None;
        }
        let recorded = context.session.invoice_payment(stored.invoice_key()).await.ok()??;
        if recorded != pending.txid {
            return None;
        }
        let wallet = parse_wallet_id(wallet_id).ok()?;
        let abandoned = context.session.abandoned_payments(wallet).await.ok()?;
        if !left(&pending, &abandoned) {
            return None;
        }
        let claimed = PendingPayment {
            posts: pending.posts + 1,
            next_at: super::super::now() + wait(pending.posts),
            ..pending.clone()
        };
        stored.pending_payment = Some(claimed.clone());
        context.save_ctx_order(&stored).await.ok()?;
        let (Ok(url), Ok(body)) = (Url::parse(&claimed.url), hex::decode(&claimed.body)) else {
            return None;
        };
        let Some(post) = bip70::handed_to_seller(&context.session, wallet, &recorded).await else {
            stored.pending_payment = Some(pending);
            if let Err(e) = context.save_ctx_order(&stored).await {
                tracing::warn!(code = e.code_str(), "a CTX Payment that was not posted stays counted");
            }
            return None;
        };
        (claimed, url, body, post)
    };
    let ack = bip70::post_payment(transport(state), &url, body).await;
    let confirmed = matches!(ack, Bip70Ack::Acknowledged { .. });
    post.end(confirmed).await;
    if confirmed {
        let context = CtxContext::open(state, wallet_id).await.ok()?;
        let orders = context.read_ctx_orders().await.ok()?;
        let mut stored = orders.into_iter().find(|o| o.view.id == order_id)?;
        if stored.pending_payment.as_ref().is_some_and(|p| p.body == pending.body) {
            stored.pending_payment = None;
            if let Err(e) = context.save_ctx_order(&stored).await {
                tracing::warn!(code = e.code_str(), "a CTX Payment's answer could not be kept");
            }
        }
    }
    Some((ack, pending.posts))
}

fn transport(state: &AppState) -> Transport {
    state.bip70.guarded_transport(CTX_REQUEST_DOMAINS)
}

/// Whether the time of a kept `Payment`'s next post has come.
pub(super) fn due(pending: &PendingPayment) -> bool {
    super::super::now() >= pending.next_at
}

/// Whether a kept `Payment` has posts left. None while its payment is among the `abandoned`; one
/// more than the others where the network has that all the same.
pub(super) fn left(pending: &PendingPayment, abandoned: &HashMap<String, bool>) -> bool {
    match abandoned.get(&pending.txid) {
        None => pending.posts < MAX_POSTS,
        Some(network_has) => *network_has && pending.posts <= MAX_POSTS,
    }
}

/// Whether an order with a broadcast payment still waits on CTX being told
/// with no post left to try: CTX shows it unpaid after the last post, or
/// gave up on it (expired or rejected) without one acknowledged.
pub(super) fn untold(pending: Option<&PendingPayment>, status: &CtxOrderStatus, paid_txid: Option<&str>) -> bool {
    let Some(pending) = pending else {
        return false;
    };
    paid_txid.is_some()
        && match status {
            CtxOrderStatus::Unpaid => pending.posts >= MAX_POSTS,
            CtxOrderStatus::Rejected => true,
            _ => false,
        }
}
