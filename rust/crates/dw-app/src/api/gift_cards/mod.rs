mod account;
pub(crate) mod bitrefill;
mod bitrefill_commands;
pub(crate) mod cardsrelay;
mod cardsrelay_commands;
pub(crate) mod ctx;
mod ctx_commands;
mod legacy;
mod links;
pub(crate) mod logo;
mod payments;
mod piggy;
mod store;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dashcore::{Network, hashes::sha256};
use dw_engine::platform::ShieldedSpendKind;
use dw_engine::{
    DashNetwork, EngineError, NetworkSession, PreparedOutput, Recipient, SMALL_CHANGE, SendFailure, WalletId,
};
use dw_uri::core::handle_uri;
use dw_uri::keyio::{self, AddressKind};
use dw_vault::{CREDITS_PER_DUFF, KeyringOsStore, LockState, OsSecretStore};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use super::send::uri::{PaymentUri, UriParse, parse_plain_payment_uri};
use super::send::{self, BroadcastOutcome};
use crate::error::{AppCode, AppError, ErrorData};
use crate::ipc::commands;
use crate::settings;
use crate::state::{AppState, parse_wallet_id};
use piggy::Piggy;
use store::{Account, Change, Order, WalletScope, WalletStore};

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];
pub(super) const INVOICE_WINDOW_SECS: u64 = 120;
const TERMS_URL: &str =
    "https://piggy.cards/index.php?route=information/information&information_id=5";

pub(super) fn logo_cache_dir(data_root: &std::path::Path) -> std::path::PathBuf {
    data_root.join("gift-card-logos")
}

pub(crate) struct GiftCards {
    os: Arc<dyn OsSecretStore>,
    piggy: OnceLock<Result<Piggy, AppError>>,
    serial: tokio::sync::Mutex<()>,
    /// Each order's quote window, on the monotonic clock from when its
    /// quote was created: a wall-clock change neither extends nor reopens
    /// it within a run. A restart forgets it; a CTX order then resumes it
    /// once, for what is left of the window its stored row recorded.
    quotes: Mutex<HashMap<[u8; 32], tokio::time::Instant>>,
    /// Keys whose quote this run started or resumed: never resumed again.
    quoted: Mutex<HashSet<[u8; 32]>>,
    tokens: Mutex<HashMap<(WalletScope, String), store::AccessToken>>,
    /// Earlier builds' account and orders were moved into the wallets.
    migrated: AtomicBool,
    logos: logo::Logos,
    // --- CTX ---
    pub(super) ctx: OnceLock<Result<ctx::Ctx, AppError>>,
    pub(super) ctx_staging: OnceLock<Result<ctx::Ctx, AppError>>,
    #[cfg(test)]
    pub(super) ctx_test: OnceLock<Result<ctx::Ctx, AppError>>,
    /// Tests: saving a CTX order fails, as on a full or read-only disk.
    #[cfg(test)]
    pub(super) ctx_saves_fail: AtomicBool,
    /// Tests: the next save of a CTX order waits here, twice: once it began, and to go on.
    #[cfg(test)]
    pub(super) ctx_save_waits: Mutex<Option<std::sync::Arc<tokio::sync::Barrier>>>,
    pub(super) ctx_logos: logo::Logos,
    pub(super) ctx_staging_logos: logo::Logos,
    pub(super) ctx_serial: tokio::sync::Mutex<()>,
    pub(super) ctx_detail_slots: tokio::sync::Semaphore,
    /// Invoice keys of CTX drafts, so a prepare is checked against CTX.
    ctx_keys: Mutex<HashSet<[u8; 32]>>,
    /// Wallets whose due CTX `Payment`s are being posted: one run at a time.
    pub(super) ctx_posting: Mutex<HashSet<WalletScope>>,
    // --- Bitrefill ---
    pub(super) bitrefill: OnceLock<Result<bitrefill::Bitrefill, AppError>>,
    #[cfg(test)]
    pub(super) bitrefill_test: OnceLock<Result<bitrefill::Bitrefill, AppError>>,
    pub(super) bitrefill_logos: logo::Logos,
    pub(super) bitrefill_serial: tokio::sync::Mutex<()>,
    pub(super) bitrefill_auth_commit: tokio::sync::Mutex<()>,
    bitrefill_guest_tokens: Mutex<HashMap<WalletScope, BitrefillToken>>,
    bitrefill_catalog: Mutex<BitrefillCatalog>,
    bitrefill_keys: Mutex<HashSet<[u8; 32]>>,
    bitrefill_pending_auth: Mutex<HashMap<WalletScope, Arc<tokio::sync::watch::Sender<bool>>>>,
    bitrefill_wallet_gen: Mutex<HashMap<WalletScope, u64>>,
    // --- CardsRelay ---
    cardsrelay_staging: OnceLock<Result<cardsrelay::CardsRelay, AppError>>,
    cardsrelay_production: OnceLock<Result<cardsrelay::CardsRelay, AppError>>,
    #[cfg(test)]
    cardsrelay_test: OnceLock<Result<cardsrelay::CardsRelay, AppError>>,
    pub(super) cardsrelay_logos: logo::Logos,
    /// The web addresses in the sellers' texts, which the page may open.
    links: links::SellerLinks,
    /// What a network's CardsRelay catalogues say of each listing; its
    /// details don't repeat it.
    cardsrelay_notes: Mutex<HashMap<DashNetwork, HashMap<String, cardsrelay_commands::CatalogNotes>>>,
    pub(super) cardsrelay_serial: tokio::sync::Mutex<()>,
    /// Invoice keys of CardsRelay drafts, so a prepare is checked against CardsRelay.
    cardsrelay_keys: Mutex<HashSet<[u8; 32]>>,
    /// Invoice keys of CardsRelay orders whose shielded payment is running.
    cardsrelay_paying: Mutex<HashSet<[u8; 32]>>,
    /// Tests: the wallet's own DASH prices by currency; regtest has none.
    #[cfg(test)]
    dash_prices_test: Mutex<HashMap<&'static str, f64>>,
}

pub(super) struct CardsRelayPaying<'a> {
    cards: &'a GiftCards,
    key: [u8; 32],
}

impl Drop for CardsRelayPaying<'_> {
    fn drop(&mut self) {
        self.cards.paying().remove(&self.key);
    }
}

type BitrefillCatalog = HashMap<(WalletScope, String), bitrefill_commands::CachedCatalog>;

struct BitrefillToken {
    access: Zeroizing<String>,
    expires: tokio::time::Instant,
}

impl Default for GiftCards {
    fn default() -> Self {
        Self {
            os: Arc::new(KeyringOsStore::new()),
            piggy: OnceLock::new(),
            serial: tokio::sync::Mutex::new(()),
            quotes: Mutex::new(HashMap::new()),
            quoted: Mutex::new(HashSet::new()),
            tokens: Mutex::new(HashMap::new()),
            migrated: AtomicBool::new(false),
            logos: logo::Logos::with_names(logo::PIGGY, "names-piggy.json"),
            ctx: OnceLock::new(),
            ctx_staging: OnceLock::new(),
            #[cfg(test)]
            ctx_test: OnceLock::new(),
            #[cfg(test)]
            ctx_saves_fail: AtomicBool::new(false),
            #[cfg(test)]
            ctx_save_waits: Mutex::default(),
            ctx_logos: logo::Logos::with_names(logo::CTX, "names-ctx.json"),
            ctx_staging_logos: logo::Logos::with_names(logo::CTX, "names-ctx-staging.json"),
            ctx_serial: tokio::sync::Mutex::new(()),
            ctx_detail_slots: tokio::sync::Semaphore::new(4),
            ctx_keys: Mutex::new(HashSet::new()),
            ctx_posting: Mutex::new(HashSet::new()),
            bitrefill: OnceLock::new(),
            #[cfg(test)]
            bitrefill_test: OnceLock::new(),
            bitrefill_logos: logo::Logos::new(logo::BITREFILL),
            bitrefill_serial: tokio::sync::Mutex::new(()),
            bitrefill_auth_commit: tokio::sync::Mutex::new(()),
            bitrefill_guest_tokens: Mutex::new(HashMap::new()),
            bitrefill_catalog: Mutex::new(HashMap::new()),
            bitrefill_keys: Mutex::new(HashSet::new()),
            bitrefill_pending_auth: Mutex::new(HashMap::new()),
            bitrefill_wallet_gen: Mutex::new(HashMap::new()),
            cardsrelay_staging: OnceLock::new(),
            cardsrelay_production: OnceLock::new(),
            #[cfg(test)]
            cardsrelay_test: OnceLock::new(),
            cardsrelay_logos: logo::Logos::new(logo::CARDSRELAY),
            links: links::SellerLinks::default(),
            cardsrelay_notes: Mutex::default(),
            cardsrelay_serial: tokio::sync::Mutex::new(()),
            cardsrelay_keys: Mutex::new(HashSet::new()),
            cardsrelay_paying: Mutex::new(HashSet::new()),
            #[cfg(test)]
            dash_prices_test: Mutex::new(HashMap::new()),
        }
    }
}

impl GiftCards {
    fn quotes(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], tokio::time::Instant>> {
        self.quotes.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn start_quote(&self, key: [u8; 32]) {
        self.start_quote_for(key, INVOICE_WINDOW_SECS);
    }

    pub(super) fn start_quote_for(&self, key: [u8; 32], secs: u64) {
        self.quoted.lock().unwrap_or_else(|p| p.into_inner()).insert(key);
        let now = tokio::time::Instant::now();
        let mut quotes = self.quotes();
        quotes.retain(|_, deadline| *deadline > now);
        quotes.insert(key, now + Duration::from_secs(secs));
    }

    /// Reopens an order's quote after a restart lost it, for what is left of
    /// the window the stored order recorded, and never longer than a fresh
    /// quote's. A key this run already quoted is never reopened, so a
    /// wall-clock change cannot extend a window.
    fn resume_quote(&self, key: [u8; 32], expires_at: u64) {
        if self.quoted.lock().unwrap_or_else(|p| p.into_inner()).contains(&key) {
            return;
        }
        let left = expires_at.saturating_sub(now()).min(INVOICE_WINDOW_SECS);
        if left > 0 {
            self.start_quote_for(key, left);
        }
    }

    /// What a restart forgets: every quote window and CTX draft key.
    #[cfg(test)]
    pub(super) fn forget_run(&self) {
        self.quotes().clear();
        self.quoted.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.ctx_keys.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// The order's quote deadline while it is still open.
    fn quote_deadline(&self, key: &[u8; 32]) -> Option<tokio::time::Instant> {
        let deadline = self.quotes().get(key).copied()?;
        (tokio::time::Instant::now() < deadline).then_some(deadline)
    }

    pub(super) fn forget_quote(&self, key: &[u8; 32]) {
        self.quotes().remove(key);
    }

    fn tokens(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<(WalletScope, String), store::AccessToken>> {
        self.tokens.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn live_token(&self, scope: &WalletScope, account: &str) -> Option<Zeroizing<String>> {
        self.tokens()
            .get(&(scope.clone(), account.to_owned()))?
            .live()
    }

    fn wallet_token(&self, scope: &WalletScope) -> Option<Zeroizing<String>> {
        self.tokens()
            .iter()
            .filter(|((wallet, _), _)| wallet == scope)
            .find_map(|(_, token)| token.live())
    }

    fn keep_token(&self, scope: WalletScope, account: String, token: store::AccessToken) {
        self.tokens().insert((scope, account), token);
    }

    fn forget_tokens(&self, scope: &WalletScope) {
        self.tokens().retain(|(wallet, _), _| wallet != scope);
    }

    fn forget_account_token(&self, scope: &WalletScope, account: &str) {
        self.tokens().remove(&(scope.clone(), account.to_owned()));
    }

    fn open_quote(&self, key: &[u8; 32]) -> Result<tokio::time::Instant, AppError> {
        self.quote_deadline(key)
            .ok_or_else(|| fail("The gift card quote expired. Get a new quote before paying."))
    }

    /// The deadline a first broadcast of an invoice payment must reach the
    /// network by, refused once the quote closed; `None` for a retry of the
    /// payment already recorded, which spends nothing new.
    pub(super) fn first_dispatch_deadline(
        &self,
        key: &[u8; 32],
        recorded: Option<&str>,
    ) -> Result<Option<tokio::time::Instant>, AppError> {
        match recorded {
            Some(_) => Ok(None),
            None => self.open_quote(key).map(Some),
        }
    }

    /// Remembers a CTX draft's key, and forgets keys whose quote closed
    /// unless `in_use` says an open draft still holds them. Keys are read
    /// only to prepare an open draft, so no other key is ever needed.
    pub(super) fn mark_ctx_key(&self, key: [u8; 32], in_use: impl Fn(&[u8; 32]) -> bool) {
        let now = tokio::time::Instant::now();
        let open: HashSet<[u8; 32]> = self
            .quotes()
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(k, _)| *k)
            .collect();
        let mut keys = self.ctx_keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.retain(|k| open.contains(k) || in_use(k));
        keys.insert(key);
    }

    fn is_ctx_key(&self, key: &[u8; 32]) -> bool {
        self.ctx_keys.lock().unwrap_or_else(|p| p.into_inner()).contains(key)
    }

    pub(super) fn forget_ctx_key(&self, key: &[u8; 32]) {
        self.ctx_keys.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
    }

    pub(super) fn mark_cardsrelay_key(&self, key: [u8; 32], in_use: impl Fn(&[u8; 32]) -> bool) {
        let now = tokio::time::Instant::now();
        let open: HashSet<[u8; 32]> = self
            .quotes()
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(k, _)| *k)
            .collect();
        let mut keys = self.cardsrelay_keys.lock().unwrap_or_else(|p| p.into_inner());
        keys.retain(|k| open.contains(k) || in_use(k));
        keys.insert(key);
    }

    fn is_cardsrelay_key(&self, key: &[u8; 32]) -> bool {
        self.cardsrelay_keys.lock().unwrap_or_else(|p| p.into_inner()).contains(key)
    }

    pub(super) fn forget_cardsrelay_key(&self, key: &[u8; 32]) {
        self.cardsrelay_keys.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
    }

    fn paying(&self) -> std::sync::MutexGuard<'_, HashSet<[u8; 32]>> {
        self.cardsrelay_paying.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn cardsrelay_paying(&self, key: &[u8; 32]) -> bool {
        self.paying().contains(key)
    }

    /// Holds a CardsRelay order while its shielded payment runs; `None` when
    /// one already does.
    pub(super) fn start_cardsrelay_payment(&self, key: [u8; 32]) -> Option<CardsRelayPaying<'_>> {
        // Built only once held: dropping one lets go of the order.
        let held = self.paying().insert(key);
        held.then(|| CardsRelayPaying { cards: self, key })
    }

    pub(super) fn mark_bitrefill_key(&self, key: [u8; 32], in_use: impl Fn(&[u8; 32]) -> bool) {
        let now = tokio::time::Instant::now();
        let open: HashSet<[u8; 32]> = self
            .quotes()
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(k, _)| *k)
            .collect();
        let mut keys = self
            .bitrefill_keys
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        keys.retain(|k| open.contains(k) || in_use(k));
        keys.insert(key);
    }

