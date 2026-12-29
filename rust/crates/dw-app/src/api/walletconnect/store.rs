//! The one owner of saved WalletConnect sessions. Each wallet's sessions are
//! sealed with its own seed in `walletconnect/state-<id>.sealed`; every read,
//! write and removal runs under [`SessionStore`]'s lock against an inventory
//! of what each wallet's file holds, through the folder's open descriptor.
//! Unavailable on platforms without one.

use std::collections::{BTreeSet, HashMap};
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use dw_engine::{NetworkSession, WalletId};
use dw_fs::{PrivateCacheDir, Replaced};
use dw_walletconnect::{PersistedState, WalletConnectClient};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use crate::error::{AppError, ErrorData};

pub(super) const STATE_DIR: &str = "walletconnect";
/// Marks removed wallets whose file is still there, outside the state
/// folder so a folder that refuses changes cannot also refuse the mark.
pub(super) const RETIRED_DIR: &str = "walletconnect-retired";
const LEGACY_STATE_FILE: &str = "state.sealed";
const SEAL_PURPOSE: &str = "walletconnect.v1";
const MAX_STATE_BYTES: u64 = 2 * 1024 * 1024;

/// The topics and expiries a wallet's file holds.
type Fingerprint = BTreeSet<(String, u64)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Status {
    /// Its sessions are in the client. `saved` is what its file holds, `None`
    /// until a write of the current sessions is durable.
    Loaded { saved: Option<Fingerprint> },
    /// A file this client has not read: the wallet is closed or not yet
    /// loaded. Never written or deleted by a save.
    Unread,
    /// Like `Unread`, for a file whose last write, by an earlier client, was
    /// not durable. The next sync loads it, if its wallet is open, and
    /// writes it again; the save is reported failed until a write is durable.
    Unflushed,
    /// An open wallet whose file could not be read for a reason other than
    /// the file itself. Like `Unread`, but its sessions cannot be saved
    /// until the next sync reads it.
    Unavailable,
    /// A file proven unreadable: not a sole owner-only regular file, of an
    /// invalid size, or one its seed cannot open. Only a reset deletes it.
    Blocked,
    /// The wallet was removed but its file is not durably deleted yet. Never
    /// loaded; every later operation records the removal in [`RETIRED_DIR`]
    /// until that record is `marked` durable, and only then retries the
    /// deletion.
    Retired { marked: bool },
}

#[derive(Serialize, Deserialize)]
struct SealedEnvelope {
    version: u32,
    sealed: String,
}

struct Inventory {
    session: Weak<NetworkSession>,
    client: Option<WalletConnectClient>,
    wallets: HashMap<WalletId, Status>,
}

#[derive(Default)]
pub(super) struct SessionStore {
    inventory: Mutex<Option<Inventory>>,
    save_failed: AtomicBool,
    blocked: AtomicBool,
}

/// What [`Locked::sync`] changed in the client.
#[derive(Default)]
pub(super) struct Synced {
    pub(super) changed: bool,
    pub(super) restored: bool,
    pub(super) forgotten: Vec<String>,
}

