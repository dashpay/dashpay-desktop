//! The move to Shielded's funding through the real library: the engine's
//! drain signer under platform-wallet's `DrainAll` build of CoinJoin
//! account 0 (`PwShielded::fund_drain`, `PwLib::fund_drain_with`), on a
//! wallet whose coins the test credits.
//!
//! No SPV client runs here, so the library's broadcast is refused before
//! anything is sent ("SPV broadcast not sent: client not started",
//! platform-wallet `spv/runtime.rs` `broadcast_transaction_and_wait`).
//! Every test stops there at the latest: the lock is built, signed and
//! tracked, then untracked by the library on that refusal. The apply to
//! Shielded is never reached.

use super::super::lease::FlowOutcome;
use super::super::lease::session_tests::{
    Fixture as Wallet, fixture_knowing_the_version as wallet_fixture,
};
use super::super::registration_flow::PwLib;
use super::*;
use crate::platform::core_max;
use crate::platform::flows::BudgetPurpose;
use dashcore::Transaction;
use key_wallet::Utxo;

const COIN: u64 = 100_000_000;

/// What one funding call of a drain left.
#[derive(Debug)]
struct Funded {
    result: Result<OutPoint, FundError>,
    signatures: u64,
    outcome: FlowOutcome,
    /// The lease's Funding budget before the call and after its end.
    budget: (u64, u64),
    tracked: usize,
}

impl Funded {
    /// Refused before any signature: nothing signed, tracked or sent, the
    /// call `Cancelled` and its charge back (the grant's budget unused).
    fn assert_refused_unsigned(&self, error: FundError) {
        assert_eq!(self.result, Err(error), "{self:?}");
        assert_eq!(self.signatures, 0, "no signature released");
        assert_eq!(self.outcome, FlowOutcome::Cancelled);
        assert_eq!(self.budget.0, self.budget.1, "the grant's budget unused");
        assert_eq!(self.tracked, 0, "no lock tracked, so none sent");
    }
}

/// Three confirmed CoinJoin coins of the wallet.
fn wallet_with_coins() -> Wallet {
    let w = wallet_fixture();
    w.credit_coinjoin(0x61, COIN + 1_000);
    w.credit_coinjoin(0x62, COIN + 1_000);
    w.credit_coinjoin(0x63, COIN / 10 + 100);
    w
}

/// The plan the engine reads now: the account's coins under the fence.
fn plan(w: &Wallet) -> Vec<DrainCoin> {
    w.engine.block_on(async {
        let fence = w.session.coin_fence(w.wallet).await.unwrap();
        drain::read_drain_coins(&w.session, &fence).await.unwrap()
    })
}

/// The pool's minimum lock, as `drain` passes it.
fn floor() -> u64 {
    drain::drain_floor(pool::shield_pool_fee(version(LATEST)).unwrap())
}

/// One drain funding of `coins` (the plan) under a `ShieldDrain` lease of
/// a fresh `Spend` grant of their sum, `call` making the library call.
fn fund_with<F, Fut>(w: &Wallet, coins: &[DrainCoin], call: F) -> Funded
where
    F: FnOnce(Arc<NetworkSession>, Vec<DrainCoin>, u64, CallPermit) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = (Result<OutPoint, FundError>, CallPermit)> + Send,
{
    let total: u64 = coins.iter().map(|c| c.value).sum();
    let grant = (w.session.vault())
        .authorize(
            dw_vault::GrantPurpose::Spend { max_duffs: total },
            Some(&w.wallet.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let (s, wallet, coins) = (Arc::clone(&w.session), w.wallet, coins.to_vec());
    w.engine.block_on(async move {
        let lease = (s.begin_lease(wallet, FlowKind::ShieldDrain, &[grant]).await).unwrap();
        let before = lease.available(BudgetPurpose::Funding).unwrap();
        // As `drain` does: the funding gate reads the tracked rows first.
        assert!(
            s.leases.refresh_funding(wallet).await,
            "the wallet's rows read"
        );
        let step = pool::next_step(&s, wallet).unwrap();
        let fence = s.coin_fence(wallet).await.unwrap();
        let permit = s
            .drain_call_permit(&lease, step.clone(), total, step, pool::SHIELD_KEY, fence)
            .await
            .unwrap();
        let (result, permit) = call(Arc::clone(&s), coins, total, permit).await;
        let signatures = permit.signatures().released();
        let outcome = permit.finish_funded(&result).await;
        let after = lease.available(BudgetPurpose::Funding).unwrap();
        let pw = s.wallet(&wallet).await.unwrap();
        let tracked = pw.asset_locks().list_tracked_locks().await.len();
        Funded {
            result,
            signatures,
            outcome,
            budget: (before, after),
            tracked,
        }
    })
}

/// [`fund_with`] through `PwShielded::fund_drain`, the drain's own call.
fn fund(w: &Wallet, coins: &[DrainCoin], minimum_lock_duffs: u64) -> Funded {
    let wallet = w.wallet;
    fund_with(w, coins, move |s, coins, total, permit| async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let result = lib
            .fund_drain(&coins, total, minimum_lock_duffs, &permit)
            .await;
        (result, permit)
    })
}

/// Edits the wallet's CoinJoin account 0 coin at `outpoint` (or adds one
/// there, at `like`'s address).
fn set_coin(
    w: &Wallet,
    outpoint: OutPoint,
    like: Option<OutPoint>,
    edit: impl FnOnce(&mut Utxo) + Send + 'static,
) {
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let mut state = pw.state_mut().await;
        let account = (state.core_wallet.accounts.coinjoin_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap();
        let mut utxo = match like {
            Some(from) => {
                let mut u = account.utxos.get(&from).unwrap().clone();
                u.outpoint = outpoint;
                u
            }
            None => account.utxos.get(&outpoint).unwrap().clone(),
        };
        edit(&mut utxo);
        account.utxos.insert(outpoint, utxo);
    });
}

