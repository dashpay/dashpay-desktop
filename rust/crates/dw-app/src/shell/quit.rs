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
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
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

/// The longest the helpers' clean-up takes in all ([`stop_webviews_for_exit`]).
#[cfg(target_os = "linux")]
const WEBKIT_EXIT_LIMIT: Duration = Duration::from_secs(2);

/// The end of [`WEBKIT_EXIT_LIMIT`], kept for what SIGTERM did not end.
#[cfg(target_os = "linux")]
const WEBKIT_KILL_SHARE: Duration = Duration::from_millis(500);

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
///
/// Only helpers that run from this image's own mount: a browser opened from
/// the app can be a descendant too, with WebKit helpers of its own.
#[cfg(target_os = "linux")]
pub fn stop_webviews_for_exit() {
    let Some(mount) = own_mount() else {
        return;
    };
    stop_helpers(std::process::id(), &mount);
}

/// Where the AppImage runtime mounted the image this process runs from;
/// `None` for an installed package or an extracted image. The image's file
/// does not count: it can be moved or deleted while the app runs.
#[cfg(target_os = "linux")]
fn own_mount() -> Option<PathBuf> {
    fuse_mount(
        &PathBuf::from(std::env::var_os("APPDIR")?),
        &std::env::current_exe().ok()?,
        &std::fs::read_to_string("/proc/self/mountinfo").ok()?,
    )
}

/// `appdir`, canonical as the kernel names it, when `exe` lies in it and
/// `mountinfo` has a FUSE mount there.
#[cfg(target_os = "linux")]
fn fuse_mount(appdir: &Path, exe: &Path, mountinfo: &str) -> Option<PathBuf> {
    if !crate::shell::appimage::in_appdir(appdir, Some(exe)) {
        return None;
    }
    let appdir = std::fs::canonicalize(appdir).ok()?;
    let mounted = mountinfo.lines().any(|line| {
        let Some((before, after)) = line.split_once(" - ") else {
            return false;
        };
        let mountpoint = before
            .split_whitespace()
            .nth(4)
            .and_then(unescape_mountinfo);
        let fstype = after.split_whitespace().next().unwrap_or_default();
        mountpoint.as_ref() == Some(&appdir) && (fstype == "fuse" || fstype.starts_with("fuse."))
    });
    mounted.then_some(appdir)
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo(path: &str) -> Option<PathBuf> {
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
fn webkit_helper_pids(root: u32, mount: &Path) -> Vec<u32> {
    descendant_helpers(root, child_pids, |pid| is_webkit_helper(pid, mount))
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
fn is_webkit_helper(pid: u32, mount: &Path) -> bool {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    let named = comm.starts_with("WebKitWebProces") || comm.starts_with("WebKitNetworkPr");
    named && std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe.starts_with(mount))
}

/// A process held by its pidfd, so that no signal reaches another process
/// that was given its number.
#[cfg(target_os = "linux")]
struct Helper {
    pid: u32,
    fd: OwnedFd,
}

#[cfg(target_os = "linux")]
impl Helper {
    /// `None` when the process is gone or the kernel has no pidfds.
    fn open(pid: u32) -> Option<Self> {
        // SAFETY: takes no pointers and returns a new descriptor or -1.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        let fd = i32::try_from(fd).ok().filter(|fd| *fd >= 0)?;
        // SAFETY: the kernel just returned `fd`, and nothing else owns it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        Some(Self { pid, fd })
    }

    fn signal(&self, signal: i32) {
        let info = std::ptr::null::<libc::siginfo_t>();
        // SAFETY: `fd` is an open pidfd; a null siginfo is what `kill` sends.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.fd.as_raw_fd(),
                signal,
                info,
                0,
            );
        }
    }

    /// Waits for the process to end, until `deadline` at most; whether it
    /// did. A process its parent has not collected yet has ended.
    fn ended_by(&self, deadline: Instant) -> bool {
        let mut poll = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            // SAFETY: one valid `pollfd`, for the length of the call.
            let ready = unsafe { libc::poll(&mut poll, 1, left.as_millis() as libc::c_int) };
            let interrupted = ready < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
            if !interrupted {
                return ready > 0;
            }
        }
    }
}

/// Ends the WebKit helpers below `root` that run from `mount`.
#[cfg(target_os = "linux")]
fn stop_helpers(root: u32, mount: &Path) {
    let started = Instant::now();
    let is_ours = |helper: &Helper| webkit_helper_pids(root, mount).contains(&helper.pid);
    let helpers: Vec<Helper> = webkit_helper_pids(root, mount)
        .into_iter()
        .filter_map(Helper::open)
        .filter(is_ours)
        .collect();
    term_then_kill(
        started,
        |signal| {
            for helper in helpers.iter().filter(|helper| is_ours(helper)) {
                helper.signal(signal);
            }
        },
        |deadline| helpers.iter().all(|helper| helper.ended_by(deadline)),
    );
}