impl SessionStore {
    /// Takes the store's lock for `session`. With an enabled `client`,
    /// `Loaded` refers to it: a different client than the last one starts
    /// with nothing loaded. A disabled one was torn down and is never adopted.
    pub(super) async fn lock<'a>(
        &'a self,
        session: &'a Arc<NetworkSession>,
        client: Option<&WalletConnectClient>,
    ) -> Result<Locked<'a>, AppError> {
        let mut guard = self.inventory.lock().await;
        let current = guard
            .as_ref()
            .is_some_and(|inv| Weak::ptr_eq(&inv.session, &Arc::downgrade(session)));
        if !current {
            *guard = Some(Inventory {
                session: Arc::downgrade(session),
                client: None,
                wallets: scan(session).map_err(storage_error)?,
            });
        }
        let inv = guard.as_mut().expect("inventory was just set");
        if let Some(client) = client
            && !inv.client.as_ref().is_some_and(|c| c.same_client(client))
            && client.is_enabled().await
        {
            inv.client = Some(client.clone());
            for status in inv.wallets.values_mut() {
                match status {
                    Status::Loaded { saved: Some(_) } => *status = Status::Unread,
                    Status::Loaded { saved: None } => *status = Status::Unflushed,
                    _ => {}
                }
            }
        }
        let mut locked = Locked {
            guard,
            session,
            store: self,
        };
        locked.retry_retired();
        Ok(locked)
    }

    pub(super) fn save_failed(&self) -> bool {
        self.save_failed.load(Ordering::Acquire)
    }

    /// Whether a saved file could not be read, as of the last operation.
    pub(super) fn blocked(&self) -> bool {
        self.blocked.load(Ordering::Acquire)
    }
}

pub(super) struct Locked<'a> {
    guard: MutexGuard<'a, Option<Inventory>>,
    session: &'a Arc<NetworkSession>,
    store: &'a SessionStore,
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        let wallets = self.inv().wallets.values();
        let failed = (wallets.clone()).any(|s| {
            matches!(
                s,
                Status::Retired { .. }
                    | Status::Unavailable
                    | Status::Unflushed
                    | Status::Loaded { saved: None }
            )
        });
        let blocked = wallets.clone().any(|s| *s == Status::Blocked);
        self.store.save_failed.store(failed, Ordering::Release);
        self.store.blocked.store(blocked, Ordering::Release);
    }
}

