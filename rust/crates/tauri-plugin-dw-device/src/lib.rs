//! DashPay's OS shims on Android and iOS: everything the official Tauri
//! plugins do not cover, in one place (docs/mobile.md, "Native shell").
//!
//! - Rust: [`DwDevice`], reached through [`DwDeviceExt::dw_device`]. Each
//!   call forwards to the Kotlin or Swift method of the same name. On the
//!   desktop every call is [`Error::Unsupported`].
//! - Android: `android/src/main/java/DevicePlugin.kt` (`org.dash.wallet.device`).
//! - iOS: `ios/Sources/DevicePlugin.swift`.
//!
//! The renderer never calls this plugin: dw-app's `api::device` commands do,
//! so every call has one grant and one generated TypeScript wrapper.
//!
//! Another concern (the secure store) lives beside this one as its own
//! plugin: its own Rust module with an `init`, its own Kotlin and Swift
//! class, registered in dw-app's `shell::mobile` next to [`init`].

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, PluginApi, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

#[cfg(mobile)]
mod mobile;
pub mod secure_store;

/// The plugin's name (`plugin:dw-device`); the Android class and the iOS
/// binding register under it.
pub const NAME: &str = "dw-device";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// This build or device has no such shim (every call on the desktop).
    #[error("unsupported on this device")]
    Unsupported,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[cfg(mobile)]
    #[error(transparent)]
    Invoke(#[from] tauri::plugin::mobile::PluginInvokeError),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize)]
struct PingArgs<'a> {
    value: &'a str,
}

#[derive(Debug, Deserialize)]
struct PingReply {
    value: String,
}

/// What the device has, as the native side sees it.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeInfo {
    /// A vibrator (Android) or a phone's Taptic Engine (iOS).
    pub haptics: bool,
    pub camera: bool,
    /// The OS text size against its default (Android's font scale, iOS's
    /// Dynamic Type); 0 when the native side did not say.
    #[serde(default)]
    pub text_scale: f32,
    /// What the biometric reads (iOS: `LAContext.biometryType`), enrolled or
    /// not; absent where the native side does not say.
    #[serde(default)]
    pub biometric_kind: Option<NativeBiometric>,
}

/// [`NativeInfo::biometric_kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NativeBiometric {
    Face,
    Fingerprint,
    /// A kind this build does not know: named generically, never a failed `info`.
    #[serde(other)]
    Other,
}

/// An appearance the user chose ([`DwDevice::set_theme`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

/// A launcher shortcut (Android's dynamic shortcuts, iOS's home-screen
/// quick actions): its title in the user's language, and the link it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LauncherShortcut {
    /// Stable id; also the icon's name (`ic_shortcut_<id>` on Android).
    pub id: String,
    pub title: String,
    pub url: String,
}

/// `data` as `name` in a folder of its own in the cache's `share/` directory,
/// as the app an earlier share went to may still have to read that one: the
/// folders owner-only, the file new and owner-only.
fn write_shared(
    cache_dir: &std::path::Path,
    name: &str,
    data: &[u8],
) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write as _;
    static SHARES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let share = cache_dir.join("share");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&share)?;
    builder.recursive(false);
    let name = std::path::Path::new(name)
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    let dir = loop {
        let n = SHARES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = share.join(n.to_string());
        match builder.create(&dir) {
            // An earlier run left it.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            made => break made.map(|()| dir)?,
        }
    };
    let target = dir.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&target)?.write_all(data)?;
    Ok(target)
}

/// A file for the share sheet.
#[derive(Clone)]
pub struct ShareFile {
    /// The name the target app sees; only its last component is used.
    pub name: String,
    pub mime_type: String,
    /// Cleared once written.
    pub data: Vec<u8>,
    /// A plaintext key export: the sheet offers only ways to save or send the
    /// file (iOS leaves out copy, print, contact and the like; Android shares
    /// it as an opaque file in a clip marked sensitive).
    pub holds_keys: bool,
}

/// Its bytes may be a plaintext key export: never in a log.
impl std::fmt::Debug for ShareFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareFile")
            .field("name", &self.name)
            .field("mime_type", &self.mime_type)
            .field("data", &format_args!("<{} bytes>", self.data.len()))
            .field("holds_keys", &self.holds_keys)
            .finish()
    }
}

