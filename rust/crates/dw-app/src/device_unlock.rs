//! Device-protected unlock on phones (docs/design/MOBILE-UNLOCK.md).
//!
//! A device-protected wallet is an encrypted vault whose passphrase is a
//! random 256-bit secret that nobody types or sees. The secret is held by
//! the OS secure store ([`DeviceSecretStore`]: an Android Keystore key or an
//! iOS Keychain item behind the device's biometrics or screen lock), and
//! every read of it shows the system prompt. The vault does not know: it
//! locks, throttles, issues grants and asks again exactly as for a typed
//! passphrase, and the secret stands in for the passphrase at each of those
//! places.
//!
//! The secret is never stored anywhere else and there is no weaker fallback:
//! a device without a secure lock screen, a cancelled prompt, a lockout or a
//! lost key refuses, and the recovery phrase is the way back.
//!
//! The same store keeps the biometric unlock of a passphrase vault
//! ([`SlotKind::Biometric`]): the vault's slot B key, released only by a
//! strong biometric and invalidated by a new enrollment, so the phone's PIN
//! never stands in for the passphrase.
//!
//! `device-unlock.json` and `biometric-unlock.json` in the network's data
//! directory name the store entry ("slot") of the network's vault. They hold
//! no secret.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use dw_engine::NetworkSession;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use crate::error::{AppCode, AppError, ErrorData};
use crate::pin_unlock::{
    self, AttemptRecord, BootClock, Cap, PinItems, PinRefusal, SystemBootClock,
};

/// Bytes of a device secret.
pub const SECRET_LEN: usize = 32;
/// How long a store call may wait on the user before it is closed.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
const INDEX_VERSION: u8 = 1;
const LABEL_HEX: usize = 32;

/// What a store entry holds, which sets how the OS releases it. The native
/// stores read the kind from the label's prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind {
    /// A device-protected vault's passphrase: a strong biometric or the
    /// screen lock releases it, and it survives a new enrollment.
    Device,
    /// A passphrase vault's slot B key: only a strong biometric releases it,
    /// and a new enrollment invalidates it.
    Biometric,
    /// A PIN wallet's secret sealed by its PIN (src/pin_unlock.rs), under a
    /// device-bound key no prompt guards; its attempt record sits beside it
    /// ([`pin_record_label`]).
    Pin,
    /// A PIN wallet's secret behind a strong biometric only, invalidated by
    /// a new enrollment.
    PinBiometric,
}

impl SlotKind {
    fn index_file(self) -> &'static str {
        match self {
            Self::Device => "device-unlock.json",
            Self::Biometric => "biometric-unlock.json",
            Self::Pin => "pin-unlock.json",
            Self::PinBiometric => "pin-biometric.json",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Device => "dw-unlock-",
            Self::Biometric => "dw-biounlock-",
            Self::Pin => "dw-pin-",
            Self::PinBiometric => "dw-biounlock-pin-",
        }
    }

    /// The kind whose label `label` is.
    pub(crate) fn of(label: &str) -> Option<Self> {
        [Self::Device, Self::Biometric, Self::Pin, Self::PinBiometric]
            .into_iter()
            .find(|k| k.owns(label))
    }

    fn owns(self, label: &str) -> bool {
        label.strip_prefix(self.prefix()).is_some_and(|hex| {
            hex.len() == LABEL_HEX && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    }
}

/// Why a device can't protect a wallet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DeviceUnavailableReason {
    /// Not a phone build (the desktop keeps its own keyring).
    NotSupported,
    /// No PIN, pattern, password or passcode is set.
    NoSecureLockScreen,
    /// No hardware-backed key store.
    NoHardware,
    /// The OS is older than the item needs (Android 10 for an app PIN, 11 for
    /// the rest; iOS 15).
    OsTooOld,
    /// No strong biometric is enrolled (biometric unlock of a passphrase
    /// wallet).
    NoBiometrics,
}

/// What the device offers right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceAvailability {
    pub reason: Option<DeviceUnavailableReason>,
    /// A biometric is enrolled (fingerprint, face): the prompt offers it
    /// before the screen lock.
    pub biometrics: bool,
}

impl DeviceAvailability {
    pub fn available(&self) -> bool {
        self.reason.is_none()
    }

    pub const fn unavailable(reason: DeviceUnavailableReason) -> Self {
        Self {
            reason: Some(reason),
            biometrics: false,
        }
    }
}

/// The state of one store entry, read without a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKeyState {
    Present,
    /// No entry (never written, deleted, or the app's data was cleared).
    Missing,
    /// The entry is there but the OS invalidated its key (the screen lock
    /// was removed): it can never be read again.
    Invalidated,
}

/// Why a store call failed. Every one leaves the wallet as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceStoreError {
    #[error("device unlock is unavailable: {0:?}")]
    Unavailable(DeviceUnavailableReason),
    #[error("the user cancelled the prompt")]
    Cancelled,
    #[error("too many failed attempts (permanent: {permanent})")]
    LockedOut { permanent: bool },
    #[error("the device key is lost: {0}")]
    KeyLost(String),
    #[error("the prompt timed out")]
    Timeout,
    #[error("the secure store failed: {0}")]
    Failed(String),
}

impl From<DeviceStoreError> for AppError {
    fn from(e: DeviceStoreError) -> Self {
        let code = match &e {
            DeviceStoreError::Unavailable(
                DeviceUnavailableReason::NoSecureLockScreen | DeviceUnavailableReason::NoBiometrics,
            ) => AppCode::DeviceUnlockUnavailable,
            DeviceStoreError::Unavailable(_) => AppCode::DeviceUnlockUnsupported,
            DeviceStoreError::Cancelled => AppCode::DeviceUnlockCancelled,
            DeviceStoreError::LockedOut { .. } => AppCode::DeviceUnlockLockedOut,
            DeviceStoreError::KeyLost(_) => AppCode::DeviceUnlockKeyLost,
            DeviceStoreError::Timeout => AppCode::DeviceUnlockTimeout,
            DeviceStoreError::Failed(_) => AppCode::DeviceUnlockFailed,
        };
        AppError::app(code, e.to_string())
    }
}

/// The text of the system prompt, in the user's language (the renderer's
/// catalog).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DevicePrompt {
    pub title: String,
    #[ts(optional, as = "Option<String>")]
    #[serde(default)]
    pub subtitle: Option<String>,
    /// The cancel button (Android; iOS names it itself).
    pub cancel: String,
    /// The language of the words above (a BCP 47 tag): a payment's prompt is
    /// worded here in it ([`Self::for_payment`]).
    #[ts(optional, as = "Option<String>")]
    #[serde(default)]
    pub language: Option<String>,
}

impl DevicePrompt {
    /// The prompt of a payment's approval: its lines are the payment's,
    /// whatever the window asked them to be.
    pub(crate) fn for_payment(self, words: &crate::payment_words::PaymentWords) -> Self {
        let (title, subtitle) = words.lines(self.language.as_deref());
        Self {
            title,
            subtitle,
            ..self
        }
    }

    fn checked(self) -> Result<Self, AppError> {
        let fits = |s: &str, max: usize| !s.trim().is_empty() && s.chars().count() <= max;
        if !fits(&self.title, 120)
            || !fits(&self.cancel, 40)
            || self.subtitle.as_deref().is_some_and(|s| !fits(s, 200))
        {
            return Err(AppError::invalid_argument(
                "the device prompt needs a title (≤ 120), a cancel label (≤ 40) and at most a 200-character subtitle",
            ));
        }
        Ok(self)
    }
}

/// The OS secure store. Every call blocks: run it on a blocking thread,
/// never on the async runtime or the UI thread. `put` and `get` may show the
/// system prompt and return when it closes, within [`PROMPT_TIMEOUT`]; the
/// others never prompt.
///
/// Labels are a [`SlotKind`] prefix and 32 lower-case hex digits; the prefix
/// sets who may release the entry.
pub trait DeviceSecretStore: Send + Sync {
    fn availability(&self) -> DeviceAvailability;
    fn key_state(&self, label: &str) -> Result<DeviceKeyState, DeviceStoreError>;
    /// Stores `secret` under a new hardware key that only the device's
    /// biometrics or screen lock releases. Replaces an entry of the label.
    fn put(
        &self,
        label: &str,
        secret: &[u8],
        prompt: &DevicePrompt,
    ) -> Result<(), DeviceStoreError>;
    /// The secret, after the user passed the system prompt.
    fn get(
        &self,
        label: &str,
        prompt: &DevicePrompt,
    ) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError>;
    /// The device's biometrics or screen lock, asked for a yes alone: writes nothing.
    fn confirm(&self, prompt: &DevicePrompt) -> Result<(), DeviceStoreError>;
    /// Deletes the entry and its key. `Ok(false)` when there was none.
    fn delete(&self, label: &str) -> Result<bool, DeviceStoreError>;
    fn name(&self) -> &'static str;
    /// Keeps `bytes` under a device-bound key no prompt guards (a PIN
    /// slot's seal and attempt record), durably before it returns.
    fn put_bound(&self, _label: &str, _bytes: &[u8]) -> Result<(), DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    /// What [`Self::put_bound`] kept. `KeyLost` when there is none.
    fn get_bound(&self, _label: &str) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    /// The PIN probe, on a worker of its own: never in line with the store's other calls, so a
    /// slow or stuck probe holds up no status, unlock or prompt. With `write`, a throwaway
    /// device-bound item is kept under `label` as [`Self::put_bound`] keeps one, then deleted;
    /// `Ok(true)` when it was kept but not deleted. Without, only what an earlier probe left is
    /// deleted.
    fn probe_bound(&self, label: &str, write: bool) -> Result<bool, DeviceStoreError> {
        if write {
            self.put_bound(label, &[0; 32])?;
        }
        match self.delete(label) {
            Ok(_) => Ok(false),
            Err(e) if write => {
                tracing::warn!(error = %e, "the PIN probe item was not deleted");
                Ok(true)
            }
            Err(e) => Err(e),
        }
    }
}

/// The desktop's store: there is none.
pub struct NoDeviceStore;

impl DeviceSecretStore for NoDeviceStore {
    fn availability(&self) -> DeviceAvailability {
        DeviceAvailability::unavailable(DeviceUnavailableReason::NotSupported)
    }
    fn key_state(&self, _: &str) -> Result<DeviceKeyState, DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    fn put(&self, _: &str, _: &[u8], _: &DevicePrompt) -> Result<(), DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    fn get(&self, _: &str, _: &DevicePrompt) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    fn confirm(&self, _: &DevicePrompt) -> Result<(), DeviceStoreError> {
        Err(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ))
    }
    fn delete(&self, _: &str) -> Result<bool, DeviceStoreError> {
        Ok(false)
    }
    fn name(&self) -> &'static str {
        "none"
    }
}

/// Whether `label` is one this module makes.
pub fn valid_label(label: &str) -> bool {
    [
        SlotKind::Device,
        SlotKind::Biometric,
        SlotKind::Pin,
        SlotKind::PinBiometric,
    ]
    .iter()
    .any(|k| k.owns(label))
        || label
            .strip_prefix(PIN_RECORD_PREFIX)
            .is_some_and(|hex| SlotKind::Pin.owns(&format!("{}{hex}", SlotKind::Pin.prefix())))
}

const PIN_RECORD_PREFIX: &str = "dw-pinstate-";

/// The throwaway device-bound item [`DeviceUnlock::pin_reason`] writes and
/// deletes: an attempt record's label no PIN slot has.
pub(crate) const PIN_PROBE: &str = "dw-pinstate-ffffffffffffffffffffffffffffffff";

/// What a status says about keeping a new app PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinProbe {
    /// A PIN can be kept, or the store gave no lasting answer (an error): the PIN is offered.
    Can,
    /// It can't, for this lasting reason (`pinReason`).
    Cannot(DeviceUnavailableReason),
    /// No answer yet (`pinUnknown`): a screen that offers a PIN waits, and asks again.
    Unknown,
}

/// What [`DeviceUnlock::pin_probe`] knows for the store installed.
#[derive(Debug, Default)]
struct ProbeCache {
    /// Raised by each `install`: a probe of an older store keeps nothing.
    generation: u64,
    /// The lasting answer: `Some(None)` a PIN can be kept, `Some(Some(r))` not, for `r`.
    answer: Option<Option<DeviceUnavailableReason>>,
    /// The probe's item was kept but not deleted: the next probe request deletes it again.
    item_left: bool,
    /// A probe of this generation is out: none starts another.
    in_flight: bool,
    /// The last probe gave no lasting answer: the next request offers the PIN once, and asks again.
    no_answer: bool,
}

/// One probe's result.
#[derive(Debug, Clone, Copy)]
enum ProbeOutcome {
    /// The item was kept (and maybe not deleted).
    Can { item_left: bool },
    /// A lasting refusal.
    Cannot(DeviceUnavailableReason),
    /// Anything else: asked again next time.
    NoAnswer,
}

/// The attempt record's label of a PIN slot.
pub(crate) fn pin_record_label(pin_label: &str) -> String {
    let hex = pin_label
        .strip_prefix(SlotKind::Pin.prefix())
        .unwrap_or(pin_label);
    format!("{PIN_RECORD_PREFIX}{hex}")
}

/// Deletes the entry `label`, and a PIN slot's attempt record with it.
fn delete_slot(store: &dyn DeviceSecretStore, label: &str) -> Result<bool, DeviceStoreError> {
    let deleted = store.delete(label)?;
    if SlotKind::Pin.owns(label) {
        store.delete(&pin_record_label(label))?;
    }
    Ok(deleted)
}

fn new_label(kind: SlotKind) -> Result<String, AppError> {
    let mut id = [0u8; LABEL_HEX / 2];
    getrandom::getrandom(&mut id)
        .map_err(|e| AppError::app(AppCode::DeviceUnlockFailed, format!("no randomness: {e}")))?;
    Ok(format!("{}{}", kind.prefix(), hex::encode(id)))
}

/// A device secret, zeroed on drop.
pub struct DeviceSecret(Zeroizing<Vec<u8>>);

impl std::fmt::Debug for DeviceSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceSecret(<redacted>)")
    }
}

impl DeviceSecret {
    pub(crate) fn generate() -> Result<Self, AppError> {
        let mut s = Zeroizing::new(vec![0u8; SECRET_LEN]);
        getrandom::getrandom(&mut s).map_err(|e| {
            AppError::app(AppCode::DeviceUnlockFailed, format!("no randomness: {e}"))
        })?;
        Ok(Self(s))
    }

    /// A key made elsewhere (the vault's slot B key).
    pub(crate) fn from_key(key: Zeroizing<Vec<u8>>) -> Result<Self, AppError> {
        if key.len() != SECRET_LEN {
            return Err(AppError::app(
                AppCode::DeviceUnlockFailed,
                "the key is not 32 bytes",
            ));
        }
        Ok(Self(key))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// What the store returned, which must be a whole secret.
    fn from_store(bytes: Zeroizing<Vec<u8>>) -> Result<Self, DeviceStoreError> {
        if bytes.len() != SECRET_LEN {
            return Err(DeviceStoreError::KeyLost(format!(
                "the stored secret has {} bytes",
                bytes.len()
            )));
        }
        Ok(Self(bytes))
    }

    /// The vault passphrase the secret stands for: its lower-case hex.
    pub fn passphrase(&self) -> Zeroizing<Vec<u8>> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = Zeroizing::new(Vec::with_capacity(SECRET_LEN * 2));
        for b in self.0.iter() {
            out.push(HEX[usize::from(b >> 4)]);
            out.push(HEX[usize::from(b & 15)]);
        }
        out
    }
}

