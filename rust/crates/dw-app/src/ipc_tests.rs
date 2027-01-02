//! The commands over Tauri's IPC against a real engine (E0-13 acceptance):
//! the app built as `run` builds it, on the mock runtime, with an engine in a
//! private temporary data root, an in-memory OS store and cheap KDF
//! parameters. Requests go through the webview's IPC handler with camelCase
//! JSON arguments, as the generated wrappers send them; results and errors
//! come back as the renderer sees them.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use dw_engine::DashNetwork;
use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
use serde_json::{Value, json};
use tauri::test::{MockRuntime, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{App, Manager, WebviewWindow};

use crate::error::ErrorCode;
use crate::launch::LaunchOptions;

pub(crate) struct Demo {
    // Fields drop in order: the webview and the app (with its engine) before
    // the data root is deleted.
    webview: WebviewWindow<MockRuntime>,
    app: App<MockRuntime>,
    _dir: tempfile::TempDir,
}

impl Drop for Demo {
    fn drop(&mut self) {
        let handle = self.app.handle().clone();
        if let Some(state) = handle.try_state::<crate::state::AppState>() {
            tauri::async_runtime::block_on(async {
                match tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    state.shutdown_engine().await?;
                    state.release_for_teardown().await;
                    Ok::<(), crate::error::AppError>(())
                })
                .await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        eprintln!("dw-app test teardown: engine shutdown failed: {err}")
                    }
                    Err(_) => eprintln!("dw-app test teardown: timed out after 5s"),
                }
            });
        }
    }
}

/// On Linux, counts threads belonging to an engine runtime or event forwarder
/// (`dw-engine*`, `dw-app-events`), ignoring idle threads of Tauri's shared
/// blocking pool.
#[cfg(target_os = "linux")]
fn engine_threads() -> Option<usize> {
    let entries = std::fs::read_dir("/proc/self/task").ok()?;
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(name) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        let name = name.trim();
        if name.starts_with("dw-engine") || name == "dw-app-events" {
            count += 1;
        }
    }
    Some(count)
}

/// The threads of this process (macOS; `None` elsewhere where `engine_threads`
/// is used or thread counting is unavailable).
#[cfg(not(target_os = "linux"))]
fn live_threads() -> Option<usize> {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("ps")
            .args(["-M", "-p", &std::process::id().to_string()])
            .output()
            .ok()?;
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .count()
                .saturating_sub(1),
        )
    } else {
        None
    }
}

const ALONE: &str = "DW_DEMO_THREADS_ALONE";

/// Demos end their engines' threads: six built and dropped leave no engine or
/// event-forwarder threads behind (on macOS, total threads return to baseline
/// after Tauri's shared blocking pool idles out). Counted in a process of its
/// own, where no other test runs.
#[test]
fn a_dropped_demo_leaves_no_threads_behind() {
    #[cfg(target_os = "linux")]
    let probe = engine_threads;
    #[cfg(not(target_os = "linux"))]
    let probe = live_threads;

    if probe().is_none() {
        return;
    }
    if std::env::var_os(ALONE).is_none() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "ipc_tests::a_dropped_demo_leaves_no_threads_behind",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    drop(Demo::new());
    std::thread::sleep(std::time::Duration::from_secs(1));
    let baseline = if cfg!(target_os = "linux") {
        0
    } else {
        probe().unwrap()
    };
    for _ in 0..5 {
        let demo = Demo::new();
        demo.open();
        drop(demo);
    }
    // The engines' runtimes shut down on a thread of their own, just after the drop.
    // Wait longer than Tokio's 10 s blocking-pool idle timeout on macOS so idle
    // shared-pool threads cannot cause a false failure.
    let limit = if cfg!(target_os = "linux") {
        baseline
    } else {
        baseline + 4
    };
    let deadline = Instant::now() + std::time::Duration::from_secs(15);
    let mut now = probe().unwrap();
    while now > limit && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(200));
        now = probe().unwrap();
    }
    assert!(
        now <= limit,
        "expected at most {limit} threads (baseline {baseline}), found {now} after six demos"
    );
}

/// Unreachable local endpoints: nothing leaves the machine.
pub(crate) fn offline_settings() -> Value {
    json!({
        "dapiAddresses": ["http://127.0.0.1:1"],
        "quorumUrl": "http://127.0.0.1:1",
        "spvPeers": ["127.0.0.1:1"],
        "noPlatform": true,
    })
}

impl Demo {
    pub(crate) fn new() -> Self {
        Self::launched(|_, _| {})
    }

    /// A demo whose launch options `edit` changes (given the private data
    /// root), as a command line would: `--selftest <file>`, for one.
    pub(crate) fn launched(edit: impl FnOnce(&mut LaunchOptions, &std::path::Path)) -> Self {
        Self::launched_in(dw_testutil::private_tempdir(), edit)
    }

    fn launched_in(
        dir: tempfile::TempDir,
        edit: impl FnOnce(&mut LaunchOptions, &std::path::Path),
    ) -> Self {
        Self::start(dir, edit, true, KdfParams::TEST)
    }

    pub(crate) fn launched_with_kdf(
        edit: impl FnOnce(&mut LaunchOptions, &std::path::Path),
        kdf: KdfParams,
    ) -> Self {
        Self::start(dw_testutil::private_tempdir(), edit, true, kdf)
    }

    /// Like [`Self::launched_in`], without waiting for the engine. A test that
    /// holds the build uses this so `run_iteration` can return first.
    pub(crate) fn open_unready(edit: impl FnOnce(&mut LaunchOptions, &std::path::Path)) -> Self {
        Self::start(dw_testutil::private_tempdir(), edit, false, KdfParams::TEST)
    }

    fn start(
        dir: tempfile::TempDir,
        edit: impl FnOnce(&mut LaunchOptions, &std::path::Path),
        wait_engine: bool,
        kdf: KdfParams,
    ) -> Self {
        let mut launch = LaunchOptions {
            data_dir: Some(dir.path().join("data")),
            network: DashNetwork::Regtest,
            ..LaunchOptions::default()
        };
        edit(&mut launch, dir.path());
        let vault = VaultConfig {
            kdf: KdfPolicy::Fixed(kdf),
            os_store: Arc::new(MemoryOsStore::new()),
            ..VaultConfig::default()
        };
        // No default menu: muda creates macOS menu items on the main thread
        // only, and the test harness runs tests on worker threads.
        let mut app = crate::builder_with_vault::<MockRuntime>(launch, Instant::now(), vault)
            .enable_macos_default_menu(false)
            .build(mock_context(noop_assets()))
            .expect("app");
        // The first iteration runs `setup`, which creates the engine. Called
        // once, not in a loop (the deprecation is about busy-looping).
        #[allow(deprecated)]
        app.run_iteration(|_, _| {});
        // Setup returns before the engine is built. Wait, so a command and
        // the data-root drop do not race the build thread.
        if wait_engine {
            let state = app.state::<crate::state::AppState>();
            tauri::async_runtime::block_on(state.engine.wait()).expect("the engine starts");
        }
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        Demo {
            webview,
            app,
            _dir: dir,
        }
    }

    /// A mainnet demo on `dir`, offline: its vault takes no test KDF.
    pub(crate) fn mainnet_in(dir: tempfile::TempDir) -> Self {
        let edit = |launch: &mut LaunchOptions, _: &std::path::Path| {
            launch.network = DashNetwork::Mainnet;
            launch.sync = Some(false);
        };
        Self::start(dir, edit, true, KdfParams::FLOOR)
    }

    /// Quits the app and hands over its data root, for the next launch.
    pub(crate) fn quit(mut self) -> tempfile::TempDir {
        std::mem::replace(&mut self._dir, dw_testutil::private_tempdir())
    }

    /// Invokes `cmd` with `args` (a JSON object, camelCase keys).
    pub(crate) fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        invoke(&self.webview, self.app.invoke_key(), cmd, args)
    }

    /// [`Self::call`] from another thread, where the app itself can't go.
    pub(crate) fn caller(
        &self,
    ) -> impl Fn(&str, Value) -> Result<Value, Value> + Copy + Send + Sync + '_ {
        let (webview, key) = (&self.webview, self.app.invoke_key());
        move |cmd, args| invoke(webview, key, cmd, args)
    }

    /// The commands from here on reach what is behind the lock gate (`locked`), for a test of what a
    /// command itself does on a locked wallet: no page gets there.
    pub(crate) fn behind_lock_gate(&self) {
        let state = self.app.state::<crate::state::AppState>();
        state
            .lock_gate_off
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// `call`, which must succeed.
    pub(crate) fn ok(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd} failed: {e}"))
    }

    /// `call`, which must fail with an `AppError` of `code`.
    pub(crate) fn err(&self, cmd: &str, args: Value, code: &str) -> Value {
        let e = match self.call(cmd, args) {
            Ok(v) => panic!("{cmd} succeeded with {v}; expected {code}"),
            Err(e) => e,
        };
        assert_app_error(&e);
        assert_eq!(e["code"], code, "{cmd}: {e}");
        e
    }

    pub(crate) fn handle(&self) -> &tauri::AppHandle<MockRuntime> {
        self.app.handle()
    }

    /// Opens the launch network (regtest) offline.
    pub(crate) fn open(&self) -> Value {
        self.ok("open_network", json!({ "settings": offline_settings() }))
    }

    /// Every engine and shell event payload sent from now on.
    pub(crate) fn events(&self) -> Arc<std::sync::Mutex<Vec<String>>> {
        use tauri::Listener;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        for event in [crate::bridge::EVENT, crate::shell::EVENT] {
            let seen = Arc::clone(&seen);
            self.app.listen_any(event, move |e| {
                seen.lock().unwrap().push(e.payload().to_owned());
            });
        }
        seen
    }
}

/// [`Demo::call`] without the app, so several threads can invoke at once.
pub(crate) fn invoke(
    webview: &WebviewWindow<MockRuntime>,
    invoke_key: &str,
    cmd: &str,
    args: Value,
) -> Result<Value, Value> {
    let response = tauri::test::get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            // Tauri refuses a command from any other address than the one it serves the page on.
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: tauri::ipc::InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: invoke_key.to_string(),
        },
    );
    response.map(|b| b.deserialize::<Value>().expect("JSON result"))
}

/// `e` has the `AppError` shape and a code of the generated union.
pub(crate) fn assert_app_error(e: &Value) {
    let codes: HashSet<&str> = ErrorCode::all().iter().map(|c| c.as_str()).collect();
    let code = e["code"]
        .as_str()
        .unwrap_or_else(|| panic!("not an AppError: {e}"));
    assert!(codes.contains(code), "{code} is not in ErrorCode");
    assert!(e["message"].is_string(), "{e}");
    assert!(e.get("data").is_some(), "{e}");
}

/// Setup (`run_iteration` on the app `builder_with_vault` builds) returns
/// while the engine hook is still held. The gate is released before the
/// assertions, so a failed assert cannot leave the build thread parked.
/// `spv_state` over IPC is `starting` for that window, and the window-ready
/// mark is earlier than the engine.
#[test]
fn the_setup_hook_returns_before_the_engine_is_built() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    struct Release(Option<mpsc::Sender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }

    let (release_tx, release_rx) = mpsc::channel();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (snap_tx, snap_rx) = mpsc::channel::<(bool, Value, Option<Instant>, Option<Instant>)>();
    let (go_tx, go_rx) = mpsc::channel();
    let gate = Release(Some(release_tx));
    let finish = Release(Some(go_tx));

    let worker = std::thread::spawn(move || {
        crate::state::set_engine_start_hook(move || {
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
        });
        let demo = Demo::open_unready(|_, _| {});
        let (ready, window_at, engine_at) = {
            let state = demo.app.state::<crate::state::AppState>();
            (
                state.engine.is_ready(),
                state.engine.window_ready_at(),
                state.engine.engine_ready_at(),
            )
        };
        let spv = demo.ok("spv_state", json!({}));
        // Still held: closing must not wait for the build, and a bad
        // network name is rejected before the wait or a retry.
        assert_eq!(demo.ok("close_network", json!({})), json!(false));
        demo.err(
            "open_network",
            json!({ "network": "moon" }),
            "invalid_argument",
        );
        let _ = snap_tx.send((ready, spv, window_at, engine_at));
        let _ = go_rx.recv();
        {
            let state = demo.app.state::<crate::state::AppState>();
            let engine = tauri::async_runtime::block_on(state.engine.wait())
                .expect("the engine starts after the hold");
            let window_at = state.engine.window_ready_at().expect("window mark");
            let engine_at = state.engine.engine_ready_at().expect("engine mark");
            assert!(window_at < engine_at);
            let _ = engine;
        }
        assert_eq!(demo.open()["network"]["dirName"], "regtest");
    });

    let entered = entered_rx.recv_timeout(Duration::from_secs(20));
    let snap = snap_rx.recv_timeout(Duration::from_secs(20));
    drop(gate);
    assert!(entered.is_ok(), "the build thread did not start");
    let (ready, spv, window_at, engine_at) = snap.expect("setup waited for the engine");
    assert!(!ready, "setup built the engine before returning");
    assert_eq!(spv, json!("starting"));
    assert!(window_at.is_some(), "setup did not mark the window");
    assert!(
        engine_at.is_none(),
        "the engine was marked before setup returned"
    );
    drop(finish);
    worker.join().expect("setup thread");
}

#[test]
fn a_failed_engine_build_rejects_bad_network_without_retrying_and_closes_false() {
    crate::state::set_engine_start_hook(|| panic!("engine build failed"));
    let demo = Demo::open_unready(|_, _| {});
    {
        let state = demo.app.state::<crate::state::AppState>();
        assert!(tauri::async_runtime::block_on(state.engine.wait()).is_err());
        assert_eq!(state.engine.builds_started(), 1);
    }
    assert_eq!(demo.ok("close_network", json!({})), json!(false));
    demo.err(
        "open_network",
        json!({ "network": "moon" }),
        "invalid_argument",
    );
    {
        let state = demo.app.state::<crate::state::AppState>();
        assert_eq!(state.engine.builds_started(), 1);
    }
    assert_eq!(demo.open()["network"]["dirName"], "regtest");
    {
        let state = demo.app.state::<crate::state::AppState>();
        assert_eq!(state.engine.builds_started(), 2);
    }
}

/// About and Information read the stamped build version from
/// `launch_info`'s `buildVersion`.
#[test]
fn launch_info_returns_the_stamped_build_version() {
    let demo = Demo::new();
    let launch = demo.ok("launch_info", json!({}));
    assert_eq!(launch["buildVersion"], dw_engine::BUILD_VERSION, "{launch}");
}

#[test]
fn filter_retention_reaches_open_and_live_sessions_over_ipc() {
    use dw_engine::test_support::retains_block_filters;

    let demo = launched_on_mainnet();
    let mut settings = demo.ok("ui_settings", json!({}));
    assert_eq!(settings["retainBlockFilters"], false);
    settings["retainBlockFilters"] = json!(true);
    demo.ok("set_ui_settings", json!({ "settings": settings }));

    demo.ok("open_network", json!({}));
    let window = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    assert!(retains_block_filters(&window));
    drop(window);
    demo.ok("close_network", json!({}));

    demo.ok(
        "open_network",
        json!({ "network": "regtest", "settings": offline_settings() }),
    );
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    assert!(retains_block_filters(&session));
    settings["retainBlockFilters"] = json!(false);
    demo.ok("set_ui_settings", json!({ "settings": settings }));
    assert!(!retains_block_filters(&session));
}

#[test]
fn experimental_overrides_reach_open_and_live_sessions_over_ipc() {
    use dw_engine::ExperimentalFeature;

    let demo = launched_on_mainnet();
    let mut settings = demo.ok("ui_settings", json!({}));
    assert_eq!(settings["experimentalOverrides"], json!({}));
    settings["experimentalOverrides"] = json!({
        "mainnet": {
            "protxSending": true,
            "sharedMasternodeSends": true,
            "platformAddressSends": false
        },
        "regtest": {
            "protxSending": false,
            "shieldedSpends": true
        }
    });
    demo.ok("set_ui_settings", json!({ "settings": settings }));

    demo.ok("open_network", json!({}));
    let main_session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    assert!(main_session.feature_enabled(ExperimentalFeature::ProtxSending));
    assert!(main_session.feature_enabled(ExperimentalFeature::SharedMasternodeSends));
    assert!(!main_session.feature_enabled(ExperimentalFeature::PlatformAddressSends));
    // Live update via set_ui_settings updates the open session immediately.
    settings["experimentalOverrides"]["mainnet"]["protxSending"] = json!(false);
    demo.ok("set_ui_settings", json!({ "settings": settings }));
    assert!(!main_session.feature_enabled(ExperimentalFeature::ProtxSending));
    drop(main_session);
    demo.ok("close_network", json!({}));

    // Opening regtest applies regtest's overrides independently of mainnet's.
    demo.ok(
        "open_network",
        json!({ "network": "regtest", "settings": offline_settings() }),
    );
    let reg_session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    assert!(!reg_session.feature_enabled(ExperimentalFeature::ProtxSending));
    assert!(reg_session.feature_enabled(ExperimentalFeature::ShieldedSpends));
}

#[test]
fn engine_and_session_commands_over_ipc() {
    let demo = Demo::new();
    // Session commands before a network is open.
    demo.err("list_wallets", json!({}), "network_not_open");
    assert_eq!(demo.ok("active_network", json!({})), Value::Null);

    let launch = demo.ok("launch_info", json!({}));
    assert_eq!(launch["network"]["dirName"], "regtest");

    // Engine::open_network, with the renderer's settings over the launch's.
    let opened = demo.open();
    assert_eq!(opened["network"]["dirName"], "regtest");
    assert_eq!(opened["network"]["unitName"], "tDASH");
    assert_eq!(demo.ok("active_network", json!({}))["dirName"], "regtest");
    // Already active: the same session, settings ignored.
    assert_eq!(demo.ok("open_network", json!({})), opened);
    // Trust settings on mainnet and testnet come from launch flags only;
    // refused before the active session is touched.
    demo.err(
        "open_network",
        json!({ "network": "testnet", "settings": { "quorumUrl": "https://evil.example" } }),
        "invalid_argument",
    );
    assert_eq!(demo.ok("active_network", json!({}))["dirName"], "regtest");
    // An argument the binding parses itself.
    demo.err(
        "open_network",
        json!({ "network": "moon" }),
        "invalid_argument",
    );

    // Engine::existing_networks
    let networks = demo.ok("existing_networks", json!({}));
    assert!(
        networks
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["network"]["dirName"] == "regtest"),
        "{networks}"
    );

    // NetworkSession and Vault reads.
    assert_eq!(demo.ok("list_wallets", json!({})), json!([]));
    assert_eq!(demo.ok("lock_status", json!({})), opened["lock"]);
    assert!(demo.ok("sync_status", json!({}))["phases"].is_array());
    demo.err(
        "balance",
        json!({ "walletId": "not hex" }),
        "invalid_argument",
    );

    // Closing drops the active session.
    assert_eq!(demo.ok("close_network", json!({})), true);
    assert_eq!(demo.ok("close_network", json!({})), false);
    demo.err("lock_status", json!({}), "network_not_open");
}

#[test]
fn recover_in_fresh_folder_reaches_the_engine_only_after_a_refused_open() {
    let demo = Demo::new();
    let root = demo.app.state::<crate::state::AppState>().data_root.clone();
    demo.err("recover_in_fresh_folder", json!({}), "invalid_argument");
    demo.open();
    demo.err("recover_in_fresh_folder", json!({}), "invalid_argument");
    assert!(!root.join("network-folders.json").exists());
    assert!(!root.join("regtest-recovered-1").exists());
}

#[test]
fn a_missing_argument_is_tauris_refusal() {
    let demo = Demo::new();
    // A string, not an AppError.
    let e = demo.call("startup_mark", json!({})).unwrap_err();
    assert!(e.is_string(), "{e}");
    assert!(demo.ok("startup_mark", json!({ "mark": "test" })).is_u64());
}

/// Without the `selftest` feature (every release and packaged build) the
/// self-test's commands are not registered, even in an app whose launch
/// options ask for the self-test: Tauri answers "not found" (E0-13 D17).
#[cfg(not(feature = "selftest"))]
#[test]
fn a_build_without_the_selftest_feature_registers_no_selftest_command() {
    let demo = Demo::launched(|launch, dir| {
        launch.selftest = Some(dir.join("report.json"));
        launch.selftest_passphrase_file = Some(dir.join("passphrase"));
    });
    assert_eq!(crate::api::selftest::NAMES.len(), 6);
    for name in crate::api::selftest::NAMES {
        let e = demo.call(name, json!({})).unwrap_err();
        assert!(
            e.as_str().is_some_and(|e| e.contains("not found")),
            "{name}: {e}"
        );
    }
}

#[cfg(feature = "selftest")]
#[test]
fn the_selftest_commands_refuse_without_selftest() {
    let demo = Demo::new();
    demo.err(
        "selftest_checkpoint",
        json!({ "screen": "x" }),
        "app.not_selftest",
    );
    demo.err("ipc_bench_rows", json!({ "rows": 2 }), "app.not_selftest");
    demo.err("selftest_unlock", json!({}), "app.not_selftest");
}

