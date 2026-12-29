//! Bitrefill gift card client over OAuth 2.1 (PKCE + client_credentials) and
//! Bitrefill's stateless eCommerce MCP endpoint (`POST /mcp`).

use std::collections::HashMap;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dashcore::hashes::sha256;
use reqwest::{Client, StatusCode, Url, header};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::{
    BitrefillMerchant, BitrefillMerchantDetails, BitrefillPackage, GiftBarcode, GiftCardField,
    company_words, declined, fail, logo,
};
use crate::error::AppError;

const PRODUCTION: &str = "https://api.bitrefill.com/";
const MCP_RESOURCE: &str = "https://api.bitrefill.com/mcp";
const OAUTH_ISSUER: &str = "https://api.bitrefill.com/oauth/mcp";
const USER_AGENT: &str = concat!("DashPayDesktop/", env!("CARGO_PKG_VERSION"));
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const MAX_ERROR_RESPONSE: usize = 64 * 1024;
const MAX_SEARCH_PAGES: usize = 3;
const SEARCH_PER_PAGE: usize = 250;
const MAX_TOON_DEPTH: usize = 32;
const CALLBACK_MAX_REQ_BYTES: usize = 8 * 1024;

const PRICING_CURRENCIES: &[&str] = &["USD", "EUR", "GBP", "AUD", "CAD", "INR", "BRL"];

/// Distinguishes 401 unauthorized so callers can refresh tokens once and retry.
#[derive(Debug)]
pub(in crate::api) enum ApiError {
    Unauthorized,
    App(AppError),
}

/// Distinguishes permanent OAuth token rejections (`invalid_grant`,
/// `invalid_client`) from non-retryable rejections and transient outages
/// (network errors, 408, 429, 5xx) so refresh tokens are not wiped on outages,
/// purged dynamic clients can be re-registered once, and explicit sign-in can
/// still recover from permanent non-standard token-endpoint failures.
#[derive(Debug)]
pub(in crate::api) enum TokenError {
    InvalidGrant(AppError),
    InvalidClient(AppError),
    Rejected(AppError),
    Transient(AppError),
}

impl TokenError {
    pub fn into_app(self) -> AppError {
        match self {
            Self::InvalidGrant(e)
            | Self::InvalidClient(e)
            | Self::Rejected(e)
            | Self::Transient(e) => e,
        }
    }
}

impl From<AppError> for ApiError {
    fn from(err: AppError) -> Self {
        Self::App(err)
    }
}

impl ApiError {
    pub fn into_app(self) -> AppError {
        match self {
            Self::Unauthorized => fail("Your Bitrefill session expired. Sign in again."),
            Self::App(e) => e,
        }
    }
}

#[derive(Clone)]
pub(in crate::api) struct OAuthToken {
    pub access_token: Zeroizing<String>,
    pub refresh_token: Option<Zeroizing<String>>,
    pub expires_in: u64,
}

#[derive(Clone)]
pub(in crate::api) struct PkceFlow {
    pub verifier: Zeroizing<String>,
    pub challenge: String,
    pub state: String,
}

impl PkceFlow {
    pub fn generate() -> Result<Self, AppError> {
        let mut verifier_bytes = [0u8; 32];
        let mut state_bytes = [0u8; 16];
        getrandom::getrandom(&mut verifier_bytes)
            .map_err(|_| fail("Could not generate sign-in credentials."))?;
        getrandom::getrandom(&mut state_bytes)
            .map_err(|_| fail("Could not generate sign-in credentials."))?;
        let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(verifier_bytes));
        let digest = sha256::Hash::hash(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest.as_byte_array());
        let state = hex::encode(state_bytes);
        Ok(Self {
            verifier,
            challenge,
            state,
        })
    }
}

#[derive(Debug, Clone)]
pub(in crate::api) struct BuyResponse {
    pub invoice_id: String,
    pub invoice_access_token: Option<Zeroizing<String>>,
    pub expiration_minutes: u64,
    pub payment_uri: String,
    pub payment_link: Option<String>,
}

#[derive(Debug, Clone)]
pub(in crate::api) struct InvoiceOrderCard {
    pub code: Option<String>,
    pub pin: Option<String>,
    pub claim_link: Option<String>,
    pub instructions: Option<String>,
    pub barcode: Option<GiftBarcode>,
    pub expires: Option<String>,
    /// Every other value the order's redemption block carried, labelled.
    pub extras: Vec<GiftCardField>,
}

#[derive(Debug, Clone)]
pub(in crate::api) struct InvoiceStatusData {
    pub status: String,
    pub payment_uri: Option<String>,
    pub merchant_name: Option<String>,
    pub currency: Option<String>,
    pub face_minor: Option<u32>,
    pub cards: Vec<InvoiceOrderCard>,
}

#[derive(Debug, Clone)]
pub(in crate::api) struct InvoiceSummary {
    pub invoice_id: String,
    pub status: String,
    pub created_at: u64,
    pub merchant_name: String,
    pub currency: String,
    pub face_minor: u32,
}

pub(in crate::api) struct Bitrefill {
    client: Client,
    base: Url,
    affiliate_code: Option<String>,
}

impl Bitrefill {
    pub fn new() -> Result<Self, AppError> {
        let base = Url::parse(PRODUCTION).expect("fixed Bitrefill URL");
        Self::at(base)
    }

    pub(super) fn at(base: Url) -> Result<Self, AppError> {
        let client = crate::https::client_builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| fail("Could not start the Bitrefill connection."))?;
        let affiliate_code = option_env!("DW_BITREFILL_REF")
            .map(str::trim)
            .filter(|c| (6..=16).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(str::to_owned);
        Ok(Self {
            client,
            base,
            affiliate_code,
        })
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn oauth_issuer(&self) -> String {
        if self.base.as_str() == PRODUCTION {
            OAUTH_ISSUER.to_owned()
        } else {
            self.endpoint(&["oauth", "mcp"])
                .map(|u| u.as_str().trim_end_matches('/').to_owned())
                .unwrap_or_else(|_| OAUTH_ISSUER.to_owned())
        }
    }

    fn resource_url(&self) -> String {
        if self.base.as_str() == PRODUCTION {
            MCP_RESOURCE.to_owned()
        } else {
            self.endpoint(&["mcp"])
                .map(|u| u.as_str().to_owned())
                .unwrap_or_else(|_| MCP_RESOURCE.to_owned())
        }
    }

    fn endpoint(&self, segments: &[&str]) -> Result<Url, AppError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| fail("Bitrefill endpoint configuration is invalid."))?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    pub fn authorize_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        pkce: &PkceFlow,
    ) -> Result<Url, AppError> {
        let mut url = self.endpoint(&["oauth", "mcp", "authorize"])?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", "mcp")
            .append_pair("resource", &self.resource_url())
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &pkce.state);
        Ok(url)
    }

    /// Dynamic Client Registration (RFC 7591) for a native loopback public client.
    pub async fn register_client(&self, redirect_uri: &str) -> Result<String, AppError> {
        let url = self.endpoint(&["oauth", "mcp", "register"])?;
        let body = json!({
            "client_name": "DashPay Desktop",
            "redirect_uris": [redirect_uri],
            "grant_types": ["client_credentials", "authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        let resp = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|_| fail("Could not reach Bitrefill."))?;
        let value = read_json_response(resp).await.map_err(ApiError::into_app)?;
        value
            .get("client_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .map(str::to_owned)
            .ok_or_else(|| fail("Bitrefill did not return a client identifier."))
    }

    pub async fn mint_guest_token(&self, client_id: &str) -> Result<OAuthToken, TokenError> {
        self.post_token(&[
            ("grant_type", "client_credentials"),
            ("client_id", client_id),
            ("scope", "mcp"),
            ("resource", &self.resource_url()),
        ])
        .await
    }

    pub async fn exchange_code(
        &self,
        client_id: &str,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<OAuthToken, AppError> {
        self.post_token(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
            ("resource", &self.resource_url()),
        ])
        .await
        .map_err(TokenError::into_app)
    }

    pub async fn refresh_token(
        &self,
        client_id: &str,
        refresh: &str,
    ) -> Result<OAuthToken, TokenError> {
        self.post_token(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh),
            ("resource", &self.resource_url()),
        ])
        .await
    }

    pub async fn revoke_token(
        &self,
        client_id: &str,
        token: &str,
        hint: &str,
    ) -> Result<(), AppError> {
        let url = self.endpoint(&["oauth", "mcp", "revoke"])?;
        let form = encode_form(&[
            ("token", token),
            ("token_type_hint", hint),
            ("client_id", client_id),
        ]);
        let resp = self
            .client
            .post(url)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form)
            .send()
            .await
            .map_err(|_| fail("Could not reach Bitrefill."))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(fail("Could not sign out of Bitrefill."))
        }
    }

    async fn post_token(&self, pairs: &[(&str, &str)]) -> Result<OAuthToken, TokenError> {
        let url = self
            .endpoint(&["oauth", "mcp", "token"])
            .map_err(TokenError::Transient)?;
        let form = encode_form(pairs);
        let resp = self
            .client
            .post(url)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form)
            .send()
            .await
            .map_err(|_| TokenError::Transient(fail("Could not reach Bitrefill.")))?;
        let status = resp.status();
        let bytes = read_bounded(
            resp,
            if status.is_success() {
                MAX_RESPONSE
            } else {
                MAX_ERROR_RESPONSE
            },
        )
        .await
        .map_err(|e| TokenError::Transient(e.into_app()))?;
        if !status.is_success() {
            let err = AppError::invalid_argument(format!(
                "Bitrefill sign-in request failed (HTTP {}).",
                status.as_u16()
            ));
            if matches!(
                status,
                StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
            ) || status.is_server_error()
            {
                return Err(TokenError::Transient(err));
            }
            if matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) {
                let text = Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned());
                let oauth_code = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned));
                return match oauth_code.as_deref() {
                    Some("invalid_grant") => Err(TokenError::InvalidGrant(err)),
                    Some("invalid_client") => Err(TokenError::InvalidClient(err)),
                    _ => Err(TokenError::Rejected(err)),
                };
            }
            return Err(TokenError::Rejected(err));
        }
        let text = Zeroizing::new(String::from_utf8(bytes).map_err(|_| {
            TokenError::Rejected(fail("Bitrefill returned an unreadable response."))
        })?);
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            TokenError::Rejected(fail("Bitrefill returned an unreadable JSON response."))
        })?;
        let access = value
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| TokenError::Rejected(fail("Bitrefill did not return an access token.")))?;
        let refresh = value
            .get("refresh_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| Zeroizing::new(s.to_owned()));
        let expires_in = value
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(21_600);
        Ok(OAuthToken {
            access_token: Zeroizing::new(access.to_owned()),
            refresh_token: refresh,
            expires_in,
        })
    }

    async fn call_tool(
        &self,
        token: &str,
        name: &str,
        arguments: Value,
    ) -> Result<Value, ApiError> {
        let mut url = self.endpoint(&["mcp"])?;
        if let Some(code) = &self.affiliate_code {
            url.query_pairs_mut().append_pair("ref", code);
        }
        let rpc = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments,
            }
        });
        let resp = self
            .client
            .post(url)
            .bearer_auth(token)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&rpc)
            .send()
            .await
            .map_err(|_| ApiError::App(fail("Could not reach Bitrefill.")))?;
        let text = read_text_response(resp).await?;

        let rpc_val = parse_mcp_envelope(&text)?;
        if let Some(err) = rpc_val.get("error") {
            let said = err.get("message").and_then(Value::as_str).and_then(company_words);
            return Err(ApiError::App(refused(said)));
        }
        let result = rpc_val
            .get("result")
            .ok_or_else(|| ApiError::App(fail("Bitrefill returned an unexpected response.")))?;
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let content_text = result
            .get("content")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("");

        if is_error {
            return Err(ApiError::App(parse_tool_error(content_text)));
        }
        toon::parse(content_text)
            .map_err(|_| ApiError::App(fail("Bitrefill returned an unreadable catalog response.")))
    }

    pub async fn search_gift_cards(
        &self,
        token: &str,
        country: &str,
    ) -> Result<Vec<(BitrefillMerchant, Option<Url>)>, ApiError> {
        let mut all = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for page in 1..=MAX_SEARCH_PAGES {
            let val = self
                .call_tool(
                    token,
                    "search-products",
                    json!({
                        "query": "*",
                        "intent": "browse gift cards",
                        "country": country,
                        "product_type": "giftcard",
                        "in_stock": true,
                        "page": page,
                        "per_page": SEARCH_PER_PAGE,
                    }),
                )
                .await?;
            let products = val
                .get("products")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let count = products.len();
            for p in products {
                if let Some((m, logo)) = parse_search_product(&p, country)
                    && seen.insert(m.id.clone())
                {
                    all.push((m, logo));
                }
            }
            let total = val.get("found").and_then(Value::as_u64).unwrap_or(0) as usize;
            if count < SEARCH_PER_PAGE || (total > 0 && page * SEARCH_PER_PAGE >= total) {
                break;
            }
        }
        Ok(all)
    }

    pub async fn product_details(
        &self,
        token: &str,
        product_id: &str,
        currency: &str,
    ) -> Result<BitrefillMerchantDetails, ApiError> {
        let req_currency = pricing_currency(currency);
        let val = self
            .call_tool(
                token,
                "get-product-details",
                json!({
                    "product_id": product_id,
                    "currency": req_currency,
                    "language": "en",
                }),
            )
            .await?;
        parse_product_details(&val, product_id).map_err(ApiError::App)
    }

    pub async fn buy_product(
        &self,
        token: &str,
        product_id: &str,
        package_value: &str,
        guest_email: Option<&str>,
        network: dashcore::Network,
    ) -> Result<BuyResponse, ApiError> {
        let mut args = Map::new();
        args.insert(
            "cart_items".to_owned(),
            json!([{ "product_id": product_id, "package_value": package_value }]),
        );
        args.insert("payment_method".to_owned(), Value::String("dash".to_owned()));
        args.insert("return_payment_link".to_owned(), Value::Bool(false));
        if let Some(email) = guest_email {
            args.insert("email".to_owned(), Value::String(email.to_owned()));
        }
        let val = self
            .call_tool(token, "buy-products", Value::Object(args))
            .await?;
        parse_buy_response(&val, network).map_err(ApiError::App)
    }

    pub async fn invoice_status(
        &self,
        token: &str,
        invoice_id: &str,
        access_token: Option<&str>,
        network: dashcore::Network,
    ) -> Result<InvoiceStatusData, ApiError> {
        let mut args = Map::new();
        args.insert("invoice_id".to_owned(), Value::String(invoice_id.to_owned()));
        if let Some(tok) = access_token {
            args.insert(
                "invoice_access_token".to_owned(),
                Value::String(tok.to_owned()),
            );
        }
        let val = self
            .call_tool(token, "get-invoice-by-id", Value::Object(args))
            .await?;
        parse_invoice_status(&val, network).map_err(ApiError::App)
    }

    pub async fn list_invoices(
        &self,
        token: &str,
        limit: u32,
    ) -> Result<Vec<InvoiceSummary>, ApiError> {
        let val = self
            .call_tool(
                token,
                "list-invoices",
                json!({ "limit": limit.clamp(1, 50), "include_orders": true }),
            )
            .await?;
        Ok(parse_invoice_list(&val))
    }
}

