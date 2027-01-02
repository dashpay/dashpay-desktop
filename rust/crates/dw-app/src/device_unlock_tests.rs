//! Device-protected wallets over IPC (docs/design/MOBILE-UNLOCK.md): the
//! commands against a real engine and vault, with the phone's secure store
//! replaced by a scripted fake. Every refusal leaves the vault locked, counts
//! no failed attempt and falls back to nothing weaker.

use std::path::PathBuf;
use std::sync::Arc;

use dw_vault::fault::Fault;
use serde_json::{Value, json};
use tauri::Manager;

use crate::device_unlock::fake::{FakeStore, HELD, Outcome};
use crate::device_unlock::{DeviceStoreError, DeviceUnavailableReason};
use crate::ipc_tests::Demo;
use crate::state::AppState;

fn prompt() -> Value {
    json!({ "title": "Unlock wallet", "subtitle": null, "cancel": "Cancel" })
}

fn device_credential() -> Value {
    json!({ "kind": "device", "prompt": prompt() })
}

/// An opened demo network whose secure store is `store`.
fn phone(store: &Arc<FakeStore>) -> Demo {
    let demo = Demo::new();
    demo.open();
    demo.handle()
        .state::<AppState>()
        .device
        .install(Arc::clone(store) as _);
    demo
}

/// A phone with a device-protected vault holding one wallet, left locked.
fn protected(store: &Arc<FakeStore>) -> (Demo, String, String) {
    let demo = phone(store);
    let status = demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    assert_eq!(status["state"], "unlocked", "{status}");
    assert_eq!(status["encrypted"], true, "{status}");
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.ok("lock", json!({}));
    (
        demo,
        created["walletId"].as_str().unwrap().to_owned(),
        created["mnemonic"].as_str().unwrap().to_owned(),
    )
}

fn data_dir(demo: &Demo) -> PathBuf {
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(state.session())
        .expect("session")
        .data_dir()
        .to_owned()
}

fn index(demo: &Demo) -> Option<Value> {
    let text = std::fs::read(data_dir(demo).join("device-unlock.json")).ok()?;
    Some(serde_json::from_slice(&text).expect("index JSON"))
}

fn lock_state(demo: &Demo) -> Value {
    demo.ok("lock_status", json!({}))
}

/// What an unlock behind the phone's prompt is asked with.
fn by_prompt() -> Value {
    json!({ "mixingOnly": false, "prompt": prompt() })
}

fn unlock_device(demo: &Demo) -> Result<Value, Value> {
    demo.call("unlock_with_device", by_prompt())
}

#[test]
fn the_desktop_has_no_device_unlock() {
    let demo = Demo::new();
    demo.open();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["available"], false, "{status}");
    assert_eq!(status["reason"], "notSupported", "{status}");
    assert_eq!(status["protected"], false, "{status}");
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_unsupported",
    );
    assert_eq!(lock_state(&demo)["state"], "noVault");
    assert!(index(&demo).is_none());
}

#[test]
fn a_store_without_secure_hardware_is_unsupported_not_unset() {
    let store = FakeStore::new();
    let demo = phone(&store);
    store.then(Outcome::Refuse(DeviceUnavailableReason::NoHardware));
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_unsupported",
    );
    assert_eq!(lock_state(&demo)["state"], "noVault");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
}

#[test]
fn create_then_every_use_prompts_again() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    assert_eq!(store.prompt_count(), 1);
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["available"], true, "{status}");
    assert_eq!(status["protected"], true, "{status}");
    assert_eq!(status["keyLost"], false, "{status}");
    let recorded = index(&demo).expect("index");
    assert!(recorded["vaultId"].is_string(), "{recorded}");
    assert_eq!(store.entries.lock().unwrap().len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(data_dir(&demo).join("device-unlock.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    // Locked: the lock screen's prompt unlocks.
    assert_eq!(lock_state(&demo)["state"], "locked");
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
    assert_eq!(store.prompt_count(), 2);

    // Revealing the recovery phrase prompts again, while unlocked.
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "revealSecret" },
            "walletId": wallet,
            "credential": device_credential(),
        }),
    );
    assert_eq!(store.prompt_count(), 3);
    let shown = demo.ok(
        "reveal_mnemonic",
        json!({ "walletId": wallet, "grantId": grant["id"] }),
    );
    assert_eq!(shown["phrase"], phrase.as_str());

    // A cancelled prompt grants nothing.
    store.then(Outcome::Cancel);
    demo.err(
        "authorize",
        json!({
            "purpose": { "kind": "revealSecret" },
            "walletId": wallet,
            "credential": device_credential(),
        }),
        "app.device_unlock_cancelled",
    );
    assert_eq!(store.prompt_count(), 4);

    // Mixing-only unlock works the same way.
    demo.ok("lock", json!({}));
    let status = demo.ok(
        "unlock_with_device",
        json!({ "mixingOnly": true, "prompt": prompt() }),
    );
    assert_eq!(status["state"], "unlockedMixingOnly", "{status}");
}

#[test]
fn a_refused_prompt_keeps_the_vault_locked_and_counts_no_attempt() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    for (outcome, code) in [
        (Outcome::Cancel, "app.device_unlock_cancelled"),
        (Outcome::LockOut, "app.device_unlock_locked_out"),
        (Outcome::Timeout, "app.device_unlock_timeout"),
    ] {
        store.then(outcome);
        let e = unlock_device(&demo).expect_err(code);
        crate::ipc_tests::assert_app_error(&e);
        assert_eq!(e["code"], code, "{e}");
        let status = lock_state(&demo);
        assert_eq!(status["state"], "locked", "{status}");
        assert_eq!(status["failedAttempts"], 0, "{status}");
    }
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_lost_or_damaged_key_is_reported_and_unlocks_nothing() {
    for damage in ["corrupt", "missing", "invalidated", "wrong"] {
        let store = FakeStore::new();
        let (demo, _, _) = protected(&store);
        match damage {
            "corrupt" => store.then(Outcome::Corrupt),
            "missing" => store.entries.lock().unwrap().clear(),
            "invalidated" => store.remove_screen_lock(),
            _ => store.then(Outcome::Return(vec![7; 32])),
        }
        let e = unlock_device(&demo).expect_err(damage);
        // A secret the vault refuses (`wrong`) sets the slot aside, its entry kept; the wallet
        // asks for its passphrase.
        let code = if damage == "wrong" {
            "app.device_unlock_not_protected"
        } else {
            "app.device_unlock_key_lost"
        };
        assert_eq!(e["code"], code, "{damage}: {e}");
        assert_eq!(lock_state(&demo)["state"], "locked", "{damage}");
        if damage == "wrong" {
            assert!(index(&demo).is_none(), "{damage}");
            let set_aside = std::fs::read_dir(data_dir(&demo))
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("device-unlock.refused.dw-unlock-")
                })
                .count();
            assert_eq!(set_aside, 1, "{damage}");
            assert!(!store.entries.lock().unwrap().is_empty(), "{damage}");
        }
        if damage != "corrupt" && damage != "wrong" {
            let status = demo.ok("device_unlock_status", json!({}));
            assert_eq!(status["protected"], true, "{damage}: {status}");
            assert_eq!(status["keyLost"], true, "{damage}: {status}");
        }
    }
}

#[test]
fn a_damaged_index_is_a_lost_key_not_a_passphrase_wallet() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    demo.behind_lock_gate();
    std::fs::write(data_dir(&demo).join("device-unlock.json"), b"{not json").unwrap();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], true, "{status}");
    assert_eq!(status["keyLost"], true, "{status}");
    demo.err(
        "backup_wallet",
        json!({ "walletId": "00".repeat(32), "fileName": "x.dwbackup" }),
        "app.device_protected_backup",
    );
    let e = unlock_device(&demo).expect_err("damaged index");
    assert_eq!(e["code"], "app.device_unlock_key_lost", "{e}");
    assert_eq!(store.prompt_count(), 1, "no prompt for an unreadable index");
}

