//! Opt-in updates from the signed GitHub Releases feeds (PK-03). The build,
//! the install and the user each have to allow them, and the user picks the
//! track: stable releases, or release candidates as well
//! (docs/release/updater.md). Stable releases come from a manifest the
//! owner signs offline with the OpenPGP key pinned at build time (#1929,
//! docs/release/STABLE-UPDATES.md); release candidates from CI's minisign
//! feed.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_updater::UpdaterExt;
use ts_rs::TS;

use dw_update_manifest::{Offer, OwnerKey, Rejection};

use crate::error::{AppCode, AppError};

#[cfg(target_os = "linux")]
mod appimage;

/// The stable channel's feed: the owner-signed manifest of the newest full
/// release, with its detached signature at [`STABLE_SIGNATURE_URL`].
/// GitHub's "latest" is never a pre-release or a draft. A stable release
/// carries no `latest.json`: copies of 0.3.0 read that one, with a key that
/// must never sign again.
pub const FEED_URL: &str =
    "https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json";
pub const STABLE_SIGNATURE_URL: &str =
    "https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json.asc";

/// The owner's OpenPGP public keys and their fingerprints, pinned at build
/// time (`ci/release/pin-release-keys.sh`): the release key, which also
/// signs `SHA256SUMS.asc`, and the offline backup key. A stable manifest
/// signed by either is accepted. Without them stable updates are off.
const RELEASE_KEY: &str = include_str!("../../../../docs/release/release-key.asc");
const RELEASE_BACKUP_KEY: &str = include_str!("../../../../docs/release/release-backup-key.asc");
const SIGNING_IDENTITIES: &str = include_str!("../../../../docs/release/signing-identities.json");

/// The owner keys in `release` and `backup`, with the fingerprints
/// `identities` pins (`pgp_fingerprint`, and `pgp_backup_fingerprint` when
/// set). Every key named must pin, and none may be CI's key
/// (`ci_pgp_fingerprint`).
pub(crate) fn pin_owner_keys(
    release: &str,
    backup: &str,
    identities: &str,
) -> Result<Vec<OwnerKey>, Rejection> {
    let ids: Value = serde_json::from_str(identities)
        .map_err(|e| Rejection::Unpinned(format!("signing-identities.json: {e}")))?;
    let field = |name: &str| ids.get(name).and_then(Value::as_str).unwrap_or_default();
    let ci = field("ci_pgp_fingerprint");
    let mut keys = vec![OwnerKey::pinned(release, field("pgp_fingerprint"), &[ci])?];
    if !field("pgp_backup_fingerprint").is_empty() {
        keys.push(OwnerKey::pinned(
            backup,
            field("pgp_backup_fingerprint"),
            &[ci, keys[0].fingerprint()],
        )?);
    }
    Ok(keys)
}

/// The owner keys this build pins, if it pins them.
pub fn owner_keys() -> Result<&'static [OwnerKey], &'static Rejection> {
    static KEYS: OnceLock<Result<Vec<OwnerKey>, Rejection>> = OnceLock::new();
    KEYS.get_or_init(|| pin_owner_keys(RELEASE_KEY, RELEASE_BACKUP_KEY, SIGNING_IDENTITIES))
        .as_ref()
        .map(Vec::as_slice)
}

/// The release-candidate channel's feed: `candidate/latest.json` on the
/// branch `update-feed`, which CI replaces on every release candidate tag
/// (never with an older version). It is not a release asset, so published
/// releases can be immutable.
pub const CANDIDATE_FEED_URL: &str =
    "https://raw.githubusercontent.com/dashpay/dashpay-desktop/update-feed/candidate/latest.json";

/// The candidate updater public key (minisign key ID 204CD5E2247145F9), as
/// `tauri signer generate` writes it. Its private key lives only in CI's
/// `release-signing` environment; it verifies the candidate feed and nothing
/// else. The stable track never trusts a minisign key.
const CANDIDATE_PUBKEY: &str = include_str!("../dashpay-desktop-rc-updater.pub");

pub fn candidate_pubkey() -> &'static str {
    CANDIDATE_PUBKEY.trim()
}

/// How long a check may take, and a download may go without data.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_IDLE: Duration = Duration::from_secs(60);

/// The largest update package downloaded: about four times the largest
/// bundle (the 127 MiB AppImage). The download is held in memory.
pub const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;

const DOWNLOAD_USER_AGENT: &str = concat!("dashpay-desktop/", env!("CARGO_PKG_VERSION"));

/// Where a candidate's packages come from: its own release on this
/// repository, `…/releases/download/v<version>/<file>`.
const RELEASES_DOWNLOAD: &str = "https://github.com/dashpay/dashpay-desktop/releases/download/";

/// Whether this copy of the app can update itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum UpdateAvailability {
    Available,
    /// Built without a feed, or a stable build with no owner key pinned.
    NotInThisBuild,
    /// Installed from a Flatpak bundle, which has no update source: the
    /// next bundle is installed by hand.
    Flatpak,
    /// Installed from a .deb or .rpm file, which has no package repository:
    /// the next package is installed by hand.
    PackageManager,
    /// Not run from an installed bundle (a development build, an extracted
    /// AppImage).
    NotInstalled,
    /// A macOS app run from its disk image or a translocated path, which it
    /// cannot replace: it has to be moved to Applications first.
    MoveToApplications,
    /// A release candidate on the stable track whose build reads only the
    /// candidate feed (it pins no owner key).
    NoStableFeed,
}

/// The update track: stable releases only, or release candidates as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    /// Settings ▸ About ▸ Get release candidates.
    Candidate,
}

/// The feeds a build reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Channels {
    pub stable: bool,
    pub candidate: bool,
}

