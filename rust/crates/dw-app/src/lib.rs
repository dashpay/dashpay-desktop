//! dashwallet-desktop on Tauri 2 (G-04, ADR 0003; E0-13 binds the facades).
//!
//! The engine is linked in-process: the commands in [`api`] call the
//! dw-engine facades directly, and engine events reach the renderer through
//! [`bridge`]. The renderer is `apps/desktop` (React + TypeScript); its IPC
//! types and command wrappers are generated ([`codegen`]).

// The futures of the platform calls nest deeper than the default.
#![recursion_limit = "256"]

pub mod api;
pub mod bridge;
pub mod codegen;
pub mod coverage;
mod device;
pub mod device_unlock;
#[cfg(test)]
mod device_unlock_tests;
pub mod dto;
pub mod error;
#[cfg(test)]
mod governance_vectors_tests;
#[cfg(test)]
mod history_vectors_tests;
mod https;
pub mod instance;
mod ipc;
#[cfg(test)]
mod ipc_tests;
pub mod launch;
mod locked;
#[cfg(test)]
mod locked_tests;
mod log_line;
pub mod logfile;
#[cfg(test)]
mod masternodes_tests;
mod payment_words;
pub mod phrase_backup;
pub mod pin_unlock;
#[cfg(test)]
mod pin_unlock_tests;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(test)]
mod quit_tests;
pub mod settings;
pub mod shell;
pub mod state;
mod sync_owner;
pub mod updates;
#[cfg(test)]
mod upgrade_path_tests;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

#[cfg(desktop)]
use tauri::RunEvent;
use tauri::plugin::TauriPlugin;
use tauri::{Manager, Runtime, Url};

use crate::error::{AppCode, AppError};
use crate::launch::LaunchOptions;
#[cfg(desktop)]
use crate::launch::ParseOutcome;
use crate::shell::Shell;
use crate::shell::links::LinkSource;
use crate::state::AppState;

/// Origins the main webview may show: the bundled assets (`tauri://localhost`
/// on Linux and macOS, `http://tauri.localhost` on Windows) and, in debug
/// builds, the Vite dev server.
pub fn is_app_url(url: &Url) -> bool {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) => true,
        ("http" | "https", Some("tauri.localhost")) => true,
        ("http", Some("localhost")) if cfg!(debug_assertions) => url.port() == Some(1420),
        _ => false,
    }
}

/// "DashPay Desktop", with " — Testnet" (or another network name) off mainnet (DASHPAY R11).
pub fn window_title(network: &dw_engine::DashNetwork) -> String {
    use dw_engine::DashNetwork as N;
    match network {
        N::Mainnet => "DashPay Desktop".into(),
        N::Testnet => "DashPay Desktop — Testnet".into(),
        N::Regtest => "DashPay Desktop — Regtest".into(),
        N::Devnet { name } => format!("DashPay Desktop — Devnet {name}"),
    }
}

/// Refuses every navigation away from the app (U6): a link in
/// attacker-supplied text can never load a remote page into the window that
/// holds the IPC bridge.
fn navigation_guard<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation-guard")
        .on_navigation(|_, url| {
            let allowed = is_app_url(url);
            if !allowed {
                let url = url.to_string();
                eprintln!(
                    "dw-app: navigation refused: {}",
                    dw_uri::redact::redact_links(&url)
                );
            }
            allowed
        })
        .build()
}

/// SIGTERM and SIGINT end the app through `AppHandle::exit`, so the engine
/// shutdown in `run` (`RunEvent::Exit`) still flushes the wallet databases.
fn exit_on_signal<R: Runtime>(app: tauri::AppHandle<R>) {
    #[cfg(unix)]
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            eprintln!("dw-app: could not install the signal handlers");
            return;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        app.exit(0);
    });
    #[cfg(not(unix))]
    let _ = app;
}

/// WebKitGTK's DMA-BUF renderer is turned off (`WEBKIT_DISABLE_DMABUF_RENDERER=1`)
/// in three cases, unless the user set the variable (any value, "0" included):
///
/// - Without a DRM render node (a VM, a CI runner, remote X) it falls back to
///   software buffers that cost about a second before the first paint; the
///   shared-memory renderer does not (G-02: first paint 0.9–1.8 s instead of
///   2.4–3.0 s on agentbox). A render node the user cannot open counts as one
///   (the check is for the device, not for access to it).
/// - With the NVIDIA proprietary driver it aborts at startup with "Could not
///   create GBM EGL display", so the window never draws. A hybrid laptop whose
///   display runs on the integrated GPU loses DMA-BUF too: slower, not broken.
///   Flatpak hides `/sys/module`; the other probes are visible there.
/// - In the AppImage ([`shell::appimage::current`]). It bundles a WebKitGTK built on Ubuntu 22.04,
///   whose DMA-BUF buffers go through the host's own GBM, Mesa and kernel
///   driver, of any age: a pairing no one tested (#1638). The .deb and the
///   Flatpak use a WebKitGTK built for the graphics stack they run on.
///
/// Other machines with a GPU keep the default.
///
/// # Safety
///
/// It sets an environment variable (which WebKitGTK reads when it creates the
/// web view), so no other thread may exist: call it first in `main`.
#[cfg(target_os = "linux")]
pub unsafe fn webkit_renderer_defaults() {
    const VAR: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    let has_render_node = || {
        std::fs::read_dir("/dev/dri").is_ok_and(|dir| {
            dir.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
        })
    };
    let has_nvidia = || {
        let exists = |p: &str| std::path::Path::new(p).exists();
        exists("/proc/driver/nvidia/version")
            || exists("/sys/module/nvidia")
            || exists("/sys/bus/pci/drivers/nvidia")
            || std::fs::read_dir("/dev").is_ok_and(|dir| {
                dir.flatten().any(|e| {
                    e.file_name()
                        .to_str()
                        .and_then(|n| n.strip_prefix("nvidia"))
                        .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
                })
            })
    };
    if disable_dmabuf_renderer(
        std::env::var_os(VAR),
        in_appimage(),
        has_render_node,
        has_nvidia,
    ) {
        // SAFETY: the caller guarantees that no other thread exists.
        unsafe { std::env::set_var(VAR, "1") };
    }
}

