//! K3-1: the shell's lock and the window's end never give up for, or wait on, a command holding
//! the session slot, and a lock the engine cannot make still locks the vault.

use std::time::Duration;

use serde_json::json;
use tauri::Manager;

use super::*;
use crate::ipc_tests::Demo;

fn unlocked_demo() -> (Demo, serde_json::Value) {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "pw" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let spend = json!({
        "purpose": { "kind": "spend", "maxDuffs": 1000 },
        "walletId": wallet,
        "credential": { "kind": "unencrypted" },
    });
    // The signing window is open: a payment needs no credential.
    demo.ok("authorize", spend.clone());
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    (demo, spend)
}

/// The return arrives while a long command (an open, a close, a switch) holds the session slot:
/// the lock neither waits for it nor gives up.
#[test]
fn a_return_locks_the_vault_while_a_command_holds_the_session() {
    let (demo, _) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(async {
        let held = state.session_slot().await;
        let locked = tokio::time::timeout(
            Duration::from_secs(10),
            lock_fail_closed(demo.handle(), "test"),
        )
        .await
        .expect("the lock does not wait for the slot");
        assert!(locked);
        let vault = held.as_ref().unwrap().vault().status();
        assert_eq!(vault.state, dw_vault::LockState::Locked);
    });
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "locked");
}

