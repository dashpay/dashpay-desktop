//! Core Max to the Platform address (`platform_fund(All)`) over the
//! scripted library: the quote and the fund agree, a build that is not the
//! plan is `credits.coins_changed` with nothing stored, the refusals before
//! signing, and the lock pending and resumed on its own outpoint.

use super::super::core_max::CoreCoins;
use super::super::credits::{CoreMaxArrivalBlock, CoreMaxShort};
use super::super::shield_drain::DrainCoin;
use super::*;

fn bip44(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        outpoint: OutPoint::new(Txid::from_byte_array([0x45; 32]), i),
        value,
        path: DerivationPath::from_str(&format!("m/44'/1'/0'/0/{i}")).unwrap(),
        fully_mixed: false,
        confirmed: true,
        held: false,
        held_reason: None,
    }
}

fn account() -> CoreCoins {
    CoreCoins {
        coins: vec![bip44(0, 400_000_000), bip44(1, 60_000_000)],
        left_duffs: 3_000,
        ..CoreCoins::default()
    }
}

fn late(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        confirmed: false,
        ..bip44(i, value)
    }
}

const TOTAL: u64 = 460_000_000;

fn maxer(fx: &Fixture, read: CoreCoins) -> Arc<FakeFund> {
    let lib = FakeFund::new(fx);
    *lib.core.lock().unwrap() = read;
    Arc::new(lib)
}

fn max_quote(fx: &Fixture, lib: &Arc<FakeFund>) -> Result<PlatformFundQuote, CreditsError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        fund::quote(&s, wallet, &*lib, FundAmount::All).await
    })
}

fn max_fund(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    max_duffs: u64,
) -> (Result<PlatformFundOutcome, CreditsError>, String) {
    let coin_set = super::super::core_max::coin_set(&lib.core.lock().unwrap().coins);
    fund_quoted(fx, lib, max_duffs, coin_set)
}

fn fund_quoted(
    fx: &Fixture,
    lib: &Arc<FakeFund>,
    max_duffs: u64,
    coin_set: [u8; 32],
) -> (Result<PlatformFundOutcome, CreditsError>, String) {
    let (wallet, grant) = (fx.wallet, grant(fx, max_duffs, 0));
    let g = grant.clone();
    let out = run(fx, lib, move |s, lib| async move {
        fund::fund(&s, wallet, &*lib, FundAmount::QuotedAll { coin_set }, &g).await
    });
    (out, grant)
}

fn unused(fx: &Fixture, grant: &str) {
    (fx.s.vault)
        .grant_purpose(grant, dw_vault::GrantKind::PlatformOp, Some(&fx.wallet.0))
        .unwrap();
}

/// While Platform does not answer, Max says so before Confirm, and a Confirm
/// shown earlier moves nothing.
#[test]
fn max_waits_for_platform_to_answer() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    max_quote(&fx, &lib).unwrap();
    lib.silent.store(true, Ordering::SeqCst);
    assert_eq!(
        max_quote(&fx, &lib).unwrap_err().code(),
        "platform.unavailable"
    );
    let (moved, grant) = max_fund(&fx, &lib, TOTAL);
    assert_eq!(moved.unwrap_err().code(), "platform.unavailable");
    unused(&fx, &grant);
    nothing_stored(&fx, &lib);
    lib.silent.store(false, Ordering::SeqCst);
    max_quote(&fx, &lib).unwrap();
}

/// The network goes to a version that credits no address of the old types
/// while Platform does not answer: Max says that it is unavailable, and once
/// it answers, that it is refused. Neither locks a coin.
#[test]
fn max_locks_nothing_while_platform_is_silent_at_a_version_that_refuses_it() {
    use super::super::platform_moves::tests::no_p2pkh_receivers;
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    max_quote(&fx, &lib).unwrap();
    lib.risen
        .store(no_p2pkh_receivers().protocol_version, Ordering::SeqCst);
    for (silent, code) in [
        (true, "platform.unavailable"),
        (false, "credits.preflight_refused"),
    ] {
        lib.silent.store(silent, Ordering::SeqCst);
        assert_eq!(max_quote(&fx, &lib).unwrap_err().code(), code);
        let (moved, grant) = max_fund(&fx, &lib, TOTAL);
        assert_eq!(moved.unwrap_err().code(), code);
        unused(&fx, &grant);
        nothing_stored(&fx, &lib);
    }
}