#[cfg(target_os = "linux")]
fn in_appimage() -> bool {
    shell::appimage::current(
        std::env::var_os("APPIMAGE").map(Into::into),
        std::env::var_os("APPDIR").map(Into::into),
        std::env::current_exe().ok(),
    )
    .is_some()
}

/// In the AppImage, the bundle's GTK hook pins `GTK_THEME`
/// ([`shell::appimage::hook_theme`]); it is removed here, and the window's
/// setup pins the same Adwaita through GtkSettings instead, whose dark
/// variant then follows the colour scheme and the app's theme.
///
/// # Safety
///
/// As [`webkit_renderer_defaults`]: no other thread may exist.
#[cfg(target_os = "linux")]
pub unsafe fn gtk_theme_defaults() {
    if !in_appimage() {
        return;
    }
    let pinned = shell::appimage::hook_theme(
        std::env::var_os("GTK_THEME").as_deref(),
        std::env::var_os("APPIMAGE_GTK_THEME").as_deref(),
    );
    if let Some(dark) = pinned {
        // SAFETY: the caller guarantees that no other thread exists.
        unsafe { std::env::remove_var("GTK_THEME") };
        shell::appimage::unpinned_theme(dark);
    }
}

#[cfg(any(target_os = "linux", test))]
fn disable_dmabuf_renderer(
    user_value: Option<std::ffi::OsString>,
    in_appimage: bool,
    has_render_node: impl FnOnce() -> bool,
    has_nvidia: impl FnOnce() -> bool,
) -> bool {
    user_value.is_none() && (in_appimage || !has_render_node() || has_nvidia())
}

/// Milliseconds from the process's creation to now, from `/proc/self/stat`'s
/// `starttime` (field 22, in 1/100 s since boot) and `/proc/uptime`: the part
/// of a cold start before `run` (exec, dynamic linking), which the marks
/// measured from `run` cannot see. Both are CLOCK_BOOTTIME, in 10 ms steps.
#[cfg(any(target_os = "linux", test))]
fn ms_since_process_start(stat: &str, uptime: &str) -> Option<u64> {
    // The command name, in parentheses, may itself contain spaces and ')'.
    let start: u64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let (secs, hundredths) = uptime.split_whitespace().next()?.split_once('.')?;
    let now = secs.parse::<u64>().ok()? * 100 + hundredths.parse::<u64>().ok()?;
    Some(now.checked_sub(start)? * 10)
}

/// What the log file keeps; `DW_LOG`'s filter is added to it. Warnings and
/// errors from every source; info only from those named here, whose lines are
/// the same whether or not a block, or a moment, had a payment of the wallet's.
/// So a source added later writes no info by itself. The sources at `error` warn
/// of what ordinary payments bring too: a lock's proof that takes long, a
/// broadcast that waits for a peer. [`log_line`] judges single lines.
pub const FILE_LOG_FILTER: &str = "warn,dw_app=info,dw_engine::engine=info,\
     dw_engine::platform::bringup=info,dw_engine::rates=info,\
     dw_engine::store_upgrade=info,dw_store_upgrade=info,\
     dash_spv::client::lifecycle=info,dash_spv::client::sync_coordinator=info,\
     dash_spv::network=info,dash_spv::storage=info,\
     dash_spv::sync::block_headers=info,dash_spv::sync::chainlock=info,\
     dash_spv::sync::filter_headers=info,dash_spv::sync::filters=info,\
     dash_spv::sync::masternodes=info,dash_spv::sync::sync_coordinator=info,\
     dash_spv::sync::sync_manager=info,\
     dash_spv::client::transactions=error,dash_spv::sync::filters::pipeline=error,\
     dash_spv::sync::mempool=error,dash_spv::validation::instantlock=error,\
     dash_sdk::platform::transition=error,\
     platform_wallet::wallet::asset_lock=error,\
     platform_wallet::wallet::identity::network::registration=error,\
     platform_wallet::wallet::platform_addresses=error,\
     platform_wallet::wallet::shielded::fund_from_asset_lock=error,\
     platform_wallet::wallet::shielded::operations=error";

/// The log file's filter: [`FILE_LOG_FILTER`], then `DW_LOG`'s directives,
/// which win where both name a target.
pub fn file_log_filter(dw_log: Option<&str>) -> String {
    match dw_log {
        Some(more) => format!("{FILE_LOG_FILTER},{more}"),
        None => FILE_LOG_FILTER.to_owned(),
    }
}

/// A phone's filters, of what is printed and of the log file. A `debug` build
/// prints at info where `DW_LOG` says nothing, which the file does not follow.
#[cfg(any(mobile, test))]
pub(crate) fn phone_log_filters(dw_log: Option<String>, debug: bool) -> (Option<String>, String) {
    let file = file_log_filter(dw_log.as_deref());
    (dw_log.or_else(|| debug.then(|| "info".to_owned())), file)
}