#[cfg(feature = "selftest")]
#[test]
fn the_selftest_commands_run_under_selftest() {
    let demo = Demo::launched(|launch, dir| launch.selftest = Some(dir.join("report.json")));
    let page = demo.ok("ipc_bench_rows", json!({ "rows": 2 }));
    assert_eq!(page["rows"].as_array().map(Vec::len), Some(2), "{page}");
    assert_eq!(
        demo.ok("selftest_checkpoint", json!({ "screen": "x" })),
        Value::Null
    );
    // No passphrase file: the self-test cannot unlock.
    demo.err("selftest_unlock", json!({}), "app.selftest");
}

/// `--selftest-passphrase-file`: `selftest_unlock` unlocks the vault with
/// the file's first line, and a passphrase that no longer opens it fails as
/// `unlock` does.
#[cfg(feature = "selftest")]
#[test]
fn the_selftest_unlocks_with_the_passphrase_file() {
    let demo = Demo::launched(|launch, dir| {
        launch.selftest = Some(dir.join("report.json"));
        launch.selftest_passphrase_file = Some(dir.join("passphrase"));
        write_passphrase_file(&dir.join("passphrase"), "selftest pass\nignored\n", 0o600);
    });
    assert_eq!(demo.ok("launch_info", json!({}))["selftestUnlock"], true);
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "selftest pass" }));
    demo.ok("lock", json!({}));
    assert_eq!(demo.ok("selftest_unlock", json!({}))["state"], "unlocked");
    demo.ok(
        "change_passphrase",
        json!({ "oldPassphrase": "selftest pass", "newPassphrase": "other" }),
    );
    demo.ok("lock", json!({}));
    demo.err("selftest_unlock", json!({}), "vault.wrong_passphrase");
}

/// The passphrase file at `path`, with `mode` on Unix.
#[cfg(feature = "selftest")]
fn write_passphrase_file(path: &std::path::Path, text: &str, mode: u32) {
    std::fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = mode;
}

/// A passphrase file others can read is refused before the vault is
/// touched, with a code the self-test's report carries (E0-13 D16).
#[cfg(all(unix, feature = "selftest"))]
#[test]
fn the_selftest_refuses_a_passphrase_file_others_can_read() {
    let demo = Demo::launched(|launch, dir| {
        launch.selftest = Some(dir.join("report.json"));
        launch.selftest_passphrase_file = Some(dir.join("passphrase"));
        write_passphrase_file(&dir.join("passphrase"), "selftest pass\n", 0o644);
    });
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "selftest pass" }));
    demo.ok("lock", json!({}));
    let e = demo.err("selftest_unlock", json!({}), "app.selftest_passphrase_file");
    let message = e["message"].as_str().unwrap();
    assert!(message.contains("has mode 644"), "{message}");
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "locked");
}

/// A representative command of each facade, through the IPC handler: the
/// free functions, `Vault`, `NetworkSession`, `TxDraft`, `PreparedTx` and
/// `DashPay`.
#[test]
fn a_command_of_every_facade_over_ipc() {
    let demo = Demo::new();
    // Free functions; they need no session.
    let phrase = demo.ok(
        "generate_mnemonic",
        json!({ "wordCount": 12, "language": "english" }),
    );
    let phrase = phrase.as_str().unwrap().to_owned();
    assert_eq!(phrase.split(' ').count(), 12);
    let check = demo.ok("check_mnemonic", json!({ "phrase": phrase }));
    assert_eq!(check["checksum"], "valid", "{check}");
    assert_eq!(check["language"], "english", "{check}");
    assert!(demo.ok("fee_policy", json!({}))["minRelayPerKb"].is_u64());
    assert_eq!(
        demo.ok("check_username", json!({ "label": "alice" }))["valid"],
        true
    );
    assert_eq!(
        demo.ok(
            "is_coinjoin_internal",
            json!({ "txType": "coinJoinMixing" })
        ),
        true
    );
    let missing = demo.call(
        "read_backup_header",
        json!({ "path": "/nonexistent/dw-e0-13.backup" }),
    );
    assert_app_error(&missing.unwrap_err());

    demo.open();

    // Vault
    let vault = demo.ok("create_vault", json!({ "passphrase": "correct horse" }));
    assert_eq!(vault["encrypted"], true, "{vault}");

    // NetworkSession
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap().to_owned();
    assert_eq!(created["mnemonic"].as_str().unwrap().split(' ').count(), 12);
    let wallets = demo.ok("list_wallets", json!({}));
    assert_eq!(wallets.as_array().unwrap().len(), 1, "{wallets}");
    let address = demo.ok("current_receive_address", json!({ "walletId": wallet }));
    assert!(address["address"].is_string(), "{address}");

    // TxDraft, by handle
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
    assert_eq!(
        demo.ok("draft_wallet_id", json!({ "draft": draft })),
        wallet
    );
    demo.ok(
        "draft_set_recipients",
        json!({ "draft": draft, "recipients": [{
            "address": address["address"],
            "amount": 100_000,
            "subtractFeeFromAmount": false,
            "label": null,
            "message": null,
        }], "payee": null, "acceptEarlier": [] }),
    );
    // An empty wallet cannot fund it: an engine code, not a panic.
    assert_app_error(
        &demo
            .call("draft_estimate", json!({ "draft": draft }))
            .unwrap_err(),
    );
    assert_eq!(demo.ok("close_draft", json!({ "draft": draft })), true);
    demo.err(
        "draft_wallet_id",
        json!({ "draft": draft }),
        "app.unknown_handle",
    );

    // PreparedTx: only `draft_prepare` makes one, which needs funds; an
    // unknown handle is refused by the table.
    demo.err(
        "prepared_summary",
        json!({ "prepared": 1 }),
        "app.unknown_handle",
    );

    // NetworkSession::run_on_engine, through the console.
    let help = demo.ok(
        "console_execute",
        json!({ "walletId": null, "line": "help", "grantId": null }),
    );
    assert_eq!(help["isJson"], false, "{help}");
    demo.err(
        "console_execute",
        json!({ "line": "getbalance(\"" }),
        "console.parse_error",
    );
    let redacted = demo.ok(
        "console_redact",
        json!({ "line": "walletpassphrase \"secret\" 60" }),
    );
    assert!(!redacted.as_str().unwrap().contains("secret"), "{redacted}");

    // DashPay, of the new wallet; local state only (no Platform here).
    assert_eq!(
        demo.ok("identities", json!({ "walletId": wallet })),
        json!([])
    );
    // A wallet created here has no identity; Join waits for sync (BL-153).
    assert_eq!(
        demo.ok("dashpay_status", json!({ "walletId": wallet })),
        json!({ "kind": "noIdentity", "reason": "waitingForSync" })
    );
    // A lookup that gets no answer ends what an earlier one proved.
    let state = demo.state();
    let names = &state.proved_names;
    names.note_lookup("bob", Some("their identity"));
    demo.call(
        "resolve_user",
        json!({ "walletId": wallet, "username": "bob" }),
    )
    .unwrap_err();
    assert_eq!(names.of_identity("their identity"), None);
    // The engine's own refusal crosses with its code and typed data.
    let e = demo.err(
        "dashpay_sync_now",
        json!({ "walletId": wallet }),
        "platform.not_implemented",
    );
    assert_eq!(e["data"]["kind"], "call", "{e}");
    // The contacts read model (DP2-01) answers from memory.
    assert_eq!(
        demo.ok("dashpay_pending_setup_count", json!({ "walletId": wallet })),
        0
    );
    // The quorum provider (E0-10b): SPV only, before masternode sync too.
    // The developer toggle round-trips (a debug build takes it).
    assert_eq!(demo.ok("quorum_source", json!({})), "spv");
    let compat = demo.ok("protocol_compatibility", json!({}));
    assert_eq!(compat["networkVersion"], serde_json::Value::Null);
    assert!(compat["supportedVersion"].as_u64().unwrap() >= 13);
    assert_eq!(demo.ok("trusted_quorums_only", json!({})), false);
    demo.ok("set_trusted_quorums_only", json!({ "on": true }));
    assert_eq!(demo.ok("trusted_quorums_only", json!({})), true);
    demo.ok("set_trusted_quorums_only", json!({ "on": false }));
}

/// The vault and wallet flows whose arguments are tagged records or
/// several secrets of one type: a swap or a dropped field would compile.
#[test]
fn vault_and_wallet_flows_over_ipc() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "first" }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap().to_owned();
    let phrase = created["mnemonic"].as_str().unwrap().to_owned();
    let other_phrase = demo.ok(
        "generate_mnemonic",
        json!({ "wordCount": 12, "language": "english" }),
    );
    let imported = demo.ok(
        "import_wallet",
        json!({
            "mnemonic": other_phrase,
            "bip39Passphrase": "extra",
            "options": { "name": "Imported", "birthHeight": null, "coreCompat": false, "lookahead": null },
        }),
    );
    let imported = imported.as_str().unwrap().to_owned();
    assert_eq!(
        demo.ok("wallet_info", json!({ "walletId": imported }))["name"],
        "Imported"
    );

    // A wrong passphrase carries the attempt count.
    demo.ok("lock", json!({}));
    let e = demo.err(
        "unlock",
        json!({ "passphrase": "wrong" }),
        "vault.wrong_passphrase",
    );
    assert_eq!(e["data"]["kind"], "wrongPassphrase", "{e}");
    assert_eq!(e["data"]["failedAttempts"], 1, "{e}");
    demo.ok("unlock", json!({ "passphrase": "first" }));

    // authorize (tagged purpose and credential) → revealMnemonic.
    let reveal = |wallet: &str, passphrase: &str| {
        let grant = demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "revealSecret" },
                "walletId": wallet,
                "credential": { "kind": "passphrase", "passphrase": passphrase },
            }),
        );
        assert_eq!(grant["purpose"]["kind"], "revealSecret", "{grant}");
        demo.ok(
            "reveal_mnemonic",
            json!({ "walletId": wallet, "grantId": grant["id"] }),
        )
    };
    let shown = reveal(&wallet, "first");
    assert_eq!(shown["phrase"], phrase.as_str());
    assert_eq!(shown["bip39Passphrase"], "");
    let shown = reveal(&imported, "first");
    assert_eq!(shown["phrase"], other_phrase);
    assert_eq!(shown["bip39Passphrase"], "extra");

    // Forgot passphrase: the recovery phrase sets a new vault passphrase.
    demo.ok("lock", json!({}));
    let recovered = demo.ok(
        "recover_with_mnemonic",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "newPassphrase": "second",
        }),
    );
    assert!(
        recovered["status"]["encrypted"].as_bool().unwrap(),
        "{recovered}"
    );
    demo.ok("lock", json!({}));
    demo.err(
        "unlock",
        json!({ "passphrase": "first" }),
        "vault.wrong_passphrase",
    );
    demo.ok("unlock", json!({ "passphrase": "second" }));

    // removeWallet with a wipe grant.
    let wipe = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "wipe" },
            "walletId": imported,
            "credential": { "kind": "passphrase", "passphrase": "second" },
        }),
    );
    demo.ok(
        "remove_wallet",
        json!({ "walletId": imported, "grantId": wipe["id"] }),
    );
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        1
    );
}

/// "Require authentication for every payment" is enforced in Rust (Sol r1
/// F1): on an encrypted, unlocked vault, `spend`, `platformOp`,
/// `masternodeOp` and `governance` grants (MG-05 D11) need a credential
/// while it is on, and turning it either way needs one.
#[test]
fn payment_authentication_is_enforced_over_ipc() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let none = json!({ "kind": "unencrypted" });
    let pw = json!({ "kind": "passphrase", "passphrase": "pw" });
    let spend = json!({ "kind": "spend", "maxDuffs": 1000 });
    let platform = json!({ "kind": "platformOp", "maxDuffs": 1000, "maxCredits": "1000" });
    let masternode = json!({ "kind": "masternodeOp", "maxDuffs": 1000 });
    let governance = json!({ "kind": "governance" });
    let change = json!({ "kind": "changeCredential" });
    let authorize = |purpose: &Value, wallet: &Value, credential: &Value| json!({ "purpose": purpose, "walletId": wallet, "credential": credential });
    let refused = |demo: &Demo| {
        for purpose in [&spend, &platform, &masternode, &governance] {
            demo.err(
                "authorize",
                authorize(purpose, &wallet, &none),
                "vault.credential_required",
            );
        }
        demo.err(
            "authorize_set",
            json!({ "purposes": [platform, spend], "walletId": wallet, "credential": none }),
            "vault.credential_required",
        );
    };

    // Default is the signing window create_vault just opened. A payment at
    // or under the spend limit needs no passphrase; one over it does. A
    // masternode owner operation and a vote are not payments: they ask.
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.ok("authorize", authorize(&spend, &wallet, &none));
    demo.ok("authorize", authorize(&platform, &wallet, &none));
    for purpose in [&masternode, &governance] {
        demo.err(
            "authorize",
            authorize(purpose, &wallet, &none),
            "vault.credential_required",
        );
    }
    demo.ok(
        "authorize_set",
        json!({ "purposes": [platform, spend], "walletId": wallet, "credential": none }),
    );
    let over = json!({ "kind": "spend", "maxDuffs": 50_000_001 });
    demo.err(
        "authorize",
        authorize(&over, &wallet, &none),
        "vault.credential_required",
    );
    // Reveal and a credential change always need the passphrase.
    demo.err(
        "authorize",
        authorize(&json!({ "kind": "revealSecret" }), &wallet, &none),
        "vault.credential_required",
    );
    demo.err(
        "authorize",
        authorize(&change, &Value::Null, &none),
        "vault.credential_required",
    );
    // The passphrase still issues what the window does not.
    demo.ok("authorize", authorize(&over, &wallet, &pw));
    demo.ok("authorize", authorize(&spend, &wallet, &pw));
    demo.ok("authorize", authorize(&platform, &wallet, &pw));
    demo.ok("authorize", authorize(&masternode, &wallet, &pw));
    demo.ok("authorize", authorize(&governance, &wallet, &pw));
    // Sign message keeps the vault's own rule: no passphrase while unlocked.
    demo.ok(
        "authorize",
        authorize(&json!({ "kind": "signMessage" }), &wallet, &none),
    );

    // Sleep ends the window and leaves the vault unlocked.
    {
        use tauri::Manager;
        let session =
            tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
                .unwrap();
        session.vault().end_signing_window();
    }
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err(
        "authorize",
        authorize(&spend, &wallet, &none),
        "vault.credential_required",
    );
    // A passphrase unlock opens it again.
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", authorize(&spend, &wallet, &none));

    // Turning "ask every payment" on needs a credential: no changeCredential
    // grant without one, and no other grant stands in for it.
    demo.err(
        "authorize",
        authorize(&change, &Value::Null, &none),
        "vault.credential_required",
    );
    let spend_grant = demo.ok("authorize", authorize(&spend, &wallet, &pw))["id"].clone();
    demo.err(
        "set_payment_authentication",
        json!({ "on": false, "grantId": spend_grant }),
        "vault.grant_purpose_mismatch",
    );
    demo.err(
        "set_payment_authentication",
        json!({ "on": false, "grantId": "made-up" }),
        "vault.grant_invalid",
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    let grant = demo.ok("authorize", authorize(&change, &Value::Null, &pw))["id"].clone();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": true, "grantId": grant }),
    );

    // On: every payment needs the passphrase, including one the window would cover.
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    refused(&demo);

    // Turning it off needs a credential too, and the window applies again.
    demo.err(
        "set_payment_authentication",
        json!({ "on": false, "grantId": "made-up" }),
        "vault.grant_invalid",
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    let grant = demo.ok("authorize", authorize(&change, &Value::Null, &pw))["id"].clone();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": false, "grantId": grant }),
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    // Turning it on ended the window; a passphrase unlock opens one.
    demo.err(
        "authorize",
        authorize(&spend, &wallet, &none),
        "vault.credential_required",
    );
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", authorize(&spend, &wallet, &none));

    // Locked, the vault answers first, as without the setting.
    demo.ok("lock", json!({}));
    demo.err(
        "authorize",
        authorize(&spend, &wallet, &none),
        "vault.locked",
    );
}

/// A vault that stored no row (the old "ask every time" default) still asks
/// after the window exists. `"0"` was an explicit choice to stop asking, and
/// now means the window. Anything else asks. A vault this build creates
/// writes the window, so only that one starts without asking.
#[test]
fn an_absent_payment_auth_row_keeps_asking_after_upgrade() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let spend = json!({
        "purpose": { "kind": "spend", "maxDuffs": 1000 },
        "walletId": wallet,
        "credential": { "kind": "unencrypted" },
    });
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.ok("authorize", spend.clone());

    let session =
        tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
            .unwrap();
    let write = |value: Option<&str>| {
        tauri::async_runtime::block_on(
            session.set_payment_auth_row_for_test(value.map(str::to_owned)),
        )
        .unwrap();
    };

    write(None);
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    demo.err("authorize", spend.clone(), "vault.credential_required");

    write(Some("0"));
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend.clone());

    write(Some("garbage"));
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    demo.err("authorize", spend.clone(), "vault.credential_required");

    write(Some("1"));
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    write(Some("strict"));
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    write(Some("window"));
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// "Ask every payment" holds in the vault, not only in `authorize`: a
/// caller that asks the vault directly, past the IPC check, gets no
/// credential-free payment, after an unlock and after the network is
/// opened again from the stored choice.
#[test]
fn ask_every_payment_holds_for_a_caller_that_skips_the_ipc_check() {
    use dw_vault::{Credential, GrantPurpose, VaultError};
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"]
        .as_str()
        .unwrap()
        .to_owned();
    let wallet = crate::state::parse_wallet_id(&wallet).unwrap().0;
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "passphrase", "passphrase": "pw" },
        }),
    )["id"]
        .clone();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": true, "grantId": grant }),
    );
    let direct = || {
        let session =
            tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
                .unwrap();
        let v = session.vault();
        v.unlock(b"pw", dw_vault::UnlockScope::Full).unwrap();
        for purposes in [
            vec![GrantPurpose::Spend { max_duffs: 1000 }],
            vec![
                GrantPurpose::PlatformOp {
                    max_duffs: 0,
                    max_credits: 1000,
                },
                GrantPurpose::IdentityScan,
            ],
        ] {
            assert_eq!(
                v.authorize_set(&purposes, Some(&wallet), Credential::None)
                    .map(drop),
                Err(VaultError::CredentialRequired),
                "{purposes:?}"
            );
        }
        assert!(!v.signing_window_open());
    };
    direct();
    assert_eq!(demo.ok("close_network", json!({})), true);
    demo.open();
    direct();
}

/// logind's PrepareForSleep(true) ends the window and leaves the vault
/// unlocked. false does not. A passphrase unlock is what opens it again.
#[test]
fn prepare_for_sleep_ends_the_signing_window() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let spend = json!({
        "purpose": { "kind": "spend", "maxDuffs": 1000 },
        "walletId": wallet,
        "credential": { "kind": "unencrypted" },
    });
    demo.ok("authorize", spend.clone());
    crate::shell::sleep::apply_prepare_for_sleep(false, demo.handle());
    demo.ok("authorize", spend.clone());
    crate::shell::sleep::apply_prepare_for_sleep(true, demo.handle());
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err("authorize", spend.clone(), "vault.credential_required");
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// "Ask every payment" on: a no-credential payment that passed the check
/// while the vault was locked, then met an unlock before its grant was
/// issued, is refused. The unlock opened the signing window, but the
/// window does not stand in for the setting.
#[test]
fn an_unlock_between_check_and_issue_does_not_bypass_ask_every_payment() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.behind_lock_gate();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "passphrase", "passphrase": "pw" },
        }),
    )["id"]
        .clone();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": true, "grantId": grant }),
    );
    demo.ok("lock", json!({}));
    *demo
        .app
        .state::<crate::state::AppState>()
        .before_payment_issue
        .lock()
        .unwrap() = Some(Box::new(|v: &dw_vault::Vault| {
        v.unlock(b"pw", dw_vault::UnlockScope::Full).unwrap();
    }));
    demo.err(
        "authorize",
        json!({
            "purpose": { "kind": "spend", "maxDuffs": 1000 },
            "walletId": wallet,
            "credential": { "kind": "unencrypted" },
        }),
        "vault.credential_required",
    );
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
}

/// `authorize_platform_send` sizes the grant from the engine's quote: an
/// operation the engine never quoted is refused before the credential is
/// checked or any grant issued.
#[test]
fn a_platform_send_grant_needs_a_quoted_operation() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    for credential in [
        json!({ "kind": "passphrase", "passphrase": "pw" }),
        json!({ "kind": "passphrase", "passphrase": "wrong" }),
    ] {
        demo.err(
            "authorize_platform_send",
            json!({ "walletId": wallet, "operation": format!("op-{:032x}", 7), "credential": credential }),
            "invalid_argument",
        );
    }
}

/// A vault, a wallet and a quoted send of it (no network): the wallet's id,
/// the session and the operation.
fn quoted_send(
    demo: &Demo,
) -> (
    String,
    dw_engine::WalletId,
    std::sync::Arc<dw_engine::NetworkSession>,
    String,
) {
    use tauri::Manager;
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let id = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"]
        .as_str()
        .unwrap()
        .to_owned();
    let wallet: dw_engine::WalletId = id.parse().unwrap();
    let state = demo.app.state::<crate::state::AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let operation = session.quote_send_for_test(wallet, 1000);
    (id, wallet, session, operation)
}

