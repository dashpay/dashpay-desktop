//! On-disk vault format (`<network dir>/vault/vault.dwv`, JSON).
//!
//! ```text
//! format, vault_id (16 random bytes), network tag, created_at
//! slot_p    passphrase slot: Argon2id params + salt + DEK sealed under the KEK
//!           AAD = "dw-vault/slot-p/v1" ‖ vault_id ‖ network ‖ params ‖ salt
//! slot_o    OS-store slot: where the DEK lives in the OS secret store
//!           (while unencrypted, or until retirement finishes after `encrypt`
//!           deletes the OS-store entry)
//! throttle  failed passphrase attempts (UX throttling, IOS-012; not authenticated)
//! records   record_id → XChaCha20-Poly1305(DEK, payload)
//!           AAD = "dw-vault/record/v1" ‖ vault_id ‖ network ‖ schema_ver ‖ record_id
//! manifest  XChaCha20-Poly1305(DEK, {generation, record_id → SHA-256(nonce ‖ ct),
//!           policy generation})
//!           AAD = "dw-vault/manifest/v1" ‖ vault_id ‖ network
//! ```
//!
//! The manifest makes a deleted, added, swapped or individually rolled-back
//! record detectable; its generation counter (compared with the highest
//! generation this process has seen) detects a whole-file rollback while the
//! app runs. A whole-file rollback across restarts needs a trusted monotonic
//! anchor outside the file and is not detected.
//!
//! The manifest also names the generation at which the quick-unlock policy
//! was last written, and the sealed policy carries the same number, so an
//! older sealed policy put back on its own is refused and a deleted one is
//! noticed (limit 0). A file without it (v0.1.0, v0.2.0, or one an older
//! build rewrote) keeps the old rule: any authentic policy, the default
//! without one.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::VaultError;
use crate::crypto::{KdfParams, Sealed, hex_bytes};

pub(crate) const FORMAT: u32 = 1;
/// Record payload schema version, bound into every record's AAD.
pub(crate) const SCHEMA_VER: u16 = 1;
pub(crate) const FILE_NAME: &str = "vault.dwv";
pub(crate) const TMP_NAME: &str = "vault.dwv.tmp";
/// A vault holds a few dozen small records; anything larger is not ours.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultFile {
    pub format: u32,
    #[serde(with = "hex_bytes")]
    pub vault_id: Vec<u8>,
    pub network: String,
    pub created_at: u64,
    pub slot_p: Option<PassphraseSlot>,
    pub slot_o: Option<OsSlot>,
    pub throttle: Throttle,
    pub manifest: Sealed,
    pub records: BTreeMap<String, Sealed>,
    /// Slot B (quick unlock, M2). Absent in files written before M2 and
    /// while quick unlock is not enrolled; omitted from the file when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_b: Option<QuickUnlockSlot>,
    /// Quick-unlock policy (M2). Kept when slot B is removed, so the
    /// spending limit survives re-enrolment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_unlock: Option<QuickUnlockSettings>,
}

/// Slot B: the DEK sealed under the device's 256-bit wrapping key.
/// Device enrollments additionally bind the generation and passphrase slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QuickUnlockSlot {
    pub wrapped_dek: Sealed,
    pub enrolled_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DeviceSlot {
    pub generation: [u8; 16],
    pub wrapped_backup: Sealed,
}

/// The quick-unlock policy. The plain fields are for display while the
/// vault is locked; `sealed` holds the same two values under the DEK and is
/// the copy `authorize` enforces, so editing the file cannot raise the limit
/// or refresh the passphrase time. AAD = "dw-vault/quick-unlock/v1" ‖
/// vault_id ‖ network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QuickUnlockSettings {
    pub spend_limit_duffs: u64,
    pub last_passphrase_at: Option<u64>,
    pub sealed: Sealed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PassphraseSlot {
    pub kdf: KdfParams,
    #[serde(with = "hex_bytes")]
    pub salt: Vec<u8>,
    pub wrapped_dek: Sealed,
    /// A change set a passphrase the user types: the copies the
    /// app made under earlier ones are to follow it. Part of the write that
    /// sets the passphrase, so a change that never happened leaves none.
    /// `None`: an earlier version wrote the slot, which did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies_follow: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OsSlot {
    #[serde(with = "hex_bytes")]
    pub service: Vec<u8>,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Throttle {
    pub failed_attempts: u32,
    pub last_failure_at: Option<u64>,
}

/// Decrypted manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub generation: u64,
    /// record id → hex SHA-256 of `nonce ‖ ct`.
    pub records: BTreeMap<String, String>,
    /// The generation at which the quick-unlock policy was last written.
    /// Absent until this build writes one; an older build ignores it and
    /// drops it when it rewrites the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<u64>,
}

