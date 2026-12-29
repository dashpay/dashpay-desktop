//! What the desktop shell shows outside the web view (the menus, the tray,
//! the file dialogs, the dialogs of a launch that cannot go on), in the
//! user's language. The code holds the English; the renderer sends what each
//! reads as in the language in use (its catalog's `native.desktop`, by the
//! English text: [`super::notices::ShellTexts::native`]). They are kept beside
//! the settings, because a launch builds its menus, and may end in a dialog,
//! before the renderer runs.

use std::collections::BTreeMap;
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type NativeTexts = BTreeMap<String, String>;

const FILE: &str = "native-texts.json";
const MAX_FILE_SIZE: u64 = 256 * 1024;

static TEXTS: Mutex<NativeTexts> = Mutex::new(BTreeMap::new());

/// Writes an item's words anew.
pub type Retitle = Arc<dyn Fn() + Send + Sync>;
static SHOWN: Mutex<BTreeMap<&'static str, Vec<Retitle>>> = Mutex::new(BTreeMap::new());

/// `english` as it reads in the user's language; itself where there is no
/// translation yet.
pub fn say(english: &str) -> String {
    let texts = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
    texts
        .get(english)
        .map_or(english, String::as_str)
        .to_owned()
}

/// Runs `items` whenever the words change: what `menu` shows now, in place
/// of what an earlier build of it showed.
pub fn follow(menu: &'static str, items: Vec<Retitle>) {
    SHOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(menu, items);
}

/// The words the last run kept in `root`, before anything is shown.
pub fn load(root: &Path) {
    match read(root) {
        Ok(texts) => *TEXTS.lock().unwrap_or_else(|e| e.into_inner()) = texts,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "cannot read {FILE}"),
    }
}

fn read(root: &Path) -> io::Result<NativeTexts> {
    let mut json = Vec::new();
    dw_fs::open_owner_only(&root.join(FILE))?
        .take(MAX_FILE_SIZE)
        .read_to_end(&mut json)?;
    Ok(serde_json::from_slice(&json)?)
}

/// Takes the renderer's words: retitles what is shown and keeps them for the
/// next launch. A file that cannot be written costs only that.
pub fn set(root: &Path, texts: NativeTexts) {
    {
        let mut held = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
        if *held == texts {
            return;
        }
        *held = texts.clone();
    }
    // An item is written on the main thread, which may be building a menu that
    // `follow`s: the list is not held meanwhile.
    let shown: Vec<Retitle> = {
        let held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
        held.values().flatten().cloned().collect()
    };
    for retitle in shown {
        retitle();
    }
    let kept = serde_json::to_vec(&texts)
        .map_err(io::Error::from)
        .and_then(|json| crate::device_unlock::replace_file(root, FILE, &json, |_| Ok(())));
    if let Err(e) = kept {
        tracing::warn!(error = %e, "cannot save {FILE}");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    // One test: the words are the process's.
    #[test]
    fn words_are_said_followed_and_kept_for_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(say("Test menu"), "Test menu");
        load(dir.path());
        let (told, old) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let counts = |n: &Arc<AtomicUsize>| -> Retitle {
            let n = n.clone();
            Arc::new(move || {
                n.fetch_add(1, Ordering::Relaxed);
            })
        };
        follow("test", vec![counts(&old)]);
        // Built again: only the new menu's items are written, even when one of
        // them is what builds a menu.
        let again = || -> Retitle { Arc::new(|| follow("test, built meanwhile", Vec::new())) };
        follow("test", vec![counts(&told), again()]);
        let german = NativeTexts::from([("Test menu".into(), "Testmenü".into())]);
        set(dir.path(), german.clone());
        set(dir.path(), german.clone());
        assert_eq!(say("Test menu"), "Testmenü");
        assert_eq!(say("Not translated"), "Not translated");
        assert_eq!(told.load(Ordering::Relaxed), 1);
        assert_eq!(old.load(Ordering::Relaxed), 0);
        assert_eq!(read(dir.path()).unwrap(), german);

        let file = dir.path().join(FILE);
        std::fs::write(&file, "{").unwrap();
        assert!(read(dir.path()).is_err());
        load(dir.path());
        assert_eq!(say("Test menu"), "Testmenü");

        // Another file behind the name is neither read nor written.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt as _, symlink};
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let other = dir.path().join("other.json");
            std::fs::write(&other, r#"{"Test menu":"Other"}"#).unwrap();
            std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::remove_file(&file).unwrap();
            symlink(&other, &file).unwrap();
            assert!(read(dir.path()).is_err());
        }
        set(dir.path(), NativeTexts::new());
        assert_eq!(say("Test menu"), "Test menu");
        assert_eq!(read(dir.path()).unwrap(), NativeTexts::new());
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_to_string(dir.path().join("other.json")).unwrap(),
            r#"{"Test menu":"Other"}"#
        );
    }
}
