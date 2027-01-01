//! A Sell order is saved before its deposit is sent, so it outlives whatever
//! interrupts that: the app quitting or being killed, the vault locking, or
//! the network never answering. On a mainnet session, offline, through the
//! commands the swap page calls; only the network hand-off is stood in for.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::ipc_tests::Demo;

const PASS: &str = "sell order passphrase";
const DEPOSIT: &str = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
const DEST: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const AMOUNT: u64 = 150_000_000;

fn launch(dir: tempfile::TempDir) -> Demo {
    let demo = Demo::mainnet_in(dir);
    *demo.state().test_endpoints.lock().unwrap() = Some(crate::api::network::SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    demo.ok("open_network", json!({}));
    let nowhere = reqwest::Url::parse("http://127.0.0.1:1/").unwrap();
    let _ = demo.state().dex.clients.set(Ok(DexClients::with_near_base(nowhere)));
    demo
}

/// The wallet's address the quote names for a refund.
const REFUND: &str = "XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg";
const MEMO: &str = "=:b:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4:49000/1/0";

struct Deposit {
    wallet: String,
    draft: u64,
    prepared: u64,
    txid: String,
}

/// A wallet with a reviewed quote and its deposit signed, as the page has
/// them when the user confirms.
fn confirmed(demo: &Demo, provider: DexProvider) -> Deposit {
    demo.ok("create_vault", json!({ "passphrase": PASS }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].as_str().unwrap().to_owned();
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let coin = dw_engine::test_support::credit_confirmed_coin(&session, wallet.parse().unwrap(), 1, 200_000_000);
    tauri::async_runtime::block_on(coin).unwrap();
    signed(demo, wallet, provider)
}

fn signed(demo: &Demo, wallet: String, provider: DexProvider) -> Deposit {
    let state = demo.state();
    let expires_at = now_secs() + 1_800;
    let maya = provider == DexProvider::Maya;
    let memo = maya.then(|| MEMO.to_owned());
    let quote = DexQuote {
        direction: DexDirection::Sell,
        provider,
        asset_id: "BTC.BTC".into(),
        from_amount: "1.5".into(),
        expected_to_amount: "0.0005".into(),
        min_to_amount: Some("0.00049".into()),
        estimated_seconds: Some(60),
        fee_summary: None,
        asset_price_usd: 90_000.0,
        requires_memo: maya,
        deposit_address: Some(DEPOSIT.into()),
        deposit_memo: memo.clone(),
        expires_at: Some(expires_at),
        order_id: None,
    };
    let terms = SellTerms {
        provider,
        asset_id: "BTC.BTC".into(),
        maya_asset_id: maya.then(|| "BTC.BTC".into()),
        symbol: "BTC".into(),
        chain: "BTC".into(),
        to_address: DEST.into(),
        refund_address: (!maya).then(|| REFUND.into()),
        from_amount: "1.5".into(),
        expected_to_amount: "0.0005".into(),
    };
    state.dex.issue_sell(&quote, AMOUNT, terms, now_secs());
    let draft = demo
        .ok(
            "dex_prepare_sell_draft",
            json!({ "walletId": wallet, "depositAddress": DEPOSIT, "amountDuffs": AMOUNT, "memo": memo, "expiresAt": expires_at }),
        )
        .as_u64()
        .unwrap();
    let grant = demo.ok(
        "authorize",
        json!({
            "purpose": { "kind": "payment", "maxDuffs": 200_000_000u64, "to": { "kind": "draft", "draft": draft, "receivedDuffs": AMOUNT } },
            "walletId": wallet,
            "credential": { "kind": "passphrase", "passphrase": PASS },
        }),
    );
    let prepared = demo.ok("draft_prepare", json!({ "draft": draft, "grantId": grant["id"] }));
    Deposit {
        wallet,
        draft,
        prepared: prepared["handle"].as_u64().unwrap(),
        txid: prepared["summary"]["txid"].as_str().unwrap().to_owned(),
    }
}

impl Deposit {
    fn broadcast(&self, demo: &Demo) -> Result<Value, Value> {
        demo.call("dex_sell_broadcast", json!({ "draft": self.draft, "prepared": self.prepared }))
    }

    /// The broadcast on its own, once the deposit reached the hand-off.
    fn broadcast_apart(&self, demo: &Demo) -> tauri::async_runtime::JoinHandle<Result<BroadcastOutcome, AppError>> {
        let (app, draft, prepared) = (demo.handle().clone(), self.draft, self.prepared);
        let sent = tauri::async_runtime::spawn(async move {
            use tauri::Manager;
            dex_sell_broadcast(app.state(), draft, prepared).await
        });
        let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
        while dw_engine::test_support::sent_marks(&session, self.wallet.parse().unwrap()).is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        sent
    }

    fn network(&self, demo: &Demo) -> Arc<dw_engine::TxDraft> {
        demo.state().sends.draft(self.draft).unwrap()
    }

    fn orders(&self, demo: &Demo) -> Vec<Value> {
        demo.ok("dex_orders", json!({ "walletId": self.wallet })).as_array().unwrap().clone()
    }

    /// The one order Swap lists for this deposit, with all its owner needs.
    fn assert_listed(&self, demo: &Demo, status: &str) -> Value {
        let orders = self.orders(demo);
        assert_eq!(orders.len(), 1, "{orders:?}");
        let order = orders[0].clone();
        for (field, expected) in [
            ("id", self.txid.as_str()),
            ("dashTxid", &self.txid),
            ("depositAddress", DEPOSIT),
            ("toAddress", DEST),
            ("refundAddress", REFUND),
            ("fromAmount", "1.5"),
            ("status", status),
        ] {
            assert_eq!(order[field], expected, "{field}: {order}");
        }
        order
    }

    fn store(&self, demo: &Demo) -> DexStore {
        DexStore::new(tauri::async_runtime::block_on(demo.state().session()).unwrap(), self.wallet.parse().unwrap())
    }
}

fn start() -> (Demo, Deposit) {
    let demo = launch(dw_testutil::private_tempdir());
    let swap = confirmed(&demo, DexProvider::Near);
    (demo, swap)
}

#[test]
fn a_sent_swap_is_listed_without_the_page_saving_it() {
    let (demo, swap) = start();
    let handed = dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    swap.assert_listed(&demo, "pending");
    assert!(swap.broadcast(&demo).is_err(), "sent once");
    swap.assert_listed(&demo, "pending");
    assert_eq!(handed.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn a_maya_swap_is_refunded_to_the_address_it_was_paid_from() {
    let demo = launch(dw_testutil::private_tempdir());
    let swap = confirmed(&demo, DexProvider::Maya);
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    let orders = swap.orders(&demo);
    assert_eq!((&orders[0]["depositMemo"], &orders[0]["provider"]), (&json!(MEMO), &json!("maya")));
    assert!(orders[0]["refundAddress"].as_str().is_some_and(|a| a.starts_with('X') && a != DEPOSIT), "{orders:?}");
}

/// The wallet locks while the network has the deposit and has not answered:
/// the order was saved before, and stays though nothing can be written.
#[test]
fn a_swap_sent_while_the_vault_locks_is_listed_once_unlocked() {
    let (demo, swap) = start();
    let network = dw_engine::test_support::hold_broadcasts(&swap.network(&demo));
    let sent = swap.broadcast_apart(&demo);
    demo.ok("lock", json!({}));
    network.add_permits(1);
    tauri::async_runtime::block_on(sent).unwrap().unwrap();
    demo.ok("unlock", json!({ "passphrase": PASS }));
    swap.assert_listed(&demo, "awaitingDeposit");
}

/// The network never answered: the deposit may have gone out. A retry of the
/// same payment adds no second order.
#[test]
fn a_swap_whose_deposit_may_have_gone_out_waits_and_a_retry_adds_no_order() {
    let (demo, swap) = start();
    dw_engine::test_support::fail_broadcasts(&swap.network(&demo), true);
    assert_eq!(swap.broadcast(&demo).unwrap_err()["code"], "send.broadcast_unknown");
    swap.assert_listed(&demo, "awaitingDeposit");
    // Nothing of it is a two-step payment.
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    assert_eq!(dw_engine::test_support::route_settings(&session, swap.wallet.parse().unwrap()), 0);
    assert_eq!(demo.ok("send_routes", json!({ "walletId": swap.wallet })), json!([]));
    drop(session);
    let store = swap.store(&demo);
    let mut first = tauri::async_runtime::block_on(store.list()).unwrap().remove(0);
    first.created_at -= 60;
    tauri::async_runtime::block_on(store.save(&first)).unwrap();
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    assert_eq!(swap.assert_listed(&demo, "pending")["createdAt"], first.created_at);
}

#[test]
fn a_swap_that_may_have_been_sent_moves_on_once_its_deposit_is_locked() {
    let (demo, swap) = start();
    let raw = send::prepared_of(&demo.state(), swap.draft, swap.prepared).unwrap().raw().unwrap();
    dw_engine::test_support::fail_broadcasts(&swap.network(&demo), true);
    assert_eq!(swap.broadcast(&demo).unwrap_err()["code"], "send.broadcast_unknown");
    swap.assert_listed(&demo, "awaitingDeposit");
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    tauri::async_runtime::block_on(dw_engine::test_support::see_locked(&session, &raw)).unwrap();
    swap.assert_listed(&demo, "pending");
    assert_eq!(tauri::async_runtime::block_on(swap.store(&demo).list()).unwrap()[0].status, DexOrderStatus::Pending);
}

#[test]
fn a_swap_whose_deposit_never_left_leaves_no_order() {
    let (demo, swap) = start();
    dw_engine::test_support::fail_broadcasts(&swap.network(&demo), false);
    assert_eq!(swap.broadcast(&demo).unwrap_err()["code"], "send.broadcast_rejected");
    assert_eq!(tauri::async_runtime::block_on(swap.store(&demo).list()).unwrap().len(), 0);
    assert_eq!(swap.orders(&demo).len(), 0);
}

/// The app stopped after it saved the order and before it sent anything.
#[test]
fn an_order_saved_for_a_deposit_that_never_left_goes_at_the_next_read() {
    let (demo, swap) = start();
    let state = demo.state();
    let key = state.sends.invoice_key(swap.draft).unwrap().unwrap();
    let (quote, terms) = state.dex.issued_sell(&key).unwrap();
    let tx = send::prepared_of(&state, swap.draft, swap.prepared).unwrap();
    let store = swap.store(&demo);
    tauri::async_runtime::block_on(store.save(&sell_order(&quote, terms, tx.summary(), now_secs()))).unwrap();
    let sending = state.dex.sending(key).unwrap();
    assert!(state.dex.sending(key).is_none(), "one hand-off at a time");
    swap.assert_listed(&demo, "awaitingDeposit");
    drop(sending);
    assert_eq!(swap.orders(&demo).len(), 0);
    assert_eq!(tauri::async_runtime::block_on(store.list()).unwrap().len(), 0);
}

/// On a full disk nothing can be tidied up: the list still loads, and the
/// next read with space again catches up.
#[test]
fn swaps_are_listed_when_what_is_known_of_them_cannot_be_written() {
    use dw_engine::test_support::{fail_broadcasts, refuse_dex_writes, see_locked};
    let (demo, swap) = start();
    let raw = send::prepared_of(&demo.state(), swap.draft, swap.prepared).unwrap().raw().unwrap();
    fail_broadcasts(&swap.network(&demo), true);
    assert_eq!(swap.broadcast(&demo).unwrap_err()["code"], "send.broadcast_unknown");
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let store = swap.store(&demo);
    let saved = || tauri::async_runtime::block_on(store.list()).unwrap();
    let with = |id: String, status, buy: bool| {
        let mut order = saved().into_iter().find(|o| o.id == swap.txid).unwrap();
        (order.id, order.status) = (id, status);
        if buy {
            (order.direction, order.dash_txid) = (DexDirection::Buy, None);
            order.outbound_tx_hash = Some("ef".repeat(32));
        }
        tauri::async_runtime::block_on(store.save(&order)).unwrap();
        order
    };
    // Two orders whose own deposits never left, and a purchase whose Dash came in.
    let unsent = with("ab".repeat(32), DexOrderStatus::AwaitingDeposit, false);
    let ended = with("cd".repeat(32), DexOrderStatus::Expired, false);
    let bought = with("bought".into(), DexOrderStatus::Completed, true);
    tauri::async_runtime::block_on(see_locked(&session, &raw)).unwrap();

    refuse_dex_writes(&session, true);
    let status = |orders: &[Value], id: &str| orders.iter().find(|o| o["id"] == id).map(|o| o["status"].clone());
    let listed = swap.orders(&demo);
    assert_eq!(status(&listed, &swap.txid), Some(json!("pending")), "{listed:?}");
    assert_eq!(status(&listed, &unsent.id), Some(json!("awaitingDeposit")), "{listed:?}");
    assert_eq!(status(&listed, &ended.id), Some(json!("expired")), "{listed:?}");
    let dash_txid = |orders: &[Value]| orders.iter().find(|o| o["id"] == json!(bought.id)).map(|o| o["dashTxid"].clone());
    assert_eq!(dash_txid(&listed), Some(json!("ef".repeat(32))), "{listed:?}");
    let row = |id: &str| saved().into_iter().find(|o| o.id == id);
    assert_eq!(row(&swap.txid).unwrap().status, DexOrderStatus::AwaitingDeposit, "nothing was written");
    assert_eq!(row(&bought.id).unwrap().dash_txid, None, "nothing was written");

    refuse_dex_writes(&session, false);
    assert_eq!(swap.orders(&demo).len(), 2);
    assert_eq!(row(&swap.txid).unwrap().status, DexOrderStatus::Pending);
    assert_eq!(row(&bought.id).unwrap().dash_txid, Some("ef".repeat(32)));
    assert!(row(&unsent.id).is_none() && row(&ended.id).is_none(), "what never left goes once it can");
}

/// An earlier try that never left, whose order could not be removed: the quote
/// was then paid by another transaction.
#[test]
fn an_order_whose_quote_another_payment_paid_goes_at_the_next_read() {
    let (demo, swap) = start();
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    let store = swap.store(&demo);
    let mut unsent = tauri::async_runtime::block_on(store.list()).unwrap().remove(0);
    unsent.id = "ab".repeat(32);
    unsent.status = DexOrderStatus::AwaitingDeposit;
    tauri::async_runtime::block_on(store.save(&unsent)).unwrap();
    swap.assert_listed(&demo, "pending");
}

#[test]
fn an_order_the_provider_moved_on_keeps_its_status() {
    let (demo, swap) = start();
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    let store = swap.store(&demo);
    let mut order = tauri::async_runtime::block_on(store.list()).unwrap().remove(0);
    order.status = DexOrderStatus::Completed;
    tauri::async_runtime::block_on(store.save(&order)).unwrap();
    tauri::async_runtime::block_on(move_order(&store, &order.id, DexOrderStatus::AwaitingDeposit, DexOrderStatus::Pending)).unwrap();
    swap.assert_listed(&demo, "completed");
}

/// An earlier version saved the other chain's explorer on a completed swap,
/// and its button did nothing.
#[test]
fn a_saved_swap_with_a_page_the_app_refuses_gets_its_own_back() {
    let (demo, swap) = start();
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    let store = swap.store(&demo);
    let mut order = tauri::async_runtime::block_on(store.list()).unwrap().remove(0);
    let own = order.explorer_url.clone();
    order.explorer_url = Some("https://arbiscan.io/tx/0x01".into());
    tauri::async_runtime::block_on(store.save(&order)).unwrap();
    assert_eq!(tauri::async_runtime::block_on(store.list()).unwrap()[0].explorer_url, own);
}

/// Support learns that an order was not saved and why, and nothing of the swap.
#[test]
fn an_order_that_is_not_saved_is_in_the_log() {
    let (demo, swap) = start();
    dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    swap.broadcast(&demo).unwrap();
    let order = tauri::async_runtime::block_on(swap.store(&demo).list()).unwrap().remove(0);
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    // The vault has nothing of this wallet: no other test's order fails for that.
    let store = DexStore::new(session, dw_engine::WalletId([7; 32]));
    let failed = || crate::log_line::tests::kept(|| assert!(tauri::async_runtime::block_on(store.save(&order)).is_err()));
    let lines = failed();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("dex_order_save"), "{lines:?}");
    for of_the_swap in [&order.id, &order.deposit_address, &order.from_amount] {
        assert!(!lines[0].contains(of_the_swap.as_str()), "{lines:?}");
    }
    demo.ok("lock", json!({}));
    assert_eq!(failed(), [""; 0]);
}

/// Without a saved order nothing is sent, and the payment can be tried again.
#[test]
fn a_swap_whose_order_cannot_be_saved_is_not_sent() {
    let (demo, swap) = start();
    let handed = dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
    demo.state().dex.saves_fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let refused = swap.broadcast(&demo).unwrap_err();
    assert_eq!((&refused["code"], &refused["message"]), (&json!("storage"), &json!("The swap couldn't be saved, so nothing was sent.")));
    assert_eq!(handed.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(swap.orders(&demo).len(), 0);
    demo.state().dex.saves_fail.store(false, std::sync::atomic::Ordering::SeqCst);
    swap.broadcast(&demo).unwrap();
    swap.assert_listed(&demo, "pending");
}

#[test]
fn a_sell_order_follows_what_the_wallet_sees_of_its_deposit() {
    use DexOrderStatus::*;
    for (status, deposit, next) in [
        (AwaitingDeposit, SellDeposit::Seen, Some(Pending)),
        (Expired, SellDeposit::Seen, Some(Pending)),
        (Pending, SellDeposit::Dropped, Some(AwaitingDeposit)),
        (AwaitingDeposit, SellDeposit::Dropped, None),
        (AwaitingDeposit, SellDeposit::Unsettled, None),
        (Pending, SellDeposit::Unsettled, None),
        (Pending, SellDeposit::Seen, None),
    ] {
        assert_eq!(sell_status(status, deposit), next, "{status:?} {deposit:?}");
    }
}

#[test]
fn only_a_lock_or_a_block_shows_a_deposit_was_sent() {
    use TxStatusKind::*;
    let tx = |kind, confirmations, instant_locked| TxStatus {
        kind,
        confirmations,
        instant_locked,
        chain_locked: false,
        matures_in: None,
        dropped: None,
    };
    assert_eq!(deposit_seen(&tx(Unconfirmed, 0, true)), SellDeposit::Seen);
    assert_eq!(deposit_seen(&tx(Confirming, 1, false)), SellDeposit::Seen);
    assert_eq!(deposit_seen(&tx(Unconfirmed, 0, false)), SellDeposit::Unsettled);
    for removed in [Abandoned, Conflicted, NotAccepted] {
        assert_eq!(deposit_seen(&tx(removed, 0, false)), SellDeposit::Dropped, "{removed:?}");
    }
}

#[test]
fn a_swap_with_no_sign_of_its_deposit_ends_an_hour_after_its_quote() {
    let (demo, swap) = start();
    dw_engine::test_support::fail_broadcasts(&swap.network(&demo), true);
    assert_eq!(swap.broadcast(&demo).unwrap_err()["code"], "send.broadcast_unknown");
    let mut order = tauri::async_runtime::block_on(swap.store(&demo).list()).unwrap().remove(0);
    let ends = order.expires_at.unwrap() + 3_600;
    assert!(!sell_ended(&order, ends));
    assert!(sell_ended(&order, ends + 1));
    order.status = DexOrderStatus::Pending;
    assert!(!sell_ended(&order, ends + 1), "a deposit that was sent never ends it");
}

const CHILD: &str = "DW_SELL_ORDER_CHILD";
const QUITS: &str = "DW_SELL_ORDER_QUITS";
const REPORT: &str = "sell-order-child.json";

/// Run by [`interrupted`] in a process of its own. It quits once the network
/// took the deposit, or waits to be killed while the network has not answered.
#[test]
#[ignore = "the child process of the interrupted swap tests"]
fn swap_child() {
    let Some(root) = std::env::var_os(CHILD) else { return };
    let root = Path::new(&root);
    let demo = launch(tempfile::TempDir::new_in(root).unwrap());
    let swap = confirmed(&demo, DexProvider::Near);
    let report = || {
        let report = json!({ "wallet": swap.wallet, "txid": swap.txid });
        std::fs::write(root.join("tmp"), report.to_string()).unwrap();
        std::fs::rename(root.join("tmp"), root.join(REPORT)).unwrap();
    };
    if std::env::var_os(QUITS).is_some() {
        dw_engine::test_support::accept_broadcasts(&swap.network(&demo));
        swap.broadcast(&demo).unwrap();
        report();
        let _ = demo.quit().keep();
        return;
    }
    dw_engine::test_support::hang_broadcasts(&swap.network(&demo), false);
    let _sent = swap.broadcast_apart(&demo);
    report();
    loop {
        std::thread::park();
    }
}

/// The app after its last run sent a swap and then quit, or was killed.
fn interrupted(quits: bool) -> (Demo, Deposit) {
    let root = dw_testutil::private_tempdir();
    let log = std::fs::File::create(root.path().join("child.log")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["api::dex::sell_order_tests::swap_child", "--exact", "--ignored", "--test-threads=1"])
        .env(CHILD, root.path())
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    if quits {
        command.env(QUITS, "1");
    }
    let mut child = command.spawn().unwrap();
    let report = root.path().join(REPORT);
    let started = Instant::now();
    let ended = loop {
        let ended = child.try_wait().unwrap();
        if ended.is_some() || (!quits && report.exists()) || started.elapsed() > Duration::from_secs(180) {
            break ended;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if !quits {
        // SIGKILL on Unix: nothing is flushed, closed or saved.
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let done = report.exists() && if quits { ended.is_some_and(|s| s.success()) } else { ended.is_none() };
    assert!(done, "{ended:?}: {}", std::fs::read_to_string(root.path().join("child.log")).unwrap_or_default());
    let report: Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    let data = std::fs::read_dir(root.path()).unwrap().map(|e| e.unwrap().path()).find(|p| p.is_dir()).unwrap();
    let next = dw_testutil::private_tempdir();
    std::fs::rename(data.join("data"), next.path().join("data")).unwrap();
    let demo = launch(next);
    demo.ok("unlock", json!({ "passphrase": PASS }));
    let swap = Deposit {
        wallet: report["wallet"].as_str().unwrap().into(),
        draft: 0,
        prepared: 0,
        txid: report["txid"].as_str().unwrap().into(),
    };
    (demo, swap)
}

#[test]
fn a_swap_sent_just_before_the_app_quits_is_listed_at_the_next_start() {
    let (demo, swap) = interrupted(true);
    swap.assert_listed(&demo, "pending");
}

#[test]
fn a_swap_whose_app_is_killed_while_its_deposit_goes_out_is_listed_at_the_next_start() {
    let (demo, swap) = interrupted(false);
    swap.assert_listed(&demo, "awaitingDeposit");
}

/// A saved swap whose coin the app would not list stays in the list with its
/// status and addresses, and goes by its chain and contract.
#[test]
fn a_saved_swap_with_an_unlisted_coin_stays_visible() {
    let demo = launch(dw_testutil::private_tempdir());
    let deposit = confirmed(&demo, DexProvider::Near);
    let order: DexOrder = serde_json::from_value(json!({
        "id": "kept", "direction": "sell", "provider": "near",
        "assetId": "SOL.X-EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", "symbol": "a b", "chain": "SOL",
        "fromAmount": "1", "expectedToAmount": "2", "actualToAmount": null, "toAddress": DEST,
        "refundAddress": REFUND, "depositAddress": DEPOSIT, "depositMemo": null, "dashTxid": null,
        "outboundTxHash": null, "explorerUrl": null, "refundReason": null, "status": "swapping",
        "createdAt": now_secs(), "expiresAt": null, "updatedAt": now_secs(),
    }))
    .unwrap();
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let store = DexStore::new(session, deposit.wallet.parse().unwrap());
    tauri::async_runtime::block_on(store.save(&order)).unwrap();
    let listed = deposit.orders(&demo).into_iter().find(|o| o["id"] == "kept").unwrap();
    for (field, shown) in [
        ("symbol", "Solana EPjFWd…Dt1v"),
        ("status", "swapping"),
        ("depositAddress", DEPOSIT),
        ("refundAddress", REFUND),
    ] {
        assert_eq!(listed[field], shown, "{field}");
    }
    let saved = tauri::async_runtime::block_on(store.list()).unwrap();
    assert_eq!(saved.iter().find(|o| o.id == "kept").unwrap().symbol, "a b");
}
