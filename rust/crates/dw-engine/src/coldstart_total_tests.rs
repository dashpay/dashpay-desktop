//! A cold start's catch-up: Home's Dash figure (confirmed plus pending,
//! less what the restore holds keep back) never reads more than the wallet
//! holds while the scan reaches the blocks of payments it already knows,
//! or learns of payments another device of the wallet made.
//!
//! Mutants these tests and `events.rs`'s kill (each fails with the line
//! removed):
//! - M1: `events.rs` BlockProcessed, no `reread_due` for a block at or below
//!   the processed height (`own_self_sends_finalized_then_scanned_again_count_once`);
//! - M2: `withhold.rs` `spent_in_block` matches no coin (the same test);
//! - M3: `withhold.rs` `may_withhold` without `|| s.reread_due`
//!   (`a_block_delivered_again_holds_every_snapshot_until_a_read`);
//! - M4: `restore_gate.rs` `restore_held_in` without the `spent_in_block`
//!   skip (`the_restore_gate_counts_a_coin_spent_in_a_block_out_once`);
//! - M5: `withhold.rs` `may_withhold` without the `spent_in_block` clause
//!   (`an_event_withholds_its_snapshot_after_a_read_with_coins_spent_in_a_block`).

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::{OutPoint, Transaction};
use platform_wallet::key_wallet_manager::{WalletEvent, WalletInterface};

use super::own_spend_disk_tests::{COIN, FUNDED_AT, fresh_address, funding, send_to, wait_stored};
use super::{
    BIRTH, balances, block_with, engine_wallet, instant_lock, mempool, mined, reopen,
    signed_by_wallet_each, spend_of,
};
use crate::session::NetworkSession;
use crate::{Engine, WalletBalances, WalletId};

/// Home's Dash figure: `core + pendingCoreDuffs` (homeBalance.ts).
fn dash(b: &WalletBalances) -> u64 {
    b.confirmed + b.unconfirmed.saturating_sub(b.restore_held)
}

/// The scan reaches `height`, whose block holds `txs`. Returns the Dash
/// figure the hub reads after each event key-wallet emitted, before and
/// after the rereads it started, and once everything settled.
fn mined_watching(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    height: u32,
    txs: Vec<Transaction>,
) -> Vec<(String, u64)> {
    use dash_spv::EventHandler;
    let manager = session.manager().unwrap();
    let events: Vec<WalletEvent> = engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let mut rx = wm.subscribe_events();
        let block = block_with(txs);
        wm.process_block_for_wallets(&block, block.block_hash(), height, &BTreeSet::from([id.0]))
            .await;
        wm.update_wallet_synced_height(&id.0, height);
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    });
    let read = || dash(&session.hub.wallet_state(&id).unwrap().balances());
    let mut seen = Vec::new();
    for event in &events {
        let name: String = event.to_string().chars().take(60).collect();
        session.hub.on_wallet_event(event);
        seen.push((format!("{name} (applied)"), read()));
        session.hub.settle_rereads();
        seen.push((format!("{name} (reread)"), read()));
    }
    session.hub.settle_rereads();
    seen.push(("settled".into(), read()));
    seen
}

fn assert_never_above(seen: &[(String, u64)], want: u64) {
    let over: Vec<_> = seen.iter().filter(|(_, v)| *v > want).collect();
    assert!(
        over.is_empty(),
        "the Dash figure read more than the wallet holds ({want}): {seen:#?}"
    );
    assert_eq!(seen.last().unwrap().1, want, "{seen:#?}");
}