impl Channels {
    pub fn any(self) -> bool {
        self.stable || self.candidate
    }

    pub fn has(self, channel: UpdateChannel) -> bool {
        match channel {
            UpdateChannel::Stable => self.stable,
            UpdateChannel::Candidate => self.candidate,
        }
    }

    /// The candidate track when the user chose it and the build reads it;
    /// the stable track otherwise.
    pub fn active(self, preferred: UpdateChannel) -> UpdateChannel {
        if preferred == UpdateChannel::Candidate && self.candidate {
            UpdateChannel::Candidate
        } else {
            UpdateChannel::Stable
        }
    }
}

/// What [`availability`] needs to know about the running copy.
#[derive(Debug, Clone)]
pub struct Install {
    pub flatpak: bool,
    pub bundle: Option<BundleType>,
    /// Run as an AppImage, whose file the update replaces ([`appimage_file`]).
    pub appimage: bool,
    /// A macOS app that cannot replace itself where it runs ([`movable_only`]).
    pub read_only: bool,
}

impl Install {
    pub fn current<R: Runtime>(app: &AppHandle<R>) -> Self {
        let read_only = cfg!(target_os = "macos")
            && std::env::current_exe().is_ok_and(|exe| movable_only(&exe));
        Install {
            flatpak: is_flatpak(),
            bundle: tauri::utils::platform::bundle_type(),
            appimage: appimage_file(app).is_some(),
            read_only,
        }
    }
}

/// The AppImage this copy runs from, the file an update replaces: never the
/// one of another program that started it
/// ([`crate::shell::appimage::current`]).
fn appimage_file<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let env = app.env();
        crate::shell::appimage::current(
            env.appimage.map(Into::into),
            env.appdir.map(Into::into),
            std::env::current_exe().ok(),
        )
        .map(|(file, _)| file)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        None
    }
}

/// Flatpak puts `/.flatpak-info` in every sandbox and sets `FLATPAK_ID`.
fn is_flatpak() -> bool {
    cfg!(target_os = "linux")
        && (std::path::Path::new("/.flatpak-info").exists()
            || std::env::var_os("FLATPAK_ID").is_some())
}

/// A macOS executable that Gatekeeper translocated, or that runs from a
/// mounted volume such as the disk image.
pub fn movable_only(exe: &Path) -> bool {
    let path = exe.to_string_lossy();
    path.contains("/AppTranslocation/") || path.starts_with("/Volumes/")
}

/// The feeds this build reads. Each endpoint of the updater config is a
/// feed: [`FEED_URL`] the stable one, [`CANDIDATE_FEED_URL`] the candidate
/// one. The config needs signatures that name their version, no other
/// endpoint, and no `pubkey`: the stable track trusts only the owner's
/// OpenPGP key, and the candidate track sets its own key. The shipped config
/// has no endpoint; `tauri-build.sh` adds the stable feed on a stable tag
/// and both feeds on a release candidate. The stable feed counts
/// only while the build pins the owner key ([`owner_keys`]). Android and
/// iOS read none: their app stores update them.
pub fn build_channels(config: &tauri::Config) -> Channels {
    if cfg!(mobile) {
        return Channels::default();
    }
    channels_for(config, owner_keys().is_ok())
}

pub(crate) fn channels_for(config: &tauri::Config, owner_pinned: bool) -> Channels {
    let Some(updater) = config.plugins.0.get("updater") else {
        return Channels::default();
    };
    let pubkey = updater
        .get("pubkey")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let endpoints = updater
        .get("endpoints")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let has = |url: &str| endpoints.iter().any(|e| e.as_str() == Some(url));
    let sound = pubkey.is_empty()
        && !endpoints.is_empty()
        && endpoints
            .iter()
            .all(|e| matches!(e.as_str(), Some(FEED_URL | CANDIDATE_FEED_URL)))
        && updater.get("requireSignedVersion") == Some(&Value::Bool(true));
    if !sound {
        return Channels::default();
    }
    Channels {
        stable: has(FEED_URL) && owner_pinned,
        candidate: has(CANDIDATE_FEED_URL),
    }
}

/// The build reads a feed ([`build_channels`]): it registers the plugin.
pub fn build_has_updater(config: &tauri::Config) -> bool {
    build_channels(config).any()
}

/// Whether this copy can update itself from the track the user chose.
pub fn availability(
    config: &tauri::Config,
    install: &Install,
    preferred: UpdateChannel,
) -> UpdateAvailability {
    availability_on(build_channels(config), install, preferred)
}

pub(crate) fn availability_on(
    channels: Channels,
    install: &Install,
    preferred: UpdateChannel,
) -> UpdateAvailability {
    on_channel(install_availability(channels, install), channels, preferred)
}

/// [`availability`] on any track the build reads.
fn install_availability(channels: Channels, install: &Install) -> UpdateAvailability {
    use UpdateAvailability as A;
    if install.flatpak {
        return A::Flatpak;
    }
    if !channels.any() {
        return A::NotInThisBuild;
    }
    match install.bundle {
        Some(BundleType::Deb | BundleType::Rpm) => A::PackageManager,
        Some(BundleType::AppImage) if install.appimage => A::Available,
        Some(BundleType::App) if install.read_only => A::MoveToApplications,
        Some(BundleType::Nsis | BundleType::App) => A::Available,
        _ => A::NotInstalled,
    }
}

fn on_channel(
    install: UpdateAvailability,
    channels: Channels,
    preferred: UpdateChannel,
) -> UpdateAvailability {
    match install {
        UpdateAvailability::Available if !channels.has(channels.active(preferred)) => {
            UpdateAvailability::NoStableFeed
        }
        other => other,
    }
}

