//! Core Max's funding through the real library: the engine's read of BIP44
//! account 0 (`core_max::read`) and its drain signer under platform-wallet's
//! `DrainAll` build of that account (`PwShielded::fund_core_max`), on a
//! wallet whose coins the test credits. As in `shield_drain_lib_tests.rs`,
//! no SPV client runs, so a build that is signed stops at the broadcast;
//! the build itself is the one the drain signer approved.

use super::super::lease::FlowOutcome;
use super::super::lease::session_tests::{
    Fixture as Wallet, fixture_knowing_the_version as wallet_fixture,
};
use super::*;
use crate::WalletId;
use crate::platform::core_max::{self, CoreCoins, MaxHeldReason, MaxPlan, MaxRefusal};
use crate::platform::flows::BudgetPurpose;
use crate::platform::platform_fund;
use crate::platform::registration_flow::PwLib;
use crate::platform::signers::DrainRefusal;
use dashcore::Transaction;
use key_wallet::wallet::managed_wallet_info::asset_lock_builder::AssetLockFundingAccount;
use platform_wallet::AssetLockFundingType;

const COIN: u64 = 100_000_000;

#[test]
fn funding_availability_matches_the_asset_lock_builder() {
    use crate::platform::platform_fund::{FundLib, PwFund};
    use crate::platform::registration_flow::RegistrationLib;
    use crate::platform::topup::TopUpLib;

    let w = wallet_fixture();
    let locked = w.credit(0x81, COIN);
    let change = w.credit(0x82, COIN / 2);
    let held = w.credit(0x83, COIN / 4);
    w.credit_coinjoin(0x84, COIN / 10 + 100);
    w.engine
        .block_on(w.session.lock_outpoints(w.wallet, vec![held]))
        .unwrap();

    w.engine.block_on(async {
        let wallet = w.session.wallet(&w.wallet).await.unwrap();
        let mut state = wallet.state_mut().await;
        let utxos = &mut state
            .core_wallet
            .accounts
            .standard_bip44_accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos;
        let locked = utxos.get_mut(&locked).unwrap();
        locked.is_confirmed = false;
        locked.is_instantlocked = true;
        let change = utxos.get_mut(&change).unwrap();
        change.is_confirmed = false;
        change.is_trusted = true;
    });

    assert_eq!(
        w.engine
            .block_on(w.session.max_spendable(
                w.wallet,
                crate::CoinSource::Any,
                crate::FeeMode::PerKb(1_000),
            ))
            .unwrap(),
        COIN + COIN / 2 + COIN / 10 + 100,
        "ordinary sends also accept trusted change and an idle CoinJoin denomination",
    );

    w.engine.block_on(async {
        let (_, registration) = PwLib::open(&w.session, w.wallet).await.unwrap();
        let shield = pool::PwShielded::open(&w.session, w.wallet).await.unwrap();
        let platform = PwFund::open(&w.session, w.wallet).await.unwrap();
        for (route, available) in [
            (
                "asset lock",
                RegistrationLib::spendable(&registration).await.unwrap(),
            ),
            (
                "identity top-up",
                TopUpLib::spendable(&registration).await.unwrap(),
            ),
            ("shield", ShieldedLib::spendable(&shield).await.unwrap()),
            (
                "internal move to Platform",
                FundLib::spendable(&platform).await.unwrap(),
            ),
        ] {
            assert_eq!((available.duffs, available.protected), (COIN, 0), "{route}");
        }
        assert_eq!(ShieldedLib::coin_values(&shield).await.unwrap(), [COIN]);
        assert_eq!(FundLib::coin_values(&platform).await.unwrap(), [COIN]);
    });
}

/// Two confirmed BIP44 coins and a CoinJoin coin.
fn wallet_with_coins() -> Wallet {
    let w = wallet_fixture();
    w.credit(0x81, COIN);
    w.credit(0x82, COIN / 2);
    w.credit_coinjoin(0x83, COIN / 10 + 100);
    w
}

/// A denomination-sized output on an ordinary BIP44 address is held by Core
/// Max too. This exercises the real wallet read, rather than only `coins_of`.
#[test]
fn read_marks_an_ordinary_bip44_denomination_as_held() {
    let w = wallet_fixture();
    let denomination = w.credit(0x84, dw_coinjoin::denoms::DENOMINATIONS[4]);

    let r = read(&w);

    assert_eq!(r.coins.len(), 1);
    assert_eq!(r.coins[0].outpoint, denomination);
    assert!(r.coins[0].held);
    assert_eq!(r.held_reason, Some(MaxHeldReason::Denomination));
    assert_eq!(
        core_max::plan(r, 1, None),
        Err(MaxRefusal::CoinsHeld(MaxHeldReason::Denomination))
    );
}

fn read(w: &Wallet) -> CoreCoins {
    read_of(&w.engine, &w.session, w.wallet)
}

fn read_of(engine: &crate::Engine, session: &NetworkSession, wallet: WalletId) -> CoreCoins {
    engine.block_on(async {
        let fence = session.coin_fence(wallet).await.unwrap();
        core_max::read(session, &fence, false).await.unwrap()
    })
}

