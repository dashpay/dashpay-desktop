//! BIP70/BIP72 payment requests (IOS-049, MP-05): a `dash:` URI with `r=`
//! is fetched here, in Rust, verified (`dw_bip70`), shown, paid through the
//! normal send path, and the merchant is told.
//!
//! The flow:
//! 1. `bip70_open`, when the user opened the link or chose to pay a pasted
//!    or scanned one: fetches the request (https only, 50,000 bytes, 30 s,
//!    at most three https redirects), verifies it at the wallet's clock and
//!    keeps it in memory under an id. A merchant that does not answer leaves
//!    the URI's own address, when it has a valid one, as a fallback the user
//!    may choose; an answer refusing the request does not (it can mean the
//!    order is already paid).
//! 2. `bip70_draft`: a draft bound to the request's key, refused once the
//!    request expired or the key already has a payment. That key is the
//!    request's own order key (`VerifiedRequest::order_key`), or for a
//!    provider's order the order's own key (`insert_for_provider`: a CTX
//!    gift card's `ctx_invoice_key`).
//! 3. `draft_prepare` (send.rs) runs `check_before_prepare` for the key:
//!    expiry and payment again, then writes the request's outputs into the
//!    draft right before it signs, so the transaction pays exactly them.
//! 4. `bip70_broadcast`: checks the signed outputs against the request and
//!    broadcasts with the order key (the engine records the key with the
//!    transaction durably before the hand-off, and refuses a second
//!    transaction for it), before the request expires; then posts the
//!    `Payment` (that transaction, the merchant data, a fresh receive address
//!    as `refund_to`) and reads the `PaymentACK`.
//!
//! Desktop broadcasts first and posts second; both mobile wallets post first
//! and broadcast on the ACK. The signed bytes leave the process only through
//! the engine's broadcast (E0-04 §2), whose durable record of the order key
//! is also what keeps a restart from paying the same order twice. A failed
//! post after the broadcast leaves the payment sent: the user is told the
//! merchant may not have been notified, and nothing is signed again.

pub(crate) mod transport;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashcore::Network;
use dw_bip70::{Bip70Error, CertificateProblem, Checks, Merchant, UrlPolicy, VerifiedRequest};
use reqwest::Url;
use dw_engine::{ChangePolicy, NetworkSession, PreparedOutput, Recipient};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use self::transport::{FetchFailure, Transport};
use super::send::{self, BroadcastOutcome};
use crate::api::send::uri::{PaymentUri, request_uri};
use crate::dto::parse_network;
use crate::error::{AppError, UriCode};
use crate::state::{AppState, parse_wallet_id};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

/// Requests kept open at once; the oldest goes first.
const MAX_OPEN: usize = 16;
/// Request drafts remembered with their request; the oldest goes first.
const MAX_DRAFTS: usize = 256;

/// Who sent the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Bip70Merchant {
    /// Signed with a certificate that chains to a trusted root: its
    /// organization, else its common name.
    Verified { name: String },
    /// Not signed: nothing says who sent it.
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Bip70Output {
    pub address: String,
    /// Duffs.
    #[ts(type = "number")]
    pub amount: u64,
}

/// A verified payment request, as the confirmation shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Bip70Request {
    /// The request's handle for `bip70Draft` and `bip70Broadcast`.
    pub id: String,
    pub merchant: Bip70Merchant,
    /// The host the request came from.
    pub request_host: String,
    pub memo: Option<String>,
    /// In the request's order.
    pub outputs: Vec<Bip70Output>,
    /// Sum of the outputs, duffs; the network fee comes on top.
    #[ts(type = "number")]
    pub total: u64,
    /// UNIX seconds; `null` for a request that does not expire.
    #[ts(type = "number | null")]
    pub expires_at: Option<u64>,
    /// The transaction this wallet already recorded for the request's order:
    /// it is not paid again.
    pub paid_txid: Option<String>,
}

