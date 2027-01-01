//! Process-wide app state, managed by Tauri, and the handle tables that let
//! engine objects (a `TxDraft`, its `PreparedTx`s) outlive one command.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use dw_engine::governance::Governance;
use dw_engine::masternodes::Masternodes;
use dw_engine::platform::DashPay;
use dw_engine::{
    DashNetwork, Engine, EngineConfig, EngineError, NetworkSession, PreparedTx, TxDraft, WalletId,
};
use dw_vault::VaultConfig;
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::{Mutex, Notify};

use crate::bridge::{EventMemory, TauriSink};
use crate::dto::ThemeName;
use crate::error::{AppCode, AppError, EngineCode};
use crate::instance::InstanceLock;
use crate::launch::LaunchOptions;
use crate::shell::Shell;
use crate::sync_owner::{self, SyncOwner};

/// Debug builds only: milliseconds [`AppState::shutdown_engine`] waits
/// before it shuts the engine down, to stand in for a slow shutdown when
/// quitting and relaunching is checked by hand (issue 399).
#[cfg(debug_assertions)]
pub const DEBUG_QUIT_DELAY: &str = "DW_DEBUG_QUIT_DELAY_MS";

/// How long a quit waits for the engine to close: the library's shutdown budgets together (about 86 s),
/// and more than a lease's drain (H = 10 s) and a payment's wait for the network's echo (65 s), so a
/// payment going out at the quit still gets its note. The engine's own waits (a Shielded pass, an
/// operation in flight) have no limit; what runs longer ends as a crash would end it (E0-04 §8.5).
pub const QUIT_LIMIT: Duration = Duration::from_secs(90);
/// The same while a start hangs in dash-spv (`NetworkSession::start_hangs`) and nothing is on its way. A
/// close waits for that start before anything else and nothing ends it, so none of its steps would begin.
/// The user was told to open the app again, and that launch waits `InstanceLock::LAUNCH_WAIT` for the folder.
pub const HUNG_QUIT_LIMIT: Duration = Duration::from_secs(2);

#[cfg(test)]
thread_local! {
    static ENGINE_START_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
}