/// One Core Max funding of `coins` under a `Shield` lease of a fresh
/// `PlatformOp` grant of their sum: its result, the signatures released,
/// the call's outcome and the lease's Funding budget before and after.
fn fund(
    w: &Wallet,
    coins: &[DrainCoin],
) -> (Result<OutPoint, FundError>, u64, FlowOutcome, (u64, u64)) {
    let total: u64 = coins.iter().map(|c| c.value).sum();
    let grant = (w.session.vault())
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: total,
                max_credits: 0,
            },
            Some(&w.wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let (s, wallet, coins) = (Arc::clone(&w.session), w.wallet, coins.to_vec());
    let floor = drain::drain_floor(pool::shield_pool_fee(version(LATEST)).unwrap());
    w.engine.block_on(async move {
        let lease = (s.begin_lease(wallet, FlowKind::Shield, &[grant]).await).unwrap();
        let before = lease.available(BudgetPurpose::Funding).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = pool::next_step(&s, wallet).unwrap();
        let fence = s.coin_fence(wallet).await.unwrap();
        let permit = s
            .drain_call_permit(&lease, step.clone(), total, step, pool::SHIELD_KEY, fence)
            .await
            .unwrap();
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let result = lib.fund_core_max(&coins, total, floor, &permit).await;
        let signatures = permit.signatures().released();
        let outcome = permit.finish_funded(&result).await;
        let after = lease.available(BudgetPurpose::Funding).unwrap();
        (result, signatures, outcome, (before, after))
    })
}

/// The read takes BIP44 account 0's coins and leaves the CoinJoin coin;
/// the library's drain of them is admitted by the drain signer, which
/// signs each planned coin once, and stops at the broadcast (no SPV).
#[test]
fn the_library_core_max_signs_exactly_the_planned_coins() {
    let w = wallet_with_coins();
    let r = read(&w);
    let mut got: Vec<u64> = r.coins.iter().map(|c| c.value).collect();
    got.sort_unstable();
    assert_eq!(got, [COIN / 2, COIN]);
    assert!(r.coins.iter().all(|c| !c.held), "{r:?}");
    assert_eq!(r.left_duffs, COIN / 10 + 100);
    let (result, signatures, outcome, _) = fund(&w, &r.coins);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(signatures, 2, "one signature per planned coin");
    assert_eq!(outcome, FlowOutcome::Cancelled);
}

/// A coin that came after the plan: the library's drain takes it too, so
/// the build is not the plan and is refused before any signature, its
/// Funding charge refunded.
#[test]
fn a_coin_after_the_plan_stops_the_library_core_max_unsigned() {
    let w = wallet_with_coins();
    let r = read(&w);
    w.credit(0x84, COIN);
    let (result, signatures, outcome, (before, after)) = fund(&w, &r.coins);
    assert_eq!(result, Err(FundError::CoinsChanged));
    assert_eq!(signatures, 0);
    assert_eq!(outcome, FlowOutcome::Cancelled);
    assert_eq!(before, after, "the charge refunded");
}

/// A coin not final yet is left out of the plan and of the library's
/// build alike, and counted arriving.
#[test]
fn an_unconfirmed_coin_is_arriving_and_never_signed() {
    let w = wallet_with_coins();
    let pending = w.credit(0x85, COIN);
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        account.utxos.get_mut(&pending).unwrap().is_confirmed = false;
    });
    let r = read(&w);
    assert_eq!(r.arriving_duffs, COIN);
    let arriving: Vec<_> = r.arriving.iter().map(|c| c.outpoint).collect();
    assert_eq!(arriving, [pending]);
    assert!(r.coins.iter().all(|c| c.outpoint != pending));
    let (result, signatures, _, _) = fund(&w, &r.coins);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(signatures, 2);
}

/// Where a Core Max locks the account's coins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// Dash wallet → Shielded: a `Shield` lease, the shield's key.
    Shield,
    /// Dash wallet → Platform ("Add from Dash wallet"): a
    /// `PlatformAddressFund` lease, the address top-up key.
    Fund,
}

impl Route {
    fn kind(self) -> FlowKind {
        match self {
            Self::Shield => FlowKind::Shield,
            Self::Fund => FlowKind::PlatformAddressFund,
        }
    }

    fn key(self) -> FundingKey {
        match self {
            Self::Shield => pool::SHIELD_KEY,
            Self::Fund => FundingKey {
                funding_type: AssetLockFundingType::AssetLockAddressTopUp,
                identity_index: 0,
                account: 0,
            },
        }
    }

    fn step(self, s: &NetworkSession, wallet: WalletId) -> String {
        match self {
            Self::Shield => pool::next_step(s, wallet).unwrap(),
            Self::Fund => platform_fund::next_step(s, wallet).unwrap(),
        }
    }
}

impl Route {
    /// The lock's floor, as the route's own Max has it.
    fn floor(self) -> u64 {
        match self {
            Self::Shield => drain::drain_floor(pool::shield_pool_fee(version(LATEST)).unwrap()),
            Self::Fund => platform_fund::minimum_duffs(version(LATEST)),
        }
    }
}

/// The engine's Core Max of the wallet as it stands on `route`: its
/// CoinJoin claim, the read of BIP44 account 0 and the plan of that read.
fn max_plan(w: &Wallet, route: Route) -> Result<MaxPlan, MaxRefusal> {
    max_plan_of(&w.engine, &w.session, w.wallet, route)
}

fn max_plan_of(
    engine: &crate::Engine,
    session: &NetworkSession,
    wallet: WalletId,
    route: Route,
) -> Result<MaxPlan, MaxRefusal> {
    let claim = core_max::claim(session, wallet)?;
    let plan = core_max::plan(read_of(engine, session, wallet), route.floor(), None);
    drop(claim);
    plan
}

