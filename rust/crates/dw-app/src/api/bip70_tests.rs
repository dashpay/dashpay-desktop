use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::thread;

use dashcore::Address;
use dw_bip70::testkit::{TestPki, details, unsigned};
use dw_bip70::Message;
use serde_json::{Value, json};

use super::*;
use crate::api::send::uri::{UriParse, UriRejected, parse_payment_uri, parse_plain_payment_uri};
use crate::ipc_tests::Demo;

const REGTEST_A: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const REGTEST_B: &str = "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A";

fn addr(s: &str) -> Address {
    Address::from_str(s).unwrap().require_network(Network::Regtest).unwrap()
}

/// What the stub server answers one request with.
#[derive(Clone)]
struct Reply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    location: Option<String>,
    /// Promise more body than is sent, then close: a 2xx cut off mid-body.
    cut_short: bool,
}

impl Reply {
    fn ok(content_type: &'static str, body: Vec<u8>) -> Reply {
        Reply {
            status: 200,
            content_type,
            body,
            location: None,
            cut_short: false,
        }
    }
}

/// One request the stub received.
#[derive(Clone, Debug)]
struct Seen {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        (self.headers.iter())
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A loopback URL nothing listens on.
fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

/// A loopback HTTP server answering requests in order with `replies`.
fn stub(replies: Vec<Reply>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = Vec::new();
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                headers.push((k.trim().to_owned(), v.trim().to_owned()));
            }
            let len = (headers.iter())
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, v)| v.parse().unwrap());
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            log.lock().unwrap().push(Seen {
                line: line.trim_end().to_owned(),
                headers,
                body,
            });
            let mut head = format!(
                "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                reply.status,
                reply.content_type,
                reply.body.len() + if reply.cut_short { 1_000 } else { 0 }
            );
            if let Some(location) = &reply.location {
                head.push_str(&format!("Location: {location}\r\n"));
            }
            head.push_str("\r\n");
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&reply.body).unwrap();
        }
    });
    (base, seen)
}

fn now() -> u64 {
    now_secs()
}

/// A regtest demo with a vault, a wallet, and `pki`'s root trusted.
fn demo_with_wallet(pki: &TestPki) -> (Demo, String) {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.state().bip70.trust_for_tests(vec![pki.root_der().to_vec()]);
    (demo, created["walletId"].as_str().unwrap().to_owned())
}

fn signed_request(pki: &TestPki, payment_url: Option<&str>) -> Vec<u8> {
    let (a, b) = (addr(REGTEST_A), addr(REGTEST_B));
    pki.sign(&details(
        "test",
        &[(&a, 150_000), (&b, 2_000)],
        Some(now() + 600),
        payment_url,
    ))
}

fn open(demo: &Demo, uri: &str) -> Value {
    demo.ok("bip70_open", json!({ "uri": uri }))
}

#[test]
fn a_signed_request_is_fetched_verified_and_shown() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let request = signed_request(&pki, Some("https://pay.merchant.example/ack"));
    let (base, seen) = stub(vec![Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request)]);
    // BIP72: the request wins over the URI's own address and amount.
    let uri = format!("dash:{REGTEST_B}?amount=9&r={base}/pr/42");
    let opened = open(&demo, &uri);
    assert_eq!(opened["kind"], "ready", "{opened}");
    let r = &opened["request"];
    assert_eq!(r["merchant"], json!({ "kind": "verified", "name": "Sticker Shop Ltd" }));
    assert_eq!(r["requestHost"], "127.0.0.1");
    assert_eq!(r["memo"], "Order #42 for 2 stickers");
    assert_eq!(
        r["outputs"],
        json!([
            { "address": REGTEST_A, "amount": 150_000 },
            { "address": REGTEST_B, "amount": 2_000 },
        ])
    );
    assert_eq!(r["total"], 152_000);
    assert!(r["expiresAt"].as_u64().unwrap() > now());
    assert_eq!(r["paidTxid"], Value::Null);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].line, "GET /pr/42 HTTP/1.1");
    assert_eq!(seen[0].header("accept"), Some("application/dash-paymentrequest"));
    assert!(seen[0].header("user-agent").unwrap().starts_with("DashPayDesktop/"));
}

#[test]
fn verification_failures_come_back_as_data_without_a_fallback() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let mut tampered = dw_bip70::PaymentRequest::decode(signed_request(&pki, None).as_slice()).unwrap();
    let sig = tampered.signature.as_mut().unwrap();
    sig[10] ^= 0x40;
    let a = addr(REGTEST_A);
    let mainnet = pki.sign(&details("main", &[(&a, 10_000)], None, None));
    let (base, _) = stub(vec![
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, tampered.encode_to_vec()),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, mainnet),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, TestPki::new("Other Root Ltd").sign(&details("test", &[(&a, 10_000)], None, None))),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, TestPki::expired("Old").sign(&details("test", &[(&a, 10_000)], None, None))),
    ]);
    let uri = format!("dash:{REGTEST_A}?r={base}/pr");
    let failed = |reason: Value| json!({ "kind": "failed", "reason": reason, "fallback": null });
    assert_eq!(open(&demo, &uri), failed(json!({ "kind": "badSignature" })));
    assert_eq!(
        open(&demo, &uri),
        failed(json!({ "kind": "wrongNetwork", "requested": "main" }))
    );
    // A chain to a root that is not trusted.
    assert_eq!(
        open(&demo, &uri),
        failed(json!({ "kind": "untrustedCertificate", "expired": false }))
    );
    // A leaf that expired: said as such.
    assert_eq!(
        open(&demo, &uri),
        failed(json!({ "kind": "untrustedCertificate", "expired": true }))
    );
}

