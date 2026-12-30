use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use reqwest::Url;
use serde_json::json;

use super::*;
use crate::ipc_tests::{Demo, launched_on_mainnet};

const EMAIL: &str = "buyer@example.com";
/// A regtest address, for the demo session's network.
const REGTEST_ADDR: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const ORDER_ID: &str = "0b8f4a52-1c7e-4e0a-9c6e-3a1d0f5b7e20";
const MERCHANT: &str = "6f1c0a52-3d1b-4c1e-9a77-0c2f4f6d9e11-fixed";
const PAID_TXID: &str = "abababababababababababababababababababababababababababababababab";

struct Seen {
    line: String,
    headers: Vec<String>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        self.headers
            .iter()
            .find(|h| h.to_ascii_lowercase().starts_with(&prefix))
            .map(|h| h[prefix.len()..].trim())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

/// Serves `responses` in order, one connection each, and returns what it saw.
fn mock(responses: Vec<(u16, String)>) -> (Url, thread::JoinHandle<Vec<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = Vec::new();
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                headers.push(header.trim_end().to_owned());
            }
            let mut request_body = vec![0; length];
            reader.read_exact(&mut request_body).unwrap();
            let body = if let Some(extra) = body.strip_prefix(ECHO) {
                let asked: serde_json::Value = serde_json::from_slice(&request_body).unwrap();
                let mut fields: serde_json::Value = serde_json::from_str(if extra.is_empty() { "{}" } else { extra }).unwrap();
                fields["refundAddress"] = asked["refundAddress"].clone();
                order_json("unpaid", fields)
            } else {
                body
            };
            seen.push(Seen {
                line: line.trim_end().to_owned(),
                headers,
                body: String::from_utf8(request_body).unwrap(),
            });
            write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        seen
    });
    (url, server)
}

fn usd(cents: u32) -> Face<'static> {
    Face { cents, currency: "USD" }
}

/// The listing a purchase reads first, with `saving` basis points off $25.
fn listing(saving: i64) -> (u16, String) {
    ok(json!({
        "id": MERCHANT, "enabled": true, "denominationsType": "fixed", "denominations": ["10", "25"],
        "savingsByDenomination": { "10": saving, "25": saving }, "stock": { "10": 3, "25": 3 },
    })
    .to_string())
}

/// A mock answer: the created order, naming the refund address it was asked for.
const ECHO: &str = "ECHO";

fn mock_echo_refund() -> (Url, thread::JoinHandle<Vec<Seen>>) {
    mock(vec![listing(500), (200, ECHO.into())])
}

fn receive_address(demo: &Demo, wallet: WalletId) -> String {
    let state = demo.state();
    block(async {
        let (session, _) = state.session_and_epoch().await.unwrap();
        session.current_receive_address(wallet).await.unwrap().address
    })
}

fn uri() -> String {
    format!("dash:{REGTEST_ADDR}?amount=0.12345678")
}

fn order_json(status: &str, extra: serde_json::Value) -> String {
    let mut order = json!({
        "id": ORDER_ID,
        "status": status,
        "paymentCryptoAmount": "0.12345678",
        "paymentFiatAmount": "23.75",
        "paymentFiatCurrency": "USD",
        "savings": 500,
        "paymentUrls": { "DASH.DASH": uri() },
        "expiresAt": "2099-01-01T00:00:00Z",
    });
    order.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    order.to_string()
}

fn ok(body: String) -> (u16, String) {
    (200, body)
}

fn block<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// An unpaid $25 Core order placed at `created_at`.
fn stored_order(created_at: u64) -> StoredOrder {
    StoredOrder {
        view: CardsRelayOrder {
            id: ORDER_ID.into(),
            merchant_id: MERCHANT.into(),
            merchant_name: "Mock Number".into(),
            cents: 2500,
            currency: "USD".into(),
            payment_cents: Some(2375),
            discount_bps: Some(500),
            status: CardsRelayOrderStatus::Unpaid,
            reason: None,
            network: CardsRelayNetwork::Core,
            invoice: Some(GiftInvoice::parse(&uri(), dashcore::Network::Regtest).unwrap()),
            txid: None,
            payment_unknown: false,
            refund_address: None,
            country: None,
            created_at,
            expires_at: created_at + 1800,
        },
        email: EMAIL.into(),
        limit_cents: Some(2500),
        logo: None,
    }
}

/// A wallet with CardsRelay on for its network and signed in with a live
/// access token. With `order`, it also holds one unpaid order whose quote
/// is open.
fn wallet(base: Url, order: bool) -> (Demo, WalletId, [u8; 32]) {
    wallet_with(base, order, now())
}

fn wallet_with(base: Url, order: bool, created_at: u64) -> (Demo, WalletId, [u8; 32]) {
    let demo = Demo::new();
    demo.open();
    wallet_in(demo, base, order, created_at)
}

/// [`wallet`] on the network `demo` has open.
fn wallet_in(demo: Demo, base: Url, order: bool, created_at: u64) -> (Demo, WalletId, [u8; 32]) {
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
    let state = demo.state();
    assert!(state.gift_cards.cardsrelay_test.set(CardsRelay::at(base)).is_ok());
    let key = cardsrelay_invoice_key(ORDER_ID);
    block(async {
        let (session, _) = state.session_and_epoch().await.unwrap();
        let mut ui = settings::read(&state.data_root);
        ui.cardsrelay_gift_cards_networks.push(session.network().dir_name());
        settings::write(&state.data_root, &ui).unwrap();
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let pair = TokenPair {
            access_token: Zeroizing::new("access".into()),
            refresh_token: Zeroizing::new("refresh".into()),
        };
        context.save_tokens(EMAIL, &pair).await.unwrap();
        if order {
            let stored = stored_order(created_at);
            context.save_order(&stored).await.unwrap();
        }
    });
    if order {
        state.gift_cards.start_quote_for(key, 1740);
    }
    (demo, wallet, key)
}

fn expire_access(demo: &Demo, wallet: WalletId) {
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut saved = context.signed_in_session().await.unwrap();
        saved.access = None;
        context.write_session(Some(&saved)).await.unwrap();
    });
}

fn stored_refresh(demo: &Demo, wallet: WalletId) -> Option<String> {
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        context.read_session().await.unwrap().map(|s| s.refresh.to_string())
    })
}

fn record_payment(demo: &Demo, key: [u8; 32]) {
    let (session, _) = block(demo.state().session_and_epoch()).unwrap();
    dw_engine::test_support::bind_invoice_payment(&session, key, PAID_TXID);
}

#[test]
fn a_purchase_names_the_refund_address_and_keeps_the_order() {
    let (base, server) = mock_echo_refund();
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let receive = receive_address(&demo, wallet);
    let logo = "https://assets.cardsrelay.com/brand-images/mock.png";
    block(state.gift_cards.cardsrelay_logos.merge_sources([(MERCHANT.to_owned(), Url::parse(logo).unwrap())].into()));
    let order = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock Number".into(), usd(2500), 500, CardsRelayNetwork::Core))
        .unwrap();
    let kept = block(async { CardsRelayContext::open_wallet(&state, wallet).await.unwrap().stored_order(ORDER_ID).await }).unwrap();
    assert_eq!(kept.logo.as_deref(), Some(logo), "its payment shows it after a restart");
    assert_eq!(order.id, ORDER_ID);
    assert_eq!(order.payment_cents, Some(2375));
    assert_eq!(order.discount_bps, Some(500));
    assert_eq!(order.refund_address.as_deref(), Some(receive.as_str()));
    assert!(order.expires_at > order.created_at + 1700, "the 30-minute window, less a minute");
    let seen = server.join().unwrap();
    assert_eq!(seen[0].line, format!("GET /merchants/{MERCHANT} HTTP/1.1"));
    assert_eq!(seen[1].line, "POST /gift-cards HTTP/1.1");
    assert_eq!(seen[1].header("x-client-id"), Some("dcg_desktop"));
    assert_eq!(seen[1].header("authorization"), Some("Bearer access"));
    assert_eq!(seen[1].header("idempotency-key").map(str::len), Some(32));
    let body = seen[1].json();
    assert_eq!(body["merchantId"], MERCHANT);
    assert_eq!(body["fiatAmount"], "25.00");
    assert_eq!(body["fiatCurrency"], "USD");
    assert_eq!(body["cryptoCurrency"], "DASH");
    assert_eq!(body["refundAddress"], receive.as_str());
    let listed = block(cardsrelay_orders(&state, &wallet.to_string())).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].invoice.is_some(), "the quote is open");
}

#[test]
fn a_purchase_retries_a_lost_answer_with_the_same_key() {
    let (base, server) = mock(vec![
        listing(500),
        (503, json!({ "code": "SERVICE_UNAVAILABLE" }).to_string()),
        (409, json!({ "code": "REQUEST_IN_PROGRESS", "retryAfter": 1 }).to_string()),
        (200, format!("{ECHO}{}", json!({ "paymentFiatAmount": "9.50" }))),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(1000), 500, CardsRelayNetwork::Core)).unwrap();
    let seen = server.join().unwrap();
    let keys: Vec<_> = seen[1..].iter().map(|s| s.header("idempotency-key").unwrap().to_owned()).collect();
    assert_eq!(keys.len(), 3);
    assert!(keys.iter().all(|k| *k == keys[0]), "{keys:?}");
}