fn send_grant_ask(wallet: &str, operation: &str) -> Value {
    json!({ "walletId": wallet, "operation": operation, "credential": { "kind": "passphrase", "passphrase": "pw" } })
}

/// A second `authorize_platform_send` for one operation revokes the grant
/// the first bound: it fails even an ordinary `platformOp` check, and the
/// new one passes.
#[test]
fn a_second_platform_send_grant_revokes_the_first() {
    let demo = Demo::new();
    let (id, wallet, session, operation) = quoted_send(&demo);
    let first = demo.ok("authorize_platform_send", send_grant_ask(&id, &operation))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = demo.ok("authorize_platform_send", send_grant_ask(&id, &operation))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let check = |g: &str| {
        session
            .vault()
            .check_grant(g, dw_vault::GrantKind::PlatformOp, Some(&wallet.0))
    };
    assert!(check(&first).is_err(), "the replaced grant is revoked");
    check(&second).expect("the bound grant is live");
}

/// A bind that fails after its grant was issued (the operation sent or
/// evicted in between) revokes that grant.
#[test]
fn a_failed_platform_send_bind_revokes_the_grant_it_issued() {
    use tauri::Manager;
    let demo = Demo::new();
    let (id, wallet, session, operation) = quoted_send(&demo);
    let state = demo.app.state::<crate::state::AppState>();
    let (seam, at_bind) = crate::state::Seam::new(true);
    *state.send_bind_seam.lock().unwrap() = Some(seam);
    let key = demo.app.invoke_key().to_string();
    let ask = send_grant_ask(&id, &operation);
    let (webview, key, state, session, operation) =
        (&demo.webview, &key, &state, &session, &operation);
    let refused = std::thread::scope(move |s| {
        let call = s.spawn(move || invoke(webview, key, "authorize_platform_send", ask));
        at_bind.arrived();
        *state.send_bind_seam.lock().unwrap() = None;
        session.forget_send_for_test(operation);
        at_bind.resume();
        call.join().unwrap()
    });
    assert_eq!(refused.unwrap_err()["code"], "invalid_argument");
    let issued = state
        .send_grant_issued
        .lock()
        .unwrap()
        .clone()
        .expect("a grant was issued");
    let live =
        session
            .vault()
            .check_grant(&issued, dw_vault::GrantKind::PlatformOp, Some(&wallet.0));
    assert!(live.is_err(), "the grant the bind refused is revoked");
}

/// On an unencrypted vault there is no credential to ask for: the setting
/// changes nothing and cannot be changed, so no value stored without a
/// credential carries over to the vault once encrypted. Creating it stores
/// no choice either, so it reads as "ask every payment".
#[test]
fn payment_authentication_needs_an_encrypted_vault() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "spend", "maxDuffs": 1000 },
            "walletId": wallet,
            "credential": { "kind": "unencrypted" },
        }),
    );
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "unencrypted" },
        }),
    )["id"]
        .clone();
    demo.err(
        "set_payment_authentication",
        json!({ "on": true, "grantId": grant }),
        "vault.not_encrypted",
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
}

/// Encrypts the unencrypted vault of `demo` with passphrase "pw" and
/// unlocks it.
fn encrypt_and_unlock(demo: &Demo) {
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "unencrypted" },
        }),
    )["id"]
        .clone();
    demo.ok(
        "encrypt_vault",
        json!({ "newPassphrase": "pw", "grantId": grant }),
    );
    demo.ok("unlock", json!({ "passphrase": "pw" }));
}

/// A no-credential payment of `wallet`, as the renderer asks it.
fn no_credential_spend(wallet: &Value) -> Value {
    json!({
        "purpose": { "kind": "spend", "maxDuffs": 1000 },
        "walletId": wallet,
        "credential": { "kind": "unencrypted" },
    })
}

/// A vault made without a passphrase and encrypted later starts on "ask
/// every payment": the user never chose the window for it. A window an
/// earlier build stored for it is not kept either.
#[test]
fn encrypting_a_vault_made_without_a_passphrase_asks_every_payment() {
    use tauri::Manager;
    for earlier_row in [None, Some("window")] {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
        if let Some(row) = earlier_row {
            let session = tauri::async_runtime::block_on(
                demo.app.state::<crate::state::AppState>().session(),
            )
            .unwrap();
            tauri::async_runtime::block_on(
                session.set_payment_auth_row_for_test(Some(row.to_owned())),
            )
            .unwrap();
        }
        encrypt_and_unlock(&demo);
        assert_eq!(
            demo.ok("payment_authentication", json!({})),
            true,
            "{earlier_row:?}"
        );
        demo.err(
            "authorize",
            no_credential_spend(&wallet),
            "vault.credential_required",
        );
        assert_eq!(
            demo.ok("quick_unlock_policy", json!({}))["signingWindowOpen"],
            false
        );
    }
}

/// A refused encrypt changes no payment choice: an encrypted vault on the
/// window stays on it after `vault.already_encrypted` (whatever the grant),
/// and a vault without a passphrase keeps its stored row after a grant that
/// is not a live change-credential grant.
#[test]
fn a_refused_encrypt_keeps_the_payment_choice() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.err(
        "encrypt_vault",
        json!({ "newPassphrase": "other", "grantId": "no such grant" }),
        "vault.already_encrypted",
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), false);

    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let session =
        tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
            .unwrap();
    tauri::async_runtime::block_on(session.set_payment_auth_row_for_test(Some("window".into())))
        .unwrap();
    demo.err(
        "encrypt_vault",
        json!({ "newPassphrase": "pw", "grantId": "no such grant" }),
        "vault.grant_invalid",
    );
    let stored = tauri::async_runtime::block_on(session.payment_authentication()).unwrap();
    assert!(!stored.on);
}

/// A recovery with the recovery phrase keeps "ask every payment" and the
/// window as the user had them, for the new vault it makes.
#[test]
fn a_recovery_keeps_the_payment_setting() {
    for on in [true, false] {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": "pw" }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let wallet = created["walletId"].clone();
        let grant = demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "changeCredential" },
                "walletId": null,
                "credential": { "kind": "passphrase", "passphrase": "pw" },
            }),
        )["id"]
            .clone();
        demo.ok(
            "set_payment_authentication",
            json!({ "on": on, "grantId": grant }),
        );
        demo.ok("lock", json!({}));
        demo.ok(
            "recover_with_mnemonic",
            json!({
                "walletId": wallet,
                "mnemonic": created["mnemonic"],
                "bip39Passphrase": "",
                "newPassphrase": "second",
            }),
        );
        assert_eq!(demo.ok("payment_authentication", json!({})), on, "{on}");
        if on {
            demo.err(
                "authorize",
                no_credential_spend(&wallet),
                "vault.credential_required",
            );
        } else {
            // A recovery without the old data key cannot read the sealed
            // limit, so the new vault's limit is 0 until it is set again.
            demo.err(
                "authorize",
                no_credential_spend(&wallet),
                "vault.credential_required",
            );
            let grant = demo.ok(
                "authorize",
                json!({
                    "purpose": { "kind": "changeCredential" },
                    "walletId": null,
                    "credential": { "kind": "passphrase", "passphrase": "second" },
                }),
            )["id"]
                .clone();
            demo.ok(
                "set_quick_unlock_spend_limit",
                json!({ "grantId": grant, "spendLimitDuffs": 10_000_000u64 }),
            );
            demo.ok("authorize", no_credential_spend(&wallet));
        }
    }
}

/// The window default is written after the vault exists: a failed write
/// does not fail the creation (a retry would find the vault there), and
/// the vault asks every payment.
#[test]
fn a_failed_default_write_does_not_fail_vault_creation() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    let session =
        tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
            .unwrap();
    session.fail_next_payment_auth_write_for_test();
    let status = demo.ok("create_vault", json!({ "passphrase": "pw" }));
    assert_eq!(status["state"], "unlocked", "{status}");
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
    demo.err(
        "authorize",
        no_credential_spend(&wallet),
        "vault.credential_required",
    );
    assert!(!session.vault().signing_window_allowed());
}

/// Sol r2 F1: the setting belongs to the vault. "Ask every payment", set
/// with the passphrase, does not carry over to a vault created after
/// `destroyVault`. The new one starts on the signing window.
#[test]
fn payment_authentication_does_not_outlive_its_vault() {
    let demo = Demo::new();
    demo.open();
    let pw = |p: &str| json!({ "kind": "passphrase", "passphrase": p });
    let none = json!({ "kind": "unencrypted" });
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let change = |credential: &Value| {
        demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": credential }),
        )["id"]
            .clone()
    };
    let grant = change(&pw("pw"));
    demo.ok(
        "set_payment_authentication",
        json!({ "on": true, "grantId": grant }),
    );
    assert_eq!(demo.ok("payment_authentication", json!({})), true);

    // "Delete All": the wallet, then the vault.
    let wipe = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": pw("pw") }),
    );
    demo.ok(
        "remove_wallet",
        json!({ "walletId": wallet, "grantId": wipe["id"] }),
    );
    demo.ok("destroy_vault", json!({ "credential": pw("pw") }));

    // A new vault starts on its own default, the window, not on the old
    // vault's choice. (One made without a passphrase and encrypted later
    // asks: `encrypting_a_vault_made_without_a_passphrase_asks_every_payment`.)
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    assert_eq!(demo.ok("payment_authentication", json!({})), false);
    demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "spend", "maxDuffs": 1000 }, "walletId": wallet, "credential": none }),
    );
}

/// Runs a no-credential spend `authorize` on its own thread up to its test
/// seam (the setting read, the grant not yet issued), runs `meanwhile`,
/// then lets it finish and returns its result. If `meanwhile` panics, the
/// seam's handle drops with it and `authorize` goes on, so the scope can
/// end; if `authorize` fails before the seam, the wait for it times out.
fn authorize_across(demo: &Demo, wallet: &Value, meanwhile: impl FnOnce()) -> Result<Value, Value> {
    use tauri::Manager;
    let state = demo.app.state::<crate::state::AppState>();
    let (seam, at_seam) = crate::state::Seam::new(true);
    *state.payment_seam.lock().unwrap() = Some(seam);
    let key = demo.app.invoke_key().to_string();
    let (webview, key, state) = (&demo.webview, &key, &state);
    std::thread::scope(move |s| {
        let call = s.spawn(move || {
            invoke(
                webview,
                key,
                "authorize",
                json!({
                    "purpose": { "kind": "spend", "maxDuffs": 1000 },
                    "walletId": wallet,
                    "credential": { "kind": "unencrypted" },
                }),
            )
        });
        at_seam.arrived();
        *state.payment_seam.lock().unwrap() = None;
        meanwhile();
        at_seam.resume();
        call.join().unwrap()
    })
}

/// Sol r2 F1b: a switch to "on" that completes while a no-credential
/// payment grant is between reading "off" and being issued refuses it.
#[test]
fn a_policy_change_during_authorize_applies_to_it() {
    let demo = Demo::new();
    demo.open();
    let pw = json!({ "kind": "passphrase", "passphrase": "pw" });
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let change = || {
        demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": pw }),
        )["id"]
            .clone()
    };
    let grant = change();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": false, "grantId": grant }),
    );
    // Unchanged meanwhile: off, the grant is issued.
    authorize_across(&demo, &wallet, || {}).expect("off: no credential needed");

    let grant = change();
    let refused = authorize_across(&demo, &wallet, || {
        demo.ok(
            "set_payment_authentication",
            json!({ "on": true, "grantId": grant }),
        );
    })
    .expect_err("issued under the old setting");
    assert_eq!(refused["code"], "vault.credential_required", "{refused}");
}

/// "Off", then a `changeCredential` grant for the switch back: the setup of
/// the Sol r3 F1b tests.
fn payment_auth_off(demo: &Demo) -> (Value, Value) {
    let pw = json!({ "kind": "passphrase", "passphrase": "pw" });
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let change = || {
        demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": pw }),
        )["id"]
            .clone()
    };
    let grant = change();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": false, "grantId": grant }),
    );
    (wallet, change())
}

/// Makes `setPaymentAuthentication` stop at `at` until the returned
/// handle resumes it (or is dropped).
fn pause_payment_set(demo: &Demo, at: crate::state::SetPause) -> crate::state::SeamHandle {
    use tauri::Manager;
    let state = demo.app.state::<crate::state::AppState>();
    let (seam, handle) = crate::state::Seam::new(true);
    *state.payment_set_pause.lock().unwrap() = Some((at, seam));
    handle
}

/// `setPaymentAuthentication` to "on" with `grant`, on its own thread.
fn switch_on<'s>(
    s: &'s std::thread::Scope<'s, '_>,
    webview: &'s WebviewWindow<MockRuntime>,
    key: &'s str,
    grant: &'s Value,
) -> std::thread::ScopedJoinHandle<'s, Result<Value, Value>> {
    s.spawn(move || {
        invoke(
            webview,
            key,
            "set_payment_authentication",
            json!({ "on": true, "grantId": grant }),
        )
    })
}

/// Sol r3 F1b, the reviewer's two-stage probe: a no-credential payment
/// grant read "off", then the switch to "on" is written and readable (the
/// setter stopped right after its write) before the grant is issued. It is
/// refused: the generation moved before the write.
#[test]
fn a_grant_issued_once_the_strict_value_is_readable_is_refused() {
    let demo = Demo::new();
    demo.open();
    let (wallet, grant) = payment_auth_off(&demo);
    let written = pause_payment_set(&demo, crate::state::SetPause::AfterWrite);
    let key = demo.app.invoke_key().to_string();
    let (demo, webview, key, grant) = (&demo, &demo.webview, key.as_str(), &grant);
    // `written` moves into the scope: a failure drops it, which lets the
    // setter go on, before the scope waits for its threads.
    std::thread::scope(move |s| {
        let mut setter = None;
        let result = authorize_across(demo, &wallet, || {
            setter = Some(switch_on(s, webview, key, grant));
            // Written; the setter has not returned.
            written.arrived();
        });
        written.resume();
        setter.unwrap().join().unwrap().expect("the switch");
        let refused = result.expect_err("issued once \"on\" was readable");
        assert_eq!(refused["code"], "vault.credential_required", "{refused}");
    });
    assert_eq!(demo.ok("payment_authentication", json!({})), true);
}

/// Sol r3 F1b: `authorize` reads the setting under the setter's gate. While
/// the setter has advanced the generation but not yet written "on", a
/// no-credential payment `authorize` that reached the gate waits, then
/// reads "on" and is refused; it cannot read "off" with the new generation
/// and keep its grant.
#[test]
fn authorize_waits_for_a_policy_write_in_progress() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    let (wallet, grant) = payment_auth_off(&demo);
    let bumped = pause_payment_set(&demo, crate::state::SetPause::AfterBump);
    let (seam, at_gate) = crate::state::Seam::new(false);
    *demo
        .app
        .state::<crate::state::AppState>()
        .payment_gate_seam
        .lock()
        .unwrap() = Some(seam);
    let key = demo.app.invoke_key().to_string();
    let (webview, key, grant, wallet) = (&demo.webview, key.as_str(), &grant, &wallet);
    std::thread::scope(move |s| {
        let setter = switch_on(s, webview, key, grant);
        bumped.arrived();
        let call = s.spawn(move || {
            invoke(
                webview,
                key,
                "authorize",
                json!({
                    "purpose": { "kind": "spend", "maxDuffs": 1000 },
                    "walletId": wallet,
                    "credential": { "kind": "unencrypted" },
                }),
            )
        });
        // At the gate. Only a wrong outcome depends on the sleep: a correct
        // `authorize` cannot pass the gate while the setter holds it.
        at_gate.arrived();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let early = call.is_finished();
        bumped.resume();
        setter.join().unwrap().expect("the switch");
        let result = call.join().unwrap();
        assert!(!early, "authorize read the setting mid-write: {result:?}");
        let refused = result.expect_err("read \"on\"");
        assert_eq!(refused["code"], "vault.credential_required", "{refused}");
    });
}

/// Sol r2 F1: a no-credential payment grant that read "off" for one vault
/// is refused when, by the time it is issued, another vault replaced it.
#[test]
fn a_vault_replaced_during_authorize_is_judged_by_its_own_setting() {
    let demo = Demo::new();
    demo.open();
    let pw = json!({ "kind": "passphrase", "passphrase": "pw" });
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let grant = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": pw }),
    )["id"]
        .clone();
    demo.ok(
        "set_payment_authentication",
        json!({ "on": false, "grantId": grant }),
    );
    let refused = authorize_across(&demo, &wallet, || {
        let wipe = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": pw }),
        );
        demo.ok(
            "remove_wallet",
            json!({ "walletId": wallet, "grantId": wipe["id"] }),
        );
        demo.ok("destroy_vault", json!({ "credential": pw }));
        // Encrypted and unlocked: it would take no credential if "off"
        // still applied.
        demo.ok("create_vault", json!({ "passphrase": "pw" }));
    })
    .expect_err("issued by another vault");
    assert_eq!(refused["code"], "vault.credential_required", "{refused}");
}

/// Sol r2 F3b: `lock` returns its report, and `lastLockReport` returns it
/// again from the app's memory of the `done` event (which the bridge keeps
/// before its queue, so an overflow cannot lose it; `bridge::tests`).
#[test]
fn the_last_lock_report_is_kept_for_its_network() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.behind_lock_gate();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    assert_eq!(demo.ok("last_lock_report", json!({})), Value::Null);
    let report = demo.ok("lock", json!({}));
    assert_eq!(report["status"]["state"], "locked");
    assert_eq!(report["flows"], json!([]));
    assert_eq!(report["flowsOmitted"], 0);
    assert_eq!(demo.ok("last_lock_report", json!({})), report);

    // A lock report the engine sends, with flows, is what the query reads.
    let state = demo.app.state::<crate::state::AppState>();
    let sink = crate::bridge::TauriSink::new(demo.app.handle().clone(), Arc::clone(&state.memory))
        .unwrap();
    dw_engine::EventSink::emit(
        &sink,
        dw_engine::EngineEvent::LockProgress {
            network: dw_engine::DashNetwork::Regtest,
            phase: dw_engine::platform::LockPhase::Done(dw_engine::platform::LockReport {
                status: tauri::async_runtime::block_on(state.session())
                    .unwrap()
                    .vault()
                    .status(),
                flows: vec![dw_engine::platform::FlowReport {
                    lease: "0123abcd".into(),
                    wallet_id: "ab".repeat(32),
                    flow: dw_engine::platform::FlowKind::TopUp,
                    outcome: dw_engine::platform::FlowOutcome::MaybeSent,
                    artifacts: vec![(
                        "topup/1/funding".into(),
                        dw_engine::platform::FlowOutcome::MaybeSent,
                    )],
                }],
            }),
        },
    );
    let kept = demo.ok("last_lock_report", json!({}));
    assert_eq!(kept["flows"][0]["outcome"], "maybeSent", "{kept}");
    assert_eq!(
        kept["flows"][0]["artifacts"][0]["artifact"],
        "topup/1/funding"
    );
    // A new session of the network starts without one.
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(demo.ok("last_lock_report", json!({})), Value::Null);
}

/// The console's approval of a payment with the fee taken out of its amount
/// is for what the payee gets as it was asked for: coins that make that
/// another amount before the line runs again sign nothing under it.
#[test]
fn a_console_payment_pays_only_what_its_approval_said() {
    const TO: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap().to_owned();
    let credit = |seed: u8, duffs: u64| {
        tauri::async_runtime::block_on(async {
            let session = demo.state().session().await.unwrap();
            let id = crate::state::parse_wallet_id(&wallet).unwrap();
            dw_engine::test_support::credit_confirmed_coin(&session, id, seed, duffs)
                .await
                .unwrap()
        })
    };
    credit(1, 200_000_000);
    let run = |grant: Option<&Value>| {
        demo.call(
            "console_execute",
            json!({ "walletId": wallet, "line": format!("sendtoaddress {TO} 0.5 \"\" \"\" true"), "grantId": grant }),
        )
    };
    let approve = || {
        let asked = run(None).unwrap_err();
        assert_eq!(asked["code"], "console.authorization_required", "{asked}");
        let purpose = asked["data"]["purpose"].clone();
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": purpose, "walletId": wallet, "credential": { "kind": "unencrypted" } }),
        );
        assert_eq!(grant["purpose"], purpose);
        (purpose, grant["id"].clone())
    };
    let (purpose, grant) = approve();
    assert_eq!(purpose["to"]["amountDuffs"], 50_000_000, "{purpose}");
    let gets = purpose["to"]["receivedDuffs"].as_u64().unwrap();
    assert!(gets < 50_000_000, "{purpose}");
    assert_eq!(purpose["maxDuffs"], 50_000_000, "{purpose}");

    // One coin of exactly the amount leaves no change: a smaller fee.
    credit(2, 50_000_000);
    let refused = run(Some(&grant)).unwrap_err();
    assert_eq!(refused["code"], "send.grant_invalid", "{refused}");
    // Asked again it is approved for what the payee gets now, and signed.
    let (again, grant) = approve();
    assert!(again["to"]["receivedDuffs"].as_u64().unwrap() > gets);
    let unsent = run(Some(&grant)).unwrap_err();
    assert_eq!(unsent["code"], "send.no_peers", "{unsent}");
}

