use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use dw_engine::DashNetwork;
use reqwest::Url;
use serde_json::{Value, json};

use super::*;
use crate::api::gift_cards::ctx::{Ctx, TokenPair};
use crate::api::gift_cards::ctx_commands::{CtxContext, check_ctx_enabled, ctx_merchants};
use crate::api::gift_cards::piggy::Piggy;
use crate::api::gift_cards::store::{Account, Change, Order};
use crate::api::gift_cards::{GiftOrder, GiftSignup, check_active, check_before_prepare};
use crate::api::network::SessionSettings;
use crate::error::{EngineCode, ErrorCode};
use crate::ipc_tests::Demo;

/// How long a fixture server waits for the app's next step: it only ends a
/// test that hangs. The app may need many seconds for a step on a busy machine.
const HANG: Duration = Duration::from_secs(120);

const ACCOUNT_COMMANDS: [&str; 3] = [
    "gift_card_account",
    "ctx_gift_card_account",
    "bitrefill_gift_card_account",
];

fn launch(root: &Path) -> Demo {
    let demo = Demo::launched_with_kdf(
        |launch, _| {
            launch.data_dir = Some(root.join("data"));
            launch.network = DashNetwork::Mainnet;
            launch.network_given = false;
            launch.sync = Some(false);
        },
        dw_vault::KdfParams::FLOOR,
    );
    let state = demo.state();
    *state.test_endpoints.lock().unwrap() = Some(SessionSettings {
        dapi_addresses: vec!["https://127.0.0.1:1".into()],
        quorum_url: Some("https://127.0.0.1:1".into()),
        spv_peers: vec!["127.0.0.1:1".into()],
        no_platform: true,
        ..Default::default()
    });
    let mut prefs = settings::read(&state.data_root);
    prefs.gift_cards_networks = vec!["mainnet".into()];
    prefs.ctx_gift_cards_networks = vec!["mainnet".into()];
    prefs.bitrefill_gift_cards_networks = vec!["mainnet".into()];
    settings::write(&state.data_root, &prefs).unwrap();
    demo.ok("open_network", json!({}));
    demo
}

fn create_wallet(demo: &Demo) -> String {
    demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn connect(demo: &Demo, base: &Url) {
    let state = demo.state();
    assert!(state.gift_cards.piggy.set(Piggy::at(base.clone())).is_ok());
    assert!(state.gift_cards.ctx_test.set(Ctx::at(base.clone())).is_ok());
    assert!(
        state
            .gift_cards
            .bitrefill_test
            .set(Bitrefill::at(base.clone()))
            .is_ok()
    );
}

fn accept(listener: &std::net::TcpListener) -> std::net::TcpStream {
    let deadline = std::time::Instant::now() + HANG;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    && std::time::Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("fixture request did not arrive: {e}"),
        }
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> (String, String) {
    let (request, body, _) = read_request_with_auth(stream);
    (request, body)
}

fn read_request_with_auth(stream: &mut std::net::TcpStream) -> (String, String, Option<String>) {
    stream.set_read_timeout(Some(HANG)).unwrap();
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut length = 0;
    let mut authorization = None;
    for line in reader.by_ref().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        if let Some((header, value)) = line.split_once(':') {
            if header.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            } else if header.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_owned());
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (request, String::from_utf8(body).unwrap(), authorization)
}

fn reply(stream: &mut std::net::TcpStream, payload: Value) {
    let payload = payload.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
}

fn responses(
    emails: &'static [&'static str],
) -> (Url, std::net::TcpListener, thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    listener.set_nonblocking(true).unwrap();
    let token_listener = listener.try_clone().unwrap();
    let server = thread::spawn(move || {
        for email in emails {
            let local = email.split_once('@').unwrap().0;
            let mut piggy = accept(&token_listener);
            let (request, body) = read_request(&mut piggy);
            assert!(request.starts_with("POST /login "));
            assert_eq!(
                serde_json::from_str::<Value>(&body).unwrap()["userId"],
                *email
            );
            reply(
                &mut piggy,
                json!({ "access_token": format!("piggy-{local}"), "expires_in": 3600 }),
            );

            let mut bitrefill = accept(&token_listener);
            let (request, body) = read_request(&mut bitrefill);
            assert!(request.starts_with("POST /oauth/mcp/token "));
            assert!(body.contains(&format!("refresh_token=bitrefill-{local}")));
            reply(
                &mut bitrefill,
                json!({
                    "access_token": format!("bitrefill-{local}"),
                    "refresh_token": format!("rotated-{local}"),
                    "expires_in": 3600,
                }),
            );
        }
    });
    (base, listener, server)
}

