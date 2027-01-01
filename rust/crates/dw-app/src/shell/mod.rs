//! The shell around the renderer (U-01, DASHPAY §4): deep links, the native
//! menus, the tray, one instance per data root and the window's size and
//! position across launches.
//!
//! Everything the shell tells the renderer is one Tauri event,
//! `shell://event`, with a [`ShellEvent`] payload: a menu or tray command,
//! or "links are waiting" (the renderer then takes them, [`links`]). The
//! renderer owns navigation; the shell never changes the page itself.
//!
//! The native parts (plugins, menus, tray) are added in [`native`] by `run`
//! only: tests build the app on the mock runtime without them.

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod appimage;
#[cfg(any(mobile, test))]
pub(crate) mod awake;
#[cfg_attr(desktop, allow(dead_code))]
pub mod away;
pub mod camera;
pub mod device;
pub mod files;
#[cfg(target_os = "ios")]
pub mod ios;
pub mod links;
#[cfg(desktop)]
pub mod menu;
#[cfg(mobile)]
pub mod mobile;
#[cfg(desktop)]
pub mod native;
#[cfg_attr(desktop, allow(dead_code))]
pub mod notices;
#[cfg(desktop)]
pub mod quit;
pub mod sleep;
#[cfg(any(target_os = "ios", all(test, unix)))]
pub mod stdio;
// Phones send no desktop words: only `say` is called there.
#[cfg_attr(mobile, allow(dead_code))]
pub mod texts;
#[cfg(desktop)]
pub mod tray;
#[cfg_attr(desktop, allow(dead_code))]
pub mod vault_lock;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod webview_health;

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use ts_rs::TS;

use self::links::{Inbox, LinkSource, link_scheme};

/// The Tauri event the shell sends, with a [`ShellEvent`] payload.
pub const EVENT: &str = "shell://event";

/// What the shell tells the renderer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ShellEvent {
    /// Links are queued: call `takeLinks`.
    LinksPending,
    /// A menu, tray or shortcut command.
    Command { command: ShellCommand },
    /// WalletConnect proposals or sessions changed on the testnet relay.
    WalletConnectChanged,
    /// The user tapped an OS notification: open what it is about.
    Open { target: OpenTarget },
    /// A phone: the user came back, left, or a system surface of the app's
    /// own covers it ([`Presence`]). Auto-Lock counts only time away; the
    /// shell has already locked the vault when `Front` arrives after a
    /// longer absence.
    Presence {
        state: Presence,
        /// With `Front` after `Away`: how long the user was away.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional, type = "number")]
        away_ms: Option<u64>,
    },
    /// A phone's screen is kept on, or no longer, while a long catch-up runs
    /// (`shell::awake`).
    Awake { on: bool },
    /// Whether the sync waits for Wi-Fi has changed: read it (`sync_wait`).
    SyncWait,
    /// The system Paste button (`device_paste_button`) was tapped: its text
    /// follows as `Pasted` with the same `id`.
    PasteBegan {
        #[ts(type = "number")]
        id: u64,
    },
    /// The system Paste button (`device_paste_button`) pasted `text`.
    Pasted {
        text: String,
        /// The `PasteBegan` this answers; absent from a shell that sends none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional, type = "number")]
        id: Option<u64>,
    },
    /// The phone's native live QR scanner (`device_scanner_start`) decoded one
    /// or more codes. Texts may carry bearer keys, so never log them.
    Scanned { texts: Vec<String> },
    /// The live scanner's camera failed or another app took it: its preview
    /// is gone, and `device_scanner_start` tries again.
    ScannerLost,
}

/// Whether the user is in the app, on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    /// In front and active.
    Front,
    /// Still in the app, under a system surface of its own: a Face ID
    /// prompt, a permission alert, Control Center. Not leaving: Auto-Lock
    /// does not count it. A share sheet, photo picker or camera is the app's
    /// own view and changes nothing.
    Covered,
    /// The user left the app (home, another app, the lock screen).
    Away,
}

/// What a tapped OS notification is about (`shell::notices`), as the bell
/// opens it: a wallet's transaction, or a contact's pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OpenTarget {
    Transaction { wallet_id: String, txid: String },
    Contact { wallet_id: String, contact: String },
}

