//! Coin control for a payment to a Shielded address (`coin_choice.rs`): the
//! plan's rules, the payment over the scripted library (its quote bound to
//! the chosen coins, funded under that quote's grant alone), and the real
//! library's lock of a wallet whose coins the test credits. As in
//! `core_max_lib_tests.rs`, no SPV client runs there, so a signed build
//! stops at the broadcast.

use std::collections::HashSet;
use std::sync::Arc;

use dashcore::{OutPoint, Txid};

use super::super::lease::FlowOutcome;
use super::super::lease::session_tests::{Fixture as Wallet, fixture as wallet_fixture};
use super::*;
use crate::platform::coin_choice::{self, ChosenCoins};
use crate::platform::flows::BudgetPurpose;
use crate::platform::shielded::{ShieldOutcome, ShieldQuote};

const COIN: u64 = 100_000_000;
const AMOUNT: u64 = 1_000_000;

fn coin(n: u32) -> OutPoint {
    OutPoint::new(Txid::from_byte_array([0x55; 32]), n)
}

fn chosen(values: &[u64]) -> ChosenCoins {
    ChosenCoins {
        coins: (values.iter().enumerate())
            .map(|(n, value)| (coin(n as u32), *value))
            .collect(),
        unusable: 0,
    }
}

#[test]
fn a_plan_needs_every_chosen_coin_usable_and_their_sum_to_cover_the_lock() {
    let fee = |n| crate::fees::asset_lock_fee_bound(n);
    let plan = coin_choice::plan(&chosen(&[600_000, 500_000]), 1_000_000).unwrap();
    assert_eq!(plan.fee_duffs, fee(2));
    assert_eq!(plan.total_duffs, 1_000_000 + fee(2));
    assert_eq!(plan.coins, [coin(0), coin(1)]);

    // One duff short of the lock and its fee without change.
    let least = crate::fees::asset_lock_least_fee(1);
    let short = chosen(&[1_000_000 + least - 1]);
    assert_eq!(
        coin_choice::plan(&short, 1_000_000),
        Err(ShieldedError::FundingInsufficient {
            needed: 1_000_000 + fee(1),
            available: 1_000_000 + least - 1,
            held: None,
            held_reason: None,
        })
    );
    let exact = coin_choice::plan(&chosen(&[1_000_000 + least]), 1_000_000).unwrap();
    assert_eq!(exact.fee_duffs, least);
    assert_eq!(
        coin_choice::plan(&chosen(&[]), 1_000_000),
        Err(ShieldedError::FundingInsufficient {
            needed: 1_000_000 + fee(0),
            available: 0,
            held: None,
            held_reason: None,
        })
    );

    // A coin an asset lock cannot spend refuses the whole choice, however
    // much the others hold.
    let held = ChosenCoins {
        unusable: 1,
        ..chosen(&[COIN])
    };
    assert_eq!(
        coin_choice::plan(&held, 1_000_000),
        Err(ShieldedError::CoinsLocked)
    );

    // The lock and its fee bound need more of the coins than one lock
    // spends.
    let many = chosen(&[100_000; 60]);
    assert_eq!(
        coin_choice::plan(&many, 5_000_000),
        Err(ShieldedError::TooManyInputs {
            inputs: 58,
            max: 50,
        })
    );
    assert_eq!(coin_choice::plan(&many, 4_000_000).unwrap().coins.len(), 48);
}

#[test]
fn a_choice_is_one_set_whatever_its_order_or_repeats() {
    let (a, b) = (coin(1), coin(2));
    assert_eq!(coin_choice::distinct(&[b, a, b]), [a, b]);
    let set = |coins: &[OutPoint]| {
        let read = ChosenCoins {
            coins: coins.iter().map(|c| (*c, COIN)).collect(),
            unusable: 0,
        };
        coin_choice::plan(&read, AMOUNT).unwrap().coin_set
    };
    assert_eq!(set(&[a, b]), set(&[b, a]));
    assert_ne!(set(&[a, b]), set(&[a]));
    assert_ne!(set(&[a]), set(&[b]));
}