fn sign_in(demo: &Demo, wallet: &str, email: &str) {
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let id = parse_wallet_id(wallet).unwrap();
        let store = WalletStore::new(Arc::clone(&session), id);
        let account = Account {
            signup: GiftSignup {
                email: email.into(),
            },
            user_id: email.into(),
            password: Some(Zeroizing::new("piggy-password".into())),
        };
        store
            .write(&[
                Change::Account(&account),
                Change::Active(Some(account.key())),
            ])
            .await
            .unwrap();
        let ctx = CtxContext::open(&state, wallet).await.unwrap();
        let pair = TokenPair {
            access_token: Zeroizing::new("ctx-access".into()),
            refresh_token: Zeroizing::new("ctx-refresh".into()),
        };
        ctx.save_tokens(email, &pair).await.unwrap();
        let bitrefill = BitrefillContext::open(&state, wallet).await.unwrap();
        bitrefill
            .write_auth(&StoredAuth {
                client_id: Some(format!("fixture-{wallet}")),
                refresh_token: Some(Zeroizing::new(format!(
                    "bitrefill-{}",
                    email.split_once('@').unwrap().0
                ))),
                guest_email: Some(email.into()),
                ..Default::default()
            })
            .await
            .unwrap();
    });
    demo.ok(
        "gift_card_sign_in",
        json!({ "walletId": wallet, "account": null }),
    );
    demo.ok("bitrefill_gift_card_resume", json!({ "walletId": wallet }));
}

fn account(demo: &Demo, wallet: &str, command: &str) -> Value {
    demo.ok(command, json!({ "walletId": wallet }))
}

fn assert_signed_in(demo: &Demo, wallet: &str, email: &str) {
    let outcomes = ACCOUNT_COMMANDS.map(|command| account(demo, wallet, command));
    assert_eq!(
        outcomes.each_ref().map(|result| &result["kind"]),
        ["signedIn"; 3],
        "{outcomes:?}"
    );
    for (account, field) in outcomes.iter().zip(["email", "email", "guestEmail"]) {
        assert_eq!(account[field], email);
    }
}

fn assert_same_network_checks_pass(state: &AppState) {
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let other_reader = state.session_slot().await;
        assert!(Arc::ptr_eq(other_reader.as_ref().unwrap(), &session));
        let errors = [check_ctx_enabled, check_bitrefill_enabled, check_active]
            .into_iter()
            .filter_map(|check| check(state, &session).err().map(|error| error.message))
            .collect::<Vec<_>>();
        assert!(
            errors.is_empty(),
            "same-network provider checks failed: {errors:?}"
        );
    });
}

#[test]
fn account_panels_are_reachable_while_the_same_network_session_is_held() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    assert_same_network_checks_pass(&demo.state());
    for (command, kind) in ACCOUNT_COMMANDS
        .into_iter()
        .zip(["signedOut", "signedOut", "guest"])
    {
        assert_eq!(account(&demo, &wallet, command)["kind"], kind);
    }
}

#[test]
fn provider_sessions_survive_a_cold_restart_without_a_wallet_switch() {
    const ROOT: &str = "DWD_GIFT_CARD_RESTART_FIXTURE";
    const EMAIL: &str = "restart@example.invalid";
    const PASSPHRASE: &str = "fixture-wallet-restart-passphrase";
    if let Some(root) = std::env::var_os(ROOT) {
        let demo = launch(Path::new(&root));
        demo.ok("create_vault", json!({ "passphrase": PASSPHRASE }));
        let wallet = create_wallet(&demo);
        let (base, listener, server) = responses(&[EMAIL]);
        drop(listener);
        connect(&demo, &base);
        sign_in(&demo, &wallet, EMAIL);
        server.join().unwrap();
        assert_signed_in(&demo, &wallet, EMAIL);
        tauri::async_runtime::block_on(demo.state().shutdown_engine()).unwrap();
        return;
    }

    let root = dw_testutil::private_tempdir();
    run_restart_fixture(
        ROOT,
        root.path(),
        "provider_sessions_survive_a_cold_restart_without_a_wallet_switch",
    );

    let demo = launch(root.path());
    demo.ok("unlock", json!({ "passphrase": PASSPHRASE }));
    connect(&demo, &Url::parse("http://127.0.0.1:1/").unwrap());
    let wallets = demo.ok("list_wallets", json!({}));
    let wallet = wallets[0]["walletId"].as_str().unwrap();
    assert_signed_in(&demo, wallet, EMAIL);
}

fn run_restart_fixture(root_var: &str, root: &Path, test: &str) {
    let test = format!("{}::{test}", module_path!());
    let (_, test) = test.split_once("::").unwrap();
    let first = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(root_var, root)
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "first process failed: {}",
        String::from_utf8_lossy(&first.stdout)
    );
    assert!(String::from_utf8_lossy(&first.stdout).contains("1 passed"));
}