/// A command from the native menus or the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ShellCommand {
    Navigate {
        route: Route,
    },
    /// Tools, on this tab (dash-qt's Information/Console/Peers/Repair and
    /// the advanced tools, DASHPAY §4).
    Tools {
        tab: ToolsTab,
    },
    /// File ▸ Open URI… (QT-019).
    OpenUri,
    Lock,
    ToggleDiscreet,
    About,
    /// Wallet ▸ Add Wallet… (create or restore another wallet, U-02 D14).
    AddWallet,
    /// Wallet ▸ Show Recovery Phrase… (IOS-003, U-02 D13).
    RecoveryPhrase,
}

/// A top-level page of the window (DASHPAY §4 information architecture).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum Route {
    Home,
    Pay,
    Receive,
    Contacts,
    Activity,
    CoinJoin,
    Swap,
    Explore,
    Marketplace,
    /// Experimental WalletConnect v2 (testnet only).
    WalletConnect,
    /// Masternodes ▸ Governance (MG-09); My masternodes comes with MG-10.
    Masternodes,
    Notifications,
    Profile,
    Settings,
    Tools,
    JoinDashPay,
}

/// A tab of Tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ToolsTab {
    Information,
    Console,
    Peers,
    Repair,
    AddressBook,
    SignVerify,
    Psbt,
    CoinSelection,
}

/// What the native menus mirror from the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellSync {
    /// Discreet mode is on (Wallet ▸ Discreet is checked).
    pub discreet: bool,
    /// An unlocked vault exists (Wallet ▸ Lock is enabled).
    pub can_lock: bool,
    /// A recovery phrase or passphrase field is on screen: the main window's
    /// contents are kept out of screenshots and screen sharing where the OS
    /// allows (macOS, Windows; U-02 D15).
    pub secret_shown: bool,
}

type SyncFn = Box<dyn Fn(ShellSync) + Send + Sync>;
type UncoverFn = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Applies `secret_shown` to the main window's content protection and
/// answers once the platform has it, or with why it could not (U-02 D27).
type ProtectFn =
    Box<dyn Fn(bool) -> tokio::sync::oneshot::Receiver<Result<(), String>> + Send + Sync>;

/// The shell's state, shared by the commands (through `AppState`) and the
/// native callbacks (through Tauri's managed state), which may run before
/// `AppState` exists.
pub struct Shell {
    pub inbox: Inbox,
    /// Apply a [`ShellSync`] to the native menus and the tray, once they exist.
    sync: Mutex<Vec<SyncFn>>,
    /// Applies the content protection ([`protect_secrets`]); none without a
    /// window (the IPC tests).
    protect: Mutex<Option<ProtectFn>>,
    /// Shows the native file dialogs ([`files::install`]); none without a
    /// window (the IPC tests install a fake one).
    choose: Mutex<Option<files::ChooseFn>>,
    /// A file dialog is open: a second is refused, not stacked (U-05 D31).
    choosing: AtomicBool,
    /// The phone's native calls (`shell::mobile`); none on the desktop.
    native: std::sync::OnceLock<Arc<dyn device::NativeDevice>>,
    /// Takes away the cover a phone lays over the app when it stops
    /// ([`cover_on_return`]); none where there is none.
    uncover: std::sync::OnceLock<UncoverFn>,
    /// The page loaded and listens: a phone repeats a `front` it may have missed
    /// (`shell::mobile::page_loaded`); none elsewhere.
    page_loaded: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Sends a command to the renderer ([`Shell::command`]); set by the shell that has one.
    emitter: std::sync::OnceLock<Box<dyn Fn(ShellEvent) + Send + Sync>>,
    /// Commands that came before the renderer took its first links.
    deferred: Mutex<Option<Vec<ShellEvent>>>,
    /// The self-test's link trace (`--selftest-link-trace`), behind a lock:
    /// lines come from concurrent commands and native callbacks.
    trace: Option<Mutex<PathBuf>>,
}

impl Shell {
    pub fn new(trace: Option<PathBuf>) -> Self {
        Shell {
            inbox: Inbox::default(),
            sync: Mutex::default(),
            protect: Mutex::default(),
            choose: Mutex::default(),
            choosing: AtomicBool::new(false),
            native: std::sync::OnceLock::new(),
            uncover: std::sync::OnceLock::new(),
            page_loaded: std::sync::OnceLock::new(),
            emitter: std::sync::OnceLock::new(),
            deferred: Mutex::new(Some(Vec::new())),
            trace: trace.map(Mutex::new),
        }
    }

