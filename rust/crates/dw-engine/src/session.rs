use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use dash_sdk::SdkBuilder;
use dash_sdk::dapi_grpc::tonic::transport::{Certificate, ClientTlsConfig, Endpoint};
use dash_sdk::sdk::AddressList;
use dash_spv::chain::CheckpointManager;
use dash_spv::{ClientConfig, DevnetConfig, EventHandler};
use dashcore::Txid;
use dpp::version::PlatformVersion;
use dw_appdb::{APP_DB_FILE, APP_DB_LOCK_FILE, AppDb};
use dw_vault::{VAULT_DIR, Vault, VaultConfig};
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use platform_wallet::PlatformWalletManager;
use platform_wallet::spv::HeaderLookup;
use platform_wallet_storage::SqlitePersister;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::{Error as PemError, PemObject};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::context::LazyTrustedContext;
use crate::events::{SessionHub, SessionPump, WalletName};
use crate::fsutil::{create_owned_dir, create_owned_file};
use crate::gate::{OpGate, OpGuard, WalletLifecycle};
use crate::platform::trust::{self, SharedContext, TrustProvider};
use crate::{DashNetwork, EngineError, EngineEvent, EventSink, NoticeCode};

pub(crate) type Manager = PlatformWalletManager<crate::store::WalletStore>;
type AssetLockGates = std::collections::HashMap<(WalletId, Txid), Weak<tokio::sync::RwLock<()>>>;

fn configure_spv_masternodes(
    config: &mut ClientConfig,
    regtest_opt_in: impl FnOnce() -> Option<OsString>,
) {
    config.enable_masternodes = config.network != dashcore::Network::Regtest
        || regtest_opt_in().is_some_and(|value| value == "1");
}

/// File name of the platform-wallet SQLite database inside a network dir.
pub const WALLET_DB_FILE: &str = "wallet.sqlite";
/// dash-spv storage directory inside a network dir.
pub const SPV_DIR: &str = "spv";
/// DashPay avatar thumbnails inside a network dir (DASHPAY §3.4).
pub const AVATARS_DIR: &str = "avatars";

/// Network-scoped wallet id (key-wallet folds the network into the digest,
/// so the same mnemonic has a different id per network).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WalletId(pub [u8; 32]);

impl fmt::Display for WalletId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

impl fmt::Debug for WalletId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WalletId({self})")
    }
}

impl FromStr for WalletId {
    type Err = EngineError;
    /// Accepts exactly 64 lower-case hex characters (the contract's id form).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(EngineError::InvalidArgument(
                "wallet id must be 64 lower-case hex characters".into(),
            ));
        }
        let bytes = hex::decode(s)
            .map_err(|e| EngineError::InvalidArgument(format!("wallet id is not hex: {e}")))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| EngineError::InvalidArgument("wallet id must be 32 bytes".into()))?;
        Ok(WalletId(arr))
    }
}

/// Core balance buckets in duffs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalletBalances {
    pub confirmed: u64,
    pub unconfirmed: u64,
    /// Part of `unconfirmed` held back by restore holds on inputs or outputs
    /// from before a store restore: excluded from Home's displayed total.
    pub restore_held: u64,
    pub immature: u64,
    pub locked: u64,
    pub total: u64,
    /// Fully mixed CoinJoin balance (QT-043, `CoinJoinBalances.fully_mixed`)
    /// once the wallet's CoinJoin status was computed; before that, the
    /// spendable balance (confirmed + unconfirmed) of the DIP9 CoinJoin
    /// accounts.
    pub coinjoin: u64,
    /// The coins kept out of every bucket above, and out of spending,
    /// while the payment they come from may never confirm (Q100 E1,
    /// `crate::withhold`): shown as pending.
    pub withheld: u64,
    /// The scan has not reached the wallet's birth block yet: the buckets
    /// hold what the wallet has seen so far (mempool and InstantSend
    /// payments included) and can miss coins in blocks not scanned yet.
    /// `false` says only that the birth block was scanned: a wallet born
    /// long ago is still behind the tip while SPV syncs (the sync snapshot).
    pub catching_up: bool,
    /// The coins drops of payments that can never confirm hold while what
    /// beat them is unfinished (#170, #749), summed: none of them counts in
    /// a bucket above. Read from the hold set, never from a balance. A coin
    /// whose value the wallet does not know is not summed but counted in
    /// `held_unvalued`.
    pub held_unfinished: u64,
    /// The held coins whose value the wallet does not know: no transaction
    /// the history holds made them.
    pub held_unvalued: u32,
    /// A held coin awaits what spends it: a transaction that uses it, or
    /// that beat its payment, isn't ChainLocked yet (#749, Q81b S2). A
    /// remove-and-restore would credit it meanwhile.
    pub held_awaiting: bool,
}

/// Result of [`NetworkSession::create_wallet`]: the wallet's seed is in the
/// vault; the phrase is returned for headless hosts (dwcli, tests) that have
/// no other way to show it.
pub struct CreatedWallet {
    pub wallet_id: WalletId,
    pub mnemonic: Zeroizing<String>,
}

impl fmt::Debug for CreatedWallet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedWallet")
            .field("wallet_id", &self.wallet_id)
            .field("mnemonic", &"<redacted>")
            .finish()
    }
}

/// How to reach the network. Empty lists mean "network defaults"; devnet and
/// regtest have no defaults and need explicit DAPI addresses.
#[derive(Clone, Default)]
pub struct SessionOptions {
    /// DAPI endpoints (`https://host:port`). Empty = SDK defaults (mainnet/testnet only).
    pub dapi_addresses: Vec<String>,
    /// Override for the trusted quorum service. Must be https on mainnet/testnet.
    pub quorum_url: Option<String>,
    /// SPV peers (`ip:port`). When non-empty, SPV connects to these only.
    pub spv_peers: Vec<String>,
    /// PEM CA certificate the SDK trusts for DAPI TLS, in addition to the
    /// system roots (a dashmate devnet gateway serves a self-signed
    /// certificate). Every certificate in the file must parse; the file may
    /// be a CA or a self-signed leaf with `CA:FALSE`, and the DAPI host name
    /// must match its subject alternative names. Replacing the system roots
    /// (pinning) needs an SDK change and is not offered.
    pub ca_cert_path: Option<PathBuf>,
    /// Protocol version the SDK starts at, used as given (a seed below the
    /// network's floor is not clamped). Auto-detect stays on and ratchets it
    /// up from what the network reports. `None` = what the public networks
    /// run (`platform::protocol::public_network_version`), and the library's
    /// floor on a devnet or regtest.
    pub initial_protocol_version: Option<u32>,
    /// The chain has no Platform (a plain dashd regtest): `start_spv` runs
    /// no DashPay bring-up and no Platform sync loops, and every wallet's
    /// `dashpay_startup` stays `NotRun`.
    pub no_platform: bool,
    /// Regtest only: dashd's JSON-RPC (`http://user:password@host:port`,
    /// txindex on) in place of DAPI for the ProRegTxs governance resolves
    /// vote outpoints with (MG-02 D80); regtest has no DAPI.
    pub collateral_rpc: Option<String>,
    /// Tests: this session's DAPI attempt timeout. `None` leaves the SDK
    /// default (10 s, rs-dapi-client `request_settings.rs`). `Some(0)`
    /// disables that deadline, so a request waits until the connection
    /// fails. Absent from production builds.
    #[cfg(test)]
    pub dapi_request_timeout: Option<Duration>,
    /// Tests: the session as a release build opens it (the trusted-only
    /// toggle ignored).
    #[cfg(test)]
    pub as_release_build: bool,
    /// Tests: the session opens before masternode sync, as every session
    /// does. Unit tests otherwise open it past masternode sync: they drive
    /// Platform over fakes, with no SPV to sync, and model a session whose
    /// reads verify (strict trust holds writes and the bring-up's answer
    /// until masternode sync).
    #[cfg(test)]
    pub before_masternode_sync: bool,
    /// Tests: the SDK the session uses in place of one built from
    /// `dapi_addresses`, a mock whose answers the test set. It is used as
    /// given: no context provider, CA, initial version or protocol version
    /// observer is set on it.
    #[cfg(test)]
    pub sdk: Option<dash_sdk::Sdk>,
}

impl std::fmt::Debug for SessionOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionOptions")
            .field("dapi_addresses", &self.dapi_addresses)
            .field("quorum_url", &self.quorum_url)
            .field("spv_peers", &self.spv_peers)
            .field("ca_cert_path", &self.ca_cert_path)
            .field("initial_protocol_version", &self.initial_protocol_version)
            .field("no_platform", &self.no_platform)
            // Its URL may carry the RPC password.
            .field(
                "collateral_rpc",
                &self.collateral_rpc.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// How long a close waits for references to the wallet database that others
/// still hold once it dropped its own (a drain, a wallet handle, an in-flight
/// read: platform-wallet `manager/mod.rs:1077-1082` at the pin). The
/// persister's in-process claim on its path goes with the last one, and a
/// reopen in this process is refused until then.
pub(crate) const PERSISTER_RELEASE: Duration = Duration::from_secs(3);

/// Waits, within [`PERSISTER_RELEASE`], for the persister's last reference
/// to go; `false` when one is still held.
async fn persister_released(persister: &Weak<SqlitePersister>) -> bool {
    released(persister).await
}

/// Data directories whose failed open left their wallet database held past
/// the release wait, with that database.
static KEPT_AFTER_FAILED_OPEN: Mutex<Vec<(PathBuf, Weak<SqlitePersister>)>> =
    Mutex::new(Vec::new());

/// Why an open of a [`KEPT_AFTER_FAILED_OPEN`] directory is refused.
pub(crate) const KEPT_AFTER_FAILED_OPEN_REFUSAL: &str = "DashPay Desktop needs to restart first. Quit DashPay Desktop and open it again. Your wallets and their payments are kept, and Try again won't work until you've restarted.";

/// The key of `data_dir` in [`KEPT_AFTER_FAILED_OPEN`], canonical as the
/// store upgrade's holder keys are.
fn kept_key(data_dir: &Path) -> PathBuf {
    data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf())
}

/// [`kept_key`] on the blocking pool: it resolves the path on disk.
async fn kept_key_off_runtime(data_dir: &Path) -> PathBuf {
    let dir = data_dir.to_path_buf();
    blocking_io(&Handle::current(), data_dir, "kept key", move || {
        kept_key(&dir)
    })
    .await
    .unwrap_or_else(|_| data_dir.to_path_buf())
}

/// Whether a failed open still holds `data_dir`'s wallet database; an entry
/// whose database was released since is dropped.
#[cfg(test)]
pub(crate) fn held_after_failed_open(data_dir: &Path) -> bool {
    held_at(&kept_key(data_dir))
}

/// Whether a failed open still holds the wallet database of the directory
/// whose [`kept_key`] is `key`; an entry released since is dropped.
fn held_at(key: &Path) -> bool {
    let mut kept = KEPT_AFTER_FAILED_OPEN
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    kept.retain(|(_, persister)| persister.strong_count() > 0);
    kept.iter().any(|(dir, _)| dir == key)
}

/// The end of an open that failed once its wallet database was open, after
/// everything holding it was dropped (Q104 104-F1): no wallet is unloaded,
/// as `remove_wallet` can delete a wallet's stored rows. The release is
/// waited for, with wallets left loaded or not, since the pinned manager no
/// longer keeps the database alive once dropped; only a database still held
/// after the wait is recorded, and while it is held the directory's next
/// open in this process is refused with [`KEPT_AFTER_FAILED_OPEN_REFUSAL`].
pub(crate) async fn release_after_failed_open(
    data_dir: &Path,
    persister: Weak<SqlitePersister>,
    #[cfg_attr(not(test), allow(unused_variables))] left_loaded: bool,
) {
    let released = persister_released(&persister).await;
    #[cfg(test)]
    failed_open_probe::record_end(data_dir, left_loaded, released);
    if released {
        return;
    }
    tracing::warn!("the wallet database stays held after a failed open until the app restarts");
    let key = kept_key_off_runtime(data_dir).await;
    (KEPT_AFTER_FAILED_OPEN
        .lock()
        .unwrap_or_else(|e| e.into_inner()))
    .push((key, persister));
}

/// Flushes the wallets a failed open leaves loaded, as a close does for
/// those it keeps (DEC-1046): their writes are committed, not closed.
async fn flush_left_loaded(persister: &Arc<SqlitePersister>, wallets: &[[u8; 32]]) {
    for &id in wallets {
        let persister = Arc::clone(persister);
        let flushed = tokio::task::spawn_blocking(move || {
            platform_wallet::changeset::PlatformWalletPersistence::flush(&*persister, id)
        })
        .await;
        if !matches!(flushed, Ok(Ok(()))) {
            tracing::warn!(wallet_id = %hex::encode(id), ?flushed, "flush after a failed open failed");
        }
    }
}

/// What the failed opens that found a shielded store configured keep, for
/// the life of the process ([`end_failed_open`], and the close of a
/// session whose open failed).
static KEPT_WHOLE_AFTER_FAILED_OPEN: Mutex<Vec<Box<dyn Send>>> = Mutex::new(Vec::new());

