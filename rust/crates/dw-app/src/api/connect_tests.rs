use dw_engine::platform::{ConnectError, ConnectFailure, PlatformError};
use dw_uri::connect::{AppConnectRequest, AuthBinding, Bounds, Level, Status, base64url_encode};

use crate::error::{AppError, ErrorData};
use crate::shell::links::{
    ConnectRejected, Inbox, LinkOrigin, LinkRejected, LinkRoute, MAX_CONNECT_LINKS,
};

const TEST_WC_WALLET: &str =
    "1111111111111111111111111111111111111111111111111111111111111111";

fn body() -> Vec<u8> {
    let mut eph = [2u8; 33];
    eph[1..].copy_from_slice(&[
        0x79, 0xbe, 0x66, 0x7e, 0xf9, 0xdc, 0xbb, 0xac, 0x55, 0xa0, 0x62, 0x95, 0xce, 0x87, 0x0b,
        0x07, 0x02, 0x9b, 0xfc, 0xdb, 0x2d, 0xce, 0x28, 0xd9, 0x59, 0xf2, 0x81, 0x5b, 0x16, 0xf8,
        0x17, 0x98,
    ]);
    AppConnectRequest {
        app_eph_pub: eph,
        app_id: [4; 32],
        label: "Yappr".into(),
        identity_hint: None,
        auth_bindings: vec![AuthBinding {
            bounds: Bounds::Group([5; 32]),
            level: Level::Critical,
            budget: Some(1_000),
            expires_at_ms: Some(2_000_000_000_000),
        }],
        connection_id: None,
        enc_bindings: Vec::new(),
        renew: false,
        created_at_ms: 1_800_000_000_000,
    }
    .encode()
}

const CB: &str = "https%3A%2F%2Fyap.pr%2Fstaging%2Fconnect%2F%3Fr%3Dabc";

fn connect_uri(cb: bool) -> String {
    let mut uri = format!("dashpay://connect?v=2&n=t&r={}", base64url_encode(&body()));
    if cb {
        uri.push_str("&cb=");
        uri.push_str(CB);
    }
    uri
}

const DASH_KEY_URI: &str = "dash-key:2fAANHHASdojyjV9Sqa2wf2nwZE8kLLqmeHpZWa8sBfaGsddVqyMG2ZVte7xJkTKsXvmFYbXzXbNnMo7bJQBxNcf79N8YWi7pLKyb39Rqv6b1KUmxw9UeJGYz2CV9hFGNUQtcyMYVq2Fg6vAxtxpYays61H8gLMcWqaG8TfgGA3H7setGAYiBsM5YmdZgeuCdGAHSwfNfav5cfFjXNDkPWv37UNSgFxj6o58jfXc3kCLKqLJtc5ZPjm1thEGYxK8HVYBi8fRQeEVy76n27DXGrVTyHz94CfJRuMnH76xGYbMgeuvurxjJMLrQgWUu53cjocYyzzNWdJrgs2D5?n=t&v=2";

fn take(inbox: &Inbox, text: &str, origin: LinkOrigin) -> LinkRoute {
    tauri::async_runtime::block_on(inbox.intake(None, "testnet", text, origin)).unwrap()
}

fn link_id(route: &LinkRoute) -> String {
    match route {
        LinkRoute::AppConnect { link_id, .. } => link_id.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn dash_key_is_kept_for_the_existing_app_connect_sheet() {
    let inbox = Inbox::default();
    let route = take(&inbox, DASH_KEY_URI, LinkOrigin::Os);
    let id = link_id(&route);
    assert!(matches!(route, LinkRoute::AppConnect { returns_to: None, .. }));
    assert_eq!(inbox.connect.get(&id).unwrap().uri.carrier, dw_uri::connect::Carrier::DashKey);
}

/// A request typed, pasted or scanned never opens its return link, even
/// once answered; one the OS delivered opens it only once answered.
#[test]
fn only_an_os_link_opens_its_return_link() {
    let inbox = Inbox::default();
    let entered = take(&inbox, &connect_uri(true), LinkOrigin::Entered);
    assert!(matches!(
        entered,
        LinkRoute::AppConnect {
            returns_to: None,
            ..
        }
    ));
    let id = link_id(&entered);
    assert!(inbox.connect.decline(&id));
    let link = inbox.connect.get(&id).unwrap();
    assert_eq!(link.answer, Some(Status::Declined));
    assert_eq!(link.return_url(), None);

    let os = take(&inbox, &connect_uri(true), LinkOrigin::Os);
    assert_eq!(
        os,
        LinkRoute::AppConnect {
            link_id: link_id(&os),
            returns_to: Some("yap.pr".into()),
            wallet_connect: None,
        }
    );
    let id = link_id(&os);
    assert_eq!(
        inbox.connect.get(&id).unwrap().return_url(),
        None,
        "not answered"
    );
    inbox.connect.answer(&id, Status::Ok);
    assert_eq!(
        inbox.connect.get(&id).unwrap().return_url().as_deref(),
        Some("https://yap.pr/staging/connect/?r=abc&ac=ok")
    );

    let bare = take(&inbox, &connect_uri(false), LinkOrigin::Os);
    let id = link_id(&bare);
    inbox.connect.answer(&id, Status::Ok);
    assert_eq!(inbox.connect.get(&id).unwrap().return_url(), None);
}

#[test]
fn a_started_approval_cannot_be_denied() {
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    assert!(inbox.connect.start(&id).is_some());
    assert!(inbox.connect.start(&id).is_none(), "once");
    assert!(!inbox.connect.decline(&id));
    inbox.connect.unstart(&id);
    assert!(inbox.connect.decline(&id));
    assert!(inbox.connect.start(&id).is_none(), "answered");
    inbox.connect.answer(&id, Status::Ok);
    assert_eq!(
        inbox.connect.get(&id).unwrap().answer,
        Some(Status::Declined),
        "first answer kept"
    );
}

#[test]
fn connect_links_are_bounded() {
    let inbox = Inbox::default();
    let first = link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os));
    for _ in 0..MAX_CONNECT_LINKS {
        take(&inbox, &connect_uri(false), LinkOrigin::Os);
    }
    assert!(inbox.connect.get(&first).is_none());
}

