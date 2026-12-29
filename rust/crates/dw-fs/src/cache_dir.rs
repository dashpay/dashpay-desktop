//! Descriptor-bound owner-only cache directory operations.
//!
//! On Unix, every open, write, publish, list, and unlink runs through an open
//! `O_DIRECTORY | O_NOFOLLOW` descriptor (`openat`, `mkdirat`, `renameat_with`,
//! `linkat`, `unlinkat`, `statat`, `Dir::read_from`), so a symlink swapped into
//! the path after verification is never followed. Non-Unix platforms return
//! `io::ErrorKind::Unsupported` so callers fall back cleanly to in-memory
//! caching without pathname-race or ACL gaps.

use std::io;
use std::path::Path;
use std::time::SystemTime;

/// Refuses a `name` that is not one plain entry of a folder.
pub(crate) fn check_leaf(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not the name of an entry",
        ));
    }
    let mut components = Path::new(name).components();
    if !matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not the name of an entry",
        ));
    }
    Ok(())
}

fn check_names(tmp_name: &str, final_name: &str) -> io::Result<()> {
    check_leaf(tmp_name)?;
    check_leaf(final_name)?;
    if tmp_name == final_name {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "staging and final names must differ",
        ));
    }
    Ok(())
}

/// Why [`PrivateCacheDir::open`] or [`PrivateCacheDir::read_file_checked`]
/// refused the entry itself.
#[derive(Debug)]
struct InvalidEntry(&'static str);

impl std::fmt::Display for InvalidEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for InvalidEntry {}

#[cfg(unix)]
fn invalid_entry(kind: io::ErrorKind, why: &'static str) -> io::Error {
    io::Error::new(kind, InvalidEntry(why))
}

/// Whether a [`PrivateCacheDir::open`] or
/// [`PrivateCacheDir::read_file_checked`] error refused the entry itself
/// rather than failing to reach it: a link, a file that is not a sole
/// owner-only regular file, or a folder that is not an owner-only directory.
pub fn is_invalid_entry(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<InvalidEntry>())
}

/// Stable identity of a verified regular file inside [`PrivateCacheDir`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CacheEntryId {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

/// Result of reading a verified owner-only, sole-linked regular file.
pub enum CacheRead {
    /// The file contents (non-empty and within `max_bytes`) and its identity.
    Hit(Vec<u8>, CacheEntryId),
    /// The file passed ownership/link checks but was empty or exceeded `max_bytes`.
    InvalidSize(CacheEntryId),
}

/// How [`PrivateCacheDir::replace_file`] or [`PrivateCacheDir::remove_file`]
/// left the entry when it returned `Ok`.
#[must_use]
#[derive(Debug)]
pub enum Replaced {
    /// The new contents are published and the directory is synced.
    Durable,
    /// The new contents are already published under `final_name`, but syncing
    /// the directory failed, so the rename may not survive a crash.
    Unsynced(io::Error),
}

impl Replaced {
    /// `Ok` only when the replacement is durable.
    pub fn durable(self) -> io::Result<()> {
        match self {
            Self::Durable => Ok(()),
            Self::Unsynced(e) => Err(e),
        }
    }
}

/// An owner-only local cache directory bound to a verified directory handle.
pub struct PrivateCacheDir {
    #[cfg(unix)]
    fd: std::os::fd::OwnedFd,
}

