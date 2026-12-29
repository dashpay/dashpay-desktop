//! An ordinary payment spends CoinJoin denominations as Dash Core's does:
//! after every other coin (`KnapsackSolver`'s `tryDenom`), the fully mixed
//! ones last. A denomination of the CoinJoin account is ordinary money
//! while no mixing session of the wallet runs; one on a BIP44 address
//! always is (this wallet never mixes those). A coin a session, a payment
//! or the user holds, and a collateral, are never spent. A payment spending
//! a CoinJoin-account coin is assembled by the engine, its change to a
//! fresh BIP44 internal address. Against a real session and vault.

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::OutPoint;
use dw_vault::{Credential, GrantPurpose, is_bip44_path};

use crate::EngineError;
use crate::platform::lease::session_tests::{Fixture, fixture};
use crate::send::{CoinSource, FeeMode, SendFailure, SpendOwner};

const COIN: u64 = 100_000_000;
/// The 1.00001 DASH denomination.
const DENOM: u64 = dw_coinjoin::denoms::DENOMINATIONS[1];
/// A coin no denomination.
const PLAIN: u64 = 50_000_000;

fn max(f: &Fixture) -> u64 {
    f.engine
        .block_on(
            f.session
                .max_spendable(f.wallet, CoinSource::Any, FeeMode::PerKb(1000)),
        )
        .unwrap()
}

/// The inputs of a payment of `amount` prepared automatically, and its
/// change output's address, or the refusal. The reservation is dropped
/// again.
fn prepared(f: &Fixture, amount: u64) -> Result<(BTreeSet<OutPoint>, Option<String>), EngineError> {
    let draft = f.draft(amount);
    let grant = f.grant(
        GrantPurpose::Spend {
            max_duffs: amount + COIN,
        },
        Credential::None,
    );
    let p = f.engine.block_on(draft.prepare(grant))?;
    let s = p.summary();
    let inputs = s.inputs.iter().map(|i| i.outpoint).collect();
    let change = (s.outputs.iter())
        .find(|o| o.is_change)
        .and_then(|o| o.address.clone());
    Ok((inputs, change))
}

fn is_balance_refusal<T: std::fmt::Debug>(r: &Result<T, EngineError>) -> bool {
    matches!(
        r,
        Err(EngineError::Send(
            SendFailure::AmountExceedsBalance { .. }
                | SendFailure::AmountWithFeeExceedsBalance { .. }
        ))
    )
}

fn bip44(f: &Fixture, address: &str) -> bool {
    let session = Arc::clone(&f.session);
    let (id, address) = (f.wallet, address.to_owned());
    f.engine
        .block_on(session.on_runtime({
            let session = Arc::clone(&session);
            async move {
                let wallet = session.wallet(&id).await?;
                let state = wallet.state().await;
                let address = address
                    .parse::<dashcore::Address<dashcore::address::NetworkUnchecked>>()
                    .unwrap()
                    .assume_checked();
                let path = (state.core_wallet.all_managed_accounts().into_iter())
                    .find_map(|a| a.get_address_info(&address))
                    .expect("an address of the wallet")
                    .path;
                Ok(is_bip44_path(&path, dashcore::Network::Regtest))
            }
        }))
        .unwrap()
}

/// The device review's case: mixing stopped, the denominations it made
/// sit on the CoinJoin account. Max and Available count them; a payment
/// the other coins cover leaves them alone; a larger one spends them, its
/// change to the wallet's BIP44 account.
#[test]
fn an_ordinary_payment_spends_coinjoin_denominations_when_no_session_runs() {
    let f = fixture(false);
    let plain = f.credit(1, PLAIN);
    let d1 = f.credit_coinjoin(2, DENOM);
    let d2 = f.credit_coinjoin(3, DENOM);
    assert_eq!(max(&f), PLAIN + 2 * DENOM);

    let (small, _) = prepared(&f, COIN / 4).unwrap();
    assert_eq!(small, BTreeSet::from([plain]), "the other coins first");

    let (large, change) = prepared(&f, COIN + COIN / 5).unwrap();
    assert!(large.contains(&d1) || large.contains(&d2), "{large:?}");
    assert!(
        large.is_subset(&BTreeSet::from([plain, d1, d2])),
        "{large:?}"
    );
    let change = change.expect("with change");
    assert!(bip44(&f, &change), "change to BIP44: {change}");
}

/// While a session of the wallet runs, the CoinJoin account's
/// denominations are the mixer's: an ordinary payment neither counts nor
/// spends them. Stopped, they are ordinary money again.
#[test]
fn while_mixing_runs_coinjoin_denominations_stay_with_the_mixer() {
    let f = fixture(false);
    f.credit(1, PLAIN);
    f.credit_coinjoin(2, DENOM);
    f.session.coinjoin.set_mixing_for_test(f.wallet, true);
    assert_eq!(max(&f), PLAIN);
    let refused = prepared(&f, COIN);
    assert!(is_balance_refusal(&refused), "{refused:?}");

    f.session.coinjoin.set_mixing_for_test(f.wallet, false);
    assert_eq!(max(&f), PLAIN + DENOM);
    assert!(prepared(&f, COIN).is_ok());
}