/// What [`DwDevice::share`] hands the share sheet.
#[derive(Debug, Clone, Default)]
pub struct Share {
    pub title: Option<String>,
    pub text: Option<String>,
    pub url: Option<String>,
    pub file: Option<ShareFile>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareArgs {
    title: Option<String>,
    text: Option<String>,
    url: Option<String>,
    path: Option<String>,
    mime_type: Option<String>,
    holds_keys: bool,
}

#[derive(Debug, Deserialize)]
struct ForegroundReply {
    active: bool,
}

#[derive(Debug, Deserialize)]
struct ShareReply {
    outcome: String,
    /// iOS: the `UIActivity.ActivityType` the user completed.
    #[serde(default)]
    activity: Option<String>,
}

/// iOS's own "Save to Files". UIKit has no constant for it; under another
/// name a file saved there counts as [`Shared::Sent`].
const SAVE_TO_FILES: &str = "com.apple.DocumentManagerUICore.SaveToFiles";

impl ShareReply {
    fn shared(&self) -> Shared {
        match (self.outcome.as_str(), self.activity.as_deref()) {
            ("shared", Some(SAVE_TO_FILES)) => Shared::Saved,
            ("shared", _) => Shared::Sent,
            ("failed", _) => Shared::Failed,
            _ => Shared::Cancelled,
        }
    }
}

/// How the share sheet closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shared {
    /// A file is where the user saved it.
    Saved,
    /// It went to something the user picked, which may keep it or not: Copy
    /// and Print count too, and on Android every target.
    Sent,
    /// iOS: it ended with an error, and may have gone out before or not.
    Failed,
    Cancelled,
}

/// Whether the screen is kept on ([`DwDevice::set_keep_awake`]). Said by an
/// answer and by an event: the higher `change` is the newer word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ScreenKept {
    pub on: bool,
    pub change: u64,
}

/// What the network costs ([`DwDevice::connection`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Connection {
    /// It may charge for data, or there is none.
    pub metered: bool,
    /// There is none, or none for this app now.
    pub none: bool,
}

/// Whether the user is in the app (the plugin's `presence` event).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    /// Active, in front.
    Front,
    /// Still in the app, under a system surface of its own: a Face ID
    /// prompt, a permission alert, Control Center (iOS `willResignActive`
    /// with no background after it); on Android a screen of the app's own
    /// launched over it, or a system window.
    Covered,
    /// The user left: home, another app, the lock screen (iOS
    /// `didEnterBackground`).
    Away,
    /// The user is in the app's in-app browser (an Android Custom Tab with a
    /// session): a cover with its own, longer allowance, never `Front`.
    Browsing,
}

/// Where [`DwDevice::paste_button`] puts the system Paste button, in the
/// web view's points (CSS pixels).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteButton {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// `#rrggbb` or `#rrggbbaa`.
    pub background: Option<String>,
    pub foreground: Option<String>,
    /// `label`, `icon` or `iconAndLabel` (the default).
    pub mode: Option<&'static str>,
    /// Empty the pasteboard after a paste unless something was copied since.
    pub clear: Option<bool>,
    /// Corner radius in points; a capsule from half the height.
    pub radius: Option<f64>,
}

/// What [`DwDevice::locate`] found.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Located {
    Found {
        lat: f64,
        lon: f64,
        /// The OS's last fix, a few minutes old at most, answered at once
        /// (not `fresh`): a call with `fresh` brings a newer one.
        #[serde(default)]
        recent: bool,
    },
    /// The user or a restriction refused the permission, and the OS asks no
    /// more: only Settings can change it.
    Denied,
    /// The user said no this time; the OS asks again on the next call
    /// (Android before "Don't ask again").
    Dismissed,
    /// Location is off for the whole phone (iOS Location Services, Android's
    /// Location): the app's own Settings page cannot turn it on.
    Off,
    /// No fix (location services off, no signal, timed out).
    Unavailable,
}

/// What [`DwDevice::scanner_start`] answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScannerStart {
    /// Camera preview is live behind the transparent web view.
    Live {
        /// Whether the active camera has a torch flash.
        #[serde(default)]
        torch: bool,
    },
    /// Camera permission was denied or restricted.
    Denied,
    /// No camera is available on this device.
    NoCamera,
    /// The camera could not start.
    Unavailable,
}

/// The native side of the plugin.
pub struct DwDevice<R: Runtime> {
    #[cfg(mobile)]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(not(mobile))]
    _app: AppHandle<R>,
}

