//! Backups (`.dwbackup`), restore and Dash Core compatibility (import and
//! export of dumpwallet, `wallet.dat` and raw key material).
//!
//! Paths cross as strings. Backup passphrases, wallet passphrases and key
//! material are secrets: they arrive as `String`s and are wrapped in
//! `Zeroizing` before anything else touches them (the copy serde decoded
//! them from is a documented limit, G-01 H-01).

use std::path::{Component, Path, PathBuf};

use dw_engine::backup::BackupHeader;
use dw_engine::{
    BackupFailure, BackupInfo, BackupPolicy, CompatFailure, CoreExportFormat,
    CoreMnemonicCompatibility, ExportReport, ExportWarning, ImportReport, KeyMaterial,
    OpensWith, P2pkOmission, WalletFileKind,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use super::wallets::ImportOptions;
use crate::api::vault::adding_wallet;
use crate::dto::{NetworkInfo, mirror_enum};
use crate::error::{AppCode, AppError};
use crate::ipc::commands;
#[cfg(any(mobile, test))]
use crate::shell::device::ShareOutcome;
use crate::state::parse_wallet_id;

pub(crate) const EXCLUDED: &[(&str, &str)] = &[
    (
        "NetworkSession::has_earlier_backup",
        "internal: `device_unlock_status` says it while a wallet's key is lost",
    ),
    (
        "NetworkSession::back_up_after_credential_change",
        "internal: the credential commands call it once the old slots are gone",
    ),
    (
        "NetworkSession::set_device_bound",
        "internal: `open_network` tells the engine which vaults only this device opens",
    ),
];

/// A `.dwbackup` file: the wallet it holds and when it was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub path: String,
    pub wallet_id: String,
    /// UNIX seconds.
    pub created_at: u64,
    pub size_bytes: u64,
    /// Written by the automatic rotation rather than on request.
    pub automatic: bool,
    /// On a phone, whether the share sheet saved the file outside the app, when it can tell:
    /// `true` for iOS's Save to Files, `false` when iOS's sheet was closed or could not be shown;
    /// the file stays in the app's backups. `null` for every other way out, on Android, on a
    /// computer and in lists.
    pub shared: Option<bool>,
}

/// What became of a copy of a listed backup (`shareBackup`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SharedBackup {
    /// As [`BackupSummary::shared`].
    pub shared: Option<bool>,
    pub opens_with: OpensWithName,
}

/// Which passphrase a backup takes on another device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OpensWithName {
    /// The wallet's of today.
    Today,
    /// One of its own, which a restore from it has just taken.
    Own,
    /// An earlier one, though today's may restore it on this device.
    Earlier,
}

mirror_enum!(OpensWith => OpensWithName { Today, Own, Earlier });

impl From<BackupInfo> for BackupSummary {
    fn from(b: BackupInfo) -> Self {
        let BackupInfo {
            path,
            wallet_id,
            created_at,
            size_bytes,
            automatic,
        } = b;
        BackupSummary {
            path: path.to_string_lossy().into_owned(),
            wallet_id: wallet_id.to_string(),
            created_at,
            size_bytes,
            automatic,
            shared: None,
        }
    }
}

/// A wallet whose latest automatic backup failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AutomaticBackupFailure {
    pub wallet_id: String,
    /// UNIX seconds.
    pub failed_at: u64,
}

/// How many automatic backups to keep per wallet, and where they go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupPolicyInfo {
    /// 0..=10; 0 turns automatic backups off.
    pub keep: u32,
    pub directory: String,
}

impl From<BackupPolicy> for BackupPolicyInfo {
    fn from(p: BackupPolicy) -> Self {
        let BackupPolicy { keep, directory } = p;
        BackupPolicyInfo {
            keep,
            directory: directory.to_string_lossy().into_owned(),
        }
    }
}

/// The readable header of a `.dwbackup`: no secrets, nothing decrypted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileHeader {
    pub format: String,
    pub format_version: u32,
    /// The network's directory name (`mainnet`, `devnet-<name>`, …).
    pub network: String,
    /// UNIX seconds.
    pub created_at: u64,
    /// Lower-case hex wallet ids.
    pub wallet_ids: Vec<String>,
    pub automatic: bool,
    pub app_version: String,
}

impl From<BackupHeader> for BackupFileHeader {
    fn from(h: BackupHeader) -> Self {
        let BackupHeader {
            format,
            format_version,
            network,
            created_at,
            wallet_ids,
            automatic,
            app_version,
        } = h;
        BackupFileHeader {
            format,
            format_version,
            network,
            created_at,
            wallet_ids,
            automatic,
            app_version,
        }
    }
}

