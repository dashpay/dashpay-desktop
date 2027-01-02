//! Bring-up internals: the status mapping, the local markers and the
//! cadence. The end-to-end behaviour is in `tests/e0_05_bringup.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use dw_vault::{KdfParams, KdfPolicy, LockState, MemoryOsStore, VaultConfig};
use platform_wallet::changeset::PendingContactCryptoOp;
use platform_wallet::manager::startup::WalletStartupStatus;
use zeroize::Zeroizing;

use super::bringup::{CREATED_HERE_KEY, GENERATED_HERE_KEY, NO_IDENTITY_KEY};
use super::errors::PlatformError;
use super::runtime::{CONTACT_DRAIN_BACKOFF, TestPause, guard, prompt_free};
use super::{PlatformCadence, SpvState, StartupStatus};
use crate::{
    DashNetwork, Engine, EngineConfig, EngineError, EngineEvent, EventSink, ImportOptions,
    NetworkSession, SessionOptions, WalletId, device_auth,
};

/// Held for the whole run by the tests that start SPV and wait on it or time
/// it: a bring-up competing with the other tests' bring-ups for CPU and disk
/// misses their wall-clock bounds on a loaded machine. A failing test poisons
/// the lock; the next one takes it anyway.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct NoEvents;

impl EventSink for NoEvents {
    fn emit(&self, _: EngineEvent) {}
}

const ABANDON_12: &[u8] =
    b"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

fn engine(dir: &std::path::Path, worker_threads: usize) -> Engine {
    engine_with(dir, worker_threads, Arc::new(NoEvents))
}

fn engine_with(dir: &std::path::Path, worker_threads: usize, sink: Arc<dyn EventSink>) -> Engine {
    Engine::new(
        EngineConfig {
            data_root: dir.join("data"),
            worker_threads: Some(worker_threads),
            vault: VaultConfig {
                kdf: KdfPolicy::Fixed(KdfParams::TEST),
                os_store: Arc::new(MemoryOsStore::new()),
                device_auth: Some(Arc::new(device_auth::TestDevice)),
                ..VaultConfig::default()
            },
        },
        sink,
    )
    .unwrap()
}

fn session(dir: &std::path::Path) -> (Engine, Arc<NetworkSession>) {
    let engine = engine(dir, 2);
    let s = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    (engine, s)
}

fn marker(engine: &Engine, s: &Arc<NetworkSession>, id: WalletId, key: &'static str) -> bool {
    let scope = dw_appdb::local_scope(&id.to_string());
    engine
        .block_on(s.appdb_op(move |db| db.setting(&scope, key)))
        .unwrap()
        .is_some()
}

#[test]
fn startup_status_maps_the_library_and_serializes_as_the_facade() {
    let cases = [
        (WalletStartupStatus::Ready, StartupStatus::Ready, "ready"),
        (
            WalletStartupStatus::NoIdentity,
            StartupStatus::NoIdentity,
            "no_identity",
        ),
        (
            WalletStartupStatus::PartialNoIdentity,
            StartupStatus::PartialNoIdentity,
            "partial_no_identity",
        ),
        (
            WalletStartupStatus::DiscoveryFailed,
            StartupStatus::DiscoveryFailed,
            "discovery_failed",
        ),
        (
            WalletStartupStatus::PartialAccountsPending,
            StartupStatus::PartialAccountsPending,
            "partial_accounts_pending",
        ),
        (
            WalletStartupStatus::SeedBindingUnverified,
            StartupStatus::SeedBindingUnverified,
            "seed_binding_unverified",
        ),
        (
            WalletStartupStatus::IdentityScanIncomplete,
            StartupStatus::IdentityScanIncomplete,
            "identity_scan_incomplete",
        ),
    ];
    for (library, ours, json) in cases {
        assert_eq!(StartupStatus::from(library), ours);
        assert_eq!(serde_json::to_value(ours).unwrap(), json);
        assert_eq!(ours.as_str(), json);
    }
    for (ours, json) in [
        (StartupStatus::NotRun, "not_run"),
        (StartupStatus::Starting, "starting"),
        (StartupStatus::WaitingForNetwork, "waiting_for_network"),
        (StartupStatus::IdentityUnsettled, "identity_unsettled"),
    ] {
        assert_eq!(serde_json::to_value(ours).unwrap(), json);
        assert_eq!(ours.as_str(), json);
        assert!(!ours.is_incomplete());
    }
    assert!(!StartupStatus::Ready.is_incomplete());
    assert!(!StartupStatus::NoIdentity.is_incomplete());
    assert!(StartupStatus::PartialNoIdentity.is_incomplete());
    assert!(StartupStatus::SeedBindingUnverified.is_incomplete());
}

#[test]
fn only_the_states_with_a_prompt_free_key_build_providers() {
    for (state, free) in [
        (LockState::NoVault, false),
        (LockState::NoKeys, true),
        (LockState::Unencrypted, true),
        (LockState::Locked, false),
        (LockState::UnlockedMixingOnly, false),
        (LockState::Unlocked, true),
    ] {
        assert_eq!(prompt_free(state), free, "{state:?}");
    }
}

/// A wallet created here is marked; an imported one is not; neither marker
/// leaves the installation.
#[test]
fn create_marks_the_wallet_created_here() {
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let created = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    let imported = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    assert!(marker(&engine, &s, created, CREATED_HERE_KEY));
    assert!(!marker(&engine, &s, imported, CREATED_HERE_KEY));
    let rows = engine
        .block_on(s.appdb_op(move |db| db.export_wallet_rows(&created.to_string())))
        .unwrap();
    let exported = format!("{rows:?}");
    assert!(!exported.contains(CREATED_HERE_KEY), "{exported}");
    engine.block_on(engine.shutdown()).unwrap();
}