impl<R: Runtime> DwDevice<R> {
    /// Sends `value` to the native side and back: proves the bridge is up.
    pub fn ping(&self, value: &str) -> Result<String> {
        self.call::<PingReply>("ping", PingArgs { value })
            .map(|r| r.value)
    }

    /// What the device has.
    pub fn info(&self) -> Result<NativeInfo> {
        self.call("info", ())
    }

    /// Whether the app is in the foreground and active now (Android: the
    /// activity is resumed; iOS: the application state is `.active`).
    pub fn foreground(&self) -> Result<bool> {
        self.call::<ForegroundReply>("foreground", ())
            .map(|r| r.active)
    }

    /// The app's appearance for the native window (`None`: the system's):
    /// Android's night mode (the window background and, from Android 12,
    /// the launch screen on the next start), iOS's interface style.
    pub fn set_theme(&self, theme: Option<Theme>) -> Result<()> {
        let theme = match theme {
            Some(Theme::Light) => "light",
            Some(Theme::Dark) => "dark",
            None => "system",
        };
        self.call::<serde_json::Value>("setTheme", serde_json::json!({ "theme": theme }))
            .map(drop)
    }

    /// The ids of the notifications tapped before [`Self::on_notification_tap`]
    /// listened (the one that launched the app), once (Android). On iOS none:
    /// the call puts the plugin's tap handling in place, and every tap from
    /// then on reaches the listener.
    pub fn launch_notifications(&self) -> Result<Vec<i32>> {
        #[derive(Deserialize)]
        struct Reply {
            ids: Vec<i32>,
        }
        self.call::<Reply>("launchNotification", ()).map(|r| r.ids)
    }

    /// Calls `tapped` with the id of each of the app's notifications tapped
    /// while it runs. tauri-plugin-notification's own event does not carry
    /// the notification on Android, and its iOS side crashes on one an
    /// earlier process posted (`NotificationTaps` in DevicePlugin.swift).
    /// `tapped` runs on the platform's main
    /// thread: it must not wait for anything that needs that thread (a
    /// plugin call, a path lookup).
    #[cfg(mobile)]
    pub fn on_notification_tap(&self, tapped: impl Fn(i32) + Send + Sync + 'static) -> Result<()> {
        use tauri::ipc::{Channel, InvokeResponseBody};
        #[derive(Serialize)]
        struct Listener {
            event: &'static str,
            handler: Channel<serde_json::Value>,
        }
        #[derive(Deserialize)]
        struct Tap {
            id: i32,
        }
        let handler = Channel::new(move |body| {
            if let InvokeResponseBody::Json(json) = body
                && let Ok(tap) = serde_json::from_str::<Tap>(&json)
            {
                tapped(tap.id);
            }
            Ok(())
        });
        self.handle.run_mobile_plugin::<()>(
            "registerListener",
            Listener {
                event: "notificationTap",
                handler,
            },
        )?;
        Ok(())
    }

    /// Calls `reported` with each account the OS kept of how an earlier run
    /// of the app ended (a crash, no memory): Android 11+ of the last run, at
    /// once; iOS (MetricKit) of crashes, some time after the start.
    #[cfg(mobile)]
    pub fn on_exit_report(&self, reported: impl Fn(String) + Send + Sync + 'static) -> Result<()> {
        #[derive(Deserialize)]
        struct Event {
            text: String,
        }
        #[derive(Deserialize)]
        struct Reply {
            reports: Vec<String>,
        }
        let reported = std::sync::Arc::new(reported);
        let later = reported.clone();
        self.listen("exitReport", move |e: Event| later(e.text))?;
        self.call::<Reply>("exitReports", ())?
            .reports
            .into_iter()
            .for_each(&*reported);
        Ok(())
    }

    /// Calls `changed` each time the user enters or leaves the app, or a
    /// system surface of its own covers it ([`Presence`]). On the platform's
    /// main thread, as [`Self::on_notification_tap`].
    #[cfg(mobile)]
    pub fn on_presence(&self, changed: impl Fn(Presence) + Send + Sync + 'static) -> Result<()> {
        #[derive(Deserialize)]
        struct Event {
            state: Presence,
        }
        self.listen("presence", move |e: Event| changed(e.state))
    }