/// Nothing tracked or signed on the fund's step, which is not left
/// possibly sent: no lock exists to record in the activity.
fn nothing_stored(fx: &Fixture, lib: &Arc<FakeFund>) {
    use super::super::flows::DispatchState;
    let step = fund::fund_step(0);
    assert!(lib.tracked.lock().unwrap().is_empty(), "no lock tracked");
    assert!(lib.core_drained.lock().unwrap().is_empty());
    assert!((fx.s.leases.signed_lock_txids(fx.wallet, &step)).is_empty());
    assert_ne!(
        fx.s.leases.funding_status(fx.wallet, &step),
        Some(DispatchState::MaybeSent)
    );
}

/// The quote drains the account, the fee out of the lock; the fund under
/// exactly its grant spends those coins in one lock and applies it.
#[test]
fn core_max_fund_quote_and_execute_agree() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quote = max_quote(&fx, &lib).unwrap();
    let lock_fee = crate::fees::asset_lock_drain_fee(2);
    assert_eq!(
        (quote.total_duffs, quote.fee_duffs, quote.duffs),
        (TOTAL, lock_fee, TOTAL - lock_fee)
    );
    assert_eq!(quote.credits, (TOTAL - lock_fee) * 1_000 - fee());
    assert_eq!((quote.grant.max_duffs, quote.grant.max_credits), (TOTAL, 0));
    let max = quote.max.unwrap();
    assert_eq!(
        (max.inputs, max.left_duffs, max.arriving_duffs),
        (2, 3_000, 0)
    );

    lib.answer(Answer::Done(None));
    let (out, _) = fund_quoted(&fx, &lib, quote.grant.max_duffs, max.coin_set);
    let out = out.unwrap();
    assert!(
        matches!(out.state, PlatformFundState::Applied { .. }),
        "{out:?}"
    );
    let planned: Vec<OutPoint> = account().coins.iter().map(|c| c.outpoint).collect();
    assert_eq!(*lib.core_drained.lock().unwrap(), [planned]);
    let outpoint = lib.outpoint(0);
    assert_eq!(out.txid, outpoint.txid.to_string());
    assert_eq!(lib.applied(), [outpoint]);
    assert_eq!(lib.tracked.lock().unwrap()[0].amount, TOTAL - lock_fee);
    assert_eq!(
        *lib.core_fenced.lock().unwrap(),
        [true],
        "built and signed under the fence"
    );
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

/// A changed input set is `coins_changed` under the quote's grant,
/// before the lease: nothing stored, the grant unused; a quote of the coins
/// as they are funds.
#[test]
fn core_max_fund_refuses_coins_changed_since_the_quote() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quoted = max_quote(&fx, &lib).unwrap();
    let spent = CoreCoins {
        coins: account().coins[..1].to_vec(),
        ..account()
    };
    let mut swapped = account();
    swapped.coins[1] = bip44(9, swapped.coins[1].value - 1);
    let mut same_sum = account();
    let value = same_sum.coins.pop().unwrap().value;
    same_sum
        .coins
        .extend([bip44(8, value / 2), bip44(9, value / 2)]);
    let mut same_count = account();
    same_count.coins[0] = bip44(9, same_count.coins[0].value);
    let mut received = account();
    received.coins.push(bip44(10, 1_000));
    for read in [spent, swapped, same_sum, same_count, received] {
        *lib.core.lock().unwrap() = read;
        let (out, g) = fund_quoted(
            &fx,
            &lib,
            quoted.grant.max_duffs,
            quoted.max.unwrap().coin_set,
        );
        assert_eq!(out.unwrap_err(), CreditsError::CoinsChanged);
        unused(&fx, &g);
        nothing_stored(&fx, &lib);
    }
    let requoted = max_quote(&fx, &lib).unwrap().grant.max_duffs;
    lib.answer(Answer::Done(None));
    max_fund(&fx, &lib, requoted).0.unwrap();
    assert_eq!(lib.core_drained.lock().unwrap().len(), 1);
}