/// Whether [`install_logging`] gave the logger a file sink.
static LOGS_TO_FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Installs the process's logger. Each sink takes its own filter (EnvFilter
/// syntax): `stderr`, and `file` for the log file, which keeps the events
/// until [`open_log_file`] names it. Every line goes through
/// [`dw_uri::redact::RedactingWriter`], so no link or part of one reaches
/// a log (DASHPAY §3.8, DP5-01 D14). The file, which people send on, also
/// holds nothing of a payment or of who made it ([`log_line`]).
pub fn install_logging(stderr: Option<&str>, file: Option<&str>) -> Result<(), String> {
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;
    use tracing_subscriber::{EnvFilter, Layer as _};
    // No colour: the redaction reads escape sequences as delimiters,
    // and plain text leaves it nothing to get wrong (review r1 #1).
    let stderr = stderr.map(|filter| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(|| dw_uri::redact::RedactingWriter::new(std::io::stderr()))
            .with_filter(EnvFilter::new(filter))
    });
    let to_file = file.map(|filter| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .event_format(log_line::LogLine)
            .fmt_fields(log_line::NoFields)
            .with_writer(|| dw_uri::redact::RedactingWriter::new(logfile::LogFile))
            .with_filter(EnvFilter::new(filter))
    });
    tracing_subscriber::registry()
        .with(stderr)
        .with(to_file)
        .try_init()
        .map_err(|e| e.to_string())?;
    LOGS_TO_FILE.store(file.is_some(), std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// Names the log file of the data root `root`, when the logger has a file
/// sink, and says which build this launch is. A file that cannot be opened
/// is reported and the app runs on without it.
pub fn open_log_file(root: &Path) {
    if !LOGS_TO_FILE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    match logfile::open(root) {
        Ok(()) => tracing::info!(
            version = dw_engine::BUILD_VERSION,
            os = std::env::consts::OS,
            arch = std::env::consts::ARCH,
            "DashPay started"
        ),
        Err(e) => eprintln!("dashpay-desktop: no log file: {e}"),
    }
}

/// Also logs every panic, so the log file a phone shares after a crash says
/// what ended the last run. The logger's writers redact it.
#[cfg_attr(desktop, allow(dead_code))]
pub fn log_panics() {
    let printed = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        printed(info);
        let thread = std::thread::current();
        let at = info.location();
        tracing::error!(
            thread = thread.name().unwrap_or("<unnamed>"),
            file = at.map_or("", |at| at.file()),
            line = at.map_or(0, |at| at.line()),
            "panicked: {}",
            info.payload_as_str().unwrap_or_default()
        );
    }));
}

/// One startup phase, milliseconds from `run`. The same line the cold-start
/// harness reads (`dw-app: startup <phase> <ms>`), and an info log.
pub(crate) fn startup_phase(started: Instant, phase: &str) {
    let ms = started.elapsed().as_millis();
    tracing::info!(phase, elapsed_ms = ms as u64, "startup");
    eprintln!("dw-app: startup {phase} {ms}");
    #[cfg(feature = "selftest")]
    selftest_trace(&format!("startup {phase}"));
}

/// The link trace of this launch, for [`selftest_trace`].
#[cfg(feature = "selftest")]
static SELFTEST_TRACE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Appends `line` to the link trace, when there is one: a launch the OS
/// starts has no console, so the trace is where it says how far it got
/// (U-01 D25, #1314).
#[cfg(feature = "selftest")]
pub(crate) fn selftest_trace(line: &str) {
    use std::io::Write;
    if let Some(trace) = SELFTEST_TRACE.get()
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(trace)
    {
        // One write per line: other threads append to the same file.
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

/// Traces a panic's location and message, cut at its first link
/// (`redact_links`, DP5-01 D14), before the default hook runs.
#[cfg(feature = "selftest")]
fn trace_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info
            .location()
            .map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        selftest_trace(&format!(
            "panic {at}: {}",
            dw_uri::redact::redact_links(message).replace('\n', " ")
        ));
        default(info);
    }));
}

/// The line an argument error prints: redacted, though no launch error
/// quotes a value (D30), in case one ever does: the OS may pass a link
/// after an option or inside one.
pub fn launch_error(e: &str) -> String {
    format!("dashpay-desktop: {}", dw_uri::redact::redact_links(e))
}

fn app_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

/// Applies a launch-requested size before Tauri creates the native window.
/// Centering and overflow prevention then use the requested geometry instead
/// of the default window's geometry.
#[cfg(desktop)]
fn configure_window_size(context: &mut tauri::Context<tauri::Wry>, size: Option<(u32, u32)>) {
    let Some((width, height)) = size else {
        return;
    };
    if let Some(window) = context
        .config_mut()
        .app
        .windows
        .iter_mut()
        .find(|window| window.label == "main")
    {
        window.width = f64::from(width);
        window.height = f64::from(height);
    }
}

/// The app's entry point: `main` of the `dashpay-desktop` binary, and on
/// Android and iOS the native library's start (`mobile_entry_point`).
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    run_desktop();
    #[cfg(mobile)]
    shell::mobile::run();
}