/// A scripted library that funds for `fx`, with `known` the coins an asset
/// lock may spend.
fn chooser(fx: &Fixture, known: ChosenCoins) -> Arc<FakeShielded> {
    let lib = real_rows(fx);
    *lib.chosen.lock().unwrap() = known;
    lib
}

fn to() -> String {
    stranger().to_bech32m_string(Network::Regtest)
}

fn quote_from(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    coins: Option<Vec<OutPoint>>,
) -> Result<ShieldQuote, ShieldedError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        match coins {
            Some(coins) => {
                pool::chosen_payment_quote(&s, wallet, &*lib, &to(), AMOUNT, &coins).await
            }
            None => pool::checked_payment_quote(&s, wallet, &*lib, &to(), AMOUNT).await,
        }
    })
}

fn pay_from(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    grant: String,
    coins: Option<Vec<OutPoint>>,
) -> Result<ShieldOutcome, ShieldedError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        let amount = FundAmount::Duffs { duffs: AMOUNT };
        pool::shield_from(
            &s,
            wallet,
            &*lib,
            amount,
            &grant,
            Some(&to()),
            coins.as_deref(),
            None,
            &[],
        )
        .await
    })
}

fn grant_of(fx: &Fixture, quote: &ShieldQuote) -> String {
    payment_grant(&fx.s, fx.wallet, quote.total_duffs, quote.payment_plan)
}

/// The grant is still unused: nothing redeemed it.
fn unused(fx: &Fixture, grant: &str) {
    (fx.s.vault)
        .grant_purpose(
            grant,
            dw_vault::GrantKind::ShieldPayment,
            Some(&fx.wallet.0),
        )
        .unwrap();
}

/// The quote of a chosen payment takes the fee bound of its coins, not the
/// wallet's, and is bound to them: another choice, or none, is another
/// plan. Reading for a quote holds no coin.
#[test]
fn a_chosen_payment_is_quoted_from_its_coins_and_bound_to_them() {
    let fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let two = quote_from(&fx, &lib, Some(vec![coin(1), coin(0), coin(1)])).unwrap();
    let pool_fee = pool::shield_pool_fee(version(LATEST)).unwrap();
    let duffs = AMOUNT + pool_fee.div_ceil(1000);
    assert_eq!(two.duffs, duffs);
    assert_eq!(two.credits / 1000, AMOUNT);
    assert_eq!(two.fee_duffs, crate::fees::asset_lock_fee_bound(1));
    assert_eq!(two.total_duffs, duffs + two.fee_duffs);
    assert_eq!(two.grant.max_duffs, two.total_duffs);
    assert_eq!(
        lib.chosen_reads.lock().unwrap().clone(),
        [(vec![coin(1), coin(0), coin(1)], false)]
    );

    *lib.chosen.lock().unwrap() = chosen(&[COIN]);
    let one = quote_from(&fx, &lib, Some(vec![coin(0)])).unwrap();
    let any = quote_from(&fx, &lib, None).unwrap();
    assert_ne!(two.payment_plan, one.payment_plan);
    assert_ne!(one.payment_plan, any.payment_plan);
    assert!(lib.funded.lock().unwrap().is_empty());
}

/// The payment under its quote's grant locks the quoted amount from the
/// chosen coins, the others held out of the build, and applies it to the
/// recipient.
#[test]
fn a_chosen_payment_funds_from_its_coins_under_its_own_grant() {
    let fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let coins = vec![coin(0), coin(1)];
    let quote = quote_from(&fx, &lib, Some(coins.clone())).unwrap();
    let paid = pay_from(&fx, &lib, grant_of(&fx, &quote), Some(coins.clone())).unwrap();
    assert!(
        matches!(paid.state, ShieldState::Applied { .. }),
        "{paid:?}"
    );
    assert_eq!(
        lib.chosen_funded.lock().unwrap().clone(),
        [(vec![coin(0)], quote.duffs)],
        "one of them pays it"
    );
    assert_eq!(
        lib.chosen_reads.lock().unwrap().last().unwrap(),
        &(coins, true),
        "the payment's read holds the other coins"
    );
    assert_eq!(*lib.recipients.lock().unwrap(), [Some(stranger())]);
    assert_eq!(lib.permits.load(Ordering::SeqCst), 0, "no pooled permit");
}