/// Sol r1 F2: two prepares race for the last prepared handle (63 taken).
/// Exactly one gets past the cap; the other fails with
/// `app.too_many_handles` before its grant is redeemed. Reservations of
/// prepares that fail, of closed drafts and of an ended session are given
/// back.
#[test]
fn the_last_prepared_handle_goes_to_one_prepare() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet: dw_engine::WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet.to_string() }));
    let draft_id = draft.as_u64().unwrap();
    let state = demo.app.state::<crate::state::AppState>();
    let to = demo.ok(
        "current_receive_address",
        json!({ "walletId": wallet.to_string() }),
    );
    demo.ok(
        "draft_set_recipients",
        json!({ "draft": draft_id, "recipients": [{
            "address": to["address"],
            "amount": 100_000,
            "subtractFeeFromAmount": false,
            "label": null,
            "message": null,
        }], "payee": null, "acceptEarlier": [] }),
    );
    let grant = || {
        demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "payment", "maxDuffs": 110_000, "to": { "kind": "draft", "draft": draft_id, "receivedDuffs": 100_000 } },
                "walletId": wallet.to_string(),
                "credential": { "kind": "unencrypted" },
            }),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let grants = [grant(), grant()];
    // 63 handles taken: reservations count against the cap as open
    // handles do (this wallet has no coins to prepare real ones).
    let taken: Vec<_> = (1..crate::state::SendHandles::MAX)
        .map(|_| state.sends.reserve_prepared(draft_id).unwrap())
        .collect();
    // Both prepares wait at the barrier inside their async commands, each
    // on its own runtime worker (Tauri's runtime has one per core).
    *state.sends.reserve_barrier.lock().unwrap() = Some(Arc::new(std::sync::Barrier::new(2)));
    let key = demo.app.invoke_key().to_string();
    let results: Vec<Result<Value, Value>> = std::thread::scope(|s| {
        let calls: Vec<_> = grants
            .iter()
            .map(|g| {
                let (webview, key) = (&demo.webview, &key);
                s.spawn(move || {
                    invoke(
                        webview,
                        key,
                        "draft_prepare",
                        json!({ "draft": draft_id, "grantId": g }),
                    )
                })
            })
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect()
    });
    *state.sends.reserve_barrier.lock().unwrap() = None;
    let full: Vec<bool> = results
        .iter()
        .map(|r| r.as_ref().unwrap_err()["code"] == "app.too_many_handles")
        .collect();
    assert_eq!(full.iter().filter(|f| **f).count(), 1, "{results:?}");
    // The loser's grant was not redeemed: it is still good for the payment.
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let loser = &grants[full.iter().position(|f| *f).unwrap()];
    session
        .vault()
        .check_grant(loser, dw_vault::GrantKind::Payment, Some(&wallet.0))
        .expect("the loser's grant is unspent");
    // The winner's prepare failed (no coins): its reservation went back.
    let last = state.sends.reserve_prepared(draft_id).expect("the 64th");
    assert_eq!(
        state
            .sends
            .reserve_prepared(draft_id)
            .err()
            .unwrap()
            .code_str(),
        "app.too_many_handles"
    );
    // Closing the draft gives back its reservations; the session's end too.
    drop(last);
    demo.ok("close_draft", json!({ "draft": draft }));
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet.to_string() }));
    let draft_id = draft.as_u64().unwrap();
    let again: Vec<_> = (0..crate::state::SendHandles::MAX)
        .map(|_| state.sends.reserve_prepared(draft_id).unwrap())
        .collect();
    drop(taken);
    demo.ok("close_network", json!({}));
    demo.open();
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet.to_string() }));
    let fresh = state.sends.reserve_prepared(draft.as_u64().unwrap());
    assert!(fresh.is_ok(), "the ended session's reservations are gone");
    drop(again);
}

/// A draft made from a session that closed meanwhile is not stored.
#[test]
fn handles_belong_to_their_session() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet: dw_engine::WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
    let state = demo.app.state::<crate::state::AppState>();
    let (session, epoch) =
        tauri::async_runtime::block_on(state.session_and_epoch()).expect("session");
    let draft = session.new_tx_draft(wallet).expect("draft");
    let handle = demo.ok("new_tx_draft", json!({ "walletId": wallet.to_string() }));
    // Switching the network drops the handles and starts a new epoch.
    demo.ok("close_network", json!({}));
    demo.open();
    let e = state.sends.insert_draft(epoch, draft).unwrap_err();
    assert_eq!(e.code_str(), "network_not_open");
    demo.err(
        "draft_wallet_id",
        json!({ "draft": handle }),
        "app.unknown_handle",
    );
}

/// The `.dwl` files of the link stash under `root`, with their text.
fn stash_files(root: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
    let mut found = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "dwl") {
                let text = std::fs::read_to_string(&path).unwrap();
                found.push((path, text));
            }
        }
    }
    found
}

/// DP5-01's acceptance: links opened before any wallet (or vault) exists
/// are kept, survive a restart, are sealed when the vault is created, and
/// are offered after onboarding: a payment once, an invitation by id only,
/// never its text, until it is dismissed.
#[test]
fn links_opened_before_a_wallet_survive_onboarding() {
    const ADDR: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
    const SECRET: &str = "cPlantedInvitationSecret1";
    let pay = format!("dash:{ADDR}?amount=0.25&label=Coffee");
    let invite = format!("dashpay://invite?du=alice&pk={SECRET}&assetlocktx=00");
    let regtest = json!({ "network": "regtest" });
    let demo = Demo::launched(|launch, _| launch.links = vec![pay.clone(), invite.clone()]);
    demo.behind_lock_gate();
    demo.open();
    let routes = demo.ok("take_links", regtest.clone());
    assert_eq!(routes[0]["kind"], "saved", "{routes}");
    assert_eq!(routes[0]["link"]["kind"], "payment");
    assert_eq!(routes[1]["kind"], "invitation", "{routes}");
    let pay_id = routes[0]["link"]["id"].as_str().unwrap().to_owned();
    let invite_id = routes[1]["linkId"].as_str().unwrap().to_owned();
    assert!(!routes.to_string().contains(SECRET) && !routes.to_string().contains(ADDR));
    // The same link again is the same entry.
    let again = demo.ok("route_link", json!({ "network": "regtest", "text": pay }));
    assert_eq!(again["link"]["id"], pay_id);

    // Before a vault exists, a 0600 file holds the text (DASHPAY §2.9).
    let root = demo._dir.path().to_owned();
    let files = stash_files(&root);
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.iter().any(|(_, t)| t.contains(ADDR)));
    #[cfg(unix)]
    for (path, _) in &files {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{path:?}");
    }

    // A restart: a new app on a data root holding only the stash. (A mock
    // app's state, and with it the instance lock, outlives its drop.)
    let first = demo;
    let dir = dw_testutil::private_tempdir();
    for (path, _) in &files {
        let to = dir.path().join(path.strip_prefix(&root).unwrap());
        let mut mkdir = std::fs::DirBuilder::new();
        mkdir.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut mkdir, 0o700);
        mkdir.create(to.parent().unwrap()).unwrap();
        std::fs::copy(path, &to).unwrap();
    }
    let root = dir.path().to_owned();
    let demo = Demo::launched_in(dir, |_, _| {});
    demo.behind_lock_gate();
    drop(first);
    demo.open();
    let kept = demo.ok("stashed_links", json!({}));
    assert_eq!(kept.as_array().unwrap().len(), 2, "{kept}");
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    for (path, text) in stash_files(&root) {
        assert!(
            !text.contains(ADDR) && !text.contains(SECRET),
            "{path:?}: {text}"
        );
    }
    demo.ok("create_wallet", json!({ "wordCount": 12 }));

    // Locked, nothing is handed out and nothing is lost.
    demo.ok("lock", json!({}));
    assert_eq!(demo.ok("stashed_links", json!({})), kept);
    demo.err(
        "open_stashed_link",
        json!({ "linkId": pay_id }),
        "platform.signer_unavailable",
    );
    demo.ok("unlock", json!({ "passphrase": "pw" }));

    let opened = demo.ok("open_stashed_link", json!({ "linkId": pay_id }));
    assert_eq!(opened["kind"], "pay", "{opened}");
    assert_eq!(opened["uri"]["address"], ADDR);
    assert_eq!(opened["uri"]["amount"], 25_000_000);
    // Taken once.
    assert_eq!(
        demo.ok("open_stashed_link", json!({ "linkId": pay_id })),
        Value::Null
    );
    // An invitation is offered by id and stays.
    let invitation = json!({ "kind": "invitation", "linkId": invite_id });
    assert_eq!(
        demo.ok("open_stashed_link", json!({ "linkId": invite_id })),
        invitation
    );
    assert_eq!(
        demo.ok("open_stashed_link", json!({ "linkId": invite_id })),
        invitation
    );
    let left = demo.ok("stashed_links", json!({}));
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["kind"], "invitation");
    // Locked: an invitation is still offered by id (nothing is opened),
    // and Remove still works (review r1 #6, #7).
    demo.ok("lock", json!({}));
    assert_eq!(
        demo.ok("open_stashed_link", json!({ "linkId": invite_id })),
        invitation
    );
    demo.ok("dismiss_stashed_link", json!({ "linkId": invite_id }));
    assert_eq!(demo.ok("stashed_links", json!({})), json!([]));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    assert!(stash_files(&root).is_empty());
    demo.err(
        "open_stashed_link",
        json!({ "linkId": "nope" }),
        "invalid_argument",
    );
    // With a wallet, a payment link routes at once.
    let routed = demo.ok("route_link", json!({ "network": "regtest", "text": pay }));
    assert_eq!(routed["kind"], "pay", "{routed}");
}

/// U-01: links among the launch arguments wait in the shell until the
/// renderer takes them, routed for its network; `route_link` routes typed
/// text the same way; `shell_sync` reaches the native menus.
#[test]
fn launch_links_wait_for_take_links() {
    const ADDR: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
    let demo = Demo::launched(|launch, _| {
        launch.links = vec![
            format!("dash:{ADDR}?amount=0.5&label=Launch"),
            "dashpay://invite?du=alice&pk=secret".into(),
        ];
    });
    demo.err(
        "take_links",
        json!({ "network": "moon" }),
        "invalid_argument",
    );
    let routes = demo.ok("take_links", json!({ "network": "regtest" }));
    assert_eq!(
        routes,
        json!([
            {
                "kind": "pay",
                "uri": { "address": ADDR, "amount": 50_000_000, "label": "Launch", "message": null, "memo": null },
                "username": null,
            },
        ])
    );
    // No network is open, so there is no stash to keep the invitation in:
    // it never reaches the renderer bare (DP5-01 D3) and waits in the queue
    // until a take has the network's session (review r1 #8).
    assert_eq!(
        demo.ok("take_links", json!({ "network": "regtest" })),
        json!([])
    );
    demo.open();
    let routes = demo.ok("take_links", json!({ "network": "regtest" }));
    assert_eq!(routes[0]["kind"], "invitation", "{routes}");
    assert_eq!(routes[0]["linkId"].as_str().map(str::len), Some(32));
    assert_eq!(routes.as_array().map(Vec::len), Some(1));
    assert_eq!(
        demo.ok("take_links", json!({ "network": "regtest" })),
        json!([])
    );
    assert_eq!(
        demo.ok(
            "route_link",
            json!({ "network": "regtest", "text": "dashwallet://scanqr" })
        ),
        json!({ "kind": "scanQr" })
    );
    let long = format!("dash:{ADDR}?label={}", "x".repeat(5000));
    assert_eq!(
        demo.ok("route_link", json!({ "network": "regtest", "text": long }))["reason"]["kind"],
        "tooLong"
    );
    use tauri::Manager;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    demo.app
        .state::<crate::state::AppState>()
        .shell
        .on_sync(Box::new(move |s| sink.lock().unwrap().push(s)));
    demo.ok(
        "shell_sync",
        json!({ "sync": { "discreet": true, "canLock": false, "secretShown": true } }),
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [crate::shell::ShellSync {
            discreet: true,
            can_lock: false,
            secret_shown: true,
        }]
    );
}

/// U-02 D27: `shell_sync` answers only once the content protection is in
/// effect, and refuses with `app.screen_protection` when it could not be
/// applied: the renderer shows no secret before, or without, it.
#[test]
fn shell_sync_answers_once_the_protection_is_in_effect() {
    use tauri::Manager;
    let demo = Demo::new();
    let shell = Arc::clone(&demo.app.state::<crate::state::AppState>().shell);
    let applied = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&applied);
    shell.on_protect(Box::new(move |on| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sink = Arc::clone(&sink);
        // The platform takes its time: the answer still waits for it.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            sink.lock().unwrap().push(on);
            let _ = tx.send(Ok(()));
        });
        rx
    }));
    let sync = |secret_shown: bool| json!({ "sync": { "discreet": false, "canLock": false, "secretShown": secret_shown } });
    demo.ok("shell_sync", sync(true));
    assert_eq!(*applied.lock().unwrap(), [true]);
    demo.ok("shell_sync", sync(false));
    assert_eq!(*applied.lock().unwrap(), [true, false]);

    // The main thread never ran the change, or the platform refused it.
    shell.on_protect(Box::new(|_| tokio::sync::oneshot::channel().1));
    demo.err("shell_sync", sync(true), "app.screen_protection");
    shell.on_protect(Box::new(|_| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(Err("refused".to_owned()));
        rx
    }));
    demo.err("shell_sync", sync(true), "app.screen_protection");

    // Linux: the platform has no capture exclusion.
    shell.on_protect(Box::new(|on| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(if on {
            Err("unsupported: not available".to_owned())
        } else {
            Ok(())
        });
        rx
    }));
    demo.err("shell_sync", sync(true), "app.screen_capture_unavailable");
    demo.ok("shell_sync", sync(false));
}

/// U-05 D2: files come from the user's choice in the OS dialog, which the
/// shell shows: the commands read and write only the path it answered with,
/// and `null` is a cancel.
#[test]
fn files_go_through_the_dialog_the_user_answers() {
    use crate::shell::files::{FilePurpose, FileRequest};
    use tauri::Manager;
    let demo = Demo::new();
    let shell = Arc::clone(&demo.app.state::<crate::state::AppState>().shell);
    // No dialog at all: an error, never a silent cancel.
    demo.err("open_file", json!({ "purpose": "psbt" }), "app.file_dialog");

    let dir = dw_testutil::private_tempdir();
    let answer = Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
    let asked = Arc::new(std::sync::Mutex::new(Vec::<FileRequest>::new()));
    let (a, q) = (Arc::clone(&answer), Arc::clone(&asked));
    shell.on_choose(Box::new(move |request| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        q.lock().unwrap().push(request);
        let _ = tx.send(a.lock().unwrap().clone());
        rx
    }));
    let choose = |path: Option<&std::path::Path>| *answer.lock().unwrap() = path.map(Into::into);

    // A shared-masternode file or a standby dissolution never reaches the renderer: refused
    // before any dialog.
    for purpose in ["sharedMasternodeMessage", "standbyDissolution"] {
        demo.err(
            "open_file",
            json!({ "purpose": purpose }),
            "invalid_argument",
        );
        demo.err(
            "choose_file_path",
            json!({ "purpose": purpose, "save": false }),
            "invalid_argument",
        );
    }
    assert!(asked.lock().unwrap().is_empty());
    // Cancelled.
    assert_eq!(
        demo.ok("open_file", json!({ "purpose": "psbt" })),
        Value::Null
    );
    let psbt = dir.path().join("in.psbt");
    std::fs::write(&psbt, b"psbt\xffxyz").unwrap();
    choose(Some(&psbt));
    assert_eq!(
        demo.ok("open_file", json!({ "purpose": "psbt" })),
        json!({ "name": "in.psbt", "data": "cHNidP94eXo=" })
    );

    let out = dir.path().join("out.csv");
    choose(Some(&out));
    let saved = demo.ok(
        "save_file_as",
        json!({ "purpose": "csv", "suggestedName": "Addresses.csv", "data": "YSxi" }),
    );
    assert_eq!(saved, json!(out.to_str().unwrap()));
    assert_eq!(std::fs::read(&out).unwrap(), b"a,b");
    demo.err(
        "save_file_as",
        json!({ "purpose": "csv", "suggestedName": "x.csv", "data": "not base64!" }),
        "invalid_argument",
    );
    assert_eq!(
        demo.ok(
            "choose_file_path",
            json!({ "purpose": "walletBackup", "save": true, "suggestedName": "Everyday.dwbackup" })
        ),
        json!(out.to_str().unwrap())
    );
    // Activity's export: its own purpose, and a typed extension the dialog doubled is collapsed.
    let doubled = dir.path().join("history.csv.csv");
    choose(Some(&doubled));
    let saved = demo.ok(
        "save_file_as",
        json!({ "purpose": "historyCsv", "suggestedName": "DashPay Desktop history 2026-11-03.csv", "data": "YSxi" }),
    );
    let collapsed = dir.path().join("history.csv");
    assert_eq!(saved, json!(collapsed.to_str().unwrap()));
    assert_eq!(std::fs::read(&collapsed).unwrap(), b"a,b");
    assert!(!doubled.exists());
    // The dialog asked nothing about `history.csv.csv`, which was not there: collapsing onto the
    // `history.csv` that is there would replace it without the OS's question, so the path stays.
    choose(Some(&doubled));
    let saved = demo.ok(
        "save_file_as",
        json!({ "purpose": "historyCsv", "suggestedName": "DashPay Desktop history 2026-11-03.csv", "data": "eCx5" }),
    );
    assert_eq!(saved, json!(doubled.to_str().unwrap()));
    assert_eq!(std::fs::read(&collapsed).unwrap(), b"a,b");
    assert_eq!(std::fs::read(&doubled).unwrap(), b"x,y");
    // The same through the dialog-alone command the engine's writers use.
    let backup = dir.path().join("a.dwbackup");
    std::fs::write(&backup, b"keep").unwrap();
    let backup_doubled = dir.path().join("a.dwbackup.dwbackup");
    choose(Some(&backup_doubled));
    assert_eq!(
        demo.ok(
            "choose_file_path",
            json!({ "purpose": "walletBackup", "save": true, "suggestedName": "a.dwbackup" })
        ),
        json!(backup_doubled.to_str().unwrap())
    );
    assert_eq!(std::fs::read(&backup).unwrap(), b"keep");
    let asked = asked.lock().unwrap();
    let seen: Vec<_> = asked
        .iter()
        .map(|r| (r.purpose, r.save, r.suggested_name.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            (FilePurpose::Psbt, false, None),
            (FilePurpose::Psbt, false, None),
            (FilePurpose::Csv, true, Some("Addresses.csv")),
            (FilePurpose::WalletBackup, true, Some("Everyday.dwbackup")),
            (
                FilePurpose::HistoryCsv,
                true,
                Some("DashPay Desktop history 2026-11-03.csv")
            ),
            (
                FilePurpose::HistoryCsv,
                true,
                Some("DashPay Desktop history 2026-11-03.csv")
            ),
            (FilePurpose::WalletBackup, true, Some("a.dwbackup")),
        ],
        "a bad payload is refused before any dialog"
    );
}

/// `--selftest-link-trace`: the shell records each launch link's scheme
/// and the renderer each route, never the link's text.
#[cfg(feature = "selftest")]
#[test]
fn the_link_trace_records_schemes_and_routes() {
    let demo = Demo::launched(|launch, dir| {
        launch.selftest_link_trace = Some(dir.join("trace"));
        launch.links = vec!["dashpay://user?id=secretish&username=bob".into()];
    });
    assert_eq!(demo.ok("launch_info", json!({}))["selftestLinkTrace"], true);
    demo.ok(
        "selftest_link_routed",
        json!({ "route": "rejected notALink" }),
    );
    let trace = std::fs::read_to_string(demo._dir.path().join("trace")).unwrap();
    assert_eq!(trace, "received launch dashpay\nrouted rejected notALink\n");
    assert!(!trace.contains("secretish"));
}

#[cfg(feature = "selftest")]
#[test]
fn the_link_trace_command_refuses_without_the_option() {
    Demo::new().err(
        "selftest_link_routed",
        json!({ "route": "pay" }),
        "app.not_selftest",
    );
}

/// E1 r2: a close the engine refused leaves its session open, and the app
/// keeps it active with its handles, whichever the refusal
/// (`shielded_spend_unresolved`, or `wallet` while a wallet is still
/// opening); a close that ended the session drops both.
#[test]
fn a_refused_close_keeps_the_active_session() {
    use tauri::Manager;
    let demo = Demo::new();
    demo.open();
    let state = demo.app.state::<crate::state::AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let refusals = || {
        [
            dw_engine::EngineError::ShieldedSpendUnresolved,
            dw_engine::EngineError::Wallet(
                "a wallet is still opening; close the network once it is open".into(),
            ),
        ]
    };
    for (refusal, same) in refusals().into_iter().zip(refusals()) {
        let code = crate::error::AppError::from(same).code;
        let mut slot = Some(Arc::clone(&session));
        let closed = crate::api::network::close_active(&state, &mut slot, Err(refusal));
        assert_eq!(closed.unwrap_err().code, code);
        assert!(slot.is_some(), "the session stays active");
    }
    assert!(tauri::async_runtime::block_on(state.session()).is_ok());

    // Closed in the engine: a failure then still drops it.
    assert!(
        tauri::async_runtime::block_on(
            state
                .engine
                .ready()
                .unwrap()
                .close_network(DashNetwork::Regtest)
        )
        .unwrap()
    );
    assert!(!session.is_open());
    let mut slot = Some(session);
    let closed = crate::api::network::close_active(
        &state,
        &mut slot,
        Err(dw_engine::EngineError::Internal(
            "the close task ended".into(),
        )),
    );
    assert!(closed.is_err());
    assert!(slot.is_none());
}