/// A release is offered when it is stable and newer than this build.
pub fn is_offered(current: &Version, release: &Version) -> bool {
    is_offered_on(UpdateChannel::Stable, current, release)
}

/// A release from `channel`'s feed is offered when it is newer than this
/// build and of that feed's kind: a stable release from the stable feed, a
/// release candidate `X.Y.Z-rc.N` from the candidate feed. The candidate key
/// is CI's, so its feed never offers a stable version. Nothing older or
/// equal is ever offered.
pub fn is_offered_on(channel: UpdateChannel, current: &Version, release: &Version) -> bool {
    let on_track = match channel {
        UpdateChannel::Stable => release.pre.is_empty(),
        UpdateChannel::Candidate => is_rc(&release.pre),
    };
    on_track && release.build.is_empty() && release > current
}

fn is_rc(pre: &semver::Prerelease) -> bool {
    pre.as_str()
        .strip_prefix("rc.")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The version updates are compared with: the version the release
/// workflow stamped (`1.0.0-rc.6`), when it is this package's `X.Y.Z`.
/// A candidate's macOS and Linux bundles say `X.Y.Z` (a Windows one says
/// `X.Y.Z-rc.N`, for its installer), so without the stamp they would never
/// be offered the next candidate, nor `X.Y.Z` itself.
pub fn running_version(package: &Version, stamped: &str) -> Version {
    match Version::parse(stamped) {
        Ok(v) if (v.major, v.minor, v.patch) == (package.major, package.minor, package.patch) => v,
        _ => package.clone(),
    }
}

/// The plugin, for a build that [`build_has_updater`]. Its JavaScript
/// commands are granted to no window.
pub fn plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R, tauri_plugin_updater::Config> {
    tauri_plugin_updater::Builder::new()
        .default_version_comparator(|current, release| is_offered(&current, &release.version))
        .build()
}

/// Register the updater only for release builds whose configuration has a
/// pinned update feed. Keeping this decision beside the plugin prevents a
/// startup change from accidentally enabling an unreviewed updater path.
pub fn register<R: Runtime>(
    builder: tauri::Builder<R>,
    config: &tauri::Config,
) -> tauri::Builder<R> {
    if build_has_updater(config) {
        builder.plugin(plugin())
    } else {
        builder
    }
}

/// Where this run is in finding and installing an update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpdatePhase {
    /// Nothing checked yet in this run.
    Idle,
    Checking,
    /// The last check found nothing newer.
    UpToDate,
    /// A newer stable release, not downloaded.
    Found {
        version: String,
    },
    /// Downloaded and verified, kept while Install waited for something
    /// running that closing the engine would cut (Windows).
    Downloaded {
        version: String,
    },
    /// `received` of `total` bytes (`null` while the size is unknown).
    Downloading {
        version: String,
        received: u64,
        total: Option<u64>,
    },
    /// Downloaded and verified, being put in place.
    Installing {
        version: String,
    },
    /// In place: it runs after a restart.
    Installed {
        version: String,
    },
    /// The engine was shut down for the Windows installer, which then failed
    /// to start: only a restart brings the wallets back.
    RestartRequired {
        version: String,
    },
}

/// `update_status`: what Settings shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub availability: UpdateAvailability,
    pub phase: UpdatePhase,
    /// The track checks use: the candidate track only when the user chose
    /// it and the build reads it.
    pub channel: UpdateChannel,
    /// The build reads the candidate feed and this copy can update itself:
    /// Settings offers "Get release candidates".
    pub candidates: bool,
}

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Called with the bytes received so far and the total, when known.
pub(crate) type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Send + Sync);

/// A feed's answer: the release it offers, if any.
type Answer = Result<Option<Arc<dyn Release>>, AppError>;

/// Where updates come from: the plugin in the app, a fake in tests.
pub(crate) trait Feed: Send + Sync {
    /// The release `channel`'s own feed offers, if any, checked with that
    /// feed's key.
    fn check(&self, channel: UpdateChannel) -> BoxFuture<'_, Answer>;
    /// Ends the app through its quit path and starts the installed one.
    fn restart(&self);
    /// Shows the main window again, which the Windows installer's hook hid.
    fn reveal(&self);
}

/// An offered release.
pub(crate) trait Release: Send + Sync {
    fn version(&self) -> String;
    /// Downloads the update and checks its signature.
    fn download<'a>(&'a self, progress: Progress<'a>) -> BoxFuture<'a, Result<Vec<u8>, AppError>>;
    /// Checks the signature again and puts the update in place (blocking).
    /// On Windows it does not return: the installer replaces the app.
    fn install(&self, bytes: &[u8]) -> Result<(), AppError>;
}

/// The update of this run (one per `AppState`).
pub struct Updates {
    /// On any track the build reads.
    availability: UpdateAvailability,
    channels: Channels,
    current_version: String,
    feed: Option<Box<dyn Feed>>,
    state: Mutex<Session>,
    engine_closed: AtomicBool,
    closes_engine: bool,
    check_timeout: Duration,
    download_idle: Duration,
}

struct Session {
    phase: UpdatePhase,
    /// The track the phase's check read.
    channel: UpdateChannel,
    release: Option<Arc<dyn Release>>,
    downloaded: Option<Vec<u8>>,
}