/// The coins that a Max of `wallet` on `route` signs away, or why it is refused.
pub(crate) fn max_spends(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    route: Route,
) -> Result<Vec<OutPoint>, MaxRefusal> {
    let plan = max_plan_of(engine, session, wallet, route)?;
    let built = build_of(engine, session, wallet, route, &plan);
    // No SPV client runs: a build that is signed stops at the broadcast.
    assert!(
        matches!(built.result, Err(FundError::Rejected(_))),
        "{:?}",
        built.result
    );
    let tx = built.tx.unwrap();
    assert_eq!(built.signatures, tx.input.len() as u64);
    Ok(tx.input.iter().map(|i| i.previous_output).collect())
}

/// What one Core Max build signed: the call's result, the signatures
/// released, its outcome, and the transaction the builder showed the drain
/// signer.
struct Built {
    result: Result<OutPoint, FundError>,
    signatures: u64,
    outcome: FlowOutcome,
    tx: Option<Transaction>,
}

/// `plan` funded as `fund_core_max` funds it on `route` (`core_max::fund`):
/// the library's `DrainAll` build of BIP44 account 0 to the route's
/// credit script, under the call's drain signer, on a lease of a fresh
/// `PlatformOp` grant of exactly the plan's total, as the quote asks.
fn build(w: &Wallet, route: Route, plan: &MaxPlan) -> Built {
    build_of(&w.engine, &w.session, w.wallet, route, plan)
}