#[test]
fn a_started_approval_keeps_its_link_past_the_bound() {
    let inbox = Inbox::default();
    let active = link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os));
    let queued: Vec<String> = (1..MAX_CONNECT_LINKS)
        .map(|_| link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os)))
        .collect();
    assert!(inbox.connect.start(&active).is_some());
    take(&inbox, &connect_uri(false), LinkOrigin::Os);
    inbox.connect.answer(&active, Status::Ok);
    assert_eq!(inbox.connect.get(&active).unwrap().answer, Some(Status::Ok));
    assert!(
        inbox.connect.get(&queued[0]).is_none(),
        "the oldest not started goes"
    );
}

/// The request whose sheet is on screen stays past the bound, before
/// Approve is pressed; showing another sheet lets it go again.
#[test]
fn the_shown_request_keeps_its_link_past_the_bound() {
    let inbox = Inbox::default();
    let shown = link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os));
    assert!(inbox.connect.show(&shown).is_some());
    let queued: Vec<String> = (1..MAX_CONNECT_LINKS)
        .map(|_| link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os)))
        .collect();
    let next = link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os));
    assert!(inbox.connect.get(&shown).is_some_and(|l| l.shown));
    assert!(
        inbox.connect.get(&queued[0]).is_none(),
        "the oldest not shown goes"
    );
    assert!(
        inbox.connect.start(&shown).is_some(),
        "Approve still answers it"
    );

    assert!(inbox.connect.show(&next).is_some());
    assert!(
        !inbox.connect.get(&shown).unwrap().shown,
        "one sheet at a time"
    );
    assert!(inbox.connect.show("unknown").is_none());
    assert!(!inbox.connect.get(&next).unwrap().shown);
}

/// Reading a sheet over IPC is what marks its request as shown, even when
/// the wallet then refuses it.
#[test]
fn reading_a_sheet_keeps_its_request_past_the_bound() {
    use tauri::Manager;
    let demo = crate::ipc_tests::Demo::new();
    let state = demo.handle().state::<crate::state::AppState>();
    let inbox = &state.shell.inbox;
    let ids: Vec<String> = (0..MAX_CONNECT_LINKS)
        .map(|_| link_id(&take(inbox, &connect_uri(false), LinkOrigin::Os)))
        .collect();
    let read = demo.call(
        "app_connect_sheet",
        serde_json::json!({ "walletId": "none", "linkId": ids[0] }),
    );
    assert!(read.is_err(), "{read:?}");
    take(inbox, &connect_uri(false), LinkOrigin::Os);
    assert!(inbox.connect.get(&ids[0]).is_some_and(|l| l.shown));
    assert!(inbox.connect.get(&ids[1]).is_none());
}

/// With every request kept on screen or being approved, a new one is
/// refused, and none of those is lost.
#[test]
fn a_new_request_is_refused_when_every_kept_one_is_shown_or_started() {
    let inbox = Inbox::default();
    let kept: Vec<String> = (0..MAX_CONNECT_LINKS)
        .map(|_| link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os)))
        .collect();
    for id in &kept[1..] {
        assert!(inbox.connect.start(id).is_some());
    }
    assert!(inbox.connect.show(&kept[0]).is_some());
    assert_eq!(
        take(&inbox, &connect_uri(true), LinkOrigin::Os),
        LinkRoute::Rejected {
            reason: LinkRejected::Connect {
                reason: ConnectRejected::Busy
            }
        }
    );
    assert!(kept.iter().all(|id| inbox.connect.get(id).is_some()));

    for id in &kept[1..] {
        inbox.connect.unstart(id);
        inbox.connect.answer(id, Status::Ok);
        assert!(inbox.connect.start(id).is_none());
    }
    take(&inbox, &connect_uri(false), LinkOrigin::Os);
    assert!(inbox.connect.get(&kept[0]).is_some(), "still shown");
    assert!(
        inbox.connect.get(&kept[1]).is_none(),
        "an answered one goes"
    );
}

/// "Retry sending" needs the approval that parked the response: a request
/// that never started has none to send.
#[test]
fn only_a_started_request_can_resend() {
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(false), LinkOrigin::Os));
    assert!(inbox.connect.started(&id).is_none());
    assert!(inbox.connect.start(&id).is_some());
    assert!(inbox.connect.started(&id).is_some());
    assert!(inbox.connect.started("unknown").is_none());
}

#[test]
fn refused_links_get_no_sheet() {
    let inbox = Inbox::default();
    let rejected = |reason| LinkRoute::Rejected {
        reason: LinkRejected::Connect { reason },
    };
    assert_eq!(
        take(&inbox, "dashpay://connect?v=2&n=t&r=A", LinkOrigin::Os),
        rejected(ConnectRejected::Invalid)
    );
    assert_eq!(
        take(&inbox, "dashpay://connect?v=3&n=t&r=AAAA", LinkOrigin::Os),
        rejected(ConnectRejected::Unsupported)
    );
    assert_eq!(
        take(&inbox, "dashpay://sign?v=1&n=t&exp=1800000000&st=AAAA", LinkOrigin::Os),
        rejected(ConnectRejected::Unsupported)
    );
    assert_eq!(
        take(&inbox, "dashpay://future?v=1&n=t&st=AAAA", LinkOrigin::Os),
        rejected(ConnectRejected::NeedsNewerWallet)
    );
    assert!(matches!(
        take(&inbox, "dash-key:abc?n=t&v=1", LinkOrigin::Entered),
        LinkRoute::Unsupported { .. }
    ));
}