#[test]
fn without_a_secure_lock_screen_nothing_is_created() {
    let store = FakeStore::new();
    store.set_unavailable(Some(DeviceUnavailableReason::NoSecureLockScreen));
    let demo = phone(&store);
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["available"], false, "{status}");
    assert_eq!(status["reason"], "noSecureLockScreen", "{status}");
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_unavailable",
    );
    assert_eq!(lock_state(&demo)["state"], "noVault");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());

    // A passphrase vault is still offered and works.
    demo.ok("create_vault", json!({ "passphrase": "strong" }));
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    demo.ok("unlock", json!({ "passphrase": "strong" }));
}

#[test]
fn a_cancelled_create_leaves_no_vault_and_no_secret() {
    let store = FakeStore::new();
    let demo = phone(&store);
    store.then(Outcome::Cancel);
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_cancelled",
    );
    assert_eq!(lock_state(&demo)["state"], "noVault");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
    let status = demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    assert_eq!(status["state"], "unlocked", "{status}");
}

#[test]
fn an_overlong_prompt_is_refused_before_any_prompt() {
    let store = FakeStore::new();
    let demo = phone(&store);
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": { "title": "x".repeat(121), "subtitle": null, "cancel": "Cancel" } }),
        "invalid_argument",
    );
    assert_eq!(store.prompt_count(), 0);
}

#[test]
fn adding_a_passphrase_retires_the_device_secret() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    let status = demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    assert_eq!(status["encrypted"], true, "{status}");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        false
    );
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    demo.ok("unlock", json!({ "passphrase": "stronger" }));
}

#[test]
fn a_cancelled_add_passphrase_changes_nothing() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    store.then(Outcome::Cancel);
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
        "app.device_unlock_cancelled",
    );
    assert!(index(&demo).is_some());
    demo.ok("lock", json!({}));
    demo.err(
        "unlock",
        json!({ "passphrase": "stronger" }),
        "app.device_unlock_required",
    );
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_typed_passphrase_is_refused_without_counting_an_attempt() {
    let store = FakeStore::new();
    let (demo, wallet, _) = protected(&store);
    demo.behind_lock_gate();
    for (cmd, args) in [
        ("unlock", json!({ "passphrase": "guess" })),
        ("unlock_mixing_only", json!({ "passphrase": "guess" })),
        (
            "unlock_for",
            json!({ "passphrase": "guess", "timeoutSecs": 60, "mixingOnly": false }),
        ),
        (
            "change_passphrase",
            json!({ "oldPassphrase": "guess", "newPassphrase": "new" }),
        ),
        (
            "authorize",
            json!({
                "purpose": { "kind": "revealSecret" },
                "walletId": wallet,
                "credential": { "kind": "passphrase", "passphrase": "guess" },
            }),
        ),
    ] {
        for _ in 0..4 {
            demo.err(cmd, args.clone(), "app.device_unlock_required");
        }
        let status = lock_state(&demo);
        assert_eq!(status["failedAttempts"], 0, "{cmd}: {status}");
        assert_eq!(status["retryAfterSecs"], Value::Null, "{cmd}: {status}");
    }
    assert_eq!(store.prompt_count(), 1);
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_device_slot_left_behind_by_add_passphrase_gives_way_to_the_passphrase() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let path = data_dir(&demo).join("device-unlock.json");
    let kept_index = std::fs::read(&path).unwrap();
    let kept_entries = store.entries.lock().unwrap().clone();
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    // The process stopped before the device secret went: the index still names it, marked.
    let mut marked: Value = serde_json::from_slice(&kept_index).unwrap();
    marked["superseding"] = json!(true);
    std::fs::write(&path, serde_json::to_vec(&marked).unwrap()).unwrap();
    *store.entries.lock().unwrap() = kept_entries;
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        true
    );

    let e = unlock_device(&demo).expect_err("stale slot");
    assert_eq!(e["code"], "app.device_unlock_not_protected", "{e}");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        false
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
}

/// A device secret the vault refuses, with nothing marking that it would stop (a damaged or
/// replaced vault file): its entry is kept and its index set aside, so the wallet asks for its
/// passphrase and the passphrase the vault takes unlocks.
#[test]
fn a_device_secret_the_vault_refuses_unmarked_is_kept() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let path = data_dir(&demo).join("device-unlock.json");
    let kept_index = std::fs::read(&path).unwrap();
    let kept_entries = store.entries.lock().unwrap().clone();
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    // As a damaged vault file: the secret no longer opens it, and nothing said it would stop.
    std::fs::write(&path, &kept_index).unwrap();
    *store.entries.lock().unwrap() = kept_entries.clone();

    let e = unlock_device(&demo).expect_err("refused");
    assert_eq!(e["code"], "app.device_unlock_not_protected", "{e}");
    assert!(!path.exists());
    let label = serde_json::from_slice::<Value>(&kept_index).unwrap()["slot"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        std::fs::read(data_dir(&demo).join(format!("device-unlock.refused.{label}.json"))).unwrap(),
        kept_index
    );
    assert_eq!(*store.entries.lock().unwrap(), kept_entries);
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        false
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
    assert_eq!(*store.entries.lock().unwrap(), kept_entries);
}

/// The next passphrase change lands without holding, and the old vault file goes back for good.
pub(crate) const UNDONE: [Fault; 3] = [Fault::DirSync; 3];
/// It lands, and the disk takes nothing more: after a restart the new way opens the wallet.
pub(crate) const UNCLEAR_NEW: [Fault; 6] = [
    Fault::DirSync,
    Fault::Move,
    Fault::Move,
    Fault::Move,
    Fault::Move,
    Fault::Move,
];
/// The old file goes back, but no folder sync holds: after a restart the old way opens it.
pub(crate) const UNCLEAR_OLD: [Fault; 6] = [Fault::DirSync; 6];

pub(crate) fn fail_vault_writes(vault: &std::path::Path, faults: &[Fault]) {
    for fault in faults {
        dw_vault::fault::arm(vault, *fault);
    }
}

/// After a restart the user tries what the app asks for: the device lock. Only where the passphrase is in
/// force does that lead to it.
#[test]
fn add_passphrase_that_fails_leaves_a_way_in_after_a_restart() {
    for (faults, code, device_opens) in [
        (&UNDONE[..], "storage", true),
        (&UNCLEAR_OLD[..], "vault.change_unclear", true),
        (&UNCLEAR_NEW[..], "vault.change_unclear", false),
    ] {
        let store = FakeStore::new();
        let (demo, _, _) = protected(&store);
        unlock_device(&demo).unwrap();
        let entries = store.entries.lock().unwrap().clone();
        fail_vault_writes(&data_dir(&demo).join(dw_vault::VAULT_DIR), faults);
        demo.err(
            "add_passphrase",
            json!({ "newPassphrase": "stronger", "prompt": prompt() }),
            code,
        );
        assert_eq!(*store.entries.lock().unwrap(), entries, "{faults:?}");
        demo.ok("close_network", json!({}));
        demo.open();
        if device_opens {
            assert_eq!(unlock_device(&demo).expect("device")["state"], "unlocked");
            assert!(index(&demo).unwrap().get("superseding").is_none());
        } else {
            let e = unlock_device(&demo).expect_err("the passphrase is in force");
            assert_eq!(e["code"], "app.device_unlock_not_protected", "{e}");
            let status = demo.ok("unlock", json!({ "passphrase": "stronger" }));
            assert_eq!(status["state"], "unlocked");
        }
    }
}