fn build_of(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    route: Route,
    plan: &MaxPlan,
) -> Built {
    let total = plan.total_duffs;
    let grant = (session.vault())
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: total,
                max_credits: 0,
            },
            Some(&wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let (s, coins) = (Arc::clone(session), plan.coins.clone());
    engine.block_on(async move {
        let lease = (s.begin_lease(wallet, route.kind(), &[grant]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = route.step(&s, wallet);
        let fence = s.coin_fence(wallet).await.unwrap();
        let key = route.key();
        let permit = s
            .drain_call_permit(&lease, step.clone(), total, step, key, fence)
            .await
            .unwrap();
        let (_, pw) = PwLib::open(&s, wallet).await.unwrap();
        let script = core_max::credit_script(&pw, key.funding_type)
            .await
            .unwrap();
        let signer =
            drain::drain_signer(&permit, &coins, total, route.floor(), script, true).unwrap();
        let account = AssetLockFundingAccount::Bip44 {
            account_index: key_wallet::ChildIndex::ZERO,
        };
        let result = pw
            .fund_drain_with(account, key, route.floor(), &signer)
            .await;
        let tx = signer.drain_shown();
        let signatures = permit.signatures().released();
        let outcome = permit.finish_funded(&result).await;
        Built {
            result,
            signatures,
            outcome,
            tx,
        }
    })
}

/// The coins that a move of `duffs` of `wallet` on `route` signs away.
pub(crate) fn amount_spends(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    wallet: WalletId,
    route: Route,
    duffs: u64,
) -> Vec<OutPoint> {
    use crate::platform::platform_fund::{FundLib, PwFund};
    let max_duffs = duffs + COIN / 100;
    let purpose = dw_vault::GrantPurpose::PlatformOp {
        max_duffs,
        max_credits: 0,
    };
    let grant = (session.vault())
        .authorize(purpose, Some(&wallet.0), dw_vault::Credential::None)
        .unwrap()
        .id;
    let s = Arc::clone(session);
    engine.block_on(async move {
        let lease = (s.begin_lease(wallet, route.kind(), &[grant]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let (step, key) = (route.step(&s, wallet), route.key());
        let shield = pool::PwShielded::open(&s, wallet).await.unwrap();
        let platform = PwFund::open(&s, wallet).await.unwrap();
        let permit = match route {
            Route::Shield => ShieldedLib::funding_permit(&shield, &lease, step, key, duffs).await,
            Route::Fund => FundLib::funding_permit(&platform, &lease, step, key, duffs).await,
        }
        .unwrap();
        let result = match route {
            Route::Shield => ShieldedLib::fund(&shield, duffs, &permit).await,
            Route::Fund => FundLib::fund(&platform, duffs, &permit).await,
        };
        assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
        let spent = s.leases.unresolved_lock_inputs(wallet);
        permit.finish_funded(&result).await;
        spent.into_iter().collect()
    })
}

/// BIP44 account 0's coins, each with its value.
fn account_0(w: &Wallet) -> Vec<(OutPoint, u64)> {
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let state = crate::wallet_read::info_of(&pw).await.unwrap();
        (state
            .core_wallet
            .accounts
            .standard_bip44_accounts
            .get(&key_wallet::ChildIndex::ZERO))
        .map(|a| a.utxos.values().map(|u| (u.outpoint, u.value())).collect())
        .unwrap_or_default()
    })
}

/// What stays spendable in BIP44 account 0 once `tx` confirms: every coin
/// of it `tx` does not spend, plus whatever `tx` pays back to the wallet
/// (change).
fn remainder(w: &Wallet, tx: &Transaction) -> u64 {
    let spent: std::collections::HashSet<OutPoint> =
        tx.input.iter().map(|i| i.previous_output).collect();
    let kept: u64 = (account_0(w).into_iter())
        .filter(|(o, _)| !spent.contains(o))
        .map(|(_, v)| v)
        .sum();
    let change: u64 = (tx.output.iter())
        .filter(|o| !o.script_pubkey.is_op_return())
        .map(|o| o.value)
        .sum();
    kept + change
}

/// The lock's credit: its asset-lock payload's one credit output.
fn credit_of(tx: &Transaction) -> u64 {
    use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
    let Some(TransactionPayload::AssetLockPayloadType(payload)) = &tx.special_transaction_payload
    else {
        panic!("not an asset lock: {tx:?}");
    };
    payload.credit_outputs.iter().map(|o| o.value).sum()
}

/// The signed lock of a Core Max: every planned coin in, exactly one output
/// (the burn of the credit, no change), the plan's total exactly what it
/// spends and the fee out of it, within the quoted bound; BIP44 account 0
/// left at `left`.
fn assert_drained(w: &Wallet, plan: &MaxPlan, built: &Built, left: u64) {
    assert!(
        matches!(built.result, Err(FundError::Rejected(_))),
        "{:?}",
        built.result
    );
    assert_eq!(built.outcome, FlowOutcome::Cancelled);
    assert_eq!(built.signatures, plan.coins.len() as u64);
    let tx = built
        .tx
        .as_ref()
        .expect("the drain signer approved a build");
    let mut inputs: Vec<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    let mut planned: Vec<OutPoint> = plan.coins.iter().map(|c| c.outpoint).collect();
    inputs.sort_unstable();
    planned.sort_unstable();
    assert_eq!(inputs, planned, "the lock spends exactly the planned coins");
    assert_eq!(tx.output.len(), 1, "no change output: {:?}", tx.output);
    assert!(tx.output[0].script_pubkey.is_op_return());
    let credit = credit_of(tx);
    assert_eq!(tx.output[0].value, credit);
    let fee = plan.total_duffs - credit;
    assert!(
        fee > 0 && fee <= plan.fee_duffs,
        "fee {fee}, bound {}",
        plan.fee_duffs
    );
    assert!(credit >= plan.duffs, "the credit is at least the quote's");
    assert_eq!(remainder(w, tx), left);
}

/// Two BIP44 coins, where Max by amount leaves change in the
/// Dash wallet (`a_build_with_a_change_output_is_refused_unsigned`): Max
/// to Shielded and Max to Platform each lock both coins with the fee out
/// of the lock and no change, so account 0 is left at exactly 0.
#[test]
fn a_library_core_max_leaves_account_0_at_exactly_zero() {
    for route in [Route::Shield, Route::Fund] {
        let w = wallet_fixture();
        w.credit(0x81, COIN);
        w.credit(0x82, COIN / 2);
        let plan = max_plan(&w, route).unwrap();
        assert_eq!(plan.total_duffs, COIN + COIN / 2, "{route:?}");
        assert_eq!(plan.max.inputs, 2);
        assert_eq!((plan.max.left_duffs, plan.max.arriving_duffs), (0, 0));
        let built = build(&w, route, &plan);
        assert_drained(&w, &plan, &built, 0);
    }
}

/// What one build of an amount on `route` came to under Core Max's signer.
struct ByAmount {
    result: Result<OutPoint, FundError>,
    refusal: Option<DrainRefusal>,
    tx: Transaction,
    signatures: u64,
    outcome: FlowOutcome,
    tracked: usize,
}

/// The library's build of `total - less` duffs from the coins of `plan`, by
/// amount as an ordinary funding is, shown to Core Max's drain signer.
fn by_amount(w: &Wallet, route: Route, plan: &MaxPlan, less: u64) -> ByAmount {
    let (s, wallet, coins) = (Arc::clone(&w.session), w.wallet, plan.coins.clone());
    let total = plan.total_duffs;
    let grant = (w.session.vault())
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: total,
                max_credits: 0,
            },
            Some(&w.wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    w.engine.block_on(async move {
        let lease = (s.begin_lease(wallet, route.kind(), &[grant]).await).unwrap();
        assert!(s.leases.refresh_funding(wallet).await);
        let step = route.step(&s, wallet);
        let fence = s.coin_fence(wallet).await.unwrap();
        let key = route.key();
        let permit = s
            .drain_call_permit(&lease, step.clone(), total, step, key, fence)
            .await
            .unwrap();
        let (_, pw) = PwLib::open(&s, wallet).await.unwrap();
        let script = core_max::credit_script(&pw, key.funding_type)
            .await
            .unwrap();
        let signer =
            drain::drain_signer(&permit, &coins, total, route.floor(), script, true).unwrap();
        let amount = total - less;
        let result =
            (pw.fund_lock_with(key.funding_type, amount, key.identity_index, &signer)).await;
        ByAmount {
            refusal: signer.drain_refusal(),
            tx: (signer.drain_shown()).expect("the builder showed the signer its build"),
            signatures: permit.signatures().released(),
            outcome: permit.finish_funded(&result).await,
            tracked: pw.wallet.asset_locks().list_tracked_locks().await.len(),
            result,
        }
    })
}

/// Max by amount: a little less than the amount path's quote leaves room
/// for (everything less its worst-case fee bound). On two BIP44 coins that
/// build carries a change output, which would stay in the Dash wallet; the
/// drain signer refuses it before any signature: nothing signed, nothing
/// tracked.
#[test]
fn a_build_with_a_change_output_is_refused_unsigned() {
    for route in [Route::Shield, Route::Fund] {
        let w = wallet_fixture();
        w.credit(0x81, COIN);
        w.credit(0x82, COIN / 2);
        let plan = max_plan(&w, route).unwrap();
        let less = crate::fees::asset_lock_fee_bound(2) + 100_000;
        let b = by_amount(&w, route, &plan, less);
        let change: Vec<u64> = (b.tx.output.iter())
            .filter(|o| !o.script_pubkey.is_op_return())
            .map(|o| o.value)
            .collect();
        // 411 bytes: two inputs, the burn and the change.
        assert_eq!(change, [less - 41_100], "{route:?}: {:?}", b.tx.output);
        assert_eq!(b.tx.input.len(), 2, "{route:?}");
        assert!(b.result.is_err(), "{route:?}: {:?}", b.result);
        assert_eq!(b.refusal, Some(DrainRefusal::CoinsChanged), "{route:?}");
        assert_eq!(b.signatures, 0, "{route:?}");
        assert_eq!(b.outcome, FlowOutcome::Cancelled, "{route:?}");
        assert_eq!(b.tracked, 0, "{route:?}");
    }
}

/// The builder pays a remainder as fee when a change output would cost more
/// than it holds. The fee bound covers the largest one: no lock pays more
/// than its quote says.
#[test]
fn the_fee_bound_covers_the_largest_remainder_without_change() {
    let w = wallet_fixture();
    w.credit(0x81, COIN);
    w.credit(0x82, COIN / 2);
    let plan = max_plan(&w, Route::Shield).unwrap();
    // 377 bytes without change, and the 182 a change output would cost.
    let most = (377 + 182) * 100;
    let paid = |less| {
        let b = by_amount(&w, Route::Shield, &plan, less);
        plan.total_duffs - b.tx.output.iter().map(|o| o.value).sum::<u64>()
    };
    assert_eq!(paid(most), most, "all of it is fee");
    assert!(paid(most + 1) < most, "one duff more is change");
    assert!(most <= crate::fees::asset_lock_fee_bound(2));
}

/// Coins in another account (CoinJoin) stay where they are and are
/// reported as left; account 0 is drained to 0.
#[test]
fn left_coins_stay_and_are_reported() {
    let w = wallet_with_coins();
    w.credit_coinjoin(0x86, COIN / 4);
    let plan = max_plan(&w, Route::Shield).unwrap();
    assert_eq!(plan.max.left_duffs, COIN / 10 + 100 + COIN / 4);
    let built = build(&w, Route::Shield, &plan);
    let tx = built.tx.as_ref().unwrap();
    let spent: Vec<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent.len(), 2, "only account 0's coins");
    assert_drained(&w, &plan, &built, 0);
}

/// A coin not final yet is reported arriving and is all account 0 keeps.
#[test]
fn an_arriving_coin_is_reported_and_is_all_that_stays() {
    let w = wallet_with_coins();
    let pending = w.credit(0x85, COIN / 5);
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.standard_bip44_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        account.utxos.get_mut(&pending).unwrap().is_confirmed = false;
    });
    let plan = max_plan(&w, Route::Fund).unwrap();
    assert_eq!(plan.max.arriving_duffs, COIN / 5);
    let built = build(&w, Route::Fund, &plan);
    assert_drained(&w, &plan, &built, COIN / 5);
}

