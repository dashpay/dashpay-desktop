//! Core Max to Shielded (`core_max.rs` through `shield_from_core(All)`)
//! over the scripted library: the plan of BIP44 account 0 with the fee out
//! of the lock, its refusals before signing, the drain signer that signs
//! exactly the planned build, and the lock pending and resumed as any
//! shield's. The read of the wallet's coins is `coins_of`'s test.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use dashcore::{OutPoint, Txid};
use dpp::balances::credits::CREDITS_PER_DUFF;
use key_wallet::bip32::DerivationPath;

use super::*;
use crate::platform::core_max::{self, CoreCoins, MaxHeldReason, MaxPlan, MaxRefusal};
use crate::platform::credits::{CoreMaxArrivalBlock, CoreMaxShort};
use crate::platform::flows::GrantRequest;
use crate::platform::shielded::{ShieldOutcome, ShieldQuote};

/// The `i`th coin of BIP44 account 0 (regtest), worth `value`.
pub(super) fn bip44(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        outpoint: OutPoint::new(Txid::from_byte_array([0x44; 32]), i),
        value,
        path: DerivationPath::from_str(&format!("m/44'/1'/0'/0/{i}")).unwrap(),
        fully_mixed: false,
        confirmed: true,
        held: false,
        held_reason: None,
    }
}

/// Three coins, with what stays behind.
pub(super) fn account() -> CoreCoins {
    CoreCoins {
        coins: vec![
            bip44(0, 300_000_000),
            bip44(1, 50_000_000),
            bip44(2, 2_000_000),
        ],
        left_duffs: 7_000_000,
        arriving_duffs: 1_500_000,
        arriving: vec![late(3, 1_500_000)],
        ..CoreCoins::default()
    }
}

/// The `i`th coin of BIP44 account 0, worth `value`, not final yet.
pub(super) fn late(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        confirmed: false,
        ..bip44(i, value)
    }
}

fn sum(coins: &[DrainCoin]) -> u64 {
    coins.iter().map(|c| c.value).sum()
}

fn pool_fee() -> u64 {
    pool::shield_pool_fee(version(LATEST)).unwrap()
}

/// A fake holding `read` as BIP44 account 0, funding for `fx`.
fn maxer(fx: &Fixture, read: CoreCoins) -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded {
        core: Mutex::new(read),
        ..FakeShielded::default()
    });
    *lib.funder.lock().unwrap() = Some((Arc::downgrade(&fx.s), fx.wallet));
    lib
}

fn max_of(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    grant: String,
) -> Result<ShieldOutcome, ShieldedError> {
    let coin_set = super::super::core_max::coin_set(&lib.core.lock().unwrap().coins);
    shield_quoted(fx, lib, grant, coin_set)
}

fn shield_quoted(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    grant: String,
    coin_set: [u8; 32],
) -> Result<ShieldOutcome, ShieldedError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        pool::shield(
            &s,
            wallet,
            &*lib,
            FundAmount::QuotedAll { coin_set },
            &grant,
        )
        .await
    })
}

fn quote_of(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<ShieldQuote, ShieldedError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        pool::shield_max_quote(&s, wallet, &*lib, false).await
    })
}

/// The grant is still unused: nothing redeemed it.
fn unused(fx: &Fixture, grant: &str) {
    (fx.s.vault)
        .grant_purpose(grant, dw_vault::GrantKind::PlatformOp, Some(&fx.wallet.0))
        .unwrap();
}

/// While Platform does not answer, Max says so before Confirm, and a Confirm
/// shown earlier moves nothing. A typed amount doesn't need the answer.
#[test]
fn max_waits_for_platform_to_answer() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quote = quote_of(&fx, &lib).unwrap();
    lib.silent.store(true, Ordering::SeqCst);
    assert_eq!(
        quote_of(&fx, &lib).unwrap_err().code(),
        "platform.unavailable"
    );
    let grant = shield_grant(&fx, quote.grant.max_duffs);
    let coin_set = quote.max.unwrap().coin_set;
    let moved = shield_quoted(&fx, &lib, grant.clone(), coin_set);
    assert_eq!(moved.unwrap_err().code(), "platform.unavailable");
    unused(&fx, &grant);
    assert!(lib.funded.lock().unwrap().is_empty());
    lib.silent.store(false, Ordering::SeqCst);
    assert_eq!(quote_of(&fx, &lib).unwrap().duffs, quote.duffs);
}

/// The quote drains every planned coin, the fee out of the lock, and
/// names what stays; the shield under exactly its grant spends those
/// coins in one lock and applies it, under the wallet's CoinJoin claim.
#[test]
fn core_max_quote_and_execute_agree() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quote = quote_of(&fx, &lib).unwrap();
    let total = sum(&account().coins);
    let fee = crate::fees::asset_lock_drain_fee(3);
    assert_eq!(
        quote,
        ShieldQuote {
            payment_plan: None,
            duffs: total - fee,
            fee_duffs: fee,
            total_duffs: total,
            pool_fee_credits: pool_fee(),
            credits: (total - fee) * CREDITS_PER_DUFF - pool_fee(),
            grant: GrantRequest {
                max_duffs: total,
                max_credits: 0,
            },
            max: Some(core_max_quote(3)),
        }
    );
    assert!(
        lib.funded.lock().unwrap().is_empty(),
        "a quote funds nothing"
    );
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());

    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let outcome = shield_quoted(
        &fx,
        &lib,
        shield_grant(&fx, quote.grant.max_duffs),
        quote.max.unwrap().coin_set,
    )
    .unwrap();
    assert!(
        matches!(outcome.state, ShieldState::Applied { .. }),
        "{outcome:?}"
    );
    let planned: Vec<OutPoint> = account().coins.iter().map(|c| c.outpoint).collect();
    assert_eq!(*lib.drained.lock().unwrap(), [planned]);
    let lock = lib.funded.lock().unwrap()[0].outpoint;
    assert_eq!(outcome.txid, lock.txid.to_string());
    assert_eq!(*lib.applied.lock().unwrap(), [lock]);
    assert!(
        (fx.s
            .leases
            .signed_lock_txids(fx.wallet, &pool::shield_step(0)))
        .contains(&lock.txid)
    );
    assert_eq!(
        *lib.drain_claimed.lock().unwrap(),
        [true],
        "under the claim"
    );
    assert_eq!(
        *lib.drain_floors.lock().unwrap(),
        [drain::drain_floor(pool_fee())]
    );
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

fn core_max_quote(inputs: u32) -> crate::platform::credits::CoreMax {
    crate::platform::credits::CoreMax {
        inputs,
        left_duffs: 7_000_000,
        arriving_duffs: 1_500_000,
        held_duffs: 0,
        held_reason: None,
        coin_set: super::super::core_max::coin_set(&account().coins),
        mixed_duffs: 0,
    }
}

