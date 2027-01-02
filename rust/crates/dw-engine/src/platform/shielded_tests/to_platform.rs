//! Shielded → Platform (C-routes D-C1, C1b): `unshield_to_platform` and its
//! quote over the scripted library. The own-address rule (C1-1) refuses a
//! foreign `to` before the grant; the gates, the pending outcomes and the
//! error mapping are `unshield_to_core`'s, rerun for the new call.

use super::*;

/// An unshield to a Platform address of `credits` under `grant`.
fn unshield(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    credits: u64,
    to: Option<String>,
    grant: &str,
    confirmed: bool,
) -> Result<super::super::shielded::UnshieldToPlatformOutcome, ShieldedError> {
    let (wallet, grant) = (fx.wallet, grant.to_owned());
    run(fx, lib, move |s, lib| async move {
        let to = to.as_deref();
        pool::unshield_to_platform(&s, wallet, &*lib, credits, to, &grant, confirmed).await
    })
}

fn lease(fx: &Fixture) -> String {
    fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * NOTE)])
}

/// A Platform address of this network outside the wallet's payment account.
fn foreign() -> String {
    platform_text(PlatformAddress::P2pkh([0xee; 20]))
}

#[test]
fn unshield_to_platform_quote_follows_platforms_unshield_rules() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let quote = run(&fx, &lib, |_, lib| async move {
        pool::unshield_to_platform_quote(&*lib, NOTE, None).await
    })
    .unwrap();
    let fee = fee_of(NOTE, ShieldedFeeKind::Unshield);
    assert_eq!(
        (quote.credits, quote.fee_credits, quote.total_credits),
        (NOTE, fee, NOTE + fee)
    );
    assert_eq!(quote.expected_duffs, None);
    assert_eq!(quote.grant.max_credits, NOTE + fee);
    assert!(fee > fee_of(NOTE, ShieldedFeeKind::Base));
    let own = run(&fx, &lib, |_, lib| async move {
        let to = platform_text(own_platform(2));
        pool::unshield_to_platform_quote(&*lib, NOTE, Some(&to)).await
    })
    .unwrap();
    assert_eq!(own, quote);

    let refused = run(&fx, &lib, |_, lib| async move {
        let lib = &*lib;
        let mainnet = own_platform(0).to_bech32m_string(Network::Mainnet);
        vec![
            pool::unshield_to_platform_quote(lib, 0, None).await,
            pool::unshield_to_platform_quote(lib, NOTE, Some(&foreign())).await,
            pool::unshield_to_platform_quote(lib, NOTE, Some(&mainnet)).await,
            pool::unshield_to_platform_quote(lib, NOTE, Some(&payee_text())).await,
            pool::unshield_to_platform_quote(lib, NOTE, Some(&core_address(3).to_string())).await,
            pool::unshield_to_platform_quote(lib, 2 * NOTE, None).await,
        ]
    });
    let refused: Vec<_> = refused.into_iter().map(Result::unwrap_err).collect();
    assert_eq!(
        refused[0],
        ShieldedError::BelowMinimum { min: 1, max: None }
    );
    assert_eq!(
        refused[1],
        ShieldedError::InvalidAddress {
            detail: "not this wallet's Platform address".into()
        }
    );
    for r in &refused[2..5] {
        assert_eq!(r.code(), "shielded.invalid_address", "{r:?}");
    }
    assert_eq!(refused[5].code(), "shielded.insufficient_funds");

    let below = Arc::new(FakeShielded::at(11, 11));
    let gated = run(&fx, &below, |_, lib| async move {
        code(pool::unshield_to_platform_quote(&*lib, NOTE, None).await)
    });
    assert_eq!(gated, "shielded.not_active");
}

/// The unshield pays the wallet's Platform receive address when given no
/// `to`, else the own address given, through the library's keyset
/// unshield, charged its quote.
#[test]
fn unshield_to_platform_pays_the_receive_address_or_an_own_one() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let fvk = fx.s.vault.shielded_viewing_key(&fx.wallet.0).unwrap();
    for (to, want) in [
        (None, own_platform(0)),
        (
            Some(format!(" {} ", platform_text(own_platform(2)))),
            own_platform(2),
        ),
    ] {
        let l = lease(&fx);
        let out = unshield(&fx, &lib, NOTE, to, &l, false).unwrap();
        assert_eq!(out.to, platform_text(want));
        assert_eq!(
            (out.credits, out.state, out.unresolved),
            (NOTE, ShieldedSpendState::Done, None)
        );
        assert_eq!(
            lib.spent().pop().unwrap(),
            Spent {
                operation: "unshield",
                account: 0,
                to: platform_text(want),
                credits: NOTE,
                memo: Vec::new(),
                fvk,
            }
        );
        let fee = fee_of(NOTE, ShieldedFeeKind::Unshield);
        assert_eq!(fx.credits_spent(&l), NOTE + fee);
    }
}

