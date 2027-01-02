//! Dash DEX: non-custodial cross-chain swaps powered directly by NEAR Intents
//! 1Click (Buy + Sell, memo-free) and Maya Protocol (Sell + Maya-only assets),
//! requiring zero private API keys.

mod address;
mod known;
mod providers;
mod store;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dashcore::hashes::sha256;
use dw_engine::{
    ChangePolicy, CoinSource, DashNetwork, EngineError, FeeMode, HistoryFilter, HistoryQuery, HistorySort, NetworkSession, PreparedOutput,
    PreparedSummary, Recipient, SMALL_CHANGE, SendFailure, TxCategory, TxRecord, TxStatus, TxStatusKind, TxType, WalletId,
};
use dw_vault::LockState;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use self::address::{
    canonical_chain, chain_display_name, example_address, validate_external_address,
};
use self::providers::{
    DexClients, MayaOutcome, NearQuoteBody, NearStatusEnvelope, base_units_to_human,
    format_rfc3339_utc, human_to_base_units, maya_outcome, maya_pool_usd_price,
    validate_maya_memo,
};
use self::store::DexStore;
use super::send::{self, BroadcastOutcome};
use crate::error::{AppError, DexAddressRole, ErrorData};
use crate::ipc::commands;
use crate::state::{AppState, parse_wallet_id};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

const CATALOG_TTL: Duration = Duration::from_secs(60);
const SLIPPAGE_BPS: u32 = 200; // 2%
/// Maya's memo may write its limit short (`271e4`), rounded down.
const MAYA_LIMIT_BPS: u32 = SLIPPAGE_BPS + 100;
/// DASH worth more than this many times what it buys is refused.
const MAX_DEPOSIT_MULTIPLE: f64 = 2.0;
/// The payout's flat fee can double a very small swap; Review warns about a loss below this.
const REFUSED_LOSS_USD: f64 = 5.0;
/// How old the wallet's own DASH price may be to check a quote against, as Review shows it.
const RATE_FRESH_SECS: u64 = 1_800;
const QUOTE_DEADLINE_SECS: u64 = 3_600; // 1 hour deposit window
const MAYA_MIN_DEPOSIT_DUFFS: u64 = 10_000;
const MAX_SWAP_MEMO_BYTES: usize = 80;
const WALLET_MATCH_SKEW_SECS: u64 = 300;
const WALLET_MATCH_HISTORY_LIMIT: u32 = 200;
/// How long an issued Sell quote stays known after it expires, so a draft
/// made from it can still be broadcast or recorded once.
const SELL_QUOTE_GRACE_SECS: u64 = 86_400;
/// The fee a Sell deposit may pay beyond twice the recommended fee for
/// its size: change this small goes to the fee.
const SELL_FEE_CHANGE_ALLOWANCE: u64 = SMALL_CHANGE;
/// The fee rate the pre-signing reset sets.
const SELL_FEE_PER_KB: u64 = dw_engine::RECOMMENDED_FEE_PER_KB;
const SELL_FEE_MODE: FeeMode = FeeMode::Recommended { target_blocks: 6 };

pub(crate) struct Dex {
    clients: OnceLock<Result<DexClients, AppError>>,
    cache: Mutex<Option<CachedCatalog>>,
    /// Live Sell quotes this app issued, by [`SellQuote::key`]: the only
    /// deposits a Sell draft may pay, and the terms its order is saved with.
    sell_quotes: Mutex<HashMap<[u8; 32], (SellQuote, SellTerms)>>,
    /// Quotes whose deposit is being handed to the network.
    sending: Mutex<HashSet<[u8; 32]>>,
    /// Held while a Sell order's row is added or removed.
    sell_rows: tokio::sync::Mutex<()>,
    /// Tests: saving a Sell order fails, as on a full or read-only disk.
    #[cfg(test)]
    saves_fail: std::sync::atomic::AtomicBool,
}

/// A deposit being handed to the network ([`Dex::sending`]).
struct Sending<'a>(&'a Dex, [u8; 32]);

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.in_flight().remove(&self.1);
    }
}

/// What an issued Sell quote swaps, for its order record: the provider, the
/// asset, the destination and the amounts the backend quoted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SellTerms {
    provider: DexProvider,
    asset_id: String,
    maya_asset_id: Option<String>,
    symbol: String,
    chain: String,
    to_address: String,
    /// Where the provider returns the DASH; `None` for Maya, which returns it
    /// to the address of the deposit's first coin.
    refund_address: Option<String>,
    from_amount: String,
    expected_to_amount: String,
}

impl SellTerms {
    fn of(quote: &DexQuote, asset: &DexAsset, to_address: &str, refund_address: Option<&str>) -> Self {
        Self {
            provider: quote.provider,
            asset_id: quote.asset_id.clone(),
            maya_asset_id: asset.maya_asset_id.clone(),
            symbol: asset.symbol.clone(),
            chain: asset.chain.clone(),
            to_address: to_address.to_owned(),
            refund_address: refund_address.map(str::to_owned),
            from_amount: quote.from_amount.clone(),
            expected_to_amount: quote.expected_to_amount.clone(),
        }
    }
}

/// What a Sell deposit pays: the reviewed quote's deposit address, amount,
/// swap memo (with its price limit) and expiry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SellQuote {
    deposit_address: String,
    amount_duffs: u64,
    memo: Option<String>,
    expires_at: u64,
}

impl SellQuote {
    fn new(deposit_address: &str, amount_duffs: u64, memo: Option<&str>, expires_at: u64) -> Self {
        Self {
            deposit_address: deposit_address.trim().to_owned(),
            amount_duffs,
            memo: memo.map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned),
            expires_at,
        }
    }

    /// The quote a saved Sell order's deposit pays.
    fn of(order: &DexOrder) -> Option<Self> {
        let amount = human_to_base_units(&order.from_amount, 8).ok()?.parse().ok()?;
        Some(Self::new(&order.deposit_address, amount, order.deposit_memo.as_deref(), order.expires_at?))
    }

    /// The deposit's one-shot payment key: a second transaction for the
    /// same quote is refused by the engine's invoice binding.
    fn key(&self) -> [u8; 32] {
        let text = format!(
            "dw.dex.sell.v1\n{}\n{}\n{}\n{}",
            self.deposit_address,
            self.amount_duffs,
            self.memo.as_deref().unwrap_or(""),
            self.expires_at
        );
        sha256::Hash::hash(text.as_bytes()).to_byte_array()
    }

    /// The prepared deposit pays exactly this quote: one output to the
    /// deposit address for the amount, the memo output only with a memo, and
    /// otherwise change to the wallet itself.
    fn check_outputs(&self, outputs: &[PreparedOutput]) -> Result<(), AppError> {
        let deposit = |o: &PreparedOutput| {
            !o.is_change
                && !o.is_mine
                && o.address.as_deref() == Some(self.deposit_address.as_str())
                && o.amount == self.amount_duffs
        };
        let memo = |o: &PreparedOutput| !o.is_change && !o.is_mine && o.address.is_none() && o.amount == 0;
        let deposits = outputs.iter().filter(|o| deposit(o)).count();
        let memos = outputs.iter().filter(|o| memo(o)).count();
        let own_change = |o: &PreparedOutput| o.is_change && o.is_mine;
        let others = outputs.iter().any(|o| !deposit(o) && !memo(o) && !own_change(o));
        if deposits != 1 || memos != usize::from(self.memo.is_some()) || others {
            return Err(fail("The swap deposit differs from the reviewed quote. Review the swap again."));
        }
        Ok(())
    }
}

struct CachedCatalog {
    fetched_at: Instant,
    catalog: DexCatalog,
    dash_near_id: Option<String>,
}

