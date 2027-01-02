//! Debug builds with `fault-inject` (and this crate's tests): one-shot
//! failures of a vault write, armed for one vault directory. After some of
//! them the new file is on disk although the write failed, so a caller can't
//! tell what the vault holds (MG-03 D31).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where the armed write fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The copy kept of a replaced vault, before anything is written.
    KeepCopy,
    /// The directory's fsync after that copy, before anything else is written.
    KeepCopySync,
    /// The directory's fsync after a wipe moved everything aside, before anything
    /// is deleted.
    WipeSync,
    /// The new file's move into place, as when another program keeps the old one open:
    /// the vault file stays as it was.
    Move,
    /// The directory's fsync after the rename: the file is on disk. Most
    /// writes are tried three times, so only that many make the last one fail.
    DirSync,
    /// The look at the file after writes that failed.
    Look,
    /// The read-back check of changed records after the write (the file is on
    /// disk and in memory).
    ReadBack,
}

static ARMED: Mutex<Vec<(PathBuf, Fault)>> = Mutex::new(Vec::new());

/// Makes the next write of the vault in `dir` fail at `fault`, once. Several for one
/// vault strike in the order they were armed.
pub fn arm(dir: &Path, fault: Fault) {
    ARMED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((dir.to_path_buf(), fault));
}

/// Takes back what is still armed for the vault in `dir`.
pub fn disarm(dir: &Path) {
    let mut armed = ARMED.lock().unwrap_or_else(|p| p.into_inner());
    armed.retain(|(d, _)| d != dir);
}

/// Whether `fault` was armed for `dir`; disarms it.
pub(crate) fn take(dir: &Path, fault: Fault) -> bool {
    let mut armed = ARMED.lock().unwrap_or_else(|p| p.into_inner());
    match armed.iter().position(|(d, _)| d == dir) {
        Some(i) if armed[i].1 == fault => {
            armed.remove(i);
            true
        }
        _ => false,
    }
}
