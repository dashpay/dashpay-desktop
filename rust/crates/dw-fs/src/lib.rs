//! Owner-only directories and files for the wallet's data.
//!
//! The wallet storage refuses a database below a group- or world-writable
//! directory, and `mkdir` takes the umask's mode: 0775 under the umask 002 of
//! Ubuntu and Fedora desktops (user-private groups). The engine and the vault
//! therefore create their directories 0700 and their files 0600, and take
//! group and other access off the ones they own when an older build or a
//! permissive umask left them open.
//!
//! A mode is never changed by path: a `chmod` changes whatever is at the path
//! when it runs, and someone who can write a directory on the way can swap the
//! checked entry for a symlink in between (review D1-r2). Every path is walked
//! one component at a time from `/` instead, each directory opened with
//! `openat(O_DIRECTORY | O_NOFOLLOW)` relative to its parent's descriptor, and
//! a mode is read with `fstat` and changed with `fchmod` on that descriptor.
//! On Linux the walk opens directories with `O_PATH`, so a parent the user
//! may only search (`/home` at 0711) is no obstacle; a directory is reopened
//! through its own descriptor (`openat(fd, ".")`) only to change its mode.
//! Symlinks on the way are resolved here, by the same rules.
//!
//! Trusted owners are the current user, root, and the owner of `/` (root seen
//! through a user namespace, as in Flatpak), as in the storage's own ancestor
//! check. A mode changes only when
//! - no directory on the way lets someone untrusted replace its entries: one
//!   an untrusted user owns, or that is group- or other-writable without the
//!   sticky bit (with it, when the entry's owner is untrusted),
//! - no symlink was followed in the part of the path the app owns (its target
//!   is the user's choice, and is left as it is), and a file has no other
//!   hard link, and
//! - the item belongs to the current user. One of the app's that belongs to
//!   another user is an error naming it, and so is a directory or symlink in
//!   the app's part that an untrusted user owns.
//!
//! Otherwise the item is left as it is and a warning logged; the storage check
//! then names the directory that is too open.
//!
//! On iOS every app runs as the same user (`mobile`, 501): what keeps other
//! apps out of this one's files is the sandbox, whose boundary is the app's
//! container (`/private/var/mobile/Containers/Data/Application/<UUID>`).
//! Above it the sandbox refuses opening a directory to read (`/private`),
//! and the uid and mode checks would tell nothing apart, so on iOS a path in
//! the app's data container is walked from the container's own directory,
//! trusted as `/` is elsewhere, and a symlink or `..` that leaves it (or a
//! container directory that is itself a symlink) is refused. Only
//! `Containers/Data/Application/<UUID>` counts, below `/private/var/mobile`
//! on a device and below a simulated device's `data` in the simulator; app
//! group and extension containers do not (the app has neither).
//!
//! Windows keeps its per-user ACLs under the profile: there these functions
//! only create what is missing.

pub mod cache_dir;
pub mod held_dir;
pub mod instance;
#[cfg(windows)]
mod owner_only;

#[cfg(all(windows, debug_assertions, any(test, feature = "fault-inject")))]
pub use owner_only::drive;

pub use cache_dir::{CacheEntryId, CacheRead, PrivateCacheDir, Replaced, is_invalid_entry};

use std::io;
use std::path::{Path, PathBuf};

/// Exclusively creates a file readable and writable by its owner only, and on
/// Windows by the system and the computer's administrators too.
pub fn create_new_owner_only(path: &Path) -> io::Result<std::fs::File> {
    #[cfg(windows)]
    return owner_only::create(path);

    #[cfg(not(windows))]
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    }
}

/// [`create_new_owner_only`] for a file that holds keys in the clear. Only a drive
/// that says it keeps no permissions (FAT, exFAT) gets it as open as that drive,
/// as with a mode on Unix, and that is logged. On any other one a file without its
/// access is an error.
pub fn create_new_private(path: &Path) -> io::Result<std::fs::File> {
    #[cfg(windows)]
    return owner_only::create_where_kept(path);
    #[cfg(not(windows))]
    create_new_owner_only(path)
}

/// [`create_new_owner_only`] for a file that is sealed in itself and has to be
/// written all the same: where the drive or server does not keep the access, the
/// file is as open as that makes it, and that is logged.
pub fn create_new_sealed(path: &Path) -> io::Result<std::fs::File> {
    #[cfg(windows)]
    return owner_only::create_sealed(path);
    #[cfg(not(windows))]
    create_new_owner_only(path)
}

/// An error unless the user owns the file at `path`, and its access list names
/// the user, the system and the administrators alone, with nothing inherited from
/// its folder.
#[cfg(windows)]
pub fn check_owner_only(path: &Path) -> io::Result<()> {
    owner_only::check(path)
}

/// Creates `dir` and any missing parents, each 0700 whatever the umask.
///
/// Directories that already exist keep their mode: when the user chose the
/// data root (dash-qt's `--datadir` or the first-run chooser, QT-004), it and
/// its parents are theirs, and the storage check names one that is too open.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    create_owned_dir(dir, Path::new(""))
}

/// Creates `base` as [`create_private_dir`] does, then the directories of the
/// relative path `owned` below it, which are the app's: a missing one is
/// created 0700, an existing one loses its group and other permissions (and
/// the change is logged). A symlink among them is followed, but nothing at or
/// below it changes.
pub fn create_owned_dir(base: &Path, owned: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        unix::walk(base, owned, unix::IN_CONTAINER).map(drop)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(base.join(owned))
    }
}

/// Why the file `meta` describes is not the one name of a regular file,
/// or `None`. From `symlink_metadata`, a symlink shows as one. Windows does
/// not count hard links.
pub fn not_sole(meta: &std::fs::Metadata) -> Option<String> {
    if meta.file_type().is_symlink() {
        return Some("is a symbolic link".into());
    }
    if !meta.is_file() {
        return Some("is not a regular file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Some(format!("has {} hard links", meta.nlink()));
        }
    }
    None
}

/// Opens the file at `path` for reading and writing as the one name of a
/// regular file: created empty and 0600 when missing, never through a
/// symlink in its last component (`O_NOFOLLOW`), and refused
/// (`InvalidInput`, see [`not_sole`]) when it is not a regular file or has
/// another hard link. Symlinks above it are followed. Errors do not name
/// the path; the caller does.
pub fn open_sole_file(path: &Path) -> io::Result<std::fs::File> {
    let refused = |what| io::Error::new(io::ErrorKind::InvalidInput, what);
    let last_is_link =
        || std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NOCTTY).bits() as i32);
    }
    // Windows follows a symlink on open.
    #[cfg(not(unix))]
    if last_is_link() {
        return Err(refused("is a symbolic link".into()));
    }
    let file = options.open(path).map_err(|e| {
        if last_is_link() {
            refused("is a symbolic link".into())
        } else {
            e
        }
    })?;
    match not_sole(&file.metadata()?) {
        Some(why) => Err(refused(why)),
        None => Ok(file),
    }
}

/// Opens a regular file read-only without following its last component.
pub fn open_regular_read(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|e| {
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            io::Error::new(io::ErrorKind::PermissionDenied, "is a symbolic link")
        } else {
            e
        }
    })?;
    let meta = file.metadata()?;
    let regular = meta.is_file();
    #[cfg(windows)]
    let regular = regular && {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    };
    if !regular {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "is not a regular file",
        ));
    }
    Ok(file)
}

/// Opens a regular file for reading only if owned by the effective user
/// with no group or other permission bits. Parent directories may be links.
///
/// Windows checks the file type. The caller restricts its ACL.
pub fn open_owner_only(path: &Path) -> io::Result<std::fs::File> {
    let file = open_regular_read(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let refused = |what: String| io::Error::new(io::ErrorKind::PermissionDenied, what);
        let euid = rustix::process::geteuid().as_raw();
        let meta = file.metadata()?;
        if meta.uid() != euid {
            return Err(refused(format!(
                "belongs to uid {}, not to the current user ({euid})",
                meta.uid()
            )));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(refused(format!(
                "has mode {:o}: group and others must have no access (chmod 600)",
                meta.mode() & 0o7777
            )));
        }
    }
    Ok(file)
}

/// [`create_owned_dir`] for the parent of `owned`, then the file itself:
/// created empty and 0600 when missing, otherwise its group and other
/// permissions go and its contents stay. A symlink there is left alone.
pub fn create_owned_file(base: &Path, owned: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        unix::owned_file(base, owned, unix::IN_CONTAINER)
    }
    #[cfg(not(unix))]
    {
        let path = base.join(owned);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .map(drop)
    }
}