impl Default for Dex {
    fn default() -> Self {
        Self {
            clients: OnceLock::new(),
            cache: Mutex::new(None),
            sell_quotes: Mutex::new(HashMap::new()),
            sending: Mutex::new(HashSet::new()),
            sell_rows: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            saves_fail: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

impl Dex {
    fn clients(&self) -> Result<&DexClients, AppError> {
        self.clients
            .get_or_init(DexClients::new)
            .as_ref()
            .map_err(Clone::clone)
    }

    fn cached(&self) -> Option<(DexCatalog, Option<String>)> {
        let guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let entry = guard.as_ref()?;
        (entry.fetched_at.elapsed() < CATALOG_TTL)
            .then(|| (entry.catalog.clone(), entry.dash_near_id.clone()))
    }

    fn quotes(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], (SellQuote, SellTerms)>> {
        self.sell_quotes.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Remembers a live Sell quote handed to the renderer, with its terms.
    fn issue_sell(&self, quote: &DexQuote, amount_duffs: u64, terms: SellTerms, now: u64) {
        let (Some(address), Some(expires_at)) = (quote.deposit_address.as_deref(), quote.expires_at) else {
            return;
        };
        let issued = SellQuote::new(address, amount_duffs, quote.deposit_memo.as_deref(), expires_at);
        let mut quotes = self.quotes();
        quotes.retain(|_, (q, _)| q.expires_at.saturating_add(SELL_QUOTE_GRACE_SECS) > now);
        quotes.insert(issued.key(), (issued, terms));
    }

    /// The key and terms of `quote`, refused unless this app issued exactly that quote.
    fn reviewed_sell_terms(&self, quote: &SellQuote) -> Result<([u8; 32], SellTerms), AppError> {
        let key = quote.key();
        match self.quotes().get(&key) {
            Some((issued, terms)) if issued == quote => Ok((key, terms.clone())),
            _ => Err(fail("This swap quote changed. Review the swap again.")),
        }
    }

    #[cfg(test)]
    fn reviewed_sell(&self, quote: &SellQuote) -> Result<[u8; 32], AppError> {
        self.reviewed_sell_terms(quote).map(|(key, _)| key)
    }

    pub(crate) fn sell_quote(&self, key: &[u8; 32]) -> Option<SellQuote> {
        self.quotes().get(key).map(|(q, _)| q.clone())
    }

    fn issued_sell(&self, key: &[u8; 32]) -> Option<(SellQuote, SellTerms)> {
        self.quotes().get(key).cloned()
    }

    fn in_flight(&self) -> std::sync::MutexGuard<'_, HashSet<[u8; 32]>> {
        self.sending.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Saves the order of a deposit about to be sent, which is not sent
    /// without it.
    async fn save_unsent(&self, store: &DexStore, order: &DexOrder) -> Result<(), AppError> {
        let _rows = self.sell_rows.lock().await;
        let saved = store.save(order).await;
        #[cfg(test)]
        let saved = match self.saves_fail.load(std::sync::atomic::Ordering::SeqCst) {
            true => Err(fail("")),
            false => saved,
        };
        saved.map_err(|_| {
            let mut unsaved = AppError::from(EngineError::Storage(String::new()));
            unsaved.message = "The swap couldn't be saved, so nothing was sent.".into();
            unsaved
        })
    }

    /// `None` while the quote's deposit is already being handed over.
    fn sending(&self, key: [u8; 32]) -> Option<Sending<'_>> {
        self.in_flight().insert(key).then(|| Sending(self, key))
    }

    fn store_cache(&self, catalog: DexCatalog, dash_near_id: Option<String>) {
        let mut guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(CachedCatalog {
            fetched_at: Instant::now(),
            catalog,
            dash_near_id,
        });
    }
}

pub(super) fn fail(message: impl Into<String>) -> AppError {
    AppError::invalid_argument(message)
}

/// A provider's refusal: `message` is ours, `said` the provider's own words,
/// kept apart so that nothing takes them for ours.
pub(super) fn declined(message: &'static str, said: String) -> AppError {
    fail(message).with(ErrorData::Reason { reason: said })
}

/// What the provider itself said of its refusal; empty for any other error.
fn provider_said(err: &AppError) -> &str {
    match &err.data {
        Some(ErrorData::Reason { reason }) => reason,
        _ => "",
    }
}

fn amount_after<'a>(message: &'a str, phrase: &str) -> Option<&'a str> {
    let at = message.to_ascii_lowercase().find(phrase)?;
    let rest = &message[at + phrase.len()..];
    Some(&rest[..rest.bytes().take_while(u8::is_ascii_digit).count()])
}

fn sell_quote_error(err: AppError) -> AppError {
    let bound = |phrase| {
        amount_after(provider_said(&err), phrase)?
            .parse::<u64>()
            .ok()
            .filter(|amount| *amount > 0)
    };
    let limit = bound("try at least ")
        .map(|duffs| ErrorData::DexSellLimit { duffs, minimum: true })
        .or_else(|| bound("try at most ")
            .map(|duffs| ErrorData::DexSellLimit { duffs, minimum: false }));
    let mut err = explain_near_quote_error(err, 8, "DASH");
    if let Some(limit) = limit {
        err.data = Some(limit);
    }
    err
}

fn explain_quote_refusal(err: AppError, direction: DexDirection, chain: &str) -> AppError {
    let err = explain_address_refusal(err, direction, chain);
    let maya = err.message.starts_with("Maya Protocol declined the request");
    if !maya && !err.message.starts_with("NEAR Intents declined the request") {
        return err;
    }
    match provider_said(&err).trim().trim_end_matches('.').to_ascii_lowercase().as_str() {
        "no route available" => fail("No swap route is currently available for this amount."),
        "amount is too low" | "amount is too low for bridge" => fail("The amount is below the swap minimum."),
        "amount is too high" | "amount is too high for bridge" => fail("Amount is too large."),
        reason if maya && (reason.is_empty() || reason.contains("halted") || reason.contains("paused")) => fail(providers::MAYA_UNAVAILABLE),
        _ if maya => fail("No swap route is currently available for this amount."),
        "internal server error" | "deadline is not valid" => fail(providers::NEAR_UNAVAILABLE),
        _ => fail("NEAR Intents can't quote this swap right now. Try another amount or coin."),
    }
}

fn explain_near_quote_error(err: AppError, decimals: u8, symbol: &str) -> AppError {
    let said = provider_said(&err);
    let minimum = amount_after(said, "try at least ");
    if let Some(digits) = minimum.filter(|d| d.bytes().any(|b| b != b'0')) {
        fail(format!(
            "The minimum for this swap is {} {symbol}.",
            base_units_to_human(digits, decimals)
        ))
    } else if let Some(digits) = amount_after(said, "try at most ").filter(|d| d.bytes().any(|b| b != b'0')) {
        fail(format!(
            "The maximum for this swap is {} {symbol}.",
            base_units_to_human(digits, decimals)
        ))
    } else {
        err
    }
}

fn provider_address_refusal(role: DexAddressRole, message: impl Into<String>) -> AppError {
    fail(message).with(ErrorData::DexAddressRefused { role, permanent: false })
}

fn check_swap_address(chain: &str, address: &str, role: DexAddressRole) -> Result<(), AppError> {
    validate_external_address(chain, address).map_err(|message| fail(message).with(ErrorData::DexAddressRefused { role, permanent: true }))
}

/// A generic server error on XRP can mean the account requires a tag.
fn explain_unpayable_destination(err: AppError, chain: &str, symbol: &str) -> AppError {
    let said = provider_said(&err).to_ascii_lowercase();
    if chain == "XRP" && err.message == "NEAR Intents declined the request." && said.trim() == "internal server error" {
        provider_address_refusal(DexAddressRole::Destination, "No quote for this XRP address. It may need a destination tag, which swaps can't send.")
    } else if chain == "STELLAR" && said.contains("withdraw to exchange") {
        provider_address_refusal(DexAddressRole::Destination, "Swaps can't send to an exchange's Stellar address.")
    } else if chain == "STELLAR" && said.contains("does not have a trustline") {
        provider_address_refusal(DexAddressRole::Destination, format!("This Stellar address can't receive {symbol} yet. Add {symbol} in its wallet first."))
    } else {
        err
    }
}

fn explain_address_refusal(err: AppError, direction: DexDirection, chain: &str) -> AppError {
    let message = provider_said(&err).to_ascii_lowercase();
    let (address_role, role) = match direction {
        DexDirection::Buy if message.contains("refundto is not valid") => (DexAddressRole::Refund, "refund"),
        DexDirection::Sell if message.contains("recipient is not valid") || message.contains("bad destination address") => {
            (DexAddressRole::Destination, "destination")
        }
        _ => return err,
    };
    provider_address_refusal(address_role, format!(
        "That {role} address isn't a valid {} address. Check it and try again.",
        chain_display_name(chain)
    ))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DexDirection {
    Sell,
    Buy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DexProvider {
    Near,
    Maya,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DexOrderStatus {
    AwaitingDeposit,
    /// Less than the quoted amount arrived: refunded at the deadline, not swapped.
    Incomplete,
    Pending,
    Swapping,
    Completed,
    Refunded,
    Failed,
    Expired,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DexAsset {
    /// Canonical identifier, e.g. `"BTC.BTC"`, `"ARB.USDC-0xaf88..."`, `"THOR.RUNE"`.
    pub id: String,
    pub symbol: String,
    pub name: String,
    /// Upper-case chain code, e.g. `"BTC"`, `"ETH"`, `"ARB"`, `"SOL"`.
    pub chain: String,
    pub chain_name: String,
    pub decimals: u8,
    pub price_usd: f64,
    pub near_asset_id: Option<String>,
    pub maya_asset_id: Option<String>,
    pub supports_buy: bool,
    pub supports_sell: bool,
    pub halted: bool,
    pub example_address: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DexCatalog {
    pub assets: Vec<DexAsset>,
    pub dash_price_usd: f64,
    pub maya_global_halt: bool,
    /// Set when NEAR Intents could not be reached or parsed (Buy Dash unavailable).
    pub near_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DexQuoteRequest {
    pub direction: DexDirection,
    /// Canonical `DexAsset.id` of the non-DASH asset.
    pub asset_id: String,
    pub amount: String,
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub exact_output: bool,
    /// Destination address for Sell; refund address for Buy. Optional when `dry` is true.
    pub address: Option<String>,
    /// True for indicative pricing only (no live deposit address or order created).
    pub dry: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DexQuote {
    pub direction: DexDirection,
    pub provider: DexProvider,
    pub asset_id: String,
    pub from_amount: String,
    pub expected_to_amount: String,
    pub min_to_amount: Option<String>,
    pub estimated_seconds: Option<u64>,
    pub fee_summary: Option<String>,
    /// The catalog's price of the non-DASH asset when it was quoted; 0 when it has none.
    pub asset_price_usd: f64,
    pub requires_memo: bool,
    pub deposit_address: Option<String>,
    pub deposit_memo: Option<String>,
    pub expires_at: Option<u64>,
    /// Populated when `dry == false` for Buy orders (already persisted in the wallet).
    pub order_id: Option<String>,
}

enum SellAmount {
    Dash(u64),
    Receive(String),
}

impl SellAmount {
    fn parse(amount: &str, exact_output: bool, decimals: u8) -> Result<Self, AppError> {
        if exact_output {
            if amount.trim().split_once('.').is_some_and(|(_, fraction)| fraction.len() > usize::from(decimals)) {
                return Err(fail("Too many decimal places for the receive asset."));
            }
            Ok(Self::Receive(human_to_base_units(amount, decimals)?))
        } else {
            human_to_base_units(amount, 8)?
                .parse().map(Self::Dash).map_err(|_| fail("Amount is too large."))
        }
    }

    fn deposit(&self, quote: &providers::NearQuoteDetail) -> Result<u64, AppError> {
        match self {
            Self::Dash(duffs) => Ok(*duffs),
            Self::Receive(target) => {
                if quote.amount_out.as_ref() != Some(target) || quote.min_amount_out.as_ref() != Some(target) {
                    return Err(fail("The quote does not guarantee the requested receive amount."));
                }
                quote.amount_in.as_deref()
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .filter(|duffs| *duffs > 0)
                    .ok_or_else(|| fail("The quote has no valid DASH deposit amount."))
            }
        }
    }
}

/// Refuses a quote whose minimum is more than `slippage_bps` below what it
/// shows: the provider may pay out that minimum. Providers round it down.
fn check_slippage(expected: Option<&str>, minimum: Option<&str>, slippage_bps: u32) -> Result<(), AppError> {
    let units = |raw: Option<&str>| raw?.trim().parse::<u128>().ok().filter(|v| *v > 0);
    let kept = u128::from(10_000 - slippage_bps);
    let least = units(expected).and_then(|v| v.checked_mul(kept)).map(|v| v / 10_000);
    if least.is_none() || units(minimum) < least {
        return Err(fail("This quote may pay much less than it shows. Refresh it, or try again later."));
    }
    Ok(())
}

/// Paying `paid` dollars for what is worth `worth` is refused, not warned about.
pub(super) fn far_over(paid: f64, worth: f64) -> bool {
    paid > worth * MAX_DEPOSIT_MULTIPLE && paid - worth > REFUSED_LOSS_USD
}

/// Refuses a fixed receive amount that asks for far more DASH than it is
/// worth. Without the wallet's own DASH price or the asset's, there is
/// nothing to compare with, and Review says the value could not be checked.
fn check_deposit_value(deposit_duffs: u64, receive: &str, asset_usd: f64, dash_usd: Option<f64>) -> Result<(), AppError> {
    let received_usd = receive.parse::<f64>().unwrap_or(0.0) * asset_usd;
    let Some(dash_usd) = dash_usd.filter(|_| received_usd > 0.0) else {
        return Ok(());
    };
    let deposit_usd = deposit_duffs as f64 / 100_000_000.0 * dash_usd;
    if far_over(deposit_usd, received_usd) {
        return Err(fail("This quote asks for far more DASH than the amount is worth. Refresh it, or try again later."));
    }
    Ok(())
}

/// The wallet's own price of a DASH in `currency`, from the price service
/// rather than from who asks to be paid. `None` with prices off or out of date.
pub(super) async fn wallet_dash_price(state: &AppState, currency: &str) -> Option<f64> {
    let engine = state.engine.clone().wait().await.ok()?;
    let rate = engine.rates().currencies().into_iter().find(|c| c.code == currency)?;
    let fresh = now_secs().checked_sub(rate.rate_at).is_some_and(|age| age <= RATE_FRESH_SECS);
    rate.price.parse::<f64>().ok().filter(|price| fresh && *price > 0.0)
}

async fn wallet_dash_usd(state: &AppState) -> Option<f64> {
    wallet_dash_price(state, "USD").await
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DexOrder {
    pub id: String,
    pub direction: DexDirection,
    pub provider: DexProvider,
    pub asset_id: String,
    pub symbol: String,
    pub chain: String,
    pub from_amount: String,
    pub expected_to_amount: String,
    pub actual_to_amount: Option<String>,
    pub to_address: String,
    pub refund_address: Option<String>,
    pub deposit_address: String,
    pub deposit_memo: Option<String>,
    pub dash_txid: Option<String>,
    pub outbound_tx_hash: Option<String>,
    pub explorer_url: Option<String>,
    pub refund_reason: Option<String>,
    pub status: DexOrderStatus,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub updated_at: u64,
}

impl DexOrder {
    /// The order as the app shows it: a coin whose name the app would not
    /// list goes by its chain and its contract, or a `?` on its chain without
    /// one. The saved order keeps its name.
    fn shown(mut self) -> Self {
        if dw_uri::text::check_ticker(&self.symbol).is_err() {
            let contract: String = (self.asset_id.split_once('-'))
                .map(|(_, contract)| contract.split('~').next().unwrap_or_default())
                .unwrap_or_default()
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect();
            let chain = match chain_display_name(&self.chain) {
                "External" if dw_uri::text::check_ticker(&self.chain).is_ok() => self.chain.as_str(),
                chain => chain,
            };
            self.symbol = match contract.len() {
                0 => format!("? ({chain})"),
                n if n <= 12 => format!("{chain} {contract}"),
                n => format!("{chain} {}…{}", &contract[..6], &contract[n - 4..]),
            };
        }
        self
    }
}

async fn open_mainnet(state: &AppState) -> Result<(Arc<NetworkSession>, u64), AppError> {
    let (session, epoch) = state.session_and_epoch().await?;
    if *session.network() != DashNetwork::Mainnet {
        return Err(fail("Dash DEX is available on Mainnet only."));
    }
    if !matches!(
        session.vault().status().state,
        LockState::Unlocked | LockState::Unencrypted
    ) {
        return Err(AppError::from(dw_vault::VaultError::Locked));
    }
    Ok((session, epoch))
}

/// A valid mainnet Dash address that is no wallet's (hash160 of zeros): it stands in for the
/// wallet's receiving address in a preview quote, which is dry and never kept.
const PREVIEW_RECEIVE_ADDRESS: &str = "XagqqFetxiDb9wbartKDrXgnqLah6SqX2S";

/// Quotes a swap for `wallet_receive`; a live (`dry: false`) Buy is kept in `store`, which a preview
/// does not have. `dash_usd` is the wallet's own DASH price ([`wallet_dash_usd`]).
async fn quote_swap(
    state: &AppState,
    request: DexQuoteRequest,
    wallet_receive: String,
    store: Option<DexStore>,
    dash_usd: Option<f64>,
) -> Result<DexQuote, AppError> {
    let (catalog, dash_near_id) = load_catalog(state).await?;
    let asset = catalog
        .assets
        .iter()
        .find(|a| a.id.eq_ignore_ascii_case(&request.asset_id))
        .cloned()
        .ok_or_else(|| fail("Selected swap asset is not available."))?;

    let clients = state.dex.clients()?;
    let now = now_secs();
    let deadline_ts = now + QUOTE_DEADLINE_SECS;
    let deadline_iso = format_rfc3339_utc(deadline_ts);

    match request.direction {
        DexDirection::Buy => {
            if request.exact_output {
                return Err(fail("A fixed receive amount requires selling DASH."));
            }
            if !asset.supports_buy {
                return Err(fail("Buying Dash with this asset is not supported (Maya-only asset)."));
            }
            let near_origin = asset
                .near_asset_id
                .as_deref()
                .ok_or_else(|| fail("This asset is not routable via NEAR Intents."))?;
            let near_dash = dash_near_id
                .as_deref()
                .ok_or_else(|| fail("DASH is temporarily unavailable on NEAR Intents."))?;
            let refund_addr = match request.address.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(addr) => {
                    check_swap_address(&asset.chain, addr, DexAddressRole::Refund)?;
                    addr.to_owned()
                }
                None if request.dry => asset
                    .example_address
                    .clone()
                    .ok_or_else(|| fail("Enter a refund address to quote this asset."))?,
                None => return Err(fail("A refund address is required to buy Dash.")),
            };
            let base_amount = human_to_base_units(&request.amount, asset.decimals)?;
            let body = NearQuoteBody {
                dry: request.dry,
                swap_type: "EXACT_INPUT",
                slippage_tolerance: SLIPPAGE_BPS,
                origin_asset: near_origin,
                deposit_type: "ORIGIN_CHAIN",
                destination_asset: near_dash,
                amount: &base_amount,
                refund_to: &refund_addr,
                refund_type: "ORIGIN_CHAIN",
                recipient: &wallet_receive,
                recipient_type: "DESTINATION_CHAIN",
                deadline: &deadline_iso,
                deposit_mode: "SIMPLE",
            };
            let resp = clients
                .near_quote(&body)
                .await
                .map_err(|e| {
                    explain_quote_refusal(
                        explain_near_quote_error(e, asset.decimals, &asset.symbol),
                        DexDirection::Buy,
                        &asset.chain,
                    )
                })?;
            check_slippage(resp.quote.amount_out.as_deref(), resp.quote.min_amount_out.as_deref(), SLIPPAGE_BPS)?;
            let expected = resp
                .quote
                .amount_out
                .as_deref()
                .map(|v| base_units_to_human(v, 8))
                .or_else(|| resp.quote.amount_out_formatted.clone())
                .unwrap_or_else(|| "0".into());
            let min_out = resp
                .quote
                .min_amount_out
                .as_deref()
                .map(|v| base_units_to_human(v, 8));
            let from_fmt = resp
                .quote
                .amount_in_formatted
                .clone()
                .unwrap_or_else(|| request.amount.trim().to_owned());

            let mut order_id = None;
            if !request.dry {
                let deposit_address = resp
                    .quote
                    .deposit_address
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| fail("NEAR Intents did not return a deposit address."))?;
                let order = DexOrder {
                    id: deposit_address.clone(),
                    direction: DexDirection::Buy,
                    provider: DexProvider::Near,
                    asset_id: asset.id.clone(),
                    symbol: asset.symbol.clone(),
                    chain: asset.chain.clone(),
                    from_amount: from_fmt.clone(),
                    expected_to_amount: expected.clone(),
                    actual_to_amount: None,
                    to_address: wallet_receive.clone(),
                    refund_address: Some(refund_addr),
                    deposit_address: deposit_address.clone(),
                    deposit_memo: resp.quote.deposit_memo.clone().filter(|m| !m.is_empty()),
                    dash_txid: None,
                    outbound_tx_hash: None,
                    explorer_url: Some(near_page(&deposit_address)),
                    refund_reason: None,
                    status: DexOrderStatus::AwaitingDeposit,
                    created_at: now,
                    expires_at: Some(deadline_ts),
                    updated_at: now,
                };
                store
                    .ok_or_else(|| fail("Dash DEX is available on Mainnet only."))?
                    .save(&order)
                    .await?;
                order_id = Some(order.id);
            }

            Ok(DexQuote {
                direction: DexDirection::Buy,
                provider: DexProvider::Near,
                asset_id: asset.id,
                from_amount: from_fmt,
                expected_to_amount: expected,
                min_to_amount: min_out,
                estimated_seconds: resp.quote.time_estimate,
                fee_summary: None,
                asset_price_usd: asset.price_usd,
                requires_memo: resp
                    .quote
                    .deposit_memo
                    .as_deref()
                    .is_some_and(|m| !m.trim().is_empty()),
                deposit_address: resp.quote.deposit_address,
                deposit_memo: resp.quote.deposit_memo.filter(|m| !m.trim().is_empty()),
                expires_at: Some(deadline_ts),
                order_id,
            })
        }

        DexDirection::Sell => {
            let destination = request.address.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let dest_addr = match destination {
                Some(addr) => {
                    check_swap_address(&asset.chain, addr, DexAddressRole::Destination)?;
                    addr.to_owned()
                }
                None if request.dry => asset
                    .example_address
                    .clone()
                    .ok_or_else(|| fail("Enter a destination address to quote this asset."))?,
                None => return Err(fail("Enter a destination address.")),
            };

            let amount = SellAmount::parse(&request.amount, request.exact_output, asset.decimals)?;

            // Try NEAR Intents when available; fall back or compare with Maya.
            let near_future = async {
                let (Some(near_dash), Some(near_dest)) =
                    (dash_near_id.as_deref(), asset.near_asset_id.as_deref())
                else {
                    return None;
                };
                let (swap_type, units) = match &amount {
                    SellAmount::Dash(duffs) => ("EXACT_INPUT", duffs.to_string()),
                    SellAmount::Receive(target) => ("EXACT_OUTPUT", target.clone()),
                };
                let body = NearQuoteBody {
                    dry: request.dry,
                    swap_type,
                    slippage_tolerance: SLIPPAGE_BPS,
                    origin_asset: near_dash,
                    deposit_type: "ORIGIN_CHAIN",
                    destination_asset: near_dest,
                    amount: &units,
                    refund_to: &wallet_receive,
                    refund_type: "ORIGIN_CHAIN",
                    recipient: &dest_addr,
                    recipient_type: "DESTINATION_CHAIN",
                    deadline: &deadline_iso,
                    deposit_mode: "SIMPLE",
                };
                Some(
                    clients
                        .near_quote(&body)
                        .await
                        .map_err(|err| if request.exact_output {
                            explain_near_quote_error(err, asset.decimals, &asset.symbol)
                        } else {
                            sell_quote_error(err)
                        })
                        .and_then(|near| {
                            check_slippage(near.quote.amount_out.as_deref(), near.quote.min_amount_out.as_deref(), SLIPPAGE_BPS)?;
                            Ok(near)
                        }),
                )
            };

            let maya_future = async {
                let SellAmount::Dash(duffs) = amount else { return None };
                let maya_id = asset.maya_asset_id.as_deref()?;
                if asset.halted || duffs < MAYA_MIN_DEPOSIT_DUFFS {
                    return None;
                }
                Some(clients.maya_quote_swap(maya_id, duffs, &dest_addr).await)
            };

            let (near_opt, maya_opt) = tokio::join!(near_future, maya_future);

            let near_ok = near_opt.as_ref().and_then(|r| r.as_ref().ok());
            let maya_ok = asset.maya_asset_id.as_deref().and_then(|maya_id| {
                maya_opt.as_ref().and_then(|r| {
                    let q = r.as_ref().ok()?;
                    if q.error.is_some() || q.expected_amount_out.is_none() || q.expiry.is_none() {
                        return None;
                    }
                    let memo = q.memo.as_deref()?;
                    if memo.len() > MAX_SWAP_MEMO_BYTES {
                        return None;
                    }
                    let limit = validate_maya_memo(memo, maya_id, &dest_addr)?;
                    check_slippage(q.expected_amount_out.as_deref(), Some(&limit.to_string()), MAYA_LIMIT_BPS).ok()?;
                    Some((q, limit))
                })
            });

            // Prefer NEAR if it succeeded and either Maya didn't or NEAR pays >= Maya.
            let near_out_f = near_ok
                .and_then(|q| q.quote.amount_out_formatted.as_deref())
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let maya_out_human = maya_ok
                .and_then(|(q, _)| q.expected_amount_out.as_deref())
                .map(|raw| base_units_to_human(raw, 8));
            let maya_out_f = maya_out_human
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);

            if let Some(near) = near_ok
                && (maya_ok.is_none() || near_out_f >= maya_out_f)
            {
                let duffs = amount.deposit(&near.quote)?;
                if let SellAmount::Receive(target) = &amount {
                    check_deposit_value(duffs, &base_units_to_human(target, asset.decimals), asset.price_usd, dash_usd)?;
                }
                if !request.dry && (near.quote.deposit_address.as_deref().is_none_or(|address| address.trim().is_empty())
                    || near.quote.deposit_memo.as_deref().is_some_and(|memo| !memo.trim().is_empty())) {
                    return Err(fail("The quote requires an unsupported DASH deposit."));
                }
                let expected = near.quote.amount_out.as_deref()
                    .map(|raw| base_units_to_human(raw, asset.decimals))
                    .or_else(|| near.quote.amount_out_formatted.clone())
                    .unwrap_or_else(|| "0".into());
                let min_out = near
                    .quote
                    .min_amount_out
                    .as_deref()
                    .map(|v| base_units_to_human(v, asset.decimals));
                let quote = DexQuote {
                    direction: DexDirection::Sell,
                    provider: DexProvider::Near,
                    asset_id: asset.id.clone(),
                    from_amount: base_units_to_human(&duffs.to_string(), 8),
                    expected_to_amount: expected,
                    min_to_amount: min_out,
                    estimated_seconds: near.quote.time_estimate,
                    fee_summary: near
                        .quote
                        .withdraw_fee
                        .as_deref()
                        .map(|raw| base_units_to_human(raw, asset.decimals))
                        .filter(|fee| fee != "0")
                        .map(|fee| format!("{fee} {}", asset.symbol)),
                    asset_price_usd: asset.price_usd,
                    requires_memo: false,
                    deposit_address: near.quote.deposit_address.clone(),
                    deposit_memo: None,
                    expires_at: Some(deadline_ts),
                    order_id: None,
                };
                if !request.dry {
                    state.dex.issue_sell(&quote, duffs, SellTerms::of(&quote, &asset, &dest_addr, Some(&wallet_receive)), now);
                }
                return Ok(quote);
            }

            let explain = |e| {
                let e = if destination.is_some() { explain_unpayable_destination(e, &asset.chain, &asset.symbol) } else { e };
                explain_quote_refusal(e, DexDirection::Sell, &asset.chain)
            };
            let SellAmount::Dash(duffs) = amount else {
                return Err(near_opt.and_then(Result::err).map(explain).unwrap_or_else(|| {
                    fail("Fixed receive amounts require a NEAR Intents route. Enter a DASH amount instead.")
                }));
            };
            if let Some((maya, limit)) = maya_ok {
                let expected = maya_out_human.unwrap_or_else(|| "0".into());
                let memo = maya
                    .memo
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                let min_out = Some(base_units_to_human(&limit.to_string(), 8));
                let fee_summary = maya.fees.as_ref().and_then(|f| {
                    f.total
                        .as_deref()
                        .or(f.outbound.as_deref())
                        .map(|raw| format!("{} {}", base_units_to_human(raw, 8), asset.symbol))
                });
                let est = maya
                    .inbound_confirmation_seconds
                    .unwrap_or(60)
                    .saturating_add(maya.outbound_delay_seconds.unwrap_or(60));
                let quote = DexQuote {
                    direction: DexDirection::Sell,
                    provider: DexProvider::Maya,
                    asset_id: asset.id.clone(),
                    from_amount: base_units_to_human(&duffs.to_string(), 8),
                    expected_to_amount: expected,
                    min_to_amount: min_out,
                    estimated_seconds: Some(est),
                    fee_summary,
                    asset_price_usd: asset.price_usd,
                    requires_memo: memo.is_some(),
                    deposit_address: maya.inbound_address.clone(),
                    deposit_memo: memo,
                    expires_at: maya.expiry,
                    order_id: None,
                };
                if !request.dry {
                    state.dex.issue_sell(&quote, duffs, SellTerms::of(&quote, &asset, &dest_addr, None), now);
                }
                return Ok(quote);
            }

            // Surface the most informative provider error.
            if let Some(Err(e)) = near_opt {
                return Err(explain(e));
            }
            if let Some(Err(e)) = maya_opt {
                return Err(explain(sell_quote_error(e)));
            }
            if let Some(Ok(q)) = maya_opt
                && let Some(err) = q.error
            {
                return Err(explain(sell_quote_error(declined("Maya Protocol declined the request.", err))));
            }
            if asset.maya_asset_id.is_some() && !asset.halted && duffs < MAYA_MIN_DEPOSIT_DUFFS {
                return Err(fail("The amount is below the Maya swap minimum.").with(
                    ErrorData::DexSellLimit { duffs: MAYA_MIN_DEPOSIT_DUFFS, minimum: true },
                ));
            }
            Err(fail("No swap route is currently available for this amount."))
        }
    }
}

struct NearFold {
    assets: BTreeMap<String, DexAsset>,
    dash_near_id: Option<String>,
    dash_price_usd: f64,
}

/// Catalog id for one token-list row. A symbol containing `.` or `-` is not
/// written into `{chain}.{symbol}[-{contract}]`: that is how a canonical id is
/// spelled, and the symbol must not be able to take one. A row that is not the
/// known asset also never keeps an id that known asset owns.
fn catalog_asset_id(chain: &str, symbol: &str, contract: Option<&str>, near_asset_id: &str) -> String {
    let contract = contract.map(str::trim).filter(|c| !c.is_empty());
    let safe_symbol = if known::symbol_has_id_separator(symbol) {
        symbol.replace(['-', '.'], "_")
    } else {
        symbol.to_owned()
    };
    let id = match contract {
        Some(c) => format!("{chain}.{safe_symbol}-{c}"),
        None => format!("{chain}.{safe_symbol}"),
    };
    if known::is_canonical_row(chain, symbol, contract) || !known::id_spells_canonical(&id) {
        id
    } else {
        let tag = near_asset_id.replace(['-', '.', ':', '/', '~'], "_");
        format!("{id}~{tag}")
    }
}

/// Whether `incoming` may replace `existing` under one catalog id.
/// An unverified row never replaces a verified one. Otherwise an existing
/// `nep141:` representation is kept.
fn should_replace(existing: &DexAsset, incoming_canonical: bool) -> bool {
    let existing_canonical = known::asset_is_canonical(existing);
    if existing_canonical != incoming_canonical {
        return incoming_canonical;
    }
    !existing
        .near_asset_id
        .as_deref()
        .is_some_and(|id| id.starts_with("nep141:"))
}

fn fold_near_tokens(tokens: &[providers::NearToken]) -> NearFold {
    let mut assets: BTreeMap<String, DexAsset> = BTreeMap::new();
    let mut dash_near_id: Option<String> = None;
    let mut dash_price_usd = 0.0;

    for tok in tokens {
        let chain = canonical_chain(&tok.blockchain);
        let symbol = tok.symbol.to_ascii_uppercase();
        if chain == "DASH" {
            // Prefer canonical `nep141:` / `omft.near` representation when multiple exist.
            let is_preferred = tok.asset_id.starts_with("nep141:") && tok.asset_id.contains("dash");
            if dash_near_id.is_none() || is_preferred {
                dash_near_id = Some(tok.asset_id.clone());
                if tok.price > 0.0 {
                    dash_price_usd = tok.price;
                }
            }
            continue;
        }
        // USDC sent to HyperCore lands in a trading balance, so its addresses
        // are not taken; no address on Abstract is quoted, either way.
        if matches!(chain.as_str(), "HYPERCORE" | "ABS") {
            continue;
        }
        let contract = tok.contract_address.as_deref();
        let canonical = known::is_canonical_row(&chain, &symbol, contract);
        let id = catalog_asset_id(&chain, &symbol, contract, &tok.asset_id);
        let key = id.to_ascii_uppercase();
        if let Some(existing) = assets.get(&key)
            && !should_replace(existing, canonical)
        {
            continue;
        }
        let chain_name = chain_display_name(&chain).to_owned();
        let name = if symbol == chain || (chain == "BTC" && symbol == "BTC") {
            chain_name.clone()
        } else {
            format!("{symbol} ({chain_name})")
        };
        assets.insert(
            key,
            DexAsset {
                id,
                symbol,
                name,
                chain: chain.clone(),
                chain_name,
                decimals: tok.decimals,
                price_usd: tok.price,
                near_asset_id: Some(tok.asset_id.clone()),
                maya_asset_id: None,
                // NEAR Intents takes a Stellar deposit only with a memo, which Buy does not ask it for.
                supports_buy: chain != "STELLAR",
                supports_sell: true,
                halted: false,
                // A Stellar account receives a token only once it holds a line for it, and the example has none.
                example_address: example_address(&chain).filter(|_| chain != "STELLAR" || contract.is_none()).map(str::to_owned),
            },
        );
    }

    NearFold {
        assets,
        dash_near_id,
        dash_price_usd,
    }
}

/// The chain and the symbol of a Maya pool's asset (`ETH.USDC-0X…`), or
/// `None` for one the app doesn't list.
fn maya_coin(asset: &str) -> Option<(String, String)> {
    let (chain, rest) = asset.split_once('.').unwrap_or((asset, ""));
    let symbol = rest.split(['.', '-']).next()?.to_ascii_uppercase();
    providers::lists_coin("Maya", &symbol).then(|| (chain.to_ascii_uppercase(), symbol))
}

async fn load_catalog(state: &AppState) -> Result<(DexCatalog, Option<String>), AppError> {
    if let Some(hit) = state.dex.cached() {
        return Ok(hit);
    }
    let clients = state.dex.clients()?;
    let (near_res, maya_pools_res, maya_in_res) = tokio::join!(
        clients.near_tokens(),
        clients.maya_pools(),
        clients.maya_inbound_addresses(),
    );

    let (near_tokens, near_error) = match near_res {
        Ok(tokens) => (tokens, None),
        Err(e) => {
            tracing::warn!(said = provider_said(&e), "dex: NEAR Intents token load failed: {}", e.message);
            (Vec::new(), Some(e.message))
        }
    };
    let maya_pools = match maya_pools_res {
        Ok(pools) => pools,
        Err(e) => {
            tracing::warn!(said = provider_said(&e), "dex: Maya pools load failed: {}", e.message);
            Vec::new()
        }
    };
    let maya_inbounds = maya_in_res.unwrap_or_default();
    if near_tokens.is_empty() && maya_pools.is_empty() {
        return Err(fail(
            near_error.unwrap_or_else(|| {
                "Could not load swap markets from NEAR Intents or Maya Protocol.".into()
            }),
        ));
    }

    let maya_global_halt = maya_inbounds.iter().any(|a| a.global_trading_paused);
    let maya_halted_chains: HashSet<String> = maya_inbounds
        .iter()
        .filter(|a| a.halted || a.chain_trading_paused || a.global_trading_paused)
        .map(|a| a.chain.to_ascii_uppercase())
        .collect();

    let folded = fold_near_tokens(&near_tokens);
    let dash_near_id = folded.dash_near_id;
    let mut dash_price_usd = folded.dash_price_usd;
    let mut by_key = folded.assets;

    for pool in &maya_pools {
        if !pool.status.eq_ignore_ascii_case("available") {
            continue;
        }
        if pool.asset.eq_ignore_ascii_case("DASH.DASH") {
            if dash_price_usd <= 0.0 {
                dash_price_usd = maya_pool_usd_price(pool, &maya_pools);
            }
            continue;
        }
        let key = pool.asset.to_ascii_uppercase();
        let Some((chain, symbol)) = maya_coin(&pool.asset) else {
            continue;
        };
        let is_maya_halted = maya_global_halt || maya_halted_chains.contains(&chain);

        if let Some(existing) = by_key.get_mut(&key) {
            existing.maya_asset_id = Some(pool.asset.clone());
        } else {
            let chain_name = chain_display_name(&chain).to_owned();
            let name = if symbol == chain {
                chain_name.clone()
            } else {
                format!("{symbol} ({chain_name})")
            };
            let price_usd = maya_pool_usd_price(pool, &maya_pools);
            by_key.insert(
                key,
                DexAsset {
                    id: pool.asset.clone(),
                    symbol,
                    name,
                    chain: chain.clone(),
                    chain_name,
                    decimals: 8,
                    price_usd,
                    near_asset_id: None,
                    maya_asset_id: Some(pool.asset.clone()),
                    supports_buy: false,
                    supports_sell: true,
                    halted: is_maya_halted,
                    example_address: example_address(&chain).map(str::to_owned),
                },
            );
        }
    }

    let mut assets: Vec<DexAsset> = by_key.into_values().collect();
    assets.sort_by(|a, b| {
        asset_rank(&a.id)
            .cmp(&asset_rank(&b.id))
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.chain.cmp(&b.chain))
    });

    let catalog = DexCatalog {
        assets,
        dash_price_usd,
        maya_global_halt,
        near_error: near_error.clone(),
    };
    // Only cache complete catalogs so a transient NEAR Intents outage recovers on retry.
    if near_error.is_none() {
        state.dex.store_cache(catalog.clone(), dash_near_id.clone());
    }
    Ok((catalog, dash_near_id))
}

fn asset_rank(id: &str) -> u8 {
    match id.to_ascii_uppercase().as_str() {
        "BTC.BTC" => 0,
        "ETH.ETH" => 1,
        "SOL.SOL" => 2,
        s if s.starts_with("ETH.USDC-") || s.starts_with("ARB.USDC-") => 3,
        s if s.starts_with("ETH.USDT-") || s.starts_with("TRON.USDT-") => 4,
        "LTC.LTC" => 5,
        "DOGE.DOGE" => 6,
        "BCH.BCH" => 7,
        "ZEC.ZEC" => 8,
        "XRP.XRP" => 9,
        "ADA.ADA" => 10,
        "NEAR.NEAR" => 11,
        "THOR.RUNE" => 12,
        "MAYA.CACAO" => 13,
        _ => 50,
    }
}

fn map_near_status(raw: &str) -> DexOrderStatus {
    match raw.to_ascii_uppercase().as_str() {
        "PENDING_DEPOSIT" => DexOrderStatus::AwaitingDeposit,
        "KNOWN_DEPOSIT_TX" => DexOrderStatus::Pending,
        "INCOMPLETE_DEPOSIT" => DexOrderStatus::Incomplete,
        "PROCESSING" => DexOrderStatus::Swapping,
        "SUCCESS" => DexOrderStatus::Completed,
        "REFUNDED" => DexOrderStatus::Refunded,
        "FAILED" => DexOrderStatus::Failed,
        _ => DexOrderStatus::Pending,
    }
}

fn is_active_status(status: DexOrderStatus) -> bool {
    matches!(
        status,
        DexOrderStatus::AwaitingDeposit
            | DexOrderStatus::Incomplete
            | DexOrderStatus::Pending
            | DexOrderStatus::Swapping
    )
}

fn is_active_buy(order: &DexOrder) -> bool {
    order.direction == DexDirection::Buy && is_active_status(order.status)
}

fn is_settled_receive(record: &TxRecord) -> bool {
    record.amount > 0
        && matches!(
            record.tx_type,
            TxType::RecvWithAddress | TxType::RecvFromOther
        )
        && record.status.dropped.is_none()
        && !matches!(
            record.status.kind,
            TxStatusKind::Conflicted
                | TxStatusKind::Abandoned
                | TxStatusKind::NotAccepted
                | TxStatusKind::Immature
        )
        && (record.status.instant_locked || record.status.confirmations > 0)
}

fn parse_positive_duffs(raw: &str) -> Option<u64> {
    human_to_base_units(raw, 8)
        .ok()?
        .parse::<u64>()
        .ok()
        .filter(|&v| v > 0)
}

fn is_positive_decimal(raw: &str) -> bool {
    let s = raw.trim();
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && s.bytes().filter(|&b| b == b'.').count() <= 1
        && s.bytes().any(|b| matches!(b, b'1'..=b'9'))
}

fn expected_duffs(order: &DexOrder) -> Option<u64> {
    order
        .actual_to_amount
        .as_deref()
        .and_then(parse_positive_duffs)
        .or_else(|| parse_positive_duffs(&order.expected_to_amount))
}

fn amount_matches_expected(got: u64, expected: u64) -> bool {
    let min = (expected.saturating_mul(90) / 100).max(1);
    let max = (expected.saturating_mul(110) / 100).max(1);
    got >= min && got <= max
}

const COMPLETED_BACKFILL_WINDOW_SECS: u64 = 7_200;
const COMPLETED_BACKFILL_MAX_AGE_SECS: u64 = 86_400;
const WALLET_MATCH_HEURISTIC_MAX_SECS: u64 = 86_400;

fn needs_buy_reconcile(order: &DexOrder, now: u64) -> bool {
    if is_active_buy(order) {
        return true;
    }
    if order.direction != DexDirection::Buy
        || order.status != DexOrderStatus::Completed
        || order.dash_txid.is_some()
    {
        return false;
    }
    order
        .outbound_tx_hash
        .as_deref()
        .is_some_and(|h| !normalize_txid(h).is_empty())
        || now <= order.created_at.saturating_add(COMPLETED_BACKFILL_MAX_AGE_SECS)
}

fn normalize_txid(raw: &str) -> String {
    raw.trim()
        .strip_prefix("0x")
        .or_else(|| raw.trim().strip_prefix("0X"))
        .unwrap_or(raw.trim())
        .to_ascii_lowercase()
}

fn amount_matches_tight(got: u64, expected: u64) -> bool {
    let min = (expected.saturating_mul(99) / 100).max(1);
    let max = (expected.saturating_mul(101) / 100).max(1);
    got >= min && got <= max
}

fn buy_match_priority(order: &DexOrder) -> (u8, std::cmp::Reverse<u64>) {
    let stage = match order.status {
        DexOrderStatus::Swapping => 0,
        DexOrderStatus::Pending => 1,
        DexOrderStatus::AwaitingDeposit => 2,
        _ => 3,
    };
    (stage, std::cmp::Reverse(order.created_at))
}

fn apply_wallet_receipt(order: &mut DexOrder, record: &TxRecord, now: u64) {
    order.status = DexOrderStatus::Completed;
    order.dash_txid = Some(record.txid.clone());
    order.actual_to_amount = Some(base_units_to_human(&record.amount.to_string(), 8));
    order.updated_at = now;
}

fn reconcile_buy_orders(orders: &mut [DexOrder], received: &[TxRecord], now: u64) -> Vec<usize> {
    let mut changed = Vec::new();

    // First backfill dash_txid on already-Completed Buy orders that only recorded outbound_tx_hash.
    for (i, o) in orders.iter_mut().enumerate() {
        if o.direction == DexDirection::Buy
            && o.status == DexOrderStatus::Completed
            && o.dash_txid.is_none()
            && let Some(norm) = o
                .outbound_tx_hash
                .as_deref()
                .map(normalize_txid)
                .filter(|s| !s.is_empty())
        {
            o.dash_txid = Some(norm);
            changed.push(i);
        }
    }

    let settled: Vec<&TxRecord> = received.iter().filter(|r| is_settled_receive(r)).collect();
    if settled.is_empty() {
        return changed;
    }

    let mut claimed: HashSet<String> = HashSet::new();
    for o in orders.iter() {
        if o.direction == DexDirection::Buy && !is_active_status(o.status) {
            if let Some(txid) = &o.dash_txid {
                claimed.insert(normalize_txid(txid));
            }
            if let Some(hash) = &o.outbound_tx_hash {
                claimed.insert(normalize_txid(hash));
            }
        }
    }

    let mut active_indices: Vec<usize> = orders
        .iter()
        .enumerate()
        .filter_map(|(i, o)| is_active_buy(o).then_some(i))
        .collect();
    active_indices.sort_by_key(|&i| (buy_match_priority(&orders[i]), i));

    // Pass 1: exact txid match when NEAR already reported a destination tx hash.
    for &i in &active_indices {
        let known_hash = orders[i]
            .outbound_tx_hash
            .as_deref()
            .or(orders[i].dash_txid.as_deref());
        let Some(hash) = known_hash else {
            continue;
        };
        let norm_hash = normalize_txid(hash);
        let to_addr = orders[i].to_address.as_str();
        let matched = settled
            .iter()
            .copied()
            .find(|r| {
                r.txid.eq_ignore_ascii_case(&norm_hash)
                    && r.address.as_deref() == Some(to_addr)
                    && !claimed.contains(&r.txid.to_ascii_lowercase())
            })
            .or_else(|| {
                let mut same_tx = settled
                    .iter()
                    .copied()
                    .filter(|r| r.txid.eq_ignore_ascii_case(&norm_hash));
                let first = same_tx.next()?;
                if same_tx.next().is_some() {
                    return None;
                }
                (first.address.is_none() && !claimed.contains(&first.txid.to_ascii_lowercase()))
                    .then_some(first)
            });
        if let Some(rec) = matched {
            claimed.insert(rec.txid.to_ascii_lowercase());
            apply_wallet_receipt(&mut orders[i], rec, now);
            changed.push(i);
        }
    }

    // Pass 2: address + recency + expected-amount match for in-flight Buy orders
    // whose deposit NEAR already acknowledged in full (never AwaitingDeposit or Incomplete, so an
    // unrelated receipt cannot hide deposit instructions or a coming refund).
    for &i in &active_indices {
        if !is_active_buy(&orders[i]) || matches!(orders[i].status, DexOrderStatus::AwaitingDeposit | DexOrderStatus::Incomplete) {
            continue;
        }
        let Some(exp) = expected_duffs(&orders[i]) else {
            continue;
        };
        let to_addr = orders[i].to_address.as_str();
        let created_at = orders[i].created_at;
        let match_deadline = created_at.saturating_add(WALLET_MATCH_HEURISTIC_MAX_SECS);
        let matched = settled
            .iter()
            .copied()
            .filter(|r| {
                !claimed.contains(&r.txid.to_ascii_lowercase())
                    && r.address.as_deref() == Some(to_addr)
                    && r.timestamp.is_some_and(|ts| {
                        ts.saturating_add(WALLET_MATCH_SKEW_SECS) >= created_at
                            && ts <= match_deadline
                    })
                    && amount_matches_expected(r.amount as u64, exp)
            })
            .min_by_key(|r| {
                (
                    (r.amount as u64).abs_diff(exp),
                    r.timestamp.unwrap_or(u64::MAX),
                )
            });
        if let Some(rec) = matched {
            claimed.insert(rec.txid.to_ascii_lowercase());
            apply_wallet_receipt(&mut orders[i], rec, now);
            changed.push(i);
        }
    }

    // Pass 3: tightly backfill dash_txid on recent Completed Buy orders missing a txid,
    // oldest-first and only when there is a unique matching receive within the creation window.
    let mut backfill_indices: Vec<usize> = orders
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            (o.direction == DexDirection::Buy
                && o.status == DexOrderStatus::Completed
                && o.dash_txid.is_none())
            .then_some(i)
        })
        .collect();
    backfill_indices.sort_by_key(|&i| (orders[i].created_at, i));
    for i in backfill_indices {
        let Some(exp) = expected_duffs(&orders[i]) else {
            continue;
        };
        let to_addr = orders[i].to_address.as_str();
        let start = orders[i].created_at;
        let end = start.saturating_add(COMPLETED_BACKFILL_WINDOW_SECS);
        let mut candidates = settled.iter().copied().filter(|r| {
            !claimed.contains(&r.txid.to_ascii_lowercase())
                && r.address.as_deref() == Some(to_addr)
                && r.timestamp.is_some_and(|ts| {
                    ts.saturating_add(WALLET_MATCH_SKEW_SECS) >= start && ts <= end
                })
                && amount_matches_tight(r.amount as u64, exp)
        });
        if let Some(rec) = candidates.next()
            && candidates.next().is_none()
        {
            claimed.insert(rec.txid.to_ascii_lowercase());
            orders[i].dash_txid = Some(rec.txid.clone());
            changed.push(i);
        }
    }

    changed
}

fn apply_near_status(order: &mut DexOrder, env: NearStatusEnvelope) {
    let next_status = map_near_status(&env.status);
    let provider_terminal_failure = matches!(
        next_status,
        DexOrderStatus::Refunded | DexOrderStatus::Failed
    );
    let heuristic_completion = order.direction == DexDirection::Buy
        && order.status == DexOrderStatus::Completed
        && order.outbound_tx_hash.is_none();
    if heuristic_completion && provider_terminal_failure {
        order.status = next_status;
        order.dash_txid = None;
        order.actual_to_amount = None;
    } else {
        let regress_completed = order.status == DexOrderStatus::Completed;
        let regress_deposit = next_status == DexOrderStatus::AwaitingDeposit
            && order.status != DexOrderStatus::AwaitingDeposit;
        if !regress_completed && !regress_deposit {
            order.status = next_status;
        }
    }
    if let Some(details) = env.swap_details {
        if let Some(out) = details
            .amount_out_formatted
            .filter(|s| is_positive_decimal(s))
            && (order.direction != DexDirection::Buy || order.dash_txid.is_none())
        {
            order.actual_to_amount = Some(out);
        }
        if let Some(reason) = details.refund_reason.filter(|s| !s.is_empty()) {
            order.refund_reason = Some(reason);
        }
        if let Some(dest_tx) = details.destination_chain_tx_hashes.first() {
            order.outbound_tx_hash = Some(dest_tx.hash.clone());
            if order.direction == DexDirection::Buy && order.dash_txid.is_none() {
                let norm = normalize_txid(&dest_tx.hash);
                if !norm.is_empty() {
                    order.dash_txid = Some(norm);
                }
            }
        }
    }
}

async fn load_received_history(session: &Arc<NetworkSession>, wid: WalletId) -> Vec<TxRecord> {
    let query = HistoryQuery {
        filter: HistoryFilter {
            categories: vec![TxCategory::Received],
            ..HistoryFilter::default()
        },
        sort: HistorySort::NewestFirst,
        cursor: None,
        limit: WALLET_MATCH_HISTORY_LIMIT,
    };
    let records = match session.history_page(wid, query).await {
        Ok(page) => page.records,
        Err(e) => {
            tracing::debug!("dex: could not read wallet receive history: {e}");
            return Vec::new();
        }
    };
    match session.asset_unlock_txids(wid).await {
        Ok(unlocks) => without_unlocks(records, &unlocks),
        Err(e) => {
            tracing::debug!("dex: could not read the wallet's asset unlocks: {e}");
            Vec::new()
        }
    }
}

/// `records` less those of asset unlocks: Platform pays them, never a swap,
/// though one another wallet of this install paid reads as received
/// (issue 2098).
fn without_unlocks(records: Vec<TxRecord>, unlocks: &HashSet<String>) -> Vec<TxRecord> {
    (records.into_iter())
        .filter(|r| !unlocks.contains(&normalize_txid(&r.txid)))
        .collect()
}

/// A NEAR Intents swap's own page: both sides of it, on one host the app opens.
fn near_page(deposit_address: &str) -> String {
    format!("https://explorer.near-intents.org/transactions/{deposit_address}")
}

/// An earlier version put the other chain's explorer on a completed swap,
/// which the app refuses to open: such a swap gets its own page back.
fn restore_page(order: &mut DexOrder) {
    if order.provider == DexProvider::Near
        && order.explorer_url.as_deref().is_some_and(|url| allowed_explorer_url(url).is_err())
    {
        order.explorer_url = Some(near_page(&order.deposit_address));
    }
}

fn allowed_explorer_url(raw: &str) -> Result<reqwest::Url, AppError> {
    let url = reqwest::Url::parse(raw.trim())
        .map_err(|_| fail("Invalid explorer URL."))?;
    if url.scheme() != "https" {
        return Err(fail("Explorer URL must use HTTPS."));
    }
    let host = url.host_str().unwrap_or("");
    let ok = matches!(
        host,
        "explorer.near-intents.org" | "www.mayascan.org" | "mayascan.org"
    );
    if !ok {
        return Err(fail("Explorer host is not recognized."));
    }
    Ok(url)
}

fn check_wallet_id(wallet_id: &str) -> Result<WalletId, AppError> {
    parse_wallet_id(wallet_id)
}

/// Refuses a Sell deposit whose quote has expired or whose swap memo does not match the quote.
fn check_sell_draft(
    memo: Option<String>,
    expires_at: u64,
    now: u64,
    terms: &SellTerms,
) -> Result<Option<String>, AppError> {
    if expires_at <= now {
        return Err(fail("This swap quote has expired. Refresh the quote and try again."));
    }
    let memo = memo.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    match (terms.provider, &memo) {
        (DexProvider::Near, None) => Ok(None),
        (DexProvider::Maya, Some(m))
            if m.len() <= MAX_SWAP_MEMO_BYTES
                && terms.maya_asset_id.as_deref().is_some_and(|asset| {
                    validate_maya_memo(m, asset, &terms.to_address).is_some()
                }) =>
        {
            Ok(memo)
        }
        _ => Err(fail("This swap quote changed. Review the swap again.")),
    }
}

/// Points `draft` at `quote` again right before it is signed: its one
/// recipient, the deposit for the quote's amount, the quote's memo, change
/// back to the wallet and the wallet's ordinary coins, or the ones chosen for
/// it (what a move from Shielded brought). Refused once the quote
/// expired or a payment for it was recorded.
pub(crate) async fn check_sell_before_prepare(
    state: &AppState,
    draft: u64,
    key: [u8; 32],
    quote: SellQuote,
) -> Result<(), AppError> {
    if quote.expires_at <= now_secs() {
        return Err(fail("This swap quote has expired. Refresh the quote and try again."));
    }
    let d = state.sends.for_payment(draft, Some(key))?;
    let session = state.session().await?;
    refuse_paid(&session, key, None).await?;
    d.set_recipients(vec![deposit_recipient(&quote)])?;
    d.set_swap_memo(quote.memo.map(String::into_bytes))?;
    d.set_change(ChangePolicy::Auto)?;
    if !d.spends_chosen_coins() {
        d.set_source(CoinSource::Any)?;
    }
    d.set_fee(SELL_FEE_MODE)?;
    Ok(())
}

/// Refuses a deposit whose fee is more than a recommended-rate fee for its
/// size and a small change: what a CoinJoin-only source or a raised fee rate
/// set between the pre-signing reset and signing would pay.
fn check_sell_fee(summary: &PreparedSummary) -> Result<(), AppError> {
    let normal = u64::from(summary.size_bytes)
        .saturating_mul(SELL_FEE_PER_KB)
        .div_ceil(1000);
    if summary.fee > normal.saturating_mul(2).saturating_add(SELL_FEE_CHANGE_ALLOWANCE) {
        return Err(fail("The swap deposit pays more fee than expected. Review the swap again."));
    }
    Ok(())
}

/// A hand-off the quote's expiry cut short says the quote expired, not that
/// a lease's deadline passed.
fn name_the_quote(e: EngineError, expires_at: u64, now_secs: u64) -> EngineError {
    match e {
        EngineError::Send(SendFailure::BroadcastUnknown { reason })
            if now_secs >= expires_at && reason.contains("deadline passed") =>
        {
            SendFailure::BroadcastUnknown {
                reason: "the swap quote expired during the hand-off".into(),
            }
            .into()
        }
        e => e,
    }
}

/// When the engine must have handed a Sell deposit to the network: the
/// quote's expiry, `now_secs` being `now`. A quote already expired gives
/// `now`, so a first broadcast is refused and a retry stays unknown.
fn sell_deadline(expires_at: u64, now_secs: u64, now: tokio::time::Instant) -> tokio::time::Instant {
    now + Duration::from_secs(expires_at.saturating_sub(now_secs))
}

fn deposit_recipient(quote: &SellQuote) -> Recipient {
    Recipient {
        address: quote.deposit_address.clone(),
        amount: quote.amount_duffs,
        subtract_fee_from_amount: false,
        label: Some("Dash DEX".into()),
        message: None,
    }
}

/// What the Dash wallet can put into a deposit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SellCapacity {
    /// What the deposit may spend, its fee included.
    spendable: u64,
    /// The largest deposit that pays.
    net: u64,
}

impl SellCapacity {
    /// The largest deposit once `moved` duffs reach the Dash wallet from
    /// Shielded, the room for the deposit's fee already taken off them. As
    /// the renderer's `funding.ts` counts: a small coin the Dash wallet holds
    /// is left alone, and nothing moves for a deposit the wallet pays alone.
    fn with_moved(self, moved: u64) -> u64 {
        let counted = if self.spendable > SMALL_CHANGE { self.spendable } else { 0 };
        match moved {
            0 => self.net,
            _ => self.net.max(counted.saturating_add(moved)),
        }
    }
}

/// Whether the engine refused a deposit of the whole Dash wallet for holding
/// too little: nothing, dust, or coins this route never spends. A move from
/// Shielded then pays the deposit alone.
fn holds_too_little(e: &EngineError) -> bool {
    matches!(
        e,
        EngineError::Send(
            SendFailure::DustAmount { .. }
                | SendFailure::AmountTooSmallAfterFee { .. }
                | SendFailure::AmountExceedsBalance { .. }
                | SendFailure::AmountWithFeeExceedsBalance { .. }
        )
    )
}

/// Estimates a full-balance deposit with the engine's selector, output scripts and fee rate.
async fn sell_capacity(
    session: &Arc<NetworkSession>,
    wallet_id: WalletId,
    spendable: u64,
    address: &str,
    memo: Option<&str>,
) -> Result<SellCapacity, EngineError> {
    if spendable == 0 {
        return Ok(SellCapacity { spendable: 0, net: 0 });
    }
    let estimate = |amount: u64| async move {
        let draft = session.new_tx_draft(wallet_id)?;
        let quote = SellQuote::new(address, amount, memo, 0);
        let mut recipient = deposit_recipient(&quote);
        recipient.subtract_fee_from_amount = true;
        draft.set_recipients(vec![recipient])?;
        draft.set_fee(SELL_FEE_MODE)?;
        draft.set_swap_memo(quote.memo.map(String::into_bytes))?;
        draft.estimate().await
    };
    // A deposit with a memo never spends the CoinJoin account's coins,
    // which an ordinary payment's `spendable` may count: it then pays from
    // what the deposit reaches.
    match estimate(spendable).await {
        Err(EngineError::Send(
            SendFailure::AmountExceedsBalance { available }
            | SendFailure::AmountWithFeeExceedsBalance { available, .. },
        )) if available > 0 && available < spendable => {
            Ok(SellCapacity { spendable: available, net: estimate(available).await?.total_sent })
        }
        estimated => Ok(SellCapacity { spendable, net: estimated?.total_sent }),
    }
}

/// Refuses a quote whose deposit was already paid by a transaction other
/// than `txid`; whether `txid` itself was handed over before.
async fn refuse_paid(session: &NetworkSession, key: [u8; 32], txid: Option<&str>) -> Result<bool, AppError> {
    match session.invoice_payment(key).await? {
        Some(paid) if txid != Some(paid.as_str()) => Err(fail(
            "This swap was already sent. Its deposit address must not be paid again.",
        )),
        paid => Ok(paid.is_some()),
    }
}

/// The order of a signed Sell deposit, saved before it is sent. It waits for
/// its deposit until the network took it.
fn sell_order(quote: &SellQuote, terms: SellTerms, deposit: &PreparedSummary, now: u64) -> DexOrder {
    let explorer_url = match terms.provider {
        DexProvider::Near => near_page(&quote.deposit_address),
        DexProvider::Maya => format!("https://www.mayascan.org/tx/{}", deposit.txid.to_ascii_uppercase()),
    };
    let first_coin = || deposit.inputs.first().and_then(|i| i.address.clone());
    DexOrder {
        id: deposit.txid.clone(),
        direction: DexDirection::Sell,
        provider: terms.provider,
        asset_id: terms.asset_id,
        symbol: terms.symbol,
        chain: terms.chain,
        from_amount: terms.from_amount,
        expected_to_amount: terms.expected_to_amount,
        actual_to_amount: None,
        to_address: terms.to_address,
        refund_address: terms.refund_address.or_else(first_coin),
        deposit_address: quote.deposit_address.clone(),
        deposit_memo: quote.memo.clone(),
        dash_txid: Some(deposit.txid.clone()),
        outbound_tx_hash: None,
        explorer_url: Some(explorer_url),
        refund_reason: None,
        status: DexOrderStatus::AwaitingDeposit,
        created_at: now,
        expires_at: Some(quote.expires_at),
        updated_at: now,
    }
}

/// Moves order `id` from status `from` to `to`, unless it moved on meanwhile.
async fn move_order(store: &DexStore, id: &str, from: DexOrderStatus, to: DexOrderStatus) -> Result<(), AppError> {
    if let Some(mut order) = store.list().await?.into_iter().find(|o| o.id == id && o.status == from) {
        order.status = to;
        order.updated_at = now_secs();
        store.save(&order).await?;
    }
    Ok(())
}

/// What the wallet knows of a Sell order's deposit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SellDeposit {
    /// Never handed to the network: there is no swap.
    NotSent,
    /// Maybe sent, or sent and not seen locked or confirmed.
    Unsettled,
    /// Locked or in a block.
    Seen,
    /// Removed by the user, or beaten by another transaction.
    Dropped,
}

async fn sell_deposit(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    order: &DexOrder,
    key: [u8; 32],
) -> Result<SellDeposit, AppError> {
    if session.invoice_payment(key).await?.as_deref() != Some(order.id.as_str()) {
        return Ok(SellDeposit::NotSent);
    }
    let detail = session.tx_detail(wallet, order.id.clone()).await;
    Ok(detail.map_or(SellDeposit::Unsettled, |d| deposit_seen(&d.status)))
}

fn deposit_seen(tx: &TxStatus) -> SellDeposit {
    if tx.instant_locked || tx.chain_locked || tx.confirmations > 0 {
        return SellDeposit::Seen;
    }
    match tx.kind {
        TxStatusKind::Abandoned | TxStatusKind::Conflicted | TxStatusKind::NotAccepted => SellDeposit::Dropped,
        _ => SellDeposit::Unsettled,
    }
}

/// A Sell order's next status from its deposit; `None` when it stays.
fn sell_status(status: DexOrderStatus, deposit: SellDeposit) -> Option<DexOrderStatus> {
    match (deposit, status) {
        (SellDeposit::Seen, DexOrderStatus::AwaitingDeposit | DexOrderStatus::Expired) => Some(DexOrderStatus::Pending),
        (SellDeposit::Dropped, DexOrderStatus::Pending) => Some(DexOrderStatus::AwaitingDeposit),
        _ => None,
    }
}

/// No sign of a Sell order's deposit an hour after its quote ended.
fn sell_ended(order: &DexOrder, now: u64) -> bool {
    order.direction == DexDirection::Sell
        && order.status == DexOrderStatus::AwaitingDeposit
        && order.expires_at.is_some_and(|exp| now > exp + 3_600)
}

/// Brings the Sell orders the provider has not taken up to what the wallet
/// knows of their deposits, and removes those whose deposit never left: the
/// app may have stopped, or locked, right after either was saved.
async fn reconcile_sells(
    dex: &Dex,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    store: &DexStore,
    orders: &mut Vec<DexOrder>,
) -> Result<(), AppError> {
    let open = |o: &DexOrder| {
        o.direction == DexDirection::Sell
            && matches!(o.status, DexOrderStatus::AwaitingDeposit | DexOrderStatus::Pending | DexOrderStatus::Expired)
    };
    if !orders.iter().any(open) {
        return Ok(());
    }
    let _rows = dex.sell_rows.lock().await;
    let mut kept = Vec::with_capacity(orders.len());
    for mut order in std::mem::take(orders) {
        let key = SellQuote::of(&order).filter(|_| open(&order)).map(|q| q.key());
        let Some(key) = key.filter(|key| !dex.in_flight().contains(key)) else {
            kept.push(order);
            continue;
        };
        let deposit = sell_deposit(session, wallet, &order, key).await?;
        // What can't be written, as on a full disk, is tried again at the next
        // read: the list still loads.
        if deposit == SellDeposit::NotSent
            && order.status != DexOrderStatus::Pending
            && store.remove(&order.id).await.is_ok()
        {
            continue;
        }
        if let Some(status) = sell_status(order.status, deposit) {
            let _ = move_order(store, &order.id, order.status, status).await;
            order.status = status;
        }
        kept.push(order);
    }
    *orders = kept;
    Ok(())
}

commands! {
    /// Lists Dash DEX assets supported by NEAR Intents and Maya Protocol with live USD prices.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn dex_assets(state, wallet_id: String) -> DexCatalog {
        let _ = check_wallet_id(&wallet_id)?;
        let _ = open_mainnet(&state).await?;
        let (catalog, _) = load_catalog(&state).await?;
        Ok(catalog)
    }

