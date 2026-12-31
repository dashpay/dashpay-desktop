//! Quitting (issue 399). `RunEvent::Exit` waits for the engine's shutdown on
//! the event loop's thread, which can take a while (a Shielded pass being
//! drained). Nothing is drawn meanwhile, so a window still shown there stays
//! on screen, frozen, until the process ends. [`hide_for_exit`] takes every
//! window and the tray icon off the screen first.
//!
//! What is gone from the screen may not live on (issue 426): the open wallet
//! locks next, [`close_engine`] bounds the wait, and [`end_if_stuck`] ends the
//! process when even that does not come to its end. A process left behind,
//! which nobody can see, would hold the data root's lock against every
//! relaunch.

#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use tauri::{AppHandle, Manager, Runtime};

use crate::state::AppState;

/// The longest a quit waits for the engine (`AppState::begin_quit`).
pub const ENGINE_LIMIT: Duration = crate::state::QUIT_LIMIT;

/// How much longer than the engine's close the rest of the exit may take.
#[cfg(desktop)]
const EXIT_GRACE: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
const WEBKIT_EXIT_LIMIT: Duration = Duration::from_secs(2);

/// From the exit's start: the process ends by itself, or it is ended once the engine had `limit`. Of
/// several calls the earliest end counts.
/// Not for the Windows updater's shutdown (`updates::before_exit`): the app goes on when the installer
/// does not start.
#[cfg(desktop)]
pub fn end_if_stuck(limit: Duration) {
    dw_desktop::process::end_within(limit + EXIT_GRACE);
}

/// Locks the open wallet, then flushes and releases every wallet database,
/// for up to `limit`; whether the engine's shutdown ended. After `false` the
/// caller ends the process with the shutdown still running, which the stores
/// survive as they do a crash. The shutdown has its own thread, so no busy
/// runtime worker can hold up the limit.
pub fn close_engine<R: Runtime>(app: &AppHandle<R>, limit: Duration) -> bool {
    if let Some(state) = app.try_state::<AppState>() {
        state.lock_for_quit();
    }
    let (ended_tx, ended_rx) = mpsc::channel();
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("dw-quit".into())
        .spawn(move || {
            if let Some(state) = handle.try_state::<AppState>()
                && let Err(e) = tauri::async_runtime::block_on(Box::pin(state.close_engine()))
            {
                eprintln!("dashpay-desktop: engine shutdown: {e}");
            }
            let _ = ended_tx.send(());
        });
    // Without its thread the sender is gone too: the wait ends at once.
    if let Err(e) = spawned {
        eprintln!("dashpay-desktop: engine shutdown: {e}");
    }
    match ended_rx.recv_timeout(limit) {
        Ok(()) => true,
        Err(e) => {
            tracing::error!(limit_secs = limit.as_secs(), reason = %e, "quit: the engine's shutdown did not end; exiting without it");
            eprintln!("dashpay-desktop: the engine's shutdown did not end; exiting without it");
            false
        }
    }
}

/// Hides every window and the tray icon now, on the event loop's thread,
/// before the exit blocks it. On Linux the GTK window is hidden directly and
/// the display flushed: Tauri's own `hide` there is queued for an event loop
/// turn that never comes. The window-state plugin saved the geometry before.
pub fn hide_for_exit<R: Runtime>(app: &AppHandle<R>) {
    for window in app.webview_windows().values() {
        #[cfg(target_os = "linux")]
        if let Ok(gtk_window) = window.gtk_window() {
            use gtk::prelude::WidgetExt;
            gtk_window.hide();
            continue;
        }
        let _ = window.hide();
    }
    #[cfg(desktop)]
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_visible(false);
    }
    #[cfg(target_os = "linux")]
    if let Some(display) = gtk::gdk::Display::default() {
        display.flush();
    }
}

/// Stops WebKitGTK's helper processes before an AppImage runtime unmounts its
/// squashfs. WebKit maps its bundled libraries in the helpers, so letting the
/// runtime unmount first can leave them with a SIGBUS (#1858).
#[cfg(target_os = "linux")]
pub fn stop_webviews_for_exit<R: Runtime>(app: &AppHandle<R>) {
    use gtk::glib::MainContext;
    use gtk::prelude::WidgetExtManual;
    use webkit2gtk::WebViewExt;

    for window in app.webview_windows().values() {
        if let Err(e) = window.with_webview(|webview| {
            let view = webview.inner();
            let terminated = Arc::new(AtomicBool::new(false));
            let observed = Arc::clone(&terminated);
            view.connect_web_process_terminated(move |_, _| {
                observed.store(true, Ordering::Release);
            });
            view.stop_loading();
            view.terminate_web_process();
            // The web view owns the connection to the network process. Destroy
            // it on the GTK thread, then keep dispatching GLib teardown events
            // until WebKit reports the web helper has exited or the bound ends.
            unsafe { view.destroy() };
            drop(view);
            let context = MainContext::default();
            let deadline = Instant::now() + WEBKIT_EXIT_LIMIT;
            while !terminated.load(Ordering::Acquire) && Instant::now() < deadline {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if !terminated.load(Ordering::Acquire) {
                eprintln!("dw-app: WebKitGTK helper teardown reached its 2s bound");
            }
        }) {
            eprintln!("dw-app: WebKitGTK exit cleanup: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use super::*;
    use crate::error::AppCode;
    use crate::instance::InstanceLock;
    use crate::launch::LaunchOptions;

    /// Set to a data root: `quit_probe` opens it and quits.
    const PROBE: &str = "DW_QUIT_PROBE";
    const PROBE_LIMIT: Duration = Duration::from_secs(1);

    fn open(root: &Path) -> tauri::App<tauri::test::MockRuntime> {
        let app = tauri::test::mock_app();
        let opts = LaunchOptions {
            data_dir: Some(root.to_path_buf()),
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
        app.manage(state);
        app
    }

    #[test]
    fn a_quit_waits_for_an_engine_that_closes() {
        let dir = dw_testutil::private_tempdir();
        let app = open(&dir.path().join("data"));
        assert!(close_engine(app.handle(), ENGINE_LIMIT));
    }

    /// Another process, so that its end is what frees the root, as for a
    /// relaunch after a quit.
    #[cfg(debug_assertions)]
    #[test]
    fn a_quit_ends_though_the_engines_shutdown_hangs() {
        let dir = dw_testutil::private_tempdir();
        let root = dir.path().join("data");
        let mut quitting = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "shell::quit::tests::quit_probe",
                "--test-threads=1",
            ])
            .env(PROBE, &root)
            .env(crate::state::DEBUG_QUIT_DELAY, "3600000")
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        let status = loop {
            if let Some(status) = quitting.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                quitting.kill().unwrap();
                quitting.wait().unwrap();
                panic!("the quit still waits for the engine");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(status.code(), Some(3), "the limit did not end the wait");
        InstanceLock::acquire(&root, dw_fs::instance::BUSY_WAIT)
            .expect("a relaunch takes the root's lock");
    }

    /// The other process of `a_quit_ends_though_the_engines_shutdown_hangs`:
    /// exits 3 when the limit ended the wait. A no-op otherwise.
    #[test]
    fn quit_probe() {
        let Some(root) = std::env::var_os(PROBE) else {
            return;
        };
        let root = Path::new(&root);
        let app = open(root);
        let held = InstanceLock::acquire(root, Duration::ZERO).unwrap_err();
        assert_eq!(held.code_str(), AppCode::AlreadyRunning.as_str());
        let ended = close_engine(app.handle(), PROBE_LIMIT);
        std::process::exit(if ended { 0 } else { 3 });
    }
}