/// C1-1: a `to` outside the wallet's payment account, or one that cannot
/// be checked, is refused before the grant is redeemed or a key leaves
/// the vault.
#[test]
fn unshield_to_platform_refuses_a_foreign_to() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    for to in [foreign(), payee_text(), core_address(3).to_string()] {
        let grant = fx.grant(10 * NOTE);
        let refused = unshield(&fx, &lib, NOTE, Some(to), &grant, false);
        assert_eq!(code(refused), "shielded.invalid_address");
        assert!(fx.unused(&grant), "the refusal keeps the grant");
    }
    *lib.platform.lock().unwrap() = None;
    for to in [None, Some(platform_text(own_platform(1)))] {
        let grant = fx.grant(10 * NOTE);
        let refused = unshield(&fx, &lib, NOTE, to, &grant, false);
        assert_eq!(code(refused), "storage");
        assert!(fx.unused(&grant));
    }
    assert!(lib.spent().is_empty(), "no key left the vault");
}

/// Mainnet passes the flag (on since its funds ruling) and reaches the
/// later gates: the quote prices the unshield as on every network, below
/// the pool's protocol version it is `shielded.not_active`, an own-address
/// read that fails keeps the grant, and the unshield pays the mainnet
/// receive address.
#[test]
fn unshield_to_platform_on_mainnet_reaches_the_later_gates() {
    let fx = Fixture::new(0);
    let on_mainnet = |lib: FakeShielded| {
        Arc::new(FakeShielded {
            network: Network::Mainnet,
            ..lib
        })
    };
    let lib = on_mainnet(FakeShielded::default());
    let quote = run(&fx, &lib, |_, lib| async move {
        pool::unshield_to_platform_quote(&*lib, NOTE, None).await
    })
    .unwrap();
    let fee = fee_of(NOTE, ShieldedFeeKind::Unshield);
    assert_eq!((quote.credits, quote.fee_credits), (NOTE, fee));
    let below = on_mainnet(FakeShielded::at(11, 11));
    let gated = run(&fx, &below, |_, lib| async move {
        code(pool::unshield_to_platform_quote(&*lib, NOTE, None).await)
    });
    assert_eq!(gated, "shielded.not_active");

    let out = unshield(&fx, &lib, NOTE, None, &lease(&fx), false).unwrap();
    assert_eq!(out.to, own_platform(0).to_bech32m_string(Network::Mainnet));
    assert_eq!(out.state, ShieldedSpendState::Done);
    assert_eq!(lib.spent().len(), 1);

    *lib.platform.lock().unwrap() = None;
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE, None, &grant, true)),
        "storage"
    );
    assert!(fx.unused(&grant), "the grant is not redeemed");
    assert_eq!(lib.spent().len(), 1, "no key left the vault");
}

/// The facade on a mainnet session passes the flag to the wallet: a
/// wallet the session never had reads as such, not `feature_off`.
#[test]
fn the_facade_passes_unshield_to_platform_on_mainnet_to_the_wallet() {
    use super::super::journal_tests::{Recorder, engine};
    use super::super::topup_tests::options;
    let dir = dw_testutil::private_tempdir();
    let engine = engine(dir.path(), Arc::new(Recorder::default()));
    let s = engine
        .block_on(engine.open_network(DashNetwork::Mainnet, options()))
        .unwrap();
    let dashpay = s.dashpay(crate::WalletId([0x5c; 32]));
    let quote = engine.block_on(dashpay.unshield_to_platform_quote(NOTE, None));
    assert_eq!(code(quote), "wallet_not_found");
    let call =
        engine.block_on(dashpay.unshield_to_platform(NOTE, None, "grant".into(), true, None, None));
    assert_eq!(code(call), "wallet_not_found");
}