#[test]
fn a_purchase_refuses_an_order_that_is_not_what_was_asked() {
    let (base, _server) = mock(vec![
        listing(500),
        ok(order_json("unpaid", json!({ "refundAddress": REGTEST_ADDR, "paymentFiatAmount": "9.50" }))),
        listing(500),
        ok(order_json("unpaid", json!({ "paymentFiatAmount": "9.50" }))),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    for case in ["another refund address", "no refund address"] {
        let err = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(1000), 500, CardsRelayNetwork::Core))
            .err()
            .unwrap();
        assert!(err.message.contains("differs"), "{case}: {}", err.message);
    }
    assert!(block(cardsrelay_orders(&state, &wallet.to_string())).unwrap().is_empty());
}

#[test]
fn a_refresh_stores_the_rotated_token_before_using_it() {
    let (base, server) = mock(vec![
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
        ok(order_json("unpaid", json!({}))),
        ok(order_json("unpaid", json!({}))),
    ]);
    let (demo, wallet, _) = wallet(base, true);
    expire_access(&demo, wallet);
    let state = demo.state();
    block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert_eq!(stored_refresh(&demo, wallet).as_deref(), Some("refresh-2"));
    block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen[0].line, "POST /refresh-token HTTP/1.1");
    assert_eq!(seen[0].json()["refreshToken"], "refresh");
    assert_eq!(seen[1].header("authorization"), Some("Bearer access-2"));
    assert_eq!(seen[2].header("authorization"), Some("Bearer access-2"), "the new access token is reused");
}

#[test]
fn a_lost_refresh_is_retried_once_with_the_same_token() {
    let (base, server) = mock(vec![
        (503, json!({ "code": "SERVICE_UNAVAILABLE" }).to_string()),
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    expire_access(&demo, wallet);
    let state = demo.state();
    let account = block(cardsrelay_account(&state, &wallet.to_string())).unwrap();
    assert!(matches!(account, CardsRelayAccount::SignedIn { .. }));
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|s| s.json()["refreshToken"] == "refresh"));
}