/// A phrase the host generated and then imported (#3242) marks its wallet for
/// the read of the Platform addresses only: it is not `created_here`, its
/// CoinJoin coins count as a restored wallet's, and no backup carries the
/// mark. Attached to a wallet that was already there, or with a birth height,
/// it marks nothing.
#[test]
fn a_generated_import_is_marked_only_as_generated_here() {
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let import = |phrase: &[u8], birth_height| {
        let (phrase, none) = (phrase.to_vec(), Zeroizing::new(Vec::new()));
        let options = ImportOptions {
            birth_height,
            ..ImportOptions::default()
        };
        engine
            .block_on(s.import_generated_wallet(Zeroizing::new(phrase), none, options))
            .unwrap()
    };
    let generated = import(ABANDON_12, None);
    assert!(marker(&engine, &s, generated, GENERATED_HERE_KEY));
    for key in [CREATED_HERE_KEY, crate::coinjoin::TRACKED_WALLET_KEY] {
        assert!(!marker(&engine, &s, generated, key), "{key}");
    }
    let rows = engine
        .block_on(s.appdb_op(move |db| db.export_wallet_rows(&generated.to_string())))
        .unwrap();
    let exported = format!("{rows:?}");
    assert!(!exported.contains(GENERATED_HERE_KEY), "{exported}");

    let other = b"legal winner thank year wave sausage worth useful legal winner thank yellow";
    let restored = engine
        .block_on(s.import_wallet(
            Zeroizing::new(other.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    assert!(s.vault().delete_wallet_secret(&restored.0).unwrap());
    assert_eq!(import(other, None), restored);
    assert!(!marker(&engine, &s, restored, GENERATED_HERE_KEY));

    let dated = import(
        b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong",
        Some(0),
    );
    assert!(!marker(&engine, &s, dated, GENERATED_HERE_KEY));
    engine.block_on(engine.shutdown()).unwrap();
}

/// Platform proved this seed owns no identity and none is on file: the
/// bring-up is skipped and SPV starts at once.
#[test]
fn a_proven_absence_skips_the_bring_up() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    // Imported: without the marker it would get the 20 s budget.
    let id = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    set_no_identity(&engine, &s, id, Duration::from_secs(24 * 3600));
    let called = Instant::now();
    engine.block_on(s.start_spv()).unwrap();
    while s.spv_state().unwrap() != SpvState::Running {
        assert!(called.elapsed() < Duration::from_secs(2), "SPV waited");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        s.dashpay_startup(&id).unwrap().startup,
        StartupStatus::NotRun
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// The phone app comes to the front or leaves.
fn show(s: &NetworkSession, window_visible: bool) {
    s.set_platform_cadence(PlatformCadence {
        window_visible,
        ..PlatformCadence::default()
    })
    .unwrap();
}

#[test]
fn the_cadence_paces_the_loops() {
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let manager = s.manager().unwrap();
    s.set_platform_cadence(PlatformCadence {
        window_visible: false,
        contest_ending_soon: Some(true),
    })
    .unwrap();
    assert_eq!(manager.dashpay_sync().interval(), Duration::from_secs(60));
    assert_eq!(manager.dpns_sync().interval(), Duration::from_secs(60));
    // The phone app comes back and leaves: the contest's pace stays.
    for (visible, every) in [(true, 15), (false, 60)] {
        show(&s, visible);
        let interval = manager.dashpay_sync().interval();
        assert_eq!(interval, Duration::from_secs(every));
        assert_eq!(manager.dpns_sync().interval(), Duration::from_secs(60));
    }
    s.set_platform_cadence(PlatformCadence {
        window_visible: true,
        contest_ending_soon: Some(false),
    })
    .unwrap();
    assert_eq!(manager.dashpay_sync().interval(), Duration::from_secs(15));
    assert_eq!(manager.dpns_sync().interval(), Duration::from_secs(600));
    // Nothing runs before SPV does.
    s.dashpay_sync_soon().unwrap();
    assert!(!manager.dashpay_sync().is_syncing());
    engine.block_on(engine.shutdown()).unwrap();
}

/// A try that records no time (a pass already in flight, or one that panicked;
/// a pass that only failed records it): the first comes at once, each further
/// one the visible pace later, whether a pass ever completed or not.
#[test]
fn a_pass_that_does_not_complete_is_tried_again_at_the_visible_pace() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    s.platform.loops_on.store(true, Ordering::SeqCst);
    let secs = Duration::from_secs;
    let tries = [None, Some(1)].map(|last| {
        let tries = Arc::new(Mutex::new(Vec::new()));
        let (seen, back) = (Arc::clone(&tries), Instant::now());
        s.keep_pace(
            (secs(4), secs(60)),
            move || Some(last),
            move || {
                guard(&seen).push(back.elapsed());
                std::future::ready(())
            },
        );
        tries
    });
    for tries in tries {
        wait_until("three tries", secs(30), || guard(&tries).len() >= 3);
        let at = guard(&tries).clone();
        assert!(at[0] < secs(4), "the first is not at once: {at:?}");
        assert!(
            at[1] - at[0] >= secs(4) && at[2] - at[1] >= secs(4),
            "{at:?}"
        );
    }
    engine.block_on(engine.shutdown()).unwrap();
}

/// A balance that went stale meanwhile is refreshed when the user is back,
/// not when they leave, nor at the next turn of the 60 s timer.
#[test]
fn coming_back_refreshes_a_stale_balance() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, _) = started_with_identity(dir.path());
    wait_until("SPV", Duration::from_secs(30), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    let refreshes = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&refreshes);
    *guard(&s.platform.balances.test_refresh) = Some(Arc::new(move |_, _| {
        seen.fetch_add(1, Ordering::SeqCst);
        Err(PlatformError::Unavailable)
    }));
    show(&s, false);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(refreshes.load(Ordering::SeqCst), 0, "left");
    show(&s, true);
    wait_until("the refresh", Duration::from_secs(10), || {
        refreshes.load(Ordering::SeqCst) > 0
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// Leaving the app and coming back, as often as the user likes, starts no
/// pass before one is due at the visible pace; the loops that fell asleep at
/// their hidden pace meanwhile do not stay slow; and SPV goes on untouched.
#[test]
fn coming_and_going_adds_no_pass_and_leaves_none_out() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
    let show = |window_visible| {
        s.set_platform_cadence(PlatformCadence {
            window_visible,
            ..PlatformCadence::default()
        })
        .unwrap();
    };
    // The loops' first sleeps are the hidden ones.
    show(false);
    engine.block_on(s.start_spv()).unwrap();
    let manager = s.manager().unwrap();
    let last = || manager.dashpay_sync().last_sync_unix_seconds();
    let addresses = || manager.platform_address_sync().last_sync_unix_seconds();
    wait_until("the first passes", Duration::from_secs(20), || {
        last().is_some() && addresses().is_some()
    });
    std::thread::sleep(Duration::from_secs(2));
    let (first, epoch) = (last(), s.platform.recovery.names_runs.epoch());
    let first_addresses = addresses();
    for _ in 0..20 {
        show(true);
        show(false);
        std::thread::sleep(Duration::from_millis(100));
    }
    show(true);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(last(), first, "a pass ran before one was due");
    // The loop itself sleeps for 60 seconds.
    wait_until("the pass due", Duration::from_secs(20), || last() > first);
    let second = last();
    assert!(second.unwrap() - first.unwrap() >= 15);
    wait_until("the one after", Duration::from_secs(20), || last() > second);
    assert!(last().unwrap() - second.unwrap() >= 15);
    // The address loop sleeps for five minutes.
    assert_eq!(
        addresses(),
        first_addresses,
        "a pass ran before one was due"
    );
    wait_until("the addresses' pass", Duration::from_secs(60), || {
        addresses() > first_addresses
    });
    assert!(addresses().unwrap() - first_addresses.unwrap() >= 60);
    assert_eq!(s.spv_state().unwrap(), SpvState::Running);
    assert_eq!(
        s.platform.recovery.names_runs.epoch(),
        epoch,
        "SPV restarted"
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// ROADMAP E0-05 acceptance on public testnet: a wallet restored from a seed
/// that owns an identity with an established DashPay contact reports `Ready`
/// and has its contact (receival) accounts when SPV starts, so the first
/// filter scan watches them. SPV starts only after the bring-up returns, and
/// nothing else builds contact accounts before then (the loops start after
/// SPV and hold no signer), so accounts present at SPV's start come from the
/// bring-up.
///
/// `DW_E005_TESTNET_FIXTURE` names a directory with `A.mnemonic` (the seed)
/// and `fixture.json` (`A.identity_id`); see the E0-05 report.
#[test]
#[ignore = "public testnet; set DW_E005_TESTNET_FIXTURE"]
fn a_restored_testnet_wallet_with_an_identity_is_ready_before_spv() {
    let fixture = std::path::PathBuf::from(
        std::env::var("DW_E005_TESTNET_FIXTURE").expect("DW_E005_TESTNET_FIXTURE"),
    );
    let phrase = Zeroizing::new(std::fs::read_to_string(fixture.join("A.mnemonic")).unwrap());
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("fixture.json")).unwrap()).unwrap();
    let identity = meta["A"]["identity_id"].as_str().unwrap().to_owned();

    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 4);
    let s = engine
        .block_on(engine.open_network(DashNetwork::Testnet, SessionOptions::default()))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let id = engine
        .block_on(s.import_wallet(
            Zeroizing::new(phrase.trim().as_bytes().to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();

    let called = Instant::now();
    engine.block_on(s.start_spv()).unwrap();
    let took = called.elapsed();
    while s.spv_state().unwrap() != SpvState::Running {
        assert!(
            called.elapsed() < Duration::from_secs(25),
            "SPV did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let spv_after = called.elapsed();
    // Read at once: what the first filter scan starts with.
    let manager = s.manager().unwrap();
    let receival = {
        let wm = manager.wallet_manager_arc();
        let wm = engine.block_on(async move { wm.read_owned().await });
        wm.get_wallet_info(&id.0)
            .unwrap()
            .core_wallet
            .accounts
            .dashpay_receival_accounts
            .len()
    };
    let startup = s.dashpay_startup(&id).unwrap();
    eprintln!(
        "testnet restore: start_spv took {took:?}; SPV running {spv_after:?} after the call; \
         startup {:?}, identity {:?}, pending {}, receival accounts at SPV start {receival}",
        startup.startup, startup.identity, startup.contact_accounts_pending
    );
    assert_eq!(startup.startup, StartupStatus::Ready);
    assert_eq!(startup.identity.as_deref(), Some(identity.as_str()));
    assert_eq!(startup.contact_accounts_pending, 0);
    assert!(receival > 0, "no contact accounts when SPV started");
    assert!(took < Duration::from_millis(100), "{took:?}");
    engine.block_on(engine.shutdown()).unwrap();
}

const PASSPHRASE: &[u8] = b"runtime tests vault passphrase";

/// Listeners that never accept: every DAPI request to them hangs. Several,
/// so a request the DAPI client gives up on one address for (after about
/// 10 s) moves on to the next instead of ending the pass.
fn blackhole() -> Vec<std::net::TcpListener> {
    (0..4)
        .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
        .collect()
}

/// A regtest session with DAPI and the quorum service on `hole`, and a vault
/// encrypted with [`PASSPHRASE`] (left unlocked) or unencrypted.
fn session_on(
    dir: &std::path::Path,
    hole: &[std::net::TcpListener],
    encrypted: bool,
) -> (Engine, Arc<NetworkSession>) {
    let urls = hole
        .iter()
        .map(|l| format!("http://{}", l.local_addr().unwrap()))
        .collect();
    session_at(dir, urls, encrypted)
}

/// As [`session_on`], with DAPI and the quorum service on `urls`.
fn session_at(
    dir: &std::path::Path,
    urls: Vec<String>,
    encrypted: bool,
) -> (Engine, Arc<NetworkSession>) {
    session_with(engine(dir, 4), urls, encrypted)
}

fn session_with(
    engine: Engine,
    urls: Vec<String>,
    encrypted: bool,
) -> (Engine, Arc<NetworkSession>) {
    session_with_timeout(engine, urls, encrypted, None)
}

/// As [`session_on`], with DAPI attempt timeouts disabled: a request to
/// `hole` stays open until the hole is released.
fn session_held(dir: &std::path::Path, hole: &HeldHole) -> (Engine, Arc<NetworkSession>) {
    session_with_timeout(
        engine(dir, 4),
        hole.urls.clone(),
        false,
        Some(Duration::ZERO),
    )
}

/// Four DAPI addresses that accept every connection and never answer.
/// Released, each held connection is shut down and each later one is shut
/// down as it arrives, so a request on it fails at once on every OS: a
/// closed listener's unaccepted connections and a refused connect end at
/// an OS's own pace (#182: Windows outlived the test's wait). Dropped, it
/// releases first, so a test that fails cannot leave a pass waiting.
struct HeldHole {
    urls: Vec<String>,
    held: Arc<Mutex<(bool, Vec<std::net::TcpStream>)>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl HeldHole {
    fn new() -> Self {
        let held = Arc::new(Mutex::new((false, Vec::new())));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut urls = Vec::new();
        let mut threads = Vec::new();
        for _ in 0..4 {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            urls.push(format!("http://{}", listener.local_addr().unwrap()));
            let (held, stop) = (Arc::clone(&held), Arc::clone(&stop));
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let mut held = guard(&held);
                            if held.0 {
                                let _ = stream.shutdown(std::net::Shutdown::Both);
                            } else {
                                held.1.push(stream);
                            }
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            }));
        }
        Self {
            urls,
            held,
            stop,
            threads,
        }
    }

    fn release(&self) {
        let mut held = guard(&self.held);
        held.0 = true;
        for stream in held.1.drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Drop for HeldHole {
    fn drop(&mut self) {
        self.release();
        self.stop.store(true, Ordering::SeqCst);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn session_with_timeout(
    engine: Engine,
    urls: Vec<String>,
    encrypted: bool,
    dapi_request_timeout: Option<Duration>,
) -> (Engine, Arc<NetworkSession>) {
    let s = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                quorum_url: Some(urls[0].clone()),
                dapi_addresses: urls,
                spv_peers: vec!["127.0.0.1:1".into()],
                dapi_request_timeout,
                ..Default::default()
            },
        ))
        .unwrap();
    engine
        .block_on(s.vault_op(move |v| v.create(encrypted.then_some(PASSPHRASE))))
        .unwrap();
    engine.block_on(s.adopt_signing_window_default()).unwrap();
    (engine, s)
}

fn wait_until(what: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn startup(s: &NetworkSession, id: &WalletId) -> StartupStatus {
    s.dashpay_startup(id).unwrap().startup
}

/// Puts an identity (no keys) on file for `id`: its DashPay pass then asks
/// DAPI for the identity's contact requests.
fn give_identity(engine: &Engine, s: &Arc<NetworkSession>, id: WalletId) {
    use dpp::identity::Identity;
    use dpp::identity::v0::IdentityV0;
    let manager = s.manager().unwrap();
    engine.block_on(async move {
        let wallet = manager.get_wallet(&id.0).await.unwrap();
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        let identity = Identity::V0(IdentityV0 {
            id: [7u8; 32].into(),
            public_keys: Default::default(),
            balance: 0,
            revision: 0,
        });
        info.identity_manager
            .add_identity(identity, 0, id.0, wallet.persister())
            .unwrap();
    });
}

/// The Platform loops a session on [`blackhole`] points at it: each pass
/// any of them has in flight at a stop may still be waiting at the deadline.
const BLACKHOLED_LOOPS: [&str; 5] = [
    "identity_sync",
    "dashpay_sync",
    "dpns_sync",
    "platform_address_sync",
    "shielded_sync",
];

/// Whether `stopped` is the stop's refusal naming the loops still in flight
/// at its deadline (`bringup.rs` `stop_platform`): at least one, and only
/// [`BLACKHOLED_LOOPS`]. Which of them are still in flight depends on timing.
pub(super) fn names_only_stuck_loops(stopped: &Result<(), EngineError>) -> bool {
    let Err(EngineError::Sdk(detail)) = stopped else {
        return false;
    };
    let Some(names) = detail.strip_prefix("SPV stopped, but this Platform work did not end: ")
    else {
        return false;
    };
    !names.is_empty() && names.split(", ").all(|n| BLACKHOLED_LOOPS.contains(&n))
}

/// 0.1.x row 66: the stop names whichever loops are still in flight, and on
/// CI that was `dpns_sync` alone, with the DashPay pass already ended.
#[test]
fn the_stop_check_takes_whichever_blackholed_loops_are_stuck() {
    let refused = |names: &str| -> Result<(), EngineError> {
        Err(EngineError::Sdk(format!(
            "SPV stopped, but this Platform work did not end: {names}"
        )))
    };
    for names in [
        "dpns_sync",
        "dashpay_sync",
        "shielded_sync",
        "identity_sync, dpns_sync, platform_address_sync",
    ] {
        assert!(names_only_stuck_loops(&refused(names)), "{names}");
    }
    for names in [
        "",
        "a vault key read",
        "dpns_sync, a vault key read",
        "dpns",
    ] {
        assert!(!names_only_stuck_loops(&refused(names)), "{names:?}");
    }
    assert!(!names_only_stuck_loops(&Ok(())));
    assert!(!names_only_stuck_loops(&Err(EngineError::Sdk(
        "dpns_sync".into()
    ))));
    assert!(!names_only_stuck_loops(&Err(EngineError::Wallet(
        "SPV stopped, but this Platform work did not end: dpns_sync".into()
    ))));
}

/// Review DW-E0-05-r1-gpt M1: a loop pass that outlives the drain deadline
/// makes `stop_spv` fail visibly (SPV is stopped anyway), and the next
/// `start_spv` does not wait for that pass: the drain is retried inside the
/// start task. Before the fix the stop returned `Ok`, and the start waited
/// another full drain budget (10 s).
///
/// The pass and that budget are the same length. A DAPI attempt ends at
/// 10 s (rs-dapi-client `request_settings.rs:9`, applied in
/// `dapi_client.rs:1198`) and `quiesce` waits
/// `COORDINATOR_DRAIN_BUDGET`, also 10 s (rs-platform-wallet
/// `manager/mod.rs:95`, `dashpay_sync.rs:287`). On a loaded runner the
/// attempt finishes as the budget runs out, the stop finds nothing left,
/// and it returns `Ok(())`. This session disables the attempt deadline
/// (`dapi_request_timeout: Some(0)`) and holds the passes' connections
/// until after the stop and the next start, then releases them
/// ([`HeldHole`]).
#[test]
fn a_stop_that_cannot_drain_a_pass_says_so_and_the_next_start_is_immediate() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let hole = HeldHole::new();
    let (engine, s) = session_held(dir.path(), &hole);
    // After the engine, so a panic — the stop, restart, and shutdown
    // bounds below included — drops this first and releases the passes
    // before the engine's drop thread joins them.
    let release = hole;
    let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    give_identity(&engine, &s, id);
    engine.block_on(s.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(10), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    let manager = s.manager().unwrap();
    wait_until("a DashPay pass in flight", Duration::from_secs(10), || {
        manager.dashpay_sync().is_syncing()
    });

    let stopping = Instant::now();
    // `block_on` drives this on the engine's tokio runtime. The outer
    // bound fails the test if a stop stops draining, instead of hanging
    // the job. With no attempt deadline the pass does not end on its own.
    let stopped = engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(60), s.stop_spv()).await })
        .expect("the stop returned within 60 s");
    eprintln!(
        "stop with a stuck pass took {:?}: {stopped:?}",
        stopping.elapsed()
    );
    assert!(names_only_stuck_loops(&stopped), "{stopped:?}");
    assert_eq!(s.spv_state().unwrap(), SpvState::Stopped);

    // Allow scheduler delay, but not a full 10 s coordinator drain. A
    // restart that waits for the held pass hits this bound and drops
    // `release` on the way out, so the test fails instead of hanging.
    engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), s.start_spv()).await })
        .expect("restart returned before the drain budget")
        .unwrap();
    assert!(
        manager.dashpay_sync().is_syncing(),
        "restart returned while the DashPay pass was still in flight"
    );
    assert_ne!(s.spv_state().unwrap(), SpvState::Stopped);
    release.release();
    wait_until("the held passes end", Duration::from_secs(10), || {
        !manager.dashpay_sync().is_syncing()
            && !manager.identity_sync().is_syncing()
            && !manager.dpns_sync().is_syncing()
            && !manager.platform_address_sync().is_syncing()
            && !manager.shielded_sync().is_syncing()
    });
    engine
        .block_on(async { tokio::time::timeout(Duration::from_secs(60), engine.shutdown()).await })
        .expect("the shutdown returned within 60 s")
        .unwrap();
}