/// Without the dispatch hook nothing is quoted, read or signed: never the
/// seed path, which the library would send unhooked.
#[test]
fn unshield_to_platform_refused_without_hook() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    lib.unhooked.store(true, Ordering::SeqCst);
    *lib.platform.lock().unwrap() = None;
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE, None, &grant, false)),
        "platform.unavailable"
    );
    assert_eq!(lib.refreshes.load(Ordering::SeqCst), 0, "nothing quoted");
    assert!(fx.unused(&grant));

    // Read again under the wallet's lock: gone by then, still refused.
    lib.unhooked.store(true, Ordering::SeqCst);
    *lib.hook_reads.lock().unwrap() = [true].into();
    *lib.platform.lock().unwrap() = Some(pool::PlatformPool {
        receive: own_platform(0),
        addresses: (0..3).map(own_platform).collect(),
    });
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE, None, &grant, false)),
        "platform.unavailable"
    );
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty(), "no key left the vault");
}

/// A library that cannot spend from the key set refuses a move to Platform
/// as it refuses one without the hook: nothing quoted, the grant kept, no
/// key out of the vault.
#[test]
fn unshield_to_platform_refused_while_the_library_cannot_spend_from_the_key_set() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    lib.no_keyset_spends.store(true, Ordering::SeqCst);
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE, None, &grant, false)),
        "platform.unavailable"
    );
    assert_eq!(lib.refreshes.load(Ordering::SeqCst), 0, "nothing quoted");
    assert!(fx.unused(&grant));
    assert!(lib.spent().is_empty(), "no key left the vault");
}

/// The journal and `confirm_unrecorded` gates, as `unshield_to_core`'s: an
/// unread journal refuses, a marked unrecorded spend refuses until
/// confirmed, each before the grant.
#[test]
fn unshield_to_platform_waits_for_the_journal_and_a_confirmed_unrecorded_spend() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    lib.loses_record.store(true, Ordering::SeqCst);
    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "unshield",
        reason: "proof fetch failed".into(),
    });
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).unwrap();
    assert_eq!(
        (out.state, out.unresolved),
        (ShieldedSpendState::Pending, None)
    );
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE / 4, None, &grant, false)),
        "shielded.unrecorded_spend"
    );
    assert!(fx.unused(&grant));
    let spent = lib.spent().len();
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), true).unwrap();
    assert_eq!(out.state, ShieldedSpendState::Done);
    assert_eq!(lib.spent().len(), spent + 1);

    fx.s.leases.load_journal(None, Vec::new(), Vec::new());
    assert!(!fx.s.leases.journal_ready());
    let grant = fx.grant(10 * NOTE);
    assert_eq!(
        code(unshield(&fx, &lib, NOTE / 4, None, &grant, true)),
        "platform.unavailable"
    );
    assert!(fx.unused(&grant));
}

/// A submit that fails after signing is pending whenever the library still
/// holds the spend (its signed transition armed, or its notes), so no host
/// offers it again; an unconfirmed broadcast names the library's record.
/// A refusal before anything was sent, and Platform's pool floor, are
/// errors, with the quote charged once the keys were out.
#[test]
fn unshield_to_platform_failures_after_signing() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let charged = NOTE / 4 + fee_of(NOTE / 4, ShieldedFeeKind::Unshield);

    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "unshield",
        reason: "proof fetch failed".into(),
    });
    let l = lease(&fx);
    let out = unshield(&fx, &lib, NOTE / 4, None, &l, false).unwrap();
    assert_eq!(
        (out.state, out.unresolved),
        (ShieldedSpendState::Pending, Some(unresolved(0)))
    );
    assert_eq!(fx.credits_spent(&l), charged);

    *lib.after_failure.lock().unwrap() = AfterFailure::Armed;
    lib.fail_with(PlatformWalletError::ShieldedBroadcastFailed(
        "rejected".into(),
    ));
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).unwrap();
    assert_eq!(
        (out.state, out.unresolved),
        (ShieldedSpendState::Pending, Some(unresolved(1)))
    );

    *lib.after_failure.lock().unwrap() = AfterFailure::Held;
    lib.fail_with(PlatformWalletError::ShieldedDispatchRefused {
        reason: "the plan check failed".into(),
    });
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).unwrap();
    assert_eq!(
        (out.state, out.unresolved),
        (ShieldedSpendState::Pending, None)
    );

    *lib.after_failure.lock().unwrap() = AfterFailure::Free;
    lib.fail_with(PlatformWalletError::ShieldedDispatchRefused {
        reason: "the plan check failed".into(),
    });
    assert_eq!(
        code(unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false)),
        "shielded.spend_refused"
    );
    let pool_text = "state transition broadcast failed: Shielded pool has insufficient notes \
                     for outgoing transition: pool has 3 notes but minimum 250 required";
    lib.fail_with(PlatformWalletError::ShieldedBroadcastFailed(
        pool_text.into(),
    ));
    let l = lease(&fx);
    assert_eq!(
        unshield(&fx, &lib, NOTE / 4, None, &l, false).unwrap_err(),
        ShieldedError::PoolTooSmall {
            notes: 3,
            required: 250,
        }
    );
    assert_eq!(fx.credits_spent(&l), charged);

    *lib.after_failure.lock().unwrap() = AfterFailure::Unreadable;
    lib.fail_with(PlatformWalletError::ShieldedBroadcastFailed(
        "rejected".into(),
    ));
    match unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false) {
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact })) => {
            assert_eq!(artifact, "shielded unshield")
        }
        other => panic!("not broadcast_unknown: {other:?}"),
    }
}