/// A build that is not the plan is refused unsigned: `coins_changed`,
/// nothing tracked, recorded or sent, and the next Max funds.
#[test]
fn core_max_fund_signs_exactly_the_planned_coins() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    *lib.core_built.lock().unwrap() = Some([account().coins, vec![bip44(7, 5_000)]].concat());
    let (out, _) = max_fund(&fx, &lib, TOTAL);
    assert_eq!(out.unwrap_err(), CreditsError::CoinsChanged);
    nothing_stored(&fx, &lib);
    *lib.core_built.lock().unwrap() = None;
    lib.answer(Answer::Done(None));
    max_fund(&fx, &lib, TOTAL).0.unwrap();
    assert_eq!(lib.core_drained.lock().unwrap().len(), 1);
}

/// The refusals before signing, each leaving the grant unused and nothing
/// stored: a held coin, more than 50 coins, a grant below the coins' sum,
/// the wallet mixing, another move of its coins running.
#[test]
fn core_max_fund_refuses_before_signing() {
    let fx = Fixture::new(0);
    let mut held = account();
    held.coins[0].held = true;
    let lib = maxer(&fx, held);
    assert_eq!(code(max_quote(&fx, &lib)), "credits.coins_locked");
    let (out, g) = max_fund(&fx, &lib, TOTAL);
    assert_eq!(code(out), "credits.coins_locked");
    unused(&fx, &g);
    nothing_stored(&fx, &lib);

    let many = CoreCoins {
        coins: (0..51).map(|i| bip44(i, 1_000_000)).collect(),
        ..CoreCoins::default()
    };
    let lib = maxer(&fx, many);
    let refused = CreditsError::TooManyInputs {
        inputs: 51,
        max: 50,
    };
    assert_eq!(max_quote(&fx, &lib).unwrap_err(), refused);
    let (out, g) = max_fund(&fx, &lib, 51_000_000);
    assert_eq!(out.unwrap_err(), refused);
    unused(&fx, &g);

    let lib = maxer(&fx, account());
    let (out, g) = max_fund(&fx, &lib, TOTAL - 1);
    assert_eq!(code(out), "platform.grant_exceeded");
    unused(&fx, &g);

    fx.s.coinjoin.set_mixing_for_test(fx.wallet, true);
    assert_eq!(code(max_quote(&fx, &lib)), "credits.mixing_active");
    let (out, g) = max_fund(&fx, &lib, TOTAL);
    assert_eq!(code(out), "credits.mixing_active");
    unused(&fx, &g);
    fx.s.coinjoin.set_mixing_for_test(fx.wallet, false);
    let sweep = fx.s.coinjoin.claim_sweep(fx.wallet).unwrap();
    assert_eq!(code(max_quote(&fx, &lib)), "credits.move_running");
    let (out, g) = max_fund(&fx, &lib, TOTAL);
    assert_eq!(code(out), "credits.move_running");
    unused(&fx, &g);
    drop(sweep);
    nothing_stored(&fx, &lib);
}