#[test]
fn an_outage_keeps_the_session_and_a_refusal_ends_it() {
    let (base, server) = mock(vec![
        (503, json!({ "code": "SERVICE_UNAVAILABLE" }).to_string()),
        (503, json!({ "code": "SERVICE_UNAVAILABLE" }).to_string()),
        (401, json!({ "code": "AUTH_INVALID" }).to_string()),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    expire_access(&demo, wallet);
    let state = demo.state();
    let account = block(cardsrelay_account(&state, &wallet.to_string())).unwrap();
    assert!(matches!(account, CardsRelayAccount::CanSignIn { .. }));
    assert_eq!(stored_refresh(&demo, wallet).as_deref(), Some("refresh"));
    let account = block(cardsrelay_account(&state, &wallet.to_string())).unwrap();
    assert!(matches!(account, CardsRelayAccount::SignedOut));
    assert_eq!(stored_refresh(&demo, wallet), None);
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn a_refused_access_token_is_renewed_once() {
    let (base, server) = mock(vec![
        (401, json!({ "code": "AUTH_INVALID" }).to_string()),
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
        ok(order_json("paid", json!({}))),
    ]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let details = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(matches!(details.order.status, CardsRelayOrderStatus::Paid));
    let seen = server.join().unwrap();
    assert_eq!(seen[2].header("authorization"), Some("Bearer access-2"));
}

#[test]
fn a_prepare_rereads_the_order_and_refuses_unless_it_awaits_that_payment() {
    let other = format!("dash:{REGTEST_ADDR}?amount=0.2");
    let (base, server) = mock(vec![
        ok(order_json("unpaid", json!({}))),
        ok(order_json("paid", json!({}))),
        ok(order_json("unpaid", json!({ "paymentUrls": { "DASH.DASH": other } }))),
    ]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let prepare = || {
        let draft = block(cardsrelay_draft(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
        block(super::super::check_before_prepare(&state, draft))
    };
    let (address, duffs, _) = prepare().unwrap().expect("a CardsRelay draft is checked");
    assert_eq!((address.as_str(), duffs), (REGTEST_ADDR, 12_345_678));
    let paid = prepare().unwrap_err();
    assert!(paid.message.contains("no longer awaiting"), "{}", paid.message);
    let changed = prepare().unwrap_err();
    assert!(changed.message.contains("invoice changed"), "{}", changed.message);
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn a_paid_order_stays_until_cardsrelay_owes_nothing() {
    let (base, server) = mock(vec![
        ok(order_json("rejected", json!({ "reason": "QUOTE_EXPIRED" }))),
        ok(order_json("rejected", json!({ "reason": "REFUND_PENDING" }))),
        ok(order_json("fulfilled", json!({ "partialRefund": { "cardsRefunded": 1, "status": "REFUND_PENDING" } }))),
        ok(order_json("paid", json!({}))),
        ok(order_json("rejected", json!({ "reason": "REFUNDED" }))),
    ]);
    let (demo, wallet, key) = wallet(base, true);
    record_payment(&demo, key);
    let state = demo.state();
    let delete = || block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into()));
    for case in ["expired, may be paid late", "refund due", "partial refund due", "card being issued"] {
        let err = delete().unwrap_err();
        assert!(err.message.contains("payment was recorded"), "{case}: {}", err.message);
    }
    delete().unwrap();
    assert!(block(cardsrelay_orders(&state, &wallet.to_string())).unwrap().is_empty());
    assert_eq!(server.join().unwrap().len(), 5);
}

#[test]
fn an_unpaid_order_is_deleted_once_cardsrelay_reads_it_unpaid() {
    let (base, server) = mock(vec![ok(order_json("unpaid", json!({})))]);
    let (demo, unpaid, _) = wallet(base, true);
    block(cardsrelay_delete_order(&demo.state(), &unpaid.to_string(), ORDER_ID.into())).unwrap();
    assert_eq!(server.join().unwrap().len(), 1);
    for live in [
        order_json("paid", json!({})),
        order_json("fulfilled", json!({ "partialRefund": { "cardsRefunded": 1, "status": "REFUND_PENDING" } })),
        order_json("rejected", json!({ "reason": "UNDERPAID" })),
        order_json("rejected", json!({ "reason": "REFUND_PENDING" })),
        order_json("rejected", json!({ "reason": "MANUAL_REVIEW" })),
    ] {
        let (base, server) = mock(vec![ok(live.clone()), ok(live.clone())]);
        let (demo, wallet, _) = wallet(base, true);
        let state = demo.state();
        let delete = || block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into()));
        assert!(delete().unwrap_err().message.contains("updated this order"), "{live}");
        let err = delete().unwrap_err();
        assert!(err.message.contains("received a payment"), "{live}: {}", err.message);
        assert_eq!(server.join().unwrap().len(), 2, "{live}");
    }
}

#[test]
fn an_order_in_a_status_the_wallet_does_not_know_stays() {
    let (base, server) = mock(vec![ok(order_json("on_hold", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let err = block(cardsrelay_delete_order(&demo.state(), &wallet.to_string(), ORDER_ID.into())).unwrap_err();
    assert!(err.message.contains("doesn't know"), "{}", err.message);
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn an_order_cardsrelay_cannot_read_stays() {
    let (base, server) = mock(vec![(503, "{}".into())]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    assert!(block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into())).is_err());
    assert_eq!(block(cardsrelay_orders(&state, &wallet.to_string())).unwrap().len(), 1);
    server.join().unwrap();
}

#[test]
fn details_show_cards_and_refunds_cleaned() {
    let refund_txid = "3F2A".repeat(16);
    let (base, server) = mock(vec![ok(order_json(
        "fulfilled",
        json!({
            "cards": [
                { "redeemType": "barcode", "number": "TEST-6A3A\u{7}", "pin": "4821",
                  "barcodeValue": "1234567890123456", "barcodeFormat": "CODE128",
                  "barcodeUrl": "https://example.com/sample.png" },
                { "redeemType": "url", "number": "TEST-0C51", "redeemUrl": "https://redeem.example.com/c/1",
                  "redeemUrlChallenge": "9034", "barcodeFormat": "qr" },
                { "redeemType": "number", "number": "x", "barcodeValue": "abc", "barcodeFormat": "aztec",
                  "redeemUrl": "http://insecure.example.com/" },
            ],
            "partialRefund": { "cardsRefunded": 1, "status": "REFUNDED", "txId": refund_txid,
                               "cryptoAmount": "0.1499", "address": REGTEST_ADDR, "sentAt": "2026-12-05T10:00:00Z" },
        }),
    ))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let details = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(details.finished);
    assert!(!details.invoice_verifiable, "a fulfilled order awaits no payment");
    let [barcode, url, other] = details.cards.as_slice() else { panic!("three cards") };
    let control = card_view(
        &serde_json::from_value(json!({ "barcodeValue": "AB\t1", "barcodeFormat": "code128" })).unwrap(),
    );
    assert_eq!(barcode.number.as_deref(), Some("TEST-6A3A"));
    assert_eq!(barcode.barcode_format.as_deref(), Some("code128"));
    assert_eq!(barcode.barcode_value.as_deref(), Some("1234567890123456"));
    assert_eq!(url.redeem_host.as_deref(), Some("redeem.example.com"));
    assert_eq!(url.redeem_challenge.as_deref(), Some("9034"));
    assert_eq!(url.barcode_format, None, "no value, nothing to draw");
    assert_eq!(other.barcode_format, None, "an unknown format shows as text");
    assert_eq!(control.barcode_value.as_deref(), Some("AB1"));
    assert_eq!(control.barcode_format, None, "a value the wallet cleaned is not drawn");
    assert_eq!(other.redeem_host, None, "only an HTTPS page opens");
    let only_a_link = card_view(&serde_json::from_value(json!({ "number": "https://redeem.example.com/c/2" })).unwrap());
    assert_eq!(only_a_link.redeem_host.as_deref(), Some("redeem.example.com"), "a card that is a link opens");
    let partial = details.partial_refund.unwrap();
    assert!(partial.sent);
    assert_eq!(partial.cards, Some(1));
    assert_eq!(partial.duffs, Some(14_990_000));
    assert_eq!(partial.txid.as_deref(), Some("3f2a".repeat(16).as_str()));
    server.join().unwrap();
}

#[test]
fn a_late_paid_order_reaches_the_list() {
    let (base, server) = mock(vec![ok(order_json("paid", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    let orders = block(cardsrelay_orders(&state, &wallet.to_string())).unwrap();
    assert!(matches!(orders[0].status, CardsRelayOrderStatus::Paid));
    server.join().unwrap();
}

#[test]
fn only_a_cardsrelay_draft_key_reaches_the_cardsrelay_check() {
    let (base, _server) = mock(Vec::new());
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let (session, epoch) = block(state.session_and_epoch()).unwrap();
    let untagged = cardsrelay_invoice_key("not-a-cardsrelay-draft");
    let draft = state
        .sends
        .insert_send_draft(epoch, session.new_tx_draft(wallet).unwrap(), Some(untagged))
        .unwrap();
    let err = block(super::super::check_before_prepare(&state, draft)).unwrap_err();
    assert!(!err.message.contains("CardsRelay"), "reached the CardsRelay check: {}", err.message);
    state.gift_cards.mark_cardsrelay_key(untagged, |_| false);
    let err = block(super::super::check_before_prepare(&state, draft)).unwrap_err();
    assert!(err.message.contains("CardsRelay"), "skipped the CardsRelay check: {}", err.message);
}

#[test]
fn cardsrelay_is_off_until_turned_on_for_the_network() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let state = demo.state();
    let (session, _) = block(state.session_and_epoch()).unwrap();
    let err = check_cardsrelay_enabled(&state, &session).unwrap_err();
    assert!(err.message.contains("mainnet and testnet only"), "{}", err.message);
    assert_eq!(base_url(&DashNetwork::Testnet), Some(cardsrelay::STAGING));
    assert_eq!(base_url(&DashNetwork::Mainnet), Some(cardsrelay::PRODUCTION));
    assert!(settings::UiSettings::default().cardsrelay_gift_cards_networks == vec!["testnet".to_owned()]);
}

#[test]
fn merchant_amounts_skip_sold_out_values_and_never_overstate_the_saving() {
    let fixed: cardsrelay::MerchantDetails = serde_json::from_value(json!({
        "id": MERCHANT, "enabled": true, "denominationsType": "fixed",
        "denominations": ["10", "25", "50", "100", "5000"],
        "savingsPercentage": 450,
        "savingsByDenomination": { "10": 500, "25": 520, "100": 450, "5000": 100 },
        "stock": { "10": 3, "25": 2, "50": 0, "100": 3, "5000": 3 },
    }))
    .unwrap();
    let m = merchant_of(&fixed, "Mock Number".into());
    assert_eq!(m.values, vec![1000, 2500, 10000]);
    assert_eq!(m.discount_bps, 450);
    assert_eq!(savings(&m), vec![(1000, 1000, 500), (2500, 2500, 520), (10000, 10000, 450)]);
    assert!(!m.range);
    let range: cardsrelay::MerchantDetails = serde_json::from_value(json!({
        "id": "x-range", "enabled": true, "denominationsType": "range",
        "denominations": ["5", "200"],
        "savingsByRange": [{ "min": "5", "max": "52.5", "bps": 500 }, { "min": "52.5", "max": "200", "bps": -150 }],
    }))
    .unwrap();
    let m = merchant_of(&range, "Mock Url".into());
    assert_eq!((m.min, m.max), (Some(500), Some(20000)));
    assert_eq!(savings(&m), vec![(500, 5249, 500), (5250, 20000, -150)], "an edge two bands share takes the lower saving");
    assert!(m.values.is_empty());
}

fn savings(m: &CardsRelayMerchant) -> Vec<(u32, u32, i32)> {
    m.savings.iter().map(|s| (s.min, s.max, s.discount_bps)).collect()
}

/// AirlineGift as CardsRelay's production server listed it on 2026-12-23.
#[test]
fn each_amount_of_a_range_has_its_own_saving() {
    let details = |bands: serde_json::Value| -> cardsrelay::MerchantDetails {
        serde_json::from_value(json!({
            "id": "x-range", "enabled": true, "denominationsType": "range", "savingsPercentage": -150,
            "denominations": ["20", "2500"], "savingsByRange": bands,
        }))
        .unwrap()
    };
    let airline = details(json!([
        { "min": "20", "max": "640", "bps": -150 }, { "min": "640", "max": "1260", "bps": 160 },
        { "min": "1260", "max": "1880", "bps": 160 }, { "min": "1880", "max": "2500", "bps": -150 },
    ]));
    let m = merchant_of(&airline, "AirlineGift".into());
    assert_eq!(savings(&m), vec![(2000, 64_000, -150), (64_001, 187_999, 160), (188_000, 250_000, -150)]);
    let beyond = merchant_of(
        &details(json!([{ "min": "20", "max": "2500", "bps": 160 }, { "min": "3000", "max": "4000", "bps": -900 }])),
        "Beyond".into(),
    );
    assert_eq!(savings(&beyond), vec![(2000, 250_000, 160)], "a band outside the card's range changes nothing in it");
    assert_eq!(beyond.discount_bps, 160);
    let gap = details(json!([{ "min": "100", "max": "200", "bps": 300 }, { "min": "300", "max": "oops", "bps": 100 }]));
    assert_eq!(
        savings(&merchant_of(&gap, "Gap".into())),
        vec![(2000, 9999, 100), (10_000, 20_000, 300), (20_001, 250_000, 100)],
        "an amount no band names takes the lowest saving"
    );
    assert_eq!(savings(&merchant_of(&details(json!(null)), "None".into())), vec![(2000, 250_000, -150)]);
    let numbers = details(json!([{ "min": 20, "max": 2500, "bps": 200 }]));
    assert_eq!(savings(&merchant_of(&numbers, "Numbers".into())), vec![(2000, 250_000, 200)]);
}

#[test]
fn a_refused_token_after_a_refresh_renews_with_the_rotated_token() {
    let (base, server) = mock(vec![
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
        (401, json!({ "code": "AUTH_INVALID" }).to_string()),
        ok(json!({ "accessToken": "access-3", "refreshToken": "refresh-3" }).to_string()),
        ok(order_json("paid", json!({}))),
    ]);
    let (demo, wallet, _) = wallet(base, true);
    expire_access(&demo, wallet);
    let state = demo.state();
    block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen[0].json()["refreshToken"], "refresh");
    assert_eq!(seen[2].json()["refreshToken"], "refresh-2", "the spent token is never presented again");
    assert_eq!(seen[3].header("authorization"), Some("Bearer access-3"));
    assert_eq!(stored_refresh(&demo, wallet).as_deref(), Some("refresh-3"));
}

#[test]
fn an_unreadable_refresh_answer_is_retried_once() {
    let (base, server) = mock(vec![
        ok("not json".into()),
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    expire_access(&demo, wallet);
    let account = block(cardsrelay_account(&demo.state(), &wallet.to_string())).unwrap();
    assert!(matches!(account, CardsRelayAccount::SignedIn { .. }));
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn an_expired_order_cardsrelay_still_reads_so_a_week_on_can_be_deleted() {
    let (base, server) = mock(vec![ok(order_json("rejected", json!({ "reason": "QUOTE_EXPIRED" })))]);
    let (demo, wallet, key) = wallet_with(base, true, now() - SETTLED_SECS - 60);
    record_payment(&demo, key);
    block(cardsrelay_delete_order(&demo.state(), &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert_eq!(server.join().unwrap().len(), 1);
    for reason in ["REFUND_PENDING", "UNDERPAID", "MANUAL_REVIEW"] {
        let old: OrderResponse = serde_json::from_str(&order_json("rejected", json!({ "reason": reason }))).unwrap();
        assert!(!old.finished(1), "{reason} keeps the order however old");
    }
}

#[test]
fn another_accounts_order_says_whose_it_is() {
    let (base, server) = mock(Vec::new());
    let (demo, wallet, key) = wallet(base, true);
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let pair = TokenPair {
            access_token: Zeroizing::new("other".into()),
            refresh_token: Zeroizing::new("other".into()),
        };
        context.save_tokens("other@example.com", &pair).await.unwrap();
    });
    let err = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).err().unwrap();
    assert!(err.message.contains(EMAIL), "{}", err.message);
    record_payment(&demo, key);
    let err = block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into())).err().unwrap();
    assert!(err.message.contains(EMAIL), "a paid order names its account: {}", err.message);
    assert!(server.join().unwrap().is_empty(), "nothing is asked as the wrong account");
}

#[test]
fn a_range_above_the_card_limit_is_capped_not_dropped() {
    let range: cardsrelay::MerchantDetails = serde_json::from_value(json!({
        "id": "x-range", "enabled": true, "denominationsType": "range",
        "denominations": ["5", "5000"], "savingsByRange": null, "stock": null,
    }))
    .unwrap();
    let m = merchant_of(&range, "Big".into());
    assert_eq!((m.min, m.max), (Some(500), Some(cardsrelay::MAX_CENTS)));
}

#[test]
fn an_overlong_card_value_is_left_out_not_cut() {
    let long = "9".repeat(MAX_TEXT + 1);
    assert_eq!(clean_text(Some(&long)), None);
    assert_eq!(clean_text(Some(" 1234 ")).as_deref(), Some("1234"));
}

#[test]
fn an_unreadable_catalogue_entry_is_skipped() {
    let catalog = json!([
        { "id": "a-fixed", "name": "Good", "enabled": true, "currency": "USD", "savingsPercentage": 70 },
        { "id": 7, "name": "Bad" },
        { "id": "c-fixed", "name": null, "enabled": null, "savingsPercentage": 70 },
        { "id": "d-fixed", "name": "N".repeat(MAX_TEXT + 1), "enabled": true, "currency": "USD" },
    ]);
    let (base, server) = mock(vec![ok(catalog.to_string())]);
    let (demo, _wallet, _) = wallet(base, false);
    let merchants = block(cardsrelay_merchants(&demo.state(), "US")).unwrap();
    assert_eq!(merchants.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["a-fixed"]);
    server.join().unwrap();
}

#[test]
fn a_listing_says_where_it_works_and_its_order_keeps_it() {
    let entry = |id: &str, countries: serde_json::Value| {
        json!({ "id": id, "name": id, "enabled": true, "currency": "USD", "countries": countries })
    };
    let catalog = json!([
        entry(MERCHANT, json!(["global"])),
        entry("us-fixed", json!(["US", "us"])),
        entry("two-fixed", json!(["ES", "PT", "nowhere"])),
        entry("unsaid-fixed", json!(null)),
        entry("odd-fixed", json!("US")),
    ]);
    let (base, server) = mock(vec![
        ok(catalog.to_string()),
        listing(500),
        (200, format!("{ECHO}{}", json!({ "paymentFiatAmount": "9.50" }))),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let merchants = block(cardsrelay_merchants(&state, "US")).unwrap();
    let countries: Vec<Vec<String>> = merchants.into_iter().map(|m| m.countries).collect();
    assert_eq!(countries, vec![vec!["GLOBAL"], vec!["US"], vec!["ES", "PT"], vec![], vec![]]);
    let here = block(state.session_and_epoch()).unwrap().0.network().clone();
    assert_eq!(country_of(&state, &here, "us-fixed").as_deref(), Some("US"));
    assert_eq!(country_of(&state, &here, "two-fixed"), None, "no single country to name");
    assert_eq!(country_of(&state, &DashNetwork::Mainnet, "us-fixed"), None, "another network's catalogue says nothing here");
    let order = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(1000), 500, CardsRelayNetwork::Core)).unwrap();
    assert_eq!(order.country.as_deref(), Some("GLOBAL"));
    server.join().unwrap();
}

#[test]
fn a_merchants_details_carry_the_catalogues_terms_and_instructions() {
    let catalog = json!([{
        "id": MERCHANT, "name": "Mock", "enabled": true, "currency": "USD", "countries": ["US"],
        "terms": "No refunds. See www.example.com/terms.", "redeemInstructionsUrl": "https://example.com/redeem",
    }]);
    let (base, server) = mock(vec![listing(500), ok(catalog.to_string()), listing(500)]);
    let (demo, _wallet, _) = wallet(base, false);
    let state = demo.state();
    let read = || block(cardsrelay_merchant(&state, MERCHANT.into(), "Mock".into())).unwrap();
    let before = read();
    assert_eq!((before.terms, before.instructions), (None, None), "no catalogue read yet");
    block(cardsrelay_merchants(&state, "US")).unwrap();
    let after = read();
    assert_eq!(after.values, vec![1000, 2500]);
    assert_eq!(after.countries, vec!["US"]);
    assert_eq!(after.terms.as_deref(), Some("No refunds. See www.example.com/terms."));
    assert_eq!(after.instructions.as_deref(), Some("https://example.com/redeem"));
    assert_eq!(after.links, ["https://example.com/redeem", "www.example.com/terms"]);
    assert!(after.links.iter().all(|link| state.gift_cards.links.page(link).is_some()));
    server.join().unwrap();
}

#[test]
fn a_purchase_needs_cardsrelay_to_say_usd() {
    let (base, _server) = mock(vec![listing(500), (200, format!("{ECHO}{}", json!({ "paymentFiatCurrency": null, "paymentFiatAmount": "9.50" })))]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let err = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(1000), 500, CardsRelayNetwork::Core))
        .err()
        .unwrap();
    assert!(err.message.contains("differs"), "{}", err.message);
}

#[test]
fn a_quote_already_at_its_margin_is_not_payable() {
    let soon = time::OffsetDateTime::now_utc() + time::Duration::seconds(10);
    let at = soon.format(&time::format_description::well_known::Rfc3339).unwrap();
    let (base, _server) = mock(vec![listing(500), (200, format!("{ECHO}{}", json!({ "expiresAt": at, "paymentFiatAmount": "9.50" })))]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let order = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(1000), 500, CardsRelayNetwork::Core)).unwrap();
    assert_eq!(order.expires_at, order.created_at, "no time left after the margin");
    let err = block(cardsrelay_draft(&state, &wallet.to_string(), order.id.clone())).err().unwrap();
    assert!(err.message.contains("expired"), "{}", err.message);
}

#[test]
fn a_refresh_answer_with_a_blank_token_is_retried_once() {
    let (base, server) = mock(vec![
        ok(json!({ "accessToken": "", "refreshToken": "refresh-2" }).to_string()),
        ok(json!({ "accessToken": "access-2", "refreshToken": "refresh-2" }).to_string()),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    expire_access(&demo, wallet);
    let account = block(cardsrelay_account(&demo.state(), &wallet.to_string())).unwrap();
    assert!(matches!(account, CardsRelayAccount::SignedIn { .. }));
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn an_order_cardsrelay_saw_paid_from_elsewhere_stays_until_it_is_finished() {
    let (base, server) = mock(vec![
        ok(order_json("paid", json!({}))),
        ok(order_json("paid", json!({}))),
        ok(order_json("fulfilled", json!({}))),
        ok(order_json("fulfilled", json!({}))),
    ]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    let delete = || block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into()));
    let err = delete().unwrap_err();
    assert!(err.message.contains("received a payment"), "{}", err.message);
    let err = delete().unwrap_err();
    assert!(err.message.contains("updated this order"), "a card not yet seen: {}", err.message);
    delete().unwrap();
    assert_eq!(server.join().unwrap().len(), 4);
}

#[test]
fn a_delete_shows_cardsrelay_s_new_read_first() {
    let (base, server) = mock(vec![ok(order_json("fulfilled", json!({}))), ok(order_json("fulfilled", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let delete = || block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into()));
    let err = delete().unwrap_err();
    assert!(err.message.contains("updated this order"), "{}", err.message);
    let orders = block(cardsrelay_orders(&state, &wallet.to_string())).unwrap();
    assert!(matches!(orders[0].status, CardsRelayOrderStatus::Fulfilled), "the list shows the card");
    delete().unwrap();
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn an_expired_order_goes_only_after_a_late_payment_could_arrive() {
    for (reason, age, deletes) in [
        ("QUOTE_EXPIRED", 0, false),
        ("QUOTE_EXPIRED", LATE_PAYMENT_SECS + 60, false),
        ("QUOTE_EXPIRED", QUOTE_SECS + LATE_PAYMENT_SECS + 60, true),
        ("CANCELLED", 0, true),
    ] {
        let live = order_json("rejected", json!({ "reason": reason }));
        let (base, server) = mock(vec![ok(live.clone()), ok(live)]);
        let (demo, wallet, _) = wallet_with(base, true, now() - age);
        let state = demo.state();
        let delete = || block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into()));
        assert!(delete().unwrap_err().message.contains("updated this order"), "{reason}: the new read is shown first");
        match delete() {
            Ok(()) => assert!(deletes, "{reason} at {age}s"),
            Err(err) => {
                assert!(!deletes, "{reason} at {age}s: {}", err.message);
                assert!(err.message.contains("late payment"), "{}", err.message);
            }
        }
        assert_eq!(server.join().unwrap().len(), 2);
    }
}

#[test]
fn a_changed_refund_address_is_not_paid() {
    let network = dashcore::Network::Regtest;
    let invoice = GiftInvoice::parse(&uri(), network).unwrap();
    let read = |refund: Option<&str>| -> OrderResponse {
        serde_json::from_str(&order_json("unpaid", json!({ "refundAddress": refund }))).unwrap()
    };
    let mut stored = stored_order(now());
    stored.view.refund_address = Some(REGTEST_ADDR.into());
    assert!(read(Some(REGTEST_ADDR)).verify_quote(&stored, &invoice, network).is_ok());
    assert!(read(None).verify_quote(&stored, &invoice, network).is_ok());
    let err = read(Some("yOther")).verify_quote(&stored, &invoice, network).unwrap_err();
    assert!(err.message.contains("refund address"), "{}", err.message);
}

#[test]
fn an_invoice_cardsrelay_adds_later_is_kept_while_the_quote_is_open() {
    let (base, server) = mock(vec![ok(order_json("unpaid", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut stored = context.stored_order(ORDER_ID).await.unwrap();
        stored.view.invoice = None;
        context.save_order(&stored).await.unwrap();
    });
    let details = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(details.invoice_verifiable);
    assert_eq!(details.order.invoice.as_ref().map(GiftInvoice::duffs), Some(12_345_678));
    block(cardsrelay_draft(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    server.join().unwrap();
}

/// An order may cost what the user was shown and no more, even when that is
/// below the card's value; a dearer one is not kept, so nothing can pay it.
#[test]
fn a_purchase_dearer_than_the_price_shown_is_refused_and_not_kept() {
    for (saving, price, kept) in [
        (500, "23.75", true),
        (500, "23.76", false),
        (500, "25.00", false),
        (500, "250.00", false),
        (500, "1,250.00", false),
        (500, "-1", false),
        (500, "-inf", false),
        (500, "NaN", false),
        (500, "", true),
        (-150, "25.38", true),
        (-150, "25.39", false),
    ] {
        let (base, server) = mock(vec![listing(saving), (200, format!("{ECHO}{}", json!({ "paymentFiatAmount": price })))]);
        let (demo, wallet, _) = wallet(base, false);
        let state = demo.state();
        let bought = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(2500), saving as i32, CardsRelayNetwork::Core));
        match bought {
            Ok(order) => assert!(kept && order.invoice.is_some(), "{saving} {price}"),
            Err(e) => assert!(!kept && e.message == CARD_PRICE_CHANGED, "{saving} {price}: {}", e.message),
        }
        assert_eq!(block(cardsrelay_orders(&state, &wallet.to_string())).unwrap().len(), usize::from(kept));
        server.join().unwrap();
    }
}

/// An order that leaves its price out must confirm the saving shown.
#[test]
fn an_order_without_a_price_is_kept_only_with_the_saving_shown() {
    for (price, saving, kept) in [
        (json!(null), json!(500), true),
        (json!(" "), json!(600), true),
        (json!(null), json!(499), false),
        (json!(""), json!(null), false),
    ] {
        let order = json!({ "paymentFiatAmount": price, "savings": saving });
        let (base, server) = mock(vec![listing(500), (200, format!("{ECHO}{order}"))]);
        let (demo, wallet, _) = wallet(base, false);
        let state = demo.state();
        let bought = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(2500), 500, CardsRelayNetwork::Core));
        assert_eq!(bought.err().map(|e| e.message), (!kept).then(|| CARD_PRICE_CHANGED.to_owned()), "{order}");
        assert_eq!(block(cardsrelay_orders(&state, &wallet.to_string())).unwrap().len(), usize::from(kept), "{order}");
        server.join().unwrap();
    }
}

/// An amount CardsRelay stopped selling is said so, not called a new price,
/// and no order is asked for.
#[test]
fn an_amount_no_longer_sold_is_not_called_a_new_price() {
    let (base, server) = mock(vec![listing(500)]);
    let (demo, wallet, _) = wallet(base, false);
    let state = demo.state();
    let bought = block(cardsrelay_purchase(&state, &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(3000), 600, CardsRelayNetwork::Core));
    assert_eq!(bought.err().unwrap().message, NOT_OFFERED);
    assert_eq!(server.join().unwrap().len(), 1);
}

/// The amount bought sets the limit, not the listing's best or worst one, and
/// a listing that now saves less than the user was shown places no order.
#[test]
fn a_purchase_is_held_to_the_rate_of_its_own_amount() {
    let mixed = |ten: i64, more: i64| {
        ok(json!({
            "id": MERCHANT, "enabled": true, "denominationsType": "fixed", "denominations": ["10", "25"],
            "savingsByDenomination": { "10": ten, "25": more }, "stock": { "10": 3, "25": 3 },
        })
        .to_string())
    };
    let buy = |answer: (u16, String), price: &str, shown: i32| {
        let (base, _server) = mock(vec![answer, (200, format!("{ECHO}{}", json!({ "paymentFiatAmount": price })))]);
        let (demo, wallet, _) = wallet(base, false);
        block(cardsrelay_purchase(&demo.state(), &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(2500), shown, CardsRelayNetwork::Core))
    };
    assert!(buy(mixed(-150, 160), "24.60", 160).is_ok());
    assert!(buy(mixed(-150, 160), "25.01", 160).is_err(), "the other amount's premium allows nothing here");
    assert!(buy(mixed(160, 160), "25.01", -150).is_err(), "a premium shown earlier allows no more than the card once it is gone");
    assert!(buy(mixed(160, -150), "25.38", -150).is_ok());
    let moved = buy(mixed(160, -150), "25.38", 160).err().unwrap();
    assert!(moved.message.contains("changed this card's price"), "{}", moved.message);
    assert!(buy(mixed(-150, 300), "24.25", 160).is_ok(), "a better rate than shown is fine");
    for shown in [10_000, -10_000, i32::MIN] {
        let refused = buy(mixed(160, 160), "24.60", shown).err().unwrap();
        assert!(refused.message.contains("valid gift card amount"), "{shown}: {}", refused.message);
    }
}

/// CardsRelay sends the price only later: a dearer one is not kept, and a
/// right one after it still is.
#[test]
fn a_late_cardsrelay_price_above_the_card_is_not_kept() {
    let read = |price: &str| ok(order_json("unpaid", json!({ "paymentFiatAmount": price })));
    let (base, server) = mock(vec![read("250.00"), read("25.00")]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let edit = |invoice: Option<GiftInvoice>| {
        block(async {
            let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
            let mut stored = context.stored_order(ORDER_ID).await.unwrap();
            let before = stored.view.invoice.take();
            stored.view.invoice = invoice;
            context.save_order(&stored).await.unwrap();
            before
        })
    };
    edit(None);
    let details = || block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    let dearer = details();
    assert!(dearer.price_changed && !dearer.invoice_verifiable && dearer.order.invoice.is_none());
    assert!(edit(None).is_none(), "the dearer price is not kept");
    let right = details();
    assert!(!right.price_changed && right.invoice_verifiable);
    assert!(edit(None).is_some());
    server.join().unwrap();
}

/// The same DASH price for a card that now costs more: not paid. An order
/// kept before the limit was stored is held to its card's value.
#[test]
fn an_order_whose_price_rose_above_the_card_is_not_paid() {
    let dearer = || ok(order_json("unpaid", json!({ "paymentFiatAmount": "250.00" })));
    let (base, server) = mock(vec![dearer(), dearer(), ok(order_json("unpaid", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let shown = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(shown.price_changed && !shown.invoice_verifiable);
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut stored = context.stored_order(ORDER_ID).await.unwrap();
        stored.limit_cents = None;
        context.save_order(&stored).await.unwrap();
    });
    let prepare = || {
        let draft = block(cardsrelay_draft(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
        block(super::super::check_before_prepare(&state, draft))
    };
    assert_eq!(prepare().unwrap_err().message, PRICE_CHANGED);
    assert!(prepare().is_ok());
    server.join().unwrap();
}

/// CardsRelay says $23.75 but asks for DASH worth over twice the card at
/// the wallet's own price: refused on ordering, on a late price, and before
/// a price kept without one is signed.
#[test]
fn a_cardsrelay_order_worth_far_more_than_the_card_is_refused() {
    let read = || ok(order_json("unpaid", json!({})));
    let (base, server) = mock(vec![listing(500), (200, ECHO.into()), read(), read(), read(), read(), read()]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    let id = wallet.to_string();
    state.gift_cards.price_dash("USD", 500.0);
    let bought = block(cardsrelay_purchase(&state, &id, MERCHANT.into(), "Mock".into(), usd(2500), 500, CardsRelayNetwork::Core));
    assert_eq!(bought.err().unwrap().message, "CardsRelay returned an order that differs from the one asked for.");
    let prepare = || {
        let draft = block(cardsrelay_draft(&state, &id, ORDER_ID.into())).unwrap();
        block(super::super::check_before_prepare(&state, draft))
    };
    assert_eq!(prepare().unwrap_err().message, "CardsRelay asks for far more DASH than this card is worth. Get a new price.");
    let details = || block(cardsrelay_order_details(&state, &id, ORDER_ID.into())).unwrap();
    let shown = details();
    assert!(shown.price_changed && !shown.invoice_verifiable && shown.order.invoice.is_some(), "a kept price stays");
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut stored = context.stored_order(ORDER_ID).await.unwrap();
        stored.view.invoice = None;
        context.save_order(&stored).await.unwrap();
    });
    let late = details();
    assert!(late.price_changed && late.order.invoice.is_none() && !late.invoice_verifiable);
    state.gift_cards.price_dash("USD", 400.0);
    let fair = details();
    assert!(!fair.price_changed && fair.invoice_verifiable);
    assert!(prepare().is_ok());
    server.join().unwrap();
}

/// "abandon … about"'s shielded address on testnet and regtest.
const SHIELDED: &str = "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";

/// The same address on mainnet.
const MAINNET_SHIELDED: &str = "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";

fn shielded_fields() -> serde_json::Value {
    json!({
        "network": "shielded",
        "paymentUrls": { "DASH.SHIELDED": format!("dash:{SHIELDED}?amount=0.12345678") },
    })
}

fn buy(demo: &Demo, wallet: WalletId, network: CardsRelayNetwork) -> Result<CardsRelayOrder, AppError> {
    block(cardsrelay_purchase(&demo.state(), &wallet.to_string(), MERCHANT.into(), "Mock".into(), usd(2500), 500, network))
}

/// Makes the wallet's stored order a shielded one.
fn shield_order(demo: &Demo, wallet: WalletId) {
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut stored = context.stored_order(ORDER_ID).await.unwrap();
        stored.view.network = CardsRelayNetwork::Shielded;
        stored.view.invoice = Some(GiftInvoice { address: SHIELDED.into(), duffs: 12_345_678 });
        context.save_order(&stored).await.unwrap();
    });
}

fn pay_reviewed(demo: &Demo, wallet: WalletId, address: &str, duffs: u64) -> Result<super::super::BroadcastOutcome, AppError> {
    let reviewed = GiftInvoice { address: address.into(), duffs };
    block(cardsrelay_pay_shielded(&demo.state(), &wallet.to_string(), ORDER_ID.into(), &reviewed, "no-grant".into(), Some(7)))
}

fn pay(demo: &Demo, wallet: WalletId) -> Result<super::super::BroadcastOutcome, AppError> {
    pay_reviewed(demo, wallet, SHIELDED, 12_345_678)
}

#[test]
fn a_shielded_purchase_names_its_network_and_a_refund_address_of_its_own() {
    let echo = || ok(format!("{ECHO}{}", shielded_fields()));
    let (base, server) = mock(vec![listing(500), echo(), listing(500), echo()]);
    let (demo, wallet, _) = wallet(base, false);
    let current = receive_address(&demo, wallet);
    let order = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(order.network, CardsRelayNetwork::Shielded);
    let invoice = order.invoice.unwrap();
    assert_eq!((invoice.address(), invoice.duffs()), (SHIELDED, 12_345_678));
    assert_ne!(order.refund_address.as_deref(), Some(current.as_str()));
    assert_eq!(receive_address(&demo, wallet), current, "the address Receive shows stays");
    let again = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(again.refund_address, order.refund_address, "one unused address serves every order");
    let seen = server.join().unwrap();
    let body = seen[1].json();
    assert_eq!(body["network"], "shielded");
    assert_eq!(body["cryptoCurrency"], "DASH");
    assert_eq!(body["refundAddress"], order.refund_address.unwrap());
}

/// Issues receiving addresses until the wallet's gap is full, each named as
/// the refund address is, and returns them.
fn fill_gap(demo: &Demo, wallet: WalletId) -> Vec<String> {
    let state = demo.state();
    block(async {
        let (session, _) = state.session_and_epoch().await.unwrap();
        let mut issued = Vec::new();
        loop {
            match session.next_receive_address(wallet, Some(REFUND_LABEL.into())).await {
                Ok(a) => issued.push(a.address),
                Err(dw_engine::EngineError::GapLimit) => return issued,
                Err(e) => panic!("{e}"),
            }
        }
    })
}

#[test]
fn a_shielded_order_never_names_an_address_others_may_know() {
    let echo = || ok(format!("{ECHO}{}", shielded_fields()));
    let (base, server) = mock(vec![listing(500), echo(), listing(500), echo()]);
    let (demo, wallet, _) = wallet(base, false);
    let first = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    let others = fill_gap(&demo, wallet);
    assert!(!others.is_empty());
    let again = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(again.network, CardsRelayNetwork::Shielded);
    assert_eq!(again.refund_address, first.refund_address);
    server.join().unwrap();
}

/// A record that can't be read stops no purchase and never lets one name the
/// address Receive shows: another address is issued and recorded over it.
#[test]
fn an_unreadable_refund_record_is_replaced() {
    let echo = || ok(format!("{ECHO}{}", shielded_fields()));
    let (base, server) = mock(vec![listing(500), echo(), listing(500), echo(), listing(500), echo()]);
    let (demo, wallet, _) = wallet(base, false);
    let first = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let rows = vec![(wallet, REFUND.to_owned(), Some("not sealed".to_owned()))];
        context.session.write_gift_card_rows(rows).await.unwrap();
    });
    let second = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(second.network, CardsRelayNetwork::Shielded);
    assert_ne!(second.refund_address, first.refund_address);
    assert_ne!(second.refund_address, Some(receive_address(&demo, wallet)));
    let third = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(third.refund_address, second.refund_address);
    server.join().unwrap();
}

#[test]
fn a_shielded_purchase_with_no_refund_address_of_its_own_is_placed_as_a_core_order() {
    let (base, server) = mock(vec![listing(500), ok(ECHO.into())]);
    let (demo, wallet, _) = wallet(base, false);
    let others = fill_gap(&demo, wallet);
    let current = receive_address(&demo, wallet);
    let order = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(order.network, CardsRelayNetwork::Core);
    assert_eq!(order.refund_address.as_deref(), Some(current.as_str()));
    assert!(!others.contains(&current));
    let seen = server.join().unwrap();
    assert!(seen[1].json().get("network").is_none());
}

#[test]
fn a_core_order_answers_a_shielded_purchase() {
    let (base, server) = mock(vec![listing(500), ok(ECHO.into())]);
    let (demo, wallet, _) = wallet(base, false);
    let order = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(order.network, CardsRelayNetwork::Core);
    assert_eq!(order.invoice.unwrap().address(), REGTEST_ADDR);
    server.join().unwrap();
}

#[test]
fn a_purchase_refused_for_its_network_is_placed_as_a_core_order() {
    for refusal in [
        json!({ "code": "VALIDATION_ERROR", "fields": { "network": "not available" } }),
        json!({ "code": "CRYPTO_UNAVAILABLE" }),
    ] {
        let (base, server) = mock(vec![listing(500), (422, refusal.to_string()), ok(ECHO.into())]);
        let (demo, wallet, _) = wallet(base, false);
        let order = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
        assert_eq!(order.network, CardsRelayNetwork::Core);
        assert_eq!(order.invoice.unwrap().address(), REGTEST_ADDR);
        let seen = server.join().unwrap();
        assert_eq!(seen[1].json()["network"], "shielded");
        assert!(seen[2].json().get("network").is_none());
        assert_ne!(seen[1].header("idempotency-key"), seen[2].header("idempotency-key"));
    }
}

#[test]
fn a_purchase_refused_on_both_networks_says_so() {
    let refused = || (422, json!({ "code": "CRYPTO_UNAVAILABLE" }).to_string());
    let (base, server) = mock(vec![listing(500), refused(), refused()]);
    let (demo, wallet, _) = wallet(base, false);
    let error = buy(&demo, wallet, CardsRelayNetwork::Shielded).err().unwrap();
    assert!(error.message.contains("can't take Dash payments right now"), "{}", error.message);
    server.join().unwrap();
}

#[test]
fn an_order_on_mainnet_is_paid_from_shielded() {
    let created = json!({
        "network": "shielded",
        "paymentUrls": { "DASH.SHIELDED": format!("dash:{MAINNET_SHIELDED}?amount=0.12345678") },
    });
    let (base, server) = mock(vec![listing(500), listing(500), ok(format!("{ECHO}{created}"))]);
    let demo = launched_on_mainnet();
    demo.ok("open_network", json!({}));
    let (demo, wallet, _) = wallet_in(demo, base, false, now());
    let listed = block(cardsrelay_merchant(&demo.state(), MERCHANT.into(), "Mock".into())).unwrap();
    assert!(listed.shielded);
    let current = receive_address(&demo, wallet);
    let order = buy(&demo, wallet, CardsRelayNetwork::Shielded).unwrap();
    assert_eq!(order.network, CardsRelayNetwork::Shielded);
    assert_eq!(order.invoice.unwrap().address(), MAINNET_SHIELDED);
    assert_ne!(order.refund_address.as_deref(), Some(current.as_str()));
    let seen = server.join().unwrap();
    assert_eq!(seen[2].json()["network"], "shielded");
}

#[test]
fn a_listing_off_mainnet_takes_a_shielded_order() {
    let (base, server) = mock(vec![listing(500)]);
    let (demo, _, _) = wallet(base, false);
    assert!(block(cardsrelay_merchant(&demo.state(), MERCHANT.into(), "Mock".into())).unwrap().shielded);
    assert!(takes_shielded(&DashNetwork::Testnet));
    server.join().unwrap();
}

#[test]
fn a_purchase_refuses_a_shielded_order_it_did_not_ask_for() {
    let shielded_to_core = json!({
        "network": "shielded", "paymentUrls": { "DASH.SHIELDED": uri() },
    });
    let (base, server) = mock(vec![
        listing(500),
        ok(format!("{ECHO}{}", shielded_fields())),
        listing(500),
        ok(format!("{ECHO}{shielded_to_core}")),
    ]);
    let (demo, wallet, _) = wallet(base, false);
    for (asked, why) in [
        (CardsRelayNetwork::Core, "differs"),
        (CardsRelayNetwork::Shielded, "valid DASH payment invoice"),
    ] {
        let err = buy(&demo, wallet, asked).err().unwrap();
        assert!(err.message.contains(why), "{asked:?}: {}", err.message);
    }
    assert!(block(cardsrelay_orders(&demo.state(), &wallet.to_string())).unwrap().is_empty());
    server.join().unwrap();
}

#[test]
fn a_shielded_invoice_takes_only_a_shielded_address_of_the_network() {
    let net = dashcore::Network::Regtest;
    let read = |uri: &str| GiftInvoice::parse_shielded(uri, net);
    let good = read(&format!("dash:{SHIELDED}?amount=0.353898")).unwrap();
    assert_eq!((good.address(), good.duffs()), (SHIELDED, 35_389_800));
    for bad in [
        uri(),
        format!("dash:{SHIELDED}"),
        format!("dash:{SHIELDED}?amount=0"),
        format!("dash:{SHIELDED}?amount=0.1&amount=0.2"),
        format!("dash:{SHIELDED}?amount=0.1&memo=order"),
        format!("dash:{SHIELDED}?amount=0.1&req-x=1"),
        format!("dash:{SHIELDED}?amount=0.1&r=https%3A%2F%2Fshop.example"),
        "dash:dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj?amount=0.1".into(),
        "dash:tdash1kpauhq3lu52qdjqzxtx34wr4zsxangwrg5ddkfkq?amount=0.1".into(),
    ] {
        assert!(read(&bad).is_err(), "{bad}");
    }
    assert!(GiftInvoice::parse(&format!("dash:{SHIELDED}?amount=0.1"), net).is_err());
}

#[test]
fn a_shielded_payment_is_refused_unless_the_order_awaits_exactly_it() {
    let changed = json!({
        "network": "shielded",
        "paymentUrls": { "DASH.SHIELDED": format!("dash:{SHIELDED}?amount=0.2") },
    });
    let (base, server) = mock(vec![
        ok(order_json("unpaid", changed)),
        ok(order_json("unpaid", json!({}))),
        ok(order_json("paid", shielded_fields())),
        ok(order_json("unpaid", shielded_fields())),
    ]);
    let (demo, wallet, key) = wallet(base, true);
    let refused = |why: &str| {
        let err = pay(&demo, wallet).err().unwrap();
        assert!(err.message.contains(why), "{why}: {}", err.message);
    };
    // A Core order takes no shielded payment, and CardsRelay is not asked.
    refused("unavailable or has expired");
    shield_order(&demo, wallet);
    assert!(block(cardsrelay_draft(&demo.state(), &wallet.to_string(), ORDER_ID.into())).is_err());
    refused("invoice changed");
    refused("not returned a payable invoice");
    refused("no longer awaiting payment");
    demo.state().gift_cards.forget_quote(&key);
    refused("quote expired");
    record_payment(&demo, key);
    refused("already started");
    server.join().unwrap();
}

/// The approval is for the payment the review showed. An order that names
/// another address or amount by then is refused before CardsRelay is asked
/// and before the engine takes the approval.
#[test]
fn a_shielded_payment_is_refused_unless_it_is_the_one_reviewed() {
    let (base, server) = mock(vec![ok(order_json("unpaid", shielded_fields()))]);
    let (demo, wallet, key) = wallet(base, true);
    shield_order(&demo, wallet);
    let events = demo.events();
    let told = || events.lock().unwrap().iter().any(|e| e.contains("moveProgress") && e.contains(r#""progressId":7"#));
    for (address, duffs) in [(SHIELDED, 12_345_677), (SHIELDED, 12_345_679), (REGTEST_ADDR, 12_345_678)] {
        let err = pay_reviewed(&demo, wallet, address, duffs).err().unwrap();
        assert!(err.message.contains("invoice changed"), "{address} {duffs}: {}", err.message);
        assert!(!demo.state().gift_cards.cardsrelay_paying(&key));
    }
    assert!(!told());
    // The one reviewed gets as far as the engine, which has no shielded pool here and tells its steps under the page's id.
    let err = pay(&demo, wallet).err().unwrap();
    assert!(!err.message.contains("invoice changed"), "{}", err.message);
    for _ in 0..500 {
        if told() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(told());
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn a_shielded_payment_that_did_not_leave_keeps_the_order_payable() {
    let (base, server) = mock(vec![
        ok(order_json("unpaid", shielded_fields())),
        ok(order_json("unpaid", shielded_fields())),
    ]);
    let (demo, wallet, key) = wallet(base, true);
    shield_order(&demo, wallet);
    // The demo network has no shielded pool: the engine refuses the send.
    assert!(pay(&demo, wallet).is_err());
    let state = demo.state();
    assert!(!state.gift_cards.cardsrelay_paying(&key));
    let details = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(details.invoice_verifiable && details.order.txid.is_none());

    // While a payment runs, no second one starts and the order can't go.
    let paying = state.gift_cards.start_cardsrelay_payment(key).unwrap();
    assert!(state.gift_cards.start_cardsrelay_payment(key).is_none());
    let err = block(cardsrelay_delete_order(&state, &wallet.to_string(), ORDER_ID.into())).unwrap_err();
    assert!(err.message.contains("active payment"), "{}", err.message);
    drop(paying);
    server.join().unwrap();
}

#[test]
fn a_shielded_payment_reads_sent_once_executed_and_unsent_only_when_the_order_reads_unpaid() {
    let refused = || Err(ShieldedError::SpendRefused);
    let code = |recorded, sent| payment_outcome(recorded, sent).map(|o| o.txid).map_err(|e| e.code_str().to_owned());
    let paid = || Ok(Some(PAID_TXID.to_owned()));
    let (done, pending) = (|| Ok(ShieldedSpendState::Done), || Ok(ShieldedSpendState::Pending));
    assert_eq!(code(paid(), done()), Ok(PAID_TXID.into()));
    assert_eq!(code(Ok(None), refused()), Err("shielded.spend_refused".into()));
    let unknown = [
        (paid(), pending()),
        (paid(), refused()),
        (Err(()), done()),
        (Err(()), refused()),
        (Ok(None), done()),
        (Ok(None), pending()),
    ];
    for (recorded, sent) in unknown {
        assert_eq!(code(recorded, sent), Err("platform.broadcast_unknown".into()));
    }
}

#[test]
fn an_order_stored_before_shielded_payments_reads_as_a_core_order() {
    let mut stored = serde_json::to_value(stored_order(1)).unwrap();
    assert!(stored["view"].as_object_mut().unwrap().remove("network").is_some());
    let read: StoredOrder = serde_json::from_value(stored).unwrap();
    assert_eq!(read.view.network, CardsRelayNetwork::Core);
}

const POUNDS: Face<'static> = Face { cents: 5000, currency: "GBP" };

/// The listing of a card of 10 or 50 that saves 5%, in whichever currency.
fn fifty() -> (u16, String) {
    ok(json!({
        "id": MERCHANT, "enabled": true, "denominationsType": "fixed", "denominations": ["10", "50"],
        "savingsByDenomination": { "10": 500, "50": 500 }, "stock": { "10": 3, "50": 3 },
    })
    .to_string())
}

/// What a GBP 50.00 card saving 5% costs, with `over` changed.
fn pounds(over: serde_json::Value) -> serde_json::Value {
    let mut price = json!({ "paymentFiatAmount": "60.33", "paymentLocalAmount": "47.50", "paymentLocalCurrency": "GBP" });
    price.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
    price
}

fn buy_card(demo: &Demo, wallet: WalletId, face: Face<'_>) -> Result<CardsRelayOrder, AppError> {
    block(cardsrelay_purchase(&demo.state(), &wallet.to_string(), MERCHANT.into(), "Mock".into(), face, 500, CardsRelayNetwork::Core))
}

#[test]
fn only_the_uk_and_italy_have_a_list_of_their_own() {
    let countries = ["GB", "IT", "US", "DE", "", "GB&x=1"];
    let (base, server) = mock(countries.iter().map(|_| ok("[]".into())).collect());
    let (demo, _wallet, _) = wallet(base, false);
    for country in countries {
        block(cardsrelay_merchants(&demo.state(), country)).unwrap();
    }
    let asked: Vec<String> = server.join().unwrap().into_iter().map(|s| s.line).collect();
    let plain = "GET /catalog HTTP/1.1";
    assert_eq!(asked, ["GET /catalog?country=GB HTTP/1.1", "GET /catalog?country=IT HTTP/1.1", plain, plain, plain, plain]);
}

#[test]
fn a_listing_keeps_its_currency_and_one_in_another_is_skipped() {
    let entry = |id: &str, currency: serde_json::Value| json!({ "id": id, "name": id, "enabled": true, "currency": currency });
    let catalog = json!([
        entry("pounds", json!("GBP")), entry("euros", json!("eur")), entry("dollars", json!("USD")),
        entry("unsaid", json!(null)), entry("canada", json!("CAD")), entry("blank", json!("")),
    ]);
    let (base, _server) = mock(vec![ok(catalog.to_string())]);
    let (demo, _wallet, _) = wallet(base, false);
    let listed = block(cardsrelay_merchants(&demo.state(), "GB")).unwrap();
    let kept: Vec<(&str, &str)> = listed.iter().map(|m| (m.id.as_str(), m.currency.as_str())).collect();
    assert_eq!(kept, [("pounds", "GBP"), ("euros", "EUR"), ("dollars", "USD"), ("unsaid", "USD")]);
}

/// The USD price of a GBP card is above its value in pounds: only the price in pounds counts.
#[test]
fn a_card_in_pounds_is_bought_and_priced_in_pounds() {
    let (base, server) = mock(vec![fifty(), (200, format!("{ECHO}{}", pounds(json!({}))))]);
    let (demo, wallet, _) = wallet(base, false);
    let order = buy_card(&demo, wallet, POUNDS).unwrap();
    assert_eq!((order.cents, order.currency.as_str(), order.payment_cents), (5000, "GBP", Some(4750)));
    assert!(order.invoice.is_some());
    let asked = server.join().unwrap()[1].json();
    assert_eq!((&asked["fiatCurrency"], &asked["fiatAmount"]), (&json!("GBP"), &json!("50.00")));
}

/// The window shows the same rounded-up price: `cardsrelay.test.ts` has the same cards.
#[test]
fn a_part_of_a_cent_is_rounded_up() {
    assert_eq!([(1025, 300), (2303, 72), (5000, 500), (1000, -50)].map(|(cents, bps)| price_at(cents, bps)), [995, 2287, 4750, 1005]);
}

/// Every way CardsRelay can leave the price in pounds unclear, or above the one shown, keeps no order.
#[test]
fn a_card_in_pounds_without_its_price_in_pounds_is_refused() {
    for over in [
        json!({ "paymentLocalAmount": "47.51", "paymentFiatAmount": "47.00" }),
        json!({ "paymentLocalAmount": null }),
        json!({ "paymentLocalAmount": " " }),
        json!({ "paymentLocalAmount": "about 47" }),
        json!({ "paymentLocalAmount": "-1" }),
        json!({ "paymentLocalAmount": "-inf" }),
        json!({ "paymentLocalAmount": "47.504" }),
        json!({ "paymentLocalCurrency": "EUR" }),
        json!({ "paymentLocalCurrency": null }),
        json!({ "paymentFiatCurrency": "GBP" }),
    ] {
        let (base, server) = mock(vec![fifty(), (200, format!("{ECHO}{}", pounds(over.clone())))]);
        let (demo, wallet, _) = wallet(base, false);
        assert!(buy_card(&demo, wallet, POUNDS).is_err(), "{over}");
        assert!(block(cardsrelay_orders(&demo.state(), &wallet.to_string())).unwrap().is_empty(), "{over}");
        server.join().unwrap();
    }
}

/// The order kept in pounds is held to pounds again before it is paid.
#[test]
fn a_kept_order_in_pounds_is_paid_only_for_its_price_in_pounds() {
    let reads = [
        (pounds(json!({})), true),
        (pounds(json!({ "paymentLocalAmount": "47.51", "paymentFiatAmount": "47.00" })), false),
        (pounds(json!({ "paymentLocalAmount": null })), false),
        (pounds(json!({ "paymentLocalAmount": "-1" })), false),
        (pounds(json!({ "paymentLocalAmount": "47.504" })), false),
        (pounds(json!({ "paymentLocalCurrency": "EUR" })), false),
    ];
    let answers = reads.iter().flat_map(|(read, _)| [read; 2]).map(|read| ok(order_json("unpaid", read.clone())));
    let (base, server) = mock(answers.collect());
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let mut stored = context.stored_order(ORDER_ID).await.unwrap();
        (stored.view.cents, stored.view.currency, stored.limit_cents) = (5000, "GBP".into(), Some(4750));
        context.save_order(&stored).await.unwrap();
    });
    for (read, payable) in reads {
        let details = block(cardsrelay_order_details(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
        assert_eq!((details.invoice_verifiable, details.price_changed), (payable, !payable), "{read}");
        let draft = block(cardsrelay_draft(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
        assert_eq!(block(super::super::check_before_prepare(&state, draft)).is_ok(), payable, "{read}");
    }
    server.join().unwrap();
}

/// 0.12345678 DASH: at 200 pounds and 1000 dollars each it is worth 24.69 pounds, and 123 dollars.
#[test]
fn the_dash_asked_for_a_card_in_pounds_is_measured_in_pounds() {
    for (pound, kept) in [(200.0, true), (900.0, false)] {
        let (base, server) = mock(vec![fifty(), (200, format!("{ECHO}{}", pounds(json!({}))))]);
        let (demo, wallet, _) = wallet(base, false);
        demo.state().gift_cards.price_dash("USD", 1000.0);
        demo.state().gift_cards.price_dash("GBP", pound);
        assert_eq!(buy_card(&demo, wallet, POUNDS).is_ok(), kept, "{pound}");
        server.join().unwrap();
    }
}

#[test]
fn a_purchase_in_another_currency_than_the_cards_asks_for_no_order() {
    let catalog = json!([{ "id": MERCHANT, "name": "Mock", "enabled": true, "currency": "GBP", "countries": ["GB"] }]);
    let (base, server) = mock(vec![ok(catalog.to_string())]);
    let (demo, wallet, _) = wallet(base, false);
    block(cardsrelay_merchants(&demo.state(), "GB")).unwrap();
    for currency in ["USD", "EUR", "CAD", ""] {
        let refused = buy_card(&demo, wallet, Face { currency, ..POUNDS }).err().unwrap();
        assert_eq!(refused.message, CURRENCY_CHANGED, "{currency}");
    }
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn a_refused_order_names_the_cards_currency() {
    let refusals = [
        ("AMOUNT_BELOW_LIMIT", json!({ "min": "60.00" }), "The amount is below this card's minimum of £60.00."),
        ("AMOUNT_ABOVE_LIMIT", json!({ "max": "40.00" }), "The amount is above this card's maximum of £40.00."),
        ("VALIDATION_ERROR", json!({ "fiatCurrency": "must be EUR" }), CURRENCY_CHANGED),
    ];
    for (code, fields, said) in refusals {
        let (base, _server) = mock(vec![fifty(), (422, json!({ "code": code, "fields": fields }).to_string())]);
        let (demo, wallet, _) = wallet(base, false);
        assert_eq!(buy_card(&demo, wallet, POUNDS).err().unwrap().message, said);
    }
}

#[test]
fn reading_one_countrys_cards_keeps_what_is_known_of_the_others() {
    let list = |id: &str, currency: &str, country: &str| {
        ok(json!([{
            "id": id, "name": id, "enabled": true, "currency": currency, "countries": [country],
            "terms": format!("Terms of {id}"), "logoUrl": format!("https://assets.cardsrelay.com/{id}.png"),
        }])
        .to_string())
    };
    let (base, server) = mock(vec![list(MERCHANT, "GBP", "GB"), list("it-fixed", "EUR", "IT"), fifty()]);
    let (demo, _wallet, _) = wallet(base, false);
    let state = demo.state();
    for country in ["GB", "IT"] {
        block(cardsrelay_merchants(&state, country)).unwrap();
    }
    let read = block(cardsrelay_merchant(&state, MERCHANT.into(), "Mock".into())).unwrap();
    assert_eq!((read.currency.as_str(), read.terms), ("GBP", Some(format!("Terms of {MERCHANT}"))));
    assert_eq!(read.countries, ["GB"]);
    for id in [MERCHANT, "it-fixed"] {
        assert!(state.gift_cards.cardsrelay_logos.has_source(id), "{id}");
    }
    server.join().unwrap();
}

#[test]
fn an_order_stored_before_other_currencies_reads_in_dollars_and_can_be_paid() {
    let mut old = serde_json::to_value(stored_order(now())).unwrap();
    assert!(old["view"].as_object_mut().unwrap().remove("currency").is_some());
    let (base, server) = mock(vec![ok(order_json("unpaid", json!({})))]);
    let (demo, wallet, _) = wallet(base, true);
    let state = demo.state();
    block(async {
        let context = CardsRelayContext::open_wallet(&state, wallet).await.unwrap();
        let sealed = context.store.seal_ctx(ORDER_PURPOSE, &old).unwrap();
        let row = (context.store.wallet(), format!("{ORDER}{ORDER_ID}"), Some(sealed));
        context.session.write_gift_card_rows(vec![row]).await.unwrap();
        assert_eq!(context.stored_order(ORDER_ID).await.unwrap().view.currency, "USD");
    });
    let draft = block(cardsrelay_draft(&state, &wallet.to_string(), ORDER_ID.into())).unwrap();
    assert!(block(super::super::check_before_prepare(&state, draft)).is_ok());
    server.join().unwrap();
}
