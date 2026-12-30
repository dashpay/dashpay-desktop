//! Links for an AppImage (U-01 D26). A downloaded AppImage installs no
//! desktop entry, so nothing tells the desktop that it opens `dash:`,
//! `pay:`, `dashwallet:` and `dashpay:` links: a site's "Open in DashPay"
//! did nothing. Each launch of an AppImage claims the schemes that no other
//! app handles, explicitly or through its desktop entry: it writes a hidden
//! entry for the AppImage file that names only those, and makes it their
//! default (`xdg-mime`). A link a browser opens then starts the AppImage or
//! reaches the running one.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::links::SCHEMES;

/// The per-user launcher is distinct from the bundled desktop entry.
pub const ENTRY: &str = "dashpay-desktop-appimage.desktop";
const LEGACY_ENTRY: &str = "dash-wallet-appimage.desktop";
const LEGACY_LINK: &str = ".dash-wallet.AppImage";

/// The link to the AppImage that the entry runs when the AppImage's own
/// path needs quoting: xdg-utils without a desktop environment takes a
/// quoted Exec's first word with the quote and finds no program.
const LINK: &str = ".dashpay-desktop.AppImage";

/// The window class GTK gives the window: the bundled program's name. The
/// desktop matches the window to the entry by it, for its icon.
const WM_CLASS: &str = "dashpay-desktop";

/// The entry's icon, written under the user's data directory: the
/// AppImage's own icons are on a mount that goes when it quits.
const ICON: &str = "icons/hicolor/256x256/apps/dashpay-desktop-appimage.png";
const ICON_PNG: &[u8] = include_bytes!("../../icons/128x128@2x.png");

/// A path the entry can run unquoted.
fn plain(path: &str) -> bool {
    !path.is_empty()
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(&b))
}

/// The entry that opens links with `program`, claiming `schemes`, shown
/// with `icon` when that is a path the format can carry; `None` for a
/// program path it cannot carry (not UTF-8, or a control character).
pub fn entry(program: &Path, icon: Option<&Path>, schemes: &[&str]) -> Option<String> {
    let path = program.to_str()?;
    if path.chars().any(char::is_control) {
        return None;
    }
    let exec = if plain(path) {
        path.to_owned()
    } else {
        // Exec quoting first (`"`, `` ` ``, `$` and `\` escaped inside a
        // quoted argument), then the string escape of the value (`\`
        // doubled), and `%` doubled so that it is no field code.
        let mut quoted = String::from("\"");
        for c in path.chars() {
            match c {
                '"' | '`' | '$' => quoted.push_str(&format!("\\\\{c}")),
                '\\' => quoted.push_str("\\\\\\\\"),
                '%' => quoted.push_str("%%"),
                _ => quoted.push(c),
            }
        }
        quoted.push('"');
        quoted
    };
    let mime: String = schemes
        .iter()
        .map(|s| format!("x-scheme-handler/{s};"))
        .collect();
    let icon = icon
        .and_then(Path::to_str)
        .filter(|p| !p.chars().any(char::is_control))
        .map(|p| format!("Icon={}\n", p.replace('\\', "\\\\")))
        .unwrap_or_default();
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=DashPay Desktop\nExec={exec} -- %u\n\
         {icon}StartupWMClass={WM_CLASS}\nTerminal=false\nNoDisplay=true\nMimeType={mime}\n"
    ))
}

/// `XDG_DATA_DIRS` without the AppImage's own directories: its GTK hook
/// puts `$APPDIR/usr/share` first, whose bundled `dashpay-desktop.desktop`
/// declares every scheme, so each would look handled already. `appdir` is
/// dropped as given and canonical. The specification's default directories
/// are kept: the hook drops `/usr/local/share` when the variable was unset.
pub fn data_dirs(dirs: Option<&std::ffi::OsStr>, appdir: &Path) -> std::ffi::OsString {
    let canonical = std::fs::canonicalize(appdir).unwrap_or_else(|_| appdir.to_owned());
    let mut kept: Vec<PathBuf> = dirs
        .map(|d| std::env::split_paths(d).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|d| {
            !d.as_os_str().is_empty() && !d.starts_with(appdir) && !d.starts_with(&canonical)
        })
        .collect();
    for default in ["/usr/local/share", "/usr/share"] {
        if !kept.iter().any(|d| d == Path::new(default)) {
            kept.push(default.into());
        }
    }
    std::env::join_paths(kept).unwrap_or_else(|_| "/usr/local/share:/usr/share".into())
}