impl Locked<'_> {
    fn inv(&self) -> &Inventory {
        self.guard
            .as_ref()
            .expect("a locked store has an inventory")
    }

    fn wallets(&mut self) -> &mut HashMap<WalletId, Status> {
        &mut self
            .guard
            .as_mut()
            .expect("a locked store has an inventory")
            .wallets
    }

    #[cfg(test)]
    pub(super) fn status(&self, wallet: &WalletId) -> Option<Status> {
        self.inv().wallets.get(wallet).cloned()
    }

    fn ids(&self, keep: impl Fn(&Status) -> bool) -> Vec<WalletId> {
        let wallets = &self.inv().wallets;
        wallets
            .iter()
            .filter(|(_, s)| keep(s))
            .map(|(w, _)| *w)
            .collect()
    }

    /// Whether a wallet's saved file cannot be read. Without a client, the
    /// open wallets' files are read first to find out.
    pub(super) fn is_blocked(&mut self) -> Result<bool, AppError> {
        if self.inv().client.is_none() {
            for wallet in open_wallets(self.session)? {
                if matches!(
                    self.inv().wallets.get(&wallet),
                    None | Some(Status::Unread | Status::Unavailable)
                ) {
                    let status = match read_wallet(self.session, &wallet) {
                        Ok(None) => {
                            self.wallets().remove(&wallet);
                            continue;
                        }
                        Ok(Some(_)) => Status::Unread,
                        Err(Unreadable::Unavailable) => Status::Unavailable,
                        Err(Unreadable::Corrupt) => Status::Blocked,
                    };
                    self.wallets().insert(wallet, status);
                }
            }
        }
        Ok(self.inv().wallets.values().any(|s| *s == Status::Blocked))
    }

    /// Loads the saved sessions of every open wallet not loaded yet into the
    /// client, and saves then drops from it those of every loaded wallet
    /// that was closed. A removed wallet is left to [`Self::remove_wallet`].
    pub(super) async fn sync(&mut self) -> Result<Synced, AppError> {
        let Some(client) = self.inv().client.clone() else {
            return Ok(Synced::default());
        };
        let states = self
            .session
            .wallet_load_states()
            .map_err(|e| AppError::invalid_argument(format!("could not list the wallets: {e}")))?;
        let mut synced = Synced::default();
        let open: Vec<WalletId> = (states.iter().filter(|w| w.loaded))
            .map(|w| w.wallet_id)
            .collect();
        let closed: Vec<WalletId> = (states.iter().filter(|w| !w.loaded))
            .map(|w| w.wallet_id)
            .collect();
        for wallet in self.ids(|s| *s == Status::Unflushed) {
            if open.contains(&wallet) {
                continue;
            }
            let status = match read_wallet(self.session, &wallet) {
                Ok(saved) => {
                    let saved = saved.unwrap_or_else(PersistedState::empty);
                    match write_wallet(self.session, &wallet, &saved) {
                        Ok(Replaced::Durable) => Status::Unread,
                        _ => {
                            tracing::warn!("could not write a closed wallet's WalletConnect sessions again");
                            continue;
                        }
                    }
                }
                Err(Unreadable::Unavailable) => continue,
                Err(Unreadable::Corrupt) => Status::Blocked,
            };
            synced.changed = true;
            self.wallets().insert(wallet, status);
        }
        let mut rewrite = Vec::new();
        for wallet in open {
            let before = self.inv().wallets.get(&wallet).cloned();
            let unflushed = before == Some(Status::Unflushed);
            if !matches!(
                before,
                None | Some(Status::Unread | Status::Unavailable | Status::Unflushed)
            ) {
                continue;
            }
            let status = match read_wallet(self.session, &wallet) {
                Ok(saved) => {
                    let sessions = saved.unwrap_or_else(PersistedState::empty);
                    let saved = fingerprint(&sessions);
                    if !sessions.sessions.is_empty() {
                        client
                            .restore_sessions(sessions)
                            .await
                            .map_err(client_error)?;
                        synced.restored = true;
                    }
                    if unflushed {
                        rewrite.push(wallet);
                        Status::Loaded { saved: None }
                    } else {
                        Status::Loaded { saved: Some(saved) }
                    }
                }
                Err(Unreadable::Unavailable) if unflushed => Status::Unflushed,
                Err(Unreadable::Unavailable) => Status::Unavailable,
                Err(Unreadable::Corrupt) => Status::Blocked,
            };
            synced.changed |= before.as_ref() != Some(&status)
                && matches!(status, Status::Blocked | Status::Unavailable);
            self.wallets().insert(wallet, status);
        }
        synced.changed |= synced.restored;
        if !rewrite.is_empty()
            && let Some(snapshot) = client.snapshot_if_enabled().await
        {
            for wallet in rewrite {
                if matches!(self.publish(&wallet, &snapshot), Ok(Replaced::Durable)) {
                    synced.changed = true;
                }
            }
        }
        let unavailable: Vec<WalletId> = (closed.iter())
            .filter(|w| self.inv().wallets.get(w) == Some(&Status::Unavailable))
            .copied()
            .collect();
        if !unavailable.is_empty()
            && let Some(snapshot) = client.snapshot_if_enabled().await
        {
            for wallet in unavailable {
                if own_sessions(&snapshot, &wallet).sessions.is_empty() {
                    self.wallets().insert(wallet, Status::Unread);
                    synced.changed = true;
                }
            }
        }
        let closing = self.ids(|s| matches!(s, Status::Loaded { .. }));
        let closing: Vec<WalletId> = closing.into_iter().filter(|w| closed.contains(w)).collect();
        if closing.is_empty() {
            return Ok(synced);
        }
        for wallet in closing {
            let owner = hex::encode(wallet.0);
            let mut written = None;
            let forgotten = client
                .forget_wallet_sessions(&owner, |state| {
                    written = Some(self.publish(&wallet, state));
                    matches!(written, Some(Ok(Replaced::Durable)))
                })
                .await;
            let Some(forgotten) = forgotten else {
                if written.is_some() {
                    tracing::warn!("kept a closed wallet's WalletConnect sessions, as they could not be saved");
                }
                continue;
            };
            synced.forgotten.extend(forgotten);
            self.wallets().insert(wallet, Status::Unread);
            synced.changed = true;
        }
        Ok(synced)
    }

    /// Writes the file of every loaded wallet whose sessions changed since
    /// its last durable write; `Err` while any change is not durable.
    pub(super) async fn save(&mut self) -> Result<(), AppError> {
        let Some(client) = self.inv().client.clone() else {
            return Ok(());
        };
        let Some(snapshot) = client.snapshot_if_enabled().await else {
            return Ok(());
        };
        let mut result = Ok(());
        for wallet in self.ids(|s| matches!(s, Status::Loaded { .. })) {
            let current = Some(fingerprint(&own_sessions(&snapshot, &wallet)));
            if self.inv().wallets.get(&wallet) == Some(&Status::Loaded { saved: current }) {
                continue;
            }
            match self.publish(&wallet, &snapshot) {
                Ok(Replaced::Durable) => {}
                Ok(Replaced::Unsynced(e)) => result = Err(storage_error(e)),
                Err(e) => result = Err(e),
            }
        }
        if result.is_ok() {
            result = self.outstanding();
        }
        if let Err(e) = &result {
            tracing::warn!(error = %e.message, "could not save WalletConnect state");
        }
        result
    }

    /// `Err` while a wallet's file still waits for a read, a rewrite or,
    /// for a removed wallet, its deletion.
    fn outstanding(&self) -> Result<(), AppError> {
        let wallets = self.inv().wallets.values();
        let message = if (wallets.clone()).any(|s| matches!(s, Status::Retired { .. })) {
            "the saved sessions of a removed wallet could not be deleted"
        } else if (wallets.clone()).any(|s| *s == Status::Unflushed) {
            "the saved sessions of a wallet could not be written again"
        } else if wallets.clone().any(|s| *s == Status::Unavailable) {
            "the saved sessions of a wallet could not be read, so its changes are not saved"
        } else {
            return Ok(());
        };
        Err(AppError::invalid_argument(message))
    }

    /// Saves `after` for the wallet that approved a session being
    /// disconnected: its file only, whatever other files hold. A removed
    /// wallet has no file, and one whose file is unreadable or retired never
    /// saved the session or is never loaded again, so nothing is written;
    /// any other wallet refuses.
    pub(super) fn save_disconnect(
        &mut self,
        owner: Option<&str>,
        after: &PersistedState,
    ) -> Result<Replaced, AppError> {
        let refused = || {
            AppError::invalid_argument("the wallet that approved this app has no loaded sessions")
        };
        let wallet = owner
            .and_then(|o| crate::state::parse_wallet_id(o).ok())
            .ok_or_else(refused)?;
        let registered = (self.session.wallet_load_states())
            .map_err(|e| AppError::invalid_argument(format!("could not list the wallets: {e}")))?
            .iter()
            .any(|w| w.wallet_id == wallet);
        if !registered {
            return Ok(Replaced::Durable);
        }
        match self.inv().wallets.get(&wallet).cloned() {
            Some(Status::Loaded { .. }) => self.publish(&wallet, after),
            Some(Status::Blocked | Status::Retired { .. }) => Ok(Replaced::Durable),
            Some(Status::Unavailable | Status::Unflushed) => Err(AppError::invalid_argument(
                "the saved sessions of the wallet that approved this app could not be read yet; try again",
            )),
            _ => Err(refused()),
        }
    }

    /// Deletes every unreadable file, never following a link at its name.
    /// Each one's wallet is unblocked only once its deletion is durable; the
    /// client's sessions for it are saved by the next save.
    pub(super) fn reset(&mut self) -> Result<(), AppError> {
        let loaded = self.inv().client.is_some();
        let mut result = Ok(());
        for wallet in self.ids(|s| *s == Status::Blocked) {
            match delete_entry(self.session, &state_file(&wallet)) {
                Ok(Replaced::Durable) if loaded => {
                    self.wallets()
                        .insert(wallet, Status::Loaded { saved: None });
                }
                Ok(Replaced::Durable) => {
                    self.wallets().remove(&wallet);
                }
                Ok(Replaced::Unsynced(e)) | Err(e) => result = Err(storage_error(e)),
            }
        }
        result
    }

    /// Deletes a removed wallet's file once its removal is recorded durably
    /// in [`RETIRED_DIR`], so a crash leaves either no file or the record.
    /// A wallet with no file needs no record. Until both are durable the
    /// wallet is retired: its file is never loaded again and every later
    /// lock retries.
    pub(super) fn remove_wallet(&mut self, wallet: &WalletId) -> Result<(), AppError> {
        self.wallets().remove(wallet);
        let name = state_file(wallet);
        let has_file = listed(open_state_dir(self.session, false))
            .map_or(true, |names| names.contains(&name));
        if !has_file && matches!(delete_entry(self.session, &name), Ok(Replaced::Durable)) {
            return Ok(());
        }
        self.wallets()
            .insert(*wallet, Status::Retired { marked: false });
        self.retire(wallet)
    }

    fn retry_retired(&mut self) {
        for wallet in self.ids(|s| matches!(s, Status::Retired { .. })) {
            let _ = self.retire(&wallet);
        }
    }

    /// Records `wallet`'s removal durably, unless it is, and only then
    /// deletes its file; the record goes once the deletion is durable. Until
    /// both are, the wallet stays retired for the next retry, which writes an
    /// unrecorded removal's record again before touching the file.
    fn retire(&mut self, wallet: &WalletId) -> Result<(), AppError> {
        let mark = hex::encode(wallet.0);
        if self.inv().wallets.get(wallet) == Some(&Status::Retired { marked: false }) {
            match retired_dir(self.session, true).and_then(|dir| write_entry(&dir, &mark, b"retired")) {
                Ok(Replaced::Durable) => {
                    self.wallets()
                        .insert(*wallet, Status::Retired { marked: true });
                }
                Ok(Replaced::Unsynced(e)) | Err(e) => return Err(storage_error(e)),
            }
        }
        match delete_entry(self.session, &state_file(wallet)) {
            Ok(Replaced::Durable) => {}
            Ok(Replaced::Unsynced(e)) | Err(e) => return Err(storage_error(e)),
        }
        let unmarked = retired_dir(self.session, false).and_then(|dir| dir.remove_file(&mark));
        if matches!(unmarked, Ok(Replaced::Durable)) || is_not_found(&unmarked) {
            self.wallets().remove(wallet);
            return Ok(());
        }
        Err(AppError::invalid_argument(
            "the record of a removed wallet's WalletConnect sessions could not be deleted",
        ))
    }

    /// Writes `wallet`'s sessions in `state` to its file, or deletes the file
    /// when it has none, and records what the file now holds.
    fn publish(&mut self, wallet: &WalletId, state: &PersistedState) -> Result<Replaced, AppError> {
        let own = own_sessions(state, wallet);
        let written = write_wallet(self.session, wallet, &own);
        let saved = matches!(written, Ok(Replaced::Durable)).then(|| fingerprint(&own));
        self.wallets().insert(*wallet, Status::Loaded { saved });
        written
    }
}