/// A launch on mainnet with no network flag (so not pinned) and no SPV. The
/// windows' sessions open with unreachable local endpoints (a test seam): a
/// test reaches no public DAPI or quorum service.
pub(crate) fn launched_on_mainnet() -> Demo {
    launched_on_mainnet_with_sync(Some(false))
}

fn launched_on_mainnet_with_sync(sync: Option<bool>) -> Demo {
    let demo = Demo::launched(|launch, _| {
        launch.network = DashNetwork::Mainnet;
        launch.network_given = false;
        launch.sync = sync;
    });
    *demo.state().test_endpoints.lock().unwrap() = Some(crate::api::network::SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    demo
}

impl Demo {
    pub(crate) fn state(&self) -> tauri::State<'_, crate::state::AppState> {
        use tauri::Manager;
        self.app.state::<crate::state::AppState>()
    }

    fn data_root(&self) -> std::path::PathBuf {
        self.state().data_root.clone()
    }

    fn active(&self) -> Value {
        self.ok("active_network", json!({}))["dirName"].clone()
    }
}

/// Row 74: choosing the other network switches the running window, with no
/// restart; the renderer's next boot (`launch_info`) and `open_network(null)`
/// follow it, and the choice is saved for the next start.
#[test]
fn a_network_choice_switches_the_running_window() {
    let demo = launched_on_mainnet();
    assert_eq!(
        demo.ok("open_network", json!({}))["network"]["dirName"],
        "mainnet"
    );
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
    let switched = demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(
        switched["opened"]["network"]["dirName"], "testnet",
        "{switched}"
    );
    assert_eq!(switched["choice"]["chosen"], "testnet");
    assert_eq!(switched["choice"]["saved"], true);
    assert_eq!(switched["choice"]["active"]["dirName"], "testnet");
    assert_eq!(switched["choice"]["forcedByFlag"], false);
    assert_eq!(demo.active(), "testnet");
    // Nothing of mainnet is reachable from the testnet window.
    demo.err(
        "draft_wallet_id",
        json!({ "draft": draft }),
        "app.unknown_handle",
    );
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        0
    );
    assert_eq!(
        demo.ok("launch_info", json!({}))["network"]["dirName"],
        "testnet"
    );
    assert_eq!(
        demo.ok("open_network", json!({}))["network"]["dirName"],
        "testnet"
    );
    assert_eq!(
        demo.ok("get_network_choice", json!({}))["chosen"],
        "testnet"
    );
    // Already the window's: kept as it is.
    let again = demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(again["opened"]["network"]["dirName"], "testnet");
    // And back, in the same process: its wallet is there.
    demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_eq!(demo.active(), "mainnet");
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        1
    );
    assert_eq!(
        demo.ok("get_network_choice", json!({}))["chosen"],
        "mainnet"
    );
}

/// Row 74: the launch's trust flags (`--spv-peer`, `--dapi`, `--quorum-url`,
/// `--ca-cert`, …) belong to the network they were given for, so without
/// `--network` they pin the launch network: a choice is only saved.
#[test]
fn trust_flags_pin_the_launch_network() {
    let demo = Demo::launched(|launch, _| {
        launch.network = DashNetwork::Testnet;
        launch.network_given = false;
        launch.sync = Some(false);
        launch.no_platform = true;
        launch.spv_peers = vec!["127.0.0.1:1".into()];
        launch.dapi_addresses = vec!["https://127.0.0.1:1".into()];
        launch.quorum_url = Some("https://127.0.0.1:1".into());
    });
    assert_eq!(
        demo.ok("get_network_choice", json!({}))["forcedByFlag"],
        true
    );
    demo.ok("open_network", json!({}));
    let saved = demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_eq!(saved["opened"], Value::Null, "{saved}");
    assert_eq!(saved["choice"]["chosen"], "mainnet");
    assert_eq!(saved["choice"]["active"]["dirName"], "testnet");
    assert_eq!(demo.active(), "testnet");
}

/// Row 74: a network that does not open leaves the window on the one it
/// left, and the choice unsaved.
#[test]
fn a_failed_switch_rolls_back_and_saves_nothing() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    // A file where the network's directory goes: its open fails.
    std::fs::write(demo.data_root().join("testnet"), b"").unwrap();
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_switch_failed",
    );
    assert_eq!(e["data"]["kind"], "networkSwitch", "{e}");
    assert_eq!(e["data"]["network"]["dirName"], "testnet");
    assert_eq!(e["data"]["rolledBack"], true);
    assert_eq!(demo.active(), "mainnet");
    assert_eq!(
        demo.ok("launch_info", json!({}))["network"]["dirName"],
        "mainnet"
    );
    let choice = demo.ok("get_network_choice", json!({}));
    assert_eq!(choice["chosen"], "mainnet", "{choice}");
    assert_eq!(choice["saved"], false);
}

#[test]
fn a_damaged_switch_target_offers_recovery_for_that_network() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let root = demo.data_root();
    let target = root.join("testnet");
    dw_fs::create_owned_dir(&root, std::path::Path::new("testnet")).unwrap();
    let wallet = target.join("wallet.sqlite");
    let junk = [0x5a; 512];
    std::fs::write(&wallet, junk).unwrap();

    let refused = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "storage_refused",
    );
    assert_eq!(
        refused["data"]["screen"]["textKey"],
        "storeUpgrade.refused.wayOut.damaged"
    );
    assert_eq!(refused["data"]["folder"], target.to_str().unwrap());
    assert_eq!(demo.active(), "mainnet");
    assert_eq!(demo.ok("get_network_choice", json!({}))["saved"], false);
    demo.err("recover_in_fresh_folder", json!({}), "invalid_argument");

    demo.ok("recover_in_fresh_folder", json!({ "network": "testnet" }));
    assert_eq!(
        demo.ok("get_network_choice", json!({}))["chosen"],
        "testnet"
    );
    assert!(root.join("testnet-recovered-1").is_dir());
    assert_eq!(std::fs::read(wallet).unwrap(), junk);
    assert_eq!(demo.active(), "mainnet");
}

/// So does one with a stored value that does not read, also where nobody can tell which version
/// wrote it. The window stays on the network it left, which opens as before.
#[test]
fn a_switch_target_with_an_unread_value_offers_recovery_for_that_network() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    demo.ok("switch_network", json!({ "network": "testnet" }));
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    demo.ok("switch_network", json!({ "network": "mainnet" }));
    let root = demo.data_root();
    let target = root.join("testnet");
    let wallets = rusqlite::Connection::open(target.join("wallet.sqlite")).unwrap();
    wallets
        .execute(
            "INSERT INTO core_instant_locks (wallet_id, txid, islock_blob, verified) \
             VALUES (?1, ?2, x'00', 1)",
            rusqlite::params![hex::decode(wallet.as_str().unwrap()).unwrap(), [7u8; 32]],
        )
        .unwrap();
    drop(wallets);

    for (unread_version, way_out) in [(false, "damaged"), (true, "newer")] {
        if unread_version {
            let db = dw_appdb::AppDb::open(&target.join(dw_appdb::APP_DB_FILE)).unwrap();
            db.set_setting(dw_appdb::GLOBAL_SCOPE, "opened-by:newest", Some("?"))
                .unwrap();
        }
        let refused = demo.err(
            "switch_network",
            json!({ "network": "testnet" }),
            "storage_refused",
        );
        let screen = &refused["data"]["screen"];
        let way_out = format!("storeUpgrade.refused.wayOut.{way_out}");
        assert_eq!(screen["textKey"], way_out, "{refused}");
        assert_eq!(refused["data"]["folder"], target.to_str().unwrap());
        assert_eq!(demo.active(), "mainnet");
        assert_eq!(
            demo.ok("get_network_choice", json!({}))["chosen"],
            "mainnet"
        );
        demo.err("recover_in_fresh_folder", json!({}), "invalid_argument");
        demo.ok("list_wallets", json!({}));
    }
    demo.ok("recover_in_fresh_folder", json!({ "network": "testnet" }));
    assert!(root.join("testnet-recovered-1").is_dir());
    assert!(target.join("wallet.sqlite").is_file());
    assert_eq!(demo.active(), "mainnet");
}

#[test]
fn recovery_for_a_damaged_switch_can_retry_saving_the_network() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let root = demo.data_root();
    dw_fs::create_owned_dir(&root, std::path::Path::new("testnet")).unwrap();
    let wallet = root.join("testnet/wallet.sqlite");
    let junk = [0x5a; 512];
    std::fs::write(&wallet, junk).unwrap();
    demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "storage_refused",
    );
    let choice = root.join("network.json");
    std::fs::create_dir(&choice).unwrap();
    let recover = || json!({ "network": "testnet" });
    demo.err("recover_in_fresh_folder", recover(), "io");
    let redirect = root.join("network-folders.json");
    let before = std::fs::read(&redirect).unwrap();
    std::fs::remove_dir(choice).unwrap();

    demo.err(
        "recover_in_fresh_folder",
        json!({ "network": "mainnet" }),
        "invalid_argument",
    );
    demo.ok("recover_in_fresh_folder", recover());
    assert_eq!(
        demo.ok("get_network_choice", json!({}))["chosen"],
        "testnet"
    );
    assert_eq!(std::fs::read(redirect).unwrap(), before);
    assert!(root.join("testnet-recovered-1").is_dir());
    assert!(!root.join("testnet-recovered-2").exists());
    assert_eq!(std::fs::read(wallet).unwrap(), junk);
}

/// Row 74: when the network left does not reopen either, the window has
/// none; it stays the window's, so the splash's Retry (`open_network(null)`)
/// opens it once it can.
#[test]
fn a_failed_rollback_leaves_the_old_network_to_retry() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let root = demo.data_root();
    std::fs::write(root.join("testnet"), b"").unwrap();
    let away = root.join("mainnet.away");
    {
        let (root, away) = (root.clone(), away.clone());
        *demo.state().before_rollback.lock().unwrap() = Some(Box::new(move || {
            std::fs::rename(root.join("mainnet"), &away).unwrap();
            std::fs::write(root.join("mainnet"), b"").unwrap();
        }));
    }
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_switch_failed",
    );
    assert_eq!(e["data"]["rolledBack"], false, "{e}");
    assert_eq!(demo.ok("active_network", json!({})), Value::Null);
    assert_eq!(
        demo.ok("launch_info", json!({}))["network"]["dirName"],
        "mainnet"
    );
    assert_eq!(demo.ok("get_network_choice", json!({}))["saved"], false);
    // Retry, once the old network can open again.
    *demo.state().before_rollback.lock().unwrap() = None;
    std::fs::remove_file(root.join("mainnet")).unwrap();
    std::fs::rename(&away, root.join("mainnet")).unwrap();
    assert_eq!(
        demo.ok("open_network", json!({}))["network"]["dirName"],
        "mainnet"
    );
}

/// Row 74: closing the network would cut what runs on it, so the switch
/// refuses and changes nothing (here a broadcast that has not returned).
#[test]
fn a_switch_refuses_while_a_broadcast_has_not_returned() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let state = demo.state();
    let in_flight = state.broadcasting();
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_busy",
    );
    assert_eq!(e["data"]["kind"], "networkBusy", "{e}");
    assert_eq!(e["data"]["broadcast"], true);
    assert_eq!(e["data"]["mixing"], false);
    assert_eq!(e["data"]["flows"], json!([]));
    assert_eq!(demo.active(), "mainnet");
    assert_eq!(demo.ok("get_network_choice", json!({}))["saved"], false);
    drop(in_flight);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(demo.active(), "testnet");
}

/// A mainnet window with an unencrypted vault, one wallet and a draft.
fn mainnet_wallet_and_draft(demo: &Demo) -> (Value, Value) {
    demo.ok("open_network", json!({}));
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
    (wallet, draft)
}

fn platform_grant(demo: &Demo, wallet: &Value) -> Value {
    let purpose = json!({ "kind": "platformOp", "maxDuffs": 1000, "maxCredits": "1000" });
    let credential = json!({ "kind": "unencrypted" });
    demo.ok(
        "authorize",
        json!({ "purpose": purpose, "walletId": wallet, "credential": credential }),
    )["id"]
        .clone()
}

/// A `platformOp` grant asked for a payment is that payment's: a flow that pays
/// contacts from a balance begins from it and from no grant asked for nothing.
#[test]
fn a_grant_is_issued_for_the_payment_it_names() {
    let demo = launched_on_mainnet();
    if let Some(settings) = demo.state().test_endpoints.lock().unwrap().as_mut() {
        settings.no_platform = false;
    }
    demo.ok("switch_network", json!({ "network": "testnet" }));
    let (wallet, _) = mainnet_wallet_and_draft(&demo);
    let (me, them) = (
        "11111111111111111111111111111112",
        "11111111111111111111111111111113",
    );
    let authorize = |to: Value| {
        let mut purpose = json!({ "kind": "platformOp", "maxDuffs": 0, "maxCredits": "1000" });
        if !to.is_null() {
            purpose["to"] = to;
        }
        let credential = json!({ "kind": "unencrypted" });
        json!({ "purpose": purpose, "walletId": wallet, "credential": credential })
    };
    let begin = |grant: &Value| {
        json!({
            "walletId": wallet, "flow": "contactPayFromBalance", "grants": [grant["id"]],
            "source": "platform",
        })
    };
    let plain = demo.ok("authorize", authorize(Value::Null));
    demo.err("begin_flow", begin(&plain), "platform.grant_invalid");
    let to = json!({
        "kind": "contact", "identity": me, "contact": them, "credits": "900", "source": "platform",
    });
    let named = demo.ok("authorize", authorize(to));
    let lease = demo.ok("begin_flow", begin(&named));
    demo.ok("end_flow", json!({ "lease": lease }));
    let bad = json!({
        "kind": "contact", "identity": me, "contact": "nobody", "credits": "900",
        "source": "platform",
    });
    demo.err("authorize", authorize(bad), "invalid_argument");

    // Without a wallet there is none to pay from: refused before the device is asked,
    // which would refuse this unprotected wallet.
    let purpose = named["purpose"].clone();
    let prompt = json!({ "title": "Pay", "subtitle": null, "cancel": "Cancel" });
    let device = json!({ "kind": "device", "prompt": prompt });
    let with =
        |wallet: &Value| json!({ "purpose": purpose, "walletId": wallet, "credential": device });
    demo.err(
        "authorize",
        with(&wallet),
        "app.device_unlock_not_protected",
    );
    demo.err("authorize", with(&Value::Null), "invalid_argument");
    let set = json!({ "purposes": [purpose], "walletId": null, "credential": device });
    demo.err("authorize_set", set, "invalid_argument");

    // So is a payment to oneself, and more payments at once than can be kept apart.
    let myself = json!({
        "kind": "contact", "identity": me, "contact": me, "credits": "900", "source": "platform",
    });
    demo.err("authorize", authorize(myself), "invalid_argument");
    let most = dw_engine::platform::PlatformPayment::MOST;
    for (count, refusal) in [
        (most, "app.device_unlock_not_protected"),
        (most + 1, "invalid_argument"),
    ] {
        let set = json!({
            "purposes": vec![&purpose; count], "walletId": wallet, "credential": device,
        });
        demo.err("authorize_set", set, refusal);
    }
}

/// After a refused switch: the window, its session, its drafts and the
/// choice are as they were, and the vault was not locked (a grant issued
/// before still opens a flow).
fn nothing_changed(demo: &Demo, wallet: &Value, draft: &Value, grant: &Value) {
    assert_eq!(demo.active(), "mainnet");
    assert_eq!(
        demo.ok("launch_info", json!({}))["network"]["dirName"],
        "mainnet"
    );
    let choice = demo.ok("get_network_choice", json!({}));
    assert_eq!(
        (&choice["chosen"], &choice["saved"]),
        (&json!("mainnet"), &json!(false))
    );
    assert_eq!(
        &demo.ok("draft_wallet_id", json!({ "draft": draft })),
        wallet
    );
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        1
    );
    let lease = demo.ok(
        "begin_flow",
        json!({ "walletId": wallet, "flow": "contactRequest", "grants": [grant] }),
    );
    demo.ok("end_flow", json!({ "lease": lease }));
}

/// Row 74 r1: the engine's own refusals of the close (a wallet still
/// opening, a shielded spend not resolved, a transfer waiting on its
/// wallet's start-up) refuse the switch, named, and change nothing.
#[test]
fn a_close_that_refuses_itself_refuses_the_switch_and_changes_nothing() {
    use dw_engine::test_support::{CloseFence, hold_close_fence};
    let demo = launched_on_mainnet();
    let (wallet, draft) = mainnet_wallet_and_draft(&demo);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    for (fence, code, reason) in [
        (CloseFence::WalletLoad, "wallet", "walletOpening"),
        (
            CloseFence::ShieldedSpend,
            "shielded_spend_unresolved",
            "shieldedSpendUnresolved",
        ),
        (
            CloseFence::Preparing,
            "app.transfer_preparing",
            "transferPreparing",
        ),
    ] {
        let grant = platform_grant(&demo, &wallet);
        let held = hold_close_fence(&session, fence, std::time::Duration::from_millis(100));
        let e = demo.err("switch_network", json!({ "network": "testnet" }), code);
        assert_eq!(e["data"]["kind"], "networkCloseRefused", "{e}");
        assert_eq!(e["data"]["reason"], reason);
        drop(held);
        nothing_changed(&demo, &wallet, &draft, &grant);
    }
    drop(session);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(demo.active(), "testnet");
}

/// Row 74 r1: an operation still running once the switch's drain ends
/// refuses it as `draining`, and nothing changes.
#[test]
fn a_switch_refuses_while_an_operation_does_not_finish() {
    use dw_engine::test_support::{CloseFence, hold_close_fence};
    let demo = launched_on_mainnet();
    let (wallet, draft) = mainnet_wallet_and_draft(&demo);
    let grant = platform_grant(&demo, &wallet);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let held = hold_close_fence(
        &session,
        CloseFence::Operation,
        std::time::Duration::from_secs(30),
    );
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_busy",
    );
    assert_eq!(e["data"]["draining"], true, "{e}");
    assert_eq!(e["data"]["flows"], json!([]));
    assert_eq!(e["data"]["mixing"], false);
    assert_eq!(e["data"]["broadcast"], false);
    drop(held);
    nothing_changed(&demo, &wallet, &draft, &grant);
}

/// Row 74 r2 (test gap): a Platform send counts as a broadcast for as long
/// as its engine call runs. Held before the engine admits it, it refuses a
/// switch asked meanwhile.
#[test]
fn a_switch_refuses_while_a_platform_send_runs() {
    let demo = launched_on_mainnet();
    let (wallet, draft) = mainnet_wallet_and_draft(&demo);
    let grant = platform_grant(&demo, &wallet);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let (held, release) = dw_engine::test_support::hold_platform_send(&session);
    drop(session);
    let key = demo.app.invoke_key().to_string();
    let args = json!({ "walletId": wallet, "operation": "op", "grant": "g", "tip": null, "payee": null, "acceptEarlier": [] });
    let (webview, key) = (&demo.webview, &key);
    let e = std::thread::scope(|s| {
        let sending = s.spawn(move || invoke(webview, key, "platform_send", args));
        held.recv_timeout(std::time::Duration::from_secs(30))
            .expect("the send reached the engine");
        let e = demo.err(
            "switch_network",
            json!({ "network": "testnet" }),
            "app.network_busy",
        );
        drop(release);
        let _ = sending.join().unwrap();
        e
    });
    assert_eq!(e["data"]["broadcast"], true, "{e}");
    assert_eq!(e["data"]["draining"], false);
    nothing_changed(&demo, &wallet, &draft, &grant);
}

/// Row 74 r2: a take of the links for the network the window left, which a
/// switch went ahead of, takes none; the new network's take gets them.
#[test]
fn a_take_for_the_network_a_switch_left_leaves_the_links_queued() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert!(
        demo.state()
            .shell
            .inbox
            .deliver("dashwallet://scanqr".into())
    );
    assert_eq!(
        demo.ok("take_links", json!({ "network": "mainnet" })),
        json!([])
    );
    assert_eq!(
        demo.ok("take_links", json!({ "network": "testnet" })),
        json!([{ "kind": "scanQr" }])
    );
}

/// Row 74 r1: a Platform flow holding a lease refuses the switch; locking
/// the wallet ends its lease, and the switch goes through.
#[test]
fn a_switch_refuses_while_a_flow_holds_a_lease() {
    let demo = launched_on_mainnet();
    let (wallet, draft) = mainnet_wallet_and_draft(&demo);
    let grant = platform_grant(&demo, &wallet);
    demo.ok(
        "begin_flow",
        json!({ "walletId": wallet, "flow": "contactRequest", "grants": [grant] }),
    );
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_busy",
    );
    assert_eq!(e["data"]["flows"], json!(["contactRequest"]), "{e}");
    assert_eq!(e["data"]["stalled"], false);
    assert_eq!(e["data"]["mixing"], false);
    assert_eq!(e["data"]["broadcast"], false);
    assert_eq!(e["data"]["draining"], false);
    nothing_changed(&demo, &wallet, &draft, &platform_grant(&demo, &wallet));
    demo.ok("lock", json!({}));
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(demo.active(), "testnet");
}