/// An index file ([`SlotKind::index_file`]): the slot of the network's vault.
///
/// `vaultId` is `null` between writing a new slot and the vault that uses it
/// (create, recover); `previous` keeps the replaced vault's slot until a
/// recovery commits. The slot of a vault is, in order: the one recorded for
/// its id, the previous one recorded for its id, or a pending one (the vault
/// was made, then the process stopped before the id was recorded) unless
/// the vault is the one the pending slot `replaces` (a recovery that has
/// not written its vault yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    version: u8,
    slot: String,
    vault_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaces: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    superseding: bool,
    /// Marked by "Set a PIN" on a device-lock wallet: the slot's secret is the
    /// device slot's, so a seal destroyed while marked leaves a destroyed PIN
    /// wallet, not the device lock it replaced.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    from_device: bool,
}

/// How a new PIN slot is written ([`DeviceUnlock::create_pin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinMark {
    /// Its secret opens the vault, or will once the vault is made.
    Unmarked,
    /// Its secret opens the vault only once the caller changes the vault's
    /// passphrase to it (passphrase -> PIN).
    Superseding,
    /// "Set a PIN" on a device-lock wallet: its secret is the device slot's.
    FromDevice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    slot: String,
    vault_id: String,
}

impl Index {
    fn slot_of(&self, vault_id: &str) -> Option<&str> {
        let previous = self.previous.as_ref();
        match &self.vault_id {
            Some(id) if id == vault_id => Some(&self.slot),
            _ if previous.is_some_and(|p| p.vault_id == vault_id) => previous.map(|p| &*p.slot),
            None if self.replaces.as_deref() != Some(vault_id) => Some(&self.slot),
            _ => None,
        }
    }

    fn has_unfinished_recovery(&self, vault_id: &str) -> bool {
        self.vault_id.is_none() && self.replaces.as_deref() == Some(vault_id)
    }

    fn labels(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&*self.slot).chain(self.previous.as_ref().map(|p| &*p.slot))
    }
}

/// [`DeviceUnlock::unmark_from_device`]'s write: the PIN index loses a mark
/// that came from the device lock while it names `label`. The index is read
/// again just before the new one takes its name, and a changed one is left
/// as it is: this runs without [`DeviceUnlock::changes`].
fn unmark_pin_from_device(dir: &Path, label: &str) -> Result<bool, DeviceStoreError> {
    unmark_pin_from_device_after(dir, label, || {})
}

/// [`unmark_pin_from_device`], with `between` run after its first read.
fn unmark_pin_from_device_after(
    dir: &Path,
    label: &str,
    between: impl FnOnce(),
) -> Result<bool, DeviceStoreError> {
    let Some(seen) = read_index(dir, SlotKind::Pin)? else {
        return Ok(false);
    };
    if !(seen.superseding && seen.from_device && seen.slot == label) {
        return Ok(false);
    }
    let unmarked = Index {
        superseding: false,
        from_device: false,
        ..seen.clone()
    };
    let failed = |e: std::io::Error| {
        DeviceStoreError::Failed(format!("{}: {e}", SlotKind::Pin.index_file()))
    };
    let bytes =
        serde_json::to_vec_pretty(&unmarked).map_err(|e| failed(std::io::Error::other(e)))?;
    between();
    let mut changed = false;
    let written = replace_file(dir, SlotKind::Pin.index_file(), &bytes, |_| {
        changed = !matches!(read_index(dir, SlotKind::Pin), Ok(Some(now)) if now == seen);
        if changed {
            Err(std::io::Error::other("the PIN index changed"))
        } else {
            Ok(())
        }
    });
    match written {
        Ok(()) => Ok(true),
        Err(_) if changed => Ok(false),
        Err(e) => Err(failed(e)),
    }
}

fn index_path(dir: &Path, kind: SlotKind) -> PathBuf {
    dir.join(kind.index_file())
}

/// The index, `None` when there is none. One that can't be read or names
/// a label this module doesn't make is `KeyLost`: the device can't open
/// the wallet, and nothing falls back.
fn read_index(dir: &Path, kind: SlotKind) -> Result<Option<Index>, DeviceStoreError> {
    let file = kind.index_file();
    let bytes = match std::fs::read(index_path(dir, kind)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(DeviceStoreError::Failed(format!("{file}: {e}"))),
    };
    let index: Index = serde_json::from_slice(&bytes)
        .map_err(|e| DeviceStoreError::KeyLost(format!("{file} is unreadable: {e}")))?;
    if index.version != INDEX_VERSION || !index.labels().all(|l| kind.owns(l)) {
        return Err(DeviceStoreError::KeyLost(format!(
            "{file} has an unknown version or slot"
        )));
    }
    Ok(Some(index))
}

/// Replaces the index atomically (owner-only, written through).
fn write_index(dir: &Path, kind: SlotKind, index: &Index) -> std::io::Result<()> {
    write_index_bytes(
        dir,
        kind,
        &serde_json::to_vec_pretty(index).map_err(std::io::Error::other)?,
    )
}

fn write_index_bytes(dir: &Path, kind: SlotKind, bytes: &[u8]) -> std::io::Result<()> {
    replace_file(dir, kind.index_file(), bytes, |_| Ok(()))
}

/// One [`replace_file`] or [`remove_index`] at a time: they share each file's
/// temporary name, and a writer that re-reads in `prepare` (the unmark) sees
/// no other write land before its rename.
static FILES: Mutex<()> = Mutex::new(());

/// Replaces `dir/name` atomically (owner-only, written through); `prepare`
/// runs on the new file before it takes the name. Writers take turns
/// ([`FILES`]), so `prepare` and the rename are one step for every other one.
pub(crate) fn replace_file(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    prepare: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _one = FILES.lock().unwrap_or_else(|p| p.into_inner());
    let tmp = dir.join(format!("{name}.tmp"));
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = dw_fs::create_new_owner_only(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    let target = dir.join(name);
    #[cfg(windows)]
    let renamed = prepare(&tmp).and_then(|()| dw_fs::rename_write_through(&tmp, &target, true));
    #[cfg(not(windows))]
    let renamed = prepare(&tmp)
        .and_then(|()| std::fs::rename(&tmp, &target))
        .and_then(|()| std::fs::File::open(dir)?.sync_all());
    if renamed.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    renamed
}

/// A data directory's install mark (docs/design/MOBILE-UNLOCK.md, "App PIN
/// items (iOS)" 7a). Backups leave the file out, so restoring one brings the
/// PIN items back without the mark their records were bound to.
const MARK_FILE: &str = "pin-install-mark";

/// One read-or-create at a time: two first reads must not make two marks.
static MARK: Mutex<()> = Mutex::new(());

/// `dir`'s install mark, made on first use. A missing or damaged one is
/// replaced, so a record bound to the old one reads as tampering. Keeping it
/// out of backups is asked again at every read; a refusal only logs, since
/// the PIN is the wallet's only unlock and must not wait on it.
fn install_mark(dir: &Path) -> Result<[u8; pin_unlock::MARK_LEN], DeviceStoreError> {
    let _one = MARK.lock().unwrap_or_else(|p| p.into_inner());
    let failed = |e: std::io::Error| DeviceStoreError::Failed(format!("{MARK_FILE}: {e}"));
    let path = dir.join(MARK_FILE);
    match std::fs::read(&path) {
        Ok(bytes) => {
            if let Ok(mark) = <[u8; pin_unlock::MARK_LEN]>::try_from(bytes.as_slice()) {
                keep_out_of_backups(&path);
                return Ok(mark);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed(e)),
    }
    let mut mark = [0u8; pin_unlock::MARK_LEN];
    getrandom::getrandom(&mut mark)
        .map_err(|e| DeviceStoreError::Failed(format!("no randomness: {e}")))?;
    replace_file(dir, MARK_FILE, &mark, |tmp| {
        keep_out_of_backups(tmp);
        Ok(())
    })
    .map_err(failed)?;
    Ok(mark)
}

/// Whether `dir` has its install mark. Never makes one: a phone backup leaves the mark out, so data
/// with no mark came out of one, and the phone it is on now never had the PIN's key.
pub(crate) fn has_install_mark(dir: &Path) -> bool {
    std::fs::read(dir.join(MARK_FILE)).is_ok_and(|bytes| bytes.len() == pin_unlock::MARK_LEN)
}

fn keep_out_of_backups(path: &Path) {
    if let Err(e) = exclude_from_backup(path) {
        tracing::warn!(error = %e, "the PIN install mark may be backed up");
    }
}

#[cfg(target_os = "ios")]
use crate::shell::ios::exclude_from_backup;

/// Android backs up no app data (`allowBackup=false`); desktops keep no PIN.
#[cfg(not(target_os = "ios"))]
fn exclude_from_backup(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// A refused device slot's index, set aside ([`DeviceUnlock::retire_refused_device`]) as
/// `device-unlock.refused.<label>.json`, one file a slot (builds before them wrote
/// `device-unlock.refused.json`).
const REFUSED_DEVICE_INDEX: &str = "device-unlock.refused.";

fn is_set_aside(name: &str) -> bool {
    name.starts_with(REFUSED_DEVICE_INDEX) && name.ends_with(".json")
}

/// The label a set-aside file is named after, when it has one: what is left
/// to delete when the file itself can't be read.
fn set_aside_label(name: &str) -> Option<&str> {
    name.strip_prefix(REFUSED_DEVICE_INDEX)?
        .strip_suffix(".json")
        .filter(|l| SlotKind::Device.owns(l))
}

/// Removes the index, written through: the caller deletes the slots it named next, and an index
/// that came back after a crash would name slots that are gone.
fn remove_index(dir: &Path, kind: SlotKind) -> std::io::Result<()> {
    let _one = FILES.lock().unwrap_or_else(|p| p.into_inner());
    match std::fs::remove_file(index_path(dir, kind)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        #[cfg(not(windows))]
        Ok(()) => std::fs::File::open(dir)?.sync_all(),
        #[cfg(windows)]
        Ok(()) => Ok(()),
    }
}

/// The one way left to open an open vault again, where the index that told it could not be put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptWay {
    /// A new PIN, or a phrase that is not backed up, written down first; `pin`: the wallet was a PIN
    /// wallet.
    NewPin { pin: bool },
    /// The recovery phrase; `pin`: the wallet was a PIN wallet.
    Phrase { pin: bool },
}

/// See [`DeviceUnlock::await_new_pin`].
struct Awaiting {
    session: Weak<NetworkSession>,
    vault: Vec<u8>,
    /// It was a PIN wallet.
    pin: bool,
}

/// See [`DeviceUnlock::keep_way`].
struct Kept {
    session: Weak<NetworkSession>,
    vault: Vec<u8>,
    way: KeptWay,
}

/// What the last wrong PIN does ([`Cap`]) stays as it is while this is held: every wallet whose
/// keys the vault gets, and every backup record written (src/phrase_backup.rs), holds it, and so
/// does a PIN attempt from reading the limit to the end of what the last one deletes.
///
/// Lock order: [`DeviceUnlock::changes`], then a prompt or a PIN attempt, then this. Nothing takes
/// either of those while it holds this, and nothing shows a prompt under it.
pub(crate) struct PinLimit<'a>(#[allow(dead_code)] tokio::sync::MutexGuard<'a, ()>);

/// One PIN attempt's turn ([`DeviceUnlock::pin_turn`]).
pub(crate) struct PinTurn<'a> {
    limit: PinLimit<'a>,
    _prompt: tokio::sync::MutexGuard<'a, ()>,
}

impl<'a> PinTurn<'a> {
    pub(crate) fn limit(&self) -> &PinLimit<'a> {
        &self.limit
    }
}

/// The app's device store and the lock that keeps its prompts one at a time.
pub struct DeviceUnlock {
    store: Store,
    /// The clock PIN waits run on (src/pin_unlock.rs).
    clock: RwLock<Arc<dyn BootClock>>,
    /// One store call at a time: prompts, and PIN attempts, so no two read
    /// the same attempt count.
    prompt: tokio::sync::Mutex<()>,
    changes: tokio::sync::Mutex<()>,
    /// See [`PinLimit`].
    limit: tokio::sync::Mutex<()>,
    /// PIN slots an attempt of this process may have destroyed ([`Self::may_be_spent`]).
    spent: Arc<Mutex<HashSet<String>>>,
    /// PIN slots whose vault write failed: their secret may not open the vault
    /// ([`Self::is_unproven`]). With each, the slots it was to replace.
    unproven: Mutex<HashMap<String, Vec<Slot>>>,
    /// The slot of a new PIN whose vault write is in doubt ([`Self::is_untried`]).
    untried: Mutex<Option<String>>,
    /// See [`Self::awaits_new_pin`].
    awaiting: Arc<Mutex<Option<Awaiting>>>,
    /// See [`Self::keep_new_pin`].
    new_pin_stays: Mutex<Option<Vec<u8>>>,
    /// See [`Self::keep_way`].
    kept: Arc<Mutex<Option<Kept>>>,
    unsettled: Mutex<Weak<NetworkSession>>,
    /// Held while a lost PIN is replaced ([`Self::replacing_pin`]).
    replacing: Arc<()>,
    /// What the PIN probe knows ([`Self::pin_probe`]).
    pin_probe: Arc<Mutex<ProbeCache>>,
    seal_length: Arc<SealLength>,
    /// Tests: forgetting this kind fails, as a process that stopped before it.
    #[cfg(test)]
    pub(crate) forget_fails: Mutex<Option<SlotKind>>,
}

impl Default for DeviceUnlock {
    fn default() -> Self {
        Self {
            store: Arc::new(RwLock::new(Arc::new(NoDeviceStore))),
            clock: RwLock::new(Arc::new(SystemBootClock)),
            prompt: tokio::sync::Mutex::new(()),
            changes: tokio::sync::Mutex::new(()),
            limit: tokio::sync::Mutex::new(()),
            spent: Arc::default(),
            unproven: Mutex::default(),
            untried: Mutex::default(),
            awaiting: Arc::default(),
            new_pin_stays: Mutex::default(),
            kept: Arc::default(),
            unsettled: Mutex::new(Weak::new()),
            replacing: Arc::default(),
            pin_probe: Arc::new(Mutex::new(ProbeCache::default())),
            seal_length: Arc::default(),
            #[cfg(test)]
            forget_fails: Mutex::new(None),
        }
    }
}

type Store = Arc<RwLock<Arc<dyn DeviceSecretStore>>>;

