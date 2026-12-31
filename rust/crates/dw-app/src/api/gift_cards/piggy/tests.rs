use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use std::sync::Arc;

use dw_engine::{NetworkSession, WalletId};
#[cfg(unix)]
use dw_vault::{MemoryOsStore, OsSecretStore};

use super::*;
use crate::api::gift_cards::store::{AccessToken, Account, Change, Order, PiggySession, WalletStore};
use crate::api::gift_cards::{Context, GiftAccount, GiftCards, GiftInvoice, GiftOrder, GiftSignup};
use crate::ipc_tests::Demo;

/// A regtest session holding one wallet with a seed; the gift card code
/// under test does not check the network.
fn wallet_session() -> (Demo, Arc<NetworkSession>, WalletId) {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet: WalletId = created["walletId"].as_str().unwrap().parse().unwrap();
    let (session, _) = tauri::async_runtime::block_on(demo.state().session_and_epoch()).unwrap();
    (demo, session, wallet)
}

fn context<'a>(
    cards: &'a GiftCards,
    piggy: &'a Piggy,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
) -> Context<'a> {
    Context {
        _guard: cards.serial.try_lock().unwrap(),
        session: Arc::clone(session),
        epoch: 0,
        store: WalletStore::new(Arc::clone(session), wallet),
        cards,
        piggy,
    }
}

fn profile(email: &str) -> GiftSignup {
    GiftSignup {
        email: email.into(),
    }
}

fn fixture_order(id: &str, account: &str, created_at: u64) -> Order {
    Order {
        view: GiftOrder {
            id: id.into(),
            name: "Fixture card".into(),
            cents: 2500,
            quantity: 1,
            invoice: Some(GiftInvoice::parse(INVOICE, dashcore::Network::Mainnet).unwrap()),
            expires_at: 0,
            txid: None,
            payment_unknown: false,
        },
        account: account.into(),
        created_at,
        logo: None,
    }
}

const INVOICE: &str = "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678";

struct Mock {
    request_line: &'static str,
    authorization: Option<&'static str>,
    body: Option<Value>,
    response: &'static str,
}

fn mock_piggy(fixtures: Vec<Mock>) -> (Piggy, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!(
        "http://{}/dash/v1/",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let server = thread::spawn(move || {
        for fixture in fixtures {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(120)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), fixture.request_line);
            let mut length = 0;
            let mut authorization = None;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse::<usize>().unwrap();
                }
                if name.eq_ignore_ascii_case("authorization") {
                    authorization = Some(value.trim().to_owned());
                }
            }
            assert_eq!(authorization.as_deref(), fixture.authorization);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).ok(), fixture.body);
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", fixture.response.len(), fixture.response).unwrap();
        }
    });
    (Piggy::at(url).unwrap(), server)
}

fn get(request_line: &'static str, response: &'static str) -> Mock {
    Mock {
        request_line,
        authorization: Some("Bearer fixture-token"),
        body: None,
        response,
    }
}

