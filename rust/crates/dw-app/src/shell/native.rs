//! The plugins `run` adds before the app's own: one instance per data root
//! and the saved window geometry.

use std::path::Path;

use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use tauri_plugin_window_state::StateFlags;

use crate::launch::LaunchOptions;

/// A second launch hands its command line to the running app, which comes
/// forward and queues the links in it, and exits.
///
/// The instance is the data root's, as in dash-qt (its IPC server name
/// hashes the data directory): on Linux each canonical root (`root`, from
/// [`crate::instance::data_root`]) takes a D-Bus name of its own, the
/// default root too, so wallets in two data roots (and parallel test runs)
/// do not meet. On Windows the plugin keys by the bundle identifier only:
/// one instance per user session. It joins the forwarded arguments with
/// `|` and splits them there again, so [`rejoin_split_args`] puts a link
/// back together (D22).
///
/// Linux without a D-Bus session bus: no plugin (`None`, logged), since the
/// plugin panics on a malformed bus address and does nothing without a bus.
/// A second launch then stops at the data root's instance lock
/// ([`crate::instance::InstanceLock`]) without opening the wallet.
///
/// Not on macOS (`None`): LaunchServices already keeps one app instance
/// and hands links over as `RunEvent::Opened`, and the plugin's macOS
/// socket has a fixed name in the shared `/tmp`, which another local user
/// could take first and so swallow every launch and its arguments. A direct
/// launch of the binary, which LaunchServices does not see, stops at the
/// instance lock.
pub fn single_instance<R: Runtime>(root: &Path) -> Option<TauriPlugin<R>> {
    #[cfg(target_os = "macos")]
    {
        let _ = root;
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        if let Err(e) = zbus::blocking::Connection::session() {
            eprintln!(
                "dw-app: no D-Bus session bus ({e}): a second launch on this data root \
                 stops at its instance lock instead of handing its links over"
            );
            return None;
        }
        let builder = tauri_plugin_single_instance::Builder::new().callback(|app, args, _cwd| {
            #[cfg(windows)]
            let args = rejoin_split_args(args);
            super::reveal(app);
            super::deliver_links(app, args, super::links::LinkSource::Forwarded);
        });
        #[cfg(target_os = "linux")]
        let builder = builder.dbus_id(dbus_id(root));
        #[cfg(not(target_os = "linux"))]
        let _ = root;
        Some(builder.build())
    }
}

