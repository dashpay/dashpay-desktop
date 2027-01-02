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

/// The code and the step of a payment refused for an earlier one.
fn earlier(refused: Result<impl std::fmt::Debug, ShieldedError>) -> (String, bool) {
    match refused {
        Err(ShieldedError::EarlierStep { artifact, sending }) => (artifact, sending),
        other => panic!("{other:?}"),
    }
}

/// What an earlier payment left: every funding step there is, the coins held
/// for them, and what is recorded for the wallet's payments.
fn left(fx: &Fixture) -> impl PartialEq + std::fmt::Debug {
    let wallet = fx.wallet;
    let marks = fx.engine.block_on(
        fx.s.appdb_op(move |db| db.settings_with_prefix(&format!("shield-dispatch:{wallet}"), "")),
    );
    let mut held: Vec<_> = (fx.s.leases.unresolved_lock_inputs(wallet))
        .into_iter()
        .collect();
    held.sort();
    (
        fx.s.leases.stuck_shield_steps(wallet).unwrap(),
        held,
        marks.unwrap(),
    )
}

/// A first payment of the Dash wallet, whose own result nobody knows: it says
/// so of itself. Returns its step.
fn paid_without_a_result(fx: &Fixture) -> String {
    let lib = chooser(fx, chosen(&[COIN, COIN]));
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    let quote = quote_from(fx, &lib, None).unwrap();
    match pay_from(fx, &lib, grant_of(fx, &quote), None) {
        Err(ShieldedError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("{other:?}"),
    }
}

/// A later payment is refused for it by name, from picked coins as from the
/// wallet's choice: at the quote, and once it is sent, before its approval is
/// used. It never answers that this payment may have been sent.
#[test]
fn a_payment_is_refused_for_an_earlier_one_without_a_result_by_name() {
    let fx = Fixture::new(0);
    let before = chooser(&fx, chosen(&[COIN, COIN]));
    let coins = [None, Some(vec![coin(0)])];
    let quotes = coins
        .clone()
        .map(|coins| quote_from(&fx, &before, coins).unwrap());
    let step = paid_without_a_result(&fx);
    let standing = left(&fx);
    for (coins, quote) in coins.into_iter().zip(quotes) {
        let lib = chooser(&fx, chosen(&[COIN, COIN]));
        let named = (step.clone(), false);
        assert_eq!(earlier(quote_from(&fx, &lib, coins.clone())), named);
        let grant = grant_of(&fx, &quote);
        assert_eq!(earlier(pay_from(&fx, &lib, grant.clone(), coins)), named);
        unused(&fx, &grant);
        assert_eq!(left(&fx), standing);
        assert!(lib.funded.lock().unwrap().is_empty());
    }
}

/// So it is where that payment holds the coins missing here; without one, the
/// refusal says what it is about.
#[test]
fn a_payment_short_of_the_coins_an_earlier_one_holds_names_that_one() {
    let short = |fx: &Fixture| {
        let lib = Arc::new(FakeShielded {
            real_rows: true,
            spendable: Spendable {
                duffs: 0,
                held_duffs: COIN,
                held_reason: Some(crate::platform::MaxHeldReason::Reserved),
                ..FakeShielded::default().spendable
            },
            ..FakeShielded::default()
        });
        *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
        *lib.chosen.lock().unwrap() = ChosenCoins {
            coins: Vec::new(),
            unusable: 1,
        };
        lib
    };
    let fx = Fixture::new(0);
    let quotes = [None, Some(vec![coin(0)])].map(|coins| {
        let lib = chooser(&fx, chosen(&[COIN, COIN]));
        (coins.clone(), quote_from(&fx, &lib, coins).unwrap())
    });
    for ((coins, quote), refusal) in
        (quotes.iter().cloned()).zip(["shielded.funding_insufficient", "shielded.coins_locked"])
    {
        let lib = short(&fx);
        assert_eq!(code(quote_from(&fx, &lib, coins.clone())), refusal);
        let paid = pay_from(&fx, &lib, grant_of(&fx, &quote), coins);
        assert_eq!(code(paid), refusal);
    }
    let step = paid_without_a_result(&fx);
    let standing = left(&fx);
    for (coins, quote) in quotes {
        let lib = short(&fx);
        let named = (step.clone(), false);
        assert_eq!(earlier(quote_from(&fx, &lib, coins.clone())), named);
        let grant = grant_of(&fx, &quote);
        assert_eq!(earlier(pay_from(&fx, &lib, grant.clone(), coins)), named);
        unused(&fx, &grant);
        assert_eq!(left(&fx), standing);
        assert!(lib.funded.lock().unwrap().is_empty());
    }
}

/// And where the coins it leaves could pay only as more inputs than a lock
/// takes.
#[test]
fn a_payment_of_too_many_coins_names_the_earlier_one_first() {
    // Enough for the fee of a lock with as many inputs as one takes.
    let small = vec![AMOUNT / 50; 120];
    let fragments = |fx: &Fixture| {
        let lib = Arc::new(FakeShielded {
            real_rows: true,
            coins: small.clone(),
            ..FakeShielded::default()
        });
        *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
        *lib.chosen.lock().unwrap() = chosen(&small);
        lib
    };
    let fx = Fixture::new(0);
    let quote = quote_from(&fx, &chooser(&fx, chosen(&[COIN])), None).unwrap();
    let picked = (0..small.len() as u32).map(coin).collect();
    let choices = [None, Some(picked)];
    for coins in &choices {
        let refused = quote_from(&fx, &fragments(&fx), coins.clone());
        assert_eq!(code(refused), "shielded.too_many_inputs");
    }
    let named = (paid_without_a_result(&fx), false);
    for coins in choices {
        let lib = fragments(&fx);
        assert_eq!(earlier(quote_from(&fx, &lib, coins.clone())), named);
        let grant = grant_of(&fx, &quote);
        assert_eq!(earlier(pay_from(&fx, &lib, grant.clone(), coins)), named);
        unused(&fx, &grant);
        assert!(lib.funded.lock().unwrap().is_empty());
    }
}

/// Leaves `step` in doubt, whatever else is open.
fn leave_in_doubt(fx: &Fixture, lib: &Arc<FakeShielded>, step: &str, quote: &ShieldQuote) {
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    fund_under(fx, lib, step, quote);
}

/// Funds `quote`'s lock under `step`, and nothing after it.
fn fund_under(fx: &Fixture, lib: &Arc<FakeShielded>, step: &str, quote: &ShieldQuote) {
    let (wallet, step, quote) = (fx.wallet, step.to_owned(), *quote);
    let grant = grant_of(fx, &quote);
    run(fx, lib, move |s, lib| async move {
        let binding = quote.payment_plan.unwrap();
        let lease = (s.shield_payment_lease(wallet, &grant, quote.total_duffs, binding))
            .await
            .unwrap();
        let duffs = quote.duffs;
        (lease.scope_step(Some(step.clone()), async {
            let permit = lib.funding_permit(&lease, step, pool::SHIELD_KEY, duffs);
            let permit = permit.await.unwrap();
            let funded = lib.fund(duffs, &permit).await;
            permit.finish_funded(&funded).await;
        }))
        .await;
    });
}

/// A payment whose own step is in doubt says that of itself to every later
/// call under its approval: with another step open too, and after a restart.
/// A call under another approval is another payment.
#[test]
fn a_payment_in_doubt_says_so_of_itself_whatever_else_is_open() {
    let mut fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let quotes = [None, Some(vec![coin(0)])].map(|coins| {
        let quote = quote_from(&fx, &lib, coins.clone()).unwrap();
        (coins, quote)
    });
    let first = grant_of(&fx, &quotes[0].1);
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    let own = pool::payment_step(&pool::payment_value(&first, &to()));
    let doubt = ShieldedError::from(PlatformError::BroadcastUnknown {
        artifact: own.clone(),
    });
    let paid = pay_from(&fx, &lib, first.clone(), None);
    assert_eq!(paid.unwrap_err(), doubt);
    let other = format!("shield/pay-{}/funding", "0".repeat(64));
    assert!(other < own);
    leave_in_doubt(&fx, &lib, &other, &quotes[0].1);
    for (coins, quote) in &quotes {
        let refused = pay_from(&fx, &lib, grant_of(&fx, quote), coins.clone());
        assert_eq!(earlier(refused), (other.clone(), false));
    }
    let own_doubt = |fx: &Fixture, lib: &Arc<FakeShielded>| {
        for (coins, _) in &quotes {
            let refused = pay_from(fx, lib, first.clone(), coins.clone());
            assert_eq!(refused.unwrap_err(), doubt);
        }
    };
    own_doubt(&fx, &lib);
    super::unfinished::reopen(&mut fx, &lib);
    own_doubt(&fx, &lib);
    let again = chooser(&fx, chosen(&[COIN, COIN]));
    assert_eq!(earlier(quote_from(&fx, &again, None)).0, other);
}

/// It does so too where the record of whom it pays is gone or damaged: the
/// journal still has its step.
#[test]
fn a_payment_in_doubt_says_so_of_itself_without_its_recipient() {
    let fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let quote = quote_from(&fx, &lib, None).unwrap();
    let grant = grant_of(&fx, &quote);
    *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
    let artifact = pool::payment_step(&pool::payment_value(&grant, &to()));
    let doubt = ShieldedError::from(PlatformError::BroadcastUnknown {
        artifact: artifact.clone(),
    });
    assert_eq!(pay_from(&fx, &lib, grant.clone(), None).unwrap_err(), doubt);
    let wallet = fx.wallet;
    let gone = fx.s.appdb_op(move |db| {
        db.set_setting_durable(&format!("shield-dispatch:{wallet}"), &artifact, None)
    });
    fx.engine.block_on(gone).unwrap();
    for coins in [None, Some(vec![coin(0)])] {
        let again = pay_from(&fx, &lib, grant.clone(), coins);
        assert_eq!(again.unwrap_err(), doubt);
    }
}

/// So does one whose lock is out and waits for its proof, which is no step
/// that stops another: a later call under its approval never reads as if
/// nothing of it had been sent.
#[test]
fn a_payment_that_is_out_never_reads_as_refused_for_an_earlier_one() {
    for coins in [None, Some(vec![coin(0)])] {
        let mut fx = Fixture::new(0);
        let lib = chooser(&fx, chosen(&[COIN, COIN]));
        let quote = quote_from(&fx, &lib, coins.clone()).unwrap();
        let grant = grant_of(&fx, &quote);
        *lib.fund_end.lock().unwrap() = Some(FundEnd::ProofTimeout);
        let paid = pay_from(&fx, &lib, grant.clone(), coins.clone()).unwrap();
        assert_eq!(paid.state, ShieldState::ProofWaiting);
        let leases = &fx.s.leases;
        assert!(fx.engine.block_on(leases.refresh_funding(fx.wallet)));
        assert!(leases.stuck_shield_steps(fx.wallet).unwrap().is_empty());
        let artifact = pool::payment_step(&pool::payment_value(&grant, &to()));
        let own = ShieldedError::from(PlatformError::BroadcastUnknown { artifact });
        let again = |fx: &Fixture| pay_from(fx, &lib, grant.clone(), coins.clone()).unwrap_err();
        assert_eq!(again(&fx), own);
        super::unfinished::reopen(&mut fx, &lib);
        assert_eq!(again(&fx), own);
        // Nor as one that waits for the sync.
        *lib.hold.lock().unwrap() = Some(RegistrationWait::Sync);
        assert_eq!(again(&fx), own);
    }
}

/// A step that another call began after this payment's checks refuses it by
/// name too: nothing of it is signed. An own move keeps the step's code.
#[test]
fn a_step_that_came_since_the_checks_is_not_this_payments_doubt() {
    let fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let quote = quote_from(&fx, &lib, None).unwrap();
    let grant = grant_of(&fx, &quote);
    let wallet = fx.wallet;
    let (payment, own_move) = run(&fx, &lib, move |s, lib| async move {
        let binding = quote.payment_plan.unwrap();
        let lease = (s.shield_payment_lease(wallet, &grant, quote.total_duffs, binding))
            .await
            .unwrap();
        let signer = lease.uncounted_funding_signer().unwrap();
        let finish = |step: String| {
            let artifact = "9f".repeat(32);
            let refused = Err(FundError::Refused(PlatformError::WillBeSent { artifact }));
            pool::finish_lock(&s, wallet, &*lib, &lease, &signer, step, refused)
        };
        let step = pool::payment_step(&pool::payment_value(&grant, &to()));
        (finish(step).await, finish(pool::shield_step(0)).await)
    });
    assert_eq!(earlier(payment), ("9f".repeat(32), true));
    assert_eq!(code(own_move), "platform.will_be_sent");
}

/// A payment that waits for one that ends without a result: it is refused for
/// that one by name, its own approval unused. The same payment called twice
/// stays in doubt.
#[test]
fn a_payment_that_waited_for_one_without_a_result_is_refused_for_it_by_name() {
    for coins in [None, Some(vec![coin(0)])] {
        let fx = Fixture::new(0);
        let lib = chooser(&fx, chosen(&[COIN, COIN]));
        let quote = quote_from(&fx, &lib, coins.clone()).unwrap();
        let grants = [grant_of(&fx, &quote), grant_of(&fx, &quote)];
        *lib.fund_end.lock().unwrap() = Some(FundEnd::Unknown);
        let lock = pool::wallet_lock(&fx.s, fx.wallet);
        let held = fx.engine.block_on(lock.lock());
        let mut waiting = Arc::strong_count(&lock);
        // Each waits for the one before it.
        let [first, second, same] = [&grants[0], &grants[1], &grants[0]].map(|grant| {
            let (s, lib, wallet) = (Arc::clone(&fx.s), Arc::clone(&lib), fx.wallet);
            let (grant, coins) = (grant.clone(), coins.clone());
            let paying = fx.s.rt.spawn(async move {
                let amount = FundAmount::Duffs { duffs: AMOUNT };
                let coins = coins.as_deref();
                pool::shield_from(
                    &s,
                    wallet,
                    &*lib,
                    amount,
                    &grant,
                    Some(&to()),
                    coins,
                    None,
                    &[],
                )
                .await
            });
            // Each takes the lock's handle as it starts to wait for it.
            waiting += 1;
            let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while Arc::strong_count(&lock) < waiting {
                assert!(std::time::Instant::now() < until, "it never waited");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            paying
        });
        drop(held);
        type Paying = tokio::task::JoinHandle<Result<ShieldOutcome, ShieldedError>>;
        let end = |paying: Paying| fx.engine.block_on(paying).unwrap().unwrap_err();
        let artifact = pool::payment_step(&pool::payment_value(&grants[0], &to()));
        let doubt = ShieldedError::from(PlatformError::BroadcastUnknown {
            artifact: artifact.clone(),
        });
        assert_eq!(end(first), doubt);
        assert_eq!(earlier(Err::<(), _>(end(second))), (artifact, false));
        unused(&fx, &grants[1]);
        assert_eq!(end(same), doubt);
        assert!(lib.funded.lock().unwrap().is_empty());
    }
}

/// A payment made by a version whose steps had a random value, as the app was
/// updated before it ended. Returns its step.
fn recorded_by_an_older_version(fx: &Fixture) -> String {
    let wallet = fx.wallet;
    let value = format!("{}:{}", "5e".repeat(16), to());
    let step = pool::payment_step(&value);
    let key = step.clone();
    let recorded = fx.s.appdb_op(move |db| {
        let scope = format!("shield-dispatch:{wallet}");
        let marked = crate::platform::earlier_payment::marked_key(&key);
        let payee = serde_json::to_string(&alice()).unwrap();
        db.set_scoped_settings_durable(&[
            (&scope, &key, Some(&value)),
            (&scope, &marked, Some("1")),
            (&scope, &pool::payee_key(&key), Some(&payee)),
        ])
    });
    fx.engine.block_on(recorded).unwrap();
    step
}

/// One of those without a result is an earlier one to every new payment, and
/// still says who it paid.
#[test]
fn an_older_versions_payment_without_a_result_is_an_earlier_one() {
    let mut fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let quotes = [None, Some(vec![coin(0)])].map(|coins| {
        let quote = quote_from(&fx, &lib, coins.clone()).unwrap();
        (coins, quote)
    });
    let step = recorded_by_an_older_version(&fx);
    leave_in_doubt(&fx, &lib, &step, &quotes[0].1);
    super::unfinished::reopen(&mut fx, &lib);
    let standing = left(&fx);
    for (coins, quote) in quotes {
        let named = (step.clone(), false);
        assert_eq!(earlier(quote_from(&fx, &lib, coins.clone())), named);
        let grant = grant_of(&fx, &quote);
        assert_eq!(earlier(pay_from(&fx, &lib, grant.clone(), coins)), named);
        unused(&fx, &grant);
        assert_eq!(left(&fx), standing);
    }
    let wallet = fx.wallet;
    let paid = run(&fx, &lib, move |s, _| async move {
        pool::payment_recipient(&s, wallet, Txid::from_byte_array([0x70; 32])).await
    });
    assert_eq!(paid.unwrap(), Some(stranger()));
}

/// One whose lock is out is listed with who it pays, pays them once it is
/// finished, and then names them in Activity.
#[test]
fn an_older_versions_open_payment_still_pays_and_names_who_it_was_for() {
    use crate::history::TxPurpose;
    let mut fx = Fixture::new(0);
    let lib = chooser(&fx, chosen(&[COIN, COIN]));
    let quote = quote_from(&fx, &lib, None).unwrap();
    let step = recorded_by_an_older_version(&fx);
    *lib.fund_end.lock().unwrap() = Some(FundEnd::ProofTimeout);
    fund_under(&fx, &lib, &step, &quote);
    super::unfinished::reopen(&mut fx, &lib);
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let wallet = fx.wallet;
    run(&fx, &lib, move |s, lib| async move {
        let lock = lib.funded.lock().unwrap()[0].outpoint;
        lib.change_row(lock, RowAfter::InstantSend).await;
        let status = pool::status(&*lib).await.unwrap();
        let status = pool::marked_status(&s, wallet, &*lib, status)
            .await
            .unwrap();
        let [open] = &status.pending_shields[..] else {
            panic!("{:?}", status.pending_shields);
        };
        let named = alice().counterparty();
        assert_eq!(open.recipient, Some(to()));
        assert_eq!(open.recipient_user.as_ref(), Some(&named));
        let grant = payment_grant(&s, wallet, 1, open.payment_plan);
        pool::resume(&s, wallet, &*lib, &open.txid, &grant)
            .await
            .unwrap();
        assert_eq!(*lib.recipients.lock().unwrap(), [Some(stranger())]);
        let appdb = Arc::clone(&s.live().unwrap().appdb);
        let labels = s.labels(&appdb, wallet).await.unwrap();
        assert!(matches!(
            labels.purpose.get(&open.txid),
            Some(TxPurpose::ShieldPayment { .. })
        ));
        assert_eq!(labels.payees.get(&open.txid), Some(&named));
    });
}