/// The next `setup` runs this on the engine thread before `Engine::new`,
/// so a test can hold the build across `run_iteration`.
#[cfg(test)]
pub(crate) fn set_engine_start_hook(hook: impl FnOnce() + Send + 'static) {
    ENGINE_START_HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

#[cfg(test)]
pub(crate) fn take_engine_start_hook() -> Option<Box<dyn FnOnce() + Send>> {
    ENGINE_START_HOOK.with(|slot| slot.borrow_mut().take())
}

#[cfg(test)]
thread_local! {
    static UPDATES_SEAM: std::cell::RefCell<Option<crate::updates::Updates>> =
        const { std::cell::RefCell::new(None) };
}

/// The next `AppState` on this thread uses `updates` instead of the app's.
#[cfg(test)]
pub(crate) fn set_updates(updates: crate::updates::Updates) {
    UPDATES_SEAM.with(|slot| *slot.borrow_mut() = Some(updates));
}

fn updates_for<R: Runtime>(app: &AppHandle<R>) -> crate::updates::Updates {
    #[cfg(test)]
    if let Some(updates) = UPDATES_SEAM.with(|slot| slot.borrow_mut().take()) {
        return updates;
    }
    crate::updates::Updates::for_app(app)
}

/// Builds the engine. Called again when a build failed and the user retries:
/// the splash's Retry must not repeat a consumed closure.
type EngineBuild = std::sync::Arc<dyn Fn() -> Result<Engine, AppError> + Send + Sync>;

/// Written in a data root this build found with no network's data and no
/// network choice: a network folder there later is no earlier build's data
/// (which saved no choice for the network it opened unasked), so a first
/// run left unfinished still asks (#1867).
pub(crate) const NETWORK_ASKED_MARKER: &str = "network-asked";

pub struct AppState {
    pub launch: LaunchOptions,
    /// Taken at the top of `main`, for the cold-start measurement (U5).
    pub started: Instant,
    /// The engine. Empty until [`AppState::new`] or [`AppState::start_engine`]
    /// finishes building it; commands wait, except a status read, which
    /// reports starting.
    pub engine: EngineHandle,
    engine_build: EngineBuild,
    /// The data root (`--datadir` or the platform default), where
    /// `settings.json` lives (U-04 D2).
    pub data_root: PathBuf,
    /// A network's data was there at launch: an earlier start opened one,
    /// on a build that saved no choice for a network opened unasked.
    pub(crate) earlier_network_data: bool,
    pub(crate) gift_cards: crate::api::gift_cards::GiftCards,
    pub(crate) dex: crate::api::dex::Dex,
    pub(crate) bip70: crate::api::bip70::Bip70State,
    pub(crate) walletconnect: Arc<crate::api::walletconnect::WalletConnectHost>,
    /// Gives the main window an appearance (`None`: the system's).
    pub apply_theme: Box<dyn Fn(Option<ThemeName>) + Send + Sync>,
    /// Titles the main window.
    set_title: Box<dyn Fn(&str) + Send + Sync>,
    /// The network the window shows: the launch network until
    /// `switch_network` opens another. `open_network(null)` opens it, and
    /// `launch_info` reports it to a renderer that boots again.
    window_network: StdMutex<DashNetwork>,
    /// Whether the window's network syncs, decided in one place.
    pub(crate) sync: Arc<SyncOwner>,
    /// Broadcasts handed to the engine that have not returned
    /// ([`AppState::broadcasting`]): a network switch refuses meanwhile.
    /// Taken, once the session is found, by `draft_broadcast`,
    /// `broadcast_psbt`, `move_mixed_coins`, `consolidate_mixed_coins`,
    /// `resend_mixed_coins`, `resend_transaction`,
    /// `governance_submit_proposal` and `platform_send`. `shielded_send`
    /// takes none: a shielded spend in flight already refuses the close
    /// (`shielded_spend_unresolved`).
    broadcasts: Arc<AtomicUsize>,
    /// Tests: every broadcast guard taken.
    #[cfg(test)]
    pub(crate) broadcasts_taken: AtomicUsize,
    /// The network the window shows (D-row "one active session"). Session
    /// commands act on it; `open_network` and `close_network` change it.
    session: Mutex<Option<Arc<NetworkSession>>>,
    /// `session` as of its last change, read without waiting for a command
    /// that holds the slot ([`Self::session_for_lock`]).
    session_seen: StdMutex<Option<Arc<NetworkSession>>>,
    /// Tests: commands pass the lock gate (`locked`).
    #[cfg(test)]
    pub(crate) lock_gate_off: std::sync::atomic::AtomicBool,
    /// Tests: a quit's limit, and how long the engine's close hangs.
    #[cfg(test)]
    pub(crate) quit_for_test: StdMutex<Option<(Duration, Duration)>>,
    /// How long a quit's lock waits for a vault write under way.
    #[cfg(test)]
    pub(crate) quit_lock_waits: StdMutex<Duration>,
    /// Recovery redirects that committed before their restart preference.
    pub(crate) recovery_choice_pending: Mutex<HashMap<DashNetwork, PathBuf>>,
    /// Ends the app ([`crate::shell::end`]); `selftest_report` and `quit_app`
    /// call it.
    exit: Box<dyn Fn(i32) + Send + Sync>,
    /// Ends the app and starts it again ([`crate::shell::restart`]);
    /// `restart_app` calls it.
    restart: Box<dyn Fn() + Send + Sync>,
    /// The drafts and prepared transactions of the active session.
    pub sends: SendHandles,
    /// What an overflow cannot lose: the recent notices (`recentNotices`)
    /// and each network's last lock report (`lastLockReport`).
    pub memory: Arc<EventMemory>,
    /// Orders "require authentication for every payment" against the
    /// grants issued under it (`api::vault`, D11).
    pub payment_policy: Arc<PaymentPolicy>,
    /// Usernames as an approval prompt may say them.
    pub(crate) proved_names: crate::payment_words::ProvedNames,
    /// The OS secure store of device-protected wallets (phones; none on the
    /// desktop) and the lock that keeps its prompts one at a time.
    pub device: crate::device_unlock::DeviceUnlock,
    /// Deep links and the native menus' state (U-01). The same `Arc` is
    /// Tauri-managed, for the callbacks that run before this state exists.
    pub shell: Arc<Shell>,
    /// Dialog-chosen open paths and listed backup paths for this session.
    pub(crate) chosen_files: crate::api::files::ChosenFiles,
    /// Updates (PK-03): unavailable unless the build, the install and the
    /// user allow them.
    pub updates: crate::updates::Updates,
    /// The data root's instance lock, when `run` did not take it already
    /// (it does, before any window exists, and keeps it Tauri-managed; the
    /// mock-runtime builders do not). Declared after `engine`, so it is
    /// released after the engine is dropped.
    _instance: Option<InstanceLock>,
    /// Test seam: a payment `authorize` passes it between reading the
    /// setting and issuing the grant.
    #[cfg(test)]
    pub(crate) payment_seam: StdMutex<Option<Arc<Seam>>>,
    /// Test seam: a payment `authorize` passes it just before it takes
    /// [`PaymentPolicy::gate`].
    #[cfg(test)]
    pub(crate) payment_gate_seam: StdMutex<Option<Arc<Seam>>>,
    /// Test seam: `setPaymentAuthentication` passes it at this point,
    /// holding [`PaymentPolicy::gate`].
    #[cfg(test)]
    pub(crate) payment_set_pause: StdMutex<Option<(SetPause, Arc<Seam>)>>,
    /// Test seam: `authorizePlatformSend` passes it between issuing the
    /// grant (its id kept in `send_grant_issued`) and binding it.
    #[cfg(test)]
    pub(crate) send_bind_seam: StdMutex<Option<Arc<Seam>>>,
    #[cfg(test)]
    pub(crate) send_grant_issued: StdMutex<Option<String>>,
    /// Test seam: a payment `authorize` runs it on the vault after the
    /// payment check and before the grant is issued.
    #[cfg(test)]
    pub(crate) before_payment_issue: StdMutex<Option<BeforePaymentIssue>>,
    /// Test seam: the endpoints `switch_network` and `open_network(null)`
    /// open the window network with, instead of the launch's (tests reach
    /// no public DAPI or quorum service).
    #[cfg(test)]
    pub(crate) test_endpoints: StdMutex<Option<crate::api::network::SessionSettings>>,
    /// Test seam: `switch_network` and `finish_without_platform` run it
    /// after a failed open, before they reopen the network they left.
    #[cfg(test)]
    pub(crate) before_rollback: StdMutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Test seam: `finish_without_platform` runs it after the close, before
    /// it opens the network without Platform.
    #[cfg(test)]
    pub(crate) before_platform_off_open: StdMutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Test seam: the networks the window started SPV on, in order.
    #[cfg(test)]
    pub(crate) spv_started: StdMutex<Vec<dw_engine::DashNetwork>>,
}

/// The single source of "require authentication for every payment" for
/// the grants issued under it (Sol r3 F1b). The setter holds `gate` across
/// advancing `generation` and then writing the setting; `authorize` holds it
/// across reading both, so no read sees the new value with the old
/// generation. Once the grant is issued, `authorize` compares `generation`
/// again: any write that may be readable by then has advanced it, so a
/// grant issued once "on" is readable was not judged under "off".
#[derive(Default)]
pub struct PaymentPolicy {
    pub gate: Mutex<()>,
    pub generation: AtomicU64,
}

/// A point the code under test passes and a test can watch: it reports
/// each arrival and, if it pauses, waits until the test resumes it. When
/// the test's [`SeamHandle`] is dropped (a failing test unwinds), a waiting
/// pass goes on, so a failure never leaves a thread parked.
///
/// A pause awaits; it never blocks its thread. The commands that pass a
/// seam run on Tauri's global runtime, which has one worker per core and is
/// shared by every test in the process. A blocking pause held a worker for
/// as long as the test kept it paused: three tests paused at once took all
/// three workers of a macOS runner, and the commands they waited for never
/// ran (main CI 38608334643, `authorize_waits_for_a_policy_write_in_progress`
/// timed out at its gate seam; with `TOKIO_WORKER_THREADS=1` it hung alone).
#[cfg(test)]
pub(crate) struct Seam {
    arrived: std::sync::mpsc::Sender<()>,
    resume: Option<Mutex<tokio::sync::mpsc::UnboundedReceiver<()>>>,
}

/// The test's side of a [`Seam`].
#[cfg(test)]
pub(crate) struct SeamHandle {
    arrived: std::sync::mpsc::Receiver<()>,
    resume: Option<tokio::sync::mpsc::UnboundedSender<()>>,
}

#[cfg(test)]
impl Seam {
    pub(crate) fn new(pauses: bool) -> (Arc<Seam>, SeamHandle) {
        let (arrived_tx, arrived) = std::sync::mpsc::channel();
        let (resume, resume_rx) = if pauses {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            (Some(tx), Some(Mutex::new(rx)))
        } else {
            (None, None)
        };
        (
            Arc::new(Seam {
                arrived: arrived_tx,
                resume: resume_rx,
            }),
            SeamHandle { arrived, resume },
        )
    }

    pub(crate) async fn pass(&self) {
        let _ = self.arrived.send(());
        if let Some(resume) = &self.resume {
            let _ = resume.lock().await.recv().await;
        }
    }

    /// Passes the seam in `slot`, if a test set one.
    pub(crate) async fn pass_slot(slot: &StdMutex<Option<Arc<Seam>>>) {
        let seam = slot.lock().unwrap().clone();
        if let Some(seam) = seam {
            seam.pass().await;
        }
    }
}

#[cfg(test)]
impl SeamHandle {
    /// Waits for the code under test to reach the seam; fails the test if
    /// it does not within two minutes (it returned early, say). The panic
    /// names the caller's line, so a failure says which seam it was.
    #[track_caller]
    pub(crate) fn arrived(&self) {
        if let Err(e) = self
            .arrived
            .recv_timeout(std::time::Duration::from_secs(120))
        {
            panic!("the code under test never reached its seam: {e:?}");
        }
    }

    pub(crate) fn resume(&self) {
        if let Some(resume) = &self.resume {
            let _ = resume.send(());
        }
    }
}

/// [`AppState::before_payment_issue`]'s hook.
#[cfg(test)]
pub(crate) type BeforePaymentIssue = Box<dyn FnOnce(&dw_vault::Vault) + Send>;

/// Where [`AppState::payment_set_pause`] stops the setter.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SetPause {
    /// The generation is advanced; the setting is not written yet.
    AfterBump,
    /// The setting is written and readable.
    AfterWrite,
}

/// The engine, filled when its build finishes. Waiters sleep on `notify`;
/// a status read does not wait.
#[derive(Clone)]
pub struct EngineHandle {
    inner: Arc<EngineSlot>,
}