#[test]
fn checkout_refreshes_a_rejected_ctx_token_saved_before_restart() {
    const ROOT: &str = "DWD_CTX_RESTART_FIXTURE";
    const TEST: &str = "checkout_refreshes_a_rejected_ctx_token_saved_before_restart";
    const EMAIL: &str = "ctx-restart@example.invalid";
    const PASSPHRASE: &str = "fixture-wallet-restart-passphrase";
    if let Some(root) = std::env::var_os(ROOT) {
        let demo = launch(Path::new(&root));
        demo.ok("create_vault", json!({ "passphrase": PASSPHRASE }));
        let wallet = create_wallet(&demo);
        let state = demo.state();
        tauri::async_runtime::block_on(async {
            let ctx = CtxContext::open(&state, &wallet).await.unwrap();
            ctx.save_tokens(
                EMAIL,
                &TokenPair {
                    access_token: Zeroizing::new("rejected-fixture".into()),
                    refresh_token: Zeroizing::new("refresh-fixture".into()),
                },
            )
            .await
            .unwrap();
            state.shutdown_engine().await.unwrap();
        });
        return;
    }

    let root = dw_testutil::private_tempdir();
    run_restart_fixture(ROOT, root.path(), TEST);
    let demo = launch(root.path());
    demo.ok("unlock", json!({ "passphrase": PASSPHRASE }));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    connect(&demo, &Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap());
    let server = thread::spawn(move || {
        let mut rejected = accept(&listener);
        let (request, _, authorization) = read_request_with_auth(&mut rejected);
        assert!(request.starts_with("POST /gift-cards "));
        assert_eq!(authorization.as_deref(), Some("Bearer rejected-fixture"));
        write!(rejected, "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();

        let mut refresh = accept(&listener);
        let (request, body) = read_request(&mut refresh);
        assert!(request.starts_with("POST /refresh-token "));
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["refreshToken"], "refresh-fixture");
        reply(&mut refresh, json!({ "accessToken": "renewed-fixture", "refreshToken": "rotated-fixture" }));

        let mut purchase = accept(&listener);
        let (request, body, authorization) = read_request_with_auth(&mut purchase);
        assert!(request.starts_with("POST /gift-cards "));
        assert_eq!(authorization.as_deref(), Some("Bearer renewed-fixture"));
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["fiatAmount"], "100.00");
        reply(&mut purchase, json!({
            "id": "fixture-ctx-quote", "merchantName": "Fixture Groceries", "status": "unpaid",
            "paymentUrls": { "DASH.DASH": "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.1" },
        }));
    });
    let wallets = demo.ok("list_wallets", json!({}));
    let wallet = wallets[0]["walletId"].as_str().unwrap();
    let order = demo.ok("ctx_gift_card_purchase", json!({ "walletId": wallet, "merchantId": "fixture-groceries", "cents": 10_000 }));
    assert_eq!(order["cents"], 10_000);
    assert_eq!(order["status"], "unpaid");
    assert!(order["invoice"].is_object());
    server.join().unwrap();
    let current = account(&demo, wallet, "ctx_gift_card_account");
    assert_eq!(current["kind"], "signedIn");
    assert_eq!(current["email"], EMAIL);
}

#[test]
fn cancelling_bitrefill_during_refresh_keeps_rotation_without_signing_in() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    connect(&demo, &Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap());
    let (requested, request_seen) = tokio::sync::oneshot::channel();
    let (resume, respond) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let mut stream = accept(&listener);
        let (request, body) = read_request(&mut stream);
        assert!(request.starts_with("POST /oauth/mcp/token "));
        assert!(body.contains("refresh_token=old-fixture"));
        requested.send(()).unwrap();
        respond.recv_timeout(HANG).unwrap();
        reply(&mut stream, json!({ "access_token": "new-fixture", "refresh_token": "rotated-fixture", "expires_in": 3600 }));
    });

    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        context.write_auth(&StoredAuth {
            client_id: Some("fixture-client".into()),
            refresh_token: Some(Zeroizing::new("old-fixture".into())),
            ..Default::default()
        }).await.unwrap();
        drop(context);
        let (result, ()) = tokio::join!(bitrefill_sign_in(&state, &wallet), async {
            request_seen.await.unwrap();
            bitrefill_cancel_sign_in(&state, &wallet).await.unwrap();
            resume.send(()).unwrap();
        });
        let Err(error) = result else {
            panic!("Bitrefill sign-in completed after cancellation");
        };
        assert_eq!(error.message, "Bitrefill sign-in was cancelled.");
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        let saved = context.read_auth().await.unwrap();
        assert_eq!(saved.refresh_token.as_deref().map(String::as_str), Some("rotated-fixture"));
        assert!(saved.access.is_none(), "cancellation must withhold the new bearer");
        server.join().unwrap();
        assert!(context.refresh_user_session().await.unwrap().is_none());
    });
    assert_eq!(account(&demo, &wallet, "bitrefill_gift_card_account")["kind"], "canSignIn");
}

#[test]
fn signing_in_to_a_second_wallet_preserves_the_first_wallets_accounts() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let a = create_wallet(&demo);
    let b = create_wallet(&demo);
    let (base, listener, server) =
        responses(&["wallet-a@example.invalid", "wallet-b@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &a, "wallet-a@example.invalid");
    assert_signed_in(&demo, &a, "wallet-a@example.invalid");
    for (command, kind) in ACCOUNT_COMMANDS
        .into_iter()
        .zip(["signedOut", "signedOut", "guest"])
    {
        assert_eq!(account(&demo, &b, command)["kind"], kind);
    }
    sign_in(&demo, &b, "wallet-b@example.invalid");
    assert_signed_in(&demo, &b, "wallet-b@example.invalid");
    server.join().unwrap();
    assert_signed_in(&demo, &a, "wallet-a@example.invalid");

    let (requested, request_seen) = tokio::sync::oneshot::channel();
    let (resume, respond) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let mut stream = accept(&listener);
        let (request, _) = read_request(&mut stream);
        assert!(request.starts_with("GET /merchants?country=US"));
        requested.send(()).unwrap();
        respond.recv_timeout(HANG).unwrap();
        reply(
            &mut stream,
            json!({
                "result": [{
                    "id": "fixture-amazon",
                    "name": "Amazon",
                    "currency": "USD",
                    "enabled": true,
                    "denominationType": "min-max",
                    "denominations": ["5.00", "2000.00"],
                }],
            }),
        );
    });
    let state = demo.state();
    let merchants = tauri::async_runtime::block_on(async {
        tokio::select! {
            result = ctx_merchants(&state) => result,
            () = async {
                request_seen.await.unwrap();
                let _reader = state.session_slot().await;
                resume.send(()).unwrap();
                std::future::pending().await
            } => unreachable!("the other reader holds the slot until the catalog returns"),
        }
    });
    server.join().unwrap();
    assert_eq!(merchants.unwrap()[0].name, "Amazon");
}

