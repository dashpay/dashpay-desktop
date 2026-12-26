//! The device the app runs on, for the renderer's `app/device.ts`: what it
//! is and what it can do ([`DeviceInfo`]), and the native calls behind
//! `device.*` (`api::device`).
//!
//! On the desktop the answers are this build's own facts and every native
//! call is unsupported. On Android and iOS `shell::mobile` installs a
//! [`NativeDevice`] backed by the official plugins and our own
//! `tauri-plugin-dw-device`. Adding a call: a method here with a default of
//! [`unsupported`], its implementation in `shell::mobile`, a command in
//! `api::device` and its wrapper in `app/device.ts`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The OS the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DeviceOs {
    Macos,
    Windows,
    Linux,
    Android,
    Ios,
}

impl DeviceOs {
    pub const fn current() -> Self {
        if cfg!(target_os = "android") {
            DeviceOs::Android
        } else if cfg!(target_os = "ios") {
            DeviceOs::Ios
        } else if cfg!(target_os = "macos") {
            DeviceOs::Macos
        } else if cfg!(windows) {
            DeviceOs::Windows
        } else {
            DeviceOs::Linux
        }
    }
}

/// What this build, on this device, can do. Each flag is true only when
/// the call behind it works here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCapabilities {
    /// `device_haptic` gives a feel.
    pub haptics: bool,
    /// `device_share` opens the OS share sheet.
    pub share: bool,
    /// The native live QR scanner (`device_scanner_start`) is available on this
    /// device (a phone with a camera).
    pub native_scan: bool,
    /// The OS has a back gesture or button that reaches the renderer's history.
    pub system_back: bool,
    /// `shell_sync`'s `secretShown` really keeps the screen out of
    /// screenshots, recordings and the app switcher.
    pub screen_protection: bool,
    /// The OS can show the app's notifications (`device_notifications`,
    /// `device_notify`).
    pub notifications: bool,
    /// `device_open_maps` opens the OS's maps app.
    pub maps: bool,
    /// A file manager the app can show a folder in, and paths the user
    /// browses (a computer).
    pub file_manager: bool,
    /// `choose_file_path` and `open_file` hand back a file the app can read
    /// (a phone's copy of the document picked). Absent on a computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub file_picker: Option<bool>,
    /// The app can start with the user's session.
    pub launch_at_login: bool,
    /// A screen region to read a QR code from (a computer's).
    pub screen_capture: bool,
    /// The app updates itself (otherwise an app store does).
    pub self_update: bool,
    /// The web view reads clipboard text on request (Paste beside a field):
    /// WKWebView shows the system Paste bubble. Absent where the shell does not
    /// know, so the renderer asks the web view itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub paste_text: Option<bool>,
    /// `device_paste_button` puts the system's one-tap Paste button (iOS
    /// 16+'s `UIPasteControl`) over the renderer's; `device_paste_text` and
    /// `device_paste_hint` read the pasteboard natively.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub paste_button: Option<bool>,
    /// `device_open_app_settings` opens the app's page in the system settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub app_settings: Option<bool>,
    /// `device_open_location_settings` opens the system's location switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub location_settings: Option<bool>,
    /// `device_set_screen_bright` turns the screen to full and keeps it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub screen_bright: Option<bool>,
    /// `device_locate` asks the OS where the device is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub locate: Option<bool>,
    /// `device_share` takes `supportLog`: the app's log goes with the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub support_log: Option<bool>,
    /// Settings lists the experimental features: a computer, and a phone's
    /// debug build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub experiments: Option<bool>,
}

/// What `device_info` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub os: DeviceOs,
    /// A phone or tablet build.
    pub mobile: bool,
    pub capabilities: DeviceCapabilities,
    /// The OS text size against its default, where it is not 1 (a phone's
    /// accessibility setting, which its web view does not apply itself).
    #[ts(optional)]
    pub text_scale: Option<f32>,
    /// What the phone's biometric reads (iOS: Face ID or Touch ID), where the
    /// shell knows; the renderer names the biometric by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub biometric_kind: Option<BiometricKind>,
    /// The region set in the system (`DE`), where the web view does not tell
    /// it ([`system_region`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub region: Option<String>,
}