/// Why a payment request could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Bip70Failure {
    /// Not a `dash:` or `pay:` URI with an `r=` URL.
    InvalidLink,
    /// The request or payment URL is not https.
    InsecureUrl,
    /// The request could not be fetched (connection, timeout, an HTTP error,
    /// or an answer that is not a payment request).
    FetchFailed,
    TooLarge,
    Malformed,
    UnsupportedSignature,
    BadSignature,
    UntrustedCertificate { expired: bool },
    Expired,
    WrongNetwork { requested: String },
    UnsupportedOutput,
    InvalidAmount,
    /// The request names no payment URL, so the merchant could never be
    /// told of the payment (refused for a provider's order; plain Send pays
    /// such a request).
    NoPaymentUrl,
}

/// The answer of `bip70_open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Bip70Open {
    Ready {
        request: Bip70Request,
    },
    Failed {
        reason: Bip70Failure,
        /// The URI's own address, valid on this network, when the fetch
        /// failed: paid only if the user chooses it.
        fallback: Option<PaymentUri>,
    },
}

/// Whether the merchant acknowledged the payment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Bip70Ack {
    Acknowledged { memo: Option<String> },
    /// The payment was sent, but the merchant did not acknowledge it.
    NotAcknowledged,
    /// The request names no payment URL: there is no one to tell.
    NoPaymentUrl,
}

/// What `bip70_broadcast` did: the broadcast's outcome and the merchant's
/// answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Bip70Payment {
    pub outcome: BroadcastOutcome,
    pub ack: Bip70Ack,
}

#[derive(Clone)]
pub(crate) struct OpenRequest {
    id: String,
    key: [u8; 32],
    network: Network,
    request: VerifiedRequest,
    /// The link a provider's order named it by (a CTX gift card's): sent
    /// only through that provider's broadcast, which reads the order first.
    provider: Option<String>,
    /// When the provider last answered for it (the order read with the
    /// request fetch): `check_before_prepare` reads both again past
    /// `PROVIDER_FRESH`.
    answered_at: tokio::time::Instant,
}

/// How long a provider's answer stands before signing without being read
/// again.
pub(crate) const PROVIDER_FRESH: Duration = Duration::from_secs(10);

impl OpenRequest {
    pub(crate) fn key(&self) -> [u8; 32] {
        self.key
    }

    pub(crate) fn provider_link(&self) -> Option<&str> {
        self.provider.as_deref()
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn request(&self) -> &VerifiedRequest {
        &self.request
    }

    /// The provider answered within `PROVIDER_FRESH`.
    pub(crate) fn answered_recently(&self) -> bool {
        self.answered_at.elapsed() <= PROVIDER_FRESH
    }

    fn recipients(&self) -> Vec<Recipient> {
        (self.request.outputs.iter())
            .map(|o| Recipient {
                address: o.address.to_string(),
                amount: o.amount,
                subtract_fee_from_amount: false,
                label: None,
                message: None,
            })
            .collect()
    }

    fn expired(&self, now: u64) -> bool {
        self.request.expired_at(now)
    }
}

/// The open requests, and the trust the app verifies them with.
#[derive(Default)]
pub(crate) struct Bip70State {
    open: Mutex<(u64, VecDeque<OpenRequest>)>,
    /// Each request draft (`bip70_draft`) and the request id it pays: a
    /// prepare or broadcast of the draft is for that request only.
    drafts: Mutex<VecDeque<(u64, String)>>,
    /// Test roots in place of Mozilla's, with http to loopback allowed
    /// (tests' local stub servers only).
    test_roots: Mutex<Option<Vec<Vec<u8>>>>,
    /// Tests: seconds the clock that expiry is checked against runs ahead.
    #[cfg(test)]
    clock_ahead: std::sync::atomic::AtomicU64,
}

impl Bip70State {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, VecDeque<OpenRequest>)> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn test_roots(&self) -> Option<Vec<Vec<u8>>> {
        self.test_roots.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn policy(&self) -> UrlPolicy {
        match self.test_roots() {
            None => UrlPolicy::HttpsOnly,
            #[cfg(test)]
            Some(_) => UrlPolicy::AllowHttpLoopback,
            #[cfg(not(test))]
            Some(_) => UrlPolicy::HttpsOnly,
        }
    }

    pub(crate) fn transport(&self) -> Transport {
        Transport::new(self.policy())
    }

    /// The transport for a request URL a provider named: only hosts under
    /// `domains`, at public addresses.
    pub(crate) fn guarded_transport(&self, domains: &'static [&'static str]) -> Transport {
        Transport::guarded(self.policy(), domains)
    }