pub(crate) fn push_field(out: &mut Vec<u8>, field: &[u8]) {
    out.extend_from_slice(&(field.len() as u32).to_le_bytes());
    out.extend_from_slice(field);
}

pub(crate) fn slot_p_aad(vault_id: &[u8], network: &str, kdf: &KdfParams, salt: &[u8]) -> Vec<u8> {
    let mut a = b"dw-vault/slot-p/v1".to_vec();
    push_field(&mut a, vault_id);
    push_field(&mut a, network.as_bytes());
    push_field(&mut a, &kdf.aad_bytes());
    push_field(&mut a, salt);
    a
}

pub(crate) fn record_aad(vault_id: &[u8], network: &str, record_id: &str) -> Vec<u8> {
    let mut a = b"dw-vault/record/v1".to_vec();
    push_field(&mut a, vault_id);
    push_field(&mut a, network.as_bytes());
    push_field(&mut a, &SCHEMA_VER.to_le_bytes());
    push_field(&mut a, record_id.as_bytes());
    a
}

pub(crate) fn manifest_aad(vault_id: &[u8], network: &str) -> Vec<u8> {
    let mut a = b"dw-vault/manifest/v1".to_vec();
    push_field(&mut a, vault_id);
    push_field(&mut a, network.as_bytes());
    a
}

pub(crate) fn slot_b_aad(vault_id: &[u8], network: &str) -> Vec<u8> {
    let mut a = b"dw-vault/slot-b/v1".to_vec();
    push_field(&mut a, vault_id);
    push_field(&mut a, network.as_bytes());
    a
}

pub(crate) fn quick_unlock_aad(vault_id: &[u8], network: &str) -> Vec<u8> {
    let mut a = b"dw-vault/quick-unlock/v1".to_vec();
    push_field(&mut a, vault_id);
    push_field(&mut a, network.as_bytes());
    a
}

/// Manifest digest of one sealed record.
pub(crate) fn record_digest(sealed: &Sealed) -> String {
    let mut h = Sha256::new();
    h.update(&sealed.nonce);
    h.update(&sealed.ct);
    hex::encode(h.finalize())
}

pub(crate) fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Reads and parses the vault file; `Ok(None)` when it does not exist.
pub(crate) fn read(dir: &Path) -> Result<Option<VaultFile>, VaultError> {
    read_at(&file_path(dir))
}

fn read_at(path: &Path) -> Result<Option<VaultFile>, VaultError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.len() > MAX_FILE_BYTES {
        return Err(VaultError::Corrupt(format!(
            "vault file is {} bytes",
            meta.len()
        )));
    }
    let bytes = std::fs::read(path)?;
    let file: VaultFile = serde_json::from_slice(&bytes)
        .map_err(|e| VaultError::Corrupt(format!("vault file does not parse: {e}")))?;
    if file.format != FORMAT {
        return Err(VaultError::Corrupt(format!(
            "unsupported vault format {}",
            file.format
        )));
    }
    if file.vault_id.len() != 16 {
        return Err(VaultError::Corrupt("vault id length".into()));
    }
    Ok(Some(file))
}

/// Creates the vault directory `dir` owner-only (0700), and its missing
/// parents. An existing one loses its group and other permissions; a symlink
/// there is followed but its target left as it is (dw-fs).
pub(crate) fn create_vault_dir(dir: &Path) -> Result<(), VaultError> {
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => dw_fs::create_owned_dir(parent, Path::new(name))?,
        _ => dw_fs::create_private_dir(dir)?,
    }
    Ok(())
}