/// What holds a coin of the wallet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    /// The person locked it.
    Locked,
    /// Dust protection locked it.
    Dust,
    /// An unfinished payment uses it.
    Reserved,
}

impl Hold {
    const ALL: [Self; 3] = [Self::Locked, Self::Dust, Self::Reserved];

    fn owner() -> crate::send::SpendOwner {
        crate::send::SpendOwner::Tx(dashcore::Txid::from_byte_array([0x99; 32]))
    }

    fn set(self, w: &Wallet, coin: OutPoint) {
        let (engine, s) = (&w.engine, &w.session);
        match self {
            Self::Locked => {
                let locked = engine.block_on(s.lock_outpoints(w.wallet, vec![coin]));
                locked.unwrap();
            }
            Self::Dust => {
                let protects = engine.block_on(s.set_dust_protection(Some(DUST)));
                protects.unwrap();
            }
            Self::Reserved => {
                s.spends.reserve(w.wallet, Self::owner(), [coin]);
            }
        }
    }

    fn free(self, w: &Wallet, coin: OutPoint) {
        match self {
            Self::Locked | Self::Dust => {
                let unlocked =
                    (w.engine).block_on(w.session.unlock_outpoints(w.wallet, vec![coin]));
                unlocked.unwrap();
            }
            Self::Reserved => {
                w.session.spends.release(&w.wallet, Self::owner());
            }
        }
    }

    /// What Max says stays, and why.
    fn said(self, value: u64) -> (u64, Option<MaxHeldReason>) {
        match self {
            Self::Locked => (value, Some(MaxHeldReason::UserLocked)),
            Self::Dust => (0, None),
            Self::Reserved => (value, Some(MaxHeldReason::Reserved)),
        }
    }
}

const DUST: u64 = COIN / 200;

/// Whether each of the wallet's coins is locked or held.
fn is_held(w: &Wallet, coin: OutPoint) -> bool {
    let snapshot = w.engine.block_on(async {
        let fence = w.session.coin_fence(w.wallet).await.unwrap();
        w.session.fenced_coins(&fence).await.unwrap()
    });
    !snapshot.free_outpoints().contains(&coin)
}

fn sorted(mut coins: Vec<OutPoint>) -> Vec<OutPoint> {
    coins.sort_unstable();
    coins
}