#[test]
fn only_a_merchant_that_does_not_answer_leaves_the_uris_own_address() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let uri = |base: &str| format!("dash:{REGTEST_A}?amount=0.5&label=Shop&r={base}/pr");
    // Nothing listening: the address is offered.
    let (base, _) = stub(vec![]);
    let fallback = json!({ "address": REGTEST_A, "amount": 50_000_000, "label": "Shop", "message": null, "memo": null });
    assert_eq!(
        open(&demo, &uri(&base)),
        json!({ "kind": "failed", "reason": { "kind": "fetchFailed" }, "fallback": fallback })
    );
    // Any answer that is not a request can be an order already paid: no
    // address to pay it again. A status, another media type, a redirect to
    // http, a redirect to a server that does not answer, a body cut off
    // after a 2xx.
    let too_big = vec![0u8; dw_bip70::MAX_MESSAGE_BYTES + 1];
    let (base, _) = stub(vec![
        Reply {
            status: 410,
            content_type: "text/plain",
            body: b"paid".to_vec(),
            location: None,
            cut_short: false,
        },
        Reply::ok("text/html", b"<html>".to_vec()),
        Reply {
            status: 302,
            content_type: "text/plain",
            body: Vec::new(),
            location: Some("http://merchant.example/pr".into()),
            cut_short: false,
        },
        Reply {
            status: 302,
            content_type: "text/plain",
            body: Vec::new(),
            location: Some(format!("{}/pr", closed_port())),
            cut_short: false,
        },
        Reply {
            cut_short: true,
            ..Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, signed_request(&pki, None)[..40].to_vec())
        },
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, too_big),
    ]);
    for _ in 0..5 {
        assert_eq!(
            open(&demo, &uri(&base)),
            json!({ "kind": "failed", "reason": { "kind": "fetchFailed" }, "fallback": null })
        );
    }
    assert_eq!(
        open(&demo, &uri(&base)),
        json!({ "kind": "failed", "reason": { "kind": "tooLarge" }, "fallback": null })
    );
    // No address, or one of another network: nothing to fall back to.
    let (base, _) = stub(vec![]);
    let nothing = open(&demo, &format!("dash:?r={base}/pr"));
    assert_eq!(nothing["fallback"], Value::Null);
    assert_eq!(nothing["reason"]["kind"], "fetchFailed");
    // An http request URL is refused before any fetch, and offers no
    // address either: the link is not one this wallet pays.
    let insecure = open(&demo, &format!("dash:{REGTEST_A}?r=http://merchant.example/pr"));
    assert_eq!(
        insecure,
        json!({ "kind": "failed", "reason": { "kind": "insecureUrl" }, "fallback": null })
    );
    assert_eq!(
        open(&demo, "bitcoin:?r=https://merchant.example/pr")["reason"]["kind"],
        "invalidLink"
    );
}

#[test]
fn a_redirected_request_shows_the_host_that_served_it() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let (served, _) = stub(vec![Reply::ok(
        dw_bip70::REQUEST_MEDIA_TYPE,
        pki.sign(&details("test", &[(&addr(REGTEST_A), 10_000)], None, None)),
    )]);
    let served = served.replace("127.0.0.1", "localhost");
    let (redirect, _) = stub(vec![Reply {
        status: 302,
        content_type: "text/plain",
        body: Vec::new(),
        location: Some(format!("{served}/pr")),
        cut_short: false,
    }]);
    let opened = open(&demo, &format!("dash:?r={redirect}/out"));
    assert_eq!(opened["kind"], "ready", "{opened}");
    assert_eq!(opened["request"]["requestHost"], "localhost");
}

#[test]
fn redirects_are_limited() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let hop = |n: u32| Reply {
        status: 302,
        content_type: "text/plain",
        body: Vec::new(),
        location: Some(format!("/hop{n}")),
        cut_short: false,
    };
    // Four redirects before the request: one too many.
    let (base, seen) = stub(vec![
        hop(1),
        hop(2),
        hop(3),
        hop(4),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, signed_request(&pki, None)),
    ]);
    let opened = open(&demo, &format!("dash:?r={base}/pr"));
    assert_eq!(opened["reason"]["kind"], "fetchFailed", "{opened}");
    assert_eq!(seen.lock().unwrap().len(), 4);
}