#[cfg(desktop)]
fn run_desktop() {
    let started = Instant::now();
    // A panic message may quote a link: printed redacted (DP5-01 D14).
    dw_uri::redact::redact_panics();
    // `DW_LOG=info,dw_engine=debug` (EnvFilter syntax) logs to stderr, as
    // dwcli's `DWCLI_LOG` does (BL-162), without colour; a logger already
    // set is reported, not a panic. The log file is kept with or without
    // it; `DW_LOG` adds to what the file keeps.
    let filter = std::env::var("DW_LOG").ok();
    if let Err(e) = install_logging(filter.as_deref(), Some(&file_log_filter(filter.as_deref()))) {
        eprintln!("logging is off: {e}");
    }
    // U5 measures cold start from spawn: harnesses add this to the marks.
    #[cfg(target_os = "linux")]
    if let (Ok(stat), Ok(uptime)) = (
        std::fs::read_to_string("/proc/self/stat"),
        std::fs::read_to_string("/proc/uptime"),
    ) && let Some(ms) = ms_since_process_start(&stat, &uptime)
    {
        eprintln!("dw-app: startup before-run {ms}");
    }
    let mut launch = match launch::parse(shell::appimage::launch_args()) {
        Ok(ParseOutcome::Run(o)) => *o,
        Ok(ParseOutcome::Help) => {
            println!("{}", launch::usage());
            return;
        }
        Ok(ParseOutcome::BuildFacts) => {
            println!("{}", launch::build_facts());
            return;
        }
        Err(e) => {
            eprintln!("{}\n{}", launch_error(&e), launch::usage());
            std::process::exit(2);
        }
    };
    // A link the OS opens starts the app without options: the CI link leg
    // names its trace in the environment (U-01 D25).
    #[cfg(feature = "selftest")]
    {
        if launch.selftest_link_trace.is_none() {
            launch.selftest_link_trace =
                std::env::var_os(launch::LINK_TRACE_ENV).map(std::path::PathBuf::from);
        }
        if let Some(trace) = &launch.selftest_link_trace {
            let _ = SELFTEST_TRACE.set(trace.clone());
            trace_panics();
        }
    }
    startup_phase(started, "args");
    let mut context = app_context();
    configure_window_size(&mut context, launch.window_size);
    // The data root first, created and canonical: the instance name, its
    // lock, the window-state file and the engine all take this one path.
    let root = instance::app_data_root(
        launch.data_dir.as_deref(),
        dirs::data_dir,
        &context.config().identifier,
    )
    .unwrap_or_else(|e| {
        let dir = launch
            .data_dir
            .as_deref()
            .unwrap_or(Path::new("the app-data directory"));
        // The path came from an argument: redacted like one (D30).
        let line = format!("data directory {}: {e}", dir.display());
        eprintln!("{}", launch_error(&line));
        exit_launch("data-root", 1);
    });
    launch.data_dir = Some(root.clone());
    shell::texts::load(&root);
    startup_phase(started, "data-root");
    // The instance lock ends a second launch on this root that cannot hand
    // its links over; it is taken before the main window, webview or tray
    // icon exists (those come with `run`). The setup hook shows the window
    // and returns before the engine is built: it runs on the event loop's
    // Ready, and the window cannot paint until that hook returns. With the
    // single-instance plugin it waits for the build, during which the plugin forwards and
    // exits where it can; a refused launch gives the plugin's claim up
    // before its dialog, so later launches do not hand their links to it.
    // Without it (macOS, or Linux without a session bus) it comes first, so
    // a refused launch ends before Tauri starts.
    let take_lock = |release: &dyn Fn()| {
        instance::InstanceLock::acquire(&root, instance::InstanceLock::LAUNCH_WAIT).unwrap_or_else(
            |e| {
                eprintln!("dashpay-desktop: {e}");
                instance::refuse(&e, release, shell::native::show_refusal);
                exit_launch(e.code_str(), 1);
            },
        )
    };
    let mut base = tauri::Builder::<tauri::Wry>::new();
    let single_instance = shell::native::single_instance(&root);
    let lock_and_mark = |release: &dyn Fn()| {
        let lock = take_lock(release);
        startup_phase(started, "instance");
        lock
    };
    let early_lock = single_instance.is_none().then(|| lock_and_mark(&|| ()));
    if let Some(single_instance) = single_instance {
        base = base.plugin(single_instance);
    }
    // Before `build`, which registers the GTK application. A portal that
    // cannot start would otherwise be activated from that register and the
    // window would not exist until the activation gave up.
    #[cfg(target_os = "linux")]
    portal::skip_portal_autostart_if_unavailable();
    #[cfg(target_os = "linux")]
    startup_phase(started, "portal");
    if let Some(window_state) = shell::native::window_state(&launch) {
        base = base.plugin(window_state);
    }
    base = base.plugin(tauri_plugin_dialog::init());
    base = updates::register(base, context.config());
    let vault = dw_vault::VaultConfig {
        device_auth: device::provider(),
        ..Default::default()
    };
    let app = app_builder(base, launch, started, vault)
        .menu(shell::menu::build)
        .on_menu_event(shell::menu::handle)
        .build(context)
        .unwrap_or_else(|e| {
            eprintln!("dashpay-desktop: could not start: {e}");
            exit_launch("build", 1);
        });
    startup_phase(started, "built");
    let lock = match early_lock {
        Some(lock) => lock,
        None => lock_and_mark(&|| shell::native::release_single_instance(&app)),
    };
    app.manage(lock);
    // The self-test's grant, outside `capabilities/` so that no other build
    // embeds it (build.rs, E0-13 D17). Tauri panics on one it cannot parse
    // or resolve (`api::selftest` tests it parses; every permission exists).
    #[cfg(feature = "selftest")]
    app.add_capability(api::selftest::CAPABILITY)
        .expect("the self-test capability");
    shell::sleep::install(app.handle());
    shell::protect_secrets(app.handle());
    shell::files::install(app.handle());
    #[cfg(target_os = "linux")]
    {
        let env = app.env();
        shell::appimage::install(shell::appimage::current(
            env.appimage.map(Into::into),
            env.appdir.map(Into::into),
            std::env::current_exe().ok(),
        ));
    }
    if let Err(e) = shell::tray::install(app.handle()) {
        eprintln!("dw-app: tray icon: {e}");
    }
    #[cfg(target_os = "linux")]
    let mut restarting = false;
    app.run(move |handle, event| {
        #[cfg(target_os = "linux")]
        if let RunEvent::ExitRequested {
            code: Some(tauri::RESTART_EXIT_CODE),
            ..
        } = &event
        {
            restarting = true;
        }
        // macOS hands a clicked link to the running app as an event.
        #[cfg(target_os = "macos")]
        if let RunEvent::Opened { urls } = &event {
            shell::deliver_links(
                handle,
                urls.iter().map(|u| u.to_string()),
                LinkSource::Opened,
            );
        }
        if let RunEvent::Exit = event
            && let Some(state) = handle.try_state::<AppState>()
        {
            #[cfg(desktop)]
            shell::quit::end_if_stuck(shell::quit::ENGINE_LIMIT);
            shell::quit::hide_for_exit(handle);
            #[cfg(target_os = "linux")]
            shell::webview_health::begin_exit();
            // First: neither the clipboard nor the claim, which may wait for others, holds it up.
            let limit = state.begin_quit();
            #[cfg(desktop)]
            shell::quit::end_if_stuck(limit);
            #[cfg(desktop)]
            shell::device::clear_secret();
            // Before the wait: a launch during it would hand itself to this
            // process and end, showing nothing. Without the claim it waits
            // for the instance lock, or says why it can't open.
            shell::native::release_single_instance(handle);
            shell::quit::close_engine(handle, limit);
            #[cfg(target_os = "linux")]
            shell::quit::stop_webviews_for_exit();
        }
        // An AppImage restarts off its old mount; elsewhere Tauri restarts.
        #[cfg(target_os = "linux")]
        if let RunEvent::Exit = event
            && restarting
        {
            shell::appimage::restart(handle);
        }
    });
}