/// Nothing changed, so the same change works at once, without a restart.
#[test]
fn add_passphrase_that_was_undone_can_be_tried_again() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    fail_vault_writes(&data_dir(&demo).join(dw_vault::VAULT_DIR), &UNDONE);
    let args = json!({ "newPassphrase": "stronger", "prompt": prompt() });
    demo.err("add_passphrase", args.clone(), "storage");
    demo.ok("add_passphrase", args);
    demo.ok("lock", json!({}));
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
}

#[test]
fn add_passphrase_marks_its_slot_before_the_vault_changes() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    fail_vault_writes(&data_dir(&demo).join(dw_vault::VAULT_DIR), &UNCLEAR_NEW);
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
        "vault.change_unclear",
    );
    assert_eq!(index(&demo).unwrap()["superseding"], true);
    // This session still holds the old passphrase: its unlock proves nothing about the file.
    demo.ok("lock", json!({}));
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
    assert_eq!(index(&demo).unwrap()["superseding"], true);
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": "other", "prompt": prompt() }),
        "app.device_unlock_restart",
    );

    demo.ok("close_network", json!({}));
    demo.open();
    let e = unlock_device(&demo).expect_err("the passphrase changed");
    assert_eq!(e["code"], "app.device_unlock_not_protected", "{e}");
    assert!(index(&demo).is_none());
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
}

#[test]
fn a_device_unlock_clears_a_mark_the_vault_disproves() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let path = data_dir(&demo).join("device-unlock.json");
    let mut marked = index(&demo).unwrap();
    marked["superseding"] = json!(true);
    std::fs::write(&path, serde_json::to_vec(&marked).unwrap()).unwrap();
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
    assert!(index(&demo).unwrap().get("superseding").is_none());
}

#[test]
fn a_recovery_over_an_unreadable_index_that_fails_puts_it_back() {
    let store = FakeStore::new();
    let (demo, wallet, _) = protected(&store);
    let path = data_dir(&demo).join("device-unlock.json");
    std::fs::write(&path, b"{ not json").unwrap();
    let e = demo
        .call(
            "recover_with_device",
            json!({
                "walletId": wallet,
                "mnemonic": "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
                "bip39Passphrase": "",
                "prompt": prompt(),
            }),
        )
        .expect_err("another wallet's phrase");
    assert_eq!(e["code"], "vault.recovery_mismatch", "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], true, "{status}");
    assert_eq!(status["keyLost"], true, "{status}");
    demo.err(
        "unlock",
        json!({ "passphrase": "guess" }),
        "app.device_unlock_key_lost",
    );
}

/// The next write of the vault fails in each of its tries.
fn fail_each_vault_write(demo: &Demo, fault: dw_vault::fault::Fault) {
    for _ in 0..3 {
        dw_vault::fault::arm(&data_dir(demo).join(dw_vault::VAULT_DIR), fault);
    }
}

/// A recovery whose file reached the disk though each of its writes failed is done: the device lock
/// opens the new vault, now and after a restart.
#[test]
fn a_recovery_whose_file_landed_is_done() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    demo.behind_lock_gate();
    let before = index(&demo);
    fail_each_vault_write(&demo, dw_vault::fault::Fault::DirSync);
    demo.ok(
        "recover_with_device",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "prompt": prompt(),
        }),
    );
    let kept = index(&demo);
    assert_ne!(kept, before);
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(index(&demo), kept);
    let status = unlock_device(&demo).unwrap();
    assert_eq!(status["state"], "unlocked");
    assert_eq!(status["walletsWithSecrets"], json!([wallet]));
}

#[test]
fn a_recovery_write_that_may_have_landed_holds_the_next_one() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    demo.behind_lock_gate();
    let args = json!({
        "walletId": wallet,
        "mnemonic": phrase,
        "bip39Passphrase": "",
        "prompt": prompt(),
    });
    fail_each_vault_write(&demo, dw_vault::fault::Fault::Move);
    demo.err("recover_with_device", args.clone(), "storage");
    let kept = index(&demo);
    demo.err(
        "recover_with_device",
        args.clone(),
        "app.device_unlock_restart",
    );
    assert_eq!(index(&demo), kept);

    demo.ok("close_network", json!({}));
    demo.open();
    demo.ok("recover_with_device", args);
}

#[test]
fn a_key_state_that_cannot_be_read_still_offers_the_prompt() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    *store.state_error.lock().unwrap() = Some(DeviceStoreError::Failed("busy".into()));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], true, "{status}");
    assert_eq!(status["keyLost"], false, "{status}");
    *store.state_error.lock().unwrap() = Some(DeviceStoreError::KeyLost("gone".into()));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["keyLost"], true, "{status}");
    *store.state_error.lock().unwrap() = None;
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn the_console_takes_no_typed_passphrase_for_a_device_protected_wallet() {
    let store = FakeStore::new();
    let (demo, wallet, _) = protected(&store);
    demo.behind_lock_gate();
    for line in [
        r#"walletpassphrase guess 60"#,
        r#"walletpassphrase("guess", 60)"#,
        r#"wallet\passphrase guess 60"#,
        r#"wallet"pass"phrase guess 60"#,
        r#"wallet''passphrase guess 60"#,
    ] {
        for _ in 0..4 {
            let e = demo.err(
                "console_execute",
                json!({ "walletId": wallet, "line": line, "grantId": null }),
                "console.rpc_error",
            );
            assert_eq!(e["data"]["rpcCode"], -15, "{line}: {e}");
        }
    }
    let status = lock_state(&demo);
    assert_eq!(status["failedAttempts"], 0, "{status}");
    demo.ok(
        "console_execute",
        json!({ "walletId": wallet, "line": "help walletpassphrase", "grantId": null }),
    );
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_vault_write_that_failed_after_its_rename_keeps_its_device_secret() {
    let store = FakeStore::new();
    let demo = phone(&store);
    dw_vault::fault::arm(
        &data_dir(&demo).join(dw_vault::VAULT_DIR),
        dw_vault::fault::Fault::DirSync,
    );
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "storage",
    );
    assert!(index(&demo).is_some());
    assert_eq!(store.entries.lock().unwrap().len(), 1);
    let kept = index(&demo);
    // A second try would replace the slot the vault on disk may use.
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_restart",
    );
    assert_eq!(index(&demo), kept);
    assert_eq!(store.entries.lock().unwrap().len(), 1);

    demo.ok("close_network", json!({}));
    demo.open();
    let status = lock_state(&demo);
    assert_eq!(status["encrypted"], true, "{status}");
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        true
    );
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_lost_key_restores_from_the_recovery_phrase_onto_a_new_device_secret() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    let old = index(&demo).unwrap()["slot"].clone();
    store.remove_screen_lock();
    store.set_unavailable(None);
    let recovered = demo.ok(
        "recover_with_device",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "prompt": prompt(),
        }),
    );
    assert_eq!(recovered["status"]["encrypted"], true, "{recovered}");
    let now = index(&demo).unwrap();
    assert_ne!(now["slot"], old, "{now}");
    assert!(now.get("previous").is_none_or(Value::is_null), "{now}");
    assert!(
        !store
            .entries
            .lock()
            .unwrap()
            .contains_key(old.as_str().unwrap())
    );
    demo.ok("lock", json!({}));
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn a_passphrase_recovery_or_wipe_forgets_the_device_secret() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    demo.ok(
        "recover_with_mnemonic",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "newPassphrase": "typed",
        }),
    );
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());

    let store = FakeStore::new();
    let demo = phone(&store);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    store.then(Outcome::Cancel);
    demo.err(
        "destroy_vault",
        json!({ "credential": device_credential() }),
        "app.device_unlock_cancelled",
    );
    assert!(index(&demo).is_some());
    demo.ok(
        "destroy_vault",
        json!({ "credential": device_credential() }),
    );
    assert_eq!(lock_state(&demo)["state"], "noVault");
    assert!(index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
}