/// Single lifecycle state for engine construction, completion, retry, and exit.
enum BuildState {
    Idle,
    Starting,
    Failed(AppError),
    Ready(Arc<Engine>),
    Abandoned(AppError),
}

enum ShutdownStep {
    Ready(Arc<Engine>),
    PendingAbandoned,
    Failed(AppError),
    AlreadyAbandoned,
}

struct EngineSlot {
    state: StdMutex<BuildState>,
    notify: Notify,
    /// Set when the window may paint, before the build runs.
    #[cfg(test)]
    window_ready_at: StdMutex<Option<Instant>>,
    /// Set when the build has installed the engine.
    #[cfg(test)]
    engine_ready_at: StdMutex<Option<Instant>>,
    /// Waiters blocked in [`EngineHandle::wait`], so a test can fail the
    /// build only after they are parked.
    #[cfg(test)]
    parked: AtomicUsize,
    /// Builds admitted to start.
    #[cfg(test)]
    builds_started: AtomicUsize,
    /// Build threads that have finished, published or not.
    #[cfg(test)]
    builds_settled: AtomicUsize,
}

impl EngineHandle {
    fn pending() -> Self {
        Self {
            inner: Arc::new(EngineSlot {
                state: StdMutex::new(BuildState::Idle),
                notify: Notify::new(),
                #[cfg(test)]
                window_ready_at: StdMutex::new(None),
                #[cfg(test)]
                engine_ready_at: StdMutex::new(None),
                #[cfg(test)]
                parked: AtomicUsize::new(0),
                #[cfg(test)]
                builds_started: AtomicUsize::new(0),
                #[cfg(test)]
                builds_settled: AtomicUsize::new(0),
            }),
        }
    }

    #[cfg(test)]
    fn mark_window(&self) {
        *self
            .inner
            .window_ready_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn window_ready_at(&self) -> Option<Instant> {
        *self
            .inner
            .window_ready_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn engine_ready_at(&self) -> Option<Instant> {
        *self
            .inner
            .engine_ready_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn ready(&self) -> Option<Arc<Engine>> {
        match &*self.inner.state.lock().unwrap_or_else(|e| e.into_inner()) {
            BuildState::Ready(engine) => Some(Arc::clone(engine)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_ready(&self) -> bool {
        self.ready().is_some()
    }

    fn try_begin_initial(&self) -> bool {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*state, BuildState::Idle) {
            return false;
        }
        *state = BuildState::Starting;
        #[cfg(test)]
        self.inner.builds_started.fetch_add(1, Ordering::SeqCst);
        true
    }

    fn try_begin_retry(&self) -> bool {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*state, BuildState::Failed(_)) {
            return false;
        }
        *state = BuildState::Starting;
        #[cfg(test)]
        self.inner.builds_started.fetch_add(1, Ordering::SeqCst);
        true
    }

    fn begin_shutdown(&self) -> ShutdownStep {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            BuildState::Ready(engine) => ShutdownStep::Ready(Arc::clone(engine)),
            BuildState::Idle | BuildState::Starting => {
                *state = BuildState::Abandoned(AppError::from(EngineError::Internal(
                    "quit while the engine was still starting".into(),
                )));
                drop(state);
                self.inner.notify.notify_waiters();
                ShutdownStep::PendingAbandoned
            }
            BuildState::Failed(err) => {
                let err = err.clone();
                *state = BuildState::Abandoned(err.clone());
                ShutdownStep::Failed(err)
            }
            BuildState::Abandoned(_) => ShutdownStep::AlreadyAbandoned,
        }
    }

    #[cfg(test)]
    pub(crate) fn builds_started(&self) -> usize {
        self.inner.builds_started.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn builds_settled(&self) -> usize {
        self.inner.builds_settled.load(Ordering::SeqCst)
    }

    /// Pending, the recorded failure, or ready.
    pub(crate) fn build_view(&self) -> EngineBuildView {
        match &*self.inner.state.lock().unwrap_or_else(|e| e.into_inner()) {
            BuildState::Idle | BuildState::Starting => EngineBuildView::Pending,
            BuildState::Failed(err) | BuildState::Abandoned(err) => {
                EngineBuildView::Failed(err.clone())
            }
            BuildState::Ready(_) => EngineBuildView::Ready,
        }
    }

    #[cfg(test)]
    pub(crate) fn parked_waiters(&self) -> usize {
        self.inner.parked.load(Ordering::SeqCst)
    }

    /// Publishes the build's result unless startup was abandoned. A result
    /// that arrives late is handed back, so the caller drops the engine (and
    /// shuts its runtime down) after the state lock is released.
    fn install(&self, result: Result<Engine, AppError>) -> Result<(), Result<Engine, AppError>> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*state, BuildState::Starting) {
            return Err(result);
        }
        match result {
            Ok(engine) => {
                #[cfg(test)]
                {
                    *self
                        .inner
                        .engine_ready_at
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                }
                *state = BuildState::Ready(Arc::new(engine));
            }
            Err(e) => {
                *state = BuildState::Failed(e);
            }
        }
        drop(state);
        self.inner.notify.notify_waiters();
        Ok(())
    }

    /// Waits until the build installs the engine or records its failure.
    /// Already finished: ready on the first poll, no runtime required.
    pub(crate) async fn wait(&self) -> Result<Arc<Engine>, AppError> {
        loop {
            let notified = self.inner.notify.notified();
            match &*self.inner.state.lock().unwrap_or_else(|e| e.into_inner()) {
                BuildState::Ready(engine) => return Ok(Arc::clone(engine)),
                BuildState::Failed(err) | BuildState::Abandoned(err) => return Err(err.clone()),
                BuildState::Idle | BuildState::Starting => {}
            }
            #[cfg(test)]
            self.inner.parked.fetch_add(1, Ordering::SeqCst);
            notified.await;
            #[cfg(test)]
            self.inner.parked.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Releases the engine after shutdown while Tauri keeps managing `AppState`.
    #[cfg(test)]
    pub(crate) fn release_engine(&self) {
        let previous = {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(
                &mut *state,
                BuildState::Abandoned(AppError::from(EngineError::Internal(
                    "test teardown released the engine".into(),
                ))),
            )
        };
        self.inner.notify.notify_waiters();
        drop(previous);
    }
}

/// What [`EngineHandle::build_view`] saw.
pub(crate) enum EngineBuildView {
    Pending,
    Failed(AppError),
    Ready,
}

/// If the build thread panics, waiters hear it instead of sleeping forever.
/// Constructed before the test hook runs, so a panic there still records.
struct FinishEngine {
    handle: EngineHandle,
    started: Instant,
    done: bool,
}

impl Drop for FinishEngine {
    fn drop(&mut self) {
        if !self.done
            && self
                .handle
                .install(Err(AppError::from(EngineError::Internal(
                    "the engine stopped while starting".into(),
                ))))
                .is_ok()
        {
            crate::startup_phase(self.started, "engine-failed");
        }
    }
}

/// The session slot while a command holds it. What it holds as it is let go
/// is what [`AppState::session_for_lock`] reads from then on.
pub(crate) struct SessionSlot<'a> {
    sync: &'a SyncOwner,
    seen: &'a StdMutex<Option<Arc<NetworkSession>>>,
    slot: tokio::sync::MutexGuard<'a, Option<Arc<NetworkSession>>>,
}

impl std::ops::Deref for SessionSlot<'_> {
    type Target = Option<Arc<NetworkSession>>;

    fn deref(&self) -> &Self::Target {
        &self.slot
    }
}

impl std::ops::DerefMut for SessionSlot<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.slot
    }
}