/// An engine refusal reaches the renderer as its code, with no text of
/// the engine's or Platform's; `connect.failed` names its step from the
/// fixed list.
#[test]
fn connect_errors_carry_codes_only() {
    let e: AppError = ConnectError::Failed {
        failure: ConnectFailure::NotConfirmed,
    }
    .into();
    assert_eq!(e.code.as_str(), "connect.failed");
    assert_eq!(e.message, "connect.failed");
    assert_eq!(
        e.data,
        Some(ErrorData::ConnectFailure {
            failure: crate::error::ConnectFailureName::NotConfirmed
        })
    );
    let e: AppError = ConnectError::Credits {
        needed: 5,
        available: 1,
    }
    .into();
    assert_eq!(e.code.as_str(), "connect.credits");
    assert!(matches!(
        e.data,
        Some(ErrorData::Credits {
            needed: 5,
            available: 1
        })
    ));
    let e: AppError = ConnectError::Platform(PlatformError::Timeout).into();
    assert_eq!(e.code.as_str(), "platform.timeout");
    for c in [ConnectError::Network, ConnectError::SendFailed] {
        let code = c.code();
        assert_eq!(AppError::from(c).message, code);
    }
}

/// `connect.network` names the network the request is for, and answers
/// the app `failed`.
#[test]
fn a_network_refusal_names_the_requested_network() {
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    let link = inbox.connect.get(&id).unwrap();
    let e =
        super::answered::<()>(&inbox.connect, &id, &link, super::Refused::ByApproval, Err(ConnectError::Network)).unwrap_err();
    assert_eq!(e.code.as_str(), "connect.network");
    assert_eq!(
        e.data,
        Some(ErrorData::ConnectNetwork {
            requested: crate::error::ConnectNetworkName::Testnet
        })
    );
    assert_eq!(inbox.connect.get(&id).unwrap().answer, Some(Status::Failed));
}

/// What the user can still fix or retry leaves the request open: a credit
/// shortfall, a bad argument, a Platform error, a send that failed.
#[test]
fn a_recoverable_refusal_leaves_the_request_open() {
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    let link = inbox.connect.get(&id).unwrap();
    for e in [
        ConnectError::Credits {
            needed: 2,
            available: 1,
        },
        ConnectError::Platform(PlatformError::InvalidArgument {
            detail: "funding limit".into(),
        }),
        ConnectError::Platform(PlatformError::Timeout),
        ConnectError::SendFailed,
        ConnectError::PlanChanged,
        ConnectError::Failed {
            failure: ConnectFailure::NotConfirmed,
        },
    ] {
        assert!(super::answered::<()>(&inbox.connect, &id, &link, super::Refused::ByApproval, Err(e)).is_err());
    }
    assert_eq!(inbox.connect.get(&id).unwrap().answer, None);
    assert!(inbox.connect.start(&id).is_some());
}

/// An approval that stops where the user can retry re-opens the request;
/// one that kept a response for "Retry sending" keeps it started.
#[test]
fn only_a_retryable_refusal_reopens_a_started_request() {
    let not_confirmed = ConnectError::Failed {
        failure: ConnectFailure::NotConfirmed,
    };
    let scope = ConnectError::Failed {
        failure: ConnectFailure::ScopeChanged,
    };
    assert!(not_confirmed.keeps_open());
    assert!(ConnectError::Platform(PlatformError::Timeout).keeps_open());
    assert!(!ConnectError::SendFailed.keeps_open());
    assert!(!scope.keeps_open());
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    for (e, reopens) in [(not_confirmed, true), (ConnectError::SendFailed, false)] {
        assert!(inbox.connect.start(&id).is_some());
        if e.keeps_open() {
            inbox.connect.unstart(&id);
        }
        assert_eq!(inbox.connect.start(&id).is_some(), reopens, "{e:?}");
        inbox.connect.unstart(&id);
    }
}

