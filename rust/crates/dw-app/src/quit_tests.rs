//! Quitting (issue 426): the open wallet locks although its close hangs, the engine's close has a
//! limit, and a quit cut short leaves a folder the next start opens as it was.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::Manager;

use crate::ipc_tests::Demo;
use crate::shell::quit::close_engine;
use crate::state::{AppState, HUNG_QUIT_LIMIT, QUIT_LIMIT};

const LIMIT: Duration = Duration::from_millis(400);
/// A payment's wait for the network's echo (dash-spv's `BroadcastConfig` and its grace).
const ECHO_WAIT: Duration = Duration::from_secs(65);
/// A close that never ends, as far as a test can wait.
const HUNG: Duration = Duration::from_secs(3600);

/// An open network with an unlocked wallet, whose quit has `LIMIT` and an engine that hangs for `close`.
fn unlocked(demo: &Demo, close: Duration) {
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    let state = demo.handle().state::<AppState>();
    *state.quit_for_test.lock().unwrap() = Some((LIMIT, close));
}

/// Quits on this thread as `RunEvent::Exit` does; how long it took. The app's own teardown closes
/// normally again.
fn quit(demo: &Demo) -> Duration {
    let limit = (demo
        .handle()
        .state::<AppState>()
        .quit_for_test
        .lock()
        .unwrap())
    .unwrap()
    .0;
    quit_with(demo, || {
        let _ = close_engine(demo.handle(), limit);
    })
}

/// As the Windows updater and the phones do.
fn shut_down(demo: &Demo) -> Duration {
    let state = demo.handle().state::<AppState>();
    quit_with(demo, || {
        tauri::async_runtime::block_on(Box::pin(state.shutdown_engine())).unwrap()
    })
}

fn quit_with(demo: &Demo, close: impl FnOnce()) -> Duration {
    let state = demo.handle().state::<AppState>();
    let at = Instant::now();
    close();
    let took = at.elapsed();
    *state.quit_for_test.lock().unwrap() = None;
    took
}

fn vault_state(demo: &Demo) -> dw_vault::LockState {
    let session = demo.handle().state::<AppState>().session_for_lock();
    session.expect("a session").vault().status().state
}

#[test]
fn a_quit_locks_the_wallet_while_its_close_hangs_and_gives_up_at_its_limit() {
    for close in [quit, shut_down] {
        let demo = Demo::new();
        unlocked(&demo, HUNG);
        let took = close(&demo);
        assert!(took >= LIMIT, "{took:?}");
        assert!(took < Duration::from_secs(20), "{took:?}");
        // The hung close locked nothing: the quit did.
        assert_eq!(vault_state(&demo), dw_vault::LockState::Locked);
        let unlock = demo.call("unlock", json!({ "passphrase": "typed" }));
        assert_eq!(
            vault_state(&demo),
            dw_vault::LockState::Locked,
            "{unlock:?}"
        );
    }
}

