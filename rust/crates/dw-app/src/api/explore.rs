//! Explore (Where to Spend and ATMs): the merchant and ATM directory Dash Core
//! Group publishes for the official wallets, downloaded only after the user
//! agreed to it (`explore_consent`), checked and queried by `dw-explore`.
//!
//! Nothing here touches a wallet or funds. The download contacts Google's
//! Firebase Storage (DCG's bucket); merchant logos come from the hosts the
//! directory names (DCG's bucket, CTX's and PiggyCards' image hosts) through
//! the gift cards' logo pipeline, re-encoded to PNG `data:` URLs. Websites,
//! phone numbers and directions open in the OS, built here from the
//! directory's row, never from a URL the renderer passes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dw_engine::DashNetwork;
use dw_explore::{
    AtmPage, AtmQuery, Coord, ExploreNet, Installed, MerchantDetail, MerchantQuery, MerchantPage, Place,
    QueryError, RemoteMeta, RowKind, Store, SyncError,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::gift_cards::logo::{self, LogoHost, Logos};
use crate::error::{AppCode, AppError};
use crate::ipc::commands;

pub(crate) const EXCLUDED: &[(&str, &str)] = &[];

/// A database checked this recently is not asked about again unless the user asks.
const RECHECK: Duration = Duration::from_secs(6 * 3600);
const METADATA_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// Replaces the bucket URL (`…/o/`), for a mirror or a test server.
const SOURCE_ENV: &str = "DW_EXPLORE_SOURCE";

const DCG_LOGOS: LogoHost = LogoHost {
    scheme: "https",
    host: "storage.googleapis.com",
    port: None,
    path: "/dash-wallet-firebase.appspot.com/explore/",
    also: None,
};

/// Where Explore stands on this device for the window's network.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ExploreStatus {
    /// The user agreed to download the directory.
    pub consented: bool,
    /// The database in use, if one was downloaded.
    pub installed: Option<Installed>,
    /// `mainnet` or `testnet`: which published directory this network reads.
    pub directory: String,
    /// The host the directory is downloaded from.
    pub source_host: String,
    /// When the published directory was last checked (UNIX seconds).
    pub checked_at: Option<u64>,
    /// Why the last check or download did not install a database.
    pub last_error: Option<SyncError>,
}

/// What `explore_open` hands to the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ExploreAction {
    /// The row's website in the system browser.
    Website,
    /// The row's phone number in the OS's dialer (`tel:`).
    Call,
    /// Directions to the row's coordinates in the OS's maps app or a maps website.
    Directions,
}

/// Where Buy Dash sends the user: each provider's own site, opened in the
/// system browser. No partner credentials; the user pastes their address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum BuyProvider {
    Topper,
    Uphold,
    Coinbase,
    Kraken,
    /// The testnet faucet (testnet only).
    Faucet,
}

/// The page a provider is opened at; `None` for the faucet off testnet.
pub(crate) fn buy_url(provider: BuyProvider, network: &DashNetwork) -> Option<&'static str> {
    Some(match provider {
        BuyProvider::Topper => "https://www.topperpay.com/",
        BuyProvider::Uphold => "https://uphold.com/",
        BuyProvider::Coinbase => "https://www.coinbase.com/price/dash",
        BuyProvider::Kraken => "https://www.kraken.com/prices/dash",
        BuyProvider::Faucet if *network == DashNetwork::Testnet => "https://faucet.testnet.networks.dash.org/",
        BuyProvider::Faucet => return None,
    })
}

#[derive(Default)]
struct Checked {
    at: Option<u64>,
    error: Option<SyncError>,
}