#[cfg_attr(windows, ignore = "dw_fs::PrivateCacheDir is Unix-only: Windows keeps logos in memory")]
#[test]
fn an_order_an_earlier_version_kept_gets_its_logo_from_a_catalog_and_this_computer() {
    const ROOT: &str = "DWD_OLDER_LOGOS_FIXTURE";
    const PASSPHRASE: &str = "fixture-wallet-restart-passphrase";
    let picture = |shade: u8| {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([shade, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    };
    let (hudson_png, regal_png) = (picture(1), picture(2));
    let logos = |demo: &Demo, wallet: &str| {
        let payments = demo.ok("gift_card_payments", json!({ "walletId": wallet }));
        payments.as_array().unwrap().iter()
            .map(|p| (p["txid"].as_str().unwrap().to_owned(), p["logo"].as_str().map(str::to_owned)))
            .collect::<HashMap<_, _>>()
    };
    let Some(root) = std::env::var_os(ROOT) else {
        // After a restart, with no seller to reach.
        let root = dw_testutil::private_tempdir();
        run_restart_fixture(ROOT, root.path(), "an_order_an_earlier_version_kept_gets_its_logo_from_a_catalog_and_this_computer");
        let demo = launch(root.path());
        demo.ok("unlock", json!({ "passphrase": PASSPHRASE }));
        let wallet = demo.ok("list_wallets", json!({}))[0]["walletId"].as_str().unwrap().to_owned();
        let shown = |png: &[u8]| Some(format!("data:image/png;base64,{}", STANDARD.encode(png)));
        let found = HashMap::from([
            ("pg-own".to_owned(), shown(&hudson_png)),
            ("ctx-both".to_owned(), shown(&hudson_png)),
            ("ctx-own".to_owned(), shown(&regal_png)),
            ("pg-both".to_owned(), shown(&regal_png)),
            ("pg-gone".to_owned(), None),
            ("br".to_owned(), None),
        ]);
        assert_eq!(logos(&demo, &wallet), found);
        std::fs::remove_dir_all(logo_cache_dir(&demo.state().data_root)).unwrap();
        assert_eq!(logos(&demo, &wallet), found, "read from the disk once");
        return;
    };

    let demo = launch(Path::new(&root));
    demo.ok("create_vault", json!({ "passphrase": PASSPHRASE }));
    let wallet = create_wallet(&demo);
    let (base, listener, server) = responses(&["older@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, "older@example.invalid");
    server.join().unwrap();

    let state = demo.state();
    let id = parse_wallet_id(&wallet).unwrap();
    let logo_dir = logo_cache_dir(&state.data_root);
    // What an earlier version kept of an order: the merchant's name, and no logo address.
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let store = WalletStore::new(Arc::clone(&session), id);
        let mut rows = Vec::new();
        for (order, name) in [("pg-own", "Hudson Market"), ("pg-both", "Regal digital gift card 25 USD (Instant Delivery)"), ("pg-gone", "Closed Shop")] {
            rows.push((format!("giftcards.piggy.order.{order}"), "giftcards.piggy.order", json!({
                "account": "acct",
                "view": { "id": order, "name": name, "cents": 2500, "quantity": 1, "expiresAt": 0, "invoice": null, "txid": order },
            })));
        }
        for (order, name) in [("ctx-own", "REGAL"), ("ctx-both", "Hudson Market")] {
            rows.push((format!("giftcards.ctx.order.{order}"), "giftcards.ctx.order", json!({
                "email": "older@example.invalid", "created_at": 5,
                "view": { "id": order, "merchantName": name, "cents": 2500, "status": "fulfilled", "invoice": null, "request": null, "txid": order, "paymentUnknown": false, "createdAt": 5, "expiresAt": 0 },
            })));
        }
        // Sold in several countries: a merchant of the same name may be another company.
        rows.push(("giftcards.bitrefill.order.br".to_owned(), "giftcards.bitrefill.order", json!({
            "access_token": null,
            "view": { "id": "br", "merchantId": "regal-gb", "merchantName": "Regal", "currency": "GBP", "faceMinor": 5000, "status": "complete", "invoice": null, "txid": "br", "country": "GB", "createdAt": 7, "expiresAt": 0 },
        })));
        let writes = rows.into_iter().map(|(key, purpose, order)| (id, key, Some(store.seal_ctx(purpose, &order).unwrap()))).collect();
        session.write_gift_card_rows(writes).await.unwrap();
    });
    let hudson = Url::parse("https://piggy.cards/image/hudson.png").unwrap();
    let regal = Url::parse("https://ctx-spend.s3.us-west-2.amazonaws.com/0/regal").unwrap();
    let before = logos(&demo, &wallet);
    assert_eq!(before.len(), 6);
    assert!(before.values().all(Option::is_none), "{before:?}");

    let server = thread::spawn(move || {
        for _ in 0..2 {
            let mut stream = accept(&listener);
            let (request, _) = read_request(&mut stream);
            if request.starts_with("GET /giftcards/US ") {
                let product = |id: u32, name: &str, brand: u32, image: &str| json!({
                    "id": id, "name": name, "brand_id": brand, "image": image, "currency": "USD", "price_type": "fixed", "denomination": "25", "quantity": 5,
                });
                reply(&mut stream, json!({ "code": 200, "data": [
                    product(1, "Hudson Market", 45, "https://piggy.cards/image/hudson.png"),
                    product(2, "Regal digital gift card 25 USD (Instant Delivery)", 46, "https://piggy.cards/image/regal.png"),
                ] }));
            } else {
                assert!(request.starts_with("GET /merchants?country=US"), "{request}");
                reply(&mut stream, json!({ "result": [{
                    "id": "regal", "name": "Regal", "currency": "USD", "enabled": true, "denominationType": "min-max", "denominations": ["5.00", "200.00"],
                    "logoUrl": "https://ctx-spend.s3.us-west-2.amazonaws.com/0/regal",
                }] }));
            }
        }
    });
    demo.ok("ctx_gift_card_merchants", json!({}));
    demo.ok("gift_card_catalog", json!({ "walletId": wallet }));
    server.join().unwrap();
    assert!(logos(&demo, &wallet).values().all(Option::is_none), "no logo is downloaded for a payment");

    crate::api::gift_cards::logo::write_disk_cache(&logo_dir, &hudson, &hudson_png);
    crate::api::gift_cards::logo::write_disk_cache(&logo_dir, &regal, &regal_png);
    tauri::async_runtime::block_on(state.shutdown_engine()).unwrap();
}

#[test]
fn switching_networks_preserves_sessions_when_returning_to_mainnet() {
    const CHANGED: &str = "The wallet network changed.";
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let unloaded = create_wallet(&demo);
    let (base, listener, server) =
        responses(&["mainnet@example.invalid", "offline-wallet@example.invalid"]);
    drop(listener);
    connect(&demo, &base);
    sign_in(&demo, &wallet, "mainnet@example.invalid");
    sign_in(&demo, &unloaded, "offline-wallet@example.invalid");
    server.join().unwrap();
    demo.ok(
        "set_load_on_startup",
        json!({ "walletId": unloaded, "loadOnStartup": false }),
    );
    demo.ok("unload_wallet", json!({ "walletId": unloaded }));

    let state = demo.state();
    let old = tauri::async_runtime::block_on(state.session()).unwrap();
    demo.ok("switch_network", json!({ "network": "testnet" }));
    for check in [check_active, check_ctx_enabled, check_bitrefill_enabled] {
        let error = check(&state, &old).unwrap_err();
        assert!(
            error.message == CHANGED || error.code == ErrorCode::Engine(EngineCode::NetworkNotOpen),
            "{error}"
        );
    }
    demo.ok("switch_network", json!({ "network": "mainnet" }));
    assert_ne!(check_active(&state, &old).unwrap_err().message, CHANGED);
    demo.ok("load_wallet", json!({ "walletId": unloaded }));
    assert_signed_in(&demo, &wallet, "mainnet@example.invalid");
    assert_signed_in(&demo, &unloaded, "offline-wallet@example.invalid");
}

#[test]
fn copied_provider_sessions_are_discarded_without_exposing_the_other_wallet() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let a = create_wallet(&demo);
    let b = create_wallet(&demo);
    let (base, listener, server) = responses(&["sealed@example.invalid"]);
    drop(listener);
    connect(&demo, &base);
    sign_in(&demo, &a, "sealed@example.invalid");
    server.join().unwrap();

    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let a = parse_wallet_id(&a).unwrap();
        let b = parse_wallet_id(&b).unwrap();
        let rows = session.gift_card_rows(a).await.unwrap();
        let auth: Vec<_> = rows
            .into_iter()
            .filter(|(key, _)| key.starts_with("giftcards.session."))
            .map(|(key, value)| {
                assert!(!value.contains("sealed@example.invalid"));
                assert!(!value.contains("piggy-sealed"));
                assert!(!value.contains("bitrefill-sealed"));
                assert!(!value.contains("ctx-access"));
                (b, key, Some(value))
            })
            .collect();
        assert_eq!(auth.len(), 3);
        session.write_gift_card_rows(auth).await.unwrap();
    });
    for (command, kind) in ACCOUNT_COMMANDS
        .into_iter()
        .zip(["signedOut", "signedOut", "guest"])
    {
        assert_eq!(account(&demo, &b, command)["kind"], kind);
    }
    assert_signed_in(&demo, &a, "sealed@example.invalid");

    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let rows = session
            .gift_card_rows(parse_wallet_id(&b).unwrap())
            .await
            .unwrap();
        assert!(
            !rows
                .iter()
                .any(|(key, _)| key.starts_with("giftcards.session."))
        );
    });
}