/// Windows: creates the main window, which `tauri.windows.conf.json` leaves
/// to the setup hook, once the WebView2 profile is free (#1314). The last
/// instance's WebView2 processes can hold the profile for a while after it
/// ends; a launch then got "The requested resource is in use" (0x800700AA),
/// Tauri's own window creation panicked, and a link the OS opened was lost.
/// It waits up to 60 s for the profile's lock file (after a forced end
/// Windows took over 20 s to free it), then retries a busy creation in what
/// is left of that time. A failed window takes the app
/// menu with it when Windows destroys it, so the menu is set again after a
/// retry.
#[cfg(windows)]
pub(crate) fn create_main_window<R: Runtime>(app: &tauri::App<R>) -> tauri::Result<()> {
    use std::time::{Duration, Instant};
    let windows = &app.config().app.windows;
    // The tests' mock context configures no window at all.
    if windows.is_empty() {
        return Ok(());
    }
    let config = windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or(tauri::Error::WindowNotFound)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let pause = || pump_messages_for(Duration::from_millis(250));
    let mut waited = false;
    while webview_profile_busy(app) && Instant::now() < deadline {
        #[cfg(feature = "selftest")]
        if !waited {
            crate::selftest_trace("startup webview-wait");
        }
        waited = true;
        pause();
    }
    #[cfg(feature = "selftest")]
    if waited {
        crate::selftest_trace("startup webview-free");
    }
    let _ = waited;
    // WebView2's other processes can lag behind its lock file.
    let deadline = deadline.max(Instant::now() + Duration::from_secs(5));
    let mut retried = false;
    loop {
        // Hidden until the setup hook shows it, so a failed try flashes no window.
        match tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
            .visible(false)
            .build()
        {
            Ok(_) => break,
            Err(e)
                if e.to_string().to_ascii_lowercase().contains("0x800700aa")
                    && Instant::now() < deadline =>
            {
                eprintln!("dw-app: the window's webview profile is in use; retrying");
                #[cfg(feature = "selftest")]
                crate::selftest_trace("startup webview-retry");
                retried = true;
                pause();
            }
            Err(e) => return Err(e),
        }
    }
    if retried {
        app.set_menu(super::menu::build(app.handle())?)?;
    }
    Ok(())
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum DrainOutcome {
    Empty,
    Quit,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitOutcome {
    Message,
    Timeout,
    Failed,
}

/// Waits up to `wait` while pumping messages: drains any queued messages
/// before waiting, dispatches messages that arrive mid-wait without cutting
/// the wait short, and falls back to `sleep` for the remainder if `WM_QUIT`
/// was re-posted or the wait call fails.
#[cfg(any(windows, test))]
fn pump_until(
    wait: std::time::Duration,
    mut now: impl FnMut() -> std::time::Instant,
    mut drain: impl FnMut() -> DrainOutcome,
    mut wait_input: impl FnMut(u32) -> WaitOutcome,
    mut sleep: impl FnMut(std::time::Duration),
) {
    let deadline = now() + wait;
    loop {
        if drain() == DrainOutcome::Quit {
            if let Some(left) = deadline.checked_duration_since(now()) {
                sleep(left);
            }
            return;
        }
        let Some(left) = deadline.checked_duration_since(now()) else {
            return;
        };
        let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
        if ms == 0 {
            return;
        }
        match wait_input(ms) {
            WaitOutcome::Message => continue,
            WaitOutcome::Timeout => return,
            WaitOutcome::Failed => {
                sleep(left);
                return;
            }
        }
    }
}

/// Waits `wait` while handling this thread's messages, so the
/// single-instance window answers a second launch's forwarded link
/// during [`create_main_window`]'s wait instead of letting its
/// `SendMessageTimeoutW` run out.
#[cfg(windows)]
fn pump_messages_for(wait: std::time::Duration) {
    use std::ffi::c_void;
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MsgWaitForMultipleObjects(
            count: u32,
            handles: *const *mut c_void,
            wait_all: i32,
            milliseconds: u32,
            wake_mask: u32,
        ) -> u32;
        fn PeekMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(exit_code: i32);
    }
    const QS_ALLINPUT: u32 = 0x04ff;
    const PM_REMOVE: u32 = 1;
    const WM_QUIT: u32 = 0x0012;
    const WAIT_TIMEOUT: u32 = 0x0102;
    pump_until(
        wait,
        std::time::Instant::now,
        || unsafe {
            let mut msg = Msg {
                hwnd: std::ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                pt: Point { x: 0, y: 0 },
            };
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wparam as i32);
                    return DrainOutcome::Quit;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DrainOutcome::Empty
        },
        |ms| match unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms, QS_ALLINPUT) } {
            0 => WaitOutcome::Message,
            WAIT_TIMEOUT => WaitOutcome::Timeout,
            _ => WaitOutcome::Failed,
        },
        std::thread::sleep,
    );
}

/// The WebView2 profile Tauri gives the window (`app_local_data_dir`, which
/// WebView2 extends with `EBWebView`) is held by a browser process: its
/// `lockfile` cannot be opened exclusively.
#[cfg(windows)]
fn webview_profile_busy<R: Runtime>(app: &tauri::App<R>) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use tauri::Manager;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let Ok(dir) = app.path().app_local_data_dir() else {
        return false;
    };
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join("EBWebView").join("lockfile"))
        .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// Debug builds only: set, a refused launch prints its refusal and shows no
