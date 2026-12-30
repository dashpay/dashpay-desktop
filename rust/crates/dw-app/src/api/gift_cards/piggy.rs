use std::collections::HashMap;
use std::time::Duration;

use reqwest::{Client, Method, StatusCode, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{GiftBrand, GiftBrandSummary, GiftCardProduct, GiftOrder, GiftOrderStatus, fail, logo};
use crate::error::AppError;

const BASE: &str = "https://api.piggy.cards/dash/v1/";
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const SERVICE_FEE_BPS: i64 = 150;
/// The most cards one order asks for, however many are in stock.
const MAX_CARDS: u32 = 20;
/// The most PiggyCards sells in one order, in cents (the iOS wallet's
/// `maxOrderAmount`).
pub(super) const MAX_ORDER_CENTS: u32 = 250_000;
/// PiggyCards' requests have fields for a name and US state. The buyer is not
/// asked for either: these are the fixed values the Android wallet sends.
const COUNTRY: &str = "US";
const STATE: &str = "CA";
const ORDER_NAME: &str = "none";
pub(super) const ACCESS_REFUSED: &str =
    "PiggyCards refused access. Check your code or sign in again.";

pub(super) struct Piggy {
    client: Client,
    base: Url,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SignupResponse {
    pub user_id: String,
    pub generated_password: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreatedOrder {
    pub id: String,
    pub pay_to: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrderData {
    pub order_id: String,
    pub status: String,
    pub pay_to: Option<String>,
    #[serde(default)]
    pub cards: Vec<Card>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Card {
    pub name: String,
    pub claim_code: Option<String>,
    pub claim_pin: Option<String>,
    pub claim_link: Option<String>,
    #[serde(
        default,
        rename = "barcodelink",
        alias = "barcodeLink",
        deserialize_with = "super::lenient_barcode_field"
    )]
    pub barcode_link: Option<String>,
    /// Sent with some cards beside the code and PIN; shown as it came.
    #[serde(default, deserialize_with = "super::lenient_barcode_field")]
    pub answer: Option<String>,
}

impl Card {
    fn is_there(&self) -> bool {
        [&self.claim_code, &self.claim_link, &self.claim_pin, &self.barcode_link, &self.answer]
            .into_iter()
            .flatten()
            .any(|v| !v.trim().is_empty())
    }
}

impl OrderData {
    /// The cards to show. Of an order for several, those that are there show
    /// before PiggyCards calls it complete, and after it cancels the rest.
    pub fn issued(&self) -> &[Card] {
        let shown = match GiftOrderStatus::from(self.status.as_str()) {
            GiftOrderStatus::Complete => true,
            GiftOrderStatus::AwaitingPayment => false,
            GiftOrderStatus::Processing | GiftOrderStatus::Cancelled | GiftOrderStatus::Unknown => self.sent() > 0,
        };
        if shown { &self.cards } else { &[] }
    }

    fn sent(&self) -> usize {
        self.cards.iter().filter(|c| c.is_there()).count()
    }

    /// How many cards `order` is for. A version that knew only single cards
    /// writes an order for several back without their number: then
    /// PiggyCards' list counts, when they split the order's worth evenly.
    pub fn quantity(&self, order: &GiftOrder) -> u32 {
        match u32::try_from(self.cards.len()) {
            Ok(listed) if order.quantity == 1 && listed > 1 && order.cents.is_multiple_of(listed) => listed,
            _ => order.quantity,
        }
    }

    /// Nothing more is to come for an order for `quantity` cards: PiggyCards
    /// can call one for several complete before the last of them is there.
    pub fn finished(&self, quantity: u32) -> bool {
        match GiftOrderStatus::from(self.status.as_str()) {
            GiftOrderStatus::Complete => quantity <= 1 || self.sent() >= quantity as usize,
            GiftOrderStatus::Cancelled => true,
            GiftOrderStatus::AwaitingPayment | GiftOrderStatus::Processing | GiftOrderStatus::Unknown => false,
        }
    }
}

#[derive(Deserialize)]
struct Data<T> {
    code: u16,
    data: T,
}

impl<T> Data<T> {
    fn result(self) -> Result<T, AppError> {
        if (200..300).contains(&self.code) {
            Ok(self.data)
        } else {
            Err(fail("PiggyCards declined the request."))
        }
    }
}

#[derive(Deserialize)]
struct Brand {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct CatalogImage {
    brand_id: u32,
    image: Option<String>,
}

impl CatalogImage {
    fn url(&self) -> Option<Url> {
        logo::PIGGY.parse(self.image.as_deref()?)
    }
}

#[derive(Deserialize)]
struct Product {
    id: u32,
    name: String,
    #[serde(default)]
    brand_id: Option<u32>,
    #[serde(default)]
    image: Option<String>,
    currency: String,
    price_type: String,
    #[serde(default)]
    discount_percentage: f64,
    #[serde(default)]
    min_denomination: f64,
    #[serde(default)]
    max_denomination: f64,
    #[serde(default)]
    denomination: String,
    quantity: i64,
}

/// The discount less the service fee; negative when the fee is larger, so
/// offers compare by what the buyer pays.
fn effective_discount_bps(raw_percent: f64) -> i32 {
    let raw_percent = if raw_percent.is_finite() { raw_percent } else { 0.0 };
    let raw_bps = (raw_percent * 100.0).round().clamp(0.0, 10_000.0) as i64;
    (raw_bps - SERVICE_FEE_BPS).clamp(-SERVICE_FEE_BPS, 9_999) as i32
}

fn dollar_cents(value: f64) -> Option<u32> {
    let cents = (value * 100.0).round();
    ((1.0..=250_000.0).contains(&cents) && (cents / 100.0 - value).abs() < 0.000_001)
        .then_some(cents as u32)
}

/// Products the mobile wallets never sell, by brand and a fragment of the
/// product name (iOS `PiggyCardsCache.disabledGiftCards`).
const EXCLUDED_PRODUCTS: &[(&str, &str)] = &[("174", "Xbox Live"), ("174", "Xbox Game Pass")];

pub(super) fn excluded(brand: &str, name: &str) -> bool {
    EXCLUDED_PRODUCTS
        .iter()
        .any(|(b, fragment)| *b == brand && name.contains(fragment))
}

impl Product {
    fn available(self) -> Option<GiftCardProduct> {
        if !self.currency.trim().eq_ignore_ascii_case("USD") || self.quantity <= 0 {
            return None;
        }
        let price_type = self.price_type.trim().to_ascii_lowercase();
        let (values, min, max) = match price_type.as_str() {
            "range" => {
                let min = dollar_cents(self.min_denomination)?;
                let max = dollar_cents(self.max_denomination)?;
                if min > max {
                    return None;
                }
                (Vec::new(), Some(min), Some(max))
            }
            s if s == "fixed" || s.starts_with("option") => {
                let mut values: Vec<_> = self
                    .denomination
                    .split(',')
                    .filter_map(|v| dollar_cents(v.trim().parse().ok()?))
                    .collect();
                if values.is_empty() {
                    return None;
                }
                values.sort_unstable();
                values.dedup();
                (values, None, None)
            }
            _ => return None,
        };
        // As the mobile wallets: several of a listed value, never of an amount
        // the buyer types.
        let max_quantity = if values.is_empty() {
            1
        } else {
            u32::try_from(self.quantity).unwrap_or(MAX_CARDS).min(MAX_CARDS)
        };
        let instant_delivery = self.name.to_ascii_lowercase().contains("instant delivery");
        let discount_bps = effective_discount_bps(self.discount_percentage);
        Some(GiftCardProduct {
            id: self.id,
            name: self.name,
            values,
            min,
            max,
            max_quantity,
            discount_bps,
            instant_delivery,
        })
    }
}

impl Piggy {
    pub fn new() -> Result<Self, AppError> {
        Self::at(Url::parse(BASE).expect("fixed provider URL"))
    }

    pub(super) fn at(base: Url) -> Result<Self, AppError> {
        let client = crate::https::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| fail("Could not start the PiggyCards connection."))?;
        Ok(Self { client, base })
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        token: Option<&str>,
        body: Option<Value>,
    ) -> Result<T, AppError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("hierarchical provider URL")
            .pop_if_empty()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let unreachable = || fail("Could not reach PiggyCards. Try again.");
        let mut request = self
            .client
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let mut response = request.send().await.map_err(|_| unreachable())?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(fail(ACCESS_REFUSED));
            }
            status if status.is_success() => {}
            _ => {
                return Err(fail(
                    "PiggyCards declined the request. Check the details and try again.",
                ));
            }
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| unreachable())? {
            if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                return Err(fail("PiggyCards returned an oversized response."));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| fail("PiggyCards returned an unexpected response."))
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        token: &str,
    ) -> Result<T, AppError> {
        self.request(Method::GET, path, query, Some(token), None)
            .await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> Result<T, AppError> {
        self.request(Method::POST, &[path], &[], token, Some(body))
            .await
    }

    pub async fn signup(&self, email: &str) -> Result<SignupResponse, AppError> {
        self.post(
            "signup",
            None,
            json!({
                "firstName": "",
                "lastName": "",
                "email": email,
                "country": COUNTRY,
                "state": STATE,
            }),
        )
        .await
    }

    pub async fn verify(&self, email: &str, otp: &str) -> Result<Zeroizing<String>, AppError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Verified {
            generated_password: Zeroizing<String>,
        }
        let response: Verified = self
            .post("verify-otp", None, json!({ "email": email, "otp": otp }))
            .await?;
        Ok(response.generated_password)
    }

    pub async fn login(
        &self,
        id: &str,
        password: &str,
    ) -> Result<(Zeroizing<String>, u64), AppError> {
        #[derive(Deserialize)]
        struct Token {
            access_token: Zeroizing<String>,
            expires_in: u64,
        }
        let response: Token = self
            .post("login", None, json!({ "userId": id, "password": password }))
            .await?;
        if response.access_token.trim().is_empty() || response.expires_in == 0 {
            return Err(fail("PiggyCards returned an invalid sign-in response."));
        }
        Ok((response.access_token, response.expires_in))
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub async fn brands(&self, token: &str) -> Result<Vec<GiftBrand>, AppError> {
        let brands: Vec<Brand> = self.get(&["brands", "US"], &[], token).await?;
        Ok(brands
            .into_iter()
            .map(|brand| GiftBrand {
                id: brand.id,
                name: brand.name,
            })
            .collect())
    }

    /// The logo source of each merchant in the US catalog that has one.
    pub async fn logo_sources(&self, token: &str) -> Result<HashMap<String, Url>, AppError> {
        let catalog: Data<Option<Vec<CatalogImage>>> =
            self.get(&["giftcards", "US"], &[], token).await?;
        let mut sources = HashMap::new();
        for product in catalog.result()?.unwrap_or_default() {
            if let Some(url) = product.url() {
                sources.entry(product.brand_id.to_string()).or_insert(url);
            }
        }
        Ok(sources)
    }

    /// Fetches the US catalog in one call, returning per-brand summaries
    /// (best discount, denomination modes, min/max, stock), logo URLs, and the
    /// logo URL of each product's merchant by the product's name, which is all
    /// an order of an earlier version keeps.
    pub async fn catalog(
        &self,
        token: &str,
    ) -> Result<(Vec<GiftBrandSummary>, HashMap<String, Url>, Vec<(String, Url)>), AppError> {
        let payload: Data<Option<Vec<Product>>> =
            self.get(&["giftcards", "US"], &[], token).await?;
        let mut sources: HashMap<String, Url> = HashMap::new();
        let mut by_brand: HashMap<String, GiftBrandSummary> = HashMap::new();
        let mut products = Vec::new();
        for raw in payload.result()?.unwrap_or_default() {
            let Some(brand_num) = raw.brand_id else {
                continue;
            };
            let brand_id = brand_num.to_string();
            if let Some(url) = raw.image.as_deref().and_then(|u| logo::PIGGY.parse(u)) {
                sources.entry(brand_id.clone()).or_insert(url);
            }
            products.push((raw.name.clone(), brand_id.clone()));
            if excluded(&brand_id, &raw.name) {
                continue;
            }
            let Some(product) = raw.available() else {
                continue;
            };
            let entry = by_brand.entry(brand_id.clone()).or_insert(GiftBrandSummary {
                brand_id,
                discount_bps: product.discount_bps,
                has_fixed: false,
                has_range: false,
                min_cents: None,
                max_cents: None,
            });
            entry.discount_bps = entry.discount_bps.max(product.discount_bps);
            if let Some((min, max)) = product.min.zip(product.max) {
                entry.has_range = true;
                entry.min_cents = Some(entry.min_cents.map_or(min, |m| m.min(min)));
                entry.max_cents = Some(entry.max_cents.map_or(max, |m| m.max(max)));
            }
            if !product.values.is_empty() {
                entry.has_fixed = true;
                if let (Some(&lo), Some(&hi)) = (product.values.first(), product.values.last()) {
                    entry.min_cents = Some(entry.min_cents.map_or(lo, |m| m.min(lo)));
                    entry.max_cents = Some(entry.max_cents.map_or(hi, |m| m.max(hi)));
                }
            }
        }
        let mut summaries: Vec<_> = by_brand.into_values().collect();
        summaries.sort_by(|a, b| a.brand_id.cmp(&b.brand_id));
        let names = products.into_iter().filter_map(|(name, brand)| Some((name, sources.get(&brand)?.clone()))).collect();
        Ok((summaries, sources, names))
    }

    pub async fn products(
        &self,
        brand: &str,
        token: &str,
    ) -> Result<Vec<GiftCardProduct>, AppError> {
        let payload: Data<Option<Vec<Product>>> = self
            .get(&["giftcards", "US"], &[("brandId", brand)], token)
            .await?;
        Ok(payload
            .result()?
            .unwrap_or_default()
            .into_iter()
            .filter_map(Product::available)
            .filter(|p| !excluded(brand, &p.name))
            .collect())
    }

    /// Orders `quantity` cards of `cents` each, paid together.
    pub async fn create_order(
        &self,
        token: &str,
        product: u32,
        cents: u32,
        quantity: u32,
        email: &str,
    ) -> Result<CreatedOrder, AppError> {
        self.post("orders", Some(token), json!({
            "orders": [{
                "productId": product, "quantity": quantity,
                "denomination": f64::from(cents) / 100.0, "currency": "USD",
            }],
            "recipientEmail": email,
            "user": {
                "name": ORDER_NAME,
                "ip": "192.168.100.1",
                "metadata": { "registeredSince": "2025-07-01", "country": COUNTRY, "state": STATE },
            },
        })).await
    }

    pub async fn order(&self, id: &str, token: &str) -> Result<OrderData, AppError> {
        let response: Data<OrderData> = self.get(&["orders", id], &[], token).await?;
        let order = response.result()?;
        if order.order_id != id {
            return Err(fail("PiggyCards returned a different order."));
        }
        Ok(order)
    }
}

#[cfg(test)]
mod tests;