/// A build that is not the plan (a coin that came after it, a planned
/// coin gone, a new coin to a planned address in place of a spent one) is
/// refused at the signer before any signature: nothing is funded, the step
/// holds no lock and reads not sent, and the next Max funds on the same
/// step.
#[test]
fn core_max_signs_exactly_the_planned_coins() {
    use super::super::flows::DispatchState;
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let total = sum(&account().coins);
    let step = pool::shield_step(0);
    let mut swapped = account().coins;
    swapped[2].outpoint.vout = 9;
    swapped[2].value -= 1;
    let builds = [
        [account().coins, vec![bip44(9, 1_000)]].concat(),
        account().coins[..2].to_vec(),
        swapped,
    ];
    for built in builds {
        *lib.drain_built.lock().unwrap() = Some(built);
        assert_eq!(
            code(max_of(&fx, &lib, shield_grant(&fx, total))),
            "shielded.coins_changed"
        );
        assert!(lib.funded.lock().unwrap().is_empty());
        assert!(fx.s.leases.signed_lock_txids(fx.wallet, &step).is_empty());
        assert_ne!(
            fx.s.leases.funding_status(fx.wallet, &step),
            Some(DispatchState::MaybeSent)
        );
    }
    *lib.drain_built.lock().unwrap() = None;
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    max_of(&fx, &lib, shield_grant(&fx, total)).unwrap();
    assert!(!fx.s.leases.signed_lock_txids(fx.wallet, &step).is_empty());
}

/// A held coin of the account (a user's lock, a reservation: the library's
/// drain would take it) refuses Max before anything is signed; the grant
/// stays unused.
#[test]
fn core_max_refuses_a_held_coin_before_signing() {
    let fx = Fixture::new(0);
    let mut read = account();
    read.coins[1].held = true;
    let lib = maxer(&fx, read);
    assert_eq!(code(quote_of(&fx, &lib)), "shielded.coins_locked");
    let grant = shield_grant(&fx, sum(&account().coins));
    assert_eq!(
        code(max_of(&fx, &lib, grant.clone())),
        "shielded.coins_locked"
    );
    assert!(lib.funded.lock().unwrap().is_empty());
    assert!(
        lib.drain_floors.lock().unwrap().is_empty(),
        "no funding call"
    );
    unused(&fx, &grant);
}

/// More than 50 coins refuse Max before signing; 50 coins fund.
#[test]
fn core_max_refuses_past_50_inputs_before_signing() {
    let fx = Fixture::new(0);
    let coins = |n: u32| CoreCoins {
        coins: (0..n).map(|i| bip44(i, 1_000_000)).collect(),
        ..CoreCoins::default()
    };
    let lib = maxer(&fx, coins(51));
    let refused = ShieldedError::TooManyInputs {
        inputs: 51,
        max: 50,
    };
    assert_eq!(quote_of(&fx, &lib).unwrap_err(), refused);
    let grant = shield_grant(&fx, 51_000_000);
    assert_eq!(max_of(&fx, &lib, grant.clone()).unwrap_err(), refused);
    assert!(
        lib.drain_floors.lock().unwrap().is_empty(),
        "no funding call"
    );
    unused(&fx, &grant);

    let lib = maxer(&fx, coins(50));
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    max_of(&fx, &lib, shield_grant(&fx, 50_000_000)).unwrap();
    assert_eq!(lib.drained.lock().unwrap()[0].len(), 50);
}

/// Max is refused while the wallet mixes or another move of its coins
/// runs, before it plans: nothing funded, the grant unused.
#[test]
fn core_max_refused_while_mixing() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let grant = shield_grant(&fx, sum(&account().coins));
    fx.s.coinjoin.set_mixing_for_test(fx.wallet, true);
    assert_eq!(code(quote_of(&fx, &lib)), "shielded.mixing_active");
    assert_eq!(
        code(max_of(&fx, &lib, grant.clone())),
        "shielded.mixing_active"
    );
    fx.s.coinjoin.set_mixing_for_test(fx.wallet, false);
    let sweep = fx.s.coinjoin.claim_sweep(fx.wallet).unwrap();
    assert_eq!(code(quote_of(&fx, &lib)), "shielded.move_running");
    assert_eq!(
        code(max_of(&fx, &lib, grant.clone())),
        "shielded.move_running"
    );
    drop(sweep);
    assert!(lib.funded.lock().unwrap().is_empty());
    unused(&fx, &grant);
}

/// A grant below the coins' sum is refused before it is redeemed.
#[test]
fn drain_grant_caps_the_debit() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let total = sum(&account().coins);
    let short = shield_grant(&fx, total - 1);
    assert_eq!(
        max_of(&fx, &lib, short.clone()).unwrap_err(),
        PlatformError::GrantExceeded {
            purpose: super::super::flows::BudgetPurpose::Funding,
            needed: total,
            remaining: total - 1,
        }
        .into()
    );
    assert!(lib.funded.lock().unwrap().is_empty());
    unused(&fx, &short);
}

/// A changed input set is `coins_changed` under the quote's grant,
/// before the lease: nothing funded, the grant unused; a quote of the coins
/// as they are funds.
#[test]
fn core_max_refuses_coins_changed_since_the_quote() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let quoted = quote_of(&fx, &lib).unwrap();
    let spent = CoreCoins {
        coins: account().coins[..2].to_vec(),
        ..account()
    };
    let mut swapped = account();
    swapped.coins[2] = bip44(9, swapped.coins[2].value - 1);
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
        let grant = shield_grant(&fx, quoted.grant.max_duffs);
        assert_eq!(
            shield_quoted(&fx, &lib, grant.clone(), quoted.max.unwrap().coin_set).unwrap_err(),
            ShieldedError::CoinsChanged
        );
        assert!(lib.funded.lock().unwrap().is_empty());
        unused(&fx, &grant);
    }
    let requoted = quote_of(&fx, &lib).unwrap().grant.max_duffs;
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    max_of(&fx, &lib, shield_grant(&fx, requoted)).unwrap();
    assert_eq!(lib.funded.lock().unwrap().len(), 1);
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

/// A lock below the pool's floor, or none, is refused before signing,
/// with what Max would move (the figure held against the floor), what the
/// other accounts hold and what is still arriving.
#[test]
fn core_max_refuses_below_the_floor() {
    let fx = Fixture::new(0);
    let floor = drain::drain_floor(pool_fee());
    let fee = crate::fees::asset_lock_drain_fee(1);
    let one = |v: u64, left_duffs: u64| CoreCoins {
        coins: vec![bip44(0, v)],
        left_duffs,
        ..CoreCoins::default()
    };
    let below = |duffs: u64, left_duffs: u64, arriving_duffs: u64| ShieldedError::BelowMinimum {
        min: floor,
        max: Some(CoreMaxShort {
            duffs,
            left_duffs,
            arriving_duffs,
            arriving_clears: false,
            arriving_block: None,
            held_duffs: 0,
            held_reason: None,
            other_arriving_duffs: 0,
        }),
    };
    assert_eq!(
        quote_of(&fx, &maxer(&fx, one(floor + fee - 1, 0))).unwrap_err(),
        below(floor - 1, 0, 0)
    );
    assert_eq!(
        quote_of(&fx, &maxer(&fx, one(floor + fee - 1, 7_000))).unwrap_err(),
        below(floor - 1, 7_000, 0)
    );
    assert_eq!(
        quote_of(&fx, &maxer(&fx, CoreCoins::default())).unwrap_err(),
        below(0, 0, 0)
    );
    let arriving = CoreCoins {
        arriving_duffs: 90_000,
        arriving: vec![late(0, 90_000)],
        left_duffs: 7_000,
        ..CoreCoins::default()
    };
    assert_eq!(
        quote_of(&fx, &maxer(&fx, arriving)).unwrap_err(),
        below(0, 7_000, 90_000)
    );
    quote_of(&fx, &maxer(&fx, one(floor + fee, 7_000))).unwrap();
}