/// Waits on a loopback TCP listener for the OAuth 2.1 authorization callback.
pub(super) async fn await_loopback_callback(
    listener: TcpListener,
    expected_state: &str,
    expected_issuer: &str,
    mut cancel_rx: watch::Receiver<bool>,
    timeout: Duration,
) -> Result<String, AppError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let accept = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                return Err(fail("Bitrefill sign-in timed out. Try again."));
            }
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return Err(fail("Bitrefill sign-in was cancelled."));
                }
                continue;
            }
            res = listener.accept() => res.map_err(|_| fail("Could not receive Bitrefill sign-in response."))?,
        };
        let (mut stream, _) = accept;
        let mut buf = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];
        let conn_deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(5));
        let mut got_line = false;
        while buf.len() < CALLBACK_MAX_REQ_BYTES {
            let read_res = tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    return Err(fail("Bitrefill sign-in timed out. Try again."));
                }
                _ = tokio::time::sleep_until(conn_deadline) => {
                    break;
                }
                changed = cancel_rx.changed() => {
                    if changed.is_err() || *cancel_rx.borrow() {
                        return Err(fail("Bitrefill sign-in was cancelled."));
                    }
                    continue;
                }
                res = stream.read(&mut chunk) => res,
            };
            if tokio::time::Instant::now() >= deadline {
                return Err(fail("Bitrefill sign-in timed out. Try again."));
            }
            if tokio::time::Instant::now() >= conn_deadline {
                break;
            }
            match read_res {
                Ok(0) => break,
                Ok(n) => {
                    let take = n.min(CALLBACK_MAX_REQ_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                    if buf.contains(&b'\n') {
                        got_line = true;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(fail("Bitrefill sign-in timed out. Try again."));
        }
        if !got_line {
            continue;
        }
        let req = String::from_utf8_lossy(&buf);
        let target = req
            .lines()
            .next()
            .and_then(|line| {
                let mut parts = line.split_whitespace();
                let method = parts.next()?;
                let path = parts.next()?;
                (method == "GET").then_some(path)
            })
            .unwrap_or("/");
        if target != "/callback" && !target.starts_with("/callback?") {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        }
        let parsed = Url::parse(&format!("http://127.0.0.1{target}"))
            .map_err(|_| fail("Bitrefill returned an invalid sign-in redirect."))?;
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();

        let state = params.get("state").map(String::as_str).unwrap_or("");
        if state != expected_state {
            let html = callback_html(
                "Sign-in mismatch",
                "This sign-in link did not match DashPay Desktop. You can close this tab.",
            );
            let _ = write_html(&mut stream, "400 Bad Request", &html).await;
            continue;
        }

        if let Some(err) = params.get("error") {
            let html = callback_html(
                "Sign-in cancelled",
                "Bitrefill sign-in was not completed. You can close this tab and return to DashPay Desktop.",
            );
            let _ = write_html(&mut stream, "200 OK", &html).await;
            let msg = if err == "access_denied" {
                "Bitrefill sign-in was cancelled."
            } else {
                "Bitrefill could not complete sign-in."
            };
            return Err(fail(msg));
        }
        if let Some(iss) = params.get("iss")
            && iss.trim_end_matches('/') != expected_issuer.trim_end_matches('/')
        {
            let html = callback_html(
                "Sign-in rejected",
                "Unexpected issuer in sign-in callback. You can close this tab.",
            );
            let _ = write_html(&mut stream, "400 Bad Request", &html).await;
            return Err(fail("Bitrefill returned an unexpected sign-in issuer."));
        }
        let Some(code) = params
            .get("code")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && s.len() <= 2048)
        else {
            let html = callback_html(
                "Sign-in incomplete",
                "Bitrefill did not return an authorization code. You can close this tab.",
            );
            let _ = write_html(&mut stream, "400 Bad Request", &html).await;
            return Err(fail("Bitrefill did not return an authorization code."));
        };

        let html = callback_html(
            "Sign-in received",
            "You can close this tab and return to DashPay Desktop to finish signing in.",
        );
        let _ = write_html(&mut stream, "200 OK", &html).await;
        return Ok(code.to_owned());
    }
}

fn callback_html(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;\
         max-width:460px;margin:14vh auto;padding:24px;color:#111;text-align:center}}\
         h1{{font-size:20px;margin:0 0 12px}}p{{color:#444;line-height:1.5}}</style></head>\
         <body><h1>{title}</h1><p>{body}</p></body></html>"
    )
}

async fn write_html(stream: &mut tokio::net::TcpStream, status: &str, html: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Cache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.shutdown().await
}

pub(super) fn logo_url_for_slug(slug: &str) -> Option<Url> {
    if slug.is_empty()
        || slug.len() > 128
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    logo::BITREFILL.parse(&format!(
        "https://cdn.bitrefill.com/primg/w250h100i1/{slug}.png"
    ))
}

fn pricing_currency(currency: &str) -> &'static str {
    let up = currency.trim().to_ascii_uppercase();
    PRICING_CURRENCIES
        .iter()
        .copied()
        .find(|c| *c == up)
        .unwrap_or("USD")
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
    let mut url = Url::parse("https://placeholder.invalid/").expect("fixed url");
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    url.query().unwrap_or("").to_owned()
}

async fn read_bounded(mut resp: reqwest::Response, max: usize) -> Result<Vec<u8>, ApiError> {
    if resp.content_length().is_some_and(|n| n > max as u64) {
        return Err(ApiError::App(fail("Bitrefill returned an oversized response.")));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| ApiError::App(fail("Lost connection to Bitrefill.")))?
    {
        if out.len().saturating_add(chunk.len()) > max {
            return Err(ApiError::App(fail("Bitrefill returned an oversized response.")));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn read_text_response(resp: reqwest::Response) -> Result<String, ApiError> {
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED {
        return Err(ApiError::Unauthorized);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(ApiError::App(fail(
            "Bitrefill is busy right now. Wait a moment and try again.",
        )));
    }
    let bytes = read_bounded(
        resp,
        if status.is_success() {
            MAX_RESPONSE
        } else {
            MAX_ERROR_RESPONSE
        },
    )
    .await?;
    let text = String::from_utf8(bytes)
        .map_err(|_| ApiError::App(fail("Bitrefill returned an unreadable response.")))?;
    if !status.is_success() {
        return Err(ApiError::App(provider_http_error(status, &text)));
    }
    Ok(text)
}

async fn read_json_response(resp: reqwest::Response) -> Result<Value, ApiError> {
    let text = read_text_response(resp).await?;
    serde_json::from_str(&text)
        .map_err(|_| ApiError::App(fail("Bitrefill returned an unreadable JSON response.")))
}

fn provider_http_error(status: StatusCode, body: &str) -> AppError {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        ["error_description", "message", "error"]
            .iter()
            .find_map(|key| company_words(v.get(key)?.as_str()?))
    });
    match said {
        Some(said) => refused(Some(said)),
        None => AppError::invalid_argument(format!("Bitrefill request failed (HTTP {}).", status.as_u16())),
    }
}

/// Bitrefill's refusal and its own words for it.
fn refused(said: Option<String>) -> AppError {
    declined("Bitrefill declined the request. Check the details and try again.", said)
}

fn parse_tool_error(text: &str) -> AppError {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        let status = v
            .get("details")
            .and_then(|d| d.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match status {
            "purchase_limit_reached" => {
                return fail(
                    "Bitrefill guest purchase limit reached. Sign in with your Bitrefill account for higher limits.",
                );
            }
            "verification_required" | "access_denied" => {
                return fail(
                    "Bitrefill requires account verification on bitrefill.com to complete this order.",
                );
            }
            "product_not_available" => {
                return fail("This Bitrefill gift card is currently out of stock.");
            }
            "payment_method_not_accepted" => {
                return fail("Dash payment is currently unavailable for this Bitrefill card.");
            }
            _ => {}
        }
        return refused(v.get("error").and_then(Value::as_str).and_then(company_words));
    }
    refused(company_words(text))
}

fn parse_mcp_envelope(raw: &str) -> Result<Value, ApiError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed)
            .map_err(|_| ApiError::App(fail("Bitrefill returned an unreadable JSON-RPC payload.")));
    }
    let mut fallback: Option<Value> = None;
    for line in trimmed.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            let candidate = rest.trim();
            if candidate.starts_with('{') {
                let val: Value = serde_json::from_str(candidate).map_err(|_| {
                    ApiError::App(fail("Bitrefill returned an unreadable event payload."))
                })?;
                if val.get("result").is_some() || val.get("error").is_some() {
                    return Ok(val);
                }
                fallback = Some(val);
            }
        }
    }
    fallback.ok_or_else(|| {
        ApiError::App(fail("Bitrefill returned an unexpected response format."))
    })
}