#[test]
fn the_payment_and_ack_round_trip_through_the_merchant() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let ack_for = |payment: dw_bip70::Payment| {
        dw_bip70::PaymentAck {
            payment,
            memo: Some("Thank you! Order #42 is paid.".into()),
        }
        .encode_to_vec()
    };
    let (ack_base, posted) = stub(vec![Reply::ok(
        dw_bip70::ACK_MEDIA_TYPE,
        ack_for(dw_bip70::Payment::default()),
    )]);
    let request = signed_request(&pki, Some(&format!("{ack_base}/ack")));
    let (base, _) = stub(vec![Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request)]);
    let opened = open(&demo, &format!("dash:?r={base}/pr"));
    let id = opened["request"]["id"].as_str().unwrap().to_owned();
    let state = demo.state();
    let open_request = state.bip70.get(&id).unwrap();
    let tx = vec![0x02, 0x00, 0xde, 0xad, 0xbe, 0xef];
    let ack = tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        notify(&state, &session, &open_request, wallet.parse().unwrap(), &"ab".repeat(32), tx.clone()).await
    });
    assert_eq!(
        ack,
        Bip70Ack::Acknowledged {
            memo: Some("Thank you! Order #42 is paid.".into())
        }
    );
    let posted = posted.lock().unwrap();
    assert_eq!(posted[0].line, "POST /ack HTTP/1.1");
    assert_eq!(posted[0].header("content-type"), Some("application/dash-payment"));
    assert_eq!(posted[0].header("accept"), Some("application/dash-paymentack"));
    let payment = dw_bip70::Payment::decode(posted[0].body.as_slice()).unwrap();
    assert_eq!(payment.transactions, vec![tx]);
    assert_eq!(payment.merchant_data.as_deref(), Some(&b"order-42"[..]));
    assert_eq!(payment.refund_to.len(), 1);
    assert_eq!(payment.refund_to[0].amount, Some(152_000));
    // The refund goes to one of this wallet's fresh receive addresses.
    let refund = Address::from_script(
        &dashcore::ScriptBuf::from_bytes(payment.refund_to[0].script.clone()),
        Network::Regtest,
    )
    .unwrap();
    let book = demo.ok("address_book", json!({ "walletId": wallet, "purpose": "receive" }));
    assert!(
        book.as_array().unwrap().iter().any(|e| e["address"] == refund.to_string()),
        "{book}"
    );
}

#[test]
fn a_merchant_that_does_not_acknowledge_leaves_the_payment_sent() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let (ack_base, _) = stub(vec![
        Reply {
            status: 502,
            content_type: "text/plain",
            body: b"bad gateway".to_vec(),
            location: None,
            cut_short: false,
        },
        Reply::ok(dw_bip70::ACK_MEDIA_TYPE, vec![0xff, 0xff]),
    ]);
    let request = signed_request(&pki, Some(&format!("{ack_base}/ack")));
    let (base, _) = stub(vec![Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request)]);
    let opened = open(&demo, &format!("dash:?r={base}/pr"));
    let state = demo.state();
    let open_request = state.bip70.get(opened["request"]["id"].as_str().unwrap()).unwrap();
    for _ in 0..2 {
        let ack = tauri::async_runtime::block_on(async {
            let session = state.session().await.unwrap();
            notify(&state, &session, &open_request, wallet.parse().unwrap(), &"ab".repeat(32), vec![1]).await
        });
        assert_eq!(ack, Bip70Ack::NotAcknowledged);
    }
    // No payment URL: nobody to tell.
    let mut no_url = open_request.clone();
    no_url.request.payment_url = None;
    let ack = tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        notify(&state, &session, &no_url, wallet.parse().unwrap(), &"ab".repeat(32), vec![1]).await
    });
    assert_eq!(ack, Bip70Ack::NoPaymentUrl);
}

/// A restart in the middle of the flow never yields a second payment for
/// the same order: the engine's durable record of the order key (written
/// before the broadcast's hand-off) survives the session, and the request
/// fetched again after it reads as paid and refuses a draft and a prepare.
#[test]
fn a_restart_after_the_broadcast_record_refuses_a_second_payment() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let request = signed_request(&pki, Some("https://pay.merchant.example/ack"));
    let (base, _) = stub(vec![
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request.clone()),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request),
    ]);
    let uri = format!("dash:?r={base}/pr");
    let first = open(&demo, &uri);
    let id = first["request"]["id"].as_str().unwrap().to_owned();
    let draft = demo.ok("bip70_draft", json!({ "walletId": wallet, "requestId": id }));
    let state = demo.state();
    let key = state.bip70.get(&id).unwrap().key;
    let txid = "11".repeat(32);
    // What `broadcast_invoice` writes before the hand-off.
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        dw_engine::test_support::bind_invoice_payment(&session, key, &txid);
    });
    // The draft open before the record is refused at prepare.
    demo.err(
        "draft_prepare",
        json!({ "draft": draft, "grantId": "unused" }),
        "uri.payment_request_paid",
    );

    // The restart: the session closes and opens again from disk, and the
    // app's open requests are gone.
    assert_eq!(demo.ok("close_network", json!({})), true);
    state.bip70.lock().1.clear();
    demo.open();
    let again = open(&demo, &uri);
    assert_eq!(again["kind"], "ready", "{again}");
    assert_eq!(again["request"]["paidTxid"], txid);
    demo.err(
        "bip70_draft",
        json!({ "walletId": wallet, "requestId": again["request"]["id"] }),
        "uri.payment_request_paid",
    );
}