    pub(crate) fn insert(&self, key: [u8; 32], network: Network, request: VerifiedRequest) -> String {
        self.insert_as(key, network, request, None, tokio::time::Instant::now())
    }

    /// Opens a request for a provider's order, under that order's key, with
    /// the link the order named it by and when the provider answered for it.
    pub(crate) fn insert_for_provider(
        &self,
        key: [u8; 32],
        network: Network,
        request: VerifiedRequest,
        link: String,
        answered_at: tokio::time::Instant,
    ) -> String {
        self.insert_as(key, network, request, Some(link), answered_at)
    }

    fn insert_as(
        &self,
        key: [u8; 32],
        network: Network,
        request: VerifiedRequest,
        provider: Option<String>,
        answered_at: tokio::time::Instant,
    ) -> String {
        let mut open = self.lock();
        open.0 += 1;
        let id = format!("r{}", open.0);
        open.1.retain(|r| r.key != key);
        if open.1.len() >= MAX_OPEN {
            open.1.pop_front();
        }
        open.1.push_back(OpenRequest {
            id: id.clone(),
            key,
            network,
            request,
            provider,
            answered_at,
        });
        id
    }

    /// The provider answered again for the open request `id`, at `at`.
    pub(crate) fn answered(&self, id: &str, at: tokio::time::Instant) {
        if let Some(r) = self.lock().1.iter_mut().find(|r| r.id == id) {
            r.answered_at = at;
        }
    }

    pub(crate) fn get(&self, id: &str) -> Result<OpenRequest, AppError> {
        (self.lock().1.iter().find(|r| r.id == id).cloned()).ok_or_else(changed)
    }

    fn bind_draft(&self, draft: u64, request_id: &str) {
        let mut drafts = self.drafts.lock().unwrap_or_else(|e| e.into_inner());
        if drafts.len() >= MAX_DRAFTS {
            drafts.pop_front();
        }
        drafts.push_back((draft, request_id.to_owned()));
    }

    /// The request id a request draft was made for, if `draft` is one.
    pub(crate) fn draft_request(&self, draft: u64) -> Option<String> {
        let drafts = self.drafts.lock().unwrap_or_else(|e| e.into_inner());
        (drafts.iter().find(|(d, _)| *d == draft)).map(|(_, id)| id.clone())
    }

    /// The open request a request draft pays, for `check_before_prepare`:
    /// refused ("open it again") once that request was replaced by a newer
    /// fetch of its order or pushed out of the open requests, so a swapped
    /// request is never signed.
    pub(crate) fn request_of_draft(&self, draft: u64, key: [u8; 32]) -> Option<Result<OpenRequest, AppError>> {
        let id = self.draft_request(draft)?;
        Some(self.get(&id).and_then(|open| match open.key == key {
            true => Ok(open),
            false => Err(changed()),
        }))
    }

    pub(crate) fn verify(&self, raw: &[u8], network: Network) -> Result<VerifiedRequest, Bip70Error> {
        let urls = self.transport().policy();
        let now = now_secs();
        match self.test_roots() {
            None => dw_bip70::verify_request(
                raw,
                &Checks {
                    network,
                    now,
                    anchors: dw_bip70::mozilla_roots(),
                    urls,
                },
            ),
            Some(roots) => dw_bip70::verify_request_with_roots(raw, network, now, &roots, urls),
        }
    }