/// Max moves every free coin and leaves a locked or held one, which stays
/// locked or held. It says how much stays, but for a coin dust protection
/// locked.
#[test]
fn max_leaves_a_held_coin_and_moves_the_others() {
    for route in [Route::Shield, Route::Fund] {
        for hold in Hold::ALL {
            let case = format!("{route:?} {hold:?}");
            let w = wallet_fixture(false);
            let free = vec![w.credit(0x81, COIN), w.credit(0x82, COIN / 2)];
            let kept = w.credit(0x83, DUST);
            hold.set(&w, kept);
            let plan = max_plan(&w, route).unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_eq!(plan.total_duffs, COIN + COIN / 2, "{case}");
            let said = (plan.max.held_duffs, plan.max.held_reason);
            assert_eq!(said, hold.said(DUST), "{case}");
            let built = build(&w, route, &plan);
            assert_drained(&w, &plan, &built, DUST);
            let spent = built.tx.unwrap();
            let spent = spent.input.iter().map(|i| i.previous_output).collect();
            assert_eq!(sorted(spent), sorted(free), "{case}");
            assert!(is_held(&w, kept), "{case}");
        }
    }
}

/// The same with a contact's coin in the plan, where the lock is the pooled
/// one, and with the contact's coin held.
#[test]
fn max_with_a_contacts_coin_leaves_a_held_one() {
    for contacts in [false, true] {
        for hold in Hold::ALL {
            let case = format!("the contact's {contacts}, {hold:?}");
            let w = wallet_fixture(false);
            let value = |kept| if kept { DUST } else { COIN / 2 };
            let own = w.credit(0x81, value(!contacts));
            let contact = credit_contact(&w, 0x92, value(contacts));
            let second = credit_contact(&w, 0x93, COIN);
            let (kept, free) = match contacts {
                true => (contact, vec![own, second]),
                false => (own, vec![contact, second]),
            };
            hold.set(&w, kept);
            let plan = max_plan(&w, Route::Shield).unwrap_or_else(|e| panic!("{case}: {e:?}"));
            let said = (plan.max.held_duffs, plan.max.held_reason);
            assert_eq!(said, hold.said(DUST), "{case}");
            let planned = plan.coins.iter().map(|c| c.outpoint).collect();
            assert_eq!(sorted(planned), sorted(free), "{case}");
            let (result, signatures, ..) = fund(&w, &plan.coins);
            assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
            assert_eq!(signatures, 2, "{case}: only the planned coins");
            assert!(is_held(&w, kept), "{case}");
        }
    }
}

/// What was reviewed is what goes out: a coin locked, held or freed since
/// then changes the coins, and nothing is signed. Another reason to hold
/// one that stays changes nothing.
#[test]
fn a_coin_held_or_freed_after_the_review_asks_again() {
    let again = |w: &Wallet, plan: &MaxPlan| {
        core_max::plan(read(w), Route::Shield.floor(), Some(plan.max.coin_set))
    };
    for hold in [Hold::Locked, Hold::Reserved] {
        let w = wallet_with_coins();
        let coin = account_0(&w)[0].0;
        let reviewed = max_plan(&w, Route::Shield).unwrap();
        hold.set(&w, coin);
        assert_eq!(again(&w, &reviewed), Err(MaxRefusal::CoinsChanged));
        let fewer = max_plan(&w, Route::Shield).unwrap();
        assert!(fewer.total_duffs < reviewed.total_duffs, "{hold:?}");

        let other = match hold {
            Hold::Locked => Hold::Reserved,
            _ => Hold::Locked,
        };
        other.set(&w, coin);
        assert!(again(&w, &fewer).is_ok(), "{hold:?}: it stays either way");
        other.free(&w, coin);

        hold.free(&w, coin);
        assert_eq!(again(&w, &fewer), Err(MaxRefusal::CoinsChanged));
        assert_eq!(max_plan(&w, Route::Shield), Ok(reviewed), "{hold:?}");
    }
}

/// A wallet added since the app started has no stored history to read: Max
/// leaves a held coin there too.
#[test]
fn max_leaves_a_held_coin_in_a_wallet_just_added() {
    let w = wallet_with_coins();
    let read = |h: &crate::history::WalletHistory| (h.loaded, h.load_incomplete);
    assert_eq!(
        w.session.hub.history.read_wallet(&w.wallet, read),
        (false, false)
    );
    Hold::Locked.set(&w, account_0(&w)[0].0);
    assert!(max_plan(&w, Route::Shield).unwrap().max.held_duffs > 0);
}

/// While a wallet's history is still loading there is no Max.
#[test]
fn there_is_no_max_while_the_history_is_loading() {
    let w = wallet_with_coins();
    let loading = |loading| {
        (w.session.hub).update_wallet_state(w.wallet, |s| s.loading = loading);
        w.engine.block_on(async {
            let fence = w.session.coin_fence(w.wallet).await.unwrap();
            core_max::read(&w.session, &fence, false).await
        })
    };
    assert_eq!(
        loading(true).err(),
        Some(crate::platform::PlatformError::ContextUnavailable)
    );
    assert!(loading(false).is_ok());
}

/// Where the history was read in part, nothing says for certain what holds a
/// coin: Max is refused, and moves everything once it is free.
#[test]
fn a_held_coin_refuses_max_where_the_history_was_read_in_part() {
    for hold in [Hold::Locked, Hold::Reserved] {
        let w = wallet_with_coins();
        let coin = account_0(&w)[0].0;
        (w.session.hub.history).with_wallet(w.wallet, |h| h.load_incomplete = true);
        hold.set(&w, coin);
        assert_eq!(
            max_plan(&w, Route::Shield),
            Err(MaxRefusal::CoinsHeld(MaxHeldReason::Unavailable)),
            "{hold:?}"
        );
        hold.free(&w, coin);
        assert!(max_plan(&w, Route::Shield).is_ok(), "{hold:?}");
    }
}