/// Writes the vault file atomically: temp file (mode 0600), fsync, rename,
/// fsync of the directory (Windows: a move that is written through). A crash
/// leaves either the old or the new file, and `Ok` means that the system reported
/// the new one to be on disk, its name too.
/// An error can come after the rename ([`place`]): then the new file is there all the same.
pub(crate) fn write(dir: &Path, file: &VaultFile) -> Result<(), VaultError> {
    place(dir, file)?;
    sync_placed(dir)
}

/// The first half of [`write`]: once it is `Ok` the file has its name, but a
/// power cut can still bring the one before it back.
pub(crate) fn place(dir: &Path, file: &VaultFile) -> Result<(), VaultError> {
    create_vault_dir(dir)?;
    let bytes = serde_json::to_vec_pretty(file)
        .map_err(|e| VaultError::Internal(format!("serialize vault: {e}")))?;
    let tmp = dir.join(TMP_NAME);
    // A temp file a crash left (or anything else there) is never reused or
    // followed: the new one is created fresh, so it is 0600 from the start.
    remove_if_there(&tmp)?;
    write_new(&tmp, &bytes)?;
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::Move) {
        return Err(std::io::Error::other("injected move failure").into());
    }
    move_file(&tmp, &file_path(dir))?;
    Ok(())
}

/// The second half of [`write`]: the name of a file that [`place`] put there
/// outlasts a power cut.
pub(crate) fn sync_placed(dir: &Path) -> Result<(), VaultError> {
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::DirSync) {
        return Err(std::io::Error::other("injected directory fsync failure").into());
    }
    #[cfg(not(unix))]
    let _ = dir;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Writes a file that is not there yet, its owner's alone, and fsyncs it.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = dw_fs::create_new_private(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// [`write_new`] for a replaced copy, whose name [`sync_dir`] then makes durable. Windows has no fsync of
/// a directory: there the copy gets its name in a move that is written through.
#[cfg(not(windows))]
fn write_copy(_dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_new(path, bytes)
}

#[cfg(windows)]
fn write_copy(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(TMP_NAME);
    remove_if_there(&tmp)?;
    write_new(&tmp, bytes)?;
    dw_fs::rename_write_through(&tmp, path, false)
}

/// Prefix of the copies `Vault::recover_with_mnemonic` keeps of a replaced
/// vault file (`vault.dwv.replaced-<unix seconds>`).
pub(crate) const REPLACED_PREFIX: &str = "vault.dwv.replaced-";

/// Copies the current vault file to `vault.dwv.replaced-<now>` (mode 0600;
/// `-<now>-<n>` when that name is taken, so no earlier copy is replaced)
/// and returns the copy's path. Durable, its name too, before the vault it is
/// a copy of may go: it can be the only one with the keys.
pub(crate) fn keep_replaced_copy(dir: &Path, now: u64) -> Result<PathBuf, VaultError> {
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::KeepCopy) {
        return Err(std::io::Error::other("injected copy failure").into());
    }
    let source = std::fs::read(file_path(dir))?;
    let mut n = 0u32;
    let copy = loop {
        let name = if n == 0 {
            format!("{REPLACED_PREFIX}{now}")
        } else {
            format!("{REPLACED_PREFIX}{now}-{n}")
        };
        let path = dir.join(name);
        match write_copy(dir, &path, &source) {
            Ok(()) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e.into()),
        }
    };
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::KeepCopySync) {
        return Err(std::io::Error::other("injected sync failure").into());
    }
    sync_dir(dir)?;
    Ok(copy)
}