/// What a user-chosen file is, detected from its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WalletFileInfo {
    /// Dash Core `dumpwallet` text.
    DumpWallet {
        /// The network of its keys; `null` when the file has no keys.
        network: Option<NetworkInfo>,
        has_mnemonic: bool,
        has_hd_seed: bool,
        has_xprv: bool,
        /// Loose (non-HD) WIF keys, which an import leaves out.
        loose_key_count: u32,
        script_count: u32,
        label_count: u32,
    },
    /// Dash Core v21+ SQLite descriptor `wallet.dat`.
    WalletDatSqlite {
        encrypted: bool,
        has_mnemonic: bool,
    },
    /// Legacy Berkeley DB `wallet.dat`. `encrypted` is null when the file
    /// is recognised but does not parse.
    WalletDatBdb { encrypted: Option<bool> },
    /// This app's `.dwbackup` (`restoreBackup`).
    DwBackup {
        /// `null` when the backup names a network this build does not know.
        network: Option<NetworkInfo>,
        wallet_count: u32,
        created_at: u64,
        format_version: u32,
    },
    Psbt,
    Unknown,
}

impl From<WalletFileKind> for WalletFileInfo {
    fn from(k: WalletFileKind) -> Self {
        match k {
            WalletFileKind::DumpWallet {
                network,
                has_mnemonic,
                has_hd_seed,
                has_xprv,
                loose_key_count,
                script_count,
                label_count,
            } => WalletFileInfo::DumpWallet {
                network: network.as_ref().map(NetworkInfo::from),
                has_mnemonic,
                has_hd_seed,
                has_xprv,
                loose_key_count,
                script_count,
                label_count,
            },
            WalletFileKind::WalletDatSqlite {
                encrypted,
                has_mnemonic,
            } => WalletFileInfo::WalletDatSqlite {
                encrypted,
                has_mnemonic,
            },
            WalletFileKind::WalletDatBdb { encrypted } => {
                WalletFileInfo::WalletDatBdb { encrypted }
            }
            WalletFileKind::DwBackup {
                network,
                wallet_count,
                created_at,
                format_version,
            } => WalletFileInfo::DwBackup {
                network: network.as_ref().map(NetworkInfo::from),
                wallet_count,
                created_at,
                format_version,
            },
            WalletFileKind::Psbt => WalletFileInfo::Psbt,
            WalletFileKind::Unknown => WalletFileInfo::Unknown,
        }
    }
}

/// Raw key material for "Import from hdseed, xprv or listdescriptors". A
/// secret: it is wrapped in `Zeroizing` on conversion and never printed.
#[derive(Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum KeyMaterialInput {
    /// A BIP32 seed, 16 to 64 bytes, as hex (dashd `dumphdinfo` `hdseed`).
    HdSeed { seed_hex: String },
    /// The master extended private key, base58.
    Xprv { xprv: String },
    /// dashd `listdescriptors true` JSON.
    Descriptors { json: String },
}

impl std::fmt::Debug for KeyMaterialInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            KeyMaterialInput::HdSeed { .. } => "HdSeed",
            KeyMaterialInput::Xprv { .. } => "Xprv",
            KeyMaterialInput::Descriptors { .. } => "Descriptors",
        };
        write!(f, "KeyMaterialInput::{kind}(<redacted>)")
    }
}