/// Whether a secret this phone's store keeps opens `vault_id`, as
/// [`DeviceUnlock::slot`] and [`DeviceUnlock::pin_slot`] read the indexes in
/// `dir`. One that can't be read counts, as for
/// `api::vault::device_protected`. Blocks.
fn opens_vault(store: &dyn DeviceSecretStore, dir: &Path, vault_id: &[u8]) -> bool {
    let id = hex::encode(vault_id);
    [SlotKind::Device, SlotKind::Pin].into_iter().any(|kind| {
        let index = match read_index(dir, kind) {
            Ok(index) => index,
            Err(e) => {
                tracing::warn!(error = %e, ?kind, "an unlock slot could not be read; no automatic backup is made");
                return true;
            }
        };
        index.is_some_and(|i| {
            i.slot_of(&id).is_some_and(|label| {
                let marked = i.superseding && label == i.slot;
                !marked
                    || match store.key_state(label) {
                        Ok(state) => state == DeviceKeyState::Present,
                        Err(DeviceStoreError::KeyLost(_)) => kind == SlotKind::Device,
                        Err(_) => true,
                    }
            })
        })
    })
}

/// `deviceUnlockPinProbe`: whether this device can keep a new app PIN, as far as is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PinProbeStatus {
    /// It can't, for this lasting reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pin_reason: Option<DeviceUnavailableReason>,
    /// The probe has not answered yet: ask again.
    #[serde(default)]
    pub pin_unknown: bool,
}

impl From<PinProbe> for PinProbeStatus {
    fn from(probe: PinProbe) -> Self {
        match probe {
            PinProbe::Can => Self {
                pin_reason: None,
                pin_unknown: false,
            },
            PinProbe::Cannot(reason) => Self {
                pin_reason: Some(reason),
                pin_unknown: false,
            },
            PinProbe::Unknown => Self {
                pin_reason: None,
                pin_unknown: true,
            },
        }
    }
}

/// `deviceUnlockStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceUnlockStatus {
    /// This device can protect a wallet with its lock now.
    pub available: bool,
    /// Why not, when it can't.
    pub reason: Option<DeviceUnavailableReason>,
    /// A fingerprint or face is enrolled.
    pub biometrics: bool,
    /// The network's vault is device-protected: every place that asks for
    /// the passphrase asks for the device lock instead.
    pub protected: bool,
    /// A device-protected vault's key is gone (the screen lock was removed,
    /// or the app's store was cleared): only the recovery phrase opens the
    /// wallet again.
    pub key_lost: bool,
    /// The network's passphrase vault unlocks with a strong biometric (its
    /// slot B key is in the store and readable), or, on a PIN wallet, the
    /// PIN's biometric item exists.
    pub biometric_unlock: bool,
    /// The network's vault is protected by an app PIN
    /// (docs/design/MOBILE-UNLOCK.md, "App PIN"): `protected` is true as
    /// well, and every place that asks for the passphrase takes the PIN.
    pub pin: bool,
    /// A PIN wallet's wait before the next PIN attempt, after wrong ones.
    pub pin_wait_secs: Option<u64>,
    /// A PIN wallet's attempts left before its last one destroys the PIN,
    /// from the first wrong one; `None` before any, and while the last
    /// attempt destroys nothing (its phrase is not backed up).
    pub pin_attempts_left: Option<u32>,
    /// The digits of a PIN wallet's PIN (`pin_unlock::PIN_LENGTHS`), so a pad
    /// draws as many dots and takes the last digit as the end. For a PIN that
    /// can never open the wallet again, the shortest: the attempt says why.
    /// Absent while the seal that says it can't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pin_length: Option<u32>,
    /// Why this device can't keep a new app PIN (no secure hardware for its
    /// items, an OS too old, not a phone), as the PIN probe already answered
    /// ([`DeviceUnlock::pin_probe`]); a status never asks it. A PIN is
    /// offered only from the probe's own answer (`deviceUnlockPinProbe`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pin_reason: Option<DeviceUnavailableReason>,
    /// The PIN probe has not answered yet (or was never asked): neither
    /// "can" nor "cannot".
    #[serde(default)]
    pub pin_unknown: bool,
    /// The wallet is open, the phone lost the key that opens it, and its
    /// recovery phrase was never backed up: a new PIN can be set now
    /// (`replaceLostPin`), and after the next lock nothing opens it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub new_pin_due: Option<bool>,
    /// The wallet is locked, the phone lost its PIN's key, and no recovery
    /// phrase in it is backed up: the vault can give way to an empty one
    /// (`startOverWithPin`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub start_over_due: Option<bool>,
    /// The wallet is locked and the phone lost its key: whether the app holds a
    /// backup of it that a passphrase from before may open. Absent: none, or
    /// nothing is lost. The locked window learns no more of the backups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earlier_backup: Option<EarlierBackup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum EarlierBackup {
    Here,
    /// The backup folder can't be read.
    Unknown,
}

/// The store entry of a vault, the vault it was read for, and the data
/// directory whose index names it.
#[derive(Clone)]
pub(crate) struct Slot {
    pub label: String,
    pub vault_id: Vec<u8>,
    pub dir: PathBuf,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, DeviceStoreError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::app(AppCode::DeviceUnlockFailed, format!("store task: {e}")))?
        .map_err(AppError::from)
}

impl DeviceUnlock {
    /// Puts the platform's store in place (the mobile shell, at start; tests).
    /// A probe of the store it replaces, still out, answers nothing.
    pub fn install(&self, store: Arc<dyn DeviceSecretStore>) {
        let mut cache = self.pin_probe.lock().unwrap_or_else(|p| p.into_inner());
        *self.store.write().unwrap_or_else(|p| p.into_inner()) = store;
        // The old store's probe, if one is out, is waited on by no one and keeps nothing.
        *cache = ProbeCache {
            generation: cache.generation + 1,
            ..ProbeCache::default()
        };
    }

    /// Whether this device can keep a new app PIN, asked only by a screen about to offer one. It
    /// answers at once, from what is known: the probe ([`DeviceSecretStore::probe_bound`], a
    /// throwaway device-bound item written and deleted on the store's own probe worker) runs in the
    /// background, one at a time, and until it answers this says [`PinProbe::Unknown`]. Only a
    /// lasting answer is kept for the process: the item kept, or `unavailable` for want of secure
    /// hardware, of a new enough OS, or of a phone. Anything else (a locked keychain that reads as
    /// no screen lock, a store error) is no answer: the next request offers the PIN, and the one
    /// after asks again. Takes neither the prompt's nor the changes' lock, and holds the cache's
    /// only between store calls.
    pub(crate) fn pin_probe(&self) -> PinProbe {
        let mut cache = self.pin_probe.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(answer) = cache.answer {
            if cache.item_left && !cache.in_flight {
                cache.in_flight = true;
                self.start_probe(cache.generation, false);
            }
            return answer.map_or(PinProbe::Can, PinProbe::Cannot);
        }
        if cache.in_flight {
            return PinProbe::Unknown;
        }
        if std::mem::take(&mut cache.no_answer) {
            return PinProbe::Can;
        }
        cache.in_flight = true;
        self.start_probe(cache.generation, true);
        PinProbe::Unknown
    }

    /// What a status says of a new PIN: only an answer a probe already gave, never a probe or a
    /// store call.
    fn pin_known(&self) -> PinProbe {
        match self
            .pin_probe
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .answer
        {
            Some(None) => PinProbe::Can,
            Some(Some(reason)) => PinProbe::Cannot(reason),
            None => PinProbe::Unknown,
        }
    }