    fn is_bitrefill_key(&self, key: &[u8; 32]) -> bool {
        self.bitrefill_keys
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(key)
    }

    pub(super) fn forget_bitrefill_key(&self, key: &[u8; 32]) {
        self.bitrefill_keys
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(key);
    }

    fn bitrefill_keep_guest_token(
        &self,
        scope: &WalletScope,
        access: Zeroizing<String>,
        expires_in: u64,
    ) {
        let lifetime_secs = expires_in.min(86_400).saturating_sub(30);
        let mut tokens = self
            .bitrefill_guest_tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if lifetime_secs == 0 {
            tokens.remove(scope);
            return;
        }
        tokens.insert(
            scope.clone(),
            BitrefillToken {
                access,
                expires: tokio::time::Instant::now() + Duration::from_secs(lifetime_secs),
            },
        );
    }

    fn bitrefill_live_guest_token(
        &self,
        scope: &WalletScope,
    ) -> Option<Zeroizing<String>> {
        let tokens = self
            .bitrefill_guest_tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let token = tokens.get(scope)?;
        (tokio::time::Instant::now() < token.expires).then(|| token.access.clone())
    }

    fn bitrefill_forget_guest_token(&self, scope: &WalletScope, token: Option<&str>) {
        let mut tokens = self
            .bitrefill_guest_tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if tokens
            .get(scope)
            .is_some_and(|t| token.is_none_or(|value| t.access.as_str() == value))
        {
            tokens.remove(scope);
        }
    }

    fn bitrefill_is_pending_auth_current(
        &self,
        scope: &WalletScope,
        tx: &Arc<tokio::sync::watch::Sender<bool>>,
    ) -> bool {
        let pending = self
            .bitrefill_pending_auth
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        pending.get(scope).is_some_and(|cur| Arc::ptr_eq(cur, tx)) && !*tx.borrow()
    }

    fn bitrefill_set_pending_auth(
        &self,
        scope: &WalletScope,
        tx: Arc<tokio::sync::watch::Sender<bool>>,
    ) {
        let mut pending = self
            .bitrefill_pending_auth
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(prev) = pending.insert(scope.clone(), tx) {
            let _ = prev.send(true);
        }
    }

    fn bitrefill_clear_pending_auth(
        &self,
        scope: &WalletScope,
        tx: &Arc<tokio::sync::watch::Sender<bool>>,
    ) {
        let mut pending = self
            .bitrefill_pending_auth
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if pending.get(scope).is_some_and(|cur| Arc::ptr_eq(cur, tx)) {
            pending.remove(scope);
        }
    }

    fn bitrefill_wallet_generation(&self, scope: &WalletScope) -> u64 {
        self.bitrefill_wallet_gen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(scope)
            .copied()
            .unwrap_or(0)
    }

    fn bitrefill_catalog(&self) -> std::sync::MutexGuard<'_, BitrefillCatalog> {
        self.bitrefill_catalog.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn forget_bitrefill_catalog(&self, scope: &WalletScope) {
        self.bitrefill_catalog().retain(|(cached, _), _| cached != scope);
    }

    pub(crate) async fn forget_wallet(&self, network: &DashNetwork, wallet: WalletId) {
        let _commit = self.bitrefill_auth_commit.lock().await;
        {
            let mut gens = self
                .bitrefill_wallet_gen
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let entry = gens.entry((network.clone(), wallet)).or_insert(0);
            *entry = entry.wrapping_add(1);
        }
        let scope = (network.clone(), wallet);
        self.bitrefill_cancel_pending_auth(&scope);
        self.bitrefill_forget_guest_token(&scope, None);
        self.forget_bitrefill_catalog(&scope);
        self.forget_tokens(&scope);
    }

    fn bitrefill_cancel_pending_auth(&self, scope: &WalletScope) {
        if let Some(tx) = self
            .bitrefill_pending_auth
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(scope)
        {
            let _ = tx.send(true);
        }
    }

    pub(crate) async fn cancel_all_bitrefill_sign_ins(&self) {
        let _commit = self.bitrefill_auth_commit.lock().await;
        self.cancel_pending_auth();
    }

    fn cancel_pending_auth(&self) {
        let drained: Vec<_> = self
            .bitrefill_pending_auth
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .map(|(_, tx)| tx)
            .collect();
        for tx in drained {
            let _ = tx.send(true);
        }
    }
    pub(crate) fn network_closed(&self) {
        self.cancel_pending_auth();
        self.tokens().clear();
        self.bitrefill_catalog().clear();
        self.quotes().clear();
        self.ctx_keys.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.bitrefill_keys.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.cardsrelay_keys.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.bitrefill_guest_tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
}

/// What a PiggyCards account was set up with: the email alone, as in the
/// mobile wallets. Earlier builds also stored a name and US state; those are
/// ignored.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct GiftSignup {
    email: String,
}

impl GiftSignup {
    fn new(email: &str) -> Result<Self, AppError> {
        let email = email.trim();
        if email.len() > 254
            || email.chars().any(|c| c.is_whitespace() || c.is_control())
            || !email
                .split_once('@')
                .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'))
        {
            return Err(fail("Enter a valid email address."));
        }
        Ok(Self { email: email.to_owned() })
    }
}

#[derive(Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GiftAccount {
    SignedOut,
    CodeSent {
        email: String,
    },
    CanSignIn {
        email: String,
        #[serde(rename = "autoResume")]
        #[ts(rename = "autoResume")]
        auto_resume: bool,
    },
    SignedIn {
        email: String,
    },
}

/// A PiggyCards account stored for the wallet; `id` names it for
/// `giftCardSignIn`.
#[derive(Serialize, TS)]
pub struct GiftStoredAccount {
    id: String,
    email: String,
    active: bool,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftBrand {
    id: String,
    name: String,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftBrandSummary {
    pub brand_id: String,
    pub discount_bps: i32,
    pub has_fixed: bool,
    pub has_range: bool,
    pub min_cents: Option<u32>,
    pub max_cents: Option<u32>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftCardProduct {
    id: u32,
    name: String,
    values: Vec<u32>,
    min: Option<u32>,
    max: Option<u32>,
    /// The most cards of one value an order may ask for now.
    max_quantity: u32,
    discount_bps: i32,
    instant_delivery: bool,
}

impl GiftCardProduct {
    fn allows(&self, cents: u32) -> bool {
        match self.min.zip(self.max) {
            Some((min, max)) => (min..=max).contains(&cents),
            None => self.values.contains(&cents),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftInvoice {
    address: String,
    duffs: u64,
}

impl GiftInvoice {
    pub(super) fn address(&self) -> &str {
        &self.address
    }

    pub(super) fn duffs(&self) -> u64 {
        self.duffs
    }

    fn parse(uri: &str, network: Network) -> Result<Self, AppError> {
        Self::parse_with(uri, |uri| {
            let recipient = handle_uri(uri, network).ok()?;
            Some((recipient.address, u64::try_from(recipient.amount).ok()?))
        })
    }

    /// An invoice to a Shielded address. It names no memo: the payment
    /// carries none.
    fn parse_shielded(uri: &str, network: Network) -> Result<Self, AppError> {
        Self::parse_with(uri, |uri| {
            let UriParse::Accepted { uri: PaymentUri { address, amount, memo: None, .. } } =
                parse_plain_payment_uri(network, uri).ok()?
            else {
                return None;
            };
            matches!(keyio::classify_address(&address, network), AddressKind::Shielded(_))
                .then_some((address, amount?))
        })
    }

    fn parse_with(uri: &str, read: impl FnOnce(&str) -> Option<(String, u64)>) -> Result<Self, AppError> {
        let invalid = || fail("The provider did not return a valid DASH payment invoice.");
        let uri = uri.trim();
        let after_scheme = uri
            .get(..5)
            .filter(|p| p.eq_ignore_ascii_case("dash:"))
            .map(|_| &uri[5..])
            .ok_or_else(invalid)?;
        let (_, query) = after_scheme.split_once('?').ok_or_else(invalid)?;
        if uri.contains('#') {
            return Err(invalid());
        }
        let mut amount_seen = false;
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || matches!(key, "r" | "req-r")
            {
                return Err(invalid());
            }
            if matches!(key, "amount" | "req-amount") {
                let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
                if amount_seen
                    || whole.is_empty()
                    || fraction.len() > 8
                    || !whole
                        .bytes()
                        .chain(fraction.bytes())
                        .all(|b| b.is_ascii_digit())
                {
                    return Err(invalid());
                }
                amount_seen = true;
            }
        }
        let (address, duffs) = read(uri)
            .filter(|&(_, duffs)| amount_seen && duffs > 0)
            .ok_or_else(invalid)?;
        Ok(Self { address, duffs })
    }

    fn verify(&self, outputs: &[PreparedOutput]) -> Result<(), AppError> {
        let external = |out: &PreparedOutput| !out.is_mine;
        let mut recipients = outputs.iter().filter(|out| external(out));
        if !recipients.next().is_some_and(|out| {
            !out.is_change
                && out.address.as_deref() == Some(&self.address)
                && out.amount == self.duffs
        }) || recipients.next().is_some()
            || outputs.iter().any(|out| out.is_mine && !out.is_change)
        {
            return Err(fail("The payment differs from the gift card invoice."));
        }
        Ok(())
    }
}

/// A company gift cards are bought from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum GiftCardSeller {
    Piggy,
    Ctx,
    Bitrefill,
    Cardsrelay,
}

/// A payment of the wallet that bought a gift card.
#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftCardPayment {
    /// The payment's Core txid; for a card paid straight from Shielded, that
    /// send's Platform transition, which no row of Activity goes by.
    pub txid: String,
    pub seller: GiftCardSeller,
    pub order_id: String,
    pub merchant_name: String,
    /// What the order's cards are worth together, in hundredths of `currency`.
    pub minor: Option<u32>,
    pub currency: String,
    /// How many cards of the same value it paid for.
    pub cards: u32,
    /// The merchant's logo as a PNG `data:` URL, when this computer has it.
    pub logo: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftOrder {
    id: String,
    name: String,
    /// What the order's cards are worth together.
    cents: u32,
    /// How many cards of the same value it asks for.
    #[serde(default = "one")]
    quantity: u32,
    expires_at: u64,
    invoice: Option<GiftInvoice>,
    txid: Option<String>,
    #[serde(default)]
    payment_unknown: bool,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum GiftOrderStatus {
    AwaitingPayment,
    Processing,
    Complete,
    Cancelled,
    Unknown,
}

impl From<&str> for GiftOrderStatus {
    fn from(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "payment pending" => Self::AwaitingPayment,
            "paid" | "processing" => Self::Processing,
            "complete" | "completed" => Self::Complete,
            "cancelled" | "canceled" => Self::Cancelled,
            _ => Self::Unknown,
        }
    }
}

#[derive(Serialize, TS)]
pub struct GiftCardSecret {
    name: String,
    code: Option<String>,
    pin: Option<String>,
    #[serde(rename = "claimHost")]
    claim_host: Option<String>,
    /// What a cashier scans, when the provider gives it.
    barcode: Option<GiftBarcode>,
    /// Other values the provider sent with the card, labelled.
    extras: Vec<GiftCardField>,
}

/// A labelled value a provider sent with a delivered card that has no field
/// of its own, shown rather than dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct GiftCardField {
    pub label: String,
    pub value: String,
}

/// A barcode symbology a provider names for a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum BarcodeFormat {
    Code128,
    Code39,
    Code93,
    Qr,
    Pdf417,
    Aztec,
    /// A symbology this app cannot draw: its content is still shown.
    Other,
}

/// A card's barcode: the renderer draws it from the content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftBarcode {
    format: BarcodeFormat,
    content: String,
}

/// A barcode field a provider may send as a string, a number or something
/// else: anything but a string or number reads as absent, so an unexpected
/// shape never fails the order response it rides on.
pub(super) fn lenient_barcode_field<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    Ok(val.and_then(|v| match v {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) if n.is_u64() || n.is_i64() => Some(n.to_string()),
        _ => None,
    }))
}