    /// Calls `pasted` with the text each time the system Paste button
    /// ([`Self::paste_button`]) pastes, and the id of the tap it answers
    /// (`None` from a shell that sends none).
    #[cfg(mobile)]
    pub fn on_pasted(
        &self,
        pasted: impl Fn(String, Option<u64>) + Send + Sync + 'static,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Event {
            text: String,
            #[serde(default)]
            id: Option<u64>,
        }
        self.listen("pasted", move |e: Event| pasted(e.text, e.id))
    }

    /// Calls `began` with a new id each time the system Paste button is
    /// tapped, before its text is read; `on_pasted` answers with that id.
    #[cfg(mobile)]
    pub fn on_paste_began(&self, began: impl Fn(u64) + Send + Sync + 'static) -> Result<()> {
        #[derive(Deserialize)]
        struct Event {
            id: u64,
        }
        self.listen("pasteBegan", move |e: Event| began(e.id))
    }

    /// Calls `scanned` with the QR texts each time the native live scanner
    /// decodes one or more codes. Texts may carry bearer keys, so never log them.
    #[cfg(mobile)]
    pub fn on_scanned(&self, scanned: impl Fn(Vec<String>) + Send + Sync + 'static) -> Result<()> {
        #[derive(Deserialize)]
        struct Event {
            texts: Vec<String>,
        }
        self.listen("scanned", move |e: Event| {
            if !e.texts.is_empty() {
                scanned(e.texts);
            }
        })
    }

    /// Calls `lost` when the live scanner's camera failed or another app took
    /// it. The native side has already removed the preview.
    #[cfg(mobile)]
    pub fn on_scanner_lost(&self, lost: impl Fn() + Send + Sync + 'static) -> Result<()> {
        self.listen("scannerLost", move |_: serde_json::Value| lost())
    }

    /// Starts the native live QR scanner preview behind the transparent web view.
    pub fn scanner_start(&self) -> Result<ScannerStart> {
        self.call("scannerStart", ())
    }

    /// Stops the native live QR scanner and removes its preview view.
    pub fn scanner_stop(&self) -> Result<()> {
        self.call::<serde_json::Value>("scannerStop", ()).map(drop)
    }

    /// Turns the active scanner camera's torch on or off; returns the actual state.
    pub fn scanner_torch(&self, on: bool) -> Result<bool> {
        #[derive(Deserialize)]
        struct Reply {
            on: bool,
        }
        self.call::<Reply>("scannerTorch", serde_json::json!({ "on": on }))
            .map(|r| r.on)
    }

    #[cfg(mobile)]
    fn listen<T: DeserializeOwned>(
        &self,
        event: &'static str,
        heard: impl Fn(T) + Send + Sync + 'static,
    ) -> Result<()> {
        use tauri::ipc::{Channel, InvokeResponseBody};
        #[derive(Serialize)]
        struct Listener {
            event: &'static str,
            handler: Channel<serde_json::Value>,
        }
        let handler = Channel::new(move |body| {
            if let InvokeResponseBody::Json(json) = body
                && let Ok(value) = serde_json::from_str::<T>(&json)
            {
                heard(value);
            }
            Ok(())
        });
        self.handle
            .run_mobile_plugin::<()>("registerListener", Listener { event, handler })?;
        Ok(())
    }

    /// The document a picker answered with (`content://`), open for reading,
    /// and its name.
    #[cfg(target_os = "android")]
    pub fn open_document(&self, uri: &str) -> Result<(std::fs::File, String)> {
        use std::os::fd::FromRawFd as _;
        #[derive(Deserialize)]
        struct Reply {
            fd: std::os::fd::RawFd,
            name: String,
        }
        let reply = self.call::<Reply>("openDocument", serde_json::json!({ "uri": uri }))?;
        // SAFETY: the plugin detached the descriptor, so this is its only owner.
        let file = unsafe { std::fs::File::from_raw_fd(reply.fd) };
        Ok((file, reply.name))
    }

    /// The pasteboard's text, `None` when it holds none or the user refused
    /// (iOS 16+ asks unless the app's "Paste from Other Apps" allows it).
    pub fn paste_text(&self) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct Reply {
            text: Option<String>,
        }
        self.call::<Reply>("pasteText", ()).map(|r| r.text)
    }

    /// Whether the pasteboard holds text, without reading it (no prompt).
    pub fn paste_has_text(&self) -> Result<bool> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Reply {
            has_text: bool,
        }
        self.call::<Reply>("pasteHint", ()).map(|r| r.has_text)
    }

    /// Copies a secret (a key) to the clipboard marked sensitive, so the
    /// system hides it from its clipboard preview and keyboards from their
    /// suggestions (Android 13+), and clears it after `clear_after_ms` if the
    /// clipboard still holds it (at the app's next focus when it is away
    /// then).
    pub fn copy_secret(&self, text: &str, clear_after_ms: u64) -> Result<()> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Args<'a> {
            text: &'a str,
            clear_after_ms: u64,
        }
        self.call::<serde_json::Value>(
            "copySecret",
            Args {
                text,
                clear_after_ms,
            },
        )
        .map(|_| ())
    }

    /// Puts the system's one-tap Paste button at `place`, or removes it
    /// (`None`). `true` when it is shown (iOS 16+).
    pub fn paste_button(&self, place: Option<&PasteButton>) -> Result<bool> {
        #[derive(Deserialize)]
        struct Reply {
            shown: bool,
        }
        let args = match place {
            Some(p) => serde_json::to_value(p).map_err(std::io::Error::other)?,
            None => serde_json::json!({}),
        };
        self.call::<Reply>("pasteButton", args).map(|r| r.shown)
    }

    /// Opens the app's page in the system settings. `true` when it opened.
    pub fn open_app_settings(&self) -> Result<bool> {
        #[derive(Deserialize)]
        struct Reply {
            opened: bool,
        }
        self.call::<Reply>("openAppSettings", ()).map(|r| r.opened)
    }

    /// Opens the system's location switch (Android). `true` when it opened.
    pub fn open_location_settings(&self) -> Result<bool> {
        #[derive(Deserialize)]
        struct Reply {
            opened: bool,
        }
        self.call::<Reply>("openLocationSettings", ())
            .map(|r| r.opened)
    }

    /// Full screen brightness and no screen auto-lock while `on`; the
    /// user's brightness returns with `off` and whenever the app leaves.
    pub fn set_screen_bright(&self, on: bool) -> Result<()> {
        self.call::<serde_json::Value>("setScreenBright", serde_json::json!({ "on": on }))
            .map(drop)
    }

    /// Keeps the screen on while the app is in front and the phone does not
    /// save battery (Battery Saver, Low Power Mode); what the screen does now.
    pub fn set_keep_awake(&self, on: bool) -> Result<ScreenKept> {
        self.call("setKeepAwake", serde_json::json!({ "on": on }))
    }

    /// Calls `changed` each time the screen is kept on or no longer, also by
    /// Battery Saver or Low Power Mode.
    #[cfg(mobile)]
    pub fn on_screen_kept(
        &self,
        changed: impl Fn(ScreenKept) + Send + Sync + 'static,
    ) -> Result<()> {
        self.listen("screenKept", changed)
    }

    /// Whether the connection may charge for data; `true` without one.
    pub fn metered(&self) -> Result<bool> {
        self.connection().map(|c| c.metered)
    }

    pub fn connection(&self) -> Result<Connection> {
        self.call("metered", ())
    }

    /// Where the device is, asked of the OS on every call (its permission
    /// prompt included). `fresh`: only a fix newer than the call, else the
    /// OS's last one at once when it is recent.
    pub fn locate(&self, fresh: bool) -> Result<Located> {
        self.call("locate", serde_json::json!({ "fresh": fresh }))
    }

    /// Opens `url` (https) in the OS's in-app browser over the app.
    pub fn open_in_app(&self, url: &str) -> Result<()> {
        self.call::<serde_json::Value>("openInApp", serde_json::json!({ "url": url }))
            .map(drop)
    }

    /// Replaces the app's launcher shortcuts.
    pub fn set_shortcuts(&self, shortcuts: &[LauncherShortcut]) -> Result<()> {
        self.call::<serde_json::Value>(
            "setShortcuts",
            serde_json::json!({ "shortcuts": shortcuts }),
        )
        .map(drop)
    }

    /// The system bars' icons: light (`true`, for a dark app) or dark.
    pub fn set_status_bar(&self, light_icons: bool) -> Result<()> {
        let style = if light_icons { "light" } else { "dark" };
        self.call::<serde_json::Value>("setStatusBar", serde_json::json!({ "style": style }))
            .map(drop)
    }

    /// iOS: lifts the copy of the launch screen the plugin keeps over the
    /// window while the renderer starts (`DevicePlugin.launchDone`).
    pub fn launch_done(&self) -> Result<()> {
        self.call::<serde_json::Value>("launchDone", serde_json::json!({}))
            .map(drop)
    }

    /// The cover laid over the app when it stopped (Android) or left (iOS) goes
    /// once the web view has drawn what the renderer has now; answers at once.
    pub fn uncover(&self) -> Result<()> {
        self.call::<serde_json::Value>("uncover", ()).map(drop)
    }

    /// Keeps the window out of screenshots and recordings (Android:
    /// `FLAG_SECURE`), or covers it whenever the app is not active (the app
    /// switcher's snapshot) and while the screen is captured (iOS, which
    /// cannot block a screenshot). Returns once the window has it.
    pub fn set_secure(&self, on: bool) -> Result<()> {
        self.call::<serde_json::Value>("setSecure", serde_json::json!({ "on": on }))
            .map(drop)
    }

    /// The share sheet. A file is written to the cache's `share/` directory first (the only place the
    /// Android file provider serves). The caller deletes that directory.
    pub fn share(&self, share: Share, cache_dir: &std::path::Path) -> Result<Shared> {
        let mut path = None;
        let mut mime_type = None;
        let mut holds_keys = false;
        if let Some(mut file) = share.file {
            let written = write_shared(cache_dir, &file.name, &file.data);
            zeroize::Zeroize::zeroize(&mut file.data);
            path = Some(written?.to_string_lossy().into_owned());
            mime_type = Some(file.mime_type);
            holds_keys = file.holds_keys;
        }
        let reply: ShareReply = self.call(
            "share",
            ShareArgs {
                title: share.title,
                text: share.text,
                url: share.url,
                path,
                mime_type,
                holds_keys,
            },
        )?;
        Ok(reply.shared())
    }

    /// Runs the native method `method` with `args`.
    #[cfg(mobile)]
    fn call<T: DeserializeOwned>(&self, method: &str, args: impl Serialize) -> Result<T> {
        Ok(self.handle.run_mobile_plugin(method, args)?)
    }

    #[cfg(not(mobile))]
    fn call<T: DeserializeOwned>(&self, _method: &str, _args: impl Serialize) -> Result<T> {
        Err(Error::Unsupported)
    }
}

