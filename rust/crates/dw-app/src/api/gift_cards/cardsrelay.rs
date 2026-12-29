//! CardsRelay gift card client (client API v1). Its orders carry a `dash:`
//! payment URI, so callers verify the address and amount as the other
//! providers do. No API key: every request names the app with a public
//! `X-Client-Id`, and a user signs in with a code sent to their email.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::{Client, Method, StatusCode, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{CardsRelayNetwork, logo};
use crate::error::AppError;

pub(super) const STAGING: &str = "https://api-staging1.cardsrelay.com/";
pub(super) const PRODUCTION: &str = "https://api.cardsrelay.com/";
/// The country of a card that works anywhere.
pub(super) const GLOBAL: &str = "GLOBAL";
const CLIENT_ID: &str = "dcg_desktop";
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const MAX_ERROR_RESPONSE: usize = 64 * 1024;
/// The most cents one card may cost, as CTX's limit.
pub(super) const MAX_CENTS: u32 = 250_000;

pub(super) const ACCESS_REFUSED: &str = "CardsRelay refused access. Sign in again.";
pub(super) const NOT_OFFERED: &str = "This merchant doesn't sell that amount. Choose another amount.";
pub(super) const CURRENCY_CHANGED: &str = "CardsRelay changed this card's currency. Close the card and open it again.";

/// The currencies of the cards the app sells.
const CURRENCIES: [&str; 3] = [USD, "GBP", "EUR"];
/// The currency every payment is priced in, and of a card that names none.
pub(super) const USD: &str = "USD";
/// The countries whose cards are in a list of their own. Asked for any other,
/// CardsRelay leaves out even the cards that work anywhere, which the list
/// without a country has.
const OWN_LIST: [&str; 2] = ["GB", "IT"];

pub(super) fn card_currency(code: &str) -> Option<&'static str> {
    CURRENCIES.into_iter().find(|c| c.eq_ignore_ascii_case(code.trim()))
}

/// A card's face value: `cents` hundredths of `currency`.
#[derive(Clone, Copy)]
pub(super) struct Face<'a> {
    pub cents: u32,
    pub currency: &'a str,
}

/// Why a CardsRelay call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CrError {
    /// No answer, a dropped connection or a timeout: the request may or may
    /// not have reached CardsRelay.
    Unreachable,
    /// 401: CardsRelay refused the token. Only a real refusal is a 401.
    Refused,
    /// 503: a failure on CardsRelay's side; safe to retry.
    Unavailable,
    /// 429, with the seconds to wait.
    RateLimited(u64),
    /// Any other refusal, by its stable code.
    Declined {
        code: String,
        fields: Box<Value>,
        attempts_left: Option<u64>,
        retry_after: Option<u64>,
    },
    /// A body that doesn't parse as the documented shape.
    Malformed,
}

impl CrError {
    /// CardsRelay takes no payment on the network the order asked for, or none
    /// right now.
    pub fn refuses_network(&self) -> bool {
        matches!(self, Self::Declined { code, fields, .. }
            if code == "CRYPTO_UNAVAILABLE" || (code == "VALIDATION_ERROR" && fields.get("network").is_some()))
    }

    /// The refusal of an order for a card in `currency`, whose limits
    /// CardsRelay gives without naming it.
    fn of_card(mut self, currency: &str) -> Self {
        if let Self::Declined { fields, .. } = &mut self
            && let Some(fields) = fields.as_object_mut()
        {
            fields.insert(CARD_CURRENCY.to_owned(), json!(currency));
        }
        self
    }

    pub fn into_app(self) -> AppError {
        let fail = |m: &'static str| AppError::invalid_argument(m);
        match self {
            Self::Unreachable => fail("Could not reach CardsRelay. Try again."),
            Self::Refused => fail(ACCESS_REFUSED),
            Self::Unavailable => fail("CardsRelay is unavailable right now. Try again in a moment."),
            Self::RateLimited(secs) => AppError::invalid_argument(format!(
                "CardsRelay is busy. Try again in {} seconds.",
                secs.clamp(1, 3600)
            )),
            Self::Malformed => fail("CardsRelay returned an unexpected response."),
            Self::Declined { code, fields, attempts_left, .. } => declined(&code, &fields, attempts_left),
        }
    }
}

/// The field of a refused order that [`CrError::of_card`] adds.
const CARD_CURRENCY: &str = "cardCurrency";