/// A reset of chain data is refused, as a network switch is, while a wallet
/// mixes and while a mixing session is still open after mixing stopped. It
/// goes ahead once mixing has stopped and its sessions have closed.
#[test]
fn a_reset_of_chain_data_refuses_while_mixing_a_session_is_open_or_inputs_are_held() {
    let demo = launched_on_mainnet();
    let (wallet, _) = mainnet_wallet_and_draft(&demo);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let id = crate::state::parse_wallet_id(wallet.as_str().unwrap()).unwrap();
    demo.ok("stop_spv", json!({}));

    dw_engine::test_support::set_mixing(&session, id, true);
    let e = demo.err("reset_chain_data", json!({}), "app.network_busy");
    assert_eq!(e["data"]["mixing"], true, "{e}");

    dw_engine::test_support::set_mixing(&session, id, false);
    dw_engine::test_support::set_open_mixing_session(&session, id, true);
    let e = demo.err("reset_chain_data", json!({}), "app.network_busy");
    assert_eq!(e["data"]["mixing"], true, "{e}");

    dw_engine::test_support::set_open_mixing_session(&session, id, false);
    dw_engine::test_support::hold_signed_round_input(&session, id);
    assert!(!session.mixing_busy());
    demo.err("reset_chain_data", json!({}), "coinjoin.inputs_held");
}

#[test]
fn a_reset_of_chain_data_runs_once_mixing_stopped() {
    let demo = launched_on_mainnet();
    let (wallet, _) = mainnet_wallet_and_draft(&demo);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let id = crate::state::parse_wallet_id(wallet.as_str().unwrap()).unwrap();
    demo.ok("stop_spv", json!({}));
    dw_engine::test_support::set_mixing(&session, id, true);
    demo.err("reset_chain_data", json!({}), "app.network_busy");
    demo.ok("stop_mixing", json!({ "walletId": wallet }));
    demo.ok("reset_chain_data", json!({}));
}

/// Row 74 r1: a wallet mixing refuses the switch.
#[test]
fn a_switch_refuses_while_a_wallet_mixes() {
    let demo = launched_on_mainnet();
    let (wallet, draft) = mainnet_wallet_and_draft(&demo);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let id = crate::state::parse_wallet_id(wallet.as_str().unwrap()).unwrap();
    dw_engine::test_support::set_mixing(&session, id, true);
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_busy",
    );
    assert_eq!(e["data"]["mixing"], true, "{e}");
    assert_eq!(e["data"]["flows"], json!([]));
    nothing_changed(&demo, &wallet, &draft, &platform_grant(&demo, &wallet));
    dw_engine::test_support::set_mixing(&session, id, false);
    drop(session);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(demo.active(), "testnet");
}

/// The page's commands reach the sync's owner: a start and a stop have happened
/// when they return, and a reset lets the sync go on as it was.
#[test]
fn start_stop_and_reset_go_through_the_syncs_owner() {
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let running = || demo.ok("spv_running", json!({})) == json!(true);
    assert!(!running(), "launched without a sync");
    demo.ok("reset_chain_data", json!({}));
    assert!(!running(), "a reset starts none that was off");
    demo.ok("start_spv", json!({}));
    assert!(running());
    demo.ok("reset_chain_data", json!({}));
    demo.ok("start_spv", json!({}));
    assert!(running());
    demo.ok("stop_spv", json!({}));
    assert!(!running());
}

/// "Wait for Wi-Fi?" is a phone's question. Its answer is kept and taken back,
/// also while the wallet is locked, and a computer syncs on whatever it says.
#[test]
fn an_answer_about_wifi_is_kept_and_taken_back_and_a_computer_never_waits() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.ok("start_spv", json!({}));
    let kept = || {
        let file = format!("wifi-answer-{}.json", demo.active().as_str().unwrap());
        std::fs::read_to_string(demo.data_root().join(file)).ok()
    };
    let answer = |answer: &str, for_import: bool| {
        let args = json!({ "answer": answer, "forImport": for_import });
        demo.ok("answer_wifi", args)
    };
    answer("wait", false);
    let first = kept().expect("stored before the command returns");
    demo.ok("lock", json!({}));
    let number = answer("downloadNow", true);
    assert_ne!(kept().unwrap(), first);
    demo.ok(
        "wifi_import_ended",
        json!({ "answer": number, "failed": true }),
    );
    assert_eq!(kept(), Some(first), "the one before it holds again");
    assert_eq!(demo.ok("sync_wait", json!({}))["waits"], false);
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    assert_eq!(demo.ok("spv_running", json!({})), true);
}

/// Row 74 r1: with sync on, the switch starts SPV on the network it opens,
/// not only on the launch network.
#[test]
fn a_switch_starts_spv_on_the_network_it_opens() {
    let demo = launched_on_mainnet_with_sync(Some(true));
    let started = || demo.state().spv_started.lock().unwrap().clone();
    dw_engine::network_choice::write_network_choice(
        &demo.data_root(),
        dw_engine::network_choice::NetworkChoice::Mainnet,
    )
    .unwrap();
    demo.ok("open_network", json!({}));
    assert_eq!(started(), [DashNetwork::Mainnet]);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(started(), [DashNetwork::Mainnet, DashNetwork::Testnet]);
}

/// #1867: a first run syncs nothing and creates no network folder until
/// Welcome's choice; then only the chosen network opens and syncs.
#[test]
fn a_first_run_syncs_nothing_before_the_network_choice() {
    let demo = launched_on_mainnet_with_sync(None);
    let started = || demo.state().spv_started.lock().unwrap().clone();
    let folder = |dir: &str| demo.data_root().join(dir).exists();
    let choice = demo.ok("get_network_choice", json!({}));
    assert_eq!(choice["saved"], false, "{choice}");
    assert_eq!(choice["firstRun"], true, "{choice}");
    assert!(
        demo.data_root()
            .join(crate::state::NETWORK_ASKED_MARKER)
            .exists()
    );
    assert!(!folder("mainnet") && !folder("testnet"));
    demo.ok("open_network", json!({}));
    assert_eq!(started(), [] as [DashNetwork; 0]);
    let switched = demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(switched["choice"]["saved"], true, "{switched}");
    assert_eq!(started(), [DashNetwork::Testnet]);
    assert!(folder("testnet"));
    assert_eq!(
        demo.ok("open_network", json!({}))["network"]["dirName"],
        "testnet"
    );
    assert_eq!(started(), [DashNetwork::Testnet]);
}

/// A first start on Wi-Fi: the chain syncs, and the new recovery phrase is on the
/// screen of a phone someone puts down. The screen may go off. Once the wallet is
/// there, and locks by itself, it is kept on.
#[test]
fn a_first_start_lets_the_screen_go_off_over_the_new_recovery_phrase() {
    use crate::shell::awake::{Keeper, locks_itself, tests::quiet_for};
    let demo = Demo::new();
    demo.open();
    let session = demo.state().session_for_lock().expect("a session");
    let mut keeper = Keeper::new();
    let mut syncs_on_wifi = || {
        keeper.hear(&quiet_for(1));
        assert!(keeper.wants(), "a long catch-up");
        keeper.allow(locks_itself(&session, Some(60)));
        keeper.on()
    };
    demo.ok(
        "generate_mnemonic",
        json!({ "wordCount": 12, "language": "english" }),
    );
    assert!(!syncs_on_wifi());
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    assert!(!syncs_on_wifi());
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    assert!(syncs_on_wifi());
}

/// A phone's screen is not kept on over a recovery phrase before there is a
/// wallet, nor over one that no lock covers.
#[test]
fn only_a_wallet_that_locks_itself_keeps_a_phones_screen_on() {
    for (passphrase, locks) in [(json!("typed"), true), (Value::Null, false)] {
        let demo = Demo::new();
        demo.open();
        let session = demo.state().session_for_lock().expect("a session");
        let locks_itself = || crate::shell::awake::locks_itself(&session, Some(60));
        assert!(!locks_itself());
        demo.ok("create_vault", json!({ "passphrase": passphrase }));
        assert!(!locks_itself(), "the phrase is still on the screen");
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        assert_eq!(locks_itself(), locks);
        assert!(!crate::shell::awake::locks_itself(&session, None), "Never");
    }
}

/// #1867 on a phone's start: opening the window's network before the renderer
/// asks opens and syncs nothing on a first run.
#[test]
fn a_phones_early_open_opens_nothing_on_a_first_run() {
    let demo = launched_on_mainnet_with_sync(None);
    tauri::async_runtime::block_on(crate::api::network::prewarm_window_network(&demo.state()));
    assert_eq!(
        *demo.state().spv_started.lock().unwrap(),
        [] as [DashNetwork; 0]
    );
    assert!(!demo.data_root().join("mainnet").exists());
    assert!(tauri::async_runtime::block_on(demo.state().session()).is_err());
}