fn storage_error(e: std::io::Error) -> AppError {
    AppError::invalid_argument(format!("walletconnect state: {e}"))
}

/// The client's refusal. What an app or the relay put into it is kept apart,
/// so that nothing takes it for the wallet's own words.
pub(super) fn client_error(e: dw_walletconnect::Error) -> AppError {
    use dw_walletconnect::Error::{InvalidUri, Protocol, Relay, UnsupportedEvents, UnsupportedMethod, UnsupportedNamespace};
    let text = e.to_string();
    let (InvalidUri(said) | UnsupportedNamespace(said) | UnsupportedMethod(said) | UnsupportedEvents(said) | Relay(said) | Protocol(said)) = e
    else {
        return AppError::invalid_argument(text);
    };
    let ours = text.strip_suffix(&said).unwrap_or_default().trim_end_matches(": ");
    AppError::invalid_argument(ours).with(ErrorData::Reason { reason: said })
}

fn is_not_found<T>(r: &std::io::Result<T>) -> bool {
    r.as_ref().is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn open_wallets(session: &NetworkSession) -> Result<Vec<WalletId>, AppError> {
    session
        .wallet_infos()
        .map(|infos| infos.into_iter().map(|w| w.wallet_id).collect())
        .map_err(|e| AppError::invalid_argument(format!("could not list the wallets: {e}")))
}

pub(super) fn state_file(wallet: &WalletId) -> String {
    format!("state-{}.sealed", hex::encode(wallet.0))
}

fn wallet_of(name: &str, prefix: &str, suffix: &str) -> Option<WalletId> {
    let hex = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    let mut id = [0u8; 32];
    hex::decode_to_slice(hex, &mut id).ok()?;
    Some(WalletId(id))
}

/// The state folder, opened without following a link at its name and
/// refused unless it is an owner-only directory, so a folder swapped for a
/// link afterwards cannot move any operation outside the network's folder.
fn open_state_dir(session: &NetworkSession, create: bool) -> std::io::Result<PrivateCacheDir> {
    PrivateCacheDir::open(&session.data_dir().join(STATE_DIR), create)
}

fn retired_dir(session: &NetworkSession, create: bool) -> std::io::Result<PrivateCacheDir> {
    PrivateCacheDir::open(&session.data_dir().join(RETIRED_DIR), create)
}

fn listed(dir: std::io::Result<PrivateCacheDir>) -> std::io::Result<Vec<String>> {
    match dir.and_then(|dir| dir.list_regular_files()) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        listed => Ok(listed?.into_iter().map(|(name, _)| name).collect()),
    }
}

