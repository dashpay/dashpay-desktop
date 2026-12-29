//! What a locked wallet answers (`locked`, issue 139).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use dashcore::Txid;
use dw_engine::platform::{
    BudgetPurpose, BudgetView, DispatchResolution, DispatchResolved, FlowKind, LeaseStateView,
    LeaseView,
};
use dw_engine::{DashNetwork, EngineEvent, EventSink, NoticeCode};
use serde_json::{Value, json};
use tauri::{Listener, Manager};

use crate::api;
use crate::bridge::{AppEvent, EVENT, TauriSink};
use crate::ipc_tests::Demo;
use crate::locked::{self, ALLOWED};
use crate::state::{AppState, SessionSlot};

/// A wallet with a passphrase, open.
fn unlocked() -> (Demo, String) {
    let demo = Demo::new();
    let id = with_wallet(&demo);
    (demo, id)
}

/// Opens `demo` with a new wallet that has a passphrase: its id.
fn with_wallet(demo: &Demo) -> String {
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    wallet["walletId"].as_str().expect("an id").to_owned()
}

fn refused(answer: &Result<Value, Value>) -> bool {
    matches!(answer, Err(e) if e["code"] == "vault.locked" && e["data"]["kind"] == "lockGate")
}

/// Every registered command is either listed with a reason or refused, before it reads its arguments.
/// A new command is refused until it is listed.
#[test]
fn a_locked_wallet_refuses_every_command_that_is_not_listed() {
    let (demo, _) = unlocked();
    demo.ok("lock", json!({}));
    let answered: Vec<&str> = api::specs()
        .iter()
        .map(|(_, spec)| spec.name)
        .filter(|name| !locked::allowed(name) && !api::UNGRANTED.contains(name))
        .filter(|name| !refused(&demo.call(name, json!({}))))
        .collect();
    assert!(answered.is_empty(), "answered while locked: {answered:?}");
}

/// The list names commands that exist, each once, and no wallet read but the ones the lock screen shows.
#[test]
fn the_list_names_each_command_once() {
    let known: BTreeSet<&str> = api::specs().iter().map(|(_, spec)| spec.name).collect();
    let mut seen = BTreeSet::new();
    for (why, names) in ALLOWED {
        assert!(!why.is_empty() && !names.is_empty());
        for name in *names {
            assert!(known.contains(name), "{name} is no command");
            assert!(seen.insert(*name), "{name} is listed twice");
        }
    }
    for read in [
        "list_wallets",
        "balance",
        "history_page",
        "console_execute",
        "backups",
        "share_backup",
    ] {
        assert!(!locked::allowed(read), "{read}");
    }
}

#[test]
fn the_lock_screens_own_reads_are_answered_and_an_unlock_gives_the_rest_back() {
    let (demo, id) = unlocked();
    demo.ok(
        "rename_wallet",
        json!({ "walletId": id, "name": "Savings" }),
    );
    let address = demo.ok("current_receive_address", json!({ "walletId": id }));
    demo.ok("lock", json!({}));
    // A phrase's sheet closes with the lock: its check goes from memory.
    demo.ok("drop_phrase_check", json!({ "ticket": "gone" }));
    assert!(refused(&demo.call("list_wallets", json!({}))));
    assert!(refused(&demo.call("balance", json!({ "walletId": id }))));
    let names = demo.ok("wallet_names", json!({}));
    let keys: BTreeSet<&str> = names[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["walletId", "name", "customName", "dpnsUsername"])
    );
    assert_eq!(names[0]["walletId"], id.as_str());
    assert_eq!(names[0]["customName"], "Savings");
    assert_eq!(
        demo.ok("current_receive_address", json!({ "walletId": id })),
        address
    );
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    assert_eq!(demo.ok("list_wallets", json!({}))[0]["name"], "Savings");
    demo.ok("balance", json!({ "walletId": id }));
}