    /// Runs the probe of the store installed (`generation`) in the background: with `write`, the
    /// probe itself; without, only the delete of the item an earlier one left. What it learns is
    /// kept if no store was installed since, and it leaves the cache free for the next one.
    fn start_probe(&self, generation: u64, write: bool) {
        let (store, cache) = (self.store(), Arc::clone(&self.pin_probe));
        tauri::async_runtime::spawn(async move {
            let outcome = blocking(move || {
                Ok(match store.probe_bound(PIN_PROBE, write) {
                    Ok(item_left) => ProbeOutcome::Can { item_left },
                    Err(DeviceStoreError::Unavailable(
                        reason @ (DeviceUnavailableReason::NoHardware
                        | DeviceUnavailableReason::OsTooOld
                        | DeviceUnavailableReason::NotSupported),
                    )) if write => ProbeOutcome::Cannot(reason),
                    Err(e) => {
                        tracing::warn!(error = %e, write, "the PIN probe did not answer");
                        ProbeOutcome::NoAnswer
                    }
                })
            })
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "the PIN probe failed to run");
                ProbeOutcome::NoAnswer
            });
            let mut cache = cache.lock().unwrap_or_else(|p| p.into_inner());
            if cache.generation != generation {
                return;
            }
            cache.in_flight = false;
            match outcome {
                ProbeOutcome::Can { item_left } => {
                    cache.answer = Some(None);
                    cache.item_left = item_left;
                }
                ProbeOutcome::Cannot(reason) => cache.answer = Some(Some(reason)),
                ProbeOutcome::NoAnswer => cache.no_answer = write,
            }
        });
    }

    /// Held across every change of which vault a slot belongs to (create,
    /// recover, add a passphrase, wipe), so two never interleave.
    pub(crate) async fn changes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.changes.lock().await
    }

    /// One of [`Self::changes`] is under way.
    pub(crate) fn is_changing(&self) -> bool {
        self.changes.try_lock().is_err()
    }

    /// While held, [`Self::bound`] is true: the index names the new PIN's
    /// slot before it has a seal, and the lost one no more.
    pub(crate) fn replacing_pin(&self) -> Arc<()> {
        Arc::clone(&self.replacing)
    }

    /// See [`PinLimit`].
    pub(crate) async fn pin_limit(&self) -> PinLimit<'_> {
        PinLimit(self.limit.lock().await)
    }

    /// Whether something holds the [`PinLimit`] now.
    #[cfg(test)]
    pub(crate) fn pin_limit_held(&self) -> bool {
        self.limit.try_lock().is_err()
    }

    /// The turn of one PIN attempt, once any prompt or attempt before it is over. What the attempt
    /// goes by (its slot, its limit) is read only after this: the wait may be a system prompt's.
    pub(crate) async fn pin_turn(&self) -> PinTurn<'_> {
        let prompt = self.prompt.lock().await;
        PinTurn {
            limit: self.pin_limit().await,
            _prompt: prompt,
        }
    }

    /// A vault write of `session` failed in a way that may have replaced the
    /// file: the vault on disk may already use the slot kept pending, and
    /// only a new session, which reads it, tells. Until then no new slot
    /// replaces it.
    pub(crate) fn hold_unsettled(&self, session: &Arc<NetworkSession>) {
        *self.unsettled.lock().unwrap_or_else(|p| p.into_inner()) = Arc::downgrade(session);
    }

    /// A later write of `session` went through: which slot the vault uses is known again.
    pub(crate) fn release_unsettled(&self) {
        *self.unsettled.lock().unwrap_or_else(|p| p.into_inner()) = Weak::new();
        *self.awaiting.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub(crate) fn settled(&self, session: &NetworkSession) -> Result<(), AppError> {
        let held = self
            .unsettled
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .upgrade();
        if held.is_some_and(|h| std::ptr::eq(Arc::as_ptr(&h), session)) {
            return Err(AppError::app(
                AppCode::DeviceUnlockRestart,
                "an earlier vault write may have finished: restart the app",
            ));
        }
        Ok(())
    }

    pub(crate) async fn require_recovery_finished(
        &self,
        session: &NetworkSession,
        kind: SlotKind,
    ) -> Result<(), AppError> {
        let Some(vault_id) = session.vault().vault_id() else {
            return Ok(());
        };
        let id = hex::encode(vault_id);
        let dir = session.data_dir().to_owned();
        let index = blocking(move || read_index(&dir, kind)).await?;
        if index.is_some_and(|index| index.has_unfinished_recovery(&id)) {
            return Err(AppError::app(
                AppCode::DeviceUnlockRecoveryUnfinished,
                "finish restoring this wallet before changing its unlock method",
            ));
        }
        Ok(())
    }

    /// For the engine's automatic backups of the vault in `dir`
    /// ([`opens_vault`]); reads the store installed by then. True while a
    /// lost PIN is replaced, and after a change that failed and left no index that says so.
    pub(crate) fn bound(&self, dir: PathBuf) -> dw_engine::backup::DeviceBound {
        let store = Arc::clone(&self.store);
        let (kept, awaiting) = (Arc::clone(&self.kept), Arc::clone(&self.awaiting));
        let replacing = Arc::downgrade(&self.replacing);
        Arc::new(move |vault_id| {
            // Its own handle is the first.
            if replacing.strong_count() > 1 {
                return true;
            }
            let kept = kept.lock().unwrap_or_else(|p| p.into_inner());
            if (kept.as_ref()).is_some_and(|k| k.vault == vault_id && k.session.strong_count() > 0)
            {
                return true;
            }
            drop(kept);
            let awaiting = awaiting.lock().unwrap_or_else(|p| p.into_inner());
            if (awaiting.as_ref())
                .is_some_and(|a| a.vault == vault_id && a.session.strong_count() > 0)
            {
                return true;
            }
            drop(awaiting);
            let store = Arc::clone(&store.read().unwrap_or_else(|p| p.into_inner()));
            opens_vault(&*store, &dir, vault_id)
        })
    }

    fn store(&self) -> Arc<dyn DeviceSecretStore> {
        Arc::clone(&self.store.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// The `kind` slot of the vault `vault_id` in `dir`, if it has one. A slot marked superseding
    /// whose key is gone is none: "Add a passphrase" changed the vault and then deleted the key,
    /// and the index's removal did not survive (a crash), so the vault takes its typed passphrase.
    pub(crate) async fn slot(
        &self,
        dir: &Path,
        kind: SlotKind,
        vault_id: Option<Vec<u8>>,
    ) -> Result<Option<Slot>, AppError> {
        let Some(vault_id) = vault_id else {
            return Ok(None);
        };
        let dir = dir.to_owned();
        let id = hex::encode(&vault_id);
        let index = blocking({
            let dir = dir.clone();
            move || read_index(&dir, kind)
        })
        .await?;
        let Some((label, marked)) = index.as_ref().and_then(|i| {
            i.slot_of(&id)
                .map(|l| (l.to_owned(), i.superseding && i.slot == l))
        }) else {
            return Ok(None);
        };
        if marked && self.key_gone(&label).await {
            return Ok(None);
        }
        Ok(Some(Slot {
            label,
            vault_id,
            dir,
        }))
    }

    /// The store says `label`'s key is gone (missing, or invalidated for good). A state it can't
    /// read is not gone.
    async fn key_gone(&self, label: &str) -> bool {
        let store = self.store();
        let label = label.to_owned();
        matches!(
            blocking(move || store.key_state(&label)).await,
            Ok(DeviceKeyState::Missing | DeviceKeyState::Invalidated)
        )
    }

    /// The PIN slot of `vault_id`, as [`Self::slot`], except one still
    /// marked superseding whose seal is not in the store: a "Set a PIN" that
    /// stopped before its seal was written (the vault still takes its
    /// passphrase), or one whose seal was destroyed before its change was
    /// confirmed. Neither releases a secret, so the wallet is not a PIN
    /// wallet and asks for its passphrase.
    pub(crate) async fn pin_slot(
        &self,
        dir: &Path,
        vault_id: Option<Vec<u8>>,
    ) -> Result<Option<Slot>, AppError> {
        let Some(vault_id) = vault_id else {
            return Ok(None);
        };
        let store = self.store();
        let index_dir = dir.to_owned();
        let id = hex::encode(&vault_id);
        let label = blocking(move || {
            let Some(index) = read_index(&index_dir, SlotKind::Pin)? else {
                return Ok(None);
            };
            let Some(label) = index.slot_of(&id).map(str::to_owned) else {
                return Ok(None);
            };
            if index.superseding && label == index.slot {
                match store.key_state(&label) {
                    Ok(DeviceKeyState::Present) => {}
                    Ok(_) | Err(DeviceStoreError::KeyLost(_)) => return Ok(None),
                    Err(e) => return Err(e),
                }
            }
            Ok(Some(label))
        })
        .await?;
        Ok(label.map(|label| Slot {
            label,
            vault_id,
            dir: dir.to_owned(),
        }))
    }

    pub(crate) async fn availability(&self) -> Result<DeviceAvailability, AppError> {
        let store = self.store();
        blocking(move || Ok(store.availability())).await
    }

    /// Whether this is a phone, where a PIN's last attempt can destroy a key. Any answer but
    /// "not a phone build" is one, an error too.
    pub(crate) async fn on_phone(&self) -> bool {
        cfg!(mobile)
            || !matches!(
                self.availability().await,
                Ok(DeviceAvailability {
                    reason: Some(DeviceUnavailableReason::NotSupported),
                    ..
                })
            )
    }

    /// `encrypted` and `quick_unlock_enrolled` are the vault's status; `cap`
    /// what a PIN's last attempt may do.
    pub(crate) async fn status(
        &self,
        dir: &Path,
        vault_id: Option<Vec<u8>>,
        encrypted: bool,
        quick_unlock_enrolled: bool,
        cap: Cap,
    ) -> Result<DeviceUnlockStatus, AppError> {
        let store = self.store();
        let mut availability = blocking({
            let store = Arc::clone(&store);
            move || Ok(store.availability())
        })
        .await?;
        // Without the secure hardware (or the OS) a PIN's items need, the device lock's keys can't
        // be made either: that is why, whatever the lock screen, and a screen lock would not help.
        // Only an answer the probe already gave: a status never starts, waits on or queues behind it.
        let (pin_reason, pin_unknown) = match self.pin_known() {
            PinProbe::Cannot(reason) => (Some(reason), false),
            PinProbe::Can => (None, false),
            PinProbe::Unknown => (None, true),
        };
        if let Some(r @ (DeviceUnavailableReason::NoHardware | DeviceUnavailableReason::OsTooOld)) =
            pin_reason
        {
            availability.reason = Some(r);
        }
        // Whether the slot's key is there; `None` for a state that can't be
        // read, other than a key the store says is lost.
        let present = |slot: Option<&Slot>| {
            let store = Arc::clone(&store);
            let label = slot.map(|s| s.label.clone());
            async move {
                let Some(label) = label else {
                    return Some(false);
                };
                match blocking(move || store.key_state(&label)).await {
                    Ok(state) => Some(state == DeviceKeyState::Present),
                    Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => Some(false),
                    Err(_) => None,
                }
            }
        };
        // A PIN wallet first: a device slot left by an interrupted "device lock -> PIN" is
        // superseded by it. An index that can't be read is a PIN wallet whose PIN is lost.
        if encrypted {
            let pin = match self.pin_slot(dir, vault_id.clone()).await {
                Ok(slot) => slot.map(Ok),
                Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => Some(Err(())),
                Err(e) => return Err(e),
            };
            if let Some(pin) = pin {
                let state = match &pin {
                    Ok(slot) => self.pin_state(slot, cap).await?,
                    Err(()) => PinState {
                        destroyed: true,
                        ..PinState::default()
                    },
                };
                let biometric = self.slot(dir, SlotKind::PinBiometric, vault_id).await;
                let biometric_present = match biometric {
                    _ if state.destroyed => Some(false),
                    Ok(slot) => present(slot.as_ref()).await,
                    Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => Some(false),
                    Err(_) => None,
                };
                return Ok(DeviceUnlockStatus {
                    available: availability.available(),
                    reason: availability.reason,
                    biometrics: availability.biometrics,
                    protected: true,
                    // A PIN that can't open the wallet (invalidated, or gone on a
                    // wallet never backed up), while the biometric item still
                    // opens it, is not a lost wallet; nor while that item can't be read.
                    key_lost: (state.destroyed || state.invalidated)
                        && biometric_present == Some(false),
                    biometric_unlock: biometric_present == Some(true),
                    pin: true,
                    pin_wait_secs: state.wait_secs,
                    pin_attempts_left: state.attempts_left,
                    pin_length: state.length,
                    pin_reason,
                    pin_unknown,
                    new_pin_due: None,
                    start_over_due: None,
                    earlier_backup: None,
                });
            }
        }
        // An index that can't be read is a device-protected vault whose key is lost, never a
        // passphrase vault.
        let (protected, key_lost) = if encrypted {
            match self.slot(dir, SlotKind::Device, vault_id.clone()).await {
                Ok(Some(slot)) => (true, present(Some(&slot)).await == Some(false)),
                Ok(None) => (false, false),
                Err(e) if e.code_str() == AppCode::DeviceUnlockKeyLost.as_str() => (true, true),
                Err(e) => return Err(e),
            }
        } else {
            (false, false)
        };
        let biometric = if !protected && encrypted && quick_unlock_enrolled {
            self.slot(dir, SlotKind::Biometric, vault_id)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let biometric_unlock = present(biometric.as_ref()).await == Some(true);
        Ok(DeviceUnlockStatus {
            available: availability.available(),
            reason: availability.reason,
            biometrics: availability.biometrics,
            protected,
            key_lost,
            biometric_unlock,
            pin: false,
            pin_wait_secs: None,
            pin_attempts_left: None,
            pin_length: None,
            pin_reason,
            pin_unknown,
            new_pin_due: None,
            start_over_due: None,
            earlier_backup: None,
        })
    }

    /// Shows the prompt and returns the secret of `slot`. One prompt at a
    /// time: a second call waits for the first.
    pub(crate) async fn read(
        &self,
        slot: &Slot,
        prompt: DevicePrompt,
    ) -> Result<DeviceSecret, AppError> {
        let prompt = prompt.checked()?;
        let _one = self.prompt.lock().await;
        let store = self.store();
        let label = slot.label.clone();
        blocking(move || DeviceSecret::from_store(store.get(&label, &prompt)?)).await
    }

    /// The phone's own lock (biometrics, or its passcode), asked for nothing but a yes. A phone
    /// without a lock has nothing to ask. One whose store can't show the prompt refuses.
    pub(crate) async fn confirm_owner(&self, prompt: DevicePrompt) -> Result<(), AppError> {
        let prompt = prompt.checked()?;
        let _one = self.prompt.lock().await;
        let store = self.store();
        blocking(move || match store.availability().reason {
            Some(DeviceUnavailableReason::NoSecureLockScreen) => Ok(()),
            Some(reason) => Err(DeviceStoreError::Unavailable(reason)),
            None => store.confirm(&prompt),
        })
        .await
    }

    /// The phone has a lock of its own that this app can ask. [`Self::confirm_owner`] alone lets a
    /// phone without one through.
    pub(crate) async fn require_phone_lock(&self) -> Result<(), AppError> {
        match self.availability().await?.reason {
            None => Ok(()),
            Some(reason) => Err(DeviceStoreError::Unavailable(reason).into()),
        }
    }

    /// `secret` in a new `kind` slot, after the prompt; returns its label.
    /// The index is set to name it as pending (with `previous`, the slot it
    /// replaces, and `replaces`, the id of the vault the new one will
    /// replace) before the store is written, so a crash leaves a record of
    /// what to clean up.
    pub(crate) async fn create(
        &self,
        dir: &Path,
        kind: SlotKind,
        previous: Option<Slot>,
        replaces: Option<&[u8]>,
        secret: &DeviceSecret,
        prompt: DevicePrompt,
    ) -> Result<String, AppError> {
        let prompt = prompt.checked()?;
        let _one = self.prompt.lock().await;
        let store = self.store();
        let availability = blocking({
            let store = Arc::clone(&store);
            move || Ok(store.availability())
        })
        .await?;
        if let Some(reason) = availability.reason {
            return Err(DeviceStoreError::Unavailable(reason).into());
        }
        if kind == SlotKind::Biometric && !availability.biometrics {
            return Err(
                DeviceStoreError::Unavailable(DeviceUnavailableReason::NoBiometrics).into(),
            );
        }
        let label = new_label(kind)?;
        let index = Index {
            version: INDEX_VERSION,
            slot: label.clone(),
            vault_id: None,
            previous: previous.map(|p| Entry {
                slot: p.label,
                vault_id: hex::encode(p.vault_id),
            }),
            replaces: replaces.map(hex::encode),
            superseding: false,
            from_device: false,
        };
        let dir = dir.to_owned();
        let stored = blocking({
            let label = label.clone();
            let value = Zeroizing::new(secret.0.to_vec());
            move || {
                write_index(&dir, kind, &index)
                    .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
                if let Err(e) = store.put(&label, &value, &prompt) {
                    // Nothing uses the slot: back to the index before it.
                    let restored = match index.previous {
                        Some(p) => write_index(
                            &dir,
                            kind,
                            &Index {
                                version: INDEX_VERSION,
                                slot: p.slot,
                                vault_id: Some(p.vault_id),
                                previous: None,
                                replaces: None,
                                superseding: false,
                                from_device: false,
                            },
                        ),
                        None => remove_index(&dir, kind),
                    };
                    if let Err(r) = restored {
                        tracing::warn!(error = %r, "the device-unlock index was not restored");
                    }
                    let _ = store.delete(&label);
                    return Err(e);
                }
                Ok(())
            }
        })
        .await;
        stored.map(|()| label)
    }

    /// The vault the new slot was made for exists: record its id and delete
    /// the slot it replaced. A failure here leaves the slot pending, which
    /// still resolves to it. Whether it was recorded.
    pub(crate) async fn commit(
        &self,
        dir: &Path,
        kind: SlotKind,
        label: String,
        vault_id: Vec<u8>,
    ) -> bool {
        let store = self.store();
        let dir = dir.to_owned();
        let done = blocking(move || {
            let old = read_index(&dir, kind)?;
            write_index(
                &dir,
                kind,
                &Index {
                    version: INDEX_VERSION,
                    slot: label.clone(),
                    vault_id: Some(hex::encode(&vault_id)),
                    previous: None,
                    replaces: None,
                    superseding: false,
                    from_device: false,
                },
            )
            .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
            for stale in old.iter().flat_map(Index::labels).filter(|l| *l != label) {
                if let Err(e) = delete_slot(&*store, stale) {
                    tracing::warn!(error = %e, "a replaced device-unlock slot was not deleted");
                }
            }
            Ok(())
        })
        .await;
        if let Err(e) = &done {
            tracing::warn!(error = %e, "the device-unlock slot stays pending");
        }
        done.is_ok()
    }

    /// The new slot's vault was not made: delete the slot and restore the
    /// index it replaced.
    pub(crate) async fn abandon(&self, dir: &Path, kind: SlotKind, label: String) {
        let store = self.store();
        let dir = dir.to_owned();
        let done = blocking(move || {
            if let Some(index) = read_index(&dir, kind)?
                && index.slot == label
                && index.vault_id.is_none()
            {
                let restored = match index.previous {
                    Some(p) => write_index(
                        &dir,
                        kind,
                        &Index {
                            version: INDEX_VERSION,
                            slot: p.slot,
                            vault_id: Some(p.vault_id),
                            previous: None,
                            replaces: None,
                            superseding: false,
                            from_device: false,
                        },
                    ),
                    None => remove_index(&dir, kind),
                };
                restored
                    .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
            }
            delete_slot(&*store, &label).map(|_| ())
        })
        .await;
        if let Err(e) = done {
            tracing::warn!(error = %e, "an unused device-unlock slot was not cleaned up");
        }
    }

    /// The network's vault no longer uses its `kind` slot (it got a
    /// passphrase, was replaced, was deleted, or biometric unlock was turned
    /// off): removes the index, then every slot it named. The index goes
    /// first, so a failed delete leaves an unreferenced entry, never an
    /// index naming a slot that no longer opens the vault.
    pub(crate) async fn forget(&self, dir: &Path, kind: SlotKind) -> Result<(), AppError> {
        self.forget_where(dir, kind, |_| true).await.map(|_| ())
    }

    /// Marks (`on`) or unmarks `slot` as about to stop opening its vault (an
    /// "Add a passphrase" is changing the vault's passphrase). Only the
    /// index's own slot is marked: marking another one (a recovery's
    /// previous slot) is refused. Either way the mark is plain: a "Set a PIN"
    /// mark's device origin ([`PinMark::FromDevice`]) goes, as only a device
    /// slot already forgotten could have used it. Whether it was marked
    /// before. The caller holds [`Self::changes`].
    pub(crate) async fn mark_superseding(
        &self,
        dir: &Path,
        kind: SlotKind,
        slot: &Slot,
        on: bool,
    ) -> Result<bool, AppError> {
        let dir = dir.to_owned();
        let label = slot.label.clone();
        blocking(move || {
            let Some(mut index) = read_index(&dir, kind)? else {
                return Ok(false);
            };
            let was = index.superseding;
            if index.slot != label {
                return if on {
                    Err(DeviceStoreError::Failed(
                        "the device slot is still being replaced".into(),
                    ))
                } else {
                    Ok(was)
                };
            }
            if was == on && !index.from_device {
                return Ok(was);
            }
            index.superseding = on;
            index.from_device = false;
            write_index(&dir, kind, &index)
                .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
            Ok(was)
        })
        .await
    }

    /// How `slot`, the PIN index's own slot, is marked ([`PinMark::Unmarked`]
    /// for any other).
    pub(crate) async fn pin_mark(&self, dir: &Path, slot: &Slot) -> Result<PinMark, AppError> {
        let dir = dir.to_owned();
        let label = slot.label.clone();
        blocking(move || {
            Ok(match read_index(&dir, SlotKind::Pin)? {
                Some(i) if i.slot == label && i.superseding && i.from_device => PinMark::FromDevice,
                Some(i) if i.slot == label && i.superseding => PinMark::Superseding,
                _ => PinMark::Unmarked,
            })
        })
        .await
    }

    /// The index file as it is, to put back with [`Self::restore_index`]
    /// (one that can't be read is kept as it is, never dropped).
    pub(crate) async fn index_bytes(
        &self,
        dir: &Path,
        kind: SlotKind,
    ) -> Result<Option<Vec<u8>>, AppError> {
        let path = index_path(dir, kind);
        blocking(move || match std::fs::read(&path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(DeviceStoreError::Failed(format!(
                "{}: {e}",
                kind.index_file()
            ))),
        })
        .await
    }

    /// Whether the index is back as it was.
    pub(crate) async fn restore_index(&self, dir: &Path, kind: SlotKind, bytes: Vec<u8>) -> bool {
        let dir = dir.to_owned();
        let done = blocking(move || {
            write_index_bytes(&dir, kind, &bytes)
                .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))
        })
        .await;
        if let Err(e) = done {
            tracing::warn!(error = %e, "the device-unlock index was not put back");
            return false;
        }
        true
    }

    /// A PIN slot marked by "Set a PIN" on a device-lock wallet
    /// ([`PinMark::FromDevice`]) whose seal the next wrong PIN destroys, or
    /// destroyed: the mark goes, so the wallet reads as a destroyed PIN wallet
    /// rather than the device lock it replaced. Whether it went. Reached from
    /// the grant commands too, which don't hold [`Self::changes`], and from
    /// the attempt that may destroy the seal (before it) as well as after it.
    /// It rewrites the index only while it still names this slot marked from
    /// the device, read again just before the rename: a writer it could race
    /// (an unlock's clear, a commit, PIN recovery's new index or its commit,
    /// another of these unmarks) leaves a changed index, which it keeps.
    pub(crate) async fn unmark_from_device(
        &self,
        dir: &Path,
        slot: &Slot,
    ) -> Result<bool, AppError> {
        let dir = dir.to_owned();
        let label = slot.label.clone();
        blocking(move || unmark_pin_from_device(&dir, &label)).await
    }

    /// A device slot whose secret the vault refused, unmarked, on a wallet with
    /// no PIN slot: set aside, so the wallet asks for its passphrase. Its index
    /// is renamed (`device-unlock.refused.<label>.json`, so one set aside
    /// before stays deletable) and its entry kept: it may be the only key to an
    /// earlier copy of the vault file, until a wipe or a new vault
    /// ([`Self::forget_set_aside`]). Only while the index still gives `slot` as
    /// its vault's. Whether it went. The caller holds [`Self::changes`].
    pub(crate) async fn retire_refused_device(
        &self,
        dir: &Path,
        slot: &Slot,
    ) -> Result<bool, AppError> {
        let dir = dir.to_owned();
        let id = hex::encode(&slot.vault_id);
        let label = slot.label.clone();
        blocking(move || {
            let Some(index) = read_index(&dir, SlotKind::Device)? else {
                return Ok(false);
            };
            if index.superseding || index.slot != label || index.slot_of(&id) != Some(&*label) {
                return Ok(false);
            }
            let from = index_path(&dir, SlotKind::Device);
            let to = dir.join(format!("{REFUSED_DEVICE_INDEX}{label}.json"));
            let renamed = {
                #[cfg(windows)]
                {
                    dw_fs::rename_write_through(&from, &to, true)
                }
                #[cfg(not(windows))]
                {
                    std::fs::rename(&from, &to).and_then(|()| std::fs::File::open(&dir)?.sync_all())
                }
            };
            renamed.map_err(|e| {
                DeviceStoreError::Failed(format!("{REFUSED_DEVICE_INDEX}json: {e}"))
            })?;
            Ok(true)
        })
        .await
    }

    /// Device slots set aside ([`Self::retire_refused_device`]) go: each one's
    /// entries, then its file, which stays while an entry could not be
    /// deleted or its labels could not be read, so a later call tries again.
    /// `keep`: `None` deletes every one (a wipe, a new vault, a recovery);
    /// a vault id deletes only those recorded for another vault (a start
    /// after one of those could not finish). A file that can't be read still
    /// names its entry by its file name, or stays. Carries on past a failure
    /// and answers the first. The
    /// caller holds [`Self::changes`], or the session slot of a session no
    /// command has reached yet.
    pub(crate) async fn forget_set_aside(
        &self,
        dir: &Path,
        keep: Option<Vec<u8>>,
    ) -> Result<(), AppError> {
        let store = self.store();
        let dir = dir.to_owned();
        blocking(move || {
            let failed = |e: std::io::Error| {
                DeviceStoreError::Failed(format!("{REFUSED_DEVICE_INDEX}json: {e}"))
            };
            let names = match std::fs::read_dir(&dir) {
                Ok(names) => names,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(failed(e)),
            };
            let keep = keep.map(hex::encode);
            let mut first = None;
            for name in names {
                let path = match name {
                    Ok(name) => name.path(),
                    Err(e) => {
                        first.get_or_insert(failed(e));
                        continue;
                    }
                };
                let Some(file) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| is_set_aside(n))
                else {
                    continue;
                };
                let index = std::fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Index>(&b).ok());
                let doomed = match (&keep, &index) {
                    (None, _) => true,
                    (Some(id), Some(i)) => i.vault_id.as_ref().is_some_and(|v| v != id),
                    (Some(_), None) => false,
                };
                if !doomed {
                    continue;
                }
                let mut labels: Vec<&str> = index
                    .iter()
                    .flat_map(Index::labels)
                    .filter(|l| SlotKind::Device.owns(l))
                    .collect();
                if let Some(named) = set_aside_label(file)
                    && !labels.contains(&named)
                {
                    labels.push(named);
                }
                let mut kept = index.is_none() && labels.is_empty();
                for label in labels {
                    if let Err(e) = delete_slot(&*store, label) {
                        tracing::warn!(error = %e, "a set-aside device slot was not deleted");
                        first.get_or_insert(e);
                        kept = true;
                    }
                }
                if kept {
                    first.get_or_insert_with(|| {
                        DeviceStoreError::Failed(format!("{file}: unreadable, its entry unknown"))
                    });
                    continue;
                }
                match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        first.get_or_insert(failed(e));
                    }
                    _ => {}
                }
            }
            first.map_or(Ok(()), Err)
        })
        .await
    }

    /// [`Self::forget`], only while the index still gives `slot` as its
    /// vault's and marks it superseding: a slot whose secret no longer opens
    /// the vault because its passphrase changed goes. Any other refusal
    /// (a damaged vault file) keeps it. Whether it went.
    pub(crate) async fn forget_superseded(
        &self,
        dir: &Path,
        kind: SlotKind,
        slot: &Slot,
    ) -> Result<bool, AppError> {
        let id = hex::encode(&slot.vault_id);
        let label = slot.label.clone();
        self.forget_where(dir, kind, move |index| {
            index.is_some_and(|i| {
                i.superseding && i.slot == label && i.slot_of(&id) == Some(&*label)
            })
        })
        .await
    }

    /// Whether the device index names `vault_id`'s slot as its own and marked superseding: read
    /// without the change lock, so a typed unlock looks further ([`Self::forget_keyless_mark`])
    /// only then. A read that fails is no.
    pub(crate) async fn device_mark_set(&self, dir: &Path, vault_id: Option<Vec<u8>>) -> bool {
        let Some(vault_id) = vault_id else {
            return false;
        };
        let id = hex::encode(&vault_id);
        let dir = dir.to_owned();
        blocking(move || read_index(&dir, SlotKind::Device))
            .await
            .ok()
            .flatten()
            .is_some_and(|i| i.superseding && i.slot_of(&id) == Some(&*i.slot))
    }

    /// A typed passphrase just opened the vault `vault_id`: a device index that still names its
    /// slot as marked superseding, with that slot's key gone, is an "Add a passphrase" that
    /// landed, so the index and that slot go. A `previous` slot it names is left in the store,
    /// where it opens nothing. Whether they went. The caller holds [`Self::changes`].
    pub(crate) async fn forget_keyless_mark(
        &self,
        dir: &Path,
        vault_id: Option<Vec<u8>>,
    ) -> Result<bool, AppError> {
        let Some(vault_id) = vault_id else {
            return Ok(false);
        };
        let id = hex::encode(&vault_id);
        let marked = |i: &Index, id: &str| i.superseding && i.slot_of(id) == Some(&*i.slot);
        let index = blocking({
            let dir = dir.to_owned();
            move || read_index(&dir, SlotKind::Device)
        })
        .await?;
        let Some(label) = index.filter(|i| marked(i, &id)).map(|i| i.slot) else {
            return Ok(false);
        };
        if !self.key_gone(&label).await {
            return Ok(false);
        }
        let store = self.store();
        let dir = dir.to_owned();
        blocking(move || {
            let index = read_index(&dir, SlotKind::Device)?;
            if !index
                .as_ref()
                .is_some_and(|i| marked(i, &id) && i.slot == label)
            {
                return Ok(false);
            }
            remove_index(&dir, SlotKind::Device).map_err(|e| {
                DeviceStoreError::Failed(format!("{}: {e}", SlotKind::Device.index_file()))
            })?;
            if let Err(e) = delete_slot(&*store, &label) {
                tracing::warn!(error = %e, "a device-unlock slot was not deleted");
            }
            Ok(true)
        })
        .await
    }

    async fn forget_where(
        &self,
        dir: &Path,
        kind: SlotKind,
        which: impl FnOnce(Option<&Index>) -> bool + Send + 'static,
    ) -> Result<bool, AppError> {
        #[cfg(test)]
        if *self.forget_fails.lock().unwrap() == Some(kind) {
            return Err(DeviceStoreError::Failed("stopped before the slot went".into()).into());
        }
        let store = self.store();
        let dir = dir.to_owned();
        blocking(move || {
            let index = match read_index(&dir, kind) {
                Ok(index) => index,
                Err(DeviceStoreError::KeyLost(_)) => None,
                Err(e) => return Err(e),
            };
            if !which(index.as_ref()) {
                return Ok(false);
            }
            remove_index(&dir, kind)
                .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
            for label in index.iter().flat_map(Index::labels) {
                if let Err(e) = delete_slot(&*store, label) {
                    tracing::warn!(error = %e, "a device-unlock slot was not deleted");
                }
            }
            Ok(true)
        })
        .await
    }
}