impl Drop for SessionSlot<'_> {
    fn drop(&mut self) {
        // Before the slot itself is let go: no command sees a session the
        // locks cannot.
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let same = match (&*seen, &*self.slot) {
            (Some(was), Some(now)) => Arc::ptr_eq(was, now),
            (None, None) => true,
            _ => false,
        };
        *seen = self.slot.clone();
        drop(seen);
        if !same {
            self.sync.session_changed();
        }
    }
}

impl AppState {
    /// `vault` is the production `VaultConfig::default()` except in tests
    /// (an in-memory OS store, cheap KDF parameters). Builds the engine
    /// before returning. The window uses [`Self::pending`] and
    /// [`Self::start_engine`] so the event loop can paint first.
    #[cfg(test)]
    pub fn new<R: Runtime>(
        app: &AppHandle<R>,
        launch: LaunchOptions,
        started: Instant,
        vault: VaultConfig,
        default_data_dir: impl FnOnce() -> Result<PathBuf, AppError>,
    ) -> Result<Self, AppError> {
        let state = Self::pending(app, launch, started, vault, default_data_dir)?;
        state.start_engine_blocking()?;
        Ok(state)
    }

    /// The window's state with the engine not built yet. [`Self::start_engine`]
    /// builds it off the event-loop thread. The window-ready mark is this
    /// return: nothing here opens a wallet or constructs the runtime.
    pub(crate) fn pending<R: Runtime>(
        app: &AppHandle<R>,
        mut launch: LaunchOptions,
        started: Instant,
        vault: VaultConfig,
        default_data_dir: impl FnOnce() -> Result<PathBuf, AppError>,
    ) -> Result<Self, AppError> {
        let memory = Arc::new(EventMemory::default());
        let data_root = match &launch.data_dir {
            Some(dir) => dir.clone(),
            None => default_data_dir()?,
        };
        // The network onboarding or Settings chose, unless `--network`
        // named one (release 0.1).
        launch.apply_network_choice(&data_root);
        // Read before anything opens a network here (#1867): a network's
        // folder is an earlier build's choice unless this root was begun
        // by a build that asks first, and the question was never answered.
        let network_data = [DashNetwork::Mainnet, DashNetwork::Testnet]
            .iter()
            .any(|n| data_root.join(n.dir_name()).exists());
        let asked = data_root.join(NETWORK_ASKED_MARKER).exists();
        let earlier_network_data = network_data && !asked;
        let choice_saved = dw_engine::network_choice::read_network_choice(&data_root).is_some();
        // The lock before the engine: a second process on this root stops
        // here, before it opens any wallet database.
        let instance = match app.try_state::<InstanceLock>() {
            Some(_) => None,
            None => {
                dw_fs::create_private_dir(&data_root).map_err(|e| {
                    AppError::app(
                        AppCode::DataDir,
                        format!("cannot create {}: {e}", data_root.display()),
                    )
                })?;
                Some(InstanceLock::acquire(&data_root, Duration::ZERO)?)
            }
        };
        if !network_data
            && !choice_saved
            && !asked
            && let Err(e) = std::fs::write(data_root.join(NETWORK_ASKED_MARKER), b"")
        {
            eprintln!("dw-app: {NETWORK_ASKED_MARKER} was not written: {e}");
        }
        let config = EngineConfig {
            data_root: data_root.clone(),
            worker_threads: None,
            vault,
        };
        let shell = crate::shell::shell(app)
            .unwrap_or_else(|| Arc::new(Shell::new(launch.selftest_link_trace.clone())));
        let wc_emit_app = app.clone();
        let wc_reveal_app = app.clone();
        let walletconnect = Arc::new(crate::api::walletconnect::WalletConnectHost::new(
            Arc::clone(&shell),
            Arc::new(move |event| crate::shell::emit(&wc_emit_app, event)),
            Arc::new(move || crate::shell::reveal(&wc_reveal_app)),
        ));
        let wc_resume_app = app.clone();
        walletconnect.set_resume_hook(Arc::new(move || {
            let app = wc_resume_app.clone();
            tauri::async_runtime::spawn(async move {
                if let Some(state) = app.try_state::<AppState>() {
                    state.walletconnect.resume(&state).await;
                }
            });
        }));
        let sync = sync_owner::of(app, &data_root);
        let sink_sync = Arc::clone(&sync);
        let sink_app = app.clone();
        let sink_memory = Arc::clone(&memory);
        let sink_wc = Arc::clone(&walletconnect);
        let engine_build: EngineBuild = std::sync::Arc::new(move || {
            let wc = Arc::clone(&sink_wc);
            let sink_sync = Arc::clone(&sink_sync);
            let route_app = sink_app.clone();
            let sink = Arc::new(TauriSink::new_with_observer(
                sink_app.clone(),
                Arc::clone(&sink_memory),
                Some(Arc::new(move |event| {
                    wc.observe_engine_event(event);
                    sink_sync.hear(event);
                    // A secret copied on the desktop leaves the clipboard
                    // with the lock, a wipe or the session's close (a phone
                    // clears its own after a minute).
                    #[cfg(desktop)]
                    if matches!(
                        event,
                        crate::bridge::AppEvent::VaultLockState {
                            state: crate::dto::LockStateName::Locked
                                | crate::dto::LockStateName::UnlockedMixingOnly
                                | crate::dto::LockStateName::NoVault
                                | crate::dto::LockStateName::NoKeys,
                            ..
                        } | crate::bridge::AppEvent::SessionClosed { .. }
                    ) {
                        tauri::async_runtime::spawn_blocking(crate::shell::device::clear_secret);
                    }
                    #[cfg(mobile)]
                    crate::shell::mobile::follow_sync(event);
                    // A payment while a phone app is in the background: an OS notification.
                    #[cfg(mobile)]
                    crate::shell::notices::observe(
                        &route_app,
                        event,
                        crate::shell::mobile::in_background,
                    );
                    // A two-step payment's step 2 runs on its own once its
                    // funds are ready (dw-engine `send::route`).
                    if crate::api::identity::send_route::wakes_auto_finish(event) {
                        let app = route_app.clone();
                        tauri::async_runtime::spawn(async move {
                            let Some(state) = app.try_state::<AppState>() else {
                                return;
                            };
                            if let Some(session) = state.session_for_event().await {
                                crate::api::identity::send_route::auto_finish(session).await;
                            }
                        });
                    }
                })),
            )?);
            Engine::new(config.clone(), sink).map_err(AppError::from)
        });
        let handle = app.clone();
        let restarting = app.clone();
        let window = app.clone();
        let titled = app.clone();
        let window_network = StdMutex::new(launch.network.clone());
        let engine = EngineHandle::pending();
        // Before any engine work: the caller shows the window, then starts
        // the build. The mark is this instant, not the paint.
        #[cfg(test)]
        engine.mark_window();
        Ok(AppState {
            launch,
            started,
            engine,
            engine_build,
            data_root,
            earlier_network_data,
            sync,
            gift_cards: Default::default(),
            dex: Default::default(),
            bip70: Default::default(),
            walletconnect,
            apply_theme: Box::new(move |theme| {
                // Tauri's window theme does nothing on a phone: the shell's own.
                #[cfg(mobile)]
                crate::shell::mobile::apply_theme(&window, theme);
                if let Some(w) = window.get_webview_window("main") {
                    let _ = w.set_theme(theme.map(Into::into));
                    // Tao turns GTK's dark preference off for "System"
                    // rather than reading the desktop's colour scheme: a
                    // dark desktop got a light window under Adwaita.
                    #[cfg(target_os = "linux")]
                    if theme.is_none()
                        && let Ok(system) = w.theme()
                    {
                        let _ = w.set_theme(Some(system));
                    }
                }
            }),
            set_title: Box::new(move |title| {
                if let Some(w) = titled.get_webview_window("main") {
                    let _ = w.set_title(title);
                }
            }),
            window_network,
            broadcasts: Arc::default(),
            #[cfg(test)]
            broadcasts_taken: AtomicUsize::new(0),
            session: Mutex::new(None),
            session_seen: StdMutex::new(None),
            #[cfg(test)]
            lock_gate_off: Default::default(),
            #[cfg(test)]
            quit_for_test: StdMutex::new(None),
            #[cfg(test)]
            quit_lock_waits: StdMutex::new(Duration::ZERO),
            recovery_choice_pending: Mutex::new(HashMap::new()),
            exit: Box::new(move |code| crate::shell::end(&handle, code)),
            restart: Box::new(move || crate::shell::restart(&restarting)),
            sends: SendHandles::default(),
            memory,
            payment_policy: Arc::default(),
            proved_names: Default::default(),
            device: Default::default(),
            shell,
            chosen_files: Default::default(),
            updates: updates_for(app),
            _instance: instance,
            #[cfg(test)]
            payment_seam: StdMutex::default(),
            #[cfg(test)]
            payment_gate_seam: StdMutex::default(),
            #[cfg(test)]
            payment_set_pause: StdMutex::default(),
            #[cfg(test)]
            send_bind_seam: StdMutex::default(),
            #[cfg(test)]
            send_grant_issued: StdMutex::default(),
            #[cfg(test)]
            before_payment_issue: StdMutex::default(),
            #[cfg(test)]
            test_endpoints: StdMutex::default(),
            #[cfg(test)]
            before_rollback: StdMutex::default(),
            #[cfg(test)]
            before_platform_off_open: StdMutex::default(),
            #[cfg(test)]
            spv_started: StdMutex::default(),
        })
    }

