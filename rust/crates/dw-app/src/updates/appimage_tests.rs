use std::ffi::OsString;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::time::SystemTime;

use super::*;

const HEAD: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02";
const OLD: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02 the old app";
/// The update's size, and where the interrupted writes of it end.
const SIZE: usize = 4 << 20;
const CUT: usize = SIZE / 2;

fn new() -> Vec<u8> {
    let mut bytes = HEAD.to_vec();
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

/// Makes the file at `path` as old as a leftover.
fn age(path: &Path) {
    let then = SystemTime::now() - PART_LEFT - Duration::from_secs(60);
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(then).unwrap();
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
    let program = b"\x7fELF\x02\x01\x01\0\0\0\0 a program".as_slice();
    for bytes in [
        b"".as_slice(),
        b"\x1f\x8b\x08\x00",
        b"<html>",
        &HEAD[..9],
        program,
    ] {
        let e = replace(&app, bytes).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), ["app.AppImage"]);
}

#[test]
fn a_file_that_is_no_appimage_is_never_replaced() {
    for bytes in [
        b"".as_slice(),
        b"my wallet",
        b"\x7fELF\x02\x01\x01\0\0\0\0 a program",
    ] {
        let (dir, file) = installed("wallet.sqlite");
        fs::write(&file, bytes).unwrap();
        let e = replace(&file, &new()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_app(&file, bytes);
        assert_eq!(names(dir.path()), ["wallet.sqlite"]);
    }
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

    // Another copy may be writing one that is still new.
    replace(&app, &new()).unwrap();
    assert_app(&app, &new());
    assert_eq!(names(dir.path()), left);

    // An old one goes; files that only look like it stay.
    let other = format!("{PART_PREFIX}notes.txt");
    fs::write(dir.path().join(&other), b"mine").unwrap();
    age(&dir.path().join(&other));
    age(&dir.path().join(part));
    replace(&app, &new()).unwrap();
    assert_app(&app, &new());
    assert_eq!(
        names(dir.path()),
        [OsString::from(other), "app.AppImage".into()]
    );
}

/// The app itself may have a partial file's name, and be old.
#[test]
fn a_failed_write_keeps_an_app_named_like_a_partial_file() {
    let name = format!("{PART_PREFIX}saved{PART_SUFFIX}");
    let (dir, app) = installed(&name);
    age(&app);
    let ended = replace_with_a_limit(&app, true);
    assert_eq!(ended.code(), Some(11), "{ended:?}");
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), [name.as_str()]);
}

#[test]
fn a_failed_write_leaves_the_old_app_and_no_partial_file() {
    let (dir, app) = installed("app.AppImage");
    let ended = replace_with_a_limit(&app, true);
    assert_eq!(ended.code(), Some(11), "{ended:?}");
    assert_app(&app, OLD);
    assert_eq!(names(dir.path()), ["app.AppImage"]);
}