/// A PIN slot's device-bound items in the store, its attempt record bound
/// to the install mark of the slot's data directory.
struct StoreItems<'a> {
    store: &'a dyn DeviceSecretStore,
    label: &'a str,
    record: String,
    mark: [u8; pin_unlock::MARK_LEN],
}

impl<'a> StoreItems<'a> {
    fn new(
        store: &'a dyn DeviceSecretStore,
        label: &'a str,
        dir: &Path,
    ) -> Result<Self, DeviceStoreError> {
        Ok(Self {
            store,
            label,
            record: pin_record_label(label),
            mark: install_mark(dir)?,
        })
    }
}

impl PinItems for StoreItems<'_> {
    fn read_record(&self) -> Result<Option<Zeroizing<Vec<u8>>>, DeviceStoreError> {
        // A `KeyLost` goes up: `pin_unlock::current_record` asks the store's state before it
        // believes it.
        let stored = self.store.get_bound(&self.record)?;
        Ok(pin_unlock::unbind_record(&stored, &self.mark).map(|r| Zeroizing::new(r.to_vec())))
    }
    fn write_record(&self, record: &[u8]) -> Result<(), DeviceStoreError> {
        self.store
            .put_bound(&self.record, &pin_unlock::bind_record(record, &self.mark))
    }
    fn read_seal(&self) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
        self.store.get_bound(self.label)
    }
    fn seal_state(&self) -> Result<DeviceKeyState, DeviceStoreError> {
        self.store.key_state(self.label)
    }
    fn record_state(&self) -> Result<DeviceKeyState, DeviceStoreError> {
        self.store.key_state(&self.record)
    }
    fn destroy(&self) -> Result<(), DeviceStoreError> {
        self.store.delete(self.label)?;
        self.store.delete(&self.record).map(|_| ())
    }
}

/// A refused PIN as the renderer reads it (docs/design/MOBILE-UNLOCK.md,
/// "App PIN": error codes).
pub(crate) fn pin_error(r: PinRefusal) -> AppError {
    match r {
        PinRefusal::Wrong { attempts_left } => {
            AppError::app(AppCode::PinWrong, "wrong PIN").with(ErrorData::PinWrong {
                attempts_left: (attempts_left < pin_unlock::PIN_MAX_ATTEMPTS)
                    .then_some(attempts_left),
            })
        }
        PinRefusal::Wait { secs } => {
            AppError::app(AppCode::PinWait, "wrong PINs: wait").with(ErrorData::RetryAfter { secs })
        }
        PinRefusal::Length { digits } => AppError::app(
            AppCode::PinRejected,
            format!("this wallet's PIN has {digits} digits"),
        ),
        PinRefusal::Destroyed => AppError::app(
            AppCode::PinDestroyed,
            "the PIN is gone: restore with the recovery phrase",
        ),
        PinRefusal::Invalidated => AppError::app(
            AppCode::PinInvalidated,
            "the store invalidated the PIN's key: the PIN can't open this wallet again",
        ),
        PinRefusal::Store(DeviceStoreError::Unavailable(_)) => {
            AppError::app(AppCode::PinUnavailable, "this device can't keep an app PIN")
        }
        PinRefusal::Store(e) => e.into(),
    }
}

/// A store that can't hold a PIN item answers `app.pin_unavailable`, as an
/// attempt does.
fn pin_unavailable(e: AppError) -> AppError {
    if e.code_str() == AppCode::DeviceUnlockUnsupported.as_str()
        || e.code_str() == AppCode::DeviceUnlockUnavailable.as_str()
    {
        AppError::app(AppCode::PinUnavailable, e.message)
    } else {
        e
    }
}

fn pin_store_error(e: DeviceStoreError) -> AppError {
    match e {
        DeviceStoreError::Unavailable(_) => AppError::app(
            AppCode::PinUnavailable,
            format!("this device can't keep an app PIN: {e}"),
        ),
        e => e.into(),
    }
}

/// What a PIN slot says without a PIN: whether the PIN can still open it,
/// why not, and the wait before the next attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PinState {
    /// On a backed-up wallet ([`Cap::Destroys`]) the PIN is gone: its last
    /// attempt failed, or the store says the seal's entry is missing. The
    /// biometric item goes too, and only the recovery phrase helps.
    pub destroyed: bool,
    /// No PIN can open the seal again, and nothing was deleted: the store
    /// invalidated the seal's key, or, while a phrase was never backed up
    /// ([`Cap::Waits`]), the seal's entry is missing. A biometric item may
    /// still open the wallet and set a new PIN.
    pub invalidated: bool,
    pub wait_secs: Option<u64>,
    /// See [`DeviceUnlockStatus::pin_attempts_left`].
    pub attempts_left: Option<u32>,
    /// See [`DeviceUnlockStatus::pin_length`].
    pub length: Option<u32>,
}

/// The length the last seal read or written under a label says, for the
/// process: a status is read often, and a seal's length changes only with a
/// seal this process writes. Held across that write and across a read, so a
/// read never keeps what a write just replaced.
#[derive(Default)]
struct SealLength(Mutex<Option<(String, usize)>>);