/// A denomination on a BIP44 address (made by Dash Core, which mixes there)
/// is ordinary money whatever the mixer does: this wallet never mixes it.
#[test]
fn a_bip44_denomination_is_ordinary_money_even_while_mixing() {
    let f = fixture(false);
    let d = f.credit(4, DENOM);
    f.session.coinjoin.set_mixing_for_test(f.wallet, true);
    assert_eq!(max(&f), DENOM);
    let (inputs, _) = prepared(&f, COIN / 2).unwrap();
    assert_eq!(inputs, BTreeSet::from([d]));
}

/// No hold gives way: a coin a session claimed, one a pending payment
/// reserves, one the user locked, and a collateral are never counted or
/// spent by an ordinary payment.
#[test]
fn a_held_denomination_or_a_collateral_is_never_spent() {
    let f = fixture(false);
    let claimed = f.credit_coinjoin(2, DENOM);
    let paying = f.credit_coinjoin(3, DENOM);
    let locked = f.credit_coinjoin(4, DENOM);
    f.credit_coinjoin(5, dw_coinjoin::denoms::COLLATERAL_AMOUNT);
    let free = f.credit_coinjoin(6, DENOM);
    assert_eq!(max(&f), 4 * DENOM, "the collateral is never counted");

    let s = &f.session;
    s.spends.reserve(f.wallet, SpendOwner::Mixing(7), [claimed]);
    s.spends.reserve(
        f.wallet,
        SpendOwner::Tx(dashcore::Txid::from_byte_array([9; 32])),
        [paying],
    );
    f.engine
        .block_on(s.lock_outpoints(f.wallet, vec![locked]))
        .unwrap();
    assert_eq!(max(&f), DENOM);
    let (inputs, _) = prepared(&f, COIN / 2).unwrap();
    assert_eq!(inputs, BTreeSet::from([free]));
    let refused = prepared(&f, COIN + COIN / 2);
    assert!(is_balance_refusal(&refused), "{refused:?}");
}

/// Keeps what it is handed and accepts it.
#[derive(Default)]
struct Wire(std::sync::Mutex<Vec<dashcore::Transaction>>);

impl crate::send::TestBroadcaster for Wire {
    fn before_entry(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &dashcore::Transaction,
        _first: bool,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<dashcore::Txid, platform_wallet::PlatformWalletError>,
                > + Send,
        >,
    > {
        self.0.lock().unwrap().push(tx.clone());
        let txid = tx.txid();
        Box::pin(async move { Ok(txid) })
    }
}

/// The payment the engine assembles from a CoinJoin-account coin is the
/// one it planned and the user confirmed: every planned input, the
/// recipient's amount, the change to BIP44, and exactly the planned fee.
/// It goes out through the ordinary broadcast.
#[test]
fn a_payment_from_a_coinjoin_denomination_is_built_as_planned_and_sent() {
    let f = fixture(false);
    let d = f.credit_coinjoin(2, DENOM);
    let amount = COIN / 3;
    let draft = f.draft(amount);
    let wire = Arc::new(Wire::default());
    *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&wire) as _);
    let estimate = f.engine.block_on(draft.estimate()).unwrap();
    let grant = f.grant(
        GrantPurpose::Spend {
            max_duffs: amount + COIN,
        },
        Credential::None,
    );
    let prepared = f.engine.block_on(draft.prepare(grant)).unwrap();
    let s = prepared.summary().clone();
    assert_eq!(s.fee, estimate.fee);
    f.engine.block_on(draft.broadcast(prepared)).unwrap();

    let sent = wire.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let tx = &sent[0];
    assert_eq!(tx.txid().to_string(), s.txid);
    let spent: BTreeSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, BTreeSet::from([d]));
    let out: u64 = tx.output.iter().map(|o| o.value).sum();
    assert_eq!(DENOM - out, s.fee, "the planned fee, no more");
    assert!(
        tx.output.iter().any(|o| o.value == amount),
        "the recipient's amount"
    );
    let change = (s.outputs.iter()).find(|o| o.is_change).expect("change");
    assert_eq!(change.amount, DENOM - amount - s.fee);
    assert!(bip44(&f, change.address.as_deref().unwrap()));
}

/// A swap deposit pays its change and the provider's refund to its first
/// input's address: it never takes a CoinJoin-account coin, even while no
/// session runs.
#[test]
fn a_swap_deposit_never_takes_a_coinjoin_account_coin() {
    let f = fixture(false);
    f.credit_coinjoin(2, DENOM);
    let draft = f.draft(COIN / 3);
    draft
        .set_swap_memo(Some(b"=:ETH.ETH:0x0".to_vec()))
        .unwrap();
    let refused = f.engine.block_on(draft.estimate());
    assert!(is_balance_refusal(&refused), "{refused:?}");
    f.credit(1, PLAIN);
    let draft = f.draft(COIN / 3);
    draft
        .set_swap_memo(Some(b"=:ETH.ETH:0x0".to_vec()))
        .unwrap();
    assert!(f.engine.block_on(draft.estimate()).is_ok());
}