/// Ends an open that failed after its manager was built: shuts the manager
/// down, drops it with `held`, and then [`release_after_failed_open`].
///
/// No shielded store is configured before the session is handed out (Q86
/// F1). Were one, its spends may be ones the journal that failed has not
/// classified, so nothing is let go: the manager, its wallets, the store
/// and the wallet database stay as they are until the app restarts, and
/// the directory's next open in this process is refused with
/// [`KEPT_AFTER_FAILED_OPEN_REFUSAL`].
async fn end_failed_open(
    data_dir: &Path,
    manager: Arc<Manager>,
    persister: Arc<SqlitePersister>,
    held: impl Send + 'static,
) {
    let shielded = manager.shielded_coordinator().await.is_some();
    let report = manager.shutdown().await;
    if !report.all_clean() {
        tracing::warn!(
            ?report,
            "manager shutdown after a failed open was not clean"
        );
    }
    if shielded {
        let key = kept_key_off_runtime(data_dir).await;
        let loaded = manager.list_wallet_ids_blocking();
        tracing::error!(
            wallets = loaded.len(),
            "Q86 F1: a shielded store was configured before a failed open; it and every wallet stay as they are until the app restarts"
        );
        flush_left_loaded(&persister, &loaded).await;
        #[cfg(test)]
        failed_open_probe::record_end(data_dir, !loaded.is_empty(), false);
        (KEPT_AFTER_FAILED_OPEN
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
        .push((key, Arc::downgrade(&persister)));
        (KEPT_WHOLE_AFTER_FAILED_OPEN
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
        .push(Box::new((manager, persister, held)));
        return;
    }
    let loaded = manager.list_wallet_ids_blocking();
    flush_left_loaded(&persister, &loaded).await;
    let released = Arc::downgrade(&persister);
    drop((manager, persister, held));
    release_after_failed_open(data_dir, released, !loaded.is_empty()).await;
}

/// Tests: data directories whose next open configures shielded before it
/// reads the journal, the ordering [`end_failed_open`] guards.
#[cfg(test)]
pub(crate) static SHIELDED_BEFORE_JOURNAL: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Tests: data directories whose next open fails right after its wallets
/// load, and whose next open fails loading the history.
#[cfg(test)]
pub(crate) static FAIL_LOAD_IN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
#[cfg(test)]
pub(crate) static FAIL_HISTORY_LOAD_IN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// Tests: data directories whose next open counts none of the wallets the
/// manager loaded among the wallets it knows, as when a registered wallet
/// did not load.
#[cfg(test)]
pub(crate) static KNOWN_WITHOUT_LOADED_IN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Tests: what the failed opens of a data directory left. For each failed
/// journal open, whether its manager had a shielded coordinator and how
/// many wallets it kept loaded (`seen`); for each failed open, whether it
/// ended with a wallet loaded (`ended`).
#[cfg(test)]
pub(crate) mod failed_open_probe {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static SEEN: Mutex<Vec<(PathBuf, bool, usize)>> = Mutex::new(Vec::new());

    pub(crate) fn record(data_dir: &Path, coordinator: bool, loaded: usize) {
        (SEEN.lock().unwrap_or_else(|p| p.into_inner())).push((
            data_dir.to_path_buf(),
            coordinator,
            loaded,
        ));
    }

    pub(crate) fn seen(data_dir: &Path) -> Vec<(bool, usize)> {
        (SEEN.lock().unwrap_or_else(|p| p.into_inner()).iter())
            .filter(|(d, ..)| d == data_dir)
            .map(|(_, c, n)| (*c, *n))
            .collect()
    }

    /// For each failed open of a data directory that ended, whether it
    /// dropped its manager with a wallet still loaded, and whether its
    /// wallet database was released within the wait.
    static ENDED: Mutex<Vec<(PathBuf, bool, bool)>> = Mutex::new(Vec::new());

    pub(crate) fn record_end(data_dir: &Path, left_loaded: bool, released: bool) {
        (ENDED.lock().unwrap_or_else(|p| p.into_inner())).push((
            data_dir.to_path_buf(),
            left_loaded,
            released,
        ));
    }

    pub(crate) fn ended(data_dir: &Path) -> Vec<(bool, bool)> {
        (ENDED.lock().unwrap_or_else(|p| p.into_inner()).iter())
            .filter(|(d, ..)| d == data_dir)
            .map(|(_, loaded, released)| (*loaded, *released))
            .collect()
    }
}

/// Waits, within [`PERSISTER_RELEASE`], for the last reference to `held`
/// to go; `false` when one is still held.
async fn released<T>(held: &Weak<T>) -> bool {
    let deadline = tokio::time::Instant::now() + PERSISTER_RELEASE;
    while held.strong_count() > 0 {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    true
}

/// Runs `f`, blocking disk work in the network directory `dir` (`site`
/// names it), on `rt`'s blocking pool: never on a thread that runs async
/// tasks. The caller awaits it where the work used to run, so what came
/// before and after it still does.
pub(crate) async fn blocking_io<T, F>(
    rt: &Handle,
    #[cfg_attr(not(test), allow(unused_variables))] dir: &Path,
    #[cfg_attr(not(test), allow(unused_variables))] site: &'static str,
    f: F,
) -> Result<T, tokio::task::JoinError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    #[cfg(test)]
    let dir = dir.to_path_buf();
    rt.spawn_blocking(move || {
        #[cfg(test)]
        disk_probe::note(&dir, site);
        f()
    })
    .await
}

/// Tests: whether [`blocking_io`] ran its work on a thread that ran async
/// tasks just then, by network directory. A thread of the blocking pool can
/// become the async worker later (`block_in_place` hands the worker's job to
/// one), so its id would not tell.
#[cfg(test)]
pub(crate) mod disk_probe {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static SEEN: Mutex<Vec<(PathBuf, &'static str, bool)>> = Mutex::new(Vec::new());

    /// tokio lets a thread that runs async tasks block on nothing.
    pub(crate) fn runs_async_tasks() -> bool {
        let handle = tokio::runtime::Handle::current();
        std::panic::catch_unwind(|| handle.block_on(std::future::ready(()))).is_err()
    }

    pub(crate) fn note(dir: &Path, site: &'static str) {
        (SEEN.lock().unwrap_or_else(|p| p.into_inner())).push((
            dir.to_path_buf(),
            site,
            runs_async_tasks(),
        ));
    }

    pub(crate) fn seen(dir: &Path) -> Vec<(&'static str, bool)> {
        (SEEN.lock().unwrap_or_else(|p| p.into_inner()).iter())
            .filter(|(d, ..)| d == dir)
            .map(|(_, site, on_async)| (*site, *on_async))
            .collect()
    }
}

/// What a session holds while it is open. Taken out on close so the
/// persister (and its process-wide open-path claim) is released even while
/// hosts still hold `Arc<NetworkSession>`.
#[derive(Clone)]
pub(crate) struct Live {
    pub manager: Arc<Manager>,
    pub persister: Arc<SqlitePersister>,
    rebroadcast_rebuild: watch::Sender<u64>,
    /// The store upgrade's proof the persister opened through it.
    pub _persister_opened: Arc<dw_store_upgrade::PersisterOpened>,
    /// The persister platform-wallet uses; knows which wallets are closed.
    pub store: Arc<crate::store::WalletStore>,
    pub appdb: Arc<AppDb>,
    /// The changeset tap the store feeds: DashPay signals and the journal
    /// (DASHPAY §3.5). Here, not on the session, so close releases its
    /// `app.sqlite` handle.
    pub tap: Arc<crate::platform::journal::ChangesetTap>,
    /// Positive provenance (DEC-125): which Platform data counts as verified.
    pub provenance: Arc<crate::platform::provenance::Provenance>,
    /// The wallets' unfinished replays (`crate::replay_record`).
    pub replay: Arc<crate::replay_record::ReplayRecords>,
}

/// The running event pump: its stop signal and task.
struct PumpTask {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// One open network: SDK + PlatformWalletManager<SqlitePersister>, the
/// network's vault and app database, and the in-memory read models.
pub struct NetworkSession {
    pub(crate) network: DashNetwork,
    data_dir: PathBuf,
    /// The avatar cache directory could be created at open; without it
    /// the session keeps avatar thumbnails in memory only (`avatars_dir`).
    avatars_ready: bool,
    pub(crate) rt: Handle,
    pub(crate) sink: Arc<dyn EventSink>,
    context: Arc<LazyTrustedContext>,
    /// The layered quorum provider every proof's quorum key comes from
    /// (DASHPAY §2.2).
    pub(crate) trust: Arc<TrustProvider>,
    /// Holds every wallet's seed (`<network dir>/vault`). platform-wallet
    /// registers wallets external-signable, so this is the only key material.
    pub(crate) vault: Vault,
    pub(crate) spv_peers: Vec<SocketAddr>,
    retain_filters: Arc<AtomicBool>,
    experimental_overrides: RwLock<crate::ExperimentalOverrides>,
    pub(crate) hub: Arc<SessionHub>,
    /// Admission of operations vs close (review M1).
    pub(crate) gate: OpGate,
    /// Tests: how long an in-app close waits for a wallet
    /// load (`test_support::hold_close_fence`).
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    pub(crate) close_load_wait: std::sync::Mutex<Option<std::time::Duration>>,
    /// Tests: how long a look at earlier payments may take.
    #[cfg(test)]
    pub(crate) look_limit: std::sync::Mutex<Option<std::time::Duration>>,
    /// Tests: the library cannot spend from the pool's key set
    /// (`shielded_pool::keyset_spends`).
    #[cfg(test)]
    pub(crate) keyset_spends_off: std::sync::atomic::AtomicBool,
    /// Other crates' tests: holds the next Platform send before it starts
    /// (`test_support::hold_platform_send`).
    #[cfg(all(debug_assertions, feature = "test-support"))]
    pub(crate) hold_platform_send: std::sync::Mutex<
        Option<(
            std::sync::mpsc::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
    /// Wallet registrations and removals, one at a time (DEC-210 (3b)).
    pub(crate) wallet_lifecycle: WalletLifecycle,
    pub(crate) pending_trezor: Mutex<Option<(dw_hw::Account, std::time::Instant)>>,
    pub(crate) trezor_prompts: crate::trezor::Prompts,
    live: RwLock<Option<Live>>,
    pump: Mutex<Option<PumpTask>>,
    /// Inputs of prepared, not yet settled transactions (E2 send).
    pub(crate) spends: crate::send::PendingSpends,
    /// One coin fence per wallet (`coins.rs`, E0-04 §2a.6).
    pub(crate) coin_fences: crate::coins::CoinFences,
    /// Two-step payments' automatic step 2 (`send::route`).
    pub(crate) route_auto: crate::send::route::RouteAutoRuntime,
    /// Tests: replaces [`SpvBroadcaster`] in [`Self::broadcast_psbt`] so the
    /// success, `NoPeers`, `Rejected`, and `BroadcastUnknown` paths can be
    /// exercised directly.
    #[cfg(test)]
    pub(crate) psbt_broadcaster: Mutex<Option<Arc<dyn crate::send::psbt::PsbtBroadcaster>>>,
    pub(crate) address_issue: tokio::sync::Mutex<()>,
    /// "Include my username in payment requests" vs the URIs that read it
    /// (`receive.rs`, DP3-03b D20).
    pub(crate) username_gate: crate::receive::UsernameGate,
    /// When this session opened, UNIX seconds ("Startup time").
    pub(crate) opened_at: u64,
    /// The previous session of this network did not close cleanly (its
    /// marker file was still there at open).
    pub(crate) unclean_previous: bool,
    /// This open upgraded the wallet data without a before-upgrade copy it
    /// can restore ([`NetworkSession::upgrade_notice`]).
    upgrade_notice: Option<dw_store_upgrade::UpgradeNotice>,
    /// dash-qt's load-on-startup wallet list; `None` = load every wallet.
    pub(crate) startup_list: Mutex<Option<std::collections::BTreeSet<WalletId>>>,
    /// The console `walletpassphrase` relock timer (review L1): one per
    /// session, replaced by a later one, cancelled by `lock_vault` and
    /// `close`. (generation, task).
    pub(crate) relock: Mutex<Option<(u64, tokio::task::AbortHandle)>>,
    /// Automatic backups (`backup.rs`).
    pub(crate) backups: crate::backup::BackupRuntime,
    /// Orders every write of "ask for my passphrase for every payment"
    /// with what the vault is told of it (`keys.rs`).
    pub(crate) payment_auth: tokio::sync::Mutex<()>,
    /// Per wallet, orders an Abandon's marks with a masternode operation's
    /// resend (MG-10 §1.10): an abandon holds it for writing from its plan
    /// through its marks, a resend for reading from its last mark check
    /// through its hand-off, so no resend hands off bytes an abandon has
    /// marked.
    pub(crate) abandon_gates:
        Mutex<std::collections::HashMap<WalletId, Arc<tokio::sync::RwLock<()>>>>,
    /// The payments being handed to their sellers (`crate::seller_posts`).
    pub(crate) seller_posts: crate::seller_posts::SellerPosts,
    /// Per wallet, orders an Abandon the user asked for with their payments
    /// (`platform/abandoned_payment.rs`).
    pub(crate) pay_gates: Mutex<std::collections::HashMap<WalletId, Arc<tokio::sync::RwLock<()>>>>,
    /// An asset-lock resume fences only Repair of that funding transaction.
    asset_lock_gates: Mutex<AssetLockGates>,
    /// Other crates' tests: the next write of that setting fails.
    #[cfg(all(debug_assertions, feature = "test-support"))]
    pub(crate) payment_auth_fault: std::sync::atomic::AtomicBool,
    /// The resends' acceptance waits (QT-091), aborted before SPV stops
    /// (`stop_spv_inner`, and `close` before the manager's shutdown): each
    /// holds platform-wallet's SPV client read lock for dash-spv's acceptance
    /// timeout (60 s), and SPV's stop waits for the write lock
    /// (rs-platform-wallet spv/runtime.rs:321-330, :446).
    pub(crate) resends: Mutex<Vec<tokio::task::AbortHandle>>,
    pub(crate) hand_over: crate::hand_over::HandOver,
    /// SPV was started and not stopped since (`spv_watch`).
    pub(crate) spv_wanted: std::sync::atomic::AtomicBool,
    /// Test seam: the sync loop counts as ended.
    #[cfg(test)]
    pub(crate) spv_ended: std::sync::atomic::AtomicBool,
    /// Held while what is known of the wallets' blocks is read and stored
    /// (`crate::scanned_block`, `crate::off_chain`): the loop, a close and an
    /// open would undo each other's.
    pub(crate) scanned_blocks: tokio::sync::Mutex<()>,
    /// Tests: how often SPV was started again by itself.
    #[cfg(test)]
    pub(crate) spv_revived: AtomicU64,
    /// Tests: the watch waits here before it starts SPV again.
    #[cfg(test)]
    pub(crate) pause_revive: Mutex<Option<Arc<crate::coins::TestPause>>>,
    /// The replacement client's run that needs pending-send replay, or zero.
    pub(crate) rebroadcast_replay: AtomicU64,
    pub(crate) rebroadcast_replay_gate: tokio::sync::Mutex<()>,
    /// Mixing state, CoinJoin options and queues (M3, `coinjoin.rs`).
    pub(crate) coinjoin: crate::coinjoin::CoinJoinRuntime,
    /// The masternode follower and its event (MG-03, `masternodes/`).
    pub(crate) masternodes: crate::masternodes::follow::MasternodesRuntime,
    /// The bring-up, the Platform sync loops and their status (E0-05).
    pub(crate) platform: crate::platform::runtime::PlatformRuntime,
    /// Leases, the lock coordinator and the dispatch fence (E0-04).
    pub(crate) leases: Arc<crate::platform::lease::LeaseTable>,
    /// The owning handles of the facade's leases, from `begin_flow` until
    /// `end_flow` (E0-04 §4.1): the string id the host holds owns nothing.
    pub(crate) flow_leases: Mutex<
        std::collections::HashMap<crate::platform::lease::LeaseId, crate::platform::lease::Lease>,
    >,
    /// Governance sync and its store (MG-02, `governance/`).
    pub(crate) governance: crate::governance::sync::GovernanceRuntime,
    /// The withdrawals' nonces past Platform's proved ones (DP6-02 D24).
    pub(crate) withdrawal_nonces: crate::platform::withdrawal::WithdrawalNonces,
}

/// Tests: an operation [`NetworkSession::on_runtime`] spawns, boxed so the
/// tests' task-locals can wrap it.
#[cfg(test)]
type TestRun<T> = std::pin::Pin<Box<dyn Future<Output = Result<T, EngineError>> + Send>>;

impl NetworkSession {
    /// The wallet's gate of [`NetworkSession::abandon_gates`].
    pub(crate) fn abandon_gate(&self, wallet: WalletId) -> Arc<tokio::sync::RwLock<()>> {
        let mut gates = self.abandon_gates.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(gates.entry(wallet).or_default())
    }

    pub(crate) fn asset_lock_gate(
        &self,
        wallet: WalletId,
        txid: Txid,
    ) -> Arc<tokio::sync::RwLock<()>> {
        let mut gates = self
            .asset_lock_gates
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        gates.retain(|_, gate| gate.strong_count() > 0);
        let entry = gates.entry((wallet, txid)).or_default();
        if let Some(gate) = entry.upgrade() {
            return gate;
        }
        let gate = Arc::new(tokio::sync::RwLock::new(()));
        *entry = Arc::downgrade(&gate);
        gate
    }

    /// Opens the session. Must run on the engine runtime: the manager spawns
    /// its persistence adapter task with `tokio::spawn`. A failed open is
    /// closed again, and only then says so ([`crate::stored_value`]).
    pub(crate) async fn open(
        network: DashNetwork,
        data_dir: PathBuf,
        sink: Arc<dyn EventSink>,
        opts: SessionOptions,
        vault_config: VaultConfig,
    ) -> Result<Arc<Self>, EngineError> {
        let start = Arc::new(crate::stored_value::Start::default());
        let dir = data_dir.clone();
        match Self::open_stores(network, data_dir, sink, opts, vault_config, &start).await {
            Ok(session) => Ok(session),
            Err(failed) => Err(start.told(&dir, failed).await),
        }
    }

    async fn open_stores(
        network: DashNetwork,
        data_dir: PathBuf,
        sink: Arc<dyn EventSink>,
        opts: SessionOptions,
        vault_config: VaultConfig,
        start: &Arc<crate::stored_value::Start>,
    ) -> Result<Arc<Self>, EngineError> {
        let opened = Instant::now();
        let rt = Handle::current();
        if held_at(&kept_key_off_runtime(&data_dir).await) {
            return Err(EngineError::StorageInUse {
                detail: KEPT_AFTER_FAILED_OPEN_REFUSAL.into(),
                retryable: false,
            });
        }
        network.validate()?;
        let spv_peers = opts
            .spv_peers
            .iter()
            .map(|p| {
                p.parse::<SocketAddr>()
                    .map_err(|e| EngineError::InvalidArgument(format!("bad SPV peer {p:?}: {e}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Everything the caller can get wrong, before any directory, vault or
        // network I/O exists to clean up.
        let sdk_options = {
            let (ca, version) = (opts.ca_cert_path.clone(), opts.initial_protocol_version);
            blocking_io(&rt, &data_dir, "CA certificate", move || {
                SdkOptions::validate(ca.as_deref(), version)
            })
            .await??
        };
        let collateral_rpc = match &opts.collateral_rpc {
            Some(_) if network != DashNetwork::Regtest => {
                return Err(EngineError::InvalidArgument(
                    "a collateral RPC is for regtest only".into(),
                ));
            }
            Some(url) => Some(
                crate::governance::collateral::RpcSource::new(url)
                    .map_err(EngineError::InvalidArgument)?,
            ),
            None => None,
        };
        let persister_config = crate::store_upgrade::persister_config(&data_dir);
        let upgrade_notice = {
            let (dir, config) = (data_dir.clone(), persister_config.clone());
            tokio::task::spawn_blocking(move || {
                match std::fs::symlink_metadata(&dir) {
                    Ok(_) => crate::fsutil::refuse_insecure_dir(&dir)?,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
                crate::store_upgrade::prepare_and_reconcile(&dir, &config)
            })
            .await??
        };
        let unclean_previous = {
            let dir = data_dir.clone();
            blocking_io(&rt, &data_dir, "network directory", move || {
                create_owned_dir(&dir, Path::new(""))?;
                if let Err(e) = crate::chain_files::recover(&dir) {
                    // The start of dash-spv tries again, and fails with it.
                    tracing::warn!(error = %e, "a reset of the chain data that was cut short could not be ended");
                }
                crate::store_upgrade::stores_opening(&dir);
                Ok::<_, EngineError>(dir.join(crate::tools::SESSION_MARKER).exists())
            })
            .await??
        };

        let (dir, core_network, tag) =
            (data_dir.clone(), network.core_network(), network.dir_name());
        let has_device_provider = vault_config.device_auth.is_some();
        let vault =
            tokio::task::spawn_blocking(move || open_vault(&dir, core_network, &tag, vault_config))
                .await??;
        if has_device_provider {
            let vault = vault.clone();
            tokio::task::spawn_blocking(move || vault.retry_device_removals());
        }

        let dir = data_dir.clone();
        let (appdb, names, newer) = tokio::task::spawn_blocking(move || {
            let (appdb, names) = open_app_db(&dir)?;
            let newer = crate::stored_value::opened_by_this_version(&appdb);
            Ok::<_, EngineError>((appdb, names, newer))
        })
        .await??;
        let appdb = Arc::new(appdb);
        start.newer(newer);
        // Before the persister holds wallet.sqlite and once app.sqlite,
        // where its records go, is open: no other writer can touch the
        // store, and the load reads what was dropped (#739, Q112).
        let spends = {
            let (dir, db) = (data_dir.clone(), Arc::clone(&appdb));
            let repaired =
                tokio::task::spawn_blocking(move || crate::store_repair::repair(&dir, &db)).await;
            match repaired {
                Ok(Ok(_)) => Default::default(),
                failed => {
                    tracing::warn!(?failed, "store repair: holding legacy inputs after failure");
                    let dir = data_dir.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::store_repair::hold_legacy_inputs(&dir)
                    })
                    .await??
                }
            }
        };
        {
            let (vault, db) = (vault.clone(), Arc::clone(&appdb));
            tokio::task::spawn_blocking(move || {
                vault.attach_policy_commitments(Arc::new(crate::keys::PolicyCommitmentStore(
                    Arc::downgrade(&db),
                )));
                crate::keys::sync_signing_window(&vault, &db)
            })
            .await?;
        }
        // Owner-only whatever the umask (DASHPAY §3.4). The cache is
        // disposable, so a stray file, a symlink that cannot be resolved, or
        // an entry owned by another user (or a symlink loop) named `avatars`
        // turns avatars off for this session instead of failing the open. A
        // dangling symlink whose target can be created is followed and the
        // target created (mode 0700); avatars stay on.
        let avatars = {
            let dir = data_dir.clone();
            blocking_io(&rt, &data_dir, "avatars directory", move || {
                create_owned_dir(&dir, Path::new(AVATARS_DIR))
            })
            .await?
        };
        let avatars_ready = match avatars {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, dir = %data_dir.join(AVATARS_DIR).display(),
                    "avatar cache directory unusable; avatars are disabled for this session");
                false
            }
        };
        let coinjoin_settings = {
            let db = Arc::clone(&appdb);
            tokio::task::spawn_blocking(move || crate::coinjoin::load_settings(&db)).await?
        };
        let governance_enabled = {
            let db = Arc::clone(&appdb);
            tokio::task::spawn_blocking(move || crate::governance::sync::load_enabled(&db)).await?
        };

        // Its HTTP provider is built only for the trusted-only toggle (and the
        // degraded mode, tests only): a strict session never resolves or
        // contacts the trusted service.
        let context = Arc::new(LazyTrustedContext::new(
            network.core_network(),
            network.devnet_name().map(str::to_string),
            opts.quorum_url.clone(),
        ));

        let trust = TrustProvider::new(
            trust::DEFAULT_MODE,
            Arc::new(Arc::clone(&context)),
            Arc::clone(&sink),
            network.clone(),
        );
        #[cfg(test)]
        let trust = if opts.as_release_build {
            trust.in_release_build()
        } else {
            trust
        };
        #[cfg(test)]
        if !opts.before_masternode_sync {
            trust.sync_every_run();
        }
        let trust = Arc::new(trust);
        let allowed = trust.trusted_only_allowed();
        trust.set_trusted_only({
            let appdb = Arc::clone(&appdb);
            tokio::task::spawn_blocking(move || read_trusted_only(&appdb, allowed)).await?
        });
        if !trust.requires_spv() {
            init_quorum_context(&context, &network, sink.as_ref()).await?;
        }
        let protocol = Arc::new(crate::platform::protocol::ProtocolRuntime::default());
        let sdk = build_sdk(
            &network,
            &opts,
            sdk_options,
            SharedContext {
                local: Arc::default(),
                network: network.core_network(),
                trust: Arc::clone(&trust),
            },
            (!opts.no_platform).then(|| protocol.observer()),
        )?;

        // SqlitePersister creates its backup directory with the umask's mode
        // and refuses one below a group-writable directory: `backups` and
        // `backups/auto` are owner-only, legacy 0775 ones included, before
        // it needs a pre-migration backup.
        let auto_backups = (persister_config.auto_backup_dir.as_deref())
            .and_then(|dir| dir.strip_prefix(&data_dir).ok())
            .ok_or_else(|| {
                EngineError::Internal(format!(
                    "{:?} is not inside the network directory",
                    persister_config.auto_backup_dir
                ))
            })?;
        {
            let (dir, auto_backups) = (data_dir.clone(), auto_backups.to_path_buf());
            blocking_io(&rt, &data_dir, "backups directory", move || {
                create_owned_dir(&dir, &auto_backups)
            })
            .await??;
        }
        let (dir, opening) = (data_dir.clone(), Arc::clone(start));
        let (persister, persister_opened) = tokio::task::spawn_blocking(move || {
            let failed = |e: &dw_store_upgrade::StoreUpgradeError| opening.file_refused(e);
            crate::store_upgrade::open_persister(&dir, persister_config, failed)
        })
        .await??;
        start.reads_wallets();
        let persister_opened = Arc::new(persister_opened);
        // Every wallet of the file, before any loads, so a closed one is
        // checked too.
        {
            let persister = Arc::clone(&persister);
            let db_path = data_dir.join(WALLET_DB_FILE);
            let checked = tokio::task::spawn_blocking(move || {
                let wallets: Vec<WalletId> = crate::store::registered_wallet_ids(&db_path)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(WalletId)
                    .collect();
                Ok::<_, String>(crate::status_recheck::recheck(
                    &persister, &db_path, &wallets,
                ))
            })
            .await;
            match checked {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "stored status re-check: no wallet list"),
                Err(e) => tracing::warn!(error = %e, "stored status re-check: panicked"),
            }
        }
        // dash-qt loads only the wallets of its settings list; a missing
        // list loads every wallet, and so does one that would load none of
        // them: with no wallet open, closed ones cannot be reached. Such a
        // list is stored again with every wallet on it, so what Settings
        // shows is what this start did.
        let mut startup_list = {
            let appdb = Arc::clone(&appdb);
            tokio::task::spawn_blocking(move || crate::multiwallet::read_startup_list(&appdb))
                .await??
        };
        let unloaded: std::collections::HashSet<[u8; 32]> = match &startup_list {
            Some(list) => {
                let db_path = data_dir.join(WALLET_DB_FILE);
                let registered = tokio::task::spawn_blocking(move || {
                    crate::store::registered_wallet_ids(&db_path)
                })
                .await?
                .map_err(|e| EngineError::Storage(format!("wallet list: {e}")))?;
                if registered.iter().any(|id| list.contains(&WalletId(*id))) {
                    registered
                        .into_iter()
                        .filter(|id| !list.contains(&WalletId(*id)))
                        .collect()
                } else {
                    if !registered.is_empty() {
                        let every: std::collections::BTreeSet<WalletId> =
                            registered.iter().copied().map(WalletId).collect();
                        let (appdb, stored) = (Arc::clone(&appdb), every.clone());
                        // An empty list names no wallet that was closed: the removal
                        // of the only one leaves it.
                        let closed = !list.is_empty();
                        let wallet_db = data_dir.join(WALLET_DB_FILE);
                        if let Err(e) = tokio::task::spawn_blocking(move || {
                            for wallet in stored.iter().filter(|_| closed) {
                                crate::off_chain::mark_closed(&appdb, &wallet_db, *wallet)?;
                            }
                            crate::multiwallet::write_startup_list(&appdb, &stored)
                        })
                        .await?
                        {
                            tracing::warn!(error = %e, "could not repair the load-on-startup list");
                        }
                        startup_list = Some(every);
                    }
                    Default::default()
                }
            }
            None => Default::default(),
        };
        // Before any wallet loads: an abandon marked but not swept is swept,
        // so its change is never credited. A wallet this start leaves closed
        // is swept when it is opened.
        let dropped_holds = {
            let (persister, appdb) = (Arc::clone(&persister), Arc::clone(&appdb));
            let dir = data_dir.to_path_buf();
            let db_path = data_dir.join(WALLET_DB_FILE);
            let closed = unloaded.clone();
            tokio::task::spawn_blocking(move || {
                let wallets: Vec<WalletId> = crate::store::registered_wallet_ids(&db_path)
                    .map_err(|e| EngineError::Storage(format!("wallet list: {e}")))?
                    .into_iter()
                    .filter(|id| !closed.contains(id))
                    .map(WalletId)
                    .collect();
                for wallet in &wallets {
                    crate::mined_records::put_back(&persister, &appdb, &dir, *wallet)?;
                }
                crate::tx_actions::finish_marked_abandons(&persister, &appdb, &db_path, &wallets)
            })
            .await??
        };
        let hub = Arc::new(SessionHub::new(network.clone(), Arc::clone(&sink)));
        hub.restore.set_dir(&data_dir);
        hub.note_dropped_holds(dropped_holds);
        {
            let (hub, appdb) = (Arc::clone(&hub), Arc::clone(&appdb));
            let closed: Vec<WalletId> = unloaded.iter().copied().map(WalletId).collect();
            tokio::task::spawn_blocking(move || hub.retire_closed_invalid(&appdb, closed)).await?;
        }
        let tap = Arc::new(crate::platform::journal::ChangesetTap::new(
            Arc::clone(&hub),
            Arc::clone(&appdb),
        ));
        let provenance = {
            let appdb = Arc::clone(&appdb);
            let named: std::collections::HashSet<String> =
                names.iter().map(|(id, _, _)| id.clone()).collect();
            let db_path = data_dir.join(WALLET_DB_FILE);
            Arc::new(
                tokio::task::spawn_blocking(move || {
                    let provenance = crate::platform::provenance::Provenance::open(appdb);
                    // H-09: a wallet this installation never named came with
                    // data fetched elsewhere, maybe through the fallback.
                    let unnamed = crate::store::registered_wallet_ids(&db_path).map(|ids| {
                        ids.iter()
                            .any(|id| !named.contains(&WalletId(*id).to_string()))
                    });
                    if unnamed.unwrap_or(true) {
                        provenance.data_fetched_elsewhere();
                    }
                    provenance
                })
                .await?,
            )
        };
        let store = Arc::new(crate::store::WalletStore::new(
            Arc::clone(&persister),
            Arc::clone(&appdb),
            unloaded,
            Arc::clone(&tap),
            crate::fork_marks::ForkMarker::new(
                data_dir.join(WALLET_DB_FILE),
                Arc::downgrade(&appdb),
                Arc::downgrade(&hub),
            ),
        ));
        let replay = crate::replay_record::ReplayRecords::new(
            Arc::clone(&appdb),
            data_dir.join(WALLET_DB_FILE),
        );
        store.install_replay(&replay);
        hub.attach_replay(&replay);
        let listed: Vec<[u8; 32]> = (names.iter())
            .filter_map(|(id, _, _)| id.parse::<WalletId>().ok().map(|id| id.0))
            .collect();
        let names = {
            let appdb = Arc::clone(&appdb);
            blocking_io(&rt, &data_dir, "wallet names", move || {
                (names.into_iter())
                    .map(|(id, name, created_at)| {
                        let parsed = id.parse::<WalletId>().map(|parsed| {
                            let custom = crate::wallets::infer_custom_name(&appdb, &parsed, &name);
                            (parsed, custom)
                        });
                        (id, parsed, name, created_at)
                    })
                    .collect::<Vec<_>>()
            })
            .await?
        };
        for (order, (id, parsed, name, created_at)) in (0u64..).zip(names) {
            match parsed {
                Ok((id, custom_name)) => {
                    hub.set_name(
                        id,
                        WalletName {
                            name,
                            custom_name,
                            created_at: Some(created_at),
                            order,
                        },
                    );
                }
                Err(_) => tracing::warn!(wallet_id = %id, "ignoring a malformed wallet name row"),
            }
        }
        let manager = Arc::new(PlatformWalletManager::new(
            Arc::new(sdk),
            Arc::clone(&store),
            Arc::clone(&hub) as Arc<dyn platform_wallet::PlatformEventHandler>,
        ));
        replay.start(Arc::downgrade(&manager), Arc::downgrade(&hub));
        protocol.attach(Arc::downgrade(&manager), Arc::downgrade(&hub));
        trust.attach(
            Arc::new(trust::RuntimeQuorums(Arc::downgrade(&manager.spv_arc()))),
            &provenance,
        );
        if hub.trust.set(Arc::clone(&trust)).is_err() {
            tracing::warn!("the session hub already had a quorum provider");
        }
        let closed = crate::off_chain::Closed {
            appdb: &appdb,
            persister: &persister,
            replay: &replay,
            forks: &store.forks,
            data_dir: &data_dir,
            synced: None,
        };
        let db_path = data_dir.join(WALLET_DB_FILE);
        let registered =
            tokio::task::spawn_blocking(move || crate::store::registered_wallet_ids(&db_path))
                .await?;
        let registered = match registered {
            Ok(registered) => {
                let open: Vec<WalletId> = (registered.iter())
                    .filter(|id| !store.is_unloaded(id))
                    .map(|id| WalletId(*id))
                    .collect();
                let (db, path) = (Arc::clone(&appdb), data_dir.join(WALLET_DB_FILE));
                let note = move || crate::scanned_before::note(&db, &path, &open);
                let noted = tokio::task::spawn_blocking(note).await;
                if let Err(error) = noted.map_err(EngineError::from).and_then(|noted| noted) {
                    tracing::warn!(%error, "how far the wallets were scanned before is not noted");
                }
                registered
            }
            Err(error) => {
                tracing::error!(%error, "the stored wallets do not read: none is checked before it opens");
                Vec::new()
            }
        };
        for id in registered {
            let wallet = WalletId(id);
            if !store.is_unloaded(&id) {
                closed.take_back_or_log(wallet).await;
            }
        }
        let loaded = manager
            .load_from_persistor()
            .await
            .map_err(EngineError::from);
        #[cfg(test)]
        let loaded = match crate::keys::take_test_failure(&FAIL_LOAD_IN, &data_dir) {
            true => loaded.and(Err(EngineError::Storage("test: load failed".into()))),
            false => loaded,
        };
        if let Err(e) = loaded {
            end_failed_open(&data_dir, manager, persister, (store, replay, tap)).await;
            return Err(e);
        }

        let lock_state = vault.lock_state();
        let masternodes = crate::masternodes::follow::MasternodesRuntime::new(
            network.clone(),
            Arc::clone(&sink),
            &Handle::current(),
        );
        // The barriers of payout changes signed before MG-13, once per app
        // database, before anything can quote a withdrawal (P16).
        let barriers = {
            let (db, core) = (Arc::clone(&appdb), network.core_network());
            tokio::task::spawn_blocking(move || {
                crate::masternodes::follow::backfill_payout_barriers(
                    &db,
                    core,
                    crate::events::unix_now(),
                )
            })
            .await
        };
        match barriers {
            Ok(barriers) => masternodes.set_barriers_ready(barriers),
            Err(e) => {
                end_failed_open(&data_dir, manager, persister, (store, replay, tap)).await;
                return Err(e.into());
            }
        }
        // A change of the wallet set re-reads the masternodes (MG-03 D28).
        let sink = masternodes.watch_wallets(sink);
        // The wallets the session knows: loaded, unloaded, listed in the app
        // database, or registered in wallet.sqlite, whatever loaded. A
        // shielded spend imported from the 0.1 journal of any other wallet is
        // archived for good, so a wallet list that does not read stops the
        // open.
        let loaded_ids = manager.wallet_ids().await;
        #[cfg(test)]
        let loaded_ids = match crate::keys::take_test_failure(&KNOWN_WITHOUT_LOADED_IN, &data_dir) {
            true => Vec::new(),
            false => loaded_ids,
        };
        let registered = {
            let db_path = data_dir.join(WALLET_DB_FILE);
            tokio::task::spawn_blocking(move || crate::store::registered_wallet_ids(&db_path)).await
        };
        let registered = match registered {
            Ok(Ok(ids)) => ids,
            Ok(Err(e)) => {
                end_failed_open(&data_dir, manager, persister, (store, replay, tap)).await;
                return Err(EngineError::Storage(format!("wallet list: {e}")));
            }
            Err(e) => {
                end_failed_open(&data_dir, manager, persister, (store, replay, tap)).await;
                return Err(e.into());
            }
        };
        let known: std::collections::HashSet<[u8; 32]> = (loaded_ids.into_iter())
            .chain(store.unloaded())
            .chain(listed)
            .chain(registered)
            .collect();
        #[cfg(test)]
        if crate::keys::take_test_failure(&SHIELDED_BEFORE_JOURNAL, &data_dir) {
            (manager.configure_shielded(
                data_dir.join(crate::platform::shielded_pool::SHIELDED_DB_FILE),
            ))
            .await
            .expect("the shielded store opens");
        }
        let opened_journal = crate::platform::lease::session::open_journal(
            &data_dir,
            known,
            Arc::clone(&persister_opened),
        )
        .await;
        let (journal, shielded_drain) = match opened_journal {
            Ok(opened) => opened,
            Err(e) => {
                #[cfg(test)]
                failed_open_probe::record(
                    &data_dir,
                    manager.shielded_coordinator().await.is_some(),
                    manager.list_wallet_ids_blocking().len(),
                );
                end_failed_open(&data_dir, manager, persister, (store, replay, tap)).await;
                return Err(e);
            }
        };
        let leases = crate::platform::lease::LeaseTable::new(
            network.clone(),
            Arc::clone(&sink),
            Handle::current(),
            Default::default(),
            vault.epoch(),
        );
        let collateral_source: Option<Arc<dyn crate::governance::collateral::CollateralSource>> =
            match collateral_rpc {
                Some(rpc) => Some(Arc::new(rpc)),
                None if opts.no_platform => None,
                None => Some(Arc::new(crate::governance::collateral::SdkSource(
                    manager.sdk_arc(),
                ))),
            };
        let governance = crate::governance::sync::GovernanceRuntime::new(
            network.clone(),
            Arc::clone(&sink),
            &Handle::current(),
            governance_enabled,
            collateral_source,
        );
        let (rebroadcast_rebuild, rebuild_requests) = watch::channel(0);
        let session = Arc::new(Self {
            network,
            data_dir,
            avatars_ready,
            rt: Handle::current(),
            sink,
            context,
            trust,
            vault,
            spv_peers,
            retain_filters: Arc::default(),
            experimental_overrides: RwLock::default(),
            hub: Arc::clone(&hub),
            gate: OpGate::default(),
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            close_load_wait: Default::default(),
            #[cfg(test)]
            look_limit: Default::default(),
            #[cfg(test)]
            keyset_spends_off: Default::default(),
            #[cfg(all(debug_assertions, feature = "test-support"))]
            hold_platform_send: Default::default(),
            wallet_lifecycle: WalletLifecycle::default(),
            pending_trezor: Mutex::default(),
            trezor_prompts: Default::default(),
            live: RwLock::new(Some(Live {
                manager: Arc::clone(&manager),
                persister,
                rebroadcast_rebuild,
                _persister_opened: persister_opened,
                store,
                appdb: Arc::clone(&appdb),
                tap,
                provenance,
                replay,
            })),
            pump: Mutex::new(None),
            spends,
            coin_fences: Default::default(),
            route_auto: Default::default(),
            #[cfg(test)]
            psbt_broadcaster: Mutex::new(None),
            address_issue: Default::default(),
            username_gate: Default::default(),
            withdrawal_nonces: Default::default(),
            opened_at: crate::events::unix_now(),
            unclean_previous,
            upgrade_notice,
            startup_list: Mutex::new(startup_list),
            relock: Mutex::new(None),
            backups: Default::default(),
            payment_auth: tokio::sync::Mutex::new(()),
            abandon_gates: Mutex::default(),
            seller_posts: Default::default(),
            pay_gates: Mutex::default(),
            asset_lock_gates: Mutex::default(),
            #[cfg(all(debug_assertions, feature = "test-support"))]
            payment_auth_fault: Default::default(),
            resends: Mutex::new(Vec::new()),
            hand_over: Default::default(),
            spv_wanted: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            spv_ended: std::sync::atomic::AtomicBool::new(false),
            scanned_blocks: tokio::sync::Mutex::default(),
            #[cfg(test)]
            spv_revived: AtomicU64::new(0),
            #[cfg(test)]
            pause_revive: Mutex::default(),
            rebroadcast_replay: AtomicU64::new(0),
            rebroadcast_replay_gate: tokio::sync::Mutex::new(()),
            coinjoin: crate::coinjoin::CoinJoinRuntime::new(coinjoin_settings),
            masternodes,
            platform: crate::platform::runtime::PlatformRuntime::new(
                lock_state,
                !opts.no_platform,
                Arc::clone(&hub),
                protocol,
            ),
            leases,
            flow_leases: Mutex::default(),
            governance,
        });
        // Before anything can configure upstream's shielded store.
        let _ = session.platform.shielded_drain.set(shielded_drain);
        session.governance.follow(&session);
        if session.governance.enabled() {
            session.governance.start(&session);
        }
        match journal {
            Some((backend, rows, steps, calls)) => {
                session
                    .leases
                    .load_journal_with(Some(backend), rows, steps, calls)
            }
            None => {
                session
                    .leases
                    .load_journal_with(None, Vec::new(), Vec::new(), Default::default())
            }
        }
        crate::platform::shielded_metadata::migrate_best_effort(&session).await;
        crate::platform::shielded_pool::import_fork_holds(&session).await;
        session.leases.start_reaper();
        session.masternodes.follow(&session);
        // MG-13 P8: undecided masternode withdrawals are rechecked from the
        // start, then periodically.
        session.masternodes.withdrawals.start(&session);
        // Mode B's funding statuses (E0-04 §2a.5, H15): its evidence source,
        // the tap's hook on tracked-row changes, and a first read of every
        // loaded wallet's rows. The same source resumes tracked rows for
        // the catch-up (H6 part 2), which SPV's start and its peers drive.
        let tracked = Arc::new(crate::platform::lease::mode_b::SessionTracked {
            session: Arc::downgrade(&session),
        });
        session.leases.install_tracked(tracked.clone());
        let weak = Arc::downgrade(&session);
        let _ = session.leases.tip_time.set(Box::new(move || {
            let session = weak.upgrade()?;
            let tracker = session.hub.tracker();
            Some((
                tracker.last_tip_time()?,
                tracker.current_tip_time().is_some(),
            ))
        }));
        // The persister's tap clears the shielded spend markers (DEC-1057).
        if let Ok(live) = session.live() {
            live.store.install_leases(&session.leases);
        }
        session.leases.install_resumer(tracked);
        session.hub.attach_leases(&session.leases);
        session.attach_reconcile();
        session.attach_drain_drops();
        session.attach_dead_claims();
        session.attach_sweep_resend();
        session.attach_accepted();
        session.attach_rebroadcast_rebuild(rebuild_requests);
        session.attach_spv_watch();
        session.attach_scanned_blocks();
        session.attach_balance_reread();
        session.attach_replaced_claims();
        session.attach_payout_blocks();
        session.attach_defeat_resweep();
        session.attach_held_refresh();
        session.attach_lock_rerun();
        session.watch_unsent_fundings();
        let mut unstored_locks = Vec::new();
        if let Ok(live) = session.live() {
            for wallet in live.store.unloaded().into_iter().map(WalletId) {
                if let Err(error) = session.index_closed_lock_targets(wallet).await {
                    tracing::warn!(%wallet, %error, "could not index all closed-wallet InstantSend targets");
                }
            }
            let wallets = (manager.list_wallet_ids_blocking().into_iter())
                .chain(live.store.unloaded())
                .map(WalletId)
                .collect();
            unstored_locks = session.store_saved_locks(wallets).await;
        }
        session.attach_sweep_news();
        // Only a header the SPV store holds is evidence for a sweep record:
        // absent, unreadable or no SPV, its chunk stays pending.
        let spv = Arc::downgrade(&manager.spv_arc());
        session.hub.attach_header_source(Arc::new(move |height| {
            let spv = spv.clone();
            Box::pin(async move {
                match spv.upgrade() {
                    Some(spv) => spv.header_hash_at(height).await,
                    None => HeaderLookup::NoSource,
                }
            })
        }));
        if let Ok(live) = session.live() {
            live.tap.watch_locks(&session.leases);
        }
        for id in manager.list_wallet_ids_blocking() {
            session.leases.request_refresh(WalletId(id));
        }
        if let Ok(live) = session.live() {
            let weak = Arc::downgrade(&session);
            let funded = move |wallet, draft| {
                if let Some(session) = weak.upgrade() {
                    crate::platform::registration_flow::backup_once(&session, wallet, draft);
                }
            };
            let _ = live.tap.on_funded.set(Box::new(funded));
            let weak = Arc::downgrade(&session);
            let checked = move |wallet| {
                if let Some(session) = weak.upgrade() {
                    session.expire_contact_profiles_soon(wallet);
                }
            };
            let _ = live.tap.on_contact_profiles.set(Box::new(checked));
            let weak = Arc::downgrade(&session);
            let queued = move |wallet| {
                if let Some(session) = weak.upgrade() {
                    session.platform.contact_accounts_queued(wallet);
                }
            };
            let _ = live.tap.on_contact_accounts_queued.set(Box::new(queued));
            let _ = live
                .tap
                .registrations
                .set(Arc::clone(&session.platform.registrations));
        }
        let marker = {
            let dir = session.data_dir.clone();
            blocking_io(&rt, &session.data_dir, "session marker", move || {
                create_owned_file(&dir, Path::new(crate::tools::SESSION_MARKER))
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)))
        };
        if let Err(e) = marker {
            tracing::warn!(error = %e, "could not write the open-session marker");
        }
        // Avatars (DP4-02): the toggle, the cache directory's descriptor.
        session.open_avatars(Arc::clone(&appdb)).await;
        // Before SPV starts: no block can replay a coin outside its account.
        // A replay owed but not stored: the session does not open.
        if let Err(e) = session.restore_loaded_wallets(&manager).await {
            drop((manager, appdb));
            session.close_after_failed_open().await;
            return Err(e);
        }
        for id in manager.list_wallet_ids_blocking() {
            session.resume_replay(&manager, WalletId(id)).await;
        }
        for id in manager.list_wallet_ids_blocking() {
            session.refresh_wallet_state(&manager, WalletId(id)).await;
            session.load_identity_choices(WalletId(id)).await;
            // Each pass fetches the contacts' profiles (DP4-01 D12).
            session
                .expire_contact_profiles(&manager, WalletId(id))
                .await;
        }
        let history = session.load_history().await;
        #[cfg(test)]
        let history = match crate::keys::take_test_failure(&FAIL_HISTORY_LOAD_IN, &session.data_dir)
        {
            true => history.and(Err(EngineError::Storage(
                "test: history load failed".into(),
            ))),
            false => history,
        };
        if let Err(e) = history {
            drop((manager, appdb));
            session.close_after_failed_open().await;
            return Err(e);
        }
        for instant_lock in unstored_locks {
            dash_spv::EventHandler::on_sync_event(
                &*session.hub,
                &dash_spv::SyncEvent::InstantLockReceived {
                    instant_lock,
                    validated: true,
                },
            );
        }
        // With the history and those locks: they say what became of the
        // locked payments.
        for id in manager.list_wallet_ids_blocking() {
            session.load_payment_locks(WalletId(id)).await;
        }
        session.clean_export_staging().await;
        session.start_pump(&manager, appdb);
        session.back_up_every_wallet_once();
        session.spawn_ensure_background();
        session.spawn_reverify();
        tracing::info!(
            elapsed_ms = opened.elapsed().as_millis() as u64,
            "startup session-open"
        );
        Ok(session)
    }

    fn start_pump(self: &Arc<Self>, manager: &Arc<Manager>, appdb: Arc<AppDb>) {
        let _ = self.hub.appdb.set(Arc::downgrade(&appdb));
        let (stop, stop_rx) = watch::channel(false);
        let target = SessionPump {
            hub: Arc::clone(&self.hub),
            spv: manager.spv_arc(),
            appdb,
            vault: self.vault.clone(),
        };
        let hub = Arc::clone(&self.hub);
        let task = tokio::spawn(async move { hub.pump.run(&target, stop_rx).await });
        *self.pump.lock().unwrap_or_else(|p| p.into_inner()) = Some(PumpTask { stop, task });
    }

    /// Reads a wallet's balance and scan heights into the hub, all from
    /// key-wallet under one read lock. Never from platform-wallet's
    /// event-fed balance mirror: no event follows the engine's own changes
    /// to key-wallet state (an abandon, the coins re-placed after a load,
    /// the duplicate reconcile), so the mirror can keep a total they undid.
    /// A fork truncation no event announced is applied first
    /// (`SessionHub::detect_truncation`): the read would hide it. Before the
    /// read takes the hub's guard, which an InstantSend lock heard meanwhile
    /// needs.
    pub(crate) async fn refresh_wallet_state(&self, manager: &Manager, id: WalletId) {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let Some(info) = wm.get_wallet_info(&id.0) else {
            return;
        };
        let core = &info.core_wallet;
        if let Some(cl) = &core.metadata.last_applied_chain_lock {
            self.hub.note_chainlock(cl.block_height, cl.block_hash);
        }
        self.hub.detect_truncation(id, core);
        self.hub.take_core(id, core);
        let released = (self.hub).settle_rescan_holds(id, Some(core.synced_height()));
        self.forget_released_holds(id, released).await;
        drop(wm);
    }

    /// Drops the marks of the `released` holds of wallet `id` that no new
    /// hold took again: a later open finding a replay record keeps every
    /// hold whose mark stays (`crate::rescan_hold::load_for_open`). The
    /// caller holds the manager's lock, so no abandon or drop writes a
    /// hold's mark between the read of the holds and the delete.
    pub(crate) async fn forget_released_holds(
        &self,
        id: WalletId,
        released: std::collections::BTreeSet<dashcore::OutPoint>,
    ) {
        if released.is_empty() {
            return;
        }
        let held = self.hub.rescan_held(&id);
        let keys = crate::rescan_hold::hold_keys(released.iter().filter(|o| !held.contains(*o)));
        let rows = keys.into_iter().map(|k| (k, None)).collect();
        if let Err(e) = self.write_marks(id, rows).await {
            tracing::warn!(wallet = %id, error = %e, "could not drop the marks of coins whose rescan is back");
        }
    }

    pub fn network(&self) -> &DashNetwork {
        &self.network
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// What to tell the user about the store upgrade this session's open
    /// ran, once its persister opened and its wallets loaded: `Some` when it
    /// upgraded the wallet data without a before-upgrade copy it can restore
    /// (Q107 107-1). It never blocks anything and is the same for the whole
    /// session; nothing on disk records that it was shown.
    pub fn upgrade_notice(&self) -> Option<crate::store_upgrade::copy::Line> {
        self.upgrade_notice
            .map(crate::store_upgrade::copy::notice_line)
    }

    /// The avatar thumbnail directory (DASHPAY §3.4), or `None` when it could
    /// not be created at open: thumbnails are then kept in memory only.
    pub fn avatars_dir(&self) -> Option<PathBuf> {
        self.avatars_ready.then(|| self.data_dir.join(AVATARS_DIR))
    }

    /// Runs `fut` on the engine runtime (for callers outside dw-engine whose
    /// work spawns tasks or uses tokio timers, e.g. the console).
    pub async fn run_on_engine<T, F>(&self, fut: F) -> Result<T, EngineError>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        Ok(self.rt.spawn(fut).await?)
    }

    pub fn is_open(&self) -> bool {
        !self.gate.is_closed()
            && self
                .live
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .is_some()
    }

    /// Whether proofs have their quorum context: always in a strict session,
    /// which takes no key from the trusted service; otherwise once the
    /// trusted quorum provider has been constructed.
    pub fn platform_context_ready(&self) -> bool {
        self.trust.requires_spv() || self.context.is_ready()
    }

    /// Builds the trusted quorum provider and fetches its quorum lists, in
    /// the background: the developer toggle was turned on.
    pub(crate) fn warm_trusted_context(&self) {
        let (context, network, sink) = (
            Arc::clone(&self.context),
            self.network.clone(),
            Arc::clone(&self.sink),
        );
        self.rt.spawn(async move {
            let _ = init_quorum_context(&context, &network, sink.as_ref()).await;
        });
    }

    pub(crate) fn not_open(&self) -> EngineError {
        EngineError::NetworkNotOpen(self.network.to_string())
    }

    /// `read`, dropped where it stands once the session's gate closes: a close
    /// does not wait for it (#3242). Only for a read that shows something and
    /// that the next start makes again.
    pub(crate) async fn unless_closed<T>(
        &self,
        read: impl Future<Output = T>,
    ) -> Result<T, EngineError> {
        tokio::select! {
            biased;
            () = self.gate.until_closed() => Err(self.not_open()),
            read = read => Ok(read),
        }
    }

    /// Whether `wait`, a lock's proof wait, proves it before the session's
    /// gate closes: a close does not wait for it, and ends it unproved.
    pub(crate) async fn proved_unless_closed<E>(
        &self,
        wait: impl Future<Output = Result<(), E>>,
    ) -> bool {
        tokio::select! {
            biased;
            () = self.gate.until_closed() => false,
            proved = wait => proved.is_ok(),
        }
    }

    /// Admits an async operation; `NetworkNotOpen` once close has started.
    /// Public entry points take one guard each; helpers they call do not
    /// (a nested admission behind a waiting close would deadlock).
    pub(crate) async fn enter(&self) -> Result<OpGuard<'_>, EngineError> {
        self.gate.enter().await.ok_or_else(|| self.not_open())
    }

    /// The close preflight's read for a call that signs (`None` for one that
    /// does not), taken once no switch pauses the gate
    /// ([`crate::gate::OpGate::unpaused`]): held while the call is admitted
    /// and runs, so an in-app close refuses meanwhile. `network_not_open` if
    /// the gate closed while it waited.
    pub(crate) async fn signing_preflight(
        &self,
        signing: bool,
    ) -> Result<Option<crate::platform::runtime::PreflightCall<'_>>, EngineError> {
        if !signing {
            return Ok(None);
        }
        if !self.gate.unpaused().await {
            return Err(self.not_open());
        }
        Ok(Some(self.platform.close_preflight.read().await))
    }

    /// Admits a synchronous operation without waiting.
    pub(crate) fn try_enter(&self) -> Result<OpGuard<'_>, EngineError> {
        self.gate.try_enter().ok_or_else(|| self.not_open())
    }

    pub(crate) fn live(&self) -> Result<Live, EngineError> {
        self.live
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .cloned()
            .ok_or_else(|| self.not_open())
    }

    pub(crate) fn manager(&self) -> Result<Arc<Manager>, EngineError> {
        Ok(self.live()?.manager)
    }

    /// Runs `fut` on the engine runtime; a panic becomes `EngineError::Internal`.
    /// Boxed as it is called, so a caller's future holds a pointer, not `fut`.
    pub(crate) fn on_runtime<T, F>(
        &self,
        fut: F,
    ) -> impl Future<Output = Result<T, EngineError>> + Send + '_
    where
        F: Future<Output = Result<T, EngineError>> + Send + 'static,
        T: Send + 'static,
    {
        let fut = Box::pin(fut);
        async move {
            // Tests: a held app.sqlite job and the gate's holds stay with the
            // spawned task.
            #[cfg(test)]
            let fut = {
                let mut fut: TestRun<T> = fut;
                if let Ok(pause) = crate::coins::HOLD_APPDB_JOB.try_with(Arc::clone) {
                    fut = Box::pin(crate::coins::HOLD_APPDB_JOB.scope(pause, fut));
                }
                if let Ok(holds) = crate::coins::GATE_HOLDS.try_with(Arc::clone) {
                    fut = Box::pin(crate::coins::GATE_HOLDS.scope(holds, fut));
                }
                fut
            };
            // The caller's read bound, read as the call is first polled.
            let task = match crate::platform::trust::WaitBound::current() {
                Some(bound) => {
                    (self.rt).spawn(crate::platform::trust::WaitBound::scope(bound, fut))
                }
                None => self.rt.spawn(fut),
            };
            task.await?
        }
    }

    /// Sets whether subsequent scans keep the cached filters above an older wallet's birth.
    pub fn set_retain_block_filters(&self, enabled: bool) {
        self.retain_filters.store(enabled, Ordering::Relaxed);
    }

    /// Replaces this session's active experimental feature overrides.
    /// While the vault is locked for mixing (`vault.mixing_continues()`), the
    /// active `CoinJoinConversions` policy is preserved so mixing behavior
    /// cannot change without unlocking.
    pub fn set_experimental_overrides(&self, mut overrides: crate::ExperimentalOverrides) {
        let mut guard = self
            .experimental_overrides
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.vault.mixing_continues() {
            let current = guard.is_enabled(
                crate::ExperimentalFeature::CoinJoinConversions,
                &self.network,
            );
            if overrides.is_enabled(
                crate::ExperimentalFeature::CoinJoinConversions,
                &self.network,
            ) != current
            {
                overrides.set(crate::ExperimentalFeature::CoinJoinConversions, current);
            }
        }
        *guard = overrides;
    }

    /// Returns any explicit override for `feature` on this session.
    pub(crate) fn experimental_override(
        &self,
        feature: crate::ExperimentalFeature,
    ) -> Option<bool> {
        self.experimental_overrides
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(feature)
    }

    /// Whether `feature` is enabled for this session, applying any explicit
    /// override over the network's default.
    pub fn feature_enabled(&self, feature: crate::ExperimentalFeature) -> bool {
        self.experimental_overrides
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_enabled(feature, &self.network)
    }

    /// Whether `feature` is enabled for this session against core `network`.
    pub(crate) fn feature_enabled_core(
        &self,
        feature: crate::ExperimentalFeature,
        network: key_wallet::Network,
    ) -> bool {
        self.experimental_overrides
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_enabled_core(feature, network)
    }

    /// The configuration dash-spv is started with: storage under
    /// `<network dir>/spv` and restricted to the configured peers when any
    /// were given. Plain regtest nodes cannot answer QRInfo, which can stall
    /// filter sync. Regtest networks with masternodes can opt in with
    /// `DWD_REGTEST_MASTERNODES=1`. Counterpart: `platform_wallet_manager_spv_start`
    /// (rs-platform-wallet-ffi/src/spv.rs:408, config built at :519-551).
    pub(crate) fn spv_config(&self) -> Result<ClientConfig, EngineError> {
        let mut config = ClientConfig::new(self.network.core_network())
            .with_storage_path(self.data_dir.join(SPV_DIR))
            .with_user_agent(crate::tools::USER_AGENT);
        config.retain_filters = Arc::clone(&self.retain_filters);
        configure_spv_masternodes(&mut config, || std::env::var_os("DWD_REGTEST_MASTERNODES"));
        // A payment and its InstantSend lock reach the wallet while the
        // filters still sync, not only once they are done.
        config = config.with_mempool_during_sync(true);
        for peer in &self.spv_peers {
            config.add_peer(*peer);
        }
        if !self.spv_peers.is_empty() {
            config = config.with_restrict_to_configured_peers(true);
        }
        if let Some(name) = self.network.devnet_name() {
            config = config.with_devnet(DevnetConfig::new(name));
        }
        config.validate().map_err(EngineError::InvalidConfig)?;
        Ok(config)
    }

    /// Starts dash-spv and spawns its run loop. The caller announces the
    /// start ([`Self::emit_spv_running`]) once `spv_state` reads `Running`.
    /// `cancel`: a stop or close of it has come. Nothing ends dash-spv's own
    /// start once that has begun. The caller does not hold `wallet_lifecycle`,
    /// which the check of the chain data can take: a restart of a running
    /// client goes as in [`Self::rotate_peers`], and one that holds the
    /// wallets too as in [`Self::rebuild_spv`].
    pub(crate) async fn start_spv_inner(
        &self,
        manager: &Manager,
        cancel: Option<&watch::Receiver<bool>>,
    ) -> Result<(), EngineError> {
        // dash-spv reads all of the chain data too when it opens it.
        let _checking = self.hub.checking_data(&self.rt);
        self.check_chain_data(manager, cancel).await?;
        self.open_spv(manager).await
    }

    /// Makes sure of the stored chain data, before each start of dash-spv.
    async fn check_chain_data(
        &self,
        manager: &Manager,
        cancel: Option<&watch::Receiver<bool>>,
    ) -> Result<(), EngineError> {
        // A client whose stop took too long can still save, also what the look
        // would then not know of.
        manager.spv().stop().await?;
        self.hub.end_rebroadcast_holds();
        // Owner-only before dash-spv creates it with the umask's mode.
        let dir = self.data_dir.clone();
        blocking_io(&self.rt, &self.data_dir, "SPV directory", move || {
            crate::chain_files::recover(&dir)
        })
        .await??;
        self.repair_chain_gaps(manager, cancel).await?;
        if cancel.is_some_and(|cancel| *cancel.borrow()) {
            return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
        }
        Ok(())
    }

    /// Each open wallet follows the chain from its scan's place, or from where
    /// a replay stands, also when recent blocks are replaced. The hub reads it
    /// at that height under the same lock, which is how it finds a fork
    /// ([`SessionHub::detect_truncation`]).
    pub(crate) async fn follow_forks(&self, manager: &Manager) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let behind: Vec<_> = (wm.get_all_wallet_infos().iter())
            .map(|(id, info)| (*id, &info.core_wallet))
            .filter(|(_, core)| core.last_processed_height() < core.synced_height())
            .map(|(id, core)| (id, core.synced_height()))
            .collect();
        for (id, scanned) in behind {
            wm.update_wallet_last_processed_height(&id, scanned);
            if let Some(info) = wm.get_wallet_info(&id) {
                self.hub.apply_balance_read(WalletId(id), &info.core_wallet);
            }
        }
    }

    /// Starts dash-spv on chain data just checked ([`Self::check_chain_data`]).
    async fn open_spv(&self, manager: &Manager) -> Result<(), EngineError> {
        let config = self.spv_config()?;
        let dir = self.data_dir.clone();
        let opening = blocking_io(&self.rt, &self.data_dir, "SPV directory", move || {
            create_owned_dir(&dir, Path::new(SPV_DIR))?;
            std::io::Result::Ok(crate::chain_files::opening(&dir))
        })
        .await??;
        let spv = manager.spv_arc();
        self.live()?.replay.scan_starts(manager).await;
        self.follow_forks(manager).await;
        self.hub.tracker().check_opens(opening);
        if let Some(checkpoint) = CheckpointManager::for_network(config.network)
            .checkpoints()
            .last()
            && manager.list_wallet_ids_blocking().is_empty()
            && self.live()?.store.unloaded().is_empty()
        {
            spv.start(config.clone().with_start_height(checkpoint.height()))
                .await?;
            // The run loop rebuilds the filter scanner. Restore its normal floor for older imports.
            if let Err(error) = spv.update_config(config).await {
                spv.stop().await?;
                return Err(error.into());
            }
        } else {
            spv.start(config).await?;
        }
        self.hub.begin_rebroadcast_holds();
        self.hub.set_spv_running(true);
        if let Some(progress) = spv.sync_progress().await {
            self.hub.on_progress(&progress);
        }
        spv.spawn_run_loop();
        // E0-04 H6 part 2: the catch-up's resume pass, spawned.
        self.leases.spv_started();
        Ok(())
    }

    pub(crate) fn emit_spv_running(&self) {
        self.sink.emit(EngineEvent::SpvStateChanged {
            network: self.network.clone(),
            running: true,
        });
    }

    /// Announces a start nothing has stopped meanwhile, and the missed blocks
    /// it fetches.
    pub(crate) async fn spv_runs(&self) {
        self.emit_spv_running();
        if let Err(e) = self.tell_of_missed_blocks().await {
            tracing::warn!(error = %e, "could not note that the user knows of missed blocks");
        }
    }

    pub(crate) async fn stop_spv_inner(&self, manager: &Manager) -> Result<(), EngineError> {
        self.leases.spv_stopped();
        self.abort_resends();
        self.write_scanned_blocks().await;
        let stopped = manager.spv().stop().await;
        if stopped.is_ok() {
            self.hub.end_rebroadcast_holds();
        }
        self.hub.set_spv_running(false);
        self.sink.emit(EngineEvent::SpvStateChanged {
            network: self.network.clone(),
            running: false,
        });
        Ok(stopped?)
    }

    pub(crate) fn request_rebroadcast_rebuild(&self) {
        let Ok(live) = self.live() else {
            return;
        };
        let generation = live.manager.spv().run_session();
        live.rebroadcast_rebuild.send_if_modified(|requested| {
            if generation <= *requested {
                return false;
            }
            *requested = generation;
            true
        });
    }

    pub(crate) fn spv_can_abandon(&self, manager: &Manager) -> bool {
        let spv = manager.spv();
        // The wallet can record a rewind while the replacement is pending.
        spv.is_started() || self.rebroadcast_replay.load(Ordering::Acquire) == spv.run_session() + 1
    }

    fn attach_rebroadcast_rebuild(self: &Arc<Self>, mut requests: watch::Receiver<u64>) {
        let weak = Arc::downgrade(self);
        if let Ok(live) = self.live() {
            let weak = weak.clone();
            live.store.notify_sweep(move |wallet, released| {
                if let Some(session) = weak.upgrade() {
                    session.hub.hold_rebroadcast_coins(wallet, released);
                    session.request_rebroadcast_rebuild();
                }
            });
        }
        self.rt.spawn(async move {
            while requests.changed().await.is_ok() {
                let Some(session) = weak.upgrade() else {
                    break;
                };
                let Ok(_op) = session.enter().await else {
                    break;
                };
                let _lifecycle = session.platform.lifecycle.lock().await;
                let generation = *requests.borrow_and_update();
                let Ok(manager) = session.manager() else {
                    break;
                };
                if manager.spv().run_session() != generation || !manager.spv().is_started() {
                    continue;
                }
                session
                    .rebroadcast_replay
                    .store(generation + 1, Ordering::Release);
                if let Err(error) = session.rebuild_spv(&manager).await {
                    session.rebroadcast_replay.store(0, Ordering::Release);
                    // The same run may be asked about again.
                    if let Ok(live) = session.live() {
                        live.rebroadcast_rebuild.send_if_modified(|requested| {
                            *requested = 0;
                            false
                        });
                    }
                    session.sink.emit(EngineEvent::Notice {
                        network: Some(session.network.clone()),
                        code: NoticeCode::SpvError,
                        detail: format!(
                            "SPV could not restart after dropping transactions: {error}"
                        ),
                    });
                }
            }
        });
    }

    async fn rebuild_spv(&self, manager: &Manager) -> Result<(), EngineError> {
        #[cfg(test)]
        if self.hand_over.rebuild_fails.swap(false, Ordering::SeqCst) {
            return Err(crate::send::SendFailure::NoPeers.into());
        }
        if let Err(error) = self.stop_spv_inner(manager).await {
            tracing::debug!(%error, "joining SPV teardown before restarting");
            manager.spv().stop().await?;
            self.hub.end_rebroadcast_holds();
        }
        // Coalesce more durable drops after the old timer has stopped.
        // Repair holds the wallet lifecycle through its batch and rewind.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _checking = self.hub.checking_data(&self.rt);
        // Before the lock, which it can take itself.
        self.check_chain_data(manager, None).await?;
        let _wallets = self.wallet_lifecycle.hold().await;
        self.open_spv(manager).await?;
        self.spv_runs().await;
        Ok(())
    }

    /// Ends the resends' acceptance waits ([`Self::resends`]). Nothing is
    /// lost: dash-spv sent the bytes before the wait, which only maps its
    /// verdict to a log line, and the wallet keeps the transaction
    /// unconfirmed, to be resent.
    fn abort_resends(&self) {
        let resends = std::mem::take(&mut *self.resends.lock().unwrap_or_else(|p| p.into_inner()));
        for resend in resends {
            resend.abort();
        }
    }

    /// Closes the session: cancels a running bring-up, waits for admitted
    /// operations (review M1), stops the event pump, shuts the manager down
    /// (SPV, coordinators, persistence adapter drain) and releases the
    /// databases: it returns once the last reference to the wallet database
    /// is gone, within [`PERSISTER_RELEASE`]. Must run on the engine runtime.
    pub(crate) async fn close(&self) {
        self.close_with(Closing::Close).await;
    }

    /// Closes a session whose open failed as [`Self::close`] does, without
    /// unloading its wallets (Q104 104-F1): a database left held stays
    /// held, as [`release_after_failed_open`] describes.
    async fn close_after_failed_open(&self) {
        self.close_with(Closing::FailedOpen).await;
    }

    async fn close_with(&self, closing: Closing) {
        // From here the dispatch hook accepts no spend and allows no re-send:
        // a quit is not refused by a signing call in flight; it revokes the
        // leases and drains the passes before its gate waits for that call.
        self.platform.hook_fence.close();
        // A scan that only refreshes the Shielded balance ends here (#3242).
        crate::platform::shielded_pool::end_scans_at_close(self);
        // Nothing starts SPV again by itself while the rest is waited for.
        self.spv_wanted
            .store(false, std::sync::atomic::Ordering::SeqCst);
        // A running bring-up ends first (DASHPAY §3.2). It holds no
        // operation guard, so it is cancelled before waiting for the guards,
        // and again after, for a start admitted meanwhile; then its blocking
        // key work is waited for (bounded). The loops drain once, sealed, in
        // the manager's shutdown below (m1-engine §3.2 interpretations). A
        // quorum lookup waiting for SPV ends first.
        self.trust.note_spv_running(false);
        self.platform.deactivate(true).await;
        // E0-04 §8.5: revoke, drain and abort the flows before the gate,
        // which waits for the flows' operation guards.
        self.close_leases().await;
        // No withdrawal recheck, `withdrawal_ready` wait or app database
        // call of theirs outlives the session, and none starts after this
        // (MG-13 P4, P8; a quote still running starts no wait).
        self.masternodes.withdrawals.stop().await;
        // A shielded pass admitted under the leases just dropped ends first,
        // as the lock's (0.1 E1, DEC-1032); none is admitted for a wallet
        // holding a stored spend from here.
        self.drain_shielded_pass().await;
        // Registration flows waiting keyless for a proof hold no lease.
        self.platform.registrations.abort_all();
        let _closing = self.gate.close().await;
        self.abort_resends();
        self.drain_pending_locks().await;
        // Drain drops a wallet close unblocked while the session was sealing.
        if let Ok(live) = self.live() {
            self.drain_deferred_drops(&live.manager).await;
        }
        // No vault operation is admitted from here, so no unlock can follow:
        // the data key and every grant go now, not with the session's last
        // reference (an in-app network switch keeps the process running).
        // A bare lock, not the vault gate's: no lock event or lease epoch is
        // needed, as the page reboots after a switch and the leases were
        // revoked above.
        self.vault.lock();
        // A picture toggle's write lands before the session ends (DP4-02 D37).
        self.platform.avatars.settled().await;
        self.platform.avatars.close().await;
        self.platform.deactivate(true).await;
        self.platform.contacts.close().await;
        // A retained session handle keeps no scanned key (DP2-03).
        self.platform.users.scans.close();
        // No proof-expiry timer outlives the session (BL-153 D23).
        self.platform.absence_expiries.abort_all();
        self.masternodes.shutdown();
        let keys_idle = self.platform.key_work_idle().await;
        self.cancel_relock();
        self.coinjoin.shutdown();
        self.governance.shutdown().await;
        let pump = self.pump.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(pump) = pump {
            let _ = pump.stop.send(true);
            if let Err(e) = pump.task.await {
                tracing::warn!(error = %e, "event pump task ended abnormally");
            }
        }
        let taken = self.live.write().unwrap_or_else(|p| p.into_inner()).take();
        let Some(live) = taken else { return };
        let manager = live.manager;
        let report = manager.shutdown().await;
        self.hub.set_spv_running(false);
        // A fork no trigger found this session is found now: the store
        // keeps the old chain's checkpoint, which hides it after a reopen.
        {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            for id in wm.list_wallets() {
                if let Some(info) = wm.get_wallet_info(id) {
                    self.hub.detect_truncation(WalletId(*id), &info.core_wallet);
                }
            }
        }
        live.replay.apply_truncations().await;
        if report.all_clean() {
            live.replay.close(&manager, &self.hub).await;
        }
        if report.all_clean() && keys_idle {
            let marker = self.data_dir.join(crate::tools::SESSION_MARKER);
            let removed = blocking_io(&self.rt, &self.data_dir, "session marker", move || {
                std::fs::remove_file(&marker)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)));
            if let Err(e) = removed
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %e, "could not remove the open-session marker");
            }
        } else {
            self.sink.emit(EngineEvent::Notice {
                network: Some(self.network.clone()),
                code: NoticeCode::UncleanShutdown,
                detail: if keys_idle {
                    format!("{:?}", report.per_worker)
                } else {
                    format!(
                        "{:?}; a DashPay bring-up key read did not end",
                        report.per_worker
                    )
                },
            });
        }
        // Each wallet the gate lets go is unloaded before the manager drops
        // (Q86 (c)). Unloaded or kept, none holds the persister once the
        // manager is shut down cleanly and dropped: the pin's balance handler holds the wallets
        // map through a `Weak` (P16, wallet/core/balance_handler.rs:44-57).
        // `remove_wallet` writes nothing through the persister
        // (manager/wallet_lifecycle.rs:676-900, key-wallet-manager accessors.rs:75),
        // but with the shielded coordinator configured it purges the
        // wallet's rows of `shielded.sqlite` (below).
        // Through the wallets' write fence: the close returns after their
        // fenced writes in flight (private details, the bell's `mark_read`).
        //
        // DEC-1046: a wallet holding a shielded spend whose result is not
        // known is not unloaded, as the pin's `remove_wallet` would delete
        // its stored transition and reservations (`remove_from_manager`).
        // It stays in the sealed manager, which runs nothing more (SPV
        // stopped, every loop quiesced sealed and joined, the payment hooks
        // drained, above), and its persister writes are committed before
        // the persister drops: every `store` commits inline (the persister's default
        // `Immediate` mode, WAL), and a flush here retries any left by a
        // transient failure (a failed flush is logged, not returned). The
        // library wrote the spend's record to the shielded store before its
        // first broadcast (`arm_redrive_before_broadcast`,
        // operations.rs:4445-4515: a failed write sends nothing; its
        // reservations live in memory only, file_store.rs:1126-1132, and end
        // with the session). The rows rehydrate as pending at the next
        // open, in this process or the next. App quit takes this path
        // (`Engine::shutdown`); an in-app close is refused beforehand
        // (`Engine::close_network`), and from that check to this close no
        // signing shielded call starts, no wallet loads (an import or a
        // create stores no spend) and the shielded store does not first
        // open (its open rehydrates the stored spends), so an in-app close
        // keeps no wallet (`PlatformRuntime::close_preflight`,
        // `wallet_loads`, E1 r2 R2-3, r3 m1).
        if closing == Closing::FailedOpen {
            let loaded = manager.list_wallet_ids_blocking();
            flush_left_loaded(&live.persister, &loaded).await;
            if manager.shielded_coordinator().await.is_some() {
                let key = kept_key_off_runtime(&self.data_dir).await;
                tracing::error!(
                    wallets = loaded.len(),
                    "Q86 F1: a shielded store was configured before a failed open; it and every wallet stay as they are until the app restarts"
                );
                #[cfg(test)]
                failed_open_probe::record_end(&self.data_dir, !loaded.is_empty(), false);
                (KEPT_AFTER_FAILED_OPEN
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()))
                .push((key, Arc::downgrade(&live.persister)));
                let kept = (manager, live.store, live.persister, live.appdb, live.tap);
                (KEPT_WHOLE_AFTER_FAILED_OPEN
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()))
                .push(Box::new((
                    kept,
                    live._persister_opened,
                    live.provenance,
                    live.replay,
                )));
                self.leases.close_journal().await;
                self.sink.emit(EngineEvent::SessionClosed {
                    network: self.network.clone(),
                });
                return;
            }
            let persister = Arc::downgrade(&live.persister);
            drop((manager, live.store, live.persister, live.appdb, live.tap));
            drop((live.provenance, live.replay));
            release_after_failed_open(&self.data_dir, persister, !loaded.is_empty()).await;
            self.leases.close_journal().await;
            self.sink.emit(EngineEvent::SessionClosed {
                network: self.network.clone(),
            });
            return;
        }
        let mut kept = Vec::new();
        for id in manager.list_wallet_ids_blocking() {
            let unloaded = (self.platform).remove_from_manager(
                &self.leases,
                &manager,
                &live.appdb,
                WalletId(id),
            );
            match unloaded.await {
                Ok(()) => {}
                Err(EngineError::ShieldedSpendUnresolved) => kept.push(id),
                Err(e) => {
                    tracing::warn!(wallet_id = %hex::encode(id), error = %e, "unload on close failed");
                }
            }
        }
        for id in kept {
            tracing::info!(
                wallet_id = %hex::encode(id),
                "kept loaded at close: a shielded payment is still being confirmed"
            );
            let persister = Arc::clone(&live.persister);
            let flushed = tokio::task::spawn_blocking(move || {
                platform_wallet::changeset::PlatformWalletPersistence::flush(&*persister, id)
            })
            .await;
            if !matches!(flushed, Ok(Ok(()))) {
                tracing::warn!(wallet_id = %hex::encode(id), ?flushed, "flush on close failed");
            }
        }
        let persister = Arc::downgrade(&live.persister);
        let appdb = Arc::downgrade(&live.appdb);
        drop(manager);
        drop(live.store);
        drop(live.persister);
        drop(live.appdb);
        drop(live.tap);
        drop(live.provenance);
        drop(live.replay);
        // The close returns once the database is released, so the network
        // reopens in this process (CI 41289102488: `StorageInUse` on a
        // reopen right after a close), a kept wallet's included (Q86 (e)).
        // Bounded: a holder that never lets go keeps the database, and its
        // reopen is refused as before.
        if !persister_released(&persister).await {
            tracing::warn!(
                network = %self.network,
                "the wallet database is still held after the close; reopening it in this process is refused until it is released"
            );
        }
        // A write the pump or the store's tap left on a blocking thread
        // (first-seen times, an unread count) still holds the app database
        // for as long as it runs; the close waits for those too.
        if !released(&appdb).await {
            tracing::warn!(
                network = %self.network,
                "the app database is still held after the close: a reopen in this process is not alone on it, and on Windows its file cannot be replaced until it is released"
            );
        }
        // Per network, so the last to close (§8.5).
        self.leases.close_journal().await;
        self.sink.emit(EngineEvent::SessionClosed {
            network: self.network.clone(),
        });
    }
}