    /// Builds the engine on this thread. Tests use it; the window does not.
    #[cfg(test)]
    fn start_engine_blocking(&self) -> Result<(), AppError> {
        if !self.engine.try_begin_initial() {
            return Err(AppError::from(EngineError::Internal(
                "the engine was already started".into(),
            )));
        }
        let result = (self.engine_build)();
        let out = match &result {
            Ok(_) => Ok(()),
            Err(e) => Err(e.clone()),
        };
        let _ = self.engine.install(result);
        out
    }

    /// Builds the engine on `dw-engine-start` and returns before it finishes.
    /// The event loop's Ready hook calls this after the window is shown, so
    /// the window can paint while the runtime, the rates client and the
    /// first touch of the engine code run here.
    pub(crate) fn start_engine(&self) {
        self.spawn_engine(false, || {});
    }

    /// [`Self::start_engine`], running `before` on the build thread ahead of
    /// `Engine::new`. The call returns while `before` is still blocked.
    #[cfg(test)]
    pub(crate) fn start_engine_after(&self, before: impl FnOnce() + Send + 'static) {
        self.spawn_engine(false, before);
    }

    /// Starts another build when the last one failed, so Retry is not a dead end.
    pub(crate) fn retry_engine_if_failed(&self) {
        self.spawn_engine(true, || {});
    }

    fn spawn_engine(&self, retry_only: bool, before: impl FnOnce() + Send + 'static) {
        let admitted = if retry_only {
            self.engine.try_begin_retry()
        } else {
            self.engine.try_begin_initial()
        };
        if !admitted {
            return;
        }
        let build = Arc::clone(&self.engine_build);
        let handle = self.engine.clone();
        let started = self.started;
        let spawned = std::thread::Builder::new()
            .name("dw-engine-start".into())
            .spawn(move || {
                // Before `before`: a panic in the test hook has to record
                // the failure, or waiters stay parked.
                let mut finish = FinishEngine {
                    handle: handle.clone(),
                    started,
                    done: false,
                };
                before();
                let build_started = Instant::now();
                let result = build();
                // Duration, not a timestamp from `run`. `engine-ready` is the
                // timestamp a timeline should use.
                eprintln!(
                    "dw-app: engine-build {}",
                    build_started.elapsed().as_millis()
                );
                tracing::info!(
                    elapsed_ms = build_started.elapsed().as_millis() as u64,
                    "engine build"
                );
                if let Err(ref e) = result {
                    tracing::warn!(error = %e, "the engine did not start");
                }
                let ok = result.is_ok();
                finish.done = true;
                if handle.install(result).is_ok() {
                    crate::startup_phase(
                        started,
                        if ok { "engine-ready" } else { "engine-failed" },
                    );
                }
                #[cfg(test)]
                handle.inner.builds_settled.fetch_add(1, Ordering::SeqCst);
            });
        if let Err(e) = spawned
            && self
                .engine
                .install(Err(AppError::from(EngineError::Internal(format!(
                    "could not start the engine thread: {e}"
                )))))
                .is_ok()
        {
            crate::startup_phase(self.started, "engine-failed");
        }
    }

    /// Shuts a ready engine down. If startup has not produced an engine, marks
    /// the slot abandoned so late completion drops the result without releasing
    /// queued commands, and returns without waiting on the build.
    ///
    /// The open wallet locks before the close, which may hang, and stays locked; both together have
    /// [`QUIT_LIMIT`], of which the close has [`Self::quit_lock`]'s. A close cut short is no error: the
    /// process ends either way.
    pub(crate) async fn shutdown_engine(&self) -> Result<(), AppError> {
        let (limit, lock) = self.quit_lock();
        #[cfg(test)]
        let whole = (self.quit_for_test.lock().unwrap()).map_or(QUIT_LIMIT, |(limit, _)| limit);
        #[cfg(not(test))]
        let whole = QUIT_LIMIT;
        // Within the limit too: the lock waits for a vault operation under way.
        let locked = tauri::async_runtime::spawn_blocking(lock);
        let closing = async {
            if let Err(e) = locked.await {
                tracing::error!(error = %e, "the quit's lock ended early");
            }
            tokio::time::timeout(limit, self.close_engine()).await
        };
        match tokio::time::timeout(whole, closing).await.flatten() {
            Ok(closed) => closed,
            Err(_) => {
                tracing::warn!(?limit, ?whole, "quitting before the engine closed");
                Ok(())
            }
        }
    }

    /// Locks the open wallet for the rest of the process; how long the quit then waits for the engine.
    #[cfg(desktop)]
    pub fn begin_quit(&self) -> Duration {
        let (limit, lock) = self.quit_lock();
        lock();
        limit
    }

    /// A payment, mixing, a Platform flow, a Shielded call or a change of the vault or of a device slot
    /// runs on `session`, or that can't be read. A flow whose lease a lock ended counts until its call has returned.
    fn on_its_way(&self, session: &NetworkSession) -> bool {
        let running = crate::api::network::running(session, &self.broadcasts);
        let returning = |leases: Vec<dw_engine::platform::LeaseView>| {
            (leases.iter()).any(|lease| lease.call_running || lease.in_flight > 0)
        };
        !matches!(running, Ok(None))
            || session.leases().map_or(true, returning)
            || session.shielded_call_runs()
            || session.vault().is_writing()
            || self.device.is_changing()
    }