/// Every wallet with a saved file, unread, and every retired one. The
/// unreleased single `state.sealed` file is deleted.
fn scan(session: &NetworkSession) -> std::io::Result<HashMap<WalletId, Status>> {
    if let Err(e) =
        open_state_dir(session, false).and_then(|dir| dir.remove_file(LEGACY_STATE_FILE))
        && e.kind() != ErrorKind::NotFound
    {
        tracing::warn!(error = %e, "could not delete the old WalletConnect state file");
    }
    let mut wallets = HashMap::new();
    for name in listed(open_state_dir(session, false)).unwrap_or_default() {
        if let Some(wallet) = wallet_of(&name, "state-", ".sealed") {
            wallets.insert(wallet, Status::Unread);
        }
    }
    for name in listed(retired_dir(session, false))? {
        if let Some(wallet) = wallet_of(&name, "", "") {
            wallets.insert(wallet, Status::Retired { marked: true });
        }
    }
    Ok(wallets)
}

fn own_sessions(state: &PersistedState, wallet: &WalletId) -> PersistedState {
    let owner = hex::encode(wallet.0);
    PersistedState {
        sessions: (state.sessions.iter())
            .filter(|s| s.wallet_id.as_deref() == Some(owner.as_str()))
            .cloned()
            .collect(),
        ..PersistedState::empty()
    }
}