/// WalletConnect `dashevo_appConnect` shows the session peer's DNS host on the
/// approval sheet (`returns_to`), delivers approved `ConnectDone` data on its
/// return channel, never exposes a browser return URL, and maps deny / dismiss /
/// refusal to the expected WalletConnect error codes while leaving OS deep-link
/// behavior unchanged.
#[test]
fn walletconnect_return_channel_delivers_outcome_without_opening_browser() {
    use crate::shell::links::ConnectOutcome;

    let inbox = Inbox::default();
    let uri = connect_uri(true);
    let peer_url = "https://yap.pr/staging";
    let peer_name = "Yappr";

    // 1. Approved WalletConnect request with matching cb host: shows peer host,
    // returns ConnectDone fields, and never builds a browser return_url.
    let (link_id_ok, mut rx_ok) = inbox
        .deliver_walletconnect_app_connect(&uri, peer_url, peer_name, "session-1".into(), 101, TEST_WC_WALLET.into())
        .unwrap();
    let drained = tauri::async_runtime::block_on(inbox.take(None, "testnet")).unwrap();
    assert_eq!(
        drained,
        vec![LinkRoute::AppConnect {
            link_id: link_id_ok.clone(),
            returns_to: None,
            wallet_connect: Some(crate::shell::links::WalletConnectOrigin {
                host: "yap.pr".into(),
                verified: false,
                wallet_id: TEST_WC_WALLET.into(),
            }),
        }]
    );
    assert!(inbox.connect.start(&link_id_ok).is_some());
    inbox
        .connect
        .complete(&link_id_ok, "identity-b58".into(), vec![3, 4]);
    let link = inbox.connect.get(&link_id_ok).unwrap();
    assert_eq!(link.answer, Some(Status::Ok));
    assert_eq!(link.returns_to().as_deref(), Some("yap.pr"));
    assert_eq!(link.return_url(), None);
    assert_eq!(
        rx_ok.try_recv().unwrap(),
        ConnectOutcome::Approved {
            identity: "identity-b58".into(),
            keys_added: vec![3, 4],
        }
    );

    // 1b. WalletConnect request without cb still displays the session peer host.
    let bare_uri = connect_uri(false);
    let (link_id_bare, _rx_bare) = inbox
        .deliver_walletconnect_app_connect(
            &bare_uri,
            "https://Dapp.Example/login",
            "Dash Dapp",
            "session-bare".into(),
            1010,
            TEST_WC_WALLET.into(),
        )
        .unwrap();
    let drained_bare = tauri::async_runtime::block_on(inbox.take(None, "testnet")).unwrap();
    assert_eq!(
        drained_bare,
        vec![LinkRoute::AppConnect {
            link_id: link_id_bare.clone(),
            returns_to: None,
            wallet_connect: Some(crate::shell::links::WalletConnectOrigin {
                host: "dapp.example".into(),
                verified: false,
                wallet_id: TEST_WC_WALLET.into(),
            }),
        }]
    );
    assert_eq!(
        inbox
            .connect
            .get(&link_id_bare)
            .unwrap()
            .returns_to()
            .as_deref(),
        Some("dapp.example")
    );
    assert_eq!(inbox.connect.get(&link_id_bare).unwrap().return_url(), None);
    inbox.connect.forget(&link_id_bare);

    // 2. Denied WalletConnect request -> 5000 "User rejected".
    let (link_id_deny, mut rx_deny) = inbox
        .deliver_walletconnect_app_connect(&uri, peer_url, peer_name, "session-2".into(), 102, TEST_WC_WALLET.into())
        .unwrap();
    assert!(inbox.connect.decline(&link_id_deny));
    assert_eq!(
        rx_deny.try_recv().unwrap(),
        ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        }
    );

    // 3. Dismissed (forgotten) before answer -> 5000 "User rejected".
    let (link_id_dismiss, mut rx_dismiss) = inbox
        .deliver_walletconnect_app_connect(&uri, peer_url, peer_name, "session-3".into(), 103, TEST_WC_WALLET.into())
        .unwrap();
    inbox.connect.forget(&link_id_dismiss);
    assert_eq!(
        rx_dismiss.try_recv().unwrap(),
        ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        }
    );

    // 4. Stale/expired refusal status -> 5000 "User rejected".
    let (link_id_stale, mut rx_stale) = inbox
        .deliver_walletconnect_app_connect(&uri, peer_url, peer_name, "session-4".into(), 104, TEST_WC_WALLET.into())
        .unwrap();
    inbox.connect.answer(&link_id_stale, Status::Stale);
    assert_eq!(
        rx_stale.try_recv().unwrap(),
        ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        }
    );

    // 5. Mainnet App Connect URI is refused by WalletConnect intake (-32602).
    let mainnet_uri = format!("dashpay://connect?v=2&n=m&r={}", base64url_encode(&body()));
    let err_mainnet = inbox
        .deliver_walletconnect_app_connect(
            &mainnet_uri,
            peer_url,
            peer_name,
            "session-5".into(),
            105,
            TEST_WC_WALLET.into(),
        )
        .unwrap_err();
    assert_eq!(err_mainnet.code(), -32602);

    // 6. Standard OS deep link still carries returnsTo and builds return_url unchanged.
    let os_route = take(&inbox, &uri, LinkOrigin::Os);
    let os_id = link_id(&os_route);
    assert_eq!(
        os_route,
        LinkRoute::AppConnect {
            link_id: os_id.clone(),
            returns_to: Some("yap.pr".into()),
            wallet_connect: None,
        }
    );
    inbox
        .connect
        .complete(&os_id, "identity-b58".into(), vec![1]);
    assert_eq!(
        inbox.connect.get(&os_id).unwrap().return_url().as_deref(),
        Some("https://yap.pr/staging/connect/?r=abc&ac=ok")
    );
}

#[test]
fn walletconnect_app_connect_validates_peer_url_and_callback_host() {
    use crate::shell::links::WalletConnectIntakeError;

    let inbox = Inbox::default();
    let uri_with_cb = connect_uri(true); // cb host is "yap.pr"
    let bare_uri = connect_uri(false);

    // Missing, non-https, IP-literal, single-label, and credentialed peer URLs -> -32602.
    for bad_peer_url in [
        "",
        "   ",
        "http://yap.pr/app",
        "http://localhost:5179",
        "https://localhost/app",
        "https://127.0.0.1/app",
        "https://[::1]/app",
        "https://user:pass@yap.pr/app",
        "javascript:alert(1)",
        "not a url",
    ] {
        let err = inbox
            .deliver_walletconnect_app_connect(
                &bare_uri,
                bad_peer_url,
                "Bad Peer",
                "session-bad".into(),
                201,
                TEST_WC_WALLET.into(),
            )
            .unwrap_err();
        assert_eq!(
            err.code(),
            -32602,
            "peer url should fail -32602: {bad_peer_url}"
        );
        assert!(matches!(err, WalletConnectIntakeError::InvalidParams(_)));
    }

    // Callback host mismatch -> -32602.
    let err_mismatch = inbox
        .deliver_walletconnect_app_connect(
            &uri_with_cb,
            "https://other.example/app",
            "Other App",
            "session-mismatch".into(),
            202,
            TEST_WC_WALLET.into(),
        )
        .unwrap_err();
    assert_eq!(err_mismatch.code(), -32602);
    assert!(matches!(
        err_mismatch,
        WalletConnectIntakeError::InvalidParams(_)
    ));

    // Matching https DNS host -> accepted and surfaced as returns_to.
    let (id, _rx) = inbox
        .deliver_walletconnect_app_connect(
            &uri_with_cb,
            "https://yap.pr/app",
            "Yappr",
            "session-good".into(),
            203,
            TEST_WC_WALLET.into(),
        )
        .unwrap();
    assert_eq!(
        inbox.connect.get(&id).unwrap().returns_to().as_deref(),
        Some("yap.pr")
    );
}