/// A grant reviewed for another choice of coins, or for none, pays
/// nothing: the plan it names is not this payment's.
#[test]
fn a_grant_of_another_choice_pays_nothing() {
    let fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let any = quote_from(&fx, &lib, None).unwrap();
    let one = quote_from(&fx, &lib, Some(vec![coin(0)])).unwrap();
    let other = quote_from(&fx, &lib, Some(vec![coin(1)])).unwrap();
    assert_eq!(one.total_duffs, other.total_duffs);
    for (reviewed, paid_from) in [
        (&any, Some(vec![coin(0)])),
        (&other, Some(vec![coin(0)])),
        (&one, None),
    ] {
        let grant = grant_of(&fx, reviewed);
        let refused = pay_from(&fx, &lib, grant.clone(), paid_from);
        assert_eq!(code(refused), "platform.grant_invalid");
        unused(&fx, &grant);
    }
    assert!(lib.funded.lock().unwrap().is_empty());
    assert!(lib.chosen_funded.lock().unwrap().is_empty());
}

/// Chosen coins that cannot pay refuse the quote and the payment before
/// anything is funded; a hold on a coin outside the choice refuses neither.
#[test]
fn chosen_coins_that_cannot_pay_refuse_and_other_coins_holds_do_not() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeShielded {
        real_rows: true,
        spendable: Spendable {
            protected: 1,
            ..FakeShielded::default().spendable
        },
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    *lib.chosen.lock().unwrap() = chosen(&[COIN]);
    assert_eq!(code(quote_from(&fx, &lib, None)), "shielded.coins_locked");
    let quote = quote_from(&fx, &lib, Some(vec![coin(0)])).unwrap();
    let grant = grant_of(&fx, &quote);

    // The second chosen coin is none an asset lock may spend.
    let coins = Some(vec![coin(0), coin(1)]);
    assert_eq!(
        code(quote_from(&fx, &lib, coins.clone())),
        "shielded.coins_locked"
    );
    assert_eq!(
        code(pay_from(&fx, &lib, grant.clone(), coins)),
        "shielded.coins_locked"
    );

    *lib.chosen.lock().unwrap() = chosen(&[AMOUNT]);
    let short = quote_from(&fx, &lib, Some(vec![coin(0)]));
    let Err(ShieldedError::FundingInsufficient {
        needed, available, ..
    }) = short
    else {
        panic!("{short:?}");
    };
    assert_eq!((needed, available), (quote.total_duffs, AMOUNT));
    assert_eq!(
        code(pay_from(&fx, &lib, grant.clone(), Some(vec![coin(0)]))),
        "shielded.funding_insufficient"
    );
    unused(&fx, &grant);
    assert!(lib.funded.lock().unwrap().is_empty());
}

/// Whether key-wallet's lock set holds `outpoint`.
fn locked(w: &Wallet, outpoint: OutPoint) -> bool {
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let state = crate::wallet_read::info_of(&pw).await.unwrap();
        state.core_wallet.is_outpoint_locked(&outpoint)
    })
}