/// Reads `spv_state` as each `SpvStateChanged{running: true}` is emitted.
#[derive(Default)]
struct StateAtRunning {
    session: OnceLock<Weak<NetworkSession>>,
    seen: Mutex<Vec<SpvState>>,
}

impl EventSink for StateAtRunning {
    fn emit(&self, event: EngineEvent) {
        if let EngineEvent::SpvStateChanged { running: true, .. } = event
            && let Some(s) = self.session.get().and_then(Weak::upgrade)
        {
            guard(&self.seen).push(s.spv_state().unwrap());
        }
    }
}

#[test]
fn onboarding_sync_starts_at_the_latest_checkpoint_before_the_first_wallet() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    for network in [DashNetwork::Mainnet, DashNetwork::Testnet] {
        let checkpoint = dash_spv::chain::CheckpointManager::for_network(network.core_network())
            .checkpoints()
            .last()
            .unwrap();
        let session = engine
            .block_on(engine.open_network(
                network.clone(),
                SessionOptions {
                    dapi_addresses: vec!["https://127.0.0.1:1".into()],
                    quorum_url: Some("https://127.0.0.1:1".into()),
                    spv_peers: vec!["127.0.0.1:1".into()],
                    no_platform: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        engine.block_on(session.start_spv()).unwrap();
        wait_until("SPV running", Duration::from_secs(10), || {
            session.spv_state().unwrap() == SpvState::Running
        });
        let manager = session.manager().unwrap();
        let snapshot = session.sync_snapshot().unwrap();
        assert_eq!(snapshot.tip_height, Some(checkpoint.height()), "{network}");
        assert!(!snapshot.caught_up);
        assert!(session.wallet_infos().unwrap().is_empty());
        engine
            .block_on(session.vault_op(|vault| vault.create(None)))
            .unwrap();
        let id = engine
            .block_on(session.import_wallet(
                Zeroizing::new(ABANDON_12.to_vec()),
                Zeroizing::new(Vec::new()),
                ImportOptions::default(),
            ))
            .unwrap();
        assert_eq!(
            session.wallet_info(&id).unwrap().birth_height,
            snapshot.tip_height
        );
        assert_eq!(manager.spv().run_session(), 1);
        engine.block_on(session.stop_spv()).unwrap();
    }
    engine.block_on(engine.shutdown()).unwrap();
}

/// #231: a renderer that refreshes on `SpvStateChanged{running: true}` must
/// read `Running`, from the bring-up's start and from `rotate_peers`'
/// restart. Before the fix the supervisor announced the start before
/// marking itself running, so the read was `Starting` and no later event
/// corrected it. The pause holds the supervisor between the two.
#[test]
fn spv_reads_running_when_its_running_event_arrives() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let rec = Arc::new(StateAtRunning::default());
    let (engine, s) = session_with(
        engine_with(dir.path(), 4, Arc::clone(&rec) as Arc<dyn EventSink>),
        vec!["http://127.0.0.1:1".into()],
        false,
    );
    rec.session.set(Arc::downgrade(&s)).unwrap();
    let pause = Arc::new(TestPause::default());
    *guard(&s.platform.pause_before_running) = Some(Arc::clone(&pause));
    engine.block_on(s.start_spv()).unwrap();
    wait_until("the start, held", Duration::from_secs(5), || {
        pause.reached.load(Ordering::SeqCst)
    });
    pause.release.notify_one();
    wait_until("the running event", Duration::from_secs(5), || {
        !guard(&rec.seen).is_empty()
    });
    assert_eq!(*guard(&rec.seen), [SpvState::Running]);

    engine.block_on(s.rotate_peers()).unwrap();
    assert_eq!(*guard(&rec.seen), [SpvState::Running, SpvState::Running]);
    engine.block_on(engine.shutdown()).unwrap();
}

/// E0-04 Q15, ruling (c), DEC-1032: the library re-sends a stored
/// unconfirmed shielded spend only from its coordinator's sync pass
/// (`coordinator.rs:1431`). The library's own loop never runs; the
/// supervisor drives the passes (`shielded_pool::guarded_pass`) while the
/// session is open, and the close seals the coordinator: no pass starts
/// after it, the engine's nor a direct one.
#[test]
fn the_close_ends_the_shielded_passes_that_redrive_spends() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let hole = blackhole();
    let (engine, s) = session_on(dir.path(), &hole, false);
    // The pool's count unread at once: the pass goes on to the silent nodes
    // before the other bring-up calls give up on them.
    *s.platform.notes_count.lock().unwrap() = Some(None);
    let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    give_identity(&engine, &s, id);
    engine.block_on(s.start_spv()).unwrap();
    let manager = s.manager().unwrap();
    // The supervisor's pass, stuck on the silent nodes.
    wait_until("a shielded pass in flight", Duration::from_secs(30), || {
        manager.shielded_sync().is_syncing()
    });
    assert!(
        !manager.shielded_sync().is_running(),
        "the library's loop never runs"
    );

    let network = s.network.clone();
    assert!(engine.block_on(engine.close_network(network)).unwrap());
    assert!(engine.block_on(s.enter()).is_err(), "no engine pass starts");
    assert!(!manager.shielded_sync().is_running());
    let pass = engine.block_on(manager.shielded_sync().sync_now(true));
    assert!(pass.is_empty() && pass.sync_unix_seconds == 0, "{pass:?}");
    engine.block_on(engine.shutdown()).unwrap();
}

/// Writes a `.dwbackup` of `wallets` sealed by `s`'s vault (backup
/// passphrase `bk`), as `r2_compat_offline.rs` does.
fn craft_backup(s: &Arc<NetworkSession>, path: &std::path::Path, wallets: &[WalletId]) {
    let header = serde_json::json!({
        "format": "dwbackup", "format_version": 1, "network": "regtest", "created_at": 1,
        "wallet_ids": wallets.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
        "automatic": false, "app_version": "test",
    });
    let header_line = serde_json::to_vec(&header).unwrap();
    let payload = serde_json::json!({
        "name": "A", "birth_height": 0, "created_at": null, "app_rows": []
    });
    let bundles: Vec<_> = wallets
        .iter()
        .map(|id| {
            s.vault()
                .backup_bundle(
                    &id.0,
                    Some(b"bk"),
                    &serde_json::to_vec(&payload).unwrap(),
                    &header_line,
                )
                .unwrap()
        })
        .collect();
    let mut out = b"DWBACKUP 1\n".to_vec();
    out.extend_from_slice(&header_line);
    out.push(b'\n');
    out.extend(serde_json::to_vec(&serde_json::json!({ "bundles": bundles })).unwrap());
    out.push(b'\n');
    std::fs::write(path, out).unwrap();
}