/// No handler, or this entry. An installed .deb's `dashpay-desktop.desktop` is
/// left alone: it outlives an AppImage the user deletes.
fn ours(handler: &str) -> bool {
    matches!(handler, "" | ENTRY | LEGACY_ENTRY)
}

/// Writes `bytes` to `file` through a temporary file, unless it holds them.
fn write_if_changed(file: &Path, bytes: &[u8]) -> io::Result<bool> {
    if std::fs::read(file).ok().as_deref() == Some(bytes) {
        return Ok(false);
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, file)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(true)
}

/// Registers `appimage` in `data`'s `applications` (`data` is the user's
/// `$XDG_DATA_HOME`) for the schemes with no handler but this app's, asked
/// before the entry changes, with its icon. With none, the entry and icon
/// go. The desktop tools run with `dirs` as `XDG_DATA_DIRS` ([`data_dirs`]).
pub fn register(appimage: &Path, data: &Path, dirs: &std::ffi::OsStr) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "AppImage path");
    let applications = &data.join("applications");
    let icon = data.join(ICON);
    entry(appimage, None, &[]).ok_or_else(invalid)?;
    let tool = |name: &str| {
        let mut cmd = Command::new(name);
        cmd.env("XDG_DATA_DIRS", dirs)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        cmd
    };
    let mut claimed = Vec::new();
    for scheme in SCHEMES {
        let out = tool("xdg-mime")
            .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
            .output()?;
        if ours(String::from_utf8_lossy(&out.stdout).trim()) {
            claimed.push(scheme);
        }
    }
    let file = applications.join(ENTRY);
    let link = applications.join(LINK);
    if claimed.is_empty() {
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&icon);
        if file.exists() {
            std::fs::remove_file(&file)?;
            let _ = quiet(tool("update-desktop-database").arg(applications));
        }
        return Ok(());
    }
    std::fs::create_dir_all(applications)?;
    let program = match appimage.to_str() {
        Some(path) if plain(path) => {
            let _ = std::fs::remove_file(&link);
            appimage.to_owned()
        }
        _ => {
            if std::fs::read_link(&link).ok().as_deref() != Some(appimage) {
                let tmp = applications.join(format!("{LINK}.{}.tmp", std::process::id()));
                let _ = std::fs::remove_file(&tmp);
                symlink(appimage, &tmp)?;
                std::fs::rename(&tmp, &link)?;
            }
            link
        }
    };
    let icon = match write_if_changed(&icon, ICON_PNG) {
        Ok(_) => Some(icon),
        Err(e) => {
            eprintln!("dw-app: AppImage icon: {e}");
            None
        }
    };
    let text = entry(&program, icon.as_deref(), &claimed).ok_or_else(invalid)?;
    if write_if_changed(&file, text.as_bytes())? {
        let _ = quiet(tool("update-desktop-database").arg(applications));
    }
    for &scheme in &claimed {
        let mime = format!("x-scheme-handler/{scheme}");
        if !tool("xdg-mime")
            .args(["default", ENTRY, &mime])
            .status()?
            .success()
        {
            return Err(io::Error::other(
                "could not set the default AppImage handler",
            ));
        }
    }
    let _ = std::fs::remove_file(applications.join(LEGACY_ENTRY));
    let _ = std::fs::remove_file(applications.join(LEGACY_LINK));
    Ok(())
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

fn quiet(cmd: &mut Command) -> io::Result<()> {
    cmd.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    Ok(())
}