#[tokio::test]
async fn catalog_keeps_in_stock_denominations_and_rejects_remote_merchant_images() {
    let fixture = include_str!("fixtures/products-in-stock.json");
    let (piggy, server) = mock_piggy(vec![
        get("GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1", fixture),
        get("GET /dash/v1/giftcards/US?brandId=88 HTTP/1.1", r#"{"code":200,"data":null}"#),
        get("GET /dash/v1/brands/US HTTP/1.1", include_str!("fixtures/brands.json")),
        get("GET /dash/v1/giftcards/US HTTP/1.1", fixture),
    ]);
    let products = piggy.products("45", "fixture-token").await.unwrap();
    let denominations: Vec<_> = products
        .iter()
        .map(|p| (p.id, p.values.as_slice(), p.min.zip(p.max)))
        .collect();
    assert_eq!(
        denominations,
        [
            (21, &[2500, 5000, 10000][..], None),
            (23, &[1525][..], None),
            (24, &[2000][..], None),
            (25, &[][..], Some((1250, 5000))),
            (26, &[][..], Some((5000, 25000))),
        ]
    );
    assert!(piggy.products("88", "fixture-token").await.unwrap().is_empty());
    let brands = piggy.brands("fixture-token").await.unwrap();
    assert_eq!(brands.len(), 2);
    assert!(piggy.logo_sources("fixture-token").await.unwrap().is_empty());
    server.join().unwrap();
}

#[test]
fn otp_sign_in_catalog_invoice_and_claim_follow_the_provider_contract() {
    let login = || Mock {
        request_line: "POST /dash/v1/login HTTP/1.1",
        authorization: None,
        body: Some(json!({"userId":"fixture-user","password":"fixture-password"})),
        response: r#"{"access_token":"fixture-token","token_type":"bearer","expires_in":3600}"#,
    };
    let (piggy, server) = mock_piggy(vec![
        Mock {
            request_line: "POST /dash/v1/signup HTTP/1.1",
            authorization: None,
            body: Some(
                json!({"firstName":"","lastName":"","email":"fixture@example.invalid","country":"US","state":"CA"}),
            ),
            response: r#"{"userId":"fixture-user"}"#,
        },
        Mock {
            request_line: "POST /dash/v1/verify-otp HTTP/1.1",
            authorization: None,
            body: Some(json!({"email":"fixture@example.invalid","otp":"123456"})),
            response: r#"{"generatedPassword":"fixture-password"}"#,
        },
        login(),
        get(
            "GET /dash/v1/brands/US HTTP/1.1",
            r#"[{"id":"45","name":"Fixture Groceries"}]"#,
        ),
        get(
            "GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1",
            r#"{"code":200,"message":"OK","data":[{"id":21,"name":"Fixture Groceries","currency":"USD","price_type":"option","min_denomination":0,"max_denomination":0,"denomination":"25, 50.50","quantity":5}]}"#,
        ),
        Mock {
            request_line: "POST /dash/v1/orders HTTP/1.1",
            authorization: Some("Bearer fixture-token"),
            body: Some(json!({
                "orders":[{"productId":21,"quantity":1,"denomination":25.0,"currency":"USD"}],
                "recipientEmail":"fixture@example.invalid",
                "user":{"name":"none","ip":"192.168.100.1","metadata":{"registeredSince":"2025-07-01","country":"US","state":"CA"}}
            })),
            response: r#"{"id":"fixture-order","payTo":null}"#,
        },
        get(
            "GET /dash/v1/orders/fixture-order HTTP/1.1",
            r#"{"code":200,"message":"OK","data":{"orderId":"fixture-order","payTo":"dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678","status":"Payment pending","cards":[]}}"#,
        ),
        get(
            "GET /dash/v1/orders/fixture-order HTTP/1.1",
            r#"{"code":200,"message":"OK","data":{"orderId":"fixture-order","status":"Complete","cards":[{"name":"Fixture Groceries","claimCode":"FIXTURE-CODE","claimPin":"0000"},{"name":"Fixture link-only card","claimLink":"https://redeem.fixture.invalid/claim"}]}}"#,
        ),
        login(),
        login(),
    ]);

    let (_demo, session, wallet) = wallet_session();
    let cards = GiftCards::default();
    tauri::async_runtime::block_on(async {
        let ctx = context(&cards, &piggy, &session, wallet);
        assert!(matches!(
            ctx.signup("fixture@example.invalid", true).await.unwrap(),
            GiftAccount::CodeSent { .. }
        ));
        assert!(matches!(
            ctx.verify_email(Zeroizing::new("123456".into())).await.unwrap(),
            GiftAccount::SignedIn { .. }
        ));
        let (account, access) = ctx.active_session().await.unwrap();
        let brands = piggy.brands(&access).await.unwrap();
        let brand = &brands[0];
        assert_eq!(brand.name, "Fixture Groceries");
        let products = piggy.products(&brand.id, &access).await.unwrap();
        assert_eq!(products[0].values, [2500, 5050]);
        let order = piggy
            .create_order(&access, products[0].id, 2500, 1, &account.signup.email)
            .await
            .unwrap();
        assert!(order.pay_to.is_none());
        let unpaid = piggy.order(&order.id, &access).await.unwrap();
        assert_eq!(unpaid.pay_to.as_deref(), Some(INVOICE));
        assert_eq!(
            GiftInvoice::parse(INVOICE, dashcore::Network::Mainnet)
                .unwrap()
                .duffs,
            12_345_678
        );
        let fulfilled = piggy.order(&order.id, &access).await.unwrap();
        assert_eq!(
            fulfilled.cards[0].claim_code.as_deref(),
            Some("FIXTURE-CODE")
        );
        assert_eq!(fulfilled.cards[0].claim_pin.as_deref(), Some("0000"));
        let link = fulfilled.cards[1].claim_link.as_deref().unwrap();
        assert_eq!(
            crate::api::gift_cards::claim_url(link).unwrap().domain(),
            Some("redeem.fixture.invalid")
        );
        assert!(matches!(
            ctx.sign_out().await.unwrap(),
            GiftAccount::CanSignIn {
                auto_resume: false,
                ..
            }
        ));
        // Reaching an order's account after a sign-out does not sign back in.
        let access = ctx
            .request_for_account(&account, |access| async { Ok(access) })
            .await
            .unwrap();
        assert_eq!(access.as_str(), "fixture-token");
        assert!(matches!(
            ctx.account_status().await.unwrap(),
            GiftAccount::CanSignIn {
                auto_resume: false,
                ..
            }
        ));
        assert!(ctx.active_session().await.is_err());
        drop(ctx);
        // A signed-out wallet keeps the account;
        // explicit sign-out persists across restart so auto-resume stays off.
        let restarted = GiftCards::default();
        let ctx = context(&restarted, &piggy, &session, wallet);
        assert!(matches!(
            ctx.account_status().await.unwrap(),
            GiftAccount::CanSignIn {
                auto_resume: false,
                ..
            }
        ));
        assert!(matches!(
            ctx.sign_in(None).await.unwrap(),
            GiftAccount::SignedIn { .. }
        ));
        drop(ctx);
        let restarted_again = GiftCards::default();
        let ctx = context(&restarted_again, &piggy, &session, wallet);
        assert!(matches!(
            ctx.account_status().await.unwrap(),
            GiftAccount::SignedIn { .. }
        ));
    });
    let rows = tauri::async_runtime::block_on(session.gift_card_rows(wallet)).unwrap();
    assert!(rows.iter().all(|(_, value)| !value.contains("fixture-password")
        && !value.contains("fixture@example.invalid")));
    assert!(!session.data_dir().join("gift-card-orders.json").exists());
    server.join().unwrap();
}

/// Signing up with another account keeps the earlier one, and its orders
/// stay listed and reachable: every account of the wallet is stored.
#[test]
fn another_account_keeps_the_earlier_account_and_its_orders() {
    let (_demo, session, wallet) = wallet_session();
    let (piggy, server) = mock_piggy(vec![Mock {
        request_line: "POST /dash/v1/signup HTTP/1.1",
        authorization: None,
        body: Some(
            json!({"firstName":"","lastName":"","email":"second@example.invalid","country":"US","state":"CA"}),
        ),
        response: r#"{"userId":"second-user"}"#,
    }]);
    let cards = GiftCards::default();
    tauri::async_runtime::block_on(async {
        let ctx = context(&cards, &piggy, &session, wallet);
        let first = Account {
            signup: profile("first@example.invalid"),
            user_id: "first-user".into(),
            password: Some(Zeroizing::new("first-password".into())),
        };
        let old = fixture_order("first-order", &first.key(), 10);
        ctx.store
            .write(&[
                Change::Account(&first),
                Change::Active(Some(first.key())),
                Change::Order(&old),
            ])
            .await
            .unwrap();
        assert!(matches!(
            ctx.signup("second@example.invalid", true).await.unwrap(),
            GiftAccount::CodeSent { .. }
        ));
        let second = Account {
            signup: profile("second@example.invalid"),
            user_id: "second-user".into(),
            password: Some(Zeroizing::new("second-password".into())),
        };
        ctx.store
            .write(&[
                Change::Account(&second),
                Change::Pending(None),
                Change::Active(Some(second.key())),
                Change::Order(&fixture_order("second-order", &second.key(), 20)),
            ])
            .await
            .unwrap();
        let accounts = ctx.stored_accounts().await.unwrap();
        assert_eq!(accounts.len(), 2);
        assert!(accounts.iter().any(|a| a.email == "first@example.invalid" && !a.active));
        assert!(accounts.iter().any(|a| a.email == "second@example.invalid" && a.active));
        let book = ctx.store.read().await.unwrap();
        let ids: Vec<_> = book.orders.iter().map(|o| o.view.id.as_str()).collect();
        assert_eq!(ids, ["second-order", "first-order"]);
        let earlier = book.order("first-order").unwrap();
        assert_eq!(
            book.account(&earlier.account).unwrap().signup.email,
            "first@example.invalid"
        );
    });
    server.join().unwrap();
}

#[cfg(unix)]
/// Earlier builds' account (OS secure store) and order journal move into
/// the wallet that made the orders, once, and the old copies are deleted.
#[test]
fn earlier_builds_account_and_orders_move_into_the_wallet_once() {
    let (_demo, session, wallet) = wallet_session();
    let root = tempfile::tempdir().unwrap();
    let os: Arc<dyn OsSecretStore> = Arc::new(MemoryOsStore::default());
    let account = Account {
        signup: profile("legacy@example.invalid"),
        user_id: "legacy-user".into(),
        password: Some(Zeroizing::new("legacy-password".into())),
    };
    let key = account.key();
    let journal = json!([
        { "view": fixture_order("legacy-order", &key, 0).view, "account": key, "wallet": wallet.to_string() },
        { "view": fixture_order("gone-order", &key, 0).view, "account": key, "wallet": "11".repeat(32) },
    ]);
    let path = session.data_dir().join("gift-card-orders.json");
    std::fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let piggy = Piggy::at(Url::parse("http://127.0.0.1:1/dash/v1/").unwrap()).unwrap();
    tauri::async_runtime::block_on(async {
        let legacy = super::super::legacy::Secrets::new(root.path(), Arc::clone(&os)).unwrap();
        let stored = json!({
            "signup": {"firstName":"Fixture","lastName":"Buyer","email":"legacy@example.invalid","state":"TX"},
            "user_id": "legacy-user",
            "password": "legacy-password",
        });
        legacy.save_for_test("piggy-account", &stored).await;
        legacy.save_for_test("piggy-access", &json!({"access":"old","expires_at":1})).await;
        legacy.save_for_test("piggy-pending", &json!({"user_id":"pending-user"})).await;
        assert!(
            super::super::legacy::migrate(root.path(), &os, &session)
                .await
                .unwrap()
        );
        let cards = GiftCards::default();
        let ctx = context(&cards, &piggy, &session, wallet);
        let book = ctx.store.read().await.unwrap();
        assert_eq!(book.accounts.len(), 1);
        assert_eq!(book.accounts[0].signup.email, "legacy@example.invalid");
        assert_eq!(book.active.as_deref(), Some(key.as_str()));
        assert!(book.pending.is_none(), "a pending signup has no wallet to go to");
        let ids: Vec<_> = book.orders.iter().map(|o| o.view.id.as_str()).collect();
        assert_eq!(ids, ["legacy-order"]);
        assert!(legacy.is_empty_for_test().await);
        assert!(!path.exists());
        assert!(
            super::super::legacy::migrate(root.path(), &os, &session)
                .await
                .unwrap()
        );
        assert_eq!(ctx.store.read().await.unwrap().orders.len(), 1);
    });
}

#[test]
fn only_unambiguous_positive_bip21_invoices_on_this_network_can_pay() {
    let mainnet = dashcore::Network::Mainnet;
    assert!(GiftInvoice::parse(INVOICE, mainnet).is_ok());
    assert!(GiftInvoice::parse(INVOICE, dashcore::Network::Testnet).is_err());
    for suffix in [
        "amount=0",
        "amount=0.000000001",
        "amount=1&amount=2",
        "amount=1&%61mount=2",
        "amount=1&%72=https://fixture.invalid/",
        "amount=1&req-amount=2",
        "amount=1&r=https://fixture.invalid/",
        "amount=1#ignored",
        "label=fixture",
    ] {
        let uri = format!("{}?{suffix}", INVOICE.split_once('?').unwrap().0);
        assert!(GiftInvoice::parse(&uri, mainnet).is_err(), "{suffix}");
    }
    assert!(GiftInvoice::parse("dash:?r=https://fixture.invalid/", mainnet).is_err());
}

#[test]
fn a_signing_draft_must_match_the_invoice_and_keep_change_in_the_wallet() {
    use dw_engine::PreparedOutput;

    let invoice = GiftInvoice::parse(INVOICE, dashcore::Network::Mainnet).unwrap();
    let recipient = PreparedOutput {
        address: Some(invoice.address.clone()),
        amount: invoice.duffs,
        is_change: false,
        is_mine: false,
        label: None,
    };
    let change = PreparedOutput {
        address: None,
        amount: 9024,
        is_change: true,
        is_mine: true,
        label: None,
    };
    assert!(invoice.verify(&[recipient.clone(), change.clone()]).is_ok());
    let wrong_amount = PreparedOutput {
        amount: invoice.duffs - 1,
        ..recipient.clone()
    };
    assert!(invoice.verify(&[wrong_amount, change.clone()]).is_err());
    let changed_address = PreparedOutput {
        address: Some("other-address".into()),
        ..recipient.clone()
    };
    assert!(invoice.verify(&[changed_address, change.clone()]).is_err());
    let redirected_change = PreparedOutput {
        is_mine: false,
        ..change.clone()
    };
    assert!(
        invoice
            .verify(&[recipient.clone(), redirected_change])
            .is_err()
    );
    assert!(invoice.verify(&[recipient.clone(), recipient]).is_err());
}

#[test]
fn redemption_links_require_credentialless_public_https_urls() {
    use crate::api::gift_cards::{claim_url, redeem_page};

    for bad in [
        "http://merchant.invalid/claim",
        "https://name:secret@merchant.invalid/claim",
        "https://localhost/claim",
        "https://127.0.0.1/claim",
        "https://[::1]/claim",
        "https://merchant.local/claim",
        "https://merchant.invalid:8443/claim",
        "javascript:alert(1)",
        "https://merchant/claim",
    ] {
        assert!(claim_url(bad).is_none(), "{bad}");
        assert!(redeem_page(Some(bad), Some("CODE-1")).is_none(), "{bad}");
    }
    let host = |link, code| redeem_page(link, code).and_then(|url| url.domain().map(str::to_owned));
    assert_eq!(host(Some("https://a.example/1"), Some("https://b.example/2")).as_deref(), Some("a.example"));
    assert_eq!(host(None, Some(" https://b.example/2 ")).as_deref(), Some("b.example"), "a card that is only a link");
}

const QUOTE_ADDRESS: &str = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";

/// Signing the stored quote needs a read that says PiggyCards awaits
/// payment and does not contradict the quote: a missing or blank `payTo`,
/// the quote's own address or the quote's own invoice passes; any other
/// address or amount, an unreadable invoice or another status blocks.
#[test]
fn signing_the_stored_quote_needs_a_pending_read_that_does_not_contradict_it() {
    let mut confirmed = GiftInvoice::parse(INVOICE, dashcore::Network::Mainnet).unwrap();
    let order = |status: &str, uri: Option<&str>| -> OrderData {
        serde_json::from_value(json!({ "status": status, "orderId": "fixture", "payTo": uri })).unwrap()
    };
    let quote_address_uri = format!("dash:{QUOTE_ADDRESS}");
    for passes in [None, Some(""), Some("  "), Some(QUOTE_ADDRESS), Some(quote_address_uri.as_str()), Some(INVOICE)] {
        let read = order("Payment pending", passes);
        assert!(read.verify_quote(&confirmed).is_ok(), "{passes:?}");
        assert!(read.confirms(Some(&confirmed)), "{passes:?}");
        assert!(!read.contradicts_quote(&confirmed), "{passes:?}");
    }
    for changed in [
        "XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg",
        "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.2",
        "dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg?amount=0.12345678",
        "dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg",
        "dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?label=fixture",
        "dash:not-an-address?amount=0.12345678",
    ] {
        let read = order("Payment pending", Some(changed));
        let err = read.verify_quote(&confirmed).unwrap_err();
        assert!(err.message.contains("invoice changed"), "{changed}: {}", err.message);
        assert!(!read.confirms(Some(&confirmed)), "{changed}");
        assert!(read.contradicts_quote(&confirmed), "{changed}");
    }
    for status in ["Paid", "Processing", "Complete", "Cancelled", "Refunded"] {
        for uri in [None, Some(INVOICE)] {
            let err = order(status, uri).verify_quote(&confirmed).unwrap_err();
            assert!(err.message.contains("no longer awaiting payment"), "{status} {uri:?}: {}", err.message);
            assert!(order(status, uri).contradicts_quote(&confirmed), "{status} {uri:?}");
        }
    }
    assert!(!order("Payment pending", Some(INVOICE)).confirms(None));
    confirmed.duffs += 1;
    assert!(order("Payment pending", Some(INVOICE)).verify_quote(&confirmed).is_err());
    assert!(order("Payment pending", Some(QUOTE_ADDRESS)).verify_quote(&confirmed).is_ok());
    confirmed.duffs -= 1;
    confirmed.address = "previous-address".into();
    assert!(order("Payment pending", Some(INVOICE)).verify_quote(&confirmed).is_err());
    assert!(order("Payment pending", Some(QUOTE_ADDRESS)).verify_quote(&confirmed).is_err());
    assert!(order("Payment pending", None).verify_quote(&confirmed).is_ok());
}

/// Order, quote, payment-ready against PiggyCards' API, whose order reads
/// leave `payTo` out: the invoice from order creation is the stored quote,
/// the view offers Pay, and prepare gets the stored address and amount.
/// Once the quote window closes the view shows it expired and prepare
/// refuses it.
#[test]
fn an_order_whose_reads_omit_pay_to_reaches_a_payable_quote_with_the_stored_invoice() {
    let pending = r#"{"code":200,"message":"OK","data":{"orderId":"fresh-order","status":"Payment pending","cards":[]}}"#;
    let (piggy, server) = mock_piggy(vec![
        Mock {
            request_line: "POST /dash/v1/orders HTTP/1.1",
            authorization: Some("Bearer fixture-token"),
            body: Some(json!({
                "orders":[{"productId":21,"quantity":1,"denomination":25.0,"currency":"USD"}],
                "recipientEmail":"buyer@example.invalid",
                "user":{"name":"none","ip":"192.168.100.1","metadata":{"registeredSince":"2025-07-01","country":"US","state":"CA"}}
            })),
            response: r#"{"id":"fresh-order","payTo":"dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678"}"#,
        },
        get("GET /dash/v1/orders/fresh-order HTTP/1.1", pending),
        get("GET /dash/v1/orders/fresh-order HTTP/1.1", pending),
        get("GET /dash/v1/orders/fresh-order HTTP/1.1", pending),
    ]);
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let (account, access) = ctx.active_session().await.unwrap();
        let created = piggy.create_order(&access, 21, 2500, 1, &account.signup.email).await.unwrap();
        let quote = GiftInvoice::parse(created.pay_to.as_deref().unwrap(), dashcore::Network::Mainnet).unwrap();
        let order = Order {
            view: GiftOrder {
                id: created.id,
                name: "Fixture card".into(),
                cents: 2500,
                quantity: 1,
                expires_at: u64::MAX,
                invoice: Some(quote),
                txid: None,
                payment_unknown: false,
            },
            account: account.key(),
            created_at: 1,
            logo: None,
        };
        ctx.store.write(&[Change::Order(&order)]).await.unwrap();
        state.gift_cards.start_quote(order.key());

        let details = ctx.details(&state, "fresh-order").await.unwrap();
        assert!(details.invoice_verifiable);
        assert_eq!(details.order.expires_at, u64::MAX);
        let signed = ctx.revalidate(&order.view, &account).await.unwrap();
        assert_eq!((signed.address.as_str(), signed.duffs), (QUOTE_ADDRESS, 12_345_678));
        assert!(state.gift_cards.open_quote(&order.key()).is_ok());

        state.gift_cards.quotes().insert(order.key(), tokio::time::Instant::now());
        let expired = state.gift_cards.open_quote(&order.key()).unwrap_err();
        assert!(expired.message.contains("quote expired"), "{}", expired.message);
        assert_eq!(ctx.details(&state, "fresh-order").await.unwrap().order.expires_at, 0);
    });
    server.join().unwrap();
}