impl GiftBarcode {
    /// A provider's barcode type (`code128`, `code-128`, `qr`…) and content;
    /// a type this app does not know still carries the content.
    pub(crate) fn new(kind: &str, content: &str) -> Option<Self> {
        let kind: String = kind.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let format = match kind.as_str() {
            "code128" => BarcodeFormat::Code128,
            "code39" => BarcodeFormat::Code39,
            "code93" => BarcodeFormat::Code93,
            "qr" | "qrcode" => BarcodeFormat::Qr,
            "pdf417" => BarcodeFormat::Pdf417,
            "aztec" => BarcodeFormat::Aztec,
            _ => BarcodeFormat::Other,
        };
        let content = content.trim();
        if content.is_empty() || content.chars().count() > 512 || content.chars().any(char::is_control) {
            return None;
        }
        Some(Self { format, content: content.to_owned() })
    }

    /// PiggyCards' barcode link names its type and the card number:
    /// `https://piggy.cards/index.php?route=tool/barcode&type=code-128&text=…`.
    /// Read, never fetched.
    pub(crate) fn from_piggy_link(link: &str) -> Option<Self> {
        let url = reqwest::Url::parse(link.trim()).ok()?;
        if url.scheme() != "https" || url.host_str() != Some("piggy.cards") {
            return None;
        }
        let query: HashMap<_, _> = url.query_pairs().collect();
        if query.get("route").map(|r| r.as_ref()) != Some("tool/barcode") {
            return None;
        }
        let text: String = query.get("text")?.chars().filter(|c| *c != ' ' && *c != '-').collect();
        Self::new(query.get("type")?, &text)
    }
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GiftOrderDetails {
    order: GiftOrder,
    invoice_verifiable: bool,
    status: GiftOrderStatus,
    cards: Vec<GiftCardSecret>,
}

// --- CTX types ---

#[derive(Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CtxAccount {
    SignedOut,
    CanSignIn { email: String },
    SignedIn { email: String },
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CtxMerchant {
    pub id: String,
    pub name: String,
    pub values: Vec<u32>,
    pub min: Option<u32>,
    pub max: Option<u32>,
    pub whole_dollars_only: bool,
    pub discount_bps: u32,
    pub has_logo: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CtxOrder {
    pub(crate) id: String,
    pub(crate) merchant_name: String,
    #[serde(default)]
    pub(crate) cents: Option<u32>,
    pub(crate) status: CtxOrderStatus,
    pub(crate) invoice: Option<GiftInvoice>,
    /// What CTX asks for through a payment request (BIP70) instead of
    /// `invoice`: paid only as the request it fetches says, for exactly
    /// this amount.
    #[serde(default)]
    pub(crate) request: Option<CtxPaymentRequest>,
    pub(crate) txid: Option<String>,
    #[serde(default)]
    pub(crate) payment_unknown: bool,
    pub(crate) created_at: u64,
    #[serde(default)]
    pub(crate) expires_at: u64,
}

/// A CTX order's payment request: the amount the order asks for and the
/// host serving the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CtxPaymentRequest {
    pub(crate) duffs: u64,
    pub(crate) host: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CtxOrderStatus {
    Unpaid,
    Paid,
    Fulfilled,
    Rejected,
    Unknown,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CtxOrderDetails {
    order: CtxOrder,
    invoice_verifiable: bool,
    /// CTX fulfilled or rejected the order; an expired one may still
    /// receive a late payment.
    finished: bool,
    card_number: Option<String>,
    card_pin: Option<String>,
    redeem_url: Option<String>,
    /// What a cashier scans, once fulfilled and when CTX gives it.
    barcode: Option<GiftBarcode>,
    /// Other values CTX sent with the fulfilled card, labelled.
    extras: Vec<GiftCardField>,
    /// Why an unpaid order inside its quote window has no pay step, read
    /// from CTX's answer just now.
    invoice_problem: Option<CtxInvoiceProblem>,
    /// The payment was sent but CTX was never told and still shows the
    /// order unpaid, after every try.
    payment_unacknowledged: bool,
}

/// When the wallet's CTX `Payment`s should be posted again.
#[derive(Debug, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CtxPaymentRetry {
    /// Due ones whose order was read from CTX this run (and posted when
    /// still unpaid there).
    handled: u32,
    /// UNIX seconds when the next kept `Payment` is due; none when none is
    /// left to post (or no CTX sign-in to read its order with).
    next_at: Option<u64>,
    /// A due `Payment` could not be handled now (CTX out of reach, or one
    /// still due after this run): try again later.
    failed: bool,
}

impl CtxPaymentRetry {
    pub(super) fn new(handled: u32, next_at: Option<u64>, failed: bool) -> Self {
        Self { handled, next_at, failed }
    }
}

/// What CTX's latest answer for an unpaid order lacked for the wallet to pay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CtxInvoiceProblem {
    /// No Dash payment URL in the answer.
    NoInvoice,
    /// A Dash payment URL for another address or amount than the one shown.
    Changed,
    /// A payment URL this wallet does not pay.
    Unreadable,
}

// --- Bitrefill types ---

#[derive(Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BitrefillAccount {
    Guest {
        #[serde(rename = "guestEmail")]
        guest_email: Option<String>,
    },
    CanSignIn {
        #[serde(rename = "guestEmail")]
        guest_email: Option<String>,
    },
    SignedIn {
        #[serde(rename = "guestEmail")]
        guest_email: Option<String>,
    },
}

#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillMerchant {
    pub id: String,
    pub name: String,
    pub country: String,
    pub currency: String,
    pub in_stock: bool,
}

#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillPackage {
    pub package_value: String,
    pub face_minor: u32,
    pub payment_minor: Option<u32>,
}

#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillMerchantDetails {
    pub id: String,
    pub name: String,
    pub country: String,
    pub currency: String,
    pub in_stock: bool,
    pub supports_dash: bool,
    pub packages: Vec<BitrefillPackage>,
    pub min_minor: Option<u32>,
    pub max_minor: Option<u32>,
    pub step_minor: Option<u32>,
    pub instructions: Option<String>,
    /// The web addresses in `instructions`, as written there: `gift_card_open_link` opens one.
    pub links: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillOrder {
    pub id: String,
    pub merchant_id: String,
    pub merchant_name: String,
    pub currency: String,
    pub face_minor: u32,
    #[serde(default)]
    pub payment_minor: Option<u32>,
    pub status: BitrefillOrderStatus,
    pub invoice: Option<GiftInvoice>,
    pub txid: Option<String>,
    /// True when the wallet could not read whether this order already has a recorded payment.
    #[serde(default)]
    pub payment_unknown: bool,
    /// The country the card works in; `None` when Bitrefill didn't say, or
    /// for an order an earlier version kept.
    #[serde(default)]
    pub country: Option<String>,
    pub created_at: u64,
    #[serde(default)]
    pub expires_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum BitrefillOrderStatus {
    Unpaid,
    Processing,
    Complete,
    Failed,
    Unknown,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillCardSecret {
    pub code: Option<String>,
    pub pin: Option<String>,
    pub claim_host: Option<String>,
    pub instructions: Option<String>,
    /// The web addresses in `instructions`, as written there: `gift_card_open_link` opens one.
    pub links: Vec<String>,
    /// What a cashier scans, when Bitrefill gives it.
    pub barcode: Option<GiftBarcode>,
    /// The card's expiry as Bitrefill wrote it.
    pub expires: Option<String>,
    /// Every other value Bitrefill sent with the card, labelled.
    pub extras: Vec<GiftCardField>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillOrderDetails {
    pub order: BitrefillOrder,
    /// True only when the fresh provider read confirmed the stored invoice matches
    /// the same verification rule `bitrefill_check_before_prepare` enforces.
    pub invoice_verifiable: bool,
    /// True only when Bitrefill reports a terminal state (not `"expired"`), so a
    /// paid order is kept until delivered or refunded/cancelled.
    pub finished: bool,
    pub cards: Vec<BitrefillCardSecret>,
}

#[derive(Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BitrefillPurchase {
    pub merchant_id: String,
    pub merchant_name: String,
    pub currency: String,
    pub package_value: String,
    pub face_minor: u32,
    pub payment_minor: Option<u32>,
    pub email: Option<String>,
    #[serde(default)]
    pub guest: bool,
}

// --- CardsRelay types ---

#[derive(Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CardsRelayAccount {
    SignedOut,
    CanSignIn { email: String },
    SignedIn { email: String },
}

/// What a CardsRelay listing saves on the amounts from `min` to `max`, both
/// included, in hundredths of the card's currency; negative above face value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelaySaving {
    pub min: u32,
    pub max: u32,
    pub discount_bps: i32,
}

/// One CardsRelay listing. The catalogue gives no amounts: `values`, `min`,
/// `max` and `savings` come with a merchant's details. `discount_bps` is the
/// lowest saving of its amounts, negative for a card sold above face value.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelayMerchant {
    pub id: String,
    pub name: String,
    /// The currency of its amounts; empty in a merchant's details when the
    /// catalogue wasn't read.
    pub currency: String,
    pub values: Vec<u32>,
    pub min: Option<u32>,
    pub max: Option<u32>,
    pub whole_dollars_only: bool,
    pub discount_bps: i32,
    /// Each amount's own saving, smallest amounts first: every value's, or
    /// the whole range's in parts that don't overlap.
    pub savings: Vec<CardsRelaySaving>,
    pub has_logo: bool,
    /// The card is issued a little after payment, not at once.
    pub delayed: bool,
    pub range: bool,
    /// An order for it can ask to be paid from Shielded.
    pub shielded: bool,
    /// The countries the card works in, as two-letter codes; `GLOBAL` for
    /// any. Empty when CardsRelay doesn't say.
    pub countries: Vec<String>,
    /// The card's terms, or the address of a page with them; only with a
    /// merchant's details, as `instructions`.
    pub terms: Option<String>,
    /// How to redeem the card, or the address of a page that says.
    pub instructions: Option<String>,
    /// The web addresses in those texts, as written there: `gift_card_open_link` opens one.
    pub links: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CardsRelayOrderStatus {
    Unpaid,
    Paid,
    Fulfilled,
    Rejected,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CardsRelayOrderReason {
    QuoteExpired,
    Underpaid,
    Cancelled,
    RefundPending,
    Refunded,
    Other,
}

/// How a CardsRelay order is paid: a Core transaction, or a Shielded send.
/// Fixed when the order is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CardsRelayNetwork {
    #[default]
    Core,
    Shielded,
}