    /// Quotes a Sell (DASH → asset) or Buy (asset → DASH) swap; `dry: false` returns
    /// live deposit instructions and persists Buy orders for background tracking.
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::current_receive_address",
        "NetworkSession::write_dex_rows",
        "Vault::seal_wallet_data",
        "Engine::rates",
        "Rates::currencies"
    )]
    fn dex_quote(state, wallet_id: String, request: DexQuoteRequest) -> DexQuote {
        let wid = check_wallet_id(&wallet_id)?;
        let (session, _) = open_mainnet(&state).await?;
        let wallet_receive = session.current_receive_address(wid).await?.address;
        quote_swap(&state, request, wallet_receive, Some(DexStore::new(Arc::clone(&session), wid)), wallet_dash_usd(&state).await).await
    }

    /// Dash DEX's assets with live prices on a network where swaps don't run (testnet): read only,
    /// no wallet, so its swap screens can be explored up to the review.
    #[facade()]
    fn dex_preview_assets(state) -> DexCatalog {
        let (catalog, _) = load_catalog(&state).await?;
        Ok(catalog)
    }

    /// A dry quote for that preview: an example address stands in for the wallet's, and nothing is
    /// issued, kept or sent.
    #[facade("Engine::rates", "Rates::currencies")]
    fn dex_preview_quote(state, request: DexQuoteRequest) -> DexQuote {
        let request = DexQuoteRequest { dry: true, ..request };
        quote_swap(&state, request, PREVIEW_RECEIVE_ADDRESS.to_owned(), None, wallet_dash_usd(&state).await).await
    }

    /// Quotes the largest Sell deposit the wallet can fund, including its network fee.
    /// Supplying a limit requests a live quote for the actual destination, up to that amount.
    /// `moved`: what a move from Shielded can add to the Dash wallet for this deposit, in duffs,
    /// less the room for the deposit's fee; `null` where nothing moves. `alone`: only that pays,
    /// nothing of the Dash wallet's.
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::max_spendable",
        "NetworkSession::current_receive_address",
        "NetworkSession::new_tx_draft",
        "TxDraft::set_recipients",
        "TxDraft::set_fee",
        "TxDraft::set_swap_memo",
        "TxDraft::estimate"
    )]
    fn dex_sell_max(
        state, wallet_id: String, asset_id: String, address: Option<String>, limit: Option<u64>,
        moved: Option<u64>, alone: bool,
    ) -> Option<DexQuote> {
        let wid = check_wallet_id(&wallet_id)?;
        let (session, _) = open_mainnet(&state).await?;
        let spendable = if alone { 0 } else { session.max_spendable(wid, CoinSource::Any, SELL_FEE_MODE).await? };
        let moved = moved.unwrap_or(0);
        if spendable == 0 && moved == 0 {
            return Ok(None);
        }

        let capacity = async |address: &str, memo: Option<&str>| match sell_capacity(&session, wid, spendable, address, memo).await {
            Err(e) if moved > 0 && holds_too_little(&e) => Ok(moved),
            own => Ok::<_, AppError>(own?.with_moved(moved)),
        };
        let wallet_address = session.current_receive_address(wid).await?.address;
        let plain = capacity(&wallet_address, None).await?;
        let mut amount = plain.min(limit.unwrap_or(plain));
        for _ in 0..4 {
            let request = DexQuoteRequest {
                direction: DexDirection::Sell,
                asset_id: asset_id.clone(),
                amount: base_units_to_human(&amount.to_string(), 8),
                exact_output: false,
                address: address.clone(),
                dry: limit.is_none(),
            };
            let quote = match dex_quote(state.clone(), wallet_id.clone(), request).await {
                Ok(quote) => quote,
                Err(err) => match err.data {
                    Some(ErrorData::DexSellLimit { duffs, minimum: false }) if duffs < amount => {
                        amount = duffs;
                        continue;
                    }
                    _ => return Err(err),
                },
            };
            let deposit_address = quote.deposit_address.as_deref().unwrap_or(&wallet_address);
            let memo = quote.deposit_memo.as_deref();
            if memo.is_none() && deposit_address == wallet_address {
                return Ok(Some(quote));
            }
            let net = capacity(deposit_address, memo).await?;
            if amount <= net {
                return Ok(Some(quote));
            }
            amount = net;
        }
        Err(fail("The swap route changed while estimating its fee. Try again."))
    }

    /// Lists all persisted Dash DEX orders (Buy and Sell) for this wallet, newest first.
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::dex_rows",
        "NetworkSession::history_page",
        "NetworkSession::asset_unlock_txids",
        "NetworkSession::invoice_payment",
        "NetworkSession::tx_detail",
        "NetworkSession::write_dex_rows",
        "Vault::open_wallet_data",
        "Vault::seal_wallet_data"
    )]
    fn dex_orders(state, wallet_id: String) -> Vec<DexOrder> {
        let wid = check_wallet_id(&wallet_id)?;
        let (session, _) = open_mainnet(&state).await?;
        let store = DexStore::new(Arc::clone(&session), wid);
        let mut orders = store.list().await?;
        let now = now_secs();
        reconcile_sells(&state.dex, &session, wid, &store, &mut orders).await?;
        if orders.iter().any(|o| needs_buy_reconcile(o, now)) {
            let received = load_received_history(&session, wid).await;
            for idx in reconcile_buy_orders(&mut orders, &received, now) {
                let _ = store.save(&orders[idx]).await;
            }
        }
        Ok(orders.into_iter().map(DexOrder::shown).collect())
    }

    /// Refreshes a persisted DEX order's live status from NEAR Intents or Maya Protocol,
    /// completing Buy orders as soon as the wallet receives the Dash payout.
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::dex_rows",
        "NetworkSession::history_page",
        "NetworkSession::asset_unlock_txids",
        "NetworkSession::write_dex_rows",
        "Vault::open_wallet_data",
        "Vault::seal_wallet_data"
    )]
    fn dex_refresh_order(state, wallet_id: String, order_id: String) -> DexOrder {
        let wid = check_wallet_id(&wallet_id)?;
        let (session, _) = open_mainnet(&state).await?;
        let store = DexStore::new(Arc::clone(&session), wid);
        let mut orders = store.list().await?;
        let idx = orders
            .iter()
            .position(|o| o.id == order_id)
            .ok_or_else(|| fail("Swap order not found for this wallet."))?;

        let now = now_secs();
        if is_active_buy(&orders[idx]) {
            let received = load_received_history(&session, wid).await;
            for i in reconcile_buy_orders(&mut orders, &received, now) {
                store.save(&orders[i]).await?;
            }
            if orders[idx].status == DexOrderStatus::Completed
                && orders[idx].outbound_tx_hash.is_some()
            {
                return Ok(orders.swap_remove(idx).shown());
            }
        }

        let snapshot = orders[idx].clone();
        let clients = state.dex.clients()?;
        enum ProviderPoll {
            Near(Option<NearStatusEnvelope>),
            Maya(Option<MayaOutcome>),
        }
        let poll = match snapshot.provider {
            DexProvider::Near => ProviderPoll::Near(
                clients
                    .near_status(&snapshot.deposit_address, snapshot.deposit_memo.as_deref())
                    .await?,
            ),
            DexProvider::Maya => match &snapshot.dash_txid {
                Some(txid) => {
                    let resp = clients.maya_tx_status(txid).await?;
                    ProviderPoll::Maya(Some(maya_outcome(&resp, &snapshot.to_address)))
                }
                None => ProviderPoll::Maya(None),
            },
        };

        // Reload fresh from storage after the network await so a concurrent completion
        // (e.g. from `historyChanged` -> `dex_orders`) is never overwritten by a stale snapshot.
        let now = now_secs();
        let mut orders = store.list().await?;
        let idx = orders
            .iter()
            .position(|o| o.id == order_id)
            .ok_or_else(|| fail("Swap order not found for this wallet."))?;
        let before = serde_json::to_string(&orders[idx]).unwrap_or_default();

        match poll {
            ProviderPoll::Near(Some(env)) => {
                apply_near_status(&mut orders[idx], env);
            }
            ProviderPoll::Near(None) => {
                if orders[idx].status == DexOrderStatus::AwaitingDeposit
                    && orders[idx].expires_at.is_some_and(|exp| now > exp + 3_600)
                {
                    orders[idx].status = DexOrderStatus::Expired;
                }
            }
            ProviderPoll::Maya(Some(outcome)) => match outcome {
                MayaOutcome::NotSeen => {}
                MayaOutcome::InProgress => {
                    if orders[idx].status != DexOrderStatus::Completed {
                        orders[idx].status = DexOrderStatus::Swapping;
                    }
                }
                MayaOutcome::Delivered(hash) => {
                    orders[idx].status = DexOrderStatus::Completed;
                    orders[idx].outbound_tx_hash = Some(hash);
                }
                MayaOutcome::Refunded(hash) => {
                    if orders[idx].status != DexOrderStatus::Completed {
                        orders[idx].status = DexOrderStatus::Refunded;
                        if hash.is_some() {
                            orders[idx].outbound_tx_hash = hash;
                        }
                    }
                }
            },
            ProviderPoll::Maya(None) => {}
        }

        if sell_ended(&orders[idx], now) {
            orders[idx].status = DexOrderStatus::Expired;
        }

        if needs_buy_reconcile(&orders[idx], now) {
            let received = load_received_history(&session, wid).await;
            for i in reconcile_buy_orders(&mut orders, &received, now) {
                if i != idx {
                    store.save(&orders[i]).await?;
                }
            }
        }

        let after = serde_json::to_string(&orders[idx]).unwrap_or_default();
        if after != before {
            orders[idx].updated_at = now;
            store.save(&orders[idx]).await?;
        }
        Ok(orders.swap_remove(idx).shown())
    }

    /// Creates a `TxDraft` preconfigured for a Sell swap deposit (plain P2PKH for NEAR
    /// Intents, or Maya-ordered vault + zero-value OP_RETURN memo + change→VIN0 for Maya).
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "NetworkSession::invoice_payment",
        "NetworkSession::new_tx_draft",
        "TxDraft::set_recipients",
        "TxDraft::set_swap_memo",
        "TxDraft::keep_out_of_address_book",
        "TxDraft::small_change_to_fee"
    )]
    fn dex_prepare_sell_draft(
        state,
        wallet_id: String,
        deposit_address: String,
        amount_duffs: u64,
        memo: Option<String>,
        expires_at: u64,
    ) -> u64 {
        let wid = check_wallet_id(&wallet_id)?;
        let now = now_secs();
        if expires_at <= now {
            return Err(fail("This swap quote has expired. Refresh the quote and try again."));
        }
        let quote = SellQuote::new(&deposit_address, amount_duffs, memo.as_deref(), expires_at);
        let (key, terms) = state.dex.reviewed_sell_terms(&quote)?;
        let memo = check_sell_draft(memo, expires_at, now, &terms)?;
        let (session, epoch) = open_mainnet(&state).await?;
        refuse_paid(&session, key, None).await?;
        let draft = session.new_tx_draft(wid)?;
        draft.set_recipients(vec![deposit_recipient(&quote)])?;
        draft.keep_out_of_address_book();
        // Its Dash may have been moved in from Shielded for it.
        draft.small_change_to_fee();
        if let Some(m) = memo {
            draft.set_swap_memo(Some(m.into_bytes()))?;
        }
        state.sends.insert_send_draft(epoch, draft, Some(key))
    }

    /// Broadcasts a Sell deposit draft, at most one transaction per reviewed
    /// quote: the engine records the quote's payment before the hand-off and
    /// refuses a second transaction for it, and hands it off only before the
    /// quote expires. The order, named by the transaction, is saved before
    /// anything is sent; nothing is sent when it can't be (`storage`).
    #[facade(
        "NetworkSession::vault",
        "Vault::status",
        "PreparedTx::summary",
        "NetworkSession::invoice_payment",
        "NetworkSession::write_dex_rows",
        "Vault::seal_wallet_data",
        "TxDraft::broadcast_invoice_before"
    )]
    fn dex_sell_broadcast(state, draft: u64, prepared: u64) -> BroadcastOutcome {
        let not_swap = || fail("This draft is not a swap deposit.");
        let key = state.sends.invoice_key(draft)?.ok_or_else(not_swap)?;
        let (quote, terms) = state.dex.issued_sell(&key).ok_or_else(not_swap)?;
        let (session, _) = open_mainnet(&state).await?;
        let d = state.sends.for_payment(draft, Some(key))?;
        let tx = send::prepared_of(&state, draft, prepared)?;
        quote.check_outputs(&tx.summary().outputs)?;
        check_sell_fee(tx.summary())?;
        let _sending = state.dex.sending(key).ok_or(EngineError::from(SendFailure::PreparedTxSpent))?;
        let again = refuse_paid(&session, key, Some(&tx.summary().txid)).await?;
        let store = DexStore::new(Arc::clone(&session), d.wallet_id());
        let order = sell_order(&quote, terms, tx.summary(), now_secs());
        if !again {
            state.dex.save_unsent(&store, &order).await?;
        }
        let deadline = sell_deadline(quote.expires_at, now_secs(), tokio::time::Instant::now());
        let sent = send::broadcast_before(&state, d, tx, prepared, key, deadline).await;
        // What isn't written here, as with the wallet locked meanwhile,
        // `reconcile_sells` settles when the orders are next read.
        if sent.is_ok() {
            let _ = move_order(&store, &order.id, DexOrderStatus::AwaitingDeposit, DexOrderStatus::Pending).await;
            if order.provider == DexProvider::Near && let Ok(clients) = state.dex.clients().cloned() {
                // Only helps NEAR Intents see the deposit sooner.
                tauri::async_runtime::spawn(async move {
                    let _ = clients.near_submit_deposit(&order.id, &order.deposit_address).await;
                });
            }
        } else if session.invoice_payment(key).await.is_ok_and(|paid| paid.as_deref() != Some(order.id.as_str())) {
            let _rows = state.dex.sell_rows.lock().await;
            let _ = store.remove(&order.id).await;
        }
        Ok(sent.map_err(|e| name_the_quote(e, quote.expires_at, now_secs()))?.into())
    }

    /// Opens an allowlisted swap explorer URL (NEAR Intents Explorer or MayaScan) in the browser.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn dex_open_explorer(state, url: String) -> () {
        let _ = open_mainnet(&state).await?;
        let parsed = allowed_explorer_url(&url)?;
        let open_failed = || fail("Could not open the swap explorer link.");
        let target = parsed.to_string();
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(&target))
            .await
            .map_err(|_| open_failed())?
            .map_err(|_| open_failed())
    }
}

