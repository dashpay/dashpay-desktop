//! Direct HTTP clients for NEAR Intents 1Click (`1click.chaindefuser.com`) and
//! Maya Protocol (`mayanode.mayachain.info`) — zero private keys required.

use std::time::Duration;

use reqwest::{Client, Method, StatusCode, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{declined, fail};
use crate::error::AppError;

const NEAR_BASE: &str = "https://1click.chaindefuser.com/";
const MAYA_BASE: &str = "https://mayanode.mayachain.info/mayachain/";
const NEAR_UNREACHABLE: &str = "Could not reach NEAR Intents. Check your connection and try again.";
pub(super) const NEAR_UNAVAILABLE: &str = "NEAR Intents is unavailable right now. Try again later.";
pub(super) const MAYA_UNAVAILABLE: &str = "Maya Protocol is unavailable right now. Try again later.";
const INTERRUPTED: &str = "Connection interrupted while reading swap provider response.";
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const NEAR_JWT_ENV: &str = "DW_NEAR_INTENTS_JWT";
const NEAR_TOKENS_ATTEMPTS: u32 = 3;
const NEAR_TOKENS_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(8);

fn access_denied(status: StatusCode) -> bool {
    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS)
}

#[derive(Clone)]
pub(super) struct DexClients {
    client: Client,
    near_base: Url,
    maya_base: Url,
    near_jwt: Option<String>,
    near_tokens_attempt_timeout: Duration,
}

impl DexClients {
    pub fn new() -> Result<Self, AppError> {
        let client = crate::https::client_builder()
            .user_agent("DashPayDesktop/1.0")
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| fail("Could not initialize the Dash DEX network client."))?;
        let near_jwt = std::env::var(NEAR_JWT_ENV)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        Ok(Self {
            client,
            near_base: Url::parse(NEAR_BASE).expect("fixed NEAR 1Click URL"),
            maya_base: Url::parse(MAYA_BASE).expect("fixed MayaNode URL"),
            near_jwt,
            near_tokens_attempt_timeout: NEAR_TOKENS_ATTEMPT_TIMEOUT,
        })
    }

    async fn read_body(mut response: reqwest::Response, interrupted: &'static str) -> Result<Vec<u8>, AppError> {
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| fail(interrupted))?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                return Err(fail("Swap provider response was unexpectedly large."));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn near_request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<T, AppError> {
        let (status, bytes) = self.near_send(method, path, query, body, None).await?;
        Self::near_decode(status, &bytes)
    }

    async fn near_send(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<(StatusCode, Vec<u8>), AppError> {
        let mut url = self.near_base.clone();
        url.path_segments_mut()
            .expect("hierarchical NEAR URL")
            .pop_if_empty()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut req = self
            .client
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(jwt) = &self.near_jwt {
            req = req.bearer_auth(jwt);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        let response = req
            .send()
            .await
            .map_err(|_| fail(NEAR_UNREACHABLE))?;
        let status = response.status();
        let bytes = Self::read_body(response, NEAR_UNREACHABLE).await?;
        Ok((status, bytes))
    }

    fn near_decode<T: DeserializeOwned>(status: StatusCode, bytes: &[u8]) -> Result<T, AppError> {
        if matches!(status, StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT) {
            return Err(fail(NEAR_UNREACHABLE));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(fail("NEAR Intents is busy. Wait a moment and try again."));
        }
        if access_denied(status) || status.is_server_error() || status.is_redirection() {
            return Err(fail(NEAR_UNAVAILABLE));
        }
        if !status.is_success() {
            let said = serde_json::from_slice::<NearErrorBody>(bytes)
                .ok()
                .and_then(|e| e.message)
                .filter(|m| !m.trim().is_empty());
            if status != StatusCode::BAD_REQUEST && said.as_deref().is_some_and(|m| m.trim().eq_ignore_ascii_case("internal server error")) {
                return Err(fail(NEAR_UNAVAILABLE));
            }
            return Err(match said {
                Some(said) => declined("NEAR Intents declined the request.", said),
                None => fail(format!("NEAR Intents declined the request (HTTP {}).", status.as_u16())),
            });
        }
        serde_json::from_slice(bytes)
            .map_err(|_| fail("Unexpected response format from NEAR Intents."))
    }

    async fn maya_get<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<T, AppError> {
        let mut url = self.maya_base.clone();
        url.path_segments_mut()
            .expect("hierarchical Maya URL")
            .pop_if_empty()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let response = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| fail("Could not reach Maya Protocol. Check your connection and try again."))?;
        let status = response.status();
        if access_denied(status) || status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(fail(MAYA_UNAVAILABLE));
        }
        let bytes = Self::read_body(response, INTERRUPTED).await?;
        if !status.is_success() {
            if let Ok(parsed) = serde_json::from_slice::<MayaErrorBody>(&bytes)
                && let Some(err) = parsed.error.or(parsed.message)
                && !err.trim().is_empty()
            {
                return Err(declined("Maya Protocol declined the request.", err));
            }
            return Err(fail(format!(
                "Maya Protocol declined the request (HTTP {}).",
                status.as_u16()
            )));
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| fail("Unexpected response format from Maya Protocol."))
    }

    // ---- NEAR Intents 1Click ----

    pub async fn near_tokens(&self) -> Result<Vec<NearToken>, AppError> {
        let mut attempt = 1;
        let (status, bytes) = loop {
            let result = self
                .near_send(
                    Method::GET,
                    &["v0", "tokens"],
                    &[],
                    None,
                    (attempt < NEAR_TOKENS_ATTEMPTS).then_some(self.near_tokens_attempt_timeout),
                )
                .await;
            let transient = match &result {
                Ok((status, _)) => status.is_server_error(),
                Err(_) => true,
            };
            if !transient || attempt >= NEAR_TOKENS_ATTEMPTS {
                break result?;
            }
            tracing::debug!("dex: NEAR Intents token load attempt {attempt} failed, retrying");
            attempt += 1;
        };
        let raw: Vec<Value> = Self::near_decode(status, &bytes)?;
        Ok(parse_near_tokens(raw))
    }

    pub async fn near_quote(&self, req: &NearQuoteBody<'_>) -> Result<NearQuoteEnvelope, AppError> {
        let body = serde_json::to_value(req)
            .map_err(|_| fail("Could not encode swap quote request."))?;
        self.near_request(Method::POST, &["v0", "quote"], &[], Some(body))
            .await
    }

    pub async fn near_submit_deposit(
        &self,
        tx_hash: &str,
        deposit_address: &str,
    ) -> Result<(), AppError> {
        let body = serde_json::json!({
            "txHash": tx_hash,
            "depositAddress": deposit_address,
        });
        let _: Value = self
            .near_request(Method::POST, &["v0", "deposit", "submit"], &[], Some(body))
            .await?;
        Ok(())
    }

    pub async fn near_status(
        &self,
        deposit_address: &str,
        deposit_memo: Option<&str>,
    ) -> Result<Option<NearStatusEnvelope>, AppError> {
        let mut query = vec![("depositAddress", deposit_address)];
        if let Some(memo) = deposit_memo.filter(|m| !m.is_empty()) {
            query.push(("depositMemo", memo));
        }
        let mut url = self.near_base.clone();
        url.path_segments_mut()
            .expect("hierarchical NEAR URL")
            .pop_if_empty()
            .extend(["v0", "status"]);
        url.query_pairs_mut().extend_pairs(&query);
        let mut req = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(jwt) = &self.near_jwt {
            req = req.bearer_auth(jwt);
        }
        let response = req
            .send()
            .await
            .map_err(|_| fail("Could not reach NEAR Intents to check swap status."))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let status = response.status();
        let bytes = Self::read_body(response, INTERRUPTED).await?;
        if !status.is_success() {
            return Err(fail(format!(
                "Could not read NEAR Intents status (HTTP {}).",
                status.as_u16()
            )));
        }
        serde_json::from_slice::<NearStatusEnvelope>(&bytes)
            .map(Some)
            .map_err(|_| fail("Unexpected status payload from NEAR Intents."))
    }

    // ---- MayaNode ----

    pub async fn maya_pools(&self) -> Result<Vec<MayaPool>, AppError> {
        self.maya_get(&["pools"], &[]).await
    }

    pub async fn maya_inbound_addresses(&self) -> Result<Vec<MayaInboundAddress>, AppError> {
        self.maya_get(&["inbound_addresses"], &[]).await
    }

    pub async fn maya_quote_swap(
        &self,
        to_asset: &str,
        amount_duffs: u64,
        destination: &str,
    ) -> Result<MayaQuoteResponse, AppError> {
        let query = maya_quote_query(to_asset, amount_duffs, destination);
        let pairs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.maya_get(&["quote", "swap"], &pairs).await
    }

    pub async fn maya_tx_status(&self, txid: &str) -> Result<MayaTxStatusResponse, AppError> {
        self.maya_get(&["tx", "status", txid], &[]).await
    }

    #[cfg(test)]
    pub(super) fn with_near_base(near_base: Url) -> Self {
        let mut clients = Self::new().expect("test DexClients");
        clients.near_base = near_base;
        clients
    }

    #[cfg(test)]
    pub(super) fn with_maya_base(maya_base: Url) -> Self {
        let mut clients = Self::new().expect("test DexClients");
        clients.maya_base = maya_base;
        clients
    }
}