/// How [`NetworkSession::close_with`] ends the session.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closing {
    /// Every wallet that can be is unloaded first.
    Close,
    /// After a failed open: no wallet is unloaded.
    FailedOpen,
}

/// The SDK options that need parsing, validated once at `open`.
struct SdkOptions {
    ca: Option<Certificate>,
    initial_version: Option<&'static PlatformVersion>,
}

impl SdkOptions {
    /// Reads the CA certificate file: run it on the blocking pool.
    fn validate(
        ca_cert_path: Option<&Path>,
        initial_protocol_version: Option<u32>,
    ) -> Result<Self, EngineError> {
        let ca = ca_cert_path.map(load_ca).transpose()?;
        let initial_version = initial_protocol_version
            .map(|version| {
                PlatformVersion::get(version).map_err(|e| {
                    EngineError::InvalidConfig(format!("initial protocol version {version}: {e}"))
                })
            })
            .transpose()?;
        Ok(Self {
            ca,
            initial_version,
        })
    }
}

/// The network's vault, its open recorded with it for the startup-order pin.
fn open_vault(
    data_dir: &Path,
    network: key_wallet::Network,
    tag: &str,
    config: VaultConfig,
) -> Result<Vault, EngineError> {
    use crate::store_upgrade::order::{Step, record};
    record(data_dir, Step::Vault);
    Ok(Vault::open(data_dir.join(VAULT_DIR), network, tag, config)?)
}