#[test]
fn piggycards_renews_a_rejected_access_token_for_the_same_wallet() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let email = "renewal@example.invalid";
    let (base, listener, sign_in_server) = responses(&["renewal@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, email);
    sign_in_server.join().unwrap();

    let server = thread::spawn(move || {
        let mut stale = accept(&listener);
        let (request, _) = read_request(&mut stale);
        assert!(request.starts_with("GET /brands/US "));
        write!(
            stale,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut login = accept(&listener);
        let (request, body) = read_request(&mut login);
        assert!(request.starts_with("POST /login "));
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["userId"],
            email
        );
        reply(
            &mut login,
            json!({ "access_token": "renewed-fixture", "expires_in": 3600 }),
        );
        let mut fresh = accept(&listener);
        let (request, _) = read_request(&mut fresh);
        assert!(request.starts_with("GET /brands/US "));
        reply(
            &mut fresh,
            json!([{ "id": "fixture", "name": "Fixture Market" }]),
        );
    });

    assert_eq!(
        demo.ok("gift_card_brands", json!({ "walletId": wallet }))[0]["name"],
        "Fixture Market"
    );
    server.join().unwrap();
    assert_signed_in(&demo, &wallet, email);
}

#[test]
fn piggycards_renews_a_rejected_saved_token_before_preparing_payment() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let email = "payment-renewal@example.invalid";
    let (base, listener, sign_in_server) = responses(&["payment-renewal@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, email);
    sign_in_server.join().unwrap();

    let state = demo.state();
    let order_id = "fixture-piggy-order";
    let address = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let store = WalletStore::new(session, parse_wallet_id(&wallet).unwrap());
        let book = store.read().await.unwrap();
        let order = Order {
            view: GiftOrder {
                id: order_id.into(), name: "Fixture Market".into(), cents: 2500, quantity: 1,
                invoice: Some(GiftInvoice::parse(&format!("dash:{address}?amount=0.1"), DashNetwork::Mainnet.core_network()).unwrap()),
                expires_at: u64::MAX, txid: None, payment_unknown: false,
            },
            account: book.active_account().unwrap().key(),
            created_at: 1,
            logo: None,
        };
        store.write(&[Change::Order(&order)]).await.unwrap();
        state.gift_cards.start_quote(order.key());
    });
    let server = thread::spawn(move || {
        let mut rejected = accept(&listener);
        let (request, _, authorization) = read_request_with_auth(&mut rejected);
        assert!(request.starts_with("GET /orders/fixture-piggy-order "));
        assert_eq!(authorization.as_deref(), Some("Bearer piggy-payment-renewal"));
        write!(rejected, "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();

        let mut login = accept(&listener);
        let (request, body) = read_request(&mut login);
        assert!(request.starts_with("POST /login "));
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["userId"], email);
        reply(&mut login, json!({ "access_token": "renewed-fixture", "expires_in": 3600 }));

        let mut fresh = accept(&listener);
        let (request, _, authorization) = read_request_with_auth(&mut fresh);
        assert!(request.starts_with("GET /orders/fixture-piggy-order "));
        assert_eq!(authorization.as_deref(), Some("Bearer renewed-fixture"));
        reply(&mut fresh, json!({ "code": 200, "data": { "orderId": order_id, "status": "Payment pending" } }));
    });

    let draft = demo.ok("gift_card_draft", json!({ "walletId": wallet, "orderId": order_id }));
    let (recipient, duffs, _) = tauri::async_runtime::block_on(check_before_prepare(&state, draft.as_u64().unwrap())).unwrap().unwrap();
    assert_eq!((recipient.as_str(), duffs), (address, 10_000_000));
    server.join().unwrap();
    assert_signed_in(&demo, &wallet, email);
}

