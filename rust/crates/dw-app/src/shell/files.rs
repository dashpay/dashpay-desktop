//! The native file chooser (U-05 D2): the OS's open and save dialogs,
//! shown through `tauri-plugin-dialog`'s Rust API. No capability grants the
//! plugin's own commands, so the renderer cannot open a dialog or name a
//! path by itself: a path comes only from the user's choice in a dialog
//! (`api::files`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use ts_rs::TS;

/// What a file is for: the dialog's title and filter, and the largest file
/// `open_file` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum FilePurpose {
    /// A partially signed transaction (Tools ▸ PSBT, QT-077, QT-078).
    Psbt,
    /// The address book's export (QT-095).
    Csv,
    /// Activity's export (QT-093): its own save title, so the dialog does not read
    /// "Export Address List" (0.1.x row 27).
    HistoryCsv,
    /// A `.dwbackup` the engine writes (U-04).
    WalletBackup,
    /// A wallet file to import: `.dwbackup`, `dumpwallet`, `wallet.dat` (U-04).
    WalletFile,
    /// A Dash Core export: `dumpwallet` text or `importdescriptors` JSON (U-04).
    CoreExport,
    /// An image holding a QR code (DP2-08 D9): what dw-desktop's decoder reads.
    QrImage,
    /// A profile picture (DP4-03): the formats the avatar pipeline decodes (DP4-02 D8).
    AvatarImage,
    /// A shared-masternode message or standby file to open, or a message to
    /// save (MG-10 D15): at most 2 MiB, what the engine reads.
    SharedMasternodeMessage,
    /// A shared masternode's standby dissolution to save (MG-10 §2.8): Core's
    /// text file, written by dw-app so its signed lines never reach the
    /// renderer.
    StandbyDissolution,
    /// A text file of masternode private keys, one a line (`mn_import_keys_file`):
    /// read by dw-app, so its keys never reach the renderer.
    MasternodeKeys,
}

/// A dialog's words and filter.
pub struct PurposeSpec<Words = String> {
    pub open_title: Words,
    pub save_title: Words,
    pub filter: Words,
    pub extensions: &'static [&'static str],
    /// `open_file` refuses a file of this many bytes or more.
    pub max_bytes: u64,
}

/// The largest shared-masternode message the engine reads (MG-04b §2.2).
const MAX_SHARED_MESSAGE_BYTES: u64 = 2 << 20;

/// The largest masternode key file: 500 lines of a key and a ProTx hash are
/// under 64 KiB.
const MAX_KEY_FILE_BYTES: u64 = 256 << 10;

/// Files other than PSBTs that `open_file` reads: far above any real one.
const MAX_OTHER_BYTES: u64 = 16 * 1024 * 1024;

/// The largest picture `prepare_avatar` takes from a file (DP4-02: 5 MiB, `avatar.too_large`
/// above it), so a larger one is refused before it is read.
const MAX_AVATAR_FILE_BYTES: u64 = 5 << 20;

impl FilePurpose {
    /// Its dialog, in the user's language.
    pub fn spec(self) -> PurposeSpec {
        let english = self.english();
        PurposeSpec {
            open_title: super::texts::say(english.open_title),
            save_title: super::texts::say(english.save_title),
            filter: super::texts::say(english.filter),
            extensions: english.extensions,
            max_bytes: english.max_bytes,
        }
    }