/// The region set in the system's settings, as an ISO 3166 country code.
/// WebKit tells the page only the locales it ships (`en-GB` for English in
/// Germany, `de-DE` for German in Switzerland), so macOS and iOS are asked;
/// `None` elsewhere, and where the system names no country.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn system_region() -> Option<String> {
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyCurrent() -> *const std::ffi::c_void;
    }

    // SAFETY: takes nothing, and hands over a locale that is the callee's to release.
    unsafe { region_of(CFLocaleCopyCurrent()) }
}

/// The country a `CFLocale` names; releases it.
///
/// # Safety
/// `locale` is null or a `CFLocale` this call owns.
#[cfg(any(target_os = "macos", target_os = "ios"))]
unsafe fn region_of(locale: *const std::ffi::c_void) -> Option<String> {
    use std::ffi::{CStr, c_char, c_void};

    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFLocaleCountryCode: *const c_void;
        fn CFLocaleGetValue(locale: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringGetCString(
            string: *const c_void,
            to: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(object: *const c_void);
    }

    if locale.is_null() {
        return None;
    }
    let mut code: [c_char; 16] = [0; 16];
    // SAFETY: the locale is ours until its release, the string it lends is read before that, and
    // the buffer's own length bounds the write, which ends it with a NUL when it succeeds.
    let read = unsafe {
        let region = CFLocaleGetValue(locale, kCFLocaleCountryCode);
        let read = !region.is_null()
            && CFStringGetCString(region, code.as_mut_ptr(), code.len() as isize, UTF8) != 0;
        CFRelease(locale);
        read
    };
    if !read {
        return None;
    }
    // SAFETY: written above, with its NUL.
    let code = unsafe { CStr::from_ptr(code.as_ptr()) };
    country(code.to_str().ok()?)
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn system_region() -> Option<String> {
    None
}

/// A country's code; not an area of several (`001`, `419`).
#[cfg(any(test, target_os = "macos", target_os = "ios"))]
fn country(code: &str) -> Option<String> {
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())).then(|| code.to_owned())
}

/// A biometric by what it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum BiometricKind {
    Face,
    Fingerprint,
}

impl DeviceInfo {
    /// This build without a native device: the desktop's facts.
    pub fn desktop() -> Self {
        let os = DeviceOs::current();
        DeviceInfo {
            os,
            mobile: cfg!(mobile),
            text_scale: None,
            biometric_kind: None,
            region: system_region(),
            capabilities: DeviceCapabilities {
                screen_protection: matches!(os, DeviceOs::Macos | DeviceOs::Windows),
                file_manager: cfg!(desktop),
                launch_at_login: cfg!(desktop),
                screen_capture: cfg!(desktop),
                self_update: cfg!(desktop),
                experiments: cfg!(desktop).then_some(true),
                ..DeviceCapabilities::default()
            },
        }
    }
}

/// A feel for `device_haptic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum HapticKind {
    Selection,
    Light,
    Success,
    Warning,
    Error,
}

/// What `device_share` hands the share sheet: text, a link, a file, or
/// several of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShareContent {
    #[ts(optional)]
    pub title: Option<String>,
    #[ts(optional)]
    pub text: Option<String>,
    #[ts(optional)]
    pub url: Option<String>,
    #[ts(optional)]
    pub file: Option<ShareFile>,
    /// The text goes as the head of a file that holds the app's log
    /// (`capabilities.supportLog`), which dw-app reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub support_log: Option<bool>,
}

