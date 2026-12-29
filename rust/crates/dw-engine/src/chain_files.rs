//! The folder dash-spv keeps its chain data in, deleted as a whole or not at
//! all (`reset_chain_data`). dash-spv reads a gap in its filters, below
//! headers it still has, as blocks without a payment, and no rescan heals
//! that: a deletion cut short halfway must never be what it opens next.
//!
//! A reset renames the folder to [`RESETTING`], stores the replay records of
//! the wallets, renames it to a [`DELETED`] name, and only then deletes it.
//! [`recover`], at the next open, puts a folder still `RESETTING` back
//! (nothing is deleted yet, and a replay record stored meanwhile only scans
//! again), and deletes what is left of a `DELETED` one. The names lie beside
//! dash-spv's `spv` and `spv.lock`, inside the network's own folder.

use std::io;
use std::path::{Path, PathBuf};

use crate::session::SPV_DIR;
use crate::sync::Opening;

/// The form dash-spv stores its files in (its `CURRENT_VERSION`).
pub(crate) const FORM: u32 = 6;

const RESETTING: &str = "spv-resetting";
/// Followed by a number: a folder an earlier reset could not delete, held by
/// another program, does not stop the next.
const DELETED: &str = "spv-deleted-";

/// The chain folder set aside, until [`Self::put_back`] or [`Self::delete`].
pub(crate) struct SetAside {
    data_dir: PathBuf,
}

impl SetAside {
    /// `None` without a chain folder. An error (a dash-spv client still at
    /// it, Windows with a file in it open, a mount point) leaves it as it was,
    /// as does one of `ready`, which comes last.
    pub(crate) fn take(
        data_dir: &Path,
        ready: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<Self>> {
        refuse_in_use(data_dir)?;
        recover(data_dir)?;
        cut(data_dir, "chain_reset.refused")?;
        ready()?;
        match rename(&data_dir.join(SPV_DIR), &data_dir.join(RESETTING)) {
            Ok(()) => Ok(Some(Self {
                data_dir: data_dir.to_path_buf(),
            })),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Undoes [`Self::take`]. Should even that fail, dash-spv does not start
    /// until it has worked ([`recover`]).
    pub(crate) fn put_back(self) {
        let (from, to) = (self.data_dir.join(RESETTING), self.data_dir.join(SPV_DIR));
        if let Err(e) = rename(&from, &to) {
            tracing::warn!(error = %e, "the chain data could not be put back yet");
        }
    }

    /// Deletes the chain data; what cannot go now goes at the next open. An
    /// error means it is back, with nothing deleted.
    pub(crate) fn delete(self) -> io::Result<()> {
        if let Err(e) = give_up(&self.data_dir) {
            self.put_back();
            return Err(e);
        }
        if cut(&self.data_dir, "chain_reset.gone").is_ok() {
            remove_given_up(&self.data_dir);
        }
        Ok(())
    }
}

/// Ends a reset that was cut short (module doc). An error means the chain
/// folder could not be put back: dash-spv must not start without it.
pub(crate) fn recover(data_dir: &Path) -> io::Result<()> {
    let (spv, resetting) = (data_dir.join(SPV_DIR), data_dir.join(RESETTING));
    if exists(&resetting) {
        // Goes only if empty: checking dash-spv's config makes the folder.
        let in_use = match std::fs::remove_dir(&spv) {
            Ok(()) => false,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => true,
            Err(e) => return Err(e),
        };
        if !in_use {
            rename(&resetting, &spv)?;
            tracing::warn!("a reset of the chain data was cut short: the chain data is back");
        } else if let Err(e) = give_up(data_dir) {
            // A version that does not know the name made a new folder: the
            // one in use, whatever becomes of the old one.
            tracing::warn!(error = %e, "old chain data could not be moved yet");
        }
    }
    remove_given_up(data_dir);
    Ok(())
}

/// Gives the folder set aside its last name: from here on it is deleted,
/// never put back.
fn give_up(data_dir: &Path) -> io::Result<()> {
    let mut names = (0u32..).map(|n| data_dir.join(format!("{DELETED}{n}")));
    let gone = names.find(|name| !exists(name)).expect("a free name");
    rename(&data_dir.join(RESETTING), &gone)
}

/// Deletes the folders given up; what cannot go now goes at the next open.
fn remove_given_up(data_dir: &Path) {
    let removed = || {
        let gone = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().starts_with(DELETED);
        let entries = std::fs::read_dir(data_dir)?.collect::<io::Result<Vec<_>>>()?;
        let gone: Vec<_> = entries.into_iter().filter(gone).collect();
        if gone.is_empty() {
            return Ok(());
        }
        // Before the first file goes: a power cut must not bring an old name
        // back with files missing.
        sync_dir(data_dir)?;
        // Each is tried: one that cannot go does not keep the others.
        let mut removed = Ok(());
        for folder in gone {
            removed = std::fs::remove_dir_all(folder.path()).and(removed);
        }
        removed
    };
    if let Err(e) = removed() {
        tracing::warn!(error = %e, "old chain data could not be deleted yet");
    }
}

/// Refuses while a dash-spv client holds its lock beside the folder: one of
/// an earlier session of this network whose stop ran out of time can still
/// save, and would make a new folder with only that in it.
fn refuse_in_use(data_dir: &Path) -> io::Result<()> {
    let lock = match std::fs::File::open(data_dir.join("spv.lock")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        lock => lock?,
    };
    match lock.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            "the chain data is still being saved",
        )),
        // Released with the file; or no locks here (Android), as dash-spv does.
        _ => Ok(()),
    }
}