impl PrivateCacheDir {
    /// Opens an existing owner-only cache directory (or creates the leaf
    /// directory with mode `0700` when `create` is true, syncing its parent
    /// so the new entry survives a crash, and removing it again when that
    /// sync fails) without following a symlink at the leaf or accepting an
    /// insecure ancestor. A directory another caller created is taken as it
    /// is: callers that create the same directory concurrently must
    /// serialize their opens.
    pub fn open(dir: &Path, create: bool) -> io::Result<Self> {
        #[cfg(unix)]
        return unix_impl::open(dir, create);
        #[cfg(not(unix))]
        {
            let _ = (dir, create);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Reads an owner-only regular file (single hard link, not a symlink)
    /// directly inside this directory, capped at `max_bytes`, returning
    /// [`CacheRead::InvalidSize`] if the verified regular entry is empty or
    /// oversized so callers can repair only that exact entry.
    pub fn read_file_checked(&self, name: &str, max_bytes: u64) -> io::Result<CacheRead> {
        check_leaf(name)?;
        #[cfg(unix)]
        return unix_impl::read_file_checked(&self.fd, name, max_bytes);
        #[cfg(not(unix))]
        {
            let _ = (name, max_bytes);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Exclusively creates `tmp_name`, writes `bytes`, and atomically publishes
    /// it to `final_name` without overwriting an existing entry. If publishing
    /// fails, removes only the `tmp_name` created by this call inside this
    /// directory.
    pub fn write_new_exclusive(
        &self,
        tmp_name: &str,
        final_name: &str,
        bytes: &[u8],
    ) -> io::Result<()> {
        check_names(tmp_name, final_name)?;
        #[cfg(unix)]
        return unix_impl::write_new_exclusive(&self.fd, tmp_name, final_name, bytes);
        #[cfg(not(unix))]
        {
            let _ = (tmp_name, final_name, bytes);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Exclusively creates `tmp_name`, writes and syncs `bytes`, then renames
    /// it over `final_name`, replacing whatever entry has that name (a symlink
    /// there is replaced, never followed). If a step before the rename fails,
    /// removes only the `tmp_name` created by this call and returns `Err`; if
    /// only the directory sync after it fails, returns [`Replaced::Unsynced`].
    pub fn replace_file(
        &self,
        tmp_name: &str,
        final_name: &str,
        bytes: &[u8],
    ) -> io::Result<Replaced> {
        check_names(tmp_name, final_name)?;
        #[cfg(unix)]
        return unix_impl::replace_file(&self.fd, tmp_name, final_name, bytes);
        #[cfg(not(unix))]
        {
            let _ = (tmp_name, final_name, bytes);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Lists regular, sole-linked, owner-owned files directly inside this
    /// directory along with their modification times.
    pub fn list_regular_files(&self) -> io::Result<Vec<(String, SystemTime)>> {
        #[cfg(unix)]
        return unix_impl::list_regular_files(&self.fd);
        #[cfg(not(unix))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "descriptor-bound private cache directory is unsupported on this platform",
        ))
    }

    /// Unlinks a regular, sole-linked file directly inside this directory.
    pub fn unlink_regular(&self, name: &str) -> io::Result<()> {
        check_leaf(name)?;
        #[cfg(unix)]
        return unix_impl::unlink_regular(&self.fd, name, None);
        #[cfg(not(unix))]
        {
            let _ = name;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Unlinks a regular, sole-linked file directly inside this directory, if
    /// one is there, then syncs the directory; [`Replaced::Unsynced`] when
    /// only that sync failed.
    pub fn remove_file(&self, name: &str) -> io::Result<Replaced> {
        check_leaf(name)?;
        #[cfg(unix)]
        return unix_impl::remove_file(&self.fd, name);
        #[cfg(not(unix))]
        {
            let _ = name;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Unlinks whatever non-directory entry has `name` directly inside this
    /// directory (a symlink there is removed, never followed).
    pub fn remove_entry(&self, name: &str) -> io::Result<()> {
        check_leaf(name)?;
        #[cfg(unix)]
        return rustix::fs::unlinkat(&self.fd, name, rustix::fs::AtFlags::empty())
            .map_err(io::Error::from);
        #[cfg(not(unix))]
        {
            let _ = name;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }

    /// Unlinks a regular, sole-linked file directly inside this directory only
    /// if its identity still matches `expected`.
    pub fn unlink_if_matches(&self, name: &str, expected: CacheEntryId) -> io::Result<()> {
        check_leaf(name)?;
        #[cfg(unix)]
        return unix_impl::unlink_regular(&self.fd, name, Some(expected));
        #[cfg(not(unix))]
        {
            let _ = (name, expected);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor-bound private cache directory is unsupported on this platform",
            ))
        }
    }
}

#[cfg(unix)]
mod unix_impl {
    use std::ffi::OsStr;
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Component, Path};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use rustix::fs::{
        AtFlags, Dir, FileType, Mode, OFlags, Stat, fstat, linkat, mkdirat, openat, statat,
        unlinkat,
    };
    use rustix::io::Errno;

    use super::{CacheEntryId, CacheRead, PrivateCacheDir, Replaced};

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn mode_0700() -> Mode {
        Mode::RUSR | Mode::WUSR | Mode::XUSR
    }

    fn mode_0600() -> Mode {
        Mode::RUSR | Mode::WUSR
    }

    fn verify_dir_stat(stat: &Stat) -> io::Result<()> {
        let euid = rustix::process::geteuid().as_raw();
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
            return Err(super::invalid_entry(
                io::ErrorKind::NotADirectory,
                "not a directory",
            ));
        }
        if stat.st_uid != euid {
            return Err(super::invalid_entry(
                io::ErrorKind::PermissionDenied,
                "directory owned by another user",
            ));
        }
        #[allow(clippy::unnecessary_cast)]
        let mode = stat.st_mode as u32;
        if mode & 0o077 != 0 {
            return Err(super::invalid_entry(
                io::ErrorKind::PermissionDenied,
                "directory permissions too open",
            ));
        }
        Ok(())
    }

    fn mtime_of(stat: &Stat) -> SystemTime {
        if stat.st_mtime >= 0 {
            UNIX_EPOCH + Duration::from_secs(stat.st_mtime as u64)
        } else {
            UNIX_EPOCH
        }
    }

    pub(super) fn open(dir: &Path, create: bool) -> io::Result<PrivateCacheDir> {
        let parent = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let leaf = match dir.components().next_back() {
            Some(Component::Normal(name)) => name,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cache dir must end with a normal directory name",
                ));
            }
        };
        if crate::insecure_ancestor(parent)?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cache parent has an insecure ancestor",
            ));
        }
        let parent_fd = rustix::fs::open(parent, DIR_FLAGS, Mode::empty())?;
        let fd = match openat(&parent_fd, leaf, DIR_FLAGS, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) if create => {
                match mkdirat(&parent_fd, leaf, mode_0700()) {
                    Ok(()) => {
                        if let Err(e) = sync_dir(&parent_fd) {
                            let _ = unlinkat(&parent_fd, leaf, AtFlags::REMOVEDIR);
                            return Err(e);
                        }
                    }
                    Err(Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
                openat(&parent_fd, leaf, DIR_FLAGS, Mode::empty())?
            }
            Err(Errno::LOOP | Errno::NOTDIR) => {
                return Err(super::invalid_entry(
                    io::ErrorKind::NotADirectory,
                    "cache dir is not a directory",
                ));
            }
            Err(e) => return Err(e.into()),
        };
        let stat = fstat(&fd)?;
        verify_dir_stat(&stat)?;
        Ok(PrivateCacheDir { fd })
    }

    pub(super) fn read_file_checked(
        dir_fd: &OwnedFd,
        name: &str,
        max_bytes: u64,
    ) -> io::Result<CacheRead> {
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let fd = match openat(dir_fd, name, flags, Mode::empty()) {
            Err(Errno::LOOP) => {
                return Err(super::invalid_entry(
                    io::ErrorKind::PermissionDenied,
                    "cache entry is a link",
                ));
            }
            Err(Errno::ACCESS) => {
                return Err(super::invalid_entry(
                    io::ErrorKind::PermissionDenied,
                    "cache entry is not readable by its owner",
                ));
            }
            fd => fd?,
        };
        let file = std::fs::File::from(fd);
        let meta = file.metadata()?;
        let euid = rustix::process::geteuid().as_raw();
        if crate::not_sole(&meta).is_some() || meta.uid() != euid || meta.mode() & 0o077 != 0 {
            return Err(super::invalid_entry(
                io::ErrorKind::PermissionDenied,
                "invalid owner-only cache file",
            ));
        }
        let id = CacheEntryId {
            dev: meta.dev(),
            ino: meta.ino(),
        };
        if meta.len() == 0 || meta.len() > max_bytes {
            return Ok(CacheRead::InvalidSize(id));
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > max_bytes {
            return Ok(CacheRead::InvalidSize(id));
        }
        Ok(CacheRead::Hit(bytes, id))
    }

    fn publish_noreplace(dir_fd: &OwnedFd, tmp_name: &str, final_name: &str) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        {
            use rustix::fs::{RenameFlags, renameat_with};
            let unsupported = [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP];
            match renameat_with(dir_fd, tmp_name, dir_fd, final_name, RenameFlags::NOREPLACE) {
                Ok(()) => return Ok(()),
                Err(e) if !unsupported.contains(&e) => return Err(e.into()),
                Err(_) => {}
            }
        }
        linkat(dir_fd, tmp_name, dir_fd, final_name, AtFlags::empty())?;
        if let Err(e) = unlinkat(dir_fd, tmp_name, AtFlags::empty()) {
            let _ = unlinkat(dir_fd, final_name, AtFlags::empty());
            return Err(e.into());
        }
        Ok(())
    }

    pub(super) fn write_new_exclusive(
        dir_fd: &OwnedFd,
        tmp_name: &str,
        final_name: &str,
        bytes: &[u8],
    ) -> io::Result<()> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(dir_fd, tmp_name, flags, mode_0600())?;
        let mut file = std::fs::File::from(fd);
        let write_res = file.write_all(bytes).and_then(|()| file.flush());
        drop(file);
        if let Err(e) = write_res {
            let _ = unlinkat(dir_fd, tmp_name, AtFlags::empty());
            return Err(e);
        }
        if let Err(e) = publish_noreplace(dir_fd, tmp_name, final_name) {
            let _ = unlinkat(dir_fd, tmp_name, AtFlags::empty());
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn replace_file(
        dir_fd: &OwnedFd,
        tmp_name: &str,
        final_name: &str,
        bytes: &[u8],
    ) -> io::Result<Replaced> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(dir_fd, tmp_name, flags, mode_0600())?;
        let mut file = std::fs::File::from(fd);
        let write_res = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let published = write_res.and_then(|()| {
            rustix::fs::renameat(dir_fd, tmp_name, dir_fd, final_name).map_err(io::Error::from)
        });
        if let Err(e) = published {
            let _ = unlinkat(dir_fd, tmp_name, AtFlags::empty());
            return Err(e);
        }
        Ok(match sync_dir(dir_fd) {
            Ok(()) => Replaced::Durable,
            Err(e) => Replaced::Unsynced(e),
        })
    }

    pub(super) fn remove_file(dir_fd: &OwnedFd, name: &str) -> io::Result<Replaced> {
        match unlink_regular(dir_fd, name, None) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(match sync_dir(dir_fd) {
            Ok(()) => Replaced::Durable,
            Err(e) => Replaced::Unsynced(e),
        })
    }

    #[cfg(test)]
    thread_local! {
        /// Makes the directory sync after a rename fail on this thread.
        pub(super) static FAIL_DIR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn sync_dir(dir_fd: &OwnedFd) -> io::Result<()> {
        #[cfg(test)]
        if FAIL_DIR_SYNC.get() {
            return Err(io::Error::other("injected directory sync failure"));
        }
        rustix::fs::fsync(dir_fd).map_err(io::Error::from)
    }

    pub(super) fn list_regular_files(dir_fd: &OwnedFd) -> io::Result<Vec<(String, SystemTime)>> {
        let dup = openat(dir_fd, ".", DIR_FLAGS, Mode::empty())?;
        let dir = Dir::read_from(dup)?;
        let euid = rustix::process::geteuid().as_raw();
        let mut out = Vec::new();
        for entry in dir {
            let Ok(entry) = entry else { continue };
            let raw = entry.file_name().to_bytes();
            if raw == b"." || raw == b".." {
                continue;
            }
            let Ok(name) = std::str::from_utf8(raw) else {
                continue;
            };
            let Ok(stat) = statat(dir_fd, OsStr::from_bytes(raw), AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_nlink == 1
                && stat.st_uid == euid
            {
                out.push((name.to_owned(), mtime_of(&stat)));
            }
        }
        Ok(out)
    }

    pub(super) fn unlink_regular(
        dir_fd: &OwnedFd,
        name: &str,
        expected: Option<CacheEntryId>,
    ) -> io::Result<()> {
        let euid = rustix::process::geteuid().as_raw();
        let stat = statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || stat.st_nlink != 1
            || stat.st_uid != euid
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "not a sole regular file owned by current user",
            ));
        }
        if let Some(id) = expected {
            #[allow(clippy::unnecessary_cast)]
            let dev = stat.st_dev as u64;
            #[allow(clippy::unnecessary_cast)]
            let ino = stat.st_ino as u64;
            if dev != id.dev || ino != id.ino {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "cache entry was replaced",
                ));
            }
        }
        unlinkat(dir_fd, name, AtFlags::empty())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_names_must_be_one_plain_component() {
        for bad in ["", ".", "..", "a/b", "/a", "a\\b", "c:a", "a\0b"] {
            let err = check_leaf(bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        for good in ["logo-0a1b.png", "logo-tmp.1", "..png"] {
            check_leaf(good).unwrap();
        }
    }

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::path::{Path, PathBuf};

        use super::super::*;

        const MAX: u64 = 64;

        fn chmod(path: &Path, mode: u32) {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }

        fn mode(path: &Path) -> u32 {
            std::fs::symlink_metadata(path)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        }

        fn cache(tmp: &Path) -> (PathBuf, PrivateCacheDir) {
            let dir = tmp.join("cache");
            let cache = PrivateCacheDir::open(&dir, true).unwrap();
            (dir, cache)
        }

        fn names(cache: &PrivateCacheDir) -> Vec<String> {
            let mut names: Vec<_> = cache
                .list_regular_files()
                .unwrap()
                .into_iter()
                .map(|(n, _)| n)
                .collect();
            names.sort();
            names
        }

        #[test]
        fn a_created_directory_is_owner_only_and_a_missing_one_is_not_created_unasked() {
            let tmp = dw_testutil::private_tempdir();
            let dir = tmp.path().join("cache");
            let err = PrivateCacheDir::open(&dir, false).err().unwrap();
            assert_eq!(err.kind(), io::ErrorKind::NotFound, "{err}");
            assert!(!dir.exists());
            PrivateCacheDir::open(&dir, true).unwrap();
            assert_eq!(mode(&dir), 0o700);
            PrivateCacheDir::open(&dir, false).unwrap();
        }

        #[test]
        fn a_group_or_world_accessible_directory_is_refused() {
            let tmp = dw_testutil::private_tempdir();
            let dir = tmp.path().join("cache");
            std::fs::create_dir(&dir).unwrap();
            for open in [0o770, 0o750, 0o707, 0o701] {
                chmod(&dir, open);
                for create in [false, true] {
                    let err = PrivateCacheDir::open(&dir, create).err().unwrap();
                    assert_eq!(
                        err.kind(),
                        io::ErrorKind::PermissionDenied,
                        "{open:o}: {err}"
                    );
                }
                assert_eq!(mode(&dir), open, "the directory is left as it was");
            }
        }

        #[test]
        fn a_directory_under_a_group_writable_parent_is_refused() {
            let tmp = dw_testutil::private_tempdir();
            let parent = tmp.path().join("shared");
            std::fs::create_dir(&parent).unwrap();
            chmod(&parent, 0o770);
            let err = PrivateCacheDir::open(&parent.join("cache"), true)
                .err()
                .unwrap();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
            assert!(!parent.join("cache").exists());
        }

        #[test]
        fn a_symlink_or_file_in_place_of_the_directory_is_refused() {
            let tmp = dw_testutil::private_tempdir();
            let real = tmp.path().join("real");
            std::fs::create_dir(&real).unwrap();
            chmod(&real, 0o700);
            let link = tmp.path().join("cache");
            symlink(&real, &link).unwrap();
            assert!(PrivateCacheDir::open(&link, true).is_err());
            let file = tmp.path().join("file");
            std::fs::write(&file, b"x").unwrap();
            assert!(PrivateCacheDir::open(&file, true).is_err());
        }

        #[test]
        fn a_replaced_entry_reads_back_and_a_symlink_in_its_place_is_not_followed() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .replace_file("tmp", "state", b"one")
                .unwrap()
                .durable()
                .unwrap();
            cache
                .replace_file("tmp", "state", b"two")
                .unwrap()
                .durable()
                .unwrap();
            assert!(matches!(
                cache.read_file_checked("state", MAX).unwrap(),
                CacheRead::Hit(bytes, _) if bytes == b"two"
            ));
            assert_eq!(mode(&dir.join("state")), 0o600);
            assert!(!dir.join("tmp").exists());

            let outside = tmp.path().join("outside");
            std::fs::write(&outside, b"not ours").unwrap();
            std::fs::remove_file(dir.join("state")).unwrap();
            symlink(&outside, dir.join("state")).unwrap();
            cache
                .replace_file("tmp", "state", b"three")
                .unwrap()
                .durable()
                .unwrap();
            assert_eq!(std::fs::read(&outside).unwrap(), b"not ours");
            assert!(
                !std::fs::symlink_metadata(dir.join("state"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }

        #[test]
        fn a_failed_directory_sync_after_the_rename_reports_the_entry_as_published() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .replace_file("tmp", "state", b"one")
                .unwrap()
                .durable()
                .unwrap();

            unix_impl::FAIL_DIR_SYNC.set(true);
            let replaced = cache.replace_file("tmp", "state", b"two");
            unix_impl::FAIL_DIR_SYNC.set(false);
            assert!(
                matches!(replaced, Ok(Replaced::Unsynced(_))),
                "{replaced:?}"
            );
            assert_eq!(std::fs::read(dir.join("state")).unwrap(), b"two");
            assert!(!dir.join("tmp").exists());

            std::fs::write(dir.join("tmp"), b"in the way").unwrap();
            assert!(cache.replace_file("tmp", "state", b"three").is_err());
            assert_eq!(std::fs::read(dir.join("state")).unwrap(), b"two");
        }

        #[test]
        fn a_created_directory_is_kept_only_once_its_entry_is_synced() {
            let tmp = dw_testutil::private_tempdir();
            let dir = tmp.path().join("cache");
            unix_impl::FAIL_DIR_SYNC.set(true);
            let opened = PrivateCacheDir::open(&dir, true);
            unix_impl::FAIL_DIR_SYNC.set(false);
            assert!(opened.is_err());
            assert!(!dir.exists());
            assert!(PrivateCacheDir::open(&dir, true).is_ok());
            assert!(dir.is_dir());
        }

        #[test]
        fn a_staging_name_equal_to_the_final_name_is_refused() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            let err = cache.replace_file("state", "state", b"one").unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{err}");
            let err = cache
                .write_new_exclusive("state", "state", b"one")
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{err}");
            assert!(!dir.join("state").exists());
        }

        #[test]
        fn removing_a_file_syncs_the_directory_even_when_it_is_already_gone() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .replace_file("tmp", "state", b"one")
                .unwrap()
                .durable()
                .unwrap();

            unix_impl::FAIL_DIR_SYNC.set(true);
            let removed = cache.remove_file("state");
            let absent = cache.remove_file("state");
            unix_impl::FAIL_DIR_SYNC.set(false);
            assert!(matches!(removed, Ok(Replaced::Unsynced(_))), "{removed:?}");
            assert!(matches!(absent, Ok(Replaced::Unsynced(_))), "{absent:?}");
            assert!(!dir.join("state").exists());
            assert!(matches!(cache.remove_file("state"), Ok(Replaced::Durable)));

            std::fs::write(tmp.path().join("other"), b"x").unwrap();
            std::fs::hard_link(tmp.path().join("other"), dir.join("linked")).unwrap();
            assert!(cache.remove_file("linked").is_err());
            assert!(dir.join("linked").exists());
        }

        #[test]
        fn removing_an_entry_unlinks_a_symlink_without_following_it() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            let outside = tmp.path().join("outside");
            std::fs::write(&outside, b"not ours").unwrap();
            symlink(&outside, dir.join("state")).unwrap();
            cache.remove_entry("state").unwrap();
            assert!(std::fs::symlink_metadata(dir.join("state")).is_err());
            assert_eq!(std::fs::read(&outside).unwrap(), b"not ours");

            std::fs::create_dir(dir.join("sub")).unwrap();
            assert!(cache.remove_entry("sub").is_err());
            assert!(dir.join("sub").is_dir());
            assert_eq!(
                cache.remove_entry("state").unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
        }

        #[test]
        fn a_directory_swapped_for_a_symlink_after_opening_keeps_its_operations_inside() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            let moved = tmp.path().join("moved");
            std::fs::rename(&dir, &moved).unwrap();
            let elsewhere = tmp.path().join("elsewhere");
            std::fs::create_dir(&elsewhere).unwrap();
            symlink(&elsewhere, &dir).unwrap();

            cache
                .replace_file("tmp", "state", b"bound")
                .unwrap()
                .durable()
                .unwrap();
            assert_eq!(std::fs::read(moved.join("state")).unwrap(), b"bound");
            assert!(!elsewhere.join("state").exists());
            cache.unlink_regular("state").unwrap();
            assert!(!moved.join("state").exists());
        }