/// Review DW-E0-05-r1-gpt M4: while SPV runs, a restore that fails on a
/// later bundle starts no bring-up for the wallet it rolls back (one would
/// resolve that wallet's scan key and hold it until its budget ended); a
/// restore that succeeds brings its wallets up once it has committed.
/// Before the fix each bundle's import signalled the bring-up at once.
#[test]
fn a_failed_restore_starts_no_bring_up_for_what_it_rolls_back() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (src_engine, src) = session(&dir.path().join("src"));
    let a = src_engine
        .block_on(src.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    let failing = dir.path().join("failing.dwbackup");
    let good = dir.path().join("good.dwbackup");
    // The second bundle is the same wallet again: `AlreadyExists`.
    craft_backup(&src, &failing, &[a, a]);
    craft_backup(&src, &good, &[a]);

    let hole = blackhole();
    let (engine, s) = session_on(&dir.path().join("dst"), &hole, false);
    engine.block_on(s.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(5), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    let bk = || Some(Zeroizing::new(b"bk".to_vec()));
    let r = engine.block_on(s.restore_backup(failing, bk()));
    assert!(r.is_err(), "{r:?}");
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        s.platform.startup_of(&a).is_none(),
        "a bring-up ran for a rolled-back wallet: {:?}",
        s.platform.startup_of(&a)
    );
    assert!(!guard(&s.platform.tasks).contains_key(&a));

    assert_eq!(
        engine.block_on(s.restore_backup(good, bk())).unwrap(),
        vec![a]
    );
    wait_until(
        "the committed wallet's bring-up",
        Duration::from_secs(5),
        || {
            s.platform
                .startup_of(&a)
                .is_some_and(|st| st.startup == StartupStatus::Starting)
        },
    );
    engine.block_on(engine.shutdown()).unwrap();
    src_engine.block_on(src_engine.shutdown()).unwrap();
}

/// Review DW-E0-05-r1-gpt M5: the vault locks after the bring-up built its
/// keys and before the library call is polled. The stale scan key then
/// answers `Unavailable` at once, so the call and the lock are ready
/// together; the outcome must still be `IdentityUnsettled`, so the next
/// unlock runs discovery again. Before the fix the unbiased select took the
/// call about half the time and recorded `PartialNoIdentity`, and the unlock
/// only drained. Eight rounds make a lucky pass unlikely (1 in 256).
#[test]
fn a_lock_after_the_keys_were_built_leaves_the_identity_unsettled() {
    let _serial = serial();
    for round in 0..8 {
        let dir = dw_testutil::private_tempdir();
        // DAPI refuses at once: the race needs no network wait (the stale
        // scan key answers by itself), and the passes then end quickly.
        let (engine, s) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
        let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
        let pause = Arc::new(TestPause::default());
        *guard(&s.platform.pause_after_keys) = Some(Arc::clone(&pause));
        engine.block_on(s.start_spv()).unwrap();
        wait_until("the keys", Duration::from_secs(5), || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        s.lock_vault_sync().unwrap();
        pause.release.notify_one();
        wait_until("the outcome", Duration::from_secs(5), || {
            startup(&s, &id) != StartupStatus::Starting
        });
        assert_eq!(
            startup(&s, &id),
            StartupStatus::IdentityUnsettled,
            "round {round}"
        );

        engine
            .block_on(s.vault_op(|v| v.unlock(PASSPHRASE, dw_vault::UnlockScope::Full)))
            .unwrap();
        wait_until(
            "discovery again after the unlock",
            Duration::from_secs(5),
            || startup(&s, &id) == StartupStatus::Starting,
        );
        engine.block_on(engine.shutdown()).unwrap();
    }
}

fn set_no_identity(engine: &Engine, s: &Arc<NetworkSession>, id: WalletId, age: Duration) {
    let scope = dw_appdb::local_scope(&id.to_string());
    let at = crate::events::unix_now() - age.as_secs();
    engine
        .block_on(
            s.appdb_op(move |db| db.set_setting(&scope, NO_IDENTITY_KEY, Some(&at.to_string()))),
        )
        .unwrap();
}

/// pasta's ruling (E0-05 r1): a proven absence is trusted for 7 days, then
/// discovery runs again.
#[test]
fn a_proven_absence_expires_after_seven_days() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let id = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    set_no_identity(&engine, &s, id, Duration::from_secs(8 * 24 * 3600));
    engine.block_on(s.start_spv()).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        startup(&s, &id),
        StartupStatus::Starting,
        "an 8-day-old absence skipped discovery"
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// Holds the thread that emits `WalletCreated` while `armed`: a restore
/// stopped right after it registered a wallet, before it committed.
#[derive(Default)]
struct HoldWalletCreated {
    armed: std::sync::atomic::AtomicBool,
    held: std::sync::atomic::AtomicBool,
    release: std::sync::Mutex<bool>,
    wake: std::sync::Condvar,
}

impl EventSink for HoldWalletCreated {
    fn emit(&self, event: EngineEvent) {
        use std::sync::atomic::Ordering::SeqCst;
        if matches!(event, EngineEvent::WalletCreated { .. }) && self.armed.swap(false, SeqCst) {
            self.held.store(true, SeqCst);
            let mut release = self.release.lock().unwrap();
            while !*release {
                release = self.wake.wait(release).unwrap();
            }
            *release = false;
            self.held.store(false, SeqCst);
        }
    }
}

impl HoldWalletCreated {
    fn arm(&self) {
        self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn wait_held(&self) {
        wait_until(
            "the restore to register its wallet",
            Duration::from_secs(10),
            || self.held.load(std::sync::atomic::Ordering::SeqCst),
        );
    }

    fn let_go(&self) {
        *self.release.lock().unwrap() = true;
        self.wake.notify_all();
    }
}

/// Review DW-E0-05-r2-gpt M4: a start that lists the wallets while a
/// restore has registered one but not committed must not admit it; neither
/// may anything else until the restore commits. Deterministic: the restore is
/// held at its first `WalletCreated`, after registration, and SPV is started
/// then. Before the fix that start admitted the wallet (`Starting`), and the
/// restore then failed on its second bundle and rolled the wallet back.
#[test]
fn a_start_during_an_uncommitted_restore_skips_its_wallet() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (src_engine, src) = session(&dir.path().join("src"));
    let a = src_engine
        .block_on(src.create_wallet(12))
        .unwrap()
        .wallet_id;
    let failing = dir.path().join("failing.dwbackup");
    let good = dir.path().join("good.dwbackup");
    craft_backup(&src, &failing, &[a, a]);
    craft_backup(&src, &good, &[a]);

    let hold = Arc::new(HoldWalletCreated::default());
    // DAPI refuses: a restored wallet's discovery keeps retrying through
    // its 20 s budget, and close does not wait on stuck passes.
    let (engine, s) = session_with(
        engine_with(
            &dir.path().join("dst"),
            4,
            Arc::clone(&hold) as Arc<dyn EventSink>,
        ),
        vec!["http://127.0.0.1:1".into()],
        false,
    );
    let engine = Arc::new(engine);
    let restore = |path: std::path::PathBuf| {
        let (engine, s) = (Arc::clone(&engine), Arc::clone(&s));
        std::thread::spawn(move || {
            engine.block_on(s.restore_backup(path, Some(Zeroizing::new(b"bk".to_vec()))))
        })
    };
    // Admitted: a bring-up status recorded for it, or the catch-up mark its
    // first bring-up writes (`note_first_bring_up`). A task alone is not:
    // the contest watch runs one for every wallet of the manager, a held
    // restore's included, and that pass does nothing for a wallet with no
    // catch-up (`contest_watch.rs` `watch_contests`). Counting it failed
    // this test whenever the start's first contest pass was in flight at an
    // assertion (CI 41289102488).
    let admitted = |s: &NetworkSession| {
        s.platform.startup_of(&a).is_some() || engine.block_on(s.has_catch_up(a))
    };

    // A failing restore, held after registering `a`; SPV starts meanwhile.
    hold.arm();
    let restoring = restore(failing);
    hold.wait_held();
    engine.block_on(s.start_spv()).unwrap();
    assert!(
        !admitted(&s),
        "a start admitted an uncommitted restore's wallet: {:?}",
        s.platform.startup_of(&a)
    );
    // Nothing held SPV for it.
    wait_until("SPV running", Duration::from_secs(5), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    assert!(!admitted(&s));
    hold.let_go();
    assert!(restoring.join().unwrap().is_err());
    std::thread::sleep(Duration::from_secs(1));
    assert!(!admitted(&s), "a rolled-back wallet was brought up");

    // The same wallet restored for good: not before the commit, then once.
    hold.arm();
    let restoring = restore(good);
    hold.wait_held();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!admitted(&s), "brought up before the restore committed");
    hold.let_go();
    assert_eq!(restoring.join().unwrap().unwrap(), vec![a]);
    wait_until(
        "the committed wallet's bring-up",
        Duration::from_secs(5),
        || {
            s.platform
                .startup_of(&a)
                .is_some_and(|st| st.startup == StartupStatus::Starting)
        },
    );
    engine.block_on(engine.shutdown()).unwrap();
    src_engine.block_on(src_engine.shutdown()).unwrap();
}

/// One successful restore of a wallet a start refused brings it up once: the
/// readmission when its mark clears and its commit's signal report the same
/// event (review r4 M4-R4).
#[test]
fn a_successful_restore_is_brought_up_once() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (src_engine, src) = session(&dir.path().join("src"));
    let a = src_engine
        .block_on(src.create_wallet(12))
        .unwrap()
        .wallet_id;
    let backup = dir.path().join("a.dwbackup");
    craft_backup(&src, &backup, &[a]);
    let hold = Arc::new(HoldWalletCreated::default());
    hold.arm();
    let (engine, s) = session_with(
        engine_with(
            &dir.path().join("dst"),
            4,
            Arc::clone(&hold) as Arc<dyn EventSink>,
        ),
        vec!["http://127.0.0.1:1".into()],
        true,
    );
    let engine = Arc::new(engine);
    let (e, cloned) = (Arc::clone(&engine), Arc::clone(&s));
    let restoring = std::thread::spawn(move || {
        e.block_on(cloned.restore_backup(backup, Some(Zeroizing::new(b"bk".to_vec()))))
    });
    // The start is refused `a` while the restore marks it.
    hold.wait_held();
    engine.block_on(s.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(5), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    let first = Arc::new(TestPause::default());
    *guard(&s.platform.pause_after_keys) = Some(Arc::clone(&first));
    hold.let_go();
    assert_eq!(restoring.join().unwrap().unwrap(), vec![a]);
    wait_until("the bring-up", Duration::from_secs(5), || {
        first.reached.load(Ordering::SeqCst)
    });

    let second = Arc::new(TestPause::default());
    *guard(&s.platform.pause_after_keys) = Some(Arc::clone(&second));
    // Locking ends the pass early, and signals nothing.
    s.lock_vault_sync().unwrap();
    first.release.notify_one();
    // Queued after every signal of the restore: once it is recorded, they
    // were all handled.
    let sentinel = WalletId([95; 32]);
    s.platform
        .signal(super::runtime::PlatformSignal::WalletAdded(sentinel));
    wait_until(
        "the restore's signals handled",
        Duration::from_secs(10),
        || second.reached.load(Ordering::SeqCst) || s.platform.startup_of(&sentinel).is_some(),
    );
    let twice = second.reached.load(Ordering::SeqCst);
    second.release.notify_one();
    assert!(!twice, "one restore brought its wallet up twice");
    engine.block_on(engine.shutdown()).unwrap();
    src_engine.block_on(src_engine.shutdown()).unwrap();
}

/// Signals for a wallet whose bring-up is running make one follow-up pass,
/// however many arrive (review r4 M4-R4).
#[test]
fn signals_during_a_bring_up_make_one_follow_up() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session_with(
        engine(dir.path(), 4),
        vec!["http://127.0.0.1:1".into()],
        true,
    );
    let a = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    let pause = |s: &NetworkSession| {
        let pause = Arc::new(TestPause::default());
        *guard(&s.platform.pause_after_keys) = Some(Arc::clone(&pause));
        pause
    };
    let first = pause(&s);
    engine.block_on(s.start_spv()).unwrap();
    wait_until("the start's bring-up", Duration::from_secs(5), || {
        first.reached.load(Ordering::SeqCst)
    });
    for _ in 0..2 {
        s.platform
            .signal(super::runtime::PlatformSignal::WalletAdded(a));
    }
    // Locking ends each pass early, and signals nothing.
    s.lock_vault_sync().unwrap();
    let second = pause(&s);
    first.release.notify_one();
    wait_until("the follow-up", Duration::from_secs(10), || {
        second.reached.load(Ordering::SeqCst)
    });
    let third = pause(&s);
    second.release.notify_one();
    let sentinel = WalletId([96; 32]);
    s.platform
        .signal(super::runtime::PlatformSignal::WalletAdded(sentinel));
    wait_until("the signals handled", Duration::from_secs(10), || {
        third.reached.load(Ordering::SeqCst) || s.platform.startup_of(&sentinel).is_some()
    });
    let again = third.reached.load(Ordering::SeqCst);
    third.release.notify_one();
    assert!(!again, "two signals made two follow-up passes");
    engine.block_on(engine.shutdown()).unwrap();
}

