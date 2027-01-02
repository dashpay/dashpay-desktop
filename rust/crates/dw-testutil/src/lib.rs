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
/// each directory owner-only ([`private_dir`]). Its lock files and SQLite's shared
/// memory (`-shm`) stay behind: they hold no data, a start makes its own, and
/// Windows reads no part of a file that is locked.
pub fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    private_dir(to);
    for entry in std::fs::read_dir(from).expect("a directory to copy") {
        let entry = entry.expect("its entry");
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".lock") || name.ends_with("-shm") {
            continue;
        }
        let to = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap_or_else(|e| panic!("copy {name}: {e}"));
        }
    }
}

/// A loopback port that refuses every connection for as long as this lives: bound,
/// but not listened on. One that is only given back can be the next that another
/// server gets, of this test or of one that runs beside it.
pub struct ClosedPort(socket2::Socket);

impl ClosedPort {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)
            .expect("a socket");
        let any = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0));
        socket.bind(&any.into()).expect("a free port");
        Self(socket)
    }

    pub fn addr(&self) -> std::net::SocketAddr {
        let addr = self.0.local_addr().expect("its address");
        addr.as_socket().expect("an IP address")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_closed_port_refuses_and_is_given_to_nobody_else() {
        let closed = super::ClosedPort::new();
        for _ in 0..2 {
            let refused = std::net::TcpStream::connect(closed.addr()).unwrap_err();
            assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);
            assert!(std::net::TcpListener::bind(closed.addr()).is_err());
        }
    }

    #[test]
    fn a_directory_in_use_is_copied_without_its_lock_files_and_shared_memory() {
        let dir = super::private_tempdir();
        let from = dir.path().join("from");
        super::private_dir(&from);
        super::private_dir(&from.join("net"));
        std::fs::write(from.join("net/data"), b"data").unwrap();
        let held = ["net/a.sqlite.lock", "net/a.sqlite-shm"].map(|name| {
            let file = std::fs::File::create(from.join(name)).unwrap();
            file.lock().unwrap();
            file
        });
        let to = dir.path().join("to");
        super::copy_dir(&from, &to);
        assert_eq!(std::fs::read(to.join("net/data")).unwrap(), b"data");
        assert_eq!(std::fs::read_dir(to.join("net")).unwrap().count(), 1);
        drop(held);
    }

    #[cfg(unix)]
    #[test]
    fn private_tempdir_is_owner_only_under_a_permissive_umask() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: umask only swaps the process file-mode mask and cannot fail;
        // no other test of this crate depends on it.
        let old = unsafe { libc::umask(0o002) };
        let dir = super::private_tempdir();
        unsafe { libc::umask(old) };
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
