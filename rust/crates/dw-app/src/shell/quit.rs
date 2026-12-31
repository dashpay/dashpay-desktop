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
    #[cfg(target_os = "linux")]
    {
        std::thread::Builder::new()
            .name("quit-limit".into())
            .spawn(move || {
                std::thread::sleep(limit + EXIT_GRACE - Duration::from_secs(3));
                stop_webviews_for_exit();
            })
            .map(|_| ())
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "no thread to bound the quit");
            });
    }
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
pub fn stop_webviews_for_exit() {
    if !mounted_appimage() {
        return;
    }
    let root = std::process::id();
    let helpers = webkit_helper_pids(root);
    terminate_helper_pids(
        &helpers,
        WEBKIT_EXIT_LIMIT,
        |pid| is_live_helper(root, pid),
        |pid, signal| signal_if_helper(root, pid, signal),
    );
}

#[cfg(target_os = "linux")]
fn mounted_appimage() -> bool {
    let Some((_, appdir)) = crate::shell::appimage::current(
        std::env::var_os("APPIMAGE").map(Into::into),
        std::env::var_os("APPDIR").map(Into::into),
        std::env::current_exe().ok(),
    ) else {
        return false;
    };
    let Ok(mountinfo) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    mountinfo.lines().any(|line| {
        let Some((before, after)) = line.split_once(" - ") else {
            return false;
        };
        let fields: Vec<_> = before.split_whitespace().collect();
        let Some(mountpoint) = fields.get(4).and_then(|path| unescape_mountinfo(path)) else {
            return false;
        };
        let fstype = after.split_whitespace().next().unwrap_or_default();
        mountpoint == appdir && (fstype == "fuse" || fstype.starts_with("fuse."))
    })
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo(path: &str) -> Option<std::path::PathBuf> {
    let mut unescaped = String::with_capacity(path.len());
    let mut chars = path.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            unescaped.push(ch);
            continue;
        }
        let code: String = chars.by_ref().take(3).collect();
        match code.as_str() {
            "040" => unescaped.push(' '),
            "011" => unescaped.push('\t'),
            "134" => unescaped.push('\\'),
            _ => return None,
        }
    }
    Some(unescaped.into())
}

#[cfg(target_os = "linux")]
fn webkit_helper_pids(root: u32) -> Vec<u32> {
    descendant_helpers(root, child_pids, is_webkit_helper)
}

#[cfg(target_os = "linux")]
fn descendant_helpers(
    root: u32,
    mut children: impl FnMut(u32) -> Vec<u32>,
    mut is_helper: impl FnMut(u32) -> bool,
) -> Vec<u32> {
    let mut pending = vec![root];
    let mut seen = std::collections::HashSet::from([root]);
    let mut helpers = Vec::new();
    while let Some(parent) = pending.pop() {
        for child in children(parent) {
            if !seen.insert(child) {
                continue;
            }
            if is_helper(child) {
                helpers.push(child);
            }
            pending.push(child);
        }
    }
    helpers
}

#[cfg(target_os = "linux")]
fn child_pids(parent: u32) -> Vec<u32> {
    let tasks = std::fs::read_dir(format!("/proc/{parent}/task"))
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().to_str().and_then(|pid| pid.parse().ok()))
        .collect::<Vec<u32>>();
    let tasks = if tasks.is_empty() {
        vec![parent]
    } else {
        tasks
    };
    let mut children = std::collections::HashSet::new();
    for task in tasks {
        for child in std::fs::read_to_string(format!("/proc/{parent}/task/{task}/children"))
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|pid| pid.parse().ok())
        {
            children.insert(child);
        }
    }
    children.into_iter().collect()
}

#[cfg(target_os = "linux")]
fn is_webkit_helper(pid: u32) -> bool {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    let comm = comm.trim();
    comm.starts_with("WebKitWebProces") || comm.starts_with("WebKitNetworkPr")
}

#[cfg(target_os = "linux")]
fn is_live_helper(root: u32, pid: u32) -> bool {
    webkit_helper_pids(root).contains(&pid)
        && process_state(pid).is_some_and(|state| state != 'Z' && state != 'X')
}

#[cfg(target_os = "linux")]
fn process_state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

#[cfg(target_os = "linux")]
fn signal_if_helper(root: u32, pid: u32, signal: i32) {
    if !is_live_helper(root, pid) {
        return;
    }
    // SAFETY: the signal is sent only to a current descendant whose process
    // name identifies it as one of this app's WebKit helpers.
    unsafe {
        libc::kill(pid as libc::pid_t, signal);
    }
}

#[cfg(target_os = "linux")]
fn terminate_helper_pids(
    pids: &[u32],
    limit: Duration,
    mut is_live: impl FnMut(u32) -> bool,
    mut signal: impl FnMut(u32, i32),
) {
    for &pid in pids {
        signal(pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if pids.iter().all(|pid| !is_live(*pid)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for &pid in pids {
        signal(pid, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline && pids.iter().any(|pid| is_live(*pid)) {
        std::thread::sleep(Duration::from_millis(10));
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

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_selection_stays_below_this_process() {
        let children = |pid| match pid {
            1 => vec![2, 3, 8],
            2 => vec![4],
            3 => vec![5],
            _ => vec![],
        };
        let helpers = descendant_helpers(1, children, |pid| matches!(pid, 3 | 4 | 99));
        assert_eq!(helpers, vec![3, 4]);
        assert!(
            !helpers.contains(&8),
            "a foreign helper is not a descendant"
        );
        assert!(!helpers.contains(&99), "a gone pid is not selected");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_wait_ends_as_soon_as_helpers_end() {
        let mut signals = Vec::new();
        let mut checks = 0;
        terminate_helper_pids(
            &[7],
            Duration::from_secs(1),
            |_| {
                checks += 1;
                checks == 1
            },
            |pid, signal| signals.push((pid, signal)),
        );
        assert_eq!(signals, vec![(7, libc::SIGTERM)]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_wait_kills_what_survives_the_bound() {
        let mut signals = Vec::new();
        terminate_helper_pids(
            &[7],
            Duration::from_millis(1),
            |_| true,
            |pid, signal| signals.push((pid, signal)),
        );
        assert_eq!(signals, vec![(7, libc::SIGTERM), (7, libc::SIGKILL)]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_selection_reads_children_started_by_another_thread() {
        let (pid_tx, pid_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let child = std::process::Command::new("sleep")
                .arg("10")
                .spawn()
                .unwrap();
            pid_tx.send(child.id()).unwrap();
            release_rx.recv().unwrap();
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
        });
        let pid = pid_rx.recv().unwrap();
        let found =
            descendant_helpers(std::process::id(), child_pids, |candidate| candidate == pid);
        assert!(found.contains(&pid));
        release_tx.send(()).unwrap();
        thread.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_killed_unwaited_helper_is_ended_while_it_is_a_zombie() {
        let mut child = std::process::Command::new("sleep")
            .arg("10")
            .spawn()
            .unwrap();
        let pid = child.id();
        child.kill().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_state(pid) != Some('Z') {
            assert!(
                Instant::now() < deadline,
                "the child was not observed as a zombie"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(process_state(pid), Some('Z'));
        child.wait().unwrap();
    }
}