pub(super) fn maya_quote_query(
    to_asset: &str,
    amount_duffs: u64,
    destination: &str,
) -> Vec<(&'static str, String)> {
    vec![
        ("from_asset", "DASH.DASH".to_owned()),
        ("to_asset", to_asset.to_owned()),
        ("amount", amount_duffs.to_string()),
        ("destination", destination.to_owned()),
        ("tolerance_bps", super::SLIPPAGE_BPS.to_string()),
    ]
}

/// Documented MayaNode asset short codes (`common/asset.go` `ShortCode` and
/// `TwoLetterShortCodeV129`). MayaNode matches short codes exact-lowercase
/// before falling back to `common.NewAsset`.
fn maya_short_code_asset(code: &str) -> Option<&'static str> {
    match code {
        "a" => Some("ARB.ETH"),
        "b" => Some("BTC.BTC"),
        "c" => Some("MAYA.CACAO"),
        "d" => Some("DASH.DASH"),
        "e" => Some("ETH.ETH"),
        "k" => Some("KUJI.KUJI"),
        "r" => Some("THOR.RUNE"),
        "x" => Some("XRD.XRD"),
        "z" => Some("ZEC.ZEC"),
        "aa" => Some("ADA.ADA"),
        "ab" => Some("ARB.WBTC-0X2F2A2543B76A4166549F7AAB2E75BEF0AEFC5B0F"),
        "ac" => Some("ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831"),
        "ad" => Some("ARB.DAI-0XDA10009CBD5D07DD0CECC66161FC93D7C9000DA1"),
        "ae" => Some("ARB.ETH"),
        "ap" => Some("ARB.PEPE-0X25D887CE7A35172C62FEBFD67A1856F20FAEBB00"),
        "at" => Some("ARB.USDT-0XFD086BC7CD5C481DCC9C85EBE478A1C0B69FCBB9"),
        "aw" => Some("ARB.WSTETH-0X5979D7B546E38E414F7E9822514BE443A4800529"),
        "bb" => Some("BTC.BTC"),
        "dd" => Some("DASH.DASH"),
        "ec" => Some("ETH.USDC-0XA0B86991C6218B36C1D19D4A2E9EB0CE3606EB48"),
        "ee" => Some("ETH.ETH"),
        "ep" => Some("ETH.PEPE-0X6982508145454CE325DDBE47A25D4EC3D2311933"),
        "et" => Some("ETH.USDT-0XDAC17F958D2EE523A2206206994597C13D831EC7"),
        "ew" => Some("ETH.WSTETH-0X7F39C581F595B53C5CB19BD0B3F8DA6C935E2CA0"),
        "kk" => Some("KUJI.KUJI"),
        "ku" => Some("KUJI.USK"),
        "mc" => Some("MAYA.CACAO"),
        "tr" => Some("THOR.RUNE"),
        "xx" => Some("XRD.XRD"),
        "zz" => Some("ZEC.ZEC"),
        _ => None,
    }
}

