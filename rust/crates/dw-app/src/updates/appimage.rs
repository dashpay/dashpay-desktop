//! Replaces an AppImage with an update (#3188). The updater plugin moves
//! the app away and then writes the update at the app's own path, so a
//! kill or a power cut in between leaves no app that starts. Here the
//! update is complete and on disk beside the app before one rename puts it
//! in the app's place.

use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

/// The update while it is written, in the app's folder.
const PART_PREFIX: &str = ".dashpay-desktop-update-";
const PART_SUFFIX: &str = ".part";
/// The age from which a partial file is a leftover: another copy of the app
/// in the same folder may still be writing a younger one.
const PART_LEFT: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether a file that starts with `head` is an AppImage: an ELF program
/// with `AI` at byte 8.
fn is_appimage(head: &[u8]) -> bool {
    head.starts_with(b"\x7fELF") && head.get(8..10) == Some(b"AI")
}

/// Puts `bytes`, an update that has been verified, in the place of the
/// AppImage at `app`, or of the one it links to, with that file's
/// permissions. A file at `app` that is no AppImage is refused: the path
/// comes from the environment. On an error the app is unchanged. One that
/// ends midway leaves the app unchanged and a partial file, which a call
/// more than a day later removes.
pub(super) fn replace(app: &Path, bytes: &[u8]) -> io::Result<()> {
    if !is_appimage(bytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the update is not an AppImage",
        ));
    }
    let app = fs::canonicalize(app)?;
    let mut head = Vec::new();
    File::open(&app)?.take(10).read_to_end(&mut head)?;
    if !is_appimage(&head) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the file to replace is not an AppImage",
        ));
    }
    let permissions = fs::metadata(&app)?.permissions();
    let folder = app
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    remove_parts(folder, &app);
    let mut part = tempfile::Builder::new()
        .prefix(PART_PREFIX)
        .suffix(PART_SUFFIX)
        .tempfile_in(folder)
        // Its own message names the path.
        .map_err(|e| {
            let kind = e.kind();
            io::Error::new(
                kind,
                format!("no file could be made beside the app: {kind}"),
            )
        })?;
    let file = part.as_file_mut();
    file.write_all(bytes)?;
    file.set_permissions(permissions)?;
    file.sync_all()?;
    part.persist(&app).map_err(|e| e.error)?;
    // The update is in place. Until the folder is on disk too, a power cut
    // brings back the old app, which is complete as well.
    if let Err(e) = File::open(folder).and_then(|f| f.sync_all()) {
        tracing::warn!(error = %e, "the updated app's folder was not synced");
    }
    Ok(())
}

/// Removes what interrupted updates left in `folder`, never `app` itself,
/// whatever its name.
fn remove_parts(folder: &Path, app: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name
            .to_str()
            .is_some_and(|n| n.starts_with(PART_PREFIX) && n.ends_with(PART_SUFFIX));
        let left = || {
            entry.metadata().is_ok_and(|m| {
                let age = m.modified().ok().and_then(|t| t.elapsed().ok());
                m.is_file() && age.is_some_and(|age| age > PART_LEFT)
            })
        };
        if ours && entry.path() != app && left() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "appimage_tests.rs"]
mod tests;