/// [`DwDevice`] from any Tauri handle.
pub trait DwDeviceExt<R: Runtime> {
    fn dw_device(&self) -> &DwDevice<R>;
}

impl<R: Runtime, T: Manager<R>> DwDeviceExt<R> for T {
    fn dw_device(&self) -> &DwDevice<R> {
        self.state::<DwDevice<R>>().inner()
    }
}

/// The plugin, for `tauri::Builder::plugin`.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(NAME)
        .setup(|app, api| {
            app.manage(native(app, api)?);
            Ok(())
        })
        .build()
}

#[cfg(mobile)]
fn native<R: Runtime>(
    _app: &AppHandle<R>,
    api: PluginApi<R, ()>,
) -> std::result::Result<DwDevice<R>, Box<dyn std::error::Error>> {
    Ok(DwDevice {
        handle: mobile::register(api)?,
    })
}

#[cfg(not(mobile))]
fn native<R: Runtime>(
    app: &AppHandle<R>,
    _api: PluginApi<R, ()>,
) -> std::result::Result<DwDevice<R>, Box<dyn std::error::Error>> {
    Ok(DwDevice { _app: app.clone() })
}

#[cfg(test)]
mod tests {
    use super::{NativeBiometric, NativeInfo};

    #[test]
    fn a_second_share_leaves_the_first_file_as_it_is() {
        let cache = std::env::temp_dir().join(format!("dw-device-share-{}", std::process::id()));
        std::fs::create_dir_all(cache.join("share/0")).unwrap();
        let share =
            |data: &[u8]| super::write_shared(&cache, "../dashpay-report.txt", data).unwrap();
        let (first, second) = (share(b"first"), share(b"second"));
        assert_ne!(first, second);
        for (path, data) in [(&first, "first"), (&second, "second")] {
            assert_eq!(std::fs::read_to_string(path).unwrap(), data);
            assert_eq!(path.file_name().unwrap(), "dashpay-report.txt");
            assert_eq!(
                path.parent().unwrap().parent().unwrap(),
                cache.join("share")
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = |p: &std::path::Path| {
                    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
                };
                assert_eq!((mode(path.parent().unwrap()), mode(path)), (0o700, 0o600));
            }
        }
        std::fs::remove_dir_all(cache).unwrap();
    }