fn maya_asset_matches(memo_asset: &str, expected_asset: &str) -> bool {
    let expected = expected_asset.trim();
    if memo_asset.is_empty()
        || expected.is_empty()
        || memo_asset.contains(['/', '~'])
        || expected.contains(['/', '~'])
        || memo_asset.chars().any(char::is_whitespace)
        || expected.chars().any(char::is_whitespace)
    {
        return false;
    }
    let Some((exp_chain, exp_sym)) = expected.split_once('.') else {
        return false;
    };
    if exp_chain.is_empty() || exp_sym.is_empty() || exp_sym.contains('.') {
        return false;
    }
    if memo_asset.eq_ignore_ascii_case(expected) {
        return true;
    }
    if let Some(full) = maya_short_code_asset(memo_asset) {
        return full.eq_ignore_ascii_case(expected);
    }
    // Reverse-fuzzy token shortening from MayaNode `quoteReverseFuzzyAsset`:
    // `CHAIN.TICKER-CONTRACT` -> `CHAIN.TICKER` or `CHAIN.TICKER-<contract-suffix>`.
    let Some((exp_ticker, exp_contract)) = exp_sym.split_once('-') else {
        return false;
    };
    if exp_ticker.is_empty() || exp_contract.is_empty() {
        return false;
    }
    let Some((got_chain, got_sym)) = memo_asset.split_once('.') else {
        return false;
    };
    if got_sym.contains('.') || !got_chain.eq_ignore_ascii_case(exp_chain) {
        return false;
    }
    match got_sym.split_once('-') {
        None => got_sym.eq_ignore_ascii_case(exp_ticker),
        Some((got_ticker, got_suffix)) => {
            !got_suffix.is_empty()
                && got_suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                && got_ticker.eq_ignore_ascii_case(exp_ticker)
                && exp_contract
                    .to_ascii_uppercase()
                    .ends_with(&got_suffix.to_ascii_uppercase())
        }
    }
}

fn is_case_insensitive_dest(chain: &str, addr: &str) -> bool {
    let chain = chain.to_ascii_uppercase();
    if super::address::is_evm_chain(&chain) {
        return super::address::is_evm_address(addr);
    }
    match chain.as_str() {
        "THOR" | "MAYA" | "KUJI" | "ADA" => true,
        "BTC" => {
            let lower = addr.to_ascii_lowercase();
            lower.starts_with("bc1q") || lower.starts_with("bc1p")
        }
        "LTC" => {
            let lower = addr.to_ascii_lowercase();
            lower.starts_with("ltc1q") || lower.starts_with("ltc1p")
        }
        "BCH" => !addr.starts_with(['1', '3']),
        _ => false,
    }
}

fn maya_dest_matches(chain: &str, memo_dest: &str, expected_dest: &str) -> bool {
    let expected = expected_dest.trim();
    if memo_dest.is_empty()
        || expected.is_empty()
        || memo_dest.contains('/')
        || memo_dest.chars().any(char::is_whitespace)
    {
        return false;
    }
    if super::address::validate_external_address(chain, expected).is_err() {
        return false;
    }
    if is_case_insensitive_dest(chain, expected) {
        memo_dest.eq_ignore_ascii_case(expected)
    } else {
        memo_dest == expected
    }
}

fn parse_maya_limit_field(field: &str) -> Option<u128> {
    let mut parts = field.split('/');
    let lim = parts.next()?;
    match (parts.next(), parts.next(), parts.next()) {
        (None, None, None) => {}
        (Some(interval), Some(quantity), None) => {
            if interval.is_empty()
                || !interval.bytes().all(|b| b.is_ascii_digit())
                || interval.parse::<u64>().is_err()
                || quantity.is_empty()
                || !quantity.bytes().all(|b| b.is_ascii_digit())
                || quantity.parse::<u64>().is_err()
            {
                return None;
            }
        }
        _ => return None,
    }
    let (mantissa, exp) = match lim.split_once(['e', 'E']) {
        Some((m, e)) => {
            if e.is_empty() || !e.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (m, e.parse::<u32>().ok()?)
        }
        None => (lim, 0),
    };
    if mantissa.is_empty() || !mantissa.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = mantissa
        .parse::<u128>()
        .ok()?
        .checked_mul(10u128.checked_pow(exp)?)?;
    (value > 0).then_some(value)
}

/// Validates a Maya swap memo against the requested target asset and user
/// destination, returning its positive price limit (in 1e8 base units).
pub(super) fn validate_maya_memo(
    memo: &str,
    expected_asset: &str,
    expected_dest: &str,
) -> Option<u128> {
    let mut fields = memo.trim().split(':');
    let op = fields.next()?;
    if !matches!(op.to_ascii_lowercase().as_str(), "=" | "s" | "swap") {
        return None;
    }
    let asset = fields.next()?;
    let dest = fields.next()?;
    let limit_field = fields.next()?;
    if fields.next().is_some() {
        return None;
    }
    let (chain, _) = expected_asset.trim().split_once('.')?;
    if !maya_asset_matches(asset, expected_asset) || !maya_dest_matches(chain, dest, expected_dest)
    {
        return None;
    }
    parse_maya_limit_field(limit_field)
}

/// What Maya's `tx/status` says became of a swap deposit, judged by its outbounds.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum MayaOutcome {
    NotSeen,
    InProgress,
    Delivered(String),
    Refunded(Option<String>),
}