#[test]
fn piggy_discount_subtracts_service_fee_in_basis_points() {
    assert_eq!(effective_discount_bps(0.0), -150);
    assert_eq!(effective_discount_bps(1.5), 0);
    assert_eq!(effective_discount_bps(1.0), -50);
    assert_eq!(effective_discount_bps(5.0), 350);
    assert_eq!(effective_discount_bps(6.75), 525);
    assert_eq!(effective_discount_bps(f64::NAN), -150);
}

const PAID_TXID: &str = "abababababababababababababababababababababababababababababababab";

/// A wallet with gift cards enabled and a signed-in account, holding a
/// paid and an unpaid order.
fn paid_and_unpaid_orders(demo: &Demo, session: &Arc<NetworkSession>, wallet: WalletId, piggy: &Piggy) -> Order {
    let state = demo.state();
    let mut ui = crate::settings::read(&state.data_root);
    ui.gift_cards_networks.push("mainnet".into());
    crate::settings::write(&state.data_root, &ui).unwrap();
    let account = Account {
        signup: profile("buyer@example.invalid"),
        user_id: "buyer".into(),
        password: Some(Zeroizing::new("fixture-password".into())),
    };
    let paid = fixture_order("paid-order", &account.key(), 2);
    let unpaid = fixture_order("unpaid-order", &account.key(), 1);
    let signed_in = PiggySession {
        account: account.key(),
        access: AccessToken::new(Zeroizing::new("fixture-token".into()), 3600, 15),
    };
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, piggy, session, wallet);
        ctx.store
            .write(&[
                Change::Account(&account),
                Change::Active(Some(account.key())),
                Change::AutoResume(true),
                Change::Session(Some(&signed_in)),
                Change::Order(&paid),
                Change::Order(&unpaid),
            ])
            .await
            .unwrap();
    });
    dw_engine::test_support::bind_invoice_payment(session, paid.key(), PAID_TXID);
    paid
}