/// Two coins of one DASH, mined; returns them and their addresses.
fn funded(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> (Transaction, Vec<dashcore::Address>) {
    let to = vec![
        fresh_address(engine, session, id),
        fresh_address(engine, session, id),
    ];
    let paid = funding(7, &to, COIN);
    mined(engine, session, id, FUNDED_AT, vec![paid.clone()]);
    (paid, to)
}

/// This install's own payments to itself, InstantSend-locked, then a cold
/// start whose scan reaches the block that mined them.
#[test]
fn own_self_sends_mined_during_a_cold_start_count_once() {
    let (_dir, engine, session, id) = engine_wallet();
    funded(&engine, &session, id);
    let mut sent = Vec::new();
    for amount in [6 * COIN / 10, COIN / 10] {
        let to = fresh_address(&engine, &session, id).to_string();
        let tx = send_to(
            &engine,
            &session,
            id,
            crate::send::CoinSource::Any,
            &to,
            amount,
            false,
        );
        mempool(&engine, &session, id, &tx);
        instant_lock(&engine, &session, id, &tx);
        sent.push(tx);
    }
    wait_stored(
        &session,
        id,
        &sent.iter().map(|t| t.txid()).collect::<Vec<_>>(),
    );
    let held = dash(&balances(&session, id));
    let session = reopen(&engine, session);
    assert_eq!(dash(&balances(&session, id)), held);
    let seen = mined_watching(&engine, &session, id, BIRTH + 3, sent);
    assert_never_above(&seen, held);
}

/// Another device of the wallet paid itself from a coin this install
/// holds, and a faucet paid it; this install's cold start scans the
/// block holding both.
#[test]
fn a_self_send_made_elsewhere_and_a_receive_count_once_on_catch_up() {
    let (_dir, engine, session, id) = engine_wallet();
    let (paid, owners) = funded(&engine, &session, id);
    let before = dash(&balances(&session, id));
    let session = reopen(&engine, session);
    let (to, change) = (
        fresh_address(&engine, &session, id),
        fresh_address(&engine, &session, id),
    );
    let fee = 226;
    let self_send = signed_by_wallet_each(
        &engine,
        &session,
        id,
        &owners[..1],
        spend_of(
            OutPoint::new(paid.txid(), 0),
            vec![
                (to.script_pubkey(), 6 * COIN / 10),
                (change.script_pubkey(), 4 * COIN / 10 - fee),
            ],
        ),
    );
    let receive = funding(8, &[fresh_address(&engine, &session, id)], COIN);
    let seen = mined_watching(&engine, &session, id, BIRTH + 3, vec![self_send, receive]);
    assert_never_above(&seen, before - fee + COIN);
}

/// As above, with the self-send first relayed from the mempool, locked,
/// before the scan reaches its block.
#[test]
fn a_self_send_made_elsewhere_seen_first_in_the_mempool_counts_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let (paid, owners) = funded(&engine, &session, id);
    let before = dash(&balances(&session, id));
    let session = reopen(&engine, session);
    let (to, change) = (
        fresh_address(&engine, &session, id),
        fresh_address(&engine, &session, id),
    );
    let fee = 226;
    let self_send = signed_by_wallet_each(
        &engine,
        &session,
        id,
        &owners[..1],
        spend_of(
            OutPoint::new(paid.txid(), 0),
            vec![
                (to.script_pubkey(), 6 * COIN / 10),
                (change.script_pubkey(), 4 * COIN / 10 - fee),
            ],
        ),
    );
    mempool(&engine, &session, id, &self_send);
    instant_lock(&engine, &session, id, &self_send);
    assert_eq!(dash(&balances(&session, id)), before - fee);
    let seen = mined_watching(&engine, &session, id, BIRTH + 3, vec![self_send]);
    assert_never_above(&seen, before - fee);
}

/// This install's own payments to itself, mined and ChainLocked before it
/// closed; the cold start's scan delivers the funding block and theirs
/// again (a checkpoint behind them).
#[test]
fn own_self_sends_finalized_then_scanned_again_count_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let (paid, _) = funded(&engine, &session, id);
    let mut sent = Vec::new();
    for amount in [6 * COIN / 10, COIN / 10] {
        let to = fresh_address(&engine, &session, id).to_string();
        let tx = send_to(
            &engine,
            &session,
            id,
            crate::send::CoinSource::Any,
            &to,
            amount,
            false,
        );
        mempool(&engine, &session, id, &tx);
        instant_lock(&engine, &session, id, &tx);
        sent.push(tx);
    }
    let block = block_with(sent.clone());
    let hash = block.block_hash();
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            let wallets = BTreeSet::from([id.0]);
            wm.process_block_for_wallets(&block, hash, BIRTH + 3, &wallets)
                .await;
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: BIRTH + 3,
                block_hash: hash,
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
            wm.update_wallet_synced_height(&id.0, BIRTH + 3);
        })
    });
    wait_stored(
        &session,
        id,
        &sent.iter().map(|t| t.txid()).collect::<Vec<_>>(),
    );
    let held = dash(&balances(&session, id));
    let session = reopen(&engine, session);
    assert_eq!(dash(&balances(&session, id)), held);
    let mut seen = mined_watching(&engine, &session, id, FUNDED_AT, vec![paid]);
    seen.extend(mined_watching(&engine, &session, id, BIRTH + 3, sent));
    assert_never_above(&seen, held);
}

/// A block ChainLocked before it was scanned spends a coin of a block the
/// scan reaches only after a restart, as a rescan for addresses derived
/// since (a CoinJoin round another device of the wallet mixed) reaches it:
/// key-wallet recorded the spend with its ChainLock and kept no record.
#[test]
fn a_spend_chainlocked_before_its_funding_was_scanned_counts_once() {
    let (_dir, engine, session, id) = engine_wallet();
    let owner = fresh_address(&engine, &session, id);
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&owner), COIN);
    let fee = 226;
    let spend = signed_by_wallet_each(
        &engine,
        &session,
        id,
        std::slice::from_ref(&owner),
        spend_of(
            OutPoint::new(paid.txid(), 0),
            vec![(to.script_pubkey(), COIN - fee)],
        ),
    );
    let block = block_with(vec![spend]);
    let hash = block.block_hash();
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: BIRTH + 3,
                block_hash: hash,
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
            let wallets = BTreeSet::from([id.0]);
            wm.process_block_for_wallets(&block, hash, BIRTH + 3, &wallets)
                .await;
            wm.update_wallet_synced_height(&id.0, BIRTH + 3);
        })
    });
    assert_eq!(dash(&balances(&session, id)), COIN - fee);
    let session = reopen(&engine, session);
    let seen = mined_watching(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_never_above(&seen, COIN - fee);
}