/// A phone's early open of a chosen network is the session the renderer's
/// `open_network` then finds: one open, one sync.
#[test]
fn a_phones_early_open_is_the_renderers_session() {
    let demo = Demo::launched(|launch, dir| {
        launch.network = DashNetwork::Mainnet;
        launch.network_given = false;
        launch.sync = None;
        let root = dir.join("data");
        dw_fs::create_private_dir(&root).unwrap();
        dw_fs::create_owned_dir(&root, std::path::Path::new("mainnet")).unwrap();
    });
    *demo.state().test_endpoints.lock().unwrap() = Some(crate::api::network::SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    let started = || demo.state().spv_started.lock().unwrap().clone();
    tauri::async_runtime::block_on(crate::api::network::prewarm_window_network(&demo.state()));
    assert_eq!(started(), [DashNetwork::Mainnet]);
    let early = tauri::async_runtime::block_on(demo.state().session()).expect("open");
    let opened = demo.ok("open_network", json!({}));
    assert_eq!(opened["network"]["dirName"], "mainnet", "{opened}");
    assert_eq!(started(), [DashNetwork::Mainnet]);
    let now = tauri::async_runtime::block_on(demo.state().session()).expect("open");
    assert!(std::sync::Arc::ptr_eq(&early, &now));
}

/// A first run that picks the launch network on Welcome starts its sync.
#[test]
fn a_first_run_choice_of_the_launch_network_starts_its_sync() {
    let demo = launched_on_mainnet_with_sync(None);
    let started = || demo.state().spv_started.lock().unwrap().clone();
    demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_eq!(started(), [DashNetwork::Mainnet]);
    assert!(!demo.data_root().join("testnet").exists());
}

/// #1867: a returning user from a build that saved no choice (its network
/// opened unasked) is no first run: the network opens and syncs as before.
#[test]
fn a_returning_user_without_a_saved_choice_syncs_as_before() {
    let demo = Demo::launched(|launch, dir| {
        launch.network = DashNetwork::Mainnet;
        launch.network_given = false;
        launch.sync = None;
        let root = dir.join("data");
        dw_fs::create_private_dir(&root).unwrap();
        dw_fs::create_owned_dir(&root, std::path::Path::new("mainnet")).unwrap();
    });
    *demo.state().test_endpoints.lock().unwrap() = Some(crate::api::network::SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    let started = || demo.state().spv_started.lock().unwrap().clone();
    let choice = demo.ok("get_network_choice", json!({}));
    assert_eq!(choice["saved"], false, "{choice}");
    assert_eq!(choice["firstRun"], false, "{choice}");
    demo.ok("open_network", json!({}));
    assert_eq!(started(), [DashNetwork::Mainnet]);
}

/// #1867: a first run left unfinished (here a network opened while the
/// choice could not be read) still asks at the next start: its folder is
/// not an earlier build's data.
#[test]
fn an_unfinished_first_run_still_asks() {
    let demo = Demo::launched(|launch, dir| {
        launch.network = DashNetwork::Mainnet;
        launch.network_given = false;
        launch.sync = None;
        let root = dir.join("data");
        dw_fs::create_private_dir(&root).unwrap();
        std::fs::write(root.join(crate::state::NETWORK_ASKED_MARKER), b"").unwrap();
        dw_fs::create_owned_dir(&root, std::path::Path::new("mainnet")).unwrap();
    });
    *demo.state().test_endpoints.lock().unwrap() = Some(crate::api::network::SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    let started = || demo.state().spv_started.lock().unwrap().clone();
    assert_eq!(demo.ok("get_network_choice", json!({}))["firstRun"], true);
    demo.ok("open_network", json!({}));
    assert_eq!(started(), [] as [DashNetwork; 0]);
}

/// #1867: a first run's switch that fails reopens nothing: no network was
/// open or chosen, so none opens, syncs or gets a folder.
#[test]
fn a_failed_first_run_switch_opens_no_other_network() {
    let demo = launched_on_mainnet_with_sync(None);
    let started = || demo.state().spv_started.lock().unwrap().clone();
    std::fs::write(demo.data_root().join("testnet"), b"").unwrap();
    let e = demo.err(
        "switch_network",
        json!({ "network": "testnet" }),
        "app.network_switch_failed",
    );
    assert_eq!(e["data"]["rolledBack"], true, "{e}");
    assert_eq!(demo.ok("active_network", json!({})), Value::Null);
    assert!(!demo.data_root().join("mainnet").exists());
    assert_eq!(started(), [] as [DashNetwork; 0]);
    assert_eq!(demo.ok("get_network_choice", json!({}))["saved"], false);
}

/// #1867: a network opened before the first run's choice (the renderer
/// could not read it) starts syncing once a switch chooses it.
#[test]
fn a_first_run_choice_of_the_open_network_starts_its_sync() {
    let demo = launched_on_mainnet_with_sync(None);
    let started = || demo.state().spv_started.lock().unwrap().clone();
    demo.ok("open_network", json!({}));
    assert_eq!(started(), [] as [DashNetwork; 0]);
    let switched = demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_eq!(switched["choice"]["saved"], true, "{switched}");
    assert_eq!(started(), [DashNetwork::Mainnet]);
    demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_eq!(started(), [DashNetwork::Mainnet]);
}

/// #1867: a sign-in request that starts a first run waits in the queue
/// while Welcome asks for the network (no network is open, so none takes
/// it), and is routed once the choice opens one.
#[test]
fn a_first_run_link_waits_for_the_network_choice() {
    const CONNECT: &str = "dashpay://connect?v=2&n=t&r=AgPfC_HerGbuN861rY69hsYlvTr86ch45cUruykqqMZpLZwt86HkjsCsihrV0xDcs6M1oSZT921FTWzp4TaiFUxzCkRhc2ggRm9yZ2UCMgICVl0Y8ypVxY3H5lh-cDQ8B56Dj0FohI1Ap2rUOC2C1GcAAAAF0h26AAAAAaTHOvh4AxCmmxtPZmaBRT3sNzRmelqyBggAAAGhKEJcAA&cb=https%3A%2F%2Fapp.example%2Fconnect";
    let demo = launched_on_mainnet_with_sync(None);
    assert!(demo.state().shell.inbox.deliver(CONNECT.into()));
    assert_eq!(demo.ok("get_network_choice", json!({}))["firstRun"], true);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    let routes = demo.ok("take_links", json!({ "network": "testnet" }));
    assert_eq!(routes[0]["kind"], "appConnect", "{routes}");
    assert_eq!(routes.as_array().map(Vec::len), Some(1), "{routes}");
    assert_eq!(
        demo.ok("take_links", json!({ "network": "testnet" })),
        json!([])
    );
}

/// Row 74 r1: `recentNotices` reads the window network's notices and
/// those of none; a network the window left keeps its notices out.
#[test]
fn recent_notices_are_the_window_networks() {
    use dw_engine::{EngineEvent, NoticeCode};
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let state = demo.state();
    for (network, detail) in [
        (Some(DashNetwork::Mainnet), "main"),
        (Some(DashNetwork::Testnet), "test"),
        (None, "none"),
    ] {
        let notice = EngineEvent::Notice {
            network,
            code: NoticeCode::SpvError,
            detail: detail.into(),
        };
        state.memory.record(&crate::bridge::AppEvent::from(notice));
    }
    let details = |demo: &Demo| -> Vec<Value> {
        let notices = demo.ok("recent_notices", json!({}));
        notices
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["detail"].clone())
            .collect()
    };
    assert_eq!(details(&demo), [json!("main"), json!("none")]);
    demo.ok("switch_network", json!({ "network": "testnet" }));
    assert_eq!(details(&demo), [json!("test"), json!("none")]);
}

/// Row 74 r1: every command that hands a transaction or a Platform
/// transition to the network counts as a broadcast in flight while it runs
/// (here each fails in the engine, after its count). `draft_broadcast`
/// counts once its prepared transaction is found, which needs funds.
#[test]
fn every_broadcast_command_counts_while_it_runs() {
    let demo = launched_on_mainnet();
    let (wallet, _) = mainnet_wallet_and_draft(&demo);
    let txid = "11".repeat(32);
    let commands = [
        (
            "broadcast_psbt",
            json!({ "psbt": "cHNidP8BAAoCAAAAAAAAAAAAAAAA" }),
        ),
        (
            "move_mixed_coins",
            json!({ "walletId": wallet, "destination": "wallet", "quoteId": "q", "grantId": "g" }),
        ),
        (
            "consolidate_mixed_coins",
            json!({ "walletId": wallet, "quoteId": "q", "grantId": "g" }),
        ),
        (
            "resend_mixed_coins",
            json!({ "walletId": wallet, "txid": txid }),
        ),
        (
            "resend_transaction",
            json!({ "walletId": wallet, "txid": txid }),
        ),
        (
            "governance_submit_proposal",
            json!({ "walletId": wallet, "hash": txid }),
        ),
        (
            "platform_send",
            json!({ "walletId": wallet, "operation": "op", "grant": "g", "tip": null, "payee": null, "acceptEarlier": [] }),
        ),
    ];
    let taken = || (demo.state().broadcasts_taken).load(std::sync::atomic::Ordering::SeqCst);
    for (cmd, args) in commands {
        let before = taken();
        let _ = demo.call(cmd, args);
        assert_eq!(taken(), before + 1, "{cmd} took no broadcast guard");
        assert_eq!(
            demo.state()
                .broadcasts()
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}

/// Q107 107-1: `openNetwork`'s notice is the store upgrade's line (key and
/// English text) when its open upgraded the wallet data without a
/// before-upgrade copy it can restore, at every call while that session is
/// open; `null` for any other open.
#[test]
fn the_open_network_carries_the_store_upgrade_notice() {
    assert_eq!(Demo::new().open()["notice"], Value::Null);
    let demo = Demo::launched(|_, dir| {
        let root = dir.join("data");
        dw_testutil::private_dir(&root);
        dw_store_upgrade::test_support::between_state(
            &root.join("regtest"),
            dw_store_upgrade::test_support::BeforeSnapshot::Unverified,
            false,
            std::time::SystemTime::now(),
        )
        .unwrap();
    });
    let line = dw_engine::store_upgrade::copy::notice_line(
        dw_store_upgrade::UpgradeNotice::SnapshotDamaged,
    );
    let notice = json!({ "key": line.key, "text": line.text });
    assert_eq!(demo.open()["notice"], notice);
    assert_eq!(demo.ok("open_network", json!({}))["notice"], notice);
}

/// #3242: a wallet made in the app comes in through `import_wallet`, as onboarding adds it. The first
/// one added from a phrase of this run is marked as made here, and only for the read of its Platform
/// addresses: nothing says that it has no identity or never mixed. A typed phrase, one with a birth
/// date and one of an earlier run are restores.
#[test]
fn onboarding_marks_a_wallet_of_a_phrase_made_in_this_run() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let generate = || {
        demo.ok(
            "generate_mnemonic",
            json!({ "wordCount": 12, "language": "english" }),
        )
    };
    let add = |phrase: &Value, birth: Value| {
        let args = json!({
            "mnemonic": phrase,
            "bip39Passphrase": null,
            "options": { "name": null, "birthHeight": birth, "coreCompat": false, "lookahead": null },
        });
        let id = demo.ok("import_wallet", args);
        id.as_str().unwrap().to_owned()
    };
    let phrase = generate();
    let made = add(&phrase, Value::Null);
    let typed = add(
        &json!("legal winner thank year wave sausage worth useful legal winner thank yellow"),
        Value::Null,
    );
    let dated = add(&generate(), json!(0));
    let later = generate();
    let engine_made = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();

    let quit = |demo: Demo| {
        let path = demo.data_root().join("regtest").join("app.sqlite");
        let dir = demo.quit();
        let db = dw_appdb::AppDb::open(&path).unwrap();
        let mark = move |wallet: &str, key: &str| {
            db.setting(&dw_appdb::local_scope(wallet), key)
                .unwrap()
                .is_some()
        };
        (dir, mark)
    };
    // The next run knows no phrase of this one.
    crate::phrase_backup::forget_generated(later.as_str().unwrap());
    let earlier = add(&later, Value::Null);
    let (_dir, mark) = quit(demo);
    assert!(mark(&made, "wallet.generated_here"));
    for wallet in [&typed, &dated, &earlier] {
        assert!(!mark(wallet, "wallet.generated_here"), "{wallet}");
    }
    for key in ["dashpay.created_here", "coinjoin.handoff_tracked"] {
        assert!(!mark(&made, key), "{key}");
        assert!(mark(engine_made.as_str().unwrap(), key), "{key}");
    }
}

/// Q107 C1: while the network's RESTORED mark is set a wallet is added only
/// from its recovery phrase. `create_wallet`, the desktop's new-wallet phrase
/// (`generate_mnemonic`), a backup-file restore, key material and a
/// watch-only wallet are refused with `restore_only`, nothing added; the
/// phrase restore works.
/// With the mark removed (here directly, not by the clear rule) both come
/// back.
#[test]
fn a_restored_network_adds_a_wallet_only_from_its_phrase() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let first = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup = demo.ok(
        "backup_wallet",
        json!({ "walletId": first, "fileName": "first.dwbackup", "backupPassphrase": null }),
    );
    let restore_file = json!({ "path": backup["path"], "passphrase": "pw" });
    let generate = json!({ "wordCount": 12, "language": "english" });
    let key_material = json!({
        "material": { "kind": "hdSeed", "seedHex": "01" },
        "options": { "name": null, "birthHeight": 0, "coreCompat": false, "lookahead": null },
    });
    let watch_only = json!({
        "xpub": "xpub",
        "options": { "name": null, "birthHeight": null, "lookahead": null },
    });
    let count = || demo.ok("list_wallets", json!({})).as_array().unwrap().len();
    let backups = demo.data_root().join("regtest").join("upgrade-backups");
    let mark = backups.join("RESTORED");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(&mark, b"dw-store-upgrade restored\nformat 1\n").unwrap();
    assert_eq!(demo.ok("active_network", json!({}))["restored"], true);

    demo.err("create_wallet", json!({ "wordCount": 12 }), "restore_only");
    demo.err("generate_mnemonic", generate.clone(), "restore_only");
    demo.err("restore_backup", restore_file.clone(), "restore_only");
    demo.err("import_key_material", key_material.clone(), "restore_only");
    demo.err("import_watch_only", watch_only.clone(), "restore_only");
    assert_eq!(count(), 1, "nothing added while the mark is set");
    demo.ok(
        "import_wallet",
        json!({
            "mnemonic": "legal winner thank year wave sausage worth useful legal winner thank yellow",
            "bip39Passphrase": null,
            "options": { "name": null, "birthHeight": 0, "coreCompat": false, "lookahead": null },
        }),
    );
    assert_eq!(count(), 2, "the phrase restore is the way in");
    assert!(mark.exists(), "nothing here clears the mark");

    std::fs::remove_file(&mark).unwrap();
    assert_eq!(demo.ok("active_network", json!({}))["restored"], false);
    demo.ok("generate_mnemonic", generate);
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    assert_eq!(count(), 3, "a new wallet once the mark is gone");
    demo.err("restore_backup", restore_file, "backup.already_exists");
    assert_ne!(
        demo.call("import_key_material", key_material).unwrap_err()["code"],
        "restore_only"
    );
    demo.err("import_watch_only", watch_only, "invalid_xpub");
}

/// `restored` follows the network's RESTORED mark at each `openNetwork` and
/// `activeNetwork`: absent, false; present, true; a mark that can't be
/// checked, true. Nothing here clears it.
#[test]
fn the_open_network_says_whether_its_data_was_restored() {
    let demo = Demo::new();
    let backups = demo.data_root().join("regtest").join("upgrade-backups");
    let mark = backups.join("RESTORED");
    assert_eq!(demo.open()["network"]["restored"], false);
    assert_eq!(demo.ok("active_network", json!({}))["restored"], false);
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(&mark, b"not a mark").unwrap();
    assert_eq!(demo.ok("active_network", json!({}))["restored"], true);
    assert_eq!(
        demo.ok("open_network", json!({}))["network"]["restored"],
        true
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&backups, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = demo.ok("active_network", json!({}))["restored"].clone();
        std::fs::set_permissions(&backups, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(unreadable, true);
    }
    assert!(mark.exists());
    std::fs::remove_file(&mark).unwrap();
    assert_eq!(demo.ok("active_network", json!({}))["restored"], false);
    assert!(
        demo.ok("launch_info", json!({}))["network"]
            .get("restored")
            .is_none()
    );
}

/// The Platform addresses' mainnet flag is on (#1873): on mainnet the
/// balance has no `sendsOff`, and a move's, a send's or a cancel's quote
/// is not `platform.feature_off{platform_address_sends}`. The paths beside
/// them that stay off on mainnet cross as their own features.
#[test]
fn platform_address_sends_are_on_on_mainnet() {
    let flag = json!({ "kind": "feature", "feature": "platform_address_sends" });
    let not_off = |cmd: &str, r: Result<Value, Value>| {
        if let Err(e) = r {
            assert_app_error(&e);
            assert_ne!(e["data"], flag, "{cmd}: {e}");
        }
    };
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let balance = demo.ok("platform_addresses", json!({ "walletId": wallet }));
    assert!(balance["sendsOff"].is_null(), "{balance}");
    let all = json!({ "kind": "all" });
    not_off(
        "platform_move_to_core_quote",
        demo.call(
            "platform_move_to_core_quote",
            json!({ "walletId": wallet, "amount": all }),
        ),
    );
    not_off(
        "platform_send_quote",
        demo.call(
            "platform_send_quote",
            json!({ "walletId": wallet, "to": "checked after the flag", "amount": all, "retryOf": null }),
        ),
    );
    not_off(
        "platform_cancel_quote",
        demo.call(
            "platform_cancel_quote",
            json!({ "walletId": wallet, "of": "no-such-move" }),
        ),
    );
    // Gated by protocol version only: no mainnet flag refuses a shield from the addresses.
    let shield = demo.call(
        "platform_shield_quote",
        json!({ "walletId": wallet, "amount": all }),
    );
    if let Err(e) = &shield {
        assert_app_error(e);
        assert_ne!(e["code"], "platform.feature_off", "{e}");
    }

    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let balance = demo.ok("platform_addresses", json!({ "walletId": wallet }));
    assert!(balance["sendsOff"].is_null(), "{balance}");
}

/// A mainnet window opened with Platform on a network a restore left
/// restored (its mark written while it was closed), with one wallet
/// restored from its phrase (the only way to add one while RESTORED is set).
fn restored_mainnet() -> Demo {
    let demo = restored_mainnet_without_wallet();
    demo.ok("create_vault", json!({ "passphrase": null }));
    demo.ok(
        "import_wallet",
        json!({
            "mnemonic": "legal winner thank year wave sausage worth useful legal winner thank yellow",
            "bip39Passphrase": null,
            "options": { "name": null, "birthHeight": 0, "coreCompat": false, "lookahead": null },
        }),
    );
    demo
}

/// [`restored_mainnet`] with no wallet: nothing restored yet.
fn restored_mainnet_without_wallet() -> Demo {
    let demo = launched_on_mainnet();
    if let Some(endpoints) = demo.state().test_endpoints.lock().unwrap().as_mut() {
        endpoints.no_platform = false;
    }
    demo.ok("open_network", json!({}));
    assert_eq!(demo.ok("close_network", json!({})), true);
    let dir = demo.data_root().join("mainnet").join("upgrade-backups");
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(dir.join("RESTORED"), "restored\nformat 1\n").unwrap();
    demo.ok("open_network", json!({}));
    demo
}

fn restore_waits_for(demo: &Demo, wait: &str) -> bool {
    let status = demo.ok("restore_status", json!({}));
    (status["waiting"].as_array())
        .unwrap_or_else(|| panic!("not restored: {status}"))
        .contains(&json!(wait))
}

/// C3: the restore's way out reopens the network with Platform off, for
/// this session only: the gate no longer waits for Platform, and the next
/// open has Platform again.
#[test]
fn finishing_without_platform_reopens_the_network_with_platform_off() {
    let demo = restored_mainnet();
    assert!(restore_waits_for(&demo, "platformPass"));
    assert_eq!(demo.ok("restore_status", json!({}))["platformOnly"], false);
    let opened = demo.ok("finish_without_platform", json!({}));
    assert_eq!(opened["network"]["dirName"], "mainnet", "{opened}");
    assert_eq!(demo.active(), "mainnet");
    assert!(restore_waits_for(&demo, "coreSync"));
    assert!(!restore_waits_for(&demo, "platformPass"));
    assert_eq!(demo.ok("restore_retry", json!({})), Value::Null);
    assert_eq!(demo.ok("close_network", json!({})), true);
    demo.ok("open_network", json!({}));
    assert!(
        restore_waits_for(&demo, "platformPass"),
        "Platform stayed off after a reopen"
    );
}

/// `restoreStatus.platformOff` is the session's own: false after an open
/// with Platform, true after a finish without Platform, false again after
/// the next open.
#[test]
fn restore_status_says_when_the_session_runs_without_platform() {
    let demo = restored_mainnet();
    assert_eq!(demo.ok("restore_status", json!({}))["platformOff"], false);
    demo.ok("finish_without_platform", json!({}));
    assert_eq!(demo.ok("restore_status", json!({}))["platformOff"], true);
    assert_eq!(demo.ok("close_network", json!({})), true);
    demo.ok("open_network", json!({}));
    assert_eq!(demo.ok("restore_status", json!({}))["platformOff"], false);
}

/// C3: closing to finish without Platform would cut what runs on the
/// network, so it refuses and changes nothing (here a broadcast that has
/// not returned).
#[test]
fn finishing_without_platform_refuses_while_a_broadcast_has_not_returned() {
    let demo = restored_mainnet();
    let state = demo.state();
    let in_flight = state.broadcasting();
    let e = demo.err("finish_without_platform", json!({}), "app.network_busy");
    assert_eq!(e["data"]["kind"], "networkBusy", "{e}");
    assert_eq!(e["data"]["broadcast"], true);
    assert_eq!(demo.active(), "mainnet");
    assert!(
        restore_waits_for(&demo, "platformPass"),
        "the refused call reopened the network"
    );
    drop(in_flight);
    demo.ok("finish_without_platform", json!({}));
    assert!(!restore_waits_for(&demo, "platformPass"));
}

/// C3: when the network does not open without Platform, it is opened again
/// with Platform: `app.network_switch_failed`, rolled back.
#[test]
fn a_failed_open_without_platform_rolls_back() {
    let demo = restored_mainnet();
    let root = demo.data_root();
    let away = root.join("mainnet.away");
    {
        let (root, away) = (root.clone(), away.clone());
        *demo.state().before_platform_off_open.lock().unwrap() = Some(Box::new(move || {
            std::fs::rename(root.join("mainnet"), &away).unwrap();
            std::fs::write(root.join("mainnet"), b"").unwrap();
        }));
    }
    {
        let (root, away) = (root.clone(), away.clone());
        *demo.state().before_rollback.lock().unwrap() = Some(Box::new(move || {
            std::fs::remove_file(root.join("mainnet")).unwrap();
            std::fs::rename(&away, root.join("mainnet")).unwrap();
        }));
    }
    let e = demo.err(
        "finish_without_platform",
        json!({}),
        "app.network_switch_failed",
    );
    assert_eq!(e["data"]["kind"], "networkSwitch", "{e}");
    assert_eq!(e["data"]["network"]["dirName"], "mainnet");
    assert_eq!(e["data"]["rolledBack"], true);
    assert_eq!(demo.active(), "mainnet");
    assert!(
        restore_waits_for(&demo, "platformPass"),
        "the rollback opened without Platform"
    );
}

/// C6: with Core's gate open and only Platform's check left (a finish
/// without Platform earlier), the status names Platform alone and finishing
/// without Platform again keeps the session as it is.
#[test]
fn finishing_without_platform_with_only_platform_left_does_nothing() {
    let demo = launched_on_mainnet();
    if let Some(endpoints) = demo.state().test_endpoints.lock().unwrap().as_mut() {
        endpoints.no_platform = false;
    }
    demo.ok("open_network", json!({}));
    demo.ok("create_vault", json!({ "passphrase": null }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    assert_eq!(demo.ok("close_network", json!({})), true);
    let dir = demo.data_root().join("mainnet").join("upgrade-backups");
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(dir.join("PLATFORM_PENDING"), "platform-pending\n").unwrap();
    demo.ok("open_network", json!({}));
    let status = demo.ok("restore_status", json!({}));
    assert_eq!(status["platformOnly"], true, "{status}");
    assert_eq!(status["waiting"], json!(["platformPass"]), "{status}");
    let state = demo.state();
    let in_flight = state.broadcasting();
    let opened = demo.ok("finish_without_platform", json!({}));
    assert_eq!(opened["network"]["dirName"], "mainnet", "{opened}");
    drop(in_flight);
    assert_eq!(demo.ok("restore_status", json!({}))["platformOnly"], true);
}

/// Q107: with no wallet open there is nothing restored to check, so the
/// gate waits for one and finishing without Platform keeps the session as
/// it is.
#[test]
fn finishing_without_platform_with_no_wallet_does_nothing() {
    let demo = restored_mainnet_without_wallet();
    assert!(restore_waits_for(&demo, "wallet"));
    assert!(restore_waits_for(&demo, "platformPass"));
    let state = demo.state();
    let in_flight = state.broadcasting();
    let opened = demo.ok("finish_without_platform", json!({}));
    assert_eq!(opened["network"]["dirName"], "mainnet", "{opened}");
    drop(in_flight);
    assert!(
        restore_waits_for(&demo, "platformPass"),
        "Platform went off"
    );
}

/// With the restore's gate open, finishing without Platform keeps the
/// session as it is.
#[test]
fn finishing_without_platform_with_the_gate_open_does_nothing() {
    let demo = launched_on_mainnet();
    if let Some(endpoints) = demo.state().test_endpoints.lock().unwrap().as_mut() {
        endpoints.no_platform = false;
    }
    demo.ok("open_network", json!({}));
    assert_eq!(demo.ok("restore_status", json!({})), Value::Null);
    assert_eq!(demo.ok("restore_retry", json!({})), Value::Null);
    let state = demo.state();
    let in_flight = state.broadcasting();
    let opened = demo.ok("finish_without_platform", json!({}));
    assert_eq!(opened["network"]["dirName"], "mainnet", "{opened}");
    drop(in_flight);
}

#[test]
fn a_gift_card_draft_cannot_use_the_ordinary_broadcast_or_psbt_commands() {
    use tauri::Manager;

    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet: dw_engine::WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
    let state = demo.app.state::<crate::state::AppState>();
    let (session, epoch) = tauri::async_runtime::block_on(state.session_and_epoch()).unwrap();
    let bound = [7; 32];
    let draft = state
        .sends
        .insert_send_draft(epoch, session.new_tx_draft(wallet).unwrap(), Some(bound))
        .unwrap();
    assert!(state.sends.for_payment(draft, Some(bound)).is_ok());
    assert!(state.sends.for_payment(draft, Some([8; 32])).is_err());
    demo.err(
        "draft_broadcast",
        json!({ "draft": draft, "prepared": 0 }),
        "invalid_argument",
    );
    demo.err(
        "draft_create_unsigned",
        json!({ "draft": draft }),
        "invalid_argument",
    );
    let ordinary = demo
        .ok("new_tx_draft", json!({ "walletId": wallet.to_string() }))
        .as_u64()
        .unwrap();
    assert!(state.sends.for_payment(ordinary, None).is_ok());
    assert!(state.sends.for_payment(ordinary, Some(bound)).is_err());
    demo.err(
        "gift_card_account",
        json!({ "walletId": wallet.to_string() }),
        "invalid_argument",
    );
}

/// `#2037`: `backup_wallet` writes only a new bare file name directly inside
/// the active session's backup directory — never an outside path, `..`, an
/// absolute path, or over an existing file.
#[test]
fn backup_wallet_writes_only_a_new_bare_file_name_inside_backup_directory() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("set_backup_policy", json!({ "keep": 0 }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    let outside = dw_testutil::private_tempdir();
    let nested = outside.path().join("nested");
    std::fs::create_dir(&nested).unwrap();

    let outside_abs = outside.path().join("outside.dwbackup");
    let traversal_abs = format!("{}/../escaped.dwbackup", nested.display());
    let inside_abs = backup_dir.join("inside-abs.dwbackup");
    for bad in [
        outside_abs.to_str().unwrap(),
        traversal_abs.as_str(),
        inside_abs.to_str().unwrap(),
        "..",
        ".",
        "../outside.dwbackup",
        "sub/nested.dwbackup",
        "sub\\nested.dwbackup",
    ] {
        demo.err(
            "backup_wallet",
            json!({ "walletId": wallet, "fileName": bad, "backupPassphrase": null }),
            "invalid_argument",
        );
    }
    assert!(!outside_abs.exists());
    assert!(!outside.path().join("escaped.dwbackup").exists());
    assert!(!inside_abs.exists());

    let written = demo.ok(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "manual.dwbackup", "backupPassphrase": null }),
    );
    let expected = backup_dir.join("manual.dwbackup");
    assert_eq!(written["path"], json!(expected.to_str().unwrap()));
    // A computer has no share sheet: the report says nothing of one.
    assert_eq!(written["shared"], json!(null));
    assert!(expected.is_file());
    let original = std::fs::read(&expected).unwrap();

    // Existing file in the backup directory is never overwritten.
    demo.err(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "manual.dwbackup", "backupPassphrase": null }),
        "backup.destination_unwritable",
    );
    assert_eq!(std::fs::read(&expected).unwrap(), original);
}

/// `#2037`: `export_for_core` writes only a new bare file name directly inside
/// the active session's backup directory — never an outside path, `..`, an
/// absolute path, or over an existing file.
#[test]
fn export_for_core_writes_only_a_new_bare_file_name_inside_backup_directory() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("set_backup_policy", json!({ "keep": 0 }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    let grant = reveal_grant(&demo, &wallet);

    let outside = dw_testutil::private_tempdir();
    let nested = outside.path().join("nested");
    std::fs::create_dir(&nested).unwrap();

    let outside_abs = outside.path().join("outside-dumpwallet.txt");
    let traversal_abs = format!("{}/../escaped-dumpwallet.txt", nested.display());
    let inside_abs = backup_dir.join("inside-abs.txt");
    for bad in [
        outside_abs.to_str().unwrap(),
        traversal_abs.as_str(),
        inside_abs.to_str().unwrap(),
        "..",
        ".",
        "../outside-dumpwallet.txt",
        "sub/nested.txt",
        "sub\\nested.txt",
    ] {
        demo.err(
            "export_for_core",
            json!({
                "walletId": wallet,
                "format": "dumpWallet",
                "fileName": bad,
                "grantId": grant,
            }),
            "invalid_argument",
        );
    }
    assert!(!outside_abs.exists());
    assert!(!outside.path().join("escaped-dumpwallet.txt").exists());
    assert!(!inside_abs.exists());

    // The refused paths never consumed the revealSecret grant, so the valid export uses it.
    let written = demo.ok(
        "export_for_core",
        json!({
            "walletId": wallet,
            "format": "dumpWallet",
            "fileName": "export-dumpwallet.txt",
            "grantId": grant,
        }),
    );
    let expected = backup_dir.join("export-dumpwallet.txt");
    assert_eq!(written["path"], json!(expected.to_str().unwrap()));
    assert_eq!(written["shared"], json!(null));
    assert!(expected.is_file());
    let original = std::fs::read(&expected).unwrap();

    // Existing file in the backup directory is never overwritten.
    let second_grant = reveal_grant(&demo, &wallet);
    demo.err(
        "export_for_core",
        json!({
            "walletId": wallet,
            "format": "dumpWallet",
            "fileName": "export-dumpwallet.txt",
            "grantId": second_grant,
        }),
        "compat.destination_unwritable",
    );
    assert_eq!(std::fs::read(&expected).unwrap(), original);
}

fn reveal_grant(demo: &Demo, wallet: &Value) -> Value {
    demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "revealSecret" },
            "walletId": wallet,
            "credential": { "kind": "passphrase", "passphrase": "pw" },
        }),
    )["id"]
        .clone()
}

/// `#2037`: a backup folder removed while the wallet is open is created
/// again (owner-only on Unix) before a manual backup or Dash Core export.
#[test]
fn backup_and_export_recreate_a_removed_backup_directory() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("set_backup_policy", json!({ "keep": 0 }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    let remove = || {
        if backup_dir.exists() {
            std::fs::remove_dir_all(&backup_dir).unwrap();
        }
        assert!(std::fs::symlink_metadata(&backup_dir).is_err());
    };
    let owner_only = || {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&backup_dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    };

    remove();
    demo.ok(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "again.dwbackup", "backupPassphrase": null }),
    );
    assert!(backup_dir.join("again.dwbackup").is_file());
    owner_only();

    remove();
    let grant = reveal_grant(&demo, &wallet);
    demo.ok(
        "export_for_core",
        json!({
            "walletId": wallet,
            "format": "dumpWallet",
            "fileName": "again-dumpwallet.txt",
            "grantId": grant,
        }),
    );
    assert!(backup_dir.join("again-dumpwallet.txt").is_file());
    owner_only();
}

/// `#2037`: a file in place of the backup folder refuses a manual backup and
/// a Dash Core export before the export's grant is redeemed.
#[test]
fn backup_and_export_refuse_a_file_in_place_of_the_backup_directory() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("set_backup_policy", json!({ "keep": 0 }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    if backup_dir.exists() {
        std::fs::remove_dir_all(&backup_dir).unwrap();
    }
    std::fs::write(&backup_dir, b"not a folder").unwrap();

    demo.err(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "x.dwbackup", "backupPassphrase": null }),
        "backup.destination_unwritable",
    );
    let grant = reveal_grant(&demo, &wallet);
    let export = json!({
        "walletId": wallet,
        "format": "dumpWallet",
        "fileName": "x-dumpwallet.txt",
        "grantId": grant,
    });
    demo.err(
        "export_for_core",
        export.clone(),
        "compat.destination_unwritable",
    );
    assert_eq!(std::fs::read(&backup_dir).unwrap(), b"not a folder");

    std::fs::remove_file(&backup_dir).unwrap();
    demo.ok("export_for_core", export);
    assert!(backup_dir.join("x-dumpwallet.txt").is_file());
}