pub(crate) struct Explore {
    dir: PathBuf,
    logo_dir: PathBuf,
    mainnet: Arc<Store>,
    testnet: Arc<Store>,
    checked: Mutex<HashMap<&'static str, Checked>>,
    sync: tokio::sync::Mutex<()>,
    client: OnceLock<Result<Client, AppError>>,
    logos: [(LogoHost, Logos); 3],
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn net_of(network: &DashNetwork) -> ExploreNet {
    match network {
        DashNetwork::Mainnet => ExploreNet::Mainnet,
        _ => ExploreNet::Testnet,
    }
}

/// The bucket URL, or the one `DW_EXPLORE_SOURCE` names: https, or plain http
/// to this machine only (a test server).
fn source() -> Result<Url, AppError> {
    let raw = std::env::var(SOURCE_ENV).unwrap_or_else(|_| dw_explore::OBJECT_BASE.to_owned());
    let url = Url::parse(raw.trim()).map_err(|_| AppError::invalid_argument("DW_EXPLORE_SOURCE is not a URL."))?;
    let loopback = url.host_str().is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "[::1]");
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback)) || !url.path().ends_with('/') {
        return Err(AppError::invalid_argument("DW_EXPLORE_SOURCE must be an https URL ending in /."));
    }
    Ok(url)
}

/// The app-wide Explore state for a data root (tests run several roots in one process).
fn explore(data_root: &Path) -> Arc<Explore> {
    static ALL: OnceLock<Mutex<HashMap<PathBuf, Arc<Explore>>>> = OnceLock::new();
    let mut all = ALL.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    all.entry(data_root.to_path_buf())
        .or_insert_with(|| {
            let dir = data_root.join("explore");
            Arc::new(Explore {
                mainnet: Arc::new(Store::new(dir.clone(), ExploreNet::Mainnet)),
                testnet: Arc::new(Store::new(dir.clone(), ExploreNet::Testnet)),
                logo_dir: data_root.join("explore-logos"),
                dir,
                checked: Mutex::default(),
                sync: tokio::sync::Mutex::new(()),
                client: OnceLock::new(),
                logos: [DCG_LOGOS, logo::CTX, logo::PIGGY].map(|host| (host, Logos::new(host))),
            })
        })
        .clone()
}

impl Explore {
    fn store(&self, net: ExploreNet) -> Arc<Store> {
        match net {
            ExploreNet::Mainnet => self.mainnet.clone(),
            ExploreNet::Testnet => self.testnet.clone(),
        }
    }

    fn consent_path(&self) -> PathBuf {
        self.dir.join("consent")
    }

    fn consented(&self) -> bool {
        self.consent_path().is_file()
    }