/// A lock below the fund's floor is refused before signing, with what Max
/// would move, what the other accounts hold and what is still arriving.
#[test]
fn core_max_fund_refuses_below_the_floor() {
    let fx = Fixture::new(0);
    let floor = fee() / 1_000 + 1;
    let fee = crate::fees::asset_lock_drain_fee(1);
    let read = CoreCoins {
        coins: vec![bip44(0, floor + fee - 1)],
        left_duffs: 3_000,
        arriving_duffs: 80_000,
        arriving: vec![late(1, 80_000)],
        ..CoreCoins::default()
    };
    let lib = maxer(&fx, read);
    let below = CreditsError::BelowMinimum {
        min: floor,
        max: Some(CoreMaxShort {
            duffs: floor - 1,
            left_duffs: 3_000,
            arriving_duffs: 80_000,
            arriving_clears: true,
            arriving_block: None,
            held_duffs: 0,
            held_reason: None,
            other_arriving_duffs: 0,
        }),
    };
    assert_eq!(max_quote(&fx, &lib).unwrap_err(), below);
    let (out, g) = max_fund(&fx, &lib, floor + fee - 1);
    assert_eq!(out.unwrap_err(), below);
    unused(&fx, &g);
    nothing_stored(&fx, &lib);
}

/// As the shield's: below the fund's floor, whether Max would clear it once
/// every arriving coin is final, by the same plan over all the coins.
#[test]
fn core_max_fund_says_whether_the_arriving_coins_would_clear() {
    let fx = Fixture::new(0);
    let floor = fee() / 1_000 + 1;
    let readiness = |coins: Vec<DrainCoin>, arriving: Vec<DrainCoin>| {
        let read = CoreCoins {
            coins,
            left_duffs: 0,
            arriving_duffs: arriving.iter().map(|c| c.value).sum(),
            arriving,
            ..CoreCoins::default()
        };
        match max_quote(&fx, &maxer(&fx, read)).unwrap_err() {
            CreditsError::BelowMinimum { max: Some(m), .. } => {
                (m.arriving_clears, m.arriving_block)
            }
            refused => panic!("{refused:?}"),
        }
    };
    let clears = |coins, arriving| readiness(coins, arriving).0;
    let at = |n: usize| floor + crate::fees::asset_lock_drain_fee(n);
    assert!(!clears(vec![], vec![]));
    assert!(!clears(vec![bip44(0, 1_000)], vec![]));
    assert!(!clears(vec![], vec![late(0, 5_000)]));
    assert!(clears(vec![], vec![late(0, at(1))]));
    assert!(!clears(vec![], vec![late(0, at(1) - 1)]));
    assert!(clears(vec![bip44(0, 1_000)], vec![late(1, at(2) - 1_000)]));
    assert!(!clears(vec![bip44(0, 1_000)], vec![late(1, at(2) - 1_001)]));
    let locked = DrainCoin {
        held: true,
        held_reason: None,
        ..late(0, 10 * at(1))
    };
    assert_eq!(
        readiness(vec![], vec![locked]),
        (false, Some(CoreMaxArrivalBlock::Held))
    );
    let many: Vec<_> = (1..=50).map(|i| late(i, 1_000_000)).collect();
    assert_eq!(
        readiness(vec![bip44(0, 1_000)], many.clone()),
        (false, Some(CoreMaxArrivalBlock::InputCap))
    );
    assert!(clears(vec![bip44(0, 1_000)], many[..49].to_vec()));
}

/// A Max lock signed and out but not applied pends; after a restart (a new
/// library over the same tracked rows) a new Max is refused on it and the
/// resume applies that same outpoint, never a new lock.
#[test]
fn kill_after_drain_lock_signed_resumes_same_outpoint() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    lib.refuse(Answer::Failed);
    let out = max_fund(&fx, &lib, TOTAL).0.unwrap();
    assert!(
        matches!(out.state, PlatformFundState::NotApplied { .. }),
        "{out:?}"
    );
    let outpoint = lib.outpoint(0);

    let restarted = maxer(&fx, account());
    *restarted.tracked.lock().unwrap() = lib.tracked.lock().unwrap().clone();
    let lib = restarted;
    assert_eq!(
        pending_of(&fx, &lib),
        [(outpoint.txid.to_string(), true, false)]
    );
    assert_eq!(
        max_fund(&fx, &lib, TOTAL).0.unwrap_err(),
        CreditsError::FundPending {
            txid: outpoint.txid.to_string()
        }
    );
    lib.answer(Answer::Done(None));
    let state = resume_of(&fx, &lib, outpoint).unwrap();
    assert!(
        matches!(state, PlatformFundState::Applied { .. }),
        "{state:?}"
    );
    assert_eq!(lib.applied(), [outpoint]);
    assert!(lib.core_drained.lock().unwrap().is_empty(), "no new lock");
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0);
}