/// A refusal racing the last mark's release is never lost, and readmits
/// once (review r4 probe).
#[test]
fn a_refusal_racing_the_last_release_readmits_once() {
    use super::runtime::{PlatformSignal, Supervisor};
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let (cancel, _) = tokio::sync::watch::channel(false);
    let (signals, mut rx) = tokio::sync::mpsc::unbounded_channel();
    *guard(&s.platform.supervisor) = Some(Supervisor {
        cancel,
        signals,
        task: None,
        running: false,
    });
    for n in 0..1000u32 {
        let mut bytes = [0; 32];
        bytes[..4].copy_from_slice(&n.to_le_bytes());
        let id = WalletId(bytes);
        let mark = s.platform.restoring(vec![id]);
        let barrier = std::sync::Barrier::new(2);
        let answer = std::thread::scope(|scope| {
            let t = scope.spawn(|| {
                barrier.wait();
                s.platform.admit(&id, || true)
            });
            barrier.wait();
            drop(mark);
            t.join().unwrap()
        });
        match answer {
            None => assert!(
                matches!(rx.try_recv(), Ok((_, PlatformSignal::Readmit(found))) if found == id)
            ),
            Some(true) => {}
            other => panic!("{other:?}"),
        }
        assert!(rx.try_recv().is_err(), "a readmission too many");
    }
    guard(&s.platform.supervisor).take();
    engine.block_on(engine.shutdown()).unwrap();
}

/// Routes `WalletCreated` of `a` and `b` to their own holds (review r3).
struct HoldTwo {
    a: WalletId,
    b: WalletId,
    a_hold: HoldWalletCreated,
    b_hold: HoldWalletCreated,
}

impl EventSink for HoldTwo {
    fn emit(&self, event: EngineEvent) {
        if let EngineEvent::WalletCreated { wallet_id, .. } = &event {
            if *wallet_id == self.a {
                self.a_hold.emit(event);
            } else if *wallet_id == self.b {
                self.b_hold.emit(event);
            }
        }
    }
}

/// Review DW-E0-05-r3-gpt M4-R3 (its probe
/// `r3_overlapping_restore_loses_committed_wallet_bringup`, with the
/// assertions turned to the fixed behaviour): R1 = [a] commits while `a` is
/// still marked as being restored, so R1's bring-up signal is refused; when
/// the last mark clears, `a` (committed, surviving) must be brought up, and
/// `b` (rolled back) must not. Before the fix `a` stayed without a bring-up
/// until the next start.
///
/// Restores run one at a time since DEC-210 (3b): R2 = [b, a] waits at the
/// wallet lifecycle lock until R1 has committed, then fails on `a` and rolls
/// `b` back. The overlapping mark is still possible (R1's signal is handled
/// after R2 has marked `a`, a matter of timing); a mark the test holds on
/// [b, a] stands in for it.
#[test]
fn overlapping_restores_keep_a_committed_wallets_bring_up() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (src_engine, src) = session(&dir.path().join("src"));
    let a = src_engine
        .block_on(src.create_wallet(12))
        .unwrap()
        .wallet_id;
    let b = src_engine
        .block_on(src.create_wallet(12))
        .unwrap()
        .wallet_id;
    let first = dir.path().join("a.dwbackup");
    let second = dir.path().join("b-a.dwbackup");
    craft_backup(&src, &first, &[a]);
    craft_backup(&src, &second, &[b, a]);
    let hold = Arc::new(HoldTwo {
        a,
        b,
        a_hold: HoldWalletCreated::default(),
        b_hold: HoldWalletCreated::default(),
    });
    hold.a_hold.arm();
    hold.b_hold.arm();
    let (engine, s) = session_with(
        engine_with(
            &dir.path().join("dst"),
            4,
            Arc::clone(&hold) as Arc<dyn EventSink>,
        ),
        vec!["http://127.0.0.1:1".into()],
        false,
    );
    let engine = Arc::new(engine);
    let restore = |path: std::path::PathBuf| {
        let (engine, s) = (Arc::clone(&engine), Arc::clone(&s));
        std::thread::spawn(move || {
            engine.block_on(s.restore_backup(path, Some(Zeroizing::new(b"bk".to_vec()))))
        })
    };
    let r1 = restore(first);
    hold.a_hold.wait_held();
    let r2 = restore(second);
    wait_until("R2 at the lifecycle lock", Duration::from_secs(20), || {
        r2.is_finished() || s.wallet_lifecycle.waiting() == 1
    });
    assert!(!r2.is_finished(), "R2 ran beside R1");
    let marked = s.platform.restoring(vec![b, a]);
    engine.block_on(s.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(5), || {
        s.spv_state().unwrap() == SpvState::Running
    });
    assert!(s.platform.startup_of(&a).is_none());

    hold.a_hold.let_go();
    assert_eq!(r1.join().unwrap().unwrap(), vec![a]);
    // A sentinel queued after R1's signal: once it is recorded, R1's signal
    // was handled, and refused, since `a` is still marked.
    let sentinel = WalletId([93; 32]);
    s.platform
        .signal(super::runtime::PlatformSignal::WalletAdded(sentinel));
    wait_until("R1's signal handled", Duration::from_secs(5), || {
        s.platform.startup_of(&sentinel).is_some()
    });
    assert!(s.platform.startup_of(&a).is_none());

    hold.b_hold.wait_held();
    hold.b_hold.let_go();
    assert!(r2.join().unwrap().is_err());
    assert!(s.platform.startup_of(&a).is_none());
    drop(marked);
    wait_until(
        "the committed wallet's bring-up",
        Duration::from_secs(5),
        || s.platform.startup_of(&a).is_some(),
    );
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        s.platform.startup_of(&b).is_none() && !guard(&s.platform.tasks).contains_key(&b),
        "the rolled-back wallet was brought up"
    );
    engine.block_on(engine.shutdown()).unwrap();
    src_engine.block_on(src_engine.shutdown()).unwrap();
}

/// DP1-04 through the supervisor: right after the loops start, a pass
/// finds the outcome of a contest that resolved while the app was closed;
/// a watch `register_name` starts later re-arms it at once.
#[test]
fn the_supervisor_runs_the_contest_watch() {
    use super::contest_watch::PollWinner;
    use super::contest_watch_tests::{FakePolls, poll};
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let hole = blackhole();
    let (engine, s) = session_on(dir.path(), &hole, false);
    let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    give_identity(&engine, &s, id);
    let me: dpp::prelude::Identifier = [7u8; 32].into();
    let (w, i) = (
        id.to_string(),
        me.to_string(dpp::platform_value::string_encoding::Encoding::Base58),
    );
    let (w2, i2) = (w.clone(), i.clone());
    engine
        .block_on(s.appdb_op(move |db| db.watch_contest(&w2, &i2, "alice", 0)))
        .unwrap();
    // Resolved after this installation's first bring-up: news.
    let later_ms = (crate::events::unix_now() + 3_600) * 1000;
    let net = Arc::new(FakePolls::default());
    net.set(
        "a11ce",
        poll(
            Some(PollWinner::Identity([9u8; 32].into())),
            later_ms,
            &[7, 9],
        ),
    );
    net.set("b0b", poll(Some(PollWinner::Locked), later_ms, &[7]));
    *s.platform.contests.net.lock().unwrap() = Some(Arc::clone(&net));

    engine.block_on(s.start_spv()).unwrap();
    let kinds = || {
        let w = w.clone();
        let rows = engine
            .block_on(s.appdb_op(move |db| db.journal(&w)))
            .unwrap();
        (rows.into_iter())
            .filter(|r| r.kind.starts_with("contest_"))
            .map(|r| (r.kind, r.reference))
            .collect::<Vec<_>>()
    };
    wait_until("the first pass's outcome", Duration::from_secs(60), || {
        !kinds().is_empty()
    });
    assert_eq!(
        kinds(),
        [("contest_lost".to_string(), "alice@0".to_string())]
    );

    let manager = s.manager().unwrap();
    let s2 = Arc::clone(&s);
    engine.block_on(async move {
        let wallet = manager.get_wallet(&id.0).await.unwrap();
        s2.start_watching(&wallet, id, &me, "bob", Some(5)).await;
    });
    wait_until("the re-armed pass", Duration::from_secs(30), || {
        kinds().len() == 2
    });
    assert_eq!(
        kinds()[1],
        ("contest_locked".to_string(), "bob@5".to_string())
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// CI 41289102488 (macOS): a reopen right after a close was refused with
/// `StorageInUse`. The persister's in-process claim goes with its last
/// reference, and the close returned while another was still held
/// (platform-wallet's drop names a drain, a wallet handle or an in-flight
/// read). The close now waits for it, within `PERSISTER_RELEASE`; a holder
/// that never lets go still keeps the database.
#[test]
fn a_close_returns_once_the_wallet_database_is_released() {
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session(dir.path());
    let open = || {
        engine.block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
    };
    let close = || {
        assert!(
            engine
                .block_on(engine.close_network(DashNetwork::Regtest))
                .unwrap()
        )
    };

    // A reference held a moment past the close, as an in-flight read's.
    let held = s.live().unwrap().persister;
    drop(s);
    let reader = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        drop(held);
    });
    close();
    let s = open().expect("the close waited for the database");
    reader.join().unwrap();

    // One held for good: the close returns within its bound, and the
    // database stays in use until it goes.
    let held = s.live().unwrap().persister;
    drop(s);
    let started = Instant::now();
    close();
    assert!(
        started.elapsed() < crate::session::PERSISTER_RELEASE + Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(open(), Err(EngineError::StorageInUse { .. })));
    drop(held);
    open().unwrap();
    engine.block_on(engine.shutdown()).unwrap();
}