/// The AppImage this process runs from and its mount: `$APPIMAGE`, an
/// absolute path to a file, when the executable lies inside `$APPDIR`,
/// where the AppImage runtime mounted it. Both variables pass to child
/// processes, so a program another AppImage started has them too and is
/// not registered.
pub fn current(
    appimage: Option<PathBuf>,
    appdir: Option<PathBuf>,
    exe: Option<PathBuf>,
) -> Option<(PathBuf, PathBuf)> {
    let appimage = appimage?;
    let appdir = appdir.filter(|appdir| in_appdir(appdir, exe.as_deref()))?;
    (appimage.is_absolute() && appimage.is_file()).then_some((appimage, appdir))
}

/// Whether the executable lies inside `appdir`, an absolute path: where the
/// AppImage runtime mounted the image, or the extracted image's directory,
/// which the bundle's GTK hook names.
pub fn in_appdir(appdir: &Path, exe: Option<&Path>) -> bool {
    let canonical = || std::fs::canonicalize(appdir).unwrap_or_else(|_| appdir.to_owned());
    appdir.is_absolute() && exe.is_some_and(|exe| exe.starts_with(canonical()))
}

/// The arguments the user gave the AppImage. Its AppRun starts the program
/// from the bundled entry's `Exec=dashpay-desktop -- %u`, with every argument
/// in place of `%u`, so the program's first argument is that `--`. Dropped,
/// `DashPay.AppImage --datadir x` sets the data directory again, and a link
/// stays a link: the parser never reads one as an option, and the entry that
/// opens links runs the AppImage with its own `--` before the link.
pub fn user_args<T: AsRef<std::ffi::OsStr>>(mut args: Vec<T>, from_apprun: bool) -> Vec<T> {
    if from_apprun && args.first().is_some_and(|a| a.as_ref() == "--") {
        args.remove(0);
    }
    args
}

/// The program's arguments, without what AppRun added when it runs from an
/// AppImage ([`user_args`]).
pub fn launch_args() -> Vec<String> {
    let from_apprun = std::env::var_os("APPDIR").is_some_and(|appdir| {
        in_appdir(Path::new(&appdir), std::env::current_exe().ok().as_deref())
    });
    user_args(std::env::args().skip(1).collect(), from_apprun)
}

/// [`register`] for this launch, off the main thread, when it runs as an
/// AppImage ([`current`]).
pub fn install(appimage: Option<(PathBuf, PathBuf)>) {
    let Some((appimage, appdir)) = appimage else {
        return;
    };
    #[cfg(target_os = "linux")]
    close_on_exec();
    let Some(data) = dirs::data_dir() else {
        return;
    };
    let dirs = data_dirs(std::env::var_os("XDG_DATA_DIRS").as_deref(), &appdir);
    std::thread::spawn(move || {
        if let Err(e) = register(&appimage, &data, &dirs) {
            eprintln!("dw-app: AppImage link handler: {e}");
        }
    });
}

/// The variant of the theme the bundle's GTK hook pinned, whose
/// `GTK_THEME` this process removed ([`hook_theme`]).
static UNPINNED_DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// `Some(dark)` when `gtk_theme` is the bundle's GTK hook's: from the colour
/// scheme at launch it sets `Adwaita:dark` or `Adwaita:light`, unless the
/// user names a theme in `APPIMAGE_GTK_THEME`. While `GTK_THEME` is set GTK
/// ignores `gtk-application-prefer-dark-theme`, so the title bar and menus
/// kept the launch's scheme: a later switch to dark, and the app's own
/// theme, reached only the web view.
pub fn hook_theme(
    gtk_theme: Option<&std::ffi::OsStr>,
    user_theme: Option<&std::ffi::OsStr>,
) -> Option<bool> {
    if user_theme.is_some() {
        return None;
    }
    match gtk_theme?.to_str()? {
        "Adwaita:dark" => Some(true),
        "Adwaita:light" => Some(false),
        _ => None,
    }
}

/// Records that the hook's `GTK_THEME` was removed, with its variant.
pub fn unpinned_theme(dark: bool) {
    let _ = UNPINNED_DARK.set(dark);
}