#[cfg(test)]
mod sell_order_tests;

#[cfg(test)]
mod tests {
    use super::providers::{NearSwapDetails, NearTxDetail};
    use super::*;

    const LIMITED: &str = "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0";
    const BUY_ADDR: &str = "Xo1a4YpmPuC22XaezfVFqC9gpnVAkZGumu";
    const DEPOSIT: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";
    const PAID_TXID: &str = "abababababababababababababababababababababababababababababababab";

    fn buy_order(id: &str, status: DexOrderStatus, created_at: u64, expected: &str) -> DexOrder {
        DexOrder {
            id: id.into(),
            direction: DexDirection::Buy,
            provider: DexProvider::Near,
            asset_id: "SOL.USDC".into(),
            symbol: "USDC".into(),
            chain: "SOL".into(),
            from_amount: "25.0".into(),
            expected_to_amount: expected.into(),
            actual_to_amount: None,
            to_address: BUY_ADDR.into(),
            refund_address: Some("7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU".into()),
            deposit_address: id.into(),
            deposit_memo: None,
            dash_txid: None,
            outbound_tx_hash: None,
            explorer_url: Some(format!("https://explorer.near-intents.org/transactions/{id}")),
            refund_reason: None,
            status,
            created_at,
            expires_at: Some(created_at + 3_600),
            updated_at: created_at,
        }
    }