/// Why someone other than the current user or root could replace entries in
/// a directory ([`insecure_ancestor`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsecureReason {
    /// Its group may write to it, and it is not sticky.
    GroupWritable,
    /// Every account may write to it, and it is not sticky.
    OtherWritable,
    /// Another user owns it.
    OtherOwner,
}

/// The directory [`insecure_ancestor`] names, why, and a sentence naming it
/// and the fix (its `Display`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsecureAncestor {
    pub dir: PathBuf,
    pub reason: InsecureReason,
    pub detail: String,
}

impl std::fmt::Display for InsecureAncestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// The first directory from `dir` up to `/`, on its own path and on its
/// resolved one, in which someone other than the current user or root could
/// replace entries: one group- or other-writable without the sticky bit, or
/// one another user owns. The storage only warns below one, so the engine
/// refuses to open it; a root the user chose is not the engine's to change.
/// On iOS, up to the app's container instead (see the module docs).
/// Windows: always `None`.
pub fn insecure_ancestor(dir: &Path) -> io::Result<Option<InsecureAncestor>> {
    #[cfg(unix)]
    {
        unix::insecure_ancestor(dir, unix::IN_CONTAINER)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(None)
    }
}

/// Moves an entry on Windows with write-through semantics. `replace` allows
/// an existing file to be replaced. Directory moves require a free target.
#[cfg(windows)]
pub fn rename_write_through(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let path = std::fs::canonicalize(parent.unwrap_or(Path::new(".")))?.join(name);
        let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "NUL in file name",
            ));
        }
        wide.push(0);
        Ok(wide)
    }

    let (from, to) = (wide(from)?, wide(to)?);
    let flags = if replace {
        MOVEFILE_WRITE_THROUGH | MOVEFILE_REPLACE_EXISTING
    } else {
        MOVEFILE_WRITE_THROUGH
    };
    // SAFETY: both paths are NUL-terminated UTF-16 buffers live for the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Renames `from` to `to` unless something is at `to`, atomically: an
/// existing `to` (a symlink too) is never replaced, and the error's kind is
/// `AlreadyExists`. Linux `renameat2(RENAME_NOREPLACE)`, macOS
/// `renamex_np(RENAME_EXCL)`, Windows `MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING`. Where the system or file system has no such
/// rename the error's kind is `Unsupported` and neither path is touched.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        let unsupported = [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP];
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(|e| match e {
            e if unsupported.contains(&e) => io::Error::new(
                io::ErrorKind::Unsupported,
                format!("no rename that keeps an existing file here ({e})"),
            ),
            e => e.into(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide = |p: &Path| -> Vec<u16> {
            p.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let (from, to) = (wide(from), wide(to));
        // SAFETY: both are NUL-terminated UTF-16 paths that outlive the call.
        let moved = unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0)
        };
        if moved == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        windows
    )))]
    {
        let _ = (from, to);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no rename that keeps an existing file here",
        ))
    }
}