impl Updates {
    pub(crate) fn new(
        availability: UpdateAvailability,
        current_version: String,
        feed: Option<Box<dyn Feed>>,
    ) -> Self {
        let feed = feed.filter(|_| availability == UpdateAvailability::Available);
        Updates {
            availability,
            channels: Channels {
                stable: true,
                candidate: false,
            },
            current_version,
            feed,
            state: Mutex::new(Session {
                phase: UpdatePhase::Idle,
                channel: UpdateChannel::Stable,
                release: None,
                downloaded: None,
            }),
            engine_closed: AtomicBool::new(false),
            closes_engine: cfg!(windows),
            check_timeout: CHECK_TIMEOUT,
            download_idle: DOWNLOAD_IDLE,
        }
    }

    /// The feeds the build reads (the stable one unless set).
    pub(crate) fn with_channels(mut self, channels: Channels) -> Self {
        self.channels = channels;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_timeouts(mut self, check: Duration, download_idle: Duration) -> Self {
        self.check_timeout = check;
        self.download_idle = download_idle;
        self
    }

    /// `true` as on Windows, `false` as elsewhere, whatever the test runs on.
    #[cfg(test)]
    pub(crate) fn closing_engine(mut self, closes: bool) -> Self {
        self.closes_engine = closes;
        self
    }

    /// The app's: the plugin's feed when this copy can update itself.
    pub fn for_app<R: Runtime>(app: &AppHandle<R>) -> Self {
        let channels = build_channels(app.config());
        let availability = install_availability(channels, &Install::current(app));
        let package = &app.package_info().version;
        let feed = PluginFeed {
            app: app.clone(),
            running: running_version(package, dw_engine::BUILD_VERSION),
        };
        Self::new(availability, package.to_string(), Some(Box::new(feed))).with_channels(channels)
    }

    /// Installing closes the engine (Windows: the installer replaces the
    /// running app). Elsewhere only the restart does.
    pub fn install_closes_engine(&self) -> bool {
        self.closes_engine
    }

    /// The version the feed is compared with, which About shows too.
    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What Settings shows for the track the user chose. A found or
    /// downloaded update, or "up to date", from the other track reads as
    /// not checked yet.
    pub fn status(&self, preferred: UpdateChannel) -> UpdateStatus {
        self.status_of(&self.session(), preferred)
    }

    fn status_of(&self, s: &Session, preferred: UpdateChannel) -> UpdateStatus {
        let channel = self.channels.active(preferred);
        let phase = match &s.phase {
            UpdatePhase::UpToDate | UpdatePhase::Found { .. } | UpdatePhase::Downloaded { .. }
                if s.channel != channel =>
            {
                UpdatePhase::Idle
            }
            phase => phase.clone(),
        };
        UpdateStatus {
            availability: on_channel(self.availability, self.channels, preferred),
            phase,
            channel,
            candidates: self.channels.candidate
                && self.availability == UpdateAvailability::Available,
        }
    }

    /// `app.updates_unavailable` when this copy cannot update itself.
    pub(crate) fn feed(&self) -> Result<&dyn Feed, AppError> {
        self.feed.as_deref().ok_or_else(|| {
            AppError::app(
                AppCode::UpdatesUnavailable,
                format!("{:?}", self.availability),
            )
        })
    }

    /// Asks the feeds of the user's track once, for at most 30 s: the stable
    /// one, and on the candidate track the candidate one too. While a
    /// check, download or install is under way, or once an update is
    /// installed, it fetches nothing and returns the status. A failed check
    /// leaves the status as it was. `app.updates_unavailable` when the build
    /// does not read that track's feed.
    pub async fn check(&self, preferred: UpdateChannel) -> Result<UpdateStatus, AppError> {
        let feed = self.feed()?;
        let channel = self.channels.active(preferred);
        if !self.channels.has(channel) {
            return Err(AppError::app(
                AppCode::UpdatesUnavailable,
                format!("{:?}", UpdateAvailability::NoStableFeed),
            ));
        }
        let (prev, prev_channel) = {
            let mut s = self.session();
            match s.phase {
                UpdatePhase::Idle | UpdatePhase::UpToDate | UpdatePhase::Found { .. } => {}
                UpdatePhase::Downloaded { .. } if s.channel != channel => {}
                _ => return Ok(self.status_of(&s, preferred)),
            }
            let prev_channel = std::mem::replace(&mut s.channel, channel);
            (
                std::mem::replace(&mut s.phase, UpdatePhase::Checking),
                prev_channel,
            )
        };
        let found = if channel == UpdateChannel::Candidate && self.channels.stable {
            let (stable, candidate) = tokio::join!(
                self.ask(feed, UpdateChannel::Stable),
                self.ask(feed, UpdateChannel::Candidate)
            );
            newest(stable, candidate)
        } else {
            self.ask(feed, channel).await
        };
        let mut s = self.session();
        match found {
            Ok(Some(release)) => {
                s.phase = UpdatePhase::Found {
                    version: release.version(),
                };
                s.release = Some(release);
                s.downloaded = None;
            }
            Ok(None) => {
                s.phase = UpdatePhase::UpToDate;
                s.release = None;
                s.downloaded = None;
            }
            Err(e) => {
                s.phase = prev;
                s.channel = prev_channel;
                return Err(e);
            }
        }
        Ok(self.status_of(&s, preferred))
    }

    /// One feed's answer. Each has its own time limit, so a feed that stalls
    /// does not lose what the other one offers.
    async fn ask(&self, feed: &dyn Feed, channel: UpdateChannel) -> Answer {
        tokio::time::timeout(self.check_timeout, feed.check(channel))
            .await
            .unwrap_or_else(|_| {
                Err(AppError::app(
                    AppCode::UpdateCheck,
                    "the update check timed out",
                ))
            })
    }

    /// Downloads, verifies and installs the offered `version`: the one the
    /// user saw. Refuses `app.update_state` when no update, or another
    /// version, is on offer on the user's track, or one is already being
    /// installed. A download
    /// that receives nothing for 60 s fails with `app.update_download`.
    /// Where installing closes the engine, `before_close` runs once the
    /// download is done: when it refuses, the download is kept and the
    /// phase is `Downloaded`, so a later Install does not fetch it again.
    pub async fn install<F>(
        &self,
        version: &str,
        preferred: UpdateChannel,
        before_close: impl FnOnce() -> F,
    ) -> Result<UpdateStatus, AppError>
    where
        F: Future<Output = Result<(), AppError>>,
    {
        let feed = self.feed()?;
        let (release, kept) = {
            let mut s = self.session();
            let on_track = s.channel == self.channels.active(preferred);
            let ready = on_track
                && matches!(&s.phase, UpdatePhase::Downloaded { version: v } if v == version);
            let offered =
                on_track && matches!(&s.phase, UpdatePhase::Found { version: v } if v == version);
            let release = match &s.release {
                Some(release) if ready || offered => Arc::clone(release),
                _ => return Err(state_error(format!("install {version} in {:?}", s.phase))),
            };
            let kept = if ready { s.downloaded.take() } else { None };
            s.phase = UpdatePhase::Downloading {
                version: version.into(),
                received: 0,
                total: None,
            };
            (release, kept)
        };
        let failed = |e: AppError| {
            let version = version.into();
            let closed = self.engine_closed.load(Ordering::SeqCst);
            self.session().phase = if closed {
                UpdatePhase::RestartRequired { version }
            } else {
                UpdatePhase::Found { version }
            };
            if closed {
                feed.reveal();
            }
            e
        };
        let bytes = match kept {
            Some(bytes) => bytes,
            None => {
                let last_data = Mutex::new(Instant::now());
                let progress = |received: u64, total: Option<u64>| {
                    *last_data.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
                    self.session().phase = UpdatePhase::Downloading {
                        version: version.into(),
                        received,
                        total,
                    };
                };
                self.unless_idle(release.download(&progress), &last_data)
                    .await
                    .map_err(failed)?
            }
        };
        self.session().phase = UpdatePhase::Installing {
            version: version.into(),
        };
        if self.closes_engine
            && let Err(e) = before_close().await
        {
            let mut s = self.session();
            s.downloaded = Some(bytes);
            s.phase = UpdatePhase::Downloaded {
                version: version.into(),
            };
            return Err(e);
        }
        let installing = Arc::clone(&release);
        tauri::async_runtime::spawn_blocking(move || installing.install(&bytes))
            .await
            .map_err(|e| AppError::app(AppCode::UpdateInstall, e.to_string()))
            .and_then(|r| r)
            .map_err(failed)?;
        let mut s = self.session();
        s.phase = UpdatePhase::Installed {
            version: version.into(),
        };
        Ok(self.status_of(&s, preferred))
    }

    /// `download`, unless no data arrives for `download_idle`.
    async fn unless_idle<T>(
        &self,
        download: impl Future<Output = Result<T, AppError>>,
        last_data: &Mutex<Instant>,
    ) -> Result<T, AppError> {
        tokio::pin!(download);
        loop {
            let quiet = last_data
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .elapsed();
            let Some(wait) = self
                .download_idle
                .checked_sub(quiet)
                .filter(|w| !w.is_zero())
            else {
                return Err(AppError::app(
                    AppCode::UpdateDownload,
                    "the download stalled",
                ));
            };
            tokio::select! {
                done = &mut download => return done,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// The Windows installer's hook ran: the engine is shut down.
    pub(crate) fn engine_closed(&self) {
        self.engine_closed.store(true, Ordering::SeqCst);
    }

    /// The page of the release on offer, on this repository: what "Release
    /// notes" opens. `app.update_state` when no release is on offer.
    pub fn notes_url(&self) -> Result<String, AppError> {
        let phase = self.session().phase.clone();
        let version = match &phase {
            UpdatePhase::Found { version }
            | UpdatePhase::Downloaded { version }
            | UpdatePhase::Downloading { version, .. }
            | UpdatePhase::Installing { version }
            | UpdatePhase::Installed { version }
            | UpdatePhase::RestartRequired { version } => Version::parse(version)
                .map_err(|e| state_error(format!("release notes of {version}: {e}")))?,
            _ => return Err(state_error(format!("release notes in {phase:?}"))),
        };
        Ok(format!("{}/tag/v{version}", crate::api::app::RELEASES_URL))
    }

    /// Restarts into the installed update, or after a failed Windows install
    /// shut the engine down; `app.update_state` otherwise.
    pub fn restart(&self) -> Result<(), AppError> {
        let feed = self.feed()?;
        let phase = self.session().phase.clone();
        match phase {
            UpdatePhase::Installed { .. } | UpdatePhase::RestartRequired { .. } => {
                feed.restart();
                Ok(())
            }
            phase => Err(state_error(format!("restart in {phase:?}"))),
        }
    }
}

/// The newer of what the two feeds offer. A feed that failed does not hide
/// the other's offer; without one its failure stands, because "up to date"
/// would be a guess.
fn newest(stable: Answer, candidate: Answer) -> Answer {
    let version = |r: &Arc<dyn Release>| Version::parse(&r.version()).ok();
    match (stable, candidate) {
        (Ok(Some(s)), Ok(Some(c))) => Ok(Some(if version(&c) > version(&s) { c } else { s })),
        (Ok(Some(offer)), other) | (other, Ok(Some(offer))) => {
            if let Err(e) = other {
                tracing::warn!(code = e.code_str(), "one of the update feeds failed");
            }
            Ok(Some(offer))
        }
        (Err(e), _) | (_, Err(e)) => Err(e),
        (Ok(None), Ok(None)) => Ok(None),
    }
}

fn state_error(message: String) -> AppError {
    AppError::app(AppCode::UpdateState, message)
}

/// The feeds as the app reads them: the stable manifest itself, the
/// candidate feed through the plugin.
struct PluginFeed<R: Runtime> {
    app: AppHandle<R>,
    /// [`running_version`].
    running: Version,
}

/// A track's feed.
pub fn feed_url(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => FEED_URL,
        UpdateChannel::Candidate => CANDIDATE_FEED_URL,
    }
}

/// The plugin for a track: its feed, what it offers, and `key`, the only
/// minisign key it trusts. The candidate track's key is
/// [`candidate_pubkey`]; the stable track's is the one-install key of a
/// [`dw_update_manifest::Handoff`], made after the owner's manifest and the
/// file's SHA-256 were checked.
pub(crate) fn channel_builder(
    builder: tauri_plugin_updater::UpdaterBuilder,
    channel: UpdateChannel,
    running: Version,
    key: &str,
) -> tauri_plugin_updater::Result<tauri_plugin_updater::UpdaterBuilder> {
    Ok(builder
        .endpoints(vec![feed_url(channel).parse().expect("a pinned feed URL")])?
        .version_comparator(move |_, release| is_offered_on(channel, &running, &release.version))
        .pubkey(key))
}

/// The manifest keys of this copy's installer: `{os}-{arch}-{installer}`,
/// as the plugin names them.
pub(crate) fn platform_keys(bundle: Option<BundleType>) -> Vec<String> {
    let installer = match bundle {
        Some(BundleType::AppImage) => "appimage",
        Some(BundleType::Nsis) => "nsis",
        Some(BundleType::App) => "app",
        _ => return Vec::new(),
    };
    tauri_plugin_updater::target()
        .map(|t| vec![format!("{t}-{installer}")])
        .unwrap_or_default()
}

fn http_client() -> Result<reqwest::Client, AppError> {
    install_crypto_provider();
    reqwest::Client::builder()
        .user_agent(concat!("dashpay-desktop/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CHECK_TIMEOUT)
        .build()
        .map_err(|e| AppError::app(AppCode::UpdateCheck, e.to_string()))
}

/// rustls needs a process-wide provider before a client is built; the
/// first one installed stays.
pub(crate) fn install_crypto_provider() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// The body at `url`, at most `cap` bytes, within [`CHECK_TIMEOUT`]. A 404
/// is `app.update_not_published`, any other failure `app.update_check`.
pub(crate) async fn fetch_small(
    client: &reqwest::Client,
    url: &str,
    cap: usize,
) -> Result<Vec<u8>, AppError> {
    let failed = |e: String| AppError::app(AppCode::UpdateCheck, e);
    let fetch = async {
        let mut response = client
            .get(url)
            .send()
            .await
            .map_err(|e| failed(e.to_string()))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => {
                return Err(AppError::app(
                    AppCode::UpdateNotPublished,
                    "the stable release has no signed update manifest",
                ));
            }
            s if !s.is_success() => return Err(failed(format!("{url}: {s}"))),
            _ => {}
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| failed(e.to_string()))? {
            if body.len() + chunk.len() > cap {
                return Err(failed(format!("{url}: more than {cap} bytes")));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    };
    tokio::time::timeout(CHECK_TIMEOUT, fetch)
        .await
        .unwrap_or_else(|_| Err(failed("the update check timed out".into())))
}

/// A manifest, its signature or a download that is refused. A manifest
/// that has expired, is not valid yet or has nothing for this copy reads as
/// no update information published; anything else as a failed signature
/// check.
pub(crate) fn rejected(e: Rejection) -> AppError {
    use Rejection as R;
    let code = match e {
        R::Unpinned(_) => AppCode::UpdatesUnavailable,
        R::Expired(_) | R::NotYetValid(_) | R::Platform(_) => AppCode::UpdateNotPublished,
        _ => AppCode::UpdateSignature,
    };
    AppError::app(code, e.to_string())
}

/// The stable track's check: the owner-signed manifest at `manifest_url`
/// and its signature at `signature_url`, checked with `keys` at `now`.
pub(crate) async fn check_stable(
    client: &reqwest::Client,
    keys: &[OwnerKey],
    (manifest_url, signature_url): (&str, &str),
    now: time::OffsetDateTime,
    running: &Version,
    platforms: &[String],
) -> Result<Option<Offer>, AppError> {
    let manifest = fetch_small(client, manifest_url, dw_update_manifest::MAX_MANIFEST).await?;
    let signature = fetch_small(client, signature_url, dw_update_manifest::MAX_SIGNATURE).await?;
    let platforms: Vec<&str> = platforms.iter().map(String::as_str).collect();
    dw_update_manifest::check(keys, &manifest, &signature, now, running, &platforms)
        .map_err(rejected)
}

/// Downloads the file of `offer` from `url`: never more than its signed
/// size, and only bytes with its signed size and SHA-256.
pub(crate) async fn download_offer(
    client: &reqwest::Client,
    offer: &Offer,
    url: &str,
    progress: Progress<'_>,
) -> Result<Vec<u8>, AppError> {
    let failed = |e: String| AppError::app(AppCode::UpdateDownload, e);
    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .await
        .map_err(|e| failed(e.to_string()))?;
    if !response.status().is_success() {
        return Err(failed(format!("{url}: {}", response.status())));
    }
    if let Some(length) = response.content_length()
        && length != offer.size()
    {
        return Err(rejected(Rejection::SizeMismatch {
            got: length,
            want: offer.size(),
        }));
    }
    let mut download = offer.download();
    progress(0, Some(offer.size()));
    while let Some(chunk) = response.chunk().await.map_err(|e| failed(e.to_string()))? {
        download.push(&chunk).map_err(rejected)?;
        progress(download.received(), Some(offer.size()));
    }
    download.finish().map_err(rejected)
}

/// The engine shuts down before the Windows installer replaces the app.
fn before_exit<R: Runtime>(app: AppHandle<R>) -> impl Fn() + Send + Sync + 'static {
    move || {
        if let Some(state) = app.try_state::<crate::state::AppState>() {
            state.updates.engine_closed();
            if let Err(e) = tauri::async_runtime::block_on(state.shutdown_engine()) {
                eprintln!("dashpay-desktop: engine shutdown before the update: {e}");
            }
        }
        app.cleanup_before_exit();
    }
}

impl<R: Runtime> PluginFeed<R> {
    fn updater(
        &self,
        channel: UpdateChannel,
        key: &str,
    ) -> tauri_plugin_updater::Result<tauri_plugin_updater::UpdaterBuilder> {
        Ok(channel_builder(
            self.app.updater_builder(),
            channel,
            self.running.clone(),
            key,
        )?
        .timeout(CHECK_TIMEOUT)
        .on_before_exit(before_exit(self.app.clone())))
    }
}

impl<R: Runtime> Feed for PluginFeed<R> {
    fn check(&self, channel: UpdateChannel) -> BoxFuture<'_, Answer> {
        Box::pin(async move {
            if channel == UpdateChannel::Stable {
                let keys = owner_keys().map_err(|e| rejected(e.clone()))?;
                let offer = check_stable(
                    &http_client()?,
                    keys,
                    (FEED_URL, STABLE_SIGNATURE_URL),
                    time::OffsetDateTime::now_utc(),
                    &self.running,
                    &platform_keys(tauri::utils::platform::bundle_type()),
                )
                .await?;
                let feed = PluginFeed {
                    app: self.app.clone(),
                    running: self.running.clone(),
                };
                return Ok(offer.map(|offer| {
                    Arc::new(StableRelease {
                        appimage: appimage_file(&feed.app),
                        updater: Box::new(move || feed.updater(UpdateChannel::Stable, "")),
                        offer,
                    }) as Arc<dyn Release>
                }));
            }
            let updater = self
                .updater(channel, candidate_pubkey())
                .and_then(|b| b.build())
                .map_err(|e| plugin_error(e, AppCode::UpdateCheck))?;
            let update = check_feed(&updater, feed_url(channel)).await?;
            if let Some(update) = &update {
                check_download_url(channel, &update.version, &update.download_url)?;
            }
            let appimage = appimage_file(&self.app);
            Ok(update
                .map(|update| Arc::new(CandidateRelease { update, appimage }) as Arc<dyn Release>))
        })
    }

    fn restart(&self) {
        self.app.request_restart();
    }

    fn reveal(&self) {
        crate::shell::reveal(&self.app);
    }
}

type UpdaterFactory =
    dyn Fn() -> tauri_plugin_updater::Result<tauri_plugin_updater::UpdaterBuilder> + Send + Sync;

/// A stable release the owner's manifest offers.
pub(crate) struct StableRelease {
    /// The stable track's plugin, its key set at install.
    updater: Box<UpdaterFactory>,
    offer: Offer,
    /// [`appimage_file`].
    appimage: Option<PathBuf>,
}

/// The plugin's update for the checked `bytes` of `offer`, verified with the
/// one-install key of its [`dw_update_manifest::Handoff`].
pub(crate) fn handoff_update(
    builder: tauri_plugin_updater::UpdaterBuilder,
    offer: &Offer,
    bytes: &[u8],
) -> Result<tauri_plugin_updater::Update, AppError> {
    let handoff = offer.handoff(bytes).map_err(rejected)?;
    let entry = serde_json::json!({
        "version": offer.version().to_string(),
        "platforms": {
            offer.platform(): { "url": offer.url(), "signature": handoff.signature }
        }
    });
    builder
        .pubkey(handoff.pubkey)
        .target(offer.platform())
        .build()
        .and_then(|u| u.restore_update(entry))
        .map_err(|e| plugin_error(e, AppCode::UpdateInstall))?
        .ok_or_else(|| state_error(format!("{} is no longer an update", offer.version())))
}

impl Release for StableRelease {
    fn version(&self) -> String {
        self.offer.version().to_string()
    }

    fn download<'a>(&'a self, progress: Progress<'a>) -> BoxFuture<'a, Result<Vec<u8>, AppError>> {
        Box::pin(async move {
            download_offer(&http_client()?, &self.offer, self.offer.url(), progress).await
        })
    }

    fn install(&self, bytes: &[u8]) -> Result<(), AppError> {
        let builder = (self.updater)().map_err(|e| plugin_error(e, AppCode::UpdateInstall))?;
        let update = handoff_update(builder, &self.offer, bytes)?;
        install_package(&update, self.appimage.as_deref(), bytes)
    }
}

/// Installs `bytes` once they verify as `update`. Linux updates only an
/// AppImage, and never through the plugin, which is not safe to interrupt
/// ([`appimage::replace`]).
#[cfg(target_os = "linux")]
fn install_package(
    update: &tauri_plugin_updater::Update,
    appimage: Option<&Path>,
    bytes: &[u8],
) -> Result<(), AppError> {
    update
        .verify(bytes)
        .map_err(|e| plugin_error(e, AppCode::UpdateInstall))?;
    let app = appimage
        .ok_or_else(|| AppError::app(AppCode::UpdateInstall, "this copy is not an AppImage"))?;
    appimage::replace(app, bytes).map_err(|e| AppError::app(AppCode::UpdateInstall, e.to_string()))
}

#[cfg(not(target_os = "linux"))]
fn install_package(
    update: &tauri_plugin_updater::Update,
    _appimage: Option<&Path>,
    bytes: &[u8],
) -> Result<(), AppError> {
    update
        .install(bytes)
        .map_err(|e| plugin_error(e, AppCode::UpdateInstall))
}

/// The plugin's check of the feed at `url`. The plugin reports every
/// non-2xx answer as "no release", so `url` is asked once more for its
/// status: a 404 (the Latest release has no `latest.json`) is
/// `app.update_not_published`, anything else `app.update_check`.
pub(crate) async fn check_feed(
    updater: &tauri_plugin_updater::Updater,
    url: &str,
) -> Result<Option<tauri_plugin_updater::Update>, AppError> {
    match updater.check().await {
        Err(tauri_plugin_updater::Error::ReleaseNotFound) => {
            let status = async {
                reqwest::Client::builder()
                    .timeout(CHECK_TIMEOUT)
                    .build()?
                    .get(url)
                    .send()
                    .await
                    .map(|r| r.status())
            };
            let code = match status.await {
                Ok(reqwest::StatusCode::NOT_FOUND) => AppCode::UpdateNotPublished,
                _ => AppCode::UpdateCheck,
            };
            Err(AppError::app(code, "the feed answered without a release"))
        }
        found => found.map_err(|e| plugin_error(e, AppCode::UpdateCheck)),
    }
}

/// On the candidate track, the package must be a file of the candidate's
/// own release on this repository: the feed's URL is not signed.
/// `app.update_check` otherwise.
pub(crate) fn check_download_url(
    channel: UpdateChannel,
    version: &str,
    url: &tauri::Url,
) -> Result<(), AppError> {
    if channel == UpdateChannel::Stable {
        return Ok(());
    }
    let pinned = url
        .as_str()
        .strip_prefix(RELEASES_DOWNLOAD)
        .and_then(|rest| rest.strip_prefix('v'))
        .and_then(|rest| rest.strip_prefix(version))
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|file| {
            !file.is_empty()
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        });
    if pinned {
        Ok(())
    } else {
        Err(AppError::app(
            AppCode::UpdateCheck,
            format!("the candidate feed's download URL is not the v{version} release's: {url}"),
        ))
    }
}

/// The update's package, as [`tauri_plugin_updater::Update::download`]
/// fetches it (its proxy, timeout and headers), refused before it is read
/// when the response announces more than `max` bytes, and before a chunk
/// that would take it past `max` is kept: `app.update_download`. The bytes
/// are then verified as the plugin verifies them (`app.update_signature`).
pub(crate) async fn download_capped(
    update: &tauri_plugin_updater::Update,
    max: u64,
    progress: Progress<'_>,
) -> Result<Vec<u8>, AppError> {
    use reqwest::header::{ACCEPT, HeaderValue};
    let failed = |e: reqwest::Error| AppError::app(AppCode::UpdateDownload, e.to_string());
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let mut client = reqwest::Client::builder().user_agent(DOWNLOAD_USER_AGENT);
    if let Some(timeout) = update.timeout {
        client = client.timeout(timeout);
    }
    if update.no_proxy {
        client = client.no_proxy();
    } else if let Some(proxy) = &update.proxy {
        client = client.proxy(reqwest::Proxy::all(proxy.as_str()).map_err(failed)?);
    }
    let mut headers = update.headers.clone();
    headers
        .entry(ACCEPT)
        .or_insert(HeaderValue::from_static("application/octet-stream"));
    let mut response = client
        .build()
        .map_err(failed)?
        .get(update.download_url.clone())
        .headers(headers)
        .send()
        .await
        .map_err(failed)?;
    if !response.status().is_success() {
        return Err(AppError::app(
            AppCode::UpdateDownload,
            format!("the download answered {}", response.status()),
        ));
    }
    let total = response.content_length();
    if total.is_some_and(|t| t > max) {
        return Err(too_large(max));
    }
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if (bytes.len() + chunk.len()) as u64 > max {
            return Err(too_large(max));
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    update
        .verify(&bytes)
        .map_err(|e| plugin_error(e, AppCode::UpdateDownload))?;
    Ok(bytes)
}

fn too_large(max: u64) -> AppError {
    AppError::app(
        AppCode::UpdateDownload,
        format!("the update is larger than {max} bytes"),
    )
}

/// A signature that does not verify, or names another version or none, is
/// `app.update_signature`; anything else is `otherwise`.
pub(crate) fn plugin_error(e: tauri_plugin_updater::Error, otherwise: AppCode) -> AppError {
    use tauri_plugin_updater::Error as E;
    let code = match e {
        E::Minisign(_)
        | E::Base64(_)
        | E::SignatureUtf8(_)
        | E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion => AppCode::UpdateSignature,
        _ => otherwise,
    };
    AppError::app(code, e.to_string())
}

/// A release the candidate feed offers.
pub(crate) struct CandidateRelease {
    update: tauri_plugin_updater::Update,
    /// [`appimage_file`].
    appimage: Option<PathBuf>,
}

impl Release for CandidateRelease {
    fn version(&self) -> String {
        self.update.version.clone()
    }

    fn download<'a>(&'a self, progress: Progress<'a>) -> BoxFuture<'a, Result<Vec<u8>, AppError>> {
        Box::pin(download_capped(&self.update, MAX_DOWNLOAD, progress))
    }

    fn install(&self, bytes: &[u8]) -> Result<(), AppError> {
        install_package(&self.update, self.appimage.as_deref(), bytes)
    }
}

#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;