fn order_status(status: &'static str) -> Mock {
    get(
        "GET /dash/v1/orders/paid-order HTTP/1.1",
        format!(r#"{{"code":200,"data":{{"orderId":"paid-order","status":"{status}"}}}}"#).leak(),
    )
}

/// A paid order with no card yet, then one whose broadcast outcome is
/// unknown (PiggyCards still awaits payment, a txid recorded), stay; once
/// PiggyCards reports it complete the order can go.
#[test]
fn a_piggycards_order_with_a_recorded_payment_stays_until_it_is_finished() {
    let (demo, session, wallet) = wallet_session();
    let (piggy, server) = mock_piggy(vec![
        order_status("Paid"),
        order_status("Payment pending"),
        order_status("Complete"),
    ]);
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        for case in ["paid, no card yet", "outcome unknown"] {
            let err = ctx.delete_order(&state, "paid-order").await.unwrap_err();
            assert!(err.message.contains("payment was recorded"), "{case}: {}", err.message);
        }
        ctx.delete_order(&state, "unpaid-order").await.unwrap();
        let book = ctx.store.read().await.unwrap();
        let ids: Vec<_> = book.orders.iter().map(|o| o.view.id.as_str()).collect();
        assert_eq!(ids, ["paid-order"]);
        ctx.delete_order(&state, "paid-order").await.unwrap();
        assert!(ctx.store.read().await.unwrap().orders.is_empty());
    });
    server.join().unwrap();
}

/// The deletion is reserved before the recorded payment is read, so no
/// payment can start between the two.
#[test]
fn a_piggycards_delete_reserves_the_order_before_it_reads_the_payment() {
    let (demo, session, wallet) = wallet_session();
    let piggy = Piggy::at(Url::parse("http://127.0.0.1:1/dash/v1/").unwrap()).unwrap();
    let paid = paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    let (_, epoch) = tauri::async_runtime::block_on(state.session_and_epoch()).unwrap();
    let draft = state
        .sends
        .insert_send_draft(epoch, session.new_tx_draft(wallet).unwrap(), Some(paid.key()))
        .unwrap();
    let _slot = state.sends.reserve_prepared(draft).unwrap();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let err = ctx.delete_order(&state, "paid-order").await.unwrap_err();
        assert!(err.message.contains("active payment"), "{}", err.message);
    });
}

fn unpaid_order_read(pay_to: Option<&str>, status: &str) -> Mock {
    let data = json!({ "orderId": "unpaid-order", "status": status, "payTo": pay_to });
    get(
        "GET /dash/v1/orders/unpaid-order HTTP/1.1",
        json!({ "code": 200, "data": data }).to_string().leak(),
    )
}

/// The order view offers Pay only when a fresh read confirms the invoice
/// as a prepare requires: PiggyCards awaits payment and any payTo it
/// returns is the stored quote's address, or its address and amount.
#[test]
fn the_order_view_offers_pay_only_when_piggycards_confirms_the_invoice() {
    let (demo, session, wallet) = wallet_session();
    let cases = [
        (Some(INVOICE), "Payment pending", true),
        (None, "Payment pending", true),
        (Some(""), "Payment pending", true),
        (Some(QUOTE_ADDRESS), "Payment pending", true),
        (Some("XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg"), "Payment pending", false),
        (Some("dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.2"), "Payment pending", false),
        (Some(INVOICE), "Paid", false),
    ];
    let (piggy, server) = mock_piggy(cases.iter().map(|&(pay_to, status, _)| unpaid_order_read(pay_to, status)).collect());
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        for (pay_to, status, verifiable) in cases {
            let details = ctx.details(&state, "unpaid-order").await.unwrap();
            assert!(details.order.invoice.is_some(), "{pay_to:?} {status}");
            assert_eq!(details.invoice_verifiable, verifiable, "{pay_to:?} {status}");
        }
    });
    server.join().unwrap();
}

#[test]
fn a_paid_piggycards_order_stays_when_piggycards_cannot_be_reached() {
    let (demo, session, wallet) = wallet_session();
    let piggy = Piggy::at(Url::parse("http://127.0.0.1:1/dash/v1/").unwrap()).unwrap();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let err = ctx.delete_order(&state, "paid-order").await.unwrap_err();
        assert!(err.message.contains("payment was recorded"), "{}", err.message);
    });
}

#[test]
fn a_paid_piggycards_order_lists_with_its_payment_after_the_quote_lapses() {
    let (demo, session, wallet) = wallet_session();
    let piggy = Piggy::at(Url::parse("http://127.0.0.1:1/dash/v1/").unwrap()).unwrap();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let listed = ctx.listed().await.unwrap();
        let paid = listed.iter().find(|o| o.id == "paid-order").unwrap();
        assert_eq!(paid.txid.as_deref(), Some(PAID_TXID));
        assert_eq!(paid.expires_at, 0);
        let unpaid = listed.iter().find(|o| o.id == "unpaid-order").unwrap();
        assert_eq!(unpaid.txid, None);
    });
}