    pub fn on_sync(&self, f: SyncFn) {
        self.sync.lock().unwrap_or_else(|e| e.into_inner()).push(f);
    }

    pub fn sync(&self, state: ShellSync) {
        for f in &*self.sync.lock().unwrap_or_else(|e| e.into_inner()) {
            f(state);
        }
    }

    pub fn on_protect(&self, f: ProtectFn) {
        *self.protect.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// Turns the main window's content protection on or off and returns
    /// once the platform applied it (U-02 D27): the renderer shows a secret
    /// only after this answered `Ok` for `true`.
    pub async fn protect(&self, on: bool) -> Result<(), String> {
        let applied = self
            .protect
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|f| f(on));
        match applied {
            // Only the IPC tests run without `protect_secrets`; anywhere else
            // a missing hook must not read as protected.
            None if cfg!(test) => Ok(()),
            None => Err("no content protection is set up".to_owned()),
            Some(reply) => reply
                .await
                .unwrap_or_else(|_| Err("the main thread did not run the change".to_owned())),
        }
    }

    /// The renderer drew the app's return: the phone's cover goes once that
    /// frame is on screen. A native call, so not on the main thread.
    pub fn uncover(&self) -> Result<(), String> {
        self.uncover.get().map_or(Ok(()), |f| f())
    }

    /// The page loaded and listens for shell events ([`Shell::page_loaded`]'s hook).
    pub fn page_loaded(&self) {
        if let Some(f) = self.page_loaded.get() {
            f();
        }
    }

    /// Installs what a page load does (a phone's), once.
    pub fn on_page_loaded(&self, f: Box<dyn Fn() + Send + Sync>) {
        let _ = self.page_loaded.set(f);
    }

    /// Installs the phone's native calls, once.
    pub fn set_native(&self, native: Arc<dyn device::NativeDevice>) {
        let _ = self.native.set(native);
    }