#[test]
fn walletconnect_peer_https_host_accepts_multi_label_loopback_wc_test_localhost() {
    use crate::shell::links::{WalletConnectIntakeError, peer_https_host};

    assert_eq!(
        peer_https_host("https://wc-test.localhost:5173").as_deref(),
        Some("wc-test.localhost")
    );
    assert_eq!(peer_https_host("http://wc-test.localhost:5173"), None);
    assert_eq!(peer_https_host("https://localhost:5173"), None);

    let inbox = Inbox::default();
    let uri_with_matching_cb = format!(
        "dashpay://connect?v=2&n=t&r={}&cb=https%3A%2F%2Fwc-test.localhost%3A5173%2Fconnect",
        base64url_encode(&body())
    );
    let (id, _rx) = inbox
        .deliver_walletconnect_app_connect(
            &uri_with_matching_cb,
            "https://wc-test.localhost:5173",
            "DashPay WC Test Dapp",
            "session-wc-test".into(),
            301,
            TEST_WC_WALLET.into(),
        )
        .unwrap();
    let link = inbox.connect.get(&id).unwrap();
    assert_eq!(link.returns_to().as_deref(), Some("wc-test.localhost"));
    assert_eq!(link.return_url(), None);

    // A mismatched cb host against https://wc-test.localhost:5173 is still refused.
    let uri_other_cb = connect_uri(true); // cb host is "yap.pr"
    let err = inbox
        .deliver_walletconnect_app_connect(
            &uri_other_cb,
            "https://wc-test.localhost:5173",
            "DashPay WC Test Dapp",
            "session-wc-test-mismatch".into(),
            302,
            TEST_WC_WALLET.into(),
        )
        .unwrap_err();
    assert_eq!(err.code(), -32602);
    assert!(matches!(err, WalletConnectIntakeError::InvalidParams(_)));
}

#[test]
fn walletconnect_app_connect_limits_pending_per_session_and_never_evicts_deep_links() {
    use crate::shell::links::WalletConnectIntakeError;

    // 1. One open request per session: a second from the same session fails with
    // -32000 "request pending" until the first is answered or dismissed.
    let inbox = Inbox::default();
    let uri = connect_uri(false);
    let (first_id, _rx1) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://dapp.example", "Dapp", "sess-a".into(), 1, TEST_WC_WALLET.into())
        .unwrap();
    let err = inbox
        .deliver_walletconnect_app_connect(&uri, "https://dapp.example", "Dapp", "sess-a".into(), 2, TEST_WC_WALLET.into())
        .unwrap_err();
    assert_eq!(err, WalletConnectIntakeError::RequestPending);
    assert_eq!(err.code(), -32000);
    assert_eq!(err.message(), "request pending");

    // A different session is unaffected.
    let (other_id, _rx_other) = inbox
        .deliver_walletconnect_app_connect(
            &uri,
            "https://other.example",
            "Other",
            "sess-b".into(),
            3,
            TEST_WC_WALLET.into(),
        )
        .unwrap();
    assert!(inbox.connect.get(&other_id).is_some());

    // Once the first request is answered, the same session may submit again.
    assert!(inbox.connect.decline(&first_id));
    let (second_id, _rx2) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://dapp.example", "Dapp", "sess-a".into(), 4, TEST_WC_WALLET.into())
        .unwrap();
    assert!(inbox.connect.get(&second_id).is_some());

    // 2. Full inbox of unshown OS deep links: a WalletConnect request must be
    // rejected and must NEVER evict any DeepLink entry.
    let full_inbox = Inbox::default();
    let os_uri = connect_uri(true);
    let mut os_ids = Vec::new();
    for _ in 0..MAX_CONNECT_LINKS {
        os_ids.push(link_id(&take(&full_inbox, &os_uri, LinkOrigin::Os)));
    }
    let err_full = full_inbox
        .deliver_walletconnect_app_connect(
            &uri,
            "https://flood.example",
            "Flooder",
            "sess-flood".into(),
            99,
            TEST_WC_WALLET.into(),
        )
        .unwrap_err();
    assert_eq!(err_full, WalletConnectIntakeError::InboxFull);
    assert_eq!(err_full.code(), -32000);
    for id in &os_ids {
        assert!(
            full_inbox.connect.get(id).is_some(),
            "OS deep-link entry {id} must not be evicted by WalletConnect"
        );
    }
}