#[test]
fn an_expired_or_closed_request_is_not_drafted() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let a = addr(REGTEST_A);
    let raw = unsigned(&details("test", &[(&a, 10_000)], Some(now() + 600), None));
    let state = demo.state();
    let mut request = dw_bip70::verify_request_with_roots(
        &raw,
        Network::Regtest,
        now(),
        &[],
        UrlPolicy::HttpsOnly,
    )
    .unwrap();
    request.expires = Some(now() - 1);
    let id = state.bip70.insert(request.order_key("https://r"), Network::Regtest, request);
    demo.err(
        "bip70_draft",
        json!({ "walletId": wallet, "requestId": id }),
        "uri.payment_request_expired",
    );
    demo.err(
        "bip70_draft",
        json!({ "walletId": wallet, "requestId": "r999" }),
        "uri.payment_request_changed",
    );
    // A request verified for another network is not paid on this one.
    let mut other = dw_bip70::verify_request_with_roots(
        &raw,
        Network::Regtest,
        now(),
        &[],
        UrlPolicy::HttpsOnly,
    )
    .unwrap();
    other.merchant_data = Some(b"other".to_vec());
    let id = state.bip70.insert(other.order_key("https://r"), Network::Testnet, other);
    demo.err(
        "bip70_draft",
        json!({ "walletId": wallet, "requestId": id }),
        "uri.payment_request_changed",
    );
}

#[test]
fn a_draft_prepares_exactly_the_requests_outputs() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let (base, _) = stub(vec![Reply::ok(
        dw_bip70::REQUEST_MEDIA_TYPE,
        signed_request(&pki, None),
    )]);
    let opened = open(&demo, &format!("dash:?r={base}/pr"));
    let id = opened["request"]["id"].as_str().unwrap().to_owned();
    let draft = demo.ok("bip70_draft", json!({ "walletId": wallet, "requestId": id }));
    // The renderer writes other recipients; the prepare writes the
    // request's back before it signs (and this empty wallet cannot pay).
    demo.ok(
        "draft_set_recipients",
        json!({ "draft": draft, "recipients": [{ "address": REGTEST_B, "amount": 1_000_000, "subtractFeeFromAmount": true, "label": null, "message": null }], "payee": null, "acceptEarlier": [] }),
    );
    let e = demo.call("draft_prepare", json!({ "draft": draft, "grantId": "unused" })).unwrap_err();
    assert_eq!(e["code"], "send.amount_exceeds_balance", "{e}");
    let state = demo.state();
    let d = state.sends.draft(draft.as_u64().unwrap()).unwrap();
    assert_eq!(
        dw_engine::test_support::draft_recipients(&d),
        vec![
            (REGTEST_A.to_owned(), 150_000, false),
            (REGTEST_B.to_owned(), 2_000, false)
        ]
    );
    // A plain draft cannot be broadcast as the request's payment.
    let plain = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
    demo.err(
        "bip70_broadcast",
        json!({ "requestId": id, "draft": plain, "prepared": 1 }),
        "uri.payment_request_changed",
    );
}

fn out(address: Option<&str>, amount: u64, is_change: bool, is_mine: bool) -> PreparedOutput {
    PreparedOutput {
        address: address.map(str::to_owned),
        amount,
        is_change,
        is_mine,
        label: None,
    }
}

#[test]
fn the_signed_outputs_must_be_the_requests() {
    let a = addr(REGTEST_A);
    let b = addr(REGTEST_B);
    let raw = unsigned(&details("test", &[(&a, 150_000), (&b, 2_000)], None, None));
    let request =
        dw_bip70::verify_request_with_roots(&raw, Network::Regtest, now(), &[], UrlPolicy::HttpsOnly)
            .unwrap();
    let open = OpenRequest {
        id: "r1".into(),
        key: [0; 32],
        network: Network::Regtest,
        request,
        provider: None,
        answered_at: tokio::time::Instant::now(),
    };
    let change = out(Some("yChange"), 5_000, true, true);
    let pa = out(Some(REGTEST_A), 150_000, false, false);
    let pb = out(Some(REGTEST_B), 2_000, false, false);
    assert!(check_outputs(&open, &[pb.clone(), change.clone(), pa.clone()]).is_ok());
    assert!(check_outputs(&open, &[pa.clone(), pb.clone()]).is_ok());
    // A missing, short, extra or self-paying output.
    assert!(check_outputs(&open, &[pa.clone(), change.clone()]).is_err());
    assert!(check_outputs(&open, &[pa.clone(), out(Some(REGTEST_B), 1_999, false, false)]).is_err());
    assert!(check_outputs(&open, &[pa.clone(), pb.clone(), out(Some(REGTEST_A), 1, false, false)]).is_err());
    assert!(check_outputs(&open, &[pa.clone(), out(Some(REGTEST_B), 2_000, false, true)]).is_err());
    assert!(check_outputs(&open, &[pa, pb, out(None, 0, false, false)]).is_err());
}

