//! Points stdout and stderr elsewhere and keeps what they pointed at open.
//!
//! On iOS, `mobile_entry_point` runs Tauri's `log_stdout` before our code. It puts fd 1 and 2 on
//! pipes and closes its own write ends. Its readers do not stop at end of file: if fd 1 and 2
//! were the last write ends and both closed, they would read 0 bytes in a loop on two cores.

use std::os::fd::RawFd;

/// Points each of `fds` at a copy of `writer`. A copy of what each pointed at before stays open
/// as long as the process runs; an fd that cannot be copied is left as it is.
pub fn redirect(writer: RawFd, fds: &[RawFd]) {
    for &fd in fds {
        // SAFETY: fcntl and dup2 only copy descriptors; the copy of the old one is never closed.
        unsafe {
            if libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) < 0 {
                continue;
            }
            libc::dup2(writer, fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read as _};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    use super::redirect;

    #[test]
    fn the_old_pipe_does_not_reach_end_of_file() {
        let (mut old_reader, old_writer) = std::io::pipe().unwrap();
        // SAFETY: dup returns a new descriptor that only `target` owns.
        let target = unsafe { OwnedFd::from_raw_fd(libc::dup(old_writer.as_raw_fd())) };
        drop(old_writer);
        let (mut new_reader, new_writer) = std::io::pipe().unwrap();

        redirect(new_writer.as_raw_fd(), &[target.as_raw_fd()]);
        drop(new_writer);

        // SAFETY: sets O_NONBLOCK on a descriptor this test owns.
        unsafe { libc::fcntl(old_reader.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        let err = old_reader
            .read(&mut [0; 8])
            .expect_err("the old pipe reached end of file");
        assert_eq!(err.kind(), ErrorKind::WouldBlock);

        let mut target = std::fs::File::from(target);
        std::io::Write::write_all(&mut target, b"line\n").unwrap();
        drop(target);
        let mut got = [0; 5];
        new_reader.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"line\n");
    }
}