/// dialog (the e2e harness's refused launches, which no one answers).
#[cfg(debug_assertions)]
pub const NO_LAUNCH_DIALOG: &str = "DW_NO_LAUNCH_DIALOG";

/// Gives up the single-instance plugin's claim (its D-Bus name, or its
/// mutex and message window), so a launch made while this one shows its
/// refusal no longer hands its links to a process about to exit. Nothing
/// without the plugin.
pub fn release_single_instance<R: Runtime, M: tauri::Manager<R>>(app: &M) {
    #[cfg(not(target_os = "macos"))]
    tauri_plugin_single_instance::destroy(app);
    #[cfg(target_os = "macos")]
    let _ = app;
}

/// Shows the dialog of a launch the instance lock refused and waits for its
/// button; the launch exits after it. It runs before the event loop (and,
/// without the single-instance plugin, before Tauri starts), so it is the
/// OS's own message box (GTK's on Linux), not the dialog plugin's.
pub fn show_refusal(dialog: crate::instance::RefusalDialog) {
    let [title, body, button] = [dialog.title, dialog.body, dialog.button].map(super::texts::say);
    #[cfg(debug_assertions)]
    if std::env::var_os(NO_LAUNCH_DIALOG).is_some() {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::{DialogExt, GtkWindowExt};
        // A dialog on its own GTK thread (rfd's) never shows once Tauri has
        // started GTK on this one.
        if !gtk::is_initialized_main_thread() && gtk::init().is_err() {
            return;
        }
        crate::shell::appimage::pin_gtk_theme();
        let message = gtk::MessageDialog::new(
            None::<&gtk::Window>,
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Info,
            gtk::ButtonsType::None,
            &body,
        );
        message.set_title(&title);
        message.add_button(&button, gtk::ResponseType::Ok);
        message.run();
        message.close();
    }
    #[cfg(not(target_os = "linux"))]
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::OkCustom(button))
        .show();
}

const VALUE_OPTIONS: &[&str] = &[
    "--datadir",
    "--network",
    "--spv-peer",
    "--dapi",
    "--quorum-url",
    "--ca-cert",
    "--protocol-version",
    "--collateral-rpc",
    "--selftest",
    "--selftest-pause",
    "--selftest-passphrase-file",
    "--selftest-link-trace",
    "--theme",
    "--window-size",
];

const FLAG_ARGS: &[&str] = &[
    "--help",
    "-h",
    "--build-facts",
    "--sync",
    "--no-sync",
    "--no-platform",
];

/// Puts back together the arguments that the Windows plugin's `|` split
/// cut up (D22). A piece with a link scheme starts a link only at an
/// argument boundary: the first argument, or just after a flag, or after
/// an option and its value ended at the next `--` piece. Every other
/// piece is joined back onto the argument it was cut from, so a piece of
/// an option's value that happens to start with a scheme
/// (`--dapi=https://…/a|dashwallet://scanqr`) never becomes a link of its
/// own. From a link on, every piece is that link, joined again with `|`
/// (`pay:…?label=a|dash:…` stays one payment link). A forwarded Windows
/// launch thus carries at most one link, which is what the registered
/// `"%1"` handler passes; arguments after a link are not supported there.
pub fn rejoin_split_args(args: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let mut i = 0;
    if let Some(exe) = args.first() {
        out.push(exe.clone());
        i = 1;
    }
    let joined_arg = |args: &[String], i: &mut usize| {
        let mut arg = args[*i].clone();
        *i += 1;
        while *i < args.len() && !args[*i].starts_with("--") {
            arg.push('|');
            arg.push_str(&args[*i]);
            *i += 1;
        }
        arg
    };
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            out.push(arg.clone());
            i += 1;
            continue;
        }
        if super::links::link_scheme(arg).is_some() {
            out.push(args[i..].join("|"));
            break;
        }
        if FLAG_ARGS.contains(&arg.as_str()) {
            out.push(arg.clone());
            i += 1;
            continue;
        }
        if VALUE_OPTIONS.contains(&arg.as_str()) {
            out.push(arg.clone());
            i += 1;
            if i < args.len() && !args[i].starts_with("--") {
                out.push(joined_arg(&args, &mut i));
            }
            continue;
        }
        out.push(joined_arg(&args, &mut i));
    }
    out
}