/// Makes a name added to or removed from `dir` durable, where the system can. A
/// folder that is not there has none.
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    match std::fs::File::open(dir) {
        Ok(dir) => dir.sync_all()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// The seconds before each further sync of a folder whose sync failed.
pub(crate) const SYNC_AGAIN_AFTER: [u32; 4] = [1, 10, 60, 600];

/// Syncs again after each of `waits` (in `tick`s) until that holds, and says in
/// the log whether it did. It ends once the vault is not `open` any more.
pub(crate) fn sync_again(
    waits: &[u32],
    tick: Duration,
    open: impl Fn() -> bool,
    sync: impl Fn() -> std::io::Result<()>,
) -> bool {
    let mut last = None;
    for wait in waits {
        for _ in 0..*wait {
            std::thread::sleep(tick);
            if !open() {
                return false;
            }
        }
        match sync() {
            Ok(()) => {
                tracing::debug!("the vault folder is synced");
                return true;
            }
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        tracing::warn!(error = %e, "the vault folder was not synced: a power cut may undo the last change");
    }
    false
}

/// How many replaced copies are in `dir`. A directory that can't be read
/// counts none.
pub(crate) fn replaced_copies(dir: &Path) -> u32 {
    std::fs::read_dir(dir).map_or(0, |entries| {
        let n = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(REPLACED_PREFIX))
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    })
}

/// The vault file's name while a wipe is under way.
const WIPING_NAME: &str = "vault.dwv.wiping";

/// Prefix of a replaced copy's name while a wipe is under way.
const WIPING_PREFIX: &str = "vault.dwv.wiping-";

/// The files in `dir` whose names start with `prefix`, with the rest of each name.
fn named(dir: &Path, prefix: &str) -> std::io::Result<Vec<(PathBuf, String)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Some(rest) = entry.file_name().to_string_lossy().strip_prefix(prefix) {
            found.push((entry.path(), rest.to_owned()));
        }
    }
    Ok(found)
}

/// [`remove_all`], and the replaced copies too. Everything is moved out of the way
/// first: until that is on disk nothing is deleted, and a failure moves it all
/// back. From then on the wipe holds: what can't be deleted now goes at the next
/// start ([`finish_wipe`]), as when the app ends in between.
pub(crate) fn remove_all_and_copies(dir: &Path) -> Result<(), VaultError> {
    let mut moved = Vec::new();
    if let Err(e) = set_aside(dir, &mut moved) {
        for (from, to) in moved.iter().rev() {
            if let Err(back) = move_file(to, from) {
                tracing::warn!(error = %back, "a file did not go back after a wipe that failed");
            }
        }
        if let Err(back) = sync_dir(dir) {
            tracing::warn!(error = %back, "the vault folder was not synced after a wipe that failed");
        }
        return Err(e.into());
    }
    // A file a vault never finished being written to: at a start it is no sign of a wipe.
    let finished = finish_wipe(dir).and_then(|()| {
        remove_if_there(&dir.join(TMP_NAME))?;
        Ok(sync_dir(dir)?)
    });
    if let Err(e) = finished {
        tracing::warn!(error = %e, "a wipe may have left a file behind, which goes at the next start or save");
    }
    Ok(())
}

/// Renames a file, over one that is there. Windows has no fsync of a directory ([`sync_dir`]): there the move
/// itself is written through, and tried again for a moment while another program has the file open.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    return retry_while_open(|| dw_fs::rename_write_through(from, to, true));
    #[cfg(not(windows))]
    std::fs::rename(from, to)
}

/// Windows' ERROR_ACCESS_DENIED and ERROR_SHARING_VIOLATION: what a move over a file
/// answers that another program, a virus scanner for example, has open.
#[cfg(any(windows, test))]
const HELD_OPEN: [i32; 2] = [5, 32];

/// The waits before each further try, 0.3 s in all.
#[cfg(any(windows, test))]
const RETRY_AFTER_MS: [u64; 5] = [10, 20, 40, 80, 160];

/// Moves again for a moment while another program has the file open. The last answer
/// is the move's own: only its `Ok` says that the file is in place, and on disk.
#[cfg(any(windows, test))]
fn retry_while_open(move_it: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for wait in RETRY_AFTER_MS {
        match move_it() {
            Err(e) if e.raw_os_error().is_some_and(|c| HELD_OPEN.contains(&c)) => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
            }
            moved => return moved,
        }
    }
    move_it()
}