pub(super) fn value_to_minor(v: &Value) -> Option<u32> {
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if !f.is_finite() || f <= 0.0 {
        return None;
    }
    let minor = (f * 100.0).round();
    (1.0..=2_000_000_000.0)
        .contains(&minor)
        .then_some(minor as u32)
}

fn parse_search_product(
    v: &Value,
    fallback_country: &str,
) -> Option<(BitrefillMerchant, Option<Url>)> {
    let id = v
        .get("slug")
        .or_else(|| v.get("_id"))
        .or_else(|| v.get("id"))
        .and_then(Value::as_str)?
        .trim();
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let in_stock = v.get("in_stock").and_then(Value::as_bool).unwrap_or(true);
    if !in_stock {
        return None;
    }
    let name = v.get("name").and_then(Value::as_str)?.trim();
    if name.is_empty() {
        return None;
    }
    let currency = v
        .get("currency")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .unwrap_or_else(|| "USD".to_owned());
    let country = v
        .get("countries")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .find(|c| c.eq_ignore_ascii_case(fallback_country))
                .or_else(|| arr.first().and_then(Value::as_str))
        })
        .unwrap_or(fallback_country)
        .to_ascii_uppercase();
    let logo = logo_url_for_slug(id);
    Some((
        BitrefillMerchant {
            id: id.to_owned(),
            name: name.to_owned(),
            country,
            currency,
            in_stock,
        },
        logo,
    ))
}

fn parse_product_details(v: &Value, fallback_id: &str) -> Result<BitrefillMerchantDetails, AppError> {
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or(fallback_id)
        .trim()
        .to_owned();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .trim()
        .to_owned();
    let country = v
        .get("country_code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let currency = v
        .get("currency")
        .and_then(Value::as_str)
        .unwrap_or("USD")
        .trim()
        .to_ascii_uppercase();
    let in_stock = v.get("in_stock").and_then(Value::as_bool).unwrap_or(true);
    let recipient_type = v
        .get("recipient_type")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .trim()
        .to_ascii_lowercase();
    let supports_dash = v
        .get("payment_methods")
        .and_then(|pm| pm.get("address_based"))
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .any(|m| m.eq_ignore_ascii_case("dash"))
        });

    let mut packages = Vec::new();
    if let Some(arr) = v.get("packages").and_then(Value::as_array) {
        for item in arr {
            let pkg_val = match item.get("package_value") {
                Some(Value::String(s)) => s.trim().to_owned(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            let Some(face_minor) = value_to_minor(&Value::String(pkg_val.clone())) else {
                continue;
            };
            let pkg_currency = item
                .get("package_currency")
                .and_then(Value::as_str)
                .unwrap_or(&currency)
                .trim()
                .to_ascii_uppercase();
            let pay_currency = item
                .get("payment_currency")
                .and_then(Value::as_str)
                .unwrap_or(&pkg_currency)
                .trim()
                .to_ascii_uppercase();
            let payment_minor = item
                .get("payment_price")
                .and_then(value_to_minor)
                .filter(|_| pay_currency == pkg_currency);
            packages.push(BitrefillPackage {
                package_value: pkg_val,
                face_minor,
                payment_minor,
            });
        }
    }
    packages.sort_by_key(|p| p.face_minor);
    packages.dedup_by_key(|p| p.face_minor);

    let (min_minor, max_minor, step_minor) = if let Some(r) = v.get("range").and_then(Value::as_object)
    {
        let min = r.get("min").and_then(value_to_minor);
        let max = r.get("max").and_then(value_to_minor);
        let step = r.get("step").and_then(value_to_minor).unwrap_or(100);
        match (min, max) {
            (Some(lo), Some(hi)) if lo <= hi => (Some(lo), Some(hi), Some(step)),
            _ => (None, None, None),
        }
    } else {
        (None, None, None)
    };

    let instructions = v
        .get("instructions")
        .and_then(Value::as_str)
        .map(strip_html_to_text)
        .filter(|s| !s.is_empty());

    Ok(BitrefillMerchantDetails {
        id,
        name,
        country,
        currency,
        in_stock,
        supports_dash: supports_dash && recipient_type == "none",
        packages,
        min_minor,
        max_minor,
        step_minor,
        instructions,
        links: Vec::new(),
    })
}

fn parse_buy_response(v: &Value, network: dashcore::Network) -> Result<BuyResponse, AppError> {
    let root = v.get("response").unwrap_or(v);
    let invoice_id = root
        .get("invoice_id")
        .or_else(|| root.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| fail("Bitrefill did not return an invoice identifier."))?
        .to_owned();
    let invoice_access_token = root
        .get("invoice_access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_owned()));
    let expiration_minutes = root
        .get("expiration_minutes")
        .and_then(Value::as_u64)
        .unwrap_or(15)
        .clamp(1, 60);
    let payment_link = root
        .get("payment_link")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let payment_uri = extract_root_dash_payment_uri(root, network)?
        .ok_or_else(|| fail("Bitrefill did not return Dash payment instructions."))?;
    Ok(BuyResponse {
        invoice_id,
        invoice_access_token,
        expiration_minutes,
        payment_uri,
        payment_link,
    })
}

fn json_str_or_int(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_owned())
        }
        Value::Number(n) => n
            .as_i64()
            .map(|x| x.to_string())
            .or_else(|| n.as_u64().map(|x| x.to_string())),
        _ => None,
    }
}

fn parse_timestamp_secs(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return Some(if n > 10_000_000_000 { n / 1000 } else { n });
    }
    let s = v.as_str()?.trim();
    if let Ok(n) = s.parse::<u64>() {
        return Some(if n > 10_000_000_000 { n / 1000 } else { n });
    }
    parse_iso8601_utc(s)
}

fn parse_iso8601_utc(s: &str) -> Option<u64> {
    // Handles YYYY-MM-DDTHH:MM:SS(.fff)?(Z|±HH:MM|±HHMM) (or space separator).
    if !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || (b[10] != b'T' && b[10] != b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: u32 = s[11..13].parse().ok()?;
    let min: u32 = s[14..16].parse().ok()?;
    let sec: u32 = s[17..19].parse().ok()?;
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 {
            return None;
        }
        rest = &after_dot[frac_len..];
    }
    let offset_secs: i64 = if rest.is_empty() || rest.eq_ignore_ascii_case("Z") {
        0
    } else {
        let sign = rest.bytes().next().filter(|&c| c == b'+' || c == b'-')?;
        let tz = &rest[1..];
        let (hh, mm) = if tz.len() == 5 && tz.as_bytes()[2] == b':' {
            (&tz[0..2], &tz[3..5])
        } else if tz.len() == 4 {
            (&tz[0..2], &tz[2..4])
        } else {
            return None;
        };
        if !hh.bytes().all(|b| b.is_ascii_digit()) || !mm.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (tz_h, tz_m) = (hh.parse::<i64>().ok()?, mm.parse::<i64>().ok()?);
        if !(0..=23).contains(&tz_h) || !(0..=59).contains(&tz_m) {
            return None;
        }
        let mag = tz_h * 3600 + tz_m * 60;
        if sign == b'+' { mag } else { -mag }
    };
    // Howard Hinnant's civil-from-days inverse (days since 1970-01-01).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let utc = days * 86_400 + hour as i64 * 3600 + min as i64 * 60 + sec.min(59) as i64 - offset_secs;
    u64::try_from(utc).ok()
}

fn is_bitrefill_host(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.domain().map(str::to_ascii_lowercase))
        .is_some_and(|d| d == "bitrefill.com" || d.ends_with(".bitrefill.com"))
}