        #[test]
        fn a_published_entry_reads_back_and_lists() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .write_new_exclusive("tmp", "logo.png", b"png")
                .unwrap();
            assert!(!dir.join("tmp").exists());
            assert_eq!(mode(&dir.join("logo.png")), 0o600);
            let CacheRead::Hit(bytes, _) = cache.read_file_checked("logo.png", MAX).unwrap() else {
                panic!("expected a hit");
            };
            assert_eq!(bytes, b"png");
            assert_eq!(names(&cache), ["logo.png"]);
        }

        #[test]
        fn publishing_never_replaces_an_existing_entry_and_drops_its_temporary_file() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .write_new_exclusive("tmp-1", "logo.png", b"old")
                .unwrap();
            let err = cache
                .write_new_exclusive("tmp-2", "logo.png", b"new")
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "{err}");
            assert_eq!(std::fs::read(dir.join("logo.png")).unwrap(), b"old");
            assert!(!dir.join("tmp-2").exists());
            std::fs::write(dir.join("tmp-3"), b"stale").unwrap();
            let err = cache
                .write_new_exclusive("tmp-3", "other.png", b"new")
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "{err}");
            assert_eq!(
                std::fs::read(dir.join("tmp-3")).unwrap(),
                b"stale",
                "an existing temporary file is not reused"
            );
            assert!(!dir.join("other.png").exists());
        }

        #[test]
        fn a_hard_linked_entry_is_not_read_listed_or_removed() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .write_new_exclusive("tmp", "logo.png", b"png")
                .unwrap();
            let outside = tmp.path().join("outside");
            std::fs::hard_link(dir.join("logo.png"), &outside).unwrap();
            let err = cache.read_file_checked("logo.png", MAX).err().unwrap();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
            assert!(names(&cache).is_empty());
            let err = cache.unlink_regular("logo.png").unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
            assert!(dir.join("logo.png").exists());
            assert_eq!(std::fs::read(&outside).unwrap(), b"png");
        }

        #[test]
        fn only_an_owner_only_regular_file_is_read() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache
                .write_new_exclusive("tmp", "logo.png", b"png")
                .unwrap();
            chmod(&dir.join("logo.png"), 0o640);
            let err = cache.read_file_checked("logo.png", MAX).err().unwrap();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
            assert!(is_invalid_entry(&err));
            symlink(dir.join("logo.png"), dir.join("link.png")).unwrap();
            let err = cache.read_file_checked("link.png", MAX).err().unwrap();
            assert!(is_invalid_entry(&err), "{err}");
            assert!(cache.unlink_regular("link.png").is_err());
            assert!(dir.join("link.png").symlink_metadata().is_ok());
            std::fs::create_dir(dir.join("sub")).unwrap();
            let err = cache.read_file_checked("sub", MAX).err().unwrap();
            assert!(is_invalid_entry(&err), "{err}");
            if !rustix::process::geteuid().is_root() {
                chmod(&dir.join("logo.png"), 0o000);
                let err = cache.read_file_checked("logo.png", MAX).err().unwrap();
                assert!(is_invalid_entry(&err), "{err}");
                chmod(&dir.join("logo.png"), 0o640);
            }
            let err = cache.read_file_checked("missing", MAX).err().unwrap();
            assert!(!is_invalid_entry(&err), "{err}");
            let err = PrivateCacheDir::open(&dir.join("logo.png"), false)
                .err()
                .unwrap();
            assert!(is_invalid_entry(&err), "{err}");
            symlink(&dir, tmp.path().join("linked")).unwrap();
            let err = PrivateCacheDir::open(&tmp.path().join("linked"), false)
                .err()
                .unwrap();
            assert!(is_invalid_entry(&err), "{err}");
            let err = PrivateCacheDir::open(&tmp.path().join("absent"), false)
                .err()
                .unwrap();
            assert!(!is_invalid_entry(&err), "{err}");
            assert!(cache.unlink_regular("sub").is_err());
            assert_eq!(names(&cache), ["logo.png"]);
        }

        #[test]
        fn an_empty_or_oversized_entry_is_removed_only_while_it_is_the_one_read() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            cache.write_new_exclusive("tmp", "empty.png", b"").unwrap();
            let CacheRead::InvalidSize(id) = cache.read_file_checked("empty.png", MAX).unwrap()
            else {
                panic!("an empty entry is invalid");
            };
            cache.unlink_if_matches("empty.png", id).unwrap();
            assert!(!dir.join("empty.png").exists());

            cache
                .write_new_exclusive("tmp", "big.png", &[7; 65])
                .unwrap();
            let CacheRead::InvalidSize(id) = cache.read_file_checked("big.png", MAX).unwrap()
            else {
                panic!("an oversized entry is invalid");
            };
            cache
                .write_new_exclusive("tmp", "fresh.png", b"png")
                .unwrap();
            std::fs::rename(dir.join("fresh.png"), dir.join("big.png")).unwrap();
            let err = cache.unlink_if_matches("big.png", id).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "{err}");
            assert_eq!(std::fs::read(dir.join("big.png")).unwrap(), b"png");
        }

        #[test]
        fn operations_stay_bound_to_the_directory_opened() {
            let tmp = dw_testutil::private_tempdir();
            let (dir, cache) = cache(tmp.path());
            let moved = tmp.path().join("moved");
            std::fs::rename(&dir, &moved).unwrap();
            let decoy = dw_testutil::private_tempdir();
            symlink(decoy.path(), &dir).unwrap();
            cache
                .write_new_exclusive("tmp", "logo.png", b"png")
                .unwrap();
            assert!(moved.join("logo.png").exists());
            assert!(!decoy.path().join("logo.png").exists());
            cache.unlink_regular("logo.png").unwrap();
            assert!(!moved.join("logo.png").exists());
        }
    }
}