fn drop_coin(w: &Wallet, outpoint: OutPoint) {
    let (s, wallet) = (Arc::clone(&w.session), w.wallet);
    w.engine.block_on(async move {
        let pw = s.wallet(&wallet).await.unwrap();
        let mut state = pw.state_mut().await;
        (state.core_wallet.accounts.coinjoin_accounts)
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos
            .remove(&outpoint);
    });
}

/// A small coin that someone sent to an address of the account, with dust
/// protection on: the move leaves it and takes the others, and it stays
/// locked.
#[test]
fn the_move_leaves_a_small_coin_that_dust_protection_locked() {
    let w = wallet_with_coins();
    let small = w.credit_coinjoin(0x64, 20_000);
    assert_eq!(plan(&w).len(), 4, "dust protection off");
    let protects = w
        .engine
        .block_on(w.session.set_dust_protection(Some(20_000)));
    protects.unwrap();
    let coins = plan(&w);
    assert_eq!(coins.len(), 3);
    assert!(coins.iter().all(|c| !c.held && c.outpoint != small));
    let funded = fund(&w, &coins, floor());
    assert!(
        matches!(funded.result, Err(FundError::Rejected(_))),
        "{funded:?}"
    );
    assert_eq!(funded.signatures, 3, "only the planned coins");
    assert_eq!(plan(&w).len(), 3);
}

/// The library's drain of the planned coins: its builder takes exactly
/// them, the drain signer admits the build and signs each coin once, and
/// the library then refuses its own broadcast (no SPV client) and untracks
/// the lock. Nothing of it can be sent, so the call ends `Cancelled`: the
/// charge comes back and no coin stays held.
#[test]
fn the_library_drain_of_the_plan_signs_every_coin_and_stops_at_the_broadcast() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    assert_eq!(coins.len(), 3);
    let f = fund(&w, &coins, floor());
    assert!(matches!(f.result, Err(FundError::Rejected(_))), "{f:?}");
    assert_eq!(f.signatures, 3, "one signature per planned coin");
    assert_eq!(f.tracked, 0, "the library untracked the refused lock");
    assert_eq!(f.outcome, FlowOutcome::Cancelled);
    assert_eq!(f.budget.0, f.budget.1, "the charge refunded");
    let leases = &w.session.leases;
    assert!(leases.unresolved_lock_inputs(w.wallet).is_empty());
    assert!(leases.stuck_shield_steps(w.wallet).unwrap().is_empty());
}

/// A planned coin replaced by a larger one at the same
/// address (a reorg or a replay) is a build the plan did not price. The
/// library's selection takes the new coin; the signer refuses the build
/// when the builder shows it, before any signature.
#[test]
fn a_larger_coin_at_a_planned_address_stops_the_library_drain_unsigned() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    let old = coins[0].outpoint;
    let new = OutPoint::new(Txid::from_byte_array([0x71; 32]), 0);
    set_coin(&w, new, Some(old), |u| u.txout.value += COIN);
    drop_coin(&w, old);
    assert_eq!(
        plan(&w).iter().find(|c| c.outpoint == new).unwrap().path,
        coins[0].path
    );
    fund(&w, &coins, floor()).assert_refused_unsigned(FundError::CoinsChanged);
}