    fn english(self) -> PurposeSpec<&'static str> {
        // dash-qt's titles and filters where it has the dialog.
        match self {
            FilePurpose::Psbt => PurposeSpec {
                open_title: "Load Transaction Data",
                save_title: "Save Transaction Data",
                filter: "Partially Signed Transaction (Binary)",
                extensions: &["psbt"],
                max_bytes: dw_psbt::MAX_PSBT_BYTES as u64,
            },
            FilePurpose::Csv => PurposeSpec {
                open_title: "Open Address List",
                save_title: "Export Address List",
                filter: "Comma separated file",
                extensions: &["csv"],
                max_bytes: MAX_OTHER_BYTES,
            },
            FilePurpose::HistoryCsv => PurposeSpec {
                open_title: "Open Activity Export",
                save_title: "Export Activity",
                filter: "Comma separated file",
                extensions: &["csv"],
                max_bytes: MAX_OTHER_BYTES,
            },
            FilePurpose::WalletBackup => PurposeSpec {
                open_title: "Open Wallet Backup",
                save_title: "Back Up Wallet",
                filter: "Wallet backup",
                extensions: &["dwbackup"],
                max_bytes: MAX_OTHER_BYTES,
            },
            FilePurpose::WalletFile => PurposeSpec {
                open_title: "Import Wallet File",
                save_title: "Save Wallet File",
                filter: "Wallet files",
                extensions: &["dwbackup", "txt", "dat"],
                max_bytes: MAX_OTHER_BYTES,
            },
            FilePurpose::CoreExport => PurposeSpec {
                open_title: "Open Dash Core Export",
                save_title: "Export for Dash Core",
                filter: "Dash Core export",
                extensions: &["txt", "json"],
                max_bytes: MAX_OTHER_BYTES,
            },
            FilePurpose::QrImage => PurposeSpec {
                open_title: "Open QR Code Image",
                save_title: "Save Image",
                filter: "Images",
                extensions: &["png", "jpg", "jpeg", "bmp"],
                max_bytes: dw_desktop::qr::MAX_IMAGE_BYTES as u64 + 1,
            },
            FilePurpose::AvatarImage => PurposeSpec {
                open_title: "Choose a Profile Picture",
                save_title: "Save Image",
                filter: "Images",
                extensions: &["png", "jpg", "jpeg", "gif"],
                max_bytes: MAX_AVATAR_FILE_BYTES + 1,
            },
            FilePurpose::SharedMasternodeMessage => PurposeSpec {
                open_title: "Open Shared Masternode File",
                save_title: "Save Shared Masternode Message",
                filter: "Shared masternode files",
                extensions: &["json", "txt"],
                max_bytes: MAX_SHARED_MESSAGE_BYTES + 1,
            },
            FilePurpose::StandbyDissolution => PurposeSpec {
                open_title: "Open Standby Dissolution",
                save_title: "Save Standby Dissolution",
                filter: "Standby dissolution",
                extensions: &["txt"],
                max_bytes: MAX_SHARED_MESSAGE_BYTES + 1,
            },
            FilePurpose::MasternodeKeys => PurposeSpec {
                open_title: "Open Masternode Key File",
                save_title: "Save Masternode Key File",
                filter: "Text files",
                extensions: &["txt", "csv"],
                max_bytes: MAX_KEY_FILE_BYTES + 1,
            },
        }
    }

    /// The first size a phone refuses to copy in: `open_file`'s limit, and
    /// for a wallet file, which the engine reads itself, the engine's.
    #[cfg_attr(not(mobile), allow(dead_code))]
    pub(crate) fn max_picked_bytes(self) -> u64 {
        match self {
            FilePurpose::WalletFile | FilePurpose::WalletBackup => {
                dw_engine::backup::MAX_FILE_BYTES + 1
            }
            other => other.spec().max_bytes,
        }
    }

    /// Whether the open dialog offers only the spec's extensions. A phone
    /// filters by the types the OS gives them, and it knows none for most of
    /// ours: its picker would grey a `.dwbackup` out. What a file is, its
    /// content tells.
    fn filters_open(self) -> bool {
        cfg!(desktop) || matches!(self, FilePurpose::QrImage | FilePurpose::AvatarImage)
    }
}

/// Where a save dialog opens: Documents, else the home folder, else where the OS would. Without
/// one, GTK opens in the process's working directory, which in the AppImage is its read-only
/// mount (0.1.x row 27). A folder that is not there counts as none.
pub fn default_save_directory(
    documents: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    [documents, home].into_iter().flatten().find(|d| d.is_dir())
}

/// Expands a leading `~`, `~/`, or `~\` using `home` when available.
fn expand_home(path: &Path, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return path.to_path_buf();
    };
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// Resolves a starting folder and optional file name for an open dialog.
/// If `start_directory` plus `suggested_name` is itself an existing directory,
/// opens directly in that directory without a file name. If `start_directory`
/// is an existing directory, opens there with `suggested_name`. Otherwise
/// falls back to the OS default folder.
pub fn resolve_open_start(
    start_directory: Option<&Path>,
    suggested_name: Option<&str>,
    home: Option<PathBuf>,
) -> (Option<PathBuf>, Option<String>) {
    let Some(dir) = start_directory else {
        return (None, suggested_name.map(str::to_owned));
    };
    let dir = expand_home(dir, home.as_deref());
    if let Some(name) = suggested_name {
        let joined = dir.join(name);
        if joined.is_dir() {
            return (Some(joined), None);
        }
    }
    if dir.is_dir() {
        (Some(dir), suggested_name.map(str::to_owned))
    } else {
        (None, suggested_name.map(str::to_owned))
    }
}

/// One dialog to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRequest {
    pub purpose: FilePurpose,
    /// A save dialog (with the OS's question before replacing a file), else an open one.
    pub save: bool,
    /// Optional starting folder for an open dialog, used when it exists on disk.
    pub start_directory: Option<PathBuf>,
    pub suggested_name: Option<String>,
}