/// A held pool-floor refusal of `unshield_to_platform` stays pending with the
/// hold in place and carries the pool-floor reason (`pool_too_small`).
#[test]
fn a_held_pool_floor_refusal_of_unshield_to_platform_carries_the_pool_floor_reason() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let pool_text = "state transition broadcast failed: Shielded pool has insufficient notes \
                     for outgoing transition: pool has 3 notes but minimum 250 required";

    *lib.after_failure.lock().unwrap() = AfterFailure::Held;
    lib.fail_with(PlatformWalletError::ShieldedBroadcastFailed(
        pool_text.into(),
    ));
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).unwrap();
    assert_eq!(out.state, ShieldedSpendState::Pending);
    assert_eq!(
        serde_json::to_value(&out).unwrap()["pending_reason"],
        serde_json::json!({ "kind": "pool_too_small", "notes": 3, "required": 250 })
    );
    assert!(!lib.held.lock().unwrap().is_empty());

    lib.fail_with(PlatformWalletError::ShieldedSpendUnconfirmed {
        refusal: None,
        operation: "unshield",
        reason: pool_text.into(),
    });
    let out = unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).unwrap();
    assert_eq!(out.state, ShieldedSpendState::Pending);
    assert!(out.unresolved.is_some());
    assert_eq!(
        serde_json::to_value(&out).unwrap()["pending_reason"],
        serde_json::json!({ "kind": "pool_too_small", "notes": 3, "required": 250 })
    );
}

/// A double submit: two unshields under one grant. The wallet's lock runs
/// them one at a time and the second finds the grant already redeemed,
/// `platform.grant_invalid` with no key out, so the library sends one.
#[test]
fn unshield_to_platform_double_submit_sends_once() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let wallet = fx.wallet;
    let grant = fx.grant(NOTE + fee_of(NOTE, ShieldedFeeKind::Unshield));
    let (s, l, lib2) = (Arc::clone(&fx.s), grant.clone(), Arc::clone(&lib));
    let results = fx.engine.block_on(async move {
        let call = || {
            let (s, lib, l) = (Arc::clone(&s), Arc::clone(&lib2), l.clone());
            tokio::spawn(async move {
                pool::unshield_to_platform(&s, wallet, &*lib, NOTE, None, &l, false).await
            })
        };
        let (a, b) = (call(), call());
        [a.await.unwrap(), b.await.unwrap()]
    });
    let done = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(done, 1, "{results:?}");
    let refused = results.into_iter().find_map(Result::err).unwrap();
    assert_eq!(refused.code(), "platform.grant_invalid");
    assert_eq!(lib.spent().len(), 1, "the library sent one unshield");
}