    /// The device's facts and calls: the native ones, or the desktop's.
    pub fn device(&self) -> Arc<dyn device::NativeDevice> {
        self.native
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(device::Desktop))
    }

    /// How [`Shell::command`] reaches the renderer.
    pub fn set_emitter(&self, emit: Box<dyn Fn(ShellEvent) + Send + Sync>) {
        let _ = self.emitter.set(emit);
    }

    /// Sends `command` to the renderer (a launcher shortcut), or keeps it
    /// until the renderer has started: its first `take_links`.
    pub fn command(&self, command: ShellCommand) {
        self.send(ShellEvent::Command { command });
    }

    /// Sends `event` to the renderer (a launcher shortcut, a tapped
    /// notification), or keeps it until the renderer has started.
    ///
    /// Presence never waits: a phone's cover stays up until the page hears
    /// `front`, and Welcome before a network is chosen and the screens of a
    /// network that did not open take no links. A page that was not listening
    /// yet gets it again ([`Shell::page_loaded`]).
    pub fn send(&self, event: ShellEvent) {
        if !matches!(event, ShellEvent::Presence { .. })
            && let Some(waiting) = self
                .deferred
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            waiting.push(event);
            return;
        }
        if let Some(emit) = self.emitter.get() {
            emit(event);
        }
    }

    /// The renderer took its links: it listens now. Sends what waited.
    pub fn renderer_ready(&self) {
        let waiting = self
            .deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let (Some(waiting), Some(emit)) = (waiting, self.emitter.get()) {
            for event in waiting {
                emit(event);
            }
        }
    }

    pub fn on_choose(&self, f: files::ChooseFn) {
        *self.choose.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// Shows a file dialog and answers with the path the user chose, `None`
    /// when they cancelled; an error when no dialog can be shown.
    /// One dialog at a time: while one is open, another request is an error.
    pub async fn choose(&self, request: files::FileRequest) -> Result<Option<PathBuf>, String> {
        if self.choosing.swap(true, Ordering::AcqRel) {
            return Err("a file dialog is already open".to_owned());
        }
        struct Open<'a>(&'a AtomicBool);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _open = Open(&self.choosing);
        let shown = self
            .choose
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|f| f(request));
        match shown {
            None => Err("no file dialog is set up".to_owned()),
            Some(reply) => reply
                .await
                .map_err(|_| "the file dialog did not answer".to_owned()),
        }
    }

    /// Appends `line` to the self-test's link trace, if there is one. Lines
    /// name schemes and routes, never a link's text; one that would (a route
    /// name the renderer sent) is redacted (DP5-01 D14).
    ///
    /// One write per line, under the lock: `escape_debug` formats a character
    /// at a time, and written straight into the unbuffered file that was one
    /// write per character, so the renderer's concurrent `routed pay` and
    /// `routed ready` interleaved into lines the CI link jobs never matched
    /// (Windows CI).
    pub fn trace(&self, line: &str) {
        let Some(path) = &self.trace else { return };
        let path = path.lock().unwrap_or_else(|e| e.into_inner());
        let line = format!("{}\n", dw_uri::redact::redact_links(line).escape_debug());
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&*path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            eprintln!("dw-app: link trace: {e}");
        }
    }

    /// Queues the arguments that are links (`args` may hold others: a
    /// forwarded command line does) and returns how many were queued.
    pub fn queue(&self, args: impl IntoIterator<Item = String>, source: LinkSource) -> usize {
        self.queue_from(args, source, cfg!(windows))
    }

    /// [`Shell::queue`]. `windows_shell`: a launch's links came through the
    /// Windows shell, which adds a `/` to some ([`links::without_shell_slash`]).
    fn queue_from(
        &self,
        args: impl IntoIterator<Item = String>,
        source: LinkSource,
        windows_shell: bool,
    ) -> usize {
        let mut queued = 0;
        for arg in args {
            let Some(scheme) = link_scheme(&arg) else {
                continue;
            };
            let arg = match source {
                LinkSource::Launch | LinkSource::Forwarded if windows_shell => {
                    links::without_shell_slash(arg)
                }
                _ => arg,
            };
            if self.inbox.deliver(arg) {
                queued += 1;
                self.trace(&format!("received {} {scheme}", source.as_str()));
            } else {
                eprintln!("dw-app: link queue full; a {scheme}: link was dropped");
            }
        }
        queued
    }
}

/// The first link a phone app was handed, by which path ([`launch_duplicate`]).
pub struct FirstLink(Mutex<Option<(String, LinkSource, std::time::Instant)>>);

impl FirstLink {
    pub const fn new() -> Self {
        FirstLink(Mutex::new(None))
    }
}

impl Default for FirstLink {
    fn default() -> Self {
        Self::new()
    }
}

/// The link that launches an Android app can reach it twice, through the
/// deep-link plugin's event (`opened`) and its `get_current` (`launch`), in
/// either order: the second copy, by the other path within a few seconds,
/// is a duplicate. A repeat by the same path is a new click.
pub fn launch_duplicate(first: &FirstLink, url: &str, source: LinkSource) -> bool {
    launch_duplicate_at(first, url, source, std::time::Instant::now())
}

fn launch_duplicate_at(
    first: &FirstLink,
    url: &str,
    source: LinkSource,
    now: std::time::Instant,
) -> bool {
    const WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
    let mut first = first.0.lock().unwrap_or_else(|e| e.into_inner());
    match &*first {
        None => {
            *first = Some((url.to_owned(), source, now));
            false
        }
        Some((seen, by, at)) => {
            let duplicate =
                seen == url && *by != source && now.saturating_duration_since(*at) < WINDOW;
            if duplicate {
                // Settled: later clicks of the same link are new ones.
                *first = Some((String::new(), source, *at));
            }
            duplicate
        }
    }
}

/// The shell's state from Tauri's managed state.
pub fn shell<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Shell>> {
    app.try_state::<Arc<Shell>>().map(|s| Arc::clone(&s))
}

/// Sends `event` to the renderer.
pub fn emit<R: Runtime>(app: &AppHandle<R>, event: ShellEvent) {
    if let Err(e) = app.emit(EVENT, event) {
        eprintln!("dw-app: shell event: {e}");
    }
}

