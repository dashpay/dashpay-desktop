//! Whether each wallet's recovery phrase was backed up: shown to the user and checked
//! (docs/design/MOBILE-UNLOCK.md, "Backed up"). The fact is kept next to the network's vault, in
//! `phrase-backup.json`, by wallet id. A phone PIN's last attempt destroys nothing while a wallet
//! with secrets is not backed up ([`cap`]).
//!
//! The fact is set only where the phrase was shown and checked:
//!
//! - a reveal ([`for_reveal`], with the reveal's grant) or a phrase this process generated
//!   ([`note_generated`], [`for_generated`]) hands out a check: a ticket and four word positions
//!   chosen here. [`confirm`] takes the words at those positions and compares them, in constant
//!   time, with keyed hashes kept in memory; a ticket is used once, right or wrong.
//! - [`imported`] records a new wallet: verified when its phrase was a generated one that passed
//!   its check, pending when it was generated and not checked ("Later"), verified when the phrase
//!   was not generated here (a restore: the user typed it). The wallet is recorded as pending before
//!   it is added ([`importing`]), so a failed save leaves it that.
//!
//! A wallet with no fact counts as not backed up. Wallets made before this file get theirs once,
//! from the renderer's earlier "Later" list ([`migrate`]); from then on a wallet with no fact (a
//! wallet from a backup file) reads as pending ([`Facts::of`]). On a phone, where the fact decides
//! what the last wrong PIN does, that list makes no wallet verified: no published phone build is
//! older than this file.
//!
//! A check answered right counts also when the file can't be written (a full disk): the fact is kept
//! in memory ([`UNSAVED`]) until a later write takes it along, or the process ends.
//!
//! Every write takes the [`PinLimit`]: no PIN attempt goes by facts that change under it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use ts_rs::TS;
use zeroize::Zeroizing;

use crate::device_unlock::PinLimit;
use crate::error::AppError;
use crate::pin_unlock::Cap;

pub const FILE: &str = "phrase-backup.json";
const VERSION: u8 = 1;
/// Words asked by a check.
const ASKED: usize = 4;
const TICKET_LIFE: Duration = Duration::from_secs(2 * 60 * 60);
/// Generated phrases known by fingerprint for this process's life, the latest this many: a phrase
/// imported long after it was generated is still "Later", never mistaken for a typed restore.
const GENERATED_KEPT: usize = 32;

/// A wallet's recovery phrase, as far as backing it up goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PhraseBackup {
    /// Shown and checked, or restored from the phrase.
    Verified,
    /// Made with "Later": never shown.
    Pending,
}

/// One wallet's fact, for `phraseBackups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhraseBackupEntry {
    pub wallet_id: String,
    pub state: PhraseBackup,
}

/// A check to ask: the words at `positions` (0-based, ascending), answered with `ticket`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhraseCheck {
    pub ticket: String,
    pub positions: Vec<u32>,
}

impl std::fmt::Debug for PhraseCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhraseCheck(<redacted>)")
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    version: u8,
    wallets: BTreeMap<String, PhraseBackup>,
    /// The renderer's earlier list was taken ([`migrate`]).
    #[serde(default)]
    migrated: bool,
    /// See [`Facts::phrase_only`].
    #[serde(
        rename = "phraseOnly",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    phrase_only: bool,
}

/// The facts of a network's wallets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub wallets: BTreeMap<String, PhraseBackup>,
    pub migrated: bool,
    /// A wallet was added while every phrase was backed up, or the file was damaged, and the PIN
    /// was not given since: a wallet that reads as pending says nothing of who holds the phone, so
    /// it lets no open app replace a lost PIN (`api::vault::way_back_in`).
    pub phrase_only: bool,
}

impl Facts {
    /// `wallet`'s fact in force: its record; with none, pending once the earlier list was taken,
    /// unknown before (the renderer then runs [`migrate`]).
    pub fn of(&self, wallet: &str) -> Option<PhraseBackup> {
        self.wallets
            .get(wallet)
            .copied()
            .or(self.migrated.then_some(PhraseBackup::Pending))
    }
}

/// One writer at a time for the file.
static WRITES: Mutex<()> = Mutex::new(());