impl SealLength {
    fn of(&self, items: &dyn PinItems, label: &str) -> Option<usize> {
        let mut known = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, digits)) = known.as_ref().filter(|(l, _)| l == label) {
            return Some(*digits);
        }
        let digits = match items.read_seal() {
            Ok(sealed) => pin_unlock::seal_digits(&sealed)?,
            Err(e) => {
                tracing::warn!(error = %e, "the PIN's length was not read");
                return None;
            }
        };
        *known = Some((label.to_owned(), digits));
        Some(digits)
    }

    fn write(
        &self,
        write: impl FnOnce() -> Result<(), DeviceStoreError>,
    ) -> Result<(), DeviceStoreError> {
        let mut known = self.0.lock().unwrap_or_else(|p| p.into_inner());
        *known = None;
        write()
    }
}

impl DeviceUnlock {
    /// Puts the clock PIN waits run on in place (tests).
    pub fn install_clock(&self, clock: Arc<dyn BootClock>) {
        *self.clock.write().unwrap_or_else(|p| p.into_inner()) = clock;
    }

    fn clock(&self) -> Arc<dyn BootClock> {
        Arc::clone(&self.clock.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// A new PIN slot holding `secret` sealed under `pin`: the index names
    /// it as pending first (as [`Self::create`] does), then the attempt
    /// record is written, then the seal, so a seal never exists without its
    /// record. No prompt. `mark` writes it already marked ([`PinMark`]): a
    /// marked slot whose seal is not there reads as no PIN, so a crash before
    /// the seal leaves the wallet as it was.
    pub(crate) async fn create_pin(
        &self,
        dir: &Path,
        previous: Option<Slot>,
        replaces: Option<&[u8]>,
        secret: &DeviceSecret,
        pin: &str,
        mark: PinMark,
    ) -> Result<String, AppError> {
        let _one = self.prompt.lock().await;
        self.write_pin(dir, previous, replaces, secret, pin, mark)
            .await
    }

    /// [`Self::create_pin`] in a `turn` the caller already has, for a PIN written only because of
    /// what was read under it. The slot is marked and stands alone in the index.
    pub(crate) async fn create_pin_in(
        &self,
        _turn: &PinTurn<'_>,
        dir: &Path,
        secret: &DeviceSecret,
        pin: &str,
    ) -> Result<String, AppError> {
        self.write_pin(dir, None, None, secret, pin, PinMark::Superseding)
            .await
    }

    /// [`Self::create_pin`] in a `turn` the caller already has.
    pub(crate) async fn create_pin_replacing(
        &self,
        _turn: &PinTurn<'_>,
        dir: &Path,
        previous: Option<Slot>,
        replaces: Option<&[u8]>,
        secret: &DeviceSecret,
        pin: &str,
    ) -> Result<String, AppError> {
        self.write_pin(dir, previous, replaces, secret, pin, PinMark::Unmarked)
            .await
    }

    async fn write_pin(
        &self,
        dir: &Path,
        previous: Option<Slot>,
        replaces: Option<&[u8]>,
        secret: &DeviceSecret,
        pin: &str,
        mark: PinMark,
    ) -> Result<String, AppError> {
        let store = self.store();
        let label = new_label(SlotKind::Pin)?;
        let sealed = {
            let pin = Zeroizing::new(pin.to_owned());
            let secret = DeviceSecret::from_key(Zeroizing::new(secret.bytes().to_vec()))?;
            let label = label.clone();
            blocking(move || pin_unlock::seal(&pin, &secret, &label)).await?
        };
        let index = Index {
            version: INDEX_VERSION,
            slot: label.clone(),
            vault_id: None,
            previous: previous.map(|p| Entry {
                slot: p.label,
                vault_id: hex::encode(p.vault_id),
            }),
            replaces: replaces.map(hex::encode),
            superseding: mark != PinMark::Unmarked,
            from_device: mark == PinMark::FromDevice,
        };
        let dir = dir.to_owned();
        let kind = SlotKind::Pin;
        let stored = blocking({
            let label = label.clone();
            move || {
                let items = StoreItems::new(&*store, &label, &dir)?;
                write_index(&dir, kind, &index)
                    .map_err(|e| DeviceStoreError::Failed(format!("{}: {e}", kind.index_file())))?;
                let written = items
                    .write_record(&AttemptRecord::default().encode())
                    .and_then(|()| store.put_bound(&label, &sealed));
                if let Err(e) = written {
                    let restored = match index.previous {
                        Some(p) => write_index(
                            &dir,
                            kind,
                            &Index {
                                version: INDEX_VERSION,
                                slot: p.slot,
                                vault_id: Some(p.vault_id),
                                previous: None,
                                replaces: None,
                                superseding: false,
                                from_device: false,
                            },
                        ),
                        None => remove_index(&dir, kind),
                    };
                    if let Err(r) = restored {
                        tracing::warn!(error = %r, "the PIN index was not restored");
                    }
                    let _ = delete_slot(&*store, &label);
                    return Err(e);
                }
                Ok(())
            }
        })
        .await;
        stored.map_err(pin_unavailable)?;
        Ok(label)
    }

    /// One PIN attempt on `slot` (src/pin_unlock.rs `attempt`): counted
    /// before the PIN is tried, refused during a wait, the items destroyed at
    /// the cap. The PIN is zeroed when this returns.
    /// `cap` says whether the last attempt destroys (every wallet backed
    /// up) or only waits, as read in this `turn`.
    pub(crate) async fn pin_attempt(
        &self,
        _turn: &PinTurn<'_>,
        slot: &Slot,
        pin: Zeroizing<String>,
        cap: Cap,
    ) -> Result<DeviceSecret, AppError> {
        let store = self.store();
        let clock = self.clock();
        let label = slot.label.clone();
        let dir = slot.dir.clone();
        let spent = Arc::clone(&self.spent);
        let result = tauri::async_runtime::spawn_blocking(move || {
            let items = StoreItems::new(&*store, &label, &dir).map_err(PinRefusal::Store)?;
            // The attempt that may destroy the seal never runs on a slot still marked from the
            // device lock: the mark goes first, or nothing is tried.
            if cap == Cap::Destroys {
                let (record, _) = pin_unlock::record_now(&items, &*clock, &label, cap)?;
                if record.failures + 1 >= pin_unlock::PIN_MAX_ATTEMPTS {
                    // Before it is tried: nothing after can miss it.
                    (spent.lock().unwrap_or_else(|p| p.into_inner())).insert(label.clone());
                    unmark_pin_from_device(&dir, &label).map_err(PinRefusal::Store)?;
                }
            }
            let secret = pin_unlock::attempt(&items, &*clock, &pin, &label, cap)?;
            (spent.lock().unwrap_or_else(|p| p.into_inner())).remove(&label);
            Ok(secret)
        })
        .await
        .map_err(|e| AppError::app(AppCode::DeviceUnlockFailed, format!("store task: {e}")))?;
        result.map_err(pin_error)
    }

    /// Seals `secret` under `pin` in `slot` in place of what it held (change
    /// PIN). The store replaces the entry atomically, so a crash leaves the
    /// old seal or the new one. The attempt that released `secret` reset the
    /// record already; this resets it again, and a failure there only logs,
    /// since the new PIN is in force.
    pub(crate) async fn reseal_pin(
        &self,
        slot: &Slot,
        secret: &DeviceSecret,
        pin: &str,
    ) -> Result<(), AppError> {
        let _one = self.prompt.lock().await;
        let store = self.store();
        let pin = Zeroizing::new(pin.to_owned());
        let secret = DeviceSecret::from_key(Zeroizing::new(secret.bytes().to_vec()))?;
        let label = slot.label.clone();
        let dir = slot.dir.clone();
        let length = Arc::clone(&self.seal_length);
        blocking(move || {
            let items = StoreItems::new(&*store, &label, &dir)?;
            let sealed = pin_unlock::seal(&pin, &secret, &label)?;
            length.write(|| store.put_bound(&label, &sealed))?;
            if let Err(e) = items.write_record(&AttemptRecord::default().encode()) {
                tracing::warn!(error = %e, "the PIN attempt record was not reset");
            }
            Ok(())
        })
        .await
        .map_err(pin_unavailable)
    }

    /// `slot`'s state without a PIN, under `cap` (whether the last attempt
    /// destroys).
    pub(crate) async fn pin_state(&self, slot: &Slot, cap: Cap) -> Result<PinState, AppError> {
        let store = self.store();
        let clock = self.clock();
        let label = slot.label.clone();
        let dir = slot.dir.clone();
        let length = Arc::clone(&self.seal_length);
        tauri::async_runtime::spawn_blocking(move || {
            match store.key_state(&label).map_err(pin_store_error)? {
                DeviceKeyState::Present => {}
                // A gone seal is a destroyed PIN only on a backed-up wallet
                // (`pin_unlock::lost_seal`).
                seal => {
                    let gone = seal == DeviceKeyState::Missing;
                    let invalidated = !gone || cap == Cap::Waits;
                    return Ok(PinState {
                        destroyed: gone && cap == Cap::Destroys,
                        invalidated,
                        length: invalidated
                            .then(|| u32::try_from(pin_unlock::SHORTEST_PIN).ok())
                            .flatten(),
                        ..PinState::default()
                    });
                }
            }
            let items = StoreItems::new(&*store, &label, &dir).map_err(pin_store_error)?;
            let (record, now) =
                pin_unlock::record_now(&items, &*clock, &label, cap).map_err(pin_error)?;
            let record = record.under(cap);
            let destroyed = cap == Cap::Destroys && record.failures >= pin_unlock::PIN_MAX_ATTEMPTS;
            let wait = record.wait_secs(now);
            let left = record.attempts_left();
            Ok(PinState {
                destroyed,
                invalidated: false,
                wait_secs: (wait > 0 && !destroyed).then_some(wait),
                attempts_left: (cap == Cap::Destroys
                    && !destroyed
                    && left < pin_unlock::PIN_MAX_ATTEMPTS)
                    .then_some(left),
                length: length
                    .of(&items, &label)
                    .and_then(|digits| u32::try_from(digits).ok()),
            })
        })
        .await
        .map_err(|e| AppError::app(AppCode::DeviceUnlockFailed, format!("store task: {e}")))?
    }

    /// Whether wrong PINs may have destroyed `slot` in this process: a last attempt was made on it
    /// and did not succeed. Certain for a vault that is open now: its PIN opened it, or its
    /// biometric item with the PIN there, since this process started.
    pub(crate) fn may_be_spent(&self, slot: &Slot) -> bool {
        (self.spent.lock().unwrap_or_else(|p| p.into_inner())).contains(&slot.label)
    }

    /// `slot` was made for a vault write of `session` that failed: the vault may still take the
    /// secret before it. A new session reads the vault from disk, and its answer counts again.
    pub(crate) fn is_unproven(&self, session: &NetworkSession, slot: &Slot) -> bool {
        self.settled(session).is_err()
            && (self.unproven.lock().unwrap_or_else(|p| p.into_inner())).contains_key(&slot.label)
    }

    /// `slot` holds a new PIN that may be in force on disk, while `session` still opens with the old
    /// passphrase: tried there it would only count as wrong, and the count would write the old file back.
    /// Unlike an unproven one it is no lost key: the old passphrase opens this session's vault.
    pub(crate) fn is_untried(&self, session: &NetworkSession, slot: &Slot) -> bool {
        self.settled(session).is_err()
            && self
                .untried
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                == Some(&slot.label)
    }

    pub(crate) fn hold_untried(&self, label: String) {
        *self.untried.lock().unwrap_or_else(|p| p.into_inner()) = Some(label);
    }

    pub(crate) fn hold_unproven(&self, label: String, replaces: Vec<Slot>) {
        (self.unproven.lock().unwrap_or_else(|p| p.into_inner())).insert(label, replaces);
    }

    /// The vault of `session`, opened by the phone, was to get another credential, and that write failed:
    /// once the store has lost the key too, a new PIN is due until one is in force or another vault takes
    /// its place. The marked slot alone would read as none, on a vault with a typed passphrase.
    pub(crate) fn await_new_pin(&self, session: &Arc<NetworkSession>, pin: bool) {
        *self.awaiting.lock().unwrap_or_else(|p| p.into_inner()) =
            session.vault().vault_id().map(|vault| Awaiting {
                session: Arc::downgrade(session),
                vault,
                pin,
            });
    }

    /// See [`Self::await_new_pin`]; whether it was a PIN wallet.
    pub(crate) fn awaits_new_pin(&self, session: &NetworkSession) -> Option<bool> {
        if self.settled(session).is_ok() {
            return None;
        }
        let held = self.awaiting.lock().unwrap_or_else(|p| p.into_inner());
        held.as_ref()
            .filter(|a| {
                (a.session.upgrade()).is_some_and(|of| std::ptr::eq(Arc::as_ptr(&of), session))
                    && session.vault().vault_id().as_ref() == Some(&a.vault)
            })
            .map(|a| a.pin)
    }

    /// A new PIN was due on `session`'s open vault when a phrase that was not backed up was shown
    /// (`revealLostPhrase`): backing it up does not take the new PIN away. The next time a PIN or
    /// the phone opens the vault, or a new PIN is in force, that is over.
    pub(crate) fn keep_new_pin(&self, session: &NetworkSession) {
        *self.new_pin_stays.lock().unwrap_or_else(|p| p.into_inner()) = session.vault().vault_id();
    }

    pub(crate) fn release_new_pin(&self) {
        *self.new_pin_stays.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.kept.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Nothing on the phone opens `session`'s open vault any more, and the index that said so was replaced
    /// and could not be put back: without this it would read as a vault with a passphrase somebody knows.
    /// Over when a new PIN is in force, a credential opens the vault, or another vault takes its place.
    pub(crate) fn keep_way(&self, session: &Arc<NetworkSession>, way: KeptWay) {
        *self.kept.lock().unwrap_or_else(|p| p.into_inner()) =
            session.vault().vault_id().map(|vault| Kept {
                session: Arc::downgrade(session),
                vault,
                way,
            });
    }

    pub(crate) fn kept_way(&self, session: &NetworkSession) -> Option<KeptWay> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.as_ref()
            .filter(|k| {
                (k.session.upgrade()).is_some_and(|of| std::ptr::eq(Arc::as_ptr(&of), session))
                    && session.vault().vault_id().as_ref() == Some(&k.vault)
            })
            .map(|k| k.way)
    }

    pub(crate) fn new_pin_stays(&self, session: &NetworkSession) -> bool {
        let kept = self.new_pin_stays.lock().unwrap_or_else(|p| p.into_inner());
        kept.is_some() && *kept == session.vault().vault_id()
    }

    /// All a new PIN takes the place of: the slots the index names, and what an unproven one was
    /// to replace.
    pub(crate) async fn pin_slots_to_replace(
        &self,
        dir: &Path,
        vault_id: &[u8],
    ) -> Result<Vec<Slot>, AppError> {
        let index = blocking({
            let dir = dir.to_owned();
            move || read_index(&dir, SlotKind::Pin)
        })
        .await?;
        let unproven = self.unproven.lock().unwrap_or_else(|p| p.into_inner());
        let mut all = Vec::new();
        for label in index.iter().flat_map(Index::labels) {
            all.extend(unproven.get(label).cloned().unwrap_or_default());
            all.push(Slot {
                label: label.to_owned(),
                vault_id: vault_id.to_owned(),
                dir: dir.to_owned(),
            });
        }
        Ok(all)
    }

    /// Whether the PIN slot `label` opens with `pin`, as read back from the store: asked before
    /// the vault goes by it. Counts nothing.
    pub(crate) async fn reads_back(
        &self,
        _turn: &PinTurn<'_>,
        label: &str,
        pin: &Zeroizing<String>,
        secret: &DeviceSecret,
    ) -> Result<(), AppError> {
        let store = self.store();
        let (label, pin) = (label.to_owned(), pin.clone());
        let expected = Zeroizing::new(secret.bytes().to_vec());
        blocking(move || {
            let kept = pin_unlock::open(&pin, &store.get_bound(&label)?, &label);
            match kept {
                Ok(kept) if kept.bytes() == &expected[..] => Ok(()),
                _ => Err(DeviceStoreError::Failed(
                    "the new PIN's entry does not read back".into(),
                )),
            }
        })
        .await
    }

    /// Deletes `slot`'s entry, whose key is lost and which no index names any more.
    pub(crate) async fn drop_slot(&self, slot: &Slot) {
        let store = self.store();
        let label = slot.label.clone();
        if let Err(e) = blocking(move || delete_slot(&*store, &label)).await {
            tracing::warn!(error = %e, "a slot whose key is lost was not deleted");
        }
    }

    /// What the store says of `slot`'s entry and key, without a prompt.
    pub(crate) async fn key_state(&self, slot: &Slot) -> Result<DeviceKeyState, AppError> {
        let store = self.store();
        let label = slot.label.clone();
        blocking(move || store.key_state(&label)).await
    }

    /// The PIN wallet's secret behind the biometric prompt.
    pub(crate) async fn read_pin_biometric(
        &self,
        slot: &Slot,
        prompt: DevicePrompt,
    ) -> Result<DeviceSecret, AppError> {
        self.read(slot, prompt).await
    }
}

/// The phone's store: tauri-plugin-dw-device's secure store (Android
/// Keystore, iOS Keychain).
#[cfg(mobile)]
pub mod native {
    use tauri::{AppHandle, Runtime};
    use tauri_plugin_dw_device::secure_store::{KeyState, Prompt, SecureStoreExt as _, StoreError};

    use super::*;

    pub struct MobileStore<R: Runtime>(pub AppHandle<R>);

    fn reason(code: &str) -> DeviceUnavailableReason {
        match code {
            "notSupported" => DeviceUnavailableReason::NotSupported,
            "noSecureLockScreen" => DeviceUnavailableReason::NoSecureLockScreen,
            "osTooOld" => DeviceUnavailableReason::OsTooOld,
            "noBiometrics" => DeviceUnavailableReason::NoBiometrics,
            _ => DeviceUnavailableReason::NoHardware,
        }
    }

    fn error(e: StoreError) -> DeviceStoreError {
        match e {
            StoreError::Unavailable(code) => DeviceStoreError::Unavailable(reason(&code)),
            StoreError::Cancelled => DeviceStoreError::Cancelled,
            StoreError::LockedOut { permanent } => DeviceStoreError::LockedOut { permanent },
            StoreError::KeyLost(why) => DeviceStoreError::KeyLost(why),
            StoreError::Timeout => DeviceStoreError::Timeout,
            StoreError::Failed(why) => DeviceStoreError::Failed(why),
        }
    }

    /// Device-bound entries (`dw-pin`) show no prompt; the native side
    /// ignores this.
    const BOUND_PROMPT: Prompt<'static> = Prompt {
        title: "",
        subtitle: None,
        cancel: "",
    };

    fn prompt(p: &DevicePrompt) -> Prompt<'_> {
        Prompt {
            title: &p.title,
            subtitle: p.subtitle.as_deref(),
            cancel: &p.cancel,
        }
    }