/// Mixing only is not locked, nor is a wallet without a passphrase, nor a window without a network.
#[test]
fn only_a_locked_vault_is_gated() {
    let (demo, id) = unlocked();
    demo.ok("lock", json!({}));
    demo.ok("unlock_mixing_only", json!({ "passphrase": "typed" }));
    demo.ok("balance", json!({ "walletId": id }));

    let demo = Demo::new();
    assert!(!refused(&demo.call("list_wallets", json!({}))));
    demo.open();
    demo.ok("list_wallets", json!({}));
    demo.ok("create_vault", json!({ "passphrase": null }));
    demo.ok("lock", json!({}));
    demo.ok("list_wallets", json!({}));
}

/// Gives `command` on another thread while this one holds the network's slot, as an open or a
/// switch does; `change` runs while the command waits.
fn asked_while_opening(
    demo: &Demo,
    command: &'static str,
    change: impl FnOnce(&mut SessionSlot<'_>),
) -> Result<Value, Value> {
    let state = demo.handle().state::<AppState>();
    let mut slot = tauri::async_runtime::block_on(state.session_slot());
    let (sent, done) = std::sync::mpsc::channel();
    let call = demo.caller();
    std::thread::scope(|scope| {
        scope.spawn(move || sent.send(call(command, json!({}))));
        let early = done.recv_timeout(Duration::from_millis(300));
        change(&mut slot);
        drop(slot);
        assert!(
            early.is_err(),
            "answered before the network opened: {early:?}"
        );
        done.recv_timeout(Duration::from_secs(60))
            .expect("an answer")
    })
}

/// A command that waits for a network being opened goes by the wallet it then finds.
#[test]
fn a_command_that_waited_for_a_network_is_refused_when_that_is_locked() {
    let (demo, _) = unlocked();
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().expect("a session");
    // No network is open yet.
    tauri::async_runtime::block_on(state.session_slot()).take();
    let opens = Arc::clone(&session);
    let answer = asked_while_opening(&demo, "list_wallets", |slot| {
        opens.vault().lock();
        **slot = Some(opens);
    });
    assert!(refused(&answer), "{answer:?}");

    demo.ok("unlock", json!({ "passphrase": "typed" }));
    tauri::async_runtime::block_on(state.session_slot()).take();
    let answer = asked_while_opening(&demo, "list_wallets", |slot| **slot = Some(session));
    assert_eq!(answer.expect("an open wallet").as_array().unwrap().len(), 1);
}

/// So does closing the network, which takes the network's place itself: a locked wallet opened meanwhile
/// stays open.
#[test]
fn a_close_that_waited_for_a_network_leaves_a_locked_one() {
    let (demo, _) = unlocked();
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().expect("a session");
    tauri::async_runtime::block_on(state.session_slot()).take();
    let opens = Arc::clone(&session);
    let answer = asked_while_opening(&demo, "close_network", |slot| {
        opens.vault().lock();
        **slot = Some(opens);
    });
    assert!(refused(&answer), "{answer:?}");
    assert!(tauri::async_runtime::block_on(state.session_slot()).is_some());

    demo.ok("unlock", json!({ "passphrase": "typed" }));
    tauri::async_runtime::block_on(state.session_slot()).take();
    let answer = asked_while_opening(&demo, "close_network", |slot| **slot = Some(session));
    assert_eq!(answer, Ok(json!(true)));
}

/// The wallet locked, or a locked one opened, after the command was let in and before it began.
#[test]
fn a_command_is_judged_again_as_it_begins() {
    let (demo, _) = unlocked();
    let state = demo.handle().state::<AppState>();
    let begin = |name: &str| {
        let mut ran = false;
        let body = async {
            ran = true;
            Ok(())
        };
        let answer = tauri::async_runtime::block_on(locked::run(&state, name, body));
        (ran, answer.map_err(|e| serde_json::to_value(e).unwrap()))
    };
    assert_eq!(begin("list_wallets"), (true, Ok(())));
    state.session_for_lock().expect("a session").vault().lock();
    let (ran, answer) = begin("list_wallets");
    assert!(!ran && refused(&answer.map(|()| Value::Null)));
    assert_eq!(begin("lock_status"), (true, Ok(())));
}

/// A command that waited for a network keeps the open wallet it reached, also when that locks later.
#[test]
fn a_command_keeps_the_wallet_it_reached() {
    let (demo, _) = unlocked();
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().expect("a session");
    tauri::async_runtime::block_on(state.session_slot()).take();
    let body = async {
        *state.session_slot().await = Some(Arc::clone(&session));
        state.session().await?;
        session.vault().lock();
        state.session().await.map(drop)
    };
    let went_on = tauri::async_runtime::block_on(locked::run(&state, "list_wallets", body));
    assert!(went_on.is_ok(), "{went_on:?}");
}

/// A command under way when its own wallet locks goes on: it may have done something already.
#[test]
fn a_command_under_way_at_the_lock_goes_on() {
    let (demo, _) = unlocked();
    let answer = asked_while_opening(&demo, "list_wallets", |slot| {
        slot.as_ref().expect("a session").vault().lock();
    });
    assert_eq!(answer.expect("goes on").as_array().unwrap().len(), 1);
    assert!(refused(&demo.call("list_wallets", json!({}))));
}

/// The page calls the device's functions without its own gate (app/device.ts), the lock screen's too.
#[test]
fn every_device_function_is_answered() {
    for name in api::device::NAMES {
        assert!(locked::allowed(name), "{name}");
    }
}

#[test]
fn renderer_receives_only_safe_wallet_signals_through_a_lock() {
    let demo = Demo::new();
    let (sent, seen) = std::sync::mpsc::channel::<Value>();
    let listener = demo.handle().listen(EVENT, move |event| {
        sent.send(serde_json::from_str(event.payload()).unwrap())
            .unwrap();
    });
    let id = with_wallet(&demo);
    // The demo session tells of its new wallet on its own queue: once that is here, none of the batches below can hold it.
    let created = json!({ "kind": "walletCreated", "network": "regtest", "walletId": id });
    while seen.recv_timeout(Duration::from_secs(10)).unwrap() != created {}
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().unwrap();
    let wallet = session.wallet_infos().unwrap()[0].wallet_id;
    let network = DashNetwork::Regtest;
    let txid = Txid::from_byte_array([9; 32]);
    let events = [
        EngineEvent::Balances {
            network: network.clone(),
            wallet_id: wallet,
            balances: session.balances(&wallet).unwrap(),
        },
        EngineEvent::HistoryChanged {
            network: network.clone(),
            wallet_id: wallet,
            txids: vec![txid],
        },
        EngineEvent::NewTransactions {
            network: network.clone(),
            wallet_id: wallet,
            txids: vec![txid],
            live: vec![txid],
            catch_up: false,
        },
        EngineEvent::LeaseChanged {
            network: network.clone(),
            lease: LeaseView {
                id: "feedcafe".into(),
                wallet_id: wallet.to_string(),
                flow: FlowKind::Registration,
                state: LeaseStateView::Active,
                own_key: false,
                key_expires_in_secs: None,
                funds_committed: true,
                budgets: vec![BudgetView {
                    purpose: BudgetPurpose::Funding,
                    ceiling: 142_000,
                    spent: 42_000,
                }],
                in_flight: 0,
                call_running: false,
            },
        },
        EngineEvent::DispatchResolved {
            network: network.clone(),
            resolved: DispatchResolved {
                wallet_id: wallet.to_string(),
                artifact: txid.to_string(),
                resolution: DispatchResolution::Sent,
            },
        },
        EngineEvent::Notice {
            network: Some(network),
            code: NoticeCode::SpvError,
            detail: txid.to_string(),
        },
    ];
    let sink = TauriSink::new(demo.handle().clone(), Arc::clone(&state.memory)).unwrap();
    // The demo session can also send these network-only events on its own queue.
    let session_notifications = [
        json!({ "kind": "sessionOpened", "network": "regtest" }),
        json!({ "kind": "masternodes", "network": "regtest" }),
        json!({ "kind": "backups", "network": "regtest" }),
    ];
    let receive = || {
        for event in &events {
            sink.emit(event.clone());
        }
        sink.emit(EngineEvent::SpvStateChanged {
            network: DashNetwork::Testnet,
            running: false,
        });
        let mut batch = Vec::new();
        loop {
            let event = seen.recv_timeout(Duration::from_secs(10)).unwrap();
            if event["network"] == "testnet" && event["kind"] == "spvStateChanged" {
                return batch;
            }
            if !matches!(
                event["kind"].as_str(),
                Some("vaultLockState" | "lockProgress")
            ) && !session_notifications.contains(&event)
            {
                batch.push(event);
            }
        }
    };
    let expected: Vec<_> = events
        .iter()
        .cloned()
        .map(crate::bridge::AppEvent::from)
        .map(|event| serde_json::to_value(event).unwrap())
        .collect();
    assert_eq!(receive(), expected);
    demo.ok("lock", json!({}));
    assert_eq!(
        receive(),
        [
            json!({ "kind": "receiveAddressChanged", "network": "regtest" }),
            json!({ "kind": "lockReconcileChanged", "network": "regtest" }),
            json!({ "kind": "lockReconcileChanged", "network": "regtest" }),
            json!({ "kind": "notice", "network": "regtest", "code": "spvError", "detail": "" }),
        ]
    );
    let args = json!({ "network": "regtest" });
    assert!(refused(&demo.call("take_held_transactions", args.clone())));
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    assert_eq!(
        demo.ok("take_held_transactions", json!({ "network": "testnet" })),
        json!([])
    );
    assert_eq!(
        demo.ok("take_held_transactions", args.clone()),
        json!([{ "walletId": wallet.to_string(), "txid": txid.to_string() }])
    );
    assert_eq!(demo.ok("take_held_transactions", args), json!([]));
    assert_eq!(receive(), expected);
    demo.handle().unlisten(listener);
}

#[test]
fn a_payment_queued_before_lock_waits_for_unlock() {
    let (demo, id) = unlocked();
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().unwrap();
    let wallet_id = session.wallet_infos().unwrap()[0].wallet_id;
    let txid = Txid::from_byte_array([7; 32]);
    let (sent, seen) = std::sync::mpsc::channel::<Value>();
    let (release, paused) = std::sync::mpsc::channel();
    let paused = std::sync::Mutex::new(paused);
    let listener = demo.handle().listen(EVENT, move |event| {
        let event: Value = serde_json::from_str(event.payload()).unwrap();
        let stall = event["network"] == "testnet" && event["running"] == true;
        sent.send(event).unwrap();
        if stall {
            paused
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        }
    });
    let sink = TauriSink::new(demo.handle().clone(), Arc::clone(&state.memory)).unwrap();
    let marker = |running| EngineEvent::SpvStateChanged {
        network: DashNetwork::Testnet,
        running,
    };
    // The next marker, or event of a payment: the demo session sends others at any time.
    let receive = || loop {
        let event = seen.recv_timeout(Duration::from_secs(10)).unwrap();
        let text = event.to_string();
        if event["network"] == "testnet"
            || text.contains(&txid.to_string())
            || text.contains("ransactions")
        {
            return event;
        }
    };
    sink.emit(marker(true));
    assert_eq!(receive()["running"], true);
    sink.emit(EngineEvent::NewTransactions {
        network: DashNetwork::Regtest,
        wallet_id,
        txids: vec![txid],
        live: vec![txid],
        catch_up: true,
    });
    let args = json!({ "network": "regtest" });
    assert_eq!(demo.ok("take_held_transactions", args.clone()), json!([]));
    session.vault().lock();
    sink.emit(marker(false));
    release.send(()).unwrap();
    assert_eq!(
        receive(),
        json!({ "kind": "spvStateChanged", "network": "testnet", "running": false })
    );
    assert!(refused(&demo.call("take_held_transactions", args.clone())));
    demo.ok("unlock", json!({ "passphrase": "typed" }));
    assert_eq!(
        demo.ok("take_held_transactions", args),
        json!([{ "walletId": id, "txid": txid.to_string() }])
    );
    demo.handle().unlisten(listener);
}

#[test]
fn opening_a_network_can_refresh_wallets_without_publishing_wallet_ids() {
    let demo = Demo::new();
    let load = AppEvent::WalletLoadChanged {
        network: "regtest".into(),
        wallet_id: "wallet-being-loaded".into(),
        loaded: true,
    };
    let event = locked::event(demo.handle(), load.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({ "kind": "walletsChanged", "network": "regtest" })
    );
    demo.open();
    assert_eq!(
        serde_json::to_value(locked::event(demo.handle(), load.clone()).unwrap()).unwrap(),
        serde_json::to_value(load).unwrap()
    );
}