fn fingerprint(state: &PersistedState) -> Fingerprint {
    state
        .sessions
        .iter()
        .map(|s| (s.topic.clone(), s.expiry))
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Makes this thread's state writes and deletions report a failed folder sync.
    pub(super) static FAIL_DIR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Makes this thread's state reads fail as a transient I/O error would.
    pub(super) static FAIL_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn injected_read(read: std::io::Result<dw_fs::CacheRead>) -> std::io::Result<dw_fs::CacheRead> {
    #[cfg(test)]
    if FAIL_READ.get() {
        return Err(std::io::Error::other("injected read failure"));
    }
    read
}

fn injected(published: std::io::Result<Replaced>) -> std::io::Result<Replaced> {
    #[cfg(test)]
    if FAIL_DIR_SYNC.get() && published.is_ok() {
        return Ok(Replaced::Unsynced(std::io::Error::other(
            "injected directory sync failure",
        )));
    }
    published
}

fn write_entry(dir: &PrivateCacheDir, name: &str, bytes: &[u8]) -> std::io::Result<Replaced> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    injected(dir.replace_file(&tmp, name, bytes))
}

/// Unlinks whatever non-directory entry has `name` in the state folder, never
/// following a link there, then syncs the folder; a missing one is not an error.
fn delete_entry(session: &NetworkSession, name: &str) -> std::io::Result<Replaced> {
    let dir = match open_state_dir(session, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Replaced::Durable),
        dir => dir?,
    };
    match dir.remove_entry(name) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    injected(dir.remove_file(name))
}

