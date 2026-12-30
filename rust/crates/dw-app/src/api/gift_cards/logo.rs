//! Merchant logos for the gift card catalogs. The webview loads no remote
//! content (DASHPAY §3.8), so the backend fetches each logo with the
//! provider's HTTP client, checks the source against the provider's logo
//! host, decodes it and hands the renderer a re-encoded PNG `data:` URL.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use dashcore::hashes::sha256;
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Limits};
use reqwest::{Client, StatusCode, Url, header};

pub(crate) const MAX_BYTES: usize = 512 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SIDE: u32 = 1024;
const MAX_ALLOC: u64 = 32 << 20;
const SIDE: u32 = 96;
const MAX_CACHED: usize = 2048;
const MAX_DISK_PNG_BYTES: u64 = 64 * 1024;
const MAX_NAMES: usize = 8192;
const MAX_NAMES_BYTES: u64 = 2 << 20;
const PARALLEL: usize = 6;
const SOURCES_RETRY: Duration = Duration::from_secs(60);
const PREFIX: &str = "data:image/png;base64,";
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Where a provider serves its logos.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LogoHost {
    pub scheme: &'static str,
    pub host: &'static str,
    pub port: Option<u16>,
    pub path: &'static str,
    /// Another host and path prefix the provider also serves logos from.
    pub also: Option<(&'static str, &'static str)>,
}

pub(crate) const PIGGY: LogoHost = LogoHost {
    scheme: "https",
    host: "piggy.cards",
    port: None,
    path: "/image/",
    also: None,
};

pub(crate) const CTX: LogoHost = LogoHost {
    scheme: "https",
    host: "ctx-spend.s3.us-west-2.amazonaws.com",
    port: None,
    path: "/",
    also: None,
};

pub(crate) const BITREFILL: LogoHost = LogoHost {
    scheme: "https",
    host: "cdn.bitrefill.com",
    port: None,
    path: "/primg/",
    also: None,
};

pub(crate) const CARDSRELAY: LogoHost = LogoHost {
    scheme: "https",
    host: "ops.cardsrelay.com",
    port: None,
    path: "/files/",
    also: Some(("assets.cardsrelay.com", "/")),
};

impl LogoHost {
    pub(crate) fn allows(&self, url: &Url) -> bool {
        url.scheme() == self.scheme
            && url.port() == self.port
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && std::iter::once((self.host, self.path))
                .chain(self.also)
                .any(|(host, path)| url.host_str() == Some(host) && url.path().starts_with(path))
    }

    pub(crate) fn parse(&self, raw: &str) -> Option<Url> {
        Url::parse(raw.trim()).ok().filter(|url| self.allows(url))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogoError {
    Refused,
    Unreachable,
    Status,
    /// A rate limit or a server error: worth asking again later.
    Busy,
    Oversize,
    NotImage,
}

/// Fetches `url` with `client` and re-encodes it as PNG bytes. `client` must
/// not follow redirects; a redirected answer is refused, but a following
/// client would still have requested its target.
pub(crate) async fn fetch_png(
    client: &Client,
    host: &LogoHost,
    url: &Url,
) -> Result<Vec<u8>, LogoError> {
    if !host.allows(url) {
        return Err(LogoError::Refused);
    }
    let mut response = client
        .get(url.clone())
        .timeout(TIMEOUT)
        .header(header::ACCEPT, "image/png, image/jpeg, image/gif")
        .send()
        .await
        .map_err(|_| LogoError::Unreachable)?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        return Err(LogoError::Busy);
    }
    if status != StatusCode::OK || response.url() != url {
        return Err(LogoError::Status);
    }
    if response.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(LogoError::Oversize);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| LogoError::Unreachable)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(LogoError::Oversize);
        }
        bytes.extend_from_slice(&chunk);
    }
    tauri::async_runtime::spawn_blocking(move || reencode_png(&bytes))
        .await
        .map_err(|_| LogoError::NotImage)?
}