/// Wallets by directory whose check was passed and could not be saved: verified all the same.
static UNSAVED: Mutex<BTreeMap<PathBuf, BTreeSet<String>>> = Mutex::new(BTreeMap::new());

fn unsaved() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, BTreeSet<String>>> {
    UNSAVED.lock().unwrap_or_else(|p| p.into_inner())
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Why there are no facts to go by.
enum Unread {
    /// The file can't be read now.
    Io(String),
    /// It was read, and is not one this build writes.
    Damaged(String),
}

/// The facts in force: the file's, and what could not be saved to it. Read as one: [`update`] writes the
/// file and only then drops what it took along.
fn load(dir: &Path) -> Result<Facts, Unread> {
    let unsaved = unsaved();
    let mut facts = load_saved(dir)?;
    #[cfg(test)]
    if let Some(then) = tests::AFTER_READ.take() {
        then();
    }
    for wallet in unsaved.get(dir).into_iter().flatten() {
        facts.wallets.insert(wallet.clone(), PhraseBackup::Verified);
    }
    Ok(facts)
}

fn load_saved(dir: &Path) -> Result<Facts, Unread> {
    match std::fs::read(path(dir)) {
        Ok(bytes) => {
            let stored: Stored = serde_json::from_slice(&bytes)
                .map_err(|e| Unread::Damaged(format!("{FILE}: {e}")))?;
            if stored.version != VERSION {
                return Err(Unread::Damaged(format!(
                    "{FILE}: version {}",
                    stored.version
                )));
            }
            Ok(Facts {
                wallets: stored.wallets,
                migrated: stored.migrated,
                phrase_only: stored.phrase_only,
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Facts::default()),
        Err(e) => Err(Unread::Io(format!("{FILE}: {e}"))),
    }
}

/// The facts of `dir`'s wallets; no file is no facts, not migrated.
pub fn read(dir: &Path) -> Result<Facts, String> {
    load(dir).map_err(|(Unread::Io(e) | Unread::Damaged(e))| e)
}

/// Saves the facts as `change` leaves them and reads them back. A damaged file is set aside, or no
/// wallet could be added any more: its wallets then read as pending, and no earlier list is taken.
fn update(
    dir: &Path,
    _limit: &PinLimit<'_>,
    change: impl FnOnce(&mut Facts),
) -> Result<Facts, String> {
    let _one = WRITES.lock().unwrap_or_else(|p| p.into_inner());
    let mut facts = match load(dir) {
        Ok(facts) => facts,
        Err(Unread::Io(e)) => return Err(e),
        Err(Unread::Damaged(e)) => {
            tracing::warn!(error = %e, "the phrase backups are set aside; every wallet is pending");
            // Copied: the damaged file stays in place until the new one takes its name.
            std::fs::copy(path(dir), dir.join(format!("{FILE}.damaged")))
                .map_err(|e| format!("{FILE}: {e}"))?;
            Facts {
                migrated: true,
                phrase_only: true,
                ..Facts::default()
            }
        }
    };
    change(&mut facts);
    let bytes = serde_json::to_vec_pretty(&Stored {
        version: VERSION,
        wallets: facts.wallets.clone(),
        migrated: facts.migrated,
        phrase_only: facts.phrase_only,
    })
    .map_err(|e| format!("{FILE}: {e}"))?;
    crate::device_unlock::replace_file(dir, FILE, &bytes, |_| Ok(()))
        .map_err(|e| format!("{FILE}: {e}"))?;
    if !load_saved(dir).is_ok_and(|saved| saved == facts) {
        return Err(format!("{FILE}: not as written"));
    }
    unsaved().remove(dir);
    Ok(facts)
}

/// Whether [`confirm`] passed a check that is not saved yet.
pub(crate) fn has_unsaved(dir: &Path) -> bool {
    unsaved().contains_key(dir)
}

/// Saves what [`confirm`] could not, if anything.
pub(crate) fn save_unsaved(dir: &Path, limit: &PinLimit<'_>) -> Result<(), String> {
    if !has_unsaved(dir) {
        return Ok(());
    }
    update(dir, limit, |_| {}).map(drop)
}

/// Records `state` for `wallet`.
pub(crate) fn record(
    dir: &Path,
    wallet: &str,
    state: PhraseBackup,
    limit: &PinLimit<'_>,
) -> Result<(), String> {
    update(dir, limit, |f| {
        f.wallets.insert(wallet.to_owned(), state);
    })
    .map(drop)
}

/// A wallet about to be added: pending until [`imported`]. Its earlier fact comes back, for
/// [`not_imported`]. An error means the wallet must not be added.
pub(crate) fn importing(
    dir: &Path,
    wallet: &str,
    limit: &PinLimit<'_>,
) -> Result<Option<PhraseBackup>, String> {
    let mut earlier = None;
    update(dir, limit, |f| {
        earlier = f.wallets.insert(wallet.to_owned(), PhraseBackup::Pending);
    })?;
    Ok(earlier)
}

/// The wallet of [`importing`] was not added: its earlier fact, if any, is in force again.
pub(crate) fn not_imported(
    dir: &Path,
    wallet: &str,
    earlier: Option<PhraseBackup>,
    limit: &PinLimit<'_>,
) -> Result<(), String> {
    match earlier {
        Some(state) => record(dir, wallet, state, limit),
        None => forget(dir, wallet, limit),
    }
}

/// The renderer's earlier "Later" list, taken once for the wallets made before this file: each of
/// `wallets` with no fact is pending when `later` names it, `unlisted` otherwise. Once taken, never
/// again: a wallet made since has its own fact or reads as pending. `phrase_only`: see
/// [`Facts::phrase_only`].
pub(crate) fn migrate(
    dir: &Path,
    wallets: &[String],
    later: &[String],
    unlisted: PhraseBackup,
    phrase_only: bool,
    limit: &PinLimit<'_>,
) -> Result<Facts, String> {
    update(dir, limit, |f| {
        if f.migrated {
            return;
        }
        f.phrase_only |= phrase_only;
        for w in wallets {
            let state = if later.contains(w) {
                PhraseBackup::Pending
            } else {
                unlisted
            };
            f.wallets.entry(w.clone()).or_insert(state);
        }
        f.migrated = true;
    })
}

/// No earlier list will be taken for `dir` (its vault is about to be made): see [`migrate`]. An
/// error means the vault must not be made.
pub(crate) fn mark_migrated(dir: &Path, limit: &PinLimit<'_>) -> Result<(), String> {
    update(dir, limit, |f| {
        f.migrated = true;
        // The new vault holds no wallet yet that this could be about.
        f.phrase_only = false;
    })
    .map(drop)
}

/// Sets [`Facts::phrase_only`].
pub(crate) fn set_phrase_only(dir: &Path, on: bool, limit: &PinLimit<'_>) -> Result<(), String> {
    update(dir, limit, |f| f.phrase_only = on).map(drop)
}

/// Drops `wallet`'s fact (the wallet was removed).
pub(crate) fn forget(dir: &Path, wallet: &str, limit: &PinLimit<'_>) -> Result<(), String> {
    update(dir, limit, |f| {
        f.wallets.remove(wallet);
    })
    .map(drop)
}

/// What the PIN's last attempt may do for a vault holding these wallets' secrets: destroy only
/// when there is at least one and every one is verified. A file that can't be read destroys
/// nothing.
pub fn cap(facts: &Result<Facts, String>, wallets_with_secrets: &[String]) -> Cap {
    match facts {
        Ok(facts)
            if !wallets_with_secrets.is_empty()
                && wallets_with_secrets
                    .iter()
                    .all(|w| facts.of(w) == Some(PhraseBackup::Verified)) =>
        {
            Cap::Destroys
        }
        _ => Cap::Waits,
    }
}

// ------------------------------------------------------------------ checks

type Mac256 = Hmac<Sha256>;

enum Origin {
    Wallet { dir: PathBuf, wallet: String },
    Generated { fingerprint: [u8; 32] },
}

struct Ticket {
    id: String,
    key: Zeroizing<[u8; 32]>,
    origin: Origin,
    words: Vec<[u8; 32]>,
    expires: Instant,
}

struct Generated {
    fingerprint: [u8; 32],
    passed: bool,
    /// The networks' directories a wallet was added to from it.
    added: Vec<PathBuf>,
}

static TICKETS: Mutex<Vec<Ticket>> = Mutex::new(Vec::new());
static GENERATED: Mutex<Vec<Generated>> = Mutex::new(Vec::new());

fn random<const N: usize>() -> Result<[u8; N], AppError> {
    let mut out = [0u8; N];
    getrandom::getrandom(&mut out)
        .map_err(|e| AppError::invalid_argument(format!("no randomness: {e}")))?;
    Ok(out)
}

fn keyed(key: &[u8], text: &[u8]) -> [u8; 32] {
    let mut mac = <Mac256 as Mac>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(text);
    mac.finalize().into_bytes().into()
}

/// The words of a phrase as the engine reads it: lower case, one space apart.
fn words(phrase: &str) -> Vec<Zeroizing<String>> {
    phrase
        .split_whitespace()
        .map(|w| Zeroizing::new(w.to_lowercase()))
        .collect()
}

/// A phrase's fingerprint under this process's own key: generated phrases are known by it,
/// never kept.
fn fingerprint(phrase: &str) -> [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let key = KEY.get_or_init(|| random().unwrap_or([0x5a; 32]));
    let joined = Zeroizing::new(
        words(phrase)
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    );
    keyed(key, joined.as_bytes())
}

/// `ASKED` distinct positions of `len`, ascending.
fn positions(len: usize) -> Result<Vec<usize>, AppError> {
    let mut all: Vec<usize> = (0..len).collect();
    for i in (1..all.len()).rev() {
        let r = u32::from_le_bytes(random()?) as usize % (i + 1);
        all.swap(i, r);
    }
    let mut picked: Vec<usize> = all.into_iter().take(ASKED.min(len)).collect();
    picked.sort_unstable();
    Ok(picked)
}

fn issue(phrase: &str, origin: Origin) -> Result<PhraseCheck, AppError> {
    let all = words(phrase);
    if all.is_empty() {
        return Err(AppError::invalid_argument("no phrase to check"));
    }
    let picked = positions(all.len())?;
    let key = Zeroizing::new(random::<32>()?);
    let id = hex::encode(random::<16>()?);
    let words = picked
        .iter()
        .map(|&i| keyed(key.as_ref(), all[i].as_bytes()))
        .collect();
    let mut tickets = TICKETS.lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    tickets.retain(|t| t.expires > now);
    tickets.push(Ticket {
        id: id.clone(),
        key,
        origin,
        words,
        expires: now + TICKET_LIFE,
    });
    Ok(PhraseCheck {
        ticket: id,
        positions: picked.into_iter().map(|i| i as u32).collect(),
    })
}

/// A check for `wallet`'s phrase, just revealed under its grant.
pub fn for_reveal(dir: &Path, wallet: &str, phrase: &str) -> Result<PhraseCheck, AppError> {
    issue(
        phrase,
        Origin::Wallet {
            dir: dir.to_owned(),
            wallet: wallet.to_owned(),
        },
    )
}

/// Remembers a phrase `generateMnemonic` handed out, by its fingerprint only.
pub fn note_generated(phrase: &str) {
    let mut generated = GENERATED.lock().unwrap_or_else(|p| p.into_inner());
    if generated.len() >= GENERATED_KEPT {
        generated.remove(0);
    }
    generated.push(Generated {
        fingerprint: fingerprint(phrase),
        passed: false,
        added: Vec::new(),
    });
}

/// Tests: as in a new process, which knows no phrase of the last one.
#[cfg(test)]
pub(crate) fn forget_generated(phrase: &str) {
    let print = fingerprint(phrase);
    let mut generated = GENERATED.lock().unwrap_or_else(|p| p.into_inner());
    generated.retain(|g| g.fingerprint != print);
}

/// Whether this process generated `phrase` and added no wallet from it on `dir`'s network yet.
pub(crate) fn is_new(dir: &Path, phrase: &str) -> bool {
    let print = fingerprint(phrase);
    let generated = GENERATED.lock().unwrap_or_else(|p| p.into_inner());
    (generated.iter().find(|g| g.fingerprint == print))
        .is_some_and(|g| !g.added.iter().any(|d| d == dir))
}

/// A check for a phrase this process generated; any other phrase is refused.
pub fn for_generated(phrase: &str) -> Result<PhraseCheck, AppError> {
    let print = fingerprint(phrase);
    let known = {
        let generated = GENERATED.lock().unwrap_or_else(|p| p.into_inner());
        generated.iter().any(|g| g.fingerprint == print)
    };
    if !known {
        return Err(AppError::invalid_argument(
            "not a phrase this app generated",
        ));
    }
    issue(phrase, Origin::Generated { fingerprint: print })
}

/// The check `ticket` is no longer asked (its sheet closed): its key and word hashes go now,
/// with every check past its life. Unknown tickets change nothing.
pub fn drop_check(ticket: &str) {
    let mut tickets = TICKETS.lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    tickets.retain(|t| t.expires > now && !bool::from(t.id.as_bytes().ct_eq(ticket.as_bytes())));
}

/// The words at the check's positions, in order. Used once, right or wrong: a wrong answer
/// needs a new check. A right one records the wallet as verified, or marks the generated phrase
/// as checked for [`imported`]. `false`: the wallet counts as verified, but only in memory
/// ([`UNSAVED`]).
pub(crate) fn confirm(
    ticket: &str,
    answers: &[String],
    limit: &PinLimit<'_>,
) -> Result<bool, AppError> {
    let found = {
        let mut tickets = TICKETS.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        tickets.retain(|t| t.expires > now);
        let at = tickets
            .iter()
            .position(|t| t.id.as_bytes().ct_eq(ticket.as_bytes()).into());
        at.map(|i| tickets.swap_remove(i))
    };
    let Some(found) = found else {
        return Err(AppError::invalid_argument("no such phrase check"));
    };
    let right = answers.len() == found.words.len()
        && answers
            .iter()
            .zip(&found.words)
            .fold(subtle::Choice::from(1u8), |all, (answer, expected)| {
                let answer = Zeroizing::new(answer.trim().to_lowercase());
                all & keyed(found.key.as_ref(), answer.as_bytes()).ct_eq(expected)
            })
            .into();
    if !right {
        return Err(AppError::invalid_argument(
            "the words do not match the phrase",
        ));
    }
    match found.origin {
        Origin::Wallet { dir, wallet } => {
            let already = load_saved(&dir)
                .is_ok_and(|saved| saved.of(&wallet) == Some(PhraseBackup::Verified));
            let Err(e) = record(&dir, &wallet, PhraseBackup::Verified, limit) else {
                return Ok(true);
            };
            // Checked once more: the record says so already.
            if already {
                return Ok(true);
            }
            if read(&dir).is_err() {
                return Err(AppError::invalid_argument(format!(
                    "the backup was not recorded: {e}"
                )));
            }
            tracing::warn!(error = %e, "a phrase backup counts, but was not saved");
            unsaved().entry(dir).or_default().insert(wallet);
            Ok(false)
        }
        Origin::Generated { fingerprint } => {
            let mut generated = GENERATED.lock().unwrap_or_else(|p| p.into_inner());
            for g in generated
                .iter_mut()
                .filter(|g| g.fingerprint == fingerprint)
            {
                g.passed = true;
            }
            Ok(true)
        }
    }
}

/// A wallet just added from `phrase`: its fact.
pub(crate) fn imported(
    dir: &Path,
    wallet: &str,
    phrase: &str,
    limit: &PinLimit<'_>,
) -> Result<PhraseBackup, String> {
    let print = fingerprint(phrase);
    // Kept: the same phrase added again, on the other network for one, is still not a typed one.
    let passed = (GENERATED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter_mut())
    .find(|g| g.fingerprint == print)
    .map(|g| {
        g.added.push(dir.to_owned());
        g.passed
    });
    let state = match passed {
        Some(true) | None => PhraseBackup::Verified,
        Some(false) => PhraseBackup::Pending,
    };
    record(dir, wallet, state, limit)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_unlock::DeviceUnlock;

    fn held() -> PinLimit<'static> {
        let device: &DeviceUnlock = Box::leak(Box::default());
        tauri::async_runtime::block_on(device.pin_limit())
    }

    const PHRASE: &str =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";

    fn words_at(phrase: &str, positions: &[u32]) -> Vec<String> {
        let all: Vec<&str> = phrase.split(' ').collect();
        positions
            .iter()
            .map(|&i| all[i as usize].to_owned())
            .collect()
    }

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// The file is replaced as the credential indexes are: a fresh owner-only file, never a
    /// stale temporary one with its mode, then renamed and the directory synced.
    #[cfg(unix)]
    #[test]
    fn the_file_is_written_owner_only_over_a_stale_temporary_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = dir();
        let stale = dir.path().join(format!("{FILE}.tmp"));
        std::fs::write(&stale, b"stale").unwrap();
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o644)).unwrap();
        record(dir.path(), "w1", PhraseBackup::Verified, &held()).unwrap();
        let mode = std::fs::metadata(dir.path().join(FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!stale.exists());
        assert_eq!(
            read(dir.path()).unwrap().of("w1"),
            Some(PhraseBackup::Verified)
        );
    }

    #[test]
    fn a_reveal_check_records_the_wallet_only_with_the_right_words_and_only_once() {
        let d = dir();
        let check = for_reveal(d.path(), "w1", PHRASE).unwrap();
        assert_eq!(check.positions.len(), ASKED);
        assert!(check.positions.windows(2).all(|p| p[0] < p[1]));
        let mut wrong = words_at(PHRASE, &check.positions);
        wrong[0] = "zoo".into();
        assert!(confirm(&check.ticket, &wrong, &held()).is_err());
        // Used up by the wrong answer.
        assert!(confirm(&check.ticket, &words_at(PHRASE, &check.positions), &held()).is_err());
        assert!(read(d.path()).unwrap().wallets.is_empty());
        let check = for_reveal(d.path(), "w1", PHRASE).unwrap();
        confirm(&check.ticket, &words_at(PHRASE, &check.positions), &held()).unwrap();
        assert_eq!(
            read(d.path()).unwrap().wallets.get("w1"),
            Some(&PhraseBackup::Verified)
        );
    }

    #[test]
    fn a_right_answer_counts_while_the_file_cannot_be_written_and_a_later_write_saves_it() {
        let d = dir();
        let answer = |wallet: &str| {
            let check = for_reveal(d.path(), wallet, PHRASE).unwrap();
            confirm(&check.ticket, &words_at(PHRASE, &check.positions), &held())
        };
        record(d.path(), "w1", PhraseBackup::Pending, &held()).unwrap();
        let blocker = d.path().join(format!("{FILE}.tmp"));
        std::fs::create_dir(&blocker).unwrap();
        assert!(!answer("w1").unwrap(), "not saved");
        assert_eq!(
            read(d.path()).unwrap().of("w1"),
            Some(PhraseBackup::Verified)
        );
        assert_eq!(
            load_saved(d.path()).ok().unwrap().of("w1"),
            Some(PhraseBackup::Pending)
        );
        // Another directory's wallets are not this one's.
        assert_eq!(read(dir().path()).unwrap().of("w1"), None);
        std::fs::remove_dir(&blocker).unwrap();
        save_unsaved(d.path(), &held()).unwrap();
        assert_eq!(
            load_saved(d.path()).ok().unwrap().of("w1"),
            Some(PhraseBackup::Verified)
        );
        // Checked once more while nothing can be saved: the record says so already.
        std::fs::create_dir(&blocker).unwrap();
        assert!(answer("w1").unwrap());
        assert!(!has_unsaved(d.path()));
        std::fs::remove_dir(&blocker).unwrap();
        // Saved, it no longer outlives what is recorded after it.
        importing(d.path(), "w1", &held()).unwrap();
        assert_eq!(
            read(d.path()).unwrap().of("w1"),
            Some(PhraseBackup::Pending)
        );
        // A record that can't be read either takes no answer.
        std::fs::write(path(d.path()), "{").unwrap();
        std::fs::create_dir(&blocker).unwrap();
        assert!(answer("w1").is_err());
        assert!(read(d.path()).is_err());
    }

    thread_local! {
        /// Runs once in this thread's next [`load`], right after it read the file.
        pub(super) static AFTER_READ: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::Cell::new(None) };
    }

    /// Nothing can be saved between a read's look at the file and its look at what waits to be saved: the
    /// save would take its entry out of both.
    #[test]
    fn a_read_during_the_save_of_a_check_still_counts_it() {
        let d = dir();
        record(d.path(), "w1", PhraseBackup::Pending, &held()).unwrap();
        unsaved()
            .entry(d.path().to_owned())
            .or_default()
            .insert("w1".into());
        let at = d.path().to_owned();
        AFTER_READ.set(Some(Box::new(move || {
            // Other tests hold it for a moment only; this read must hold it all along.
            let free = (0..200).any(|_| {
                let free = UNSAVED.try_lock().is_ok();
                std::thread::sleep(Duration::from_millis(1));
                free
            });
            if free {
                save_unsaved(&at, &held()).unwrap();
            }
        })));
        assert_eq!(
            read(d.path()).unwrap().of("w1"),
            Some(PhraseBackup::Verified)
        );
        assert!(AFTER_READ.take().is_none(), "the read never got there");
        save_unsaved(d.path(), &held()).unwrap();
        assert!(!has_unsaved(d.path()));
        assert_eq!(
            read(d.path()).unwrap().of("w1"),
            Some(PhraseBackup::Verified)
        );
    }

    #[test]
    fn a_generated_phrase_is_verified_when_checked_pending_when_not_and_a_typed_one_is_a_restore() {
        let d = dir();
        let checked = "zone zoo wrap year youth zero";
        note_generated(checked);
        let check = for_generated(checked).unwrap();
        confirm(&check.ticket, &words_at(checked, &check.positions), &held()).unwrap();
        assert_eq!(
            imported(d.path(), "made", checked, &held()).unwrap(),
            PhraseBackup::Verified
        );

        let later = "word world worry worth wrap wreck";
        note_generated(later);
        assert_eq!(
            imported(d.path(), "later", later, &held()).unwrap(),
            PhraseBackup::Pending
        );

        assert_eq!(
            imported(d.path(), "later-again", later, &held()).unwrap(),
            PhraseBackup::Pending
        );

        assert_eq!(
            imported(
                d.path(),
                "restored",
                "typed by the user with no generate",
                &held()
            )
            .unwrap(),
            PhraseBackup::Verified
        );
        // A phrase never generated here gets no check.
        assert!(for_generated("typed by the user with no generate").is_err());
    }

    /// A wallet removed and added again in one run may hold funds: only the first is new. Another
    /// network's wallet is another one.
    #[test]
    fn a_generated_phrase_is_new_until_a_wallet_is_added_from_it() {
        let (one, two) = (dir(), dir());
        let made = "wood wool word work world worry";
        assert!(!is_new(one.path(), made));
        note_generated(made);
        assert!(is_new(one.path(), &made.to_uppercase()));
        assert!(!is_new(one.path(), "typed by the user"));
        imported(one.path(), "made", made, &held()).unwrap();
        assert!(!is_new(one.path(), made));
        assert!(is_new(two.path(), made));
    }

    #[test]
    fn the_cap_destroys_only_when_every_wallet_is_verified() {
        let d = dir();
        record(d.path(), "a", PhraseBackup::Verified, &held()).unwrap();
        record(d.path(), "b", PhraseBackup::Pending, &held()).unwrap();
        let facts = read(d.path());
        assert_eq!(cap(&facts, &["a".into()]), Cap::Destroys);
        assert_eq!(cap(&facts, &["a".into(), "b".into()]), Cap::Waits);
        assert_eq!(cap(&facts, &["a".into(), "unknown".into()]), Cap::Waits);
        assert_eq!(cap(&facts, &[]), Cap::Waits);
        assert_eq!(cap(&Err("unreadable".into()), &["a".into()]), Cap::Waits);
    }

    #[test]
    fn the_earlier_list_is_taken_once_and_later_wallets_read_as_pending() {
        let d = dir();
        record(d.path(), "a", PhraseBackup::Pending, &held()).unwrap();
        assert_eq!(read(d.path()).unwrap().of("new"), None);
        let wallets = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
        let facts = migrate(
            d.path(),
            &wallets,
            &["c".to_owned()],
            PhraseBackup::Verified,
            false,
            &held(),
        )
        .unwrap();
        // A fact already there stays; the list says "Later" for c; b was backed up.
        assert_eq!(facts.of("a"), Some(PhraseBackup::Pending));
        assert_eq!(facts.of("b"), Some(PhraseBackup::Verified));
        assert_eq!(facts.of("c"), Some(PhraseBackup::Pending));
        // Never again: a wallet made since, with no fact of its own, is pending, not adopted.
        let again = migrate(
            d.path(),
            &["d".to_owned()],
            &[],
            PhraseBackup::Verified,
            false,
            &held(),
        )
        .unwrap();
        assert_eq!(again.wallets.get("d"), None);
        assert_eq!(again.of("d"), Some(PhraseBackup::Pending));
        assert_eq!(cap(&Ok(again.clone()), &["b".into()]), Cap::Destroys);
        assert_eq!(cap(&Ok(again), &["b".into(), "d".into()]), Cap::Waits);
        forget(d.path(), "a", &held()).unwrap();
        assert_eq!(read(d.path()).unwrap().wallets.get("a"), None);
        assert!(read(d.path()).unwrap().migrated);
    }

    #[test]
    fn a_damaged_record_is_set_aside_and_leaves_every_wallet_pending() {
        let d = dir();
        for damaged in ["", "{", r#"{"version":9,"wallets":{},"migrated":false}"#] {
            std::fs::write(d.path().join(FILE), damaged).unwrap();
            assert!(read(d.path()).is_err());
            importing(d.path(), "new", &held()).unwrap();
            let kept = std::fs::read(d.path().join(format!("{FILE}.damaged"))).unwrap();
            assert_eq!(kept, damaged.as_bytes());
            let adopted = migrate(
                d.path(),
                &["old".to_owned()],
                &[],
                PhraseBackup::Verified,
                false,
                &held(),
            );
            for wallet in ["new", "old"] {
                assert_eq!(cap(&adopted, &[wallet.into()]), Cap::Waits, "{wallet}");
            }
        }
        // The new file can't be saved: the damaged one is still there, not an absent one that
        // would take the earlier list.
        std::fs::write(d.path().join(FILE), "{").unwrap();
        std::fs::create_dir(d.path().join(format!("{FILE}.tmp"))).unwrap();
        importing(d.path(), "new", &held()).unwrap_err();
        assert_eq!(std::fs::read(d.path().join(FILE)).unwrap(), b"{");
    }

    /// The save after the wallet was added failed: what the save before it wrote stands.
    #[test]
    fn a_wallet_being_added_is_pending_and_a_refused_one_keeps_its_earlier_fact() {
        let d = dir();
        assert_eq!(importing(d.path(), "new", &held()).unwrap(), None);
        let facts = read(d.path());
        assert_eq!(cap(&facts, &["new".into()]), Cap::Waits);
        let facts = migrate(
            d.path(),
            &["new".to_owned()],
            &[],
            PhraseBackup::Verified,
            false,
            &held(),
        );
        assert_eq!(cap(&facts, &["new".into()]), Cap::Waits);
        not_imported(d.path(), "new", None, &held()).unwrap();
        assert_eq!(read(d.path()).unwrap().wallets.get("new"), None);

        record(d.path(), "old", PhraseBackup::Verified, &held()).unwrap();
        let earlier = importing(d.path(), "old", &held()).unwrap();
        assert_eq!(
            read(d.path()).unwrap().of("old"),
            Some(PhraseBackup::Pending)
        );
        not_imported(d.path(), "old", earlier, &held()).unwrap();
        assert_eq!(
            read(d.path()).unwrap().of("old"),
            Some(PhraseBackup::Verified)
        );
    }

    #[test]
    fn a_dropped_check_can_no_longer_be_answered() {
        let d = dir();
        let check = for_reveal(d.path(), "w9", PHRASE).unwrap();
        drop_check(&check.ticket);
        drop_check("no-such-ticket");
        let answers = words_at(PHRASE, &check.positions);
        assert!(confirm(&check.ticket, &answers, &held()).is_err());
        assert_eq!(read(d.path()).unwrap().wallets.get("w9"), None);
    }
}