#[test]
fn walletconnect_decline_clears_open_entries_without_touching_started_or_deep_links() {
    use crate::shell::links::ConnectOutcome;

    let inbox = Inbox::default();
    let uri = connect_uri(false);
    let os_uri = connect_uri(true);

    // One OS deep link, two open WC sessions, and one started WC session.
    let os_id = link_id(&take(&inbox, &os_uri, LinkOrigin::Os));
    let (id_a, mut rx_a) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://a.example", "A", "sess-a".into(), 1, TEST_WC_WALLET.into())
        .unwrap();
    let (id_b, mut rx_b) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://b.example", "B", "sess-b".into(), 2, TEST_WC_WALLET.into())
        .unwrap();
    let (id_started, mut rx_started) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://c.example", "C", "sess-c".into(), 3, TEST_WC_WALLET.into())
        .unwrap();
    assert!(inbox.connect.start(&id_started).is_some());

    // Scoped decline for sess-a declines only sess-a.
    assert_eq!(inbox.decline_walletconnect(Some("sess-a")), 1);
    assert_eq!(
        rx_a.try_recv().unwrap(),
        ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        }
    );
    assert_eq!(
        inbox.connect.get(&id_a).unwrap().answer,
        Some(Status::Declined)
    );
    assert_eq!(inbox.connect.get(&id_b).unwrap().answer, None);
    assert!(rx_b.try_recv().is_err());

    // Global decline (None) declines sess-b, leaves started sess-c and OS deep link intact.
    assert_eq!(inbox.decline_walletconnect(None), 1);
    assert_eq!(
        rx_b.try_recv().unwrap(),
        ConnectOutcome::Rejected {
            code: dw_walletconnect::WC_ERR_USER_REJECTED,
            message: "User rejected".into(),
        }
    );
    assert!(inbox.connect.started(&id_started).is_some());
    assert!(rx_started.try_recv().is_err());
    assert_eq!(inbox.connect.get(&os_id).unwrap().answer, None);

    // Pre-routed queue should only still contain the started sess-c route.
    let remaining = tauri::async_runtime::block_on(inbox.take(None, "testnet")).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(link_id(&remaining[0]), id_started);
}

/// A sheet or quote is not offered for a WalletConnect request that ended
/// before its read or while it ran, though the read succeeds. A started
/// approval and a deep link are read as before.
#[test]
fn a_walletconnect_request_that_ended_gets_no_sheet_or_quote() {
    type End = fn(&Inbox, &str);
    let ends: [End; 3] = [
        |inbox, id| assert!(inbox.connect.expire(id)),
        |inbox, _| assert_eq!(inbox.decline_walletconnect(None), 1),
        |inbox, id| inbox.connect.refuse(id, Status::Invalid),
    ];
    let inbox = Inbox::default();
    let mut waiting = Vec::new();
    let mut request = |n: u64| {
        let (id, rx) = inbox
            .deliver_walletconnect_app_connect(
                &connect_uri(false),
                "https://a.example",
                "A",
                format!("sess-{n}"),
                n,
                TEST_WC_WALLET.into(),
            )
            .unwrap();
        waiting.push(rx);
        id
    };
    let read = |id: &str, during: &dyn Fn()| {
        let mut ran = false;
        let answer = tauri::async_runtime::block_on(super::while_asked(&inbox.connect, id, async {
            ran = true;
            during();
            Ok(7)
        }));
        (ran, answer)
    };
    let stale = || Err(AppError::from(ConnectError::Stale));
    for (n, end) in (1..).zip(ends) {
        let id = request(n);
        assert_eq!(read(&id, &|| ()), (true, Ok(7)));
        assert_eq!(read(&id, &|| end(&inbox, &id)), (true, stale()));
        assert_eq!(read(&id, &|| ()), (false, stale()));
    }

    let started = request(9);
    assert!(inbox.connect.start(&started).is_some());
    assert_eq!(read(&started, &|| ()), (true, Ok(7)));
    assert!(inbox.connect.expire(&started));
    assert_eq!(read(&started, &|| ()), (true, Ok(7)));

    let os = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    assert!(inbox.connect.decline(&os));
    assert_eq!(read(&os, &|| ()), (true, Ok(7)));
}

#[test]
fn walletconnect_sign_in_is_scoped_to_the_session_wallet() {
    let inbox = Inbox::default();
    let uri = connect_uri(true);
    let (wc_id, _rx) = inbox
        .deliver_walletconnect_app_connect(
            &uri,
            "https://yap.pr/staging",
            "Yappr",
            "session-scope".into(),
            7,
            TEST_WC_WALLET.into(),
        )
        .unwrap();
    let wc_link = inbox.connect.get(&wc_id).unwrap();
    assert!(super::wallet_scope(&wc_link, TEST_WC_WALLET).is_ok());
    let other = "2222222222222222222222222222222222222222222222222222222222222222";
    let err = super::wallet_scope(&wc_link, other).unwrap_err();
    assert_eq!(err.code_str(), "invalid_argument");
    assert!(super::wallet_scope(&wc_link, "not-a-wallet").is_err());

    let deep = crate::shell::links::ConnectLink {
        uri: dw_uri::connect::parse(&uri).unwrap(),
        origin: LinkOrigin::Os,
        return_channel: crate::shell::links::ConnectReturnChannel::DeepLink,
        answer: None,
        started: false,
        approving: false,
        shown: false,
    };
    assert!(super::wallet_scope(&deep, other).is_ok());
}

#[test]
fn a_read_refusal_leaves_a_started_approval_to_answer_the_dapp() {
    use crate::shell::links::ConnectOutcome;

    let inbox = Inbox::default();
    let uri = connect_uri(false);
    let (id, mut rx) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://a.example", "A", "sess-a".into(), 1, TEST_WC_WALLET.into())
        .unwrap();
    let link = inbox.connect.start(&id).unwrap();
    for e in [ConnectError::Network, ConnectError::Invalid, ConnectError::NoIdentity] {
        assert!(super::answered::<()>(&inbox.connect, &id, &link, super::Refused::ByRead, Err(e)).is_err());
    }
    assert_eq!(inbox.connect.get(&id).unwrap().answer, None);
    assert!(rx.try_recv().is_err());
    inbox.connect.complete(&id, "identity".into(), vec![1]);
    assert_eq!(inbox.connect.get(&id).unwrap().answer, Some(Status::Ok));
    assert_eq!(
        rx.try_recv().unwrap(),
        ConnectOutcome::Approved {
            identity: "identity".into(),
            keys_added: vec![1],
        }
    );

    let (id, mut rx) = inbox
        .deliver_walletconnect_app_connect(&uri, "https://b.example", "B", "sess-b".into(), 2, TEST_WC_WALLET.into())
        .unwrap();
    let link = inbox.connect.get(&id).unwrap();
    assert!(super::answered::<()>(&inbox.connect, &id, &link, super::Refused::ByRead, Err(ConnectError::Network)).is_err());
    assert_eq!(inbox.connect.get(&id).unwrap().answer, Some(Status::Failed));
    assert!(matches!(rx.try_recv().unwrap(), ConnectOutcome::Rejected { code: -32000, .. }));
}