/// Seals `state` with `wallet`'s seed into its file, or deletes the file when
/// `state` has no session.
pub(super) fn write_wallet(
    session: &NetworkSession,
    wallet: &WalletId,
    state: &PersistedState,
) -> Result<Replaced, AppError> {
    if state.sessions.is_empty() {
        return delete_entry(session, &state_file(wallet)).map_err(storage_error);
    }
    let plain = state.to_zeroizing_json().map_err(client_error)?;
    let sealed = session
        .vault()
        .seal_wallet_data(&wallet.0, SEAL_PURPOSE, &plain)
        .map_err(|_| AppError::invalid_argument("could not seal WalletConnect state"))?;
    let envelope = SealedEnvelope {
        version: 1,
        sealed: BASE64.encode(sealed),
    };
    let encoded =
        serde_json::to_vec(&envelope).map_err(|e| AppError::invalid_argument(e.to_string()))?;
    if encoded.len() as u64 > MAX_STATE_BYTES {
        return Err(AppError::invalid_argument(
            "WalletConnect state is too large to save",
        ));
    }
    open_state_dir(session, true)
        .and_then(|dir| write_entry(&dir, &state_file(wallet), &encoded))
        .map_err(storage_error)
}

/// Why a wallet's file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unreadable {
    /// The file itself is bad; reading it again cannot help.
    Corrupt,
    /// Reading failed for another reason; a later read may succeed.
    Unavailable,
}

/// The sessions `wallet`'s file holds for it; `Ok(None)` without a file.
pub(super) fn read_wallet(
    session: &NetworkSession,
    wallet: &WalletId,
) -> Result<Option<PersistedState>, Unreadable> {
    let read = open_state_dir(session, false)
        .and_then(|dir| injected_read(dir.read_file_checked(&state_file(wallet), MAX_STATE_BYTES)));
    let raw = match read {
        Ok(dw_fs::CacheRead::Hit(raw, _)) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(dw_fs::CacheRead::InvalidSize(_)) => return Err(Unreadable::Corrupt),
        Err(e) => {
            tracing::warn!(error = %e, "could not read WalletConnect sealed state");
            return Err(if dw_fs::is_invalid_entry(&e) {
                Unreadable::Corrupt
            } else {
                Unreadable::Unavailable
            });
        }
    };
    let envelope =
        serde_json::from_slice::<SealedEnvelope>(&raw).map_err(|_| Unreadable::Corrupt)?;
    if envelope.version != 1 {
        return Err(Unreadable::Corrupt);
    }
    let sealed = BASE64.decode(&envelope.sealed).map_err(|_| Unreadable::Corrupt)?;
    let plain = session
        .vault()
        .open_wallet_data(&wallet.0, SEAL_PURPOSE, &sealed)
        .map_err(|e| match e {
            dw_vault::VaultError::Corrupt(_) => Unreadable::Corrupt,
            _ => Unreadable::Unavailable,
        })?;
    let state = PersistedState::from_json_slice(&plain).map_err(|_| Unreadable::Corrupt)?;
    Ok(Some(own_sessions(&state, wallet)))
}
