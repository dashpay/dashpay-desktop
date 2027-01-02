//! The persister open through this crate, and the process gate restore
//! checks (Q82-G1 F4-a/F4-b).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use platform_wallet_storage::{
    LoadPolicy, SqlitePersister, SqlitePersisterConfig, WalletStorageError,
};

use crate::error::{Result, StoreUpgradeError};

/// Proof that `SqlitePersister::open` succeeded on a network directory's
/// `wallet.sqlite` in this process.
///
/// Sealed: the only constructor is [`PersisterOpened::open`], which opens the
/// persister itself, so a token can't exist without a successful open. The
/// store counts as held while any clone of the returned `Arc` lives, whether
/// or not the token does. Taking the persister out of its `Arc`
/// (`Arc::into_inner`, `Arc::try_unwrap`) ends the hold while the store is
/// open: callers must not. A wrapper can't close that, since
/// `PlatformWalletManager` takes the `Arc<SqlitePersister>` itself.
#[derive(Debug)]
pub struct PersisterOpened {
    network_dir: PathBuf,
}

fn held_dirs() -> &'static Mutex<HashMap<PathBuf, Weak<SqlitePersister>>> {
    static HELD: OnceLock<Mutex<HashMap<PathBuf, Weak<SqlitePersister>>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether this process looks at `network_dir`'s `wallet.sqlite` for the first
/// time. Each check of that file ([`crate::precheck`]), which everything that
/// changes it follows, and each open of its persister asks here before it touches
/// the file, and no entry ever goes. So at a first look no connection of this
/// process is open on it; later, one left over from a closed store could be.
pub(crate) fn first_look(network_dir: &Path) -> bool {
    static SEEN: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key(network_dir))
}

#[cfg(not(test))]
static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    static OPENED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn set_opened() {
    #[cfg(not(test))]
    OPENED.store(true, std::sync::atomic::Ordering::SeqCst);
    #[cfg(test)]
    OPENED.with(|o| o.set(true));
}

/// Whether any store has opened, or begun opening, in this process.
pub fn stores_opened_in_process() -> bool {
    #[cfg(not(test))]
    return OPENED.load(std::sync::atomic::Ordering::SeqCst);
    #[cfg(test)]
    return OPENED.with(|o| o.get());
}

#[cfg(test)]
pub(crate) fn reset_opened_for_test() {
    OPENED.with(|o| o.set(false));
}

/// Record that this process is about to open a network directory's stores
/// (vault, `app.sqlite`, the persister). From here on [`crate::restore`]
/// refuses: a restore runs only before any store opens in the process.
pub fn note_stores_opening() {
    set_opened();
}

/// The config [`crate::reconcile_fork_store`] rehearsed and reconciled with,
/// by network directory, as `Debug` text.
fn reconciled() -> &'static Mutex<HashMap<PathBuf, String>> {
    static RECONCILED: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    RECONCILED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn note_reconciled(network_dir: &Path, config: &SqlitePersisterConfig) {
    reconciled()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key(network_dir), format!("{config:?}"));
}

/// Whether this process upgraded the store of `network_dir`, or finished its
/// upgrade, and has not had it open.
pub(crate) fn upgraded_and_never_opened(network_dir: &Path) -> bool {
    let key = key(network_dir);
    reconciled()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&key)
        && !held_dirs()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&key)
}

fn refuse_unreconciled_config(network_dir: &Path, config: &SqlitePersisterConfig) -> Result<()> {
    if config.auto_backup_dir.is_none() {
        return Err(StoreUpgradeError::OpenConfigUnsupported {
            detail: "auto_backup_dir is None".into(),
        });
    }
    let same = reconciled()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key(network_dir))
        .is_none_or(|rehearsed| *rehearsed == format!("{config:?}"));
    if !same {
        return Err(StoreUpgradeError::OpenConfigUnsupported {
            detail: "not the config reconcile_fork_store rehearsed".into(),
        });
    }
    Ok(())
}

fn key(network_dir: &Path) -> PathBuf {
    network_dir
        .canonicalize()
        .unwrap_or_else(|_| network_dir.to_path_buf())
}

/// Whether a persister opened through [`PersisterOpened::open`] for
/// `network_dir` is still alive.
pub(crate) fn is_held(network_dir: &Path) -> bool {
    held_dirs()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key(network_dir))
        .is_some_and(|w| w.strong_count() > 0)
}

#[cfg(test)]
thread_local! {
    pub(crate) static PROBE_FOR_OPEN: std::cell::RefCell<Option<Option<crate::adopters::P9aStatus>>> =
        const { std::cell::RefCell::new(None) };
}

fn probe_for_open() -> Option<crate::adopters::P9aStatus> {
    #[cfg(test)]
    if let Some(forced) = PROBE_FOR_OPEN.with(|p| p.borrow().clone()) {
        return forced;
    }
    #[cfg(test)]
    crate::tests::build();
    crate::adopters::Adopters::cached().map(|a| a.p9a_status().clone())
}

fn refuse_unless_probed() -> Result<()> {
    match probe_for_open() {
        None => Err(StoreUpgradeError::ProbeNotRun),
        Some(crate::adopters::P9aStatus::Broken { detail }) => {
            Err(StoreUpgradeError::P9aBroken { detail })
        }
        Some(_) => Ok(()),
    }
}

pub(crate) fn refuse_if_held(network_dir: &Path) -> Result<()> {
    if is_held(network_dir) {
        return Err(StoreUpgradeError::StoreHeld {
            path: network_dir.to_path_buf(),
        });
    }
    Ok(())
}

impl PersisterOpened {
    /// Open the persister for `config.path` (a network directory's
    /// `wallet.sqlite`) and mint the token. Refuses, opening nothing, when
    /// the load policy is not `Strict` (Q78 R6), when auto-backups are off or
    /// `config` is not the one [`crate::reconcile_fork_store`] used in this
    /// process, when this build's probe has not run or read Broken (Q78-A
    /// A4), and while a restore is requested or part-done there. Upstream's
    /// `AlreadyOpen` comes back as [`StoreUpgradeError::StoreHeld`], never as
    /// an empty store (F4-d). The process gate is set first, so even a
    /// refused open keeps restore off until the next start.
    pub fn open(config: SqlitePersisterConfig) -> Result<(Arc<SqlitePersister>, Self)> {
        let network_dir = crate::precheck::parent_dir(&config.path)?.to_path_buf();
        set_opened();
        if config.load_policy != LoadPolicy::Strict {
            return Err(StoreUpgradeError::NonStrictOpen {
                policy: format!("{:?}", config.load_policy),
            });
        }
        refuse_unreconciled_config(&network_dir, &config)?;
        refuse_unless_probed()?;
        crate::restore::refuse_if_restore_pending(&network_dir)?;
        first_look(&network_dir);
        let persister =
            Arc::new(SqlitePersister::open(config).map_err(|e| map_open_error(e, &network_dir))?);
        held_dirs()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key(&network_dir), Arc::downgrade(&persister));
        Ok((persister, Self { network_dir }))
    }

    pub fn network_dir(&self) -> &Path {
        &self.network_dir
    }
}

pub(crate) fn map_open_error(e: WalletStorageError, network_dir: &Path) -> StoreUpgradeError {
    match e {
        WalletStorageError::AlreadyOpen { path } => StoreUpgradeError::StoreHeld { path },
        other => StoreUpgradeError::PersisterOpen {
            dir: network_dir.to_path_buf(),
            source: Box::new(other),
        },
    }
}
