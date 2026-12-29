//! #1503: a payment with an InstantSend lock is spendable as soon as the lock
//! arrives, before any block holds it, on every path that spends or counts the
//! wallet's coins: a send without coin control (Max), coin control, the coin
//! list's asset-lock figure that Transfer and top-ups show, and the coins an
//! asset-lock funding (shield, top-up, Add to Platform) and the Core Max read.
//! A payment from someone else with no lock stays out of all of them but coin
//! control.

use dashcore::{InstantLock, OutPoint, Transaction, TxIn, TxOut, Txid};

use super::{
    PAID, balances, deliver, engine_wallet, instant_lock, mempool, mined, payment, receive_address,
};
use crate::coins::CoinFilter;
use crate::session::NetworkSession;
use crate::{CoinSource, Engine, FeeMode, WalletId};

#[derive(Debug, PartialEq, Eq)]
struct Paths {
    listed: bool,
    listed_locked: bool,
    coin_control: bool,
    asset_lock_figure: u64,
    asset_lock_coins: u64,
    core_max_final: u64,
    max_any: u64,
    confirmed: u64,
}

fn paths(
    engine: &Engine,
    session: &std::sync::Arc<NetworkSession>,
    id: WalletId,
    coin: OutPoint,
) -> Paths {
    let rows = engine
        .block_on(session.utxos(
            id,
            CoinFilter {
                include_locked: true,
                ..Default::default()
            },
        ))
        .unwrap();
    let row = rows.iter().find(|r| r.outpoint == coin);
    let max_any = engine
        .block_on(session.max_spendable(id, CoinSource::Any, FeeMode::PerKb(1000)))
        .unwrap();
    let fence = engine.block_on(session.coin_fence(id)).unwrap();
    let snapshot = engine.block_on(session.fenced_coins(&fence)).unwrap();
    let asset_lock_coins = (snapshot.coins.iter())
        .filter(|c| c.utxo.outpoint == coin && c.asset_lock_selectable(snapshot.height))
        .map(|c| c.utxo.value())
        .sum();
    let core = engine
        .block_on(crate::platform::core_max::read(session, &fence, false))
        .unwrap();
    drop(fence);
    Paths {
        listed: row.is_some(),
        listed_locked: row.is_some_and(|r| r.instant_locked),
        coin_control: row.is_some_and(|r| r.spendable),
        asset_lock_figure: (rows.iter())
            .filter(|r| r.outpoint == coin && r.asset_lock_spendable)
            .map(|r| r.amount)
            .sum(),
        asset_lock_coins,
        core_max_final: (core.coins.iter())
            .filter(|c| c.outpoint == coin && c.confirmed && !c.held)
            .map(|c| c.value)
            .sum(),
        max_any,
        confirmed: balances(session, id).confirmed,
    }
}

fn spendable(amount: u64) -> Paths {
    Paths {
        listed: true,
        listed_locked: true,
        coin_control: true,
        asset_lock_figure: amount,
        asset_lock_coins: amount,
        core_max_final: amount,
        max_any: amount,
        confirmed: amount,
    }
}

/// The scan reaches the wallet's birth and a block past it, so the wallet
/// is synced, as it is when a payment arrives in the app.
fn synced(engine: &Engine, session: &NetworkSession, id: WalletId) {
    let unrelated = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([7; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: PAID,
            script_pubkey: super::elsewhere(),
        }],
        special_transaction_payload: None,
    };
    mined(engine, session, id, super::BIRTH + 10, vec![unrelated]);
}

fn instant_locked_receive(
    engine: &Engine,
    session: &std::sync::Arc<NetworkSession>,
    id: WalletId,
) -> Transaction {
    let tx = payment(&receive_address(engine, session, id));
    mempool(engine, session, id, &tx);
    instant_lock(engine, session, id, &tx);
    tx
}

#[test]
fn an_instant_locked_receive_is_spendable_on_every_path_before_it_is_mined() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    let tx = instant_locked_receive(&engine, &session, id);
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(tx.txid(), 0)),
        spendable(PAID)
    );
}