    impl<R: Runtime> DeviceSecretStore for MobileStore<R> {
        fn availability(&self) -> DeviceAvailability {
            match self.0.secure_store().availability() {
                Ok(a) => DeviceAvailability {
                    reason: a.reason.as_deref().map(reason),
                    biometrics: a.biometrics,
                },
                Err(e) => {
                    tracing::warn!(error = %e, "the secure store did not answer");
                    DeviceAvailability::unavailable(DeviceUnavailableReason::NoHardware)
                }
            }
        }

        fn key_state(&self, label: &str) -> Result<DeviceKeyState, DeviceStoreError> {
            Ok(
                match self.0.secure_store().key_state(label).map_err(error)? {
                    KeyState::Present => DeviceKeyState::Present,
                    KeyState::Missing => DeviceKeyState::Missing,
                    KeyState::Invalidated => DeviceKeyState::Invalidated,
                },
            )
        }

        fn put(
            &self,
            label: &str,
            secret: &[u8],
            p: &DevicePrompt,
        ) -> Result<(), DeviceStoreError> {
            self.0
                .secure_store()
                .put(label, secret, &prompt(p), PROMPT_TIMEOUT)
                .map_err(error)
        }

        fn get(
            &self,
            label: &str,
            p: &DevicePrompt,
        ) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
            self.0
                .secure_store()
                .get(label, &prompt(p), PROMPT_TIMEOUT)
                .map_err(error)
        }

        fn confirm(&self, p: &DevicePrompt) -> Result<(), DeviceStoreError> {
            self.0
                .secure_store()
                .confirm(&prompt(p), PROMPT_TIMEOUT)
                .map_err(error)
        }

        fn delete(&self, label: &str) -> Result<bool, DeviceStoreError> {
            self.0.secure_store().delete(label).map_err(error)
        }

        fn put_bound(&self, label: &str, bytes: &[u8]) -> Result<(), DeviceStoreError> {
            self.0
                .secure_store()
                .put(label, bytes, &BOUND_PROMPT, PROMPT_TIMEOUT)
                .map_err(error)
        }