    /// Locks the open wallet for the rest of the process.
    #[cfg(desktop)]
    pub(crate) fn lock_for_quit(&self) {
        self.quit_lock().1();
    }

    /// The quit's lock, and how long the engine then has. That is read first: the lock ends the leases,
    /// which tell what is on its way.
    pub(crate) fn quit_lock(&self) -> (Duration, impl FnOnce() + Send + 'static) {
        let session = self.session_for_lock();
        let hangs = (session.as_ref()).is_some_and(|s| s.start_hangs() && !self.on_its_way(s));
        let limit = if hangs { HUNG_QUIT_LIMIT } else { QUIT_LIMIT };
        #[cfg(test)]
        let waits = *self.quit_lock_waits.lock().unwrap();
        let lock = move || {
            #[cfg(test)]
            std::thread::sleep(waits);
            if let Some(session) = session {
                session.lock_for_quit();
            }
        };
        (limit, lock)
    }

    /// [`Self::shutdown_engine`] without the lock and the limit, for a desktop's quit, which sets both
    /// itself (`shell::quit::close_engine`).
    pub(crate) async fn close_engine(&self) -> Result<(), AppError> {
        #[cfg(test)]
        let delay = (self.quit_for_test.lock().unwrap()).map(|(_, delay)| delay);
        #[cfg(test)]
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var(DEBUG_QUIT_DELAY)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        match self.engine.begin_shutdown() {
            ShutdownStep::Ready(engine) => engine.shutdown().await.map_err(AppError::from),
            ShutdownStep::PendingAbandoned => {
                eprintln!("dashpay-desktop: quit while the engine was still starting");
                Ok(())
            }
            ShutdownStep::Failed(e) => {
                eprintln!("dashpay-desktop: engine did not start: {e}");
                Ok(())
            }
            ShutdownStep::AlreadyAbandoned => Ok(()),
        }
    }

    #[cfg(test)]
    pub(crate) async fn release_for_teardown(&self) {
        *self.session_slot().await = None;
        self.engine.release_engine();
    }

    #[cfg(test)]
    pub(crate) async fn pause_payment_set(&self, at: SetPause) {
        let pause = self.payment_set_pause.lock().unwrap().clone();
        if let Some((stage, seam)) = pause
            && stage == at
        {
            seam.pass().await;
        }
    }

    /// The active session, unless an open or a close holds it right now;
    /// never waits.
    pub(crate) fn session_now(&self) -> Option<Arc<NetworkSession>> {
        self.session.try_lock().ok().and_then(|slot| slot.clone())
    }

    /// The active session for a lock or a signing window's end: never waits
    /// for a command that holds the slot (an open, a close, a switch), so
    /// neither waits on one nor gives up while one runs. While an open or a
    /// close holds the slot it is the session from before; the new one opens
    /// locked, and no command reaches it before the slot is let go.
    pub(crate) fn session_for_lock(&self) -> Option<Arc<NetworkSession>> {
        self.session_seen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The active session for work an engine event starts: waits out a
    /// command that holds the slot instead of dropping the work; `None`
    /// with no session open.
    pub(crate) async fn session_for_event(&self) -> Option<Arc<NetworkSession>> {
        self.session().await.ok()
    }

    /// The active session; `network_not_open` before `open_network`.
    pub async fn session(&self) -> Result<Arc<NetworkSession>, AppError> {
        Ok(self.session_and_epoch().await?.0)
    }

    /// The active session with the handle epoch it belongs to, read
    /// together: `open_network` and `close_network` clear the handles while
    /// they hold the session, so a handle made from this session can be
    /// stored only under this epoch.
    pub async fn session_and_epoch(&self) -> Result<(Arc<NetworkSession>, u64), AppError> {
        // An early command waits out the start instead of failing it.
        self.engine.wait().await?;
        let slot = self.session.lock().await;
        let session = slot
            .clone()
            .ok_or_else(|| AppError::new(EngineCode::NetworkNotOpen, "call open_network first"))?;
        let epoch = self.sends.epoch();
        drop(slot);
        crate::locked::check(self, &session).await?;
        Ok((session, epoch))
    }

    /// The slot `open_network` and `close_network` hold while they change
    /// the active session, so two of them never interleave.
    pub(crate) async fn session_slot(&self) -> SessionSlot<'_> {
        SessionSlot {
            sync: &self.sync,
            seen: &self.session_seen,
            slot: self.session.lock().await,
        }
    }

    /// [`Self::session_slot`] for a command that is judged by the session it finds there, as
    /// [`Self::session_and_epoch`] does; the slot is let go before a refusal waits.
    pub(crate) async fn judged_session_slot(&self) -> Result<SessionSlot<'_>, AppError> {
        let slot = self.session_slot().await;
        let refusal = slot
            .as_ref()
            .and_then(|session| crate::locked::judge(self, session));
        let Some(refusal) = refusal else {
            return Ok(slot);
        };
        drop(slot);
        Err(refusal.answer().await)
    }

    /// The DashPay facade of one wallet of the active session.
    pub async fn dashpay(&self, wallet_id: &str) -> Result<Arc<DashPay>, AppError> {
        let id = parse_wallet_id(wallet_id)?;
        Ok(self.session().await?.dashpay(id))
    }

    /// The governance facade of the active session.
    pub async fn governance(&self) -> Result<Governance, AppError> {
        Ok(self.session().await?.governance())
    }

    /// The masternodes facade of the active session.
    pub async fn masternodes(&self) -> Result<Masternodes, AppError> {
        Ok(self.session().await?.masternodes())
    }

    /// The `--selftest` report path; the self-test commands refuse to run without it.
    pub fn selftest_path(&self) -> Result<&Path, AppError> {
        self.launch.selftest.as_deref().ok_or_else(|| {
            AppError::app(
                AppCode::NotSelftest,
                "the app was not launched with --selftest",
            )
        })
    }

    /// Developer-only commands (the trusted-quorums toggle, m4 contract)
    /// refuse in release builds.
    pub fn developer_build(&self) -> Result<(), AppError> {
        if cfg!(debug_assertions) {
            Ok(())
        } else {
            Err(AppError::app(
                AppCode::NotDeveloperBuild,
                "a developer-only command in a release build",
            ))
        }
    }

    pub fn exit(&self, code: i32) {
        (self.exit)(code)
    }

    /// Ends the app through its normal exit path and starts it again.
    pub fn restart(&self) {
        (self.restart)()
    }

    /// The network the window shows ([`AppState::window_network`]).
    pub fn window_network(&self) -> DashNetwork {
        self.window_network
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Makes `network` the window's, and titles the window for it.
    pub(crate) fn set_window_network(&self, network: DashNetwork) {
        (self.set_title)(&crate::window_title(&network));
        *self
            .window_network
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = network;
    }

    /// Counts a broadcast in flight until the guard drops.
    pub(crate) fn broadcasting(&self) -> BroadcastGuard<'_> {
        #[cfg(test)]
        self.broadcasts_taken.fetch_add(1, Ordering::SeqCst);
        self.broadcasts.fetch_add(1, Ordering::SeqCst);
        BroadcastGuard(&self.broadcasts)
    }

    /// How many broadcasts were handed to the engine and have not
    /// returned; read by a network switch's close.
    pub(crate) fn broadcasts(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.broadcasts)
    }

    /// Drops every handle: they belong to the session that is closing.
    pub(crate) fn clear_handles(&self) {
        self.sends.clear();
    }
}