/// The Windows updater and the phones wait no longer than the limit for a lock held up by a vault write;
/// it still locks once that ends.
#[test]
fn a_lock_held_up_by_a_vault_write_does_not_outlast_the_limit() {
    let demo = Demo::new();
    unlocked(&demo, HUNG);
    let state = demo.handle().state::<AppState>();
    let held = Duration::from_secs(6);
    *state.quit_lock_waits.lock().unwrap() = held;
    let took = shut_down(&demo);
    *state.quit_lock_waits.lock().unwrap() = Duration::ZERO;
    assert!(took >= LIMIT && took < held, "{took:?}");
    let until = Instant::now() + Duration::from_secs(60);
    while vault_state(&demo) != dw_vault::LockState::Locked {
        assert!(Instant::now() < until, "never locked");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The short time is the close's alone: what the lock waits for is not cut by it.
#[test]
fn a_start_that_hangs_leaves_the_lock_its_time() {
    let demo = Demo::new();
    unlocked(&demo, HUNG);
    let state = demo.handle().state::<AppState>();
    dw_engine::test_support::hang_start(&state.session_for_lock().expect("a session"));
    let whole = Duration::from_secs(60);
    *state.quit_for_test.lock().unwrap() = Some((whole, HUNG));
    let held = Duration::from_secs(3);
    *state.quit_lock_waits.lock().unwrap() = held;
    let took = shut_down(&demo);
    *state.quit_lock_waits.lock().unwrap() = Duration::ZERO;
    assert!(took >= held + HUNG_QUIT_LIMIT && took < whole, "{took:?}");
    assert_eq!(vault_state(&demo), dw_vault::LockState::Locked);
}

/// A command that never lets go of the session does not hold up the lock.
#[test]
fn a_quit_locks_the_wallet_while_a_command_holds_the_session() {
    let demo = Demo::new();
    unlocked(&demo, HUNG);
    let state = demo.handle().state::<AppState>();
    let slot = tauri::async_runtime::block_on(state.session_slot());
    quit(&demo);
    assert_eq!(vault_state(&demo), dw_vault::LockState::Locked);
    drop(slot);
}

#[test]
fn a_quit_that_can_close_waits_for_it_and_not_for_its_limit() {
    let demo = Demo::new();
    unlocked(&demo, Duration::ZERO);
    *demo
        .handle()
        .state::<AppState>()
        .quit_for_test
        .lock()
        .unwrap() = Some((HUNG, Duration::ZERO));
    let dir = network_dir(&demo);
    quit(&demo);
    assert!(!dir.join(".session-open").exists(), "closed cleanly");
}

#[test]
fn the_limit_leaves_a_payment_going_out_its_time() {
    let drain = dw_engine::platform::lease::LeaseConfig::default().permit_ttl;
    assert!(QUIT_LIMIT > drain + ECHO_WAIT);
}

/// A quit is over before the next launch gives up on the data folder, but only while a start hangs and
/// nothing is on its way.
#[test]
fn a_quit_gives_a_start_that_hangs_little_time_unless_something_is_on_its_way() {
    use dw_engine::test_support::{
        CloseFence, hang_start, hold_close_fence, set_lease_calls, set_mixing,
    };
    assert!(HUNG_QUIT_LIMIT < crate::instance::InstanceLock::LAUNCH_WAIT);
    let demo = Demo::new();
    unlocked(&demo, Duration::ZERO);
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().expect("a session");
    let wallet = demo.ok("list_wallets", json!({}))[0]["walletId"].clone();
    let id: dw_engine::WalletId = wallet.as_str().unwrap().parse().unwrap();
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "platformOp", "maxDuffs": 1000, "maxCredits": "1000" },
            "walletId": wallet,
            "credential": { "kind": "passphrase", "passphrase": "typed" },
        }),
    )["id"]
        .clone();
    demo.ok(
        "begin_flow",
        json!({ "walletId": wallet, "flow": "contactRequest", "grants": [grant] }),
    );
    hang_start(&session);
    // The first quit ends the flow's lease, which it saw before.
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "a Platform flow");
    assert_eq!(vault_state(&demo), dw_vault::LockState::Locked);
    set_lease_calls(&session, 1);
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "its call still runs");
    set_lease_calls(&session, 0);
    assert_eq!(state.begin_quit(), HUNG_QUIT_LIMIT);

    let payment = state.broadcasting();
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "a payment");
    drop(payment);
    let shielded = hold_close_fence(&session, CloseFence::ShieldedSpend, LIMIT);
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "a Shielded call");
    drop(shielded);
    let write = session.vault().hold_writes_for_test();
    // The write, not the lock: that may wait for it.
    assert_eq!(state.quit_lock().0, QUIT_LIMIT, "a new PIN");
    drop(write);
    let changes = tauri::async_runtime::block_on(state.device.changes());
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "a device slot");
    drop(changes);
    set_mixing(&session, id, true);
    assert_eq!(state.begin_quit(), QUIT_LIMIT, "mixing");
    set_mixing(&session, id, false);
    assert_eq!(state.begin_quit(), HUNG_QUIT_LIMIT);
}

/// A start on its way up, however long the engine's own look takes, keeps a quit's full time.
#[test]
fn a_quit_that_no_start_holds_up_has_its_full_time() {
    let demo = Demo::new();
    assert_eq!(demo.handle().state::<AppState>().begin_quit(), QUIT_LIMIT);
    let demo = Demo::new();
    unlocked(&demo, Duration::ZERO);
    assert_eq!(demo.handle().state::<AppState>().begin_quit(), QUIT_LIMIT);
}

fn network_dir(demo: &Demo) -> PathBuf {
    let session = demo.handle().state::<AppState>().session_for_lock();
    session.expect("a session").data_dir().to_owned()
}

const PROBE: &str = "DW_CUT_QUIT_PROBE";

/// Run by the test below in a process of its own: a quit cut short, then the process's end.
#[test]
fn cut_quit_probe() {
    let Some(root) = std::env::var_os(PROBE) else {
        return;
    };
    let demo = Demo::launched(|launch, _| launch.data_dir = Some(root.into()));
    unlocked(&demo, HUNG);
    quit(&demo);
    assert!(
        network_dir(&demo).join(".session-open").exists(),
        "not closed"
    );
    std::process::exit(7);
}

/// How `child` ended; `None` when it had not after `limit`, and it is killed.
fn wait_or_kill(child: &mut std::process::Child, limit: Duration) -> Option<i32> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    None
}

#[test]
fn a_quit_cut_short_leaves_the_folder_free_and_the_wallet_as_it_was() {
    let dir = dw_testutil::private_tempdir();
    let root = dir.path().join("data");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "quit_tests::cut_quit_probe", "--test-threads=1"])
        .env(PROBE, &root)
        .env("TMPDIR", dir.path())
        .env("TMP", dir.path())
        .env("TEMP", dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let code = wait_or_kill(&mut child, Duration::from_secs(120));
    assert_eq!(code, Some(7));
    let lock = crate::instance::InstanceLock::acquire(&root, Duration::ZERO);
    drop(lock.expect("the folder is free"));
    let demo = Demo::launched(|launch, _| launch.data_dir = Some(root));
    demo.open();
    let status = demo.ok("unlock", json!({ "passphrase": "typed" }));
    assert_eq!(status["state"], "unlocked", "{status}");
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        1
    );
}