/// The orders of a closed wallet, and the account they need, stay in the
/// earlier build's copies until the wallet is open again.
#[cfg(unix)]
#[test]
fn a_closed_wallets_earlier_orders_wait_for_it_to_open() {
    let (demo, session, wallet) = wallet_session();
    let root = tempfile::tempdir().unwrap();
    let os: Arc<dyn OsSecretStore> = Arc::new(MemoryOsStore::default());
    let account = Account {
        signup: profile("legacy@example.invalid"),
        user_id: "legacy-user".into(),
        password: Some(Zeroizing::new("legacy-password".into())),
    };
    let key = account.key();
    let journal = json!([
        { "view": fixture_order("closed-order", &key, 0).view, "account": key, "wallet": wallet.to_string() },
    ]);
    let path = session.data_dir().join("gift-card-orders.json");
    std::fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    demo.ok("unload_wallet", json!({ "walletId": wallet.to_string() }));
    let legacy = super::super::legacy::Secrets::new(root.path(), Arc::clone(&os)).unwrap();
    tauri::async_runtime::block_on(async {
        legacy.save_for_test("piggy-account", &account).await;
        assert!(
            !super::super::legacy::migrate(root.path(), &os, &session)
                .await
                .unwrap()
        );
        assert!(path.exists());
        assert!(!legacy.is_empty_for_test().await);
    });
    demo.ok("load_wallet", json!({ "walletId": wallet.to_string() }));
    let piggy = Piggy::at(Url::parse("http://127.0.0.1:1/dash/v1/").unwrap()).unwrap();
    tauri::async_runtime::block_on(async {
        assert!(
            super::super::legacy::migrate(root.path(), &os, &session)
                .await
                .unwrap()
        );
        let cards = GiftCards::default();
        let ctx = context(&cards, &piggy, &session, wallet);
        let book = ctx.store.read().await.unwrap();
        assert_eq!(book.orders.len(), 1);
        assert_eq!(book.accounts.len(), 1);
        assert!(legacy.is_empty_for_test().await);
        assert!(!path.exists());
    });
}

#[tokio::test]
async fn reopened_order_cannot_relay_when_the_provider_has_cancelled_it() {
    let order = fixture_order("fixture", "account", 0);
    let (provider, server) = mock_piggy(vec![
        get(
            "GET /dash/v1/orders/fixture HTTP/1.1",
            r#"{"code":200,"data":{"orderId":"fixture","status":"Cancelled","payTo":"dash:Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T?amount=0.12345678"}}"#,
        ),
        get(
            "GET /dash/v1/orders/fixture HTTP/1.1",
            r#"{"code":200,"data":{"orderId":"fixture","status":"Payment pending"}}"#,
        ),
    ]);
    let cancelled = provider.order("fixture", "fixture-token").await.unwrap();
    assert!(order.view.still_awaited(&cancelled).is_err());
    let pending = provider.order("fixture", "fixture-token").await.unwrap();
    assert!(
        order.view.still_awaited(&pending).is_ok(),
        "a signed payment can still be relayed when PiggyCards omits payTo"
    );
    server.join().unwrap();
}

#[tokio::test]
async fn the_products_the_mobile_wallets_exclude_are_never_offered() {
    let (piggy, server) = mock_piggy(vec![get(
        "GET /dash/v1/giftcards/US?brandId=174 HTTP/1.1",
        r#"{"code":200,"message":"OK","data":[
            {"id":1,"name":"Xbox Live $25","currency":"USD","price_type":"fixed","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":5},
            {"id":2,"name":"Xbox Game Pass Ultimate","currency":"USD","price_type":"fixed","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":5},
            {"id":3,"name":"Microsoft Store","currency":"USD","price_type":"fixed","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":5}
        ]}"#,
    )]);
    let products = piggy.products("174", "fixture-token").await.unwrap();
    let ids: Vec<_> = products.iter().map(|p| p.id).collect();
    assert_eq!(ids, [3]);
    assert!(!super::excluded("175", "Xbox Live $25"));
    server.join().unwrap();
}

#[test]
fn purchases_are_refused_where_the_system_time_zone_is_in_an_excluded_region() {
    use crate::api::gift_cards::check_region;
    assert!(check_region("Europe/Moscow").is_err());
    assert!(check_region("Asia/Vladivostok").is_err());
    assert!(check_region("America/Havana").is_err());
    assert!(check_region("America/New_York").is_ok());
    assert!(check_region("").is_ok());
}

#[test]
fn signup_needs_the_provider_terms_accepted_before_any_request() {
    let (_demo, session, wallet) = wallet_session();
    let (piggy, server) = mock_piggy(Vec::new());
    let cards = GiftCards::default();
    tauri::async_runtime::block_on(async {
        let ctx = context(&cards, &piggy, &session, wallet);
        let refused = ctx
            .signup("fixture@example.invalid", false)
            .await
            .err()
            .unwrap();
        assert!(refused.message.contains("terms"), "{}", refused.message);
        assert!(matches!(ctx.account_status().await.unwrap(), GiftAccount::SignedOut));
    });
    server.join().unwrap();
}

#[test]
fn a_quote_window_runs_on_the_monotonic_clock_and_ends_at_restart() {
    let cards = GiftCards::default();
    let key = [1; 32];
    assert!(cards.open_quote(&key).is_err(), "no quote since this process started");
    cards.start_quote(key);
    let deadline = cards.open_quote(&key).unwrap();
    let window = deadline - tokio::time::Instant::now();
    assert!(window <= Duration::from_secs(120) && window > Duration::from_secs(110));
    cards.quotes().insert(key, tokio::time::Instant::now());
    assert!(cards.open_quote(&key).is_err(), "a passed deadline stays passed");
    assert!(GiftCards::default().open_quote(&key).is_err(), "a restart forgets the quote");
}

#[tokio::test]
async fn merchant_logo_sources_come_only_from_piggycards_image_urls() {
    let catalog = r#"{"code":200,"data":[
        {"brand_id":45,"image":"https://piggy.cards/image/catalog/groceries.png"},
        {"brand_id":45,"image":"https://piggy.cards/image/catalog/second.png"},
        {"brand_id":88,"image":"http://piggy.cards/image/catalog/books.png"},
        {"brand_id":99,"image":"https://piggy.cards/image/catalog/unlisted.png"}
    ]}"#;
    let (piggy, server) = mock_piggy(vec![
        get("GET /dash/v1/brands/US HTTP/1.1", include_str!("fixtures/brands.json")),
        get("GET /dash/v1/giftcards/US HTTP/1.1", catalog),
    ]);
    let brands = piggy.brands("fixture-token").await.unwrap();
    assert_eq!(brands.len(), 2, "the merchant list is one request");
    let mut sources: Vec<_> = piggy.logo_sources("fixture-token").await.unwrap().into_iter().collect();
    sources.sort();
    let url = |name: &str| Url::parse(&format!("https://piggy.cards/image/catalog/{name}.png")).unwrap();
    assert_eq!(sources, [("45".to_owned(), url("groceries")), ("99".to_owned(), url("unlisted"))]);
    server.join().unwrap();
}