/// An order for several cards is paid once, however many it holds, and its
/// payment goes to the network alone: nothing is sent to PiggyCards for it.
#[test]
fn a_paid_piggycards_order_for_several_cards_takes_no_second_payment() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let (base, listener, sign_in_server) = responses(&["several@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, "several@example.invalid");
    sign_in_server.join().unwrap();

    let state = demo.state();
    let txid = "ab".repeat(32);
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let store = WalletStore::new(Arc::clone(&session), parse_wallet_id(&wallet).unwrap());
        let account = store.read().await.unwrap().active_account().unwrap().key();
        for id in ["unpaid", "paid"] {
            let uri = "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.3";
            let order = Order {
                view: GiftOrder {
                    id: id.into(), name: "Fixture Market".into(), cents: 7500, quantity: 3,
                    invoice: Some(GiftInvoice::parse(uri, DashNetwork::Mainnet.core_network()).unwrap()),
                    expires_at: u64::MAX, txid: None, payment_unknown: false,
                },
                account: account.clone(),
                created_at: 1,
                logo: None,
            };
            store.write(&[Change::Order(&order)]).await.unwrap();
            state.gift_cards.start_quote(order.key());
            if id == "paid" {
                dw_engine::test_support::bind_invoice_payment(&session, order.key(), &txid);
            }
        }
    });
    let draft = |id: &str| demo.call("gift_card_draft", json!({ "walletId": wallet, "orderId": id }));
    assert!(draft("unpaid").unwrap().is_u64());
    assert_eq!(draft("paid").unwrap_err()["message"], "A payment was already started for this gift card order.");
    let orders = demo.ok("gift_card_orders", json!({ "walletId": wallet }));
    let paid = orders.as_array().unwrap().iter().find(|o| o["id"] == "paid").unwrap();
    assert_eq!((&paid["txid"], &paid["quantity"]), (&json!(txid), &json!(3)));
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "PiggyCards was asked");
}