#[test]
fn a_device_protected_wallet_writes_no_backup_file() {
    let store = FakeStore::new();
    let (demo, wallet, _) = protected(&store);
    unlock_device(&demo).unwrap();
    demo.err(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "w.dwbackup" }),
        "app.device_protected_backup",
    );
}

/// A backup made by hand is checked and written in one step for every change of
/// what opens the wallet: none can set a PIN between the two.
#[test]
fn a_backup_made_by_hand_waits_for_a_change_of_the_wallets_lock() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let store = FakeStore::new();
    let demo = phone(&store);
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let handle = demo.handle().clone();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let changed = std::sync::Arc::new(AtomicBool::new(false));
    let done = std::sync::Arc::clone(&changed);
    let holder = std::thread::spawn(move || {
        tauri::async_runtime::block_on(async {
            let state = handle.state::<AppState>();
            let changes = state.device.changes().await;
            held_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(1));
            done.store(true, Ordering::SeqCst);
            drop(changes);
        })
    });
    held_rx.recv().unwrap();
    demo.ok(
        "backup_wallet",
        json!({ "walletId": created["walletId"], "fileName": "w.dwbackup" }),
    );
    assert!(changed.load(Ordering::SeqCst), "written during the change");
    holder.join().unwrap();
}

pub(crate) fn backups(demo: &Demo) -> usize {
    let listed = demo.ok("automatic_backups", json!({ "walletId": null }));
    listed.as_array().unwrap().len()
}

pub(crate) fn wait_for_a_backup(demo: &Demo) {
    let since = std::time::Instant::now();
    while backups(demo) == 0 {
        assert!(since.elapsed() < std::time::Duration::from_secs(60));
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Whoever holds an unlocked wallet can't try its passphrase on its own backup
/// without end, and neither a wrong nor a right one there moves the count of
/// wrong unlocks.
#[test]
fn a_backup_is_no_way_to_guess_the_wallets_passphrase() {
    let demo = phone(&FakeStore::new());
    let failed = || demo.ok("lock_status", json!({}))["failedAttempts"].clone();
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    wait_for_a_backup(&demo);
    let path = demo.ok("backups", json!({}))[0]["path"].clone();
    let restore = |p: &str| json!({ "path": path, "passphrase": p });
    demo.err(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "passphrase", "passphrase": "no" } }),
        "vault.wrong_passphrase",
    );
    assert_eq!(failed(), json!(1));
    demo.err("restore_backup", restore("typed"), "backup.already_exists");
    assert_eq!(failed(), json!(1), "a right one resets nothing");
    for guess in ["one", "two", "three"] {
        demo.err("restore_backup", restore(guess), "backup.wrong_passphrase");
    }
    demo.err("restore_backup", restore("four"), "vault.throttled");
    demo.err("restore_backup", restore("typed"), "vault.throttled");
    assert_eq!(failed(), json!(1));
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "typed" }));
}

/// An earlier passphrase opens its backup and leaves the count of wrong ones
/// as it is; a backup from before a wipe counts them as well.
#[test]
fn an_earlier_passphrase_and_an_earlier_vault_give_no_free_guesses() {
    let demo = phone(&FakeStore::new());
    let pw = |p: &str| json!({ "kind": "passphrase", "passphrase": p });
    demo.ok("create_vault", json!({ "passphrase": "old" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let mine = demo.ok(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "mine.dwbackup" }),
    )["path"]
        .clone();
    let restore = |p: &str| json!({ "path": mine, "passphrase": p });
    demo.ok(
        "change_passphrase",
        json!({ "oldPassphrase": "old", "newPassphrase": "new" }),
    );
    for guess in ["one", "two"] {
        demo.err("restore_backup", restore(guess), "backup.wrong_passphrase");
    }
    demo.err("restore_backup", restore("old"), "backup.already_exists");
    demo.err(
        "restore_backup",
        restore("three"),
        "backup.wrong_passphrase",
    );
    demo.err("restore_backup", restore("four"), "vault.throttled");
    // The backup's own wait, not only the vault's: it holds for the right one too.
    demo.err("restore_backup", restore("old"), "vault.throttled");

    let demo = phone(&FakeStore::new());
    demo.ok("create_vault", json!({ "passphrase": "old" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let mine = demo.ok(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "mine.dwbackup" }),
    )["path"]
        .clone();
    let grant = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": pw("old") }),
    );
    demo.ok(
        "remove_wallet",
        json!({ "walletId": wallet, "grantId": grant["id"] }),
    );
    demo.ok("destroy_vault", json!({ "credential": pw("old") }));
    demo.ok("create_vault", json!({ "passphrase": "next" }));
    let restore = |p: &str| json!({ "path": mine, "passphrase": p });
    for guess in ["one", "two", "three"] {
        demo.err("restore_backup", restore(guess), "backup.wrong_passphrase");
    }
    demo.err("restore_backup", restore("old"), "vault.throttled");
}

/// The backups a phone lists bring a wallet back: with the last wallet
/// removed, and in a new vault after a wipe, there with the passphrase they
/// were made under. A locked vault, a damaged file and a file nobody listed
/// change nothing.
#[test]
fn a_listed_backup_brings_a_removed_wallet_back() {
    let demo = phone(&FakeStore::new());
    let pw = |p: &str| json!({ "kind": "passphrase", "passphrase": p });
    let ids = || -> Vec<Value> {
        let wallets = demo.ok("list_wallets", json!({}));
        let wallets = wallets.as_array().unwrap().iter();
        wallets.map(|w| w["walletId"].clone()).collect()
    };
    let listed = || demo.ok("automatic_backups", json!({ "walletId": null }))[0].clone();
    let now = || {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.unwrap().as_secs()
    };
    let removed_at = std::cell::Cell::new(0);
    let remove = |wallet: &Value, passphrase: &str| {
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": pw(passphrase) }),
        );
        // The copy the store makes first is named by the second.
        while now() <= removed_at.get() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        demo.ok(
            "remove_wallet",
            json!({ "walletId": wallet, "grantId": grant["id"] }),
        );
        removed_at.set(now());
    };
    demo.ok("create_vault", json!({ "passphrase": "then" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    wait_for_a_backup(&demo);
    let backup = listed();
    assert_eq!(backup["walletId"], wallet);
    let path = std::path::PathBuf::from(backup["path"].as_str().unwrap());
    let restore = |passphrase: &str| json!({ "path": path, "passphrase": passphrase });

    // A copy leaves the app only from the list, while it is unlocked, and on a phone.
    demo.err(
        "share_backup",
        json!({ "path": path }),
        "app.device_unsupported",
    );
    let unlisted = path.with_file_name("unlisted.dwbackup");
    std::fs::copy(&path, &unlisted).unwrap();
    demo.err(
        "share_backup",
        json!({ "path": unlisted }),
        "invalid_argument",
    );
    demo.err(
        "restore_backup",
        json!({ "path": unlisted, "passphrase": "then" }),
        "invalid_argument",
    );
    demo.err("restore_backup", restore("then"), "backup.already_exists");
    demo.ok("lock", json!({}));
    // The lock screen asks for neither: a locked window gets no list and no copy.
    for (command, args) in [
        ("backups", json!({})),
        ("share_backup", json!({ "path": path })),
    ] {
        let refused = demo.err(command, args, "vault.locked");
        assert_eq!(refused["data"]["kind"], "lockGate", "{command}");
    }
    demo.behind_lock_gate();
    demo.err("share_backup", json!({ "path": path }), "vault.locked");
    demo.err("restore_backup", restore("then"), "backup.vault_locked");
    demo.ok("unlock", json!({ "passphrase": "then" }));

    // "Back up wallet" leaves a file there too: listed as the user's, not as automatic.
    demo.ok(
        "backup_wallet",
        json!({ "walletId": wallet, "fileName": "mine.dwbackup" }),
    );
    let all = demo.ok("backups", json!({}));
    let mine = |b: &&Value| b["automatic"] == json!(false);
    let mine: Vec<_> = all.as_array().unwrap().iter().filter(mine).collect();
    assert_eq!(mine.len(), 1);
    assert!(mine[0]["path"].as_str().unwrap().ends_with("mine.dwbackup"));
    assert_eq!(listed()["path"], backup["path"]);

    // The last wallet is removed: its backup is still listed.
    remove(&wallet, "then");
    assert!(ids().is_empty());
    assert_eq!(listed()["path"], backup["path"]);
    let whole = std::fs::read(&path).unwrap();
    std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
    demo.err("restore_backup", restore("then"), "backup.corrupt");
    assert!(ids().is_empty());
    std::fs::write(&path, &whole).unwrap();
    demo.err("restore_backup", restore("now"), "backup.wrong_passphrase");
    assert_eq!(demo.ok("restore_backup", restore("then")), json!([wallet]));

    // Removed, it still follows the next passphrase, which another wallet's backups take.
    remove(&wallet, "then");
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.ok(
        "change_passphrase",
        json!({ "oldPassphrase": "then", "newPassphrase": "later" }),
    );
    // Rewritten for it, not just opened with the vault's own key.
    let since = std::time::Instant::now();
    while std::fs::read(&path).unwrap() == whole {
        assert!(since.elapsed() < std::time::Duration::from_secs(60));
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!(demo.ok("restore_backup", restore("later")), json!([wallet]));
    let others: Vec<_> = ids().into_iter().filter(|id| *id != wallet).collect();
    others.iter().for_each(|id| remove(id, "later"));

    // A wipe keeps it too.
    remove(&wallet, "later");
    demo.ok("destroy_vault", json!({ "credential": pw("later") }));
    let kept = demo.ok("automatic_backups", json!({ "walletId": null }));
    let kept = kept.as_array().unwrap();
    assert!(kept.iter().any(|b| b["path"] == backup["path"]));
    demo.err("share_backup", json!({ "path": path }), "vault.locked");
    demo.ok("create_vault", json!({ "passphrase": "now" }));
    demo.err("restore_backup", restore("now"), "backup.wrong_passphrase");
    assert_eq!(demo.ok("restore_backup", restore("later")), json!([wallet]));
    assert_eq!(ids(), [wallet]);
}

/// A backup sealed to a secret only this phone keeps opens nowhere else: none
/// is made. A passphrase wallet's still are.
#[test]
fn only_a_passphrase_wallet_is_backed_up_automatically() {
    let store = FakeStore::new();
    let typed = phone(&store);
    typed.ok("create_vault", json!({ "passphrase": "typed" }));
    typed.ok("create_wallet", json!({ "wordCount": 12 }));
    let since = std::time::Instant::now();
    wait_for_a_backup(&typed);

    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    std::thread::sleep((2 * since.elapsed()).max(std::time::Duration::from_secs(2)));
    assert_eq!(backups(&demo), 0);
}

/// With a typed passphrase in the device secret's place the backups begin, in
/// the same session.
#[test]
fn a_passphrase_in_the_place_of_the_phones_secret_starts_the_backups() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "typed", "prompt": prompt() }),
    );
    wait_for_a_backup(&demo);
}