/// Keeps the main window's contents out of screen captures while the
/// renderer shows a secret (`ShellSync::secret_shown`, U-02 D15, D27).
///
/// From any other thread Tauri only queues the change; on the main thread
/// it applies it at once and returns its result, so the change runs there
/// and the answer comes back once it is in effect. Linux has no content
/// protection (D15): nothing to apply, the answer is immediate. A phone
/// applies it through tauri-plugin-dw-device (`shell::mobile::protect`).
pub fn protect_secrets<R: Runtime>(app: &AppHandle<R>) {
    cover_on_return(app);
    let Some(shell) = shell(app) else { return };
    let app = app.clone();
    shell.on_protect(Box::new(move |on| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        // A phone: tauri-plugin-dw-device (Android's FLAG_SECURE, iOS's
        // cover); the call waits for the main thread, so not on it.
        #[cfg(mobile)]
        {
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = tx.send(mobile::protect(&app, on));
            });
        }
        // Tauri's content protection does nothing on Linux.
        #[cfg(desktop)]
        if cfg!(target_os = "linux") {
            let _ = tx.send(if on {
                Err("unsupported: screen-capture protection is not available on Linux".to_owned())
            } else {
                Ok(())
            });
        } else {
            let handle = app.clone();
            // Not run (the event loop is gone): `tx` is dropped with the closure
            // and `Shell::protect` answers with an error.
            let _ = app.run_on_main_thread(move || {
                let applied = match handle.get_webview_window("main") {
                    Some(window) => window.set_content_protected(on).map_err(|e| e.to_string()),
                    None => Err("no main window".to_owned()),
                };
                let _ = tx.send(applied);
            });
        }
        rx
    }));
}

/// A phone: the app is covered from the moment it stops (iOS: resigns or
/// leaves) until the renderer says it drew the return (`device_uncover`), so
/// the wallet frame from before leaving never shows again, nor before the lock
/// screen when Auto-Lock locked. Set up with the content protection
/// ([`protect_secrets`]).
fn cover_on_return<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(mobile)]
    if let Some(shell) = shell(app) {
        use tauri_plugin_dw_device::DwDeviceExt as _;
        let app = app.clone();
        let _ = shell.uncover.set(Box::new(move || {
            app.dw_device().uncover().map_err(|e| e.to_string())
        }));
    }
    #[cfg(not(mobile))]
    let _ = app;
}

/// Shows, restores and focuses the main window.
pub fn reveal<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        #[cfg(desktop)]
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Opens `target` with the OS's handler and does not wait for it: a web
/// link in the browser, or on the desktop a folder in the file manager.
pub fn open_detached(target: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    #[cfg(desktop)]
    return open::that_detached(target);
    #[cfg(mobile)]
    return mobile::open_url(target.as_ref());
}

/// Ends the app through its normal exit path. iOS's event loop ignores an
/// exit request, so there the shell ends the process itself.
pub fn end<R: Runtime>(app: &AppHandle<R>, code: i32) {
    #[cfg(not(target_os = "ios"))]
    app.exit(code);
    #[cfg(target_os = "ios")]
    ios::end(app, code);
}

/// Ends the app and starts it again; a phone app can't start itself, so there
/// it only ends.
pub fn restart<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(not(target_os = "ios"))]
    app.request_restart();
    #[cfg(target_os = "ios")]
    ios::end(app, 0);
}