impl KeyMaterialInput {
    fn into_engine(self) -> Result<KeyMaterial, AppError> {
        Ok(match self {
            KeyMaterialInput::HdSeed { seed_hex } => {
                let seed_hex = Zeroizing::new(seed_hex);
                let seed = hex::decode(seed_hex.trim())
                    .map_err(|_| AppError::invalid_argument("the HD seed is not hex"))?;
                KeyMaterial::HdSeed(Zeroizing::new(seed))
            }
            KeyMaterialInput::Xprv { xprv } => {
                KeyMaterial::Xprv(Zeroizing::new(xprv.into_bytes()))
            }
            KeyMaterialInput::Descriptors { json } => {
                KeyMaterial::Descriptors(Zeroizing::new(json.into_bytes()))
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CoreP2pkOmission {
    Amount {
        #[ts(type = "number")]
        duffs: u64,
    },
    UnknownAmount,
}

/// The wallet an import registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreImportReport {
    pub wallet_id: String,
    pub labels_imported: u32,
    pub labels_not_imported: u32,
    pub keys_not_imported: u32,
    pub scripts_not_imported: u32,
    pub p2pk_omission: Option<CoreP2pkOmission>,
    /// The seed was derived with Dash Core's BIP39 rules.
    pub core_compat_seed: bool,
}

impl From<ImportReport> for CoreImportReport {
    fn from(r: ImportReport) -> Self {
        let ImportReport {
            wallet_id,
            labels_imported,
            labels_not_imported,
            keys_not_imported,
            scripts_not_imported,
            p2pk_omission,
            core_compat_seed,
        } = r;
        CoreImportReport {
            wallet_id: wallet_id.to_string(),
            labels_imported,
            labels_not_imported,
            keys_not_imported,
            scripts_not_imported,
            p2pk_omission: p2pk_omission.map(|omission| match omission {
                P2pkOmission::Duffs(duffs) => CoreP2pkOmission::Amount { duffs },
                P2pkOmission::UnknownAmount => CoreP2pkOmission::UnknownAmount,
            }),
            core_compat_seed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CoreExportFormatName {
    /// `dumpwallet` text.
    DumpWallet,
    /// `importdescriptors` JSON.
    ImportDescriptorsJson,
    /// SQLite descriptor `wallet.dat`.
    WalletDat,
}

mirror_enum!(CoreExportFormatName => CoreExportFormat { DumpWallet, ImportDescriptorsJson, WalletDat });

mirror_enum!(CoreExportFormat => CoreExportFormatName { DumpWallet, ImportDescriptorsJson, WalletDat });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CoreExportWarningName {
    MnemonicNotCoreCompatible,
    CoinJoinAccountNotScannedByLegacyCore,
}

mirror_enum!(ExportWarning => CoreExportWarningName {
    MnemonicNotCoreCompatible, CoinJoinAccountNotScannedByLegacyCore
});

/// What an export to Dash Core wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreExportReport {
    pub path: String,
    pub format: CoreExportFormatName,
    pub key_count: u32,
    pub warnings: Vec<CoreExportWarningName>,
    /// On a phone, whether the share sheet saved the file outside the app, when it can tell:
    /// `true` for iOS's Save to Files, `false` when iOS's sheet was closed or could not be shown;
    /// the app keeps no copy past the sheet either way. `null` for every other way out, on Android
    /// and on a computer.
    pub shared: Option<bool>,
}

impl From<ExportReport> for CoreExportReport {
    fn from(r: ExportReport) -> Self {
        let ExportReport {
            path,
            format,
            key_count,
            warnings,
        } = r;
        CoreExportReport {
            path: path.to_string_lossy().into_owned(),
            format: format.into(),
            key_count,
            warnings: warnings.into_iter().map(Into::into).collect(),
            shared: None,
        }
    }
}

/// Whether Dash Core can rebuild the wallet from its phrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreMnemonicCheck {
    pub core_compatible: bool,
    pub warnings: Vec<CoreExportWarningName>,
}

impl From<CoreMnemonicCompatibility> for CoreMnemonicCheck {
    fn from(c: CoreMnemonicCompatibility) -> Self {
        let CoreMnemonicCompatibility {
            core_compatible,
            warnings,
        } = c;
        CoreMnemonicCheck {
            core_compatible,
            warnings: warnings.into_iter().map(Into::into).collect(),
        }
    }
}

/// A secret the renderer sent, as the bytes the engine takes.
fn secret_bytes(s: Option<String>) -> Option<Zeroizing<Vec<u8>>> {
    s.map(|s| Zeroizing::new(s.into_bytes()))
}

/// Maximum byte length of a backup or Dash Core export file name.
const MAX_BACKUP_FILE_NAME_BYTES: usize = 200;

/// Resolves `file_name` to a file directly inside `dir`: a bare file name
/// only — non-empty, no path separators (`/` or `\`), no drive or alternate
/// data stream colon, no control characters, no `.` or `..` (or leading/trailing
/// dot or whitespace), at most 200 bytes, and parsed as a single
/// `Component::Normal`.
fn backup_destination(dir: &Path, file_name: &str) -> Result<PathBuf, AppError> {
    if file_name.is_empty()
        || file_name.len() > MAX_BACKUP_FILE_NAME_BYTES
        || file_name.trim() != file_name
        || file_name.starts_with('.')
        || file_name.ends_with('.')
        || file_name.contains(['/', '\\', ':', '\0'])
        || file_name.chars().any(char::is_control)
    {
        return Err(AppError::invalid_argument(
            "fileName must be a bare file name without path separators",
        ));
    }
    let mut components = Path::new(file_name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(dir.join(file_name)),
        _ => Err(AppError::invalid_argument(
            "fileName must be a bare file name without path separators",
        )),
    }
}

/// Creates the session's backup directory (0700 on Unix) when missing, so a
/// manual backup or Dash Core export works before the first automatic backup
/// has run (or when automatic backups are off), and refuses it, with
/// `unwritable`'s error, unless it is the folder itself: a symlink or
/// junction there would send the file somewhere else.
async fn prepare_backup_directory(
    session: &dw_engine::NetworkSession,
    unwritable: fn(String) -> dw_engine::EngineError,
) -> Result<(), AppError> {
    let data_dir = session.data_dir().to_path_buf();
    let dir = session.backup_directory();
    let prepared = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let name = dir.display();
        let linked = || {
            format!(
                "{name} is a link; backups and exports are written only to the wallet's own folder"
            )
        };
        let is_link = |meta: &std::fs::Metadata| meta.file_type().is_symlink();
        if std::fs::symlink_metadata(&dir).is_ok_and(|meta| is_link(&meta)) {
            return Err(linked());
        }
        dw_fs::create_owned_dir(&data_dir, Path::new(dw_engine::backup::BACKUP_DIR))
            .map_err(|e| format!("{name}: {e}"))?;
        let meta = std::fs::symlink_metadata(&dir).map_err(|e| format!("{name}: {e}"))?;
        if is_link(&meta) {
            return Err(linked());
        }
        if !meta.is_dir() {
            return Err(format!("{name} is not a directory"));
        }
        Ok(())
    })
    .await
    .map_err(dw_engine::EngineError::from)?;
    prepared.map_err(|e| unwritable(e).into())
}

fn unchosen_path_error() -> AppError {
    AppError::invalid_argument("path must be chosen through the file dialog")
}

/// Accepts a path only if the user picked it in an OS open dialog for a wallet
/// file (`FilePurpose::WalletFile`).
fn authorize_wallet_import_path(
    state: &crate::state::AppState,
    path: &str,
) -> Result<PathBuf, AppError> {
    if path.is_empty() {
        return Err(unchosen_path_error());
    }
    let path = PathBuf::from(path);
    if state
        .chosen_files
        .is_chosen(&path, &[crate::shell::files::FilePurpose::WalletFile])
    {
        Ok(path)
    } else {
        Err(unchosen_path_error())
    }
}

/// Accepts a path if the user picked it in an OS open dialog (`WalletFile` or
/// `WalletBackup`), or if it is a backup listed or written in the active
/// session's own backup directory (a direct non-symlink regular file).
async fn authorize_backup_path(
    state: &crate::state::AppState,
    session: Option<&dw_engine::NetworkSession>,
    path: &str,
) -> Result<PathBuf, AppError> {
    if path.is_empty() {
        return Err(unchosen_path_error());
    }
    let path = PathBuf::from(path);
    if state.chosen_files.is_chosen(
        &path,
        &[
            crate::shell::files::FilePurpose::WalletFile,
            crate::shell::files::FilePurpose::WalletBackup,
        ],
    ) {
        return Ok(path);
    }
    if !state.chosen_files.is_listed_backup(&path) {
        return Err(unchosen_path_error());
    }
    let active;
    let session = match session {
        Some(s) => s,
        None => {
            active = state.session_for_event().await;
            let Some(s) = active.as_deref() else {
                return Err(unchosen_path_error());
            };
            s
        }
    };
    let backup_dir = session.backup_directory();
    let Ok(rel) = path.strip_prefix(&backup_dir) else {
        return Err(unchosen_path_error());
    };
    let Some(name) = rel.to_str() else {
        return Err(unchosen_path_error());
    };
    let resolved = backup_destination(&backup_dir, name).map_err(|_| unchosen_path_error())?;
    if resolved != path {
        return Err(unchosen_path_error());
    }
    let check_dir = backup_dir;
    let check_file = resolved.clone();
    let ok = tokio::task::spawn_blocking(move || -> bool {
        let Ok(dir_meta) = std::fs::symlink_metadata(&check_dir) else {
            return false;
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            return false;
        }
        let Ok(file_meta) = std::fs::symlink_metadata(&check_file) else {
            return false;
        };
        !file_meta.file_type().is_symlink() && file_meta.is_file()
    })
    .await
    .unwrap_or(false);
    if ok {
        Ok(resolved)
    } else {
        Err(unchosen_path_error())
    }
}

commands! {
    /// dash-qt "Backup Wallet" (QT-110): writes a `.dwbackup` of the wallet
    /// to `fileName` inside the session's backup directory (bare file name
    /// only, never over an existing file). Encrypted vault: the file is
    /// wrapped with the vault's passphrase slot and needs the vault unlocked;
    /// `backupPassphrase` must be `null` (`invalid_argument` otherwise).
    /// Unencrypted vault: `backupPassphrase` is required
    /// (`backup.passphrase_required`), must not be empty, and wraps the
    /// file. Watch-only wallets have nothing to back up (`not_implemented`).
    #[facade("NetworkSession::backup_wallet")]
    fn backup_wallet(
        state,
        wallet_id: String,
        file_name: String,
        backup_passphrase: Option<String>,
    ) -> BackupSummary {
        let passphrase = secret_bytes(backup_passphrase);
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        // Until the file is written: a PIN set meanwhile would seal it to a
        // secret only this phone keeps.
        let changes = state.device.changes().await;
        if crate::api::vault::device_protected(&state, &session).await {
            return Err(AppError::app(
                AppCode::DeviceProtectedBackup,
                "a device-protected wallet's backup would open only on this device",
            ));
        }
        let dest = backup_destination(&session.backup_directory(), &file_name)?;
        prepare_backup_directory(&session, |e| BackupFailure::DestinationUnwritable(e).into()).await?;
        #[cfg_attr(not(mobile), allow(unused_mut))]
        let mut summary: BackupSummary = session
            .backup_wallet(id, dest.clone(), passphrase)
            .await?
            .into();
        drop(changes);
        state.chosen_files.record_listed_backup(dest);
        #[cfg(mobile)]
        {
            summary.shared = share_written(&state, Path::new(&summary.path), false).await;
        }
        Ok(summary)
    }

    /// Restores the wallets of a `.dwbackup`: verifies it, stores each
    /// wallet's secrets under this vault's key and registers it. Returns
    /// the wallet ids. `passphrase` is the one that wrapped the file (the
    /// backing-up vault's passphrase, or its backup passphrase).
    #[facade("NetworkSession::restore_backup")]
    fn restore_backup(state, path: String, passphrase: Option<String>) -> Vec<String> {
        let passphrase = secret_bytes(passphrase);
        let session = state.session().await?;
        let path = authorize_backup_path(&state, Some(&session), &path).await?;
        let _limit = adding_wallet(&state, &session).await?;
        let ids = session.restore_backup(path, passphrase).await?;
        Ok(ids.into_iter().map(|id| id.to_string()).collect())
    }

    /// Automatic backups of a wallet (every wallet when `walletId` is
    /// `null`), newest first.
    #[facade("NetworkSession::automatic_backups")]
    fn automatic_backups(state, wallet_id: Option<String>) -> Vec<BackupSummary> {
        let id = wallet_id.as_deref().map(parse_wallet_id).transpose()?;
        let backups = state.session().await?.automatic_backups(id).await?;
        let paths = backups.iter().map(|backup| backup.path.clone());
        if id.is_none() {
            state.chosen_files.list_automatic_backups(paths);
        } else {
            paths.rev().for_each(|path| state.chosen_files.record_listed_backup(path));
        }
        Ok(backups.into_iter().map(Into::into).collect())
    }

    /// Every backup in the app's own folder, newest first: the automatic
    /// ones and those of `backup_wallet`, told apart by `automatic`.
    #[facade("NetworkSession::backups")]
    fn backups(state) -> Vec<BackupSummary> {
        let backups = state.session().await?.backups().await?;
        (state.chosen_files).list_backups(backups.iter().map(|backup| backup.path.clone()));
        Ok(backups.into_iter().map(Into::into).collect())
    }

    /// "Save a copy": hands a backup that `backups` listed to a
    /// phone's share sheet. Needs the vault unlocked (`vault.locked`).
    /// `app.device_unsupported` on a computer, which shows the folder instead.
    #[facade("NetworkSession::backup_to_share")]
    fn share_backup(state, path: String) -> SharedBackup {
        let session = state.session().await?;
        use dw_vault::LockState;
        if !matches!(session.vault().lock_state(), LockState::Unlocked | LockState::Unencrypted) {
            return Err(dw_vault::VaultError::Locked.into());
        }
        if !state.chosen_files.is_listed_backup(Path::new(&path)) {
            return Err(unchosen_path_error());
        }
        let path = authorize_backup_path(&state, Some(&session), &path).await?;
        let Some((data, opens_with)) = session.backup_to_share(path.clone()).await? else {
            return Err(unchosen_path_error());
        };
        #[cfg(mobile)]
        return Ok(SharedBackup {
            opens_with: opens_with.into(),
            shared: share_data(&state, &path, &data, false).await,
        });
        #[cfg(not(mobile))]
        {
            let _ = (path, data, opens_with);
            Err(crate::shell::device::DeviceError::Unsupported.into())
        }
    }

    /// Wallets whose latest automatic backup failed, and when. A wallet's
    /// entry goes when one succeeds, when automatic backups are turned off
    /// and with the wallet.
    #[facade("NetworkSession::automatic_backup_failures")]
    fn automatic_backup_failures(state) -> Vec<AutomaticBackupFailure> {
        let failures = state.session().await?.automatic_backup_failures().await?;
        Ok(failures
            .into_iter()
            .map(|(id, failed_at)| AutomaticBackupFailure {
                wallet_id: id.to_string(),
                failed_at,
            })
            .collect())
    }

    /// The directory of the network's automatic backups.
    #[facade("NetworkSession::backup_directory")]
    fn backup_directory(state) -> String {
        let dir = state.session().await?.backup_directory();
        Ok(dir.to_string_lossy().into_owned())
    }

    /// Shows the network's automatic-backup folder in the system file
    /// manager (Settings ▸ Backups ▸ Show folder). The folder is the
    /// session's own, never an argument; one not written yet is refused.
    #[facade()]
    fn open_backup_directory(state) -> () {
        let dir = state.session().await?.backup_directory();
        // The folder check and the opener both touch the disk: off the async runtime. Only a folder
        // that isn't there is "missing"; one that can't be read is a failed open.
        tauri::async_runtime::spawn_blocking(move || match std::fs::metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(AppError::app(AppCode::BackupFolderMissing, "no backup folder yet".to_string()))
            }
            Err(e) => Err(AppError::app(AppCode::FolderOpen, e.to_string())),
            Ok(m) if !m.is_dir() => Err(AppError::app(AppCode::FolderOpen, "the backup path is not a folder".to_string())),
            // Detached: the file manager can outlive this command.
            Ok(_) => crate::shell::open_detached(&dir).map_err(|e| AppError::app(AppCode::FolderOpen, e.to_string())),
        })
        .await
        .map_err(|e| AppError::app(AppCode::FolderOpen, e.to_string()))?
    }

    /// How many automatic backups are kept per wallet, and where.
    #[facade("NetworkSession::backup_policy")]
    fn backup_policy(state) -> BackupPolicyInfo {
        // A settings read through the app database's single connection,
        // which a long write may hold.
        let session = state.session().await?;
        let policy = tokio::task::spawn_blocking(move || session.backup_policy())
            .await
            .map_err(dw_engine::EngineError::from)??;
        Ok(policy.into())
    }

    /// Sets how many automatic backups to keep per wallet (0..=10). Deletes
    /// nothing: each wallet's next automatic backup prunes to the new count.
    #[facade("NetworkSession::set_backup_policy")]
    fn set_backup_policy(state, keep: u32) -> BackupPolicyInfo {
        Ok(state.session().await?.set_backup_policy(keep).await?.into())
    }

    /// Reads a `.dwbackup`'s header: which wallets and network it holds.
    /// Decrypts nothing and opens no session.
    #[facade("dw_engine::backup::read_header")]
    fn read_backup_header(state, path: String) -> BackupFileHeader {
        let path = authorize_backup_path(&state, None, &path).await?;
        let header = tokio::task::spawn_blocking(move || dw_engine::backup::read_header(&path))
            .await
            .map_err(dw_engine::EngineError::from)??;
        Ok(header.into())
    }

    /// Detects what a user-chosen file is from its content, not its
    /// extension. Reads what detection needs and decrypts nothing; opens no
    /// session.
    #[facade("Engine::inspect_wallet_file")]
    fn inspect_wallet_file(state, path: String) -> WalletFileInfo {
        let path = authorize_backup_path(&state, None, &path).await?;
        let engines = state.engine.clone();
        let kind = engines
            .wait()
            .await?
            .inspect_wallet_file(path)
            .await?;
        Ok(kind.into())
    }

    /// Imports a Dash Core `dumpwallet` file: rebuilds the HD wallet from
    /// its header, carries the labels into the address book and reports the
    /// loose keys left out.
    #[facade("NetworkSession::import_dump_wallet")]
    fn import_dump_wallet(
        state,
        path: String,
        options: ImportOptions,
    ) -> CoreImportReport {
        let path = authorize_wallet_import_path(&state, &path)?;
        let session = state.session().await?;
        let _limit = adding_wallet(&state, &session).await?;
        Ok(session
            .import_dump_wallet(path, options.into())
            .await?
            .into())
    }

    /// Restores from a Dash Core `wallet.dat` (SQLite descriptor wallets
    /// and legacy Berkeley DB). `walletPassphrase` opens an encrypted file.
    #[facade("NetworkSession::import_wallet_dat")]
    fn import_wallet_dat(
        state,
        path: String,
        wallet_passphrase: Option<String>,
        options: ImportOptions,
    ) -> CoreImportReport {
        let passphrase = secret_bytes(wallet_passphrase);
        let path = authorize_wallet_import_path(&state, &path)?;
        let session = state.session().await?;
        let _limit = adding_wallet(&state, &session).await?;
        Ok(session
            .import_wallet_dat(path, passphrase, options.into())
            .await?
            .into())
    }

    /// Imports a wallet from an HD seed, xprv or `listdescriptors true`
    /// JSON.
    #[facade("NetworkSession::import_key_material")]
    fn import_key_material(
        state,
        material: KeyMaterialInput,
        options: ImportOptions,
    ) -> CoreImportReport {
        let material = material.into_engine()?;
        let session = state.session().await?;
        let _limit = adding_wallet(&state, &session).await?;
        Ok(session.import_key_material(material, options.into()).await?.into())
    }

    /// Whether "phrase + passphrase + `upgradetohd`" in dash-qt rebuilds
    /// the wallet. Needs the data key (unlocked or unencrypted vault).
    #[facade("NetworkSession::core_mnemonic_compatibility")]
    fn core_mnemonic_compatibility(state, wallet_id: String) -> CoreMnemonicCheck {
        let id = parse_wallet_id(&wallet_id)?;
        Ok(state.session().await?.core_mnemonic_compatibility(id).await?.into())
    }

    /// Writes the wallet for dash-qt to `fileName` inside the session's backup
    /// directory (bare file name only, mode 0600, never over an existing
    /// file). The file holds private keys: needs a `revealSecret` grant for
    /// the wallet (`grantId`), redeemed after the checks. A phone writes it
    /// in the share sheet's own directory instead, hands it to the sheet and
    /// keeps no copy (`shared`).
    #[facade("NetworkSession::export_for_core")]
    fn export_for_core(
        state,
        wallet_id: String,
        format: CoreExportFormatName,
        file_name: String,
        grant_id: String,
    ) -> CoreExportReport {
        let id = parse_wallet_id(&wallet_id)?;
        let session = state.session().await?;
        #[cfg(not(mobile))]
        let dest = {
            let dest = backup_destination(&session.backup_directory(), &file_name)?;
            prepare_backup_directory(&session, |e| CompatFailure::DestinationUnwritable(e).into()).await?;
            dest
        };
        // The file holds private keys and a phone's user cannot see or delete it inside the app:
        // it is written where only the share sheet's copies live (`cache/share/`, emptied once
        // the sheet closed and at every launch), never in the backups.
        #[cfg(mobile)]
        let dest = share_destination(&file_name).await?;
        #[cfg_attr(not(mobile), allow(unused_mut))]
        let mut report: CoreExportReport = session
            .export_for_core(id, format.into(), dest.clone(), grant_id)
            .await?
            .into();
        #[cfg(mobile)]
        {
            report.shared = share_written(&state, &dest, true).await;
        }
        Ok(report)
    }
}

/// A phone's Core export: `fileName` in the share sheet's directory (`cache/share/`), made
/// owner-only when missing.
#[cfg(mobile)]
async fn share_destination(file_name: &str) -> Result<PathBuf, AppError> {
    let unwritable =
        |why: String| AppError::from(dw_engine::EngineError::from(CompatFailure::DestinationUnwritable(why)));
    let dir = crate::shell::mobile::share_dir().ok_or_else(|| unwritable("no cache directory".into()))?;
    let dest = backup_destination(&dir, file_name)?;
    tokio::task::spawn_blocking(move || dw_fs::create_private_dir(&dir))
        .await
        .map_err(dw_engine::EngineError::from)?
        .map_err(|e| unwritable(e.to_string()))?;
    Ok(dest)
}

/// On a phone the backup directory is inside the app, out of the user's
/// reach: a file written there is also handed to the share sheet, so the
/// user keeps a copy where they choose. Whether it went out ([`shared_of`]). `keys`: a Core
/// export, plaintext private keys: the file goes as soon as it is read, before the sheet shows
/// (only the sheet's own copy in `cache/share/` is left, which goes once the sheet closed and at
/// every launch), and the sheet offers no copy, print or contact.
#[cfg(mobile)]
async fn share_written(state: &crate::state::AppState, path: &Path, keys: bool) -> Option<bool> {
    let read = path.to_owned();
    let data = tauri::async_runtime::spawn_blocking(move || {
        let data = std::fs::read(&read).map(Zeroizing::new);
        if keys
            && let Err(e) = std::fs::remove_file(&read)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("dw-app: the written export was not removed: {e}");
        }
        data
    })
    .await;
    let Ok(Ok(data)) = data else {
        eprintln!("dw-app: the written file could not be read to share");
        return Some(false);
    };
    share_data(state, path, &data, keys).await
}