#[test]
fn a_passphrase_wallet_ignores_the_device_credential() {
    let store = FakeStore::new();
    let demo = phone(&store);
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.err(
        "authorize",
        json!({
            "purpose": { "kind": "revealSecret" },
            "walletId": created["walletId"],
            "credential": device_credential(),
        }),
        "app.device_unlock_not_protected",
    );
    assert_eq!(store.prompt_count(), 0);
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "typed" }));
}

/// A passphrase phone wallet whose biometric unlock is on, left locked.
fn biometric(store: &Arc<FakeStore>) -> (Demo, String, String) {
    let demo = phone(store);
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let status = enroll(&demo).expect("enrolled");
    assert_eq!(status["biometricUnlock"], true, "{status}");
    assert_eq!(status["protected"], false, "{status}");
    demo.ok("lock", json!({}));
    (
        demo,
        created["walletId"].as_str().unwrap().to_owned(),
        created["mnemonic"].as_str().unwrap().to_owned(),
    )
}

fn enroll(demo: &Demo) -> Result<Value, Value> {
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "passphrase", "passphrase": "typed" },
        }),
    );
    demo.call(
        "enroll_biometric_unlock",
        json!({ "grantId": grant["id"], "prompt": prompt() }),
    )
}

fn unlock_biometric(demo: &Demo) -> Result<Value, Value> {
    demo.call("unlock_with_biometrics", by_prompt())
}

fn biometric_index(demo: &Demo) -> Option<Value> {
    let text = std::fs::read(data_dir(demo).join("biometric-unlock.json")).ok()?;
    Some(serde_json::from_slice(&text).expect("index JSON"))
}

fn assert_biometric_off(demo: &Demo, store: &FakeStore) {
    assert!(biometric_index(demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
    assert_eq!(lock_state(demo)["quickUnlockEnrolled"], false);
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["biometricUnlock"],
        false
    );
}

#[test]
fn a_passphrase_wallet_unlocks_with_its_biometric_key() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    assert_eq!(store.prompt_count(), 1);
    let recorded = biometric_index(&demo).expect("biometric index");
    let label = recorded["slot"].as_str().unwrap().to_owned();
    assert!(label.starts_with("dw-biounlock-"), "{label}");
    assert!(index(&demo).is_none(), "no device-lock index");
    assert_eq!(lock_state(&demo)["quickUnlockEnrolled"], true);

    assert_eq!(unlock_biometric(&demo).unwrap()["state"], "unlocked");
    assert_eq!(store.prompt_count(), 2);
    demo.ok("lock", json!({}));
    let status = demo.ok(
        "unlock_with_biometrics",
        json!({ "mixingOnly": true, "prompt": prompt() }),
    );
    assert_eq!(status["state"], "unlockedMixingOnly", "{status}");
    demo.ok("lock", json!({}));

    for (outcome, code) in [
        (Outcome::Cancel, "app.device_unlock_cancelled"),
        (Outcome::LockOut, "app.device_unlock_locked_out"),
        (Outcome::Timeout, "app.device_unlock_timeout"),
    ] {
        store.then(outcome);
        let e = unlock_biometric(&demo).expect_err(code);
        assert_eq!(e["code"], code, "{e}");
        let status = lock_state(&demo);
        assert_eq!(status["state"], "locked", "{status}");
        assert_eq!(status["failedAttempts"], 0, "{status}");
        assert_eq!(status["quickUnlockEnrolled"], true, "{status}");
    }
    // The passphrase works as always, and a device credential is not one.
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    demo.ok("unlock", json!({ "passphrase": "typed" }));
}

#[test]
fn a_new_fingerprint_turns_biometric_unlock_off() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    store.enroll_new_biometric();
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["biometricUnlock"],
        false
    );
    demo.err(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "vault.quick_unlock_unavailable",
    );
    assert_eq!(lock_state(&demo)["state"], "locked");
    assert_biometric_off(&demo, &store);
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    let status = enroll(&demo).unwrap();
    assert_eq!(status["biometricUnlock"], true, "{status}");
}