/// The wipe's moves, each noted in `moved` as (from, to), and their fsync.
fn set_aside(dir: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> std::io::Result<()> {
    let mut moves = vec![(file_path(dir), dir.join(WIPING_NAME))];
    for (copy, rest) in named(dir, REPLACED_PREFIX)? {
        moves.push((copy, dir.join(format!("{WIPING_PREFIX}{rest}"))));
    }
    for (from, to) in moves {
        match move_file(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::WipeSync) {
        return Err(std::io::Error::other("injected sync failure"));
    }
    sync_dir(dir)
}

/// Deletes what a wipe moved out of the way, where one began. Where there is a
/// vault again, the copies under their own names may be its own: they stay. What
/// can't be deleted is the error, after the rest was tried.
pub(crate) fn finish_wipe(dir: &Path) -> Result<(), VaultError> {
    let aside = dir.join(WIPING_NAME);
    let mut files = named(dir, WIPING_PREFIX)?;
    if files.is_empty() && !aside.try_exists()? {
        return Ok(());
    }
    if !file_path(dir).try_exists()? {
        files.extend(named(dir, REPLACED_PREFIX)?);
        files.push((dir.join(TMP_NAME), String::new()));
    }
    let mut failed = None;
    for (file, _) in files {
        if let Err(e) = remove_if_there(&file) {
            failed = Some(e);
        }
    }
    // The mark goes last.
    match failed {
        Some(e) => return Err(e.into()),
        None => remove_if_there(&aside)?,
    }
    Ok(sync_dir(dir)?)
}

/// Deletes the temp file of a write that failed. One that can't be deleted goes with the next write.
pub(crate) fn remove_unfinished(dir: &Path) {
    if let Err(e) = remove_if_there(&dir.join(TMP_NAME)) {
        tracing::warn!(error = %e, "a vault file that was not finished is still there");
    }
}

fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Deletes the temp file and then the vault file, and fsyncs the directory: with
/// the vault file gone, only that sync can have failed. Replaced copies are
/// kept. Missing files are not an error.
pub(crate) fn remove_all(dir: &Path) -> Result<(), VaultError> {
    for path in [dir.join(TMP_NAME), file_path(dir)] {
        remove_if_there(&path)?;
    }
    #[cfg(all(debug_assertions, any(test, feature = "fault-inject")))]
    if crate::fault::take(dir, crate::fault::Fault::DirSync) {
        return Err(std::io::Error::other("injected folder sync failure").into());
    }
    Ok(sync_dir(dir)?)
}

/// Whether the temp file of a write that stopped is, or may be, in `dir`.
pub(crate) fn is_unfinished(dir: &Path) -> bool {
    !matches!(
        dir.join(TMP_NAME).symlink_metadata(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aad_fields_are_length_prefixed() {
        // "ab" + "c" must not collide with "a" + "bc".
        assert_ne!(record_aad(b"ab", "c", "x"), record_aad(b"a", "bc", "x"));
        assert_ne!(manifest_aad(b"ab", "c"), manifest_aad(b"a", "bc"));
    }

    #[test]
    fn read_missing_is_none_and_garbage_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path()).unwrap().is_none());
        std::fs::write(file_path(dir.path()), b"{not json").unwrap();
        assert!(matches!(read(dir.path()), Err(VaultError::Corrupt(_))));
    }

    fn a_vault_file(created_at: u64) -> VaultFile {
        VaultFile {
            format: FORMAT,
            vault_id: vec![7; 16],
            network: "regtest".into(),
            created_at,
            slot_p: None,
            slot_o: None,
            throttle: Throttle::default(),
            manifest: Sealed {
                nonce: vec![0; 24],
                ct: vec![0; 16],
            },
            records: BTreeMap::new(),
            slot_b: None,
            quick_unlock: None,
        }
    }

    /// Windows can refuse to replace a file that is open: then the vault stays as it was, and the same save
    /// works once the file is closed.
    #[test]
    fn a_save_over_a_file_that_something_reads_holds_or_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let (old, new) = (a_vault_file(1), a_vault_file(2));
        write(dir, &old).unwrap();
        let reader = std::fs::File::open(file_path(dir)).unwrap();
        let saved = write(dir, &new);
        assert!(saved.is_ok() || cfg!(windows));
        let there = if saved.is_ok() { &new } else { &old };
        assert_eq!(&read(dir).unwrap().unwrap(), there);
        drop(reader);
        write(dir, &new).unwrap();
        assert_eq!(read(dir).unwrap().unwrap(), new);
        assert!(!dir.join(TMP_NAME).exists());
    }

    /// The vault file and the copies kept of it are the user's alone, also over one that others may read.
    #[cfg(windows)]
    #[test]
    fn the_vault_file_is_the_users_alone_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        std::fs::write(file_path(dir), b"old").unwrap();
        assert!(dw_fs::check_owner_only(&file_path(dir)).is_err());
        write(dir, &a_vault_file(1)).unwrap();
        dw_fs::check_owner_only(&file_path(dir)).unwrap();
        let copy = dir.join("copy");
        write_copy(dir, &copy, b"kept").unwrap();
        dw_fs::check_owner_only(&copy).unwrap();
    }

    /// The same with a program that does not let the file be deleted: the save says that it failed.
    #[cfg(windows)]
    #[test]
    fn a_save_that_cannot_replace_the_vault_file_fails_and_leaves_it() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        write(dir, &a_vault_file(1)).unwrap();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(file_path(dir))
            .unwrap();
        assert!(write(dir, &a_vault_file(2)).is_err());
        assert_eq!(read(dir).unwrap().unwrap(), a_vault_file(1));
        drop(reader);
        write(dir, &a_vault_file(2)).unwrap();
        assert_eq!(read(dir).unwrap().unwrap(), a_vault_file(2));
    }

    /// A folder whose sync failed is synced again until that holds, the last wait is over or the
    /// vault is closed.
    #[test]
    fn a_folder_is_synced_again_until_it_holds() {
        let run = |holds_at: usize, closed_after: usize| {
            let syncs = std::cell::Cell::new(0);
            let sync = || {
                syncs.set(syncs.get() + 1);
                match syncs.get() >= holds_at {
                    true => Ok(()),
                    false => Err(std::io::Error::other("busy")),
                }
            };
            let open = || syncs.get() < closed_after;
            let synced = sync_again(&[1; 4], Duration::from_millis(1), open, sync);
            (synced, syncs.get())
        };
        assert_eq!(run(1, 9), (true, 1));
        assert_eq!(run(3, 9), (true, 3));
        assert_eq!(run(5, 9), (false, 4));
        assert_eq!(run(3, 2), (false, 2), "the vault is closed meanwhile");
        assert_eq!(run(1, 0), (false, 0));
    }

    /// Only the move's own `Ok` ends in a save that worked, and only a file held open is tried again.
    #[test]
    fn a_move_over_an_open_file_is_tried_again_and_then_reported() {
        let run = |answers: &[Option<i32>]| {
            let moves = std::cell::Cell::new(0);
            let moved = retry_while_open(|| {
                let answer = answers[moves.replace(moves.get() + 1)];
                answer.map_or(Ok(()), |code| Err(std::io::Error::from_raw_os_error(code)))
            });
            (moved.err().map(|e| e.raw_os_error().unwrap()), moves.get())
        };
        let [denied, shared] = HELD_OPEN.map(Some);
        let other = Some(3);
        assert_eq!(run(&[None]), (None, 1));
        assert_eq!(run(&[denied, shared, None]), (None, 3));
        assert_eq!(run(&[denied, other]), (other, 2));
        assert_eq!(run(&[other]), (other, 1));
        assert_eq!(run(&[denied; 6]), (denied, 6));
    }

    #[test]
    fn a_wipe_whose_moves_are_not_on_disk_puts_everything_back() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let names = || {
            let mut names: Vec<_> = named(dir, "").unwrap().into_iter().map(|f| f.1).collect();
            names.sort();
            names
        };
        let before = ["vault.dwv", "vault.dwv.replaced-1", "vault.dwv.replaced-2"];
        for name in before {
            std::fs::write(dir.join(name), name).unwrap();
        }
        crate::fault::arm(dir, crate::fault::Fault::WipeSync);
        assert!(remove_all_and_copies(dir).is_err());
        assert_eq!(names(), before);
        for name in before {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), name.as_bytes());
        }
        remove_all_and_copies(dir).unwrap();
        assert!(names().is_empty());
    }
}