/// `(wallet_id, name, created_at)` of every named wallet in `app.sqlite`.
type NamedWallets = Vec<(String, String, u64)>;

/// The network's `app.sqlite` (created owner-only first) and its named
/// wallets, the open recorded with it for the startup-order pin.
fn open_app_db(data_dir: &Path) -> Result<(AppDb, NamedWallets), EngineError> {
    use crate::store_upgrade::order::{Step, record};
    record(data_dir, Step::AppDb);
    create_owned_file(data_dir, Path::new(APP_DB_FILE))?;
    create_owned_file(data_dir, Path::new(APP_DB_LOCK_FILE))?;
    let db = AppDb::open(&data_dir.join(APP_DB_FILE))?;
    crate::platform::shielded_pool::check_store_presence(data_dir, &db)?;
    let names = db.wallets()?;
    Ok((db, names))
}

/// Reads and checks a PEM CA file the way the SDK will use it. The SDK parses
/// it at its first DAPI call and panics the calling task on a bad one
/// (`rs-dapi-client` `create_channel`: `expect("Failed to set TLS config")`),
/// so a damaged file has to be rejected here.
fn load_ca(path: &Path) -> Result<Certificate, EngineError> {
    let bad_ca = |e: &dyn fmt::Display| {
        EngineError::InvalidConfig(format!("CA certificate {}: {e}", path.display()))
    };
    let pem = std::fs::read(path).map_err(|e| bad_ca(&e))?;
    // Every PEM block must decode (truncated and bad-base64 ones fail here)...
    let certs = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| match e {
            PemError::MissingSectionEnd { .. } => {
                bad_ca(&"truncated: a CERTIFICATE block has no END line")
            }
            PemError::Base64Decode(detail) => {
                bad_ca(&format_args!("a CERTIFICATE block is not base64: {detail}"))
            }
            other => bad_ca(&format_args!("not a PEM certificate: {other:?}")),
        })?;
    if certs.is_empty() {
        return Err(bad_ca(&"no -----BEGIN CERTIFICATE----- block"));
    }
    // ...and be a certificate: tonic silently drops a block whose DER does not
    // parse, which would only show up later as an unknown issuer.
    for (index, cert) in certs.iter().enumerate() {
        webpki::anchor_from_trusted_cert(cert)
            .map_err(|e| bad_ca(&format_args!("certificate {} of the file: {e}", index + 1)))?;
    }
    let cert = Certificate::from_pem(pem);
    // Last, the exact call the SDK makes with it. Cheap, and it holds even if
    // tonic's parsing changes.
    Endpoint::from_static("https://localhost")
        .tls_config(ClientTlsConfig::new().ca_certificate(cert.clone()))
        .map_err(|e| bad_ca(&e))?;
    Ok(cert)
}