/// A planned coin that lost its block (now only InstantSend-locked) is
/// one the drain must not spend, whatever the library's selection takes.
#[test]
fn a_planned_coin_that_lost_its_confirmation_stops_the_library_drain_unsigned() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    set_coin(&w, coins[2].outpoint, None, |u| {
        u.is_confirmed = false;
        u.is_instantlocked = true;
    });
    fund(&w, &coins, floor()).assert_refused_unsigned(FundError::CoinsChanged);
}

/// A coin that arrived after the plan: the library's drain takes every
/// coin, so the build is not the plan's.
#[test]
fn a_coin_after_the_plan_stops_the_library_drain_unsigned() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    w.credit_coinjoin(0x64, COIN);
    fund(&w, &coins, floor()).assert_refused_unsigned(FundError::CoinsChanged);
}

/// A plan whose credit is below the library's drain minimum: the signer
/// refuses it before any signature, where the library itself would only
/// judge it after signing (next test).
#[test]
fn a_credit_below_the_drain_minimum_is_refused_before_any_signature() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    let total: u64 = coins.iter().map(|c| c.value).sum();
    fund(&w, &coins, total).assert_refused_unsigned(FundError::BelowMinimum { min: total });
}

/// The library's own minimum, behind a signer that does not check it:
/// the build is signed first, then dropped below the minimum ("nothing
/// was broadcast", `build.rs` `DrainAll`), so the call reads possibly
/// sent. This is the backstop the signer's check runs ahead of.
#[test]
fn the_librarys_drain_minimum_refuses_only_after_signing() {
    let w = wallet_with_coins();
    let coins = plan(&w);
    let wallet = w.wallet;
    let f = fund_with(&w, &coins, move |s, coins, total, permit| async move {
        let lib = pool::PwShielded::open(&s, wallet).await.unwrap();
        let credit_script = lib.shield_credit_script().await.unwrap();
        let signer = drain::drain_signer(&permit, &coins, total, 0, credit_script, false).unwrap();
        let (_, pw) = PwLib::open(&s, wallet).await.unwrap();
        let account = key_wallet::wallet::managed_wallet_info::asset_lock_builder::AssetLockFundingAccount::CoinJoin { account_index: key_wallet::ChildIndex::ZERO };
        let funded = pw.fund_drain_with(account, pool::SHIELD_KEY, total, &signer);
        (funded.await, permit)
    });
    let Err(FundError::NotSent(e)) = &f.result else {
        panic!("{f:?}");
    };
    assert!(
        e.to_string().contains("asset lock coin selection is short"),
        "{e}"
    );
    assert_eq!(f.signatures, 3);
    assert_eq!(f.outcome, FlowOutcome::MaybeSent);
    assert_eq!(f.tracked, 0);
}

/// A CoinJoin account of `big` coins worth taking and one on each side of every
/// limit: 14,800 costs a sweep what it brings, 14,900 a lock.
fn wallet_at_the_limits(big: u32) -> Wallet {
    let w = wallet_fixture();
    w.credit_coinjoin(0x61, COIN);
    let values = (1..big)
        .map(|_| 1_000_010)
        .chain([14_800, 14_801, 14_900, 14_901]);
    w.engine.block_on(async {
        let wallet = w.session.wallet(&w.wallet).await.unwrap();
        let mut state = wallet.state_mut().await;
        let accounts = &mut state.core_wallet.accounts.coinjoin_accounts;
        let coins = &mut accounts
            .get_mut(&key_wallet::ChildIndex::ZERO)
            .unwrap()
            .utxos;
        let (first, coin) = (coins.iter().next()).map(|(o, u)| (*o, u.clone())).unwrap();
        for (vout, value) in (1..).zip(values) {
            let mut coin = coin.clone();
            coin.outpoint = OutPoint::new(first.txid, vout);
            coin.txout.value = value;
            coins.insert(coin.outpoint, coin);
        }
    });
    w
}

/// Keeps what the wallet's sweeps sign from now on.
fn signed(w: &Wallet) -> Arc<std::sync::Mutex<Vec<Transaction>>> {
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    (w.session.coinjoin.sweep_hooks.lock().unwrap()).broadcast = Some(Arc::new(move |tx| {
        seen.lock().unwrap().push(tx.clone());
        Ok(tx.txid())
    }));
    sent
}

/// What a lock of the whole of `values` brings, and how many of them it takes.
fn locked(values: impl Iterator<Item = u64>) -> (u64, u64) {
    let taken: Vec<u64> = values.filter(|v| !crate::fees::costs_a_lock(*v)).collect();
    let fee = crate::fees::asset_lock_drain_fee(taken.len());
    (taken.iter().sum::<u64>() - fee, fee)
}