/// A broadcast in flight ([`AppState::broadcasting`]).
pub(crate) struct BroadcastGuard<'a>(&'a AtomicUsize);

impl Drop for BroadcastGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Wallet ids cross the IPC boundary as lower-case hex.
pub fn parse_wallet_id(s: &str) -> Result<WalletId, AppError> {
    s.parse().map_err(AppError::from)
}

/// Engine objects the renderer refers to by a number, because they hold
/// state between calls (a draft's recipients, a signed transaction) and
/// cannot cross the IPC boundary themselves: `TxDraft`s, and `PreparedTx`s
/// with the draft that made each.
///
/// Ids are never reused within a process. Each kind is capped: a renderer
/// that leaks handles gets `app.too_many_handles` instead of growing the
/// process. Closing the session drops them all and starts a new epoch. One
/// lock covers both kinds, so a prepared transaction is stored only while
/// its draft is open, and a draft only in the epoch of its session; one
/// that arrives late is dropped (a pending prepared transaction then
/// releases its inputs).
///
/// A prepare reserves its prepared handle before it redeems its grant
/// ([`SendHandles::reserve_prepared`]); reservations count against the cap,
/// so a full table refuses a prepare before its grant is spent.
#[derive(Default)]
pub struct SendHandles {
    inner: StdMutex<Sends>,
    /// Test seam: every `reserve_prepared` waits here after its attempt,
    /// so concurrent prepares all attempt before any of them goes on.
    #[cfg(test)]
    pub(crate) reserve_barrier: StdMutex<Option<Arc<std::sync::Barrier>>>,
}

#[derive(Default)]
struct Sends {
    epoch: u64,
    /// The last id given out.
    last: u64,
    drafts: HashMap<u64, DraftHandle>,
    /// Each with its draft, and whether a broadcast of it was attempted.
    prepared: HashMap<u64, Prepared>,
    /// Prepares in flight: reservation id → draft.
    reserved: HashMap<u64, u64>,
    /// Invoice keys currently being deleted (blocks new drafts and prepares).
    deleting_invoices: std::collections::HashSet<[u8; 32]>,
    /// The last reservation id given out.
    last_reservation: u64,
}

struct DraftHandle {
    draft: Arc<TxDraft>,
    invoice: Option<[u8; 32]>,
}

struct Prepared {
    draft: u64,
    tx: Arc<PreparedTx>,
    broadcast: bool,
}

/// `app.too_many_handles` when `open` handles of a kind are the cap.
fn full(open: usize) -> Result<(), AppError> {
    if open >= SendHandles::MAX {
        return Err(AppError::new(
            AppCode::TooManyHandles,
            format!(
                "more than {} open handles; close some first",
                SendHandles::MAX
            ),
        ));
    }
    Ok(())
}

impl Sends {
    fn next_id(&mut self, open: usize) -> Result<u64, AppError> {
        full(open)?;
        self.last += 1;
        Ok(self.last)
    }
}

fn unknown(id: u64) -> AppError {
    AppError::new(AppCode::UnknownHandle, format!("no handle {id}"))
}

impl SendHandles {
    /// Live handles per kind.
    pub const MAX: usize = 64;

    fn lock(&self) -> std::sync::MutexGuard<'_, Sends> {
        // A panic while holding the lock leaves the maps themselves consistent.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn epoch(&self) -> u64 {
        self.lock().epoch
    }

    /// Stores a draft made from the session of `epoch`.
    pub fn insert_draft(&self, epoch: u64, draft: Arc<TxDraft>) -> Result<u64, AppError> {
        self.insert_send_draft(epoch, draft, None)
    }

    pub(crate) fn insert_send_draft(
        &self,
        epoch: u64,
        draft: Arc<TxDraft>,
        invoice: Option<[u8; 32]>,
    ) -> Result<u64, AppError> {
        let mut s = self.lock();
        if s.epoch != epoch {
            return Err(AppError::new(
                EngineCode::NetworkNotOpen,
                "the network closed while the draft was made",
            ));
        }
        if invoice.is_some_and(|key| s.deleting_invoices.contains(&key)) {
            return Err(AppError::invalid_argument("This order is being deleted."));
        }
        let open = s.drafts.len();
        let id = s.next_id(open)?;
        s.drafts.insert(id, DraftHandle { draft, invoice });
        Ok(id)
    }

    pub fn draft(&self, id: u64) -> Result<Arc<TxDraft>, AppError> {
        self.lock()
            .drafts
            .get(&id)
            .map(|handle| Arc::clone(&handle.draft))
            .ok_or_else(|| unknown(id))
    }

    pub(crate) fn invoice_key(&self, id: u64) -> Result<Option<[u8; 32]>, AppError> {
        self.lock()
            .drafts
            .get(&id)
            .map(|handle| handle.invoice)
            .ok_or_else(|| unknown(id))
    }

    /// Whether an open draft is bound to `invoice`.
    pub(crate) fn has_invoice_draft(&self, invoice: &[u8; 32]) -> bool {
        self.lock()
            .drafts
            .values()
            .any(|handle| handle.invoice.as_ref() == Some(invoice))
    }

    /// Reserves deletion of `invoice` unless a bound draft is prepared,
    /// preparing, or already being deleted. Dropping the guard without calling
    /// [`InvoiceDeletion::commit`] leaves existing idle drafts intact.
    pub(crate) fn reserve_invoice_deletion(
        &self,
        invoice: [u8; 32],
    ) -> Option<InvoiceDeletion<'_>> {
        let mut s = self.lock();
        if s.deleting_invoices.contains(&invoice) {
            return None;
        }
        let matching: Vec<u64> = s
            .drafts
            .iter()
            .filter_map(|(&id, handle)| (handle.invoice == Some(invoice)).then_some(id))
            .collect();
        let busy = s.prepared.values().any(|p| matching.contains(&p.draft))
            || s.reserved.values().any(|d| matching.contains(d));
        if busy {
            return None;
        }
        s.deleting_invoices.insert(invoice);
        Some(InvoiceDeletion {
            handles: self,
            invoice,
            committed: false,
        })
    }

    pub(crate) fn for_payment(
        &self,
        id: u64,
        invoice: Option<[u8; 32]>,
    ) -> Result<Arc<TxDraft>, AppError> {
        let sends = self.lock();
        let handle = sends.drafts.get(&id).ok_or_else(|| unknown(id))?;
        if handle.invoice != invoice {
            return Err(AppError::invalid_argument(
                "This draft belongs to a different payment flow.",
            ));
        }
        Ok(Arc::clone(&handle.draft))
    }

    /// Drops a draft, its prepared transactions and the reservations of its
    /// prepares in flight; `false` when it was not open. Closing does not
    /// stop a broadcast already handed to the engine.
    pub fn close_draft(&self, id: u64) -> bool {
        let mut s = self.lock();
        s.prepared.retain(|_, p| p.draft != id);
        s.reserved.retain(|_, d| *d != id);
        s.drafts.remove(&id).is_some()
    }

    /// Reserves room for one prepared transaction of `draft`, before the
    /// prepare redeems its grant: `app.too_many_handles` when the open and
    /// reserved handles are the cap. The reservation is given back when the
    /// slot is dropped unfilled (any failure), its draft is closed, or the
    /// session ends.
    pub fn reserve_prepared(&self, draft: u64) -> Result<PreparedSlot<'_>, AppError> {
        let reserved = {
            let mut s = self.lock();
            match s.drafts.get(&draft) {
                None => Err(unknown(draft)),
                Some(handle)
                    if handle
                        .invoice
                        .is_some_and(|key| s.deleting_invoices.contains(&key)) =>
                {
                    Err(AppError::invalid_argument("This order is being deleted."))
                }
                Some(_) => full(s.prepared.len() + s.reserved.len()).map(|()| {
                    s.last_reservation += 1;
                    let id = s.last_reservation;
                    s.reserved.insert(id, draft);
                    id
                }),
            }
        };
        #[cfg(test)]
        {
            // Not under the mutex: the other prepare must reach the barrier.
            let barrier = self.reserve_barrier.lock().unwrap().clone();
            if let Some(barrier) = barrier {
                barrier.wait();
            }
        }
        Ok(PreparedSlot {
            handles: self,
            id: reserved?,
            draft,
        })
    }

    /// Stores a transaction under its reservation, if that still holds (the
    /// draft open, the session the same).
    fn fill(&self, slot: u64, draft: u64, tx: Arc<PreparedTx>) -> Result<u64, AppError> {
        let mut s = self.lock();
        if s.reserved.remove(&slot).is_none() {
            return Err(AppError::new(
                AppCode::UnknownHandle,
                format!("draft {draft} was closed while it was prepared"),
            ));
        }
        // The reservation held the room: no cap check.
        s.last += 1;
        let id = s.last;
        s.prepared.insert(
            id,
            Prepared {
                draft,
                tx,
                broadcast: false,
            },
        );
        Ok(id)
    }

    /// A prepared transaction with the draft that made it.
    pub fn prepared(&self, id: u64) -> Result<(u64, Arc<PreparedTx>), AppError> {
        let s = self.lock();
        let p = s.prepared.get(&id).ok_or_else(|| unknown(id))?;
        Ok((p.draft, Arc::clone(&p.tx)))
    }

    /// Marks a broadcast of `id` as attempted; `true` for the first one.
    pub fn start_broadcast(&self, id: u64) -> bool {
        self.lock()
            .prepared
            .get_mut(&id)
            .is_some_and(|p| !std::mem::replace(&mut p.broadcast, true))
    }

    pub fn remove_prepared(&self, id: u64) {
        self.lock().prepared.remove(&id);
    }

    fn clear(&self) {
        let mut s = self.lock();
        s.epoch += 1;
        s.drafts.clear();
        s.prepared.clear();
        s.reserved.clear();
        s.deleting_invoices.clear();
    }
}