#[test]
fn a_key_that_opens_no_slot_b_turns_biometric_unlock_off() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    store.then(Outcome::Return(vec![9; 32]));
    demo.err(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "vault.quick_unlock_unavailable",
    );
    assert_eq!(lock_state(&demo)["failedAttempts"], 0);
    assert_biometric_off(&demo, &store);
}

#[test]
fn turning_biometric_unlock_off_removes_slot_b_and_its_key() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    demo.behind_lock_gate();
    let status = demo.ok("remove_biometric_unlock", json!({}));
    assert_eq!(status["biometricUnlock"], false, "{status}");
    assert_biometric_off(&demo, &store);
    demo.err(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    assert_eq!(store.prompt_count(), 1);
}

#[test]
fn a_refused_enrollment_leaves_biometric_unlock_off() {
    let store = FakeStore::new();
    let demo = phone(&store);
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    store.then(Outcome::Cancel);
    let e = enroll(&demo).expect_err("cancelled");
    assert_eq!(e["code"], "app.device_unlock_cancelled", "{e}");
    assert_biometric_off(&demo, &store);

    *store.no_biometrics.lock().unwrap() = true;
    let e = enroll(&demo).expect_err("no biometrics");
    assert_eq!(e["code"], "app.device_unlock_unavailable", "{e}");
    assert_biometric_off(&demo, &store);
}

#[test]
fn a_re_enrollment_without_a_biometric_keeps_the_one_there() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    *store.no_biometrics.lock().unwrap() = true;
    let e = enroll(&demo).expect_err("no biometrics");
    assert_eq!(e["code"], "app.device_unlock_unavailable", "{e}");
    assert_eq!(lock_state(&demo)["quickUnlockEnrolled"], true);
    assert!(biometric_index(&demo).is_some());
}

#[test]
fn a_device_protected_wallet_takes_no_biometric_slot() {
    let store = FakeStore::new();
    let demo = phone(&store);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": device_credential(),
        }),
    );
    demo.err(
        "enroll_biometric_unlock",
        json!({ "grantId": grant["id"], "prompt": prompt() }),
        "invalid_argument",
    );
    assert_eq!(lock_state(&demo)["quickUnlockEnrolled"], false);
    assert!(biometric_index(&demo).is_none());
}

#[test]
fn a_recovery_forgets_the_biometric_key() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = biometric(&store);
    demo.ok(
        "recover_with_mnemonic",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "newPassphrase": "next",
        }),
    );
    assert!(biometric_index(&demo).is_none());
    assert!(store.entries.lock().unwrap().is_empty());
}

/// `cmd`'s answer, which must come in 60 s: a step slowed by load, never one queued behind what
/// `held` holds, for up to [`HELD`]. A call that is late is let go through `held`, so that the test
/// fails then.
#[track_caller]
pub(crate) fn promptly(
    demo: &Demo,
    held: &std::sync::mpsc::Sender<()>,
    cmd: &str,
    args: Value,
) -> Result<Value, Value> {
    const BOUND: std::time::Duration = std::time::Duration::from_secs(60);
    const { assert!(BOUND.as_secs() * 4 < HELD.as_secs()) };
    let call = demo.caller();
    let (answered, answer) = std::sync::mpsc::channel();
    let answer = std::thread::scope(|s| {
        s.spawn(move || answered.send(call(cmd, args)));
        let answer = answer.recv_timeout(BOUND);
        if answer.is_err() {
            let _ = held.send(());
        }
        answer
    });
    match answer {
        Ok(answer) => answer,
        Err(e) => panic!("no answer to {cmd} within {BOUND:?}: {e}"),
    }
}

/// Waits (at most 20 s) until `done`.
fn eventually(done: impl Fn() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < until, "not in 20 s");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The phone's store installed again, as at a launch, with every call on one worker and the next
/// PIN probe never returning while the sender lives (a wedged secure store).
fn relaunch_held(demo: &Demo, store: &Arc<FakeStore>) -> std::sync::mpsc::Sender<()> {
    demo.handle()
        .state::<AppState>()
        .device
        .install(Arc::clone(store) as _);
    store.hold_probes()
}

/// A launch of a device-lock wallet on a phone whose store would hold a probe that never returns:
/// the lock screen's status answers, no call waits on the store's worker, no probe is written, and
/// the device prompt opens it.
#[test]
fn a_device_wallets_launch_never_waits_on_a_probe() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let held = relaunch_held(&demo, &store);
    let probes = store.probe_count();
    let status = promptly(&demo, &held, "device_unlock_status", json!({})).unwrap();
    assert_eq!(
        (&status["protected"], &status["keyLost"]),
        (&json!(true), &json!(false)),
        "{status}"
    );
    assert_eq!(
        promptly(&demo, &held, "unlock_with_device", by_prompt()).unwrap()["state"],
        "unlocked"
    );
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
    assert_eq!(store.probe_count(), probes, "a launch writes no probe");
}

/// The same for a passphrase wallet with its biometric key: its status reads that key.
#[test]
fn a_biometric_wallets_launch_never_waits_on_a_probe() {
    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    let held = relaunch_held(&demo, &store);
    let probes = store.probe_count();
    let status = promptly(&demo, &held, "device_unlock_status", json!({})).unwrap();
    assert_eq!(status["biometricUnlock"], true, "{status}");
    assert_eq!(
        promptly(&demo, &held, "unlock_with_biometrics", by_prompt()).unwrap()["state"],
        "unlocked"
    );
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
    assert_eq!(store.probe_count(), probes, "a launch writes no probe");
}

/// With a probe out that never returns (Forgot's on the lock screen, or Security's before the
/// wallet locked), and while it is still held: a device-lock wallet's status, its device prompt, a
/// lock and unlock, and Forgot's recovery onto a new device lock all complete, none waiting on the
/// store's worker; a passphrase wallet's biometric prompt too.
#[test]
fn a_probe_out_holds_up_no_device_prompt_or_new_device_lock() {
    let store = FakeStore::new();
    let (demo, wallet, mnemonic) = protected(&store);
    let held = relaunch_held(&demo, &store);
    let answer = promptly(&demo, &held, "device_unlock_pin_probe", json!({})).unwrap();
    assert_eq!(answer["pinUnknown"], true, "{answer}");
    eventually(|| store.probe_held());
    let still_held = |what: &str| assert!(store.probe_held(), "the probe was released by {what}");
    let status = promptly(&demo, &held, "device_unlock_status", json!({})).unwrap();
    assert_eq!(status["protected"], true, "{status}");
    still_held("the status");
    assert_eq!(
        promptly(&demo, &held, "unlock_with_device", by_prompt()).unwrap()["state"],
        "unlocked"
    );
    demo.ok("lock", json!({}));
    assert_eq!(
        promptly(&demo, &held, "unlock_with_device", by_prompt()).unwrap()["state"],
        "unlocked"
    );
    demo.ok("lock", json!({}));
    still_held("the device prompts");
    let recovered = promptly(
        &demo,
        &held,
        "recover_with_device",
        json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "prompt": prompt() }),
    )
    .unwrap();
    assert!(recovered.is_object(), "{recovered}");
    still_held("the recovery");
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
    assert_eq!(store.probe_count(), 1, "one probe");

    let store = FakeStore::new();
    let (demo, _, _) = biometric(&store);
    let held = relaunch_held(&demo, &store);
    promptly(&demo, &held, "device_unlock_pin_probe", json!({})).unwrap();
    eventually(|| store.probe_held());
    assert_eq!(
        promptly(&demo, &held, "unlock_with_biometrics", by_prompt()).unwrap()["state"],
        "unlocked"
    );
    assert!(
        store.probe_held(),
        "the probe was released by the biometric prompt"
    );
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
}