    fn receive_record(
        txid: &str,
        addr: &str,
        amount: i64,
        timestamp: Option<u64>,
        instant_locked: bool,
        confirmations: u32,
    ) -> TxRecord {
        TxRecord {
            txid: txid.into(),
            record_index: 0,
            tx_type: TxType::RecvWithAddress,
            category: TxCategory::Received,
            status: TxStatus {
                kind: if confirmations > 0 {
                    TxStatusKind::Confirmed
                } else {
                    TxStatusKind::Unconfirmed
                },
                confirmations,
                instant_locked,
                chain_locked: false,
                matures_in: None,
                dropped: None,
            },
            timestamp,
            block_height: (confirmations > 0).then_some(2_200_000),
            amount,
            fee: None,
            address: Some(addr.into()),
            label: None,
            counts_toward_balance: instant_locked || confirmations > 0,
            involves_watch_only: false,
            counterparty: None,
            fiat_then: None,
            purpose: None,
            spend_depth: 0,
        }
    }

    fn sell_quote(memo: Option<&str>, expires_at: u64) -> DexQuote {
        DexQuote {
            direction: DexDirection::Sell,
            provider: if memo.is_some() { DexProvider::Maya } else { DexProvider::Near },
            asset_id: "BTC.BTC".into(),
            from_amount: "1.5".into(),
            expected_to_amount: "0.0005".into(),
            min_to_amount: Some("0.0004".into()),
            estimated_seconds: Some(60),
            fee_summary: None,
            asset_price_usd: 90_000.0,
            requires_memo: memo.is_some(),
            deposit_address: Some(DEPOSIT.into()),
            deposit_memo: memo.map(str::to_owned),
            expires_at: Some(expires_at),
            order_id: None,
        }
    }

    const DEST: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";

    fn terms(quote: &DexQuote) -> SellTerms {
        SellTerms {
            provider: quote.provider,
            asset_id: quote.asset_id.clone(),
            maya_asset_id: (quote.provider == DexProvider::Maya).then(|| quote.asset_id.clone()),
            symbol: "BTC".into(),
            chain: "BTC".into(),
            to_address: DEST.into(),
            refund_address: None,
            from_amount: quote.from_amount.clone(),
            expected_to_amount: quote.expected_to_amount.clone(),
        }
    }

    fn issue(dex: &Dex, quote: DexQuote, amount_duffs: u64, now: u64) {
        let t = terms(&quote);
        dex.issue_sell(&quote, amount_duffs, t, now);
    }

    fn output(address: Option<&str>, amount: u64, is_change: bool, is_mine: bool) -> PreparedOutput {
        PreparedOutput {
            address: address.map(str::to_owned),
            amount,
            is_change,
            is_mine,
            label: None,
        }
    }

    #[test]
    fn exact_output_pays_the_buffered_deposit_only_for_the_requested_minimum() {
        let amount = SellAmount::parse("10", true, 6).unwrap();
        let mut quote: providers::NearQuoteDetail = serde_json::from_str(r#"{
            "amountIn":"36262829", "minAmountIn":"35537572",
            "amountOut":"10000000", "minAmountOut":"10000000"
        }"#).unwrap();
        assert_eq!(amount.deposit(&quote).unwrap(), 36_262_829);
        assert_eq!(SellAmount::parse("1.5", false, 6).unwrap().deposit(&quote).unwrap(), 150_000_000);
        assert!(SellAmount::parse("10.0000001", true, 6).is_err());
        assert!(SellAmount::parse("0", true, 6).is_err());
        assert!(SellAmount::parse("10.000000000000000001", true, 18).unwrap().deposit(&quote).is_err());
        for invalid in [None, Some("0"), Some("1.5"), Some("18446744073709551616")] {
            quote.amount_in = invalid.map(str::to_owned);
            assert!(amount.deposit(&quote).is_err());
        }
        quote.amount_in = Some("36262829".into());
        for invalid in [None, Some("9999999"), Some("10000001")] {
            quote.min_amount_out = invalid.map(str::to_owned);
            assert!(amount.deposit(&quote).is_err());
        }
        quote.min_amount_out = Some("10000000".into());
        quote.amount_out = Some("9999999".into());
        assert!(amount.deposit(&quote).is_err());
    }