pub(crate) struct InvoiceDeletion<'a> {
    handles: &'a SendHandles,
    invoice: [u8; 32],
    committed: bool,
}

impl InvoiceDeletion<'_> {
    pub(crate) fn commit(mut self) {
        let mut s = self.handles.lock();
        s.deleting_invoices.remove(&self.invoice);
        s.drafts
            .retain(|_, handle| handle.invoice != Some(self.invoice));
        self.committed = true;
    }
}

impl Drop for InvoiceDeletion<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.handles.lock().deleting_invoices.remove(&self.invoice);
        }
    }
}

/// Room for one prepared transaction ([`SendHandles::reserve_prepared`]).
/// Dropped unfilled, it gives the room back.
pub struct PreparedSlot<'a> {
    handles: &'a SendHandles,
    id: u64,
    draft: u64,
}

impl PreparedSlot<'_> {
    /// Stores the prepared transaction; fails with `app.unknown_handle` when
    /// the draft was closed or the network switched meanwhile (`tx` is then
    /// dropped and releases its inputs).
    pub fn fill(self, tx: Arc<PreparedTx>) -> Result<u64, AppError> {
        self.handles.fill(self.id, self.draft, tx)
    }
}

impl Drop for PreparedSlot<'_> {
    fn drop(&mut self) {
        // A no-op after `fill`, `close_draft` or a session switch.
        self.handles.lock().reserved.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build that finishes after quit is not published; its engine comes
    /// back to the caller, and the state lock is free while the caller still
    /// holds it.
    #[test]
    fn a_build_finishing_after_quit_is_handed_back_unlocked() {
        let app = tauri::test::mock_app();
        let dir = dw_testutil::private_tempdir();
        let launch = LaunchOptions {
            data_dir: Some(dir.path().join("data")),
            ..LaunchOptions::default()
        };
        let state = AppState::pending(
            app.handle(),
            launch,
            Instant::now(),
            Default::default(),
            || unreachable!("--datadir given"),
        )
        .unwrap();
        assert!(state.engine.try_begin_initial());
        assert!(tauri::async_runtime::block_on(state.shutdown_engine()).is_ok());
        let engine = (state.engine_build)().expect("the engine builds");
        let late = state
            .engine
            .install(Ok(engine))
            .expect_err("a build after quit was published");
        assert!(matches!(
            state.engine.build_view(),
            EngineBuildView::Failed(_)
        ));
        assert!(late.is_ok(), "the late engine was not handed back");
        drop(late);
        assert!(state.engine.ready().is_none());
    }

    #[test]
    fn handles_are_capped_and_never_reused() {
        // Exercised with real drafts over IPC (`ipc_tests`); here only the
        // id and cap rules, which need no engine.
        let mut s = Sends::default();
        let ids: Vec<u64> = (0..SendHandles::MAX)
            .map(|n| s.next_id(n).unwrap())
            .collect();
        assert_eq!(ids, (1..=SendHandles::MAX as u64).collect::<Vec<_>>());
        assert_eq!(
            s.next_id(SendHandles::MAX).unwrap_err().code_str(),
            "app.too_many_handles"
        );
        let t = SendHandles::default();
        assert_eq!(t.draft(1).unwrap_err().code_str(), "app.unknown_handle");
        assert_eq!(t.prepared(1).unwrap_err().code_str(), "app.unknown_handle");
        assert!(!t.close_draft(1));
        let epoch = t.epoch();
        t.clear();
        assert_eq!(t.epoch(), epoch + 1);
    }

    /// A paused seam leaves its worker to other tasks: on a runtime with
    /// one worker, a task spawned while another is paused still runs. A
    /// blocking pause hangs here (main CI 38608334643, see [`Seam`]).
    #[test]
    fn a_paused_seam_does_not_hold_its_worker() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let (seam, handle) = Seam::new(true);
        let paused = runtime.spawn(async move { seam.pass().await });
        handle.arrived();
        let (ran_tx, ran) = std::sync::mpsc::channel();
        runtime.spawn(async move { ran_tx.send(()) });
        // The spawned task either runs or never will; the bound only turns
        // a hang into a failure.
        ran.recv_timeout(std::time::Duration::from_secs(120))
            .expect("the paused seam held the only worker");
        assert!(!paused.is_finished());
        handle.resume();
        runtime.block_on(paused).unwrap();
    }

    /// An engine event's automatic step 2 pass waits for a command holding
    /// the session slot and then runs; it is never dropped.
    #[test]
    fn an_event_pass_waits_for_a_command_holding_the_session() {
        use std::future::Future;
        use tauri::Manager;
        let demo = crate::ipc_tests::Demo::new();
        demo.open();
        let state = demo.handle().state::<AppState>();
        tauri::async_runtime::block_on(async {
            let slot = state.session_slot().await;
            let mut pass = std::pin::pin!(state.session_for_event());
            let first =
                std::future::poll_fn(|cx| std::task::Poll::Ready(pass.as_mut().poll(cx))).await;
            assert!(first.is_pending(), "the pass waits for the session");
            drop(slot);
            assert!(pass.await.is_some(), "the pass gets the open session");
        });
    }
}