#[test]
fn unmarked_upgraded_account_requires_manual_sign_in_before_auto_resume() {
    let (_demo, session, wallet) = wallet_session();
    let (piggy, server) = mock_piggy(vec![Mock {
        request_line: "POST /dash/v1/login HTTP/1.1",
        authorization: None,
        body: Some(json!({"userId":"legacy-user","password":"legacy-pass"})),
        response: r#"{"access_token":"fixture-token","token_type":"bearer","expires_in":3600}"#,
    }]);
    let cards = GiftCards::default();
    tauri::async_runtime::block_on(async {
        let store = WalletStore::new(Arc::clone(&session), wallet);
        let account = Account {
            signup: profile("legacy@example.invalid"),
            user_id: "legacy-user".into(),
            password: Some(Zeroizing::new("legacy-pass".into())),
        };
        store
            .write(&[
                Change::Account(&account),
                Change::Active(Some(account.key())),
            ])
            .await
            .unwrap();

        let ctx = context(&cards, &piggy, &session, wallet);
        assert!(matches!(
            ctx.account_status().await.unwrap(),
            GiftAccount::CanSignIn {
                auto_resume: false,
                ..
            }
        ));
        assert!(matches!(
            ctx.sign_in(None).await.unwrap(),
            GiftAccount::SignedIn { .. }
        ));
        drop(ctx);

        let restarted = GiftCards::default();
        let ctx = context(&restarted, &piggy, &session, wallet);
        assert!(matches!(
            ctx.account_status().await.unwrap(),
            GiftAccount::SignedIn { .. }
        ));
    });
    server.join().unwrap();
}

/// Only PiggyCards' documented "Payment pending" awaits payment; a bare
/// "pending" is not read as it, so nothing is signed on it.
#[test]
fn only_payment_pending_awaits_payment() {
    use crate::api::gift_cards::GiftOrderStatus;
    for awaiting in ["Payment pending", "payment pending", " PAYMENT PENDING "] {
        assert!(matches!(GiftOrderStatus::from(awaiting), GiftOrderStatus::AwaitingPayment), "{awaiting}");
    }
    let confirmed = GiftInvoice::parse(INVOICE, dashcore::Network::Mainnet).unwrap();
    for other in ["pending", "Pending", "Pending payment", "Awaiting payment"] {
        assert!(matches!(GiftOrderStatus::from(other), GiftOrderStatus::Unknown), "{other}");
        let read: OrderData =
            serde_json::from_value(json!({ "status": other, "orderId": "fixture", "payTo": INVOICE })).unwrap();
        assert!(read.verify_quote(&confirmed).is_err(), "{other}");
    }
}

/// A first broadcast carries the quote's deadline to the network hand-off
/// and is refused once the quote closed; a retry of the recorded payment
/// carries none.
#[test]
fn a_first_broadcast_reaches_the_network_only_inside_the_quote_window() {
    let cards = GiftCards::default();
    let key = [7; 32];
    let closed = cards.first_dispatch_deadline(&key, None).unwrap_err();
    assert!(closed.message.contains("quote expired"), "{}", closed.message);
    cards.start_quote(key);
    let deadline = cards.first_dispatch_deadline(&key, None).unwrap().expect("a first broadcast is bounded");
    assert_eq!(Some(deadline), cards.quote_deadline(&key));
    assert_eq!(cards.first_dispatch_deadline(&key, Some(PAID_TXID)).unwrap(), None);
    cards.quotes().insert(key, tokio::time::Instant::now());
    assert!(cards.first_dispatch_deadline(&key, None).is_err());
    assert_eq!(cards.first_dispatch_deadline(&key, Some(PAID_TXID)).unwrap(), None);
}

/// A quote the wallet can't pay with its fee is refused, as Pay's coin
/// selection would refuse it, with what it needs and what the wallet has;
/// an invoice the estimate can't read is left to the Pay step.
#[test]
fn a_quote_the_wallet_cannot_pay_is_refused_with_what_it_needs() {
    use crate::api::gift_cards::check_affordable;
    use crate::error::ErrorData;
    let (_demo, session, wallet) = wallet_session();
    let quote = GiftInvoice { address: "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV".into(), duffs: 12_345_678 };
    let short = tauri::async_runtime::block_on(check_affordable(&session, wallet, &quote)).unwrap_err();
    assert_eq!(serde_json::to_value(short.code).unwrap(), json!("send.amount_exceeds_balance"));
    match short.data {
        Some(ErrorData::Duffs { needed: Some(needed), available: 0, .. }) => assert!(needed >= 12_345_678, "{needed}"),
        other => panic!("{other:?}"),
    }
    let unreadable = GiftInvoice { address: "not-an-address".into(), duffs: 12_345_678 };
    assert!(tauri::async_runtime::block_on(check_affordable(&session, wallet, &unreadable)).is_ok());
}

/// What the Dash wallet lacks the Shielded balance may pay: the quote
/// passes where a move from Shielded brings what is missing and the room
/// for the payment's fee, and not a duff below.
#[test]
fn a_quote_the_shielded_balance_covers_is_not_refused() {
    use crate::api::gift_cards::{SHIELDED_FEE_ROOM, SMALL_CHANGE, shielded_covers};
    let needed = 12_345_678 + 226;
    assert!(shielded_covers(needed, 0, needed + SHIELDED_FEE_ROOM));
    assert!(!shielded_covers(needed, 0, needed + SHIELDED_FEE_ROOM - 1));
    assert!(shielded_covers(needed, 5_000_000, needed - 5_000_000 + SHIELDED_FEE_ROOM));
    assert!(!shielded_covers(needed, 5_000_000, needed - 5_000_000));
    // A small coin of the Dash wallet's is not counted in.
    assert!(!shielded_covers(needed, SMALL_CHANGE, needed + SHIELDED_FEE_ROOM - 1));
    assert!(shielded_covers(needed, SMALL_CHANGE, needed + SHIELDED_FEE_ROOM));
    assert!(shielded_covers(needed, SMALL_CHANGE + 1, needed - SMALL_CHANGE - 1 + SHIELDED_FEE_ROOM));
    assert!(!shielded_covers(needed, 0, 0));
    assert!(!shielded_covers(u64::MAX, 0, u64::MAX));
}

#[test]
fn barcode_links_are_read_not_fetched() {
    use crate::api::gift_cards::{BarcodeFormat, GiftBarcode};
    let link = "https://piggy.cards/index.php?route=tool/barcode&type=code-128&text=9808 1562-0144";
    let b = GiftBarcode::from_piggy_link(link).unwrap();
    assert_eq!(b, GiftBarcode::new("code128", "980815620144").unwrap());
    assert!(matches!(GiftBarcode::new("QR_CODE", "x"), Some(GiftBarcode { format: BarcodeFormat::Qr, .. })));
    assert!(GiftBarcode::from_piggy_link("https://evil.example/index.php?route=tool/barcode&type=code-128&text=1").is_none());
    assert!(GiftBarcode::from_piggy_link("https://piggy.cards/index.php?route=other&type=code-128&text=1").is_none());
    assert!(matches!(GiftBarcode::new("ean13", "1"), Some(GiftBarcode { format: BarcodeFormat::Other, ref content }) if content == "1"));
    assert!(GiftBarcode::new("code128", " ").is_none());
    let order: OrderData = serde_json::from_str(
        r#"{"orderId":"1","status":"complete","cards":[{"name":"Bean","claimCode":"1","barcodelink":"https://piggy.cards/index.php?route=tool/barcode&type=code-128&text=1"}]}"#,
    )
    .unwrap();
    assert!(order.cards[0].barcode_link.is_some());
    let odd: OrderData =
        serde_json::from_str(r#"{"orderId":"1","status":"complete","cards":[{"name":"Bean","claimCode":"1","barcodelink":{"x":1}}]}"#)
            .unwrap();
    assert_eq!(odd.cards[0].claim_code.as_deref(), Some("1"));
    assert!(odd.cards[0].barcode_link.is_none());
}

/// PiggyCards names only DASH: worth over twice the card at the wallet's own
/// price, an order is refused and not kept. Without that price it passes.
#[test]
fn a_piggycards_order_worth_far_more_than_the_card_is_refused_and_not_kept() {
    let listed = r#"{"code":200,"message":"OK","data":[{"id":21,"name":"Fixture Groceries","currency":"USD","price_type":"option","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":5}]}"#;
    let buy = |id: &str| {
        [
            get("GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1", listed),
            Mock {
                request_line: "POST /dash/v1/orders HTTP/1.1",
                authorization: Some("Bearer fixture-token"),
                body: Some(json!({
                    "orders":[{"productId":21,"quantity":1,"denomination":25.0,"currency":"USD"}],
                    "recipientEmail":"buyer@example.invalid",
                    "user":{"name":"none","ip":"192.168.100.1","metadata":{"registeredSince":"2025-07-01","country":"US","state":"CA"}}
                })),
                response: json!({ "id": id, "payTo": INVOICE }).to_string().leak(),
            },
        ]
    };
    let (piggy, server) = mock_piggy(["dear", "fair", "unpriced"].into_iter().flat_map(buy).collect());
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        // 0.12345678 DASH: $61.73, $49.38, and unknown.
        state.gift_cards.price_dash("USD", 500.0);
        let refused = ctx.create_order(&state, "45", 21, 2500, 1).await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards returned an order that differs from the one asked for.");
        state.gift_cards.price_dash("USD", 400.0);
        assert!(ctx.create_order(&state, "45", 21, 2500, 1).await.unwrap().invoice.is_some());
        state.gift_cards.dash_prices_test.lock().unwrap().clear();
        assert!(ctx.create_order(&state, "45", 21, 2500, 1).await.unwrap().invoice.is_some());
        let book = ctx.store.read().await.unwrap();
        assert!(book.order("dear").is_err());
        assert!(book.order("fair").is_ok() && book.order("unpriced").is_ok());
    });
    server.join().unwrap();
}