impl CardsRelayNetwork {
    fn name(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Shielded => "shielded",
        }
    }

    fn invoice(self, uri: &str, network: Network) -> Result<GiftInvoice, AppError> {
        match self {
            Self::Core => GiftInvoice::parse(uri, network),
            Self::Shielded => GiftInvoice::parse_shielded(uri, network),
        }
    }
}

fn one() -> u32 {
    1
}

fn usd() -> String {
    cardsrelay::USD.to_owned()
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelayOrder {
    pub(crate) id: String,
    pub(crate) merchant_id: String,
    pub(crate) merchant_name: String,
    /// The card's face value, in hundredths of `currency`.
    pub(crate) cents: u32,
    #[serde(default = "usd")]
    pub(crate) currency: String,
    /// What CardsRelay charges for it, in the card's currency.
    pub(crate) payment_cents: Option<u32>,
    pub(crate) discount_bps: Option<i32>,
    pub(crate) status: CardsRelayOrderStatus,
    pub(crate) reason: Option<CardsRelayOrderReason>,
    #[serde(default)]
    pub(crate) network: CardsRelayNetwork,
    pub(crate) invoice: Option<GiftInvoice>,
    /// The payment: a Core txid, or a Shielded send's Platform transition.
    pub(crate) txid: Option<String>,
    #[serde(default)]
    pub(crate) payment_unknown: bool,
    /// Where CardsRelay sends any refund of this order.
    pub(crate) refund_address: Option<String>,
    /// The country the card works in, or `GLOBAL` for any; `None` when
    /// CardsRelay didn't say.
    #[serde(default)]
    pub(crate) country: Option<String>,
    pub(crate) created_at: u64,
    #[serde(default)]
    pub(crate) expires_at: u64,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelayCard {
    pub number: Option<String>,
    pub pin: Option<String>,
    /// The host of the card's HTTPS redemption page.
    pub redeem_host: Option<String>,
    /// The code to enter on the redemption page.
    pub redeem_challenge: Option<String>,
    pub barcode_value: Option<String>,
    /// How to draw `barcode_value`; `None` shows it as text.
    pub barcode_format: Option<String>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelayRefund {
    /// CardsRelay has sent it; until then it is due.
    pub sent: bool,
    pub txid: Option<String>,
    pub duffs: Option<u64>,
    pub address: Option<String>,
    /// For a partial refund, how many of the cards ordered it covers.
    pub cards: Option<u32>,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CardsRelayOrderDetails {
    pub order: CardsRelayOrder,
    pub invoice_verifiable: bool,
    /// CardsRelay now asks more than the card may cost, or DASH worth far
    /// more: not payable.
    pub price_changed: bool,
    /// The order may go from the wallet: its cards are issued and any refund
    /// sent, or it expired or was cancelled a week ago. An underpaid order,
    /// a refund due or an unknown reason keeps it.
    pub finished: bool,
    pub cards: Vec<CardsRelayCard>,
    pub refund: Option<CardsRelayRefund>,
    pub partial_refund: Option<CardsRelayRefund>,
}

/// `cents` as a decimal string with two places.
fn cents_text(cents: u32) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn fail(message: &'static str) -> AppError {
    AppError::invalid_argument(message)
}

/// A company's refusal: `message` is the app's sentence, `said` the
/// company's own, kept apart so nothing takes it for the app's.
fn declined(message: &'static str, said: Option<String>) -> AppError {
    let mut error = fail(message);
    error.data = said.map(|reason| ErrorData::Reason { reason });
    error
}

/// What a company says of its refusal, for the app to quote; `None` when it
/// is nothing a person can use: a code, an HTTP or server phrase, raw data
/// or anything that looks like a token, a card code or an email address.
fn company_words(raw: &str) -> Option<String> {
    const MAX_CHARS: usize = 160;
    // A company's answer may be megabytes long.
    const MAX_READ: usize = 4_000;
    const NOTHING: [&str; 5] = ["", "internal", "internal server", "unknown", "failed"];
    let spaced: String = raw.chars().take(MAX_READ).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one_line = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    // The app sets it in quotation marks, which it must not close.
    let plain = dw_uri::text::strip_display_controls(&one_line, None)?
        .replace(['"', '“', '”', '„', '«', '»', '「', '」', '『', '』'], "'");
    let words: Vec<&str> = plain.split(' ').map(|w| w.trim_matches(|c: char| c.is_ascii_punctuation())).collect();

    let coded = |w: &str| {
        let (letter, digit) = (|c: char| c.is_ascii_alphabetic(), |c: char| c.is_ascii_digit());
        w.len() > 40
            || w.contains(['@', '_'])
            || (w.len() > 11 && w.contains(letter) && w.contains(digit))
            || (w.len() > 11 && w.contains(letter) && !w.contains(|c: char| c.is_ascii_lowercase()))
            || w.matches('.').count() > 2
    };
    let tag = plain.split('<').skip(1).any(|rest| rest.starts_with(|c: char| c.is_alphabetic() || c == '/' || c == '!'));
    // A link, or a bare host name, would read as a place to pay.
    let host = |w: &str| {
        let labels: Vec<&str> = w.split(['/', ':', '?', '#']).next().unwrap_or_default().split('.').collect();
        labels.len() > 1
            && labels.iter().all(|label| !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || c == '-'))
            && labels.last().is_some_and(|top| top.chars().count() > 1 && top.chars().all(char::is_alphabetic))
    };
    // Each run of ASCII by itself: text in another script may touch it.
    let runs = plain
        .split(|c: char| !c.is_ascii() || c == ' ')
        .map(|run| run.trim_matches(|c: char| c.is_ascii_punctuation()));
    let raw_data = tag
        || plain.contains("://")
        || plain.contains(['{', '}', '|', '\\', '`'])
        || plain.starts_with('[')
        || words.iter().any(|w| w.to_lowercase().starts_with("www.") || host(w))
        || runs.clone().any(|run| coded(run) || host(run));

    let lower = plain.to_lowercase();
    let not_letter = |c: char| !c.is_alphabetic();
    let bare = ["mcp", "error", "http", "error"].iter().fold(lower.trim_matches(not_letter), |text, name| {
        text.strip_prefix(name).unwrap_or(text).trim_matches(not_letter)
    });
    let bare = bare.strip_suffix("error").unwrap_or(bare).trim_matches(not_letter);
    let server = NOTHING.contains(&bare)
        || lower.starts_with("mcp ")
        || lower.contains("status code")
        || (400..600)
            .filter_map(|code| reqwest::StatusCode::from_u16(code).ok()?.canonical_reason())
            .any(|phrase| bare == phrase.to_lowercase());

    let word = |w: &&&str| w.chars().count() > 1 && w.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-');
    // "Expired", "Minimum: 5": one word, written as a sentence begins. "ErrExpired" is a code.
    let sentence = |w: &&str| {
        let mut letters = w.chars();
        letters.next().is_some_and(char::is_uppercase) && letters.clone().count() > 3 && letters.all(char::is_lowercase)
    };
    // Scripts without spaces make one long word.
    let unspaced = plain.chars().filter(|c| !c.is_ascii() && c.is_alphabetic()).count() > 3;
    if raw_data || server || !(unspaced || words.iter().filter(word).count() > 1 || words.iter().any(sentence)) {
        return None;
    }
    if plain.chars().count() <= MAX_CHARS {
        return Some(plain);
    }
    let cut: String = plain.chars().take(MAX_CHARS).collect();
    let end = cut.rfind(' ').filter(|end| *end > cut.len() / 2).unwrap_or(cut.len());
    Some(format!("{}…", cut[..end].trim_end_matches(|c: char| c.is_ascii_punctuation() || c == ' ')))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn check_session(state: &AppState, session: &NetworkSession) -> Result<(), AppError> {
    if session.is_open() {
        return Ok(());
    }
    if state
        .session_now()
        .is_some_and(|active| active.network() != session.network())
    {
        return Err(fail("The wallet network changed."));
    }
    Err(crate::error::AppError::from(
        dw_engine::EngineError::NetworkNotOpen(session.network().dir_name()),
    ))
}

fn check_active(state: &AppState, session: &Arc<NetworkSession>) -> Result<(), AppError> {
    check_session(state, session)?;
    if !settings::read(&state.data_root)
        .gift_cards_networks
        .iter()
        .any(|n| n == "mainnet")
    {
        return Err(fail("Enable experimental PiggyCards gift cards in Settings first."));
    }
    if !matches!(
        session.vault().status().state,
        LockState::Unlocked | LockState::Unencrypted
    ) {
        return Err(fail("Unlock the wallet to use gift cards."));
    }
    Ok(())
}

/// The system time zones of the regions the mobile wallets exclude from
/// PiggyCards (iOS `GeoRestrictionService`: Russia and Cuba).
const RESTRICTED_ZONES: &[&str] = &[
    "Europe/Moscow", "Europe/Kaliningrad", "Europe/Samara", "Europe/Volgograd",
    "Europe/Saratov", "Europe/Ulyanovsk", "Europe/Astrakhan", "Europe/Kirov",
    "Asia/Yekaterinburg", "Asia/Omsk", "Asia/Novosibirsk", "Asia/Barnaul", "Asia/Tomsk",
    "Asia/Novokuznetsk", "Asia/Krasnoyarsk", "Asia/Irkutsk", "Asia/Chita", "Asia/Yakutsk",
    "Asia/Khandyga", "Asia/Vladivostok", "Asia/Ust-Nera", "Asia/Magadan", "Asia/Sakhalin",
    "Asia/Srednekolymsk", "Asia/Kamchatka", "Asia/Anadyr", "W-SU", "America/Havana", "Cuba",
];

fn check_region(zone: &str) -> Result<(), AppError> {
    if RESTRICTED_ZONES.contains(&zone) {
        return Err(fail("PiggyCards gift cards are not available in your region."));
    }
    Ok(())
}

async fn active(state: &AppState) -> Result<(Arc<NetworkSession>, u64), AppError> {
    let (session, epoch) = state.session_and_epoch().await?;
    if !matches!(session.network(), DashNetwork::Mainnet) {
        return Err(fail("PiggyCards purchases are available on mainnet only."));
    }
    check_region(&iana_time_zone::get_timezone().unwrap_or_default())?;
    check_active(state, &session)?;
    Ok((session, epoch))
}

struct Context<'a> {
    _guard: tokio::sync::MutexGuard<'a, ()>,
    session: Arc<NetworkSession>,
    epoch: u64,
    store: WalletStore,
    cards: &'a GiftCards,
    piggy: &'a Piggy,
}

impl<'a> Context<'a> {
    async fn open(state: &'a AppState, wallet_id: &str) -> Result<Self, AppError> {
        Self::open_wallet(state, parse_wallet_id(wallet_id)?).await
    }

    async fn open_wallet(state: &'a AppState, wallet: WalletId) -> Result<Self, AppError> {
        let cards = &state.gift_cards;
        let guard = cards.serial.lock().await;
        let (session, epoch) = active(state).await?;
        if session.wallet_info(&wallet).is_err() || !session.vault().has_wallet_secret(&wallet.0) {
            return Err(fail("Choose a wallet that can send DASH to buy a gift card."));
        }
        let piggy = cards
            .piggy
            .get_or_init(Piggy::new)
            .as_ref()
            .map_err(Clone::clone)?;
        if !cards.migrated.load(Ordering::Acquire) {
            match legacy::migrate(&state.data_root, &cards.os, &session).await {
                Ok(done) => cards.migrated.store(done, Ordering::Release),
                // The old copies stay; the next open tries again.
                Err(_) => tracing::warn!("moving earlier gift card data into the wallets failed"),
            }
        }
        Ok(Self {
            _guard: guard,
            store: WalletStore::new(Arc::clone(&session), wallet),
            session,
            epoch,
            cards,
            piggy,
        })
    }

    /// The order, its account and an access token for that account.
    async fn order(&self, id: &str) -> Result<(Order, Account), AppError> {
        let book = self.store.read().await?;
        let order = book.order(id)?.clone();
        let account = book
            .account(&order.account)
            .ok_or_else(|| fail("The PiggyCards account of this order is unavailable."))?
            .clone();
        Ok((order, account))
    }

    async fn provider_order(&self, id: &str, account: &Account) -> Result<piggy::OrderData, AppError> {
        let piggy = self.piggy;
        self.request_for_account(account, |access| async move { piggy.order(id, &access).await }).await
    }

    async fn revalidate(&self, order: &GiftOrder, account: &Account) -> Result<GiftInvoice, AppError> {
        let invoice = order.known_invoice()?;
        self.provider_order(&order.id, account).await?.verify_quote(invoice)?;
        Ok(invoice.clone())
    }

    /// The invoice to sign: still what PiggyCards asks, and not worth far
    /// more than the card.
    async fn invoice_to_sign(&self, state: &AppState, order: &GiftOrder, account: &Account) -> Result<GiftInvoice, AppError> {
        let invoice = self.revalidate(order, account).await?;
        check_worth(state, "PiggyCards", invoice.duffs, order.cents, "USD").await?;
        if pays_for_fewer(state, invoice.duffs, order.cents, order.quantity).await {
            return Err(fail("PiggyCards returned an order that differs from the one asked for."));
        }
        Ok(invoice)
    }

    /// The order as the renderer sees it: a quote this process did not
    /// start, or one past its window, shows as expired.
    fn shown(&self, order: &Order) -> GiftOrder {
        let mut view = order.view.clone();
        if self.cards.quote_deadline(&order.key()).is_none() {
            view.expires_at = 0;
        }
        view
    }

    /// The wallet's orders, each with the payment recorded for it.
    async fn listed(&self) -> Result<Vec<GiftOrder>, AppError> {
        let book = self.store.read().await?;
        let keys: Vec<[u8; 32]> = book
            .orders
            .iter()
            .filter(|o| o.view.txid.is_none())
            .map(Order::key)
            .collect();
        let payments = self.session.invoice_payments(&keys).await;
        let mut orders = Vec::with_capacity(book.orders.len());
        for order in &book.orders {
            let mut view = self.shown(order);
            if view.txid.is_none() {
                match &payments {
                    Ok(map) => {
                        if let Some(txid) = map.get(&order.key()) {
                            view.txid = Some(txid.clone());
                        }
                    }
                    Err(_) => {
                        view.payment_unknown = true;
                    }
                }
            }
            orders.push(view);
        }
        Ok(orders)
    }

    /// Orders `quantity` cards of `cents` each and records the order.
    async fn create_order(
        &self,
        state: &AppState,
        brand: &str,
        product_id: u32,
        cents: u32,
        quantity: u32,
    ) -> Result<GiftOrder, AppError> {
        let (account, _) = self.active_session().await?;
        let piggy = self.piggy;
        let product = self.request_for_account(&account, |access| async move { piggy.products(brand, &access).await }).await?.into_iter()
            .find(|p| p.id == product_id && p.allows(cents))
            .ok_or_else(|| fail("This gift card value is unavailable."))?;
        if !(1..=product.max_quantity).contains(&quantity) {
            return Err(fail("PiggyCards does not have that many of this card. Choose fewer."));
        }
        let total = cents.saturating_mul(quantity);
        if total > piggy::MAX_ORDER_CENTS {
            return Err(fail("PiggyCards sells up to $2,500 in one order. Choose fewer cards."));
        }
        let book = self.store.read().await?;
        check_active(state, &self.session)?;
        let email = &account.signup.email;
        let created = self.request_for_account(&account, |access| async move { piggy.create_order(&access, product.id, cents, quantity, email).await }).await?;
        checked_id(&created.id)?;
        if book.orders.iter().any(|o| o.view.id == created.id) {
            return Err(fail("PiggyCards returned an order that already exists. Check My gift cards."));
        }
        let invoice = match created.pay_to.as_deref().and_then(|uri| GiftInvoice::parse(uri, Network::Mainnet).ok()) {
            Some(invoice) => Some(invoice),
            None => self.provider_order(&created.id, &account).await.ok()
                .and_then(|data| GiftInvoice::parse(data.pay_to()?, Network::Mainnet).ok()),
        };
        if let Some(invoice) = &invoice {
            if costs_far_over(state, invoice.duffs, total, "USD").await || pays_for_fewer(state, invoice.duffs, total, quantity).await {
                return Err(fail("PiggyCards returned an order that differs from the one asked for."));
            }
            check_affordable(&self.session, self.store.wallet(), invoice).await?;
        }
        check_active(state, &self.session)?;
        let created_at = now();
        let view = GiftOrder {
            id: created.id, name: product.name, cents: total, quantity,
            expires_at: created_at + INVOICE_WINDOW_SECS, invoice, txid: None,
            payment_unknown: false,
        };
        let order = Order { view: view.clone(), account: account.key(), created_at, logo: self.cards.logos.address(brand) };
        self.store.write(&[Change::Order(&order)]).await?;
        state.gift_cards.start_quote(order.key());
        Ok(view)
    }

    async fn delete_order(&self, state: &AppState, order_id: &str) -> Result<(), AppError> {
        let book = self.store.read().await?;
        let key = book.order(order_id)?.key();
        let Some(deletion) = state.sends.reserve_invoice_deletion(key) else {
            return Err(fail("Finish or cancel the active payment before deleting this order."));
        };
        refuse_if_paid(&self.session, key, || self.finished(order_id)).await?;
        check_active(state, &self.session)?;
        self.store.write(&[Change::DeleteOrder(key)]).await?;
        deletion.commit();
        self.cards.forget_quote(&key);
        Ok(())
    }

    /// Whether PiggyCards has sent every card of the order, or cancelled it.
    async fn finished(&self, order_id: &str) -> bool {
        let Ok((order, account)) = self.order(order_id).await else {
            return false;
        };
        self.provider_order(order_id, &account).await.is_ok_and(|data| data.finished(data.quantity(&order.view)))
    }

    /// The order with PiggyCards' latest status; `invoice_verifiable` only
    /// when a fresh read confirms the invoice as a prepare would.
    async fn details(&self, state: &AppState, order_id: &str) -> Result<GiftOrderDetails, AppError> {
        let (mut order, account) = self.order(order_id).await?;
        let payment = self.session.invoice_payment(order.key()).await?;
        let data = self.provider_order(order_id, &account).await?;
        let status = GiftOrderStatus::from(data.status.as_str());
        check_active(state, &self.session)?;
        let quote = state.gift_cards.quote_deadline(&order.key());
        let missing_invoice = order.view.invoice.is_none()
            && payment.is_none()
            && matches!(status, GiftOrderStatus::AwaitingPayment)
            && quote.is_some();
        if missing_invoice
            && let Some(invoice) = (data.pay_to.as_deref())
                .and_then(|uri| GiftInvoice::parse(uri, Network::Mainnet).ok())
        {
            if costs_far_over(state, invoice.duffs, order.view.cents, "USD").await
                || pays_for_fewer(state, invoice.duffs, order.view.cents, order.view.quantity).await
            {
                return Err(fail("PiggyCards changed this order's price."));
            }
            check_affordable(&self.session, self.store.wallet(), &invoice).await?;
            order.view.invoice = Some(invoice);
            self.store.write(&[Change::Order(&order)]).await?;
        }
        let mut view = self.shown(&order);
        view.txid = payment;
        view.quantity = data.quantity(&view);
        if let Some(known) = view.invoice.as_ref()
            && data.contradicts_quote(known)
        {
            tracing::warn!(order_id = %order_id, status = %data.status, "gift card quote revalidation failed");
            view.expires_at = 0;
        }
        let invoice_verifiable = data.confirms(view.invoice.as_ref());
        let cards = (data.issued().iter())
            .map(|c| GiftCardSecret {
                name: c.name.clone(),
                claim_host: redeem_page(c.claim_link.as_deref(), c.claim_code.as_deref())
                    .and_then(|url| url.domain().map(str::to_owned)),
                code: c.claim_code.clone(),
                pin: c.claim_pin.clone(),
                barcode: c.barcode_link.as_deref().and_then(GiftBarcode::from_piggy_link),
                extras: (c.answer.iter())
                    .map(|value| GiftCardField { label: "Answer".to_owned(), value: value.clone() })
                    .collect(),
            })
            .collect();
        Ok(GiftOrderDetails {
            order: view,
            invoice_verifiable,
            status,
            cards,
        })
    }
}

/// While a payment is recorded for an order, sent or of unknown outcome,
/// it stays until its provider reports it finished.
pub(super) async fn refuse_if_paid<F>(
    session: &NetworkSession,
    key: [u8; 32],
    finished: impl FnOnce() -> F,
) -> Result<(), AppError>
where
    F: std::future::Future<Output = bool>,
{
    if session.invoice_payment(key).await?.is_some() && !finished().await {
        return Err(fail(
            "A payment was recorded for this gift card order. Delete it once it is complete or cancelled.",
        ));
    }
    Ok(())
}

async fn dash_price(state: &AppState, currency: &str) -> Option<f64> {
    #[cfg(test)]
    if let Some(price) = state.gift_cards.dash_prices_test.lock().unwrap().get(currency) {
        return Some(*price);
    }
    super::dex::wallet_dash_price(state, currency).await
}

#[cfg(test)]
impl GiftCards {
    /// Sets the wallet's own price of a DASH in `currency`; regtest has none.
    fn price_dash(&self, currency: &'static str, price: f64) {
        self.dash_prices_test.lock().unwrap().insert(currency, price);
    }
}

/// The DASH a seller asks for is worth far more than the card (`minor`,
/// hundredths of `currency`) at the wallet's own price, whatever the seller
/// says it is in money. The checkout warns about less. Nothing to compare
/// with, no price or a card of unknown value, is not held against it.
async fn costs_far_over(state: &AppState, duffs: u64, minor: u32, currency: &str) -> bool {
    let Some((usd, own)) = dash_price(state, "USD").await.zip(dash_price(state, currency).await) else {
        return false;
    };
    let worth = f64::from(minor) / 100.0 / own * usd;
    minor > 0 && super::dex::far_over(duffs as f64 / 100_000_000.0 * usd, worth)
}

/// PiggyCards' answers do not say how many cards an order is for. Below 60% of
/// what several (`cents` together) are worth at the wallet's own price, theirs
/// is a price for fewer: one of two costs half at most.
async fn pays_for_fewer(state: &AppState, duffs: u64, cents: u32, quantity: u32) -> bool {
    quantity > 1
        && dash_price(state, "USD").await.is_some_and(|usd| duffs as f64 / 100_000_000.0 * usd < f64::from(cents) / 100.0 * 0.6)
}

/// Before paying a price already kept: one taken while the wallet had no DASH
/// price of its own was not compared then.
async fn check_worth(state: &AppState, seller: &str, duffs: u64, minor: u32, currency: &str) -> Result<(), AppError> {
    if costs_far_over(state, duffs, minor, currency).await {
        return Err(AppError::invalid_argument(format!(
            "{seller} asks for far more DASH than this card is worth. Get a new price."
        )));
    }
    Ok(())
}

/// What a move from Shielded brings to the Dash wallet on top of what a
/// payment lacks: the payment's fee grows with the coin the move adds, and a
/// refusal that names no fee leaves all of it out; this covers 12 inputs at the
/// recommended rate. The renderer moves it with what is missing (funding.ts
/// `FEE_ROOM`).
const SHIELDED_FEE_ROOM: u64 = 200_000;

/// Whether what the Shielded balance brings to the Dash wallet (`reach`,
/// duffs) pays what a payment of `needed` lacks over `available`. A small coin
/// the Dash wallet holds is left alone, never spent with the Dash moved in
/// (funding.ts `counted`). An amount past `u64` is never covered.
fn shielded_covers(needed: u64, available: u64, reach: u64) -> bool {
    let available = if available > SMALL_CHANGE { available } else { 0 };
    (needed.saturating_sub(available).checked_add(SHIELDED_FEE_ROOM)).is_some_and(|lacks| reach >= lacks)
}

/// The most a move brings from the wallet's Shielded balance to its Dash
/// wallet, in duffs; 0 where the wallet can't spend from Shielded now.
async fn shielded_reach(session: &Arc<NetworkSession>, wallet: WalletId) -> u64 {
    let dashpay = session.dashpay(wallet);
    match dashpay.shielded_status().await {
        Ok(status) if status.active && status.ready && status.spends_available => {}
        _ => return 0,
    }
    (dashpay.shielded_most(ShieldedSpendKind::Core).await).map_or(0, |most| most.whole / CREDITS_PER_DUFF)
}

/// Refuses a quote the wallet can't pay with its network fee, as the Pay
/// step's coin selection would: `send.amount_exceeds_balance` with what the
/// payment needs, fee included, and what the wallet can spend. A quote the
/// Dash wallet falls short for and the Shielded balance covers passes: the
/// Pay step moves what is missing to the Dash wallet first. Anything else
/// the estimate says is left to the Pay step.
async fn check_affordable(
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    invoice: &GiftInvoice,
) -> Result<(), AppError> {
    let draft = session.new_tx_draft(wallet)?;
    let recipient = Recipient {
        address: invoice.address.clone(),
        amount: invoice.duffs,
        subtract_fee_from_amount: false,
        label: None,
        message: None,
    };
    if draft.set_recipients(vec![recipient]).is_err() {
        return Ok(());
    }
    let (fee, available) = match draft.estimate().await {
        Err(EngineError::Send(SendFailure::AmountExceedsBalance { available })) => (0, available),
        Err(EngineError::Send(SendFailure::AmountWithFeeExceedsBalance { fee, available })) => {
            (fee, available)
        }
        _ => return Ok(()),
    };
    let needed = invoice.duffs.saturating_add(fee);
    if shielded_covers(needed, available, shielded_reach(session, wallet).await) {
        return Ok(());
    }
    let mut short = AppError::from(EngineError::Send(SendFailure::AmountExceedsBalance {
        available,
    }));
    short.data = Some(ErrorData::Duffs {
        needed: Some(needed),
        available,
        held: None,
        held_reason: None,
    });
    Err(short)
}

impl GiftOrder {
    fn known_invoice(&self) -> Result<&GiftInvoice, AppError> {
        (self.invoice.as_ref()).ok_or_else(|| fail("The gift card invoice is unavailable."))
    }

    /// Before relaying a payment already signed: PiggyCards still awaits it
    /// and nothing it returns contradicts the invoice.
    fn still_awaited(&self, data: &piggy::OrderData) -> Result<(), AppError> {
        let invoice = self.known_invoice()?;
        data.awaiting_payment()?;
        if data.contradicts_quote(invoice) {
            return Err(fail("The gift card invoice changed. Get a new quote before paying."));
        }
        Ok(())
    }
}

impl piggy::OrderData {
    fn awaiting_payment(&self) -> Result<(), AppError> {
        if !matches!(
            GiftOrderStatus::from(self.status.as_str()),
            GiftOrderStatus::AwaitingPayment
        ) {
            return Err(fail(
                "This gift card order is no longer awaiting payment. Refresh its status.",
            ));
        }
        Ok(())
    }

    fn pay_to(&self) -> Option<&str> {
        (self.pay_to.as_deref().map(str::trim)).filter(|s| !s.is_empty())
    }

    /// Before signing the stored quote: PiggyCards still awaits payment and
    /// nothing this read returns contradicts the quote. PiggyCards' `GET
    /// /orders/{id}` often leaves `payTo` out or gives only the address, so
    /// a missing `payTo` passes; a bare address must be the quote's, and a
    /// `dash:` invoice must match its address and amount. The payment signs
    /// only the stored address and amount, never a value from this read,
    /// and the quote's window is enforced at prepare and broadcast.
    fn verify_quote(&self, invoice: &GiftInvoice) -> Result<(), AppError> {
        self.awaiting_payment()?;
        if self.contradicts_quote(invoice) {
            return Err(fail(
                "The gift card invoice changed. Get a new quote before paying.",
            ));
        }
        Ok(())
    }

    /// Whether this read confirms `invoice` as [`Self::verify_quote`] does
    /// before signing, so the order view offers Pay only then.
    fn confirms(&self, invoice: Option<&GiftInvoice>) -> bool {
        invoice.is_some_and(|invoice| self.verify_quote(invoice).is_ok())
    }

    /// The read shows PiggyCards no longer awaits payment, or returns a
    /// `payTo` other than the quote's: another address, with or without the
    /// `dash:` scheme, or an invoice of another address or amount.
    fn contradicts_quote(&self, invoice: &GiftInvoice) -> bool {
        if self.awaiting_payment().is_err() {
            return true;
        }
        match self.pay_to() {
            None => false,
            Some(raw) if raw.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("dash:")) => {
                match &raw[5..] {
                    address if !address.contains(['?', '#']) => address != invoice.address,
                    _ => GiftInvoice::parse(raw, Network::Mainnet)
                        .map_or(true, |c| c.address != invoice.address || c.duffs != invoice.duffs),
                }
            }
            Some(raw) => raw != invoice.address,
        }
    }
}

pub(super) async fn check_before_prepare(
    state: &AppState,
    draft: u64,
) -> Result<Option<(String, u64, tokio::time::Instant)>, AppError> {
    let Some(key) = state.sends.invoice_key(draft)? else {
        return Ok(None);
    };
    if let Some(quote) = state.dex.sell_quote(&key) {
        super::dex::check_sell_before_prepare(state, draft, key, quote).await?;
        return Ok(None);
    }
    if let Some(request) = state.bip70.request_of_draft(draft, key) {
        let request = request?;
        if request.provider_link().is_some() {
            let wallet = state.sends.for_payment(draft, Some(key))?.wallet_id();
            ctx_commands::check_request_fresh(state, wallet, &request).await?;
        }
        super::bip70::check_before_prepare(state, draft, request).await?;
        return Ok(None);
    }
    let wallet = state.sends.for_payment(draft, Some(key))?.wallet_id();
    if state.gift_cards.is_ctx_key(&key) {
        return ctx_commands::ctx_check_before_prepare(state, key, wallet)
            .await
            .map(Some);
    }
    if state.gift_cards.is_bitrefill_key(&key) {
        return bitrefill_commands::bitrefill_check_before_prepare(state, key, wallet)
            .await
            .map(Some);
    }
    if state.gift_cards.is_cardsrelay_key(&key) {
        return cardsrelay_commands::cardsrelay_check_before_prepare(state, key, wallet)
            .await
            .map(Some);
    }
    let ctx = Context::open_wallet(state, wallet).await?;
    let book = ctx.store.read().await?;
    let id = book
        .orders
        .iter()
        .find(|o| o.key() == key)
        .map(|o| o.view.id.clone())
        .ok_or_else(|| fail("Refresh the gift card order before paying."))?;
    let (order, account) = ctx.order(&id).await?;
    if ctx.session.invoice_payment(key).await?.is_some() {
        return Err(fail(
            "A payment was already started for this gift card order.",
        ));
    }
    let invoice = ctx.invoice_to_sign(state, &order.view, &account).await?;
    let deadline = state.gift_cards.open_quote(&key)?;
    check_active(state, &ctx.session)?;
    Ok(Some((invoice.address, invoice.duffs, deadline)))
}

fn checked_id(id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(fail("The provider returned an invalid identifier."));
    }
    Ok(())
}

fn claim_url(text: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(text).ok()?;
    let domain = url.domain()?;
    let suffix = domain.rsplit_once('.')?.1;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || matches!(suffix, "" | "local" | "localhost" | "internal" | "test")
    {
        return None;
    }
    Some(url)
}

/// The page that redeems a delivered card: its link, else its code when that
/// is an address, as for a card that is only a link.
fn redeem_page(link: Option<&str>, code: Option<&str>) -> Option<reqwest::Url> {
    link.and_then(claim_url).or_else(|| code.map(str::trim).and_then(claim_url))
}

fn invoice_key(account: &str, order: &str) -> [u8; 32] {
    sha256::Hash::hash(format!("piggycards.v1:{account}:{order}").as_bytes()).to_byte_array()
}

commands! {
    /// The wallet's PiggyCards sign-in state. Its accounts are sealed rows
    /// of the wallet: its backup carries them and removing it deletes them.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn gift_card_account(state, wallet_id: String) -> GiftAccount {
        let ctx = Context::open(&state, &wallet_id).await?;
        let account = ctx.account_status().await?;
        check_active(&state, &ctx.session)?;
        Ok(account)
    }

    /// The PiggyCards accounts stored for the wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn gift_card_accounts(state, wallet_id: String) -> Vec<GiftStoredAccount> {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.stored_accounts().await
    }

    /// Creates a PiggyCards account and starts email verification if
    /// required, once the buyer accepted PiggyCards' terms and conditions.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn gift_card_signup(state, wallet_id: String, email: String, terms_accepted: bool) -> GiftAccount {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.signup(&email, terms_accepted).await
    }

    /// Opens PiggyCards' terms and conditions in the browser.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_open_terms(state) -> () {
        active(&state).await?;
        let open_failed = || fail("Could not open the PiggyCards terms and conditions.");
        tauri::async_runtime::spawn_blocking(|| crate::shell::open_detached(TERMS_URL))
            .await.map_err(|_| open_failed())?.map_err(|_| open_failed())
    }

    /// Opens a web address from a card's terms or instructions in the
    /// browser: only one a seller gave this run, over HTTPS.
    #[facade()]
    fn gift_card_open_link(state, link: String) -> () {
        let url = (state.gift_cards.links.page(&link))
            .ok_or_else(|| AppError::invalid_argument("No gift card seller gave this address."))?;
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url.as_str()))
            .await
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))?
            .map_err(|e| AppError::app(AppCode::BrowserOpen, e.to_string()))
    }

    /// Verifies the email code, saves the generated password, and signs in.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn gift_card_verify_email(state, wallet_id: String, code: String) -> GiftAccount {
        let code = Zeroizing::new(code);
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.verify_email(code).await
    }

    /// Signs in with a stored account's password: `account` (an id from
    /// `giftCardAccounts`) becomes the active one, or the active one. If
    /// PiggyCards refuses that password, starts email verification again.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows")]
    fn gift_card_sign_in(state, wallet_id: String, account: Option<String>) -> GiftAccount {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.sign_in(account).await
    }

    /// Ends the wallet's PiggyCards session; its accounts stay stored.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows")]
    fn gift_card_sign_out(state, wallet_id: String) -> GiftAccount {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.sign_out().await
    }

    /// PiggyCards merchants for the US catalog.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_brands(state, wallet_id: String) -> Vec<GiftBrand> {
        let ctx = Context::open(&state, &wallet_id).await?;
        let piggy = ctx.piggy;
        let brands = ctx.read_with_access(|access| async move { piggy.brands(&access).await }).await?;
        ctx.cards.logos.catalog_changed();
        Ok(brands)
    }

    /// Per-brand discount and denomination summary for the PiggyCards US catalog,
    /// also populating logo sources from the same request.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_catalog(state, wallet_id: String) -> Vec<GiftBrandSummary> {
        let ctx = Context::open(&state, &wallet_id).await?;
        let piggy = ctx.piggy;
        let (summaries, sources, names) = ctx.read_with_access(|access| async move { piggy.catalog(&access).await }).await?;
        ctx.cards.logos.set_sources(sources).await;
        ctx.cards.logos.remember_names(names, &logo_cache_dir(&state.data_root)).await;
        Ok(summaries)
    }

    /// A PiggyCards merchant's logo as a PNG `data:` URL, cached locally on
    /// disk after first download so the webview loads no remote content; `null`
    /// when the merchant has none that loads.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_logo(state, wallet_id: String, brand: String) -> Option<String> {
        checked_id(&brand)?;
        let wallet = parse_wallet_id(&wallet_id)?;
        let (session, _) = active(&state).await?;
        let cards = &state.gift_cards;
        let piggy = cards.piggy.get_or_init(Piggy::new).as_ref().map_err(Clone::clone)?;
        let Some(access) = cards.wallet_token(&(session.network().clone(), wallet)) else { return Ok(None) };
        cards.logos.load_sources(|| async { piggy.logo_sources(&access).await.ok() }).await;
        let cache_dir = logo_cache_dir(&state.data_root);
        let still_allowed = || check_active(&state, &session).is_ok();
        Ok(cards.logos.logo_cached(piggy.client(), &brand, Some(&cache_dir), still_allowed).await)
    }

    /// In-stock USD products and denominations for a PiggyCards merchant.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_products(state, wallet_id: String, brand: String) -> Vec<GiftCardProduct> {
        checked_id(&brand)?;
        let ctx = Context::open(&state, &wallet_id).await?;
        let piggy = ctx.piggy;
        let brand = brand.as_str();
        ctx.read_with_access(|access| async move { piggy.products(brand, &access).await }).await
    }

    /// The wallet's payments that bought a gift card, from every seller, read
    /// from the orders the wallet keeps: nothing is contacted, and an order
    /// shows whether or not its seller is still turned on or signed in to.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payments")]
    fn gift_card_payments(state, wallet_id: String) -> Vec<GiftCardPayment> {
        payments::gift_card_payments(&state, &wallet_id).await
    }

    /// The wallet's gift card orders, of every account it stores, newest first.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "NetworkSession::invoice_payments")]
    fn gift_card_orders(state, wallet_id: String) -> Vec<GiftOrder> {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.active_session().await?;
        ctx.listed().await
    }

    /// Orders `quantity` cards of `cents` each, paid together, recording the order in
    /// the wallet before any payment. More than the product's `maxQuantity` is refused.
    /// A quote the wallet can't pay with its network fee, from the Dash wallet
    /// or with the Shielded balance, is refused with
    /// `send.amount_exceeds_balance` (`needed`, fee included, and `available`)
    /// and is not recorded.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows", "NetworkSession::new_tx_draft", "TxDraft::set_recipients", "TxDraft::estimate", "DashPay::shielded_status", "DashPay::shielded_most", "Engine::rates", "Rates::currencies")]
    fn gift_card_create_order(state, wallet_id: String, brand: String, product_id: u32, cents: u32, quantity: u32) -> GiftOrder {
        checked_id(&brand)?;
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.create_order(&state, &brand, product_id, cents, quantity).await
    }

    /// Removes a saved PiggyCards order from this wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "NetworkSession::invoice_payment", "NetworkSession::write_gift_card_rows")]
    fn gift_card_delete_order(state, wallet_id: String, order_id: String) -> () {
        checked_id(&order_id)?;
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.delete_order(&state, &order_id).await
    }

    /// Reads fulfillment for a known order. Codes and PINs are fetched on demand.
    /// A quote that first arrives here and that the wallet can't pay is refused
    /// as `giftCardCreateOrder` refuses it, and is not kept.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::invoice_payment", "NetworkSession::new_tx_draft", "TxDraft::set_recipients", "TxDraft::estimate", "DashPay::shielded_status", "DashPay::shielded_most", "Engine::rates", "Rates::currencies")]
    fn gift_card_details(state, wallet_id: String, order_id: String) -> GiftOrderDetails {
        let ctx = Context::open(&state, &wallet_id).await?;
        ctx.details(&state, &order_id).await
    }

    /// Revalidates an order before manually relaying its previously signed payment.
    #[facade("NetworkSession::resend_invoice_transaction", "NetworkSession::invoice_payment")]
    fn gift_card_resend(state, wallet_id: String, order_id: String) -> () {
        let ctx = Context::open(&state, &wallet_id).await?;
        let (order, account) = ctx.order(&order_id).await?;
        let key = order.key();
        let txid = ctx.session.invoice_payment(key).await?.ok_or_else(|| fail("No payment was recorded for this order."))?;
        order.view.known_invoice()?;
        let data = ctx.provider_order(&order_id, &account).await?;
        order.view.still_awaited(&data)?;
        check_active(&state, &ctx.session)?;
        let txid = txid.parse().map_err(|_| fail("The recorded transaction ID is invalid."))?;
        ctx.session.resend_invoice_transaction(ctx.store.wallet(), txid, key).await?;
        Ok(())
    }

    /// Opens a completed card's provider-issued HTTPS redemption link.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn gift_card_open_claim(state, wallet_id: String, order_id: String, card: u32, host: String) -> () {
        let ctx = Context::open(&state, &wallet_id).await?;
        let (_, account) = ctx.order(&order_id).await?;
        let data = ctx.provider_order(&order_id, &account).await?;
        if data.issued().is_empty() {
            return Err(fail("PiggyCards has not completed this gift card."));
        }
        let url = data.issued().get(card as usize)
            .and_then(|card| redeem_page(card.claim_link.as_deref(), card.claim_code.as_deref()))
            .filter(|url| url.domain() == Some(host.as_str()))
            .ok_or_else(|| fail("The redemption link changed or is unavailable. Refresh the order."))?;
        check_active(&state, &ctx.session)?;
        let open_failed = || fail("Could not open the gift card redemption link.");
        tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(url.as_str()))
            .await.map_err(|_| open_failed())?.map_err(|_| open_failed())
    }

    /// Opens a normal Pay draft bound to a known PiggyCards order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::invoice_payment", "NetworkSession::new_tx_draft", "TxDraft::keep_out_of_address_book", "TxDraft::small_change_to_fee")]
    fn gift_card_draft(state, wallet_id: String, order_id: String) -> u64 {
        let ctx = Context::open(&state, &wallet_id).await?;
        let book = ctx.store.read().await?;
        let order = book.order(&order_id)?;
        let key = order.key();
        if state.gift_cards.quote_deadline(&key).is_none() || order.view.invoice.is_none() {
            return Err(fail("The gift card invoice is unavailable or has expired."));
        }
        if ctx.session.invoice_payment(key).await?.is_some() {
            return Err(fail("A payment was already started for this gift card order."));
        }
        check_active(&state, &ctx.session)?;
        let draft = ctx.session.new_tx_draft(ctx.store.wallet())?;
        draft.keep_out_of_address_book();
        draft.small_change_to_fee();
        state.sends.insert_send_draft(ctx.epoch, draft, Some(key))
    }

    /// Broadcasts an ordinary Pay draft bound to a PiggyCards invoice.
    #[facade("NetworkSession::vault", "Vault::status", "TxDraft::wallet_id", "PreparedTx::summary", "NetworkSession::invoice_payment", "TxDraft::broadcast_invoice", "TxDraft::broadcast_invoice_before")]
    fn gift_card_broadcast(state, order_id: String, draft: u64, prepared: u64) -> BroadcastOutcome {
        let key = state.sends.invoice_key(draft)?
            .ok_or_else(|| fail("This draft belongs to a different payment flow."))?;
        let wallet = state.sends.for_payment(draft, Some(key))?.wallet_id();
        let ctx = Context::open_wallet(&state, wallet).await?;
        let (order, account) = ctx.order(&order_id).await?;
        if order.key() != key {
            return Err(fail("This draft belongs to a different payment flow."));
        }
        let tx = send::prepared_of(&state, draft, prepared)?;
        let previous = ctx.session.invoice_payment(key).await?;
        if previous.as_deref().is_some_and(|id| id != tx.summary().txid) {
            return Err(fail("A payment was already started for this gift card order."));
        }
        let invoice = ctx.revalidate(&order.view, &account).await?;
        let deadline = state.gift_cards.first_dispatch_deadline(&key, previous.as_deref())?;
        check_active(&state, &ctx.session)?;
        let d = state.sends.for_payment(draft, Some(key))?;
        let tx = send::prepared_of(&state, draft, prepared)?;
        invoice.verify(&tx.summary().outputs)?;
        let outcome = match deadline {
            Some(deadline) => send::broadcast_before(&state, d, tx, prepared, key, deadline).await?,
            None => send::broadcast(&state, d, tx, prepared, Some(key)).await?,
        };
        Ok(outcome.into())
    }

    // --- CTX gift card commands ---

    /// Sends a login code to the email for CTX authentication.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn ctx_gift_card_login(state, email: String) -> () {
        ctx_commands::ctx_login(&state, email).await
    }

    /// Verifies the email code and stores CTX tokens.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn ctx_gift_card_verify(state, wallet_id: String, email: String, code: String) -> CtxAccount {
        ctx_commands::ctx_verify(&state, &wallet_id, email, code).await
    }

    /// The CTX sign-in state for the wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn ctx_gift_card_account(state, wallet_id: String) -> CtxAccount {
        ctx_commands::ctx_account_status(&state, &wallet_id).await
    }

    /// Signs in with stored CTX refresh token.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn ctx_gift_card_sign_in(state, wallet_id: String) -> CtxAccount {
        ctx_commands::ctx_sign_in(&state, &wallet_id).await
    }

    /// Signs out of CTX.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows")]
    fn ctx_gift_card_sign_out(state, wallet_id: String) -> CtxAccount {
        ctx_commands::ctx_sign_out(&state, &wallet_id).await
    }

    /// Lists enabled US CTX gift card merchants (no sign-in required).
    #[facade("NetworkSession::vault", "Vault::status")]
    fn ctx_gift_card_merchants(state) -> Vec<CtxMerchant> {
        ctx_commands::ctx_merchants(&state).await
    }

    /// A CTX merchant's logo as a PNG `data:` URL, cached locally on disk.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn ctx_gift_card_logo(state, merchant_id: String) -> Option<String> {
        ctx_commands::ctx_logo(&state, merchant_id).await
    }

    /// Fetches a CTX merchant's denomination details.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn ctx_gift_card_merchant(state, wallet_id: String, merchant_id: String) -> CtxMerchant {
        ctx_commands::ctx_merchant_details(&state, &wallet_id, merchant_id).await
    }

    /// Opens a completed CTX gift card's provider-issued HTTPS redemption link.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn ctx_gift_card_open_claim(state, wallet_id: String, order_id: String, host: String) -> () {
        ctx_commands::ctx_open_claim(&state, &wallet_id, order_id, host).await
    }

    /// Purchases a CTX gift card, creating an order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "Engine::rates", "Rates::currencies")]
    fn ctx_gift_card_purchase(state, wallet_id: String, merchant_id: String, cents: u32) -> CtxOrder {
        ctx_commands::ctx_purchase(&state, &wallet_id, merchant_id, cents).await
    }

    /// Removes a saved CTX order from this wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::write_gift_card_rows")]
    fn ctx_gift_card_delete_order(state, wallet_id: String, order_id: String) -> () {
        ctx_commands::ctx_delete_order(&state, &wallet_id, order_id).await
    }

    /// Checks the status and fulfillment of a CTX order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment", "Engine::rates", "Rates::currencies", "NetworkSession::hand_to_seller", "NetworkSession::abandoned_payments")]
    fn ctx_gift_card_details(state, wallet_id: String, order_id: String) -> CtxOrderDetails {
        ctx_commands::ctx_order_details(&state, &wallet_id, order_id).await
    }

    /// The wallet's CTX gift card orders, newest first.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payments")]
    fn ctx_gift_card_orders(state, wallet_id: String) -> Vec<CtxOrder> {
        ctx_commands::ctx_orders(&state, &wallet_id).await
    }

    /// Posts this wallet's CTX `Payment`s that are due, and says when the next
    /// one is. The wallet's kept orders are read first: with none due, nothing
    /// is contacted (no sign-in refresh, no lookup). A due one has its order
    /// read from CTX first, as Order Details does (a paid, fulfilled or
    /// refunded order forgets it), then goes to its payment URL. One run per
    /// wallet at a time; another call meanwhile does nothing.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::hand_to_seller", "NetworkSession::abandoned_payments")]
    fn ctx_gift_card_post_due(state, wallet_id: String) -> CtxPaymentRetry {
        ctx_commands::ctx_post_due(&state, &wallet_id).await
    }

    /// Opens a Pay draft bound to a CTX order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::new_tx_draft", "TxDraft::keep_out_of_address_book", "TxDraft::small_change_to_fee")]
    fn ctx_gift_card_draft(state, wallet_id: String, order_id: String) -> u64 {
        ctx_commands::ctx_draft(&state, &wallet_id, order_id).await
    }

    /// Fetches and verifies the payment request (BIP70) a CTX order asks to
    /// be paid through, from CTX's own domain only, after CTX confirms the
    /// order is unpaid at the price shown; refused outside the order's quote
    /// window or once it has a payment. The request's total must be the
    /// order's DASH price. A ready request is drafted with `bip70Draft` and
    /// sent with `ctxGiftCardRequestBroadcast`.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payment", "Engine::rates", "Rates::currencies")]
    fn ctx_gift_card_open_request(state, wallet_id: String, order_id: String) -> crate::api::bip70::Bip70Open {
        ctx_commands::ctx_open_request(&state, &wallet_id, order_id).await
    }

    /// Broadcasts a CTX order's payment request draft (CTX read again first:
    /// unpaid, same price), at most one transaction per order and inside the
    /// order's quote window, then posts the `Payment`; one CTX did not
    /// acknowledge is kept with the order and posted again on later reads.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "PreparedTx::summary", "NetworkSession::invoice_payment", "TxDraft::broadcast_invoice", "TxDraft::broadcast_invoice_before", "NetworkSession::next_receive_address", "NetworkSession::hand_to_seller", "NetworkSession::abandoned_payments")]
    fn ctx_gift_card_request_broadcast(state, order_id: String, request_id: String, draft: u64, prepared: u64) -> crate::api::bip70::Bip70Payment {
        ctx_commands::ctx_request_broadcast(&state, order_id, request_id, draft, prepared).await
    }

    /// Broadcasts a Pay draft bound to a CTX order.
    #[facade("NetworkSession::vault", "Vault::status", "TxDraft::wallet_id", "PreparedTx::summary", "NetworkSession::invoice_payment", "TxDraft::broadcast_invoice", "TxDraft::broadcast_invoice_before", "NetworkSession::gift_card_rows", "Vault::open_wallet_data")]
    fn ctx_gift_card_broadcast(state, order_id: String, draft: u64, prepared: u64) -> BroadcastOutcome {
        ctx_commands::ctx_broadcast(&state, order_id, draft, prepared).await
    }

    // --- CardsRelay gift card commands ---

    /// Sends a CardsRelay sign-in code to the email.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn cardsrelay_gift_card_login(state, email: String) -> () {
        cardsrelay_commands::cardsrelay_login(&state, email).await
    }

    /// Checks the emailed code and keeps the CardsRelay session in the wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_verify(state, wallet_id: String, email: String, code: String) -> CardsRelayAccount {
        cardsrelay_commands::cardsrelay_verify(&state, &wallet_id, email, code).await
    }

    /// The wallet's CardsRelay sign-in state.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_account(state, wallet_id: String) -> CardsRelayAccount {
        cardsrelay_commands::cardsrelay_account(&state, &wallet_id).await
    }

    /// Resumes the wallet's saved CardsRelay session.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_sign_in(state, wallet_id: String) -> CardsRelayAccount {
        cardsrelay_commands::cardsrelay_sign_in(&state, &wallet_id).await
    }

    /// Signs the wallet out of CardsRelay.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::write_gift_card_rows")]
    fn cardsrelay_gift_card_sign_out(state, wallet_id: String) -> CardsRelayAccount {
        cardsrelay_commands::cardsrelay_sign_out(&state, &wallet_id).await
    }

    /// CardsRelay's orderable merchants in `country`, a two-letter code (no sign-in needed).
    #[facade("NetworkSession::vault", "Vault::status")]
    fn cardsrelay_gift_card_merchants(state, country: String) -> Vec<CardsRelayMerchant> {
        cardsrelay_commands::cardsrelay_merchants(&state, &country).await
    }

    /// A CardsRelay merchant's logo as a PNG `data:` URL, cached locally on disk.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn cardsrelay_gift_card_logo(state, merchant_id: String) -> Option<String> {
        cardsrelay_commands::cardsrelay_logo(&state, merchant_id).await
    }

    /// A CardsRelay merchant's live amounts and savings (no sign-in needed).
    #[facade("NetworkSession::vault", "Vault::status")]
    fn cardsrelay_gift_card_merchant(state, merchant_id: String, name: String) -> CardsRelayMerchant {
        cardsrelay_commands::cardsrelay_merchant(&state, merchant_id, name).await
    }

    /// Orders one CardsRelay gift card of `cents` hundredths of `currency`, the
    /// one the user was shown, refunds to this wallet. `network`:
    /// how it will be paid; the order says which one CardsRelay took.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::current_receive_address", "NetworkSession::next_receive_address", "NetworkSession::addresses", "Engine::rates", "Rates::currencies")]
    fn cardsrelay_gift_card_purchase(state, wallet_id: String, merchant_id: String, merchant_name: String, cents: u32, currency: String, discount_bps: i32, network: CardsRelayNetwork) -> CardsRelayOrder {
        cardsrelay_commands::cardsrelay_purchase(&state, &wallet_id, merchant_id, merchant_name, cardsrelay::Face { cents, currency: &currency }, discount_bps, network).await
    }

    /// The wallet's CardsRelay orders, newest first.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payments")]
    fn cardsrelay_gift_card_orders(state, wallet_id: String) -> Vec<CardsRelayOrder> {
        cardsrelay_commands::cardsrelay_orders(&state, &wallet_id).await
    }

    /// A CardsRelay order's status, cards and refunds.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment", "Engine::rates", "Rates::currencies")]
    fn cardsrelay_gift_card_details(state, wallet_id: String, order_id: String) -> CardsRelayOrderDetails {
        cardsrelay_commands::cardsrelay_order_details(&state, &wallet_id, order_id).await
    }

    /// Opens a CardsRelay card's verified HTTPS redemption page.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_open_claim(state, wallet_id: String, order_id: String, card: u32, host: String) -> () {
        cardsrelay_commands::cardsrelay_open_claim(&state, &wallet_id, order_id, card, host).await
    }

    /// Removes a saved CardsRelay order from this wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_delete_order(state, wallet_id: String, order_id: String) -> () {
        cardsrelay_commands::cardsrelay_delete_order(&state, &wallet_id, order_id).await
    }

    /// Opens a Pay draft bound to a CardsRelay order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::new_tx_draft", "TxDraft::keep_out_of_address_book", "TxDraft::small_change_to_fee")]
    fn cardsrelay_gift_card_draft(state, wallet_id: String, order_id: String) -> u64 {
        cardsrelay_commands::cardsrelay_draft(&state, &wallet_id, order_id).await
    }

    /// Broadcasts a Pay draft bound to a CardsRelay order.
    #[facade("NetworkSession::vault", "Vault::status", "TxDraft::wallet_id", "PreparedTx::summary", "NetworkSession::invoice_payment", "TxDraft::broadcast_invoice", "TxDraft::broadcast_invoice_before", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn cardsrelay_gift_card_broadcast(state, order_id: String, draft: u64, prepared: u64) -> BroadcastOutcome {
        cardsrelay_commands::cardsrelay_broadcast(&state, order_id, draft, prepared).await
    }

    /// Pays a CardsRelay order's Shielded invoice, once, under a
    /// `platformOp` grant of its quote. `invoice` is the one the user
    /// reviewed: refused, the grant unused, unless the order still asks for it.
    /// `progress_id`: the payment's steps are told as `moveProgress` events.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment", "DashPay::shielded_send", "Engine::rates", "Rates::currencies")]
    fn cardsrelay_gift_card_pay_shielded(state, wallet_id: String, order_id: String, invoice: GiftInvoice, grant: String, progress_id: Option<u32>) -> BroadcastOutcome {
        cardsrelay_commands::cardsrelay_pay_shielded(&state, &wallet_id, order_id, &invoice, grant, progress_id).await
    }

    // --- Bitrefill gift card commands ---

    /// The Bitrefill sign-in state for the wallet (guest, resumable, or signed in).
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_account(state, wallet_id: String) -> BitrefillAccount {
        bitrefill_commands::bitrefill_account_status(&state, &wallet_id).await
    }

    /// Silently resumes a saved Bitrefill OAuth session without opening a browser.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_resume(state, wallet_id: String) -> BitrefillAccount {
        bitrefill_commands::bitrefill_resume(&state, &wallet_id).await
    }

    /// Signs in to Bitrefill via OAuth 2.1 PKCE in the system browser (or silently refreshes).
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_sign_in(state, wallet_id: String) -> BitrefillAccount {
        bitrefill_commands::bitrefill_sign_in(&state, &wallet_id).await
    }

    /// Cancels an in-flight Bitrefill browser sign-in flow.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn bitrefill_gift_card_cancel_sign_in(state, wallet_id: String) -> () {
        bitrefill_commands::bitrefill_cancel_sign_in(&state, &wallet_id).await
    }

    /// Revokes the Bitrefill session and drops back to guest mode.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_sign_out(state, wallet_id: String) -> BitrefillAccount {
        bitrefill_commands::bitrefill_sign_out(&state, &wallet_id).await
    }

    /// Lists in-stock Bitrefill gift card merchants for a 2-letter ISO country code.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_merchants(state, wallet_id: String, country: String) -> Vec<BitrefillMerchant> {
        bitrefill_commands::bitrefill_merchants(&state, &wallet_id, country).await
    }

    /// A Bitrefill merchant's logo as a PNG `data:` URL, cached locally on disk.
    #[facade("NetworkSession::vault", "Vault::status")]
    fn bitrefill_gift_card_logo(state, merchant_id: String) -> Option<String> {
        bitrefill_commands::bitrefill_logo(&state, merchant_id).await
    }

    /// Fetches denominations, live prices, range, and Dash support for a Bitrefill merchant.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_merchant(state, wallet_id: String, merchant_id: String, currency: String) -> BitrefillMerchantDetails {
        bitrefill_commands::bitrefill_merchant_details(&state, &wallet_id, merchant_id, currency).await
    }

    /// Creates a Dash invoice for a Bitrefill gift card (guest email or signed-in account).
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "Engine::rates", "Rates::currencies")]
    fn bitrefill_gift_card_purchase(state, wallet_id: String, purchase: BitrefillPurchase) -> BitrefillOrder {
        bitrefill_commands::bitrefill_purchase(&state, &wallet_id, purchase).await
    }

    /// The wallet's Bitrefill gift card orders, newest first.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payments")]
    fn bitrefill_gift_card_orders(state, wallet_id: String) -> Vec<BitrefillOrder> {
        bitrefill_commands::bitrefill_orders(&state, &wallet_id).await
    }

    /// Checks the status and redemption codes of a Bitrefill order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment")]
    fn bitrefill_gift_card_details(state, wallet_id: String, order_id: String) -> BitrefillOrderDetails {
        bitrefill_commands::bitrefill_order_details(&state, &wallet_id, order_id).await
    }

    /// Removes a saved Bitrefill order from this wallet.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment")]
    fn bitrefill_gift_card_delete_order(state, wallet_id: String, order_id: String) -> () {
        bitrefill_commands::bitrefill_delete_order(&state, &wallet_id, order_id).await
    }

    /// Opens a completed Bitrefill gift card's verified HTTPS claim link.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_open_claim(state, wallet_id: String, order_id: String, card: u32, host: String) -> () {
        bitrefill_commands::bitrefill_open_claim(&state, &wallet_id, order_id, card, host).await
    }

    /// Opens a Pay draft bound to a Bitrefill order.
    #[facade("NetworkSession::vault", "Vault::status", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data", "NetworkSession::invoice_payment", "NetworkSession::new_tx_draft", "TxDraft::keep_out_of_address_book", "TxDraft::small_change_to_fee")]
    fn bitrefill_gift_card_draft(state, wallet_id: String, order_id: String) -> u64 {
        bitrefill_commands::bitrefill_draft(&state, &wallet_id, order_id).await
    }

    /// Broadcasts a Pay draft bound to a Bitrefill order.
    #[facade("NetworkSession::vault", "Vault::status", "TxDraft::wallet_id", "PreparedTx::summary", "NetworkSession::invoice_payment", "TxDraft::broadcast_invoice_before", "NetworkSession::gift_card_rows", "Vault::open_wallet_data", "NetworkSession::write_gift_card_rows", "Vault::seal_wallet_data")]
    fn bitrefill_gift_card_broadcast(state, order_id: String, draft: u64, prepared: u64) -> BroadcastOutcome {
        bitrefill_commands::bitrefill_broadcast(&state, order_id, draft, prepared).await
    }
}