#[cfg(test)]
pub(crate) async fn fetch(client: &Client, host: &LogoHost, url: &Url) -> Result<String, LogoError> {
    fetch_png(client, host, url).await.map(|png| to_data_url(&png))
}

fn to_data_url(png: &[u8]) -> String {
    format!("{PREFIX}{}", STANDARD.encode(png))
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(PNG_MAGIC) {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else {
        None
    }
}

/// Decodes a PNG, JPEG or GIF (its first frame) and writes it again as a
/// PNG of at most `SIDE` pixels a side.
pub(crate) fn reencode_png(bytes: &[u8]) -> Result<Vec<u8>, LogoError> {
    let format = sniff(bytes).ok_or(LogoError::NotImage)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoded = catch_unwind(AssertUnwindSafe(|| reader.decode()))
        .map_err(|_| LogoError::NotImage)?
        .map_err(|_| LogoError::NotImage)?;
    let image = if decoded.width() > SIDE || decoded.height() > SIDE {
        decoded.resize(SIDE, SIDE, FilterType::Triangle)
    } else {
        decoded
    };
    let mut png = Vec::new();
    image
        .to_rgba8()
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|_| LogoError::NotImage)?;
    Ok(png)
}

#[cfg(test)]
pub(crate) fn reencode(bytes: &[u8]) -> Result<String, LogoError> {
    reencode_png(bytes).map(|png| to_data_url(&png))
}

const CACHE_FILE_PREFIX: &str = "logo-";
const CACHE_FILE_SUFFIX: &str = ".png";