#[test]
fn piggycards_transient_renewal_error_preserves_auto_resume_and_refusal_disables_it() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let email = "transient@example.invalid";
    let (base, listener, sign_in_server) = responses(&["transient@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, email);
    sign_in_server.join().unwrap();

    let server = thread::spawn(move || {
        // First request hits 401, and renewal hits a transient 503.
        let mut stale = accept(&listener);
        let (request, _) = read_request(&mut stale);
        assert!(request.starts_with("GET /brands/US "));
        write!(
            stale,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut transient = accept(&listener);
        let (request, _) = read_request(&mut transient);
        assert!(request.starts_with("POST /login "));
        write!(
            transient,
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();

        // Next account check should still auto-resume via POST /login.
        let mut recovered = accept(&listener);
        let (request, body) = read_request(&mut recovered);
        assert!(request.starts_with("POST /login "));
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["userId"], email);
        reply(
            &mut recovered,
            json!({ "access_token": "recovered-fixture", "expires_in": 3600 }),
        );

        // A post-renewal API 401 (after POST /login succeeded) clears the rejected token
        // but keeps auto_resume enabled.
        let mut post_renewal_stale = accept(&listener);
        let (request, _) = read_request(&mut post_renewal_stale);
        assert!(request.starts_with("GET /brands/US "));
        write!(
            post_renewal_stale,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut post_renewal_login = accept(&listener);
        let (request, _) = read_request(&mut post_renewal_login);
        assert!(request.starts_with("POST /login "));
        reply(
            &mut post_renewal_login,
            json!({ "access_token": "post-renewal-fixture", "expires_in": 3600 }),
        );
        let mut post_renewal_retry = accept(&listener);
        let (request, _) = read_request(&mut post_renewal_retry);
        assert!(request.starts_with("GET /brands/US "));
        write!(
            post_renewal_retry,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();

        // Because auto_resume stayed enabled, account_status re-logs in cleanly.
        let mut re_resumed = accept(&listener);
        let (request, _) = read_request(&mut re_resumed);
        assert!(request.starts_with("POST /login "));
        reply(
            &mut re_resumed,
            json!({ "access_token": "re-resumed-fixture", "expires_in": 3600 }),
        );

        // A subsequent 401 on GET followed by a 401 on POST /login is a genuine refusal.
        let mut refused_get = accept(&listener);
        let (request, _) = read_request(&mut refused_get);
        assert!(request.starts_with("GET /brands/US "));
        write!(
            refused_get,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut refused_login = accept(&listener);
        let (request, _) = read_request(&mut refused_login);
        assert!(request.starts_with("POST /login "));
        write!(
            refused_login,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });

    let err = demo
        .call("gift_card_brands", json!({ "walletId": wallet }))
        .unwrap_err();
    assert_ne!(err["message"], crate::api::gift_cards::piggy::ACCESS_REFUSED);

    let resumed = account(&demo, &wallet, "gift_card_account");
    assert_eq!(resumed["kind"], "signedIn");
    assert_eq!(resumed["email"], email);

    let err = demo
        .call("gift_card_brands", json!({ "walletId": wallet }))
        .unwrap_err();
    assert_eq!(err["message"], crate::api::gift_cards::piggy::ACCESS_REFUSED);
    let after_post_renewal_refusal = account(&demo, &wallet, "gift_card_account");
    assert_eq!(after_post_renewal_refusal["kind"], "signedIn");
    assert_eq!(after_post_renewal_refusal["email"], email);

    let err = demo
        .call("gift_card_brands", json!({ "walletId": wallet }))
        .unwrap_err();
    assert_eq!(err["message"], crate::api::gift_cards::piggy::ACCESS_REFUSED);
    server.join().unwrap();

    // After genuine refusal, auto_resume is off (no HTTP request made).
    let after_refusal = account(&demo, &wallet, "gift_card_account");
    assert_eq!(after_refusal["kind"], "canSignIn");
    assert_eq!(after_refusal["autoResume"], false);
}

#[test]
fn piggycards_sign_in_emails_a_new_code_only_when_the_stored_password_is_refused() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let email = "refused@example.invalid";
    let (base, listener, sign_in_server) = responses(&["refused@example.invalid"]);
    connect(&demo, &base);
    sign_in(&demo, &wallet, email);
    sign_in_server.join().unwrap();
    let stored = demo.ok("gift_card_accounts", json!({ "walletId": wallet }));
    demo.ok("gift_card_sign_out", json!({ "walletId": wallet }));

    let server = thread::spawn(move || {
        let login = |status: &str| {
            let mut stream = accept(&listener);
            let (request, body) = read_request(&mut stream);
            assert!(request.starts_with("POST /login "));
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            serde_json::from_str::<Value>(&body).unwrap()["password"].clone()
        };
        login("503 Service Unavailable");
        let old_password = login("401 Unauthorized");

        let mut signup = accept(&listener);
        let (request, body) = read_request(&mut signup);
        assert!(request.starts_with("POST /signup "));
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["email"], email);
        assert_eq!(body["state"], "CA");
        reply(&mut signup, json!({ "userId": email }));

        let mut verify = accept(&listener);
        let (request, body) = read_request(&mut verify);
        assert!(request.starts_with("POST /verify-otp "));
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap(),
            json!({ "email": email, "otp": "123456" })
        );
        reply(&mut verify, json!({ "generatedPassword": "replacement-password" }));

        let mut renewed = accept(&listener);
        let (request, body) = read_request(&mut renewed);
        assert!(request.starts_with("POST /login "));
        let password = serde_json::from_str::<Value>(&body).unwrap()["password"].clone();
        assert_eq!(password, "replacement-password");
        assert_ne!(password, old_password);
        reply(&mut renewed, json!({ "access_token": "renewed-fixture", "expires_in": 3600 }));
    });

    let args = json!({ "walletId": wallet, "account": null });
    demo.call("gift_card_sign_in", args.clone()).unwrap_err();
    assert_eq!(account(&demo, &wallet, "gift_card_account")["kind"], "canSignIn");

    let code_sent = json!({ "kind": "codeSent", "email": email });
    assert_eq!(demo.ok("gift_card_sign_in", args), code_sent);
    assert_eq!(account(&demo, &wallet, "gift_card_account"), code_sent);

    let verified = demo.ok("gift_card_verify_email", json!({ "walletId": wallet, "code": "123456" }));
    assert_eq!(verified["kind"], "signedIn");
    assert_eq!(demo.ok("gift_card_accounts", json!({ "walletId": wallet })), stored);
    server.join().unwrap();
}

#[test]
fn bitrefill_sign_in_propagates_transient_refresh_error_without_registering() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    connect(
        &demo,
        &Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap(),
    );
    let server = thread::spawn(move || {
        let mut stream = accept(&listener);
        let (request, body) = read_request(&mut stream);
        assert!(request.starts_with("POST /oauth/mcp/token "));
        assert!(body.contains("refresh_token=saved-refresh"));
        write!(
            stream,
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });

    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        context
            .write_auth(&StoredAuth {
                client_id: Some("fixture-client".into()),
                refresh_token: Some(Zeroizing::new("saved-refresh".into())),
                ..Default::default()
            })
            .await
            .unwrap();
        drop(context);

        let Err(err) = bitrefill_sign_in(&state, &wallet).await else {
            panic!("Bitrefill sign-in succeeded despite HTTP 503");
        };
        assert!(
            err.message.contains("HTTP 503"),
            "expected transient HTTP 503 error, got: {}",
            err.message
        );
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        let saved = context.read_auth().await.unwrap();
        assert_eq!(saved.client_id.as_deref(), Some("fixture-client"));
        assert_eq!(
            saved.refresh_token.as_deref().map(String::as_str),
            Some("saved-refresh")
        );
    });
    server.join().unwrap();
}

#[test]
fn bitrefill_sign_in_falls_through_to_registration_on_non_transient_4xx() {
    let root = dw_testutil::private_tempdir();
    let demo = launch(root.path());
    demo.ok("create_vault", json!({ "passphrase": null }));
    let wallet = create_wallet(&demo);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    connect(
        &demo,
        &Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap(),
    );
    let server = thread::spawn(move || {
        // Background account status receives a non-standard 400 (unauthorized_client):
        // must keep the stored credentials intact.
        let mut status_stream = accept(&listener);
        let (request, body) = read_request(&mut status_stream);
        assert!(request.starts_with("POST /oauth/mcp/token "));
        assert!(body.contains("refresh_token=stale-refresh"));
        let err_body = r#"{"error":"unauthorized_client"}"#;
        write!(
            status_stream,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            err_body.len(),
            err_body
        )
        .unwrap();

        // Explicit sign-in receives the same non-standard 400 and must clear the dead
        // credentials and fall through to fresh OAuth client registration.
        let mut signin_token = accept(&listener);
        let (request, body) = read_request(&mut signin_token);
        assert!(request.starts_with("POST /oauth/mcp/token "));
        assert!(body.contains("refresh_token=stale-refresh"));
        write!(
            signin_token,
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            err_body.len(),
            err_body
        )
        .unwrap();

        let mut register_stream = accept(&listener);
        let (request, _) = read_request(&mut register_stream);
        assert!(
            request.starts_with("POST /oauth/mcp/register "),
            "expected fallback to client registration, got: {request}"
        );
        // Abort registration with 503 so the test never opens a browser.
        write!(
            register_stream,
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });

    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        context
            .write_auth(&StoredAuth {
                client_id: Some("fixture-client".into()),
                redirect_uri: Some("http://127.0.0.1:4242/callback".into()),
                refresh_token: Some(Zeroizing::new("stale-refresh".into())),
                ..Default::default()
            })
            .await
            .unwrap();
        drop(context);

        let status = account(&demo, &wallet, "bitrefill_gift_card_account");
        assert_eq!(status["kind"], "canSignIn");
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        let after_status = context.read_auth().await.unwrap();
        assert_eq!(after_status.client_id.as_deref(), Some("fixture-client"));
        assert_eq!(
            after_status.refresh_token.as_deref().map(String::as_str),
            Some("stale-refresh")
        );
        drop(context);

        let Err(err) = bitrefill_sign_in(&state, &wallet).await else {
            panic!("Bitrefill sign-in succeeded despite 503 on registration");
        };
        assert!(
            err.message.contains("503") || err.message.contains("register"),
            "expected registration failure after fallback, got: {}",
            err.message
        );
        let context = BitrefillContext::open(&state, &wallet).await.unwrap();
        let after_signin = context.read_auth().await.unwrap();
        assert!(after_signin.client_id.is_none());
        assert!(after_signin.redirect_uri.is_none());
        assert!(after_signin.refresh_token.is_none());
    });
    server.join().unwrap();
}