fn declined(code: &str, fields: &Value, attempts_left: Option<u64>) -> AppError {
    let fail = |m: &'static str| AppError::invalid_argument(m);
    let field = |name: &str| fields.get(name).and_then(Value::as_str).and_then(fiat_cents);
    let price = |cents: u32| {
        let symbol = match fields.get(CARD_CURRENCY).and_then(Value::as_str) {
            Some("GBP") => '£',
            Some("EUR") => '€',
            _ => '$',
        };
        format!("{symbol}{}", super::cents_text(cents))
    };
    match code {
        "CODE_INVALID" => match attempts_left {
            Some(left) => AppError::invalid_argument(format!(
                "That code is not right. {left} {} left.",
                if left == 1 { "try" } else { "tries" }
            )),
            None => fail("That code is not right."),
        },
        "CODE_EXPIRED" => fail("That code expired. Ask for a new code."),
        "TOO_MANY_ATTEMPTS" => fail("Too many wrong codes. Ask for a new code."),
        "VALIDATION_ERROR" if fields.get("email").is_some() => fail("Enter a valid email address."),
        "VALIDATION_ERROR" if fields.get("code").is_some() => fail("Enter the 6-digit code from the email."),
        "VALIDATION_ERROR" if fields.get("fiatCurrency").is_some() => fail(CURRENCY_CHANGED),
        "VALIDATION_ERROR" if fields.get("refundAddress").is_some() => {
            fail("CardsRelay refused this wallet's refund address.")
        }
        "VALIDATION_ERROR" => fail("CardsRelay refused the order details."),
        "AMOUNT_BELOW_LIMIT" => match field("min") {
            Some(min) => AppError::invalid_argument(format!(
                "The amount is below this card's minimum of {}.",
                price(min)
            )),
            None => fail("The amount is below this card's minimum."),
        },
        "AMOUNT_ABOVE_LIMIT" => match field("max") {
            Some(max) => AppError::invalid_argument(format!(
                "The amount is above this card's maximum of {}.",
                price(max)
            )),
            None => fail("The amount is above this card's maximum."),
        },
        "OUT_OF_STOCK" => fail("This card is sold out. Choose another amount."),
        "DENOMINATION_NOT_OFFERED" => fail(NOT_OFFERED),
        "QUANTITY_ABOVE_LIMIT" | "MIXED_CART_NOT_SUPPORTED" => fail("CardsRelay refused the order details."),
        "DAILY_LIMIT_REACHED" => fail("The daily CardsRelay spending limit is reached. Try again tomorrow."),
        "CRYPTO_UNAVAILABLE" => fail("CardsRelay can't take Dash payments right now. Try again later."),
        "MERCHANT_DISABLED" | "MERCHANT_NOT_FOUND" => fail("This CardsRelay merchant is currently unavailable."),
        "ORDER_REFUSED" => fail("CardsRelay declined the order."),
        "ORDER_NOT_FOUND" => fail("CardsRelay has no such order for this account."),
        "IDEMPOTENCY_CONFLICT" => fail("CardsRelay refused a repeated order. Try again."),
        "REQUEST_IN_PROGRESS" => fail("CardsRelay is still creating the order. Try again in a moment."),
        "SERVICE_UNAVAILABLE" => fail("CardsRelay is unavailable right now. Try again in a moment."),
        _ => fail("CardsRelay declined the request. Check the details and try again."),
    }
}

/// Exact cents of a decimal money string ("10", "47.5", "47.50").
pub(super) fn fiat_cents(text: &str) -> Option<u32> {
    u32::try_from(decimal_units(text, 7, 2)?).ok()
}

/// Exact duffs of a DASH amount string with at most 8 decimals.
pub(super) fn dash_duffs(text: &str) -> Option<u64> {
    decimal_units(text, 8, 8)
}

fn decimal_units(text: &str, max_whole: usize, decimals: usize) -> Option<u64> {
    let text = text.trim();
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || whole.len() > max_whole
        || fraction.len() > decimals
        || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let units = whole.parse::<u64>().ok()?.checked_mul(10u64.pow(decimals as u32))?;
    units.checked_add(format!("{fraction:0<decimals$}").parse::<u64>().ok()?)
}

/// The most characters of a card's terms or instructions the app shows.
const MAX_LONG_TEXT: usize = 20_000;