/// Queues the links among `args`; when there are any, brings the window
/// forward and tells the renderer.
pub fn deliver_links<R: Runtime>(
    app: &AppHandle<R>,
    args: impl IntoIterator<Item = String>,
    source: LinkSource,
) {
    let Some(shell) = shell(app) else { return };
    if shell.queue(args, source) > 0 {
        reveal(app);
        emit(app, ShellEvent::LinksPending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A forwarded launch carries links only: its `--` options, in either
    /// form, are dropped, so a second launch cannot move the running app to
    /// another data root or network.
    #[test]
    fn a_forwarded_launch_acts_on_its_links_only() {
        let shell = Shell::new(None);
        let args = [
            "C:\\dw\\dashpay-desktop.exe",
            "--datadir=C:\\elsewhere",
            "--network=mainnet",
            "--datadir",
            "C:\\elsewhere",
            "--network",
            "mainnet",
            "--theme=dark",
        ]
        .map(String::from);
        for windows_shell in [false, true] {
            assert_eq!(
                shell.queue_from(args.clone(), LinkSource::Forwarded, windows_shell),
                0
            );
        }
        assert!(shell.inbox.is_empty());
        let mut with_link = args.to_vec();
        with_link.push("pay:yPlanted?label=--network=mainnet".into());
        assert_eq!(shell.queue_from(with_link, LinkSource::Forwarded, false), 1);
        assert_eq!(shell.inbox.len(), 1);
    }

    #[tokio::test]
    async fn a_second_file_dialog_is_refused_while_one_is_open() {
        let shell = Arc::new(Shell::new(None));
        let (answer, reply) = tokio::sync::oneshot::channel();
        let reply = Mutex::new(Some(reply));
        shell.on_choose(Box::new(move |_| {
            reply.lock().unwrap().take().unwrap_or_else(|| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let _ = tx.send(None);
                rx
            })
        }));
        let request = files::FileRequest {
            purpose: files::FilePurpose::Psbt,
            save: false,
            start_directory: None,
            suggested_name: None,
        };
        let first = tokio::spawn({
            let (shell, request) = (shell.clone(), request.clone());
            async move { shell.choose(request).await }
        });
        while !shell.choosing.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
        let refused = shell.choose(request.clone()).await.unwrap_err();
        assert!(refused.contains("already open"), "{refused}");
        answer.send(Some(PathBuf::from("/a.psbt"))).unwrap();
        assert_eq!(
            first.await.unwrap().unwrap(),
            Some(PathBuf::from("/a.psbt"))
        );
        // Closed, the next one shows.
        assert_eq!(shell.choose(request.clone()).await.unwrap(), None);

        // A request dropped while its dialog is open (the IPC call went away) frees it too.
        let (_never, reply) = tokio::sync::oneshot::channel();
        let reply = Mutex::new(Some(reply));
        shell.on_choose(Box::new(move |_| {
            reply.lock().unwrap().take().unwrap_or_else(|| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let _ = tx.send(None);
                rx
            })
        }));
        let dropped = tokio::spawn({
            let (shell, request) = (shell.clone(), request.clone());
            async move { shell.choose(request).await }
        });
        while !shell.choosing.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
        dropped.abort();
        let _ = dropped.await;
        assert_eq!(shell.choose(request).await.unwrap(), None);
    }

    #[test]
    fn only_links_are_queued_and_traced_by_scheme() {
        let dir = dw_testutil::private_tempdir();
        let trace = dir.path().join("trace");
        let shell = Shell::new(Some(trace.clone()));
        let args = [
            "/usr/bin/dashpay-desktop",
            "--datadir",
            "/x",
            "dashpay://user?id=secretish&username=bob",
            "Pay:Xabc",
        ];
        let queued = shell.queue(args.map(String::from), LinkSource::Forwarded);
        assert_eq!(queued, 2);
        assert_eq!(shell.inbox.len(), 2);
        assert_eq!(
            std::fs::read_to_string(&trace).unwrap(),
            "received forwarded dashpay\nreceived forwarded pay\n"
        );
    }

    #[test]
    fn concurrent_trace_lines_stay_whole() {
        let dir = dw_testutil::private_tempdir();
        let trace = dir.path().join("trace");
        let shell = Shell::new(Some(trace.clone()));
        let routes = [
            "routed pay",
            "routed ready",
            "routed addContact",
            "routed scanQr",
        ];
        std::thread::scope(|s| {
            for route in routes {
                let shell = &shell;
                s.spawn(move || (0..200).for_each(|_| shell.trace(route)));
            }
        });
        let text = std::fs::read_to_string(&trace).unwrap();
        for line in text.lines() {
            assert!(routes.contains(&line), "a torn trace line: {line:?}");
        }
        for route in routes {
            assert_eq!(text.lines().filter(|l| *l == route).count(), 200, "{route}");
        }
    }

    #[test]
    fn a_launch_link_counts_once_whichever_path_comes_first() {
        let start = std::time::Instant::now();
        let secs = std::time::Duration::from_secs;
        for (one, two) in [
            (LinkSource::Opened, LinkSource::Launch),
            (LinkSource::Launch, LinkSource::Opened),
        ] {
            let first = FirstLink::new();
            assert!(!launch_duplicate_at(&first, "dash:y1", one, start));
            assert!(launch_duplicate_at(&first, "dash:y1", two, start + secs(1)));
            // Settled: the same link again, either way, is a new click.
            assert!(!launch_duplicate_at(
                &first,
                "dash:y1",
                one,
                start + secs(2)
            ));
            assert!(!launch_duplicate_at(
                &first,
                "dash:y1",
                two,
                start + secs(3)
            ));
        }
        let first = FirstLink::new();
        assert!(!launch_duplicate_at(
            &first,
            "dash:y1",
            LinkSource::Opened,
            start
        ));
        // Twice by the same path, or too late, or another link: no duplicate.
        assert!(!launch_duplicate_at(
            &first,
            "dash:y1",
            LinkSource::Opened,
            start + secs(1)
        ));
        assert!(!launch_duplicate_at(
            &first,
            "dash:y2",
            LinkSource::Launch,
            start + secs(1)
        ));
        assert!(!launch_duplicate_at(
            &first,
            "dash:y1",
            LinkSource::Launch,
            start + secs(11)
        ));
    }

    /// A first run's Welcome never takes links: a phone's `front` must reach it all the same, or
    /// the cover laid as the app was left never lifts. What needs the wallet's pages still waits.
    #[test]
    fn presence_reaches_a_page_that_has_taken_no_links() {
        let shell = Shell::new(None);
        let sent = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&sent);
        shell.set_emitter(Box::new(move |event| {
            heard
                .lock()
                .unwrap()
                .push(serde_json::to_value(event).unwrap()["kind"].clone());
        }));
        let presence = |state| ShellEvent::Presence {
            state,
            away_ms: None,
        };
        shell.command(ShellCommand::OpenUri);
        shell.send(presence(Presence::Away));
        shell.send(presence(Presence::Front));
        assert_eq!(*sent.lock().unwrap(), ["presence", "presence"]);
        shell.renderer_ready();
        assert_eq!(*sent.lock().unwrap(), ["presence", "presence", "command"]);
    }

    #[test]
    fn events_serialise_with_a_kind() {
        let json = |e: ShellEvent| serde_json::to_value(e).unwrap();
        assert_eq!(
            json(ShellEvent::LinksPending),
            serde_json::json!({"kind": "linksPending"})
        );
        assert_eq!(
            json(ShellEvent::Command {
                command: ShellCommand::Navigate {
                    route: Route::JoinDashPay
                }
            }),
            serde_json::json!({"kind": "command", "command": {"kind": "navigate", "route": "joinDashPay"}})
        );
        assert_eq!(
            json(ShellEvent::Command {
                command: ShellCommand::Tools {
                    tab: ToolsTab::SignVerify
                }
            }),
            serde_json::json!({"kind": "command", "command": {"kind": "tools", "tab": "signVerify"}})
        );
    }

    #[test]
    fn presence_and_paste_events_serialise_for_the_renderer() {
        let json = |e: ShellEvent| serde_json::to_value(e).unwrap();
        assert_eq!(
            json(ShellEvent::Presence {
                state: Presence::Front,
                away_ms: Some(90_500)
            }),
            serde_json::json!({"kind": "presence", "state": "front", "awayMs": 90_500})
        );
        assert_eq!(
            json(ShellEvent::Presence {
                state: Presence::Covered,
                away_ms: None
            }),
            serde_json::json!({"kind": "presence", "state": "covered"})
        );
        assert_eq!(
            json(ShellEvent::Pasted {
                text: "yLrh".into(),
                id: None
            }),
            serde_json::json!({"kind": "pasted", "text": "yLrh"})
        );
        assert_eq!(
            json(ShellEvent::PasteBegan { id: 7 }),
            serde_json::json!({"kind": "pasteBegan", "id": 7})
        );
        assert_eq!(
            json(ShellEvent::Pasted {
                text: "yLrh".into(),
                id: Some(7)
            }),
            serde_json::json!({"kind": "pasted", "text": "yLrh", "id": 7})
        );
        assert_eq!(
            json(ShellEvent::Scanned {
                texts: vec!["dash:X123".into()]
            }),
            serde_json::json!({"kind": "scanned", "texts": ["dash:X123"]})
        );
        assert_eq!(
            json(ShellEvent::ScannerLost),
            serde_json::json!({"kind": "scannerLost"})
        );
    }
}