/// Below the floor, the refusal says whether Max would clear it once every
/// arriving coin is final, by the same plan over the final and arriving
/// coins: not with nothing arriving, nor below the floor plus the fee bound
/// of all the coins (by one duff), nor with an arriving coin the user
/// locked, nor past 50 coins in all.
#[test]
fn core_max_says_whether_the_arriving_coins_would_clear() {
    let fx = Fixture::new(0);
    let floor = drain::drain_floor(pool_fee());
    let readiness = |coins: Vec<DrainCoin>, arriving: Vec<DrainCoin>| {
        let read = CoreCoins {
            coins,
            left_duffs: 0,
            arriving_duffs: sum(&arriving),
            arriving,
            ..CoreCoins::default()
        };
        match quote_of(&fx, &maxer(&fx, read)).unwrap_err() {
            ShieldedError::BelowMinimum { max: Some(m), .. } => {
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

/// A Max whose lock was signed and is out but not applied (the process
/// stopped, or the apply was refused) pends as a shield's: a new Max is
/// refused on it, and the resume applies that same outpoint, never a new
/// lock.
#[test]
fn kill_after_drain_lock_signed_resumes_same_outpoint() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    *lib.applies.lock().unwrap() = Some(Err(PlatformError::Unavailable));
    let total = sum(&account().coins);
    let outcome = max_of(&fx, &lib, shield_grant(&fx, total)).unwrap();
    assert_eq!(
        outcome.state,
        ShieldState::NotApplied {
            error: "platform.unavailable".into()
        }
    );
    let lock = lib.funded.lock().unwrap()[0].outpoint;
    let open = run(&fx, &lib, |_, lib| async move {
        pool::open_shields(&*lib).await
    })
    .unwrap();
    assert_eq!(
        open.iter().map(|o| o.lock.outpoint).collect::<Vec<_>>(),
        [lock]
    );
    assert_eq!(
        max_of(&fx, &lib, shield_grant(&fx, total)).unwrap_err(),
        ShieldedError::ShieldPending {
            txid: lock.txid.to_string()
        }
    );
    *lib.applies.lock().unwrap() = Some(Ok(Applied::Done));
    let (wallet, txid, grant) = (fx.wallet, lock.txid.to_string(), shield_grant(&fx, 1));
    let state = run(&fx, &lib, move |s, lib| async move {
        pool::resume(&s, wallet, &*lib, &txid, &grant).await
    })
    .unwrap()
    .state;
    assert!(matches!(state, ShieldState::Applied { .. }), "{state:?}");
    assert_eq!(*lib.applied.lock().unwrap(), [lock, lock]);
    assert_eq!(lib.drained.lock().unwrap().len(), 1, "no other lock");
}

/// The read of the wallet's coins: the read accounts' final coins are the
/// plan's (an InstantSend lock is final), BIP44 and BIP32 addresses alike,
/// held when a denomination Dash Core counts as mixed or off the funding
/// address paths (none, or a keys-only key's); a locked or reserved one
/// stays, final or not; one not final yet (or an immature coinbase) is
/// arriving; every coin outside the read accounts (CoinJoin) that is
/// spendable is left, a mixed denomination too.
#[test]
fn core_max_leaves_other_accounts() {
    use crate::coins::{CoinSnapshot, WalletCoin};
    use dashcore::{Address, TxOut};
    let coin = |n: u8, send_account: bool| {
        let address = Address::from_str("yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n")
            .unwrap()
            .assume_checked();
        let txout = TxOut {
            value: 100_000 * u64::from(n),
            script_pubkey: address.script_pubkey(),
        };
        let outpoint = OutPoint::new(Txid::from_byte_array([n; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(outpoint, txout, address, 100, false);
        utxo.is_confirmed = true;
        WalletCoin {
            utxo,
            send_account,
            coinjoin_account: !send_account,
            counted_denomination: false,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: true,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    };
    let mut pending = coin(2, true);
    pending.utxo.is_confirmed = false;
    let mut ix = coin(3, true);
    ix.utxo.is_confirmed = false;
    ix.utxo.is_instantlocked = true;
    let mut user = coin(4, true);
    user.user_locked = true;
    let mut reserved = coin(5, true);
    reserved.reserved = true;
    let mut coinbase = coin(7, true);
    coinbase.utxo.is_coinbase = true;
    coinbase.utxo.height = 150;
    let mut denomination = coin(8, true);
    denomination.counted_denomination = true;
    let mut denomination_other = coin(14, false);
    denomination_other.counted_denomination = true;
    let mut locked_other = coin(12, true);
    locked_other.user_locked = true;
    let mut pending_locked = coin(9, true);
    pending_locked.utxo.is_confirmed = false;
    pending_locked.user_locked = true;
    // A withheld payment's output (`crate::withhold`): not even arriving.
    let mut pending_other = coin(16, false);
    pending_other.utxo.is_confirmed = false;
    // Dust protection's, on its way to the CoinJoin account: not even arriving.
    let mut dust_other = coin(17, false);
    dust_other.utxo.is_confirmed = false;
    dust_other.user_locked = true;
    dust_other.dust_locked = true;
    // Worth no more than it costs a lock: it counts nowhere.
    let mut small = coin(18, true);
    small.utxo.txout.value = crate::fees::LOCK_INPUT_FEE;
    let mut withheld = coin(15, true);
    withheld.utxo.is_confirmed = false;
    withheld.excluded = Some(crate::ExclusionReason::PendingUnproven);
    let snapshot = CoinSnapshot {
        height: 200,
        coins: vec![
            coin(1, true),
            pending,
            ix,
            user,
            reserved,
            coin(6, true),
            coinbase,
            denomination,
            pending_locked,
            withheld,
            // A BIP32 address and a keys-only path in the read accounts; then
            // outside them: CoinJoin, a locked one, a CoinJoin denomination.
            coin(10, true),
            coin(11, true),
            coin(13, false),
            locked_other,
            denomination_other,
            pending_other,
            dust_other,
            small,
        ],
        spend_unconfirmed: true,
        excluded: Default::default(),
        in_round: Vec::new(),
        masternode_held: Default::default(),
        masternode_operation_held: Default::default(),
    };
    let path = |p: &str| Some(DerivationPath::from_str(p).unwrap());
    let account: std::collections::HashMap<OutPoint, Option<DerivationPath>> = [
        (1, path("m/44'/1'/0'/0/1")),
        (2, path("m/44'/1'/0'/0/2")),
        (3, path("m/44'/1'/0'/1/0")),
        (4, path("m/44'/1'/0'/0/4")),
        (5, path("m/44'/1'/0'/0/5")),
        (6, None),
        (7, path("m/44'/1'/0'/0/7")),
        (8, path("m/44'/1'/0'/0/8")),
        (9, path("m/44'/1'/0'/0/9")),
        (15, path("m/44'/1'/0'/0/15")),
        (18, path("m/44'/1'/0'/0/18")),
        (10, path("m/0'/0/10")),
        (11, path("m/9'/1'/5'/0'/0'/0'/0'")),
    ]
    .into_iter()
    .map(|(n, p)| (OutPoint::new(Txid::from_byte_array([n; 32]), 0), p))
    .collect();
    let read = core_max::coins_of(
        snapshot,
        true,
        &account,
        &Default::default(),
        dashcore::Network::Testnet,
    );
    let got: Vec<(u8, bool)> = (read.coins.iter())
        .map(|c| (c.outpoint.txid.to_byte_array()[0], c.held))
        .collect();
    assert_eq!(
        got,
        [
            (1, false),
            (3, false),
            (6, true),
            (8, true),
            (10, false),
            (11, true)
        ]
    );
    assert!(read.coins.iter().all(|c| c.confirmed));
    let arriving: Vec<(u8, bool, bool)> = (read.arriving.iter())
        .map(|c| (c.outpoint.txid.to_byte_array()[0], c.held, c.confirmed))
        .collect();
    assert_eq!(arriving, [(2, false, false), (7, false, false)]);
    assert_eq!(read.arriving_duffs, 200_000 + 700_000);
    assert_eq!(read.held_duffs, 400_000 + 500_000 + 900_000);
    assert_eq!(read.stays_by, Some(MaxHeldReason::UserLocked));
    assert_eq!(read.other_arriving_duffs, 1_600_000);
    assert_eq!(read.left_duffs, 1_300_000 + 1_400_000);
    assert_eq!(read.held_reason, Some(MaxHeldReason::Denomination));
}

#[test]
fn max_reports_each_held_reason() {
    for reason in [
        MaxHeldReason::UserLocked,
        MaxHeldReason::Dust,
        MaxHeldReason::Masternode,
        MaxHeldReason::Reserved,
        MaxHeldReason::Denomination,
        MaxHeldReason::Unavailable,
    ] {
        let read = CoreCoins {
            coins: vec![bip44(0, 2_000_000)],
            held_reason: Some(reason),
            ..CoreCoins::default()
        };
        assert_eq!(
            core_max::plan(read, 1, None),
            Err(MaxRefusal::CoinsHeld(reason))
        );
    }
}

#[test]
fn coins_of_reports_what_stays_and_what_blocks_max() {
    use crate::coins::{CoinSnapshot, WalletCoin};
    use dashcore::{Address, TxOut};

    // What stays by which reason, and which one blocks Max; and what blocks it
    // where the history was read in part.
    let classify_as = |coin: WalletCoin, path: Option<&str>, masternode: bool, whole: bool| {
        let outpoint = coin.utxo.outpoint;
        let account = std::collections::HashMap::from([(
            outpoint,
            path.map(|path| DerivationPath::from_str(path).unwrap()),
        )]);
        let value = coin.utxo.value();
        let read = core_max::coins_of(
            CoinSnapshot {
                height: 200,
                coins: vec![coin],
                spend_unconfirmed: true,
                excluded: Default::default(),
                in_round: Vec::new(),
                masternode_held: if masternode {
                    std::collections::HashSet::from([outpoint])
                } else {
                    Default::default()
                },
                masternode_operation_held: Default::default(),
            },
            whole,
            &account,
            &Default::default(),
            dashcore::Network::Testnet,
        );
        let stays = read.stays_by.map_or(0, |_| value);
        assert_eq!(read.held_duffs, stays);
        (read.stays_by, read.held_reason)
    };
    let classify = |coin: WalletCoin, path: Option<&str>, masternode: bool| {
        let in_part = classify_as(coin.clone(), path, masternode, false);
        let (stays, blocks) = classify_as(coin, path, masternode, true);
        assert_eq!(in_part.0, None);
        assert!(stays.is_none() || in_part.1 == Some(MaxHeldReason::Unavailable));
        (stays, blocks, in_part.1)
    };
    let unavailable_in_part = Some(MaxHeldReason::Unavailable);
    let stays = |reason| (Some(reason), None, unavailable_in_part);
    let blocks = |reason| (None, Some(reason), Some(reason));
    let coin = || {
        let address = Address::from_str("yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n")
            .unwrap()
            .assume_checked();
        let outpoint = OutPoint::new(Txid::from_byte_array([0x71; 32]), 0);
        WalletCoin {
            utxo: {
                let mut utxo = key_wallet::Utxo::new(
                    outpoint,
                    TxOut {
                        value: 1_000_000,
                        script_pubkey: address.script_pubkey(),
                    },
                    address,
                    100,
                    false,
                );
                utxo.is_confirmed = true;
                utxo
            },
            send_account: true,
            coinjoin_account: false,
            counted_denomination: false,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: true,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    };
    let mut user = coin();
    user.user_locked = true;
    assert_eq!(
        classify(user, Some("m/44'/1'/0'/0/1"), false),
        stays(MaxHeldReason::UserLocked)
    );
    let mut dust = coin();
    dust.user_locked = true;
    dust.dust_locked = true;
    assert_eq!(
        classify(dust, Some("m/44'/1'/0'/0/1"), false),
        (None, None, None),
        "it stays without a word"
    );
    let mut reserved = coin();
    reserved.reserved = true;
    assert_eq!(
        classify(reserved, Some("m/44'/1'/0'/0/1"), false),
        stays(MaxHeldReason::Reserved)
    );
    let mut reserved_and_locked = coin();
    reserved_and_locked.reserved = true;
    reserved_and_locked.user_locked = true;
    assert_eq!(
        classify(reserved_and_locked, Some("m/44'/1'/0'/0/1"), false),
        stays(MaxHeldReason::Reserved)
    );
    let mut unresolved = coin();
    unresolved.unresolved_lock = true;
    assert_eq!(
        classify(unresolved, Some("m/44'/1'/0'/0/1"), false),
        stays(MaxHeldReason::Reserved)
    );
    let mut denomination = coin();
    denomination.counted_denomination = true;
    assert_eq!(
        classify(denomination, Some("m/44'/1'/0'/0/1"), false),
        blocks(MaxHeldReason::Denomination)
    );
    assert_eq!(
        classify(coin(), None, false),
        blocks(MaxHeldReason::Unavailable)
    );
    let mut unavailable = coin();
    unavailable.excluded = Some(crate::ExclusionReason::PendingUnproven);
    assert_eq!(
        classify(unavailable, Some("m/44'/1'/0'/0/1"), false),
        (None, None, unavailable_in_part),
        "it counts nowhere"
    );
    let mut arriving = coin();
    arriving.utxo.is_confirmed = false;
    arriving.counted_denomination = true;
    let read = classify(arriving, Some("m/44'/1'/0'/0/1"), false);
    assert_eq!(read, (None, None, None), "arriving coins do not block Max");
    let mut collateral = coin();
    collateral.user_locked = true;
    assert_eq!(
        classify(collateral, Some("m/44'/1'/0'/0/1"), true),
        stays(MaxHeldReason::Masternode)
    );
    assert_eq!(
        classify(coin(), Some("m/44'/1'/0'/0/1"), true),
        stays(MaxHeldReason::Masternode)
    );
}

#[test]
fn coins_of_priority_chooses_the_highest_priority_reason_for_each_pair() {
    use crate::coins::{CoinSnapshot, WalletCoin};
    use dashcore::{Address, TxOut};

    let base_coin = |n: u8| {
        let address = Address::from_str("yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n")
            .unwrap()
            .assume_checked();
        let outpoint = OutPoint::new(Txid::from_byte_array([n; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(
            outpoint,
            TxOut {
                value: 1_000_000,
                script_pubkey: address.script_pubkey(),
            },
            address,
            100,
            false,
        );
        utxo.is_confirmed = true;
        WalletCoin {
            utxo,
            send_account: true,
            coinjoin_account: false,
            counted_denomination: false,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: true,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    };
    let set_reason = |coin: &mut WalletCoin, reason: MaxHeldReason| match reason {
        MaxHeldReason::UserLocked => coin.user_locked = true,
        MaxHeldReason::Dust => {
            coin.user_locked = true;
            coin.dust_locked = true;
        }
        MaxHeldReason::Masternode => coin.user_locked = true,
        MaxHeldReason::Reserved => coin.reserved = true,
        MaxHeldReason::Denomination => coin.counted_denomination = true,
        MaxHeldReason::Unavailable => {}
    };
    let pairs = [
        (MaxHeldReason::UserLocked, MaxHeldReason::Masternode),
        (MaxHeldReason::UserLocked, MaxHeldReason::Reserved),
        (MaxHeldReason::Masternode, MaxHeldReason::Reserved),
        (MaxHeldReason::Denomination, MaxHeldReason::Unavailable),
    ];
    for (higher, lower) in pairs {
        let mut high = base_coin(0x72);
        let mut low = base_coin(0x73);
        set_reason(&mut high, higher);
        set_reason(&mut low, lower);
        let mut masternode_held = std::collections::HashSet::new();
        if higher == MaxHeldReason::Masternode {
            masternode_held.insert(high.utxo.outpoint);
        }
        if lower == MaxHeldReason::Masternode {
            masternode_held.insert(low.utxo.outpoint);
        }
        let account = std::collections::HashMap::from([
            (
                high.utxo.outpoint,
                Some(DerivationPath::from_str("m/44'/1'/0'/0/1").unwrap()),
            ),
            (
                low.utxo.outpoint,
                (lower != MaxHeldReason::Unavailable)
                    .then(|| DerivationPath::from_str("m/44'/1'/0'/0/2").unwrap()),
            ),
        ]);
        let read = core_max::coins_of(
            CoinSnapshot {
                height: 200,
                coins: vec![high, low],
                spend_unconfirmed: true,
                excluded: Default::default(),
                in_round: Vec::new(),
                masternode_held,
                masternode_operation_held: Default::default(),
            },
            true,
            &account,
            &Default::default(),
            dashcore::Network::Testnet,
        );
        assert_eq!(
            read.stays_by.or(read.held_reason),
            Some(higher),
            "{higher:?} must outrank {lower:?}"
        );
    }
}

#[test]
fn max_does_not_refuse_an_arriving_held_coin() {
    let read = CoreCoins {
        coins: vec![bip44(0, 2_000_000)],
        arriving: vec![DrainCoin {
            held: true,
            held_reason: None,
            confirmed: false,
            ..bip44(1, 2_000_000)
        }],
        arriving_duffs: 2_000_000,
        ..CoreCoins::default()
    };
    assert!(core_max::plan(read, 1, None).is_ok());
}

/// A CoinJoin account 0 coin (regtest) as a mixed Max reads it.
fn mixed_coin(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        outpoint: OutPoint::new(Txid::from_byte_array([0x9d; 32]), i),
        value,
        path: DerivationPath::from_str(&format!("m/9'/1'/4'/0'/0/{i}")).unwrap(),
        fully_mixed: true,
        confirmed: true,
        held: false,
        held_reason: None,
    }
}

/// A Max that includes mixed coins plans them beside the funding
/// accounts' coins: the total and the set are both legs', `mixed_duffs`
/// names the CoinJoin leg, and the fee bounds each leg apart. Without
/// mixed coins in the read the plan is the core plan, one lock's fee.
#[test]
fn mixed_max_plan_names_both_legs() {
    let bound = crate::fees::asset_lock_drain_fee;
    let core = vec![bip44(0, 300_000_000), bip44(1, 50_000_000)];
    let plain = core_max::plan(
        CoreCoins {
            coins: core.clone(),
            left_duffs: 40_000_000,
            ..CoreCoins::default()
        },
        1_000_000,
        None,
    )
    .unwrap();
    assert_eq!(plain.max.mixed_duffs, 0);
    assert_eq!(plain.fee_duffs, bound(2));
    assert_eq!(plain.max.left_duffs, 40_000_000);

    let mut coins = core.clone();
    coins.push(mixed_coin(0, 40_000_000));
    let both = core_max::plan(
        CoreCoins {
            coins: coins.clone(),
            ..CoreCoins::default()
        },
        1_000_000,
        None,
    )
    .unwrap();
    assert_eq!(both.total_duffs, 390_000_000);
    assert_eq!(both.fee_duffs, bound(2) + bound(1));
    assert_eq!(both.duffs, 390_000_000 - bound(2) - bound(1));
    assert_eq!(both.max.mixed_duffs, 40_000_000);
    assert_eq!(both.max.inputs, 3);
    assert_eq!(both.max.coin_set, core_max::coin_set(&coins));
    assert_eq!(both.max.left_duffs, 0);
}

/// The lock's input cap is the core leg's: a mixed leg of many
/// denominations to Shielded goes as a move of mixed coins, which combines its
/// own first. A core leg past the cap still refuses, however few mixed coins ride
/// along.
#[test]
fn mixed_max_plan_caps_only_the_core_leg() {
    let bound = crate::fees::asset_lock_drain_fee;
    let cap = crate::platform::shielded_pool::MAX_LOCK_INPUTS;
    let many: Vec<DrainCoin> = (0..cap as u32 + 10)
        .map(|i| mixed_coin(i, 1_000_000))
        .collect();
    let plan = core_max::plan(
        CoreCoins {
            coins: [vec![bip44(0, 300_000_000)], many].concat(),
            ..CoreCoins::default()
        },
        1_000_000,
        None,
    )
    .unwrap();
    assert_eq!(plan.max.inputs as usize, cap + 11);
    let combined = 100 * dw_coinjoin::recovery::sweep_size(cap + 10) as u64;
    assert_eq!(plan.fee_duffs, bound(1) + combined + bound(1));

    let core: Vec<DrainCoin> = (0..cap as u32 + 1).map(|i| bip44(i, 1_000_000)).collect();
    let refused = core_max::plan(
        CoreCoins {
            coins: [core, vec![mixed_coin(0, 1_000_000)]].concat(),
            ..CoreCoins::default()
        },
        1_000_000,
        None,
    );
    assert!(
        matches!(
            refused,
            Err(core_max::MaxRefusal::TooManyInputs { inputs, .. }) if inputs as usize == cap + 1
        ),
        "{refused:?}"
    );
}

/// A Max to Shielded promises what its steps bring: the mixed coins combined
/// where they are more than one lock takes, then the move of what that left, each
/// as it is planned when its turn comes, and the core coins' own lock.
#[test]
fn a_mixed_max_to_shielded_is_what_its_steps_bring() {
    let cap = crate::platform::shielded_pool::MAX_LOCK_INPUTS;
    let drained = |values: &[u64]| {
        let coins: Vec<DrainCoin> = (0..)
            .zip(values)
            .map(|(i, value)| mixed_coin(i, *value))
            .collect();
        (crate::platform::shield_drain::plan_of_max(&coins, 0).unwrap()).duffs
    };
    for count in [1, 50, 51, 101, 120, 500, 501, 1_203] {
        for value in [100_001, 1_000_010] {
            let mixed = vec![value; count];
            let rounds = dw_coinjoin::recovery::plan_consolidation(
                &mixed,
                crate::coinjoin::FEE_PER_KB,
                dw_coinjoin::recovery::SWEEP_MAX_INPUTS,
            );
            let combined: Vec<u64> = rounds.iter().map(|c| c.amount).collect();
            let arrives = match count <= cap {
                true => drained(&mixed),
                false => drained(&combined),
            };
            for core in [None, Some(300_000_000)] {
                let coins = (core.iter().map(|value| bip44(0, *value)))
                    .chain((0..).zip(&mixed).map(|(i, value)| mixed_coin(i, *value)))
                    .collect();
                let read = CoreCoins {
                    coins,
                    ..CoreCoins::default()
                };
                let plan = core_max::plan(read, 1, None).unwrap();
                let own = core.map_or(0, |v| v - crate::fees::asset_lock_drain_fee(1));
                assert_eq!(plan.duffs, arrives + own, "{count} coins of {value}");
            }
        }
    }
}

/// A Max to Platform of `core` coins and `mixed` ones, swept first.
fn swept_plan(core: &[u64], mixed: &[u64], floor: u64) -> Result<MaxPlan, MaxRefusal> {
    let core = (0..).zip(core).map(|(i, value)| bip44(i, *value));
    let mixed = (0..).zip(mixed).map(|(i, value)| mixed_coin(i, *value));
    core_max::plan(
        CoreCoins {
            coins: core.chain(mixed).collect(),
            swept: true,
            ..CoreCoins::default()
        },
        floor,
        None,
    )
}

/// What the two steps of such a Max lock in the end: the sweep's outputs beside
/// the core coins, in the Max the user presses next.
fn in_two_steps(core: &[u64], mixed: &[u64]) -> u64 {
    let chunks = dw_coinjoin::recovery::plan_sweep(mixed, crate::coinjoin::FEE_PER_KB);
    let arrived = chunks.iter().map(|c| c.amount);
    let coins: Vec<u64> = (core.iter().copied().chain(arrived))
        .filter(|v| *v > crate::fees::LOCK_INPUT_FEE)
        .collect();
    swept_plan(&coins, &[], 1).unwrap().duffs
}

/// A Max to Platform sends its mixed coins to the Dash wallet, 500 in a
/// transaction, and locks what arrives beside the other coins: the quote is
/// those fees, not a lock of every 50 mixed coins.
#[test]
fn a_swept_max_pays_the_sweep_and_one_lock() {
    let lock = crate::fees::asset_lock_drain_fee;
    let sweep = |n: usize| 100 * dw_coinjoin::recovery::sweep_size(n) as u64;
    for (core, mixed, outputs) in [(1, 50, 1), (1, 120, 1), (2, 501, 2), (0, 60, 1)] {
        let (core, mixed) = (vec![300_000_000; core], vec![1_000_010; mixed]);
        let plan = swept_plan(&core, &mixed, 1_000_000).unwrap();
        let chunks = [mixed.len().min(500), mixed.len().saturating_sub(500)];
        let swept: u64 = (chunks.iter().filter(|n| **n > 0)).map(|n| sweep(*n)).sum();
        assert_eq!(plan.fee_duffs, swept + lock(core.len() + outputs));
        assert_eq!(plan.duffs, in_two_steps(&core, &mixed));
        assert_eq!(plan.max.inputs as usize, core.len() + mixed.len());
        assert_eq!(plan.max.mixed_duffs, 1_000_010 * mixed.len() as u64);
    }
    // A lock takes 50: 49 core coins leave room for one output, not for two.
    assert!(swept_plan(&[2_000_000; 49], &[1_000_010; 500], 1).is_ok());
    assert_eq!(
        swept_plan(&[2_000_000; 49], &[1_000_010; 501], 1),
        Err(MaxRefusal::TooManyInputs {
            inputs: 51,
            max: 50
        })
    );
}

/// Coins whose sweep and lock leave just the least Platform takes are enough.
#[test]
fn a_swept_max_reaches_the_floor() {
    let (core, mixed) = (vec![40_000], vec![20_000; 50]);
    let most = in_two_steps(&core, &mixed);
    assert_eq!(swept_plan(&core, &mixed, most).unwrap().duffs, most);
    let short = swept_plan(&core, &mixed, most + 1).unwrap_err();
    assert!(
        matches!(short, MaxRefusal::BelowMinimum { max, .. } if max.duffs == most),
        "{short:?}"
    );
}

/// Mixed coins whose sweep brings no more than it costs a lock stay where they
/// are.
#[test]
fn a_swept_max_leaves_mixed_coins_that_bring_nothing() {
    let alone = swept_plan(&[1_000_000], &[10_000], 1).unwrap();
    assert_eq!((alone.max.mixed_duffs, alone.max.inputs), (0, 1));
    assert_eq!(alone.max.left_duffs, 10_000);
    assert_eq!(alone, {
        let mut core = swept_plan(&[1_000_000], &[], 1).unwrap();
        core.max.left_duffs = 10_000;
        core
    });
}

/// What the lock doesn't take is left, not paid as a fee: a coin no sweep moves,
/// and a sweep's output that a lock would pay as much for as it holds.
#[test]
fn a_swept_max_counts_what_the_lock_leaves() {
    let plan = |small: u64| {
        let mixed = [vec![1_000_010; 500], vec![small]].concat();
        let plan = swept_plan(&[1_000_000], &mixed, 1).unwrap();
        assert_eq!(plan.duffs, in_two_steps(&[1_000_000], &mixed), "{small}");
        assert_eq!(plan.total_duffs, plan.duffs + plan.fee_duffs, "{small}");
        let max = plan.max;
        (max.left_duffs, max.mixed_duffs, max.inputs, plan.fee_duffs)
    };
    let (rest, all) = (500 * 1_000_010, 501);
    let (left, mixed, inputs, fee) = plan(14_800);
    assert_eq!((left, mixed, inputs), (14_800, rest, all));
    // Nothing of 30,000 duffs would arrive that is worth a spend.
    assert_eq!(plan(30_000), (30_000, rest, all, fee));
    // 14,850 of 34,050 arrive, and stay in the Dash wallet.
    assert_eq!(plan(34_050), (14_850, rest + 19_200, all + 1, fee + 19_200));
    // One that the lock takes too.
    let more = crate::fees::LOCK_INPUT_FEE;
    let paid = fee + 19_200 + more;
    assert_eq!(plan(34_101), (0, rest + 34_101, all + 1, paid));
}

/// Whatever the coins, the two steps lock what the quote says, and what neither
/// locks nor pays is left.
#[test]
fn a_swept_max_says_what_its_two_steps_lock() {
    let mut seed = 11u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    for _ in 0..300 {
        let n = (next(40), 1 + next(1_200));
        let core: Vec<u64> = (0..n.0).map(|_| 14_901 + next(1_000_000)).collect();
        let most = 10u64.pow(4 + next(4) as u32);
        let mixed: Vec<u64> = (0..n.1).map(|_| 1 + next(most)).collect();
        let Ok(plan) = swept_plan(&core, &mixed, 1) else {
            continue;
        };
        let case = format!("{core:?} {mixed:?}");
        assert_eq!(plan.duffs, in_two_steps(&core, &mixed), "{case}");
        let all = core.iter().chain(&mixed).sum::<u64>();
        let counted = plan.duffs + plan.fee_duffs + plan.max.left_duffs;
        assert_eq!(counted, all, "{case}");
    }
}

/// The read with mixed coins included takes CoinJoin account 0's coins a
/// move of mixed coins takes: confirmed, free, above `SWEEP_MIN_COIN`, on
/// a CoinJoin path. They join the plan marked mixed and are no longer
/// left; a locked, unconfirmed or dust CoinJoin coin stays behind, never
/// held, so it refuses nothing. Without the mixed read every CoinJoin coin stays
/// left, as before.
#[test]
fn mixed_read_takes_the_coins_a_mixed_move_takes() {
    use crate::coins::{CoinSnapshot, WalletCoin};
    use dashcore::{Address, TxOut};
    let coin = |n: u8, value: u64, send_account: bool| {
        let address = Address::from_str("yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n")
            .unwrap()
            .assume_checked();
        let txout = TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        };
        let outpoint = OutPoint::new(Txid::from_byte_array([n; 32]), 0);
        let mut utxo = key_wallet::Utxo::new(outpoint, txout, address, 100, false);
        utxo.is_confirmed = true;
        WalletCoin {
            utxo,
            send_account,
            coinjoin_account: !send_account,
            counted_denomination: false,
            is_change: false,
            block_time: None,
            chain_locked: false,
            foreign_incoming: true,
            own_unconfirmed: false,
            user_locked: false,
            dust_locked: false,
            reserved: false,
            mixing_held: false,
            coinjoin_handoff: None,
            lock_input: false,
            unresolved_lock: false,
            awaiting_history: false,
            excluded: None,
        }
    };
    let snapshot = || {
        let locked = WalletCoin {
            user_locked: true,
            ..coin(14, 140_000, false)
        };
        let mut instant = coin(15, 150_000, false);
        instant.utxo.is_confirmed = false;
        instant.utxo.is_instantlocked = true;
        CoinSnapshot {
            height: 200,
            coins: vec![
                coin(1, 1_000_000, true),
                coin(13, 130_000, false),
                locked,
                instant,
                coin(16, crate::coinjoin::SWEEP_MIN_COIN, false),
                coin(17, crate::fees::LOCK_INPUT_FEE, false),
            ],
            spend_unconfirmed: true,
            excluded: Default::default(),
            in_round: Vec::new(),
            masternode_held: Default::default(),
            masternode_operation_held: Default::default(),
        }
    };
    let at = |n: u8, p: &str| {
        (
            OutPoint::new(Txid::from_byte_array([n; 32]), 0),
            Some(DerivationPath::from_str(p).unwrap()),
        )
    };
    let account = [at(1, "m/44'/1'/0'/0/1")].into_iter().collect();
    let mixed = (13..=17)
        .map(|n| at(n, &format!("m/9'/1'/4'/0'/0/{n}")))
        .collect();

    let without = core_max::coins_of(
        snapshot(),
        true,
        &account,
        &Default::default(),
        dashcore::Network::Testnet,
    );
    assert_eq!(without.coins.len(), 1);
    assert!(without.coins.iter().all(|c| !c.fully_mixed));

    let with = core_max::coins_of(
        snapshot(),
        true,
        &account,
        &mixed,
        dashcore::Network::Testnet,
    );
    let taken: Vec<(u64, bool, bool)> = (with.coins.iter())
        .map(|c| (c.value, c.fully_mixed, c.held))
        .collect();
    let small = crate::fees::LOCK_INPUT_FEE;
    assert_eq!(
        taken,
        [
            (1_000_000, false, false),
            (130_000, true, false),
            (small, true, false)
        ]
    );
    assert_eq!(with.left_duffs, without.left_duffs - 130_000 - small);
    assert!(core_max::plan(with, 10_000, None).is_ok());
}

/// A mixed Shield Max, as the switch asks: `include_mixed` reads the coins
/// "Move mixed coins" drains to Shielded.
fn mixed_quote_of(fx: &Fixture, lib: &Arc<FakeShielded>) -> Result<ShieldQuote, ShieldedError> {
    let wallet = fx.wallet;
    run(fx, lib, move |s, lib| async move {
        pool::shield_max_quote(&s, wallet, &*lib, true).await
    })
}

/// A CoinJoin account 0 coin as the drain reads it: not mixed to the end.
fn drained(i: u32, value: u64) -> DrainCoin {
    DrainCoin {
        fully_mixed: false,
        ..mixed_coin(i, value)
    }
}

/// With mixed coins included, a Shield Max's mixed leg is the drain's
/// coins: in the total, out of what stays behind, and its own shield, so
/// two pool fees. Without them the drain's coins count nowhere.
#[test]
fn mixed_shield_max_takes_the_drain_and_pays_a_pool_fee_per_shield() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    *lib.drain.lock().unwrap() = vec![drained(0, 4_000_000), drained(1, 3_000_000)];
    let core = quote_of(&fx, &lib).unwrap();
    assert_eq!(core.total_duffs, sum(&account().coins));
    assert_eq!(core.pool_fee_credits, pool_fee());
    assert_eq!(core.max.unwrap().mixed_duffs, 0);

    let both = mixed_quote_of(&fx, &lib).unwrap();
    let max = both.max.unwrap();
    assert_eq!(both.total_duffs, sum(&account().coins) + 7_000_000);
    assert_eq!((max.mixed_duffs, max.inputs), (7_000_000, 5));
    assert_eq!(max.left_duffs, 0);
    assert_eq!(both.pool_fee_credits, 2 * pool_fee());
    assert_eq!(both.credits, both.duffs * CREDITS_PER_DUFF - 2 * pool_fee());

    *lib.core.lock().unwrap() = CoreCoins::default();
    let alone = mixed_quote_of(&fx, &lib).unwrap();
    assert_eq!(alone.pool_fee_credits, pool_fee(), "the mixed shield only");
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

/// The mixed leg is refused as the drain refuses it: a held or an
/// unconfirmed CoinJoin coin. Too many coins is no
/// refusal: "Move mixed coins" combines them first.
#[test]
fn mixed_shield_max_is_refused_as_the_drain_is() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let held = DrainCoin {
        held: true,
        held_reason: None,
        ..drained(1, 3_000_000)
    };
    let unconfirmed = DrainCoin {
        confirmed: false,
        ..drained(1, 3_000_000)
    };
    let cases = [
        (vec![drained(0, 4_000_000), held], "shielded.coins_locked"),
        (
            vec![drained(0, 4_000_000), unconfirmed],
            "shielded.coins_unconfirmed",
        ),
    ];
    for (drain, refused) in cases {
        *lib.drain.lock().unwrap() = drain;
        let got = mixed_quote_of(&fx, &lib).unwrap_err();
        assert_eq!(got.code(), refused, "{got:?}");
        assert!(
            quote_of(&fx, &lib).is_ok(),
            "off, the drain refuses nothing"
        );
    }
    *lib.drain.lock().unwrap() = (0..60).map(|i| drained(i, 1_000_000)).collect();
    let many = mixed_quote_of(&fx, &lib).unwrap();
    assert_eq!(many.max.unwrap().mixed_duffs, 60_000_000);
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

/// Coins that could not pay for their own move to Shielded, all rounds of combining
/// counted, stay in CoinJoin, and the rest is quoted as if they weren't there. Alone
/// they are refused before the first of those rounds.
#[test]
fn a_mixed_leg_that_pays_for_no_lock_stays() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let without = quote_of(&fx, &lib).unwrap();
    let least = crate::platform::shield_drain::drain_floor(pool_fee());
    let pays = |value: u64, n: usize| core_max::mixed_move_brings(&vec![value; n], least).is_some();
    for n in [1, 50, 51, 500, 501] {
        let enough = (14_901..1_000_000).find(|v| pays(*v, n)).unwrap();
        for (value, goes) in [(enough - 1, false), (enough, true)] {
            let case = format!("{n} coins of {value}");
            let coins: Vec<DrainCoin> = (0..n as u32).map(|i| drained(i, value)).collect();
            *lib.drain.lock().unwrap() = coins;
            let both = mixed_quote_of(&fx, &lib).unwrap();
            let sum = n as u64 * value;
            let (max, plain) = (both.max.unwrap(), without.max.unwrap());
            assert_eq!(max.mixed_duffs, if goes { sum } else { 0 }, "{case}");
            if !goes {
                assert_eq!(
                    (both.duffs, both.fee_duffs),
                    (without.duffs, without.fee_duffs)
                );
                assert_eq!(both.pool_fee_credits, pool_fee(), "{case}");
                assert_eq!(max.left_duffs, plain.left_duffs, "{case}");
            }
            *lib.core.lock().unwrap() = CoreCoins::default();
            let alone = mixed_quote_of(&fx, &lib);
            let code = alone.as_ref().err().map(ShieldedError::code);
            assert_eq!(code, (!goes).then_some("shielded.below_minimum"), "{case}");
            *lib.core.lock().unwrap() = account();
        }
    }
}

/// A Dash leg too small for a move of its own is not promised with the mixed one.
#[test]
fn a_dash_leg_that_pays_for_no_lock_stays() {
    let coins = vec![bip44(0, 30_000), mixed_coin(0, 40_000_000)];
    let read = CoreCoins {
        coins,
        ..CoreCoins::default()
    };
    let plan = core_max::plan(read, 10_000, None).unwrap();
    assert_eq!(
        plan.duffs,
        40_000_000 - crate::fees::asset_lock_drain_fee(1)
    );
    assert_eq!(
        (plan.max.mixed_duffs, plan.max.left_duffs),
        (40_000_000, 30_000)
    );
    assert_eq!(plan.max.inputs, 1);
}

/// Whatever a round of combining is paid for, the last lock can follow, and brings
/// what was said.
#[test]
fn whatever_is_combined_its_last_lock_can_follow() {
    let least = crate::platform::shield_drain::drain_floor(pool_fee());
    let mut seed = 3u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let mut met = [0; 2];
    for _ in 0..3_000 {
        let more = [10, 1_000][next(2) as usize];
        let n = 51 + next(more);
        let most = [500, 1_500, 20_000][next(3) as usize];
        let mut coins: Vec<u64> = (0..n).map(|_| 14_700 + next(most)).collect();
        let said = core_max::mixed_move_brings(&coins, least);
        met[usize::from(said.is_some())] += 1;
        let Some(said) = said else { continue };
        loop {
            coins.retain(|v| *v > crate::fees::LOCK_INPUT_FEE);
            let planned: Vec<DrainCoin> = (0..).zip(&coins).map(|(i, v)| drained(i, *v)).collect();
            match crate::platform::shield_drain::plan_of(&planned, pool_fee()) {
                Ok(quote) => break assert_eq!(quote.duffs, said, "{coins:?}"),
                Err(ShieldedError::TooManyInputs { .. }) => {}
                Err(refused) => panic!("{refused:?} {coins:?}"),
            }
            let round = dw_coinjoin::recovery::plan_consolidation(
                &coins,
                crate::coinjoin::FEE_PER_KB,
                dw_coinjoin::recovery::SWEEP_MAX_INPUTS,
            );
            coins = round.iter().map(|c| c.amount).collect();
        }
    }
    assert!(met.iter().all(|n| *n > 100), "both are met: {met:?}");
}

/// The sweep of a Max to Platform is paid for only where its lock can follow.
#[test]
fn whatever_a_swept_max_sweeps_its_lock_can_follow() {
    let mut seed = 7u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let mut met = [0; 2];
    for _ in 0..3_000 {
        let core: Vec<u64> = (0..next(3)).map(|_| 14_901 + next(40_000)).collect();
        let most = [1_500, 20_000][next(2) as usize];
        let mixed: Vec<u64> = (0..1 + next(120)).map(|_| 14_700 + next(most)).collect();
        let floor = 1 + next(60_000);
        let plan = swept_plan(&core, &mixed, floor);
        met[usize::from(plan.is_ok())] += 1;
        let Ok(plan) = plan else { continue };
        assert!(plan.duffs >= floor);
        assert_eq!(
            plan.duffs,
            in_two_steps(&core, &mixed),
            "{core:?} {mixed:?}"
        );
    }
    assert!(met.iter().all(|n| *n > 100), "both are met: {met:?}");
}

#[test]
fn mixed_shield_max_preserves_a_reserved_hold_reason() {
    let fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    *lib.drain.lock().unwrap() = vec![
        drained(0, 4_000_000),
        DrainCoin {
            held: true,
            held_reason: Some(MaxHeldReason::Reserved),
            ..drained(1, 3_000_000)
        },
    ];

    assert_eq!(
        mixed_quote_of(&fx, &lib).unwrap_err(),
        ShieldedError::MaxHeld {
            reason: MaxHeldReason::Reserved
        }
    );
    drop(fx.s.coinjoin.claim_sweep(fx.wallet).unwrap());
}

/// While an earlier move to Shielded may have been sent, Max says so at the
/// quote, as an amount does, though it moves other coins. Once it is known
/// that it was not sent, Max runs again. A payment that only holds coins
/// doesn't stop it.
#[test]
fn core_max_quote_names_a_shield_of_unknown_outcome() {
    use crate::platform::platform_fund_tests::{reopen, unsent};
    let mut fx = Fixture::new(0);
    let lib = maxer(&fx, account());
    let payment = crate::send::SpendOwner::Tx(Txid::from_byte_array([0x99; 32]));
    let coin = OutPoint::new(Txid::from_byte_array([0x98; 32]), 0);
    fx.s.spends.reserve(fx.wallet, payment, [coin]);
    quote_of(&fx, &lib).unwrap();

    *lib.fund_end.lock().unwrap() = Some(FundEnd::BelowFloor);
    let refused = shield_with(&fx, &lib).unwrap_err();
    assert_eq!(refused.code(), "platform.broadcast_unknown");
    drop(lib);
    reopen(&mut fx);
    let now = crate::events::unix_now();
    (fx.s.leases).set_release_at(fx.wallet, &pool::shield_step(0), now - 2 * unsent::DAY);
    let lib = maxer(&fx, account());
    assert_eq!(quote_of(&fx, &lib).unwrap_err(), refused);
    let typed = pool::shield_quote(&fx.s, fx.wallet, &*lib, 1_000_000);
    assert_eq!(fx.engine.block_on(typed).unwrap_err(), refused);

    unsent::synced_to(&fx, now);
    unsent::settle(&fx);
    quote_of(&fx, &lib).unwrap();
}