/// SIGTERM, then SIGKILL for what is left, both within [`WEBKIT_EXIT_LIMIT`]
/// of `started`. `ended_by` waits until a deadline for every helper's end.
#[cfg(target_os = "linux")]
fn term_then_kill(
    started: Instant,
    mut signal: impl FnMut(i32),
    mut ended_by: impl FnMut(Instant) -> bool,
) {
    let end = started + WEBKIT_EXIT_LIMIT;
    signal(libc::SIGTERM);
    if !ended_by(end - WEBKIT_KILL_SHARE) {
        signal(libc::SIGKILL);
        ended_by(end);
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    #[cfg(target_os = "linux")]
    use std::process::{Child, Command, Stdio};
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

    /// A shell under a WebKit helper's name in `dir`, which must not be on a
    /// `noexec` mount. It runs `script`, says so, and waits for its input's
    /// end, so none outlives the test.
    #[cfg(target_os = "linux")]
    fn helper(dir: &Path, name: &str, script: &str) -> Child {
        let exe = shell_as(dir, name);
        started(Command::new(exe).args(["-c", &format!("{script}\necho up\nread x")]))
    }

    /// `cp` copies it: a file this process writes can't be run while another
    /// test's new child still holds it open.
    #[cfg(target_os = "linux")]
    fn shell_as(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let exe = dir.join(name);
        let copied = Command::new("cp").arg("/bin/sh").arg(&exe).status();
        assert!(copied.unwrap().success());
        exe
    }

    /// Starts `command` and waits until it, or its child, printed a line.
    #[cfg(target_os = "linux")]
    fn started(command: &mut Command) -> Child {
        use std::io::BufRead;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "up\n");
        child
    }

    /// The signal that ended `child`; without one it ends by its input's end.
    #[cfg(target_os = "linux")]
    fn signal_of(child: &mut Child) -> Option<i32> {
        child.wait().unwrap().signal()
    }

    /// `xdg-open` may wait for the browser it started: a WebKit browser's own
    /// helpers are then below this process, under the same names.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_browsers_helper_below_a_launcher_is_left_alone() {
        let dir = dw_testutil::private_tempdir();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (mount, browser) = (root.join("mount"), root.join("mount-of-a-browser"));
        let mut ours = helper(&mount, "WebKitWebProcess", "");
        let theirs = shell_as(&browser, "WebKitWebProcess");
        let mut launcher = started(
            Command::new("/bin/sh")
                .args(["-c", "\"$0\" -c 'echo up; read x; exit 7'; exit $?"])
                .arg(&theirs),
        );

        let found = webkit_helper_pids(std::process::id(), &mount);
        stop_helpers(std::process::id(), &mount);

        assert_eq!(found, vec![ours.id()]);
        assert_eq!(signal_of(&mut ours), Some(libc::SIGTERM));
        assert!(launcher.try_wait().unwrap().is_none(), "the browser ended");
        drop(launcher.stdin.take());
        assert_eq!(launcher.wait().unwrap().code(), Some(7));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn helpers_end_by_sigterm_and_the_rest_by_sigkill() {
        let dir = dw_testutil::private_tempdir();
        let mount = std::fs::canonicalize(dir.path()).unwrap();
        let mut web = helper(&mount, "WebKitWebProcess", "");
        let mut network = helper(&mount, "WebKitNetworkProcess", "trap '' TERM");
        let mut other = helper(&mount, "SomethingElse", "");

        stop_helpers(std::process::id(), &mount);

        assert_eq!(signal_of(&mut web), Some(libc::SIGTERM));
        assert_eq!(signal_of(&mut network), Some(libc::SIGKILL));
        assert!(other.try_wait().unwrap().is_none(), "not a WebKit helper");
        drop(other.stdin.take());
        other.wait().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_whole_clean_up_has_one_limit() {
        let started = Instant::now();
        let mut signals = Vec::new();
        let mut deadlines = Vec::new();
        term_then_kill(
            started,
            |signal| signals.push(signal),
            |deadline| {
                deadlines.push(deadline - started);
                false
            },
        );
        assert_eq!(signals, vec![libc::SIGTERM, libc::SIGKILL]);
        assert_eq!(
            deadlines,
            vec![Duration::from_millis(1500), Duration::from_secs(2)]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_is_killed_or_waited_for_once_the_helpers_ended() {
        let mut signals = Vec::new();
        let mut waits = 0;
        term_then_kill(
            Instant::now(),
            |signal| signals.push(signal),
            |_| {
                waits += 1;
                true
            },
        );
        assert_eq!((signals, waits), (vec![libc::SIGTERM], 1));
    }

    /// Its parent, this process, has not collected it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_killed_uncollected_helper_has_ended() {
        let dir = dw_testutil::private_tempdir();
        let mut child = helper(dir.path(), "WebKitWebProcess", "");
        let held = Helper::open(child.id()).unwrap();
        assert!(!held.ended_by(Instant::now()));
        child.kill().unwrap();
        assert!(held.ended_by(Instant::now() + Duration::from_secs(60)));
        assert_eq!(signal_of(&mut child), Some(libc::SIGKILL));
        assert!(Helper::open(child.id()).is_none(), "collected");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_mounted_image_counts_with_or_without_its_file() {
        let dir = dw_testutil::private_tempdir();
        let real = std::fs::canonicalize(dir.path()).unwrap().join("a b");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let exe = real.join("usr/bin/dashpay-desktop");
        let line = |fstype: &str| {
            let at = real.to_str().unwrap().replace(' ', "\\040");
            format!(
                "36 1 0:33 / /proc rw - proc proc rw\n98 36 0:77 / {at} ro,nosuid shared:9 - {fstype} x ro\n"
            )
        };
        for fstype in ["fuse", "fuse.DashPay.AppImage"] {
            for appdir in [&real, &link] {
                assert_eq!(fuse_mount(appdir, &exe, &line(fstype)), Some(real.clone()));
            }
        }
        assert_eq!(fuse_mount(&real, &exe, ""), None, "an extracted image");
        assert_eq!(fuse_mount(&real, &exe, &line("ext4")), None);
        let installed = Path::new("/usr/bin/dashpay-desktop");
        assert_eq!(fuse_mount(&real, installed, &line("fuse")), None);
    }
}