/// With everything held there is no Max of nothing: the refusal says how much
/// is held, but for what dust protection locked.
#[test]
fn everything_held_is_no_max() {
    for hold in Hold::ALL {
        let w = wallet_fixture(false);
        let coin = w.credit(0x81, DUST);
        hold.set(&w, coin);
        let refused = max_plan(&w, Route::Fund).unwrap_err();
        let MaxRefusal::BelowMinimum { max, .. } = refused else {
            panic!("{hold:?}: {refused:?}");
        };
        let said = (max.held_duffs, max.held_reason);
        assert_eq!((max.duffs, said), (0, hold.said(DUST)), "{hold:?}");
    }
}

/// A coin of 1,000 or 4,000 DASH the person locked stays, for an amount and
/// for Max alike. One that is only reserved refuses both, and Max takes a
/// free one.
#[test]
fn a_coin_of_a_masternodes_size_stays_for_an_amount_and_max_alike() {
    for size in [1_000 * COIN, 4_000 * COIN] {
        for route in [Route::Shield, Route::Fund] {
            let w = wallet_fixture(false);
            let kept = w.credit(0x81, size);
            w.session.hub.history.hold_funding(w.wallet, kept.txid);
            let free = w.credit(0x82, COIN);
            Hold::Locked.set(&w, kept);
            let (engine, session) = (&w.engine, &w.session);
            assert_eq!(max_spends(engine, session, w.wallet, route), Ok(vec![free]));
            let spent = amount_spends(engine, session, w.wallet, route, COIN / 2);
            assert_eq!(spent, [free]);
            assert!(is_held(&w, kept));

            let w = wallet_fixture(false);
            let kept = w.credit(0x81, size);
            w.session.hub.history.hold_funding(w.wallet, kept.txid);
            w.credit(0x82, COIN);
            let all = max_plan(&w, route).unwrap();
            assert_eq!(all.total_duffs, size + COIN, "free, it goes too");
            Hold::Reserved.set(&w, kept);
            assert_eq!(
                max_plan(&w, route),
                Err(MaxRefusal::CoinsHeld(MaxHeldReason::Reserved))
            );
            let refused = w.engine.block_on(async {
                let (_, lib) = PwLib::open(&w.session, w.wallet).await.unwrap();
                lib.fence().await.err()
            });
            assert_eq!(refused, Some(FundError::CoinsLocked));
        }
    }
}

/// 51 coins in account 0 refuse Max before any build; at 50 the lock takes
/// all 50 and leaves account 0 at 0.
#[test]
fn past_50_coins_refuses_max_and_50_drain_to_zero() {
    let w = wallet_fixture();
    for i in 0..50u8 {
        w.credit(0x10 + i, COIN / 100);
    }
    let plan = max_plan(&w, Route::Fund).unwrap();
    assert_eq!(plan.max.inputs, 50);
    let built = build(&w, Route::Fund, &plan);
    assert_drained(&w, &plan, &built, 0);

    let w = wallet_fixture();
    for i in 0..51u8 {
        w.credit(0x10 + i, COIN / 100);
    }
    assert_eq!(
        max_plan(&w, Route::Shield),
        Err(MaxRefusal::TooManyInputs {
            inputs: 51,
            max: 50
        })
    );
}

/// While the wallet mixes, Max is refused before it reads the account;
/// once mixing stops it runs.
#[test]
fn mixing_refuses_max() {
    let w = wallet_with_coins();
    w.session.coinjoin.set_mixing_for_test(w.wallet, true);
    assert_eq!(max_plan(&w, Route::Shield), Err(MaxRefusal::MixingActive));
    w.session.coinjoin.set_mixing_for_test(w.wallet, false);
    assert!(max_plan(&w, Route::Shield).is_ok());
}

/// Adds a DashPay receiving account for a contact, derived from the fixture
/// wallet's seed on the keys and the managed side as platform-wallet's
/// `register_contact_account` adds one, and credits a confirmed coin of
/// `value` from the contact to its first address.
fn credit_contact(w: &Wallet, seed: u8, value: u64) -> OutPoint {
    use key_wallet::account::AccountType;
    use key_wallet::account::account_collection::DashpayAccountKey;
    use key_wallet::bip32::{ExtendedPrivKey, ExtendedPubKey};
    use key_wallet::managed_account::ManagedCoreFundsAccount;
    use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
    let network = dashcore::Network::Regtest;
    let (user, friend) = ([0x11; 32], [seed; 32]);
    let account_type = AccountType::DashpayReceivingFunds {
        index: key_wallet::ChildIndex::ZERO,
        user_identity_id: user,
        friend_identity_id: friend,
    };
    let phrase = super::super::lease::session_tests::PHRASE;
    let bip39_seed = key_wallet::Mnemonic::from_phrase(phrase)
        .unwrap()
        .to_seed("");
    let master = ExtendedPrivKey::new_master(network, &bip39_seed[..]).unwrap();
    let path = account_type.derivation_path(network);
    let xpub = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap());
    let (id, manager) = (w.wallet, w.session.manager().unwrap());
    w.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_mut_and_info_mut(&id.0).unwrap();
        wallet.add_account(account_type, Some(xpub)).unwrap();
        let mut managed = ManagedCoreFundsAccount::from_account(&key_wallet::Account {
            parent_wallet_id: Some(id.0),
            account_type,
            network,
            account_xpub: xpub,
            is_watch_only: false,
        })
        .unwrap();
        let address = (managed.managed_account_type().address_pools().into_iter())
            .flat_map(|pool| pool.addresses().values())
            .map(|info| info.address.clone())
            .next()
            .expect("a receiving address");
        let outpoint = OutPoint::new(dashcore::Txid::from_byte_array([seed; 32]), 0);
        let txout = dashcore::TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        };
        let mut utxo = key_wallet::Utxo::new(outpoint, txout, address, 1, false);
        utxo.is_confirmed = true;
        managed.utxos.insert(outpoint, utxo);
        (info.core_wallet.accounts)
            .insert_funds_bearing_account(managed)
            .unwrap();
        let key = DashpayAccountKey {
            index: key_wallet::ChildIndex::ZERO,
            user_identity_id: user,
            friend_identity_id: friend,
        };
        assert!(
            (info.core_wallet.accounts.dashpay_receival_accounts).contains_key(&key),
            "the contact's receiving account"
        );
        outpoint
    })
}