    fn client(&self) -> Result<&Client, AppError> {
        self.client
            .get_or_init(|| {
                crate::https::client_builder()
                    .user_agent("DashPayDesktop/1.0")
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .connect_timeout(Duration::from_secs(15))
                    .build()
                    .map_err(|_| AppError::invalid_argument("Could not start the directory's network client."))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn status(&self, net: ExploreNet) -> ExploreStatus {
        let checked = self.checked.lock().unwrap_or_else(|p| p.into_inner());
        let c = checked.get(net.name());
        ExploreStatus {
            consented: self.consented(),
            installed: self.store(net).installed(),
            directory: net.name().to_owned(),
            source_host: source().ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default(),
            checked_at: c.and_then(|c| c.at),
            last_error: c.and_then(|c| c.error),
        }
    }

    fn record(&self, net: ExploreNet, error: Option<SyncError>) {
        let mut checked = self.checked.lock().unwrap_or_else(|p| p.into_inner());
        checked.insert(net.name(), Checked { at: Some(now()), error });
    }

    /// `Ok(false)` when the directory was checked recently and not asked about again.
    async fn sync(&self, net: ExploreNet, force: bool) -> Result<bool, SyncError> {
        let store = self.store(net);
        let (meta_url, media_url) = {
            let base = source().map_err(|_| SyncError::BadMetadata)?;
            net.urls(base.as_str())
        };
        let client = self.client().map_err(|_| SyncError::Offline)?;
        let recent = {
            let checked = self.checked.lock().unwrap_or_else(|p| p.into_inner());
            checked
                .get(net.name())
                .and_then(|c| c.at.filter(|_| c.error.is_none()))
                .is_some_and(|at| now().saturating_sub(at) < RECHECK.as_secs())
        };
        if recent && !force && store.installed().is_some() {
            return Ok(false);
        }
        let meta = fetch_metadata(client, &meta_url).await?;
        if store.is_current(&meta) {
            return Ok(true);
        }
        store.prepare_dir()?;
        let path = store.download_path();
        download(client, &media_url, &path, &meta).await?;
        tauri::async_runtime::spawn_blocking(move || store.install(&path, &meta, now()))
            .await
            .map_err(|_| SyncError::Storage)??;
        Ok(true)
    }

    async fn query<T: Send + 'static>(
        &self,
        net: ExploreNet,
        f: impl FnOnce(&Store) -> Result<T, QueryError> + Send + 'static,
    ) -> Result<T, AppError> {
        let store = self.store(net);
        tauri::async_runtime::spawn_blocking(move || f(&store))
            .await
            .map_err(|e| AppError::invalid_argument(e.to_string()))?
            .map_err(|e| AppError::invalid_argument(e.to_string()))
    }

    /// The logos of `url`'s host: the directory's own, CTX's with `ctx`, PiggyCards' with `piggy`.
    fn logos_at(&self, url: &Url, ctx: bool, piggy: bool) -> Option<&Logos> {
        self.logos
            .iter()
            .zip([true, ctx, piggy])
            .find(|((host, _), may_read)| *may_read && host.allows(url))
            .map(|((_, logos), _)| logos)
    }

    async fn logo(&self, net: ExploreNet, merchant_id: String, ctx: bool, piggy: bool) -> Result<Option<String>, AppError> {
        let id = merchant_id.clone();
        let Some(raw) = self.query(net, move |s| s.logo_url(&id)).await? else { return Ok(None) };
        let Ok(url) = Url::parse(raw.trim()) else { return Ok(None) };
        let Some(logos) = self.logos_at(&url, ctx, piggy) else { return Ok(None) };
        logos.merge_sources(HashMap::from([(merchant_id.clone(), url)])).await;
        let client = self.client()?;
        Ok(logos
            .logo_cached(client, &merchant_id, Some(&self.logo_dir), || self.consented())
            .await)
    }
}

async fn open_url(url: String) -> Result<(), AppError> {
    // Detached: xdg-open can wait on the browser, and a command must not.
    tauri::async_runtime::spawn_blocking(move || crate::shell::open_detached(&url))
        .await
        .map_err(open_failed)?
        .map_err(open_failed)
}

async fn fetch_metadata(client: &Client, url: &str) -> Result<RemoteMeta, SyncError> {
    let response = client
        .get(url)
        .timeout(METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|_| SyncError::Offline)?;
    if response.status() != StatusCode::OK {
        return Err(SyncError::Refused);
    }
    if response.content_length().is_some_and(|n| n > 64 * 1024) {
        return Err(SyncError::BadMetadata);
    }
    let body = response.bytes().await.map_err(|_| SyncError::Offline)?;
    if body.len() > 64 * 1024 {
        return Err(SyncError::BadMetadata);
    }
    dw_explore::parse_metadata(&body)
}

async fn download(client: &Client, url: &str, path: &Path, meta: &RemoteMeta) -> Result<(), SyncError> {
    use std::io::Write as _;
    let mut response = client
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|_| SyncError::Offline)?;
    if response.status() != StatusCode::OK {
        return Err(SyncError::Refused);
    }
    if response.content_length().is_some_and(|n| n > meta.size) {
        return Err(SyncError::TooLarge);
    }
    let _ = std::fs::remove_file(path);
    let mut file = dw_fs::create_new_owner_only(path).map_err(|_| SyncError::Storage)?;
    let mut total = 0u64;
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(_) => {
                let _ = std::fs::remove_file(path);
                return Err(SyncError::Truncated);
            }
        };
        total += chunk.len() as u64;
        if total > meta.size {
            let _ = std::fs::remove_file(path);
            return Err(SyncError::TooLarge);
        }
        file.write_all(&chunk).map_err(|_| SyncError::Storage)?;
    }
    file.sync_all().map_err(|_| SyncError::Storage)
}