/// The read of chosen coins on the real wallet: a confirmed coin of the
/// funding accounts is usable; one the user locked, one not final, a
/// CoinJoin coin and one the wallet does not hold are not; a repeat counts
/// once.
#[test]
fn the_read_takes_only_coins_an_asset_lock_may_spend() {
    let w = wallet_fixture(false);
    let good = w.credit(0x81, COIN);
    let user_locked = w.credit(0x82, COIN);
    let pending = w.credit(0x83, COIN);
    let mixed = w.credit_coinjoin(0x84, COIN / 10 + 100);
    let unknown = coin(9);
    w.engine
        .block_on(w.session.lock_outpoints(w.wallet, vec![user_locked]))
        .unwrap();
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        account.utxos.get_mut(&pending).unwrap().is_confirmed = false;
    });
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let fence = s.coin_fence(wallet).await.unwrap();
        let read = |coins: Vec<OutPoint>| {
            let (s, fence) = (&s, &fence);
            async move { coin_choice::read(s, fence, &coins, false).await.unwrap() }
        };
        assert_eq!(
            read(vec![good, good]).await,
            ChosenCoins {
                coins: vec![(good, COIN)],
                unusable: 0,
            }
        );
        for other in [user_locked, pending, mixed, unknown] {
            let got = read(vec![good, other]).await;
            assert_eq!(got.coins, [(good, COIN)], "{other}");
            assert_eq!(got.unusable, 1, "{other}");
        }
    });
}

/// One funding of `duffs` from `coins` on the real library, as the payment
/// runs it: the read under the fence (holding the other coins when `hold`),
/// the plan, the permit of its fee bound and the lock. The call's result,
/// the signatures released, its outcome and the lease's Funding budget
/// before, while it was charged and after.
fn fund(
    w: &Wallet,
    coins: &[OutPoint],
    duffs: u64,
    hold: bool,
) -> (Result<OutPoint, FundError>, u64, FlowOutcome, [u64; 3]) {
    let fee = crate::fees::asset_lock_fee_bound(coin_choice::distinct(coins).len());
    fund_quoted(w, coins, duffs, hold, fee)
}

/// [`fund`] with `quoted` as the fee the person confirmed.
fn fund_quoted(
    w: &Wallet,
    coins: &[OutPoint],
    duffs: u64,
    hold: bool,
    quoted: u64,
) -> (Result<OutPoint, FundError>, u64, FlowOutcome, [u64; 3]) {
    let fee = crate::fees::asset_lock_fee_bound(coin_choice::distinct(coins).len());
    let grant = (w.session.vault())
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: duffs + fee,
                max_credits: 0,
            },
            Some(&w.wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let (s, wallet, coins) = (Arc::clone(&w.session), w.wallet, coins.to_vec());
    w.engine.block_on(async move {
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant]).await).unwrap();
        let before = lease.available(BudgetPurpose::Funding).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let fence = s.coin_fence(wallet).await.unwrap();
        let read = lib.chosen_coins(&fence, &coins, hold).await.unwrap();
        let plan = coin_choice::plan(&read, duffs).unwrap();
        assert_eq!(plan.fee_duffs, fee);
        let permit = s
            .chosen_call_permit(
                &lease,
                step.clone(),
                (duffs, quoted),
                hold.then_some(&plan.coins[..]),
                step,
                pool::SHIELD_KEY,
                fence,
            )
            .await
            .unwrap();
        let result = lib.fund_chosen(&plan.coins, duffs, &permit).await;
        let signatures = permit.signatures().released();
        let charged = lease.available(BudgetPurpose::Funding).unwrap();
        let outcome = permit.finish_funded(&result).await;
        let after = lease.available(BudgetPurpose::Funding).unwrap();
        (result, signatures, outcome, [before, charged, after])
    })
}

/// Three coins: 1, 0.5 and 3 DASH. The first two are chosen.
fn wallet_with_a_larger_coin() -> (Wallet, [OutPoint; 3]) {
    let w = wallet_fixture(false);
    let coins = [
        w.credit(0x81, COIN),
        w.credit(0x82, COIN / 2),
        w.credit(0x83, 3 * COIN),
    ];
    (w, coins)
}