/// Windows refuses to move a folder with a file in it held open, as a virus
/// scanner does for a moment just after dash-spv closed it.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    unless_held(|| std::fs::rename(from, to))
}

/// `act`, tried again for two seconds while Windows says a file is held.
pub(crate) fn unless_held<T>(act: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut tries = if cfg!(windows) { 10 } else { 1 };
    loop {
        tries -= 1;
        match act() {
            Err(e) if tries > 0 && held(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            done => return done,
        }
    }
}

/// Not for an error without a system's code: that is a refusal of our own.
fn held(e: &io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    (e.raw_os_error()).is_some_and(|code| {
        e.kind() == io::ErrorKind::PermissionDenied || code == ERROR_SHARING_VIOLATION
    })
}

/// What dash-spv is about to do as it opens the files: any form but its own,
/// or a rewrite cut short before, makes it write or delete them. That it also
/// deletes them all over a damaged one of its own form shows only as it reads.
pub(crate) fn opening(data_dir: &Path) -> Opening {
    let spv = data_dir.join(SPV_DIR);
    if form(&spv) == Some(FORM) && !exists(&spv.join("migration_in_progress")) {
        Opening::Read
    } else {
        Opening::Rewrite
    }
}

fn form(spv: &Path) -> Option<u32> {
    let bytes = std::fs::read(spv.join("version.json")).ok()?;
    let stored: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    stored["version"].as_u64()?.try_into().ok()
}

pub(crate) fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    cut(dir, "chain_files.sync")?;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Tests end a reset here: `chain_reset.refused`, the system does not let go
/// of the folder; `.aside`, it is set aside; `.stored`, the replay records are
/// stored too; `.gone`, it has its last name and nothing is deleted yet.
#[cfg(all(debug_assertions, test))]
pub(crate) fn cut(data_dir: &Path, point: &str) -> io::Result<()> {
    dw_appdb::fault::hit(data_dir, point, dw_appdb::fault::Stage::After).map_err(io::Error::other)
}

#[cfg(not(all(debug_assertions, test)))]
#[inline(always)]
pub(crate) fn cut(_data_dir: &Path, _point: &str) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(dir: &Path, name: &str, file: &str) {
        std::fs::create_dir_all(dir.join(name).join("filters")).unwrap();
        std::fs::write(dir.join(name).join("filters").join(file), b"x").unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<String> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_folder_set_aside_comes_back_and_one_given_up_goes() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        folder(dir, SPV_DIR, "a");
        std::fs::write(dir.join("spv.lock"), b"1").unwrap();
        let aside = SetAside::take(dir, || Ok(())).unwrap().unwrap();
        assert_eq!(names(dir), [RESETTING, "spv.lock"]);
        recover(dir).unwrap();
        assert_eq!(names(dir), [SPV_DIR, "spv.lock"]);
        assert!(dir.join("spv/filters/a").exists());
        drop(aside);

        SetAside::take(dir, || Ok(()))
            .unwrap()
            .unwrap()
            .delete()
            .unwrap();
        assert_eq!(names(dir), ["spv.lock"]);
        assert!(
            SetAside::take(dir, || Ok(())).unwrap().is_none(),
            "nothing to delete"
        );
    }

    #[test]
    fn a_folder_dash_spv_still_saves_to_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        folder(dir, SPV_DIR, "a");
        let client = std::fs::File::create(dir.join("spv.lock")).unwrap();
        client.lock().unwrap();
        assert!(SetAside::take(dir, || Ok(())).is_err());
        assert!(dir.join("spv/filters/a").exists());
        drop(client);
        assert!(SetAside::take(dir, || Ok(())).unwrap().is_some());
    }

    #[test]
    fn an_empty_chain_folder_does_not_replace_the_one_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        folder(dir, RESETTING, "a");
        std::fs::create_dir(dir.join(SPV_DIR)).unwrap();
        recover(dir).unwrap();
        assert_eq!(names(dir), [SPV_DIR]);
        assert!(dir.join("spv/filters/a").exists());
    }

    /// A folder an older version made meanwhile is the one in use.
    #[test]
    fn a_new_chain_folder_wins_over_one_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        folder(dir, RESETTING, "old");
        folder(dir, SPV_DIR, "new");
        recover(dir).unwrap();
        assert_eq!(names(dir), [SPV_DIR]);
        assert!(dir.join("spv/filters/new").exists());
    }

    /// What an earlier reset could not delete does not stop the next one.
    #[test]
    fn a_leftover_that_cannot_go_does_not_stop_a_reset() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        // `remove_dir_all` deletes no file.
        std::fs::write(dir.join("spv-deleted-0"), b"stuck").unwrap();
        folder(dir, SPV_DIR, "a");
        SetAside::take(dir, || Ok(()))
            .unwrap()
            .unwrap()
            .delete()
            .unwrap();
        assert_eq!(names(dir), ["spv-deleted-0"]);
    }
}