/// Row 74: an in-app close (a network switch) locks the vault. A session
/// reference held past the close (a command still finishing) reads locked,
/// and a grant issued before the close is refused.
#[test]
fn a_close_locks_the_vault_of_a_retained_session() {
    let dir = dw_testutil::private_tempdir();
    let (engine, s) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
    assert_eq!(s.vault().status().state, LockState::Unlocked);
    let grant = s
        .vault()
        .authorize(
            dw_vault::GrantPurpose::ChangeCredential,
            None,
            dw_vault::Credential::Passphrase(PASSPHRASE),
        )
        .unwrap();
    s.vault()
        .check_grant(&grant.id, dw_vault::GrantKind::ChangeCredential, None)
        .unwrap();

    assert!(
        engine
            .block_on(engine.close_network(DashNetwork::Regtest))
            .unwrap()
    );
    assert_eq!(s.vault().status().state, LockState::Locked);
    assert!(
        s.vault()
            .check_grant(&grant.id, dw_vault::GrantKind::ChangeCredential, None)
            .is_err()
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// The account build a DashPay sync queues for a new contact of `id`'s
/// identity ([`give_identity`]), stored through the session's store and
/// its tap as the library stores it.
fn queue_contact_account(engine: &Engine, s: &Arc<NetworkSession>, id: WalletId) {
    queue_contact_op(engine, s, id, PendingContactCryptoOp::RegisterReceiving);
}

/// [`queue_contact_account`] with `op` for the contact.
fn queue_contact_op(
    engine: &Engine,
    s: &Arc<NetworkSession>,
    id: WalletId,
    op: PendingContactCryptoOp,
) {
    use platform_wallet::changeset::{
        PendingContactCrypto, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let entry = PendingContactCrypto {
        owner_identity_id: [7u8; 32].into(),
        contact_id: [8u8; 32].into(),
        op,
        enqueued_at_ms: 0,
    };
    let manager = s.manager().unwrap();
    let queued = entry.clone();
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        (info
            .identity_manager
            .managed_identity_mut(&[7u8; 32].into()))
        .unwrap()
        .dashpay_pending_contact_crypto_mut()
        .push(queued);
    });
    let store = s.live().unwrap().store;
    store
        .store(
            id.0,
            PlatformWalletChangeSet {
                pending_contact_crypto_added: vec![entry],
                ..Default::default()
            },
        )
        .unwrap();
}

fn queued_contact_work(engine: &Engine, s: &Arc<NetworkSession>, id: WalletId) -> usize {
    let manager = s.manager().unwrap();
    engine.block_on(async move {
        let wallet = manager.get_wallet(&id.0).await.unwrap();
        wallet
            .identity()
            .dashpay()
            .pending_contact_crypto_count()
            .await
    })
}

/// #84: a contact's account build that a sync queues while the vault is
/// unlocked is drained with no further action; while it is locked it stays
/// queued, and the unlock drains it.
#[test]
fn a_contact_account_queued_while_unlocked_is_built_at_once() {
    let _serial = serial();
    for locked in [false, true] {
        let dir = dw_testutil::private_tempdir();
        let (engine, s) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
        let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
        give_identity(&engine, &s, id);
        engine.block_on(s.start_spv()).unwrap();
        wait_until("the bring-up", Duration::from_secs(30), || {
            !matches!(
                startup(&s, &id),
                StartupStatus::NotRun | StartupStatus::Starting
            )
        });
        if locked {
            s.lock_vault_sync().unwrap();
        }
        queue_contact_account(&engine, &s, id);
        if locked {
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(queued_contact_work(&engine, &s, id), 1, "kept while locked");
            engine
                .block_on(s.vault_op(|v| v.unlock(PASSPHRASE, dw_vault::UnlockScope::Full)))
                .unwrap();
        }
        wait_until("the drain", Duration::from_secs(20), || {
            queued_contact_work(&engine, &s, id) == 0
        });
        engine.block_on(engine.shutdown()).unwrap();
    }
}

fn drains_run(s: &NetworkSession) -> u64 {
    s.platform.contact_drains_run.load(Ordering::SeqCst)
}

#[test]
fn device_cleanup_runs_when_a_session_opens_without_an_enrollment() {
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
    let marker = session
        .vault()
        .dir()
        .join(format!("retire-device-{}", "ab".repeat(32)));
    drop(session);
    engine
        .block_on(engine.close_network(DashNetwork::Regtest))
        .unwrap();
    std::fs::write(&marker, []).unwrap();
    let session = engine
        .block_on(engine.open_network(
            DashNetwork::Regtest,
            SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                ..Default::default()
            },
        ))
        .unwrap();
    assert!(!session.vault().status().quick_unlock_enrolled);
    wait_until("retired credential cleanup", Duration::from_secs(5), || {
        !marker.exists()
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// A Touch ID or Windows Hello unlock runs the discovery a locked startup
/// left unsettled, as a passphrase unlock does, with the vault's scan key:
/// Platform syncs, the fundings held on it (Shield, Top Up, Add to Platform)
/// go ahead, and contact work the locked startup queued drains.
#[test]
fn device_unlock_runs_discovery_again_after_locked_startup() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
    let id = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    give_identity(&engine, &session, id);
    engine
        .block_on(session.vault_op(|vault| device_auth::enroll(vault, PASSPHRASE)))
        .unwrap();
    session.lock_vault_sync().unwrap();
    queue_contact_account(&engine, &session, id);
    engine.block_on(session.start_spv()).unwrap();
    wait_until("locked startup", Duration::from_secs(30), || {
        startup(&session, &id) == StartupStatus::IdentityUnsettled
    });
    engine
        .block_on(session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    wait_until("discovery again", Duration::from_secs(30), || {
        !matches!(
            startup(&session, &id),
            StartupStatus::IdentityUnsettled | StartupStatus::Starting
        )
    });
    assert_ne!(startup(&session, &id), StartupStatus::DiscoveryFailed);
    wait_until("receiving account", Duration::from_secs(20), || {
        queued_contact_work(&engine, &session, id) == 0
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// A passphrase entered over a device session ends the vault's epoch, and
/// with it the keys a bring-up holds: it counts as a lock and an unlock.
#[test]
fn a_passphrase_over_a_device_session_counts_as_a_lock_and_an_unlock() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, session) = session_at(dir.path(), vec!["http://127.0.0.1:1".into()], true);
    engine
        .block_on(session.vault_op(|vault| device_auth::enroll(vault, PASSPHRASE)))
        .unwrap();
    session.lock_vault_sync().unwrap();
    engine
        .block_on(session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    let view = *session.platform.lock.borrow();
    assert!(view.prompt_free);
    engine
        .block_on(session.vault_op(|v| v.unlock(PASSPHRASE, dw_vault::UnlockScope::Full)))
        .unwrap();
    let after = *session.platform.lock.borrow();
    assert!(after.prompt_free);
    assert_eq!(after.locks, view.locks + 1);
    engine.block_on(engine.shutdown()).unwrap();
}

#[test]
fn device_unlock_drains_existing_and_new_contact_work() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, session, id) = started_with_identity(dir.path());
    engine
        .block_on(session.vault_op(|vault| device_auth::enroll(vault, PASSPHRASE)))
        .unwrap();
    session.lock_vault_sync().unwrap();
    queue_contact_account(&engine, &session, id);
    assert_eq!(queued_contact_work(&engine, &session, id), 1);
    engine
        .block_on(session.vault_op(dw_vault::Vault::unlock_device))
        .unwrap();
    wait_until("unlock drain", Duration::from_secs(20), || {
        queued_contact_work(&engine, &session, id) == 0
    });
    let before = drains_run(&session);
    queue_contact_account(&engine, &session, id);
    wait_until("new queued drain", Duration::from_secs(20), || {
        drains_run(&session) > before && queued_contact_work(&engine, &session, id) == 0
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// An unlocked session with SPV started and our identity on file, past
/// its bring-up.
fn started_with_identity(dir: &std::path::Path) -> (Engine, Arc<NetworkSession>, WalletId) {
    let (engine, s) = session_at(dir, vec!["http://127.0.0.1:1".into()], true);
    let id = engine.block_on(s.create_wallet(12)).unwrap().wallet_id;
    give_identity(&engine, &s, id);
    engine.block_on(s.start_spv()).unwrap();
    wait_until("the bring-up", Duration::from_secs(30), || {
        !matches!(
            startup(&s, &id),
            StartupStatus::NotRun | StartupStatus::Starting
        )
    });
    (engine, s, id)
}

/// #84: every sweep stores the queue again for a contact still without its
/// accounts; the changesets that arrive before a requested drain starts
/// make that one drain.
#[test]
fn queued_changesets_before_a_drain_make_one_drain() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, id) = started_with_identity(dir.path());
    std::thread::sleep(Duration::from_millis(500));
    let pause = Arc::new(TestPause::default());
    *guard(&s.platform.pause_contact_drain) = Some(Arc::clone(&pause));
    let before = drains_run(&s);
    queue_contact_account(&engine, &s, id);
    wait_until("the drain job", Duration::from_secs(10), || {
        pause.reached.load(Ordering::SeqCst)
    });
    queue_contact_account(&engine, &s, id);
    queue_contact_account(&engine, &s, id);
    pause.release.notify_one();
    wait_until("the drain", Duration::from_secs(20), || {
        queued_contact_work(&engine, &s, id) == 0
    });
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(drains_run(&s) - before, 1);
    engine.block_on(engine.shutdown()).unwrap();
}

/// The field case (rc.63): a bring-up out of time left the contact accounts
/// to the session, which built them all, and the status still said it had not
/// finished until a restart. It is Ready once they are built and a contact
/// pass completes; until then the last try's failure shows.
#[test]
fn built_contact_accounts_settle_the_bring_up() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, id) = started_with_identity(dir.path());
    let dashpay = s.dashpay(id);
    s.platform
        .set_status(id, StartupStatus::PartialAccountsPending);

    // Platform does not answer the pass.
    queue_contact_account(&engine, &s, id);
    wait_until("the failed pass", Duration::from_secs(40), || {
        dashpay.sync_status().unwrap().contacts_paused
    });
    assert_eq!(queued_contact_work(&engine, &s, id), 0, "built");
    assert_eq!(startup(&s, &id), StartupStatus::PartialAccountsPending);

    // The session asks again by itself, with nothing new queued, but not at
    // once.
    s.platform
        .contact_pass_completes
        .store(true, Ordering::SeqCst);
    let before = drains_run(&s);
    let manager = s.manager().unwrap();
    engine.block_on({
        let s = Arc::clone(&s);
        async move { s.ask_for_contact_pass(&manager).await }
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(drains_run(&s), before);
    s.platform.contact_drains_unlocked();
    let manager = s.manager().unwrap();
    engine.block_on({
        let s = Arc::clone(&s);
        async move { s.ask_for_contact_pass(&manager).await }
    });
    wait_until("the settled bring-up", Duration::from_secs(40), || {
        startup(&s, &id) == StartupStatus::Ready
    });
    assert!(!dashpay.sync_status().unwrap().contacts_paused);

    // Nothing is left to ask for.
    let before = drains_run(&s);
    let manager = s.manager().unwrap();
    engine.block_on({
        let s = Arc::clone(&s);
        async move { s.ask_for_contact_pass(&manager).await }
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(drains_run(&s), before);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A bring-up whose seed check ran out of time settles too, once a drain,
/// which makes that check, built something; and an identity scan still on
/// record as incomplete is what is left to say then, not Ready.
#[test]
fn a_drain_settles_an_unanswered_seed_check_but_no_open_identity_scan() {
    let _serial = serial();
    for scan_open in [false, true] {
        let dir = dw_testutil::private_tempdir();
        let (engine, s, id) = started_with_identity(dir.path());
        s.platform
            .contact_pass_completes
            .store(true, Ordering::SeqCst);
        if scan_open {
            let manager = s.manager().unwrap();
            engine.block_on(async move {
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let info = wm.get_wallet_info_mut(&id.0).unwrap();
                info.identity_manager.record_identity_scan(
                    id.0,
                    platform_wallet::changeset::IdentityScanStateEntry {
                        complete: false,
                        probed_from: 0,
                        probed_through: 1,
                        failed_indices: vec![0],
                        ..Default::default()
                    },
                );
            });
        }
        s.platform
            .set_status(id, StartupStatus::SeedBindingUnverified);
        queue_contact_account(&engine, &s, id);
        let expected = if scan_open {
            StartupStatus::IdentityScanIncomplete
        } else {
            StartupStatus::Ready
        };
        wait_until("the settled bring-up", Duration::from_secs(40), || {
            startup(&s, &id) == expected
        });
        assert_eq!(
            s.dashpay_startup(&id).unwrap().identity_scan_incomplete,
            scan_open
        );
        engine.block_on(engine.shutdown()).unwrap();
    }
}

/// A drain that built something and left something waits out the back-off, as
/// one that built nothing does, but only the latter reads as paused. Nothing
/// drains sooner: not the changeset a sweep stores for a contact still
/// without its accounts, not a sweep, not the session's own ask.
#[test]
fn a_drain_that_left_work_waits_and_reads_as_paused_once_it_builds_nothing() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, id) = started_with_identity(dir.path());
    std::thread::sleep(Duration::from_millis(500));
    // Held, so that both are queued when it starts.
    let pause = Arc::new(TestPause::default());
    *guard(&s.platform.pause_contact_drain) = Some(Arc::clone(&pause));
    let before = drains_run(&s);
    queue_contact_account(&engine, &s, id);
    wait_until("the drain job", Duration::from_secs(10), || {
        pause.reached.load(Ordering::SeqCst)
    });
    // The contact's identity cannot be fetched: this one stays queued.
    let unbuildable = || PendingContactCryptoOp::RegisterExternal {
        encrypted_public_key: vec![1; 96],
        our_decryption_key_index: 0,
        contact_encryption_key_index: 0,
    };
    queue_contact_op(&engine, &s, id, unbuildable());
    pause.release.notify_one();
    wait_until("the drain's end", Duration::from_secs(90), || {
        s.platform.contact_drain_backed_off(&id)
    });
    assert_eq!(queued_contact_work(&engine, &s, id), 1, "one was built");
    let paused = || s.dashpay(id).sync_status().unwrap().contacts_paused;
    assert!(!paused(), "it goes on");
    assert_eq!(CONTACT_DRAIN_BACKOFF, Duration::from_secs(300));
    for _ in 0..2 {
        queue_contact_op(&engine, &s, id, unbuildable());
        s.dashpay_sync_soon().unwrap();
        let manager = s.manager().unwrap();
        engine.block_on({
            let s = Arc::clone(&s);
            async move { s.ask_for_contact_pass(&manager).await }
        });
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(drains_run(&s) - before, 1, "not before the back-off");
    }
    // An unlock drains at once, so the tries count from it.
    let other = WalletId([9; 32]);
    assert!(s.platform.contact_tries_stopped(&other, Some(0)));
    s.platform.contact_drains_unlocked();
    assert!(!s.platform.contact_tries_stopped(&other, Some(0)));
    queue_contact_op(&engine, &s, id, unbuildable());
    wait_until(
        "a drain that builds nothing",
        Duration::from_secs(90),
        paused,
    );
    engine.block_on(engine.shutdown()).unwrap();
}

/// Unlocked after a long time locked, the session tries the contacts at once.
/// It must not read as if the tries had stopped, also while the supervisor is
/// still at something else: for a seed not checked in time that sends the
/// user to a restart.
#[test]
fn an_unlock_counts_as_a_try_at_the_contacts() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, id) = started_with_identity(dir.path());
    // Holds the supervisor in the job this asks for.
    let busy = Arc::new(TestPause::default());
    *guard(&s.platform.pause_contact_drain) = Some(Arc::clone(&busy));
    s.lock_vault_sync().unwrap();
    queue_contact_account(&engine, &s, id);
    wait_until("the busy supervisor", Duration::from_secs(30), || {
        busy.reached.load(Ordering::SeqCst)
    });
    if let Some(entry) = s.platform.write_startup().get_mut(&id) {
        entry.startup = StartupStatus::PartialAccountsPending;
        entry.contact_accounts_pending = 1;
        entry.finished_at = Some(crate::events::unix_now() - 3_600);
    }
    // An earlier try that got nowhere.
    s.platform.contact_pass_ended(id, false);
    let paused = || s.dashpay(id).sync_status().unwrap().contacts_paused;
    assert!(paused(), "locked for an hour");

    engine
        .block_on(s.vault_op(|v| v.unlock(PASSPHRASE, dw_vault::UnlockScope::Full)))
        .unwrap();
    assert!(!paused(), "the unlock tries them");
    busy.release.notify_one();
    wait_until("the account", Duration::from_secs(30), || {
        queued_contact_work(&engine, &s, id) == 0
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// #84: a drain that leaves the work queued is not run again for the next
/// sweep's changeset within the back-off; an unlock drains it, and after
/// the unlock a changeset asks for a drain again.
#[test]
fn a_failed_drain_waits_for_the_back_off_or_an_unlock() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let (engine, s, id) = started_with_identity(dir.path());
    std::thread::sleep(Duration::from_millis(500));
    // The contact's identity cannot be fetched: the build stays queued.
    let failing = || PendingContactCryptoOp::RegisterExternal {
        encrypted_public_key: vec![1; 96],
        our_decryption_key_index: 0,
        contact_encryption_key_index: 0,
    };
    let before = drains_run(&s);
    queue_contact_op(&engine, &s, id, failing());
    wait_until("the first drain", Duration::from_secs(30), || {
        drains_run(&s) > before
    });
    wait_until("the first drain's end", Duration::from_secs(60), || {
        s.platform.contact_drain_backed_off(&id)
    });
    assert_eq!(queued_contact_work(&engine, &s, id), 1, "left queued");
    let failed = drains_run(&s);

    queue_contact_op(&engine, &s, id, failing());
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(drains_run(&s), failed, "not again within the back-off");

    s.lock_vault_sync().unwrap();
    engine
        .block_on(s.vault_op(|v| v.unlock(PASSPHRASE, dw_vault::UnlockScope::Full)))
        .unwrap();
    wait_until("the unlock's drain", Duration::from_secs(30), || {
        drains_run(&s) > failed
    });
    std::thread::sleep(Duration::from_secs(1));
    let unlocked = drains_run(&s);
    queue_contact_op(&engine, &s, id, failing());
    wait_until("a drain after the unlock", Duration::from_secs(30), || {
        drains_run(&s) > unlocked
    });
    engine.block_on(engine.shutdown()).unwrap();
}

/// Platform's answers about identity `indexes` of [`ABANDON_12`], to each key an
/// index is looked up by: an identity at 0, none elsewhere.
async fn answer_identity_indexes(sdk: &mut dash_sdk::Sdk, indexes: impl Iterator<Item = u32>) {
    use dash_sdk::platform::identity_keys::{hash_only_master_key_hashes, master_key_hashes};
    use dash_sdk::platform::types::identity::{NonUniquePublicKeyHashQuery, PublicKeyHash};
    use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
    use dpp::identity::{Identity, KeyType, Purpose, SecurityLevel, v0::IdentityV0};
    use key_wallet::bip32::KeyDerivationType;
    use key_wallet::bip32::{ChildIndex, DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let network = dashcore::Network::Regtest;
    let phrase = std::str::from_utf8(ABANDON_12).unwrap();
    let seed = key_wallet::Mnemonic::from_phrase(phrase)
        .unwrap()
        .to_seed("");
    let path = DerivationPath::identity_authentication_path(
        network,
        KeyDerivationType::ECDSA,
        ChildIndex::ZERO,
        ChildIndex::ZERO,
    );
    let master = ExtendedPrivKey::new_master(network, &seed[..]).unwrap();
    let key = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap()).public_key;
    let key = IdentityPublicKeyV0 {
        id: 0,
        purpose: Purpose::AUTHENTICATION,
        security_level: SecurityLevel::MASTER,
        contract_bounds: None,
        key_type: KeyType::ECDSA_SECP256K1,
        read_only: false,
        data: key.to_compressed().to_vec().into(),
        disabled_at: None,
    };
    let registered = Identity::V0(IdentityV0 {
        id: [7; 32].into(),
        public_keys: [(0, key.into())].into(),
        balance: 1_000_000,
        revision: 0,
    });
    for index in indexes {
        for asked in master_key_hashes(&seed, network, index).unwrap() {
            let found = index == 0 && asked.key_type == KeyType::ECDSA_SECP256K1;
            let identity = found.then(|| registered.clone());
            (sdk.mock()
                .expect_fetch(PublicKeyHash(asked.hash), identity)
                .await)
                .unwrap();
        }
        if index == 0 {
            continue;
        }
        for asked in hash_only_master_key_hashes(&seed, network, index).unwrap() {
            let query = NonUniquePublicKeyHashQuery {
                key_hash: asked.hash,
                after: None,
            };
            (sdk.mock().expect_fetch(query, None::<Identity>).await).unwrap();
        }
    }
}

/// The search before a registration goes 20 empty indexes far, and one read
/// there got no answer. A bring-up asks about that index again, though its own
/// search ends far below it: answered, the scan is on record as complete.
/// Left open, it would hold the wallet's fundings at every start
/// ([`StartupStatus::IdentityScanIncomplete`]).
#[test]
fn a_bring_up_asks_again_about_an_index_a_wider_search_left_open() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 4);
    let mut sdk = dash_sdk::Sdk::new_mock();
    engine.block_on(answer_identity_indexes(
        &mut sdk,
        (0..60).filter(|index| *index != 17),
    ));
    let options = SessionOptions {
        spv_peers: vec!["127.0.0.1:1".into()],
        sdk: Some(sdk.clone()),
        ..Default::default()
    };
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let id = engine
        .block_on(s.import_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    let open = || {
        let manager = s.manager().unwrap();
        engine.block_on(async move {
            let wallet = manager.get_wallet(&id.0).await.unwrap();
            let info = crate::wallet_read::info_of(&wallet).await.unwrap();
            let state = info.identity_manager.identity_scan_state(&id.0).unwrap();
            state.failed_indices.clone()
        })
    };
    let bring_up = || {
        engine.block_on(s.start_spv()).unwrap();
        wait_until("the bring-up", Duration::from_secs(40), || {
            !matches!(
                startup(&s, &id),
                StartupStatus::NotRun | StartupStatus::Starting
            )
        });
        let incomplete = s.dashpay_startup(&id).unwrap().identity_scan_incomplete;
        engine.block_on(s.stop_spv()).unwrap();
        incomplete
    };

    let searched = engine.block_on(s.search_identities_of(id, 20));
    assert_eq!(searched, Err(super::errors::PlatformError::Unavailable));
    let manager = s.manager().unwrap();
    let stored = engine.block_on(super::recovery::wallet_identities(&manager, id));
    assert_eq!((stored.len(), open()), (1, vec![17]));

    assert!(bring_up());
    assert_eq!(open(), [17], "still no answer");

    engine.block_on(answer_identity_indexes(&mut sdk, 17..18));
    assert!(!bring_up(), "asked again and answered");
    assert!(open().is_empty());
}

/// A phrase generated here got its identity in another app: the start finds
/// it as for any import (#3242), also in a later start than the first, which
/// had no answer.
#[test]
fn a_generated_wallets_identity_from_another_app_is_found() {
    let _serial = serial();
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 4);
    let mut sdk = dash_sdk::Sdk::new_mock();
    let options = SessionOptions {
        spv_peers: vec!["127.0.0.1:1".into()],
        sdk: Some(sdk.clone()),
        ..Default::default()
    };
    let s = engine
        .block_on(engine.open_network(DashNetwork::Regtest, options))
        .unwrap();
    engine.block_on(s.vault_op(|v| v.create(None))).unwrap();
    let id = engine
        .block_on(s.import_generated_wallet(
            Zeroizing::new(ABANDON_12.to_vec()),
            Zeroizing::new(Vec::new()),
            ImportOptions::default(),
        ))
        .unwrap();
    assert!(marker(&engine, &s, id, GENERATED_HERE_KEY));
    let bring_up = || {
        engine.block_on(s.start_spv()).unwrap();
        wait_until("the bring-up", Duration::from_secs(40), || {
            !matches!(
                startup(&s, &id),
                StartupStatus::NotRun | StartupStatus::Starting
            )
        });
        engine.block_on(s.stop_spv()).unwrap();
        s.dashpay_startup(&id).unwrap()
    };
    let unanswered = bring_up();
    assert_eq!(unanswered.identity, None);
    assert_ne!(unanswered.startup, StartupStatus::NoIdentity);

    engine.block_on(answer_identity_indexes(&mut sdk, 0..60));
    let found = dpp::prelude::Identifier::new([7; 32])
        .to_string(dpp::platform_value::string_encoding::Encoding::Base58);
    assert_eq!(bring_up().identity, Some(found));
    engine.block_on(engine.shutdown()).unwrap();
}

fn offline_testnet(engine: &Engine) -> Arc<NetworkSession> {
    let options = SessionOptions {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    };
    engine
        .block_on(engine.open_network(DashNetwork::Testnet, options))
        .unwrap()
}

/// A start that failed is tried again by itself, and no more once SPV was
/// stopped.
#[test]
fn a_failed_spv_start_is_tried_again_until_spv_is_stopped() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    let running = || session.spv_state().unwrap() == SpvState::Running;
    // A file where its folder goes: SPV cannot start, and the call says so.
    let spv = session.data_dir().join(crate::session::SPV_DIR);
    std::fs::write(&spv, b"").unwrap();
    engine.block_on(session.start_spv()).unwrap_err();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!running());
    // A run that failed as it began stays unjoined: no start is taken until a stop.
    let manager = session.manager().unwrap();
    engine.block_on({
        let spv = manager.spv_arc();
        async move { spv.spawn_run_loop() }
    });
    std::fs::remove_file(&spv).unwrap();
    wait_until("SPV started again", Duration::from_secs(20), running);

    engine.block_on(session.stop_spv()).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(session.spv_state().unwrap(), SpvState::Stopped);
    drop(manager);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A close ends the wish before it waits for anything: a start that failed is
/// not tried again meanwhile.
#[test]
fn a_failed_spv_start_is_not_tried_again_while_the_session_closes() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    let spv = session.data_dir().join(crate::session::SPV_DIR);
    std::fs::write(&spv, b"").unwrap();
    engine.block_on(session.start_spv()).unwrap_err();
    assert!(session.spv_is_wanted());
    let op = engine.block_on(session.enter()).unwrap();
    let close = session.rt.spawn({
        let session = Arc::clone(&session);
        async move { session.close().await }
    });
    wait_until("the wish to end", Duration::from_secs(20), || {
        !session.spv_is_wanted()
    });
    assert!(!close.is_finished(), "it waits for an operation");
    drop(op);
    engine.block_on(close).unwrap();
    engine.block_on(engine.shutdown()).unwrap();
}

/// A close that begins just as the watch is about to start SPV again lets go of
/// the wallet store at once: the network opens again right after it.
#[test]
fn a_close_lets_go_of_the_store_while_spv_is_about_to_start_again() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    let spv = session.data_dir().join(crate::session::SPV_DIR);
    std::fs::write(&spv, b"").unwrap();
    engine.block_on(session.start_spv()).unwrap_err();
    let pause = Arc::<crate::coins::TestPause>::default();
    *guard(&session.pause_revive) = Some(Arc::clone(&pause));
    wait_until("the watch", Duration::from_secs(20), || {
        pause.reached.load(Ordering::SeqCst)
    });
    let store = Arc::downgrade(&session.live().unwrap().persister);
    let closed = engine.block_on(engine.close_network(DashNetwork::Testnet));
    assert!(closed.unwrap());
    assert_eq!(store.strong_count(), 0);
    drop(offline_testnet(&engine));
    pause.release.notify_one();
    engine.block_on(engine.shutdown()).unwrap();
}