/// A website the directory lists, as a URL the browser may open: http or https,
/// a host with a dot, no credentials. A bare host gets `https://`.
pub(crate) fn website_url(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") { raw.to_owned() } else { format!("https://{raw}") };
    let url = Url::parse(&with_scheme).ok()?;
    let host = url.host_str()?;
    ((url.scheme() == "https" || url.scheme() == "http")
        && host.contains('.')
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// A `tel:` URL from a listed number: its digits, with a leading + kept.
pub(crate) fn tel_url(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if !(3..=20).contains(&digits.len()) {
        return None;
    }
    let plus = if raw.trim_start().starts_with('+') { "+" } else { "" };
    Some(format!("tel:{plus}{digits}"))
}

/// Directions to a coordinate: the OS's own maps where it has a URL for
/// them, a maps website elsewhere.
pub(crate) fn directions_url(c: Coord, name: &str) -> String {
    let label: String = url_encode(name);
    if cfg!(target_os = "android") {
        format!("geo:{},{}?q={},{}({label})", c.lat, c.lon, c.lat, c.lon)
    } else if cfg!(any(target_os = "macos", target_os = "ios")) {
        format!("https://maps.apple.com/?daddr={},{}&q={label}", c.lat, c.lon)
    } else {
        format!("https://www.google.com/maps/dir/?api=1&destination={},{}", c.lat, c.lon)
    }
}

fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes().take(120) {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn checked_id(id: &str) -> Result<(), AppError> {
    if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
        return Err(AppError::invalid_argument("A merchant id is 1 to 128 characters."));
    }
    Ok(())
}

/// Whether the device's in-app browser took `url` (a phone keeps the user in
/// the app). A desktop, a plugin without the method or any failure leaves it
/// to the system browser.
fn opened_in_app(device: &dyn crate::shell::device::NativeDevice, url: &str) -> bool {
    use crate::shell::device::DeviceError;
    if !url.starts_with("https://") {
        return false;
    }
    match device.open_in_app(url) {
        Ok(()) => true,
        Err(DeviceError::Unsupported) => false,
        Err(DeviceError::Failed(why)) => {
            eprintln!("dashpay: in-app browser: {why}; the system browser opens it");
            false
        }
    }
}

fn open_failed(e: impl ToString) -> AppError {
    AppError::app(AppCode::ExplorerOpen, e.to_string())
}

commands! {
    /// Whether the user agreed to Explore's download, and the directory this
    /// network reads: downloaded or not, when it was last checked and why
    /// the last check failed.
    #[facade()]
    fn explore_status(state) -> ExploreStatus {
        let net = net_of(&state.window_network());
        Ok(explore(&state.data_root).status(net))
    }

    /// Records the user's answer to the download disclosure. No deletes the
    /// downloaded directories of every network and their logos.
    #[facade()]
    fn explore_consent(state, agreed: bool) -> ExploreStatus {
        let net = net_of(&state.window_network());
        let ex = explore(&state.data_root);
        if agreed {
            dw_fs::create_private_dir(&ex.dir).map_err(|e| AppError::invalid_argument(e.to_string()))?;
            std::fs::write(ex.consent_path(), b"").map_err(|e| AppError::invalid_argument(e.to_string()))?;
        } else {
            let _guard = ex.sync.lock().await;
            for store in [&ex.mainnet, &ex.testnet] {
                store.remove().map_err(|e| AppError::invalid_argument(e.to_string()))?;
            }
            match std::fs::remove_file(ex.consent_path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(AppError::invalid_argument(e.to_string()));
                }
                _ => {}
            }
            let _ = std::fs::remove_dir_all(&ex.logo_dir);
            ex.checked.lock().unwrap_or_else(|p| p.into_inner()).clear();
        }
        Ok(ex.status(net))
    }

    /// Checks the published directory and downloads it when it is newer than
    /// the one here (or none is here). Without `force`, a directory checked
    /// in the last six hours is not asked about again. A failure keeps the
    /// directory in use and is reported in `lastError`, not as an error.
    /// Refused (`invalid_argument`) before the user agreed.
    #[facade()]
    fn explore_sync(state, force: bool) -> ExploreStatus {
        let net = net_of(&state.window_network());
        let ex = explore(&state.data_root);
        if !ex.consented() {
            return Err(AppError::invalid_argument("The directory download was not agreed to."));
        }
        let _guard = ex.sync.lock().await;
        if !ex.consented() {
            return Ok(ex.status(net));
        }
        match ex.sync(net, force).await {
            Ok(false) => {}
            Ok(true) => ex.record(net, None),
            Err(e) => ex.record(net, Some(e)),
        }
        Ok(ex.status(net))
    }

    /// Merchants, one row per brand, nearest location first when `at` is given.
    #[facade()]
    fn explore_merchants(state, query: MerchantQuery) -> MerchantPage {
        let net = net_of(&state.window_network());
        explore(&state.data_root).query(net, move |s| s.merchants(&query)).await
    }

    /// One merchant: links, gift card sellers and up to 30 locations.
    #[facade()]
    fn explore_merchant(state, merchant_id: String, at: Option<Coord>) -> Option<MerchantDetail> {
        checked_id(&merchant_id)?;
        let net = net_of(&state.window_network());
        explore(&state.data_root).query(net, move |s| s.merchant(&merchant_id, at)).await
    }

    /// ATMs that buy or sell Dash.
    #[facade()]
    fn explore_atms(state, query: AtmQuery) -> AtmPage {
        let net = net_of(&state.window_network());
        explore(&state.data_root).query(net, move |s| s.atms(&query)).await
    }

    /// Cities, or the area of a ZIP code, from the directory's own addresses.
    #[facade()]
    fn explore_places(state, text: String) -> Vec<Place> {
        let net = net_of(&state.window_network());
        explore(&state.data_root).query(net, move |s| s.places(&text)).await
    }

    /// The states, provinces and regions merchants are in.
    #[facade()]
    fn explore_territories(state) -> Vec<String> {
        let net = net_of(&state.window_network());
        explore(&state.data_root).query(net, |s| s.territories()).await
    }

    /// A merchant's logo as a PNG `data:` URL; `null` when it has none that loads. One on a gift
    /// card seller's host is fetched only with `ctx` or `piggy`: that seller is on and agreed to.
    #[facade()]
    fn explore_logo(state, merchant_id: String, ctx: bool, piggy: bool) -> Option<String> {
        checked_id(&merchant_id)?;
        let net = net_of(&state.window_network());
        let ex = explore(&state.data_root);
        if !ex.consented() {
            return Ok(None);
        }
        ex.logo(net, merchant_id, ctx, piggy).await
    }

    /// Opens a merchant's or ATM's website, phone number or directions in the
    /// OS. The URL is built here from the directory's row; `invalid_argument`
    /// when the row has no such detail.
    #[facade()]
    fn explore_open(state, kind: RowKind, id: i64, action: ExploreAction) -> () {
        let net = net_of(&state.window_network());
        let contact = explore(&state.data_root)
            .query(net, move |s| s.contact(kind, id))
            .await?
            .ok_or_else(|| AppError::invalid_argument("No such place in the directory."))?;
        let url = match action {
            ExploreAction::Website => contact.website.as_deref().and_then(website_url).map(String::from),
            ExploreAction::Call => contact.phone.as_deref().and_then(tel_url),
            ExploreAction::Directions => contact.coord.map(|c| directions_url(c, &contact.name)),
        }
        .ok_or_else(|| AppError::invalid_argument("The directory lists no such detail for this place."))?;
        open_url(url).await
    }

    /// Opens a Buy Dash provider's site in the system browser. The faucet is
    /// testnet's only (`invalid_argument` on any other network).
    #[facade()]
    fn explore_open_buy(state, provider: BuyProvider) -> () {
        let url = buy_url(provider, &state.window_network())
            .ok_or_else(|| AppError::invalid_argument("The faucet gives test Dash on testnet only."))?;
        let device = state.shell.device();
        if tauri::async_runtime::spawn_blocking(move || opened_in_app(&*device, url))
            .await
            .unwrap_or(false)
        {
            return Ok(());
        }
        open_url(url.to_owned()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sellers_logo_host_waits_for_the_users_agreement() {
        let dir = tempfile::tempdir().unwrap();
        let ex = explore(dir.path());
        let at = |raw: &str, ctx, piggy| ex.logos_at(&Url::parse(raw).unwrap(), ctx, piggy).is_some();
        let own = "https://storage.googleapis.com/dash-wallet-firebase.appspot.com/explore/a.png";
        let ctx = "https://ctx-spend.s3.us-west-2.amazonaws.com/0/abc";
        let piggy = "https://piggy.cards/image/a.png";
        assert!(at(own, false, false));
        assert!(at(ctx, true, false) && !at(ctx, false, true));
        assert!(at(piggy, false, true) && !at(piggy, true, false));
    }

    #[test]
    fn websites_are_checked_and_completed() {
        assert_eq!(website_url("cloudzy.example").unwrap().as_str(), "https://cloudzy.example/");
        assert_eq!(website_url(" https://bean.example/x ").unwrap().as_str(), "https://bean.example/x");
        assert!(website_url("javascript:alert(1)").is_none());
        assert!(website_url("file:///etc/passwd").is_none());
        assert!(website_url("https://user:pw@bean.example").is_none());
        assert!(website_url("localhost").is_none());
    }

    #[test]
    fn buy_pages_fall_back_to_the_system_browser() {
        use crate::shell::device::{DeviceError, DeviceInfo, DeviceResult, NativeDevice};
        struct Browser(Option<DeviceError>, std::sync::Mutex<Vec<String>>);
        impl NativeDevice for Browser {
            fn info(&self) -> DeviceInfo {
                DeviceInfo::desktop()
            }
            fn open_in_app(&self, url: &str) -> DeviceResult<()> {
                self.1.lock().unwrap().push(url.to_owned());
                self.0.clone().map_or(Ok(()), Err)
            }
        }
        let works = Browser(None, Default::default());
        assert!(opened_in_app(&works, "https://uphold.com/"));
        assert!(!opened_in_app(&works, "http://uphold.com/"));
        assert_eq!(*works.1.lock().unwrap(), ["https://uphold.com/"]);
        // A plugin without the method answers with a failure, not "unsupported".
        let missing = Browser(Some(DeviceError::Failed("no method openInApp".into())), Default::default());
        assert!(!opened_in_app(&missing, "https://uphold.com/"));
        assert!(!opened_in_app(&crate::shell::device::Desktop, "https://uphold.com/"));
    }

    #[test]
    fn phone_numbers_become_tel_urls() {
        assert_eq!(tel_url("+1 (212) 555-0100").as_deref(), Some("tel:+12125550100"));
        assert_eq!(tel_url("58 (212) 735 80 08").as_deref(), Some("tel:582127358008"));
        assert!(tel_url("n/a").is_none());
    }

    #[test]
    fn directions_name_the_coordinate() {
        let url = directions_url(Coord { lat: 40.758, lon: -73.9855 }, "Bean & Co");
        assert!(url.contains("40.758,-73.9855"), "{url}");
        assert!(!url.contains(' '), "{url}");
        assert_eq!(url_encode("Bean & Co"), "Bean%20%26%20Co");
    }

    #[test]
    fn buy_links_are_fixed_and_the_faucet_is_testnet_only() {
        assert_eq!(buy_url(BuyProvider::Faucet, &DashNetwork::Testnet), Some("https://faucet.testnet.networks.dash.org/"));
        assert_eq!(buy_url(BuyProvider::Faucet, &DashNetwork::Mainnet), None);
        assert!(buy_url(BuyProvider::Topper, &DashNetwork::Mainnet).unwrap().starts_with("https://"));
    }

    #[test]
    fn the_source_is_https_or_loopback() {
        // Read without the variable set: the bucket.
        assert_eq!(source().unwrap().as_str(), dw_explore::OBJECT_BASE);
    }
}