#[test]
fn request_links_read_dash_and_pay_with_r() {
    let (r, fallback) =
        request_link("regtest", &format!("pay:{REGTEST_A}?amount=1&r=https%3A%2F%2Fm.example%2Fpr"))
            .unwrap();
    assert_eq!(r, "https://m.example/pr");
    assert_eq!(fallback.unwrap().amount, Some(100_000_000));
    // A mainnet address on regtest is no fallback.
    let (_, fallback) =
        request_link("regtest", "dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg?r=https://m.example/pr").unwrap();
    assert_eq!(fallback, None);
    assert_eq!(request_link("regtest", &format!("dash:{REGTEST_A}")), None);
    assert_eq!(request_link("regtest", "bitcoin:?r=https://m.example/pr"), None);
    assert_eq!(request_link("regtest", "https://m.example/pr"), None);
    assert_eq!(request_host("https://pay.m.example:8443/x"), Some("pay.m.example".into()));
    assert_eq!(request_host("nope"), None);
}

/// BIP21: a `req-` key the wallet does not know must not be acted on. A
/// link with one is no payment request and leaves no address to pay: it
/// is refused as dash-qt refuses the plain URI. That holds for the key as
/// dash-qt reads it too: after an `&` before the `?`, or with an escape the
/// iOS-style parser cannot decode. dash-qt's own `req-` keys still read as a
/// request; `req-r` does not, as dash-qt refuses it.
#[test]
fn an_unknown_required_key_is_no_request_and_no_fallback() {
    let unparsable = UriParse::Rejected { reason: UriRejected::Unparsable };
    let not_dash = UriParse::Rejected { reason: UriRejected::NotDashUri };
    for uri in [
        format!("dash:{REGTEST_A}?amount=0.5&req-foo=1&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}?req-foo=1&amount=0.5&r=https%3A%2F%2Fm.example%2Fpr"),
        "dash:?r=https://m.example/pr&req-flux=1".to_owned(),
        format!("dash:{REGTEST_A}?amount=0.5&req-user=bob&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}&?req-foo=1&amount=0.5&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}&x=1?req-foo=1&amount=0.5&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}?amount=0.5&%72eq-foo%FF=1&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}?amount=0.5&req%2Dfoo=1&r=https://m.example/pr"),
        format!("dash:{REGTEST_A}?amount=0.5&req-r=https://m.example/pr"),
    ] {
        assert_eq!(parse_payment_uri("regtest", &uri).unwrap(), unparsable, "{uri}");
        assert_eq!(request_link("regtest", &uri), None, "{uri}");
        let pay = uri.replacen("dash:", "pay:", 1);
        assert_eq!(parse_payment_uri("regtest", &pay).unwrap(), not_dash, "{pay}");
        assert_eq!(request_link("regtest", &pay), None, "{pay}");
    }
    let known = format!(
        "dash:{REGTEST_A}?req-amount=0.5&req-label=Shop&req-message=hi&req-IS=1&r=https://m.example/pr"
    );
    assert!(matches!(
        parse_payment_uri("regtest", &known).unwrap(),
        UriParse::PaymentRequest { .. }
    ));
    let (r, fallback) = request_link("regtest", &known).unwrap();
    assert_eq!(r, "https://m.example/pr");
    assert_eq!(fallback.unwrap().amount, Some(50_000_000));

    // The merchant does not answer: no request, and no address to pay.
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, _) = demo_with_wallet(&pki);
    let (base, seen) = stub(vec![]);
    for uri in [
        format!("dash:{REGTEST_A}?amount=0.5&req-foo=1&r={base}/pr"),
        format!("dash:{REGTEST_A}&?req-foo=1&amount=0.5&r={base}/pr"),
        format!("dash:{REGTEST_A}&x=1?req-foo=1&amount=0.5&r={base}/pr"),
        format!("dash:{REGTEST_A}?amount=0.5&%72eq-foo%FF=1&r={base}/pr"),
    ] {
        assert_eq!(
            open(&demo, &uri),
            json!({ "kind": "failed", "reason": { "kind": "invalidLink" }, "fallback": null }),
            "{uri}"
        );
    }
    assert!(seen.lock().unwrap().is_empty());
}