/// A file for the share sheet (a CSV, a QR image).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShareFile {
    /// The name the receiving app sees.
    pub name: String,
    pub mime_type: String,
    /// The bytes, base64.
    pub data_base64: String,
    /// A plaintext key export: the sheet offers only ways to save or send the
    /// file, no copy, print or contact. Set by dw-app alone, never over IPC.
    #[serde(skip)]
    #[ts(skip)]
    pub holds_keys: bool,
}

/// Its bytes may be a plaintext key export: never in a log.
impl std::fmt::Debug for ShareFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareFile")
            .field("name", &self.name)
            .field("mime_type", &self.mime_type)
            .field(
                "data_base64",
                &format_args!("<{} chars>", self.data_base64.len()),
            )
            .field("holds_keys", &self.holds_keys)
            .finish()
    }
}

/// How the share sheet closed, as far as the OS tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ShareOutcome {
    /// A file is where the user saved it (iOS's Save to Files).
    Saved,
    /// It went to something the user picked, which may keep it or not.
    Shared,
    /// It ended with an error, and may have gone out before or not (iOS).
    Failed,
    Cancelled,
}

/// The system bars' icons: `light` icons for a dark app, `dark` for a light one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum BarStyle {
    Light,
    Dark,
}

/// The OS's answer about notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum NotificationPermission {
    Granted,
    Denied,
    /// Not asked yet: `device_notifications(true)` asks.
    Prompt,
}

/// A point on the map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

/// What `device_locate` answers (`Located` in app/device.ts).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Located {
    Found {
        at: GeoPoint,
        /// The OS's last fix, a few minutes old at most, answered at once:
        /// `device_locate(fresh)` brings a newer one.
        recent: bool,
    },
    /// The user or a restriction refused, and the OS asks no more: Settings
    /// turns it back on (`device_open_app_settings`).
    Denied,
    /// The user said no this time; the next call asks again.
    Dismissed,
    /// Location is off for the whole phone: no app setting turns it on; the
    /// system's location switch does (`device_open_location_settings`,
    /// where the shell can open it).
    Off,
    /// No fix: location services off, no signal, or no answer in time.
    Unavailable,
}

/// How `device_paste_button` draws the system Paste button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PasteMode {
    /// "Paste".
    Label,
    /// The clipboard icon only.
    Icon,
    /// Both.
    IconAndLabel,
}

/// Where `device_paste_button` puts the system Paste button: the
/// renderer's own button's box (`getBoundingClientRect()`, CSS pixels) and
/// its colours, so the system one covers it exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PastePlace {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// `#rrggbb` or `#rrggbbaa`; the system's tint when absent.
    #[ts(optional)]
    pub background: Option<String>,
    #[ts(optional)]
    pub foreground: Option<String>,
    #[ts(optional)]
    pub mode: Option<PasteMode>,
    /// After a paste, empty the clipboard unless something was copied since (a
    /// recovery phrase): the web view refuses its own clear without a tap in the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub clear: Option<bool>,
    /// The button's corner radius in points: the system one takes the same
    /// shape (a capsule from half its height).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub radius: Option<f64>,
}

/// What `device_paste_hint` knows without reading the pasteboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PasteHint {
    /// The pasteboard holds text (worth offering Paste).
    pub has_text: bool,
}

/// What `device_scanner_start` answers (`ScannerStart` in app/device.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ScannerStart {
    /// Camera preview is live behind the transparent web view; `torch` is true
    /// when the active camera has a torch flash.
    Live { torch: bool },
    /// Camera permission was denied or restricted.
    Denied,
    /// No camera is available on this device.
    NoCamera,
    /// The camera could not start.
    Unavailable,
}

/// Why a native call did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// Not on this build or device.
    Unsupported,
    /// The OS refused or the call failed.
    Failed(String),
}

pub type DeviceResult<T> = Result<T, DeviceError>;

pub fn unsupported<T>() -> DeviceResult<T> {
    Err(DeviceError::Unsupported)
}

