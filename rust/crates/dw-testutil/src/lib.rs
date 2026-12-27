//! Test helpers shared by the workspace's test suites. Dev-dependency only.

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub mod heap_probe;
pub mod perf;

/// A temporary directory that only the current user can write to, whatever
/// the process umask.
///
/// `SqlitePersister` refuses a database when any directory above it is group-
/// or world-writable without the sticky bit, and `tempfile::tempdir()` creates
/// its directory with the umask's mode: 0775 under Ubuntu's default umask 002,
/// which fails every engine test.
pub fn private_tempdir() -> tempfile::TempDir {
    #[allow(unused_mut)] // only Unix sets a mode
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().expect("temp dir")
}

/// Creates the directory `path`, whose parent must exist, owner-only: a data
/// root the engine's storage permission check accepts.
pub fn private_dir(path: &std::path::Path) {
    #[allow(unused_mut)] // only Unix sets a mode
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path).expect("private dir");
}

/// Copies the directory `from` with all it holds to `to`, which must not exist,
/// each directory owner-only ([`private_dir`]).
pub fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    private_dir(to);
    for entry in std::fs::read_dir(from).expect("a directory to copy") {
        let entry = entry.expect("its entry");
        let to = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).expect("a copied file");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn private_tempdir_is_owner_only_under_a_permissive_umask() {
        // SAFETY: umask only swaps the process file-mode mask and cannot fail;
        // this crate has no other test that creates files meanwhile.
        let old = unsafe { libc::umask(0o002) };
        let dir = super::private_tempdir();
        unsafe { libc::umask(old) };
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