/// On the main thread, after GTK's start: the hook's Adwaita, set as the
/// application's choice, which the desktop's theme name does not replace
/// (the bundle carries no other theme). Its dark variant follows
/// `gtk-application-prefer-dark-theme`, which Tao sets from the colour
/// scheme as it changes and the app sets from its own theme. Nothing
/// when the hook's theme was kept ([`unpinned_theme`]).
#[cfg(target_os = "linux")]
pub fn pin_gtk_theme() {
    use gtk::prelude::GtkSettingsExt;
    let Some(&dark) = UNPINNED_DARK.get() else {
        return;
    };
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    settings.set_gtk_theme_name(Some("Adwaita"));
    if dark {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
}

/// What the AppImage runtime sets for its own mount; the new image's
/// runtime sets them again for its own.
const RUNTIME_VARS: [&str; 4] = ["APPIMAGE", "APPDIR", "OWD", "ARGV0"];

/// The environment a restarted AppImage starts with: `vars` without the
/// runtime's variables, and without every entry that lies under `appdir`
/// (the mount that goes when this process ends, as given and canonical)
/// in the variables the bundle's hooks extend (`LD_LIBRARY_PATH`,
/// `XDG_DATA_DIRS`, ...). A variable left with no entry goes.
pub fn restart_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    appdir: &Path,
) -> Vec<(OsString, OsString)> {
    let canonical = std::fs::canonicalize(appdir).unwrap_or_else(|_| appdir.to_owned());
    let mounted = |p: &Path| p.starts_with(appdir) || p.starts_with(&canonical);
    vars.into_iter()
        .filter(|(k, _)| !RUNTIME_VARS.iter().any(|v| k == v))
        .filter_map(|(k, v)| {
            let paths: Vec<PathBuf> = std::env::split_paths(&v).collect();
            if !paths.iter().any(|p| mounted(p)) {
                return Some((k, v));
            }
            let kept: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| !p.as_os_str().is_empty() && !mounted(p))
                .collect();
            if kept.is_empty() {
                return None;
            }
            std::env::join_paths(kept).ok().map(|v| (k, v))
        })
        .collect()
}

/// The directory a restarted AppImage starts in: where this one was
/// started (`$OWD`), unless that is gone or on its mount; else `home`.
pub fn restart_dir(owd: Option<OsString>, appdir: &Path, home: Option<PathBuf>) -> PathBuf {
    let canonical = std::fs::canonicalize(appdir).unwrap_or_else(|_| appdir.to_owned());
    owd.map(PathBuf::from)
        .filter(|d| {
            d.is_absolute()
                && d.is_dir()
                && !d.starts_with(appdir)
                && !d.starts_with(&canonical)
                && std::fs::canonicalize(d).is_ok_and(|c| !c.starts_with(&canonical))
        })
        .or(home)
        .unwrap_or_else(|| "/".into())
}

#[cfg(target_os = "linux")]
use std::ffi::c_int;
#[cfg(target_os = "linux")]
const F_GETFD: c_int = 1;
#[cfg(target_os = "linux")]
const F_SETFD: c_int = 2;
#[cfg(target_os = "linux")]
const FD_CLOEXEC: c_int = 1;
#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
}

/// Marks every descriptor above stderr close-on-exec. The AppImage runtime
/// hands the app the read end of the pipe its mount lives by, without the
/// flag: its mount stays while any process holds it, such as a browser the
/// app opened or the restarted image.
#[cfg(target_os = "linux")]
fn close_on_exec() {
    mark_close_on_exec(&open_fds());
}

/// This process's descriptors above stderr.
#[cfg(target_os = "linux")]
fn open_fds() -> Vec<c_int> {
    let Ok(dir) = std::fs::read_dir("/proc/self/fd") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect()
}

#[cfg(target_os = "linux")]
fn mark_close_on_exec(fds: &[c_int]) {
    for &fd in fds {
        // SAFETY: only the descriptor's flags change; one closed meanwhile
        // fails with EBADF.
        unsafe {
            let flags = fcntl(fd, F_GETFD);
            if flags >= 0 {
                fcntl(fd, F_SETFD, flags | FD_CLOEXEC);
            }
        }
    }
}