        fn get_bound(&self, label: &str) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
            self.0
                .secure_store()
                .get(label, &BOUND_PROMPT, PROMPT_TIMEOUT)
                .map_err(error)
        }

        fn probe_bound(&self, label: &str, write: bool) -> Result<bool, DeviceStoreError> {
            self.0.secure_store().probe(label, write).map_err(error)
        }

        fn name(&self) -> &'static str {
            "mobile-secure-store"
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A scripted store: the native bridge's outcomes without a phone.

    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use super::*;

    /// What the next prompt does.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Outcome {
        Pass,
        Cancel,
        LockOut,
        Timeout,
        /// The ciphertext no longer authenticates.
        Corrupt,
        /// The store returns these bytes instead of the secret.
        Return(Vec<u8>),
        /// The store refuses once its key is made, though it was available
        /// (Android: a key outside secure hardware).
        Refuse(DeviceUnavailableReason),
    }

    #[derive(Default)]
    pub struct FakeStore {
        pub entries: Mutex<HashMap<String, Zeroizing<Vec<u8>>>>,
        pub invalidated: Mutex<Vec<String>>,
        pub unreadable: Mutex<Vec<String>>,
        pub script: Mutex<VecDeque<Outcome>>,
        pub prompts: Mutex<Vec<String>>,
        pub last_prompt: Mutex<Option<DevicePrompt>>,
        pub reason: Mutex<Option<DeviceUnavailableReason>>,
        pub no_biometrics: Mutex<bool>,
        pub state_error: Mutex<Option<DeviceStoreError>>,
        /// The next device-bound reads of labels with this prefix fail so.
        pub bound_failures: Mutex<VecDeque<(String, DeviceStoreError)>>,
        /// The next device-bound writes of labels with this prefix fail so, and keep nothing.
        pub bound_write_failures: Mutex<VecDeque<(String, DeviceStoreError)>>,
        /// The process ends at this device-bound write from now (1: the next
        /// one), before it is written: nothing after it in that task runs.
        pub stop_at_bound_write: Mutex<Option<usize>>,
        /// Runs once, right after this device-bound write from now (1: the
        /// next one) is written.
        #[allow(clippy::type_complexity)]
        pub after_bound_write: Mutex<Option<(usize, Box<dyn FnOnce() + Send>)>>,
        /// Becomes `state_error` once a device-bound write has gone through.
        pub state_error_after_put_bound: Mutex<Option<DeviceStoreError>>,
        /// Device-bound items are refused as `noHardware` (the Android emulator's
        /// software KeyMint), whatever the lock screen.
        pub no_bound_hardware: Mutex<bool>,
        /// Deleting these labels fails, as a store that refuses.
        pub refuse_delete: Mutex<Vec<String>>,
        /// Writes of the PIN probe's item so far.
        pub probes: Mutex<usize>,
        /// The next PIN probes fail so, before anything else is asked.
        pub probe_failures: Mutex<VecDeque<DeviceStoreError>>,
        /// Runs once, inside the next PIN probe's write (another store installed meanwhile).
        #[allow(clippy::type_complexity)]
        pub during_probe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        /// Every call runs on one worker, one at a time, as the phone's store does: Android's
        /// single-thread executor, iOS's serial queue.
        pub serial: Mutex<bool>,
        main_worker: Mutex<()>,
        probe_worker: Mutex<()>,
        /// The next system prompt stays open until this is sent to, or [`HELD`] passes.
        prompt_gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        /// The next PIN probe's write holds its worker until this is sent to, or [`HELD`] passes.
        pub probe_gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        /// A held probe's write is parked now.
        probe_parked: Mutex<bool>,
        /// Calls that waited a second or more for the main worker.
        main_slow_waits: Mutex<usize>,
    }

    /// How long a held probe holds its worker: far longer than any status or unlock may take.
    pub const HELD: std::time::Duration = std::time::Duration::from_secs(300);

    impl FakeStore {
        pub fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        pub fn then(&self, outcome: Outcome) {
            self.script.lock().unwrap().push_back(outcome);
        }

        /// The main worker, while the store is serial.
        fn on_main(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
            if !*self.serial.lock().unwrap_or_else(|p| p.into_inner()) {
                return None;
            }
            let asked = std::time::Instant::now();
            let main = self.main_worker.lock().unwrap_or_else(|p| p.into_inner());
            if asked.elapsed() >= std::time::Duration::from_secs(1) {
                *self
                    .main_slow_waits
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) += 1;
            }
            Some(main)
        }

        /// Writes of the PIN probe's item so far.
        pub fn probe_count(&self) -> usize {
            *self.probes.lock().unwrap_or_else(|p| p.into_inner())
        }

        /// A held probe's write is parked, holding its worker.
        pub fn probe_held(&self) -> bool {
            *self.probe_parked.lock().unwrap_or_else(|p| p.into_inner())
        }

        /// Calls that waited a second or more for the main worker, as one queued behind a probe
        /// holding it would.
        pub fn main_slow_waits(&self) -> usize {
            *self
                .main_slow_waits
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        }

        /// A serial store whose next PIN probe never answers while the returned sender lives.
        pub fn hold_probes(&self) -> std::sync::mpsc::Sender<()> {
            *self.serial.lock().unwrap() = true;
            let (tx, rx) = std::sync::mpsc::channel();
            *self.probe_gate.lock().unwrap() = Some(rx);
            tx
        }

        /// The next system prompt stays open while the returned sender lives.
        pub fn hold_prompt(&self) -> std::sync::mpsc::Sender<()> {
            let (tx, rx) = std::sync::mpsc::channel();
            *self.prompt_gate.lock().unwrap() = Some(rx);
            tx
        }

        pub fn prompt_count(&self) -> usize {
            self.prompts.lock().unwrap().len()
        }

        pub fn set_unavailable(&self, reason: Option<DeviceUnavailableReason>) {
            *self.reason.lock().unwrap() = reason;
        }

        /// A new fingerprint or face was enrolled: biometric-only keys are
        /// invalidated, the phone-lock ones are not.
        pub fn enroll_new_biometric(&self) {
            let labels: Vec<String> = self
                .entries
                .lock()
                .unwrap()
                .keys()
                .filter(|l| SlotKind::Biometric.owns(l) || SlotKind::PinBiometric.owns(l))
                .cloned()
                .collect();
            self.invalidated.lock().unwrap().extend(labels);
        }

        /// The screen lock was removed: every key that needs an
        /// authentication is invalidated (device-bound ones need none).
        pub fn remove_screen_lock(&self) {
            self.set_unavailable(Some(DeviceUnavailableReason::NoSecureLockScreen));
            let labels: Vec<String> = self
                .entries
                .lock()
                .unwrap()
                .keys()
                .filter(|l| !l.starts_with("dw-pin"))
                .cloned()
                .collect();
            self.invalidated.lock().unwrap().extend(labels);
        }

        fn remove(&self, label: &str) -> Result<bool, DeviceStoreError> {
            if self
                .refuse_delete
                .lock()
                .unwrap()
                .iter()
                .any(|l| l == label)
            {
                return Err(DeviceStoreError::Failed(
                    "the store refused the delete".into(),
                ));
            }
            self.invalidated.lock().unwrap().retain(|l| l != label);
            Ok(self.entries.lock().unwrap().remove(label).is_some())
        }

        fn bound_write(&self, label: &str, bytes: &[u8]) -> Result<(), DeviceStoreError> {
            {
                let mut failures = self.bound_write_failures.lock().unwrap();
                let next = failures
                    .iter()
                    .position(|(prefix, _)| label.starts_with(prefix));
                if let Some(at) = next {
                    return Err(failures.remove(at).unwrap().1);
                }
            }
            assert!(valid_label(label), "{label}");
            if label == super::PIN_PROBE {
                *self.probes.lock().unwrap_or_else(|p| p.into_inner()) += 1;
                let during = self.during_probe.lock().unwrap().take();
                if let Some(during) = during {
                    during();
                }
                let gate = self.probe_gate.lock().unwrap().take();
                if let Some(gate) = gate {
                    *self.probe_parked.lock().unwrap_or_else(|p| p.into_inner()) = true;
                    let _ = gate.recv_timeout(HELD);
                    *self.probe_parked.lock().unwrap_or_else(|p| p.into_inner()) = false;
                }
                if let Some(e) = self.probe_failures.lock().unwrap().pop_front() {
                    return Err(e);
                }
            }
            if *self.no_bound_hardware.lock().unwrap() {
                return Err(DeviceStoreError::Unavailable(
                    DeviceUnavailableReason::NoHardware,
                ));
            }
            if let Some(reason) = *self.reason.lock().unwrap()
                && reason != DeviceUnavailableReason::NoSecureLockScreen
                && reason != DeviceUnavailableReason::NoBiometrics
            {
                return Err(DeviceStoreError::Unavailable(reason));
            }
            // The PIN probe is not one of a flow's writes: the hooks below count those.
            if label == super::PIN_PROBE {
                self.entries
                    .lock()
                    .unwrap()
                    .insert(label.to_owned(), Zeroizing::new(bytes.to_vec()));
                return Ok(());
            }
            {
                let mut stop = self.stop_at_bound_write.lock().unwrap();
                if let Some(n) = *stop {
                    *stop = (n > 1).then(|| n - 1);
                    if n == 1 {
                        drop(stop);
                        panic!("the process ended before writing {label}");
                    }
                }
            }
            self.entries
                .lock()
                .unwrap()
                .insert(label.to_owned(), Zeroizing::new(bytes.to_vec()));
            if let Some(e) = self.state_error_after_put_bound.lock().unwrap().take() {
                *self.state_error.lock().unwrap() = Some(e);
            }
            let then = {
                let mut after = self.after_bound_write.lock().unwrap();
                match after.as_mut() {
                    Some((n, _)) if *n > 1 => {
                        *n -= 1;
                        None
                    }
                    _ => after.take().map(|(_, run)| run),
                }
            };
            if let Some(run) = then {
                run();
            }
            Ok(())
        }

        fn prompt(&self, label: &str, prompt: &DevicePrompt) -> Result<(), DeviceStoreError> {
            assert!(valid_label(label), "{label}");
            if self.invalidated.lock().unwrap().iter().any(|l| l == label) {
                return Err(DeviceStoreError::KeyLost(
                    "key permanently invalidated".into(),
                ));
            }
            self.ask(prompt)
        }

        fn ask(&self, prompt: &DevicePrompt) -> Result<(), DeviceStoreError> {
            if let Some(reason) = *self.reason.lock().unwrap() {
                return Err(DeviceStoreError::Unavailable(reason));
            }
            self.prompts.lock().unwrap().push(prompt.title.clone());
            *self.last_prompt.lock().unwrap() = Some(prompt.clone());
            let gate = self.prompt_gate.lock().unwrap().take();
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(HELD);
            }
            match self
                .script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Outcome::Pass)
            {
                Outcome::Pass | Outcome::Return(_) | Outcome::Corrupt => Ok(()),
                Outcome::Cancel => Err(DeviceStoreError::Cancelled),
                Outcome::LockOut => Err(DeviceStoreError::LockedOut { permanent: false }),
                Outcome::Timeout => Err(DeviceStoreError::Timeout),
                Outcome::Refuse(reason) => Err(DeviceStoreError::Unavailable(reason)),
            }
        }
    }

    impl DeviceSecretStore for FakeStore {
        fn availability(&self) -> DeviceAvailability {
            let _main = self.on_main();
            DeviceAvailability {
                reason: *self.reason.lock().unwrap(),
                biometrics: !*self.no_biometrics.lock().unwrap(),
            }
        }

        fn key_state(&self, label: &str) -> Result<DeviceKeyState, DeviceStoreError> {
            let _main = self.on_main();
            if let Some(e) = self.state_error.lock().unwrap().clone() {
                return Err(e);
            }
            if self.unreadable.lock().unwrap().iter().any(|l| l == label) {
                return Err(DeviceStoreError::Failed("the store does not answer".into()));
            }
            if self.invalidated.lock().unwrap().iter().any(|l| l == label) {
                return Ok(DeviceKeyState::Invalidated);
            }
            Ok(if self.entries.lock().unwrap().contains_key(label) {
                DeviceKeyState::Present
            } else {
                DeviceKeyState::Missing
            })
        }

        fn put(
            &self,
            label: &str,
            secret: &[u8],
            prompt: &DevicePrompt,
        ) -> Result<(), DeviceStoreError> {
            let _main = self.on_main();
            self.prompt(label, prompt)?;
            self.entries
                .lock()
                .unwrap()
                .insert(label.to_owned(), Zeroizing::new(secret.to_vec()));
            Ok(())
        }

        fn get(
            &self,
            label: &str,
            prompt: &DevicePrompt,
        ) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
            let _main = self.on_main();
            let peeked = self.script.lock().unwrap().front().cloned();
            self.prompt(label, prompt)?;
            match peeked {
                Some(Outcome::Corrupt) => {
                    return Err(DeviceStoreError::KeyLost("tag mismatch".into()));
                }
                Some(Outcome::Return(bytes)) => return Ok(Zeroizing::new(bytes)),
                _ => {}
            }
            self.entries
                .lock()
                .unwrap()
                .get(label)
                .cloned()
                .ok_or_else(|| DeviceStoreError::KeyLost("no entry".into()))
        }

        fn confirm(&self, prompt: &DevicePrompt) -> Result<(), DeviceStoreError> {
            let _main = self.on_main();
            self.ask(prompt)
        }

        fn delete(&self, label: &str) -> Result<bool, DeviceStoreError> {
            let _main = self.on_main();
            self.remove(label)
        }

        fn name(&self) -> &'static str {
            "fake"
        }

        fn put_bound(&self, label: &str, bytes: &[u8]) -> Result<(), DeviceStoreError> {
            let _main = self.on_main();
            self.bound_write(label, bytes)
        }

        // probe-worker:start
        fn probe_bound(&self, label: &str, write: bool) -> Result<bool, DeviceStoreError> {
            let _probe = self.probe_worker.lock().unwrap_or_else(|p| p.into_inner());
            if write {
                self.bound_write(label, &[0; 32])?;
            }
            match self.remove(label) {
                Ok(_) => Ok(false),
                Err(_) if write => Ok(true),
                Err(e) => Err(e),
            }
        }
        // probe-worker:end

        fn get_bound(&self, label: &str) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
            let _main = self.on_main();
            assert!(valid_label(label), "{label}");
            {
                let mut failures = self.bound_failures.lock().unwrap();
                if let Some(at) = failures
                    .iter()
                    .position(|(prefix, _)| label.starts_with(prefix.as_str()))
                {
                    return Err(failures.remove(at).unwrap().1);
                }
            }
            if self.invalidated.lock().unwrap().iter().any(|l| l == label) {
                return Err(DeviceStoreError::KeyLost(
                    "key permanently invalidated".into(),
                ));
            }
            self.entries
                .lock()
                .unwrap()
                .get(label)
                .cloned()
                .ok_or_else(|| DeviceStoreError::KeyLost("no entry".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(n: u8) -> String {
        format!("dw-unlock-{}", hex::encode([n; 16]))
    }

    /// Writers of one index at once never tear it or fail on each other's temporary file:
    /// 200 rounds each of 8 and 16 at the same instant leave one of their indexes whole.
    #[test]
    fn writers_of_one_index_at_once_take_turns() {
        for writers in [8u8, 16] {
            for round in 0..200 {
                let dir = tempfile::tempdir().unwrap();
                let start = std::sync::Arc::new(std::sync::Barrier::new(writers.into()));
                let threads: Vec<_> = (0..writers)
                    .map(|n| {
                        let (dir, start) = (dir.path().to_owned(), std::sync::Arc::clone(&start));
                        std::thread::spawn(move || {
                            let index = Index {
                                version: INDEX_VERSION,
                                slot: format!("dw-pin-{}", hex::encode([n; 16])),
                                vault_id: Some("00".repeat(32)),
                                previous: None,
                                replaces: None,
                                superseding: n % 2 == 0,
                                from_device: false,
                            };
                            start.wait();
                            write_index(&dir, SlotKind::Pin, &index)
                        })
                    })
                    .collect();
                for (n, t) in threads.into_iter().enumerate() {
                    t.join().unwrap().unwrap_or_else(|e| {
                        panic!("{writers} writers, round {round}, writer {n}: {e}")
                    });
                }
                let last = read_index(dir.path(), SlotKind::Pin).unwrap().unwrap();
                assert!(
                    SlotKind::Pin.owns(&last.slot),
                    "{writers}/{round}: {last:?}"
                );
            }
        }
    }

    /// An index written between the unmark's read and its rename (PIN recovery's new one) is
    /// kept; with nothing in between, the mark goes.
    #[test]
    fn an_unmark_keeps_an_index_written_since_it_read() {
        let dir = tempfile::tempdir().unwrap();
        let pin = format!("dw-pin-{}", hex::encode([1; 16]));
        let marked = Index {
            version: INDEX_VERSION,
            slot: pin.clone(),
            vault_id: Some("00".repeat(32)),
            previous: None,
            replaces: None,
            superseding: true,
            from_device: true,
        };
        let recovered = Index {
            slot: format!("dw-pin-{}", hex::encode([2; 16])),
            vault_id: None,
            replaces: Some("00".repeat(32)),
            superseding: false,
            from_device: false,
            ..marked.clone()
        };
        write_index(dir.path(), SlotKind::Pin, &marked).unwrap();
        let unmarked = unmark_pin_from_device_after(dir.path(), &pin, || {
            write_index(dir.path(), SlotKind::Pin, &recovered).unwrap()
        });
        assert!(!unmarked.unwrap());
        assert_eq!(
            read_index(dir.path(), SlotKind::Pin).unwrap(),
            Some(recovered)
        );
        write_index(dir.path(), SlotKind::Pin, &marked).unwrap();
        assert!(unmark_pin_from_device(dir.path(), &pin).unwrap());
        let index = read_index(dir.path(), SlotKind::Pin).unwrap().unwrap();
        assert!(!index.superseding && !index.from_device);
    }

    #[test]
    fn labels_are_checked() {
        assert!(valid_label(&label(1)));
        assert!(!valid_label("dw-unlock-"));
        assert!(!valid_label(&format!("dw-unlock-{}", "A".repeat(32))));
        let bio = format!("dw-biounlock-{}", hex::encode([1; 16]));
        assert!(valid_label(&bio));
        assert!(SlotKind::Biometric.owns(&bio) && !SlotKind::Device.owns(&bio));
        assert!(SlotKind::Device.owns(&label(1)) && !SlotKind::Biometric.owns(&label(1)));
        assert!(!valid_label(&format!("x{}", label(1))));
        assert!(!valid_label(&format!("{}0", label(1))));
    }

    #[test]
    fn the_passphrase_is_the_secret_in_hex() {
        let s = DeviceSecret::from_store(Zeroizing::new((0..32).collect())).unwrap();
        assert_eq!(
            &s.passphrase()[..],
            b"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
        );
        assert!(matches!(
            DeviceSecret::from_store(Zeroizing::new(vec![0; 31])),
            Err(DeviceStoreError::KeyLost(_))
        ));
    }

    #[test]
    fn a_vault_resolves_to_its_recorded_previous_or_pending_slot() {
        let committed = Index {
            version: 1,
            slot: label(1),
            vault_id: Some("aa".into()),
            previous: None,
            replaces: None,
            superseding: false,
            from_device: false,
        };
        assert_eq!(committed.slot_of("aa"), Some(&*label(1)));
        assert_eq!(committed.slot_of("bb"), None);

        let recovering = Index {
            version: 1,
            slot: label(2),
            vault_id: None,
            previous: Some(Entry {
                slot: label(1),
                vault_id: "aa".into(),
            }),
            replaces: Some("aa".into()),
            superseding: false,
            from_device: false,
        };
        // The recovery did not commit: the old vault keeps its slot.
        assert_eq!(recovering.slot_of("aa"), Some(&*label(1)));
        assert!(recovering.has_unfinished_recovery("aa"));
        // It committed, then the process stopped before the id was written.
        assert_eq!(recovering.slot_of("cc"), Some(&*label(2)));
        assert!(!recovering.has_unfinished_recovery("cc"));

        let changing_pin = Index {
            replaces: None,
            ..recovering
        };
        assert!(!changing_pin.has_unfinished_recovery("aa"));

        // A recovery from a passphrase vault that has not written its vault: the passphrase vault
        // is not device-protected.
        let from_passphrase = Index {
            version: 1,
            slot: label(2),
            vault_id: None,
            previous: None,
            replaces: Some("aa".into()),
            superseding: false,
            from_device: false,
        };
        assert_eq!(from_passphrase.slot_of("aa"), None);
        assert_eq!(from_passphrase.slot_of("cc"), Some(&*label(2)));
    }

    #[test]
    fn the_index_round_trips_and_refuses_foreign_labels() {
        let dir = dw_testutil::private_tempdir();
        assert_eq!(read_index(dir.path(), SlotKind::Device).unwrap(), None);
        let index = Index {
            version: 1,
            slot: label(3),
            vault_id: Some("aa".into()),
            previous: None,
            replaces: None,
            superseding: false,
            from_device: false,
        };
        write_index(dir.path(), SlotKind::Device, &index).unwrap();
        assert_eq!(
            read_index(dir.path(), SlotKind::Device).unwrap(),
            Some(index)
        );

        std::fs::write(
            index_path(dir.path(), SlotKind::Device),
            br#"{"version":1,"slot":"../../etc/passwd","vaultId":null}"#,
        )
        .unwrap();
        assert!(matches!(
            read_index(dir.path(), SlotKind::Device),
            Err(DeviceStoreError::KeyLost(_))
        ));
        std::fs::write(index_path(dir.path(), SlotKind::Device), b"{").unwrap();
        assert!(matches!(
            read_index(dir.path(), SlotKind::Device),
            Err(DeviceStoreError::KeyLost(_))
        ));
        remove_index(dir.path(), SlotKind::Device).unwrap();
        remove_index(dir.path(), SlotKind::Device).unwrap();
        assert_eq!(read_index(dir.path(), SlotKind::Device).unwrap(), None);

        // Each kind's index names only its own kind's labels.
        let bio = Index {
            version: 1,
            slot: format!("dw-biounlock-{}", hex::encode([3; 16])),
            vault_id: Some("aa".into()),
            previous: None,
            replaces: None,
            superseding: false,
            from_device: false,
        };
        write_index(dir.path(), SlotKind::Biometric, &bio).unwrap();
        assert_eq!(
            read_index(dir.path(), SlotKind::Biometric).unwrap(),
            Some(bio.clone())
        );
        write_index(dir.path(), SlotKind::Device, &bio).unwrap();
        assert!(matches!(
            read_index(dir.path(), SlotKind::Device),
            Err(DeviceStoreError::KeyLost(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_index_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dw_testutil::private_tempdir();
        let index = Index {
            version: 1,
            slot: label(4),
            vault_id: None,
            previous: None,
            replaces: None,
            superseding: false,
            from_device: false,
        };
        write_index(dir.path(), SlotKind::Device, &index).unwrap();
        let mode = std::fs::metadata(index_path(dir.path(), SlotKind::Device))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn prompts_need_text_that_fits() {
        let ok = DevicePrompt {
            title: "Unlock".into(),
            subtitle: None,
            cancel: "Cancel".into(),
            language: None,
        };
        assert!(ok.clone().checked().is_ok());
        assert!(
            DevicePrompt {
                title: " ".into(),
                ..ok.clone()
            }
            .checked()
            .is_err()
        );
        assert!(
            DevicePrompt {
                cancel: "x".repeat(41),
                ..ok.clone()
            }
            .checked()
            .is_err()
        );
        assert!(
            DevicePrompt {
                subtitle: Some("x".repeat(201)),
                ..ok
            }
            .checked()
            .is_err()
        );
    }

    #[test]
    fn the_desktop_has_no_store() {
        let s = NoDeviceStore;
        assert_eq!(
            s.availability().reason,
            Some(DeviceUnavailableReason::NotSupported)
        );
        let prompt = DevicePrompt {
            title: "t".into(),
            subtitle: None,
            cancel: "c".into(),
            language: None,
        };
        assert!(matches!(
            s.get(&label(1), &prompt),
            Err(DeviceStoreError::Unavailable(_))
        ));
        assert!(matches!(
            s.put(&label(1), b"x", &prompt),
            Err(DeviceStoreError::Unavailable(_))
        ));
    }
}