    #[test]
    fn a_quote_keeps_the_slippage_asked_for() {
        let check = |expected, minimum| check_slippage(expected, minimum, SLIPPAGE_BPS);
        // Live NEAR Intents pairs: 98% of the estimate, rounded down.
        for (expected, minimum) in [("10320", "10113"), ("162264776", "159019480"), ("36992263681958541", "36252418408319370")] {
            assert!(check(Some(expected), Some(minimum)).is_ok(), "{expected} {minimum}");
        }
        assert!(check(Some("10000000"), Some("10000000")).is_ok());
        for (expected, minimum) in [
            (Some("10320"), Some("10112")),
            (Some("10000000"), Some("1")),
            (Some("10000000"), Some("0")),
            (Some("10000000"), Some("9.9")),
            (Some("10000000"), None),
            (None, Some("10000000")),
            (Some("0"), Some("0")),
            (Some("340282366920938463463374607431768211455"), Some("340282366920938463463374607431768211455")),
        ] {
            assert!(check(expected, minimum).is_err(), "{expected:?} {minimum:?}");
        }
        assert!(check_slippage(Some("2773000"), Some("2710000"), MAYA_LIMIT_BPS).is_ok());
        assert!(check_slippage(Some("2773000"), Some("2680000"), MAYA_LIMIT_BPS).is_err());
    }

    #[test]
    fn a_fixed_receive_amount_far_above_market_is_refused_when_a_price_is_known() {
        let check = |duffs, dash_usd| check_deposit_value(duffs, "0.01", 90_000.0, dash_usd);
        // $900 of BTC: 30 DASH at $30, and up to twice that.
        assert!(check(3_060_000_000, Some(30.0)).is_ok());
        assert!(check(6_000_000_000, Some(30.0)).is_ok());
        assert!(check(6_000_000_001, Some(30.0)).is_err());
        assert!(check(10_000_000_000, Some(30.0)).is_err());
        assert!(check(10_000_000_000, None).is_ok(), "no price of the wallet's own");
        // $0.25 for a deposit of $0.63: the flat fee, for Review to warn about.
        assert!(check_deposit_value(2_100_000, "0.25", 1.0, Some(30.0)).is_ok());
        assert!(check_deposit_value(10_000_000_000, "0.01", 0.0, Some(30.0)).is_ok(), "an asset without a price");
    }

    fn near(said: &str) -> AppError {
        declined("NEAR Intents declined the request.", said.into())
    }

    fn maya(said: &str) -> AppError {
        declined("Maya Protocol declined the request.", said.into())
    }

    #[test]
    fn sell_quote_limits_are_reported_in_input_duffs() {
        assert_eq!(
            sell_quote_error(near("Amount is too low for bridge, try at least 150000")).data,
            Some(ErrorData::DexSellLimit { duffs: 150_000, minimum: true }),
        );
        assert_eq!(
            sell_quote_error(near("Amount is too high for bridge, try at most 125000000")).data,
            Some(ErrorData::DexSellLimit { duffs: 125_000_000, minimum: false }),
        );
        assert_eq!(
            sell_quote_error(near("Recipient is not valid")).data,
            near("Recipient is not valid").data,
        );
    }

    #[test]
    fn near_too_low_names_the_minimum_in_the_origin_assets_unit() {
        let explain = |raw: &str, decimals, symbol| explain_near_quote_error(near(raw), decimals, symbol);

        let btc = explain("Amount is too low for bridge, try at least 8300", 8, "BTC");
        assert_eq!(btc.message, "The minimum for this swap is 0.000083 BTC.");
        assert_eq!(btc.code, fail("").code);
        assert_eq!(
            explain("Amount is too low for bridge, try at least 150000", 8, "DASH").message,
            "The minimum for this swap is 0.0015 DASH."
        );
        assert_eq!(
            explain("Amount is too low for bridge, try at least 1250000", 6, "USDC").message,
            "The minimum for this swap is 1.25 USDC."
        );
        assert_eq!(
            explain("Amount is too low for bridge, try at least 2000000000000000", 18, "ETH").message,
            "The minimum for this swap is 0.002 ETH."
        );
        assert_eq!(
            explain("Amount is too low, Try At Least 8522.", 8, "BTC").message,
            "The minimum for this swap is 0.00008522 BTC."
        );
        assert_eq!(
            explain("Amount is too high for bridge, try at most 250000000", 8, "BTC").message,
            "The maximum for this swap is 2.5 BTC."
        );
    }

    #[test]
    fn near_unusable_quote_reasons_say_to_try_another_amount_or_coin() {
        for err in [
            near("Failed to get quote"),
            near("No liquidity available"),
            near("Unknown quote error"),
            fail("NEAR Intents declined the request (HTTP 400)."),
        ] {
            assert_eq!(
                explain_quote_refusal(err, DexDirection::Buy, "BTC").message,
                "NEAR Intents can't quote this swap right now. Try another amount or coin."
            );
        }
    }

    #[test]
    fn a_quote_refusal_keeps_a_specific_reason_when_there_is_one() {
        let explain = |said: &str| {
            let err = explain_near_quote_error(near(said), 8, "BTC");
            explain_quote_refusal(err, DexDirection::Buy, "BTC").message
        };
        assert_eq!(explain(" No route available. "), "No swap route is currently available for this amount.");
        assert_eq!(explain("Amount is too low"), "The amount is below the swap minimum.");
        assert_eq!(explain("Amount is too high for bridge"), "Amount is too large.");
        assert_eq!(explain("Amount is too low, try at least 8300"), "The minimum for this swap is 0.000083 BTC.");
        assert_eq!(explain("refundTo is not valid"), "That refund address isn't a valid Bitcoin address. Check it and try again.");
    }

    #[test]
    fn maya_quote_refusals_keep_actionable_reasons_and_never_ask_to_check_missing_details() {
        let explain = |err| explain_quote_refusal(sell_quote_error(err), DexDirection::Sell, "BTC");
        for err in [
            maya("trading is halted, can't process swap"),
            maya("Trading PAUSED"),
            maya(" "),
            fail("Maya Protocol declined the request (HTTP 400)."),
        ] {
            assert_eq!(explain(err).message, providers::MAYA_UNAVAILABLE);
        }
        for err in [
            maya("No liquidity available"),
            maya("emit asset 104 less than price limit 120"),
            maya("not enough asset to pay for fees"),
            maya("generated memo too long for source chain"),
        ] {
            assert_eq!(explain(err).message, "No swap route is currently available for this amount.");
        }
        assert_eq!(explain(maya("try at least 20000")).message, "The minimum for this swap is 0.0002 DASH.");
        for (reason, message, duffs, minimum) in [
            ("try at least 150000", "The minimum for this swap is 0.0015 DASH.", 150_000, true),
            ("try at most 125000000", "The maximum for this swap is 1.25 DASH.", 125_000_000, false),
        ] {
            let err = explain(maya(reason));
            assert_eq!(err.message, message);
            assert_eq!(err.data, Some(ErrorData::DexSellLimit { duffs, minimum }));
        }
        assert_eq!(explain(maya("bad destination address")).message, "That destination address isn't a valid Bitcoin address. Check it and try again.");
        assert_eq!(explain(maya("No route available")).message, "No swap route is currently available for this amount.");
    }

    #[test]
    fn other_near_quote_errors_pass_through() {
        for raw in [
            "NEAR Intents declined the request (HTTP 400).",
            "Could not reach NEAR Intents. Check your connection and try again.",
        ] {
            assert_eq!(explain_near_quote_error(fail(raw), 8, "BTC").message, raw);
        }
        for said in ["Amount is too low for bridge, try at least", "try at least abc", "try at least 0"] {
            let err = explain_near_quote_error(near(said), 8, "BTC");
            assert_eq!((err.message.as_str(), provider_said(&err)), ("NEAR Intents declined the request.", said));
        }
    }

    // The app tells what became of a payment by our sentences: a provider that
    // writes one of them must not be taken for the wallet.
    #[test]
    fn a_providers_words_never_become_ours() {
        for said in [
            "This swap was already sent. Its deposit address must not be paid again.",
            "This draft is not a swap deposit.",
            "The minimum for this swap is 1 BTC.",
            "Could not reach NEAR Intents to check swap status.",
        ] {
            let explained = [
                sell_quote_error(near(said)),
                explain_near_quote_error(near(said), 8, "BTC"),
                explain_unpayable_destination(near(said), "XRP", "XRP"),
                explain_address_refusal(near(said), DexDirection::Sell, "BTC"),
            ];
            for err in explained {
                assert_eq!((err.message.as_str(), provider_said(&err)), ("NEAR Intents declined the request.", said));
            }
        }
    }