/// "Retry sending" while the approval it would resend for, or another
/// resend, still runs is refused without answering the request: the running
/// one's outcome is what the dapp gets. Once it returned, a resend's
/// terminal refusal answers as before.
#[test]
fn a_resend_waits_for_the_running_approval_to_answer() {
    use crate::shell::links::ConnectOutcome;

    let nothing_to_send = || ConnectError::Failed {
        failure: ConnectFailure::NothingToSend,
    };
    let inbox = Inbox::default();
    let (id, mut rx) = inbox
        .deliver_walletconnect_app_connect(&connect_uri(false), "https://a.example", "A", "sess-a".into(), 1, TEST_WC_WALLET.into())
        .unwrap();
    inbox.connect.start(&id).unwrap();
    let approving = super::Approving::new(&inbox.connect, &id);
    let err = super::resendable(&inbox.connect, &id).err().unwrap();
    assert_eq!(err.code_str(), "connect.answered");
    assert_eq!(inbox.connect.get(&id).unwrap().answer, None);
    assert!(rx.try_recv().is_err());

    inbox.connect.complete(&id, "identity".into(), vec![1]);
    drop(approving);
    assert_eq!(
        rx.try_recv().unwrap(),
        ConnectOutcome::Approved {
            identity: "identity".into(),
            keys_added: vec![1],
        }
    );

    let deep = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    inbox.connect.start(&deep).unwrap();
    let approving = super::Approving::new(&inbox.connect, &deep);
    assert_eq!(super::resendable(&inbox.connect, &deep).err().unwrap().code_str(), "connect.answered");
    drop(approving);
    let (link, resending) = super::resendable(&inbox.connect, &deep).unwrap();
    assert_eq!(super::resendable(&inbox.connect, &deep).err().unwrap().code_str(), "connect.answered");
    assert_eq!(inbox.connect.get(&deep).unwrap().answer, None);
    assert!(super::answered::<()>(&inbox.connect, &deep, &link, super::Refused::ByApproval, Err(nothing_to_send())).is_err());
    drop(resending);
    assert_eq!(inbox.connect.get(&deep).unwrap().answer, Some(Status::Failed));
}

/// An approval that left its request open hands it to the next approval:
/// its own return never clears the next one's hold.
#[test]
fn a_reopened_request_belongs_to_the_next_approval() {
    let inbox = Inbox::default();
    let id = link_id(&take(&inbox, &connect_uri(true), LinkOrigin::Os));
    inbox.connect.start(&id).unwrap();
    let mut first = super::Approving::new(&inbox.connect, &id);
    inbox.connect.unstart(&id);
    first.disarm();
    inbox.connect.start(&id).unwrap();
    drop(first);
    assert_eq!(super::resendable(&inbox.connect, &id).err().unwrap().code_str(), "connect.answered");
}

/// A request whose signed bytes are kept is forgotten after they are: one whose bytes
/// can't be dropped stays. Without a network open they are gone already. Mutant:
/// forget the request first.
#[test]
fn a_closed_sign_request_goes_after_its_signed_bytes() {
    let demo = crate::ipc_tests::Demo::new();
    let state = demo.state();
    let inbox = &state.shell.inbox;
    let st = base64url_encode(&[1, 2, 3, 4]);
    let uri = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={st}");
    let dismissed = || {
        let LinkRoute::AppSign { link_id, .. } = take(inbox, &uri, LinkOrigin::Os) else {
            panic!("a sign request");
        };
        inbox.sign.start(&link_id).unwrap();
        let args = serde_json::json!({ "walletId": "11".repeat(32), "linkId": link_id });
        (demo.call("app_sign_dismiss", args), inbox.sign.get(&link_id))
    };
    let (done, kept) = dismissed();
    assert!(done.is_ok() && kept.is_none(), "{done:?}");
    demo.open();
    let (refused, kept) = dismissed();
    assert!(refused.is_err() && kept.is_some(), "{refused:?}");
}