#[test]
fn a_lock_that_arrives_before_its_payment_makes_it_spendable() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    let tx = payment(&receive_address(&engine, &session, id));
    let lock = InstantLock {
        txid: tx.txid(),
        ..InstantLock::default()
    };
    let held = tx.clone();
    deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.process_instant_send_lock(lock.clone());
            wm.process_mempool_instant_send_lock(&held, lock).await;
        })
    });
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(tx.txid(), 0)),
        spendable(PAID)
    );
}

/// The session's lock buffer has evicted verified locks, as it does after a
/// few thousand on a live network.
#[test]
fn an_instant_locked_receive_is_spendable_after_the_lock_buffer_overflows() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    for n in 0..=crate::history::EARLY_LOCK_LIMIT as u32 {
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(&n.to_le_bytes());
        bytes[31] = 0xee;
        let locked = Txid::from_byte_array(bytes);
        bytes[31] = 0xdd;
        session.hub.history.note_instant_lock(
            &locked,
            Some(&[OutPoint::new(Txid::from_byte_array(bytes), 0)]),
            |_| false,
            |_| false,
        );
    }
    assert!(session.hub.history.lock_buffer_overflowed());
    let tx = instant_locked_receive(&engine, &session, id);
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(tx.txid(), 0)),
        spendable(PAID)
    );
}

/// What the wallet's own payment, which spent an InstantSend-locked coin,
/// pays back to the wallet: once that payment's lock arrives, it is
/// spendable everywhere.
#[test]
fn an_instant_locked_own_payments_output_back_is_spendable_before_it_is_mined() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    let owner = receive_address(&engine, &session, id);
    let funding = payment(&owner);
    mempool(&engine, &session, id, &funding);
    instant_lock(&engine, &session, id, &funding);
    let change = receive_address(&engine, &session, id);
    let fee = 1_000;
    let spend = super::signed_by_wallet(
        &engine,
        &session,
        id,
        &owner,
        Transaction {
            version: 2,
            lock_time: 0,
            input: vec![TxIn {
                previous_output: OutPoint::new(funding.txid(), 0),
                ..Default::default()
            }],
            output: vec![
                TxOut {
                    value: super::CHANGE,
                    script_pubkey: super::elsewhere(),
                },
                TxOut {
                    value: PAID - super::CHANGE - fee,
                    script_pubkey: change.script_pubkey(),
                },
            ],
            special_transaction_payload: None,
        },
    );
    mempool(&engine, &session, id, &spend);
    instant_lock(&engine, &session, id, &spend);
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(spend.txid(), 1)),
        spendable(PAID - super::CHANGE - fee)
    );
}

/// Someone else's payment without a lock is pending: listed, offered to coin
/// control, and in no confirmed figure or asset lock. A payment without coin
/// control never spends it, with "Spend unconfirmed funds" on or off: the
/// setting reaches the wallet's own unconfirmed coins only, as in Dash Core.
#[test]
fn an_unlocked_receive_from_someone_else_is_not_spendable_before_it_is_mined() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    let tx = payment(&receive_address(&engine, &session, id));
    mempool(&engine, &session, id, &tx);
    let pending = |max_any| Paths {
        listed: true,
        listed_locked: false,
        coin_control: true,
        asset_lock_figure: 0,
        asset_lock_coins: 0,
        core_max_final: 0,
        max_any,
        confirmed: 0,
    };
    let coin = OutPoint::new(tx.txid(), 0);
    assert_eq!(paths(&engine, &session, id, coin), pending(0));
    engine
        .block_on(session.set_spend_unconfirmed_change(false))
        .unwrap();
    assert_eq!(paths(&engine, &session, id, coin), pending(0));
}

#[test]
fn an_instant_locked_receive_is_spendable_while_the_wallet_catches_up() {
    let (_dir, engine, session, id) = engine_wallet();
    let tx = instant_locked_receive(&engine, &session, id);
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(tx.txid(), 0)),
        spendable(PAID)
    );
}

#[test]
fn an_instant_locked_receive_stays_spendable_after_a_restart() {
    let (_dir, engine, session, id) = engine_wallet();
    synced(&engine, &session, id);
    let tx = instant_locked_receive(&engine, &session, id);
    super::wait_stored_locked(&session, id, tx.txid());
    let session = super::reopen(&engine, session);
    assert_eq!(
        paths(&engine, &session, id, OutPoint::new(tx.txid(), 0)),
        spendable(PAID)
    );
}