/// The Transfer sheet's From figure for the Dash wallet: the coins an asset
/// lock may spend (`Utxo::asset_lock_spendable`, the renderer's
/// `assetLockBalance`).
fn from_balance(w: &Wallet) -> u64 {
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let fence = s.coin_fence(wallet).await.unwrap();
        let pw = s.wallet(&wallet).await.unwrap();
        let snapshot = s.coin_snapshot(&fence, &pw).await.unwrap();
        let height = snapshot.height;
        (snapshot.coins.iter())
            .filter(|c| c.asset_lock_selectable(height))
            .map(|c| c.utxo.value())
            .sum()
    })
}

/// #1872: a wallet whose only coin came from a DashPay contact. Max plans
/// that coin, its total is the From figure, and the library's pooled lock of
/// it is signed (one signature, the contact coin's), stopping at the
/// broadcast.
#[test]
fn a_payment_from_a_contact_is_planned_signed_and_equals_from() {
    let w = wallet_fixture();
    let contact = credit_contact(&w, 0x91, COIN / 20);
    let r = read(&w);
    let planned: Vec<OutPoint> = r.coins.iter().map(|c| c.outpoint).collect();
    assert_eq!(planned, [contact], "{r:?}");
    assert!(r.coins.iter().all(|c| !c.held), "{r:?}");
    assert_eq!(r.left_duffs, 0);
    let plan = max_plan(&w, Route::Shield).unwrap();
    assert_eq!(plan.total_duffs, COIN / 20);
    assert_eq!(plan.total_duffs, from_balance(&w), "Max is the From figure");
    let (result, signatures, outcome, _) = fund(&w, &plan.coins);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(signatures, 1, "the contact's coin signed");
    assert_eq!(outcome, FlowOutcome::Cancelled);
}

/// BIP44 coins and a contact's coin are one plan, the From figure, all of
/// them signed into one pooled lock; on both routes the plan is the same.
#[test]
fn bip44_and_contact_coins_are_one_max() {
    let w = wallet_fixture();
    w.credit(0x81, COIN);
    w.credit(0x82, COIN / 2);
    let contact = credit_contact(&w, 0x92, COIN / 20);
    for route in [Route::Shield, Route::Fund] {
        let plan = max_plan(&w, route).unwrap();
        assert_eq!(plan.total_duffs, COIN + COIN / 2 + COIN / 20, "{route:?}");
        assert_eq!(plan.max.inputs, 3);
        assert!(plan.coins.iter().any(|c| c.outpoint == contact));
        assert_eq!(plan.total_duffs, from_balance(&w), "{route:?}");
    }
    let plan = max_plan(&w, Route::Shield).unwrap();
    let (result, signatures, outcome, _) = fund(&w, &plan.coins);
    assert!(matches!(result, Err(FundError::Rejected(_))), "{result:?}");
    assert_eq!(signatures, 3, "every planned coin signed");
    assert_eq!(outcome, FlowOutcome::Cancelled);
}

/// Mixed coins stay out of Max and out of From alike (the CoinJoin account
/// is no funding source; Transfer moves it from its own Mixed pool): Max is
/// still the From figure, the mixed coin is reported left.
#[test]
fn mixed_coins_stay_out_of_max_and_from_alike() {
    let w = wallet_with_coins();
    credit_contact(&w, 0x93, COIN / 20);
    let plan = max_plan(&w, Route::Shield).unwrap();
    assert_eq!(plan.total_duffs, COIN + COIN / 2 + COIN / 20);
    assert_eq!(plan.total_duffs, from_balance(&w), "Max is the From figure");
    assert_eq!(plan.max.left_duffs, COIN / 10 + 100, "the mixed coin");
}

/// A coin credited to BIP44 after a plan that spans a contact's coin: the
/// pooled build never signs a coin outside the plan. Either it takes only
/// planned coins, or it is refused unsigned as `CoinsChanged`.
#[test]
fn a_pooled_max_signs_only_planned_coins() {
    let w = wallet_fixture();
    w.credit(0x81, COIN / 2);
    credit_contact(&w, 0x94, COIN / 20);
    let plan = max_plan(&w, Route::Shield).unwrap();
    w.credit(0x95, 3 * COIN);
    let (result, signatures, outcome, (before, after)) = fund(&w, &plan.coins);
    match result {
        Err(FundError::CoinsChanged) => {
            assert_eq!(signatures, 0);
            assert_eq!(outcome, FlowOutcome::Cancelled);
            assert_eq!(before, after, "the charge refunded");
        }
        Err(FundError::Rejected(_)) => assert!(signatures <= 2, "{signatures}"),
        other => panic!("{other:?}"),
    }
}
