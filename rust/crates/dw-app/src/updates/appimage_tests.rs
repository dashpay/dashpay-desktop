use std::ffi::OsString;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};

use super::*;

const OLD: &[u8] = b"\x7fELF the old app";
/// The update's size, and where the interrupted writes of it end.
const SIZE: usize = 4 << 20;
const CUT: usize = SIZE / 2;

fn new() -> Vec<u8> {
    let mut bytes = b"\x7fELF".to_vec();
    bytes.extend((0..SIZE - bytes.len()).map(|i| i as u8));
    bytes
}

/// The old app as `name` in a folder of its own.
fn installed(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join(name);
    fs::write(&app, OLD).unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    (dir, app)
}

/// `app` is complete, `bytes`, and still executable.
#[track_caller]
fn assert_app(app: &Path, bytes: &[u8]) {
    assert!(fs::read(app).unwrap() == bytes, "not the expected app");
    let mode = fs::metadata(app).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o755, "{mode:o}");
}

fn names(dir: &Path) -> Vec<OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn an_update_takes_the_apps_place_and_permissions() {
    for name in ["app.AppImage", "Dash Pay – Größe 1.AppImage"] {
        let (dir, app) = installed(name);
        replace(&app, &new()).unwrap();
        assert_app(&app, &new());
        assert_eq!(names(dir.path()), [name]);
    }
}

#[test]
fn a_linked_app_is_replaced_where_it_is() {
    let (dir, app) = installed("app.AppImage");
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("dashpay");
    symlink(&app, &link).unwrap();
    replace(&link, &new()).unwrap();
    assert_eq!(fs::read_link(&link).unwrap(), app);
    assert_app(&app, &new());
    assert_eq!(names(dir.path()), ["app.AppImage"]);
    assert_eq!(names(links.path()), ["dashpay"]);
}

#[test]
fn what_is_not_an_appimage_replaces_nothing() {
    let (dir, app) = installed("app.AppImage");
    for bytes in [b"".as_slice(), b"\x1f\x8b\x08\x00", b"<html>"] {
        let e = replace(&app, bytes).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), ["app.AppImage"]);
}

#[test]
fn a_folder_that_takes_no_file_keeps_the_old_app() {
    // SAFETY: no arguments and no failure.
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes there all the same
    }
    let (dir, app) = installed("app.AppImage");
    let mode = |m| fs::set_permissions(dir.path(), fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let r = replace(&app, &new());
    mode(0o755);
    let e = r.unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(!e.to_string().contains("app.AppImage") && !e.to_string().contains(PART_PREFIX));
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), ["app.AppImage"]);
}

const APP: &str = "DW_TEST_REPLACE_APP";

/// The process that updates [`APP`] in [`replace_with_a_limit`].
#[test]
#[ignore = "run by the tests that interrupt a write"]
fn replace_child() {
    let Some(app) = std::env::var_os(APP) else {
        return;
    };
    let code = match replace(Path::new(&app), &new()) {
        Ok(()) => 10,
        Err(e) if e.raw_os_error() == Some(libc::EFBIG) => 11,
        Err(_) => 12,
    };
    std::process::exit(code);
}

/// Updates `app` in a process that can write no file past [`CUT`] bytes:
/// there the kernel ends it with a signal, or fails the write when it
/// `ignores` that signal.
fn replace_with_a_limit(app: &Path, ignores: bool) -> ExitStatus {
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args([
            "updates::appimage::tests::replace_child",
            "--exact",
            "--ignored",
        ])
        .arg("--test-threads=1")
        .env(APP, app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let limit = |resource, bytes| {
        let limit = libc::rlimit {
            rlim_cur: bytes,
            rlim_max: bytes,
        };
        // SAFETY: `limit` lives through the call.
        match unsafe { libc::setrlimit(resource, &limit) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    // SAFETY: only setrlimit and signal, both async-signal-safe.
    unsafe {
        child.pre_exec(move || {
            limit(libc::RLIMIT_CORE, 0)?;
            limit(libc::RLIMIT_FSIZE, CUT as libc::rlim_t)?;
            let action = if ignores {
                libc::SIG_IGN
            } else {
                libc::SIG_DFL
            };
            libc::signal(libc::SIGXFSZ, action);
            Ok(())
        });
    }
    child.status().unwrap()
}

#[test]
fn a_kill_during_the_write_leaves_the_old_app() {
    let (dir, app) = installed("app.AppImage");
    let ended = replace_with_a_limit(&app, false);
    assert_eq!(ended.signal(), Some(libc::SIGXFSZ), "{ended:?}");
    assert_app(&app, OLD);
    let left = names(dir.path());
    assert_eq!(left.len(), 2, "the partial file is left: {left:?}");
    let part = left.iter().find(|n| *n != "app.AppImage").unwrap();
    assert_eq!(
        fs::metadata(dir.path().join(part)).unwrap().len(),
        CUT as u64
    );

    // Files that only look like it stay.
    let other = format!("{PART_PREFIX}notes.txt");
    fs::write(dir.path().join(&other), b"mine").unwrap();
    replace(&app, &new()).unwrap();
    assert_app(&app, &new());
    assert_eq!(
        names(dir.path()),
        [OsString::from(other), "app.AppImage".into()]
    );
}

#[test]
fn a_failed_write_leaves_the_old_app_and_no_partial_file() {
    let (dir, app) = installed("app.AppImage");
    let ended = replace_with_a_limit(&app, true);
    assert_eq!(ended.code(), Some(11), "{ended:?}");
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), ["app.AppImage"]);
}