/// The restart of an AppImage ([`current`]), in place of Tauri's: that one
/// starts the updated file with this process's environment, directory and
/// descriptors, which hold this image's mount, so the new process kept the
/// old image mounted until it quit. Returns when this is no AppImage.
#[cfg(target_os = "linux")]
pub fn restart<R: tauri::Runtime>(handle: &tauri::AppHandle<R>) {
    use tauri::Manager;
    let env = handle.env();
    let Some((appimage, appdir)) = current(
        env.appimage.map(Into::into),
        env.appdir.map(Into::into),
        std::env::current_exe().ok(),
    ) else {
        return;
    };
    let dir = restart_dir(std::env::var_os("OWD"), &appdir, dirs::home_dir());
    let vars = restart_env(std::env::vars_os(), &appdir);
    handle.cleanup_before_exit();
    close_on_exec();
    if let Err(e) = Command::new(&appimage)
        .args(user_args(env.args_os.iter().skip(1).collect(), true))
        .env_clear()
        .envs(vars)
        .env("PWD", &dir)
        .current_dir(dir)
        .spawn()
    {
        eprintln!("dw-app: AppImage restart: {e}");
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_claims_the_schemes_given_and_passes_the_link() {
        let e = entry(
            Path::new("/home/a/Apps/dash-wallet_1.0.AppImage"),
            None,
            &["dash", "dashpay"],
        )
        .unwrap();
        assert!(e.contains("\nExec=/home/a/Apps/dash-wallet_1.0.AppImage -- %u\n"));
        assert!(e.contains("\nNoDisplay=true\n"));
        assert!(e.contains("\nName=DashPay Desktop\n"));
        assert!(e.contains("\nMimeType=x-scheme-handler/dash;x-scheme-handler/dashpay;\n"));
        assert!(!e.contains("\nIcon="));
    }

    /// The desktop matches the window to the entry by its class (the .deb
    /// entry's `StartupWMClass`) and shows the icon at its absolute path.
    #[test]
    fn the_entry_names_the_window_class_and_icon() {
        let icon = format!("/home/a/.local/share/{ICON}");
        let e = entry(
            Path::new("/a/Dash.AppImage"),
            Some(Path::new(&icon)),
            &["dash"],
        )
        .unwrap();
        assert!(e.contains("\nStartupWMClass=dashpay-desktop\n"));
        assert!(e.contains(
            "\nIcon=/home/a/.local/share/icons/hicolor/256x256/apps/dashpay-desktop-appimage.png\n"
        ));
        let deb = include_str!("../../linux/dashpay-desktop.desktop");
        assert!(deb.contains("\nExec={{exec}} -- %u\nStartupWMClass={{exec}}\n"));
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(conf["mainBinaryName"], WM_CLASS);

        let odd = entry(
            Path::new("/a/Dash.AppImage"),
            Some(Path::new(r"/h/a\b c/i.png")),
            &["dash"],
        )
        .unwrap();
        assert!(odd.contains("\nIcon=/h/a\\\\b c/i.png\n"));
        let bad = entry(
            Path::new("/a/D.AppImage"),
            Some(Path::new("/h/a\nb")),
            &["dash"],
        );
        assert!(!bad.unwrap().contains("Icon="));
    }

    #[test]
    fn the_icon_is_a_png_written_once() {
        assert!(ICON_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
        let dir = tempfile::tempdir().unwrap();
        let icon = dir.path().join(ICON);
        assert!(write_if_changed(&icon, ICON_PNG).unwrap());
        assert_eq!(std::fs::read(&icon).unwrap(), ICON_PNG);
        assert!(!write_if_changed(&icon, ICON_PNG).unwrap());
        std::fs::write(&icon, b"old").unwrap();
        assert!(write_if_changed(&icon, ICON_PNG).unwrap());
        assert_eq!(std::fs::read(&icon).unwrap(), ICON_PNG);
        assert_eq!(
            std::fs::read_dir(icon.parent().unwrap()).unwrap().count(),
            1
        );
    }

    /// A path that needs quoting keeps its reserved characters through both
    /// escapes of the desktop-entry format, and `%` is no field code.
    #[test]
    fn a_path_that_needs_quoting_is_escaped() {
        let e = entry(
            Path::new(r#"/h/my "$x" `y` \z 100%.AppImage"#),
            None,
            &["dash"],
        )
        .unwrap();
        let exec = e.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert_eq!(
            exec,
            r#"Exec="/h/my \\"\\$x\\" \\`y\\` \\\\z 100%%.AppImage" -- %u"#
        );
    }

    #[test]
    fn a_path_with_a_control_character_is_not_registered() {
        assert_eq!(entry(Path::new("/h/a\nExec=evil"), None, &["dash"]), None);
        let dir = tempfile::tempdir().unwrap();
        assert!(register(Path::new("/h/a\nb"), dir.path(), "/usr/share".as_ref()).is_err());
        assert!(!dir.path().join("applications").join(ENTRY).exists());
        assert!(!dir.path().join(ICON).exists());
    }

    #[test]
    fn only_an_executable_inside_its_appdir_is_an_appimage() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Dash.AppImage");
        std::fs::write(&file, "").unwrap();
        let mount = std::env::temp_dir().join(".mount_DashAB12");
        let inside = Some(mount.join("usr/bin/dashpay-desktop"));
        let c = |appimage: Option<&Path>, appdir: Option<&Path>, exe: Option<PathBuf>| {
            current(appimage.map(Into::into), appdir.map(Into::into), exe)
        };
        assert_eq!(
            c(Some(&file), Some(&mount), inside.clone()),
            Some((file.clone(), mount.clone()))
        );
        // Inherited from another AppImage: this executable is elsewhere.
        assert_eq!(
            c(
                Some(&file),
                Some(&mount),
                Some("/usr/bin/dashpay-desktop".into())
            ),
            None
        );
        assert_eq!(c(Some(&file), None, inside.clone()), None);
        assert_eq!(
            c(
                Some(Path::new("Dash.AppImage")),
                Some(&mount),
                inside.clone()
            ),
            None
        );
        assert_eq!(c(Some(dir.path()), Some(&mount), inside.clone()), None);
        assert_eq!(c(None, Some(&mount), inside), None);
    }

    #[test]
    fn an_executable_outside_an_absolute_appdir_is_not_from_apprun() {
        let mount = std::env::temp_dir().join(".mount_DashAB12");
        let inside = mount.join("usr/bin/dashpay-desktop");
        assert!(in_appdir(&mount, Some(&inside)));
        assert!(!in_appdir(
            &mount,
            Some(Path::new("/usr/bin/dashpay-desktop"))
        ));
        assert!(!in_appdir(&mount, None));
        assert!(!in_appdir(Path::new("squashfs-root"), Some(&inside)));
    }

    /// What the program gets from AppRun for `DashPay.AppImage <args>`
    /// (the bundled `Exec=dashpay-desktop -- %u`), and from a .deb's or
    /// Flatpak's `<program> <args>`, as parsed at launch.
    fn launched(args: &[&str], from_apprun: bool) -> crate::launch::ParseOutcome {
        let mut argv = if from_apprun { vec!["--"] } else { vec![] };
        argv.extend(args);
        let argv = argv.into_iter().map(String::from).collect();
        crate::launch::parse(user_args(argv, from_apprun)).unwrap()
    }

    fn options(outcome: crate::launch::ParseOutcome) -> crate::launch::LaunchOptions {
        match outcome {
            crate::launch::ParseOutcome::Run(o) => *o,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn options_given_to_the_appimage_are_honored() {
        use dw_engine::DashNetwork;
        let o = options(launched(
            &["--datadir", "/home/a/x", "--network", "testnet"],
            true,
        ));
        assert_eq!(o.data_dir, Some(PathBuf::from("/home/a/x")));
        assert_eq!(o.network, DashNetwork::Testnet);
        assert!(o.links.is_empty());
        assert_eq!(
            launched(&["--help"], true),
            crate::launch::ParseOutcome::Help
        );
        assert_eq!(
            options(launched(&[], true)),
            crate::launch::LaunchOptions::default()
        );
    }

    #[test]
    fn a_link_given_to_the_appimage_is_never_an_option() {
        // `DashPay.AppImage <link>`, and the link entry's
        // `Exec=DashPay.AppImage -- %u` (another `--` before the link).
        for prefix in [&[][..], &["--"][..]] {
            for link in [
                "dash:--help",
                "dash:--datadir=/x",
                "pay:--network=testnet",
                "dashwallet:--build-facts",
                "dashpay:--help",
                "dash-key:--help",
                "dash:yAddr?amount=1",
            ] {
                let args: Vec<&str> = prefix.iter().copied().chain([link]).collect();
                let expected = crate::launch::LaunchOptions {
                    links: vec![link.into()],
                    ..Default::default()
                };
                assert_eq!(options(launched(&args, true)), expected, "{args:?}");
            }
        }
    }

    #[test]
    fn only_the_separator_apprun_adds_is_dropped() {
        // `DashPay.AppImage -- --datadir x`: the user's own `--` still ends options.
        let o = options(launched(&["--", "--datadir", "/x"], true));
        assert_eq!(o.data_dir, None);
        // A .deb or Flatpak launch is parsed as given.
        let o = options(launched(&["--datadir", "/x"], false));
        assert_eq!(o.data_dir, Some(PathBuf::from("/x")));
        let o = options(launched(&["--", "--datadir", "/x"], false));
        assert_eq!(o.data_dir, None);
        let o = options(launched(&["--", "dash:--help"], false));
        assert_eq!(o.links, ["dash:--help"]);
        assert_eq!(launched(&[], false), launched(&[], true));
        assert_eq!(
            user_args(vec!["--datadir", "/x"], true),
            ["--datadir", "/x"]
        );
    }

    /// The bundle's GTK hook puts `$APPDIR/usr/share` first; the desktop
    /// tools must not see it, and keep the specification's defaults.
    #[cfg_attr(windows, ignore = "XDG_DATA_DIRS is a `:` list of Unix paths")]
    #[test]
    fn the_appimages_own_data_dirs_are_dropped() {
        let appdir = Path::new("/tmp/.mount_DashAB12");
        let d = |v: &str| data_dirs(Some(v.as_ref()), appdir);
        assert_eq!(
            d("/tmp/.mount_DashAB12/usr/share:/usr/share:"),
            "/usr/share:/usr/local/share"
        );
        assert_eq!(
            d("/tmp/.mount_DashAB12/usr/share:/opt/x:/usr/local/share:/usr/share"),
            "/opt/x:/usr/local/share:/usr/share"
        );
        assert_eq!(
            d("/tmp/.mount_DashAB12/usr/share"),
            "/usr/local/share:/usr/share"
        );
        assert_eq!(data_dirs(None, appdir), "/usr/local/share:/usr/share");
    }

    /// Only no handler or this entry: an installed .deb, dash-qt or any
    /// other handler stays.
    #[test]
    fn only_no_handler_or_this_entry_is_claimed() {
        assert!(ours("") && ours(ENTRY) && ours(LEGACY_ENTRY));
        for h in ["dash-qt.desktop", "Dash Wallet.desktop", "Dash"] {
            assert!(!ours(h), "{h}");
        }
    }

    /// Only the hook's own two values, and not when the user chose a theme
    /// for the AppImage.
    #[test]
    fn only_the_hooks_pinned_theme_is_removed() {
        let t = |gtk: Option<&str>, user: Option<&str>| {
            hook_theme(gtk.map(AsRef::as_ref), user.map(AsRef::as_ref))
        };
        assert_eq!(t(Some("Adwaita:dark"), None), Some(true));
        assert_eq!(t(Some("Adwaita:light"), None), Some(false));
        assert_eq!(t(Some("Adwaita:dark"), Some("Adwaita:dark")), None);
        assert_eq!(t(Some("Yaru:dark"), Some("Yaru:dark")), None);
        for other in ["Adwaita", "Adwaita-dark", "Yaru-dark", ""] {
            assert_eq!(t(Some(other), None), None, "{other}");
        }
        assert_eq!(t(None, None), None);
    }

    /// The restarted image gets neither the runtime's variables nor any
    /// entry on the old mount; everything else passes unchanged.
    #[cfg(unix)]
    #[test]
    fn a_restart_drops_the_old_mount_from_the_environment() {
        let appdir = Path::new("/tmp/.mount_dashpaOLD");
        let vars = [
            ("APPIMAGE", "/home/a/Dash.AppImage"),
            ("APPDIR", "/tmp/.mount_dashpaOLD"),
            ("OWD", "/home/a"),
            ("ARGV0", "./Dash.AppImage"),
            ("PWD", "/tmp/.mount_dashpaOLD/usr"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_dashpaOLD/usr/lib/:/opt/lib:/tmp/.mount_dashpaOLD/lib/:",
            ),
            ("PERLLIB", "/tmp/.mount_dashpaOLD/usr/share/perl5/:"),
            (
                "XDG_DATA_DIRS",
                "/tmp/.mount_dashpaOLD/usr/share:/usr/share",
            ),
            (
                "GDK_PIXBUF_MODULE_FILE",
                "/tmp/.mount_dashpaOLD/usr/lib/loaders.cache",
            ),
            ("PATH", "/tmp/.mount_dashpaOLD/usr/bin:/usr/bin:/bin"),
            ("HOME", "/home/a"),
            ("MANPATH", ":/usr/share/man"),
            ("SIBLING", "/tmp/.mount_dashpaOLDER/usr/lib"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let env = restart_env(vars, appdir);
        let get = |k: &str| {
            env.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.to_str().unwrap())
        };
        for k in RUNTIME_VARS.into_iter().chain(["PWD", "PERLLIB"]) {
            assert_eq!(get(k), None, "{k}");
        }
        assert_eq!(get("GDK_PIXBUF_MODULE_FILE"), None);
        assert_eq!(get("LD_LIBRARY_PATH"), Some("/opt/lib"));
        assert_eq!(get("XDG_DATA_DIRS"), Some("/usr/share"));
        assert_eq!(get("PATH"), Some("/usr/bin:/bin"));
        assert_eq!(get("HOME"), Some("/home/a"));
        assert_eq!(get("MANPATH"), Some(":/usr/share/man"));
        assert_eq!(get("SIBLING"), Some("/tmp/.mount_dashpaOLDER/usr/lib"));
        assert_eq!(env.len(), 6);
    }

    #[test]
    fn a_restart_starts_where_the_app_was_started_off_the_mount() {
        let started = tempfile::tempdir().unwrap();
        let mount = tempfile::tempdir().unwrap();
        let home = Some(PathBuf::from("/home/a"));
        let dir = |owd: Option<&Path>| {
            restart_dir(
                owd.map(|d| d.as_os_str().into()),
                mount.path(),
                home.clone(),
            )
        };
        assert_eq!(dir(Some(started.path())), started.path());
        assert_eq!(dir(Some(&mount.path().join("."))), Path::new("/home/a"));
        std::fs::create_dir(mount.path().join("usr")).unwrap();
        assert_eq!(dir(Some(&mount.path().join("usr"))), Path::new("/home/a"));
        assert_eq!(
            dir(Some(&started.path().join("gone"))),
            Path::new("/home/a")
        );
        assert_eq!(dir(Some(Path::new("relative"))), Path::new("/home/a"));
        assert_eq!(dir(None), Path::new("/home/a"));
        assert_eq!(restart_dir(None, mount.path(), None), Path::new("/"));
    }

    /// The runtime's keepalive pipe reaches the app without close-on-exec;
    /// a restarted image must not inherit it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_restart_passes_no_descriptor_on() {
        use std::os::fd::AsRawFd;
        let (reader, writer) = std::io::pipe().unwrap();
        let fds = [reader.as_raw_fd(), writer.as_raw_fd()];
        // SAFETY: flag reads and writes on the descriptors this test holds.
        let cloexec = |fd| unsafe { fcntl(fd, F_GETFD) } & FD_CLOEXEC;
        for fd in fds {
            // SAFETY: as above; inherited, as the runtime's pipe is.
            assert_eq!(unsafe { fcntl(fd, F_SETFD, 0) }, 0);
            assert_eq!(cloexec(fd), 0);
        }
        let open = open_fds();
        assert!(fds.iter().all(|fd| open.contains(fd)), "{open:?}");
        mark_close_on_exec(&fds);
        for fd in fds {
            assert_ne!(cloexec(fd), 0);
        }
    }
}