#[test]
fn dashpay_sign_intake_enforces_origin_limits_and_return_link_rules() {
    let inbox = Inbox::default();
    let small_st = base64url_encode(&[1, 2, 3, 4]);
    let cb = "https%3A%2F%2Fgov.dashhq.org%2Fsign%3Fid%3D7";
    let sign_uri = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={small_st}&cb={cb}");

    // Entered: no return target or URL even when cb is present.
    let entered = take(&inbox, &sign_uri, LinkOrigin::Entered);
    let LinkRoute::AppSign { link_id: entered_id, returns_to: None } = entered else {
        panic!("expected AppSign without returns_to, got {entered:?}");
    };
    assert!(inbox.sign.decline(&entered_id));
    assert_eq!(inbox.sign.get(&entered_id).unwrap().return_url(), None);

    // OS-delivered: exposes host and builds ac=<status> URL once answered.
    let os = take(&inbox, &sign_uri, LinkOrigin::Os);
    let LinkRoute::AppSign { link_id: os_id, returns_to } = os else {
        panic!("expected AppSign, got {os:?}");
    };
    assert_eq!(returns_to.as_deref(), Some("gov.dashhq.org"));
    assert_eq!(inbox.sign.get(&os_id).unwrap().return_url(), None);
    inbox.sign.answer(&os_id, Status::Ok);
    assert_eq!(
        inbox.sign.get(&os_id).unwrap().return_url().as_deref(),
        Some("https://gov.dashhq.org/sign?id=7&ac=ok")
    );

    // 10 KiB payload: refused when Entered (> 8 KiB), accepted when OS-delivered (<= 28 KiB).
    let large_st = base64url_encode(&vec![0x42u8; 10 * 1024]);
    let large_uri = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={large_st}");
    assert_eq!(
        take(&inbox, &large_uri, LinkOrigin::Entered),
        LinkRoute::Rejected { reason: LinkRejected::TooLong }
    );
    assert!(inbox.deliver(large_uri.clone()));
    let drained = tauri::async_runtime::block_on(inbox.take(None, "testnet")).unwrap();
    assert_eq!(drained.len(), 1);
    assert!(matches!(drained[0], LinkRoute::AppSign { .. }), "{drained:?}");

    // > 28 KiB payload is rejected even from OS.
    let huge_st = base64url_encode(&vec![0x42u8; 25 * 1024]);
    let huge_uri = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={huge_st}");
    assert!(inbox.deliver(huge_uri));
    let drained_huge = tauri::async_runtime::block_on(inbox.take(None, "testnet")).unwrap();
    assert_eq!(
        drained_huge,
        vec![LinkRoute::Rejected { reason: LinkRejected::TooLong }]
    );

    // Started or answered sign links are marked so app_sign_sheet refuses reopening them,
    // and SignError::Credits does not reopen a started approval (bytes are already parked).
    let live_route = take(&inbox, &sign_uri, LinkOrigin::Os);
    let LinkRoute::AppSign { link_id: live_id, .. } = live_route else {
        panic!("expected AppSign");
    };
    assert!(!inbox.sign.show(&live_id).unwrap().started);
    assert!(inbox.sign.start(&live_id).is_some());
    assert!(inbox.sign.show(&live_id).unwrap().started);
    assert!(
        !dw_engine::platform::SignError::Credits {
            needed: 200,
            available: 100,
        }
        .keeps_open()
    );
    assert!(!dw_engine::platform::SignError::BroadcastFailed.keeps_open());
}

#[test]
fn deep_link_callback_host_dns_limits_on_connect_and_sign() {
    let inbox = Inbox::default();
    let r = base64url_encode(&body());
    let st = base64url_encode(&[1, 2, 3, 4]);
    let invalid = LinkRoute::Rejected {
        reason: LinkRejected::Connect {
            reason: ConnectRejected::Invalid,
        },
    };

    let l63 = "a".repeat(63);
    let host_253 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(53));
    assert_eq!(host_253.len(), 253);
    let host_254 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(54));
    assert_eq!(host_254.len(), 254);
    let label_63 = format!("{l63}.example");
    let label_64 = format!("{}.example", "a".repeat(64));
    let giant = format!("{}.example", "a".repeat(400));

    for host in [host_253.as_str(), label_63.as_str()] {
        let connect = format!("dashpay://connect?v=2&n=t&r={r}&cb=https%3A%2F%2F{host}%2Fconnect");
        let route = take(&inbox, &connect, LinkOrigin::Os);
        let LinkRoute::AppConnect { returns_to, .. } = route else {
            panic!("expected AppConnect for {host}, got {route:?}");
        };
        assert_eq!(returns_to.as_deref(), Some(host));

        let sign = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={st}&cb=https%3A%2F%2F{host}%2Fsign");
        let route = take(&inbox, &sign, LinkOrigin::Os);
        let LinkRoute::AppSign { returns_to, .. } = route else {
            panic!("expected AppSign for {host}, got {route:?}");
        };
        assert_eq!(returns_to.as_deref(), Some(host));
    }

    for host in [
        host_254.as_str(),
        label_64.as_str(),
        giant.as_str(),
        "a..example",
        "yap.pr.",
    ] {
        let connect = format!("dashpay://connect?v=2&n=t&r={r}&cb=https%3A%2F%2F{host}%2Fconnect");
        assert_eq!(take(&inbox, &connect, LinkOrigin::Os), invalid, "connect {host}");

        let sign = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={st}&cb=https%3A%2F%2F{host}%2Fsign");
        assert_eq!(take(&inbox, &sign, LinkOrigin::Os), invalid, "sign {host}");
    }
}

#[test]
fn walletconnect_peer_https_host_enforces_dns_length_limits() {
    use crate::shell::links::peer_https_host;

    let l63 = "a".repeat(63);
    let host_253 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(53));
    assert_eq!(host_253.len(), 253);
    let host_254 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(54));
    assert_eq!(host_254.len(), 254);
    let label_63 = format!("{l63}.example");
    let label_64 = format!("{}.example", "a".repeat(64));

    assert_eq!(
        peer_https_host(&format!("https://{host_253}/app")).as_deref(),
        Some(host_253.as_str())
    );
    assert_eq!(
        peer_https_host(&format!("https://{label_63}/app")).as_deref(),
        Some(label_63.as_str())
    );
    assert_eq!(
        peer_https_host("https://bücher.example/app").as_deref(),
        Some("xn--bcher-kva.example")
    );
    assert_eq!(
        peer_https_host("https://xn--bcher-kva.example/app").as_deref(),
        Some("xn--bcher-kva.example")
    );

    for bad in [
        format!("https://{host_254}/app"),
        format!("https://{label_64}/app"),
        "https://.example/app".to_owned(),
        "https://a..example/app".to_owned(),
        "https://yap.pr./app".to_owned(),
        "https://-a.example/app".to_owned(),
        "https://a-.example/app".to_owned(),
        "https://localhost/app".to_owned(),
    ] {
        assert_eq!(peer_https_host(&bad), None, "should refuse {bad}");
    }
}