/// A long text of the catalogue, its line breaks kept and other control
/// characters, and those that reorder text, dropped; `None` when it says
/// nothing.
fn long_text(value: &Value) -> Option<String> {
    let reorders = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let raw = value.as_str()?.trim().replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ");
    let mut kept = raw.chars().filter(|&c| c == '\n' || !(c.is_control() || reorders(c)));
    let mut text: String = kept.by_ref().take(MAX_LONG_TEXT).collect();
    if text.trim().is_empty() {
        return None;
    }
    if kept.next().is_some() {
        text.push('…');
    }
    Some(text)
}

/// The address of a page the catalogue points to.
fn page(url: &Value) -> Option<String> {
    long_text(url).filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace))
}

/// A field CardsRelay may send as `null`: read as its default.
fn nullable<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

pub(super) struct CardsRelay {
    client: Client,
    base: Url,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TokenPair {
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Delivery {
    #[serde(rename = "type", default, deserialize_with = "nullable")]
    pub kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CatalogEntry {
    pub id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub name: String,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub logo_url: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub countries: Value,
    #[serde(default)]
    pub terms: Value,
    #[serde(default)]
    pub terms_url: Value,
    #[serde(default)]
    pub redeem_instructions: Value,
    #[serde(default)]
    pub redeem_instructions_url: Value,
    #[serde(default, deserialize_with = "nullable")]
    pub enabled: bool,
    #[serde(default)]
    pub savings_percentage: Option<i64>,
    #[serde(default)]
    pub delivery: Option<Delivery>,
}

impl Band {
    /// The amounts it covers in cents, both included, when they can be read.
    pub fn cents(&self) -> Option<(u32, u32)> {
        let cents = |v: &Value| match v {
            Value::String(text) => fiat_cents(text),
            Value::Number(n) => fiat_cents(&n.to_string()),
            _ => None,
        };
        Some((cents(&self.min)?, cents(&self.max)?))
    }
}

impl CatalogEntry {
    pub fn logo_url(&self) -> Option<Url> {
        self.logo_url.as_deref().and_then(|raw| {
            logo::CARDSRELAY.parse(raw)
        })
    }

    /// The countries the card works in: two-letter codes, or `GLOBAL`.
    pub fn countries(&self) -> Vec<String> {
        let mut countries: Vec<String> = (self.countries.as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| c == GLOBAL || (c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase())))
            .collect();
        countries.sort_unstable();
        countries.dedup();
        countries
    }

    /// The card's terms, else the address of a page with them.
    pub fn terms(&self) -> Option<String> {
        long_text(&self.terms).or_else(|| page(&self.terms_url))
    }

    /// How to redeem the card, else the address of a page that says: the
    /// sentence CardsRelay gives a card it has no steps for only points there.
    pub fn instructions(&self) -> Option<String> {
        let steps = long_text(&self.redeem_instructions).filter(|text| {
            !(text.starts_with("To redeem, follow ") && text.ends_with(" redemption instructions and terms and conditions."))
        });
        steps.or_else(|| page(&self.redeem_instructions_url))
    }

    /// The card's currency; `None` for one the app doesn't sell cards in.
    pub fn currency(&self) -> Option<&'static str> {
        self.currency.as_deref().map_or(Some(USD), card_currency)
    }

    pub fn orderable(&self) -> bool {
        self.enabled && !self.name.trim().is_empty() && self.currency().is_some()
    }

    pub fn delayed(&self) -> bool {
        self.delivery.as_ref().is_some_and(|d| d.kind.eq_ignore_ascii_case("delayed"))
    }
}

#[derive(Deserialize)]
pub(super) struct Band {
    #[serde(default)]
    pub min: Value,
    #[serde(default)]
    pub max: Value,
    pub bps: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MerchantDetails {
    pub id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub enabled: bool,
    #[serde(default, deserialize_with = "nullable")]
    pub denominations_type: String,
    #[serde(default, deserialize_with = "nullable")]
    pub denominations: Vec<String>,
    #[serde(default)]
    pub savings_percentage: Option<i64>,
    #[serde(default, deserialize_with = "nullable")]
    pub savings_by_denomination: HashMap<String, i64>,
    #[serde(default, deserialize_with = "nullable")]
    pub savings_by_range: Vec<Band>,
    #[serde(default, deserialize_with = "nullable")]
    pub stock: HashMap<String, u32>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Card {
    #[serde(default)]
    pub number: Option<String>,
    #[serde(default)]
    pub pin: Option<String>,
    #[serde(default)]
    pub redeem_url: Option<String>,
    #[serde(default)]
    pub redeem_url_challenge: Option<String>,
    #[serde(default)]
    pub barcode_value: Option<String>,
    #[serde(default)]
    pub barcode_format: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Refund {
    #[serde(default)]
    pub tx_id: Option<String>,
    #[serde(default)]
    pub crypto_amount: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PartialRefund {
    #[serde(default, deserialize_with = "nullable")]
    pub cards_refunded: u32,
    #[serde(default, deserialize_with = "nullable")]
    pub status: String,
    #[serde(default)]
    pub tx_id: Option<String>,
    #[serde(default)]
    pub crypto_amount: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrderResponse {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub payment_fiat_amount: Option<String>,
    #[serde(default)]
    pub payment_fiat_currency: Option<String>,
    /// The same price in the card's currency, for a card that is not in USD.
    #[serde(default)]
    pub payment_local_amount: Option<String>,
    #[serde(default)]
    pub payment_local_currency: Option<String>,
    #[serde(default)]
    pub savings: Option<i64>,
    #[serde(default, deserialize_with = "nullable")]
    pub payment_urls: HashMap<String, String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub refund_address: Option<String>,
    #[serde(default)]
    pub cards: Option<Vec<Card>>,
    #[serde(default)]
    pub refund: Option<Refund>,
    #[serde(default)]
    pub partial_refund: Option<PartialRefund>,
}

impl OrderResponse {
    pub fn payment_uri(&self, network: CardsRelayNetwork) -> Option<&str> {
        let key = match network {
            CardsRelayNetwork::Core => "DASH.DASH",
            CardsRelayNetwork::Shielded => "DASH.SHIELDED",
        };
        self.payment_urls.get(key).map(String::as_str)
    }

    /// The order is to be paid on `network`. One that names none is a Core one.
    pub fn is_on(&self, network: CardsRelayNetwork) -> bool {
        self.network.as_deref().unwrap_or("core") == network.name()
    }

    /// What the order costs in the card's `currency`, as CardsRelay writes it.
    fn price(&self, currency: &str) -> Option<&str> {
        let price = if currency == USD {
            &self.payment_fiat_amount
        } else {
            let named = self.payment_local_currency.as_deref()?;
            named.eq_ignore_ascii_case(currency).then_some(&self.payment_local_amount)?
        };
        price.as_deref().map(str::trim).filter(|raw| !raw.is_empty())
    }

    pub fn price_cents(&self, currency: &str) -> Option<u32> {
        self.price(currency).and_then(fiat_cents)
    }

    pub fn states_price(&self, currency: &str) -> bool {
        self.price(currency).is_some()
    }

    /// The order costs no more than `limit_cents` of the card's `currency`. An
    /// amount that cannot be read is held against it, and one CardsRelay leaves
    /// out too, except for a card in USD.
    pub fn costs_at_most(&self, limit_cents: u32, currency: &str) -> bool {
        if currency != USD {
            return self.price_cents(currency).is_some_and(|paid| paid <= limit_cents);
        }
        let limit = f64::from(limit_cents) / 100.0 + 0.005;
        self.price(currency)
            .is_none_or(|raw| raw.parse::<f64>().is_ok_and(|paid| (0.0..limit).contains(&paid)))
    }

    /// The UNIX second `expiresAt` names, when it parses.
    pub fn expires_at_secs(&self) -> Option<u64> {
        let raw = self.expires_at.as_deref()?;
        let at = time::OffsetDateTime::parse(raw.trim(), &time::format_description::well_known::Rfc3339).ok()?;
        u64::try_from(at.unix_timestamp()).ok()
    }
}

impl CardsRelay {
    pub fn at(base: Url) -> Result<Self, AppError> {
        let client = crate::https::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| AppError::invalid_argument("Could not start the CardsRelay connection."))?;
        Ok(Self { client, base })
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub async fn login(&self, email: &str) -> Result<(), CrError> {
        let _: Value = self.send(Method::POST, &["login"], None, None, Some(json!({ "email": email }))).await?;
        Ok(())
    }

    pub async fn verify_email(&self, email: &str, code: &str) -> Result<TokenPair, CrError> {
        self.send(Method::POST, &["verify-email"], None, None, Some(json!({ "email": email, "code": code })))
            .await
    }

    pub async fn refresh_token(&self, refresh: &str) -> Result<TokenPair, CrError> {
        self.send(Method::POST, &["refresh-token"], None, None, Some(json!({ "refreshToken": refresh })))
            .await
    }

    /// The entries that parse of the cards for `country`, or of the US ones for
    /// a country without a list; one malformed entry is skipped.
    pub async fn catalog(&self, country: &str) -> Result<Vec<CatalogEntry>, CrError> {
        let mut url = self.url(&["catalog"])?;
        if OWN_LIST.contains(&country) {
            url.query_pairs_mut().append_pair("country", country);
        }
        let entries: Vec<Value> = self.send_to(Method::GET, url, None, None, None).await?;
        Ok(entries.into_iter().filter_map(|e| serde_json::from_value(e).ok()).collect())
    }

    pub async fn merchant(&self, id: &str) -> Result<MerchantDetails, CrError> {
        let details: MerchantDetails = self.send(Method::GET, &["merchants", id], None, None, None).await?;
        if details.id != id {
            return Err(CrError::Malformed);
        }
        Ok(details)
    }

    pub async fn create_order(
        &self,
        access: &str,
        idempotency_key: &str,
        merchant_id: &str,
        face: Face<'_>,
        refund_address: &str,
        network: CardsRelayNetwork,
    ) -> Result<OrderResponse, CrError> {
        let mut body = json!({
            "merchantId": merchant_id,
            "fiatCurrency": face.currency,
            "cryptoCurrency": "DASH",
            "fiatAmount": super::cents_text(face.cents),
            "refundAddress": refund_address,
        });
        if network == CardsRelayNetwork::Shielded {
            body["network"] = json!(network.name());
        }
        self.send(Method::POST, &["gift-cards"], Some(access), Some(idempotency_key), Some(body))
            .await
            .map_err(|refused: CrError| refused.of_card(face.currency))
    }

    pub async fn order(&self, access: &str, id: &str) -> Result<OrderResponse, CrError> {
        let order: OrderResponse = self.send(Method::GET, &["gift-cards", id], Some(access), None, None).await?;
        if order.id != id {
            return Err(CrError::Malformed);
        }
        Ok(order)
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &[&str],
        token: Option<&str>,
        idempotency_key: Option<&str>,
        body: Option<Value>,
    ) -> Result<T, CrError> {
        self.send_to(method, self.url(path)?, token, idempotency_key, body).await
    }

    fn url(&self, path: &[&str]) -> Result<Url, CrError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| CrError::Malformed)?
            .pop_if_empty()
            .extend(path);
        Ok(url)
    }

    async fn send_to<T: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        token: Option<&str>,
        idempotency_key: Option<&str>,
        body: Option<Value>,
    ) -> Result<T, CrError> {
        let mut req = self
            .client
            .request(method, url)
            .header("X-Client-Id", CLIENT_ID)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if let Some(key) = idempotency_key {
            req = req.header("Idempotency-Key", key);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let mut resp = req.send().await.map_err(|_| CrError::Unreachable)?;
        let status = resp.status();
        let limit = if status.is_success() { MAX_RESPONSE } else { MAX_ERROR_RESPONSE };
        let mut bytes = Zeroizing::new(Vec::new());
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if bytes.len().saturating_add(chunk.len()) > limit {
                        if status.is_success() {
                            return Err(CrError::Malformed);
                        }
                        break;
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(_) if status.is_success() => return Err(CrError::Unreachable),
                Err(_) => break,
            }
        }
        if status.is_success() {
            return serde_json::from_slice(&bytes).map_err(|_| CrError::Malformed);
        }
        Err(error_of(status, &bytes))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorBody {
    #[serde(default)]
    code: String,
    #[serde(default)]
    fields: Value,
    #[serde(default)]
    retry_after: Option<u64>,
    #[serde(default)]
    attempts_left: Option<u64>,
}

fn error_of(status: StatusCode, bytes: &[u8]) -> CrError {
    let body: Option<ErrorBody> = serde_json::from_slice(bytes).ok();
    match status {
        StatusCode::UNAUTHORIZED => CrError::Refused,
        StatusCode::SERVICE_UNAVAILABLE => CrError::Unavailable,
        StatusCode::TOO_MANY_REQUESTS => {
            CrError::RateLimited(body.and_then(|b| b.retry_after).unwrap_or(5))
        }
        s if s.is_server_error() => CrError::Unavailable,
        _ => match body.filter(|b| !b.code.is_empty()) {
            Some(b) => CrError::Declined {
                code: b.code.chars().filter(|c| c.is_ascii_uppercase() || *c == '_').take(64).collect(),
                fields: Box::new(b.fields),
                attempts_left: b.attempts_left,
                retry_after: b.retry_after,
            },
            None if status == StatusCode::NOT_FOUND => CrError::Declined {
                code: "NOT_FOUND".into(),
                fields: Box::default(),
                attempts_left: None,
                retry_after: None,
            },
            None => CrError::Malformed,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_strings_parse_exactly() {
        assert_eq!(fiat_cents("10"), Some(1000));
        assert_eq!(fiat_cents("47.5"), Some(4750));
        assert_eq!(fiat_cents("52.50"), Some(5250));
        assert_eq!(fiat_cents("0.01"), Some(1));
        assert_eq!(fiat_cents("1.234"), None);
        assert_eq!(fiat_cents("-1"), None);
        assert_eq!(fiat_cents(""), None);
        assert_eq!(dash_duffs("1.2345"), Some(123_450_000));
        assert_eq!(dash_duffs("0.4999"), Some(49_990_000));
        assert_eq!(dash_duffs("0.123456789"), None);
        assert_eq!(dash_duffs("1e3"), None);
    }

    #[test]
    fn errors_follow_the_status_and_code() {
        assert_eq!(error_of(StatusCode::UNAUTHORIZED, br#"{"code":"AUTH_INVALID"}"#), CrError::Refused);
        assert_eq!(error_of(StatusCode::SERVICE_UNAVAILABLE, b""), CrError::Unavailable);
        assert_eq!(
            error_of(StatusCode::TOO_MANY_REQUESTS, br#"{"code":"RATE_LIMITED","retryAfter":12}"#),
            CrError::RateLimited(12)
        );
        let invalid = error_of(StatusCode::BAD_REQUEST, br#"{"code":"CODE_INVALID","attemptsLeft":2}"#);
        assert!(matches!(&invalid, CrError::Declined { code, .. } if code == "CODE_INVALID"));
        assert_eq!(invalid.into_app().message, "That code is not right. 2 tries left.");
        let low = error_of(
            StatusCode::UNPROCESSABLE_ENTITY,
            br#"{"code":"AMOUNT_BELOW_LIMIT","fields":{"fiatAmount":"1.00","min":"5.00","max":"200.00"}}"#,
        );
        assert_eq!(low.into_app().message, "The amount is below this card's minimum of $5.00.");
        assert_eq!(error_of(StatusCode::NOT_FOUND, b"<html></html>"), CrError::Declined {
            code: "NOT_FOUND".into(),
            fields: Box::default(),
            attempts_left: None,
            retry_after: None,
        });
        assert_eq!(error_of(StatusCode::BAD_REQUEST, b"oops"), CrError::Malformed);
    }

    #[test]
    fn a_shielded_order_reads_its_network_and_invoice() {
        let order = |network: &str| -> OrderResponse {
            serde_json::from_str(&format!(
                r#"{{"id":"0b8f","status":"unpaid"{network},
                "paymentUrls":{{"DASH.SHIELDED":"dash:tdash1z?amount=1.2345"}}}}"#
            ))
            .unwrap()
        };
        let shielded = order(r#","network":"shielded""#);
        assert!(shielded.is_on(CardsRelayNetwork::Shielded) && !shielded.is_on(CardsRelayNetwork::Core));
        assert_eq!(shielded.payment_uri(CardsRelayNetwork::Shielded), Some("dash:tdash1z?amount=1.2345"));
        assert_eq!(shielded.payment_uri(CardsRelayNetwork::Core), None);
        for core in ["", r#","network":"core""#, r#","network":null"#] {
            assert!(order(core).is_on(CardsRelayNetwork::Core), "{core}");
            assert!(!order(core).is_on(CardsRelayNetwork::Shielded), "{core}");
        }
        assert!(!order(r#","network":"other""#).is_on(CardsRelayNetwork::Core));
    }

    #[test]
    fn an_order_reads_its_expiry_and_invoice() {
        let order: OrderResponse = serde_json::from_str(
            r#"{"id":"0b8f","status":"unpaid","paymentCryptoAmount":"1.2345","paymentFiatAmount":"47.50",
            "savings":500,"paymentUrls":{"DASH.DASH":"dash:yXXX?amount=1.2345"},
            "expiresAt":"2026-11-18T15:30:00Z","refundAddress":"yXXX"}"#,
        )
        .unwrap();
        assert_eq!(order.payment_uri(CardsRelayNetwork::Core), Some("dash:yXXX?amount=1.2345"));
        assert_eq!(order.expires_at_secs(), Some(1_795_015_800));
        assert_eq!(order.savings, Some(500));
    }

    #[test]
    fn a_catalogue_entry_gives_its_terms_and_real_instructions() {
        let entry = |over: Value| -> CatalogEntry {
            let mut entry = json!({ "id": "x-fixed", "name": "X" });
            entry.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
            serde_json::from_value(entry).unwrap()
        };
        let said = entry(json!({ "terms": " One.\r\nTwo.\u{7}\u{202e} ", "redeemInstructions": "1.\tOpen the app.\r2. Enter the code." }));
        assert_eq!(said.terms().as_deref(), Some("One.\nTwo."));
        assert_eq!(said.instructions().as_deref(), Some("1. Open the app.\n2. Enter the code."));
        let pointed = entry(json!({
            "terms": "", "termsUrl": "https://example.com/terms",
            "redeemInstructions": "To redeem, follow Adam & Eve's redemption instructions and terms and conditions.",
        }));
        assert_eq!(pointed.terms().as_deref(), Some("https://example.com/terms"));
        assert_eq!(pointed.instructions(), None, "a sentence that gives no steps");
        let linked = entry(json!({
            "redeemInstructions": "To redeem, follow Adam & Eve's redemption instructions and terms and conditions.",
            "redeemInstructionsUrl": "https://example.com/redeem",
        }));
        assert_eq!(linked.instructions().as_deref(), Some("https://example.com/redeem"));
        let blank = entry(json!({ "terms": "\u{0}  \u{0}", "termsUrl": "https://example.com/terms" }));
        assert_eq!(blank.terms().as_deref(), Some("https://example.com/terms"), "a blank text gives way to the address");
        let long = entry(json!({ "terms": "a".repeat(MAX_LONG_TEXT + 1) })).terms().unwrap();
        assert!(long.ends_with("a…") && long.chars().count() == MAX_LONG_TEXT + 1, "a cut is marked");
        for odd in [json!({}), json!({ "terms": null, "termsUrl": "javascript:x", "redeemInstructions": 7 })] {
            assert_eq!((entry(odd.clone()).terms(), entry(odd).instructions()), (None, None));
        }
    }

    #[test]
    fn catalog_logos_come_only_from_cardsrelay_hosts() {
        let entry = |url: &str| CatalogEntry {
            id: "x-fixed".into(),
            name: "X".into(),
            mode: None,
            logo_url: Some(url.into()),
            currency: Some("USD".into()),
            countries: Value::Null,
            terms: Value::Null,
            terms_url: Value::Null,
            redeem_instructions: Value::Null,
            redeem_instructions_url: Value::Null,
            enabled: true,
            savings_percentage: None,
            delivery: None,
        };
        assert!(entry("https://ops.cardsrelay.com/files/a.png").logo_url().is_some());
        assert!(entry("https://cdn.reloadly.com/giftcards/a.jpeg").logo_url().is_none());
        assert!(entry("https://evil.example/files/a.png").logo_url().is_none());
        assert!(entry("http://ops.cardsrelay.com/files/a.png").logo_url().is_none());
        assert!(entry("https://assets.cardsrelay.com/files/brand-images/a.jpg").logo_url().is_some());
        assert!(entry("https://assets.cardsrelay.com/a.png").logo_url().is_some());
        assert!(entry("http://assets.cardsrelay.com/a.png").logo_url().is_none());
        assert!(entry("https://assets.cardsrelay.com:8443/a.png").logo_url().is_none());
        assert!(entry("https://ops.cardsrelay.com/a.png").logo_url().is_none());
        assert!(entry("https://cdn.cardsrelay.com/files/a.png").logo_url().is_none());
    }
}