pub(super) fn maya_outcome(resp: &MayaTxStatusResponse, destination: &str) -> MayaOutcome {
    if resp.tx.is_none() {
        return MayaOutcome::NotSeen;
    }
    let real_id = |id: &str| !id.is_empty() && !id.bytes().all(|b| b == b'0');
    let memo_is = |tx: &MayaOutTx, prefix: &str| {
        tx.memo
            .as_deref()
            .and_then(|m| m.get(..prefix.len()))
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    };
    if let Some(out) = resp.out_txs.iter().find(|tx| {
        memo_is(tx, "OUT:")
            && real_id(&tx.id)
            && tx
                .to_address
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(destination.trim()))
    }) {
        return MayaOutcome::Delivered(out.id.clone());
    }
    if let Some(refund) = resp.out_txs.iter().find(|tx| memo_is(tx, "REFUND:")) {
        return MayaOutcome::Refunded(real_id(&refund.id).then(|| refund.id.clone()));
    }
    MayaOutcome::InProgress
}

// ---- NEAR Intents 1Click DTOs ----

#[derive(Deserialize)]
struct NearErrorBody {
    message: Option<String>,
}

fn deserialize_f64_lenient<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Option::<Value>::deserialize(deserializer)?;
    Ok(match val {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    })
}

/// Whether the app lists a coin `service` names `symbol`. One it doesn't is
/// logged with the rule its name breaks.
pub(super) fn lists_coin(service: &str, symbol: &str) -> bool {
    let checked = dw_uri::text::check_ticker(symbol);
    if let Err(rule) = checked {
        tracing::info!(service, rule, "dex: a coin is left out for its name");
    }
    checked.is_ok()
}