    /// UNIX seconds that a request's expiry is checked against.
    pub(crate) fn now(&self) -> u64 {
        #[cfg(test)]
        let ahead = self.clock_ahead.load(std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(test))]
        let ahead = 0;
        now_secs() + ahead
    }

    /// Tests: the clock expiry is checked against runs `secs` ahead.
    #[cfg(test)]
    pub(crate) fn clock_ahead_for_tests(&self, secs: u64) {
        self.clock_ahead.store(secs, std::sync::atomic::Ordering::SeqCst);
    }

    /// Tests: the provider last answered for `id` `ago`.
    #[cfg(test)]
    pub(crate) fn answered_for_tests(&self, id: &str, ago: Duration) {
        if let Some(r) = self.lock().1.iter_mut().find(|r| r.id == id) {
            r.answered_at = tokio::time::Instant::now().checked_sub(ago).unwrap();
        }
    }

    /// Trust `roots` instead of Mozilla's and allow http to loopback.
    #[cfg(test)]
    pub(crate) fn trust_for_tests(&self, roots: Vec<Vec<u8>>) {
        *self.test_roots.lock().unwrap() = Some(roots);
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn uri_error(code: UriCode, message: &str) -> AppError {
    AppError {
        code: code.into(),
        message: message.to_owned(),
        data: None,
    }
}

pub(crate) fn changed() -> AppError {
    uri_error(
        UriCode::PaymentRequestChanged,
        "the payment request is no longer open; open it again",
    )
}

fn expired() -> AppError {
    uri_error(UriCode::PaymentRequestExpired, "the payment request has expired")
}

pub(crate) fn paid() -> AppError {
    uri_error(
        UriCode::PaymentRequestPaid,
        "this payment request already has a payment",
    )
}

impl From<Bip70Error> for Bip70Failure {
    fn from(e: Bip70Error) -> Self {
        match e {
            Bip70Error::TooLarge => Bip70Failure::TooLarge,
            Bip70Error::Malformed => Bip70Failure::Malformed,
            Bip70Error::UnsupportedPkiType => Bip70Failure::UnsupportedSignature,
            Bip70Error::BadSignature => Bip70Failure::BadSignature,
            Bip70Error::UntrustedCertificate(p) => Bip70Failure::UntrustedCertificate {
                expired: matches!(p, CertificateProblem::Expired | CertificateProblem::NotYetValid),
            },
            Bip70Error::Expired => Bip70Failure::Expired,
            Bip70Error::WrongNetwork { requested } => Bip70Failure::WrongNetwork { requested },
            Bip70Error::UnsupportedOutput => Bip70Failure::UnsupportedOutput,
            Bip70Error::InvalidAmount => Bip70Failure::InvalidAmount,
            Bip70Error::InsecureUrl => Bip70Failure::InsecureUrl,
        }
    }
}

/// A `dash:` or `pay:` URI's payment request URL (`r=`), and the plain
/// payment the URI makes on `network`, if any (see `request_uri`).
pub(crate) fn request_link(network: &str, text: &str) -> Option<(String, Option<PaymentUri>)> {
    request_uri(parse_network(network).ok()?.core_network(), text)
}

/// The host of a request URL, for display before the fetch.
pub(crate) fn request_host(r: &str) -> Option<String> {
    reqwest::Url::parse(r.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

pub(crate) fn dto(open: &OpenRequest, request_host: String, paid_txid: Option<String>) -> Bip70Request {
    let r = &open.request;
    Bip70Request {
        id: open.id.clone(),
        merchant: match &r.merchant {
            Merchant::Verified { name } => Bip70Merchant::Verified { name: name.clone() },
            Merchant::Unverified => Bip70Merchant::Unverified,
        },
        request_host,
        memo: r.memo.clone(),
        outputs: (r.outputs.iter())
            .map(|o| Bip70Output {
                address: o.address.to_string(),
                amount: o.amount,
            })
            .collect(),
        total: r.total,
        expires_at: r.expires,
        paid_txid,
    }
}

/// `draft_prepare`'s check for a draft bound to a payment request: it is
/// still open and unexpired, its order has no payment, and the draft pays
/// exactly its outputs (written here, right before signing), with change
/// back to the wallet.
pub(crate) async fn check_before_prepare(
    state: &AppState,
    draft: u64,
    open: OpenRequest,
) -> Result<(), AppError> {
    if open.expired(state.bip70.now()) {
        return Err(expired());
    }
    let d = state.sends.for_payment(draft, Some(open.key))?;
    let session = state.session().await?;
    check_network(&session, &open)?;
    if session.invoice_payment(open.key).await?.is_some() {
        return Err(paid());
    }
    d.set_recipients(open.recipients())?;
    d.set_change(ChangePolicy::Auto)?;
    Ok(())
}

/// The broadcast deadline for a request expiring at `expires` (UNIX
/// seconds): none when it lies past what the clock can represent (dw-bip70
/// refuses an expiry more than a year ahead; this keeps an overflow from
/// panicking after signing all the same).
fn broadcast_deadline(expires: u64, now: u64) -> Option<tokio::time::Instant> {
    tokio::time::Instant::now().checked_add(Duration::from_secs(expires.saturating_sub(now)))
}

pub(crate) fn check_network(session: &NetworkSession, open: &OpenRequest) -> Result<(), AppError> {
    if session.network().core_network() != open.network {
        return Err(changed());
    }
    Ok(())
}

/// The signed transaction pays the request's outputs, each once, and
/// nothing else outside the wallet but change.
fn check_outputs(open: &OpenRequest, outputs: &[PreparedOutput]) -> Result<(), AppError> {
    let mut wanted: Vec<(String, u64)> = (open.request.outputs.iter())
        .map(|o| (o.address.to_string(), o.amount))
        .collect();
    for out in outputs {
        if out.is_change && out.is_mine {
            continue;
        }
        let found = (out.address.as_ref())
            .filter(|_| !out.is_mine)
            .and_then(|a| wanted.iter().position(|(w, amount)| w == a && *amount == out.amount));
        match found {
            Some(i) => {
                wanted.swap_remove(i);
            }
            None => return Err(changed()),
        }
    }
    if !wanted.is_empty() {
        return Err(changed());
    }
    Ok(())
}

/// Posts the `Payment` for a broadcast transaction and reads the ACK.
async fn notify(
    state: &AppState,
    session: &Arc<NetworkSession>,
    open: &OpenRequest,
    wallet: dw_engine::WalletId,
    txid: &str,
    transaction: Vec<u8>,
) -> Bip70Ack {
    let Some((url, body)) = payment_body(session, open, wallet, transaction).await else {
        return Bip70Ack::NoPaymentUrl;
    };
    let Some(post) = handed_to_seller(session, wallet, txid).await else {
        return Bip70Ack::NotAcknowledged;
    };
    let ack = post_payment(state.bip70.transport(), &url, body).await;
    post.end(matches!(ack, Bip70Ack::Acknowledged { .. })).await;
    ack
}

/// [`NetworkSession::hand_to_seller`]; none also when that fails, which is logged.
pub(crate) async fn handed_to_seller(session: &Arc<NetworkSession>, wallet: dw_engine::WalletId, txid: &str) -> Option<dw_engine::SellerPost> {
    let post = session.hand_to_seller(wallet, txid).await;
    post.inspect_err(|error| tracing::warn!(%wallet, txid, %error, "a payment is not handed to its seller")).ok()?
}

/// The `Payment` for a broadcast transaction (it, the merchant data and a
/// fresh receive address as `refund_to`) and where it goes; none when the
/// request names no payment URL.
pub(crate) async fn payment_body(
    session: &Arc<NetworkSession>,
    open: &OpenRequest,
    wallet: dw_engine::WalletId,
    transaction: Vec<u8>,
) -> Option<(Url, Vec<u8>)> {
    let url = open.request.payment_url.clone()?;
    let refund = match session.next_receive_address(wallet, None).await {
        Ok(info) => (info.address.parse::<dashcore::Address<_>>().ok())
            .and_then(|a| a.require_network(open.network).ok()),
        Err(e) => {
            // An ordinary refusal once enough addresses are unused: it would
            // come with every payment then.
            if e.code() == "gap_limit" {
                tracing::debug!("no refund address for a payment request: {e}");
            } else {
                tracing::warn!(target: "dw_app", code = e.code(), "no new receive address: what asked goes on without one");
            }
            None
        }
    };
    let body = dw_bip70::payment_message(
        open.request.merchant_data.as_deref(),
        transaction,
        refund.as_ref(),
        open.request.total,
    );
    Some((url, body))
}

/// Posts a `Payment` once and reads the ACK, all within [`transport::TIMEOUT`]:
/// an abandon waits a little longer than that for it.
pub(crate) async fn post_payment(transport: Transport, url: &Url, body: Vec<u8>) -> Bip70Ack {
    let answer = tokio::time::timeout(transport::TIMEOUT, transport.post_payment(url, body)).await;
    match answer.unwrap_or(Err(transport::FetchFailure::Unreachable)) {
        Ok(ack) => match dw_bip70::parse_ack(&ack) {
            Ok(memo) => Bip70Ack::Acknowledged { memo },
            Err(_) => Bip70Ack::NotAcknowledged,
        },
        Err(e) => {
            tracing::warn!(failure = ?e, "the merchant did not acknowledge a payment");
            Bip70Ack::NotAcknowledged
        }
    }
}

/// What `broadcast_request` handed to the network, for the `Payment`.
pub(crate) struct SentRequest {
    pub outcome: BroadcastOutcome,
    pub session: Arc<NetworkSession>,
    pub wallet: dw_engine::WalletId,
    pub transaction: Vec<u8>,
}

/// A request's prepared transaction, checked and not yet handed to the
/// network (`ReadyRequest::broadcast`).
pub(crate) struct ReadyRequest {
    pub session: Arc<NetworkSession>,
    pub wallet: dw_engine::WalletId,
    pub txid: String,
    pub transaction: Vec<u8>,
    draft: Arc<dw_engine::TxDraft>,
    tx: Arc<dw_engine::PreparedTx>,
    prepared: u64,
    key: [u8; 32],
    deadline: Option<tokio::time::Instant>,
}

/// Checks a request's prepared transaction for its order: the request's
/// draft, exactly the request's outputs, no other payment for the order;
/// with the deadline the broadcast must meet (the request's expiry, and
/// `cap` when given).
pub(crate) async fn ready_request(
    state: &AppState,
    open: &OpenRequest,
    request_id: &str,
    draft: u64,
    prepared: u64,
    cap: Option<tokio::time::Instant>,
) -> Result<ReadyRequest, AppError> {
    if state.sends.invoice_key(draft)? != Some(open.key)
        || state.bip70.draft_request(draft).as_deref() != Some(request_id)
    {
        return Err(changed());
    }
    let session = state.session().await?;
    check_network(&session, open)?;
    let d = state.sends.for_payment(draft, Some(open.key))?;
    let tx = send::prepared_of(state, draft, prepared)?;
    check_outputs(open, &tx.summary().outputs)?;
    let txid = tx.summary().txid.clone();
    if (session.invoice_payment(open.key).await?).is_some_and(|p| p != txid) {
        return Err(paid());
    }
    let raw = tx.raw().ok_or_else(changed)?;
    let wallet = d.wallet_id();
    let expiry = open.request.expires.and_then(|e| broadcast_deadline(e, now_secs()));
    let deadline = match (expiry, cap) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    Ok(ReadyRequest {
        session,
        wallet,
        txid,
        transaction: raw,
        draft: d,
        tx,
        prepared,
        key: open.key,
        deadline,
    })
}

impl ReadyRequest {
    /// Hands the transaction to the network under the order key, at most one
    /// per order, before the deadline.
    pub(crate) async fn broadcast(self, state: &AppState) -> Result<SentRequest, AppError> {
        let outcome = match self.deadline {
            Some(deadline) => send::broadcast_before(state, self.draft, self.tx, self.prepared, self.key, deadline).await?,
            None => send::broadcast(state, self.draft, self.tx, self.prepared, Some(self.key)).await?,
        };
        Ok(SentRequest {
            outcome: outcome.into(),
            session: self.session,
            wallet: self.wallet,
            transaction: self.transaction,
        })
    }
}

/// Broadcasts a request's prepared transaction for its order (see
/// `ready_request`).
pub(crate) async fn broadcast_request(
    state: &AppState,
    open: &OpenRequest,
    request_id: &str,
    draft: u64,
    prepared: u64,
    cap: Option<tokio::time::Instant>,
) -> Result<SentRequest, AppError> {
    ready_request(state, open, request_id, draft, prepared, cap).await?.broadcast(state).await
}

crate::ipc::commands! {
    /// Fetches and verifies the payment request a `dash:`/`pay:` URI names
    /// (`r=`), for the open network. Only when the user opened the link or
    /// chose to pay it: never for a link waiting in the stash. A failure is
    /// data; a merchant that does not answer leaves the URI's own address
    /// as a fallback when it is valid on the network.
    #[facade("NetworkSession::invoice_payment")]
    fn bip70_open(state, uri: String) -> Bip70Open {
        let session = state.session().await?;
        let network = session.network();
        let failed = |reason, fallback| Ok(Bip70Open::Failed { reason, fallback });
        let Some((r, fallback)) = request_link(&network.dir_name(), &uri) else {
            return failed(Bip70Failure::InvalidLink, None);
        };
        let url = match state.bip70.transport().policy().check(&r) {
            Ok(url) => url,
            Err(e) => return failed(e.into(), None),
        };
        // Only a merchant that did not answer leaves the address to pay: any
        // answer that is not a request (a status, another media type, a
        // redirect refused, a body cut off) can be an order already paid,
        // and its address would pay it again.
        let (raw, served_by) = match state.bip70.transport().fetch_request(&url).await {
            Ok(fetched) => fetched,
            Err(FetchFailure::TooLarge) => return failed(Bip70Failure::TooLarge, None),
            Err(FetchFailure::Insecure) => return failed(Bip70Failure::InsecureUrl, None),
            Err(e) => {
                tracing::info!(failure = ?e, "a payment request could not be fetched");
                let fallback = fallback.filter(|_| e.unanswered());
                return failed(Bip70Failure::FetchFailed, fallback);
            }
        };
        let core = network.core_network();
        let request = match state.bip70.verify(&raw, core) {
            Ok(request) => request,
            Err(e) => return failed(e.into(), None),
        };
        let key = request.order_key(url.as_str());
        let paid_txid = session.invoice_payment(key).await?;
        let id = state.bip70.insert(key, core, request);
        let open = state.bip70.get(&id)?;
        // The host that served the request, not one that redirected to it.
        let host = served_by.host_str().unwrap_or_default().to_owned();
        Ok(Bip70Open::Ready { request: dto(&open, host, paid_txid) })
    }

    /// A draft for a wallet bound to an open payment request: refused once
    /// the request expired or its order already has a payment. The draft is
    /// prepared with `draftPrepare` (which writes the request's outputs
    /// into it before signing) and sent with `bip70Broadcast`.
    #[facade(
        "NetworkSession::new_tx_draft",
        "NetworkSession::invoice_payment",
        "TxDraft::require_instant_send",
        "TxDraft::small_change_to_fee"
    )]
    fn bip70_draft(state, wallet_id: String, request_id: String) -> u64 {
        let id = parse_wallet_id(&wallet_id)?;
        let open = state.bip70.get(&request_id)?;
        if open.expired(state.bip70.now()) {
            return Err(expired());
        }
        let (session, epoch) = state.session_and_epoch().await?;
        check_network(&session, &open)?;
        if session.invoice_payment(open.key).await?.is_some() {
            return Err(paid());
        }
        let draft = session.new_tx_draft(id)?;
        draft.keep_out_of_address_book();
        // The merchant expects it InstantSend-locked: no coin that waits for
        // an incoming payment (as a gift card or a swap deposit).
        draft.require_instant_send();
        // Its Dash may have been moved in from Shielded for it.
        draft.small_change_to_fee();
        draft.set_recipients(open.recipients())?;
        let handle = state.sends.insert_send_draft(epoch, draft, Some(open.key))?;
        state.bip70.bind_draft(handle, &open.id);
        Ok(handle)
    }

    /// Broadcasts a payment request's prepared transaction, at most one
    /// transaction per order: the engine records the order key with it
    /// before the hand-off, and hands it off only before the request
    /// expires. Then posts the `Payment` to the request's payment URL and
    /// reads the `PaymentACK`. A failure to tell the merchant leaves the
    /// payment sent (`ack` says so); nothing is signed again.
    #[facade(
        "PreparedTx::summary",
        "NetworkSession::invoice_payment",
        "TxDraft::broadcast_invoice_before",
        "TxDraft::broadcast_invoice",
        "NetworkSession::next_receive_address",
        "NetworkSession::hand_to_seller"
    )]
    fn bip70_broadcast(state, request_id: String, draft: u64, prepared: u64) -> Bip70Payment {
        let open = state.bip70.get(&request_id)?;
        if open.provider.is_some() {
            return Err(changed());
        }
        let sent = broadcast_request(&state, &open, &request_id, draft, prepared, None).await?;
        let ack = notify(&state, &sent.session, &open, sent.wallet, &sent.outcome.txid, sent.transaction).await;
        Ok(Bip70Payment { outcome: sent.outcome, ack })
    }
}

#[cfg(test)]
#[path = "bip70_tests.rs"]
mod tests;