/// Several cards are one order at PiggyCards, and its price is held against
/// what they are worth together. What PiggyCards cannot sell is not ordered.
#[test]
fn several_piggycards_cards_are_one_order_with_one_price() {
    let listed = r#"{"code":200,"message":"OK","data":[
        {"id":21,"name":"Fixture Groceries","currency":"USD","price_type":"option","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":3},
        {"id":22,"name":"Fixture Groceries","currency":"USD","price_type":"range","min_denomination":10,"max_denomination":50,"denomination":"","quantity":3}]}"#;
    let list = || get("GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1", listed);
    let order = |id: &str| Mock {
            request_line: "POST /dash/v1/orders HTTP/1.1",
            authorization: Some("Bearer fixture-token"),
            body: Some(json!({
                "orders":[{"productId":21,"quantity":3,"denomination":25.0,"currency":"USD"}],
                "recipientEmail":"buyer@example.invalid",
                "user":{"name":"none","ip":"192.168.100.1","metadata":{"registeredSince":"2025-07-01","country":"US","state":"CA"}}
            })),
            response: json!({ "id": id, "payTo": INVOICE }).to_string().leak(),
        };
    let (piggy, server) = mock_piggy(vec![list(), order("three"), list(), order("one"), list(), list(), list()]);
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        // $61.73: too dear for one card of $25, fair for three.
        state.gift_cards.price_dash("USD", 500.0);
        let order = ctx.create_order(&state, "45", 21, 2500, 3).await.unwrap();
        assert_eq!((order.cents, order.quantity), (7500, 3));
        state.gift_cards.price_dash("USD", 300.0);
        let refused = ctx.create_order(&state, "45", 21, 2500, 3).await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards returned an order that differs from the one asked for.");
        for (product, quantity) in [(21, 4), (21, 0), (22, 2)] {
            let refused = ctx.create_order(&state, "45", product, 2500, quantity).await.err().unwrap();
            assert_eq!(refused.message, "PiggyCards does not have that many of this card. Choose fewer.");
        }
        let book = ctx.store.read().await.unwrap();
        assert!(book.order("one").is_err());
        let kept = &book.order("three").unwrap().view;
        assert_eq!((kept.cents, kept.quantity), (7500, 3));
    });
    server.join().unwrap();
}

#[test]
fn an_order_worth_over_what_piggycards_sells_at_once_is_not_made() {
    let listed = r#"{"code":200,"message":"OK","data":[{"id":21,"name":"Fixture Groceries","currency":"USD","price_type":"option","min_denomination":0,"max_denomination":0,"denomination":"500","quantity":50}]}"#;
    let (piggy, server) = mock_piggy(vec![get("GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1", listed)]);
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let refused = ctx.create_order(&state, "45", 21, 50_000, 6).await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards sells up to $2,500 in one order. Choose fewer cards.");
    });
    server.join().unwrap();
}

/// PiggyCards can send some of an order's cards before the rest.
#[test]
fn cards_already_sent_show_before_the_order_is_complete() {
    let order = |status: &str, cards: serde_json::Value| -> OrderData {
        serde_json::from_value(json!({ "orderId": "1", "status": status, "cards": cards })).unwrap()
    };
    let some = json!([{ "name": "Bean" }, { "name": "Bean", "claimCode": "1" }]);
    let none = json!([{ "name": "Bean", "claimCode": " " }]);
    for (status, cards, shown) in [
        ("Processing", &some, 2),
        ("Partially delivered", &some, 2),
        ("Processing", &none, 0),
        ("Payment pending", &some, 0),
        ("Cancelled", &some, 2),
        ("Cancelled", &none, 0),
        ("Complete", &none, 1),
    ] {
        assert_eq!(order(status, cards.clone()).issued().len(), shown, "{status}");
    }
    for (status, cards, quantity, finished) in [
        ("Complete", &some, 1, true),
        ("Complete", &none, 1, true),
        ("Complete", &some, 2, false),
        ("Complete", &none, 2, false),
        ("Cancelled", &some, 2, true),
        ("Processing", &some, 1, false),
    ] {
        assert_eq!(order(status, cards.clone()).finished(quantity), finished, "{status} {quantity}");
    }
    let both = json!([{ "name": "Bean", "claimLink": "https://redeem.fixture.invalid/1" }, { "name": "Bean", "claimCode": "1" }]);
    assert!(order("Complete", both).finished(2));
    for field in ["claimPin", "barcodelink", "answer"] {
        let alone = |value: &str| json!([{ "name": "Bean", "claimCode": "1" }, { "name": "Bean", field: value }]);
        assert!(order("Complete", alone("1")).finished(2), "{field}");
        assert!(!order("Complete", alone(" ")).finished(2), "{field}");
    }
}

/// An order kept before orders could hold several cards is for one.
#[test]
fn an_order_saved_without_a_quantity_is_for_one_card() {
    let mut saved = serde_json::to_value(fixture_order("old", "account", 1).view).unwrap();
    assert_eq!(saved.as_object_mut().unwrap().remove("quantity"), Some(json!(1)));
    assert_eq!(serde_json::from_value::<GiftOrder>(saved).unwrap().quantity, 1);
}

/// 1.0.2 writes an order for several back without their number.
#[test]
fn piggycards_list_of_cards_gives_back_a_lost_number() {
    let listed = |count: usize| -> OrderData {
        let cards: Vec<_> = (0..count).map(|i| json!({ "name": "Bean", "claimCode": (i == 0).then_some("1") })).collect();
        serde_json::from_value(json!({ "orderId": "1", "status": "Complete", "cards": cards })).unwrap()
    };
    let order = |cents: u32, quantity: u32| GiftOrder { cents, quantity, ..fixture_order("1", "account", 1).view };
    for (cards, cents, kept, quantity) in [(3, 7500, 1, 3), (0, 7500, 1, 1), (1, 2500, 1, 1), (2, 2501, 1, 1), (1, 7500, 3, 3), (4, 7500, 3, 3)] {
        assert_eq!(listed(cards).quantity(&order(cents, kept)), quantity, "{cards} cards for {cents}");
    }
    let lost = order(7500, 1);
    assert!(!listed(3).finished(listed(3).quantity(&lost)), "two of three are still to come");
}