/// What a mixed Max says is what its steps sign: the transactions, the coins they
/// take and the fees, near the most coins one transaction takes.
#[test]
fn a_mixed_max_is_priced_as_its_steps_are_signed() {
    use crate::coinjoin::SweepDestination;
    // A rest that isn't worth its own transaction stays: the 501st coin to Platform.
    for (big, to_platform, transactions) in [
        (499, false, 1),
        (500, false, 2),
        (497, true, 1),
        (498, true, 1),
        (520, true, 2),
    ] {
        let case = format!("{big} coins, to Platform: {to_platform}");
        let w = wallet_at_the_limits(big);
        let read = match to_platform {
            true => w.engine.block_on(async {
                let fence = w.session.coin_fence(w.wallet).await.unwrap();
                let read = core_max::read(&w.session, &fence, true).await.unwrap();
                core_max::CoreCoins {
                    swept: true,
                    ..read
                }
            }),
            false => core_max::CoreCoins {
                coins: (plan(&w).into_iter())
                    .map(|c| DrainCoin {
                        fully_mixed: true,
                        ..c
                    })
                    .collect(),
                ..core_max::CoreCoins::default()
            },
        };
        let said = core_max::plan(read, 1, None).unwrap();
        let quoted: HashSet<OutPoint> = said.coins.iter().map(|c| c.outpoint).collect();

        let sent = signed(&w);
        let grant = w.grant(
            dw_vault::GrantPurpose::Spend {
                max_duffs: 100 * COIN,
            },
            dw_vault::Credential::None,
        );
        let steps = match to_platform {
            true => w.engine.block_on(async {
                let to = SweepDestination::Wallet;
                let quote = (w.session.mixed_coins_sweep_plan(w.wallet, to).await).unwrap();
                let id = quote.quote_id.clone();
                (w.session.move_mixed_coins(w.wallet, to, id, grant).await).unwrap();
                quote.chunks
            }),
            false => w.engine.block_on(async {
                let quote = (w.session.mixed_coins_consolidation_plan(w.wallet).await).unwrap();
                let id = quote.quote_id.clone();
                (w.session.consolidate_mixed_coins(w.wallet, id, grant).await).unwrap();
                quote.chunks
            }),
        };
        let sent = sent.lock().unwrap().clone();
        assert_eq!(sent.len(), transactions, "{case}");
        assert_eq!(sent.len(), steps.len(), "{case}");
        let taken: HashSet<OutPoint> = (sent.iter().flat_map(|tx| &tx.input))
            .map(|i| i.previous_output)
            .collect();
        assert_eq!(taken, quoted, "{case}");
        let (arrives, lock_fee) = locked(sent.iter().flat_map(|tx| &tx.output).map(|o| o.value));
        let fees = steps.iter().map(|c| c.fee).sum::<u64>() + lock_fee;
        assert_eq!((said.duffs, said.fee_duffs), (arrives, fees), "{case}");
    }
}

/// 51 coins of 15,300 duffs would be combined for 759,200 duffs into one that pays for
/// no lock: nothing is offered, and a plan of before is refused, both unsigned.
#[test]
fn coins_that_pay_for_no_lock_are_not_combined() {
    use crate::coinjoin::CoinJoinFailure;
    let w = wallet_at_the_limits(51);
    let set = |value: u64| {
        w.engine.block_on(async {
            let wallet = w.session.wallet(&w.wallet).await.unwrap();
            let mut state = wallet.state_mut().await;
            let accounts = &mut state.core_wallet.accounts.coinjoin_accounts;
            let coins = accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .unwrap()
                .utxos
                .values_mut();
            let (at_a_limit, big) = ([14_800, 14_801, 14_900, 14_901], coins);
            big.filter(|u| !at_a_limit.contains(&u.txout.value))
                .for_each(|u| u.txout.value = value);
        });
    };
    let sent = signed(&w);
    let grant = || {
        let max_duffs = 100 * COIN;
        w.grant(
            dw_vault::GrantPurpose::Spend { max_duffs },
            dw_vault::Credential::None,
        )
    };
    let quote = || (w.engine).block_on(w.session.mixed_coins_consolidation_plan(w.wallet));
    let quoted = quote().unwrap().quote_id;
    set(15_300);
    let refused = quote().unwrap_err();
    assert!(
        matches!(
            refused,
            crate::EngineError::CoinJoin(CoinJoinFailure::NothingToMove)
        ),
        "{refused:?}"
    );
    let old = (w.session).consolidate_mixed_coins(w.wallet, quoted, grant());
    assert!(w.engine.block_on(old).is_err());
    assert!(sent.lock().unwrap().is_empty());
}