/// A sync that is off for Wi-Fi stays off: what starts a failed one again must
/// not use mobile data. Let go, it is started again by who held it, and kept
/// going as before.
#[test]
fn a_sync_on_hold_is_not_started_again() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    let running = || session.spv_state().unwrap() == SpvState::Running;
    engine.block_on(session.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(10), running);
    assert!(!engine.block_on(session.hold_sync(|| true)).unwrap());
    assert!(running(), "something was on its way");
    assert!(engine.block_on(session.hold_sync(|| false)).unwrap());
    // Longer than its first pauses, with a client left or without one.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(session.spv_state().unwrap(), SpvState::Stopped);

    session.set_sync_on_hold(false);
    engine.block_on(session.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(10), running);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    session.spv_ended.store(true, Ordering::SeqCst);
    wait_until("another run", Duration::from_secs(20), || {
        manager.spv().run_session() > run
    });
    session.spv_ended.store(false, Ordering::SeqCst);
    drop(manager);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A start that failed is off already when its host begins to wait for Wi-Fi,
/// so nothing is stopped then. It is not tried again before the host lets go,
/// but for a payment between its two steps.
#[test]
fn a_failed_start_is_not_tried_again_while_the_sync_is_on_hold() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    let running = || session.spv_state().unwrap() == SpvState::Running;
    let spv = session.data_dir().join(crate::session::SPV_DIR);
    std::fs::write(&spv, b"").unwrap();
    engine.block_on(session.start_spv()).unwrap_err();
    session.set_sync_on_hold(true);
    std::fs::remove_file(&spv).unwrap();
    // One that began before the hold may still end.
    std::thread::sleep(Duration::from_millis(100));
    let tried = session.spv_revived.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(session.spv_revived.load(Ordering::SeqCst), tried);
    assert!(!running(), "no mobile data");

    let sending = session.payment_broadcasts();
    wait_until("SPV for a payment", Duration::from_secs(20), running);
    drop(sending);
    assert!(engine.block_on(session.hold_sync(|| false)).unwrap());
    assert!(!running());
    session.set_sync_on_hold(false);
    engine.block_on(session.start_spv()).unwrap();
    wait_until("SPV after the hold", Duration::from_secs(20), running);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A sync loop that ended by itself leaves its client behind: SPV is