    /// Only "Save to Files" says that a file is kept: a completed Copy, Print or message does not.
    #[test]
    fn a_completed_share_is_a_saved_file_only_from_save_to_files() {
        let shared = |reply: &str| {
            serde_json::from_str::<super::ShareReply>(reply)
                .unwrap()
                .shared()
        };
        let by = |activity: &str| {
            shared(&format!(
                r#"{{"outcome":"shared","activity":"{activity}"}}"#
            ))
        };
        assert_eq!(by(super::SAVE_TO_FILES), super::Shared::Saved);
        for sent in [
            "com.apple.UIKit.activity.CopyToPasteboard",
            "com.apple.UIKit.activity.Print",
            "com.apple.UIKit.activity.AirDrop",
            "com.apple.UIKit.activity.Mail",
            "org.example.notes.share",
        ] {
            assert_eq!(by(sent), super::Shared::Sent, "{sent}");
        }
        assert_eq!(shared(r#"{"outcome":"shared"}"#), super::Shared::Sent);
        let failed =
            r#"{"outcome":"failed","activity":"com.apple.DocumentManagerUICore.SaveToFiles"}"#;
        assert_eq!(shared(failed), super::Shared::Failed);
        let closed =
            r#"{"outcome":"cancelled","activity":"com.apple.DocumentManagerUICore.SaveToFiles"}"#;
        assert_eq!(shared(closed), super::Shared::Cancelled);
        assert_eq!(
            shared(r#"{"outcome":"cancelled"}"#),
            super::Shared::Cancelled
        );
    }

    #[test]
    fn a_share_file_s_debug_leaves_its_bytes_out() {
        let file = super::ShareFile {
            name: "keys.txt".into(),
            mime_type: "text/plain".into(),
            data: b"not a key".to_vec(),
            holds_keys: true,
        };
        assert_eq!(
            format!("{file:?}"),
            r#"ShareFile { name: "keys.txt", mime_type: "text/plain", data: <9 bytes>, holds_keys: true }"#
        );
    }

    #[test]
    fn native_info_reads_the_biometric_kind_and_survives_an_unknown_one() {
        let read = |json: &str| serde_json::from_str::<NativeInfo>(json).unwrap();
        let touch =
            read(r#"{"haptics":true,"camera":true,"textScale":1.0,"biometricKind":"fingerprint"}"#);
        assert_eq!(touch.biometric_kind, Some(NativeBiometric::Fingerprint));
        let later =
            read(r#"{"haptics":true,"camera":true,"textScale":1.3,"biometricKind":"optic"}"#);
        assert_eq!(later.biometric_kind, Some(NativeBiometric::Other));
        assert!(later.haptics && later.text_scale > 1.0);
        assert_eq!(
            read(r#"{"haptics":false,"camera":false}"#).biometric_kind,
            None
        );
    }

    use super::Presence;

    #[test]
    fn every_presence_the_platforms_send_reads_as_its_own_state() {
        let read = |s: &str| serde_json::from_str::<Presence>(s).unwrap();
        assert_eq!(read("\"front\""), Presence::Front);
        assert_eq!(read("\"covered\""), Presence::Covered);
        assert_eq!(read("\"browsing\""), Presence::Browsing);
        assert_eq!(read("\"away\""), Presence::Away);
        assert!(serde_json::from_str::<Presence>("\"browser\"").is_err());
    }

    #[test]
    fn scanner_start_reads_every_native_outcome() {
        let read = |s: &str| serde_json::from_str::<super::ScannerStart>(s).unwrap();
        assert_eq!(
            read(r#"{"kind":"live","torch":true}"#),
            super::ScannerStart::Live { torch: true }
        );
        assert_eq!(
            read(r#"{"kind":"live"}"#),
            super::ScannerStart::Live { torch: false }
        );
        assert_eq!(read(r#"{"kind":"denied"}"#), super::ScannerStart::Denied);
        assert_eq!(
            read(r#"{"kind":"noCamera"}"#),
            super::ScannerStart::NoCamera
        );
        assert_eq!(
            read(r#"{"kind":"unavailable"}"#),
            super::ScannerStart::Unavailable
        );
    }
}