/// The phone's lock was removed while the wallet is open: its key is lost, and a wallet added now
/// would go with the vault at its next lock. A state the store can't read is no lost key.
#[test]
fn no_wallet_is_added_once_the_phone_lost_the_device_key() {
    let store = FakeStore::new();
    let (demo, ..) = protected(&store);
    unlock_device(&demo).unwrap();
    *store.state_error.lock().unwrap() = Some(DeviceStoreError::Failed("busy".into()));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    *store.state_error.lock().unwrap() = None;
    let entries = store.entries.lock().unwrap().len();
    store.remove_screen_lock();
    demo.err(
        "create_wallet",
        json!({ "wordCount": 12 }),
        "app.new_pin_needed",
    );
    assert_eq!(store.entries.lock().unwrap().len(), entries);
}

/// A wallet the phone's lock opens, never backed up, whose key went with that lock: a PIN takes its
/// place while the wallet is open.
#[test]
fn a_pin_replaces_a_lost_device_key_while_the_wallet_is_open() {
    let store = FakeStore::new();
    let (demo, ..) = protected(&store);
    unlock_device(&demo).unwrap();
    store.remove_screen_lock();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["newPinDue"], json!(true), "{status}");
    let status = demo.ok(
        "replace_lost_pin",
        json!({ "newPin": "4829", "prompt": prompt() }),
    );
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(false)),
        "{status}"
    );
    assert!(index(&demo).is_none(), "no device slot is left");
    demo.ok("lock", json!({}));
    let unlocked = demo.ok(
        "unlock_with_pin",
        json!({ "pin": "4829", "mixingOnly": false }),
    );
    assert_eq!(unlocked["state"], "unlocked", "{unlocked}");
}

/// The key went with the phone's lock: the open wallet shows the phrase nobody wrote down, once
/// written down it counts, and a PIN still takes the lost key's place.
#[test]
fn a_phrase_is_written_down_once_the_device_key_is_lost_while_the_wallet_is_open() {
    let store = FakeStore::new();
    let (demo, wallet, mnemonic) = protected(&store);
    unlock_device(&demo).unwrap();
    let show = json!({ "walletId": wallet, "prompt": prompt() });
    demo.err("reveal_lost_phrase", show.clone(), "app.pin_required");
    store.remove_screen_lock();
    let revealed = demo.ok("reveal_lost_phrase", show);
    assert_eq!(revealed["phrase"], json!(mnemonic));
    let words: Vec<&str> = mnemonic.split(' ').collect();
    let answers: Vec<&str> = (revealed["check"]["positions"].as_array().unwrap().iter())
        .map(|p| words[p.as_u64().unwrap() as usize])
        .collect();
    let saved = demo.ok(
        "confirm_phrase_backup",
        json!({ "ticket": revealed["check"]["ticket"], "words": answers }),
    );
    assert_eq!(saved, json!(true));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["newPinDue"], json!(true), "{status}");
    demo.ok(
        "replace_lost_pin",
        json!({ "newPin": "4829", "prompt": prompt() }),
    );
}

/// The app's credential markers: public text that stands for a prompt, never a passphrase.
const MARKERS: [&str; 3] = [
    "\u{0}dw:device-lock",
    "\u{0}dw:biometric",
    "\u{0}dw:pin:123456",
];

/// No vault is sealed under a credential marker: each command that seals one refuses it as the
/// new passphrase, before anything else is asked or counted.
#[test]
fn create_vault_refuses_a_credential_marker() {
    let demo = phone(&FakeStore::new());
    for marker in MARKERS {
        demo.err(
            "create_vault",
            json!({ "passphrase": marker }),
            "invalid_argument",
        );
    }
    assert_eq!(lock_state(&demo)["state"], "noVault");
}

#[test]
fn encrypt_vault_refuses_a_credential_marker() {
    let demo = phone(&FakeStore::new());
    demo.ok("create_vault", json!({ "passphrase": null }));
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
        "encrypt_vault",
        json!({ "newPassphrase": MARKERS[1], "grantId": grant }),
        "invalid_argument",
    );
    assert_eq!(lock_state(&demo)["encrypted"], false);
}

/// Refused before the old passphrase is checked: a wrong one beside the marker counts nothing.
#[test]
fn change_passphrase_refuses_a_credential_marker_before_the_old_passphrase_counts() {
    let demo = phone(&FakeStore::new());
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    demo.err(
        "change_passphrase",
        json!({ "oldPassphrase": "wrong", "newPassphrase": MARKERS[0] }),
        "invalid_argument",
    );
    assert_eq!(lock_state(&demo)["failedAttempts"], 0);
    demo.ok("lock", json!({}));
    demo.ok("unlock", json!({ "passphrase": "typed" }));
}

/// Refused before the device's prompt is shown.
#[test]
fn add_passphrase_refuses_a_credential_marker_before_the_prompt() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    demo.behind_lock_gate();
    let prompts = store.prompt_count();
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": MARKERS[0], "prompt": prompt() }),
        "invalid_argument",
    );
    assert_eq!(store.prompt_count(), prompts);
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

#[test]
fn recover_with_mnemonic_refuses_a_credential_marker() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    let kept = index(&demo);
    demo.err(
        "recover_with_mnemonic",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "newPassphrase": MARKERS[2],
        }),
        "invalid_argument",
    );
    assert_eq!(index(&demo), kept);
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

/// A device slot marked superseding whose key is gone: "Add a passphrase" changed the vault and
/// deleted the key, and a crash brought the index back. The wallet is a passphrase wallet again,
/// its typed passphrase opens it, and that unlock removes the stale index.
#[test]
fn a_marked_device_slot_whose_key_is_gone_takes_the_typed_passphrase() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let committed = index(&demo).expect("index");
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    assert!(store.entries.lock().unwrap().is_empty());
    let mut back = committed.clone();
    back["superseding"] = json!(true);
    std::fs::write(data_dir(&demo).join("device-unlock.json"), back.to_string())
        .expect("write index");
    demo.ok("close_network", json!({}));
    demo.open();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["protected"], &status["keyLost"]),
        (&json!(false), &json!(false)),
        "{status}"
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
    assert!(index(&demo).is_none(), "the stale index is removed");
}

/// The same with the key invalidated (the screen lock removed while the mark was set).
#[test]
fn a_marked_device_slot_whose_key_was_invalidated_takes_the_typed_passphrase() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let committed = index(&demo).expect("index");
    let label = committed["slot"].as_str().expect("slot").to_owned();
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    let mut back = committed.clone();
    back["superseding"] = json!(true);
    std::fs::write(data_dir(&demo).join("device-unlock.json"), back.to_string())
        .expect("write index");
    store
        .entries
        .lock()
        .unwrap()
        .insert(label.clone(), vec![7u8; 32].into());
    store.invalidated.lock().unwrap().push(label);
    demo.ok("close_network", json!({}));
    demo.open();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], false, "{status}");
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "stronger" }))["state"],
        "unlocked"
    );
    assert!(index(&demo).is_none(), "the stale index is removed");
    assert!(
        store.entries.lock().unwrap().is_empty(),
        "its slot is deleted"
    );
}

/// A marked slot whose key is still there is not touched by a typed unlock: it may still open the
/// vault (an "Add a passphrase" that stopped before the vault changed).
#[test]
fn a_marked_device_slot_with_its_key_stays_device_protected() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    demo.behind_lock_gate();
    let mut marked = index(&demo).expect("index");
    marked["superseding"] = json!(true);
    std::fs::write(
        data_dir(&demo).join("device-unlock.json"),
        marked.to_string(),
    )
    .expect("write index");
    demo.ok("close_network", json!({}));
    demo.open();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], true, "{status}");
    demo.err(
        "unlock",
        json!({ "passphrase": "anything" }),
        "app.device_unlock_required",
    );
    assert_eq!(index(&demo), Some(marked));
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