/// restarted, though it reads as started.
#[test]
fn an_ended_sync_loop_is_restarted() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    engine.block_on(session.start_spv()).unwrap();
    wait_until("SPV running", Duration::from_secs(10), || {
        session.spv_state().unwrap() == SpvState::Running
    });
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    // As dash-spv reports it: nothing syncs, though the client is there.
    session.hub.tracker().set_failed();
    session.spv_ended.store(true, Ordering::SeqCst);
    assert!(!session.sync_snapshot().unwrap().running);
    assert_eq!(session.spv_state().unwrap(), SpvState::Running);
    wait_until("another run", Duration::from_secs(20), || {
        manager.spv().run_session() > run
    });
    session.spv_ended.store(false, Ordering::SeqCst);
    wait_until("SPV running", Duration::from_secs(10), || {
        manager.spv().is_running() && session.spv_state().unwrap() == SpvState::Running
    });
    assert!(session.sync_snapshot().unwrap().running, "it syncs again");
    drop(manager);
    engine.block_on(engine.shutdown()).unwrap();
}

/// A new start of the sync goes on with the count, and nothing counts while a
/// phone's app is off the screen.
#[test]
fn a_standstill_is_counted_on_through_a_start_but_not_off_the_screen() {
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), 2);
    let session = offline_testnet(&engine);
    // One time that only goes on. The session looks as well, at its own: here every
    // look is under one lock, after one that ends what was before.
    let mut now = crate::standstill::Now::read();
    let waits_for = Some(crate::standstill::WaitsFor::Filters);
    let mut still_for = |secs: u64| {
        let mut tracker = session.hub.tracker();
        let clock = tracker.standstill();
        clock.look(now, waits_for, true);
        clock.heard_of_headers();
        for _ in 0..secs {
            now.steady += Duration::from_secs(1);
            now.wall += Duration::from_secs(1);
            clock.look(now, waits_for, true);
        }
        clock.is_stuck()
    };
    let on_screen = |window_visible| {
        let cadence = crate::PlatformCadence {
            window_visible,
            ..Default::default()
        };
        session.set_platform_cadence(cadence).unwrap();
    };
    // Once it runs, it has reported its heights.
    let runs_and_stops = || {
        engine.block_on(session.start_spv()).unwrap();
        wait_until("SPV running", Duration::from_secs(30), || {
            session.spv_state().unwrap() == SpvState::Running
        });
        engine.block_on(session.stop_spv()).unwrap();
    };
    runs_and_stops();
    assert!(!still_for(400));
    runs_and_stops();
    on_screen(false);
    assert!(!still_for(1_000), "off the screen");
    on_screen(true);
    assert!(!still_for(190));
    assert!(still_for(20));
    engine.block_on(engine.shutdown()).unwrap();
}