/// The native side of `device.*`. Calls block (a mobile plugin call waits
/// for the main thread); `api::device` runs them off the async runtime.
pub trait NativeDevice: Send + Sync {
    fn info(&self) -> DeviceInfo;
    fn haptic(&self, _kind: HapticKind) -> DeviceResult<()> {
        unsupported()
    }
    fn share(&self, _content: ShareContent) -> DeviceResult<ShareOutcome> {
        unsupported()
    }
    fn set_status_bar(&self, _style: BarStyle) -> DeviceResult<()> {
        unsupported()
    }
    /// Opens the maps app at `query` (an address or `lat,lon`).
    fn open_maps(&self, _query: &str) -> DeviceResult<()> {
        unsupported()
    }
    /// Notifications' state; asks the OS first when `ask` and not yet asked.
    fn notifications(&self, _ask: bool) -> DeviceResult<NotificationPermission> {
        unsupported()
    }
    /// The app is in front and active (shell::notices, the background
    /// Auto-Lock); the desktop's window always counts as in front.
    fn foreground(&self) -> bool {
        true
    }
    /// Shows a notification now; a tap on it opens `target`.
    fn notify(
        &self,
        _title: &str,
        _body: &str,
        _target: Option<&super::OpenTarget>,
    ) -> DeviceResult<()> {
        unsupported()
    }
    /// The renderer's first frame worth showing is up: a launch screen the
    /// shell keeps over the window goes (iOS).
    fn launch_done(&self) {}
    /// The document the user picked, open for reading, and its name. The
    /// OS's own copy of it, where it made one, is gone once this returns.
    fn open_document(&self, _document: &str) -> DeviceResult<(std::fs::File, String)> {
        unsupported()
    }
    fn paste_text(&self) -> DeviceResult<Option<String>> {
        unsupported()
    }
    fn paste_hint(&self) -> DeviceResult<PasteHint> {
        unsupported()
    }
    fn paste_button(&self, _place: Option<PastePlace>) -> DeviceResult<bool> {
        unsupported()
    }
    /// Copies a secret marked sensitive, cleared after a while if still there.
    fn copy_secret(&self, _text: &str) -> DeviceResult<()> {
        unsupported()
    }
    fn open_app_settings(&self) -> DeviceResult<()> {
        unsupported()
    }
    fn open_location_settings(&self) -> DeviceResult<()> {
        unsupported()
    }
    fn set_screen_bright(&self, _on: bool) -> DeviceResult<()> {
        unsupported()
    }
    fn locate(&self, _fresh: bool) -> DeviceResult<Located> {
        unsupported()
    }
    /// The connection may charge for data (mobile data, a phone's hotspot),
    /// or there is none.
    fn metered(&self) -> DeviceResult<bool> {
        unsupported()
    }
    /// Opens an https page the shell itself built (a Buy Dash provider) in
    /// the OS's in-app browser over the app (the plugin's `openInApp`:
    /// Android Custom Tabs, iOS `SFSafariViewController` where its plugin has
    /// the method). Any failure: the caller opens the system browser instead.
    fn open_in_app(&self, _url: &str) -> DeviceResult<()> {
        unsupported()
    }

    /// Keeps the renderer's words for what the shell shows outside the web
    /// view (notifications, launcher shortcuts).
    fn set_texts(&self, _texts: super::notices::ShellTexts) -> DeviceResult<()> {
        Ok(())
    }

    /// Starts the native live QR scanner preview behind the transparent web view.
    fn scanner_start(&self) -> DeviceResult<ScannerStart> {
        unsupported()
    }

    /// Stops the native live QR scanner and removes its preview view.
    fn scanner_stop(&self) -> DeviceResult<()> {
        unsupported()
    }

    /// Toggles the active native scanner's torch and returns the resulting state.
    fn scanner_torch(&self, _on: bool) -> DeviceResult<bool> {
        unsupported()
    }
}

/// The desktop: its facts, and a secret's copy.
pub struct Desktop;

impl NativeDevice for Desktop {
    fn info(&self) -> DeviceInfo {
        DeviceInfo::desktop()
    }