/// "Add a passphrase" waits for a recovery write that may have landed (a restart settles it).
#[test]
fn add_passphrase_waits_for_a_recovery_write_that_may_have_landed() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    demo.behind_lock_gate();
    let args = json!({
        "walletId": wallet,
        "mnemonic": phrase,
        "bip39Passphrase": "",
        "prompt": prompt(),
    });
    fail_each_vault_write(&demo, dw_vault::fault::Fault::Move);
    demo.err("recover_with_device", args, "storage");
    let kept = index(&demo);
    let entries = store.entries.lock().unwrap().len();
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
        "app.device_unlock_restart",
    );
    assert_eq!(index(&demo), kept);
    assert_eq!(store.entries.lock().unwrap().len(), entries);
}

/// A store that says it has no hardware on an unlock keeps the wallet device-protected: its
/// index and key stay, and the next unlock works.
#[test]
fn a_store_that_reports_no_hardware_on_an_unlock_keeps_the_wallet_protected() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    let kept = index(&demo);
    store.then(Outcome::Refuse(DeviceUnavailableReason::NoHardware));
    let e = unlock_device(&demo).expect_err("refused");
    assert_eq!(e["code"], "app.device_unlock_unsupported", "{e}");
    assert_eq!(index(&demo), kept);
    assert_eq!(store.entries.lock().unwrap().len(), 1);
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

/// A typed unlock of a wallet whose device index is not marked never takes the change lock, so it
/// waits on no other command's prompt.
#[test]
fn a_typed_unlock_of_an_unmarked_wallet_waits_on_no_other_command() {
    let demo = phone(&FakeStore::new());
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    demo.ok("lock", json!({}));
    let handle = demo.handle().clone();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        tauri::async_runtime::block_on(async {
            let state = handle.state::<AppState>();
            let _changes = state.device.changes().await;
            held_tx.send(()).unwrap();
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(20));
        })
    });
    held_rx.recv().unwrap();
    let at = std::time::Instant::now();
    let unlocked = demo.ok("unlock", json!({ "passphrase": "typed" }));
    let took = at.elapsed();
    done_tx.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(unlocked["state"], "unlocked", "{unlocked}");
    assert!(
        took < std::time::Duration::from_secs(10),
        "the unlock took {took:?}"
    );
}

/// The disclosed limit: a mark left by a crash before the vault was re-sealed, with the key then
/// invalidated (the screen lock removed). The wallet asks for a passphrase that can't open it:
/// wrong guesses are counted and keep the index and its entry, and the recovery phrase still
/// restores the wallet, onto the device lock.
#[test]
fn a_mark_invalidated_before_its_reseal_counts_guesses_keeps_its_slot_and_restores() {
    let store = FakeStore::new();
    let (demo, wallet, phrase) = protected(&store);
    demo.behind_lock_gate();
    let mut marked = index(&demo).expect("index");
    let label = marked["slot"].as_str().expect("slot").to_owned();
    marked["superseding"] = json!(true);
    std::fs::write(
        data_dir(&demo).join("device-unlock.json"),
        marked.to_string(),
    )
    .expect("write index");
    store.invalidated.lock().unwrap().push(label);
    demo.ok("close_network", json!({}));
    demo.open();
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["protected"], false, "{status}");
    demo.err(
        "unlock",
        json!({ "passphrase": "a guess" }),
        "vault.wrong_passphrase",
    );
    assert_eq!(lock_state(&demo)["failedAttempts"], 1);
    assert_eq!(index(&demo), Some(marked));
    assert_eq!(store.entries.lock().unwrap().len(), 1);
    demo.ok(
        "recover_with_device",
        json!({
            "walletId": wallet,
            "mnemonic": phrase,
            "bip39Passphrase": "",
            "prompt": prompt(),
        }),
    );
    demo.ok("lock", json!({}));
    assert_eq!(unlock_device(&demo).unwrap()["state"], "unlocked");
}

/// A device-lock wallet after an "Add a passphrase" to `stronger` whose index came back marked
/// after a crash, its key gone; the network opened again, the vault locked.
fn keyless_marked(store: &Arc<FakeStore>) -> Demo {
    let (demo, _, _) = protected(store);
    let committed = index(&demo).expect("index");
    unlock_device(&demo).unwrap();
    demo.ok(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
    );
    let mut back = committed;
    back["superseding"] = json!(true);
    std::fs::write(data_dir(&demo).join("device-unlock.json"), back.to_string())
        .expect("write index");
    demo.ok("close_network", json!({}));
    demo.open();
    demo
}

/// Every typed unlock removes a keyless mark: the mixing-only one and `walletpassphrase` too.
#[test]
fn unlock_mixing_only_and_unlock_for_remove_a_keyless_mark_too() {
    for (cmd, args) in [
        ("unlock_mixing_only", json!({ "passphrase": "stronger" })),
        (
            "unlock_for",
            json!({ "passphrase": "stronger", "timeoutSecs": 600, "mixingOnly": false }),
        ),
    ] {
        let store = FakeStore::new();
        let demo = keyless_marked(&store);
        demo.behind_lock_gate();
        demo.ok(cmd, args);
        assert!(index(&demo).is_none(), "{cmd}: the stale index is removed");
        assert!(store.entries.lock().unwrap().is_empty(), "{cmd}");
    }
}

/// `unlock_for` starts its relock timer before it removes a stale index, which may wait on
/// another command's prompt (the change lock): the vault locks on time meanwhile (here it is
/// read 10 s after a 1 s timeout, a margin no scheduling delay should eat).
#[test]
fn unlock_for_relocks_on_time_while_removing_a_stale_index_waits() {
    let store = FakeStore::new();
    let demo = keyless_marked(&store);
    demo.behind_lock_gate();
    let handle = demo.handle().clone();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        tauri::async_runtime::block_on(async {
            let state = handle.state::<AppState>();
            let changes = state.device.changes().await;
            held_tx.send(()).unwrap();
            // Read well after the 1 s timeout, and before this thread lets the removal go on.
            std::thread::sleep(std::time::Duration::from_secs(10));
            let seen = match state.session().await {
                Ok(session) => Some(session.vault().status().state),
                Err(_) => None,
            };
            drop(changes);
            seen
        })
    });
    held_rx.recv().unwrap();
    demo.ok(
        "unlock_for",
        json!({ "passphrase": "stronger", "timeoutSecs": 1, "mixingOnly": false }),
    );
    let seen = holder.join().unwrap();
    assert_eq!(
        seen,
        Some(dw_vault::LockState::Locked),
        "the vault 10 s after a 1 s unlock_for"
    );
}

#[test]
fn add_passphrase_refuses_unfinished_recovery_before_prompt() {
    let store = FakeStore::new();
    let (demo, _, _) = protected(&store);
    demo.behind_lock_gate();
    let current = index(&demo).expect("device index");
    let pending = json!({
        "version": 1,
        "slot": "dw-unlock-11111111111111111111111111111111",
        "vaultId": null,
        "previous": { "slot": current["slot"], "vaultId": current["vaultId"] },
        "replaces": current["vaultId"],
    });
    std::fs::write(
        data_dir(&demo).join("device-unlock.json"),
        serde_json::to_string_pretty(&pending).unwrap(),
    )
    .unwrap();
    let prompts = store.prompt_count();
    demo.err(
        "add_passphrase",
        json!({ "newPassphrase": "stronger", "prompt": prompt() }),
        "app.device_unlock_recovery_unfinished",
    );
    assert_eq!(store.prompt_count(), prompts, "no prompt shown");
}