/// A link is a payment request only where the plain handler (main's whole
/// answer for a link) accepts it, or refuses it as its own BIP70 case: an
/// `r` beside an address not valid on the network. The fallback is exactly
/// what the plain handler accepted, and a link that is no request gets the
/// plain handler's answer. `pay:` is checked as the `dash:` link it reads as.
#[test]
fn a_request_is_offered_only_where_the_plain_handler_takes_the_link() {
    const U: &str = "https://m.example/pr";
    let a = REGTEST_A;
    let rows: Vec<(String, bool)> = vec![
        (format!("dash:{a}?amount=0.5&r={U}"), true),
        (format!("pay:{a}?amount=0.5&r={U}"), true),
        (format!("DASH:{a}?r={U}"), true),
        (format!("dash:?r={U}"), true),
        (format!("dash:XwnLY9Tf7Zsef8gMGL2fhWA9ZmMjt4KPwg?amount=1&r={U}"), true),
        (format!("dash:{a}?amount=0.5&r=https%3A%2F%2Fm.example%2Fpr"), true),
        // `&` before `?`.
        (format!("dash:{a}&?req-foo=1&amount=0.5&r={U}"), false),
        (format!("dash:{a}&x=1?req-foo=1&amount=0.5&r={U}"), false),
        (format!("dash:{a}&x=1?amount=0.5&r={U}"), true),
        (format!("dash:{a}&amount=0.5&r={U}"), false),
        (format!("pay:{a}&?req-foo=1&amount=0.5&r={U}"), false),
        (format!("pay:{a}&x=1?amount=0.5&r={U}"), true),
        // Percent-escapes in keys.
        (format!("dash:{a}?amount=0.5&%72={U}"), true),
        (format!("dash:{a}?amount=0.5&req%2Dfoo=1&r={U}"), false),
        (format!("dash:{a}?req-%61mount=0.5&r={U}"), true),
        (format!("dash:{a}?amount=0.5&%72eq-foo%FF=1&r={U}"), false),
        (format!("dash:{a}?label=50%&r=https%3A%2F%2Fm.example%2Fpr"), false),
        // Non-UTF-8.
        (format!("dash:{a}?amount=0.5&%FFx=1&r={U}"), true),
        (format!("dash:{a}?amount=0.5&req-%FF=1&r={U}"), false),
        (format!("dash:{a}?label=%FF&r={U}"), true),
        // Duplicate keys.
        (format!("dash:{a}?amount=0.5&amount=0.7&r={U}"), true),
        (format!("dash:{a}?r=https://other.example/pr&r={U}"), true),
        (format!("dash:{a}?r={U}&r="), false),
        (format!("dash:{a}?req-foo=1&req-foo=2&r={U}"), false),
        (format!("dash:{a}?req-label=x&req-label=y&r={U}"), true),
        // `#` fragments.
        (format!("dash:{a}?amount=0.5&r={U}#&req-foo=1"), false),
        (format!("dash:{a}?amount=0.5#&r={U}"), false),
        (format!("dash:{a}?amount=0.5&r={U}#frag"), false),
        (format!("dash:{a}#?r={U}"), false),
        // Other refusals.
        (format!("dash:{a}?amount=-1&r={U}"), false),
        (format!("dash:{a}?amount=abc&r={U}"), false),
        (format!("dash://{a}?r={U}"), false),
        (format!("dash:{a}?req-r={U}"), false),
        (format!("dash:{a}?amount=0.5"), false),
        (format!("bitcoin:{a}?r={U}"), false),
    ];
    for (link, offered) in rows {
        let dash = format!("dash:{}", link.split_once(':').unwrap().1);
        let parsed = parse_payment_uri("regtest", &link).unwrap();
        let request = request_link("regtest", &link);
        assert_eq!(request.is_some(), offered, "{link}");
        assert_eq!(matches!(parsed, UriParse::PaymentRequest { .. }), offered, "{link}");
        let Some((r, fallback)) = request else {
            let plain = parse_plain_payment_uri(Network::Regtest, &link).unwrap();
            assert_eq!(parsed, plain, "{link}");
            continue;
        };
        assert_eq!(r, U, "{link}");
        match parse_plain_payment_uri(Network::Regtest, &dash).unwrap() {
            UriParse::Accepted { uri } => assert_eq!(fallback, Some(uri), "{link}"),
            _ => {
                assert_eq!(
                    dw_uri::core::handle_uri(&dash, Network::Regtest),
                    Err(dw_uri::core::UriRejection::Bip70Unsupported),
                    "{link}"
                );
                assert_eq!(fallback, None, "{link}");
            }
        }
    }
}