/// Shows a dialog and answers with the chosen path, `None` when cancelled.
/// A phone's picker names a document, not always a path (Android's
/// `content://`): `api::files` copies it in before anything reads it. One a
/// save dialog names so counts as no choice: nothing here writes to it.
pub type ChooseFn =
    Box<dyn Fn(FileRequest) -> tokio::sync::oneshot::Receiver<Option<PathBuf>> + Send + Sync>;

/// Installs the dialogs `Shell::choose` shows, parented to the main window.
/// `run` adds the plugin; tests install a fake chooser instead.
pub fn install<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_dialog::DialogExt as _;
    let Some(shell) = super::shell(app) else {
        return;
    };
    let app = app.clone();
    shell.on_choose(Box::new(move |request| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let spec = request.purpose.spec();
        let mut dialog = app.dialog().file().set_title(if request.save {
            spec.save_title
        } else {
            spec.open_title
        });
        if request.save || request.purpose.filters_open() {
            dialog = dialog.add_filter(spec.filter, spec.extensions);
            if !request.save && matches!(request.purpose, FilePurpose::WalletFile) {
                dialog = dialog.add_filter(super::texts::say("All files"), &["*"]);
            }
        }
        if request.save {
            if let Some(name) = &request.suggested_name {
                dialog = dialog.set_file_name(name);
            }
            let paths = app.path();
            if let Some(dir) =
                default_save_directory(paths.document_dir().ok(), paths.home_dir().ok())
            {
                dialog = dialog.set_directory(dir);
            }
        } else {
            let (dir, name) = resolve_open_start(
                request.start_directory.as_deref(),
                request.suggested_name.as_deref(),
                app.path().home_dir().ok(),
            );
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            if let Some(name) = name {
                dialog = dialog.set_file_name(name);
            }
        }
        #[cfg(desktop)]
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        let open = !request.save;
        let reply = move |path: Option<tauri_plugin_dialog::FilePath>| {
            use tauri_plugin_dialog::FilePath;
            let _ = tx.send(path.and_then(|p| match p {
                FilePath::Url(url) if open && url.scheme() != "file" => {
                    Some(PathBuf::from(String::from(url)))
                }
                p => p.into_path().ok(),
            }));
        };
        if request.save {
            dialog.save_file(reply);
        } else {
            dialog.pick_file(reply);
        }
        rx
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_export_has_its_own_title() {
        let spec = FilePurpose::HistoryCsv.spec();
        assert_eq!(spec.save_title, "Export Activity");
        assert_eq!(spec.extensions, ["csv"]);
        // The address book's export keeps dash-qt's title.
        assert_eq!(FilePurpose::Csv.spec().save_title, "Export Address List");
    }

    #[test]
    fn save_dialogs_open_in_documents_then_home() {
        let tmp = dw_testutil::private_tempdir();
        let docs = tmp.path().join("Documents");
        let home = tmp.path().join("home");
        let gone = tmp.path().join("gone");
        std::fs::create_dir(&docs).unwrap();
        std::fs::create_dir(&home).unwrap();
        assert_eq!(
            default_save_directory(Some(docs.clone()), Some(home.clone())),
            Some(docs)
        );
        assert_eq!(
            default_save_directory(Some(gone.clone()), Some(home.clone())),
            Some(home.clone())
        );
        assert_eq!(default_save_directory(None, Some(home.clone())), Some(home));
        assert_eq!(default_save_directory(Some(gone.clone()), Some(gone)), None);
        assert_eq!(default_save_directory(None, None), None);
    }

    #[test]
    fn open_dialog_start_resolves_existing_directory_home_and_missing_fallback() {
        let tmp = dw_testutil::private_tempdir();
        let home = tmp.path().join("home");
        let docs = home.join("Documents");
        let sub = docs.join("backups");
        std::fs::create_dir_all(&sub).unwrap();

        assert_eq!(
            resolve_open_start(Some(&docs), Some("wallet.dat"), Some(home.clone())),
            (Some(docs.clone()), Some("wallet.dat".to_owned()))
        );
        assert_eq!(
            resolve_open_start(Some(&docs), Some("backups"), Some(home.clone())),
            (Some(sub), None)
        );
        assert_eq!(
            resolve_open_start(
                Some(Path::new("~/Documents")),
                Some("wallet.dat "),
                Some(home.clone())
            ),
            (Some(docs), Some("wallet.dat ".to_owned()))
        );
        assert_eq!(
            resolve_open_start(Some(Path::new("~")), None, Some(home.clone())),
            (Some(home.clone()), None)
        );
        assert_eq!(
            resolve_open_start(
                Some(&tmp.path().join("does-not-exist")),
                Some("wallet.dat"),
                Some(home)
            ),
            (None, Some("wallet.dat".to_owned()))
        );
    }
}