    /// Windows and macOS: kept out of clipboard history, the cloud
    /// clipboard and other devices ([`dw_desktop::clipboard`]), and taken
    /// back off at the next lock or quit while the clipboard still holds it
    /// ([`clear_secret`]). Elsewhere unsupported: the renderer writes it.
    fn copy_secret(&self, text: &str) -> DeviceResult<()> {
        dw_desktop::clipboard::SECRETS
            .copy(text)
            .map_err(|e| match e {
                dw_desktop::DesktopError::Unsupported(_) => DeviceError::Unsupported,
                e => DeviceError::Failed(e.to_string()),
            })
    }
}

/// Empties the clipboard if it still holds the last secret the desktop
/// copied (the vault locked, the app quits). Blocks briefly while another
/// app holds the clipboard.
#[cfg_attr(mobile, allow(dead_code))]
pub(crate) fn clear_secret() {
    if let Err(e) = dw_desktop::clipboard::SECRETS.clear() {
        tracing::warn!(error = %e, "could not take a copied secret off the clipboard");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call the phone leaves out is "unsupported" without a word.
    #[test]
    fn a_phone_answers_every_call_there_is() {
        let calls = |source: &str, of: &str| -> std::collections::BTreeSet<String> {
            let (_, body) = source.split_once(of).expect(of);
            let (body, _) = body.split_once("\n}\n").expect("its end");
            (body.lines())
                .filter_map(|line| line.strip_prefix("    fn ")?.split('(').next())
                .map(str::to_owned)
                .collect()
        };
        let there_are = calls(include_str!("device.rs"), "pub trait NativeDevice");
        let answered = calls(include_str!("mobile.rs"), "impl NativeDevice for Phone");
        assert!(there_are.len() > 20);
        assert_eq!(there_are, answered);
    }

    #[test]
    fn a_share_file_s_debug_leaves_its_bytes_out() {
        let file = ShareFile {
            name: "keys.txt".into(),
            mime_type: "text/plain".into(),
            data_base64: "bm90IGEga2V5".into(),
            holds_keys: true,
        };
        assert_eq!(
            format!("{file:?}"),
            r#"ShareFile { name: "keys.txt", mime_type: "text/plain", data_base64: <12 chars>, holds_keys: true }"#
        );
    }

    #[test]
    fn the_desktop_reports_its_own_build() {
        let info = Desktop.info();
        assert_eq!(info.os, DeviceOs::current());
        assert!(!info.mobile);
        let caps = info.capabilities;
        assert!(
            caps.file_manager && caps.self_update && caps.launch_at_login && caps.screen_capture
        );
        assert!(!caps.haptics && !caps.share && !caps.native_scan && !caps.system_back);
        assert_eq!(
            caps.screen_protection,
            cfg!(any(target_os = "macos", windows))
        );
        assert_eq!(
            Desktop.haptic(HapticKind::Light),
            Err(DeviceError::Unsupported)
        );
    }

    /// The settings that WebKit folds into another country, and an area that is none.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn the_system_names_the_country_of_its_locale() {
        use std::ffi::{CString, c_char, c_void};

        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFStringCreateWithCString(
                alloc: *const c_void,
                text: *const c_char,
                encoding: u32,
            ) -> *const c_void;
            fn CFLocaleCreate(alloc: *const c_void, id: *const c_void) -> *const c_void;
            fn CFRelease(object: *const c_void);
        }

        let of = |id: &str| {
            let text = CString::new(id).unwrap();
            // SAFETY: the text outlives the call, the locale keeps what it needs of the string,
            // and each object made here is released once.
            unsafe {
                let string =
                    CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), 0x0800_0100);
                let locale = CFLocaleCreate(std::ptr::null(), string);
                CFRelease(string);
                region_of(locale)
            }
        };
        for (id, region) in [
            ("en_DE", Some("DE")),
            ("en_US@rg=dezzzz", Some("DE")),
            ("de_CH", Some("CH")),
            ("zh_Hans_CN", Some("CN")),
            ("en_001", None),
            ("es_419", None),
            ("en", None),
        ] {
            assert_eq!(of(id).as_deref(), region, "{id}");
        }
    }

    #[test]
    fn a_region_is_a_country_or_nothing() {
        assert_eq!(country("DE").as_deref(), Some("DE"));
        for area in ["001", "419", "", "de", "DEU"] {
            assert_eq!(country(area), None, "{area}");
        }
        // A Mac whose settings name a country answers with one.
        #[cfg(target_os = "macos")]
        {
            let set = std::process::Command::new("defaults")
                .args(["read", "-g", "AppleLocale"])
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
                .unwrap_or_default();
            let named = set.rsplit_once('_').and_then(|(_, area)| country(area));
            if named.is_some() {
                assert_eq!(system_region(), named, "{set}");
            }
            assert_eq!(DeviceInfo::desktop().region, system_region());
        }
        if cfg!(not(any(target_os = "macos", target_os = "ios"))) {
            let json = serde_json::to_value(DeviceInfo::desktop()).unwrap();
            assert!(json.get("region").is_none(), "{json}");
        }
    }

    #[test]
    fn info_serialises_for_the_renderer() {
        let json = serde_json::to_value(DeviceInfo {
            os: DeviceOs::Android,
            mobile: true,
            text_scale: Some(1.3),
            biometric_kind: Some(BiometricKind::Fingerprint),
            region: Some("DE".into()),
            capabilities: DeviceCapabilities {
                native_scan: true,
                ..Default::default()
            },
        })
        .unwrap();
        assert_eq!(json["os"], "android");
        assert_eq!(json["biometricKind"], "fingerprint");
        assert_eq!(json["region"], "DE");
        assert_eq!(json["capabilities"]["nativeScan"], true);
        assert_eq!(json["capabilities"]["fileManager"], false);
    }

    #[test]
    fn new_calls_answer_in_the_renderers_shapes() {
        // app/device.ts `Located`.
        assert_eq!(
            serde_json::to_value(Located::Found {
                at: GeoPoint {
                    lat: 41.88,
                    lon: -87.63
                },
                recent: true,
            })
            .unwrap(),
            serde_json::json!({"kind": "found", "at": {"lat": 41.88, "lon": -87.63}, "recent": true})
        );
        assert_eq!(
            serde_json::to_value(Located::Dismissed).unwrap(),
            serde_json::json!({"kind": "dismissed"})
        );
        assert_eq!(
            serde_json::to_value(Located::Off).unwrap(),
            serde_json::json!({"kind": "off"})
        );
        assert_eq!(
            serde_json::to_value(Located::Denied).unwrap(),
            serde_json::json!({"kind": "denied"})
        );
        let place: PastePlace = serde_json::from_value(serde_json::json!({
            "x": 300.5, "y": 120, "width": 64, "height": 44, "mode": "label"
        }))
        .unwrap();
        assert_eq!(place.mode, Some(PasteMode::Label));
        assert_eq!(place.background, None);
        // Absent flags stay absent: the desktop reports none of the new calls.
        let caps = serde_json::to_value(DeviceInfo::desktop().capabilities).unwrap();
        assert!(caps.get("locate").is_none() && caps.get("pasteButton").is_none());
        assert_eq!(
            serde_json::to_value(ScannerStart::Live { torch: true }).unwrap(),
            serde_json::json!({"kind": "live", "torch": true})
        );
        assert_eq!(
            serde_json::to_value(ScannerStart::Denied).unwrap(),
            serde_json::json!({"kind": "denied"})
        );
        assert_eq!(
            serde_json::to_value(ScannerStart::NoCamera).unwrap(),
            serde_json::json!({"kind": "noCamera"})
        );
        assert_eq!(
            serde_json::to_value(ScannerStart::Unavailable).unwrap(),
            serde_json::json!({"kind": "unavailable"})
        );
    }
}