/// The Payment (with its refund address) goes to the payment URL only: a
/// redirect there is not followed, and reads as not acknowledged.
#[test]
fn a_redirected_payment_post_is_not_followed() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let (elsewhere, reposted) = stub(vec![Reply::ok(
        dw_bip70::ACK_MEDIA_TYPE,
        dw_bip70::PaymentAck::default().encode_to_vec(),
    )]);
    let (ack_base, posted) = stub(
        [307, 308]
            .into_iter()
            .map(|status| Reply {
                status,
                content_type: "text/plain",
                body: Vec::new(),
                location: Some(format!("{elsewhere}/ack")),
                cut_short: false,
            })
            .collect(),
    );
    let request = signed_request(&pki, Some(&format!("{ack_base}/ack")));
    let (base, _) = stub(vec![Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, request)]);
    let opened = open(&demo, &format!("dash:?r={base}/pr"));
    let state = demo.state();
    let open_request = state.bip70.get(opened["request"]["id"].as_str().unwrap()).unwrap();
    for _ in 0..2 {
        let ack = tauri::async_runtime::block_on(async {
            let session = state.session().await.unwrap();
            notify(&state, &session, &open_request, wallet.parse().unwrap(), &"ab".repeat(32), vec![1]).await
        });
        assert_eq!(ack, Bip70Ack::NotAcknowledged);
    }
    assert_eq!(posted.lock().unwrap().len(), 2);
    assert!(reposted.lock().unwrap().is_empty());
}

/// A draft pays the request it was made for: once a newer fetch of the
/// same order replaced it, or it was pushed out of the open requests, the
/// prepare refuses it ("open it again") before anything is signed.
#[test]
fn a_draft_whose_request_was_replaced_or_evicted_is_not_prepared() {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let order = signed_request(&pki, Some("https://pay.merchant.example/ack"));
    let others: Vec<Reply> = (0..MAX_OPEN)
        .map(|i| {
            let url = format!("https://pay.merchant.example/ack/{i}");
            Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, signed_request(&pki, Some(&url)))
        })
        .collect();
    let mut replies = vec![
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, order.clone()),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, order.clone()),
        Reply::ok(dw_bip70::REQUEST_MEDIA_TYPE, order),
    ];
    replies.extend(others);
    let (base, _) = stub(replies);
    let uri = format!("dash:?r={base}/pr");
    let draft_for = |opened: &Value| {
        demo.ok("bip70_draft", json!({ "walletId": wallet, "requestId": opened["request"]["id"] }))
    };
    let prepare = |draft: &Value| {
        demo.call("draft_prepare", json!({ "draft": draft, "grantId": "unused" })).unwrap_err()
    };
    // Replaced: the same order fetched again has a new id.
    let first = open(&demo, &uri);
    let stale = draft_for(&first);
    let second = open(&demo, &uri);
    assert_ne!(first["request"]["id"], second["request"]["id"]);
    assert_eq!(prepare(&stale)["code"], "uri.payment_request_changed");
    // The current request's draft gets as far as the funds.
    let current = draft_for(&second);
    assert_eq!(prepare(&current)["code"], "send.amount_exceeds_balance");
    // Evicted: sixteen other orders push it out; its draft is refused as a
    // payment request, not read as some other kind of order.
    let third = open(&demo, &uri);
    let evicted = draft_for(&third);
    for _ in 0..MAX_OPEN {
        assert_eq!(open(&demo, &uri)["kind"], "ready");
    }
    let e = prepare(&evicted);
    assert_eq!(e["code"], "uri.payment_request_changed", "{e}");
}

#[test]
fn a_certificate_not_valid_yet_reads_as_a_validity_problem() {
    for p in [CertificateProblem::Expired, CertificateProblem::NotYetValid] {
        assert_eq!(
            Bip70Failure::from(Bip70Error::UntrustedCertificate(p)),
            Bip70Failure::UntrustedCertificate { expired: true }
        );
    }
    assert_eq!(
        Bip70Failure::from(Bip70Error::UntrustedCertificate(CertificateProblem::NotTrusted)),
        Bip70Failure::UntrustedCertificate { expired: false }
    );
}

/// A wallet with two confirmed coins, a request whose payment URL is a
/// stub answering with ACKs, and two drafts for it, prepared (two different
/// transactions for the same order) with the engine's hand-off accepted.
struct Paying {
    demo: Demo,
    id: String,
    key: [u8; 32],
    drafts: [(u64, u64, String); 2],
    entered: [Arc<std::sync::atomic::AtomicUsize>; 2],
    posted: Arc<Mutex<Vec<Seen>>>,
}