/// A CoinJoin account 0 coin, as a mixed Max reads it.
fn mixed(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        outpoint: OutPoint::new(Txid::from_byte_array([0x9d; 32]), i),
        path: DerivationPath::from_str(&format!("m/9'/1'/4'/0'/0/{i}")).unwrap(),
        fully_mixed: true,
        ..bip44(i, value)
    }
}

/// Mixed coins count only when the user includes them: `All` leaves them
/// behind, `AllWithMixed` quotes them as swept to the Dash wallet first and
/// then locked with the others. Nothing mixed is ever funded: the fund reads without
/// them, so a mixed quote's set and a mixed amount are `coins_changed`,
/// nothing stored, the grant unused.
#[test]
fn core_max_fund_takes_mixed_coins_only_when_included_and_never_funds_them() {
    let fx = Fixture::new(0);
    let mut read = account();
    read.coins.push(mixed(0, 40_000_000));
    let lib = maxer(&fx, read);
    let wallet = fx.wallet;

    let core = max_quote(&fx, &lib).unwrap();
    let core_max = core.max.unwrap();
    assert_eq!(
        (core.total_duffs, core_max.inputs, core_max.mixed_duffs),
        (TOTAL, 2, 0)
    );
    assert_eq!(core_max.left_duffs, 3_000 + 40_000_000);

    let both = run(&fx, &lib, move |s, lib| async move {
        fund::quote(&s, wallet, &*lib, FundAmount::AllWithMixed).await
    })
    .unwrap();
    let both_max = both.max.unwrap();
    assert_eq!(
        (both.total_duffs, both_max.inputs, both_max.mixed_duffs),
        (TOTAL + 40_000_000, 3, 40_000_000)
    );
    assert_eq!(both_max.left_duffs, 3_000);
    let bound = crate::fees::asset_lock_drain_fee;
    assert_eq!(both.fee_duffs, 19_200 + bound(3));
    assert_ne!(both_max.coin_set, core_max.coin_set);

    let (out, g) = fund_quoted(&fx, &lib, both.grant.max_duffs, both_max.coin_set);
    assert_eq!(out.unwrap_err(), CreditsError::CoinsChanged);
    unused(&fx, &g);
    nothing_stored(&fx, &lib);

    let g = grant(&fx, both.grant.max_duffs, 0);
    let g2 = g.clone();
    let out = run(&fx, &lib, move |s, lib| async move {
        fund::fund(&s, wallet, &*lib, FundAmount::AllWithMixed, &g2).await
    });
    assert_eq!(out.unwrap_err(), CreditsError::CoinsChanged);
    unused(&fx, &g);
    nothing_stored(&fx, &lib);
}

/// A mixed Max to Platform sends the mixed coins to the Dash wallet first,
/// and the next Max spends what that sweep returns beside the core coins:
/// the returned output counts against the lock's input cap now, so the
/// quote never promises a next Max the cap would refuse.
#[test]
fn mixed_platform_max_counts_the_swept_output_against_the_cap() {
    let cap = super::super::shielded_pool::MAX_LOCK_INPUTS;
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let quote = |lib: &Arc<FakeFund>| {
        run(&fx, lib, move |s, lib| async move {
            fund::quote(&s, wallet, &*lib, FundAmount::AllWithMixed).await
        })
    };
    let read = |core: usize| CoreCoins {
        coins: (0..core as u32)
            .map(|i| bip44(i, 2_000_000))
            .chain([mixed(0, 40_000_000)])
            .collect(),
        ..CoreCoins::default()
    };
    let fits = maxer(&fx, read(cap - 1));
    assert_eq!(quote(&fits).unwrap().max.unwrap().inputs as usize, cap);
    let full = maxer(&fx, read(cap));
    assert_eq!(
        quote(&full).unwrap_err(),
        CreditsError::TooManyInputs {
            inputs: cap as u64 + 1,
            max: cap as u64,
        }
    );
}