/// The D-Bus name prefix of the instance for the canonical data root
/// `root`: the bundle identifier and a 64-bit FNV-1a of the path. An
/// element may not start with a digit, hence the `d`.
pub fn dbus_id(root: &Path) -> String {
    let hash = root
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("org.dash.wallet.desktop.d{hash:016x}")
}

/// Saves the main window's size, position, maximised and full-screen state
/// at exit and restores them at launch, in `<data root>/window-state.json`
/// (`run` always sets `data_dir` to the resolved root; without one, the
/// platform config directory). `--window-size`
/// and the self-test, which need a known geometry, neither read nor write
/// it.
pub fn window_state<R: Runtime>(launch: &LaunchOptions) -> Option<TauriPlugin<R>> {
    if launch.window_size.is_some() || launch.selftest.is_some() {
        return None;
    }
    let mut builder = tauri_plugin_window_state::Builder::new().with_state_flags(
        StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED | StateFlags::FULLSCREEN,
    );
    if let Some(dir) = &launch.data_dir {
        // An absolute file name replaces the config directory it is joined to.
        builder = builder.with_filename(
            std::path::absolute(dir)
                .unwrap_or_else(|_| dir.clone())
                .join("window-state.json")
                .to_string_lossy()
                .into_owned(),
        );
    }
    Some(builder.build())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Windows overlay repeats the main window's configuration (a JSON
    /// merge replaces the array whole), only leaving its creation to the
    /// setup hook.
    #[test]
    fn the_windows_window_config_matches_the_base_one() {
        let windows = |text: &str| -> serde_json::Value {
            serde_json::from_str::<serde_json::Value>(text).unwrap()["app"]["windows"].clone()
        };
        let mut base = windows(include_str!("../../tauri.conf.json"));
        let overlay = windows(include_str!("../../tauri.windows.conf.json"));
        base[0]["create"] = false.into();
        assert_eq!(overlay, base);
    }

    /// On a display smaller than 1280×820 the first window shrinks to the
    /// work area before `center` places it, so its title bar and sidebar
    /// stay on screen. Tauri leaves the title bar out of the height on macOS
    /// and Linux: 56 physical pixels is 28 points at a 2× scale.
    #[test]
    fn the_main_window_fits_a_small_display() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(
            config["app"]["windows"][0]["preventOverflow"],
            serde_json::json!({ "width": 0, "height": 56 })
        );
    }

    /// The queued links as `take_links` routes them without a session.
    fn routed(shell: &super::super::Shell) -> Vec<super::super::links::LinkRoute> {
        shell
            .inbox
            .drain("regtest")
            .unwrap()
            .into_iter()
            .map(|l| crate::shell::links::route("regtest", &l.unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn each_data_root_has_its_own_bus_name() {
        let a = dbus_id(Path::new("/home/u/wallet-a"));
        let b = dbus_id(Path::new("/home/u/wallet-b"));
        assert_ne!(a, b);
        assert_eq!(a, dbus_id(Path::new("/home/u/wallet-a")));
        // D-Bus: elements of [A-Za-z0-9_], none starting with a digit.
        let last = a.rsplit('.').next().unwrap();
        assert!(last.starts_with('d') && last.len() == 17, "{a}");
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
    }

    #[cfg(unix)]
    #[test]
    fn one_root_has_one_bus_name_however_it_is_spelled() {
        use crate::instance::data_root;
        let dir = dw_testutil::private_tempdir();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
        let via_link = dir.path().join("link/wallet");
        // The default root before it exists, then the same as `--datadir`
        // through a symlinked parent, and directly.
        let default = data_root(None, || Some(via_link.clone())).unwrap();
        let name = dbus_id(&default);
        for spelling in [
            &via_link,
            &real.join("wallet"),
            &dir.path().join("link/../real/wallet"),
        ] {
            assert_eq!(
                dbus_id(&data_root(Some(spelling), || unreachable!()).unwrap()),
                name
            );
        }
        assert_ne!(
            name,
            dbus_id(&data_root(Some(&real.join("other")), || unreachable!()).unwrap())
        );
    }

    #[test]
    fn a_split_link_is_rejoined_and_never_becomes_two() {
        const A: &str = "XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg";
        const B: &str = "Xr8vG1hSKgCjSD3zcEKGDzWmW5tVJsbQvr";
        let exe = r"C:\Program Files\DashPay Desktop\dashpay-desktop.exe".to_string();
        // What the primary gets for `dashpay-desktop.exe "<link>"`: the plugin
        // joined the arguments with `|` and split them there.
        let split = |link: &str| -> Vec<String> {
            std::iter::once(exe.clone())
                .chain(link.split('|').map(String::from))
                .collect()
        };
        let label = format!("pay:{A}?label=a|b");
        assert_eq!(rejoin_split_args(split(&label)), [exe.clone(), label]);
        let two = format!("pay:{A}?label=a|dash:{B}");
        let rejoined = rejoin_split_args(split(&two));
        assert_eq!(rejoined, [exe.clone(), two]);
        // One link reaches the queue, not a `pay:` and a `dash:`.
        let shell = super::super::Shell::new(None);
        assert_eq!(
            shell.queue(rejoined, super::super::links::LinkSource::Forwarded),
            1
        );
        // No link: nothing changes.
        let flags = vec![exe.clone(), "--datadir".into(), "C:\\w".into()];
        assert_eq!(rejoin_split_args(flags.clone()), flags);
        let separated = vec![exe.clone(), "--".into(), "dashwallet://scanqr".into()];
        assert_eq!(rejoin_split_args(separated.clone()), separated);
    }

    #[test]
    fn a_scheme_inside_an_option_value_is_no_link() {
        let exe = r"C:\Program Files\DashPay Desktop\dashpay-desktop.exe".to_string();
        let shell = super::super::Shell::new(None);
        for pieces in [
            vec![
                exe.clone(),
                "--datadir".into(),
                r"C:\w".into(),
                "--dapi=https://example.invalid/a".into(),
                "dashwallet://scanqr".into(),
            ],
            vec![
                exe.clone(),
                "--dapi".into(),
                "https://example.invalid/a".into(),
                "dashwallet://scanqr".into(),
            ],
        ] {
            let rejoined = rejoin_split_args(pieces);
            assert!(
                !rejoined.iter().any(|a| a == "dashwallet://scanqr"),
                "{rejoined:?}"
            );
            assert_eq!(
                shell.queue(rejoined, super::super::links::LinkSource::Forwarded),
                0
            );
        }
        let genuine = rejoin_split_args(vec![
            exe.clone(),
            "--no-sync".into(),
            "dashwallet://scanqr".into(),
        ]);
        assert_eq!(
            shell.queue(genuine, super::super::links::LinkSource::Forwarded),
            1
        );
    }

    #[test]
    fn pump_until_pumps_messages_without_cutting_wait_or_spinning_on_quit() {
        use std::cell::Cell;
        use std::time::{Duration, Instant};

        // Message arrives at 40 ms: drained, then the remaining 210 ms are waited.
        let t = Cell::new(Instant::now());
        let mut drains = 0usize;
        let mut waits = Vec::new();
        let mut slept = Vec::new();
        pump_until(
            Duration::from_millis(250),
            || t.get(),
            || {
                drains += 1;
                DrainOutcome::Empty
            },
            |ms| {
                waits.push(ms);
                if waits.len() == 1 {
                    t.set(t.get() + Duration::from_millis(40));
                    WaitOutcome::Message
                } else {
                    t.set(t.get() + Duration::from_millis(u64::from(ms)));
                    WaitOutcome::Timeout
                }
            },
            |d| slept.push(d),
        );
        assert_eq!(drains, 2);
        assert_eq!(waits, vec![250, 210]);
        assert!(slept.is_empty());

        // WM_QUIT during drain stops pumping and sleeps the remaining wait.
        let t = Cell::new(Instant::now());
        let mut waits = 0usize;
        let mut slept = Vec::new();
        pump_until(
            Duration::from_millis(250),
            || t.get(),
            || {
                t.set(t.get() + Duration::from_millis(10));
                DrainOutcome::Quit
            },
            |_| {
                waits += 1;
                WaitOutcome::Message
            },
            |d| slept.push(d),
        );
        assert_eq!(waits, 0);
        assert_eq!(slept, vec![Duration::from_millis(240)]);

        // A wait failure sleeps the remaining wait.
        let t = Cell::new(Instant::now());
        let mut slept = Vec::new();
        pump_until(
            Duration::from_millis(250),
            || t.get(),
            || DrainOutcome::Empty,
            |_| WaitOutcome::Failed,
            |d| slept.push(d),
        );
        assert_eq!(slept, vec![Duration::from_millis(250)]);
    }

    /// CI's Windows deep-link leg (`ci/github/deep-links.sh`), as the
    /// running app receives it. The OS starts `"dashpay-desktop.exe" "%1"` with
    /// the link after the Windows shell gave it a `/`; that launch's plugin
    /// sends `{cwd}|{argv joined with |}` (tauri-plugin-single-instance
    /// 2.5.3, windows.rs), and the running app's plugin splits it at every
    /// `|`, takes the first piece as the cwd and hands the rest over.
    #[test]
    fn windows_forwarded_links_route_as_ci_sends_them() {
        use super::super::Shell;
        use super::super::links::{LinkRoute, LinkSource};
        const ADDRESS: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
        const IDENTITY: &str = "US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx";
        let exe = r"C:\Users\runneradmin\AppData\Local\DashPay Desktop\dashpay-desktop.exe";
        let forwarded = |link: &str| -> Vec<String> {
            let data = format!(r"C:\Windows\system32|{exe}|{link}");
            let mut pieces = data.split('|');
            let _cwd = pieces.next().unwrap();
            rejoin_split_args(pieces.map(String::from).collect())
        };
        let shell = Shell::new(None);
        for link in [
            format!("pay:{ADDRESS}?label=Second"),
            format!("dashpay://user/?id={IDENTITY}&username=bob"),
            "dashwallet://scanqr/".to_owned(),
        ] {
            assert_eq!(
                shell.queue_from(forwarded(&link), LinkSource::Forwarded, true),
                1
            );
        }
        let routes = routed(&shell);
        assert!(
            matches!(&routes[0], LinkRoute::Pay { uri, .. } if uri.address == ADDRESS),
            "{routes:?}"
        );
        assert_eq!(
            routes[1],
            LinkRoute::AddContact {
                identity: IDENTITY.into(),
                username: "bob".into()
            }
        );
        assert_eq!(routes[2], LinkRoute::ScanQr);
        // Without the shell's slash undone, the dashpay: link is no link
        // (CI run 38558102495: "routed rejected notALink").
        let slashed = format!("dashpay://user/?id={IDENTITY}&username=bob");
        assert_eq!(
            shell.queue_from(forwarded(&slashed), LinkSource::Forwarded, false),
            1
        );
        assert!(matches!(routed(&shell)[..], [LinkRoute::Rejected { .. }]));
    }

    #[test]
    fn a_fixed_geometry_skips_the_saved_one() {
        let fixed = LaunchOptions {
            window_size: Some((1000, 620)),
            ..LaunchOptions::default()
        };
        assert!(window_state::<tauri::test::MockRuntime>(&fixed).is_none());
        assert!(window_state::<tauri::test::MockRuntime>(&LaunchOptions::default()).is_some());
    }
}