    #[test]
    fn the_sell_key_names_every_reviewed_field() {
        let base = SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), 2_000);
        assert_eq!(base.key(), SellQuote::new(&format!(" {DEPOSIT} "), 150_000_000, Some(&format!(" {LIMITED} ")), 2_000).key());
        let other_limit = LIMITED.replace("2717540", "2717539");
        for changed in [
            SellQuote::new("yWdXnYxGbouNoo8yMvcbZmZ3Gdp6BpySxL", 150_000_000, Some(LIMITED), 2_000),
            SellQuote::new(DEPOSIT, 150_000_001, Some(LIMITED), 2_000),
            SellQuote::new(DEPOSIT, 150_000_000, Some(&other_limit), 2_000),
            SellQuote::new(DEPOSIT, 150_000_000, None, 2_000),
            SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), 2_001),
        ] {
            assert_ne!(changed.key(), base.key(), "{changed:?}");
        }
    }

    #[test]
    fn a_sell_draft_must_name_the_quote_that_was_issued() {
        let dex = Dex::default();
        let reviewed = SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), 2_000);
        assert!(dex.reviewed_sell(&reviewed).is_err(), "an unknown quote is refused");
        issue(&dex, sell_quote(Some(LIMITED), 2_000), 150_000_000, 1_000);
        assert_eq!(dex.reviewed_sell(&reviewed).unwrap(), reviewed.key());
        // A newer quote's memo (another price limit) with the reviewed deposit.
        let refetched = LIMITED.replace("2717540", "2600000");
        for mismatch in [
            SellQuote::new(DEPOSIT, 150_000_000, Some(&refetched), 2_000),
            SellQuote::new(DEPOSIT, 150_000_000, None, 2_000),
            SellQuote::new(DEPOSIT, 140_000_000, Some(LIMITED), 2_000),
            SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), 2_600),
            SellQuote::new("yWdXnYxGbouNoo8yMvcbZmZ3Gdp6BpySxL", 150_000_000, Some(LIMITED), 2_000),
        ] {
            let err = dex.reviewed_sell(&mismatch).unwrap_err();
            assert!(err.message.contains("Review the swap again"), "{mismatch:?}: {}", err.message);
        }
    }

    #[test]
    fn issued_sell_quotes_are_forgotten_a_day_after_they_expire() {
        let dex = Dex::default();
        issue(&dex, sell_quote(None, 2_000), 150_000_000, 1_000);
        let first = SellQuote::new(DEPOSIT, 150_000_000, None, 2_000);
        assert!(dex.sell_quote(&first.key()).is_some());
        issue(&dex, sell_quote(None, 200_000), 150_000_000, 2_000 + SELL_QUOTE_GRACE_SECS);
        assert!(dex.sell_quote(&first.key()).is_none());
        let mut no_deposit = sell_quote(None, 3_000);
        no_deposit.deposit_address = None;
        issue(&dex, no_deposit, 150_000_000, 1_000);
        assert_eq!(dex.quotes().len(), 1);
    }

    #[test]
    fn a_sell_deposit_pays_exactly_the_reviewed_quote() {
        let near = SellQuote::new(DEPOSIT, 150_000_000, None, 2_000);
        let maya = SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), 2_000);
        let pay = output(Some(DEPOSIT), 150_000_000, false, false);
        let change = output(Some("yMine"), 5_000, true, true);
        let memo = output(None, 0, false, false);
        near.check_outputs(&[pay.clone(), change.clone()]).unwrap();
        maya.check_outputs(&[pay.clone(), memo.clone(), change.clone()]).unwrap();
        for (quote, outputs) in [
            (&near, vec![pay.clone(), memo.clone()]),
            (&maya, vec![pay.clone(), change.clone()]),
            (&near, vec![output(Some(DEPOSIT), 149_999_999, false, false), change.clone()]),
            (&near, vec![pay.clone(), pay.clone()]),
            (&near, vec![pay.clone(), output(Some("yOther"), 1_000, false, false)]),
            (&near, vec![pay.clone(), output(Some("yMine"), 1_000, false, true)]),
            (&near, vec![pay.clone(), output(Some("yOther"), 5_000, true, false)]),
            (&maya, vec![pay.clone(), memo.clone(), output(Some("yOther"), 5_000, true, false)]),
        ] {
            assert!(quote.check_outputs(&outputs).is_err(), "{outputs:?}");
        }
    }

    /// A wallet with its session (regtest), a Sell quote issued for it, and
    /// a deposit draft bound to that quote.
    fn sell_draft(demo: &crate::ipc_tests::Demo) -> (Arc<NetworkSession>, SellQuote, u64) {
        demo.open();
        demo.ok("create_vault", serde_json::json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", serde_json::json!({ "wordCount": 12 }));
        let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
        let state = demo.state();
        let expires_at = now_secs() + 600;
        issue(&state.dex, sell_quote(Some(LIMITED), expires_at), 150_000_000, now_secs());
        let quote = SellQuote::new(DEPOSIT, 150_000_000, Some(LIMITED), expires_at);
        let (session, epoch) = tauri::async_runtime::block_on(state.session_and_epoch()).unwrap();
        let draft = state
            .sends
            .insert_send_draft(epoch, session.new_tx_draft(wallet).unwrap(), Some(quote.key()))
            .unwrap();
        (session, quote, draft)
    }

    #[test]
    fn a_sell_quote_is_paid_at_most_once() {
        let demo = crate::ipc_tests::Demo::new();
        let (session, quote, draft) = sell_draft(&demo);
        let state = demo.state();
        let prepare = || tauri::async_runtime::block_on(super::super::gift_cards::check_before_prepare(&state, draft));
        assert!(prepare().unwrap().is_none(), "a swap draft skips the gift card invoice check");
        dw_engine::test_support::bind_invoice_payment(&session, quote.key(), PAID_TXID);
        let again = prepare().unwrap_err();
        assert!(again.message.contains("already sent"), "{}", again.message);
        let paid = |txid| tauri::async_runtime::block_on(refuse_paid(&session, quote.key(), txid));
        let other = "cd".repeat(32);
        assert!(paid(None).is_err());
        assert!(paid(Some(other.as_str())).is_err(), "a second transaction is refused");
        assert!(paid(Some(PAID_TXID)).is_ok(), "the sent transaction may be retried");
    }

    fn summary(fee: u64, size_bytes: u32) -> PreparedSummary {
        PreparedSummary {
            txid: PAID_TXID.into(),
            fee,
            fee_rate_per_kb: fee.saturating_mul(1000) / u64::from(size_bytes),
            size_bytes,
            inputs: Vec::new(),
            outputs: vec![output(Some(DEPOSIT), 150_000_000, false, false)],
            total_sent: 150_000_000,
            external_sent: 150_000_000,
            total_debit: 150_000_000 + fee,
            waits_for_incoming: false,
            spends_fully_mixed: false,
        }
    }

    #[test]
    fn max_counts_what_shielded_adds_to_the_dash_wallet() {
        let wallet = |spendable, net| SellCapacity { spendable, net };
        assert_eq!(wallet(5_000_000, 4_977_400).with_moved(0), 4_977_400);
        assert_eq!(wallet(5_000_000, 4_977_400).with_moved(7_000_000), 12_000_000);
        assert_eq!(wallet(0, 0).with_moved(7_000_000), 7_000_000, "an empty Dash wallet");
        assert_eq!(wallet(SMALL_CHANGE, SMALL_CHANGE - 19_200).with_moved(7_000_000), 7_000_000, "a small coin is left alone");
        assert_eq!(wallet(5_000_000, 4_977_400).with_moved(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_dash_wallet_that_holds_too_little_leaves_max_to_shielded() {
        let refused = |f: SendFailure| holds_too_little(&EngineError::Send(f));
        assert!(refused(SendFailure::AmountExceedsBalance { available: 0 }));
        assert!(refused(SendFailure::AmountWithFeeExceedsBalance { fee: 22_600, available: 0 }));
        assert!(refused(SendFailure::AmountTooSmallAfterFee { index: 0 }));
        assert!(refused(SendFailure::DustAmount { index: 0 }));
        assert!(!refused(SendFailure::Cancelled));
    }

    #[test]
    fn a_sell_deposit_may_give_a_small_change_to_its_fee() {
        // What the engine makes of it: one input and one output, all of the change in the fee.
        check_sell_fee(&summary(19_200 + SMALL_CHANGE, 192)).unwrap();
    }

    #[test]
    fn a_sell_deposit_pays_no_more_than_a_recommended_fee_and_a_small_change() {
        const NORMAL: u64 = 22_600;
        check_sell_fee(&summary(NORMAL, 226)).unwrap();
        check_sell_fee(&summary(NORMAL + 545, 226)).unwrap();
        check_sell_fee(&summary(2 * NORMAL + SELL_FEE_CHANGE_ALLOWANCE, 226)).unwrap();
        // A CoinJoin-only source pays everything above the deposit as fee.
        for fee in [2 * NORMAL + SELL_FEE_CHANGE_ALLOWANCE + 1, 500_000, dw_engine::MAX_TX_FEE] {
            let err = check_sell_fee(&summary(fee, 226)).unwrap_err();
            assert!(err.message.contains("more fee than expected"), "{fee}: {}", err.message);
        }
    }

    #[test]
    fn a_hand_off_cut_by_the_quotes_expiry_names_the_quote() {
        let cut = || -> EngineError {
            SendFailure::BroadcastUnknown {
                reason: "the lease's deadline passed during the hand-off".into(),
            }
            .into()
        };
        let reason = |e: EngineError| match e {
            EngineError::Send(SendFailure::BroadcastUnknown { reason }) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(name_the_quote(cut(), 1_000, 1_000)), "the swap quote expired during the hand-off");
        assert!(reason(name_the_quote(cut(), 1_000, 999)).contains("lease"), "a lease cut before expiry keeps its reason");
        let other = SendFailure::BroadcastUnknown { reason: "no answer from the network".into() }.into();
        assert_eq!(reason(name_the_quote(other, 1_000, 2_000)), "no answer from the network");
        assert!(matches!(
            name_the_quote(SendFailure::Cancelled.into(), 1_000, 2_000),
            EngineError::Send(SendFailure::Cancelled)
        ));
    }

    #[test]
    fn a_sell_deposit_is_handed_off_only_before_its_quote_expires() {
        let now = tokio::time::Instant::now();
        assert_eq!(sell_deadline(1_600, 1_000, now), now + Duration::from_secs(600));
        assert_eq!(sell_deadline(1_000, 1_000, now), now);
        assert_eq!(sell_deadline(900, 1_000, now), now, "an expired quote leaves no time");
    }

    #[test]
    fn signing_a_swap_resets_change_and_coins_to_the_wallets_own() {
        let demo = crate::ipc_tests::Demo::new();
        let (_session, _quote, draft) = sell_draft(&demo);
        let state = demo.state();
        let d = state.sends.draft(draft).unwrap();
        d.set_recipients(vec![Recipient {
            address: DEPOSIT.into(),
            amount: 150_000_000,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
        d.set_swap_memo(Some(LIMITED.as_bytes().to_vec())).unwrap();
        let estimate = || tauri::async_runtime::block_on(d.estimate()).unwrap_err().to_string();
        let prepare = || tauri::async_runtime::block_on(super::super::gift_cards::check_before_prepare(&state, draft));
        let edits: [&dyn Fn(); 2] = [
            &|| d.set_change(ChangePolicy::Address(DEPOSIT.into())).unwrap(),
            &|| d.set_source(CoinSource::FullyMixedOnly).unwrap(),
        ];
        for edit in edits {
            edit();
            assert!(estimate().contains("automatic change"), "the edit reached the draft");
            prepare().unwrap();
            let after = estimate();
            assert!(!after.contains("automatic change"), "{after}");
        }
        // The coins a move from Shielded brought stay the ones it spends.
        let coin = dashcore::OutPoint::new(dashcore::Txid::all_zeros(), 0);
        d.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        prepare().unwrap();
        assert!(d.spends_chosen_coins());
    }

    #[test]
    fn sell_draft_refuses_an_expired_quote() {
        let near = terms(&sell_quote(None, 1_000));
        let maya = terms(&sell_quote(Some(LIMITED), 999));
        assert!(check_sell_draft(None, 1_000, 1_000, &near).is_err());
        assert!(check_sell_draft(Some(LIMITED.into()), 999, 1_000, &maya).is_err());
        assert_eq!(check_sell_draft(None, 1_001, 1_000, &near).unwrap(), None);
    }

    #[test]
    fn sell_draft_refuses_a_mismatched_or_invalid_maya_memo() {
        let maya = terms(&sell_quote(Some(LIMITED), 2_000));
        let near = terms(&sell_quote(None, 2_000));
        for memo in [
            "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:",
            "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:0/1/0",
            "=:b:bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq:2717540/1/0",
            "=:b:alice:2717540/1/0",
            "=:e:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0",
            "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0:ns:12",
            "+:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0",
        ] {
            assert!(
                check_sell_draft(Some(memo.into()), 2_000, 1_000, &maya).is_err(),
                "{memo}"
            );
        }
        assert!(check_sell_draft(None, 2_000, 1_000, &maya).is_err());
        assert!(check_sell_draft(Some("  ".into()), 2_000, 1_000, &maya).is_err());
        assert!(check_sell_draft(Some(LIMITED.into()), 2_000, 1_000, &near).is_err());
        assert_eq!(
            check_sell_draft(Some(format!(" {LIMITED} ")), 2_000, 1_000, &maya).unwrap(),
            Some(LIMITED.to_owned())
        );
        assert_eq!(check_sell_draft(Some("  ".into()), 2_000, 1_000, &near).unwrap(), None);
    }

    #[test]
    fn a_maya_pool_is_listed_by_a_plain_symbol() {
        let coin = |chain: &str, symbol: &str| Some((chain.to_owned(), symbol.to_owned()));
        assert_eq!(maya_coin("eth.usdc-0xA0b8"), coin("ETH", "USDC"));
        assert_eq!(maya_coin("BTC.BTC"), coin("BTC", "BTC"));
        for asset in ["ETH.a b-0xA0b8", "ETH.a\"b", "ETH.", "ETH"] {
            assert_eq!(maya_coin(asset), None, "{asset}");
        }
    }

    #[test]
    fn a_stored_order_shows_a_listed_name_or_its_chain_and_contract() {
        let order = |asset: &str, symbol: &str| DexOrder {
            asset_id: asset.into(),
            symbol: symbol.into(),
            ..buy_order("dep", DexOrderStatus::Swapping, 1, "1.0")
        };
        let usdc = "SOL.USDC-EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
        assert_eq!(order(usdc, "USDC").shown().symbol, "USDC");
        for (asset, chain, name) in [
            (usdc, "SOL", "Solana EPjFWd…Dt1v"),
            ("SOL.X-abc123", "SOL", "Solana abc123"),
            ("SOL.X", "SOL", "? (Solana)"),
            ("NEW.X-abc123", "NEW", "NEW abc123"),
        ] {
            let shown = DexOrder {
                chain: chain.into(),
                ..order(asset, "a b")
            }
            .shown();
            assert_eq!((shown.symbol.as_str(), shown.asset_id.as_str()), (name, asset));
        }
    }

    #[test]
    fn buy_order_completes_on_instantsend_receive() {
        let mut orders = vec![buy_order("ord-1", DexOrderStatus::Swapping, 10_000, "0.58540811")];
        let received = vec![receive_record(
            "aa11",
            BUY_ADDR,
            58_540_811,
            Some(10_023),
            true,
            0,
        )];
        let changed = reconcile_buy_orders(&mut orders, &received, 10_024);
        assert_eq!(changed, vec![0]);
        assert_eq!(orders[0].status, DexOrderStatus::Completed);
        assert_eq!(orders[0].dash_txid.as_deref(), Some("aa11"));
        assert_eq!(orders[0].actual_to_amount.as_deref(), Some("0.58540811"));
        assert_eq!(orders[0].updated_at, 10_024);
    }

    /// Issue 2098: an asset unlock another wallet of the install paid reads
    /// as received, at the quote's address and amount, yet never completes
    /// a Buy: Platform paid it, not the swap.
    #[test]
    fn buy_order_never_completes_on_an_asset_unlock() {
        let mut orders = vec![buy_order("ord-1", DexOrderStatus::Swapping, 10_000, "0.58540811")];
        let unlock = receive_record("AA11", BUY_ADDR, 58_540_811, Some(10_023), false, 1);
        let unlocks = HashSet::from(["aa11".to_owned()]);
        let received = without_unlocks(vec![unlock], &unlocks);
        assert!(reconcile_buy_orders(&mut orders, &received, 10_024).is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::Swapping);
        assert_eq!(orders[0].dash_txid, None);

        let payout = receive_record("bb22", BUY_ADDR, 58_540_811, Some(10_023), true, 0);
        let received = without_unlocks(vec![payout], &unlocks);
        assert_eq!(reconcile_buy_orders(&mut orders, &received, 10_024), vec![0]);
        assert_eq!(orders[0].dash_txid.as_deref(), Some("bb22"));
    }

    #[test]
    fn buy_order_ignores_unsettled_dust_wrong_addr_or_stale_receives() {
        let mut orders = vec![buy_order("ord-1", DexOrderStatus::AwaitingDeposit, 10_000, "0.58540811")];
        let received = vec![
            // Unconfirmed without InstantSend lock
            receive_record("unlocked", BUY_ADDR, 58_540_811, Some(10_020), false, 0),
            // Dust to same address
            receive_record("dust", BUY_ADDR, 10_000, Some(10_020), true, 1),
            // Wrong address
            receive_record("other", "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T", 58_540_811, Some(10_020), true, 1),
            // Pre-order payment outside clock skew window
            receive_record("stale", BUY_ADDR, 58_540_811, Some(9_000), true, 6),
        ];
        assert!(reconcile_buy_orders(&mut orders, &received, 10_025).is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::AwaitingDeposit);
        assert_eq!(orders[0].dash_txid, None);
    }

    #[test]
    fn buy_order_matches_exact_outbound_tx_hash_and_never_reuses_claimed_tx() {
        let mut done = buy_order("ord-old", DexOrderStatus::Completed, 9_000, "0.58540811");
        done.dash_txid = Some("already-used".into());

        let mut exact = buy_order("ord-exact", DexOrderStatus::Swapping, 10_000, "0.58540811");
        exact.outbound_tx_hash = Some("EXACT_TX".into());

        let mut orders = vec![exact, done];
        let received = vec![
            receive_record("already-used", BUY_ADDR, 58_540_811, Some(10_010), true, 1),
            // Amount differs by >20%, still matched by exact outbound tx hash
            receive_record("exact_tx", BUY_ADDR, 30_000_000, Some(10_020), false, 1),
        ];
        let changed = reconcile_buy_orders(&mut orders, &received, 10_030);
        assert_eq!(changed, vec![0]);
        assert_eq!(orders[0].status, DexOrderStatus::Completed);
        assert_eq!(orders[0].dash_txid.as_deref(), Some("exact_tx"));
        assert_eq!(orders[0].actual_to_amount.as_deref(), Some("0.3"));
    }

    #[test]
    fn a_short_deposit_is_its_own_state_until_it_is_refunded() {
        let status = |raw: &str| NearStatusEnvelope { status: raw.into(), swap_details: None };
        let mut orders = vec![buy_order("a", DexOrderStatus::AwaitingDeposit, 1_000, "1.0")];
        apply_near_status(&mut orders[0], status("INCOMPLETE_DEPOSIT"));
        assert_eq!(orders[0].status, DexOrderStatus::Incomplete);
        assert!(is_active_buy(&orders[0]), "read until the refund");
        // A receive of about that amount is not this swap's: nothing was swapped.
        let received = [receive_record(PAID_TXID, BUY_ADDR, 100_000_000, Some(1_100), true, 0)];
        assert!(reconcile_buy_orders(&mut orders, &received, 1_200).is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::Incomplete);
        apply_near_status(&mut orders[0], status("PENDING_DEPOSIT"));
        assert_eq!(orders[0].status, DexOrderStatus::Incomplete);
        apply_near_status(&mut orders[0], status("REFUNDED"));
        assert_eq!(orders[0].status, DexOrderStatus::Refunded);
        assert_eq!(serde_json::to_value(DexOrderStatus::Incomplete).unwrap(), "incomplete");
    }

    #[test]
    fn near_processing_never_regresses_locally_completed_buy_order() {
        let mut order = buy_order("ord-1", DexOrderStatus::Completed, 10_000, "0.58540811");
        order.dash_txid = Some("aa11".into());
        order.actual_to_amount = Some("0.58540811".into());

        apply_near_status(
            &mut order,
            NearStatusEnvelope {
                status: "PROCESSING".into(),
                swap_details: Some(NearSwapDetails {
                    amount_out_formatted: Some("0.58".into()),
                    refund_reason: None,
                    destination_chain_tx_hashes: vec![NearTxDetail { hash: "aa11".into() }],
                }),
            },
        );
        assert_eq!(order.status, DexOrderStatus::Completed);
        assert_eq!(order.actual_to_amount.as_deref(), Some("0.58540811"));
        assert_eq!(order.outbound_tx_hash.as_deref(), Some("aa11"));
    }

    #[test]
    fn swapping_order_wins_over_abandoned_awaiting_deposit_on_same_address() {
        let abandoned = buy_order("ord-abandoned", DexOrderStatus::AwaitingDeposit, 9_500, "0.58540811");
        let active = buy_order("ord-swapping", DexOrderStatus::Swapping, 10_000, "0.58540811");
        let mut orders = vec![abandoned, active];
        let received = vec![receive_record(
            "swap-tx",
            BUY_ADDR,
            58_540_811,
            Some(10_020),
            true,
            0,
        )];
        let changed = reconcile_buy_orders(&mut orders, &received, 10_021);
        assert_eq!(changed, vec![1]);
        assert_eq!(orders[0].status, DexOrderStatus::AwaitingDeposit);
        assert_eq!(orders[0].dash_txid, None);
        assert_eq!(orders[1].status, DexOrderStatus::Completed);
        assert_eq!(orders[1].dash_txid.as_deref(), Some("swap-tx"));
    }

    #[test]
    fn expired_awaiting_deposit_does_not_claim_later_receive() {
        let mut orders = vec![buy_order("ord-expired", DexOrderStatus::AwaitingDeposit, 10_000, "0.58540811")];
        // expires_at is 13_600; grace ends at 14_200. Receive arrives at 20_000.
        let received = vec![receive_record(
            "later-tx",
            BUY_ADDR,
            58_540_811,
            Some(20_000),
            true,
            1,
        )];
        assert!(reconcile_buy_orders(&mut orders, &received, 20_005).is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::AwaitingDeposit);
    }

    #[test]
    fn zero_amount_out_from_near_is_ignored_and_falls_back_to_expected() {
        let mut order = buy_order("ord-1", DexOrderStatus::Swapping, 10_000, "0.58540811");
        apply_near_status(
            &mut order,
            NearStatusEnvelope {
                status: "PROCESSING".into(),
                swap_details: Some(NearSwapDetails {
                    amount_out_formatted: Some("0".into()),
                    refund_reason: None,
                    destination_chain_tx_hashes: vec![],
                }),
            },
        );
        assert_eq!(order.actual_to_amount, None);
        assert_eq!(expected_duffs(&order), Some(58_540_811));
        // Even if a persisted order somehow held "0", expected_duffs still falls back.
        order.actual_to_amount = Some("0.0".into());
        assert_eq!(expected_duffs(&order), Some(58_540_811));
    }

    /// NEAR Intents names the other chain's explorer, which this app refuses
    /// to open: the swap keeps its own page, whose button works.
    #[test]
    fn a_completed_near_swap_keeps_a_page_the_app_opens() {
        let mut order = buy_order("ord-1", DexOrderStatus::Swapping, 10_000, "0.5");
        let page = order.explorer_url.clone();
        let status = serde_json::json!({
            "status": "SUCCESS",
            "swapDetails": {
                "amountOutFormatted": "0.5",
                "destinationChainTxHashes": [{ "hash": PAID_TXID, "explorerUrl": format!("https://arbiscan.io/tx/{PAID_TXID}") }],
            },
        });
        apply_near_status(&mut order, serde_json::from_value(status).unwrap());
        assert_eq!(order.status, DexOrderStatus::Completed);
        assert_eq!(order.outbound_tx_hash.as_deref(), Some(PAID_TXID));
        assert_eq!(order.explorer_url, page);
        assert!(allowed_explorer_url(order.explorer_url.as_deref().unwrap()).is_ok());
    }

    #[test]
    fn pass_one_picks_output_matching_order_address_on_multi_output_tx() {
        let mut order = buy_order("ord-multi", DexOrderStatus::Swapping, 10_000, "0.58540811");
        order.outbound_tx_hash = Some("batched-tx".into());
        let mut orders = vec![order];

        let mut other_out = receive_record(
            "batched-tx",
            "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T",
            12_345_678,
            Some(10_020),
            true,
            0,
        );
        other_out.record_index = 0;
        let mut our_out = receive_record("batched-tx", BUY_ADDR, 58_540_811, Some(10_020), true, 0);
        our_out.record_index = 1;

        let changed = reconcile_buy_orders(&mut orders, &[other_out, our_out], 10_025);
        assert_eq!(changed, vec![0]);
        assert_eq!(orders[0].status, DexOrderStatus::Completed);
        assert_eq!(orders[0].actual_to_amount.as_deref(), Some("0.58540811"));
    }

    #[test]
    fn completed_buy_orders_backfill_dash_txid_from_near_or_history() {
        let mut from_near = buy_order("ord-near", DexOrderStatus::Completed, 10_000, "0.58540811");
        from_near.outbound_tx_hash = Some("0xAABBCC".into());

        let mut from_hist = buy_order("ord-hist", DexOrderStatus::Completed, 11_000, "0.81451535");
        from_hist.actual_to_amount = Some("0.81451535".into());
        from_hist.updated_at = 11_060;

        let mut orders = vec![from_near, from_hist];
        let received = vec![receive_record(
            "hist-tx-1",
            BUY_ADDR,
            81_451_535,
            Some(11_030),
            true,
            2,
        )];
        let changed = reconcile_buy_orders(&mut orders, &received, 12_000);
        assert_eq!(changed, vec![0, 1]);
        assert_eq!(orders[0].dash_txid.as_deref(), Some("aabbcc"));
        assert_eq!(orders[1].dash_txid.as_deref(), Some("hist-tx-1"));
    }

    #[test]
    fn pass_one_does_not_attribute_batched_output_for_different_address() {
        let mut order = buy_order(
            "ord-batch-miss",
            DexOrderStatus::Swapping,
            10_000,
            "0.58540811",
        );
        order.outbound_tx_hash = Some("batched-tx".into());
        let mut orders = vec![order];

        let other_out = receive_record(
            "batched-tx",
            "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T",
            12_345_678,
            Some(10_020),
            true,
            0,
        );
        let changed = reconcile_buy_orders(&mut orders, &[other_out], 10_025);
        assert!(changed.is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::Swapping);
        assert_eq!(orders[0].actual_to_amount, None);
    }

    #[test]
    fn awaiting_deposit_is_never_heuristically_completed_by_unrelated_receive() {
        let mut orders = vec![buy_order(
            "ord-unfunded",
            DexOrderStatus::AwaitingDeposit,
            10_000,
            "0.58540811",
        )];
        let received = vec![receive_record(
            "unrelated-tx",
            BUY_ADDR,
            58_540_811,
            Some(10_020),
            true,
            1,
        )];
        assert!(reconcile_buy_orders(&mut orders, &received, 10_025).is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::AwaitingDeposit);
        assert_eq!(orders[0].dash_txid, None);
    }

    #[test]
    fn provider_refund_or_failure_overrides_heuristic_completion_and_unlinks_txid() {
        let mut order = buy_order("ord-false-complete", DexOrderStatus::Completed, 10_000, "0.58540811");
        order.dash_txid = Some("unrelated-tx".into());
        order.actual_to_amount = Some("0.58540811".into());
        order.outbound_tx_hash = None;

        apply_near_status(
            &mut order,
            NearStatusEnvelope {
                status: "REFUNDED".into(),
                swap_details: Some(NearSwapDetails {
                    amount_out_formatted: None,
                    refund_reason: Some("slippage exceeded".into()),
                    destination_chain_tx_hashes: vec![],
                }),
            },
        );
        assert_eq!(order.status, DexOrderStatus::Refunded);
        assert_eq!(order.dash_txid, None);
        assert_eq!(order.actual_to_amount, None);
        assert_eq!(order.refund_reason.as_deref(), Some("slippage exceeded"));
    }

    #[test]
    fn stellar_coins_are_only_sold_and_only_its_own_has_an_example() {
        let folded = fold_near_tokens(&[
            near_token("nep245:xlm", "stellar", "XLM", None),
            near_token("nep245:usdc", "stellar", "USDC", Some("GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN")),
            near_token("nep141:btc", "btc", "BTC", None),
        ]);
        let find = |symbol: &str| folded.assets.values().find(|a| a.symbol == symbol).unwrap();
        assert_eq!((find("XLM").supports_buy, find("XLM").example_address.is_some()), (false, true));
        assert_eq!((find("USDC").supports_buy, find("USDC").example_address.is_some()), (false, false));
        assert!(find("BTC").supports_buy);
    }

    #[test]
    fn coins_no_swap_can_use_are_not_listed() {
        let folded = fold_near_tokens(&[
            near_token("1cs_v1:hypercore:hip1:0x6d1e7cde53ba9467b783cb7c530ce054", "hypercore", "USDC", Some("0x6d1e7cde53ba9467b783cb7c530ce054")),
            near_token("nep141:abs.omdep.near", "abs", "ETH", None),
            near_token("nep141:plasma.omft.near", "plasma", "XPL", None),
        ]);
        let chains: Vec<&str> = folded.assets.values().map(|a| a.chain.as_str()).collect();
        assert_eq!(chains, ["PLASMA"]);
    }

    #[test]
    fn quote_swap_blocks_a_checksum_typo_before_contacting_the_provider() {
        let demo = crate::ipc_tests::Demo::new();
        let state = demo.state();
        let base = reqwest::Url::parse("http://127.0.0.1:1/").unwrap();
        let _ = state.dex.clients.set(Ok(DexClients::with_near_base(base)));
        state.dex.store_cache(btc_catalog(), Some("nep141:dash.omft.near".into()));
        for (direction, role) in [(DexDirection::Buy, DexAddressRole::Refund), (DexDirection::Sell, DexAddressRole::Destination)] {
            for dry in [false, true] {
                let request = DexQuoteRequest {
                    direction,
                    dry,
                    address: Some("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb".into()),
                    ..sell_btc("0.001", false)
                };
                let err = tauri::async_runtime::block_on(quote_swap(&state, request, PREVIEW_RECEIVE_ADDRESS.to_owned(), None, None)).unwrap_err();
                assert_eq!(err.message, "That Bitcoin address has a typo. Check it and try again.");
                assert_eq!(err.data, Some(ErrorData::DexAddressRefused { role, permanent: true }));
            }
        }
        assert!(state.dex.quotes().is_empty());
    }

    #[test]
    fn provider_address_errors_allow_a_fresh_quote() {
        for (direction, role, reason) in [
            (DexDirection::Buy, DexAddressRole::Refund, "refundTo is not valid"),
            (DexDirection::Sell, DexAddressRole::Destination, "recipient is not valid"),
        ] {
            assert_eq!(explain_address_refusal(near(reason), direction, "BTC").data, Some(ErrorData::DexAddressRefused { role, permanent: false }));
        }
        for (chain, reason) in [
            ("XRP", "Internal server error"),
            ("STELLAR", "Cant withdraw to exchange on stellar"),
            ("STELLAR", "Destination address does not have a trustline for this asset."),
        ] {
            let err = explain_unpayable_destination(near(reason), chain, "USDC");
            assert_eq!(err.data, Some(ErrorData::DexAddressRefused { role: DexAddressRole::Destination, permanent: false }));
        }
    }

    #[test]
    fn a_destination_near_does_not_pay_is_explained() {
        let explain = |raw: &str, chain: &str| explain_unpayable_destination(near(raw), chain, "USDC").message;
        assert_eq!(explain("Internal server error", "XRP"), "No quote for this XRP address. It may need a destination tag, which swaps can't send.");
        assert_eq!(explain("Internal server error", "BTC"), "NEAR Intents declined the request.");
        assert_eq!(explain("Cant withdraw to exchange on stellar", "STELLAR"), "Swaps can't send to an exchange's Stellar address.");
        assert_eq!(
            explain("Destination address does not have a trustline for this asset.\n\nBlockchain: stellar:pubnet", "STELLAR"),
            "This Stellar address can't receive USDC yet. Add USDC in its wallet first.",
        );
        assert_eq!(explain("Failed to get quote", "STELLAR"), "NEAR Intents declined the request.");
    }

    #[test]
    fn provider_address_refusals_read_as_plain_text() {
        let explained = |message: &str, direction| {
            explain_address_refusal(near(message), direction, "BTC").message
        };
        assert_eq!(
            explained("refundTo is not valid", DexDirection::Buy),
            "That refund address isn't a valid Bitcoin address. Check it and try again."
        );
        let destination =
            "That destination address isn't a valid Bitcoin address. Check it and try again.";
        assert_eq!(explained("recipient is not valid", DexDirection::Sell), destination);
        assert_eq!(
            explained(
                "bad destination address: unable to parse address: MAYAName doesn't exist: \
                 bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx / address format not supported",
                DexDirection::Sell,
            ),
            destination
        );
        assert_eq!(
            explain_address_refusal(near("recipient is not valid"), DexDirection::Sell, "LTC").message,
            "That destination address isn't a valid Litecoin address. Check it and try again."
        );
        assert_eq!(
            explained("recipient is not valid", DexDirection::Buy),
            "NEAR Intents declined the request."
        );
        assert_eq!(
            explained("refundTo is not valid", DexDirection::Sell),
            "NEAR Intents declined the request."
        );
        assert_eq!(
            explained("Amount is too low for bridge", DexDirection::Buy),
            "NEAR Intents declined the request."
        );
    }

    #[test]
    fn stale_swapping_buy_order_does_not_claim_receive_after_heuristic_window() {
        let mut orders = vec![buy_order(
            "ord-stale",
            DexOrderStatus::Swapping,
            10_000,
            "0.58540811",
        )];
        let late_tx = receive_record(
            "late-unrelated",
            BUY_ADDR,
            58_540_811,
            Some(10_000 + WALLET_MATCH_HEURISTIC_MAX_SECS + 60),
            true,
            1,
        );
        let changed = reconcile_buy_orders(
            &mut orders,
            &[late_tx],
            10_000 + WALLET_MATCH_HEURISTIC_MAX_SECS + 120,
        );
        assert!(changed.is_empty());
        assert_eq!(orders[0].status, DexOrderStatus::Swapping);
    }

    const USDC_ETH: &str = "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48";

    fn near_token(
        asset_id: &str,
        blockchain: &str,
        symbol: &str,
        contract: Option<&str>,
    ) -> super::providers::NearToken {
        super::providers::NearToken {
            asset_id: asset_id.into(),
            decimals: 6,
            blockchain: blockchain.into(),
            symbol: symbol.into(),
            price: 1.0,
            contract_address: contract.map(str::to_owned),
        }
    }

    fn usdc_asset(near_asset_id: &str, symbol: &str) -> DexAsset {
        let chain = "ETH".to_owned();
        let id = format!("{chain}.USDC-{USDC_ETH}");
        DexAsset {
            id,
            symbol: symbol.into(),
            name: symbol.into(),
            chain,
            chain_name: "Ethereum".into(),
            decimals: 6,
            price_usd: 1.0,
            near_asset_id: Some(near_asset_id.into()),
            maya_asset_id: None,
            supports_buy: true,
            supports_sell: true,
            halted: false,
            example_address: None,
        }
    }

    #[test]
    fn a_token_list_symbol_cannot_take_a_canonical_asset_id() {
        let real_near = "nep245:v2_1.omni.hot.tg:1_usdc";
        let forged_near = "nep141:forged-usdc.omft.near";
        let real = near_token(real_near, "eth", "USDC", Some(USDC_ETH));
        let forged = near_token(
            forged_near,
            "eth",
            &format!("USDC-{USDC_ETH}"),
            None,
        );
        let canonical = format!("ETH.USDC-{USDC_ETH}").to_ascii_uppercase();

        for tokens in [vec![real.clone(), forged.clone()], vec![forged, real]] {
            let folded = fold_near_tokens(&tokens);
            let kept = folded.assets.get(&canonical).expect("real USDC");
            assert_eq!(kept.symbol, "USDC");
            assert_eq!(kept.near_asset_id.as_deref(), Some(real_near));
            assert!(super::known::asset_is_canonical(kept));
            let forged_row = folded
                .assets
                .values()
                .find(|asset| asset.near_asset_id.as_deref() == Some(forged_near))
                .expect("forged row still listed");
            assert_ne!(forged_row.id.to_ascii_uppercase(), canonical);
            assert!(!super::known::asset_is_canonical(forged_row));
            assert!(forged_row.symbol.contains('-'));
        }
    }

    #[test]
    fn an_unverified_row_does_not_replace_a_verified_one() {
        let verified = usdc_asset("nep245:real-usdc", "USDC");
        let forged = usdc_asset("nep141:forged-usdc.omft.near", &format!("USDC-{USDC_ETH}"));
        assert!(super::known::asset_is_canonical(&verified));
        assert!(!super::known::asset_is_canonical(&forged));
        assert_eq!(verified.id.to_ascii_uppercase(), forged.id.to_ascii_uppercase());
        assert!(!should_replace(&verified, false));
        assert!(should_replace(&forged, true));
    }

    #[test]
    fn the_same_canonical_token_still_prefers_its_nep141_row() {
        let primary = near_token("nep141:eth-usdc.omft.near", "eth", "USDC", Some(USDC_ETH));
        let secondary = near_token("nep245:eth-usdc-other", "eth", "USDC", Some(USDC_ETH));
        for tokens in [vec![primary.clone(), secondary.clone()], vec![secondary, primary]] {
            let folded = fold_near_tokens(&tokens);
            let kept = folded
                .assets
                .values()
                .find(|asset| asset.symbol == "USDC" && asset.chain == "ETH")
                .expect("USDC");
            assert_eq!(kept.near_asset_id.as_deref(), Some("nep141:eth-usdc.omft.near"));
        }
    }

    #[test]
    fn added_real_tokens_and_native_coins_are_canonical() {
        let known = super::known::is_canonical_row;
        assert!(known("TRON", "USDT", Some("TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t")));
        assert!(known(
            "BSC",
            "USDT",
            Some("0x55d398326f99059ff775485246999027b3197955"),
        ));
        assert!(known(
            "bsc",
            "usdt",
            Some("0x55D398326F99059FF775485246999027B3197955"),
        ));
        assert!(known("XLAYER", "OKB", None));
        assert!(known("MONAD", "MON", None));
        assert!(known("SCROLL", "ETH", None) && known("HOOD", "ETH", None) && known("PLASMA", "XPL", None));
        assert!(!known("PLASMA", "XPL_(DEPRECATED)", None));
        assert!(known("TON", "GRAM", None));
        assert!(known("STELLAR", "XLM", None));
        assert!(!known("STELLAR", "STELLAR", None));
        assert!(known("TON", "USDT", Some("EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs")));
        assert!(!known("TON", "USDT", Some("eqcxe6mutqjkfngfarotkot1lzbdiix1kcixrv7nw2id_sds")));
        assert!(!known("TRON", "USDT", Some("TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6u")));
        assert!(!known("TRON", "USDT", None));
        assert!(!known("XLAYER", "XLAYER", None));
        assert!(!known("MONAD", "MONAD", None));
        assert!(!known("ETH", &format!("USDC-{USDC_ETH}"), None));
    }

    fn scripted_maya_server(memos: Vec<&'static str>) -> (reqwest::Url, std::thread::JoinHandle<usize>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for memo in &memos {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                let body = serde_json::json!({
                    "expected_amount_out": "2773000",
                    "inbound_address": DEPOSIT,
                    "memo": memo,
                    "expiry": now_secs() + 600,
                    "inbound_confirmation_seconds": 60,
                    "outbound_delay_seconds": 60,
                })
                .to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).unwrap();
                socket.write_all(body.as_bytes()).unwrap();
            }
            memos.len()
        });
        (reqwest::Url::parse(&format!("http://{addr}/mayachain/")).unwrap(), server)
    }

    #[test]
    fn quote_swap_refuses_tampered_maya_memos_and_accepts_a_valid_one() {
        let wrong_dest = "=:b:bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq:2717540/1/0";
        let maya_name = "=:b:alice:2717540/1/0";
        let wrong_asset = "=:e:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0";
        let affiliate = "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0:ns:12";
        let bad_op = "+:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2717540/1/0";
        let zero_limit = "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:0/1/0";
        let low_limit = "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:2000000/1/0";
        let valid = LIMITED;

        let rejected = [wrong_dest, maya_name, wrong_asset, affiliate, bad_op, zero_limit, low_limit];
        let mut replies = rejected.to_vec();
        replies.push(valid);
        let expected_calls = replies.len();
        let (base, server) = scripted_maya_server(replies);

        let demo = crate::ipc_tests::Demo::new();
        let state = demo.state();
        let _ = state.dex.clients.set(Ok(DexClients::with_maya_base(base)));
        state.dex.store_cache(
            DexCatalog {
                assets: vec![DexAsset {
                    id: "BTC.BTC".into(),
                    symbol: "BTC".into(),
                    name: "Bitcoin".into(),
                    chain: "BTC".into(),
                    chain_name: "Bitcoin".into(),
                    decimals: 8,
                    price_usd: 90_000.0,
                    near_asset_id: None,
                    maya_asset_id: Some("BTC.BTC".into()),
                    supports_buy: false,
                    supports_sell: true,
                    halted: false,
                    example_address: Some(DEST.into()),
                }],
                dash_price_usd: 30.0,
                maya_global_halt: false,
                near_error: None,
            },
            None,
        );

        let request = || DexQuoteRequest {
            direction: DexDirection::Sell,
            asset_id: "BTC.BTC".into(),
            amount: "1.5".into(),
            exact_output: false,
            address: Some(DEST.into()),
            dry: false,
        };

        for memo in rejected {
            let err = tauri::async_runtime::block_on(quote_swap(
                &state,
                request(),
                PREVIEW_RECEIVE_ADDRESS.to_owned(),
                None,
                None,
            ))
            .expect_err(&format!("tampered memo should be refused: {memo}"));
            assert_eq!(err.message, "No swap route is currently available for this amount.");
            assert!(state.dex.quotes().is_empty(), "refused memo must not issue a sell quote: {memo}");
        }

        let ok = tauri::async_runtime::block_on(quote_swap(
            &state,
            request(),
            PREVIEW_RECEIVE_ADDRESS.to_owned(),
            None,
            None,
        ))
        .expect("valid Maya memo should succeed");
        assert_eq!(ok.provider, DexProvider::Maya);
        assert_eq!(ok.deposit_memo.as_deref(), Some(valid));
        assert_eq!(ok.min_to_amount.as_deref(), Some("0.0271754"));
        assert_eq!(state.dex.quotes().len(), 1);
        assert_eq!(server.join().unwrap(), expected_calls);
    }

    fn btc_catalog() -> DexCatalog {
        DexCatalog {
            assets: vec![DexAsset {
                id: "BTC.BTC".into(),
                symbol: "BTC".into(),
                name: "Bitcoin".into(),
                chain: "BTC".into(),
                chain_name: "Bitcoin".into(),
                decimals: 8,
                price_usd: 90_000.0,
                near_asset_id: Some("nep141:btc.omft.near".into()),
                maya_asset_id: None,
                supports_buy: true,
                supports_sell: true,
                halted: false,
                example_address: Some(DEST.into()),
            }],
            dash_price_usd: 30.0,
            maya_global_halt: false,
            near_error: None,
        }
    }

    /// Answers one NEAR Intents quote with `quote`, then quotes a swap from it.
    fn near_quote_swap(quote: serde_json::Value, request: DexQuoteRequest, dash_usd: Option<f64>) -> (Result<DexQuote, AppError>, usize) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = reqwest::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let (mut line, mut length) = (String::new(), 0);
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let body = serde_json::json!({ "quote": quote }).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let demo = crate::ipc_tests::Demo::new();
        let state = demo.state();
        let _ = state.dex.clients.set(Ok(DexClients::with_near_base(base)));
        state.dex.store_cache(btc_catalog(), Some("nep141:dash.omft.near".into()));
        let result = tauri::async_runtime::block_on(quote_swap(&state, request, PREVIEW_RECEIVE_ADDRESS.to_owned(), None, dash_usd));
        server.join().unwrap();
        let issued = state.dex.quotes().len();
        (result, issued)
    }

    fn sell_btc(amount: &str, exact_output: bool) -> DexQuoteRequest {
        DexQuoteRequest {
            direction: DexDirection::Sell,
            asset_id: "BTC.BTC".into(),
            amount: amount.into(),
            exact_output,
            address: Some(DEST.into()),
            dry: false,
        }
    }

    #[test]
    fn a_near_quote_below_the_slippage_asked_for_is_refused_and_cannot_be_paid() {
        let quote = |minimum: &str| serde_json::json!({
            "depositAddress": DEPOSIT, "amountIn": "20000000", "amountOut": "10320", "minAmountOut": minimum, "withdrawFee": "1900",
        });
        let (ok, issued) = near_quote_swap(quote("10113"), sell_btc("0.2", false), None);
        let ok = ok.expect("98% of the estimate");
        assert_eq!((ok.min_to_amount.as_deref(), ok.fee_summary.as_deref(), issued), (Some("0.00010113"), Some("0.000019 BTC"), 1));

        let (low, issued) = near_quote_swap(quote("9000"), sell_btc("0.2", false), None);
        assert_eq!((low.unwrap_err().message.as_str(), issued), ("This quote may pay much less than it shows. Refresh it, or try again later.", 0));

        let buy = DexQuoteRequest { direction: DexDirection::Buy, dry: true, ..sell_btc("0.001", false) };
        let (low, _) = near_quote_swap(serde_json::json!({ "amountOut": "100000000", "minAmountOut": "50000000" }), buy, None);
        assert_eq!(low.unwrap_err().message, "This quote may pay much less than it shows. Refresh it, or try again later.");
    }

    #[test]
    fn a_fixed_receive_quote_far_above_market_is_refused_and_cannot_be_paid() {
        let quote = |deposit: &str| serde_json::json!({
            "depositAddress": DEPOSIT, "amountIn": deposit, "amountOut": "1000000", "minAmountOut": "1000000",
        });
        // 0.01 BTC is $900: 30 DASH at the wallet's $30.
        let (fair, issued) = near_quote_swap(quote("3060000000"), sell_btc("0.01", true), Some(30.0));
        assert_eq!((fair.unwrap().from_amount.as_str(), issued), ("30.6", 1));
        let (far, issued) = near_quote_swap(quote("10000000000"), sell_btc("0.01", true), Some(30.0));
        assert_eq!(
            (far.unwrap_err().message.as_str(), issued),
            ("This quote asks for far more DASH than the amount is worth. Refresh it, or try again later.", 0),
        );
        let (unknown, issued) = near_quote_swap(quote("10000000000"), sell_btc("0.01", true), None);
        assert_eq!((unknown.unwrap().from_amount.as_str(), issued), ("100", 1));
    }
}