/// The lock emitted for the renderer (it closes the wallet's screens on it).
fn heard_locked(events: &std::sync::Mutex<Vec<String>>) -> bool {
    let heard = || {
        events.lock().unwrap().iter().any(|e| {
            let e: serde_json::Value = serde_json::from_str(e).unwrap_or_default();
            e["kind"] == "vaultLockState" && e["state"] == "locked"
        })
    };
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while !heard() {
        if std::time::Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// The engine's lock fails (as it does once a close sealed its session): the session locks
/// without admission, the renderer hears the lock, and an unlock afterwards works
/// as after any lock.
#[test]
fn a_lock_the_engine_fails_still_locks_the_vault() {
    let (demo, spend) = unlocked_demo();
    let events = demo.events();
    let started = std::time::Instant::now();
    let within = Duration::from_secs(30);
    let locked =
        tauri::async_runtime::block_on(lock_using(demo.handle(), "test", within, |_| async {
            Err(AppError::from(dw_engine::EngineError::NetworkNotOpen(
                "test".into(),
            )))
        }));
    assert!(locked);
    // At once: a failed engine lock does not wait out the bound.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "locked");
    assert!(heard_locked(&events), "{:?}", events.lock().unwrap());
    demo.err("authorize", spend.clone(), "vault.locked");
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// The engine's lock is held up before its gate: the vault locks itself once the bound passes.
#[test]
fn a_lock_the_engine_holds_up_still_locks_the_vault_within_its_bound() {
    let (demo, _) = unlocked_demo();
    let events = demo.events();
    let within = Duration::from_millis(100);
    let started = std::time::Instant::now();
    let locked = tauri::async_runtime::block_on(lock_using(demo.handle(), "test", within, |_| {
        std::future::pending::<Result<(), AppError>>()
    }));
    assert!(locked);
    assert!(started.elapsed() >= within);
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "locked");
    assert!(heard_locked(&events), "{:?}", events.lock().unwrap());
}

/// The app leaves (`suspended`) while a command holds the session slot: the signing window still
/// ends, and the vault stays unlocked.
#[test]
fn the_signing_window_ends_while_a_command_holds_the_session() {
    let (demo, spend) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(async {
        let _held = state.session_slot().await;
        end_signing_window(&state);
    });
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err("authorize", spend, "vault.credential_required");
}

/// The machine goes to sleep while a command holds the session slot: the window ends at once.
#[test]
fn prepare_for_sleep_ends_the_window_while_a_command_holds_the_session() {
    let (demo, spend) = unlocked_demo();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = {
        let app = demo.handle().clone();
        std::thread::spawn(move || {
            let state = app.state::<AppState>();
            tauri::async_runtime::block_on(async {
                let _held = state.session_slot().await;
                held_tx.send(()).unwrap();
                let _ = release_rx.recv_timeout(Duration::from_secs(30));
            });
        })
    };
    held_rx.recv().unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let sleeper = {
        let app = demo.handle().clone();
        std::thread::spawn(move || {
            crate::shell::sleep::apply_prepare_for_sleep(true, &app);
            done_tx.send(()).unwrap();
        })
    };
    let ended = done_rx.recv_timeout(Duration::from_secs(10));
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    sleeper.join().unwrap();
    ended.expect("the window's end does not wait for the slot");
    demo.err("authorize", spend, "vault.credential_required");
}

/// What the locks read follows the slot: the session from before while a command holds it, and
/// none once a close let it go.
#[test]
fn the_locks_read_the_session_the_slot_held_last() {
    let demo = Demo::new();
    let state = demo.handle().state::<AppState>();
    assert!(state.session_for_lock().is_none());
    demo.open();
    let open = state.session_for_lock().expect("the open session");
    tauri::async_runtime::block_on(async {
        let held = state.session_slot().await;
        assert!(std::sync::Arc::ptr_eq(
            held.as_ref().unwrap(),
            &state.session_for_lock().unwrap()
        ));
    });
    assert_eq!(demo.ok("close_network", json!({})), true);
    assert!(state.session_for_lock().is_none());
    drop(open);
}

fn spend_of(spend: &serde_json::Value, duffs: u64) -> serde_json::Value {
    let mut over = spend.clone();
    over["purpose"]["maxDuffs"] = json!(duffs);
    over
}

/// After an unlock, the app's own prompts and the system surfaces opened from inside it (a pause,
/// then `covered`: the biometric prompt, a permission alert) leave the window open: a payment
/// under the limit asks for nothing. Over the limit it always asks.
#[test]
fn the_apps_own_prompts_and_alerts_keep_the_signing_window() {
    let (demo, spend) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    window_after_pause(&state, true);
    window_after_presence(&state, crate::shell::Presence::Covered);
    window_after_pause(&state, true);
    window_after_presence(&state, crate::shell::Presence::Front);
    demo.ok("authorize", spend.clone());
    // The default limit is 0.5 DASH; one duff over asks, the window or not.
    demo.err(
        "authorize",
        spend_of(&spend, 50_000_001),
        "vault.credential_required",
    );
    demo.ok("authorize", spend);
}

/// Leaving the app (`away`: home, another app, the lock screen) ends the window, though the vault
/// stays unlocked until Auto-Lock's limit; a payment after the return asks. The next unlock opens
/// a new window.
#[test]
fn leaving_the_app_ends_the_signing_window() {
    let (demo, spend) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    window_after_pause(&state, true);
    window_after_presence(&state, crate::shell::Presence::Away);
    window_after_presence(&state, crate::shell::Presence::Front);
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err("authorize", spend.clone(), "vault.credential_required");
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// Without the plugin's presence events nothing tells the app's own prompts from leaving: every
/// pause ends the window.
#[test]
fn without_presence_events_a_pause_ends_the_signing_window() {
    let (demo, spend) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    window_after_pause(&state, false);
    demo.err("authorize", spend, "vault.credential_required");
}

/// A phone's session: the window lasts until the lock (set as the app opens a session, here on
/// the open one, applied from its next unlock).
fn phone_demo() -> (Demo, serde_json::Value) {
    let (demo, spend) = unlocked_demo();
    let state = demo.handle().state::<AppState>();
    window_lasts(&state.session_for_lock().unwrap(), true);
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    (demo, spend)
}

/// U3: on a phone the window has no deadline (the policy says 0 s); it ends at the lock, and only
/// a new unlock opens it again.
#[test]
fn a_phones_window_has_no_deadline_and_ends_at_the_lock() {
    let (demo, spend) = phone_demo();
    assert_eq!(
        demo.ok("quick_unlock_policy", json!({}))["signingWindowSecs"],
        0
    );
    assert_eq!(
        demo.ok("quick_unlock_policy", json!({}))["signingWindowOpen"],
        true
    );
    demo.ok("authorize", spend.clone());
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// U3: leaving the app ends a phone's window as before; the app's own prompts do not.
#[test]
fn a_phones_window_ends_at_away_and_survives_its_own_prompts() {
    let (demo, spend) = phone_demo();
    let state = demo.handle().state::<AppState>();
    window_after_pause(&state, true);
    window_after_presence(&state, crate::shell::Presence::Covered);
    window_after_presence(&state, crate::shell::Presence::Front);
    demo.ok("authorize", spend.clone());
    window_after_presence(&state, crate::shell::Presence::Away);
    window_after_presence(&state, crate::shell::Presence::Front);
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err("authorize", spend, "vault.credential_required");
}

/// U3: no deadline is not more money: the sealed limit (0.5 DASH by default) is the total per
/// unlock, and a new unlock starts a new total.
#[test]
fn a_phones_window_caps_the_total_per_unlock() {
    let (demo, spend) = phone_demo();
    demo.ok("authorize", spend_of(&spend, 30_000_000));
    demo.ok("authorize", spend_of(&spend, 20_000_000));
    demo.err(
        "authorize",
        spend_of(&spend, 1),
        "vault.credential_required",
    );
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend_of(&spend, 50_000_000));
}

/// K6-1: the screen held bright for a till ends a phone's window, whether or not the device could
/// brighten it; dimming it opens none, and only an unlock does.
#[test]
fn a_screen_held_bright_for_a_till_ends_the_window_until_an_unlock() {
    let (demo, spend) = phone_demo();
    let bright = |on: bool| {
        demo.err(
            "device_set_screen_bright",
            json!({ "on": on }),
            "app.device_unsupported",
        )
    };
    bright(false);
    demo.ok("authorize", spend.clone());
    bright(true);
    demo.err("authorize", spend.clone(), "vault.credential_required");
    bright(false);
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "unlocked");
    demo.err("authorize", spend.clone(), "vault.credential_required");
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "pw" }));
    demo.ok("authorize", spend);
}

/// U3: a computer keeps the vault's deadline (the policy says 300 s).
#[test]
fn a_computers_window_keeps_its_deadline() {
    let (demo, _) = unlocked_demo();
    assert_eq!(
        demo.ok("quick_unlock_policy", json!({}))["signingWindowSecs"],
        dw_vault::SIGNING_WINDOW_SECS
    );
}