/// The library's call runs with the wallet's unshield intent standing (the
/// address and the quoted credits the hook checks the signed transition
/// against); the record row the hook notes there is the outcome's, and the
/// intent is gone once the call returns.
#[test]
fn unshield_to_platform_reports_the_record_its_hook_armed() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let (s, wallet) = (Arc::clone(&fx.s), fx.wallet);
    *lib.probe.lock().unwrap() = Some(Box::new(move || {
        let mut intents = s.platform.unshield_intents.lock().unwrap();
        let Some(intent) = intents.get_mut(&wallet) else {
            return false;
        };
        let seen = (intent.to, intent.credits) == (own_platform(2), NOTE);
        intent.record = Some("from-shielded-ab".into());
        seen
    }));
    let to = Some(platform_text(own_platform(2)));
    let out = unshield(&fx, &lib, NOTE, to, &lease(&fx), false).unwrap();
    assert_eq!(lib.probed.lock().unwrap().as_slice(), [true]);
    assert_eq!(out.record.as_deref(), Some("from-shielded-ab"));
    assert!(fx.s.platform.unshield_intents.lock().unwrap().is_empty());

    // A send stands no intent; a failed unshield leaves none behind.
    let l = lease(&fx);
    let out = run(&fx, &lib, move |s, lib| async move {
        pool::send(
            &s,
            wallet,
            &*lib,
            (&payee_text(), NOTE / 4),
            None,
            &l,
            Default::default(),
        )
        .await
    });
    assert!(out.is_ok());
    assert_eq!(lib.probed.lock().unwrap().as_slice(), [true, false]);
    lib.fail_with(PlatformWalletError::ShieldedDispatchRefused {
        reason: "the plan check failed".into(),
    });
    assert!(unshield(&fx, &lib, NOTE / 4, None, &lease(&fx), false).is_err());
    assert!(fx.s.platform.unshield_intents.lock().unwrap().is_empty());
}

/// A move made for an identity top-up hands the hook that top-up with its
/// intent, for the record it writes before the send; a plain one hands none.
#[test]
fn an_unshield_for_a_top_up_names_it_to_the_hook() {
    use super::super::platform_addresses::TopUpIntent;
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded::default());
    let top_up = TopUpIntent {
        identity: "an identity".into(),
        credits: NOTE / 4,
    };
    for named in [Some(top_up), None] {
        let (s, wallet, want) = (Arc::clone(&fx.s), fx.wallet, named.clone());
        *lib.probe.lock().unwrap() = Some(Box::new(move || {
            let intents = s.platform.unshield_intents.lock().unwrap();
            intents.get(&wallet).is_some_and(|i| i.top_up == want)
        }));
        let l = lease(&fx);
        run(&fx, &lib, move |s, lib| async move {
            let to = (None, named);
            pool::unshield_to_platform_fee(&s, wallet, &*lib, (NOTE / 2, None), to, &l, false).await
        })
        .unwrap();
    }
    assert_eq!(lib.probed.lock().unwrap().as_slice(), [true, true]);
}

/// Where Platform credits no P2PKH address, an unshield to the wallet's own
/// one is refused at each quote and at the spend, before a note is reserved or
/// a grant redeemed; one to the Dash wallet still goes.
#[test]
fn no_unshield_pays_an_address_platform_does_not_credit() {
    use crate::platform::platform_moves::tests::no_p2pkh_receivers;
    use crate::platform::shielded_move::{self as moves, ShieldedMoveTo};

    let fx = Fixture::new(0);
    let version = no_p2pkh_receivers().protocol_version;
    let lib = Arc::new(FakeShielded::at(version, version));
    let quoted = run(&fx, &lib, |_, lib| async move {
        let to = platform_text(own_platform(2));
        [
            pool::unshield_to_platform_quote(&*lib, NOTE, None).await,
            pool::unshield_to_platform_quote(&*lib, NOTE, Some(&to)).await,
            moves::move_quote(&*lib, ShieldedMoveTo::Platform, NOTE, 5).await,
        ]
    });
    for quote in quoted {
        assert_eq!(quote.unwrap_err(), ShieldedError::SpendRefused);
    }
    let grant = fx.grant(10 * NOTE);
    let refused = unshield(&fx, &lib, NOTE, None, &grant, false);
    assert_eq!(refused.unwrap_err(), ShieldedError::SpendRefused);
    assert!(fx.unused(&grant), "the grant kept");
    assert!(lib.spent().is_empty(), "nothing reached the library");

    // From this version on the fee pays for the quorum's signature too.
    let credits = NOTE / 3 * 2;
    let to_core = run(&fx, &lib, |_, lib| async move {
        moves::move_quote(&*lib, ShieldedMoveTo::Core, credits, 5).await
    });
    assert_eq!(to_core.unwrap().credits, credits);
}