#[cfg(unix)]
mod unix {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Component, Path, PathBuf};

    use rustix::fs::{AtFlags, FileType, Mode, OFlags, RawMode, Stat};
    use rustix::io::Errno;

    /// Symlinks one walk follows before giving up (the kernel's limit).
    const MAX_SYMLINKS: usize = 40;
    const STICKY: u32 = 0o1000;
    /// Android keeps every app's storage below `/data`, `/data/user` and
    /// `/data/user/0`, owned `system:system` (AID_SYSTEM, 1000) and `0771`.
    /// No app can run as `system` or join its group, so that identity is
    /// trusted like root there (as platform-wallet-storage's
    /// `parent_permissions` does).
    #[cfg(target_os = "android")]
    const PLATFORM_IDS: &[u32] = &[1000];
    #[cfg(not(target_os = "android"))]
    const PLATFORM_IDS: &[u32] = &[];

    /// The groups whose write access to a directory is no replacement risk:
    /// [`PLATFORM_IDS`], and on Android the app's own group, whose gid equals
    /// its uid and is that app's alone (`<dataDir>/files` is `0771` in it).
    fn trusted_groups(euid: u32) -> Vec<u32> {
        let mut groups = PLATFORM_IDS.to_vec();
        if cfg!(target_os = "android") {
            groups.push(euid);
        }
        groups
    }

    /// Whether others may replace entries in a directory of `mode` and group
    /// `gid`, the sticky bit aside: every account may write to it, or a group
    /// outside `trusted_groups`.
    fn writable_by_others(mode: u32, gid: u32, trusted_groups: &[u32]) -> bool {
        mode & 0o002 != 0 || (mode & 0o020 != 0 && !trusted_groups.contains(&gid))
    }

    /// The current user, root (or the uid root maps to), or one of
    /// `platform_ids`.
    fn trusted_owner(owner: u32, euid: u32, root_uid: u32, platform_ids: &[u32]) -> bool {
        owner == euid || owner == 0 || owner == root_uid || platform_ids.contains(&owner)
    }

    /// Whether a path in an app container is walked from the container
    /// ([`container_of`]) rather than from `/`: on iOS, the simulator too.
    pub(super) const IN_CONTAINER: bool = cfg!(target_os = "ios");

    /// Where an app container may be.
    #[derive(Clone, Copy)]
    enum Location {
        /// Below `/private/var/mobile` (or `/var/mobile`), where no app may
        /// write: an iPhone.
        Device,
        /// Below a simulated device's `data` (`.../CoreSimulator/Devices/<UUID>/data`,
        /// or an Xcode test clone's `.../XCTestDevices/<UUID>/data`).
        Simulator,
        /// Anywhere: off iOS, where only the tests look for one.
        Anywhere,
    }

    const LOCATION: Location = if !cfg!(target_os = "ios") {
        Location::Anywhere
    } else if cfg!(target_abi = "sim") {
        Location::Simulator
    } else {
        Location::Device
    };

    /// The app container `path` is in, and the rest of `path` below it: the
    /// directory after `Containers/Data/Application` whose name is a UUID, as
    /// iOS names an app's data container. `path` is absolute. App group
    /// (`Containers/Shared/AppGroup`) and extension containers are not
    /// matched: the app has neither, and the Files app's own storage is an
    /// app group container.
    pub(super) fn container_of(path: &Path) -> Option<(PathBuf, PathBuf)> {
        container_in(path, LOCATION)
    }

    fn container_in(path: &Path, location: Location) -> Option<(PathBuf, PathBuf)> {
        let parts: Vec<Component> = path.components().collect();
        let is = |c: &Component, name: &str| c.as_os_str() == name;
        let at = parts.windows(4).position(|w| {
            is(&w[0], "Containers")
                && is(&w[1], "Data")
                && is(&w[2], "Application")
                && w[3].as_os_str().to_str().is_some_and(is_uuid)
        })?;
        let above: Vec<&OsStr> = parts[..at].iter().map(|c| c.as_os_str()).collect();
        let named = |prefix: &[&str]| above.iter().copied().eq(prefix.iter().map(OsStr::new));
        let placed = match location {
            Location::Device => {
                named(&["/", "private", "var", "mobile"]) || named(&["/", "var", "mobile"])
            }
            Location::Simulator => {
                let n = above.len();
                n >= 4
                    && above[n - 1] == "data"
                    && above[n - 2].to_str().is_some_and(is_uuid)
                    && (above[n - 3] == "XCTestDevices"
                        || (above[n - 3] == "Devices" && above[n - 4] == "CoreSimulator"))
            }
            Location::Anywhere => true,
        };
        if !placed {
            return None;
        }
        let root: PathBuf = parts[..at + 4].iter().collect();
        let rest: PathBuf = parts[at + 4..].iter().collect();
        Some((root, rest))
    }

    fn is_uuid(name: &str) -> bool {
        let groups: Vec<&str> = name.split('-').collect();
        groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
            && groups
                .iter()
                .all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    /// `target`, an absolute symlink target, relative to the container
    /// `root` when it is in it: `/var` and `/private/var` name the same
    /// directory on Darwin, so either spelling of `root` counts.
    fn within(root: &Path, target: &Path) -> Option<PathBuf> {
        let other = if let Ok(rest) = root.strip_prefix("/private/var") {
            Some(Path::new("/var").join(rest))
        } else {
            root.strip_prefix("/var")
                .ok()
                .map(|rest| Path::new("/private/var").join(rest))
        };
        std::iter::once(root)
            .chain(other.as_deref())
            .find_map(|root| target.strip_prefix(root).ok())
            .map(Path::to_path_buf)
    }

    fn leaves_container(path: &Path) -> io::Error {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} leads outside the app's container", path.display()),
        )
    }

    /// Puts a symlink's `target` on top of `steps`. Below a container
    /// `bound`, an absolute target goes back to the container's directory,
    /// and one outside it is refused.
    fn push_target(
        steps: &mut Vec<Step>,
        link: &Path,
        target: &Path,
        bound: Option<&Path>,
    ) -> io::Result<()> {
        match bound {
            Some(root) if target.is_absolute() => {
                let rest = within(root, target).ok_or_else(|| leaves_container(link))?;
                push_steps(steps, &rest, Part::Chosen);
                steps.push(Step::Root);
            }
            _ => push_steps(steps, target, Part::Chosen),
        }
        Ok(())
    }
    /// `O_PATH` needs only search permission on the directory; elsewhere a
    /// directory the user may not read cannot be walked (on iOS the walk
    /// starts at the app's container, which the app may read).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const DIR_FLAGS: OFlags = OFlags::PATH
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Part {
        /// The directory the caller names and its parents: created when
        /// missing, otherwise never changed.
        Chosen,
        /// The app's own directories below it.
        Owned,
    }

    /// One component still to walk.
    enum Step {
        /// Back to `/` (or the container): an absolute symlink target.
        Root,
        /// `..`: back to the directory the current one was opened from.
        Up,
        Name(OsString, Part),
    }

    /// An open directory on the walked path, or the file at its end.
    pub(super) struct Item {
        fd: OwnedFd,
        stat: Stat,
        path: PathBuf,
        /// No other user could have replaced an entry from the walk's root
        /// (`/` or the container) to here.
        safe: bool,
    }

    /// The open directories from `/` (or an app's container) to the current
    /// one. Each is the actual child of the one before it, so `..` pops one,
    /// as in the kernel.
    pub(super) struct Walk {
        dirs: Vec<Item>,
        /// The app container the walk started at, which it never leaves.
        bound: Option<PathBuf>,
        euid: u32,
        trusted_groups: Vec<u32>,
        /// The owner of `/`: root, or the uid root maps to in a user namespace.
        root_uid: u32,
        links: usize,
        /// A symlink was followed that another user could have put there.
        unsafe_link: bool,
        /// A symlink was followed in the owned part.
        owned_link: bool,
    }

    /// Walks to `base`, then to `owned` below it: from `/`, or with
    /// `in_container` from the app container `base` is in.
    pub(super) fn walk(base: &Path, owned: &Path, in_container: bool) -> io::Result<Walk> {
        let base = if base.as_os_str().is_empty() {
            std::env::current_dir()?
        } else {
            std::path::absolute(base)?
        };
        if !owned
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a plain relative path", owned.display()),
            ));
        }
        let (mut walk, base) = match in_container.then(|| container_of(&base)).flatten() {
            Some((root, rest)) => (Walk::open(root, true)?, rest),
            None => (Walk::open(PathBuf::from("/"), false)?, base),
        };
        walk.run(&base, owned)?;
        Ok(walk)
    }

    impl Walk {
        /// Opens `root`: `/`, or an app container (`container`), whose
        /// directory is reached by the kernel's lookup alone, and trusted.
        fn open(root: PathBuf, container: bool) -> io::Result<Self> {
            let fd = rustix::fs::open(&root, DIR_FLAGS, Mode::empty()).map_err(|e| {
                if !container {
                    e.into()
                } else if std::fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_symlink())
                {
                    // O_NOFOLLOW refused it (ELOOP, or ENOTDIR on Darwin).
                    leaves_container(&root)
                } else {
                    at(&root, e)
                }
            })?;
            let stat = rustix::fs::fstat(&fd)?;
            let euid = rustix::process::geteuid().as_raw();
            Ok(Self {
                // iOS has no user namespaces: root is uid 0.
                root_uid: if container { 0 } else { uid(&stat) },
                bound: container.then(|| root.clone()),
                dirs: vec![Item {
                    fd,
                    stat,
                    path: root,
                    safe: true,
                }],
                euid,
                trusted_groups: trusted_groups(euid),
                links: 0,
                unsafe_link: false,
                owned_link: false,
            })
        }

        fn current(&self) -> &Item {
            self.dirs.last().expect("the root stays open")
        }

        /// Walks `base` (absolute, or relative to the container), then
        /// `owned` below it.
        fn run(&mut self, base: &Path, owned: &Path) -> io::Result<()> {
            // A stack: the next step is last.
            let mut steps = Vec::new();
            push_steps(&mut steps, owned, Part::Owned);
            push_steps(&mut steps, base, Part::Chosen);
            while let Some(step) = steps.pop() {
                match step {
                    Step::Root => self.dirs.truncate(1),
                    Step::Up => {
                        if self.dirs.len() > 1 {
                            self.dirs.pop();
                        } else if self.bound.is_some() {
                            return Err(leaves_container(&self.current().path.join("..")));
                        }
                    }
                    Step::Name(name, part) => {
                        // A symlink's target is the user's choice, wherever it is
                        // (in the container, when the walk is bound to one).
                        if let Some(target) = self.enter(&name, part)? {
                            let link = self.current().path.join(&name);
                            push_target(&mut steps, &link, &target, self.bound.as_deref())?;
                        }
                    }
                }
            }
            Ok(())
        }

        /// Opens the directory `name` in the current one, creating it 0700
        /// when missing, and makes it current. For a symlink, returns its
        /// target instead.
        fn enter(&mut self, name: &OsStr, part: Part) -> io::Result<Option<PathBuf>> {
            let parent = self.current();
            let path = parent.path.join(name);
            let mut created = false;
            // The app's own entry, not one behind an owned symlink.
            let owned = part == Part::Owned && !self.owned_link;
            // Another process creating or removing it meanwhile gets a retry.
            for _ in 0..3 {
                match rustix::fs::openat(&parent.fd, name, DIR_FLAGS, Mode::empty()) {
                    Ok(fd) => {
                        let stat = rustix::fs::fstat(&fd)?;
                        if owned {
                            self.check_owner(&path, uid(&stat))?;
                        }
                        let mut dir = Item {
                            safe: parent.safe && !self.replaceable(&parent.stat, uid(&stat)),
                            fd,
                            stat,
                            path,
                        };
                        opened(&dir.path);
                        let mode = mode(&dir.stat);
                        let wanted = match (created, part) {
                            // mkdirat gave 0700 less the umask.
                            (true, _) => 0o700,
                            (false, Part::Owned) => mode & !0o077,
                            (false, Part::Chosen) => mode,
                        };
                        if self.set_mode(&dir, wanted, created)? {
                            // Closed to others now: its entries are stable.
                            dir.stat = rustix::fs::fstat(&dir.fd)?;
                        }
                        self.dirs.push(dir);
                        return Ok(None);
                    }
                    Err(Errno::NOENT) if !created => {
                        match rustix::fs::mkdirat(&parent.fd, name, raw_mode(0o700)) {
                            Ok(()) => created = true,
                            Err(Errno::EXIST) => {}
                            Err(e) => return Err(at(&path, e)),
                        }
                    }
                    // O_NOFOLLOW refuses a symlink with ELOOP (EMLINK on the
                    // BSDs); O_DIRECTORY refuses anything else with ENOTDIR.
                    Err(Errno::LOOP | Errno::MLINK | Errno::NOTDIR) => {
                        let link = rustix::fs::statat(&parent.fd, name, AtFlags::SYMLINK_NOFOLLOW)
                            .map_err(|e| at(&path, e))?;
                        if file_type(&link) != FileType::Symlink {
                            return Err(io::Error::new(
                                io::ErrorKind::NotADirectory,
                                format!("{} is not a directory", path.display()),
                            ));
                        }
                        if owned {
                            self.check_owner(&path, uid(&link))?;
                        }
                        let target = rustix::fs::readlinkat(&parent.fd, name, Vec::new())
                            .map_err(|e| at(&path, e))?;
                        let unsafe_link =
                            !parent.safe || self.replaceable(&parent.stat, uid(&link));
                        self.links += 1;
                        if self.links > MAX_SYMLINKS {
                            return Err(at(&path, Errno::LOOP));
                        }
                        self.unsafe_link |= unsafe_link;
                        if owned {
                            self.owned_link = true;
                            tracing::info!(
                                path = %path.display(),
                                "a symlink: nothing at or below it has its mode changed"
                            );
                        }
                        return Ok(Some(PathBuf::from(OsString::from_vec(target.into_bytes()))));
                    }
                    Err(e) => return Err(at(&path, e)),
                }
            }
            Err(io::Error::other(format!(
                "{} keeps appearing and disappearing",
                path.display()
            )))
        }

        /// Gives `item` the mode `wanted` when it differs and the module rules
        /// allow it; logs what it leaves. Whether it changed it.
        fn set_mode(&self, item: &Item, wanted: u32, created: bool) -> io::Result<bool> {
            let Item {
                fd,
                stat,
                path,
                safe,
            } = item;
            let old = mode(stat);
            // Below an owned symlink: logged once, when it was followed.
            if wanted == old || self.owned_link {
                return Ok(false);
            }
            if !safe || self.unsafe_link {
                tracing::warn!(
                    path = %path.display(),
                    "left at mode {old:04o}: it may not be the app's (another user can replace \
                     an entry on the way, or it has another hard link)"
                );
                return Ok(false);
            }
            if uid(stat) != self.euid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "{} (mode {old:04o}) belongs to uid {}, not the current user",
                        path.display(),
                        uid(stat)
                    ),
                ));
            }
            // The walk's O_PATH descriptor cannot change a mode: reopen the
            // very same directory through it.
            let reopened;
            let fd = if file_type(stat) == FileType::Directory {
                reopened = rustix::fs::openat(
                    fd,
                    ".",
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(|e| at(path, e))?;
                &reopened
            } else {
                fd
            };
            rustix::fs::fchmod(fd, raw_mode(wanted)).map_err(|e| at(path, e))?;
            if !created {
                tracing::warn!(
                    path = %path.display(),
                    "restricted to the current user: mode was {old:04o}, now {wanted:04o}"
                );
            }
            Ok(true)
        }

        fn trusted(&self, uid: u32) -> bool {
            trusted_owner(uid, self.euid, self.root_uid, PLATFORM_IDS)
        }

        /// Whether an untrusted user could replace the entry of `entry_uid`
        /// in the directory `dir`.
        fn replaceable(&self, dir: &Stat, entry_uid: u32) -> bool {
            let mode = mode(dir);
            !self.trusted(uid(dir))
                || (writable_by_others(mode, gid(dir), &self.trusted_groups)
                    && (mode & STICKY == 0 || !self.trusted(entry_uid)))
        }

        /// The app's own directories and symlinks are never an untrusted
        /// user's: one could only have been planted while a directory above
        /// was open to others.
        fn check_owner(&self, path: &Path, owner: u32) -> io::Result<()> {
            if self.trusted(owner) {
                return Ok(());
            }
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} belongs to uid {owner}, not the current user",
                    path.display()
                ),
            ))
        }
    }

    pub(super) fn owned_file(base: &Path, owned: &Path, in_container: bool) -> io::Result<()> {
        let name = owned.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} names no file", owned.display()),
            )
        })?;
        let walk = walk(base, owned.parent().unwrap_or(Path::new("")), in_container)?;
        let dir = walk.current();
        let path = dir.path.join(name);
        // O_NONBLOCK: a FIFO put there must not hang the open.
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
        let create = flags | OFlags::CREATE | OFlags::EXCL;
        let (fd, created) = match rustix::fs::openat(&dir.fd, name, create, raw_mode(0o600)) {
            Ok(fd) => (fd, true),
            Err(Errno::EXIST) => {
                // Closing another descriptor on a SQLite database drops the
                // process's POSIX record locks. Inspect private files in place.
                if rustix::fs::statat(&dir.fd, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|stat| {
                    file_type(&stat) == FileType::RegularFile
                        && uid(&stat) == walk.euid
                        && mode(&stat) == 0o600
                }) {
                    return Ok(());
                }
                match rustix::fs::openat(&dir.fd, name, flags, Mode::empty()) {
                    Ok(fd) => (fd, false),
                    // A symlink: whoever put it there chose its target.
                    Err(Errno::LOOP | Errno::MLINK) => return Ok(()),
                    Err(e) => return Err(at(&path, e)),
                }
            }
            Err(e) => return Err(at(&path, e)),
        };
        let stat = rustix::fs::fstat(&fd)?;
        opened(&path);
        if file_type(&stat) != FileType::RegularFile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular file", path.display()),
            ));
        }
        let wanted = if created { 0o600 } else { mode(&stat) & !0o077 };
        let file = Item {
            safe: dir.safe && !walk.replaceable(&dir.stat, uid(&stat)) && stat.st_nlink == 1,
            fd,
            stat,
            path,
        };
        walk.set_mode(&file, wanted, created).map(drop)
    }

    /// [`super::insecure_ancestor`]; with `in_container`, from the app
    /// container `dir` is in rather than from `/`.
    pub(super) fn insecure_ancestor(
        dir: &Path,
        in_container: bool,
    ) -> io::Result<Option<super::InsecureAncestor>> {
        use super::{InsecureAncestor, InsecureReason};
        use std::os::unix::fs::MetadataExt;
        let euid = rustix::process::geteuid().as_raw();
        let trusted_groups = trusted_groups(euid);
        let absolute = std::path::absolute(dir).map_err(|e| io_at(dir, e))?;
        let mut steps = Vec::new();
        let (root, bound, root_uid) = match in_container.then(|| container_of(&absolute)).flatten()
        {
            Some((root, rest)) => {
                push_steps(&mut steps, &rest, Part::Chosen);
                // The container itself is checked, as `/` is.
                steps.push(Step::Root);
                (root.clone(), Some(root), 0)
            }
            None => {
                push_steps(&mut steps, &absolute, Part::Chosen);
                let root_uid = std::fs::metadata("/")
                    .map_err(|e| io_at(Path::new("/"), e))?
                    .uid();
                (PathBuf::from("/"), None, root_uid)
            }
        };
        let mut path = root.clone();
        let mut links = 0;
        while let Some(step) = steps.pop() {
            match step {
                Step::Root => path = root.clone(),
                Step::Up => {
                    if bound.is_some() && path == root {
                        return Err(leaves_container(&path.join("..")));
                    }
                    path.pop();
                    continue;
                }
                Step::Name(name, _) => path.push(name),
            }
            let meta = std::fs::symlink_metadata(&path).map_err(|e| io_at(&path, e))?;
            // As the walk's O_NOFOLLOW open: a symlinked container is not followed.
            if bound.is_some() && path == root && meta.file_type().is_symlink() {
                return Err(leaves_container(&path));
            }
            let mode = meta.mode() & 0o7777;
            let owner = meta.uid();
            let named = |reason, detail| {
                Ok(Some(InsecureAncestor {
                    dir: path.to_path_buf(),
                    reason,
                    detail,
                }))
            };
            let shown = path.display();
            if !meta.file_type().is_symlink()
                && writable_by_others(mode, meta.gid(), &trusted_groups)
                && mode & STICKY == 0
            {
                let reason = if mode & 0o002 != 0 {
                    InsecureReason::OtherWritable
                } else {
                    InsecureReason::GroupWritable
                };
                return named(
                    reason,
                    format!(
                        "{shown} is group/other-writable (mode {mode:04o}) and not sticky; \
                         run `chmod go-w {shown}`"
                    ),
                );
            }
            if !trusted_owner(owner, euid, root_uid, PLATFORM_IDS) {
                return named(
                    InsecureReason::OtherOwner,
                    format!(
                        "{shown} is owned by uid {owner}, neither the current user ({euid}) nor root; \
                         run `chown {euid} {shown}`"
                    ),
                );
            }
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).map_err(|e| io_at(&path, e))?;
                links += 1;
                if links > MAX_SYMLINKS {
                    return Err(at(&path, Errno::LOOP));
                }
                let link = path.clone();
                path.pop();
                push_target(&mut steps, &link, &target, bound.as_deref())?;
            } else if !meta.is_dir() {
                return Err(at(&path, Errno::NOTDIR));
            }
        }
        Ok(None)
    }

    /// Puts the components of `path` on top of `steps`, first one last.
    fn push_steps(steps: &mut Vec<Step>, path: &Path, part: Part) {
        steps.extend(
            path.components()
                .rev()
                .filter_map(|component| match component {
                    Component::RootDir => Some(Step::Root),
                    Component::ParentDir => Some(Step::Up),
                    Component::Normal(name) => Some(Step::Name(name.to_os_string(), part)),
                    Component::CurDir | Component::Prefix(_) => None,
                }),
        );
    }

    fn at(path: &Path, e: Errno) -> io::Error {
        io_at(path, io::Error::from(e))
    }

    fn io_at(path: &Path, e: io::Error) -> io::Error {
        io::Error::new(e.kind(), format!("{}: {e}", path.display()))
    }

    #[allow(clippy::unnecessary_cast)] // u16 on macOS
    fn raw_mode(mode: u32) -> Mode {
        Mode::from_raw_mode(mode as RawMode)
    }

    #[allow(clippy::unnecessary_cast)]
    fn mode(stat: &Stat) -> u32 {
        stat.st_mode as u32 & 0o7777
    }

    #[allow(clippy::unnecessary_cast)]
    fn file_type(stat: &Stat) -> FileType {
        FileType::from_raw_mode(stat.st_mode as RawMode)
    }

    #[allow(clippy::unnecessary_cast)]
    fn uid(stat: &Stat) -> u32 {
        stat.st_uid as u32
    }

    #[allow(clippy::unnecessary_cast)]
    fn gid(stat: &Stat) -> u32 {
        stat.st_gid as u32
    }

    #[cfg(test)]
    pub(crate) type Hook = Box<dyn FnMut(&Path)>;

    #[cfg(test)]
    thread_local! {
        /// Runs after each item is opened, before its mode is looked at: the
        /// tests swap the path for a symlink there.
        pub(crate) static OPENED: std::cell::RefCell<Option<Hook>> =
            const { std::cell::RefCell::new(None) };
    }

    fn opened(_path: &Path) {
        #[cfg(test)]
        OPENED.with(|hook| {
            if let Some(hook) = hook.borrow_mut().as_mut() {
                hook(_path)
            }
        });
    }

    #[cfg(test)]
    mod container_tests {
        use super::{Location, container_in, within};
        use std::path::{Path, PathBuf};

        const U: &str = "6F1D3C2A-9B4E-4C1F-8A2D-3E5B7C9D0F11";

        #[test]
        fn var_and_private_var_name_the_same_container() {
            let private = format!("/private/var/mobile/Containers/Data/Application/{U}");
            let var = format!("/var/mobile/Containers/Data/Application/{U}");
            let x = Some(PathBuf::from("x/y"));
            for (root, target) in [(&private, &var), (&var, &private), (&private, &private)] {
                let target = format!("{target}/x/y");
                assert_eq!(
                    within(Path::new(root), Path::new(&target)),
                    x,
                    "{root} {target}"
                );
            }
            for target in [
                format!("/var/mobile/Containers/Data/Application/{U}x/y"),
                format!("/private/var/mobile/../mobile/Containers/Data/Application/{U}/x"),
                format!("/private/var/mobile/Containers/Data/Application/{U}2/x"),
                "/private/var/mobile/Library".to_string(),
            ] {
                assert_eq!(
                    within(Path::new(&private), Path::new(&target)),
                    None,
                    "{target}"
                );
            }
            let sim = format!("/Users/u/data/Containers/Data/Application/{U}");
            assert_eq!(
                within(Path::new(&sim), Path::new(&format!("{private}/x"))),
                None
            );
            assert_eq!(
                within(Path::new(&sim), Path::new(&format!("{sim}/x"))),
                Some(PathBuf::from("x"))
            );
        }

        #[test]
        fn in_the_simulator_a_container_is_only_below_a_simulated_device() {
            let found = |path: String| {
                container_in(Path::new(&path), Location::Simulator).map(|(root, _)| root)
            };
            for above in [
                format!("/Users/u/Library/Developer/CoreSimulator/Devices/{U}/data"),
                format!("/Users/u/Library/Developer/XCTestDevices/{U}/data"),
            ] {
                let root = format!("{above}/Containers/Data/Application/{U}");
                assert_eq!(found(format!("{root}/Library")), Some(PathBuf::from(&root)));
            }
            for path in [
                format!("/tmp/x/Containers/Data/Application/{U}/Library"),
                format!("/Users/u/CoreSimulator/Devices/x/data/Containers/Data/Application/{U}"),
                format!("/Users/u/Devices/{U}/data/Containers/Data/Application/{U}"),
                format!("/Users/u/CoreSimulator/Devices/{U}/other/Containers/Data/Application/{U}"),
                format!("/private/var/mobile/Containers/Data/Application/{U}"),
            ] {
                assert_eq!(found(path.clone()), None, "{path}");
            }
        }

        #[test]
        fn on_a_device_a_container_is_only_below_var_mobile() {
            let found = |path: String| {
                container_in(Path::new(&path), Location::Device).map(|(root, _)| root)
            };
            for prefix in ["/private/var/mobile", "/var/mobile"] {
                let root = format!("{prefix}/Containers/Data/Application/{U}");
                assert_eq!(found(format!("{root}/Library")), Some(PathBuf::from(&root)));
            }
            for path in [
                format!("/Users/u/data/Containers/Data/Application/{U}/Library"),
                format!("/tmp/x/Containers/Data/Application/{U}/Library"),
                format!("/private/var/mobile/x/Containers/Data/Application/{U}"),
                format!("/private/var/root/Containers/Data/Application/{U}"),
                format!("var/mobile/Containers/Data/Application/{U}"),
            ] {
                assert_eq!(found(path.clone()), None, "{path}");
                assert!(
                    container_in(Path::new(&path), Location::Anywhere).is_some(),
                    "{path}"
                );
            }
        }
    }

    #[cfg(test)]
    mod trust_tests {
        use super::{PLATFORM_IDS, trusted_groups, trusted_owner, writable_by_others};

        const APP: u32 = 10216;
        /// Android's trusted sets, whatever the host: `system` and the app's group.
        const ANDROID_GROUPS: &[u32] = &[1000, APP];

        #[test]
        fn android_system_and_app_dirs_are_not_writable_by_others() {
            // `/data`, `/data/user/0`: 0771 system:system.
            assert!(!writable_by_others(0o771, 1000, ANDROID_GROUPS));
            // `<dataDir>/files`: 0771 in the app's own group.
            assert!(!writable_by_others(0o771, APP, ANDROID_GROUPS));
            // Another app's group, or the app's cache group (20000 + id).
            assert!(writable_by_others(0o771, APP + 1, ANDROID_GROUPS));
            assert!(writable_by_others(0o2771, 20216, ANDROID_GROUPS));
            // Every account may write: no group makes that safe.
            assert!(writable_by_others(0o777, APP, ANDROID_GROUPS));
            assert!(writable_by_others(0o777, 1000, ANDROID_GROUPS));
            assert!(!writable_by_others(0o751, 1234, ANDROID_GROUPS));
        }

        #[test]
        fn android_system_owner_is_trusted_and_other_apps_are_not() {
            assert!(trusted_owner(1000, APP, 0, &[1000]));
            assert!(trusted_owner(APP, APP, 0, &[1000]));
            assert!(!trusted_owner(APP + 1, APP, 0, &[1000]));
        }

        #[test]
        fn off_android_no_group_or_owner_is_trusted_beyond_root_and_the_user() {
            if cfg!(target_os = "android") {
                return;
            }
            let euid = 1001;
            assert!(PLATFORM_IDS.is_empty());
            assert!(trusted_groups(euid).is_empty());
            // A group-writable directory, even in the user's own group.
            assert!(writable_by_others(0o770, euid, &trusted_groups(euid)));
            assert!(writable_by_others(0o771, 1000, &trusted_groups(euid)));
            assert!(!trusted_owner(1000, euid, 0, PLATFORM_IDS));
            assert!(trusted_owner(euid, euid, 0, PLATFORM_IDS));
            assert!(trusted_owner(0, euid, 0, PLATFORM_IDS));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn a_rename_that_keeps_an_existing_file_never_replaces_one() {
        let tmp = dw_testutil::private_tempdir();
        let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        let refused = rename_noreplace(&from, &to).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        assert_eq!(std::fs::read(&from).unwrap(), b"new");
        #[cfg(unix)]
        {
            let link = tmp.path().join("dangling");
            std::os::unix::fs::symlink(tmp.path().join("missing"), &link).unwrap();
            let refused = rename_noreplace(&from, &link).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
            assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        }
        std::fs::remove_file(&to).unwrap();
        rename_noreplace(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        assert!(!from.exists());
    }

    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use super::*;

    // tempfile's directories take the umask's mode, and a group-writable one
    // would make everything below it unsafe to change.
    use dw_testutil::private_tempdir;

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    }

    fn mkdir(path: &Path, mode: u32) -> PathBuf {
        std::fs::create_dir(path).unwrap();
        chmod(path, mode);
        path.to_path_buf()
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Calls `swap` once, right after `when` is opened.
    fn on_open(when: PathBuf, swap: impl FnOnce() + 'static) {
        let mut swap = Some(swap);
        unix::OPENED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |path: &Path| {
                if path == when
                    && let Some(swap) = swap.take()
                {
                    swap();
                }
            }));
        });
    }

    #[test]
    fn restricts_only_the_directories_it_creates() {
        let tmp = private_tempdir();
        let root = mkdir(&tmp.path().join("chosen-root"), 0o755);

        let net = root.join("regtest").join("spv");
        create_private_dir(&net).unwrap();

        assert_eq!(
            mode(&root),
            0o755,
            "an existing user-chosen root keeps its mode"
        );
        assert_eq!(mode(&root.join("regtest")), 0o700);
        assert_eq!(mode(&net), 0o700);
    }

    #[test]
    fn leaves_an_existing_directory_untouched() {
        let tmp = private_tempdir();
        let dir = mkdir(&tmp.path().join("existing"), 0o750);
        create_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o750);
    }

    #[test]
    fn restricts_existing_owned_directories() {
        let tmp = private_tempdir();
        let root = mkdir(&tmp.path().join("root"), 0o755);
        let net = mkdir(&root.join("regtest"), 0o775);
        let backups = mkdir(&net.join("backups"), 0o775);

        create_owned_dir(&root, Path::new("regtest/backups/auto")).unwrap();
        assert_eq!(mode(&net), 0o700);
        assert_eq!(
            mode(&backups),
            0o700,
            "every owned level, not just the last"
        );
        assert_eq!(mode(&backups.join("auto")), 0o700);
        assert_eq!(mode(&root), 0o755, "the parent is not the app's");

        // Only group and other bits go: 0555 becomes 0500, not 0700.
        chmod(&net, 0o555);
        create_owned_dir(&root, Path::new("regtest")).unwrap();
        assert_eq!(mode(&net), 0o500);
        chmod(&net, 0o700);
    }

    #[test]
    fn a_symlink_at_or_above_an_owned_directory_changes_nothing_outside() {
        let tmp = private_tempdir();
        let root = mkdir(&tmp.path().join("root"), 0o700);
        let outside = mkdir(&tmp.path().join("outside"), 0o775);
        let outside_backups = mkdir(&outside.join("backups"), 0o775);
        symlink(&outside, root.join("regtest")).unwrap();

        // The symlink is the owned path itself.
        create_owned_dir(&root, Path::new("regtest")).unwrap();
        assert_eq!(mode(&outside), 0o775);

        // The symlink is an intermediate owned component.
        create_owned_dir(&root, Path::new("regtest/backups/auto")).unwrap();
        assert_eq!(mode(&outside), 0o775);
        assert_eq!(mode(&outside_backups), 0o775);
        assert_eq!(
            mode(&outside_backups.join("auto")),
            0o700,
            "created, as mkdir -p would"
        );

        create_owned_file(&root, Path::new("regtest/app.sqlite")).unwrap();
        assert_eq!(
            mode(&outside.join("app.sqlite")),
            0o600,
            "created owner-only"
        );
        chmod(&outside.join("app.sqlite"), 0o664);
        create_owned_file(&root, Path::new("regtest/app.sqlite")).unwrap();
        assert_eq!(mode(&outside.join("app.sqlite")), 0o664);
    }

    #[test]
    fn a_symlink_in_the_chosen_part_is_followed() {
        let tmp = private_tempdir();
        let real = mkdir(&tmp.path().join("real"), 0o700);
        let net = mkdir(&real.join("regtest"), 0o775);
        symlink(&real, tmp.path().join("link")).unwrap();
        create_owned_dir(&tmp.path().join("link"), Path::new("regtest")).unwrap();
        assert_eq!(mode(&net), 0o700);

        // A relative target with `..`, as `ln -s ../real` makes.
        let sub = mkdir(&tmp.path().join("sub"), 0o700);
        symlink("../real", sub.join("rel")).unwrap();
        chmod(&net, 0o775);
        create_owned_dir(&sub.join("rel"), Path::new("regtest")).unwrap();
        assert_eq!(mode(&net), 0o700);
    }

    #[test]
    fn an_owned_directory_swapped_after_it_is_opened_is_the_one_changed() {
        let tmp = private_tempdir();
        // The walk reports resolved paths: /private/var/... on macOS.
        let base = tmp.path().canonicalize().unwrap();
        let root = mkdir(&base.join("root"), 0o700);
        let net = mkdir(&root.join("regtest"), 0o775);
        let outside = mkdir(&base.join("outside"), 0o775);
        let outside_backups = mkdir(&outside.join("backups"), 0o775);
        let moved = root.join("moved");
        {
            let (net, moved, outside) = (net.clone(), moved.clone(), outside.clone());
            on_open(net.clone(), move || {
                std::fs::rename(&net, &moved).unwrap();
                symlink(&outside, &net).unwrap();
            });
        }
        create_owned_dir(&root, Path::new("regtest/backups")).unwrap();

        assert_eq!(mode(&outside), 0o775, "the symlink target is not changed");
        assert_eq!(mode(&outside_backups), 0o775);
        assert_eq!(mode(&moved), 0o700, "the directory that was opened is");
        assert_eq!(
            mode(&moved.join("backups")),
            0o700,
            "the walk goes on below the opened directory"
        );
    }

    #[test]
    fn an_owned_file_swapped_after_it_is_opened_is_the_one_changed() {
        let tmp = private_tempdir();
        let base = tmp.path().canonicalize().unwrap();
        let root = mkdir(&base.join("root"), 0o700);
        let db = root.join("app.sqlite");
        std::fs::write(&db, b"kept").unwrap();
        chmod(&db, 0o664);
        let outside = base.join("outside.sqlite");
        std::fs::write(&outside, b"theirs").unwrap();
        chmod(&outside, 0o664);
        let moved = root.join("moved.sqlite");
        {
            let (db, moved, outside) = (db.clone(), moved.clone(), outside.clone());
            on_open(db.clone(), move || {
                std::fs::rename(&db, &moved).unwrap();
                symlink(&outside, &db).unwrap();
            });
        }
        create_owned_file(&root, Path::new("app.sqlite")).unwrap();
        assert_eq!(mode(&outside), 0o664);
        assert_eq!(mode(&moved), 0o600);
    }

    #[test]
    fn nothing_changes_below_a_directory_others_can_write() {
        let tmp = private_tempdir();
        let shared = mkdir(&tmp.path().join("shared"), 0o775);
        let root = mkdir(&shared.join("root"), 0o700);
        let net = mkdir(&root.join("regtest"), 0o775);
        create_owned_dir(&root, Path::new("regtest")).unwrap();
        assert_eq!(mode(&net), 0o775, "a group member could have swapped root");

        // With the sticky bit only the owner of an entry can replace it.
        chmod(&shared, 0o1777);
        create_owned_dir(&root, Path::new("regtest")).unwrap();
        assert_eq!(mode(&net), 0o700);
    }

    #[test]
    fn an_intermediate_link_through_a_writable_directory_is_refused() {
        let tmp = private_tempdir();
        let base = tmp.path().canonicalize().unwrap();
        let shared = mkdir(&base.join("shared"), 0o775);
        let safe = mkdir(&base.join("safe"), 0o700);
        let intermediate = shared.join("intermediate");
        let link = base.join("link");
        symlink(&safe, &intermediate).unwrap();
        symlink(&intermediate, &link).unwrap();
        let problem = insecure_ancestor(&link).unwrap().unwrap();
        assert_eq!(problem.dir, shared);
        assert_eq!(problem.reason, InsecureReason::GroupWritable);
    }

    #[test]
    fn an_ancestor_others_can_write_is_named() {
        let tmp = private_tempdir();
        let base = tmp.path().canonicalize().unwrap();
        let shared = mkdir(&base.join("shared"), 0o700);
        let root = mkdir(&shared.join("root"), 0o700);
        let link = base.join("link");
        symlink(&root, &link).unwrap();
        let named = |dir: &Path| {
            insecure_ancestor(dir)
                .unwrap()
                .filter(|a| a.detail.contains(&shared.display().to_string()))
        };
        assert_eq!(named(&root), None);
        chmod(&shared, 0o775);
        for dir in [&root, &link] {
            let a = named(dir).expect("a group-writable ancestor is named");
            assert_eq!(a.reason, InsecureReason::GroupWritable, "{a}");
            assert!(a.dir.ends_with("shared"), "{}", a.dir.display());
            let m = a.to_string();
            assert!(
                m.contains("group/other-writable") && m.contains("0775"),
                "{m}"
            );
        }
        for mode in [0o777, 0o757] {
            chmod(&shared, mode);
            let a = named(&root).expect("an other-writable ancestor is named");
            assert_eq!(a.reason, InsecureReason::OtherWritable, "{a}");
        }
        chmod(&shared, 0o1777);
        assert_eq!(named(&root), None, "sticky");
        assert_eq!(named(&link), None, "sticky");
        chmod(&shared, 0o700);
        chmod(&root, 0o770);
        let a = named(&link).expect("a symlink's group-writable target is named");
        assert!(a.detail.contains(&root.display().to_string()), "{a}");
        assert_eq!(
            (a.dir.as_path(), a.reason),
            (root.as_path(), InsecureReason::GroupWritable)
        );
        chmod(&root, 0o700);
    }

    /// A parent the user may search but not read, as `/home` at 0711 on
    /// some distributions, is walked through (O_PATH).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_search_only_parent_is_no_obstacle() {
        let tmp = private_tempdir();
        let home = mkdir(&tmp.path().join("home"), 0o700);
        let root = mkdir(&home.join("root"), 0o700);
        let net = mkdir(&root.join("regtest"), 0o775);
        chmod(&home, 0o311);
        let result = create_owned_dir(&root, Path::new("regtest/backups"));
        chmod(&home, 0o700);
        result.unwrap();
        assert_eq!(mode(&net), 0o700);
        assert_eq!(mode(&net.join("backups")), 0o700);
    }

    const UUID: &str = "6F1D3C2A-9B4E-4C1F-8A2D-3E5B7C9D0F11";

    /// An app container below `sealed`, a directory the app may look up
    /// names in but not open to read, as the iOS sandbox treats `/private`
    /// on a device. Unsealed on drop, so the temporary tree can go.
    struct Sealed {
        sealed: PathBuf,
        apps: PathBuf,
        container: PathBuf,
    }

    impl Sealed {
        fn new(tmp: &Path) -> Self {
            let base = tmp.canonicalize().unwrap();
            let sealed = mkdir(&base.join("private"), 0o700);
            let mut apps = sealed.clone();
            for name in ["var", "mobile", "Containers", "Data", "Application"] {
                apps = mkdir(&apps.join(name), 0o755);
            }
            let container = mkdir(&apps.join(UUID), 0o755);
            chmod(&sealed, 0o311);
            Self {
                sealed,
                apps,
                container,
            }
        }
    }

    impl Drop for Sealed {
        fn drop(&mut self) {
            chmod(&self.sealed, 0o700);
        }
    }

    /// Every path the walk opens on this thread, from now on.
    fn record_opened() -> std::rc::Rc<std::cell::RefCell<Vec<PathBuf>>> {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        unix::OPENED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |path: &Path| {
                log.borrow_mut().push(path.to_path_buf())
            }));
        });
        seen
    }

    fn euid() -> u32 {
        rustix::process::geteuid().as_raw()
    }

    #[test]
    fn the_app_container_is_found_on_a_device_and_in_the_simulator() {
        let found = |path: &str| {
            unix::container_of(Path::new(path))
                .map(|(root, rest)| (root.display().to_string(), rest.display().to_string()))
        };
        let device = format!("/private/var/mobile/Containers/Data/Application/{UUID}");
        assert_eq!(
            found(&format!(
                "{device}/Library/Application Support/org.dash.wallet.mobile"
            )),
            Some((
                device.clone(),
                "Library/Application Support/org.dash.wallet.mobile".into()
            ))
        );
        assert_eq!(found(&device), Some((device.clone(), String::new())));
        let lower = format!(
            "/var/mobile/Containers/Data/Application/{}",
            UUID.to_lowercase()
        );
        assert_eq!(
            found(&format!("{lower}/tmp")),
            Some((lower.clone(), "tmp".into()))
        );
        let sim = format!(
            "/Users/u/Library/Developer/CoreSimulator/Devices/{UUID}/data/Containers/Data/Application/{UUID}"
        );
        assert_eq!(
            found(&format!("{sim}/Library")),
            Some((sim.clone(), "Library".into()))
        );
        for no in [
            "/private/var/mobile/Containers/Data/Application".to_string(),
            "/private/var/mobile/Containers/Data/Application/not-a-uuid/Library".into(),
            format!("/private/var/containers/Bundle/Application/{UUID}/DashPay.app"),
            format!("/private/var/mobile/Containers/Data/Other/{UUID}"),
            format!("/private/var/mobile/Containers/Shared/AppGroup/{UUID}/File Provider Storage"),
            format!("/private/var/mobile/Containers/Data/PluginKitPlugin/{UUID}/Library"),
            format!("/private/var/mobile/Containers/Data/Application/{UUID}x/Library"),
            "/home/u/.local/share/org.dash.wallet".into(),
            format!("/Users/u/Library/Application Support/{UUID}"),
        ] {
            assert_eq!(found(&no), None, "{no}");
        }
    }

    #[test]
    fn a_container_walk_opens_nothing_above_the_app_container() {
        let tmp = private_tempdir();
        let fixture = Sealed::new(tmp.path());
        let container = &fixture.container;
        let data = container.join("Library/Application Support/org.dash.wallet.mobile");
        let seen = record_opened();
        unix::walk(&data, Path::new("testnet/spv"), true).unwrap();
        unix::owned_file(&data, Path::new("testnet/app.sqlite"), true).unwrap();
        let seen = seen.take();
        assert!(!seen.is_empty());
        for path in &seen {
            assert!(path.starts_with(container), "opened {}", path.display());
        }
        for dir in ["Library", "Library/Application Support"] {
            assert_eq!(mode(&container.join(dir)), 0o700, "{dir}");
        }
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&data.join("testnet/spv")), 0o700);
        assert_eq!(mode(&data.join("testnet/app.sqlite")), 0o600);
        assert_eq!(insecure_ancestor_in(&data), None);

        // From `/` the same path stops at the sealed directory, where only
        // Linux's O_PATH (or root) passes.
        if !cfg!(any(target_os = "linux", target_os = "android")) && euid() != 0 {
            let refused = unix::walk(&data, Path::new(""), false)
                .map(drop)
                .unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
            assert!(
                refused
                    .to_string()
                    .contains(&fixture.sealed.display().to_string()),
                "{refused}"
            );
        }
    }

    fn insecure_ancestor_in(dir: &Path) -> Option<InsecureAncestor> {
        unix::insecure_ancestor(dir, true).unwrap()
    }

    #[test]
    fn a_container_walk_never_leaves_the_container() {
        let tmp = private_tempdir();
        let fixture = Sealed::new(tmp.path());
        let container = &fixture.container;
        let base = tmp.path().canonicalize().unwrap();
        let outside = mkdir(&base.join("outside"), 0o775);
        let library = mkdir(&container.join("Library"), 0o700);
        let support = library.join("Application Support");
        let refused = |result: io::Result<()>| {
            let e = result.unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
            assert!(e.to_string().contains("outside the app's container"), "{e}");
        };

        // An absolute symlink out of it.
        symlink(&outside, &support).unwrap();
        refused(unix::walk(&support, Path::new("org.x"), true).map(drop));
        refused(unix::owned_file(
            &support,
            Path::new("org.x/app.sqlite"),
            true,
        ));
        refused(unix::insecure_ancestor(&support.join("org.x"), true).map(drop));
        assert!(!outside.join("org.x").exists());
        assert_eq!(mode(&outside), 0o775);

        // One in the app's own part.
        symlink(&outside, library.join("owned-out")).unwrap();
        refused(unix::walk(&library, Path::new("owned-out/x"), true).map(drop));

        // A relative one that climbs out of it.
        std::fs::remove_file(&support).unwrap();
        symlink("../..", &support).unwrap();
        refused(unix::walk(&support, Path::new("org.x"), true).map(drop));
        refused(unix::owned_file(
            &library,
            Path::new("Application Support/app.sqlite"),
            true,
        ));
        refused(unix::insecure_ancestor(&support.join("org.x"), true).map(drop));

        // The container's directory itself a symlink, to a sibling container.
        let sibling = mkdir(
            &fixture.apps.join("11111111-2222-3333-4444-555555555555"),
            0o755,
        );
        mkdir(&sibling.join("Library"), 0o700);
        let moved = fixture.apps.join("moved");
        std::fs::rename(container, &moved).unwrap();
        symlink("11111111-2222-3333-4444-555555555555", container).unwrap();
        refused(unix::walk(&container.join("Library"), Path::new("x"), true).map(drop));
        refused(unix::insecure_ancestor(&container.join("Library"), true).map(drop));
        chmod(&sibling, 0o775);
        refused(unix::insecure_ancestor(&container.join("Library"), true).map(drop));
        assert!(!sibling.join("Library/x").exists());
        std::fs::remove_file(container).unwrap();
        std::fs::rename(&moved, container).unwrap();

        // A `..` in the path itself.
        let climbing = container.join("..").join(UUID).join("Library");
        refused(unix::walk(&climbing, Path::new(""), true).map(drop));
        refused(unix::insecure_ancestor(&climbing, true).map(drop));

        // An absolute one that stays in it is followed there, from the
        // container's own directory.
        std::fs::remove_file(&support).unwrap();
        let real = mkdir(&container.join("Real"), 0o700);
        symlink(&real, &support).unwrap();
        unix::walk(&support, Path::new("org.x"), true).unwrap();
        assert_eq!(mode(&real.join("org.x")), 0o700);
        assert_eq!(insecure_ancestor_in(&support.join("org.x")), None);
        let mut names: Vec<_> = std::fs::read_dir(container)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["Library", "Real"],
            "nothing made from the target's /"
        );
        assert!(!outside.join("x").exists());
    }

    #[test]
    fn inside_the_container_the_ancestor_checks_still_hold() {
        let tmp = private_tempdir();
        let fixture = Sealed::new(tmp.path());
        let container = &fixture.container;
        let library = mkdir(&container.join("Library"), 0o700);
        let support = mkdir(&library.join("Application Support"), 0o700);
        let data = mkdir(&support.join("org.x"), 0o775);

        // Above the container nothing is the app's: a group-writable
        // directory there is named from `/`, not from the container.
        chmod(&fixture.apps, 0o775);
        let above = unix::insecure_ancestor(&support, false).unwrap().unwrap();
        assert_eq!(above.dir, fixture.apps);
        assert_eq!(insecure_ancestor_in(&support), None);
        chmod(&fixture.apps, 0o755);

        // The container itself is checked, as `/` is.
        chmod(container, 0o775);
        let named = insecure_ancestor_in(&support).expect("a group-writable container");
        assert_eq!(named.dir, *container);
        chmod(container, 0o755);

        // In it, a group-writable parent is named, and nothing below it changes.
        chmod(&library, 0o775);
        let named = insecure_ancestor_in(&support).expect("a group-writable Library");
        assert_eq!(
            (named.dir.as_path(), named.reason),
            (library.as_path(), InsecureReason::GroupWritable)
        );
        unix::walk(&support, Path::new("org.x"), true).unwrap();
        assert_eq!(
            mode(&data),
            0o775,
            "another app's group could have swapped it"
        );
        chmod(&library, 0o700);
        unix::walk(&support, Path::new("org.x"), true).unwrap();
        assert_eq!(mode(&data), 0o700);

        // A symlink in the app's part is followed, and nothing at or below it
        // changes, as from `/`.
        let elsewhere = mkdir(&container.join("Elsewhere"), 0o755);
        symlink("../../Elsewhere", support.join("linked")).unwrap();
        unix::walk(&support, Path::new("linked/testnet"), true).unwrap();
        assert_eq!(mode(&elsewhere), 0o755);
        assert_eq!(
            mode(&elsewhere.join("testnet")),
            0o700,
            "created, as mkdir -p would"
        );
    }

    #[test]
    fn creates_and_restricts_an_owned_file() {
        let tmp = private_tempdir();
        let db = tmp.path().join("app.sqlite");
        create_owned_file(tmp.path(), Path::new("app.sqlite")).unwrap();
        assert_eq!(mode(&db), 0o600);

        std::fs::write(&db, b"kept").unwrap();
        chmod(&db, 0o664);
        create_owned_file(tmp.path(), Path::new("app.sqlite")).unwrap();
        assert_eq!(mode(&db), 0o600);
        assert_eq!(
            std::fs::read(&db).unwrap(),
            b"kept",
            "contents are left alone"
        );

        // A second hard link would change elsewhere too.
        chmod(&db, 0o664);
        std::fs::hard_link(&db, tmp.path().join("other")).unwrap();
        create_owned_file(tmp.path(), Path::new("app.sqlite")).unwrap();
        assert_eq!(mode(&db), 0o664);
    }

    #[test]
    fn a_sole_file_is_one_regular_file_reached_without_a_final_symlink() {
        let tmp = private_tempdir();
        let file = tmp.path().join("app.sqlite.lock");
        open_sole_file(&file).unwrap();
        assert_eq!(mode(&file), 0o600);
        std::fs::write(&file, b"kept").unwrap();
        open_sole_file(&file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"kept");

        // Through a directory symlink: the same file.
        symlink(tmp.path(), tmp.path().join("alias")).unwrap();
        open_sole_file(&tmp.path().join("alias/app.sqlite.lock")).unwrap();

        let link = tmp.path().join("link");
        symlink(&file, &link).unwrap();
        let refused = open_sole_file(&link).unwrap_err().to_string();
        assert!(refused.contains("symbolic link"), "{refused}");
        let dangling = tmp.path().join("dangling");
        symlink(tmp.path().join("missing"), &dangling).unwrap();
        assert!(open_sole_file(&dangling).is_err());
        assert!(!tmp.path().join("missing").exists());

        std::fs::hard_link(&file, tmp.path().join("second")).unwrap();
        let refused = open_sole_file(&file).unwrap_err().to_string();
        assert!(refused.contains("2 hard links"), "{refused}");

        mkdir(&tmp.path().join("dir"), 0o700);
        assert!(open_sole_file(&tmp.path().join("dir")).is_err());
        let fifo = tmp.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let refused = open_sole_file(&fifo).unwrap_err().to_string();
        assert!(refused.contains("is not a regular file"), "{refused}");
    }

    #[test]
    fn an_owner_only_file_has_no_group_or_other_access() {
        let tmp = private_tempdir();
        let file = tmp.path().join("passphrase");
        std::fs::write(&file, b"secret\n").unwrap();
        chmod(&file, 0o600);
        open_owner_only(&file).unwrap();
        chmod(&file, 0o400);
        open_owner_only(&file).unwrap();

        for open in [0o644, 0o640, 0o604, 0o620, 0o602] {
            chmod(&file, open);
            let e = open_owner_only(&file).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{open:o}: {e}");
            assert!(e.to_string().contains(&format!("mode {open:o}")), "{e}");
        }
        chmod(&file, 0o600);

        let link = tmp.path().join("link");
        symlink(&file, &link).unwrap();
        let refused = open_owner_only(&link).unwrap_err().to_string();
        assert!(refused.contains("symbolic link"), "{refused}");
        // Only the final component: a parent directory symlink is followed,
        // and the file it reaches is checked like any other.
        symlink(tmp.path(), tmp.path().join("alias")).unwrap();
        open_owner_only(&tmp.path().join("alias/passphrase")).unwrap();
        chmod(&file, 0o640);
        assert!(open_owner_only(&tmp.path().join("alias/passphrase")).is_err());
        chmod(&file, 0o600);

        mkdir(&tmp.path().join("dir"), 0o700);
        let refused = open_owner_only(&tmp.path().join("dir"))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("is not a regular file"), "{refused}");
        let fifo = tmp.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        chmod(&fifo, 0o600);
        let refused = open_owner_only(&fifo).unwrap_err().to_string();
        assert!(refused.contains("is not a regular file"), "{refused}");

        let missing = open_owner_only(&tmp.path().join("missing")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn checking_a_private_database_file_preserves_process_record_locks() {
        use rustix::fs::{FlockOperation, fcntl_lock};
        use rustix::io::Errno;
        use std::fs::OpenOptions;
        use std::process::Command;

        const CHILD_FILE: &str = "DW_FS_RECORD_LOCK_TEST_FILE";
        let open = |path: &Path| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .unwrap()
        };
        let try_lock =
            |file: &std::fs::File| fcntl_lock(file, FlockOperation::NonBlockingLockExclusive);
        if let Some(path) = std::env::var_os(CHILD_FILE) {
            let result = try_lock(&open(Path::new(&path)));
            assert!(
                matches!(result, Err(Errno::AGAIN | Errno::ACCESS)),
                "{result:?}"
            );
            return;
        }

        let tmp = private_tempdir();
        let base = tmp.path().canonicalize().unwrap();
        for name in ["app.sqlite", "dispatch.sqlite"] {
            let name = Path::new(name);
            create_owned_file(&base, name).unwrap();
            let path = base.join(name);
            let file = open(&path);
            try_lock(&file).unwrap();
            create_owned_file(&base, name).unwrap();

            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::checking_a_private_database_file_preserves_process_record_locks",
                    "--nocapture",
                ])
                .env(CHILD_FILE, &path)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{name:?}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }

    #[test]
    fn rejects_what_is_not_a_directory_or_a_plain_path() {
        let tmp = private_tempdir();
        let file = tmp.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(create_private_dir(&file).is_err());
        assert!(create_private_dir(&file.join("below")).is_err());
        assert!(create_owned_dir(tmp.path(), Path::new("file")).is_err());
        assert!(create_owned_file(tmp.path(), Path::new("file/x")).is_err());
        assert!(create_owned_dir(tmp.path(), Path::new("../escape")).is_err());
        assert!(create_owned_dir(tmp.path(), Path::new("/abs")).is_err());
        mkdir(&tmp.path().join("dir"), 0o700);
        assert!(create_owned_file(tmp.path(), Path::new("dir")).is_err());
    }
}