/// While an earlier add may have been sent, Max says so at the quote, as an
/// amount does, though it moves other coins. Once it is known that it was not
/// sent, Max runs again. A payment that only holds coins doesn't stop it.
#[test]
fn core_max_fund_quote_names_an_add_of_unknown_outcome() {
    let mut fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let payment = crate::send::SpendOwner::Tx(Txid::from_byte_array([0x99; 32]));
    let coin = OutPoint::new(Txid::from_byte_array([0x98; 32]), 0);
    fx.s.spends.reserve(fx.wallet, payment, [coin]);
    max_quote(&fx, &lib).unwrap();

    *lib.funding.lock().unwrap() = Script::LostUntracked;
    let refused = fund_of(&fx, &lib).unwrap_err();
    assert_eq!(refused.code(), "platform.broadcast_unknown");
    drop(lib);
    reopen(&mut fx);
    let now = crate::events::unix_now();
    (fx.s.leases).set_release_at(fx.wallet, &fund::fund_step(0), now - 2 * unsent::DAY);
    let lib = maxer(&fx, account());
    assert_eq!(max_quote(&fx, &lib).unwrap_err(), refused);
    assert_eq!(quote_of(&fx, &lib, 1_000_000).unwrap_err(), refused);

    unsent::synced_to(&fx, now);
    max_quote(&fx, &lib).unwrap();
}

/// A cancel while the fund waits for the wallet's coins ends it for the
/// caller at once. Its own task goes on to the check, where it ends too: it
/// lets go of the coins and of the CoinJoin claim, with the grant unused and
/// nothing stored, and the next Max funds.
#[test]
fn a_cancelled_max_fund_lets_go_of_the_coins() {
    use super::super::shielded::move_progress;
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quote = max_quote(&fx, &lib).unwrap();
    let coin_set = quote.max.unwrap().coin_set;
    let (wallet, approved) = (fx.wallet, grant(&fx, quote.grant.max_duffs, 0));
    let eventually = |what: &str, holds: &dyn Fn() -> bool| {
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while !holds() {
            assert!(std::time::Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let coins = fx.engine.block_on(fx.s.coin_fence(wallet)).unwrap();
    let (s, fund_lib, g) = (Arc::clone(&fx.s), Arc::clone(&lib), approved.clone());
    let call = fx.s.rt.spawn(async move {
        let session = Arc::clone(&s);
        let own = async {
            (session.rt)
                .spawn(move_progress::inherit(async move {
                    let all = FundAmount::QuotedAll { coin_set };
                    fund::fund(&s, wallet, &*fund_lib, all, &g).await
                }))
                .await
                .unwrap()
        };
        let own = move_progress::limited(&session, own);
        let done = fund::progress_outcome;
        move_progress::report_credits(&session, wallet, Some(7), own, done).await
    });
    eventually("the fund claims the coins", &|| {
        fx.s.coinjoin.claim_sweep(wallet).is_err()
    });
    assert!(fx.s.dashpay(wallet).cancel_move_check(7).unwrap());
    let ended = fx.engine.block_on(call).unwrap();
    assert_eq!(ended.unwrap_err().code(), "platform.cancelled");

    drop(coins);
    eventually("the claim is free", &|| {
        fx.s.coinjoin.claim_sweep(wallet).is_ok()
    });
    eventually("the coins are free", &|| {
        let fence = fx.engine.block_on(fx.s.try_coin_fence(wallet));
        fence.unwrap().is_some()
    });
    unused(&fx, &approved);
    nothing_stored(&fx, &lib);
    lib.answer(Answer::Done(None));
    max_fund(&fx, &lib, quote.grant.max_duffs).0.unwrap();
}
