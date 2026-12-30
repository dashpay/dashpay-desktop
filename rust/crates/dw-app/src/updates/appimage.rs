//! Replaces an AppImage with an update (#3188). The updater plugin moves
//! the app away and then writes the update at the app's own path, so a
//! kill or a power cut in between leaves no app that starts. Here the
//! update is complete and on disk beside the app before one rename puts it
//! in the app's place.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::Path;

/// The update while it is written, in the app's folder.
const PART_PREFIX: &str = ".dashpay-desktop-update-";
const PART_SUFFIX: &str = ".part";

/// Puts `bytes`, an update that has been verified, in the place of the
/// AppImage at `app`, or of the one it links to, with that file's
/// permissions. On an error the app is unchanged. One that ends midway
/// leaves the app unchanged and a partial file, which the next call removes.
pub(super) fn replace(app: &Path, bytes: &[u8]) -> io::Result<()> {
    if !bytes.starts_with(b"\x7fELF") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the update is not an AppImage",
        ));
    }
    let app = fs::canonicalize(app)?;
    let permissions = fs::metadata(&app)?.permissions();
    let folder = app
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    remove_parts(folder);
    let mut part = tempfile::Builder::new()
        .prefix(PART_PREFIX)
        .suffix(PART_SUFFIX)
        .tempfile_in(folder)
        // Its message names the path.
        .map_err(|e| io::Error::from(e.kind()))?;
    let file = part.as_file_mut();
    file.write_all(bytes)?;
    file.set_permissions(permissions)?;
    file.sync_all()?;
    part.persist(&app).map_err(|e| e.error)?;
    // The update is in place. Until the folder is on disk too, a power cut
    // brings back the old app, which is complete as well.
    if let Err(e) = File::open(folder).and_then(|f| f.sync_all()) {
        tracing::warn!(kind = ?e.kind(), "the updated app's folder was not synced");
    }
    Ok(())
}

/// Removes what interrupted updates left in `folder`.
fn remove_parts(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name
            .to_str()
            .is_some_and(|n| n.starts_with(PART_PREFIX) && n.ends_with(PART_SUFFIX));
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "appimage_tests.rs"]
mod tests;