fn is_cache_filename(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(CACHE_FILE_PREFIX) else {
        return false;
    };
    let Some(hex_part) = rest.strip_suffix(CACHE_FILE_SUFFIX) else {
        return false;
    };
    hex_part.len() == 64 && hex_part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn disk_filename(url: &Url) -> String {
    let digest = sha256::Hash::hash(url.as_str().as_bytes());
    format!("{CACHE_FILE_PREFIX}{digest}{CACHE_FILE_SUFFIX}")
}

fn is_valid_cached_png(bytes: &[u8]) -> bool {
    if bytes.is_empty()
        || bytes.len() as u64 > MAX_DISK_PNG_BYTES
        || !bytes.starts_with(PNG_MAGIC)
    {
        return false;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE);
    limits.max_image_height = Some(SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    reader.limits(limits);
    catch_unwind(AssertUnwindSafe(|| reader.decode()))
        .ok()
        .and_then(Result::ok)
        .is_some_and(|img| img.width() > 0 && img.width() <= SIDE && img.height() > 0 && img.height() <= SIDE)
}

fn read_disk_cache(dir: &Path, url: &Url) -> Option<String> {
    let cache = dw_fs::PrivateCacheDir::open(dir, false).ok()?;
    let name = disk_filename(url);
    match cache.read_file_checked(&name, MAX_DISK_PNG_BYTES).ok()? {
        dw_fs::CacheRead::InvalidSize(id) => {
            let _ = cache.unlink_if_matches(&name, id);
            None
        }
        dw_fs::CacheRead::Hit(bytes, id) => {
            if !is_valid_cached_png(&bytes) {
                let _ = cache.unlink_if_matches(&name, id);
                return None;
            }
            Some(to_data_url(&bytes))
        }
    }
}

fn prune_disk_cache(cache: &dw_fs::PrivateCacheDir) {
    let Ok(entries) = cache.list_regular_files() else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, String)> = entries
        .into_iter()
        .filter(|(name, _)| is_cache_filename(name))
        .map(|(name, mtime)| (mtime, name))
        .collect();
    if files.len() <= MAX_CACHED {
        return;
    }
    files.sort_by_key(|(mtime, _)| *mtime);
    for (_, name) in files.iter().take(files.len() - MAX_CACHED) {
        let _ = cache.unlink_regular(name);
    }
}

pub(super) fn write_disk_cache(dir: &Path, url: &Url, png: &[u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    static PUBLISHED: AtomicU64 = AtomicU64::new(0);
    if png.is_empty() || png.len() as u64 > MAX_DISK_PNG_BYTES || !png.starts_with(PNG_MAGIC) {
        return;
    }
    let Ok(cache) = dw_fs::PrivateCacheDir::open(dir, true) else {
        return;
    };
    let final_name = disk_filename(url);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("logo-tmp.{}.{seq}", std::process::id());
    if cache
        .write_new_exclusive(&tmp_name, &final_name, png)
        .is_ok()
    {
        let published = PUBLISHED.fetch_add(1, Ordering::Relaxed);
        if published.is_multiple_of(64) {
            prune_disk_cache(&cache);
        }
    }
}

/// The merchants of catalogs by [`name_key`]: where each one's logo is, or
/// `None` for a name two of them have, as whose logo it is can't be told.
type Names = HashMap<String, Option<String>>;

/// A merchant's name as a lookup key: its words, without case and punctuation, an amount's "$" as a word.
fn name_key(name: &str) -> String {
    let plain = name.to_lowercase().replace("&amp;", "&").replace('$', " usd ").replace(['\'', '’', '‘'], "");
    plain.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

/// `key` without its last word, when a seller adds that word to a merchant's name for
/// a card of it: "Amazon digital gift card 5 USD (Instant Delivery)".
fn without_card_word(key: &str) -> Option<&str> {
    const CARD_WORDS: [&str; 17] = [
        "e", "egift", "gift", "digital", "physical", "card", "cards", "voucher", "vouchers", "instant", "delivery", "us", "usa", "uk", "usd", "gbp", "eur",
    ];
    let (merchant, added) = key.rsplit_once(' ')?;
    (CARD_WORDS.contains(&added) || added.bytes().all(|b| b.is_ascii_digit())).then_some(merchant)
}

fn add_name(names: &mut Names, key: &str, address: &str) {
    let address = Some(address.to_owned());
    names.entry(key.to_owned()).and_modify(|known| if *known != address { *known = None }).or_insert(address);
}

fn read_names(dir: &Path, file: &str) -> Option<Names> {
    let cache = dw_fs::PrivateCacheDir::open(dir, false).ok()?;
    match cache.read_file_checked(file, MAX_NAMES_BYTES).ok()? {
        dw_fs::CacheRead::Hit(bytes, _) => serde_json::from_slice(&bytes).ok(),
        dw_fs::CacheRead::InvalidSize(_) => None,
    }
}

fn write_names(dir: &Path, file: &str, names: &Names) {
    let Ok(bytes) = serde_json::to_vec(names) else { return };
    if bytes.len() as u64 > MAX_NAMES_BYTES {
        return;
    }
    if let Ok(cache) = dw_fs::PrivateCacheDir::open(dir, true) {
        let _ = cache.replace_file(&format!("names-tmp.{}.{file}", std::process::id()), file, &bytes);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sources {
    Stale,
    Loaded,
    Failed(tokio::time::Instant),
}

/// The logos of one provider's catalog: the source of each brand's logo,
/// kept from the last catalog, with an in-memory and persistent disk cache
/// of re-encoded PNGs so icons survive restarts without re-downloading.
pub(crate) struct Logos {
    host: LogoHost,
    loaded: tokio::sync::Mutex<Sources>,
    sources: Mutex<HashMap<String, Url>>,
    cache: Mutex<HashMap<Url, Option<String>>>,
    /// Addresses `on_disk` found no logo for; one downloaded later goes into `cache`.
    absent: Mutex<HashSet<Url>>,
    /// The merchants of the catalogs read so far, for an order that keeps only the name;
    /// `None` until first used.
    names: tokio::sync::Mutex<Option<Names>>,
    /// The file that keeps `names` across restarts, beside the logos.
    names_file: Option<&'static str>,
    parallel: tokio::sync::Semaphore,
}

impl Logos {
    pub(crate) fn new(host: LogoHost) -> Self {
        Self {
            host,
            loaded: tokio::sync::Mutex::new(Sources::Stale),
            sources: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            absent: Mutex::new(HashSet::new()),
            names: tokio::sync::Mutex::new(None),
            names_file: None,
            parallel: tokio::sync::Semaphore::new(PARALLEL),
        }
    }

    pub(crate) fn with_names(host: LogoHost, file: &'static str) -> Self {
        Self { names_file: Some(file), ..Self::new(host) }
    }

    /// The merchant list was loaded again: the next logo reloads the sources.
    pub(crate) fn catalog_changed(&self) {
        if let Ok(mut loaded) = self.loaded.try_lock() {
            *loaded = Sources::Stale;
        }
    }

    /// Marks sources loaded with `sources` directly (e.g. when a catalog call
    /// already returned them).
    pub(crate) async fn set_sources(&self, sources: HashMap<String, Url>) {
        let mut loaded = self.loaded.lock().await;
        self.remember(sources);
        *loaded = Sources::Loaded;
    }

    /// Where the last catalog says `brand`'s logo is, for an order to keep.
    pub(crate) fn address(&self, brand: &str) -> Option<String> {
        self.sources.lock().unwrap_or_else(|p| p.into_inner()).get(brand).map(Url::to_string)
    }

    /// The logo at `address`, when this computer has it: nothing is contacted,
    /// and the disk is read once a run.
    pub(crate) async fn on_disk(&self, address: &str, dir: &Path) -> Option<String> {
        let url = self.host.parse(address)?;
        if let Some(cached) = self.cached(&url) {
            return cached;
        }
        if self.absent().contains(&url) {
            return None;
        }
        let (dir, wanted) = (dir.to_owned(), url.clone());
        let logo = tauri::async_runtime::spawn_blocking(move || read_disk_cache(&dir, &wanted)).await.ok().flatten();
        if logo.is_some() {
            self.insert_cache(url, logo.clone());
        } else {
            self.absent().insert(url);
        }
        logo
    }

    /// Keeps where a catalog says each named merchant's logo is, with what
    /// earlier catalogs said of the names it no longer has.
    pub(crate) async fn remember_names(&self, catalog: Vec<(String, Url)>, dir: &Path) {
        let (mut named, mut shortened) = (Names::new(), Names::new());
        for (name, url) in catalog.iter().filter(|(_, url)| self.host.allows(url)) {
            let key = name_key(name);
            add_name(&mut named, &key, url.as_str());
            // An order may name a card of the merchant this catalog doesn't list, of another amount.
            // A number alone may be the merchant's own: "Forever 21".
            if let Some(merchant) = std::iter::successors(without_card_word(&key), |key| without_card_word(key)).last()
                && key[merchant.len()..].contains(char::is_alphabetic)
            {
                add_name(&mut shortened, merchant, url.as_str());
            }
        }
        named.remove("");
        shortened.extend(named);
        let mut names = self.names.lock().await;
        let known = self.known_names(&mut names, dir).await;
        let before = known.clone();
        if known.len() + shortened.len() > MAX_NAMES {
            known.clear();
        }
        known.extend(shortened);
        if let Some(file) = self.names_file
            && *known != before
        {
            let (dir, known) = (dir.to_owned(), known.clone());
            let _ = tauri::async_runtime::spawn_blocking(move || write_names(&dir, file, &known)).await;
        }
    }

    /// Where a catalog read before said the logo of the merchant `name` is.
    pub(crate) async fn address_named(&self, name: &str, dir: &Path) -> Option<String> {
        let mut names = self.names.lock().await;
        let known = self.known_names(&mut names, dir).await;
        let key = name_key(name);
        std::iter::successors(Some(key.as_str()), |key| without_card_word(key)).find_map(|key| known.get(key)).cloned().flatten()
    }

    async fn known_names<'a>(&self, names: &'a mut Option<Names>, dir: &Path) -> &'a mut Names {
        if names.is_none() {
            *names = match self.names_file {
                Some(file) => {
                    let dir = dir.to_owned();
                    tauri::async_runtime::spawn_blocking(move || read_names(&dir, file)).await.ok().flatten()
                }
                None => None,
            };
        }
        names.get_or_insert_default()
    }

    /// Merges additional brand logo sources without discarding earlier countries.
    pub(crate) async fn merge_sources(&self, mut sources: HashMap<String, Url>) {
        sources.retain(|_, url| self.host.allows(url));
        let mut loaded = self.loaded.lock().await;
        self.sources
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(sources);
        *loaded = Sources::Loaded;
    }

    #[cfg(test)]
    pub(crate) fn has_source(&self, id: &str) -> bool {
        self.sources.lock().unwrap().contains_key(id)
    }

    /// Loads the logo sources with `load` unless they are loaded, or their
    /// last load failed less than a minute ago. One load runs at a time;
    /// the logos asked for meanwhile wait for it.
    pub(crate) async fn load_sources<F, Fut>(&self, load: F)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Option<HashMap<String, Url>>>,
    {
        let mut loaded = self.loaded.lock().await;
        let now = tokio::time::Instant::now();
        match *loaded {
            Sources::Loaded => return,
            Sources::Failed(at) if now < at + SOURCES_RETRY => return,
            _ => {}
        }
        *loaded = match load().await {
            Some(sources) => {
                self.remember(sources);
                Sources::Loaded
            }
            None => Sources::Failed(now),
        };
    }

    /// Replaces the brands' logo sources with a new catalog's.
    pub(crate) fn remember(&self, mut sources: HashMap<String, Url>) {
        sources.retain(|_, url| self.host.allows(url));
        *self.sources.lock().unwrap_or_else(|p| p.into_inner()) = sources;
    }

    /// The brand's logo as a PNG `data:` URL, or `None` when it has none
    /// that loads and decodes. Checks memory cache, then optional persistent
    /// `cache_dir` on disk, before fetching over the network.
    pub(crate) async fn logo_cached(
        &self,
        client: &Client,
        brand: &str,
        cache_dir: Option<&Path>,
        still_allowed: impl Fn() -> bool,
    ) -> Option<String> {
        let url = (self.sources.lock().unwrap_or_else(|p| p.into_inner()))
            .get(brand)
            .cloned()?;
        if let Some(cached) = self.cached(&url) {
            return cached;
        }
        if let Some(dir) = cache_dir {
            let dir_owned = dir.to_path_buf();
            let url_owned = url.clone();
            if let Ok(Some(from_disk)) =
                tauri::async_runtime::spawn_blocking(move || read_disk_cache(&dir_owned, &url_owned))
                    .await
            {
                self.insert_cache(url, Some(from_disk.clone()));
                return Some(from_disk);
            }
        }
        let _permit = self.parallel.acquire().await.ok()?;
        if let Some(cached) = self.cached(&url) {
            return cached;
        }
        if !still_allowed() {
            return None;
        }
        let result = fetch_png(client, &self.host, &url).await;
        let logo = match &result {
            Ok(png) => {
                if let Some(dir) = cache_dir {
                    let dir_owned = dir.to_path_buf();
                    let url_owned = url.clone();
                    let png_owned = png.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || {
                        write_disk_cache(&dir_owned, &url_owned, &png_owned);
                    })
                    .await;
                }
                Some(to_data_url(png))
            }
            Err(_) => None,
        };
        if !matches!(result, Err(LogoError::Unreachable | LogoError::Busy)) {
            self.insert_cache(url, logo.clone());
        }
        logo
    }

    #[cfg(test)]
    pub(crate) async fn logo(
        &self,
        client: &Client,
        brand: &str,
        still_allowed: impl Fn() -> bool,
    ) -> Option<String> {
        self.logo_cached(client, brand, None, still_allowed).await
    }

    fn insert_cache(&self, url: Url, value: Option<String>) {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if cache.len() >= MAX_CACHED {
            cache.clear();
        }
        self.absent().remove(&url);
        cache.insert(url, value);
    }

    fn absent(&self) -> std::sync::MutexGuard<'_, HashSet<Url>> {
        self.absent.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn cached(&self, url: &Url) -> Option<Option<String>> {
        (self.cache.lock().unwrap_or_else(|p| p.into_inner()))
            .get(url)
            .cloned()
    }
}

#[cfg(test)]
mod tests;