/// The developer toggle (`trust.trusted_only`). A read error leaves it off:
/// SPV keeps being compared. A release build ignores it (H-09): a data
/// root a developer build turned it on in does not carry it over.
fn read_trusted_only(appdb: &AppDb, allowed: bool) -> bool {
    match appdb.setting(dw_appdb::GLOBAL_SCOPE, trust::TRUSTED_ONLY_KEY) {
        Ok(v) if !allowed => {
            if v.as_deref() == Some("1") {
                tracing::warn!("the trusted-only toggle is set but ignored in a release build");
            }
            false
        }
        Ok(v) => v.as_deref() == Some("1"),
        Err(e) => {
            tracing::warn!(error = %e, "could not read the trusted-only toggle; it stays off");
            false
        }
    }
}

/// How long a Platform node may take to answer a connection. A request with a long
/// limit of its own would otherwise wait for as long as the system tries.
const DAPI_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

fn build_sdk(
    network: &DashNetwork,
    opts: &SessionOptions,
    sdk_options: SdkOptions,
    context: SharedContext,
    observer: Option<dash_sdk::sdk::ProtocolVersionObserver>,
) -> Result<dash_sdk::Sdk, EngineError> {
    #[cfg(test)]
    if let Some(sdk) = &opts.sdk {
        return Ok(sdk.clone());
    }
    let builder = if opts.dapi_addresses.is_empty() {
        match network {
            DashNetwork::Mainnet => SdkBuilder::new_mainnet(),
            DashNetwork::Testnet => SdkBuilder::new_testnet(),
            DashNetwork::Devnet { .. } | DashNetwork::Regtest => {
                return Err(EngineError::InvalidConfig(format!(
                    "{network} has no default DAPI addresses; pass dapi_addresses"
                )));
            }
        }
    } else {
        let list = AddressList::from_str(&opts.dapi_addresses.join(","))
            .map_err(|e| EngineError::InvalidArgument(format!("bad DAPI address list: {e}")))?;
        SdkBuilder::new(list).with_network(network.core_network())
    };
    let mut builder = builder.with_context_provider(context);
    if let Some(ca) = sdk_options.ca {
        builder = builder.with_ca_certificate(ca);
    }
    let initial_version = (sdk_options.initial_version)
        .or_else(|| crate::platform::protocol::public_network_version(network));
    if let Some(version) = initial_version {
        builder = builder.with_initial_version(version);
    }
    if let Some(observer) = observer {
        builder = builder.with_protocol_version_observer(observer);
    }
    // Tests only: a session can hold a DAPI attempt open (`Some(0)` is
    // "no deadline" in rs-dapi-client) or cut it sooner than the default.
    #[cfg(test)]
    let timeout = opts.dapi_request_timeout;
    #[cfg(not(test))]
    let timeout = None;
    builder = builder.with_settings(dash_sdk::RequestSettings {
        connect_timeout: Some(DAPI_CONNECT_TIMEOUT),
        timeout,
        ..dash_sdk::RequestSettings::default()
    });
    Ok(builder.build()?)
}