/// A lock that needs both chosen coins while a larger coin outside the
/// choice could fund it alone: the library builds it from the two chosen
/// coins (the signer signs no other, and one of them does not cover it),
/// signs each once and stops at the broadcast. The charge is the lock and
/// the fee bound of two inputs.
#[test]
fn the_library_locks_from_the_chosen_coins_alone() {
    let (w, [a, b, _]) = wallet_with_a_larger_coin();
    let duffs = COIN + COIN / 4;
    let (result, signatures, outcome, [before, charged, after]) = fund(&w, &[a, b], duffs, true);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(
        before - charged,
        duffs + crate::fees::asset_lock_fee_bound(2)
    );
    assert_eq!(signatures, 2, "one signature per chosen coin");
    assert_eq!(outcome, FlowOutcome::Cancelled, "not sent: no peer");
    assert_eq!(before, after, "the charge refunded");
}

/// A lock that came out a single duff dearer than the fee the person
/// confirmed is refused unsigned, `CoinsChanged`, its charge refunded; at
/// that fee it is signed.
#[test]
fn a_lock_dearer_than_its_quote_is_refused_unsigned() {
    const FEE: u64 = 8_100 + 2 * 14_800 + 3_400;
    let (w, [a, b, _]) = wallet_with_a_larger_coin();
    let duffs = COIN + COIN / 4;
    let (result, signatures, outcome, [before, _, after]) =
        fund_quoted(&w, &[a, b], duffs, true, FEE - 1);
    assert_eq!(result, Err(FundError::CoinsChanged));
    assert_eq!(signatures, 0);
    assert_eq!(outcome, FlowOutcome::Cancelled);
    assert_eq!(before, after, "the charge refunded");
    let (result, signatures, ..) = fund_quoted(&w, &[a, b], duffs, true, FEE);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(signatures, 2);
}

/// The same lock with the other coins left in the library's sight: it
/// never signs a coin outside the choice. Either the build took only
/// chosen coins, or it is refused unsigned, `CoinsChanged`, its charge
/// refunded.
#[test]
fn without_the_hold_a_build_outside_the_choice_is_refused_unsigned() {
    let (w, [a, b, _]) = wallet_with_a_larger_coin();
    let (result, signatures, outcome, [before, _, after]) =
        fund(&w, &[a, b], COIN + COIN / 4, false);
    match result {
        Err(FundError::CoinsChanged) => {
            assert_eq!(signatures, 0);
            assert_eq!(outcome, FlowOutcome::Cancelled);
            assert_eq!(before, after, "the charge refunded");
        }
        Err(FundError::Rejected(_)) => assert_eq!(signatures, 2),
        other => panic!("{other:?}"),
    }
}

/// The hold is on while the fence is held and gone when it drops: every
/// funding coin outside the choice is in key-wallet's lock set, the chosen
/// ones are not, and afterwards only the user's own lock is left.
#[test]
fn the_hold_lasts_as_long_as_the_fence_and_leaves_the_users_locks() {
    let (w, [a, b, c]) = wallet_with_a_larger_coin();
    let user_locked = w.credit(0x84, COIN);
    w.engine
        .block_on(w.session.lock_outpoints(w.wallet, vec![user_locked]))
        .unwrap();
    let kept = locked(&w, user_locked);
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    let held = w.engine.block_on(async move {
        let fence = s.coin_fence(wallet).await.unwrap();
        let read = (coin_choice::read(&s, &fence, &[a, b], true).await).unwrap();
        assert_eq!(read.unusable, 0);
        let pw = s.wallet(&wallet).await.unwrap();
        let state = crate::wallet_read::info_of(&pw).await.unwrap();
        let held: HashSet<OutPoint> = [a, b, c, user_locked]
            .into_iter()
            .filter(|o| state.core_wallet.is_outpoint_locked(o))
            .collect();
        drop(state);
        drop(fence);
        held
    });
    assert_eq!(held, HashSet::from([c, user_locked]));
    let done = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while locked(&w, c) && std::time::Instant::now() < done {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!locked(&w, c), "the hold ends with the fence");
    assert!(!locked(&w, a) && !locked(&w, b));
    assert_eq!(
        locked(&w, user_locked),
        kept,
        "the user's lock is as it was"
    );
}