fn paying(expires: Option<u64>) -> Paying {
    let pki = TestPki::new("Sticker Shop Ltd");
    let (demo, wallet) = demo_with_wallet(&pki);
    let ack = dw_bip70::PaymentAck {
        payment: dw_bip70::Payment::default(),
        memo: Some("Paid, thank you.".into()),
    }
    .encode_to_vec();
    let (ack_base, posted) = stub(vec![
        Reply::ok(dw_bip70::ACK_MEDIA_TYPE, ack.clone()),
        Reply::ok(dw_bip70::ACK_MEDIA_TYPE, ack),
    ]);
    let raw = signed_request(&pki, Some(&format!("{ack_base}/ack")));
    let state = demo.state();
    let mut request = state.bip70.verify(&raw, Network::Regtest).unwrap();
    request.expires = expires;
    let key = request.order_key("https://merchant.example/pr");
    let id = state.bip70.insert(key, Network::Regtest, request);
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let wallet_id: dw_engine::WalletId = wallet.parse().unwrap();
    for seed in [1, 2] {
        tauri::async_runtime::block_on(dw_engine::test_support::credit_confirmed_coin(
            &session, wallet_id, seed, 100_000_000,
        ))
        .unwrap();
    }
    let mut drafts = Vec::new();
    let mut entered = Vec::new();
    for _ in 0..2 {
        let draft = demo.ok("bip70_draft", json!({ "walletId": wallet, "requestId": id }));
        let draft = draft.as_u64().unwrap();
        let review = demo.ok("draft_estimate", json!({ "draft": draft }));
        let grant = demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "payment", "maxDuffs": 1_000_000, "to": { "kind": "draft", "draft": draft, "receivedDuffs": review["totalSent"] } },
                "walletId": wallet,
                "credential": { "kind": "unencrypted" },
            }),
        );
        let prepared = demo.ok("draft_prepare", json!({ "draft": draft, "grantId": grant["id"] }));
        let txid = prepared["summary"]["txid"].as_str().unwrap().to_owned();
        let d = state.sends.draft(draft).unwrap();
        entered.push(dw_engine::test_support::accept_broadcasts(&d));
        drafts.push((draft, prepared["handle"].as_u64().unwrap(), txid));
    }
    assert_ne!(drafts[0].2, drafts[1].2, "two different transactions");
    Paying {
        demo,
        id,
        key,
        drafts: drafts.try_into().unwrap(),
        entered: entered.try_into().unwrap(),
        posted,
    }
}

impl Paying {
    fn broadcast(&self, i: usize) -> Result<Value, Value> {
        let (draft, prepared, _) = &self.drafts[i];
        self.demo.call(
            "bip70_broadcast",
            json!({ "requestId": self.id, "draft": draft, "prepared": prepared }),
        )
    }

    fn entered(&self, i: usize) -> usize {
        self.entered[i].load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bound(&self) -> Option<String> {
        let state = self.demo.state();
        tauri::async_runtime::block_on(async {
            state.session().await.unwrap().invoice_payment(self.key).await.unwrap()
        })
    }
}

/// `bip70_broadcast` through the engine's broadcast (only the library's
/// network call stood in for): the first transaction is handed off, bound
/// to the order and the merchant is told; a second, different transaction
/// for the same order is refused, by the app and, underneath it, by the
/// engine's durable order binding, and never handed off.
#[test]
fn a_second_transaction_for_a_paid_order_is_refused_through_the_engine() {
    let p = paying(Some(now() + 600));
    let sent = p.broadcast(0).unwrap();
    assert_eq!(sent["ack"], json!({ "kind": "acknowledged", "memo": "Paid, thank you." }), "{sent}");
    assert_eq!(p.entered(0), 1);
    assert_eq!(p.bound().as_deref(), Some(p.drafts[0].2.as_str()));
    assert_eq!(p.posted.lock().unwrap().len(), 1);
    // Nothing of it is a two-step payment.
    let session = tauri::async_runtime::block_on(p.demo.state().session()).unwrap();
    let wallet = session.wallet_infos().unwrap()[0].wallet_id;
    assert_eq!(dw_engine::test_support::route_settings(&session, wallet), 0);
    assert_eq!(p.demo.ok("send_routes", json!({ "walletId": wallet.to_string() })), json!([]));

    let again = p.broadcast(1).unwrap_err();
    assert_eq!(again["code"], "uri.payment_request_paid", "{again}");
    // Underneath the app's refusal: the engine's own broadcast of the second
    // transaction with the order key refuses it before the hand-off.
    let state = p.demo.state();
    let (draft, prepared, _) = &p.drafts[1];
    let d = state.sends.draft(*draft).unwrap();
    let tx = send::prepared_of(&state, *draft, *prepared).unwrap();
    let engine = tauri::async_runtime::block_on(send::broadcast(&state, d, tx, *prepared, Some(p.key)));
    // Refused by the order binding itself, not by anything before it.
    let refusal = format!("{:?}", engine.unwrap_err());
    assert!(refusal.contains("the invoice already has a different transaction"), "{refusal}");
    assert_eq!(p.entered(1), 0);
    assert_eq!(p.bound().as_deref(), Some(p.drafts[0].2.as_str()));
    assert_eq!(p.posted.lock().unwrap().len(), 1);
}

/// An expiry past what the clock can hold (dw-bip70 refuses one more than a
/// year ahead; this is the app's own guard) broadcasts with no deadline
/// instead of panicking after the transaction was signed.
#[test]
fn an_expiry_past_the_clock_broadcasts_without_a_deadline() {
    assert!(broadcast_deadline(u64::MAX, now()).is_none());
    assert!(broadcast_deadline(now() + 60, now()).is_some());
    let p = paying(Some(u64::MAX));
    let sent = p.broadcast(0).unwrap();
    assert_eq!(sent["ack"]["kind"], "acknowledged", "{sent}");
    assert_eq!(p.entered(0), 1);
}