/// Ends a launch that cannot run. A `selftest` build first appends `exit
/// <reason>` to the link trace: a launch the OS starts has no console
/// (U-01 D25).
#[cfg(desktop)]
fn exit_launch(reason: &str, code: i32) -> ! {
    #[cfg(feature = "selftest")]
    selftest_trace(&format!("exit {reason}"));
    #[cfg(not(feature = "selftest"))]
    let _ = reason;
    std::process::exit(code)
}

/// The app minus its context, so tests can build it on the mock runtime.
pub fn builder<R: Runtime>(launch: LaunchOptions, started: Instant) -> tauri::Builder<R> {
    builder_with_vault(launch, started, dw_vault::VaultConfig::default())
}

/// [`builder`] with the vault's configuration (tests: an in-memory OS store).
pub fn builder_with_vault<R: Runtime>(
    launch: LaunchOptions,
    started: Instant,
    vault: dw_vault::VaultConfig,
) -> tauri::Builder<R> {
    app_builder(tauri::Builder::<R>::new(), launch, started, vault)
}

/// The app on `base` (which `run` gives the native plugins).
pub(crate) fn app_builder<R: Runtime>(
    base: tauri::Builder<R>,
    mut launch: LaunchOptions,
    started: Instant,
    vault: dw_vault::VaultConfig,
) -> tauri::Builder<R> {
    // Managed before any plugin runs, so a link forwarded during start-up
    // waits in the queue. The launch's own links move into it.
    let shell = Arc::new(Shell::new(launch.selftest_link_trace.clone()));
    shell.queue(std::mem::take(&mut launch.links), LinkSource::Launch);
    base.manage(shell)
        .plugin(navigation_guard())
        .plugin(shell::camera::plugin())
        .on_permission_request(shell::camera::on_permission_request)
        // Start-up breakdown for U5, next to the renderer's own marks (`startup_mark`).
        .on_page_load(move |webview, payload| {
            let mark = match payload.event() {
                tauri::webview::PageLoadEvent::Started => {
                    shell::webview_health::page_load_started();
                    if let Some(state) = webview.try_state::<AppState>()
                        && let Some(session) = state.session_for_lock()
                    {
                        session.no_draft_waits();
                    }
                    "page-load-started"
                }
                tauri::webview::PageLoadEvent::Finished => "page-load-finished",
            };
            startup_phase(started, mark);
        })
        .invoke_handler(api::invoke)
        .setup(move |app| {
            #[cfg(windows)]
            shell::native::create_main_window(app)?;
            startup_phase(started, "setup");
            // `--theme` wins; otherwise the appearance Settings saved (U-04 D3).
            let theme = launch.theme.or_else(|| {
                launch
                    .data_dir
                    .as_deref()
                    .and_then(|root| settings::read(root).theme)
            });
            #[cfg(mobile)]
            let launch_theme_unset = theme.is_none();
            let handle = app.handle().clone();
            // No engine yet. This hook is the event loop's Ready: it has
            // already created the window, and nothing paints until it
            // returns. The build (runtime, rates client) runs afterwards.
            // Without `--datadir` (Android and iOS, and tests): the app's own
            // data directory, created owner-only and canonical as `run` makes it.
            let state = AppState::pending(&handle, launch, started, vault, || {
                let dir = handle
                    .path()
                    .app_data_dir()
                    .map_err(|e| AppError::app(AppCode::DataDir, e.to_string()))?;
                instance::data_root(Some(&dir), || None).map_err(|e| {
                    AppError::app(
                        AppCode::DataDir,
                        format!("cannot create {}: {e}", dir.display()),
                    )
                })
            })?;
            // The data root is this launch's alone now (the instance lock).
            open_log_file(&state.data_root);
            // After the state: it resolves the saved network choice.
            let title = window_title(&state.window_network());
            #[cfg(all(target_os = "linux", not(test)))]
            shell::appimage::pin_gtk_theme();
            if let Some(window) = app.get_webview_window("main") {
                window.set_title(&title)?;
                if let Some(theme) = theme {
                    window.set_theme(Some(theme.into()))?;
                }
                window.show()?;
                #[cfg(all(target_os = "linux", not(test)))]
                shell::webview_health::install(&window);
            }
            startup_phase(started, "window-ready");
            // A phone's data root is found only now: its saved appearance too.
            #[cfg(mobile)]
            if launch_theme_unset {
                (state.apply_theme)(settings::read(&state.data_root).theme);
            }
            app.manage(state);
            #[cfg(test)]
            if let Some(hook) = crate::state::take_engine_start_hook() {
                app.state::<AppState>().start_engine_after(hook);
            } else {
                app.state::<AppState>().start_engine();
            }
            #[cfg(not(test))]
            app.state::<AppState>().start_engine();
            // A phone's web view takes a while to start: the network opens meanwhile.
            #[cfg(all(mobile, not(test)))]
            {
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = app.state::<AppState>();
                    api::network::prewarm_window_network(&state).await;
                });
            }
            exit_on_signal(handle);
            Ok(())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(desktop)]
    #[test]
    fn launch_window_size_is_applied_before_window_creation() {
        let mut context = app_context();
        configure_window_size(&mut context, Some((1000, 700)));
        let window = context
            .config()
            .app
            .windows
            .iter()
            .find(|window| window.label == "main")
            .unwrap();
        assert_eq!(window.width, 1000.0);
        assert_eq!(window.height, 700.0);
        assert!(window.center);
        assert!(window.prevent_overflow.is_some());

        let mut default_context = app_context();
        configure_window_size(&mut default_context, None);
        let default_window = default_context
            .config()
            .app
            .windows
            .iter()
            .find(|window| window.label == "main")
            .unwrap();
        assert_eq!(default_window.width, 1280.0);
        assert_eq!(default_window.height, 820.0);
    }

    /// The log file keeps its own sources' info, and `DW_LOG` adds to that
    /// rather than replacing it.
    #[test]
    fn the_log_file_filter_adds_dw_log_to_its_own() {
        use tracing_subscriber::EnvFilter;
        assert_eq!(file_log_filter(None), FILE_LOG_FILTER);
        let filter = |dw_log| {
            file_log_filter(dw_log)
                .parse::<EnvFilter>()
                .unwrap()
                .to_string()
        };
        let own = filter(None);
        assert!(own.contains("dw_app=info"), "{own}");
        let more = filter(Some("dw_engine=debug"));
        assert!(more.contains("dw_engine=debug"), "{more}");
        assert!(more.contains("dash_spv::sync::mempool=error"), "{more}");
        assert!(more.contains("dw_app=info"), "{more}");
    }

    /// A tester's build prints more and keeps the same file as a release.
    #[test]
    fn a_debug_phone_build_keeps_the_same_file() {
        for debug in [true, false] {
            let (printed, file) = phone_log_filters(None, debug);
            assert_eq!(printed.as_deref(), debug.then_some("info"));
            assert_eq!(file, FILE_LOG_FILTER);
        }
        let (printed, file) = phone_log_filters(Some("dw_app=debug".into()), true);
        assert_eq!(printed.as_deref(), Some("dw_app=debug"));
        assert_eq!(file, format!("{FILE_LOG_FILTER},dw_app=debug"));
    }

    #[test]
    fn time_since_process_start_reads_the_kernel_clocks() {
        // Fields 3..: state, ppid, ..., starttime (22) = 4000 ticks (40.00 s).
        let stat =
            "123 (dash wallet) x) S 1 123 123 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 4000 0 0";
        assert_eq!(ms_since_process_start(stat, "41.37 99.00\n"), Some(1370));
        assert_eq!(ms_since_process_start(stat, "39.99 1.00"), None);
        assert_eq!(ms_since_process_start("123 (x) S", "41.37 1.00"), None);
        #[cfg(target_os = "linux")]
        {
            let read = |p| std::fs::read_to_string(p).unwrap();
            let ms = ms_since_process_start(&read("/proc/self/stat"), &read("/proc/uptime"));
            assert!(ms.is_some_and(|ms| ms < 3_600_000), "{ms:?}");
        }
    }

    #[test]
    fn dmabuf_renderer_is_off_without_a_render_node_or_with_nvidia() {
        let off = |node: bool, nvidia: bool| {
            disable_dmabuf_renderer(None, false, move || node, move || nvidia)
        };
        assert!(off(false, false));
        assert!(off(true, true));
        assert!(!off(true, false));
    }

    #[test]
    fn dmabuf_renderer_is_off_in_the_appimage_even_with_a_gpu() {
        let unprobed = || -> bool { panic!("probed although the AppImage decides") };
        assert!(disable_dmabuf_renderer(None, true, unprobed, unprobed));
    }

    #[test]
    fn a_user_set_dmabuf_value_wins() {
        let unprobed = || -> bool { panic!("probed although the user set the variable") };
        for value in ["0", "1", ""] {
            for in_appimage in [false, true] {
                assert!(!disable_dmabuf_renderer(
                    Some(value.into()),
                    in_appimage,
                    unprobed,
                    unprobed
                ));
            }
        }
    }

    #[test]
    fn only_app_origins_are_navigable() {
        let ok = |s: &str| is_app_url(&Url::parse(s).unwrap());
        assert!(ok("tauri://localhost/index.html"));
        assert!(ok("http://tauri.localhost/"));
        assert!(!ok("https://evil.example/"));
        assert!(!ok("file:///etc/passwd"));
        assert!(!ok("tauri://evil.example/"));
        assert!(!ok("http://localhost:8080/"));
    }

    #[test]
    fn engine_mode_opens_the_data_root() {
        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("data");
        let opts = LaunchOptions {
            data_dir: Some(root.clone()),
            ..LaunchOptions::default()
        };
        let state = AppState::new(
            app.handle(),
            opts,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .unwrap();
        assert_eq!(state.engine.ready().unwrap().config().data_root, root);
        assert!(root.is_dir());
    }

    #[test]
    fn a_locked_data_root_is_not_opened_twice() {
        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("data");
        let opts = || LaunchOptions {
            data_dir: Some(root.clone()),
            ..LaunchOptions::default()
        };
        let open = || {
            AppState::new(
                app.handle(),
                opts(),
                Instant::now(),
                Default::default(),
                || unreachable!("--datadir given"),
            )
        };
        let first = open().unwrap();
        let entries = || {
            let mut names: Vec<_> = std::fs::read_dir(&root)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let before = entries();
        let Err(second) = open() else {
            panic!("a second AppState opened a locked data root");
        };
        assert_eq!(second.code_str(), AppCode::AlreadyRunning.as_str());
        assert!(second.to_string().contains("already running"), "{second}");
        // The refused open wrote nothing into the root.
        assert_eq!(entries(), before);
        drop(first);
        // The engine releases its storage, and with it the root, on its
        // drop thread, shortly after the state is dropped.
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match open() {
                Ok(_) => break,
                Err(e)
                    if e.code_str() == AppCode::AlreadyRunning.as_str()
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => panic!("the root opens again once its holder is gone: {e:?}"),
            }
        }
    }

    #[test]
    fn the_lock_run_took_is_the_one_the_state_keeps() {
        // `run` manages the lock before the setup hook builds the state,
        // which must then not try for a second one (it would be refused).
        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let root = instance::data_root(Some(&dir.path().join("data")), || unreachable!()).unwrap();
        let lock = instance::InstanceLock::acquire(&root, std::time::Duration::ZERO).unwrap();
        app.manage(lock);
        let opts = LaunchOptions {
            data_dir: Some(root.clone()),
            ..LaunchOptions::default()
        };
        AppState::new(
            app.handle(),
            opts,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .expect("the state opens under the lock run took");
    }

    /// A panic in the build hook reaches every waiter that was already
    /// parked, `spv_state` stops saying `starting`, and Retry builds the engine.
    #[test]
    fn a_panicked_engine_build_fails_then_retries() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        use crate::api::chain::spv_state_of;

        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let opts = LaunchOptions {
            data_dir: Some(dir.path().join("data")),
            ..LaunchOptions::default()
        };
        let state = AppState::pending(
            app.handle(),
            opts,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        state.start_engine_after(move || {
            let _ = entered_tx.send(());
            let _ = go_rx.recv();
            panic!("engine build failed");
        });
        assert!(
            entered_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "the build thread did not start"
        );

        let mut waiters = Vec::new();
        for _ in 0..3 {
            let engine = state.engine.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let result = tauri::async_runtime::block_on(engine.wait())
                    .map(|_| ())
                    .map_err(|e| e.to_string());
                let _ = tx.send(result);
            });
            waiters.push(rx);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.engine.parked_waiters() < 3 {
            assert!(
                Instant::now() < deadline,
                "waiters did not park before the failure"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        go_tx.send(()).unwrap();

        for rx in waiters {
            let err = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("a parked waiter did not hear the failure")
                .expect_err("a panicked build installed an engine");
            assert!(err.contains("stopped while starting"), "{err}");
        }
        let spv = tauri::async_runtime::block_on(spv_state_of(&state));
        assert!(spv.is_err(), "spv_state still reports a build: {spv:?}");
        state.retry_engine_if_failed();
        let engine = tauri::async_runtime::block_on(state.engine.wait()).expect("retried");
        assert!(tauri::async_runtime::block_on(engine.existing_networks()).is_ok());
        assert!(tauri::async_runtime::block_on(state.shutdown_engine()).is_ok());
    }

    /// Idle does not admit a retry, and two retries of one failure admit one build.
    #[test]
    fn two_retries_of_a_failed_build_start_one_engine() {
        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let opts = LaunchOptions {
            data_dir: Some(dir.path().join("data")),
            ..LaunchOptions::default()
        };
        let state = AppState::pending(
            app.handle(),
            opts,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .unwrap();
        state.retry_engine_if_failed();
        assert_eq!(state.engine.builds_started(), 0);
        state.start_engine_after(|| panic!("engine build failed"));
        let _ = tauri::async_runtime::block_on(state.engine.wait());
        let started = state.engine.builds_started();
        std::thread::scope(|scope| {
            scope.spawn(|| state.retry_engine_if_failed());
            scope.spawn(|| state.retry_engine_if_failed());
        });
        tauri::async_runtime::block_on(state.engine.wait()).expect("one retry");
        assert_eq!(state.engine.builds_started(), started + 1);
    }

    /// Quit while the build is held wakes parked waiters and returns without
    /// waiting on the build or publishing a late engine.
    #[test]
    fn a_quit_during_startup_does_not_wait_for_the_build() {
        use std::sync::mpsc;
        use std::time::Duration;

        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let opts = LaunchOptions {
            data_dir: Some(dir.path().join("data")),
            ..LaunchOptions::default()
        };
        let state = AppState::pending(
            app.handle(),
            opts,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        state.start_engine_after(move || {
            let _ = entered_tx.send(());
            let _ = go_rx.recv();
            let _ = done_tx.send(());
        });
        assert!(entered_rx.recv_timeout(Duration::from_secs(5)).is_ok());

        let waiter_engine = state.engine.clone();
        let (waiter_tx, waiter_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let res = tauri::async_runtime::block_on(waiter_engine.wait())
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = waiter_tx.send(res);
        });
        let park_deadline = Instant::now() + Duration::from_secs(5);
        while state.engine.parked_waiters() < 1 {
            assert!(Instant::now() < park_deadline, "waiter did not park");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The build is still held: a quit that waited on it would never
        // return here.
        let quit = std::thread::scope(|scope| {
            let (quit_tx, quit_rx) = mpsc::channel();
            let state = &state;
            scope.spawn(move || {
                let _ = quit_tx.send(tauri::async_runtime::block_on(state.shutdown_engine()));
            });
            let quit = quit_rx.recv_timeout(Duration::from_secs(10));
            go_tx.send(()).unwrap();
            quit
        });
        assert!(
            quit.expect("quit waited on the build").is_ok(),
            "quit during startup failed"
        );
        let waiter_err = waiter_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("parked waiter was not woken on quit")
            .expect_err("waiter succeeded after quit");
        assert!(waiter_err.contains("quit while the engine was still starting"));

        assert!(done_rx.recv_timeout(Duration::from_secs(5)).is_ok());
        let settle_deadline = Instant::now() + Duration::from_secs(60);
        while state.engine.builds_settled() < 1 {
            assert!(Instant::now() < settle_deadline, "the build did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !state.engine.is_ready(),
            "a late build was published after quit"
        );
        state.retry_engine_if_failed();
        assert_eq!(state.engine.builds_started(), 1);
    }

    #[test]
    fn window_title_names_the_network_off_mainnet() {
        use dw_engine::DashNetwork;
        assert_eq!(window_title(&DashNetwork::Mainnet), "DashPay Desktop");
        assert_eq!(
            window_title(&DashNetwork::Testnet),
            "DashPay Desktop — Testnet"
        );
        assert_eq!(
            window_title(&DashNetwork::Devnet {
                name: "paloma".into()
            }),
            "DashPay Desktop — Devnet paloma"
        );
    }

    #[test]
    fn rc4_default_data_root_and_settings_survive_rebrand() {
        let profile = tempfile::tempdir().unwrap();
        let rc4_root = profile.path().join("org.dash.wallet.desktop");
        dw_fs::create_private_dir(&rc4_root).unwrap();
        let rc4_settings = r#"{
            "theme": "dark", "unit": "dash", "decimalDigits": 7,
            "autohideBalance": true, "autoLockSecs": 120, "language": "en"
        }"#;
        std::fs::write(rc4_root.join(settings::FILE), rc4_settings).unwrap();

        let conf = app_context();
        let root = instance::app_data_root(
            None,
            || Some(profile.path().to_path_buf()),
            &conf.config().identifier,
        )
        .unwrap();
        assert_eq!(root, dunce::canonicalize(&rc4_root).unwrap());
        let ui = settings::read(&root);
        assert_eq!(ui.theme, Some(crate::dto::ThemeName::Dark));
        assert_eq!(ui.decimal_digits, 7);
        assert!(ui.autohide_balance);
        assert_eq!(ui.auto_lock_secs, Some(120));
        assert_eq!(ui.language.as_deref(), Some("en"));
        assert_eq!(
            std::fs::read_to_string(root.join(settings::FILE)).unwrap(),
            rc4_settings
        );
    }

    #[test]
    fn bundle_names_and_package_upgrade_metadata() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let linux: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.linux.conf.json")).unwrap();
        assert_eq!(conf["productName"], "DashPay Desktop");
        assert_eq!(conf["mainBinaryName"], "dashpay-desktop");
        assert_eq!(linux["productName"], "dashpay-desktop");
        assert_eq!(conf["app"]["windows"][0]["title"], "DashPay Desktop");
        let deb = &conf["bundle"]["linux"]["deb"];
        let rpm = &conf["bundle"]["linux"]["rpm"];
        for relation in ["provides", "conflicts", "replaces"] {
            assert_eq!(deb[relation], serde_json::json!(["dash-wallet"]));
        }
        for relation in ["provides", "obsoletes"] {
            assert_eq!(rpm[relation], serde_json::json!(["dash-wallet"]));
        }
        assert_eq!(deb["desktopTemplate"], "linux/dashpay-desktop.desktop");
        assert_eq!(rpm["desktopTemplate"], "linux/dashpay-desktop.desktop");

        let plist = include_str!("../Info.plist");
        assert!(plist.contains("<key>CFBundleName</key>\n  <string>DashPay Desktop</string>"));
        assert!(
            plist.contains("<key>CFBundleDisplayName</key>\n  <string>DashPay Desktop</string>")
        );

        let desktop = include_str!("../linux/dashpay-desktop.desktop");
        assert!(desktop.lines().any(|line| line == "Name=DashPay Desktop"));
        assert!(!desktop.contains("Name={{name}}"));
        assert!(desktop.lines().any(|line| line == "Exec={{exec}} -- %u"));
        assert!(desktop.lines().any(|line| line == "Icon={{icon}}"));
        let schemes: Vec<&str> = conf["plugins"]["deep-link"]["desktop"]["schemes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scheme| scheme.as_str().unwrap())
            .collect();
        assert_eq!(schemes, crate::shell::links::SCHEMES);
        let mime_type = format!(
            "MimeType={}",
            schemes
                .iter()
                .map(|scheme| format!("x-scheme-handler/{scheme};"))
                .collect::<String>()
        );
        assert!(desktop.lines().any(|line| line == mime_type));

        let metainfo = include_str!("../linux/org.dash.wallet.desktop.metainfo.xml");
        assert!(metainfo.contains("<id>org.dash.wallet.desktop</id>"));
        assert!(metainfo.contains("<name>DashPay Desktop</name>"));
        let package_metainfo = include_str!("../linux/deb/org.dash.wallet.desktop.metainfo.xml");
        assert_eq!(
            package_metainfo,
            metainfo
                .replace(
                    "<launchable type=\"desktop-id\">org.dash.wallet.desktop.desktop</launchable>",
                    "<launchable type=\"desktop-id\">dashpay-desktop.desktop</launchable>",
                )
                .replace(
                    "  <!-- ci/github/flatpak-bundle.sh adds the release it builds (ci/github/flatpak-metainfo.sh). -->\n",
                    "",
                )
        );
        assert_ne!(package_metainfo, metainfo);
        for package in [deb, rpm] {
            assert_eq!(
                package["files"],
                serde_json::json!({
                    "/usr/share/metainfo/org.dash.wallet.desktop.metainfo.xml":
                        "linux/deb/org.dash.wallet.desktop.metainfo.xml"
                })
            );
        }

        let flatpak_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../packaging/flatpak/org.dash.wallet.desktop.yml");
        let flatpak = std::fs::read_to_string(&flatpak_path).unwrap();
        assert!(flatpak.contains("id: org.dash.wallet.desktop"));
        assert!(flatpak.contains("usr/share/applications/dashpay-desktop.desktop"));
        assert!(flatpak.contains("--talk-name=org.kde.StatusNotifierWatcher"));
        assert!(
            flatpak.contains(
                "shared-modules/libayatana-appindicator/libayatana-appindicator-gtk3.json"
            )
        );
    }
}