async fn init_quorum_context(
    context: &Arc<LazyTrustedContext>,
    network: &DashNetwork,
    sink: &dyn EventSink,
) -> Result<u64, EngineError> {
    let ctx = Arc::clone(context);
    let started = Instant::now();
    let init = tokio::task::spawn_blocking(move || ctx.get_or_try_init(true)).await?;
    let quorum_init_ms = started.elapsed().as_millis() as u64;
    match init {
        Ok(provider) => {
            tokio::spawn(async move {
                if let Err(e) = provider.update_quorum_caches().await {
                    tracing::warn!(error = %e, "quorum prefetch failed; continuing");
                }
            });
        }
        Err(detail) => sink.emit(EngineEvent::Notice {
            network: Some(network.clone()),
            code: NoticeCode::PlatformContextUnavailable,
            detail,
        }),
    }
    tracing::info!(elapsed_ms = quorum_init_ms, "startup quorum-context-init");
    Ok(quorum_init_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::platform::PlatformError;

    #[test]
    fn spv_masternodes_require_opt_in_on_regtest() {
        let mut config = ClientConfig::regtest();
        for (opt_in, enabled) in [(None, false), (Some("0"), false), (Some("1"), true)] {
            configure_spv_masternodes(&mut config, || opt_in.map(OsString::from));
            assert_eq!(config.enable_masternodes, enabled, "{opt_in:?}");
        }
    }

    #[test]
    fn spv_masternodes_ignore_regtest_opt_in_on_other_networks() {
        for network in [
            dashcore::Network::Mainnet,
            dashcore::Network::Testnet,
            dashcore::Network::Devnet,
        ] {
            let mut config = ClientConfig::new(network);
            configure_spv_masternodes(&mut config, || panic!("read regtest opt-in on {network}"));
            assert!(config.enable_masternodes, "{network}");
        }
    }

    #[test]
    fn wallet_id_hex_round_trip() {
        let id = WalletId([0xab; 32]);
        let s = id.to_string();
        assert_eq!(s.len(), 64);
        assert_eq!(s.parse::<WalletId>().unwrap(), id);
        assert!("abcd".parse::<WalletId>().is_err());
        assert!("zz".repeat(32).parse::<WalletId>().is_err());
        // The contract's form is lower case only.
        assert!("AB".repeat(32).parse::<WalletId>().is_err());
    }

    struct NoEvents;

    impl EventSink for NoEvents {
        fn emit(&self, _: EngineEvent) {}
    }

    fn sdk_with(opts: SessionOptions) -> Result<dash_sdk::Sdk, EngineError> {
        let trusted = Arc::new(LazyTrustedContext::new(
            dashcore::Network::Regtest,
            None,
            Some("http://127.0.0.1:1".into()),
        ));
        let trust = Arc::new(TrustProvider::new(
            trust::DEFAULT_MODE,
            Arc::new(Arc::clone(&trusted)),
            Arc::new(NoEvents),
            DashNetwork::Regtest,
        ));
        let context = SharedContext {
            local: Arc::default(),
            network: dashcore::Network::Regtest,
            trust,
        };
        let mut opts = opts;
        if opts.dapi_addresses.is_empty() {
            opts.dapi_addresses = vec!["http://127.0.0.1:1".into()];
        }
        let sdk_options =
            SdkOptions::validate(opts.ca_cert_path.as_deref(), opts.initial_protocol_version)?;
        build_sdk(&DashNetwork::Regtest, &opts, sdk_options, context, None)
    }

    /// The Platform activity waits for a read that shows a fund only as long
    /// as the SDK lets a read be behind it (`platform_moves`): by block time
    /// for [`PROOF_WAIT_SECS`], also when the clock jumped forward that far,
    /// and by height not at all behind a proof it has verified.
    ///
    /// [`PROOF_WAIT_SECS`]: crate::platform::platform_moves::PROOF_WAIT_SECS
    #[test]
    fn the_sdk_refuses_a_read_behind_a_fund_once_it_is_not_waited_for() {
        use crate::platform::platform_moves::PROOF_WAIT_SECS;
        use dash_sdk::dapi_grpc::platform::v0::ResponseMetadata;
        use dash_sdk::error::{Error, StaleNodeError};
        let sdk = sdk_with(SessionOptions::default()).unwrap();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
        let read = |height, time_ms| {
            let at = ResponseMetadata {
                height,
                time_ms,
                ..ResponseMetadata::default()
            };
            (sdk.verify_response_metadata("get_addresses_infos", &at)).map_err(Box::new)
        };
        let past_half = (PROOF_WAIT_SECS / 2 + 60) * 1000;
        for time in [now - past_half, now + past_half] {
            let refused = read(101, time).unwrap_err();
            assert!(
                matches!(*refused, Error::StaleNode(StaleNodeError::Time { .. })),
                "{refused:?}"
            );
        }
        read(101, now).unwrap();
        let refused = read(100, now).unwrap_err();
        assert!(
            matches!(*refused, Error::StaleNode(StaleNodeError::Height { .. })),
            "{refused:?}"
        );
    }

    /// A node that can't be reached: the listener's queue is full, so Linux
    /// drops the next connection.
    #[cfg(target_os = "linux")]
    struct DeafNode {
        url: String,
        _node: tokio::net::TcpListener,
        _queued: Vec<std::net::TcpStream>,
    }

    #[cfg(target_os = "linux")]
    impl DeafNode {
        /// Ready once a connection of its own got no answer.
        async fn new() -> Self {
            let node = tokio::net::TcpSocket::new_v4().unwrap();
            node.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let node = node.listen(1).unwrap();
            let addr = node.local_addr().unwrap();
            let fill = move || {
                let mut queued = Vec::new();
                while queued.len() < 64 {
                    match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                        Ok(stream) => queued.push(stream),
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return queued,
                        Err(e) => panic!("{e}"),
                    }
                }
                panic!("the listener's queue never filled");
            };
            Self {
                url: format!("http://{addr}"),
                _node: node,
                _queued: tokio::task::spawn_blocking(fill).await.unwrap(),
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn sdk_to(nodes: &[&str], request: Option<Duration>) -> dash_sdk::Sdk {
        sdk_with(SessionOptions {
            dapi_addresses: nodes.iter().map(|n| n.to_string()).collect(),
            dapi_request_timeout: request,
            ..Default::default()
        })
        .unwrap()
    }

    /// What the app sends through the SDK's own retries: a Platform payment, a
    /// move between identities, a top-up, a registration and a batch of documents
    /// (a username).
    #[cfg(target_os = "linux")]
    fn transitions() -> [dpp::state_transition::StateTransition; 5] {
        use dpp::state_transition::address_funds_transfer_transition::v0::AddressFundsTransferTransitionV0;
        use dpp::state_transition::batch_transition::BatchTransitionV1;
        use dpp::state_transition::identity_create_transition::v0::IdentityCreateTransitionV0;
        use dpp::state_transition::identity_credit_transfer_transition::v0::IdentityCreditTransferTransitionV0;
        use dpp::state_transition::identity_topup_transition::v0::IdentityTopUpTransitionV0;
        [
            AddressFundsTransferTransitionV0::default().into(),
            IdentityCreditTransferTransitionV0::default().into(),
            IdentityTopUpTransitionV0::default().into(),
            IdentityCreateTransitionV0::default().into(),
            BatchTransitionV1::default().into(),
        ]
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(start_paused = true)]
    async fn a_node_that_cant_be_reached_is_given_up_and_got_nothing() {
        use dash_sdk::platform::transition::broadcast::BroadcastStateTransition as _;
        let deaf = DeafNode::new().await;
        for transition in transitions() {
            let sdk = sdk_to(&[&deaf.url], Some(Duration::from_secs(300)));
            let started = tokio::time::Instant::now();
            let error = transition.broadcast(&sdk, None).await.unwrap_err();
            let took = started.elapsed();
            assert!(
                took < DAPI_CONNECT_TIMEOUT + Duration::from_secs(1),
                "{took:?}"
            );
            assert!(
                matches!(PlatformError::from(error), PlatformError::Unavailable),
                "{transition:?}"
            );
        }
    }

    /// With the limit every payment has, 10 seconds: that one alone would end as
    /// "maybe sent".
    #[cfg(target_os = "linux")]
    #[tokio::test(start_paused = true)]
    async fn a_payment_to_a_node_that_cant_be_reached_is_soon_not_sent() {
        use dash_sdk::platform::transition::broadcast::BroadcastStateTransition as _;
        let deaf = DeafNode::new().await;
        for transition in transitions() {
            let sdk = sdk_to(&[&deaf.url], None);
            let started = tokio::time::Instant::now();
            let error = transition.broadcast(&sdk, None).await.unwrap_err();
            let took = started.elapsed();
            assert!(
                matches!(PlatformError::from(error), PlatformError::Unavailable),
                "{transition:?}"
            );
            assert!(took < Duration::from_secs(7), "{took:?}");
        }
    }

    /// The first node has the transition and doesn't answer; the next one can't
    /// be reached.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_one_node_has_stays_unconfirmed_when_the_next_cant_be_reached() {
        use dash_sdk::platform::transition::broadcast::BroadcastStateTransition as _;
        use dpp::serialization::PlatformSerializable as _;
        use tokio::io::AsyncReadExt as _;
        for transition in transitions() {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let deaf = DeafNode::new().await;
                let node = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let first = format!("http://{}", node.local_addr().unwrap());
                let sdk = sdk_to(&[&first, &deaf.url], Some(Duration::from_secs(300)));
                let next: dash_sdk::dapi_client::Address = deaf.url.parse().unwrap();
                assert!(sdk.address_list().ban(&next));
                let list = sdk.address_list().clone();
                let bytes = transition.serialize_to_bytes().unwrap();
                let has_it = tokio::spawn(async move {
                    let (mut stream, _) = node.accept().await.unwrap();
                    let mut got = Vec::new();
                    while !got.windows(bytes.len()).any(|w| w == bytes) {
                        assert_ne!(stream.read_buf(&mut got).await.unwrap(), 0);
                    }
                    assert!(list.unban(&next));
                    tokio::time::pause();
                    stream
                });
                let error = transition.broadcast(&sdk, None).await.unwrap_err();
                assert!(has_it.is_finished(), "the first node never had it");
                let _open = has_it.await.unwrap();
                assert!(
                    format!("{error:?}").contains("ConnectError"),
                    "the last answer is not the second node's: {error:?}"
                );
                assert!(
                    matches!(
                        PlatformError::from(error),
                        PlatformError::BroadcastUnknown { .. }
                    ),
                    "{transition:?}"
                );
            });
        }
    }

    #[test]
    fn initial_protocol_version_seeds_the_sdk() {
        let sdk = sdk_with(SessionOptions {
            initial_protocol_version: Some(PlatformVersion::first().protocol_version),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            sdk.protocol_version_number(),
            PlatformVersion::first().protocol_version
        );
        let err = sdk_with(SessionOptions {
            initial_protocol_version: Some(u32::MAX),
            ..Default::default()
        })
        .unwrap_err();
        assert!(matches!(err, EngineError::InvalidConfig(_)), "{err:?}");
    }

    #[test]
    fn missing_ca_certificate_is_a_config_error() {
        let err = sdk_with(SessionOptions {
            ca_cert_path: Some("/nonexistent/dwd-ca.pem".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert!(matches!(err, EngineError::InvalidConfig(_)), "{err:?}");
    }

    /// A self-signed `CA:FALSE` certificate (CN=localhost), as a dashmate
    /// gateway serves; validity is not checked at load.
    const GOOD_CA_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
MIIDHzCCAgegAwIBAgIUC0UrfHVX7RAdqsyyadadvEUJ9ZMwDQYJKoZIhvcNAQEL\n\
BQAwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTI2MTAwODE1NTU0MloXDTI2MTAx\n\
MDE1NTU0MlowFDESMBAGA1UEAwwJbG9jYWxob3N0MIIBIjANBgkqhkiG9w0BAQEF\n\
AAOCAQ8AMIIBCgKCAQEAzLIVPB7Jw8N3Hl0OwSMiZA9r1gdBGJ7rKFTNtCwZkLU5\n\
uMm1w9f1YHQcYAWCnLeKBxgvgQrHVGifhrXlVttyJnhiZiE15huWyE1a7AON/7Nx\n\
vOpWy1j2cidZMou6r2UiBLJ33fjpWyXEWbshgZk3SNL7NSJ+2iANqCcKL2TaInfZ\n\
v081VzcHMyheMQpxvncR36n0GjvtV9HH7ApX/Mih/DXnkhG6LTvGqiTRKyPcPsHb\n\
7gLUcJYbQbd4aDdlkoQSJfc+zs3N6Fb2CsZM1zTHZBZ21brxWVS5yuqVVk7EEd+A\n\
KHm8kRNZMnu2NPAg8ATcpdZ7e3Ns5yTZx1Jm+efCcwIDAQABo2kwZzAdBgNVHQ4E\n\
FgQUfJ8EmVR6rAgSGiRcGql6Qn8lUyUwHwYDVR0jBBgwFoAUfJ8EmVR6rAgSGiRc\n\
Gql6Qn8lUyUwGgYDVR0RBBMwEYIJbG9jYWxob3N0hwR/AAABMAkGA1UdEwQCMAAw\n\
DQYJKoZIhvcNAQELBQADggEBAJWftMJtNa+9Xn29ESCmkq7D7mpDUemmPi1A6QTS\n\
HyKU1JvXWyiqbwe+TK+LmTR5vyzgWY29pMFkuZ44hTVF8XlIIMt7OU9u8R9Msq8/\n\
M3DLDx5xFLWpl53Chu0EkZOrq3Zo/hC/OLGbLSQIElqa/t/+CByg2dT4OtmG2KMb\n\
IYyg/zrxLd6ckSamTS/peM81T5R92Qa9PnDGusYDGWurZEEm6ZQtCVmtu7joC+NE\n\
J62k8Vm0RL24O48uZ1hN5XHIBBu8bVYm3zm3k+GS2dLwZna3ciWpEjqwXMZyUiBC\n\
PRihiNYRunWtfhIwgcXNS8k8Aw/lDZNOwwt4ykNeDyMuBUM=\n\
-----END CERTIFICATE-----\n\
";

    fn ca_error(contents: &[u8]) -> EngineError {
        let dir = dw_testutil::private_tempdir();
        let path = dir.path().join("ca.pem");
        std::fs::write(&path, contents).unwrap();
        sdk_with(SessionOptions {
            ca_cert_path: Some(path),
            ..Default::default()
        })
        .unwrap_err()
    }

    #[test]
    fn a_valid_ca_certificate_is_accepted() {
        let dir = dw_testutil::private_tempdir();
        let path = dir.path().join("ca.pem");
        // A chain: the certificate twice, with a comment line between.
        std::fs::write(&path, format!("{GOOD_CA_PEM}# again\n{GOOD_CA_PEM}")).unwrap();
        sdk_with(SessionOptions {
            ca_cert_path: Some(path),
            ..Default::default()
        })
        .unwrap();
    }

    #[test]
    fn a_damaged_ca_file_is_a_config_error() {
        // Each of these used to pass the open-time check and panic an engine
        // task at the first DAPI call (or, for the last, trust nothing).
        let cases: [(&str, Vec<u8>); 7] = [
            ("empty", Vec::new()),
            (
                "key, not a certificate",
                b"-----BEGIN PRIVATE KEY-----\n".to_vec(),
            ),
            ("DER bytes", vec![0x30, 0x82, 0x03, 0x1f, 0x00, 0xff]),
            (
                "truncated mid-block",
                GOOD_CA_PEM.as_bytes()[..300].to_vec(),
            ),
            (
                "no END line",
                b"-----BEGIN CERTIFICATE-----\nZm9vYmFy\n".to_vec(),
            ),
            (
                "bad base64",
                b"-----BEGIN CERTIFICATE-----\n!!!!not base64!!!!\n-----END CERTIFICATE-----\n"
                    .to_vec(),
            ),
            (
                "base64 that is not a certificate",
                b"-----BEGIN CERTIFICATE-----\nZm9vYmFyZm9vYmFy\n-----END CERTIFICATE-----\n"
                    .to_vec(),
            ),
        ];
        for (name, contents) in cases {
            let err = ca_error(&contents);
            assert!(
                matches!(err, EngineError::InvalidConfig(_)),
                "{name}: {err:?}"
            );
        }
        // A good certificate followed by a truncated one is damaged too.
        let mut chain = GOOD_CA_PEM.as_bytes().to_vec();
        chain.extend_from_slice(&GOOD_CA_PEM.as_bytes()[..300]);
        let err = ca_error(&chain);
        assert!(
            matches!(err, EngineError::InvalidConfig(_)),
            "chain: {err:?}"
        );
    }

    #[test]
    fn created_wallet_debug_redacts_mnemonic() {
        let w = CreatedWallet {
            wallet_id: WalletId([1; 32]),
            mnemonic: Zeroizing::new("secret words".into()),
        };
        assert!(!format!("{w:?}").contains("secret"));
    }

    #[tokio::test]
    async fn quorum_context_init_excludes_notice_delivery_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SlowNoticeSink(AtomicUsize);
        impl EventSink for SlowNoticeSink {
            fn emit(&self, event: EngineEvent) {
                if matches!(event, EngineEvent::Notice { .. }) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }

        let context = Arc::new(LazyTrustedContext::new(
            dashcore::Network::Regtest,
            None,
            Some("not a valid url".into()),
        ));
        let sink = SlowNoticeSink(AtomicUsize::new(0));
        let total = Instant::now();
        let init_ms = init_quorum_context(&context, &DashNetwork::Regtest, &sink)
            .await
            .unwrap();
        let total_ms = total.elapsed().as_millis() as u64;
        assert_eq!(sink.0.load(Ordering::SeqCst), 1);
        assert!(
            total_ms >= init_ms + 300,
            "quorum init duration included slow notice delivery: {init_ms} of {total_ms} ms"
        );
    }
}