/// `#2037`: a backup folder replaced by a link to another folder refuses a
/// manual backup and a Dash Core export, writes nothing through the link and
/// leaves the export's grant unredeemed.
#[cfg(unix)]
#[test]
fn backup_and_export_refuse_a_linked_backup_directory() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    demo.ok("set_backup_policy", json!({ "keep": 0 }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    if backup_dir.exists() {
        std::fs::remove_dir_all(&backup_dir).unwrap();
    }
    let elsewhere = dw_testutil::private_tempdir();
    std::os::unix::fs::symlink(elsewhere.path(), &backup_dir).unwrap();

    demo.err(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "linked.dwbackup", "backupPassphrase": null }),
        "backup.destination_unwritable",
    );
    let grant = reveal_grant(&demo, &wallet);
    let export = json!({
        "walletId": wallet,
        "format": "dumpWallet",
        "fileName": "linked-dumpwallet.txt",
        "grantId": grant,
    });
    demo.err(
        "export_for_core",
        export.clone(),
        "compat.destination_unwritable",
    );
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    assert!(
        std::fs::symlink_metadata(&backup_dir)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    std::fs::remove_file(&backup_dir).unwrap();
    demo.ok("export_for_core", export);
    assert!(backup_dir.join("linked-dumpwallet.txt").is_file());
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

/// Two-step payments over IPC: a wallet has none at first, a route it does
/// not hold is refused by every route command, and a quote for something
/// that is not a Dash address is refused before anything moves.
#[test]
fn send_routes_over_ipc() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    assert_eq!(
        demo.ok("send_routes", json!({ "walletId": wallet })),
        json!([])
    );
    for cmd in [
        "send_route_cancel",
        "send_route_dismiss",
        "send_route_resume",
    ] {
        demo.err(
            cmd,
            json!({ "walletId": wallet, "id": "no-such-route" }),
            "send.route_refused",
        );
    }
    demo.err(
        "send_route_finish",
        json!({ "walletId": wallet, "id": "no-such-route", "grant": "no-grant", "acceptEarlier": [] }),
        "send.route_refused",
    );
    let refused = demo.call(
        "send_route_quote",
        json!({ "walletId": wallet, "source": "platform", "recipient": "not an address", "amountDuffs": 100_000 }),
    );
    assert!(refused.is_err(), "{refused:?}");
    // With the sync off no payment starts that would first move Dash, and none is recorded.
    assert_eq!(
        demo.ok("payment_sync", json!({ "walletId": wallet })),
        "stopped"
    );
    for source in ["platform", "shielded"] {
        let refused = demo.err(
            "send_route_start",
            json!({ "walletId": wallet, "source": source, "recipient": "any", "amountDuffs": 100_000, "step1Credits": "1", "spendGrant": "no-grant", "grant": "no-grant", "confirmUnrecorded": false, "acceptEarlier": [] }),
            "platform.sync_not_ready",
        );
        assert_eq!(
            refused["data"],
            json!({ "kind": "reason", "reason": "stopped" })
        );
    }
    assert_eq!(
        demo.ok("send_routes", json!({ "walletId": wallet })),
        json!([])
    );
}

/// A refused step 1 surely left nothing while its approval was not used, or
/// when the engine's last look before the move refused it. Once the
/// approval was used, or is gone, nobody can tell from it. So of a vault
/// with no passphrase, and of an approval the signing window gave without
/// asking, the one that is charged to it.
#[test]
fn a_refused_first_step_left_nothing_while_its_approval_is_unused() {
    use crate::api::identity::send_route::nothing_left;
    use crate::error::{EngineCode, ErrorCode, PlatformCode};
    use tauri::Manager;

    for (passphrase, from_window) in [(None, false), (Some("pw"), true)] {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": passphrase }));
        let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
        let approval = demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "platformOp", "maxDuffs": 1000, "maxCredits": "1000" },
                "walletId": wallet,
                "credential": { "kind": "unencrypted" },
            }),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let session =
            tauri::async_runtime::block_on(demo.app.state::<crate::state::AppState>().session())
                .unwrap();
        let vault = session.vault();
        assert_eq!(vault.grant_was_asked(&approval).unwrap(), !from_window);
        let left = |code| nothing_left(vault, &approval, code);
        let behind = ErrorCode::Platform(PlatformCode::SyncNotReady);
        assert!(left(EngineCode::InvalidArgument.into()));
        assert!(left(behind));
        let id = crate::state::parse_wallet_id(wallet.as_str().unwrap()).unwrap();
        vault
            .redeem_grant(&approval, dw_vault::GrantKind::PlatformOp, Some(&id.0))
            .unwrap();
        assert!(!left(EngineCode::InvalidArgument.into()));
        assert!(!left(ErrorCode::Platform(PlatformCode::BroadcastUnknown)));
        assert!(left(behind));
    }
}

#[test]
fn backup_and_import_commands_open_only_dialog_chosen_or_listed_paths() {
    use std::sync::Mutex;

    use crate::shell::files::FileRequest;

    let outside = dw_testutil::private_tempdir();

    // Build real fixture files in an isolated source Demo: a `.dwbackup` (two copies)
    // and a Dash Core `dumpwallet` export, plus a real `wallet.dat` from testdata.
    let (chosen_backup, unchosen_backup, dump_path, wallet_dat_path) = {
        let src = Demo::new();
        src.open();
        src.ok("create_vault", json!({ "passphrase": "pw" }));
        let w1 = src.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"]
            .as_str()
            .unwrap()
            .to_owned();
        let w2 = src.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"]
            .as_str()
            .unwrap()
            .to_owned();
        let backed = src.ok(
            "backup_wallet",
            json!({ "walletId": w1, "fileName": "src.dwbackup", "backupPassphrase": null }),
        );
        let grant = reveal_grant(&src, &json!(w2));
        let exported = src.ok(
            "export_for_core",
            json!({
                "walletId": w2,
                "format": "dumpWallet",
                "fileName": "src-dump.txt",
                "grantId": grant,
            }),
        );
        let chosen_backup = outside.path().join("chosen.dwbackup");
        let unchosen_backup = outside.path().join("unchosen.dwbackup");
        let dump_path = outside.path().join("dump.txt");
        let wallet_dat_path = outside.path().join("wallet.dat");
        std::fs::copy(backed["path"].as_str().unwrap(), &chosen_backup).unwrap();
        std::fs::copy(backed["path"].as_str().unwrap(), &unchosen_backup).unwrap();
        std::fs::copy(exported["path"].as_str().unwrap(), &dump_path).unwrap();
        let fixture_dat = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../testdata/compat/walletdat/desc_plain.dat");
        std::fs::copy(&fixture_dat, &wallet_dat_path).unwrap();
        (chosen_backup, unchosen_backup, dump_path, wallet_dat_path)
    };

    let demo = Demo::new();
    let answer: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::new(Mutex::new(None));
    let shell = demo.app.state::<crate::state::AppState>().shell.clone();
    shell.on_choose(Box::new({
        let answer = Arc::clone(&answer);
        move |_req: FileRequest| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let _ = tx.send(answer.lock().unwrap().clone());
            rx
        }
    }));
    let set_choice = |p: &std::path::Path| *answer.lock().unwrap() = Some(p.to_path_buf());
    let path_str = |p: &std::path::Path| p.to_str().unwrap().to_owned();

    // Before open_network (no session): unchosen paths must be refused for read_backup_header
    // and inspect_wallet_file; save dialogs and unrelated open purposes must not grant access.
    demo.err(
        "read_backup_header",
        json!({ "path": path_str(&unchosen_backup) }),
        "invalid_argument",
    );
    demo.err(
        "inspect_wallet_file",
        json!({ "path": path_str(&unchosen_backup) }),
        "invalid_argument",
    );
    set_choice(&unchosen_backup);
    demo.ok(
        "choose_file_path",
        json!({ "purpose": "walletFile", "save": true, "suggestedName": "unchosen.dwbackup" }),
    );
    demo.ok(
        "choose_file_path",
        json!({ "purpose": "psbt", "save": false, "suggestedName": null }),
    );
    demo.err(
        "read_backup_header",
        json!({ "path": path_str(&unchosen_backup) }),
        "invalid_argument",
    );
    demo.err(
        "inspect_wallet_file",
        json!({ "path": path_str(&unchosen_backup) }),
        "invalid_argument",
    );

    // Picking a backup via walletBackup open dialog authorizes read_backup_header and
    // inspect_wallet_file before open_network.
    set_choice(&chosen_backup);
    assert_eq!(
        demo.ok(
            "choose_file_path",
            json!({ "purpose": "walletBackup", "save": false, "suggestedName": null })
        ),
        json!(path_str(&chosen_backup))
    );
    assert_eq!(
        demo.ok(
            "read_backup_header",
            json!({ "path": path_str(&chosen_backup) })
        )["format"],
        "dwbackup"
    );
    assert_eq!(
        demo.ok(
            "inspect_wallet_file",
            json!({ "path": path_str(&chosen_backup) })
        )["kind"],
        "dwBackup"
    );

    // Open session and create an unlocked vault.
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let opts = json!({ "name": null, "birthHeight": 0, "coreCompat": false, "lookahead": null });

    // Unchosen paths are refused for all five commands.
    demo.err(
        "restore_backup",
        json!({ "path": path_str(&unchosen_backup), "passphrase": "pw" }),
        "invalid_argument",
    );
    demo.err(
        "import_dump_wallet",
        json!({ "path": path_str(&dump_path), "options": opts }),
        "invalid_argument",
    );
    demo.err(
        "import_wallet_dat",
        json!({ "path": path_str(&wallet_dat_path), "walletPassphrase": null, "options": opts }),
        "invalid_argument",
    );

    // A path picked via walletBackup works for restore_backup, not Core imports.
    demo.err(
        "import_dump_wallet",
        json!({ "path": path_str(&chosen_backup), "options": opts }),
        "invalid_argument",
    );
    let restored = demo.ok(
        "restore_backup",
        json!({ "path": path_str(&chosen_backup), "passphrase": "pw" }),
    );
    assert_eq!(restored.as_array().unwrap().len(), 1);

    // Picking dump.txt and wallet.dat via walletFile open dialog lets inspect + import succeed.
    set_choice(&dump_path);
    demo.ok(
        "choose_file_path",
        json!({ "purpose": "walletFile", "save": false, "suggestedName": null }),
    );
    assert_eq!(
        demo.ok(
            "inspect_wallet_file",
            json!({ "path": path_str(&dump_path) })
        )["kind"],
        "dumpWallet"
    );
    let dump_import = demo.ok(
        "import_dump_wallet",
        json!({ "path": path_str(&dump_path), "options": opts }),
    );
    assert!(dump_import["walletId"].is_string());

    set_choice(&wallet_dat_path);
    demo.ok(
        "choose_file_path",
        json!({ "purpose": "walletFile", "save": false, "suggestedName": null }),
    );
    assert_eq!(
        demo.ok(
            "inspect_wallet_file",
            json!({ "path": path_str(&wallet_dat_path) })
        )["kind"],
        "walletDatSqlite"
    );
    let dat_import = demo.ok(
        "import_wallet_dat",
        json!({ "path": path_str(&wallet_dat_path), "walletPassphrase": null, "options": opts }),
    );
    assert!(dat_import["walletId"].is_string());

    // Backups created or listed in the app's own backup directory work for restore/header/inspect,
    // never for Core imports; unlisted files and Core exports in the backup directory are refused.
    let w_restored = restored[0].as_str().unwrap().to_owned();
    let local_backup = demo.ok(
        "backup_wallet",
        json!({ "walletId": w_restored, "fileName": "local.dwbackup", "backupPassphrase": null }),
    );
    let local_path = local_backup["path"].as_str().unwrap().to_owned();
    assert_eq!(
        demo.ok("read_backup_header", json!({ "path": local_path }))["format"],
        "dwbackup"
    );
    assert_eq!(
        demo.ok("inspect_wallet_file", json!({ "path": local_path }))["kind"],
        "dwBackup"
    );
    demo.err(
        "import_dump_wallet",
        json!({ "path": local_path, "options": opts }),
        "invalid_argument",
    );
    demo.err(
        "import_wallet_dat",
        json!({ "path": local_path, "walletPassphrase": null, "options": opts }),
        "invalid_argument",
    );
    // Remove the wallet, then restore from the backup written to the app's backup directory.
    let wipe_grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "wipe" },
            "walletId": w_restored,
            "credential": { "kind": "passphrase", "passphrase": "pw" },
        }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.ok(
        "remove_wallet",
        json!({ "walletId": w_restored, "grantId": wipe_grant }),
    );
    let restored_again = demo.ok(
        "restore_backup",
        json!({ "path": local_path, "passphrase": "pw" }),
    );
    assert_eq!(restored_again, json!([w_restored]));

    // An unlisted file copied into the backup directory and a Core export written there are refused.
    let backup_dir =
        std::path::PathBuf::from(demo.ok("backup_directory", json!({})).as_str().unwrap());
    let unlisted = backup_dir.join("unlisted.dwbackup");
    std::fs::copy(&unchosen_backup, &unlisted).unwrap();
    demo.err(
        "read_backup_header",
        json!({ "path": path_str(&unlisted) }),
        "invalid_argument",
    );
    demo.err(
        "inspect_wallet_file",
        json!({ "path": path_str(&unlisted) }),
        "invalid_argument",
    );
    demo.err(
        "restore_backup",
        json!({ "path": path_str(&unlisted), "passphrase": "pw" }),
        "invalid_argument",
    );
    // An automatic backup in the backup directory becomes accepted once listed by automatic_backups.
    let auto_file = backup_dir.join(format!("{w_restored}.2026-01-01-00-00.dwbackup"));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let written = loop {
        let made = std::fs::read_dir(&backup_dir).unwrap().find_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            (name.starts_with(&format!("{w_restored}.")) && name.ends_with(".dwbackup"))
                .then(|| backup_dir.join(name))
        });
        if let Some(path) = made {
            break path;
        }
        assert!(until > std::time::Instant::now(), "no automatic backup");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    std::fs::copy(written, &auto_file).unwrap();
    demo.err(
        "restore_backup",
        json!({ "path": path_str(&auto_file), "passphrase": "pw" }),
        "invalid_argument",
    );
    let listed = demo.ok("automatic_backups", json!({ "walletId": w_restored }));
    let auto_listed = listed
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["path"].as_str() == Some(auto_file.to_str().unwrap()));
    assert!(auto_listed, "expected {auto_file:?} in {listed}");
    assert_eq!(
        demo.ok(
            "read_backup_header",
            json!({ "path": path_str(&auto_file) })
        )["format"],
        "dwbackup"
    );
    assert_eq!(
        demo.ok(
            "inspect_wallet_file",
            json!({ "path": path_str(&auto_file) })
        )["kind"],
        "dwBackup"
    );
    demo.err(
        "restore_backup",
        json!({ "path": path_str(&auto_file), "passphrase": "pw" }),
        "backup.already_exists",
    );
    demo.err(
        "import_dump_wallet",
        json!({ "path": path_str(&auto_file), "options": opts }),
        "invalid_argument",
    );
    let grant = reveal_grant(&demo, &json!(w_restored));
    let core_export = demo.ok(
        "export_for_core",
        json!({
            "walletId": w_restored,
            "format": "dumpWallet",
            "fileName": "core-in-backup-dir.txt",
            "grantId": grant,
        }),
    );
    demo.err(
        "import_dump_wallet",
        json!({ "path": core_export["path"], "options": opts }),
        "invalid_argument",
    );

    // Replacing a listed backup with a symlink must be refused on Unix.
    #[cfg(unix)]
    {
        std::fs::remove_file(&local_path).unwrap();
        std::os::unix::fs::symlink(&unchosen_backup, &local_path).unwrap();
        demo.err(
            "read_backup_header",
            json!({ "path": local_path }),
            "invalid_argument",
        );
        demo.err(
            "restore_backup",
            json!({ "path": local_path, "passphrase": "pw" }),
            "invalid_argument",
        );
    }
}

#[test]
fn choose_file_path_passes_open_dialog_hint_and_accepts_trailing_space_name() {
    let demo = Demo::new();
    let seen = Arc::new(std::sync::Mutex::new(
        Vec::<crate::shell::files::FileRequest>::new(),
    ));
    let next_choice = Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
    {
        let seen = seen.clone();
        let next_choice = next_choice.clone();
        let shell = demo.app.state::<crate::state::AppState>().shell.clone();
        shell.on_choose(Box::new(move |req| {
            seen.lock().unwrap().push(req);
            let chosen = next_choice.lock().unwrap().take();
            let (tx, rx) = tokio::sync::oneshot::channel();
            let _ = tx.send(chosen);
            rx
        }));
    }

    let hint = "/home/user/Documents/wallet.dat ";
    let dir = dw_testutil::private_tempdir();
    let chosen_target = dir.path().join("picked.dwbackup");
    *next_choice.lock().unwrap() = Some(chosen_target.clone());
    let picked = demo.ok(
        "choose_file_path",
        json!({ "purpose": "walletFile", "save": false, "suggestedName": hint }),
    );
    assert_eq!(picked, json!(chosen_target.to_str().unwrap()));

    // Save dialogs still strip directory components from suggestedName.
    *next_choice.lock().unwrap() = Some(chosen_target.clone());
    demo.ok(
        "choose_file_path",
        json!({ "purpose": "walletBackup", "save": true, "suggestedName": hint }),
    );

    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].start_directory,
        Some(std::path::PathBuf::from("/home/user/Documents"))
    );
    assert_eq!(requests[0].suggested_name.as_deref(), Some("wallet.dat "));
    assert_eq!(requests[1].start_directory, None);
    assert_eq!(requests[1].suggested_name.as_deref(), Some("wallet.dat"));
    drop(requests);

    #[cfg(unix)]
    {
        let spaced = dir.path().join("spaced.dwbackup ");
        std::fs::write(&spaced, b"not a backup").unwrap();
        *next_choice.lock().unwrap() = Some(spaced.clone());
        let picked_spaced = demo.ok(
            "choose_file_path",
            json!({ "purpose": "walletFile", "save": false, "suggestedName": null }),
        );
        assert_eq!(picked_spaced, json!(spaced.to_str().unwrap()));
        assert_eq!(
            demo.ok(
                "inspect_wallet_file",
                json!({ "path": spaced.to_str().unwrap() })
            )["kind"],
            "unknown"
        );
    }
}

/// What a payment's form is answered while it is filled in goes unlogged;
/// what it then sends does not.
#[test]
fn a_forms_refusals_are_not_logged() {
    use crate::ipc::is_a_forms_answer;
    for form in [
        "draft_set_recipients",
        "draft_estimate",
        "max_spendable",
        "parse_payment_uri",
        "classify_address",
        "send_route_quote",
        "shielded_most",
        "dex_preview_quote",
        "resolve_user",
    ] {
        assert!(is_a_forms_answer(form, "internal"), "{form}");
    }
    for mistyped in [
        "vault.wrong_passphrase",
        "app.pin_wrong",
        "app.device_unlock_cancelled",
    ] {
        assert!(is_a_forms_answer("authorize_set", mistyped), "{mistyped}");
        assert!(!is_a_forms_answer("unlock", mistyped), "{mistyped}");
    }
    assert!(!is_a_forms_answer("authorize", "storage"));
    for sent in [
        "draft_prepare",
        "draft_broadcast",
        "send_route_start",
        "shielded_send",
        "open_network",
        "check_for_update",
        "create_wallet",
        "dex_order_save",
    ] {
        assert!(!is_a_forms_answer(sent, "internal"), "{sent}");
    }
}

/// A command the renderer polls while it fails is logged once, again when
/// its code changes, and again after the interval.
#[test]
fn a_repeated_command_failure_is_logged_once_per_interval() {
    use crate::ipc::{FAILURE_LOG_EVERY, failure_is_news};
    let mut last = std::collections::HashMap::new();
    let t0 = Instant::now();
    let secs = std::time::Duration::from_secs;
    assert!(failure_is_news(
        &mut last,
        "sync_status",
        "spv_not_running",
        t0
    ));
    assert!(!failure_is_news(
        &mut last,
        "sync_status",
        "spv_not_running",
        t0 + secs(5)
    ));
    assert!(failure_is_news(
        &mut last,
        "node_info",
        "spv_not_running",
        t0 + secs(5)
    ));
    assert!(failure_is_news(
        &mut last,
        "sync_status",
        "io",
        t0 + secs(10)
    ));
    assert!(failure_is_news(
        &mut last,
        "sync_status",
        "spv_not_running",
        t0 + secs(15)
    ));
    assert!(!failure_is_news(
        &mut last,
        "sync_status",
        "spv_not_running",
        t0 + secs(20)
    ));
    assert!(failure_is_news(
        &mut last,
        "sync_status",
        "spv_not_running",
        t0 + secs(15) + FAILURE_LOG_EVERY
    ));
}