/// 1.0.2 reads an order for three cards and writes it back; this version then
/// shows each card as PiggyCards lists it, and all three once they are there.
#[test]
fn an_order_for_three_cards_rewritten_by_1_0_2_shows_every_card() {
    #[derive(Deserialize, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct EarlierView {
        id: String,
        name: String,
        cents: u32,
        expires_at: u64,
        invoice: Option<GiftInvoice>,
        txid: Option<String>,
        #[serde(default)]
        payment_unknown: bool,
    }
    #[derive(Deserialize, serde::Serialize)]
    struct EarlierOrder {
        view: EarlierView,
        account: String,
        #[serde(default)]
        created_at: u64,
    }

    const PURPOSE: &str = "giftcards.piggy.order";
    let listed = |count: usize| {
        let cards: Vec<_> = (1..=count).map(|i| json!({ "name": "Bean", "claimCode": format!("CODE-{i}") })).collect();
        let answer = json!({ "code": 200, "data": { "orderId": "paid-order", "status": "Complete", "cards": cards } });
        get("GET /dash/v1/orders/paid-order HTTP/1.1", answer.to_string().leak())
    };
    let (piggy, server) = mock_piggy(vec![listed(1), listed(3), listed(3)]);
    let (demo, session, wallet) = wallet_session();
    let mut order = paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    order.view.cents = 7500;
    order.view.quantity = 3;
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        ctx.store.write(&[Change::Order(&order)]).await.unwrap();
        assert_eq!(ctx.store.read().await.unwrap().order("paid-order").unwrap().view.quantity, 3);

        let key = format!("{PURPOSE}.{}", hex::encode(order.key()));
        let rows = session.gift_card_rows(wallet).await.unwrap();
        let sealed = &rows.iter().find(|(k, _)| *k == key).unwrap().1;
        let bytes = session.vault().open_wallet_data(&wallet.0, PURPOSE, sealed.as_bytes()).unwrap();
        let earlier: EarlierOrder = serde_json::from_slice(&bytes).unwrap();
        let bytes = serde_json::to_vec(&earlier).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("quantity"));
        let sealed = session.vault().seal_wallet_data(&wallet.0, PURPOSE, &bytes).unwrap();
        session.write_gift_card_rows(vec![(wallet, key, Some(String::from_utf8(sealed).unwrap()))]).await.unwrap();
        assert_eq!(ctx.store.read().await.unwrap().order("paid-order").unwrap().view.quantity, 1);

        for (quantity, codes) in [(1, &["CODE-1"][..]), (3, &["CODE-1", "CODE-2", "CODE-3"][..])] {
            let details = ctx.details(&state, "paid-order").await.unwrap();
            let shown: Vec<_> = details.cards.iter().map(|c| c.code.as_deref().unwrap()).collect();
            assert_eq!(shown, codes);
            assert_eq!((details.order.quantity, details.order.cents), (quantity, 7500));
            assert_eq!(details.order.txid.as_deref(), Some(PAID_TXID));
        }
        ctx.delete_order(&state, "paid-order").await.unwrap();
    });
    server.join().unwrap();
}

/// An order PiggyCards took but whose answer never came is not in the wallet:
/// only the one from the next press can be paid.
#[test]
fn an_order_without_an_answer_leaves_only_the_next_one_to_pay() {
    let listed = r#"{"code":200,"message":"OK","data":[{"id":21,"name":"Fixture Groceries","currency":"USD","price_type":"option","min_denomination":0,"max_denomination":0,"denomination":"25","quantity":3}]}"#;
    let list = || get("GET /dash/v1/giftcards/US?brandId=45 HTTP/1.1", listed);
    let order = |response: &'static str| Mock {
        request_line: "POST /dash/v1/orders HTTP/1.1",
        authorization: Some("Bearer fixture-token"),
        body: Some(json!({
            "orders":[{"productId":21,"quantity":2,"denomination":25.0,"currency":"USD"}],
            "recipientEmail":"buyer@example.invalid",
            "user":{"name":"none","ip":"192.168.100.1","metadata":{"registeredSince":"2025-07-01","country":"US","state":"CA"}}
        })),
        response,
    };
    let (piggy, server) = mock_piggy(vec![
        list(),
        order(""),
        list(),
        order(json!({ "id": "second", "payTo": INVOICE }).to_string().leak()),
    ]);
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let ids = async || -> Vec<String> { ctx.listed().await.unwrap().into_iter().map(|o| o.id).collect() };
        let before = ids().await;
        assert!(ctx.create_order(&state, "45", 21, 2500, 2).await.is_err());
        assert_eq!(ids().await, before);
        ctx.create_order(&state, "45", 21, 2500, 2).await.unwrap();
        let added: Vec<String> = ids().await.into_iter().filter(|id| !before.contains(id)).collect();
        assert_eq!(added, ["second"]);
    });
    server.join().unwrap();
}

/// The same for a price that comes only when the order is opened.
#[test]
fn a_late_piggycards_price_far_above_the_card_is_not_kept() {
    let (piggy, server) = mock_piggy(vec![
        unpaid_order_read(Some(INVOICE), "Payment pending"),
        unpaid_order_read(Some(INVOICE), "Payment pending"),
        unpaid_order_read(Some(INVOICE), "Payment pending"),
    ]);
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let mut order = ctx.store.read().await.unwrap().order("unpaid-order").unwrap().clone();
        order.view.invoice = None;
        ctx.store.write(&[Change::Order(&order)]).await.unwrap();
        state.gift_cards.start_quote(order.key());
        state.gift_cards.price_dash("USD", 500.0);
        let refused = ctx.details(&state, "unpaid-order").await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards changed this order's price.");
        assert!(ctx.store.read().await.unwrap().order("unpaid-order").unwrap().view.invoice.is_none());
        // $12.35: too little for several cards of $25 together.
        state.gift_cards.price_dash("USD", 100.0);
        order.view.quantity = 2;
        ctx.store.write(&[Change::Order(&order)]).await.unwrap();
        let refused = ctx.details(&state, "unpaid-order").await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards changed this order's price.");
        order.view.quantity = 1;
        ctx.store.write(&[Change::Order(&order)]).await.unwrap();
        assert!(ctx.details(&state, "unpaid-order").await.unwrap().invoice_verifiable);
    });
    server.join().unwrap();
}

/// A price kept while the wallet had none of its own is compared before it
/// is signed, once there is one.
#[test]
fn a_kept_piggycards_price_is_compared_before_it_is_signed() {
    let (piggy, server) = mock_piggy((0..5).map(|_| unpaid_order_read(Some(INVOICE), "Payment pending")).collect());
    let (demo, session, wallet) = wallet_session();
    paid_and_unpaid_orders(&demo, &session, wallet, &piggy);
    let state = demo.state();
    tauri::async_runtime::block_on(async {
        let ctx = context(&state.gift_cards, &piggy, &session, wallet);
        let (order, account) = ctx.order("unpaid-order").await.unwrap();
        assert!(ctx.invoice_to_sign(&state, &order.view, &account).await.is_ok(), "no price to compare with");
        state.gift_cards.price_dash("USD", 500.0);
        let refused = ctx.invoice_to_sign(&state, &order.view, &account).await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards asks for far more DASH than this card is worth. Get a new price.");
        state.gift_cards.price_dash("USD", 400.0);
        assert!(ctx.invoice_to_sign(&state, &order.view, &account).await.is_ok());
        // $49.38: a price for fewer than five cards of $25, but not than three.
        let several = |quantity: u32| GiftOrder { cents: 2500 * quantity, quantity, ..order.view.clone() };
        let refused = ctx.invoice_to_sign(&state, &several(5), &account).await.err().unwrap();
        assert_eq!(refused.message, "PiggyCards returned an order that differs from the one asked for.");
        assert!(ctx.invoice_to_sign(&state, &several(3), &account).await.is_ok());
    });
    server.join().unwrap();
}