pub(super) fn parse_near_tokens(raw: Vec<Value>) -> Vec<NearToken> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        match serde_json::from_value::<NearToken>(entry) {
            Ok(tok)
                if !tok.asset_id.trim().is_empty()
                    && !tok.symbol.to_ascii_uppercase().contains("DEPRECATED")
                    // Dash is the other side of every swap, never a coin in the list.
                    && (tok.blockchain.eq_ignore_ascii_case("dash")
                        || lists_coin("NEAR Intents", &tok.symbol)) =>
            {
                out.push(tok);
            }
            Ok(_) => {}
            Err(e) => {
                tracing::debug!("dex: skipped malformed NEAR Intents token entry: {e}");
            }
        }
    }
    out
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearToken {
    pub asset_id: String,
    pub decimals: u8,
    pub blockchain: String,
    pub symbol: String,
    #[serde(default, deserialize_with = "deserialize_f64_lenient")]
    pub price: f64,
    #[serde(default)]
    pub contract_address: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearQuoteBody<'a> {
    pub dry: bool,
    pub swap_type: &'a str,
    pub slippage_tolerance: u32,
    pub origin_asset: &'a str,
    pub deposit_type: &'a str,
    pub destination_asset: &'a str,
    pub amount: &'a str,
    pub refund_to: &'a str,
    pub refund_type: &'a str,
    pub recipient: &'a str,
    pub recipient_type: &'a str,
    pub deadline: &'a str,
    pub deposit_mode: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearQuoteEnvelope {
    pub quote: NearQuoteDetail,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearQuoteDetail {
    pub deposit_address: Option<String>,
    pub deposit_memo: Option<String>,
    pub amount_in: Option<String>,
    pub amount_in_formatted: Option<String>,
    pub amount_out_formatted: Option<String>,
    pub amount_out: Option<String>,
    pub min_amount_out: Option<String>,
    /// The fee for the payout, in the destination asset; `amount_out` is already less it.
    pub withdraw_fee: Option<String>,
    pub time_estimate: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearStatusEnvelope {
    pub status: String,
    pub swap_details: Option<NearSwapDetails>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearSwapDetails {
    pub amount_out_formatted: Option<String>,
    pub refund_reason: Option<String>,
    #[serde(default)]
    pub destination_chain_tx_hashes: Vec<NearTxDetail>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NearTxDetail {
    pub hash: String,
}

// ---- MayaNode DTOs ----

#[derive(Deserialize)]
struct MayaErrorBody {
    error: Option<String>,
    message: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct MayaPool {
    pub asset: String,
    pub balance_cacao: String,
    pub balance_asset: String,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct MayaInboundAddress {
    pub chain: String,
    #[serde(default)]
    pub halted: bool,
    #[serde(default)]
    pub chain_trading_paused: bool,
    #[serde(default)]
    pub global_trading_paused: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct MayaQuoteResponse {
    pub expected_amount_out: Option<String>,
    pub inbound_address: Option<String>,
    pub memo: Option<String>,
    pub expiry: Option<u64>,
    pub outbound_delay_seconds: Option<u64>,
    pub inbound_confirmation_seconds: Option<u64>,
    pub fees: Option<MayaFees>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct MayaFees {
    pub total: Option<String>,
    pub outbound: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct MayaTxStatusResponse {
    pub tx: Option<Value>,
    #[serde(default)]
    pub out_txs: Vec<MayaOutTx>,
}

#[derive(Debug, Deserialize)]
pub(super) struct MayaOutTx {
    #[serde(default)]
    pub id: String,
    pub to_address: Option<String>,
    pub memo: Option<String>,
}

// ---- Exact decimal/base-unit & time helpers ----

/// Converts a human decimal string (e.g. `"0.015"`) into base-unit integer
/// string scaled by `10^decimals`, truncating any extra fractional digits
/// (matching Android's `RoundingMode.DOWN` so a deposit is never underpaid).
pub(super) fn human_to_base_units(amount: &str, decimals: u8) -> Result<String, AppError> {
    let trimmed = amount.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(fail("Enter a positive amount."));
    }
    let (whole_str, frac_str) = trimmed.split_once('.').unwrap_or((trimmed, ""));
    if whole_str.is_empty() && frac_str.is_empty() {
        return Err(fail("Enter a valid numeric amount."));
    }
    if !whole_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(fail("Enter a valid numeric amount."));
    }
    let d = decimals as usize;
    let mut digits = String::with_capacity(whole_str.len() + d);
    digits.push_str(whole_str);
    if frac_str.len() >= d {
        digits.push_str(&frac_str[..d]);
    } else {
        digits.push_str(frac_str);
        for _ in 0..(d - frac_str.len()) {
            digits.push('0');
        }
    }
    let stripped = digits.trim_start_matches('0');
    if stripped.is_empty() {
        return Err(fail("Enter an amount greater than zero."));
    }
    Ok(stripped.to_owned())
}

/// Converts a base-unit integer string (scaled by `10^decimals`) to a trimmed
/// human decimal string.
pub(super) fn base_units_to_human(base: &str, decimals: u8) -> String {
    let digits = base.trim().trim_start_matches('0');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return "0".into();
    }
    let d = decimals as usize;
    if d == 0 {
        return digits.to_owned();
    }
    let raw = if digits.len() <= d {
        format!("0.{}{}", "0".repeat(d - digits.len()), digits)
    } else {
        let split = digits.len() - d;
        format!("{}.{}", &digits[..split], &digits[split..])
    };
    let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".into()
    } else {
        trimmed.to_owned()
    }
}

/// Derives USD prices for Maya pools using USDT/USDC stable pools:
/// `price_usd = (balance_cacao * sum_stable_asset) / (balance_asset * sum_stable_cacao)`.
pub(super) fn maya_pool_usd_price(pool: &MayaPool, all_pools: &[MayaPool]) -> f64 {
    let mut stable_asset_sum = 0.0_f64;
    let mut stable_cacao_sum = 0.0_f64;
    for p in all_pools {
        let upper = p.asset.to_ascii_uppercase();
        if (upper.contains(".USDT") || upper.contains(".USDC")) && p.status.eq_ignore_ascii_case("available") {
            let a = p.balance_asset.parse::<f64>().unwrap_or(0.0);
            let c = p.balance_cacao.parse::<f64>().unwrap_or(0.0);
            if a > 0.0 && c > 0.0 {
                stable_asset_sum += a;
                stable_cacao_sum += c;
            }
        }
    }
    if stable_asset_sum <= 0.0 || stable_cacao_sum <= 0.0 {
        return 0.0;
    }
    let bal_cacao = pool.balance_cacao.parse::<f64>().unwrap_or(0.0);
    let bal_asset = pool.balance_asset.parse::<f64>().unwrap_or(0.0);
    if bal_cacao <= 0.0 || bal_asset <= 0.0 {
        return 0.0;
    }
    // Note: Maya CACAO has 1e10 base units while assets in pools have 1e8,
    // which cancels out cleanly in (bal_cacao / stable_cacao_sum) * (stable_asset_sum / bal_asset).
    (bal_cacao * stable_asset_sum) / (bal_asset * stable_cacao_sum)
}

/// Formats a UNIX timestamp (seconds) as RFC-3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`)
/// without needing an extra datetime crate.
pub(super) fn format_rfc3339_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Reply {
        Stall,
        Status(u16, &'static str),
    }

    const TOKENS_BODY: &str = r#"[{"assetId":"nep141:wrap.near","decimals":24,"blockchain":"near","symbol":"wNEAR","price":3.1}]"#;

    fn scripted_near(replies: Vec<Reply>) -> (DexClients, std::thread::JoinHandle<usize>) {
        scripted("/v0/tokens", replies)
    }

    fn scripted(path: &'static str, replies: Vec<Reply>) -> (DexClients, std::thread::JoinHandle<usize>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut held = Vec::new();
            for reply in &replies {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), format!("GET {path} HTTP/1.1"));
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                let (status, body) = match reply {
                    Reply::Stall => (200, TOKENS_BODY),
                    Reply::Status(code, body) => (*code, *body),
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).unwrap();
                match reply {
                    Reply::Stall => {
                        socket.write_all(&body.as_bytes()[..10]).unwrap();
                        held.push(socket);
                    }
                    Reply::Status(..) => socket.write_all(body.as_bytes()).unwrap(),
                }
            }
            replies.len()
        });
        let mut clients = DexClients::new().unwrap();
        clients.near_base = Url::parse(&format!("http://{addr}/")).unwrap();
        clients.maya_base = clients.near_base.clone();
        clients.near_tokens_attempt_timeout = Duration::from_millis(300);
        (clients, server)
    }

    #[test]
    fn near_bad_request_with_no_liquidity_or_no_reason_suggests_another_swap() {
        use super::super::{DexDirection, explain_quote_refusal};
        for body in ["", r#"{"message":"No liquidity available"}"#] {
            let err = DexClients::near_decode::<Value>(StatusCode::BAD_REQUEST, body.as_bytes()).unwrap_err();
            assert_eq!(
                explain_quote_refusal(err, DexDirection::Buy, "BTC").message,
                "NEAR Intents can't quote this swap right now. Try another amount or coin."
            );
        }
    }

    #[test]
    fn transient_near_failures_do_not_suggest_a_different_swap() {
        use super::super::{DexDirection, explain_quote_refusal};
        for (status, expected) in [
            (401, NEAR_UNAVAILABLE),
            (403, NEAR_UNAVAILABLE),
            (451, NEAR_UNAVAILABLE),
            (408, NEAR_UNREACHABLE),
            (504, NEAR_UNREACHABLE),
            (429, "NEAR Intents is busy. Wait a moment and try again."),
            (500, "NEAR Intents is unavailable right now. Try again later."),
            (503, "NEAR Intents is unavailable right now. Try again later."),
        ] {
            for body in ["", r#"{"message":"service error"}"#] {
                let err = DexClients::near_decode::<Value>(StatusCode::from_u16(status).unwrap(), body.as_bytes()).unwrap_err();
                assert_eq!(explain_quote_refusal(err, DexDirection::Buy, "BTC").message, expected, "{status}");
            }
        }
    }

    #[test]
    fn only_a_near_bad_request_with_an_xrp_destination_suggests_a_tag() {
        use super::super::{DexDirection, explain_quote_refusal, explain_unpayable_destination};
        let internal = |status| DexClients::near_decode::<Value>(status, br#"{"message":"Internal server error"}"#).unwrap_err();
        let err = explain_unpayable_destination(internal(StatusCode::BAD_REQUEST), "XRP", "XRP");
        assert!(err.message.contains("destination tag"));
        for status in [StatusCode::INTERNAL_SERVER_ERROR, StatusCode::SERVICE_UNAVAILABLE, StatusCode::NOT_FOUND] {
            let err = explain_unpayable_destination(internal(status), "XRP", "XRP");
            assert_eq!(err.message, NEAR_UNAVAILABLE);
            assert!(err.data.is_none());
        }
        for chain in ["XRP", "BTC"] {
            let err = explain_quote_refusal(internal(StatusCode::BAD_REQUEST), DexDirection::Sell, chain);
            assert_eq!(err.message, NEAR_UNAVAILABLE);
        }
    }

    #[test]
    fn an_invalid_deadline_does_not_suggest_changing_the_amount() {
        for message in ["deadline is not valid", "deadline is not valid."] {
            let body = serde_json::json!({ "message": message }).to_string();
            let err = DexClients::near_decode::<Value>(StatusCode::BAD_REQUEST, body.as_bytes()).unwrap_err();
            let err = super::super::explain_quote_refusal(err, super::super::DexDirection::Buy, "BTC");
            assert_eq!(err.message, NEAR_UNAVAILABLE);
        }
    }

    #[tokio::test]
    async fn maya_access_errors_rate_limits_and_outages_do_not_blame_the_swap() {
        for status in [401, 403, 451, 429, 500, 503] {
            for body in ["", r#"{"error":"bad destination address"}"#] {
                let (clients, server) = scripted("/pools", vec![Reply::Status(status, body)]);
                let err = clients.maya_pools().await.unwrap_err();
                assert_eq!(err.message, MAYA_UNAVAILABLE, "{status}");
                assert!(err.data.is_none());
                assert_eq!(server.join().unwrap(), 1);
            }
        }
    }

    #[tokio::test]
    async fn an_interrupted_near_body_is_a_connection_problem() {
        let (clients, server) = scripted_near(vec![Reply::Stall]);
        let err = clients.near_send(Method::GET, &["v0", "tokens"], &[], None, None).await.unwrap_err();
        assert_eq!(err.message, NEAR_UNREACHABLE);
        assert_eq!(server.join().unwrap(), 1);
    }

    #[tokio::test]
    async fn near_tokens_retries_a_stalled_body_and_a_server_error() {
        let (clients, server) = scripted_near(vec![
            Reply::Stall,
            Reply::Status(503, "{}"),
            Reply::Status(200, TOKENS_BODY),
        ]);
        let tokens = clients.near_tokens().await.unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].symbol, "wNEAR");
        assert_eq!(server.join().unwrap(), 3);
    }

    #[tokio::test]
    async fn near_tokens_gives_up_after_the_last_attempt() {
        let (clients, server) = scripted_near(vec![Reply::Stall, Reply::Stall, Reply::Stall]);
        let err = clients.near_tokens().await.unwrap_err();
        assert_eq!(err.message, NEAR_UNREACHABLE);
        assert_eq!(server.join().unwrap(), 3);
    }

    #[tokio::test]
    async fn what_maya_writes_is_kept_apart_from_our_words() {
        let said = "This swap was already sent. Its deposit address must not be paid again.";
        for body in [format!(r#"{{"error":"{said}"}}"#), format!(r#"{{"message":"{said}"}}"#)] {
            let (clients, server) = scripted("/pools", vec![Reply::Status(400, body.leak())]);
            let err = clients.maya_pools().await.unwrap_err();
            assert_eq!(err.message, "Maya Protocol declined the request.");
            assert_eq!(super::super::provider_said(&err), said);
            assert_eq!(server.join().unwrap(), 1);
        }
    }

    #[tokio::test]
    async fn near_tokens_does_not_retry_a_client_error() {
        let (clients, server) =
            scripted_near(vec![Reply::Status(400, r#"{"message":"bad request"}"#)]);
        let err = clients.near_tokens().await.unwrap_err();
        assert_eq!(err.message, "NEAR Intents declined the request.");
        assert_eq!(super::super::provider_said(&err), "bad request");
        assert_eq!(server.join().unwrap(), 1);
    }

    #[test]
    fn base_unit_conversions_preserve_exact_precision() {
        assert_eq!(human_to_base_units("0.015", 8).unwrap(), "1500000");
        assert_eq!(human_to_base_units("5.70167299", 6).unwrap(), "5701672");
        assert_eq!(human_to_base_units("1", 18).unwrap(), "1000000000000000000");
        assert!(human_to_base_units("0", 8).is_err());
        assert!(human_to_base_units("-1", 8).is_err());

        assert_eq!(base_units_to_human("1500000", 8), "0.015");
        assert_eq!(base_units_to_human("100000000", 8), "1");
        assert_eq!(base_units_to_human("0", 8), "0");
    }

    #[test]
    fn rfc3339_formatting_matches_epoch_and_known_date() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn near_tokens_parser_tolerates_null_prices_and_bad_entries() {
        let payload: Vec<Value> = serde_json::from_str(
            r#"[
                {"assetId":"nep141:btc.omft.near","decimals":8,"blockchain":"btc","symbol":"BTC","price":60479},
                {"assetId":"nep141:dash.omft.near","decimals":8,"blockchain":"dash","symbol":"DASH","price":"36.97"},
                {"assetId":"nep141:unpriced.omft.near","decimals":18,"blockchain":"eth","symbol":"TEST","price":null},
                {"assetId":"broken","decimals":9999,"blockchain":"eth","symbol":"BAD"}
            ]"#,
        )
        .unwrap();
        let parsed = parse_near_tokens(payload);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].symbol, "BTC");
        assert_eq!(parsed[0].price, 60479.0);
        assert_eq!(parsed[1].symbol, "DASH");
        assert!((parsed[1].price - 36.97).abs() < 1e-6);
        assert_eq!(parsed[2].symbol, "TEST");
        assert_eq!(parsed[2].price, 0.0);
    }

    #[test]
    fn near_tokens_parser_drops_deprecated_tokens() {
        let payload: Vec<Value> = serde_json::from_str(
            r#"[
                {"assetId":"nep245:v2_1.omni.hot.tg:56_2CMMyVTGZkeyNZTSvS5sarzfir6g","decimals":18,"blockchain":"bsc","symbol":"USDT","price":1,"contractAddress":"0x55d398326f99059ff775485246999027b3197955"},
                {"assetId":"nep141:bsc-0x55d398326f99059ff775485246999027b3197955.omft.near","decimals":18,"blockchain":"bsc","symbol":"USDT(DEPRECATED)","price":1,"contractAddress":"0x55d398326f99059ff775485246999027b3197955"},
                {"assetId":"nep141:bsc.omft.near","decimals":18,"blockchain":"bsc","symbol":"BNB(DEPRECATED)","price":600},
                {"assetId":"nep141:xpl.omft.near","decimals":18,"blockchain":"plasma","symbol":"XPL_(deprecated)","price":0.2},
                {"assetId":"nep141:dash.omft.near","decimals":8,"blockchain":"dash","symbol":"DASH","price":36.97}
            ]"#,
        )
        .unwrap();
        let symbols: Vec<String> = parse_near_tokens(payload)
            .into_iter()
            .map(|t| t.symbol)
            .collect();
        assert_eq!(symbols, ["USDT", "DASH"]);
    }

    #[test]
    fn near_tokens_parser_lists_plain_symbols_only() {
        let token = |symbol: &str| {
            serde_json::json!({
                "assetId": "nep141:sol.omft.near", "decimals": 9, "blockchain": "sol",
                "symbol": symbol, "price": 1,
            })
        };
        let listed: Vec<String> = parse_near_tokens(
            ["USDC.e", "", " ", "a b", "a\"b", "$WIF"]
                .map(token)
                .into(),
        )
        .into_iter()
        .map(|t| t.symbol)
        .collect();
        assert_eq!(listed, ["USDC.e", "$WIF"]);
    }

    #[test]
    fn near_tokens_parser_keeps_the_dash_route_whatever_its_symbol() {
        let route = |symbol: &str| {
            parse_near_tokens(vec![serde_json::json!({
                "assetId": "nep141:dash.omft.near", "decimals": 8, "blockchain": "dash",
                "symbol": symbol, "price": 37,
            })])
        };
        for symbol in ["DASH", "Dash coin", ""] {
            let tokens = route(symbol);
            assert_eq!(tokens.len(), 1, "{symbol:?}");
            assert_eq!(tokens[0].asset_id, "nep141:dash.omft.near");
        }
    }

    #[test]
    fn maya_quote_asks_for_the_slippage_limit() {
        let query = maya_quote_query("BTC.BTC", 150_000_000, "bc1qdest");
        assert!(query.contains(&("tolerance_bps", "200".to_owned())));
        assert!(query.contains(&("amount", "150000000".to_owned())));
    }

    #[test]
    fn validate_maya_memo_accepts_real_format_memos_matching_the_swap() {
        const BTC_BECH32: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
        const BTC_BASE58: &str = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
        const EVM_EIP55: &str = "0x51a1449b3B6D635EddeC781cD47a99221712De97";
        const EVM_LOWER: &str = "0x51a1449b3b6d635eddec781cd47a99221712de97";
        const ARB_USDC: &str = "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831";
        const THOR_ADDR: &str = "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jws";
        const MAYA_ADDR: &str = "maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq";
        const ZEC_ADDR: &str = "t1K79TgQbqu74d6rBmsMu2oFEXEwAmdYiT7";
        const ADA_ADDR: &str = "addr1q9c8e2wjwj4uxsmrk2lqkkpqalwzvxgyx7uxjkfeg7xc3xa07c6qzwrcfh2x4f4z4uyez5lpd07v3jkh3ttn0xc2x7qspewtaa";

        assert_eq!(
            validate_maya_memo(&format!("=:b:{BTC_BECH32}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            Some(2_717_540)
        );
        assert_eq!(
            validate_maya_memo(
                &format!("s:BTC.BTC:{}:2717540", BTC_BECH32.to_ascii_uppercase()),
                "BTC.BTC",
                BTC_BECH32
            ),
            Some(2_717_540)
        );
        assert_eq!(
            validate_maya_memo(&format!("S:bb:{BTC_BECH32}:2717540/3/10"), "BTC.BTC", BTC_BECH32),
            Some(2_717_540)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:b:{BTC_BASE58}:2717540/1/0"), "BTC.BTC", BTC_BASE58),
            Some(2_717_540)
        );
        assert_eq!(
            validate_maya_memo(&format!("SWAP:ETH.ETH:{EVM_LOWER}:27e3"), "ETH.ETH", EVM_EIP55),
            Some(27_000)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:e:{EVM_EIP55}:27E3/1/0"), "ETH.ETH", EVM_LOWER),
            Some(27_000)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:a:{EVM_EIP55}:100/1/0"), "ARB.ETH", EVM_EIP55),
            Some(100)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:ac:{EVM_LOWER}:500000000/1/0"), ARB_USDC, EVM_EIP55),
            Some(500_000_000)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:ARB.USDC:{EVM_LOWER}:500000000/1/0"), ARB_USDC, EVM_EIP55),
            Some(500_000_000)
        );
        assert_eq!(
            validate_maya_memo(
                &format!("=:ARB.USDC-5831:{EVM_LOWER}:500000000/1/0"),
                ARB_USDC,
                EVM_EIP55
            ),
            Some(500_000_000)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:r:{THOR_ADDR}:100/1/0"), "THOR.RUNE", THOR_ADDR),
            Some(100)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:c:{MAYA_ADDR}:100/1/0"), "MAYA.CACAO", MAYA_ADDR),
            Some(100)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:z:{ZEC_ADDR}:100/1/0"), "ZEC.ZEC", ZEC_ADDR),
            Some(100)
        );
        assert_eq!(
            validate_maya_memo(&format!("=:aa:{ADA_ADDR}:100/1/0"), "ADA.ADA", ADA_ADDR),
            Some(100)
        );
    }

    #[test]
    fn validate_maya_memo_rejects_mismatched_and_malformed_memos() {
        const BTC_BECH32: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
        const BTC_OTHER: &str = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
        const BTC_BASE58: &str = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
        const EVM_EIP55: &str = "0x51a1449b3B6D635EddeC781cD47a99221712De97";
        const ARB_USDC: &str = "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831";
        const MAYA_ADDR: &str = "maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq";
        const ZEC_ADDR: &str = "t1K79TgQbqu74d6rBmsMu2oFEXEwAmdYiT7";

        for (memo, asset, dest) in [
            // Wrong destination / Base58 case mismatch / MayaName / custom refund suffix
            (format!("=:b:{BTC_OTHER}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            (
                format!("=:b:{}:2717540/1/0", BTC_BASE58.to_ascii_lowercase()),
                "BTC.BTC",
                BTC_BASE58,
            ),
            (
                format!("=:z:{}:100/1/0", ZEC_ADDR.to_ascii_lowercase()),
                "ZEC.ZEC",
                ZEC_ADDR,
            ),
            ("=:b:alice:2717540/1/0".into(), "BTC.BTC", BTC_BECH32),
            ("=:b:alice:2717540/1/0".into(), "BTC.BTC", "alice"),
            ("=:c:alice:100/1/0".into(), "MAYA.CACAO", MAYA_ADDR),
            ("=:c:alice:100/1/0".into(), "MAYA.CACAO", "alice"),
            (
                format!("=:b:{BTC_BECH32}/XagqqFetxiDb9wbartKDrXgnqLah6SqX2S:2717540/1/0"),
                "BTC.BTC",
                BTC_BECH32,
            ),
            ("=:b::2717540/1/0".into(), "BTC.BTC", BTC_BECH32),
            // Wrong asset / uppercase short code / unmapped alias / synth & trade / bad suffix
            (format!("=:e:{BTC_BECH32}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:B:{BTC_BECH32}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:BTC/BTC:{BTC_BECH32}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:BTC~BTC:{BTC_BECH32}:2717540/1/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:m:{MAYA_ADDR}:100/1/0"), "MAYA.CACAO", MAYA_ADDR),
            (format!("=:ETH.ETH:{EVM_EIP55}:100/1/0"), "ARB.ETH", EVM_EIP55),
            (format!("=:ARB.USDC-9999:{EVM_EIP55}:100/1/0"), ARB_USDC, EVM_EIP55),
            (format!("=:ARB.USDC-:{EVM_EIP55}:100/1/0"), ARB_USDC, EVM_EIP55),
            (format!("=:ETH.USDC:{EVM_EIP55}:100/1/0"), ARB_USDC, EVM_EIP55),
            (format!("=:ec:{EVM_EIP55}:100/1/0"), ARB_USDC, EVM_EIP55),
            // Extra trailing fields (affiliate, bps, empty colon, pipe comment)
            (format!("=:b:{BTC_BECH32}:2717540/1/0:ns:12"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/1/0:ns"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/1/0:"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/1/0|junk"), "BTC.BTC", BTC_BECH32),
            // Bad op
            (format!("+:BTC.BTC:{BTC_BECH32}:100"), "BTC.BTC", BTC_BECH32),
            (format!("-:BTC.BTC:{BTC_BECH32}:100"), "BTC.BTC", BTC_BECH32),
            (format!("add:BTC.BTC:{BTC_BECH32}:100"), "BTC.BTC", BTC_BECH32),
            (format!(":b:{BTC_BECH32}:100"), "BTC.BTC", BTC_BECH32),
            // Missing, zero, or malformed limit / streaming suffix
            (format!("=:b:{BTC_BECH32}"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:0"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:0/1/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:0e5"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/1"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/1/0/9"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:2717540/a/0"), "BTC.BTC", BTC_BECH32),
            (format!("=:b:{BTC_BECH32}:27e+3"), "BTC.BTC", BTC_BECH32),
        ] {
            assert_eq!(
                validate_maya_memo(&memo, asset, dest),
                None,
                "expected refusal for memo={memo:?}, asset={asset:?}, dest={dest:?}"
            );
        }
    }

    fn status(json: &str) -> MayaTxStatusResponse {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn maya_refund_never_reads_as_delivered() {
        let refunded = status(
            r#"{"tx":{"id":"AA"},"stages":{},"out_txs":[
                {"id":"BEEF","chain":"DASH","to_address":"XwalletRefund","memo":"REFUND:AA"}]}"#,
        );
        assert_eq!(
            maya_outcome(&refunded, "bc1qdest"),
            MayaOutcome::Refunded(Some("BEEF".into()))
        );

        let delivered = status(
            r#"{"tx":{"id":"AA"},"out_txs":[
                {"id":"0000","chain":"MAYA","to_address":"maya1fee","memo":"OUT:AA"},
                {"id":"CAFE","chain":"BTC","to_address":"BC1QDEST","memo":"OUT:AA"}]}"#,
        );
        assert_eq!(maya_outcome(&delivered, "bc1qdest"), MayaOutcome::Delivered("CAFE".into()));

        let elsewhere = status(
            r#"{"tx":{"id":"AA"},"out_txs":[{"id":"CAFE","to_address":"bc1qother","memo":"OUT:AA"}]}"#,
        );
        assert_eq!(maya_outcome(&elsewhere, "bc1qdest"), MayaOutcome::InProgress);
        assert_eq!(
            maya_outcome(&status(r#"{"stages":{"inbound_observed":{"started":false}}}"#), "bc1qdest"),
            MayaOutcome::NotSeen
        );
    }

    #[tokio::test]
    #[ignore]
    async fn live_near_and_maya_probe() {
        let clients = DexClients::new().unwrap();
        let near = clients.near_tokens().await;
        println!("NEAR: {:?}", near.as_ref().map(|v| v.len()));
        if let Err(e) = &near {
            println!("NEAR ERR: {:?}", e);
        }
        let maya = clients.maya_pools().await;
        println!("MAYA: {:?}", maya.as_ref().map(|v| v.len()));
        assert!(near.is_ok(), "near_tokens failed: {:?}", near);
        assert!(maya.is_ok(), "maya_pools failed: {:?}", maya);
    }
}