/// `data`, read from the file at `path`, handed to the share sheet under its name.
#[cfg(mobile)]
async fn share_data(state: &crate::state::AppState, path: &Path, data: &[u8], keys: bool) -> Option<bool> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    shared_of(
        crate::api::device::share_file(state, &name, data, keys).await,
        !cfg!(target_os = "android"),
    )
}

/// What a share sheet's answer says of the file: `true` only where it was saved. What went to
/// something the user picked may be kept there or not (a copy, a print, a message), and what ended
/// with an error may have gone out: `None`.
/// `certain`: the platform's "cancelled" is the file's (iOS); Android's chooser may hear of a
/// target too late. A sheet that could not be shown sent nothing anywhere.
#[cfg(any(mobile, test))]
fn shared_of(outcome: Result<ShareOutcome, AppError>, certain: bool) -> Option<bool> {
    match outcome {
        Ok(ShareOutcome::Saved) => Some(true),
        Ok(ShareOutcome::Shared | ShareOutcome::Failed) => None,
        Ok(ShareOutcome::Cancelled) => certain.then_some(false),
        Err(e) => {
            eprintln!("dw-app: share of the written file: {}", e.code_str());
            Some(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A share sheet's answer as the file's: saved only where the platform names that, not sent
    /// where it was closed (iOS) or never showed, unknown for everything else.
    #[test]
    fn a_share_counts_only_as_far_as_the_platform_can_tell() {
        let no_sheet = || Err(AppError::app(AppCode::Device, "no sheet"));
        assert_eq!(shared_of(Ok(ShareOutcome::Saved), true), Some(true));
        assert_eq!(shared_of(Ok(ShareOutcome::Shared), true), None);
        assert_eq!(shared_of(Ok(ShareOutcome::Failed), true), None);
        assert_eq!(shared_of(Ok(ShareOutcome::Cancelled), true), Some(false));
        assert_eq!(shared_of(no_sheet(), true), Some(false));
        assert_eq!(shared_of(Ok(ShareOutcome::Shared), false), None);
        assert_eq!(shared_of(Ok(ShareOutcome::Cancelled), false), None);
        assert_eq!(shared_of(no_sheet(), false), Some(false));
    }

    #[test]
    fn key_material_decodes_by_kind_and_never_prints() {
        let seed: KeyMaterialInput =
            serde_json::from_str(r#"{"kind":"hdSeed","seedHex":"00ff10"}"#).unwrap();
        assert!(!format!("{seed:?}").contains("00ff10"));
        match seed.into_engine().unwrap() {
            KeyMaterial::HdSeed(s) => assert_eq!(&s[..], [0x00, 0xff, 0x10]),
            _ => panic!("not a seed"),
        }
        let xprv: KeyMaterialInput =
            serde_json::from_str(r#"{"kind":"xprv","xprv":"xprv9s21"}"#).unwrap();
        assert!(!format!("{xprv:?}").contains("xprv9s21"));
        match xprv.into_engine().unwrap() {
            KeyMaterial::Xprv(x) => assert_eq!(&x[..], b"xprv9s21"),
            _ => panic!("not an xprv"),
        }
        let json: KeyMaterialInput =
            serde_json::from_str(r#"{"kind":"descriptors","json":"{}"}"#).unwrap();
        assert!(matches!(
            json.into_engine().unwrap(),
            KeyMaterial::Descriptors(_)
        ));
        let bad: KeyMaterialInput =
            serde_json::from_str(r#"{"kind":"hdSeed","seedHex":"zz"}"#).unwrap();
        let err = bad.into_engine().err().expect("not hex");
        assert_eq!(err.code_str(), "invalid_argument");
        assert!(!err.to_string().contains("zz"));
    }

    #[test]
    fn import_options_default_when_left_out() {
        let o: ImportOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(
            dw_engine::ImportOptions::from(o),
            dw_engine::ImportOptions::default()
        );
        let o: ImportOptions =
            serde_json::from_str(r#"{"birthHeight":0,"coreCompat":true,"lookahead":1000}"#)
                .unwrap();
        let o = dw_engine::ImportOptions::from(o);
        assert_eq!(o.birth_height, Some(0));
        assert!(o.core_compat);
        assert_eq!(o.lookahead, Some(1000));
    }

    #[test]
    fn passphrases_become_zeroizing_bytes() {
        assert!(secret_bytes(None).is_none());
        assert_eq!(&secret_bytes(Some("pässword".into())).unwrap()[..], "pässword".as_bytes());
    }

    #[test]
    fn wallet_file_kinds_are_tagged() {
        let json = serde_json::to_value(WalletFileInfo::from(WalletFileKind::WalletDatSqlite {
            encrypted: true,
            has_mnemonic: false,
        }))
        .unwrap();
        assert_eq!(json["kind"], "walletDatSqlite");
        assert_eq!(json["hasMnemonic"], false);
        let json = serde_json::to_value(WalletFileInfo::from(WalletFileKind::DwBackup {
            network: Some(dw_engine::DashNetwork::Testnet),
            wallet_count: 2,
            created_at: 9,
            format_version: 1,
        }))
        .unwrap();
        assert_eq!(json["kind"], "dwBackup");
        assert_eq!(json["network"]["dirName"], "testnet");
        assert_eq!(json["walletCount"], 2);
        let json = serde_json::to_value(WalletFileInfo::from(WalletFileKind::Psbt)).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "psbt" }));
    }

    #[test]
    fn a_backup_header_keeps_every_field() {
        let h = BackupFileHeader::from(BackupHeader {
            format: "dwbackup".into(),
            format_version: 1,
            network: "devnet-x".into(),
            created_at: 7,
            wallet_ids: vec!["aa".into()],
            automatic: true,
            app_version: "0.1".into(),
        });
        let json = serde_json::to_value(&h).unwrap();
        assert_eq!(json["walletIds"][0], "aa");
        assert_eq!(json["appVersion"], "0.1");
        assert_eq!(json["formatVersion"], 1);
    }

    #[test]
    fn backup_destination_allows_only_bare_file_names() {
        let dir = Path::new("/data/regtest/backups");
        assert_eq!(
            backup_destination(dir, "Main-2026-10-06-09-05-00.dwbackup").unwrap(),
            dir.join("Main-2026-10-06-09-05-00.dwbackup")
        );
        assert_eq!(
            backup_destination(dir, "Main-2026-10-06-09-05-00-dumpwallet.txt").unwrap(),
            dir.join("Main-2026-10-06-09-05-00-dumpwallet.txt")
        );
        let longest = "é".repeat(MAX_BACKUP_FILE_NAME_BYTES / 2);
        assert!(backup_destination(dir, &longest).is_ok());
        assert!(backup_destination(dir, "\u{feff}x.dwbackup").is_ok());
        let too_long = "a".repeat(MAX_BACKUP_FILE_NAME_BYTES + 1);
        let too_long_unicode = "é".repeat(MAX_BACKUP_FILE_NAME_BYTES / 2 + 1);
        for bad in [
            "",
            " ",
            ".",
            "..",
            ".hidden.dwbackup",
            "trailing.",
            " leading.dwbackup",
            "trailing.dwbackup ",
            "../outside.dwbackup",
            "..\\outside.dwbackup",
            "sub/file.dwbackup",
            "sub\\file.dwbackup",
            "/tmp/abs.dwbackup",
            "/data/regtest/backups/abs.dwbackup",
            "C:\\Windows\\evil.dwbackup",
            "C:evil.dwbackup",
            "file:stream.dwbackup",
            "bad\0name.dwbackup",
            "bad\nname.dwbackup",
            too_long.as_str(),
            too_long_unicode.as_str(),
            "x\u{85}",
            "x\u{80}y.dwbackup",
            "x\u{3000}",
            "\u{2028}x.dwbackup",
        ] {
            let err = backup_destination(dir, bad).unwrap_err();
            assert_eq!(err.code_str(), "invalid_argument", "accepted {bad:?}");
        }
    }
}