fn parse_invoice_status(
    v: &Value,
    network: dashcore::Network,
) -> Result<InvoiceStatusData, AppError> {
    let root = v.get("response").unwrap_or(v);
    let status = root
        .get("invoice_status")
        .or_else(|| root.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .trim()
        .to_ascii_lowercase();
    let payment_uri = match extract_root_dash_payment_uri(root, network) {
        Ok(uri) => uri,
        Err(err) if matches!(status.as_str(), "unpaid" | "awaiting_payment") => {
            return Err(err);
        }
        Err(_) => None,
    };

    let first_order = root
        .get("orders")
        .and_then(Value::as_array)
        .and_then(|a| a.first());
    let merchant_name = first_order.and_then(|o| {
        o.get("product")
            .and_then(|p| p.get("name"))
            .or_else(|| o.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    });
    let currency = first_order.and_then(|o| {
        o.get("product")
            .and_then(|p| p.get("currency"))
            .or_else(|| o.get("currency"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
    });
    let face_minor = first_order
        .and_then(|o| {
            o.get("product")
                .and_then(|p| p.get("value"))
                .or_else(|| o.get("value"))
        })
        .and_then(value_to_minor);

    let mut cards = Vec::new();
    if let Some(orders) = root.get("orders").and_then(Value::as_array) {
        for o in orders {
            let o = &unfold_keys(o);
            let fallback_access_link = o
                .get("access_link")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            for r in read_redemptions(o.get("redemption_info")) {
                let code = r.code;
                // When the claim code is already present, suppress Bitrefill's generic order
                // receipt link (`access_link` / bitrefill.com) so users aren't pushed off-app.
                let claim_link = match r.link.as_deref() {
                    Some(link) if code.is_none() || !is_bitrefill_host(link) => {
                        Some(link.to_owned())
                    }
                    _ if code.is_none() => fallback_access_link.map(str::to_owned),
                    _ => None,
                };
                cards.push(InvoiceOrderCard {
                    code,
                    pin: r.pin,
                    claim_link,
                    instructions: r.instructions,
                    barcode: r.barcode,
                    expires: r.expires,
                    extras: r.extras,
                });
            }
        }
    }

    Ok(InvoiceStatusData {
        status,
        payment_uri,
        merchant_name,
        currency,
        face_minor,
        cards,
    })
}

/// One delivered card's redemption data, read so that no value Bitrefill sent
/// is dropped: the known fields go to their place, everything else to
/// labelled rows.
#[derive(Default)]
struct Redemption {
    code: Option<String>,
    pin: Option<String>,
    link: Option<String>,
    instructions: Option<String>,
    barcode: Option<GiftBarcode>,
    expires: Option<String>,
    extras: Vec<GiftCardField>,
}

/// `redemption_info` keys Bitrefill documents; any other key is still shown,
/// and its name is logged at debug.
const DOCUMENTED_REDEMPTION_KEYS: &[&str] = &[
    "code",
    "pin",
    "link",
    "instructions",
    "barcode_format",
    "barcode_value",
    "expiration_date",
    "extra_fields",
    "other",
];
const MAX_EXTRA_ROWS: usize = 64;
const MAX_EXTRA_DEPTH: usize = 4;

/// One card per `redemption_info` object (an array holds several), or none
/// when the order carries no redemption block.
fn read_redemptions(ri: Option<&Value>) -> Vec<Redemption> {
    match ri {
        None | Some(Value::Null) => vec![Redemption::default()],
        Some(Value::Array(items)) if !items.is_empty() => {
            items.iter().map(|item| read_redemption(Some(item))).collect()
        }
        other => vec![read_redemption(other)],
    }
}

fn read_redemption(ri: Option<&Value>) -> Redemption {
    let mut out = Redemption::default();
    let map = match ri {
        Some(Value::Object(map)) => map,
        Some(Value::String(text)) => {
            out.instructions = Some(strip_html_to_text(text)).filter(|s| !s.is_empty());
            return out;
        }
        Some(other) => {
            let _ = collect_extras(other, &mut vec!["redemption_info"], &mut out.extras, 0);
            return out;
        }
        None => return out,
    };
    let extra = map.get("extra_fields").and_then(Value::as_object);
    let mut used_extra: Vec<&str> = Vec::new();
    let mut from_extra = |key: &'static str| {
        let found = extra.and_then(|e| e.get(key)).and_then(scalar_text);
        if found.is_some() {
            used_extra.push(key);
        }
        found
    };
    let raw_code = map.get("code").and_then(scalar_text).or_else(|| from_extra("code"));
    let raw_pin = map.get("pin").and_then(scalar_text).or_else(|| from_extra("pin"));
    // Bitrefill puts single-field gift card claim codes (e.g. Amazon) into `pin`
    // with `code` absent; promote single-field `pin` to `code` so the UI shows it
    // as the primary gift card code rather than a secondary PIN. A `code` that is
    // present but not a plain value (several codes) keeps the PIN a PIN.
    let code_sent = map.contains_key("code") || extra.is_some_and(|e| e.contains_key("code"));
    (out.code, out.pin) = match (raw_code, raw_pin) {
        (Some(c), p) => (Some(c), p),
        (None, p) if !code_sent => (p, None),
        (None, p) => (None, p),
    };
    out.link = map.get("link").and_then(scalar_text);
    out.instructions = match map.get("instructions") {
        Some(Value::String(text)) => Some(strip_html_to_text(text)),
        Some(v) => scalar_text(v),
        None => None,
    }
    .filter(|s| !s.is_empty());
    out.expires = map.get("expiration_date").and_then(scalar_text);
    let format = map.get("barcode_format").and_then(scalar_text);
    // A key counts as placed only when its value was read into a field;
    // anything else (an array of codes, a list of steps) becomes rows.
    let mut placed: Vec<&str> = [
        ("code", map.get("code").and_then(scalar_text).is_some()),
        ("pin", map.get("pin").and_then(scalar_text).is_some()),
        ("link", out.link.is_some()),
        ("instructions", out.instructions.is_some()),
        ("expiration_date", out.expires.is_some()),
    ]
    .into_iter()
    .filter_map(|(key, read)| read.then_some(key))
    .collect();
    if let Some(value) = map.get("barcode_value").and_then(scalar_text) {
        out.barcode = GiftBarcode::new(format.as_deref().unwrap_or(""), &value);
        if out.barcode.is_some() {
            placed.extend(["barcode_value", "barcode_format"]);
        }
    }
    let mut complete = true;
    for (key, value) in map {
        let key = key.as_str();
        if placed.contains(&key) {
            continue;
        }
        if key == "extra_fields"
            && let Value::Object(fields) = value
        {
            for (k, v) in fields {
                if !used_extra.contains(&k.as_str()) {
                    complete &= collect_extras(v, &mut vec![k.as_str()], &mut out.extras, 0);
                }
            }
            continue;
        }
        complete &= collect_extras(value, &mut vec![key], &mut out.extras, 0);
    }
    if !complete {
        // For support, once: it is read again and again.
        static SAID: std::sync::Once = std::sync::Once::new();
        let rows = out.extras.len();
        SAID.call_once(|| tracing::warn!(target: "dw_app", rows, "an answer has more fields than are shown"));
    }
    let unknown: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|k| !DOCUMENTED_REDEMPTION_KEYS.contains(k))
        .collect();
    if !unknown.is_empty() {
        tracing::debug!(fields = ?unknown, "Bitrefill sent undocumented redemption fields; shown as labelled rows");
    }
    out
}

/// Expands TOON's folded keys (`redemption_info.pin: …`, which an encoder
/// may write for a single-key object) back into nested objects, so a folded
/// field is read where it belongs. A dotted key that would collide with a
/// non-object value is kept as it came.
fn unfold_keys(v: &Value) -> Value {
    let Value::Object(map) = v else {
        return v.clone();
    };
    let mut out = Map::new();
    let mut folded = Vec::new();
    for (key, value) in map {
        let value = unfold_keys(value);
        match key.split_once('.') {
            Some((head, rest)) if !head.is_empty() && !rest.is_empty() => {
                folded.push((key.clone(), head.to_owned(), rest.to_owned(), value));
            }
            _ => {
                out.insert(key.clone(), value);
            }
        }
    }
    for (key, head, rest, value) in folded {
        let inner = unfold_keys(&Value::Object(Map::from_iter([(rest, value.clone())])));
        match out.get_mut(&head) {
            None => {
                out.insert(head, inner);
            }
            Some(Value::Object(existing)) => {
                if let Value::Object(inner) = inner {
                    for (k, v) in inner {
                        existing.entry(k).or_insert(v);
                    }
                }
            }
            Some(_) => {
                out.insert(key, value);
            }
        }
    }
    Value::Object(out)
}

/// A scalar as display text: strings trimmed, numbers and booleans as written.
fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_owned()).filter(|t| !t.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Adds `value` as labelled rows; false when the display limits cut some.
#[must_use]
fn collect_extras<'a>(
    value: &'a Value,
    path: &mut Vec<&'a str>,
    out: &mut Vec<GiftCardField>,
    depth: usize,
) -> bool {
    if out.len() >= MAX_EXTRA_ROWS || depth > MAX_EXTRA_DEPTH {
        return false;
    }
    match value {
        Value::Object(map) => {
            let mut complete = true;
            for (k, v) in map {
                path.push(k.as_str());
                complete &= collect_extras(v, path, out, depth + 1);
                path.pop();
            }
            complete
        }
        Value::Array(items) => {
            let mut complete = true;
            for item in items {
                complete &= collect_extras(item, path, out, depth + 1);
            }
            complete
        }
        scalar => {
            if let Some(value) = scalar_text(scalar) {
                out.push(GiftCardField {
                    label: field_label(path),
                    value,
                });
            }
            true
        }
    }
}

/// `security_code` → "Security code"; a nested key joins its parents.
fn field_label(path: &[&str]) -> String {
    let words: Vec<String> = path
        .iter()
        .map(|key| {
            let mut word = String::new();
            let mut prev_lower = false;
            for ch in key.trim().chars() {
                if matches!(ch, '_' | '-' | '.' | ' ') {
                    if !word.is_empty() && !word.ends_with(' ') {
                        word.push(' ');
                    }
                    prev_lower = false;
                    continue;
                }
                if ch.is_uppercase() && prev_lower {
                    word.push(' ');
                }
                prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
                word.extend(ch.to_lowercase());
            }
            word.trim().to_owned()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let joined = words.join(" · ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Detail".to_owned(),
    }
}

fn parse_invoice_list(v: &Value) -> Vec<InvoiceSummary> {
    let arr = v
        .get("invoices")
        .or_else(|| v.get("data"))
        .and_then(Value::as_array);
    let Some(items) = arr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(id) = item
            .get("invoice_id")
            .or_else(|| item.get("id"))
            .and_then(json_str_or_int)
        else {
            continue;
        };
        let status = item
            .get("invoice_status")
            .or_else(|| item.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .trim()
            .to_ascii_lowercase();
        let first_order = item
            .get("orders")
            .and_then(Value::as_array)
            .and_then(|a| a.first());
        let merchant_name = first_order
            .and_then(|o| {
                o.get("product")
                    .and_then(|p| p.get("name"))
                    .or_else(|| o.get("name"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("Bitrefill Gift Card")
            .trim()
            .to_owned();
        let currency = first_order
            .and_then(|o| {
                o.get("product")
                    .and_then(|p| p.get("currency"))
                    .or_else(|| o.get("currency"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("USD")
            .trim()
            .to_ascii_uppercase();
        let face_minor = first_order
            .and_then(|o| {
                o.get("product")
                    .and_then(|p| p.get("value"))
                    .or_else(|| o.get("value"))
            })
            .and_then(value_to_minor)
            .unwrap_or(0);
        let created_at = item
            .get("created_time")
            .or_else(|| item.get("created_at"))
            .and_then(parse_timestamp_secs)
            .unwrap_or(0);
        out.push(InvoiceSummary {
            invoice_id: id,
            status,
            created_at,
            merchant_name,
            currency,
            face_minor,
        });
    }
    out
}

pub(super) fn parse_alt_base_duffs(payment_info: &Value) -> Result<Option<u64>, AppError> {
    let Some(base) = payment_info.get("altBasePrice") else {
        return Ok(None);
    };
    let duffs = match base {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
    .filter(|&d| d > 0)
    .ok_or_else(|| fail("Bitrefill returned an unreadable Dash payment amount."))?;
    Ok(Some(duffs))
}

fn parse_altcoin_price_str(payment_info: &Value) -> Result<Option<String>, AppError> {
    let Some(v) = payment_info.get("altcoinPrice") else {
        return Ok(None);
    };
    let s = match v {
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
    .ok_or_else(|| fail("Bitrefill returned an unreadable Dash payment amount."))?;
    Ok(Some(s))
}

fn extract_root_dash_payment_uri(
    root: &Value,
    network: dashcore::Network,
) -> Result<Option<String>, AppError> {
    let mut chosen: Option<(String, super::GiftInvoice)> = None;
    for key in ["payment_info", "payment"] {
        let Some(val) = root.get(key) else {
            continue;
        };
        if val.is_null() {
            continue;
        }
        let uri = extract_dash_payment_uri(val, network)?;
        let parsed = super::GiftInvoice::parse(&uri, network)?;
        if let Some((_, first)) = &chosen {
            if parsed.address() != first.address() || parsed.duffs() != first.duffs() {
                return Err(fail(
                    "Bitrefill returned conflicting Dash payment instructions.",
                ));
            }
        } else {
            chosen = Some((uri, parsed));
        }
    }
    Ok(chosen.map(|(uri, _)| uri))
}

fn extract_dash_payment_uri(
    payment_info: &Value,
    network: dashcore::Network,
) -> Result<String, AppError> {
    if !payment_info.is_object() {
        return Err(fail(
            "Bitrefill returned unreadable Dash payment instructions.",
        ));
    }
    let alt_base_duffs = parse_alt_base_duffs(payment_info)?;
    let altcoin_price = parse_altcoin_price_str(payment_info)?;
    let raw_address = match payment_info.get("address") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty()
                || !trimmed.bytes().all(|b| b.is_ascii_alphanumeric())
                || trimmed
                    .parse::<dashcore::Address<dashcore::address::NetworkUnchecked>>()
                    .ok()
                    .and_then(|a| a.require_network(network).ok())
                    .is_none()
            {
                return Err(fail(
                    "Bitrefill returned an unreadable Dash payment address.",
                ));
            }
            Some(trimmed)
        }
        Some(_) => {
            return Err(fail(
                "Bitrefill returned an unreadable Dash payment address.",
            ));
        }
    };

    let mut chosen_uri: Option<(String, super::GiftInvoice)> = None;
    for key in ["BIP21", "bip21", "paymentUri", "payment_uri"] {
        let Some(val) = payment_info.get(key) else {
            continue;
        };
        if val.is_null() {
            continue;
        }
        let trimmed = val
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| fail("Bitrefill returned an unreadable Dash payment URI."))?;
        let parsed = super::GiftInvoice::parse(trimmed, network)?;
        if let Some((_, first)) = &chosen_uri {
            if parsed.address() != first.address() || parsed.duffs() != first.duffs() {
                return Err(fail(
                    "Bitrefill returned conflicting Dash payment instructions.",
                ));
            }
        } else {
            chosen_uri = Some((trimmed.to_owned(), parsed));
        }
    }

    if let Some((uri, parsed)) = chosen_uri {
        if let Some(addr) = raw_address
            && addr != parsed.address()
        {
            return Err(fail(
                "Bitrefill returned conflicting Dash payment addresses.",
            ));
        }
        if let Some(expected_duffs) = alt_base_duffs
            && parsed.duffs() != expected_duffs
        {
            return Err(fail(
                "Bitrefill returned conflicting Dash payment amounts.",
            ));
        }
        if let Some(alt_str) = altcoin_price.as_deref() {
            let alt_uri = format!("dash:{}?amount={alt_str}", parsed.address());
            let parsed_alt = super::GiftInvoice::parse(&alt_uri, network)?;
            if parsed_alt.duffs() != parsed.duffs() {
                return Err(fail(
                    "Bitrefill returned conflicting Dash payment amounts.",
                ));
            }
        }
        return Ok(uri);
    }

    let address =
        raw_address.ok_or_else(|| fail("Bitrefill did not return a Dash payment address."))?;
    let altcoin_uri = altcoin_price.map(|s| format!("dash:{address}?amount={s}"));

    let uri = match (alt_base_duffs, altcoin_uri) {
        (Some(duffs), Some(alt_uri)) => {
            let parsed_alt = super::GiftInvoice::parse(&alt_uri, network)?;
            if parsed_alt.duffs() != duffs {
                return Err(fail(
                    "Bitrefill returned conflicting Dash payment amounts.",
                ));
            }
            format!("dash:{address}?amount={}", format_dash_amount(duffs))
        }
        (Some(duffs), None) => format!("dash:{address}?amount={}", format_dash_amount(duffs)),
        (None, Some(alt_uri)) => alt_uri,
        (None, None) => return Err(fail("Bitrefill did not return a Dash payment amount.")),
    };

    let parsed = super::GiftInvoice::parse(&uri, network)?;
    if parsed.address() != address {
        return Err(fail(
            "Bitrefill returned conflicting Dash payment addresses.",
        ));
    }
    if let Some(expected_duffs) = alt_base_duffs
        && parsed.duffs() != expected_duffs
    {
        return Err(fail(
            "Bitrefill returned conflicting Dash payment amounts.",
        ));
    }
    Ok(uri)
}

fn format_dash_amount(duffs: u64) -> String {
    let whole = duffs / 100_000_000;
    let frac = duffs % 100_000_000;
    if frac == 0 {
        whole.to_string()
    } else {
        let s = format!("{whole}.{frac:08}");
        s.trim_end_matches('0').to_owned()
    }
}

pub(super) fn strip_html_to_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag_buf.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let tag = tag_buf.trim().to_ascii_lowercase();
                let name = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("");
                if matches!(name, "br" | "p" | "li" | "div" | "ol" | "ul") && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            _ if in_tag => tag_buf.push(ch),
            _ => out.push(ch),
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let lines: Vec<String> = decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// Minimal parser for Bitrefill's TOON (Token-Oriented Object Notation) text
/// responses into `serde_json::Value`. Also accepts plain JSON directly.
pub(crate) mod toon {
    use serde_json::{Map, Number, Value};

    use super::MAX_TOON_DEPTH;

    pub fn parse(input: &str) -> Result<Value, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(Value::Object(Map::new()));
        }
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            return serde_json::from_str::<Value>(trimmed)
                .map_err(|_| "Malformed JSON payload".to_owned());
        }
        let lines: Vec<(usize, &str)> = input
            .lines()
            .filter_map(|line| {
                let stripped = line.trim_end_matches('\r');
                if stripped.trim().is_empty() {
                    return None;
                }
                let indent = stripped.bytes().take_while(|&b| b == b' ').count();
                Some((indent, &stripped[indent..]))
            })
            .collect();
        let mut idx = 0;
        let obj = parse_object(&lines, &mut idx, 0, 0)?;
        Ok(Value::Object(obj))
    }

    fn parse_object(
        lines: &[(usize, &str)],
        idx: &mut usize,
        min_indent: usize,
        depth: usize,
    ) -> Result<Map<String, Value>, String> {
        if depth > MAX_TOON_DEPTH {
            return Err("TOON nesting limit exceeded".to_owned());
        }
        let mut map = Map::new();
        while *idx < lines.len() {
            let (indent, text) = lines[*idx];
            if indent < min_indent {
                break;
            }
            if indent > min_indent && !map.is_empty() {
                break;
            }
            if text.starts_with("- ") {
                break;
            }
            let Some((raw_key, rest)) = split_key_value(text) else {
                *idx += 1;
                continue;
            };
            *idx += 1;
            let (key, header) = parse_key_header(raw_key);
            let value = parse_entry_value(header, rest, lines, idx, indent, depth + 1)?;
            map.insert(key, value);
        }
        Ok(map)
    }

    enum KeyHeader<'a> {
        Plain,
        Array,
        Tabular(Vec<&'a str>),
    }

    fn unquote_key(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.starts_with('"')
            && trimmed.ends_with('"')
            && trimmed.len() >= 2
            && let Ok(unquoted) = serde_json::from_str::<String>(trimmed)
        {
            return unquoted;
        }
        trimmed.to_owned()
    }

    fn parse_key_header(raw: &str) -> (String, KeyHeader<'_>) {
        let trimmed = raw.trim();
        if let Some(bracket) = trimmed.find('[') {
            let name = unquote_key(&trimmed[..bracket]);
            let after_bracket = &trimmed[bracket..];
            if let (Some(open), Some(close)) = (after_bracket.find('{'), after_bracket.rfind('}'))
                && open < close
            {
                let cols = after_bracket[open + 1..close]
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                return (name, KeyHeader::Tabular(cols));
            }
            return (name, KeyHeader::Array);
        }
        (unquote_key(trimmed), KeyHeader::Plain)
    }

    fn parse_entry_value(
        header: KeyHeader<'_>,
        rest: &str,
        lines: &[(usize, &str)],
        idx: &mut usize,
        parent_indent: usize,
        depth: usize,
    ) -> Result<Value, String> {
        if depth > MAX_TOON_DEPTH {
            return Err("TOON nesting limit exceeded".to_owned());
        }
        let rest_trimmed = rest.trim();
        match header {
            KeyHeader::Tabular(cols) => {
                let mut rows = Vec::new();
                while *idx < lines.len() && lines[*idx].0 > parent_indent {
                    let (_, row_line) = lines[*idx];
                    *idx += 1;
                    let fields = split_csv_row(row_line);
                    let mut row = Map::new();
                    for (col, val) in cols.iter().zip(fields) {
                        row.insert((*col).to_owned(), val);
                    }
                    rows.push(Value::Object(row));
                }
                Ok(Value::Array(rows))
            }
            KeyHeader::Array => {
                if !rest_trimmed.is_empty() {
                    if rest_trimmed == "[]" {
                        return Ok(Value::Array(Vec::new()));
                    }
                    return Ok(Value::Array(split_csv_row(rest_trimmed)));
                }
                let mut items = Vec::new();
                while *idx < lines.len() && lines[*idx].0 > parent_indent {
                    let (item_indent, line) = lines[*idx];
                    if let Some(after_dash) = line.strip_prefix("- ") {
                        *idx += 1;
                        if let Some((first_key, first_rest)) = split_key_value(after_dash) {
                            let mut obj = Map::new();
                            let (k, h) = parse_key_header(first_key);
                            let v = parse_entry_value(
                                h,
                                first_rest,
                                lines,
                                idx,
                                item_indent + 2,
                                depth + 1,
                            )?;
                            obj.insert(k, v);
                            if *idx < lines.len() && lines[*idx].0 > item_indent {
                                let child_indent = lines[*idx].0;
                                let extra = parse_object(lines, idx, child_indent, depth + 1)?;
                                obj.extend(extra);
                            }
                            items.push(Value::Object(obj));
                        } else {
                            items.push(parse_scalar(after_dash));
                        }
                    } else if line == "-" {
                        *idx += 1;
                        if *idx < lines.len() && lines[*idx].0 > item_indent {
                            let child_indent = lines[*idx].0;
                            let obj = parse_object(lines, idx, child_indent, depth + 1)?;
                            items.push(Value::Object(obj));
                        }
                    } else {
                        break;
                    }
                }
                Ok(Value::Array(items))
            }
            KeyHeader::Plain => {
                if rest_trimmed == "[]" {
                    return Ok(Value::Array(Vec::new()));
                }
                if !rest_trimmed.is_empty() {
                    return Ok(parse_scalar(rest_trimmed));
                }
                if *idx < lines.len() && lines[*idx].0 > parent_indent {
                    let child_indent = lines[*idx].0;
                    if lines[*idx].1.starts_with("- ") || lines[*idx].1 == "-" {
                        return parse_entry_value(
                            KeyHeader::Array,
                            "",
                            lines,
                            idx,
                            parent_indent,
                            depth + 1,
                        );
                    }
                    let obj = parse_object(lines, idx, child_indent, depth + 1)?;
                    return Ok(Value::Object(obj));
                }
                Ok(Value::Null)
            }
        }
    }

    fn split_key_value(line: &str) -> Option<(&str, &str)> {
        let mut in_quotes = false;
        let mut escaped = false;
        for (i, ch) in line.char_indices() {
            if in_quotes {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_quotes = false;
                }
                continue;
            }
            if ch == '"' {
                in_quotes = true;
            } else if ch == ':' {
                let after = &line[i + 1..];
                if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
                    return Some((&line[..i], after));
                }
            }
        }
        None
    }

    fn split_csv_row(line: &str) -> Vec<Value> {
        let mut values = Vec::new();
        let mut start = 0;
        let mut in_quotes = false;
        let mut escaped = false;
        for (i, ch) in line.char_indices() {
            if in_quotes {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_quotes = false;
                }
                continue;
            }
            match ch {
                '"' => in_quotes = true,
                ',' => {
                    values.push(parse_scalar(&line[start..i]));
                    start = i + 1;
                }
                _ => {}
            }
        }
        if start <= line.len() {
            values.push(parse_scalar(&line[start..]));
        }
        values
    }

    fn is_strict_json_int(s: &str) -> bool {
        let digits = s.strip_prefix('-').unwrap_or(s);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        digits.len() == 1 || !digits.starts_with('0')
    }

    fn is_strict_json_decimal(s: &str) -> bool {
        let Some((int_part, frac_part)) = s.split_once('.') else {
            return false;
        };
        is_strict_json_int(int_part)
            && !frac_part.is_empty()
            && frac_part.bytes().all(|b| b.is_ascii_digit())
    }

    fn parse_scalar(raw: &str) -> Value {
        let s = raw.trim();
        if s.is_empty() || s == "null" {
            return Value::Null;
        }
        if s == "true" {
            return Value::Bool(true);
        }
        if s == "false" {
            return Value::Bool(false);
        }
        if s.starts_with('"')
            && s.ends_with('"')
            && s.len() >= 2
            && let Ok(unquoted) = serde_json::from_str::<String>(s)
        {
            return Value::String(unquoted);
        }
        if is_strict_json_int(s)
            && let Ok(n) = s.parse::<i64>()
        {
            return Value::Number(Number::from(n));
        }
        if is_strict_json_decimal(s)
            && let Ok(f) = s.parse::<f64>()
            && let Some(n) = Number::from_f64(f)
        {
            return Value::Number(n);
        }
        Value::String(s.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorData;

    #[test]
    fn toon_parses_live_search_products_response() {
        let sample = r#"categories[1]{count,highlighted,value}:
  1,online-marketplaces,online-marketplaces
products[2]:
  - _id: walmart-usa
    categories[1]: department-stores
    countries[2]: US,PR
    currency: USD
    in_stock: true
    keywords: []
    name: Walmart USA
    slug: walmart-usa
    type: giftcards
    product_url: "https://www.bitrefill.com/walmart-usa/"
  - _id: amazon_de-germany
    categories[1]: online-marketplaces
    countries[1]: DE
    currency: EUR
    in_stock: true
    keywords[2]: books,prime
    name: Amazon.de Germany
    slug: amazon_de-germany
    type: giftcards
found: 2
page: 1
per_page: 250"#;

        let val = toon::parse(sample).unwrap();
        let products = val["products"].as_array().unwrap();
        assert_eq!(products.len(), 2);
        let (m0, logo0) = parse_search_product(&products[0], "US").unwrap();
        assert_eq!(m0.id, "walmart-usa");
        assert_eq!(m0.name, "Walmart USA");
        assert_eq!(m0.country, "US");
        assert_eq!(m0.currency, "USD");
        assert_eq!(
            logo0.unwrap().as_str(),
            "https://cdn.bitrefill.com/primg/w250h100i1/walmart-usa.png"
        );
        let (m1, _) = parse_search_product(&products[1], "DE").unwrap();
        assert_eq!(m1.currency, "EUR");
        assert_eq!(m1.country, "DE");
    }

    #[test]
    fn toon_parses_live_product_details_with_markup_and_range() {
        let sample = r#"id: amazon_com-usa
name: Amazon.com USA
country_code: US
currency: USD
recipient_type: none
in_stock: true
packages[3]{package_value,package_currency,payment_price,payment_currency}:
  "100",USD,"102.00",USD
  "50",USD,"52.50",USD
  "10",USD,"10.50",USD
range:
  min: 15
  max: 500
  step: 0.01
  currency: USD
instructions: "<p><strong>Step 1:</strong> Go to Amazon.</p><p>Enter code &amp; click Redeem.</p>"
payment_methods:
  address_based[3]: bitcoin,dash,litecoin
  link_only[1]: fiat_card"#;

        let val = toon::parse(sample).unwrap();
        let d = parse_product_details(&val, "amazon_com-usa").unwrap();
        assert_eq!(d.id, "amazon_com-usa");
        assert_eq!(d.country, "US");
        assert!(d.supports_dash);
        assert_eq!(d.packages.len(), 3);
        assert_eq!(d.packages[0].face_minor, 1000);
        assert_eq!(d.packages[0].payment_minor, Some(1050));
        assert_eq!(d.packages[1].face_minor, 5000);
        assert_eq!(d.packages[1].payment_minor, Some(5250));
        assert_eq!(d.packages[2].face_minor, 10000);
        assert_eq!(d.packages[2].payment_minor, Some(10200));

        // Cross-currency pricing (e.g. JPY package priced in USD) must leave payment_minor as None.
        let jpy = json!({
            "id": "amazon_jp-japan",
            "name": "Amazon.co.jp Japan",
            "country": "JP",
            "currency": "JPY",
            "in_stock": true,
            "recipient_type": "none",
            "payment_methods": { "address_based": ["dash"] },
            "packages": [{
                "package_value": "1000",
                "package_currency": "JPY",
                "payment_currency": "USD",
                "payment_price": "7.20"
            }]
        });
        let parsed_jpy = parse_product_details(&jpy, "amazon_jp-japan").unwrap();
        assert_eq!(parsed_jpy.country, "", "a country that isn't said is not guessed");
        assert_eq!(parsed_jpy.packages[0].face_minor, 100_000);
        assert_eq!(parsed_jpy.packages[0].payment_minor, None);
        assert_eq!(d.min_minor, Some(1500));
        assert_eq!(d.max_minor, Some(50000));
        assert_eq!(d.step_minor, Some(1));
        assert_eq!(
            d.instructions.as_deref(),
            Some("Step 1: Go to Amazon.\nEnter code & click Redeem.")
        );
    }

    #[test]
    fn extract_dash_payment_uri_handles_bip21_and_raw_fields() {
        let addr = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
        let bip21 = json!({
            "BIP21": format!("dash:{addr}?amount=0.25"),
            "address": addr,
            "altcoinPrice": "0.25",
        });
        assert_eq!(
            extract_dash_payment_uri(&bip21, dashcore::Network::Mainnet).unwrap(),
            format!("dash:{addr}?amount=0.25")
        );

        let raw = json!({
            "address": addr,
            "altBasePrice": 12_345_678u64,
        });
        assert_eq!(
            extract_dash_payment_uri(&raw, dashcore::Network::Mainnet).unwrap(),
            format!("dash:{addr}?amount=0.12345678")
        );

        assert!(extract_dash_payment_uri(&raw, dashcore::Network::Testnet).is_err());
    }

    #[test]
    fn pkce_flow_generates_valid_s256_challenge() {
        let pkce = PkceFlow::generate().unwrap();
        assert_eq!(pkce.verifier.len(), 43);
        assert_eq!(pkce.challenge.len(), 43);
        assert_eq!(pkce.state.len(), 32);
        let expected = URL_SAFE_NO_PAD.encode(sha256::Hash::hash(pkce.verifier.as_bytes()).as_byte_array());
        assert_eq!(pkce.challenge, expected);
    }

    #[test]
    fn toon_preserves_codes_pins_urls_and_enforces_list_depth() {
        // Numeric PIN, leading-zero code, scientific-notation-like code, and URL list items.
        let sample = "invoice_status: complete\norders[1]:\n  - id: 98765\n    status: delivered\n    redemption_info:\n      code: 42E7\n      pin: 0123\nlinks[1]:\n  - https://redeem.example.com/abc\n";
        let val = toon::parse(sample).unwrap();
        assert_eq!(val["links"][0].as_str(), Some("https://redeem.example.com/abc"));
        let status = parse_invoice_status(&val, dashcore::Network::Mainnet).unwrap();
        assert_eq!(status.cards.len(), 1);
        assert_eq!(status.cards[0].code.as_deref(), Some("42E7"));
        assert_eq!(status.cards[0].pin.as_deref(), Some("0123"));

        // Numeric JSON pin/code also survives.
        let json_val = json!({
            "invoice_status": "complete",
            "orders": [{
                "id": 123,
                "status": "delivered",
                "redemption_info": { "code": 1234567890123456i64, "pin": 4321 }
            }]
        });
        let parsed = parse_invoice_status(&json_val, dashcore::Network::Mainnet).unwrap();
        assert_eq!(parsed.cards[0].code.as_deref(), Some("1234567890123456"));
        assert_eq!(parsed.cards[0].pin.as_deref(), Some("4321"));

        // Deeply nested list items hit MAX_TOON_DEPTH instead of overflowing the stack.
        let mut deep = String::from("root:\n");
        for i in 0..40 {
            deep.push_str(&"    ".repeat(i + 1));
            deep.push_str("- a:\n");
        }
        assert!(toon::parse(&deep).is_err());
    }

    #[test]
    fn parse_invoice_status_rejects_bad_payment_info_while_unpaid() {
        let bad = json!({
            "invoice_status": "unpaid",
            "payment_info": { "BIP21": "dash:not-a-valid-address?amount=0.1" }
        });
        assert!(parse_invoice_status(&bad, dashcore::Network::Mainnet).is_err());

        let wrong_net = json!({
            "invoice_status": "unpaid",
            "payment_info": { "BIP21": "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.1" }
        });
        assert!(parse_invoice_status(&wrong_net, dashcore::Network::Testnet).is_err());
    }

    #[test]
    fn parse_timestamp_and_sse_notifications_are_handled() {
        assert_eq!(parse_timestamp_secs(&json!(1_700_000_000u64)), Some(1_700_000_000));
        assert_eq!(parse_timestamp_secs(&json!(1_700_000_000_000u64)), Some(1_700_000_000));
        assert_eq!(parse_timestamp_secs(&json!("2025-01-02T03:04:05.123Z")), Some(1_735_787_045));

        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}\n";
        let env = parse_mcp_envelope(sse).unwrap();
        assert!(env.get("result").is_some());
    }

    #[test]
    fn parse_invoice_status_promotes_pin_only_code_and_hides_bitrefill_receipt_link() {
        // Real-world Amazon response from Bitrefill: code is in `pin`, `access_link` is bitrefill.com.
        let amazon = json!({
            "invoice_status": "complete",
            "orders": [{
                "id": "ord-amz",
                "status": "delivered",
                "access_link": "https://www.bitrefill.com/order/abc",
                "redemption_info": { "pin": "3E4G-6X8X5P-K4A8" }
            }]
        });
        let parsed = parse_invoice_status(&amazon, dashcore::Network::Mainnet).unwrap();
        assert_eq!(parsed.cards[0].code.as_deref(), Some("3E4G-6X8X5P-K4A8"));
        assert_eq!(parsed.cards[0].pin, None);
        assert_eq!(parsed.cards[0].claim_link, None);

        // Two-field card keeps both code and pin, and keeps non-Bitrefill merchant link.
        let two_field = json!({
            "invoice_status": "complete",
            "orders": [{
                "id": "ord-walmart",
                "status": "delivered",
                "redemption_info": {
                    "code": "6084123456789012",
                    "pin": "1234",
                    "link": "https://www.walmart.com/redeem/xyz"
                }
            }]
        });
        let parsed2 = parse_invoice_status(&two_field, dashcore::Network::Mainnet).unwrap();
        assert_eq!(parsed2.cards[0].code.as_deref(), Some("6084123456789012"));
        assert_eq!(parsed2.cards[0].pin.as_deref(), Some("1234"));
        assert_eq!(
            parsed2.cards[0].claim_link.as_deref(),
            Some("https://www.walmart.com/redeem/xyz")
        );

        // Link-only card (no code or pin) retains access_link.
        let link_only = json!({
            "invoice_status": "complete",
            "orders": [{
                "id": "ord-link",
                "status": "delivered",
                "access_link": "https://www.bitrefill.com/order/link-only",
                "redemption_info": {}
            }]
        });
        let parsed3 = parse_invoice_status(&link_only, dashcore::Network::Mainnet).unwrap();
        assert_eq!(parsed3.cards[0].code, None);
        assert_eq!(
            parsed3.cards[0].claim_link.as_deref(),
            Some("https://www.bitrefill.com/order/link-only")
        );
    }

    #[test]
    fn extract_dash_payment_uri_fails_closed_on_ambiguous_or_conflicting_amounts() {
        let addr = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
        // Generic `price` / `amount` fields without BIP21 or explicit altBasePrice/altcoinPrice are rejected.
        let ambiguous_price = json!({ "address": addr, "price": 5 });
        assert!(extract_dash_payment_uri(&ambiguous_price, dashcore::Network::Mainnet).is_err());
        let ambiguous_amount = json!({ "address": addr, "amount": "5.00" });
        assert!(extract_dash_payment_uri(&ambiguous_amount, dashcore::Network::Mainnet).is_err());

        // Conflicting BIP21 and altBasePrice fail closed.
        let conflict_bip21 = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "altBasePrice": 20_000_000u64,
        });
        assert!(extract_dash_payment_uri(&conflict_bip21, dashcore::Network::Mainnet).is_err());

        // Matching BIP21 and altBasePrice succeed.
        let matching_bip21 = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "altBasePrice": 10_000_000u64,
        });
        assert_eq!(
            extract_dash_payment_uri(&matching_bip21, dashcore::Network::Mainnet).unwrap(),
            format!("dash:{addr}?amount=0.1")
        );

        // Conflicting altBasePrice and altcoinPrice fail closed.
        let conflict_alt = json!({
            "address": addr,
            "altBasePrice": 10_000_000u64,
            "altcoinPrice": "0.2",
        });
        assert!(extract_dash_payment_uri(&conflict_alt, dashcore::Network::Mainnet).is_err());

        // Explicit altcoinPrice without altBasePrice succeeds.
        let altcoin_only = json!({
            "address": addr,
            "altcoinPrice": "0.12345678",
        });
        assert_eq!(
            extract_dash_payment_uri(&altcoin_only, dashcore::Network::Mainnet).unwrap(),
            format!("dash:{addr}?amount=0.12345678")
        );

        // Conflicting BIP21 and altcoinPrice fail closed.
        let conflict_bip21_altcoin = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "altcoinPrice": "0.2",
        });
        assert!(extract_dash_payment_uri(&conflict_bip21_altcoin, dashcore::Network::Mainnet).is_err());

        // Matching BIP21 and altcoinPrice succeed.
        let matching_bip21_altcoin = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "address": addr,
            "altcoinPrice": "0.1",
        });
        assert_eq!(
            extract_dash_payment_uri(&matching_bip21_altcoin, dashcore::Network::Mainnet).unwrap(),
            format!("dash:{addr}?amount=0.1")
        );

        // Conflicting destination address between BIP21 and `address` fails closed.
        let other_addr = "XekiLaxnqpFb2m4NQAEcsKutZcZgcyfo6W";
        let conflict_addr = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "address": other_addr,
        });
        assert!(extract_dash_payment_uri(&conflict_addr, dashcore::Network::Mainnet).is_err());

        // Conflicting destination between BIP21 and paymentUri alias fails closed.
        let conflict_alias = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "paymentUri": format!("dash:{other_addr}?amount=0.1"),
        });
        assert!(extract_dash_payment_uri(&conflict_alias, dashcore::Network::Mainnet).is_err());

        // Non-string explicit address or paymentUri alias fails closed instead of being ignored.
        let numeric_addr = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "address": 12345,
        });
        assert!(extract_dash_payment_uri(&numeric_addr, dashcore::Network::Mainnet).is_err());
        let query_addr = json!({
            "address": format!("{addr}?amount=99.0&x="),
            "altBasePrice": 10_000_000u64,
        });
        assert!(extract_dash_payment_uri(&query_addr, dashcore::Network::Mainnet).is_err());
        let non_str_alias = json!({
            "BIP21": format!("dash:{addr}?amount=0.1"),
            "paymentUri": 42,
        });
        assert!(extract_dash_payment_uri(&non_str_alias, dashcore::Network::Mainnet).is_err());

        // Conflicting `payment_info` and `payment` objects fail closed in both parsers.
        let split_conflict_buy = json!({
            "invoice_id": "inv-split",
            "payment_info": { "BIP21": format!("dash:{addr}?amount=0.1") },
            "payment": { "BIP21": format!("dash:{other_addr}?amount=0.1") },
        });
        assert!(parse_buy_response(&split_conflict_buy, dashcore::Network::Mainnet).is_err());
        let split_conflict_status = json!({
            "invoice_status": "unpaid",
            "payment_info": { "BIP21": format!("dash:{addr}?amount=0.1") },
            "payment": { "address": other_addr, "altBasePrice": 10_000_000u64 },
        });
        assert!(parse_invoice_status(&split_conflict_status, dashcore::Network::Mainnet).is_err());
        let split_matching_buy = json!({
            "invoice_id": "inv-split-ok",
            "payment_info": { "BIP21": format!("dash:{addr}?amount=0.1") },
            "payment": { "address": addr, "altBasePrice": 10_000_000u64 },
        });
        assert_eq!(
            parse_buy_response(&split_matching_buy, dashcore::Network::Mainnet)
                .unwrap()
                .payment_uri,
            format!("dash:{addr}?amount=0.1")
        );

        // ISO-8601 offset timestamps convert to UTC, and malformed/non-ASCII inputs return None without panicking.
        assert_eq!(
            parse_timestamp_secs(&json!("2025-01-02T03:04:05+02:00")),
            Some(1_735_779_845)
        );
        assert_eq!(
            parse_timestamp_secs(&json!("2025-01-02T03:04:05+0200")),
            Some(1_735_779_845)
        );
        assert_eq!(parse_timestamp_secs(&json!("2025-01-02T03:04:05+01:+2")), None);
        assert_eq!(parse_timestamp_secs(&json!("2025-01-02T03:04:0éZ")), None);
        assert_eq!(parse_timestamp_secs(&json!("2025-01-02T03:04:05+99:00")), None);
        assert_eq!(parse_timestamp_secs(&json!("2025-01-02T03:04:05PST")), None);

        // Malformed JSON never falls through to TOON.
        assert!(toon::parse("{\"broken\": ").is_err());
        assert!(toon::parse("[1, 2").is_err());
    }

    /// Delivered `get-invoice-by-id` bodies in the TOON form the MCP endpoint
    /// returns, one per documented `redemption_info` shape.
    mod delivered {
        pub const CODE_AND_PIN: &str = "invoice_id: inv-a\ninvoice_status: complete\norders[1]:\n  - id: ord-a\n    status: delivered\n    redemption_info:\n      code: \"6000123412341234\"\n      pin: \"0482\"\n";
        pub const CODE_PIN_BARCODE: &str = "invoice_id: inv-b\ninvoice_status: complete\norders[1]:\n  - id: ord-b\n    status: delivered\n    product:\n      name: Dunkin' Donuts US\n      value: 5\n      currency: USD\n    redemption_info:\n      code: \"6000123412341234\"\n      pin: \"0482\"\n      instructions: \"Cashier, please scan QR Code.\\nOr key in the card number and PIN.\"\n      barcode_format: QR_CODE\n      barcode_value: \"6000123412341234\"\n      expiration_date: \"2031-12-31T23:59:59.000Z\"\n    access_link: \"https://www.bitrefill.com/order/b\"\n";
        pub const PIN_IN_EXTRA_FIELDS: &str = "invoice_id: inv-c\ninvoice_status: complete\norders[1]:\n  - id: ord-c\n    status: delivered\n    redemption_info:\n      code: \"6000123412341234\"\n      instructions: \"Cashier, please scan QR Code.\"\n      barcode_format: QRCODE\n      barcode_value: \"6000123412341234;0482\"\n      extra_fields:\n        pin: \"0482\"\n        security_code: \"771\"\n      other: \"Balance: 5.00 USD\"\n";
        pub const PIN_ONLY: &str = "invoice_id: inv-d\ninvoice_status: complete\norders[1]:\n  - id: ord-d\n    status: delivered\n    access_link: \"https://www.bitrefill.com/order/d\"\n    redemption_info:\n      pin: 3E4G-6X8X5P-K4A8\n";
        pub const BARCODE_ONLY: &str = "invoice_id: inv-e\ninvoice_status: complete\norders[1]:\n  - id: ord-e\n    status: delivered\n    access_link: \"https://www.bitrefill.com/order/e\"\n    redemption_info:\n      barcode_format: CODE128\n      barcode_value: \"98081562014412\"\n";
        pub const TWO_CARDS: &str = "invoice_id: inv-f\ninvoice_status: complete\norders[2]:\n  - id: ord-f1\n    status: delivered\n    redemption_info:\n      code: \"1111222233334444\"\n      pin: \"0001\"\n  - id: ord-f2\n    status: delivered\n    redemption_info:\n      code: \"5555666677778888\"\n      extra_fields:\n        pin: \"0002\"\n      barcode_format: PDF_417\n      barcode_value: \"5555666677778888\"\n";
        pub const UNQUOTED_NUMERIC: &str = "invoice_id: inv-g\ninvoice_status: complete\norders[1]:\n  - id: ord-g\n    status: delivered\n    redemption_info:\n      code: 6000123412341234\n      pin: 0482\n";
        pub const CODE_IN_EXTRA_FIELDS: &str = "invoice_id: inv-h\ninvoice_status: complete\norders[1]:\n  - id: ord-h\n    status: delivered\n    redemption_info:\n      link: \"https://merchant.example/redeem\"\n      extra_fields:\n        code: TESTCODE-77\n        pin: \"0099\"\n";
        pub const UNKNOWN_BARCODE_FORMAT: &str = "invoice_id: inv-i\ninvoice_status: complete\norders[1]:\n  - id: ord-i\n    status: delivered\n    redemption_info:\n      code: \"4000111122223333\"\n      barcode_format: EAN_13\n      barcode_value: \"4006381333931\"\n";
        pub const FOLDED_KEYS: &str = "invoice_id: inv-k\ninvoice_status: complete\norders[2]:\n  - id: ord-k\n    status: delivered\n    redemption_info:\n      code: \"6000123412341234\"\n      extra_fields.pin: \"0482\"\n  - id: ord-l\n    status: delivered\n    redemption_info.pin: \"7710\"\n";
        pub const ARRAY_VALUES: &str = "invoice_id: inv-m\ninvoice_status: complete\norders[1]:\n  - id: ord-m\n    status: delivered\n    redemption_info:\n      code[2]: XCODE-1,XCODE-2\n      pin: \"0101\"\n      instructions[2]: Step one,Step two\n";
        pub const STRING_REDEMPTION: &str = "invoice_id: inv-j\ninvoice_status: complete\norders[1]:\n  - id: ord-j\n    status: delivered\n    redemption_info: \"Your code is QQ-1234-ZZ. PIN 5521.\"\n";
    }

    fn delivered_cards(body: &str) -> Vec<InvoiceOrderCard> {
        let val = toon::parse(body).unwrap();
        let data = parse_invoice_status(&val, dashcore::Network::Mainnet).unwrap();
        assert_eq!(data.status, "complete");
        data.cards
    }

    /// Every redemption value the provider sent is somewhere in what the
    /// wallet keeps for the card.
    #[test]
    fn delivered_bitrefill_cards_keep_every_redemption_value() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("code + PIN", delivered::CODE_AND_PIN, &["6000123412341234", "0482"]),
            ("code + PIN + barcode + expiry", delivered::CODE_PIN_BARCODE, &["6000123412341234", "0482", "2031-12-31"]),
            ("PIN in extra_fields", delivered::PIN_IN_EXTRA_FIELDS, &["6000123412341234", "0482", "6000123412341234;0482", "771", "Balance: 5.00 USD"]),
            ("PIN only", delivered::PIN_ONLY, &["3E4G-6X8X5P-K4A8"]),
            ("barcode only", delivered::BARCODE_ONLY, &["98081562014412"]),
            ("two cards", delivered::TWO_CARDS, &["1111222233334444", "0001", "5555666677778888", "0002"]),
            ("unquoted numerics", delivered::UNQUOTED_NUMERIC, &["6000123412341234", "0482"]),
            ("code in extra_fields", delivered::CODE_IN_EXTRA_FIELDS, &["TESTCODE-77", "0099", "https://merchant.example/redeem"]),
            ("unknown barcode format", delivered::UNKNOWN_BARCODE_FORMAT, &["4000111122223333", "4006381333931"]),
            ("string redemption_info", delivered::STRING_REDEMPTION, &["QQ-1234-ZZ", "5521"]),
            ("folded keys", delivered::FOLDED_KEYS, &["6000123412341234", "0482", "7710"]),
            ("array values", delivered::ARRAY_VALUES, &["XCODE-1", "XCODE-2", "0101", "Step one", "Step two"]),
        ];
        let mut lost = Vec::new();
        for (name, body, values) in cases {
            let kept = format!("{:?}", delivered_cards(body));
            for v in *values {
                if !kept.contains(v) {
                    lost.push(format!("{name}: {v}"));
                }
            }
        }
        assert!(lost.is_empty(), "redemption values lost: {lost:#?}");
    }

    fn field(label: &str, value: &str) -> GiftCardField {
        GiftCardField { label: label.into(), value: value.into() }
    }

    /// Rows in a stable order: map order depends on serde_json features.
    fn sorted(mut rows: Vec<GiftCardField>) -> Vec<GiftCardField> {
        rows.sort_by(|a, b| (&a.label, &a.value).cmp(&(&b.label, &b.value)));
        rows
    }

    #[test]
    fn delivered_bitrefill_cards_put_each_value_in_its_place() {
        let card = &delivered_cards(delivered::CODE_PIN_BARCODE)[0];
        assert_eq!(card.code.as_deref(), Some("6000123412341234"));
        assert_eq!(card.pin.as_deref(), Some("0482"));
        assert_eq!(card.barcode, GiftBarcode::new("qr", "6000123412341234"));
        assert_eq!(card.expires.as_deref(), Some("2031-12-31T23:59:59.000Z"));
        assert_eq!(
            card.instructions.as_deref(),
            Some("Cashier, please scan QR Code.\nOr key in the card number and PIN.")
        );
        assert_eq!(card.claim_link, None, "the bitrefill.com receipt is not offered beside a code");
        assert!(card.extras.is_empty(), "{:?}", card.extras);

        let card = &delivered_cards(delivered::PIN_IN_EXTRA_FIELDS)[0];
        assert_eq!(card.code.as_deref(), Some("6000123412341234"));
        assert_eq!(card.pin.as_deref(), Some("0482"), "a PIN in extra_fields is the PIN");
        assert_eq!(card.barcode, GiftBarcode::new("qr", "6000123412341234;0482"));
        assert_eq!(sorted(card.extras.clone()), vec![field("Other", "Balance: 5.00 USD"), field("Security code", "771")]);

        let card = &delivered_cards(delivered::PIN_ONLY)[0];
        assert_eq!(card.code.as_deref(), Some("3E4G-6X8X5P-K4A8"));
        assert_eq!(card.pin, None);
        assert_eq!(card.claim_link, None);

        let card = &delivered_cards(delivered::BARCODE_ONLY)[0];
        assert_eq!((card.code.as_deref(), card.pin.as_deref()), (None, None));
        assert_eq!(card.barcode, GiftBarcode::new("code128", "98081562014412"));
        assert_eq!(card.claim_link.as_deref(), Some("https://www.bitrefill.com/order/e"));

        let cards = delivered_cards(delivered::TWO_CARDS);
        assert_eq!(cards.len(), 2);
        assert_eq!((cards[0].code.as_deref(), cards[0].pin.as_deref()), (Some("1111222233334444"), Some("0001")));
        assert_eq!((cards[1].code.as_deref(), cards[1].pin.as_deref()), (Some("5555666677778888"), Some("0002")));
        assert_eq!(cards[1].barcode, GiftBarcode::new("pdf417", "5555666677778888"));

        let card = &delivered_cards(delivered::UNQUOTED_NUMERIC)[0];
        assert_eq!((card.code.as_deref(), card.pin.as_deref()), (Some("6000123412341234"), Some("0482")));

        let card = &delivered_cards(delivered::CODE_IN_EXTRA_FIELDS)[0];
        assert_eq!((card.code.as_deref(), card.pin.as_deref()), (Some("TESTCODE-77"), Some("0099")));
        assert_eq!(card.claim_link.as_deref(), Some("https://merchant.example/redeem"));
        assert!(card.extras.is_empty(), "{:?}", card.extras);

        let card = &delivered_cards(delivered::UNKNOWN_BARCODE_FORMAT)[0];
        let barcode = card.barcode.clone().expect("an unknown symbology keeps its content");
        assert_eq!(barcode, GiftBarcode::new("ean_13", "4006381333931").unwrap());
        assert!(matches!(barcode.format, super::super::BarcodeFormat::Other));

        let cards = delivered_cards(delivered::FOLDED_KEYS);
        assert_eq!((cards[0].code.as_deref(), cards[0].pin.as_deref()), (Some("6000123412341234"), Some("0482")));
        assert_eq!(cards[1].code.as_deref(), Some("7710"), "a lone folded PIN is the code, as unfolded");

        let card = &delivered_cards(delivered::ARRAY_VALUES)[0];
        assert_eq!((card.code.as_deref(), card.pin.as_deref()), (None, Some("0101")));
        assert_eq!(card.instructions, None);
        assert_eq!(
            sorted(card.extras.clone()),
            vec![
                field("Code", "XCODE-1"),
                field("Code", "XCODE-2"),
                field("Instructions", "Step one"),
                field("Instructions", "Step two"),
            ]
        );

        let card = &delivered_cards(delivered::STRING_REDEMPTION)[0];
        assert_eq!(card.instructions.as_deref(), Some("Your code is QQ-1234-ZZ. PIN 5521."));
    }

    #[test]
    fn undocumented_and_undrawable_redemption_values_become_labelled_rows() {
        let val = json!({
            "invoice_status": "complete",
            "orders": [{
                "id": "ord-x",
                "status": "delivered",
                "redemption_info": {
                    "code": "C-1",
                    "pin": "P-1",
                    "serialNumber": 7_700_123,
                    "barcode_value": "bad\u{7}value",
                    "barcode_format": "QR_CODE",
                    "extra_fields": { "code": "C-2", "card": { "cvv": "123" }, "tags": ["a", "b"] }
                }
            }, {
                "id": "ord-y",
                "status": "delivered",
                "redemption_info": [{ "code": "A-1" }, { "code": "A-2", "pin": "0007" }]
            }]
        });
        let cards = parse_invoice_status(&val, dashcore::Network::Mainnet).unwrap().cards;
        assert_eq!(cards.len(), 3);
        assert_eq!((cards[0].code.as_deref(), cards[0].pin.as_deref()), (Some("C-1"), Some("P-1")));
        assert_eq!(cards[0].barcode, None);
        assert_eq!(
            sorted(cards[0].extras.clone()),
            vec![
                field("Barcode format", "QR_CODE"),
                field("Barcode value", "bad\u{7}value"),
                field("Card · cvv", "123"),
                field("Code", "C-2"),
                field("Serial number", "7700123"),
                field("Tags", "a"),
                field("Tags", "b"),
            ]
        );
        assert_eq!(cards[1].code.as_deref(), Some("A-1"));
        assert_eq!((cards[2].code.as_deref(), cards[2].pin.as_deref()), (Some("A-2"), Some("0007")));
    }

    #[test]
    fn a_refusal_keeps_bitrefills_words_apart_from_the_apps() {
        let said = |e: &AppError| match &e.data {
            Some(ErrorData::Reason { reason }) => Some(reason.clone()),
            _ => None,
        };
        const DECLINED: &str = "Bitrefill declined the request. Check the details and try again.";
        let http = provider_http_error(StatusCode::BAD_REQUEST, r#"{"error":"bad_amount","message":"Amount too low"}"#);
        assert_eq!((http.message.as_str(), said(&http).as_deref()), (DECLINED, Some("Amount too low")));
        // Even words that are the app's own say nothing for it.
        for e in [
            parse_tool_error(r#"{"error":"This swap was already sent."}"#),
            parse_tool_error("This swap was already sent."),
        ] {
            assert_eq!((e.message.as_str(), said(&e).as_deref()), (DECLINED, Some("This swap was already sent.")));
        }
        let coded = provider_http_error(StatusCode::BAD_GATEWAY, r#"{"error":"upstream_down"}"#);
        assert_eq!((coded.message.as_str(), said(&coded)), ("Bitrefill request failed (HTTP 502).", None));
        assert_eq!(said(&parse_tool_error(r#"{"details":{"status":"other"}}"#)), None);
    }
}
