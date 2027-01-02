//! The balance after the wallet's own payment, before it is mined (#88): a
//! coin the payment spent counts in neither bucket, and its change counts
//! once. Driven through a real draft (selection, signing, reservation) and
//! the production wallet manager, fed the payment as dash-spv feeds a local
//! broadcast and its echo from a peer; the manager's events reach the hub as
//! SPV's event monitor delivers them.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;

use dashcore::{Address, OutPoint, Transaction, Txid};
use platform_wallet::changeset::DismissalChange::Dismissed;
use platform_wallet::key_wallet_manager::WalletInterface;

use super::own_spend_disk_tests::{
    COIN, COINS, FUNDED_AT, TIP, abandon, another_wallet_opening, assert_holds,
    assert_holds_waiting, chain_lock, change_of, coins, eventually, foreign, fresh_address,
    funding, header_chain, own_scripts, reload_with_headers, rival, second_wallet, send,
    send_invoice, send_when_free, sent_marks, spendable, start_offline_spv, store_raw, synced,
    utxo, wait_stored, wallet_funded_unmined,
};
use super::{
    balances, engine_wallet, instant_lock, mempool, mined, relay, reopen, wait_stored_locked,
};
use crate::history::TxStatusKind;
use crate::send::CoinSource;
use crate::session::NetworkSession;
use crate::{Engine, WalletBalances, WalletId};

/// A wallet holding [`COINS`] confirmed coins of one DASH each, mined at
/// [`FUNDED_AT`] and scanned to [`TIP`], and the transaction paying them.
pub(super) fn funded_wallet_and_funding() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
) {
    let (dir, engine, session, id) = engine_wallet();
    let to: Vec<Address> = (0..COINS)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let paid = funding(7, &to, COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let b = balances(&session, id);
    assert!(!b.catching_up);
    assert_eq!(
        (b.confirmed, b.unconfirmed, b.total),
        (12 * COIN, 0, 12 * COIN)
    );
    (dir, engine, session, id, paid)
}

fn funded_wallet() -> (tempfile::TempDir, Engine, Arc<NetworkSession>, WalletId) {
    let (dir, engine, session, id, _) = funded_wallet_and_funding();
    (dir, engine, session, id)
}

/// A peer relays `tx` again: dash-spv hands it to the wallet whether or not
/// it is still relevant (a spend whose coins are gone and which pays the
/// wallet nothing is not).
fn echo(engine: &Engine, session: &NetworkSession, id: WalletId, tx: &Transaction) {
    let tx = tx.clone();
    super::deliver(engine, session, id, move |wm| {
        Box::pin(async move {
            wm.process_mempool_transaction(&tx, None).await;
        })
    });
}

/// What the wallet holds after `tx`, given what it held before: the coins
/// `tx` did not spend and the outputs of `tx` paying the wallet.
fn expected_after(
    before: &[(OutPoint, u64)],
    tx: &Transaction,
    own: &BTreeSet<dashcore::ScriptBuf>,
) -> (u64, u64) {
    let spent: BTreeSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    let kept: u64 = (before.iter())
        .filter(|(o, _)| !spent.contains(o))
        .map(|(_, v)| v)
        .sum();
    let change: u64 = (tx.output.iter())
        .filter(|o| own.contains(&o.script_pubkey))
        .map(|o| o.value)
        .sum();
    (kept, change)
}

/// The invariant: no spent coin is held or counted, no outpoint is held
/// twice, and the buckets add up to the coins kept plus the change, each
/// counted once.
fn assert_counted_once(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    before: &[(OutPoint, u64)],
    tx: &Transaction,
    state: &str,
) -> WalletBalances {
    let own = own_scripts(engine, session, id);
    let held = coins(engine, session, id);
    let (kept, change) = expected_after(before, tx, &own);
    let b = balances(session, id);
    let unique: BTreeSet<OutPoint> = held.iter().map(|(o, _)| *o).collect();
    assert_eq!(
        unique.len(),
        held.len(),
        "{state}: an outpoint held twice: {held:?}"
    );
    for input in &tx.input {
        assert!(
            !unique.contains(&input.previous_output),
            "{state}: the spent coin {} is still held; kept {kept}, change {change}: {b:?}",
            input.previous_output
        );
    }
    assert_eq!(
        b.confirmed + b.unconfirmed + b.immature + b.locked,
        b.total,
        "{state}: {b:?}"
    );
    assert_eq!(
        b.total + b.withheld,
        kept + change,
        "{state}: kept {kept}, change {change}: {b:?}"
    );
    assert!(
        b.withheld == 0 || b.withheld == change,
        "{state}: only the change may be withheld: {b:?}"
    );
    assert_eq!(b.immature + b.locked, 0, "{state}: {b:?}");
    assert!(
        b.confirmed >= kept,
        "{state}: the coins kept are confirmed: {b:?}"
    );
    b
}

/// An unmined own payment key-wallet holds no record of (after a restart)
/// may never confirm: its change is pending, withheld and in no bucket,
/// beside what `counted` holds once it is mined.
pub(super) fn assert_change_pending(b: &WalletBalances, counted: u64, state: &str) {
    assert!(b.withheld > 0, "{state}: the change is pending: {b:?}");
    assert_eq!(b.total + b.withheld, counted, "{state}: {b:?}");
}

/// The payment mined or seen again: its change counts, nothing pending.
pub(super) fn assert_change_counted(b: &WalletBalances, counted: u64, state: &str) {
    assert_eq!((b.total, b.withheld), (counted, 0), "{state}: {b:?}");
}

/// #88: before any block, the coins a payment spent are counted in neither
/// bucket and its change once; seen again from a peer, then InstantSend
/// locked, then after a restart, then mined, nothing changes the sum.
#[test]
fn an_own_payment_with_change_counts_each_coin_once_until_mined() {
    let (_dir, engine, session, id) = funded_wallet();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    assert!(
        tx.input.len() >= 3,
        "three coins at least: {}",
        tx.input.len()
    );

    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    mempool(&engine, &session, id, &tx);
    let echo = assert_counted_once(&engine, &session, id, &before, &tx, "peer echo");
    assert_eq!(echo, own, "the echo changes nothing");

    instant_lock(&engine, &session, id, &tx);
    let locked = assert_counted_once(&engine, &session, id, &before, &tx, "InstantSend lock");
    assert_eq!(locked.total, own.total);
    wait_stored_locked(&session, id, tx.txid());

    let session = reopen(&engine, session);
    let restarted = assert_counted_once(&engine, &session, id, &before, &tx, "after a restart");
    assert_eq!(restarted.total, own.total);
    mempool(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "echo after a restart");

    mined(&engine, &session, id, TIP + 1, vec![tx.clone()]);
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "mined");
    assert_eq!((b.confirmed, b.unconfirmed), (own.total, 0));
}

/// The same with a payment that has no change: everything it spent leaves
/// the balance at once.
#[test]
fn an_own_payment_without_change_removes_its_coins_at_once() {
    let (_dir, engine, session, id) = funded_wallet();
    let before = coins(&engine, &session, id);
    let coin = before[0].0;
    let tx = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![coin]),
        COIN,
        true,
    );
    assert_eq!(tx.input.len(), 1);
    assert_eq!(tx.output.len(), 1, "no change");

    mempool(&engine, &session, id, &tx);
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    assert_eq!((b.confirmed, b.unconfirmed), (11 * COIN, 0));
    echo(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "peer echo");
    instant_lock(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "InstantSend lock");
}

/// A payment that spends a coin still unconfirmed itself: the coin leaves
/// the unconfirmed bucket and only the change is added.
#[test]
fn an_own_payment_of_an_unconfirmed_coin_counts_each_coin_once() {
    let (_dir, engine, session, id) = funded_wallet();
    let to = fresh_address(&engine, &session, id);
    let incoming = funding(8, std::slice::from_ref(&to), 3 * COIN);
    mempool(&engine, &session, id, &incoming);
    instant_lock(&engine, &session, id, &incoming);
    let before = coins(&engine, &session, id);
    let coin = OutPoint::new(incoming.txid(), 0);
    let tx = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![coin]),
        COIN,
        false,
    );
    assert_eq!(tx.input[0].previous_output, coin);

    mempool(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    mempool(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "peer echo");
}

/// `dwcli` runs each command in a new process: the payment is stored
/// unmined and not InstantSend-locked, and the next command reads the
/// balance from the store.
#[test]
fn an_own_payment_stored_unmined_counts_each_coin_once_after_a_restart() {
    let (_dir, engine, session, id) = funded_wallet();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let session = reopen(&engine, session);
    let restarted = assert_counted_once(&engine, &session, id, &before, &tx, "after a restart");
    assert_change_pending(&restarted, own.total, "after a restart");
    mempool(&engine, &session, id, &tx);
    let echoed = assert_counted_once(&engine, &session, id, &before, &tx, "echo after a restart");
    assert_change_counted(&echoed, own.total, "echo after a restart");
}

/// #88: the wallet pays from coins it was just paid, before the block
/// paying them is scanned; `dwcli` exits after the send. In the next
/// process the scan reaches that block while the payment is still unmined:
/// a coin the payment spent must not be credited again.
#[test]
fn a_coin_spent_unmined_is_not_credited_again_by_its_funding_block_after_a_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let session = reopen(&engine, session);
    let restarted = assert_counted_once(&engine, &session, id, &before, &tx, "after a restart");
    assert_change_pending(&restarted, own.total, "after a restart");

    mined(&engine, &session, id, TIP, vec![paid]);
    let scanned = assert_counted_once(
        &engine,
        &session,
        id,
        &before,
        &tx,
        "the funding block scanned after a restart",
    );
    assert_change_pending(
        &scanned,
        own.total,
        "the funding block scanned after a restart",
    );

    mined(&engine, &session, id, TIP + 1, vec![tx.clone()]);
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "mined");
    assert_change_counted(&b, own.total, "mined");
}

/// The same within one process: the funding block is scanned after the
/// wallet's payment from its coins.
#[test]
fn a_coin_spent_unmined_is_not_credited_again_by_its_funding_block() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    mined(&engine, &session, id, TIP, vec![paid]);
    let scanned = assert_counted_once(&engine, &session, id, &before, &tx, "funding scanned");
    assert_eq!(scanned.total, own.total);
}

/// A rescan from below the funding block replays it while the wallet's
/// payment from its coins is unmined.
#[test]
fn a_rescan_does_not_credit_again_a_coin_spent_unmined() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move {
            s.start_rescan(vec![id], FUNDED_AT - 1, |_| FUNDED_AT - 1)
                .await
        }))
        .unwrap();
    assert_counted_once(&engine, &session, id, &before, &tx, "rescan started");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    let replayed = assert_counted_once(&engine, &session, id, &before, &tx, "funding replayed");
    assert_eq!(replayed.total, own.total);
}

/// A payment without change is no longer the wallet's business once its
/// coin is gone, so only the restored claim keeps the funding block from
/// crediting the coin again after a restart.
#[test]
fn a_coin_spent_unmined_without_change_is_not_credited_again_after_a_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let coin = OutPoint::new(paid.txid(), 0);
    let tx = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![coin]),
        COIN,
        true,
    );
    assert_eq!(tx.output.len(), 1, "no change");
    mempool(&engine, &session, id, &tx);
    assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let session = reopen(&engine, session);
    assert_counted_once(&engine, &session, id, &before, &tx, "after a restart");
    mined(&engine, &session, id, TIP, vec![paid]);
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "funding scanned");
    assert_eq!((b.confirmed, b.unconfirmed), (11 * COIN, 0));
}

/// The claim restored for a payment goes when the user abandons it: the
/// coin it spent counts again once its funding block is scanned.
#[test]
fn abandoning_a_stored_payment_after_a_restart_frees_its_coins() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);

    let session = reopen(&engine, session);
    let (s, txid) = (Arc::clone(&session), tx.txid());
    let abandoned = engine
        .block_on(session.on_runtime(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        }))
        .unwrap();
    assert!(abandoned.contains(&txid));
    mined(&engine, &session, id, TIP, vec![paid]);
    let b = balances(&session, id);
    assert_eq!(
        (b.confirmed, b.unconfirmed, b.total),
        (12 * COIN, 0, 12 * COIN)
    );
}

fn in_history(session: &NetworkSession, id: WalletId, txid: Txid) -> bool {
    session.hub.history.get(&id, &txid).is_some()
}

/// A wallet paid twelve coins (InstantSend-locked, unmined) that spends
/// two of them, A and B, in a payment never locked; restarted; the
/// funding block scanned after the restart while the payment claims both.
/// Returns A, B, the funding and the payment.
fn payment_claiming_two_coins_after_a_restart() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    (OutPoint, OutPoint),
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    let inputs: BTreeSet<OutPoint> = payment.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(inputs, BTreeSet::from([a, b]));
    assert_eq!(payment.output.len(), 2, "with change");
    mempool(&engine, &session, id, &payment);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    let held: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        !held.contains(&a) && !held.contains(&b),
        "both claimed: {held:?}"
    );
    (dir, engine, session, id, (a, b), paid, payment)
}

/// What the wallet holds once the rival beat the payment: every funding
/// coin but B, and the rival's change; not the payment's change.
fn after_the_rival(paid: &Transaction, b: OutPoint, rival: &Transaction) -> BTreeSet<OutPoint> {
    (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .filter(|o| *o != b)
        .chain([OutPoint::new(rival.txid(), 1)])
        .collect()
}

/// Abandoning a stored payment after its coins' funding block was scanned
/// (the coins it claimed were kept out, not held): the abandon's replay
/// credits them.
#[test]
fn abandoning_a_stored_payment_after_its_funding_block_was_scanned_frees_its_coins() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    let (s, txid) = (Arc::clone(&session), tx.txid());
    let abandoned = engine
        .block_on(session.on_runtime(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        }))
        .unwrap();
    assert!(abandoned.contains(&txid));
    assert_eq!(synced(&engine, &session, id), TIP - 1);
    mined(&engine, &session, id, TIP, vec![paid]);
    let b = balances(&session, id);
    assert_eq!(
        (b.confirmed, b.unconfirmed, b.total),
        (12 * COIN, 0, 12 * COIN)
    );
}

/// A wallet opened later in the session (dash-qt "Open Wallet") gets its
/// claims as soon as it is registered: a block processed for it before its
/// history is loaded does not credit the coins its payment spent.
#[test]
fn a_wallet_opened_later_claims_its_spent_coins_before_its_history_loads() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    wait_stored(&session, id, &[tx.txid()]);

    engine.block_on(session.unload_wallet(id)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_load.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the load's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    mined(&engine, &session, id, TIP, vec![paid]);
    pause.release.notify_one();
    engine.block_on(load).unwrap().unwrap();
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "opened later");
    assert_change_pending(&b, own.total, "opened later");
}

/// Two payments in a chain, the second spending the first's change, both
/// unmined across a restart: neither the funding block nor the first
/// payment's block credits a coin a later payment spent.
#[test]
fn chained_own_payments_count_each_coin_once_after_a_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let first = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &first);
    let own = own_scripts(&engine, &session, id);
    let change = (0..first.output.len() as u32)
        .find(|v| own.contains(&first.output[*v as usize].script_pubkey))
        .map(|v| OutPoint::new(first.txid(), v))
        .expect("the first payment has change");
    let second = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![change]),
        COIN / 10,
        false,
    );
    mempool(&engine, &session, id, &second);
    let own = own_scripts(&engine, &session, id);
    let second_change: BTreeSet<OutPoint> = (0..second.output.len() as u32)
        .filter(|v| own.contains(&second.output[*v as usize].script_pubkey))
        .map(|v| OutPoint::new(second.txid(), v))
        .collect();
    assert_eq!(second_change.len(), 1);
    let pending: u64 = (second_change.iter())
        .map(|o| second.output[o.vout as usize].value)
        .sum();
    let spent: BTreeSet<OutPoint> = first.input.iter().map(|i| i.previous_output).collect();
    let want: BTreeSet<OutPoint> = (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .filter(|o| !spent.contains(o))
        .chain(second_change)
        .collect();
    let sent = assert_holds(&engine, &session, id, &want, "both broadcast");

    assert_change_counted(&sent, sent.total, "both broadcast");

    let session = reopen(&engine, session);
    let b = assert_holds(&engine, &session, id, &want, "after a restart");
    assert_change_pending(&b, sent.total, "after a restart");
    assert_eq!(b.withheld, pending, "after a restart");
    mined(&engine, &session, id, TIP, vec![paid]);
    let b = assert_holds(&engine, &session, id, &want, "funding scanned");
    assert_change_pending(&b, sent.total, "funding scanned");
    assert_eq!(b.withheld, pending, "funding scanned");
    mined(&engine, &session, id, TIP + 1, vec![first]);
    let b = assert_holds(&engine, &session, id, &want, "first mined");
    assert_change_pending(&b, sent.total, "first mined");
    assert_eq!(b.withheld, pending, "first mined");
    mined(&engine, &session, id, TIP + 2, vec![second]);
    let b = assert_holds(&engine, &session, id, &want, "second mined");
    assert_change_counted(&b, sent.total, "second mined");
}

/// A rescan after a restart replays the funding block while the stored
/// payment is still unmined.
#[test]
fn a_rescan_after_a_restart_does_not_credit_again_a_coin_spent_unmined() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let session = reopen(&engine, session);
    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move {
            s.start_rescan(vec![id], FUNDED_AT - 1, |_| FUNDED_AT - 1)
                .await
        }))
        .unwrap();
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    let replayed = assert_counted_once(&engine, &session, id, &before, &tx, "funding replayed");
    assert_change_pending(&replayed, own.total, "funding replayed");
}

/// The funding block scanned in a later process stores the coins the
/// payment claims as spent, not unspent: the process after it does not
/// hand them back beside the payment's change.
#[test]
fn a_coin_spent_unmined_stays_spent_two_restarts_later() {
    let (_dir, engine, session, id, (a, b), paid, payment) =
        payment_claiming_two_coins_after_a_restart();
    let own = own_scripts(&engine, &session, id);
    let change = (0..payment.output.len() as u32)
        .filter(|v| own.contains(&payment.output[*v as usize].script_pubkey))
        .map(|v| OutPoint::new(payment.txid(), v));
    let pending: u64 = (change.clone())
        .map(|o| payment.output[o.vout as usize].value)
        .sum();
    let want: BTreeSet<OutPoint> = (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .filter(|o| *o != a && *o != b)
        .chain(change)
        .collect();
    assert_eq!(want.len(), COINS - 1);
    let scanned = assert_holds(&engine, &session, id, &want, "funding scanned");
    let counted = scanned.total + scanned.withheld;
    assert_change_pending(&scanned, counted, "funding scanned");
    assert_eq!(scanned.withheld, pending, "funding scanned");

    let session = reopen(&engine, session);
    let restarted = assert_holds(&engine, &session, id, &want, "a second restart");
    assert_change_pending(&restarted, counted, "a second restart");
    assert_eq!(restarted.withheld, pending, "a second restart");
    mined(&engine, &session, id, TIP + 1, vec![payment.clone()]);
    let b = assert_holds(&engine, &session, id, &want, "mined");
    assert_change_counted(&b, counted, "mined");
    let session = reopen(&engine, session);
    let b = assert_holds(&engine, &session, id, &want, "a third restart");
    assert_change_counted(&b, counted, "a third restart");
}

/// The store holds the coin X a pending payment this app sent spends as
/// unspent beside the payment's change (a block credited it before the
/// claims were set). The load drops X (the payment claims it), stores it
/// spent, and abandoning the payment gives it back once the abandon's
/// rescan is back (#818).
#[test]
fn a_store_holding_a_claimed_coin_unspent_loads_it_once() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let before = coins(&engine, &session, id);
    let x = OutPoint::new(paid.txid(), 0);
    let x_coin = utxo(&engine, &session, id, x);
    let tx = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![x]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    wait_stored(&session, id, &[tx.txid()]);
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            new_utxos: vec![x_coin],
            ..Default::default()
        },
    );

    let session = reopen(&engine, session);
    let loaded = assert_counted_once(&engine, &session, id, &before, &tx, "loaded");
    assert_change_pending(&loaded, own.total, "loaded");
    let session = reopen(&engine, session);
    let again = assert_counted_once(&engine, &session, id, &before, &tx, "another restart");
    assert_change_pending(&again, own.total, "another restart");

    abandon(&engine, &session, id, tx.txid());
    assert_eq!(synced(&engine, &session, id), FUNDED_AT - 1);
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    let all: BTreeSet<OutPoint> = before.iter().map(|c| c.0).collect();
    let waiting = BTreeSet::from([x]);
    assert_holds_waiting(&engine, &session, id, &all, &waiting, "abandoned");
    mined(&engine, &session, id, TIP, vec![foreign()]);
    assert_eq!(
        assert_holds(&engine, &session, id, &all, "the rescan is back").total,
        12 * COIN
    );
    let session = reopen(&engine, session);
    assert_eq!(
        assert_holds(&engine, &session, id, &all, "abandoned, then a restart").total,
        12 * COIN
    );
}

/// A wallet opened later in the session whose funding block is processed
/// before its claims are set (block writes queued on the wallet manager's
/// lock): the coins the payment spent are dropped again once they are,
/// and stay dropped after a restart.
#[test]
fn a_wallet_opened_later_drops_a_spent_coin_credited_before_its_claims() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");
    wait_stored(&session, id, &[tx.txid()]);

    engine.block_on(session.unload_wallet(id)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_claims.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move { s.load_wallet(id).await })
    };
    eventually("the load's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    mined(&engine, &session, id, TIP, vec![paid]);
    let credited: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        tx.input
            .iter()
            .all(|i| credited.contains(&i.previous_output)),
        "the block credited the spent coins before the claims"
    );
    pause.release.notify_one();
    engine.block_on(load).unwrap().unwrap();
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "opened later");
    assert_change_pending(&b, own.total, "opened later");

    let session = reopen(&engine, session);
    let b = assert_counted_once(&engine, &session, id, &before, &tx, "after a restart");
    assert_change_pending(&b, own.total, "after a restart");
}

/// Abandoning the stored payment after its funding block was scanned in a
/// later process stores the coins it spent unspent again: the restart
/// after the abandon loads them, before any replay.
#[test]
fn coins_freed_by_an_abandon_after_their_funding_block_load_after_a_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let all: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    abandon(&engine, &session, id, tx.txid());

    let session = reopen(&engine, session);
    assert!(
        synced(&engine, &session, id) < TIP,
        "the replay is still due"
    );
    let spent: BTreeSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
    let b = assert_holds_waiting(
        &engine,
        &session,
        id,
        &all,
        &spent,
        "abandoned, then a restart",
    );
    assert_eq!(
        b.total,
        (12 - spent.len() as u64) * COIN,
        "they wait for the replay"
    );
    mined(&engine, &session, id, TIP, vec![paid]);
    assert_eq!(
        assert_holds(&engine, &session, id, &all, "replayed").total,
        12 * COIN
    );
}

/// The store writes no output key-wallet did not credit, whatever the
/// verdict: one a block spent before it was seen (`ObservedSpent`) and one
/// of a transaction a block already beat (`Doomed`) do not come back at
/// the next load; a credited one does.
#[test]
fn outputs_with_any_credit_verdict_are_not_stored() {
    use platform_wallet::changeset::changeset::UtxoCreditVerdict;
    use platform_wallet::changeset::{
        CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let (_dir, engine, session, id) = engine_wallet();
    let to: Vec<Address> = (0..3)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let paid = funding(9, &to, COIN);
    let utxos: Vec<key_wallet::Utxo> = (0..3)
        .map(|v| {
            key_wallet::Utxo::new(
                OutPoint::new(paid.txid(), v as u32),
                paid.output[v].clone(),
                to[v].clone(),
                FUNDED_AT,
                false,
            )
        })
        .collect();
    let store = Arc::clone(&session.live().unwrap().store);
    store
        .store(
            id.0,
            PlatformWalletChangeSet {
                core: Some(CoreChangeSet {
                    new_utxos: utxos.clone(),
                    utxo_credit_verdicts: [
                        (
                            utxos[1].outpoint,
                            UtxoCreditVerdict::ObservedSpent {
                                height: FUNDED_AT + 1,
                            },
                        ),
                        (utxos[2].outpoint, UtxoCreditVerdict::Doomed),
                    ]
                    .into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    store.flush(id.0).unwrap();
    let credited = BTreeSet::from([utxos[0].outpoint]);
    let stored: BTreeSet<OutPoint> = (store.load().unwrap().wallets[&id.0].wallet_info.accounts)
        .all_funding_accounts()
        .into_iter()
        .flat_map(|a| a.utxos.keys().copied())
        .collect();
    assert_eq!(stored, credited);
    drop(store);
    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &credited, "after a restart");
}

/// #88: a peer relays the payment after a restart, before its coins'
/// funding block is scanned. key-wallet holds none of the coins it spent,
/// so it records the relay with no inputs, and that record replaces the
/// stored one; the load after the next restart still claims them, from
/// the coins the app marked when it sent the payment.
#[test]
fn a_payment_relayed_after_a_restart_keeps_its_claims_across_the_next() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let before = coins(&engine, &session, id);
    let tx = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &tx);
    let own = assert_counted_once(&engine, &session, id, &before, &tx, "own broadcast");

    let session = reopen(&engine, session);
    mempool(&engine, &session, id, &tx);
    assert_counted_once(
        &engine,
        &session,
        id,
        &before,
        &tx,
        "relayed after a restart",
    );

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid]);
    let b = assert_counted_once(
        &engine,
        &session,
        id,
        &before,
        &tx,
        "the funding block scanned a restart after the relay",
    );
    assert_change_pending(
        &b,
        own.total,
        "the funding block scanned a restart after the relay",
    );
}

/// Abandoning a restored payment abandons its restored child, which spent
/// its change and one more coin D: neither change counts, and every coin
/// either spent counts again.
#[test]
fn abandoning_a_restored_payment_abandons_its_restored_child() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let first = send(&engine, &session, id, CoinSource::Any, COIN * 5 / 2, false);
    mempool(&engine, &session, id, &first);
    let change = change_of(&first, &own_scripts(&engine, &session, id));
    let spent: BTreeSet<OutPoint> = first.input.iter().map(|i| i.previous_output).collect();
    let funding: BTreeSet<OutPoint> = (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .collect();
    let d = *funding.iter().find(|o| !spent.contains(o)).unwrap();
    let child = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![change, d]),
        COIN,
        false,
    );
    mempool(&engine, &session, id, &child);
    wait_stored(&session, id, &[first.txid(), child.txid()]);

    let session = reopen(&engine, session);
    let s = Arc::clone(&session);
    let txid = first.txid();
    let abandoned = engine
        .block_on(session.on_runtime(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        }))
        .unwrap();
    assert_eq!(abandoned, BTreeSet::from([first.txid(), child.txid()]));
    mined(&engine, &session, id, TIP, vec![paid]);
    assert_holds(&engine, &session, id, &funding, "funding scanned");
    assert!(spendable(&engine, &session, id, d), "D is spendable");

    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &funding, "after a restart");
}

/// A pending spend of the wallet's coin this app did not send (another
/// device's, or one a peer relays) gives no claim at the next load: its
/// coin counts when its funding block is scanned, and goes once the spend
/// is mined.
#[test]
fn a_pending_spend_this_app_did_not_send_claims_nothing() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let elsewhere = rival(&engine, &session, id, &paid, 1);
    mempool(&engine, &session, id, &elsewhere);
    wait_stored(&session, id, &[elsewhere.txid()]);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    let b = OutPoint::new(paid.txid(), 1);
    let held: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(held.contains(&b), "not claimed: {held:?}");
    mined(&engine, &session, id, TIP + 1, vec![elsewhere.clone()]);
    let want = after_the_rival(&paid, b, &elsewhere);
    assert_holds(&engine, &session, id, &want, "the spend mined");
}

/// A restored payment of A and B without change that a mined spend of B
/// by another device beats keeps A out (key-wallet holds no record of it,
/// and the engine drops only a beaten payment that pays the wallet, #170
/// case 3) until the user abandons it. The abandon gives back A, never B,
/// which the winner spent.
#[test]
fn a_beaten_payment_without_change_keeps_its_other_coin_out_until_it_is_abandoned() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        2 * COIN,
        true,
    );
    assert_eq!(payment.output.len(), 1, "no change");
    mempool(&engine, &session, id, &payment);
    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    let rival = rival(&engine, &session, id, &paid, 1);
    mined(&engine, &session, id, TIP + 1, vec![rival.clone()]);
    let held: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(!held.contains(&a), "A stays out: {held:?}");
    assert!(in_history(&session, id, payment.txid()));

    abandon(&engine, &session, id, payment.txid());
    assert_eq!(synced(&engine, &session, id), TIP - 1);

    let session = reopen(&engine, session);
    let held: BTreeSet<OutPoint> = coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        held.contains(&a) && !held.contains(&b),
        "restarted before the replay: A loads, B does not: {held:?}"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![rival.clone()]);
    let want = after_the_rival(&paid, b, &rival);
    assert_holds(&engine, &session, id, &want, "replayed after a restart");
    assert!(spendable(&engine, &session, id, a), "A is spendable");
    assert!(!spendable(&engine, &session, id, b), "B is not");
}

/// The coins the engine lists for coin control, locked ones too.
pub(super) fn listed_coins(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> BTreeSet<OutPoint> {
    let filter = crate::CoinFilter {
        include_locked: true,
        fully_mixed_only: false,
        min_confirmations: None,
    };
    (engine
        .block_on(session.utxos(id, filter))
        .unwrap()
        .into_iter())
    .map(|c| c.outpoint)
    .collect()
}

/// The scan reaches `height`, whose block holds `txs`, with the block's
/// ChainLock applied in the same op: key-wallet forgets as final what the
/// block spent before any reconcile reads it.
fn mined_under_its_chainlock(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    height: u32,
    txs: Vec<Transaction>,
) {
    super::deliver(engine, session, id, move |wm| {
        Box::pin(async move {
            let block = super::block_with(txs);
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: height,
                block_hash: block.block_hash(),
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
            wm.process_block_for_wallets(
                &block,
                block.block_hash(),
                height,
                &BTreeSet::from([id.0]),
            )
            .await;
            wm.update_wallet_synced_height(&id.0, height);
        })
    });
}

/// A payment P of A and B with change, restored at load, beaten on A by
/// another device's spend W paying only someone else, mined at `TIP + 1`
/// under its ChainLock in the block's own op: key-wallet forgot W's spend
/// before any reconcile ran, so nothing drops P. Returns A, B, the funding,
/// P and W.
#[allow(clippy::type_complexity)]
fn beaten_after_its_winners_spend_was_forgotten() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    (OutPoint, OutPoint),
    Transaction,
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let w = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined_under_its_chainlock(&engine, &session, id, TIP + 1, vec![w.clone()]);
    reconciled(&engine, &session, id);
    (dir, engine, session, id, (a, b), paid, p, w)
}

/// None of `coins` is listed or offered, and the balance is `total`.
fn kept_out(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    coins: &[(OutPoint, &str)],
    total: u64,
    state: &str,
) {
    let listed = listed_coins(engine, session, id);
    for (coin, name) in coins {
        assert!(
            !listed.contains(coin),
            "{state}: {name} is listed: {listed:?}"
        );
        assert!(
            !spendable(engine, session, id, *coin),
            "{state}: {name} is offered"
        );
    }
    let b = balances(session, id);
    assert_eq!(
        b.total, total,
        "{state}: the total counts a held coin: {b:?}"
    );
    assert_eq!(
        b.confirmed + b.unconfirmed,
        total,
        "{state}: the spendable buckets count a held coin: {b:?}"
    );
}

/// #818 (Q100 E2): abandoning P after key-wallet forgot W's final spend of
/// A takes P's change at once and gives back A and B only through the
/// abandon's rescan. A is never listed, counted or offered while the rescan
/// runs, also after a restart in its middle, which resumes it; the rescan
/// records W, and B comes back once it is back, with no restart.
#[test]
fn abandoning_a_payment_whose_winners_spend_was_forgotten_holds_its_coins_until_the_rescan() {
    let (_dir, engine, session, id, (a, b), paid, p, w) =
        beaten_after_its_winners_spend_was_forgotten();
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    let all = COINS as u64 * COIN;
    let held = [(a, "A"), (b, "B"), (change, "the change")];

    abandon(&engine, &session, id, p.txid());
    assert!(
        synced(&engine, &session, id) < FUNDED_AT,
        "rewound below the coins' block"
    );
    kept_out(&engine, &session, id, &held, all - 2 * COIN, "abandoned");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    kept_out(
        &engine,
        &session,
        id,
        &held,
        all - 2 * COIN,
        "the rescan at the coins' block",
    );

    let session = reopen(&engine, session);
    assert!(
        synced(&engine, &session, id) < TIP + 1,
        "the rescan resumes"
    );
    kept_out(
        &engine,
        &session,
        id,
        &held,
        all - 2 * COIN,
        "restarted in the rescan",
    );
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    kept_out(
        &engine,
        &session,
        id,
        &held,
        all - 2 * COIN,
        "the resumed rescan at the coins' block",
    );
    mined(&engine, &session, id, TIP + 1, vec![w.clone()]);

    assert!(in_history(&session, id, w.txid()), "the rescan records W");
    kept_out(
        &engine,
        &session,
        id,
        &held[..1],
        all - COIN,
        "the rescan is back",
    );
    kept_out(
        &engine,
        &session,
        id,
        &held[2..],
        all - COIN,
        "the rescan is back",
    );
    assert!(
        listed_coins(&engine, &session, id).contains(&b),
        "B is back"
    );
    assert!(spendable(&engine, &session, id, b), "B is offered");
}

/// #818 (Q100 E2): a height event queued before the abandon's rewind and
/// applied after it raises the hub's synced height back to the rescan's
/// target. Nothing is released by it: A, B and the change stay out until
/// key-wallet's own scan is back.
#[test]
fn a_stale_height_event_after_the_abandons_rewind_releases_nothing() {
    let (_dir, engine, session, id, (a, b), paid, p, w) =
        beaten_after_its_winners_spend_was_forgotten();
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    let all = COINS as u64 * COIN;
    let held = [(a, "A"), (b, "B"), (change, "the change")];
    abandon(&engine, &session, id, p.txid());
    (session.hub).apply_wallet_event(&platform_wallet::events::WalletEvent::SyncHeightAdvanced {
        wallet_id: id.0,
        height: TIP + 1,
    });
    kept_out(
        &engine,
        &session,
        id,
        &held,
        all - 2 * COIN,
        "a stale height event",
    );
    assert_eq!(session.hub.rescan_held(&id), BTreeSet::from([a, b]));

    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    kept_out(
        &engine,
        &session,
        id,
        &held,
        all - 2 * COIN,
        "the rescan at the coins' block",
    );
    mined(&engine, &session, id, TIP + 1, vec![w]);
    kept_out(
        &engine,
        &session,
        id,
        &held[..1],
        all - COIN,
        "the rescan is back",
    );
    assert!(spendable(&engine, &session, id, b), "B is offered");
}

/// A filter batch from `from` applies the blocks of `blocks`, each under
/// its own ChainLock, and is not committed yet: key-wallet's synced height
/// stays at `from` while its processed height rises.
fn applied_in_a_batch(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    from: u32,
    blocks: Vec<(u32, Vec<Transaction>)>,
) {
    super::deliver(engine, session, id, move |wm| {
        Box::pin(async move {
            if let Some(info) = wm.get_wallet_info_mut(&id.0) {
                use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
                info.core_wallet.update_synced_height(from);
            }
            for (height, txs) in blocks {
                let block = super::block_with(txs);
                wm.apply_chain_lock(dashcore::ChainLock {
                    block_height: height,
                    block_hash: block.block_hash(),
                    signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                });
                wm.process_block_for_wallets(
                    &block,
                    block.block_hash(),
                    height,
                    &BTreeSet::from([id.0]),
                )
                .await;
            }
        })
    });
}

/// #818 (Q100 E2): P is abandoned while a filter batch from below A's
/// funding block has applied that block and W's, under W's ChainLock, but
/// is not committed: the scan is not past A's funding block. Key-wallet
/// keeps W's spend of A until the batch commits, so A is never listed,
/// counted or offered, before or after the abandon's rescan records W.
#[test]
fn abandoning_mid_batch_never_lists_a_coin_the_batch_saw_spent() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let w = foreign_winner(&engine, &session, id, &paid, &[a]);
    let all = COINS as u64 * COIN;
    applied_in_a_batch(
        &engine,
        &session,
        id,
        FUNDED_AT - 1,
        vec![(FUNDED_AT, vec![paid.clone()]), (TIP + 1, vec![w.clone()])],
    );

    abandon(&engine, &session, id, p.txid());
    kept_out(
        &engine,
        &session,
        id,
        &[(a, "A")],
        all - 2 * COIN,
        "abandoned mid-batch",
    );
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    kept_out(
        &engine,
        &session,
        id,
        &[(a, "A")],
        all - 2 * COIN,
        "the rescan at the coins' block",
    );
    mined(&engine, &session, id, TIP + 1, vec![w.clone()]);
    assert!(in_history(&session, id, w.txid()), "the rescan records W");
    assert!(session.hub.rescan_held(&id).is_empty(), "B's hold is back");
    // Key-wallet keeps the funding record the batch gave it, so the rescan
    // does not give B back in this session: B is missing, never counted
    // twice.
    kept_out(
        &engine,
        &session,
        id,
        &[(a, "A")],
        all - 2 * COIN,
        "the rescan is back",
    );
    let session = reopen(&engine, session);
    kept_out(&engine, &session, id, &[(a, "A")], all - COIN, "reopened");
    assert!(spendable(&engine, &session, id, b), "B is offered");
}

/// A recorded rival on B cannot prove A free after A's finalized spend
/// has been pruned from the wallet's observations.
#[test]
fn a_recorded_rival_keeps_the_payment_after_another_spend_was_pruned() {
    let (_dir, engine, session, id, (a, b), paid, p, _) =
        beaten_after_its_winners_spend_was_forgotten();
    let rival = rival(&engine, &session, id, &paid, 1);
    mined(&engine, &session, id, TIP + 2, vec![rival]);
    reconciled(&engine, &session, id);
    assert!(live_in_history(&session, id, p.txid()), "the payment stays");
    assert!(
        session.hub.rescan_held(&id).is_empty(),
        "no input was released for rescan"
    );
    assert_eq!(
        synced(&engine, &session, id),
        TIP + 2,
        "the wallet did not rewind"
    );
    assert!(!spendable(&engine, &session, id, a));
    assert!(!spendable(&engine, &session, id, b));
}

/// The mark of a payment this app sent, mined in a session that ended
/// before its ChainLock, goes at a load whose header chain holds its block
/// and the block of the wallet's ChainLock. Before that it stays, at a load
/// with no header known too; a pending one's stays.
#[test]
fn a_payment_mark_goes_at_a_load_whose_header_chain_proves_it_chainlocked() {
    let (_dir, engine, session, id) = funded_wallet();
    let mined_one = send(&engine, &session, id, CoinSource::Any, COIN, false);
    mempool(&engine, &session, id, &mined_one);
    let pending = send(&engine, &session, id, CoinSource::Any, COIN, false);
    mempool(&engine, &session, id, &pending);
    assert_eq!(
        sent_marks(&session, id),
        BTreeSet::from([mined_one.txid(), pending.txid()])
    );
    mined(&engine, &session, id, TIP + 1, vec![mined_one.clone()]);

    let session = reopen(&engine, session);
    assert_eq!(
        sent_marks(&session, id),
        BTreeSet::from([mined_one.txid(), pending.txid()])
    );
    let block = super::block_with(vec![mined_one.clone()]).block_hash();
    super::own_spend_disk_tests::chain_lock(&engine, &session, id, TIP + 1, block);
    let session = reopen(&engine, session);
    assert_eq!(
        sent_marks(&session, id),
        BTreeSet::from([mined_one.txid(), pending.txid()]),
        "no header known at the load"
    );
    engine.block_on(session.unload_wallet(id)).unwrap();
    super::own_spend_disk_tests::header_chain(&session, &[(TIP + 1, block)]);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(sent_marks(&session, id), BTreeSet::from([pending.txid()]));
}

/// The wallet's own ChainLock at a mined payment's height names another
/// block (a reorg replaced the payment's, and the store keeps no reorg):
/// its mark stays.
#[test]
fn a_payment_mark_stays_when_the_chainlock_names_another_block() {
    let (_dir, engine, session, id) = funded_wallet();
    let payment = send(&engine, &session, id, CoinSource::Any, COIN, false);
    mempool(&engine, &session, id, &payment);
    mined(&engine, &session, id, TIP + 1, vec![payment.clone()]);
    let other = super::block_with(vec![foreign()]).block_hash();
    assert_ne!(other, super::block_with(vec![payment.clone()]).block_hash());
    super::own_spend_disk_tests::chain_lock(&engine, &session, id, TIP + 1, other);

    let session = reopen(&engine, session);
    assert!(sent_marks(&session, id).contains(&payment.txid()));
}

/// Another wallet's ChainLock of a mined payment's own block, applied while
/// the payment's wallet was closed: the wallet opened again in the session
/// keeps the payment's mark, as its own ChainLock is the only evidence.
#[test]
fn a_chainlock_another_wallet_applied_keeps_a_payment_mark() {
    let (_dir, engine, session, id) = funded_wallet();
    let payment = send(&engine, &session, id, CoinSource::Any, COIN, false);
    mempool(&engine, &session, id, &payment);
    mined(&engine, &session, id, TIP + 1, vec![payment.clone()]);
    let other = second_wallet(&engine, &session);
    engine.block_on(session.unload_wallet(id)).unwrap();
    let block = super::block_with(vec![payment.clone()]).block_hash();
    super::own_spend_disk_tests::chain_lock(&engine, &session, other, TIP + 1, block);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert!(sent_marks(&session, id).contains(&payment.txid()));
}

/// #170 case 17 guard: a payment's mark names every coin it spends, all of
/// them the wallet's.
#[test]
fn a_payments_mark_names_each_coin_it_spends() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let coins = BTreeSet::from([OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1)]);
    let source = CoinSource::Outpoints(coins.iter().copied().collect());
    let tx = send(&engine, &session, id, source, COIN * 3 / 2, false);
    let (sent, read) = crate::tx_actions::load_sent(&session.live().unwrap().appdb, id);
    assert!(read);
    assert_eq!(sent.get(&tx.txid()).map(|m| &m.coins), Some(&coins));
    assert_eq!(
        sent[&tx.txid()].tx.as_ref(),
        Some(&tx),
        "the mark holds the payment"
    );
}

fn held(engine: &Engine, session: &NetworkSession, id: WalletId) -> BTreeSet<OutPoint> {
    coins(engine, session, id)
        .into_iter()
        .map(|c| c.0)
        .collect()
}

/// Whether wallet.sqlite holds `outpoint` as an unspent coin of `id`. The
/// store keys a coin by its outpoint in bincode varint: the txid's length,
/// the txid, then the vout (one byte below 251).
fn stored_unspent(session: &NetworkSession, id: WalletId, outpoint: OutPoint) -> bool {
    stored_spent(session, id, outpoint) == Some(false)
}

/// wallet.sqlite's `spent` flag of `outpoint` for `id`; `None` without a row.
fn stored_spent(session: &NetworkSession, id: WalletId, outpoint: OutPoint) -> Option<bool> {
    use platform_wallet::changeset::PlatformWalletPersistence;
    session.live().unwrap().persister.flush(id.0).unwrap();
    stored_spent_at(
        &session.data_dir().join(crate::session::WALLET_DB_FILE),
        id,
        outpoint,
    )
}

/// [`stored_spent`] read from the wallet store at `db`, with no session.
fn stored_spent_at(db: &std::path::Path, id: WalletId, outpoint: OutPoint) -> Option<bool> {
    use rusqlite::OptionalExtension;
    assert!(outpoint.vout < 251);
    let key: Vec<u8> = (std::iter::once(32))
        .chain(outpoint.txid.to_byte_array())
        .chain([outpoint.vout as u8])
        .collect();
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    conn.query_row(
        "SELECT spent FROM core_utxos WHERE wallet_id = ?1 AND outpoint = ?2",
        rusqlite::params![&id.0[..], key],
        |r| r.get::<_, bool>(0),
    )
    .optional()
    .unwrap()
}

/// A payment of A and B without change (one with change goes when it is
/// beaten, #170 case 3) beaten on A by another device's spend mined after
/// a restart, after the funding block; the next restart replays both
/// blocks, which credit B, stored unspent. Returns B, the coins then held
/// and the winner.
fn beaten_payment_with_its_other_coin_back() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    OutPoint,
    BTreeSet<OutPoint>,
    Txid,
) {
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        2 * COIN,
        true,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);

    let session = reopen(&engine, session);
    let winner = rival(&engine, &session, id, &paid, 0);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    wait_stored(&session, id, &[winner.txid()]);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    let held = held(&engine, &session, id);
    assert!(held.contains(&b) && !held.contains(&a), "{held:?}");
    eventually("B stored unspent", || stored_unspent(&session, id, b));
    assert!(sent_marks(&session, id).contains(&payment.txid()));
    (dir, engine, session, id, b, held, winner.txid())
}

/// The payment above, its winner's record unreadable at a wallet load
/// (the history load's read, or the read of the stored spends before the
/// wallet loads): the load claims nothing, so B stays held, counted and
/// stored unspent; the next clean load sees the payment beaten.
fn a_load_missing_the_winner_keeps_the_coin_back(stored_read: bool) {
    let (_dir, engine, session, id, b, held, winner) = beaten_payment_with_its_other_coin_back();
    engine.block_on(session.unload_wallet(id)).unwrap();
    {
        let mut unreadable = session.hub.unreadable_record.lock().unwrap();
        match stored_read {
            false => unreadable.0 = Some(winner),
            true => unreadable.1 = Some(winner),
        }
    }
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_holds(&engine, &session, id, &held, "the winner unread");
    assert!(stored_unspent(&session, id, b), "the winner unread");

    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &held, "a clean load after it");
    assert!(stored_unspent(&session, id, b), "a clean load after it");
}

#[test]
fn a_history_load_missing_the_winner_keeps_the_coin_a_beaten_payment_spent() {
    a_load_missing_the_winner_keeps_the_coin_back(false);
}

#[test]
fn a_stored_spends_read_missing_the_winner_keeps_the_coin_a_beaten_payment_spent() {
    a_load_missing_the_winner_keeps_the_coin_back(true);
}

/// A load that cannot read one stored record still claims the payment from
/// its sent mark (#1221): the funding block does not credit the coins the
/// payment spent, and a later clean load keeps them claimed.
#[test]
fn a_load_with_an_unreadable_record_keeps_the_payments_coins_out() {
    let _gate = fault_gate();
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let other = funding(8, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &other);
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[other.txid(), payment.txid()]);

    crate::history_ops::FAULT_HITS.store(0, std::sync::atomic::Ordering::Relaxed);
    engine.block_on(session.unload_wallet(id)).unwrap();
    *session.hub.unreadable_record.lock().unwrap() = (Some(other.txid()), Some(other.txid()));
    engine.block_on(session.load_wallet(id)).unwrap();
    assert!(
        crate::history_ops::FAULT_HITS.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the unreadable record was read"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    let partial = held(&engine, &session, id);
    assert!(
        !partial.contains(&a) && !partial.contains(&b),
        "claimed despite the unread record: {partial:?}"
    );

    let session = reopen(&engine, session);
    let clean = held(&engine, &session, id);
    assert!(
        !clean.contains(&a) && !clean.contains(&b),
        "still claimed: {clean:?}"
    );
    assert_holds(&engine, &session, id, &clean, "a clean load");
}

/// A payment of the wallet's coin A, sent and stored unmined; returns
/// it with A and the funding transaction.
fn pending_payment_of_one_coin() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    OutPoint,
    Transaction,
) {
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    (dir, engine, session, id, payment, a, paid)
}

fn reset_faults() {
    crate::history_ops::FAULT_HITS.store(0, std::sync::atomic::Ordering::Relaxed);
    *crate::history_ops::FORCE_UNREADABLE.lock().unwrap() = None;
    *crate::history_ops::FAIL_SENT_MARKS.lock().unwrap() = None;
}

/// Holds [`crate::history_ops::FAULT_GATE`] for the rest of the test.
fn fault_gate() -> std::sync::MutexGuard<'static, ()> {
    crate::history_ops::FAULT_GATE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

fn faults_hit() -> bool {
    crate::history_ops::FAULT_HITS.load(std::sync::atomic::Ordering::Relaxed) > 0
}

/// Shortens `txid`'s stored key so the listing cannot name it (#1220).
fn shorten_txid(session: &NetworkSession, txid: Txid) {
    let path = session.data_dir().join(crate::session::WALLET_DB_FILE);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    let n = conn
        .execute(
            "UPDATE core_transactions SET txid = x'aa' WHERE txid = ?1",
            [txid.as_byte_array().as_slice()],
        )
        .unwrap();
    assert_eq!(n, 1, "the winner's row was shortened");
}

fn refused(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, source: CoinSource) {
    let err = engine
        .block_on(session.max_spendable(id, source, crate::send::FeeMode::PerKb(1_000)))
        .unwrap_err();
    let text = err.to_string();
    match err {
        crate::EngineError::Send(crate::send::SendFailure::RecordUnreadable) => {}
        other => panic!("expected a restart refusal, got {other}"),
    }
    assert!(text.contains("open it again"), "{text}");
}

/// #1221: the payment's own record cannot be read. Its coin stays out of the
/// balance and of selection after the funding block is scanned, a send of
/// it is refused, and a coin credited in the session is in the store after
/// the next open. `later` opens the wallet again in the same session.
fn unreadable_payment_keeps_its_coin(later: bool) {
    let _gate = fault_gate();
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    reset_faults();
    *crate::history_ops::FORCE_UNREADABLE.lock().unwrap() = Some((
        session.data_dir().join(crate::session::WALLET_DB_FILE),
        payment.txid(),
    ));
    let session = match later {
        true => {
            engine.block_on(session.unload_wallet(id)).unwrap();
            engine.block_on(session.load_wallet(id)).unwrap();
            session
        }
        false => reopen(&engine, session),
    };
    assert!(faults_hit(), "the unreadable record was read");
    assert!(
        !held(&engine, &session, id).contains(&a),
        "the payment's coin is claimed from its mark"
    );
    mined(&engine, &session, id, TIP, vec![paid]);
    assert!(
        !held(&engine, &session, id).contains(&a),
        "still claimed after the funding block"
    );
    refused(&engine, &session, id, CoinSource::Outpoints(vec![a]));
    let gift = funding(9, &[fresh_address(&engine, &session, id)], COIN);
    let gift_coin = OutPoint::new(gift.txid(), 0);
    mempool(&engine, &session, id, &gift);
    wait_stored(&session, id, &[gift.txid()]);
    *crate::history_ops::FORCE_UNREADABLE.lock().unwrap() = None;
    let session = reopen(&engine, session);
    assert!(
        stored_unspent(&session, id, gift_coin),
        "the coin credited in that session is in the store"
    );
    assert!(!held(&engine, &session, id).contains(&a));
}

#[test]
fn an_unreadable_payment_record_keeps_its_coin_when_the_wallet_is_opened_later() {
    unreadable_payment_keeps_its_coin(true);
}

#[test]
fn an_unreadable_payment_record_keeps_its_coin_at_session_open() {
    unreadable_payment_keeps_its_coin(false);
}

/// #1221: the sent marks cannot be read. Nothing is sent until a restart,
/// and the injected fault is the reason.
#[test]
fn a_database_error_while_reading_marks_refuses_sends() {
    let _gate = fault_gate();
    let (_dir, engine, session, id, _payment, a, _paid) = pending_payment_of_one_coin();
    reset_faults();
    *crate::history_ops::FAIL_SENT_MARKS.lock().unwrap() =
        Some(session.data_dir().join(crate::session::WALLET_DB_FILE));
    let session = reopen(&engine, session);
    assert!(faults_hit(), "the mark read failed");
    assert!(
        (session.hub.history).read_wallet(&id, |h| h.marks_unread),
        "the load recorded the failed mark read"
    );
    refused(&engine, &session, id, CoinSource::Outpoints(vec![a]));
    refused(&engine, &session, id, CoinSource::Any);
}

/// #1220: the mined winner's stored key is one byte. The history load (what
/// a session open and a wallet opened later both run) restores no claim, so
/// the other coin the payment spent stays counted. The wallet stays loaded:
/// re-reading that key through the persister is a separate failure.
fn a_short_txid_restores_no_claim(session_open: bool) {
    let _gate = fault_gate();
    let (_dir, engine, session, id, b, _held_before, winner) =
        beaten_payment_with_its_other_coin_back();
    reset_faults();
    shorten_txid(&session, winner);
    if session_open {
        engine.block_on(session.load_history()).unwrap();
    } else {
        engine.block_on(session.load_history_for(vec![id])).unwrap();
    }
    assert!(faults_hit(), "the short key was noticed");
    assert!(
        (session.hub.history).read_wallet(&id, |h| h.listing_gap),
        "the listing is incomplete"
    );
    assert!(
        held(&engine, &session, id).contains(&b),
        "no claim: the other coin stays counted"
    );
    assert!(
        stored_unspent(&session, id, b),
        "the other coin is not stored spent"
    );
}

#[test]
fn a_short_txid_restores_no_claim_when_the_wallet_is_opened_later() {
    a_short_txid_restores_no_claim(true);
}

#[test]
fn a_short_txid_restores_no_claim_at_session_open() {
    a_short_txid_restores_no_claim(false);
}

fn try_abandon(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txid: Txid,
) -> Result<BTreeSet<Txid>, crate::EngineError> {
    let s = Arc::clone(session);
    engine.block_on(session.on_runtime(async move {
        let manager = s.manager()?;
        s.abandon_inner(&manager, id, txid).await
    }))
}

fn abandoned_marks(session: &NetworkSession, id: WalletId) -> BTreeSet<Txid> {
    (crate::tx_actions::load_abandoned(&session.live().unwrap().appdb, id)
        .0
        .copies)
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

#[test]
fn an_abandon_refuses_a_payment_mined_in_another_loaded_wallet() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let other = second_wallet(&engine, &session);
    let address = fresh_address(&engine, &session, other);
    let a = OutPoint::new(paid.txid(), 0);
    let payment = super::own_spend_disk_tests::send_to(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        &address.to_string(),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    mined(&engine, &session, other, TIP, vec![payment.clone()]);
    let txid = payment.txid();
    assert!(
        session
            .hub
            .history
            .get(&id, &txid)
            .unwrap()
            .context
            .block_info()
            .is_none()
    );
    assert!(
        session
            .hub
            .history
            .get(&other, &txid)
            .unwrap()
            .context
            .block_info()
            .is_some()
    );

    assert!(matches!(
        try_abandon(&engine, &session, id, txid),
        Err(crate::EngineError::TxActionRefused(
            crate::tx_actions::TxActionRefusal::Confirmed
        ))
    ));
    assert!(!abandoned_marks(&session, id).contains(&txid));
    assert!(!held(&engine, &session, id).contains(&a));
}

/// #170 case 7: an abandon writes its abandoned marks durably before it is
/// applied. When that write fails the abandon is refused with nothing
/// changed: the payment stays stored and pending and keeps its claim on A
/// across a restart, so A is never released while no mark says so.
#[test]
fn a_failed_abandoned_mark_write_refuses_the_abandon() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    session
        .hub
        .fail_abandon_mark
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(
        !session
            .hub
            .fail_abandon_mark
            .load(std::sync::atomic::Ordering::SeqCst),
        "the fault was hit"
    );
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.flush(id.0).unwrap();
    assert!(
        persister.get_core_tx_record(id.0, &txid).unwrap().is_some(),
        "the record stays stored"
    );
    drop(persister);
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| !e.is_abandoned()),
        "the payment stays pending"
    );
    assert!(abandoned_marks(&session, id).is_empty());

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid]);
    assert!(!held(&engine, &session, id).contains(&a), "A stays claimed");
    assert!(sent_marks(&session, id).contains(&txid));
}

/// The marks are durable before the sweep that removes the payment's
/// record: an abandon whose sweep fails after them (as a crash between the
/// two writes leaves it) loads abandoned at the next start, claims nothing,
/// and the funding block scanned again credits A.
#[test]
fn an_abandon_whose_sweep_fails_after_its_mark_loads_abandoned() {
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    session
        .hub
        .fail_abandon_sweep
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(
        !session
            .hub
            .fail_abandon_sweep
            .load(std::sync::atomic::Ordering::SeqCst),
        "the fault was hit"
    );
    assert_eq!(abandoned_marks(&session, id), BTreeSet::from([txid]));

    let session = reopen(&engine, session);
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| e.is_abandoned()),
        "the payment loads abandoned"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert!(held(&engine, &session, id).contains(&a), "A is credited");
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "its change is not credited",
    );
}

#[test]
fn an_interrupted_abandon_keeps_the_pending_parent_output_spent() {
    let (_dir, engine, session, id, _) = wallet_funded_unmined();
    let parent = send(&engine, &session, id, CoinSource::Any, COIN / 2, false);
    mempool(&engine, &session, id, &parent);
    let change = change_of(&parent, &own_scripts(&engine, &session, id));
    let child = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![change]),
        COIN / 4,
        false,
    );
    mempool(&engine, &session, id, &child);
    wait_stored(&session, id, &[parent.txid(), child.txid()]);
    assert_eq!(stored_spent(&session, id, change), Some(true));

    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, child.txid()).is_err());
    assert!(abandon_marked(&session, id, child.txid()));
    let session = reopen(&engine, session);
    assert!(!record_stored(&session, id, child.txid()));
    assert_eq!(stored_spent(&session, id, change), Some(true));
    assert!(!spendable(&engine, &session, id, change));
}

#[test]
fn an_interrupted_abandon_keeps_the_coin_if_another_wallet_stored_the_payment_mined() {
    use super::own_spend_disk_tests::send_to;

    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let p = send_to(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        &to,
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let txid = p.txid();
    wait_stored(&session, id, &[txid]);
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(abandon_marked(&session, id, txid));

    mined(&engine, &session, other, TIP + 1, vec![p]);
    eventually("the recipient stores the mined payment", || {
        use platform_wallet::changeset::PlatformWalletPersistence;
        (session.live().unwrap().persister)
            .get_core_tx_record(other.0, &txid)
            .unwrap()
            .is_some_and(|r| r.context.block_info().is_some())
    });
    finish_now(&session, id).unwrap();
    assert!(record_stored(&session, id, txid));
    assert_eq!(stored_spent(&session, id, a), Some(true));
    assert!(!spendable(&engine, &session, id, a));
}

/// Blocks by height.
type Blocks = Vec<(u32, Vec<Transaction>)>;

/// Once the open's rescan is back over `rescan`'s blocks, `a` stays
/// spent: the balance counts it in no bucket (it stays at most
/// `total`, with the payment's change pending or counted), and neither
/// coin control, Max nor Send takes it.
fn assert_spent_coin_out(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    a: OutPoint,
    total: u64,
    rescan: &[(WalletId, Blocks)],
    when: &str,
) {
    use super::own_spend_disk_tests::{Accept, prepare};
    // The abandon's rewind resumes at the open: Send waits for it.
    engine.block_on(session.cancel_rescan()).unwrap();
    rescan_from_birth(engine, session);
    for (wallet, blocks) in rescan {
        for (height, txs) in blocks {
            if *height > synced(engine, session, *wallet) {
                mined(engine, session, *wallet, *height, txs.clone());
            }
        }
    }
    eventually("the rescan is back", || {
        session.rescan_progress().unwrap().is_none()
    });
    reconciled(engine, session, id);
    let balance = balances(session, id).total;
    assert!(balance <= total, "balance {when}: {balance} > {total}");
    assert!(
        !held(engine, session, id).contains(&a),
        "a is unspent {when}"
    );
    assert!(!spendable(engine, session, id, a), "coin control {when}");
    let fee = crate::send::FeeMode::PerKb(1_000);
    let max = (engine.block_on(session.max_spendable(id, CoinSource::Any, fee))).unwrap();
    for (amount, subtract_fee, what) in [(max, true, "Max"), (COIN / 2, false, "Send")] {
        let (_draft, prepared) = prepare(
            engine,
            session,
            id,
            CoinSource::Any,
            amount,
            subtract_fee,
            &Arc::new(Accept::default()),
        );
        let inputs: Vec<OutPoint> = (prepared.unwrap().summary().inputs.iter())
            .map(|i| i.outpoint)
            .collect();
        assert!(!inputs.contains(&a), "{what} {when} spends a: {inputs:?}");
    }
}

/// A's Abandon of P stops after its mark, and another wallet, B, stores
/// only C, mined, which spends P's payment output: the load keeps P and a.
#[test]
fn an_interrupted_abandon_keeps_a_payment_whose_child_another_wallet_stored_mined() {
    use platform_wallet::changeset::PlatformWalletPersistence;

    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let other = second_wallet(&engine, &session);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let txid = p.txid();
    wait_stored(&session, id, &[txid]);
    let total = balances(&session, id).total;
    let own = own_scripts(&engine, &session, id);
    let paid_out = (0u32..)
        .zip(&p.output)
        .find(|(_, o)| !own.contains(&o.script_pubkey))
        .unwrap()
        .0;
    let mut c = foreign();
    c.input[0].previous_output = OutPoint::new(txid, paid_out);
    c.output[0].value = COIN / 4;
    c.output[0].script_pubkey = fresh_address(&engine, &session, other).script_pubkey();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(abandon_marked(&session, id, txid));

    mined(&engine, &session, other, TIP + 1, vec![c.clone()]);
    eventually("the recipient stores the mined child", || {
        (session.live().unwrap().persister)
            .get_core_tx_record(other.0, &c.txid())
            .unwrap()
            .is_some_and(|r| r.context.block_info().is_some())
    });
    assert!(!record_stored(&session, other, txid), "B stores only C");
    let session = reopen(&engine, session);
    assert!(record_stored(&session, id, txid), "P is swept");
    assert_eq!(stored_spent(&session, id, a), Some(true), "a is released");
    let rescan = [
        (
            id,
            vec![(FUNDED_AT, vec![foreign()]), (TIP + 1, vec![foreign()])],
        ),
        (other, vec![(TIP + 1, vec![c])]),
    ];
    assert_spent_coin_out(&engine, &session, id, a, total, &rescan, "after the load");
}

/// The load spares A's marked P that B stores mined: P loads pending, not
/// abandoned, and claims a again, at this restart and the next.
#[test]
fn a_payment_the_load_spares_as_mined_elsewhere_loads_pending_with_its_claim() {
    use super::own_spend_disk_tests::send_to;
    use platform_wallet::changeset::PlatformWalletPersistence;

    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let p = send_to(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        &to,
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let txid = p.txid();
    wait_stored(&session, id, &[txid]);
    let total = balances(&session, id).total;
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(abandon_marked(&session, id, txid));
    let p_mined = p.clone();
    mined(&engine, &session, other, TIP + 1, vec![p]);
    eventually("the recipient stores the mined payment", || {
        (session.live().unwrap().persister)
            .get_core_tx_record(other.0, &txid)
            .unwrap()
            .is_some_and(|r| r.context.block_info().is_some())
    });

    let rescan = [
        (
            id,
            vec![(FUNDED_AT, vec![foreign()]), (TIP + 1, vec![foreign()])],
        ),
        (other, vec![(TIP + 1, vec![p_mined])]),
    ];
    let mut session = session;
    for when in ["after the load", "after the next restart"] {
        session = reopen(&engine, session);
        assert!(record_stored(&session, id, txid), "P is swept {when}");
        let kinds: Vec<_> = (listed_as(&engine, &session, id, txid).into_iter())
            .map(|(kind, _)| kind)
            .collect();
        assert!(
            !kinds.is_empty() && !kinds.contains(&crate::history::TxStatusKind::Abandoned),
            "P lists as {kinds:?} {when}"
        );
        let claim = (session.hub.history).with_wallet(id, |h| h.claimed.get(&a).copied());
        assert_eq!(claim, Some(txid), "P claims a {when}");
        assert_spent_coin_out(&engine, &session, id, a, total, &rescan, when);
    }
}

/// #1210: an interrupted Abandon of P, to a second wallet, marked P's
/// pending child C too, which spends P's change and another coin X. Once
/// the second wallet stores P mined, the load keeps P and C: C may still
/// settle, so X stays spent and is never offered, and C loads pending, not
/// abandoned, so it can be abandoned again.
#[test]
fn an_interrupted_abandon_keeps_the_pending_child_of_a_payment_mined_elsewhere() {
    use super::own_spend_disk_tests::send_to;

    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, x) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let p = send_to(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        &to,
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    let c = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![change, x]),
        COIN,
        false,
    );
    mempool(&engine, &session, id, &c);
    wait_stored(&session, id, &[p.txid(), c.txid()]);
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, p.txid()).is_err());
    assert!(abandon_marked(&session, id, p.txid()));
    assert!(abandon_marked(&session, id, c.txid()), "C is marked with P");

    mined(&engine, &session, other, TIP + 1, vec![p.clone()]);
    eventually("the recipient stores the mined payment", || {
        use platform_wallet::changeset::PlatformWalletPersistence;
        (session.live().unwrap().persister)
            .get_core_tx_record(other.0, &p.txid())
            .unwrap()
            .is_some_and(|r| r.context.block_info().is_some())
    });
    finish_now(&session, id).unwrap();
    assert!(record_stored(&session, id, p.txid()), "P is swept");
    assert!(record_stored(&session, id, c.txid()), "C is swept");
    assert_eq!(stored_spent(&session, id, x), Some(true), "X is released");
    assert!(!abandon_marked(&session, id, c.txid()), "C's mark stays");

    let session = reopen(&engine, session);
    assert!(
        record_stored(&session, id, c.txid()),
        "C is swept at the open"
    );
    assert_eq!(stored_spent(&session, id, x), Some(true), "X is released");
    assert!(
        (session.hub.history.get(&id, &c.txid())).is_some_and(|e| !e.is_abandoned()),
        "C loads abandoned"
    );
    assert!(!held(&engine, &session, id).contains(&x), "X is counted");
    assert!(!spendable(&engine, &session, id, x), "X is offered");
    super::own_spend_disk_tests::start_spv(&engine, &session);
    let extras = (engine.block_on(session.tx_detail_extras(id, c.txid()))).unwrap();
    assert!(extras.can_abandon, "{extras:?}");
}

/// Stores a lock row for `tx` in the wallet store, `verified` or not.
fn store_lock_row(session: &NetworkSession, id: WalletId, tx: &Transaction, verified: bool) {
    use platform_wallet::changeset::PlatformWalletPersistence;
    session.live().unwrap().persister.flush(id.0).unwrap();
    let lock = dashcore::InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..Default::default()
    };
    let blob = bincode::serde::encode_to_vec(&lock, bincode::config::standard()).unwrap();
    let conn = rusqlite::Connection::open(session.data_dir().join(crate::session::WALLET_DB_FILE))
        .unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO core_instant_locks (wallet_id, txid, islock_blob, verified) \
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![&id.0[..], AsRef::<[u8]>::as_ref(&tx.txid()), blob, verified],
    )
    .unwrap();
}

/// A payment whose Abandon stopped after its mark, with a lock row of it
/// stored `verified` or not, after a restart with the SPV running.
fn interrupted_abandon_with_a_lock_row(
    verified: bool,
) -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    OutPoint,
) {
    let (dir, engine, session, id, payment, a, _paid) = pending_payment_of_one_coin();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, payment.txid()).is_err());
    assert!(abandon_marked(&session, id, payment.txid()));
    store_lock_row(&session, id, &payment, verified);
    let session = reopen(&engine, session);
    super::own_spend_disk_tests::start_spv(&engine, &session);
    (dir, engine, session, id, payment, a)
}

/// #859: an interrupted Abandon of a payment whose only lock row is stored
/// unverified, as V023 leaves every lock stored before it: the lock may be
/// valid, so the open's sweep keeps the payment and its coin stays spent.
/// Its marks go, so it isn't listed abandoned while it holds its coin, and
/// Abandon is offered again: the way out.
#[test]
fn an_interrupted_abandon_under_an_unverified_lock_loads_pending_with_abandon_offered() {
    let (_dir, engine, session, id, payment, a) = interrupted_abandon_with_a_lock_row(false);
    let txid = payment.txid();
    assert!(record_stored(&session, id, txid), "the payment is swept");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    assert!(!held(&engine, &session, id).contains(&a), "A is counted");
    assert!(!abandon_marked(&session, id, txid), "the mark stays");
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| !e.is_abandoned()),
        "listed abandoned while its coin stays spent"
    );
    let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
    assert!(extras.can_abandon, "{extras:?}");
    assert!(
        sent_marks(&session, id).contains(&txid),
        "its claim is gone"
    );

    let session = reopen(&engine, session);
    assert!(record_stored(&session, id, txid), "swept at the next open");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    super::own_spend_disk_tests::start_spv(&engine, &session);
    assert_eq!(
        try_abandon(&engine, &session, id, txid).unwrap(),
        BTreeSet::from([txid])
    );
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| e.is_abandoned()),
        "abandoned again"
    );
}

/// #859: the same with the lock row stored verified: the payment stays
/// locked, keeps its coin, and Abandon refuses it.
#[test]
fn an_interrupted_abandon_under_a_verified_lock_keeps_the_payment_locked() {
    let (_dir, engine, session, id, payment, a) = interrupted_abandon_with_a_lock_row(true);
    let txid = payment.txid();
    assert!(record_stored(&session, id, txid), "the payment is swept");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    assert!(
        (session.hub.history.get(&id, &txid))
            .is_some_and(|e| e.instant_locked && !e.is_abandoned()),
        "not listed locked"
    );
    assert!(matches!(
        try_abandon(&engine, &session, id, txid),
        Err(crate::EngineError::TxActionRefused(
            crate::tx_actions::TxActionRefusal::InstantLocked
        ))
    ));
    assert!(!spendable(&engine, &session, id, a), "A is offered");
}

/// An abandoned payment relayed again unlocked by a peer is ignored. Its
/// record can still be stored again while its sent mark stands (the abandon
/// sweeps the record, not the mark), as a relay after a restart stores it.
/// A load whose abandoned marks cannot be read claims nothing: its coin
/// stays held and stored unspent, and its sent mark stays.
#[test]
fn a_load_with_an_unreadable_abandoned_mark_claims_nothing() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    let record = (session.live().unwrap().persister)
        .get_core_tx_record(id.0, &payment.txid())
        .unwrap()
        .unwrap();
    abandon(&engine, &session, id, payment.txid());
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.flush(id.0).unwrap();
    assert!(
        (persister.get_core_tx_record(id.0, &payment.txid()).unwrap()).is_none(),
        "the abandon swept the record"
    );
    drop(persister);
    assert!(sent_marks(&session, id).contains(&payment.txid()));
    let relayed = payment.clone();
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            let result = wm.process_mempool_transaction(&relayed, None).await;
            assert!(
                !result.is_relevant,
                "the relay of the abandoned payment is ignored"
            );
        })
    });
    assert!(
        (session.live().unwrap().persister)
            .get_core_tx_record(id.0, &payment.txid())
            .unwrap()
            .is_none(),
        "the ignored relay stores nothing"
    );
    assert!(
        (session.hub.history.get(&id, &payment.txid())).is_none_or(|e| e.is_abandoned()),
        "the ignored relay is not live in the history"
    );
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            records: vec![record],
            ..Default::default()
        },
    );
    wait_stored(&session, id, &[payment.txid()]);
    eventually("A stored unspent", || stored_unspent(&session, id, a));
    let (scope, key) = (id.to_string(), format!("abandoned:{}", payment.txid()));
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let (_, mark) = (appdb.settings_with_prefix(&scope, &key).unwrap().pop()).unwrap();
    appdb.set_setting(&scope, &key, Some("00")).unwrap();
    drop(appdb);

    let session = reopen(&engine, session);
    let partial = held(&engine, &session, id);
    assert!(partial.contains(&a), "not dropped: {partial:?}");
    let waiting = BTreeSet::from([a]);
    assert_holds_waiting(&engine, &session, id, &partial, &waiting, "the mark unread");
    assert!(stored_unspent(&session, id, a), "not stored spent");
    assert!(sent_marks(&session, id).contains(&payment.txid()));

    (session.live().unwrap().appdb)
        .set_setting(&scope, &key, Some(&mark))
        .unwrap();
    let session = reopen(&engine, session);
    assert!(held(&engine, &session, id).contains(&a));
    assert!(stored_unspent(&session, id, a));
    assert!(sent_marks(&session, id).contains(&payment.txid()));
}

fn paid_outputs(paid: &Transaction) -> BTreeSet<OutPoint> {
    (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .collect()
}

fn fail_the_next_sweep(session: &NetworkSession) {
    (session.hub.fail_abandon_sweep).store(true, std::sync::atomic::Ordering::SeqCst);
}

/// An abandon whose sweep is not stored in the session: key-wallet dropped
/// the payment in memory, so its change C is neither held nor offered, and
/// the payment stays listed pending with Abandon offered. After a restart
/// the load stores the sweep: C stays out and A comes back.
#[test]
fn an_abandon_whose_sweep_fails_offers_no_change_in_the_session() {
    let (_dir, engine, session, id, payment, _a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    let c = change_of(&payment, &own_scripts(&engine, &session, id));
    let probe = |session: &Arc<NetworkSession>| {
        super::own_spend_disk_tests::spendable_for(&engine, session, id, c, COIN / 10)
    };
    assert!(probe(&session), "C isn't offered before the Abandon");
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert!(!held(&engine, &session, id).contains(&c), "C is held");
    assert!(!probe(&session), "C is offered");
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| !e.is_abandoned()),
        "listed pending in the session"
    );
    let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
    assert!(extras.can_abandon, "{extras:?}");

    let session = reopen(&engine, session);
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| e.is_abandoned()),
        "abandoned after the restart"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "after a restart",
    );
}

/// Abandon again after a sweep that was not stored stores it: the record
/// and C are gone, and A comes back once its funding is scanned.
#[test]
fn abandoning_again_after_a_failed_sweep_stores_it() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let (_dir, engine, session, id, payment, _a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    let c = change_of(&payment, &own_scripts(&engine, &session, id));
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    assert_eq!(
        try_abandon(&engine, &session, id, txid).unwrap(),
        BTreeSet::from([txid])
    );
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.flush(id.0).unwrap();
    assert!(
        persister.get_core_tx_record(id.0, &txid).unwrap().is_none(),
        "the record is swept"
    );
    drop(persister);
    assert_eq!(stored_spent(&session, id, c), None, "C stays stored");
    assert!(
        (session.hub.history.get(&id, &txid)).is_some_and(|e| e.is_abandoned()),
        "listed abandoned"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "abandoned again, then scanned",
    );
}

/// The load sweeps only payments marked abandoned: a pending payment E
/// beside an abandoned one whose sweep was not stored keeps its record and
/// its change.
#[test]
fn the_load_sweeps_only_payments_marked_abandoned() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let pay = |coin| {
        send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(vec![coin]),
            COIN / 2,
            false,
        )
    };
    let (d, e) = (pay(a), pay(b));
    mempool(&engine, &session, id, &d);
    mempool(&engine, &session, id, &e);
    wait_stored(&session, id, &[d.txid(), e.txid()]);
    let own = own_scripts(&engine, &session, id);
    let (cd, ce) = (change_of(&d, &own), change_of(&e, &own));
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, d.txid()).is_err());

    let session = reopen(&engine, session);
    assert!(
        (session.live().unwrap().persister)
            .get_core_tx_record(id.0, &d.txid())
            .unwrap()
            .is_none(),
        "D's record is swept"
    );
    assert!(
        !held(&engine, &session, id).contains(&cd),
        "D's change is held"
    );
    assert!(
        (session.hub.history.get(&id, &d.txid())).is_some_and(|x| x.is_abandoned()),
        "D loads abandoned"
    );
    assert!(
        (session.hub.history.get(&id, &e.txid())).is_some_and(|x| !x.is_abandoned()),
        "E stays pending"
    );
    let persister = Arc::clone(&session.live().unwrap().persister);
    assert!(
        persister
            .get_core_tx_record(id.0, &e.txid())
            .unwrap()
            .is_some(),
        "E's record stays stored"
    );
    drop(persister);
    assert!(
        held(&engine, &session, id).contains(&ce),
        "E's change stays"
    );
}

/// A payment abandoned and then mined anyway (Abandon is local) counts
/// again: the load leaves it, so its coins stay spent, its change stays and
/// it is listed confirmed after a restart.
#[test]
fn a_payment_abandoned_and_then_mined_is_left_by_the_load() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    abandon(&engine, &session, id, p.txid());
    mined(
        &engine,
        &session,
        id,
        TIP + 1,
        vec![paid.clone(), p.clone()],
    );
    wait_stored(&session, id, &[p.txid()]);
    let change = change_of(&p, &own_scripts(&engine, &session, id));

    let session = reopen(&engine, session);
    let coins = held(&engine, &session, id);
    assert!(
        !coins.contains(&a) && !coins.contains(&b),
        "spent coins credited: {coins:?}"
    );
    assert!(coins.contains(&change), "its change is gone: {coins:?}");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    assert!(
        (session.hub.history.get(&id, &p.txid()))
            .is_some_and(|e| e.context.block_info().is_some() && !e.is_abandoned()),
        "listed confirmed"
    );
}

/// The same for a payment abandoned and then relayed with its InstantSend
/// lock after a reload: the load leaves it.
#[test]
fn a_payment_abandoned_and_then_locked_is_left_by_the_load() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    abandon(&engine, &session, id, p.txid());
    let session = reopen(&engine, session);
    // The abandon survived the restart, so a plain relay is not counted.
    // The InstantSend lock settles it and the payment counts again.
    relay(&engine, &session, id, &p);
    instant_lock(&engine, &session, id, &p);
    wait_stored_locked(&session, id, p.txid());
    let change = change_of(&p, &own_scripts(&engine, &session, id));

    let session = reopen(&engine, session);
    let coins = held(&engine, &session, id);
    assert!(!coins.contains(&a), "A credited: {coins:?}");
    assert!(coins.contains(&change), "its change is gone: {coins:?}");
    assert!(
        (session.hub.history.get(&id, &p.txid())).is_some_and(|e| !e.is_abandoned()),
        "listed abandoned"
    );
    assert!(
        (session.hub.history.get(&id, &p.txid())).is_some_and(|e| e.instant_locked),
        "its InstantSend lock is gone"
    );
}

/// A payment abandoned and then locked, whose Abandon mark's saved copy is
/// damaged, keeps the claim of its sent mark while the store holds it: after
/// a restart and a scan of its funding block, A is neither offered nor
/// counted.
#[test]
fn a_locked_payment_whose_abandon_mark_is_damaged_keeps_its_coin_out() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    abandon(&engine, &session, id, p.txid());
    let session = reopen(&engine, session);
    relay(&engine, &session, id, &p);
    instant_lock(&engine, &session, id, &p);
    wait_stored_locked(&session, id, p.txid());
    (session.live().unwrap().appdb)
        .set_setting(
            &id.to_string(),
            &format!("abandoned:{}", p.txid()),
            Some("zz"),
        )
        .unwrap();

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    let coins = held(&engine, &session, id);
    assert!(!coins.contains(&a), "A is counted: {coins:?}");
}

/// D spends A and B, stored and pending, its Abandon marked but its sweep
/// not stored; E, stored in `context`, spends B too.
#[allow(clippy::type_complexity)]
fn half_done_beside_a_spender_of_b(
    context: key_wallet::transaction_checking::TransactionContext,
) -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    Transaction,
    Transaction,
    OutPoint,
    OutPoint,
) {
    use key_wallet::account::{AccountType, StandardAccountType};
    use key_wallet::managed_account::transaction_record::{
        TransactionDirection, TransactionRecord,
    };
    use key_wallet::transaction_checking::transaction_router::TransactionType;
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let d = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &d);
    wait_stored(&session, id, &[d.txid()]);
    let e = foreign_winner(&engine, &session, id, &paid, &[b]);
    let record = TransactionRecord::new(
        e.clone(),
        AccountType::Standard {
            index: 0,
            standard_account_type: StandardAccountType::BIP44Account,
        },
        context,
        TransactionType::Standard,
        TransactionDirection::Outgoing,
        Vec::new(),
        Vec::new(),
        0,
    );
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            records: vec![record],
            ..Default::default()
        },
    );
    wait_stored(&session, id, &[e.txid()]);
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, d.txid()).is_err());
    (dir, engine, session, id, d, e, paid, a, b)
}

/// The load's step itself, on the store as it is (no open, so no startup
/// repair).
fn finish_now(session: &NetworkSession, id: WalletId) -> Result<(), crate::EngineError> {
    let live = session.live().unwrap();
    let db_path = session.data_dir().join(crate::session::WALLET_DB_FILE);
    crate::tx_actions::finish_marked_abandons(&live.persister, &live.appdb, &db_path, &[id])
        .map(drop)
}

pub(super) fn record_stored(session: &NetworkSession, id: WalletId, txid: Txid) -> bool {
    use platform_wallet::changeset::PlatformWalletPersistence;
    (session.live().unwrap().persister)
        .get_core_tx_record(id.0, &txid)
        .unwrap()
        .is_some()
}

/// The load's sweep of D leaves B spent when a stored mined E spends it
/// too, and releases A. The store itself refuses that release (its
/// surviving-claims check).
#[test]
fn the_load_sweep_keeps_a_coin_a_stored_mined_payment_spends() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let mined =
        TransactionContext::InBlock(BlockInfo::new(TIP, dashcore::BlockHash::all_zeros(), 0));
    let (_dir, _engine, session, id, d, _e, _, a, b) = half_done_beside_a_spender_of_b(mined);
    finish_now(&session, id).unwrap();
    assert!(!record_stored(&session, id, d.txid()), "D is not swept");
    assert!(stored_unspent(&session, id, a), "A is not released");
    assert_eq!(stored_spent(&session, id, b), Some(true), "B was released");
}

/// The same with E stored pending: the store does not keep B for a pending
/// spender, the sweep's own check does.
#[test]
fn the_load_sweep_keeps_a_coin_a_stored_pending_payment_spends() {
    use key_wallet::transaction_checking::TransactionContext;
    let (_dir, _engine, session, id, d, _e, _, a, b) =
        half_done_beside_a_spender_of_b(TransactionContext::Mempool);
    finish_now(&session, id).unwrap();
    assert!(!record_stored(&session, id, d.txid()), "D is not swept");
    assert!(stored_unspent(&session, id, a), "A is not released");
    assert_eq!(stored_spent(&session, id, b), Some(true), "B was released");
}

/// E's record does not read back: the sweep cannot tell whether E spends
/// B, so it fails and changes nothing (the load fails).
#[test]
fn the_load_sweep_fails_when_another_stored_record_does_not_read_back() {
    use key_wallet::transaction_checking::TransactionContext;
    let (_dir, _engine, session, id, d, e, _, _a, b) =
        half_done_beside_a_spender_of_b(TransactionContext::Mempool);
    corrupt_record(&session, id, e.txid());
    assert!(finish_now(&session, id).is_err(), "the sweep went ahead");
    assert!(record_stored(&session, id, d.txid()), "D is not kept");
    assert_eq!(stored_spent(&session, id, b), Some(true), "B was released");
}

#[test]
fn an_abandon_rescan_and_restart_keep_a_coin_with_a_surviving_spender_out() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    let mined_context =
        TransactionContext::InBlock(BlockInfo::new(TIP + 1, dashcore::BlockHash::all_zeros(), 0));
    for context in [TransactionContext::Mempool, mined_context] {
        let mined_spender = context.block_info().is_some();
        let (_dir, engine, session, id, _, spender, paid, _, b) =
            half_done_beside_a_spender_of_b(context);
        if !mined_spender {
            let txid = spender.txid();
            set_mark(&session, id, &format!("sent:{txid}"), &b.to_string());
            set_mark(
                &session,
                id,
                &format!("senttx:{txid}"),
                &dashcore::consensus::encode::serialize_hex(&spender),
            );
        }
        let session = reopen(&engine, session);
        assert!(
            !held(&engine, &session, id).contains(&b),
            "reopened (mined: {mined_spender})"
        );
        engine.block_on(session.cancel_rescan()).unwrap();
        rescan_from_birth(&engine, &session);
        let mut chain = vec![(TIP, vec![paid])];
        if mined_spender {
            chain.push((TIP + 1, vec![spender]));
        }
        filter_scan(&engine, &session, id, &chain);
        reconciled(&engine, &session, id);
        assert!(
            !held(&engine, &session, id).contains(&b),
            "rescanned (mined: {mined_spender})"
        );
        assert!(
            !spendable(&engine, &session, id, b),
            "rescanned (mined: {mined_spender})"
        );
        let session = reopen(&engine, session);
        assert!(
            !held(&engine, &session, id).contains(&b),
            "rescanned and reopened (mined: {mined_spender})"
        );
        assert!(
            !spendable(&engine, &session, id, b),
            "rescanned and reopened (mined: {mined_spender})"
        );
    }
}

/// A wallet this start leaves closed is swept when it is opened, not at
/// the start: a sweep it cannot finish fails its Open only, the start opens
/// the other wallet, and Open again sweeps it.
#[test]
fn a_closed_wallets_unfinished_sweep_fails_only_its_open() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, payment.txid()).is_err());
    let other = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong".to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(super::BIRTH),
                ..Default::default()
            },
        ))
        .unwrap();
    engine
        .block_on(session.set_load_on_startup(id, false))
        .unwrap();
    crate::tx_actions::finish_fault::arm(&session.data_dir().join(crate::session::WALLET_DB_FILE));

    let session = reopen(&engine, session);
    let states = session.wallet_load_states().unwrap();
    assert!(
        (states.iter()).any(|w| w.wallet_id == other && w.loaded),
        "the other wallet is not opened: {states:?}"
    );
    assert!((states.iter()).any(|w| w.wallet_id == id && !w.loaded));
    assert!(record_stored(&session, id, payment.txid()));
    assert!(
        engine.block_on(session.load_wallet(id)).is_err(),
        "opened without its sweep"
    );
    assert!(
        (session.wallet_load_states().unwrap().iter()).any(|w| w.wallet_id == id && !w.loaded),
        "loaded though its Open failed"
    );
    engine.block_on(session.load_wallet(id)).unwrap();
    assert!(
        !record_stored(&session, id, payment.txid()),
        "opened again without its sweep"
    );
}

fn corrupt_record(session: &NetworkSession, id: WalletId, txid: Txid) {
    alter_record(
        session,
        id,
        txid,
        "UPDATE core_transactions SET record_blob = X'00' WHERE wallet_id = ?1 AND txid = ?2",
    );
}

fn alter_record(session: &NetworkSession, id: WalletId, txid: Txid, sql: &str) {
    use platform_wallet::changeset::PlatformWalletPersistence;
    session.live().unwrap().persister.flush(id.0).unwrap();
    let conn = rusqlite::Connection::open(session.data_dir().join(crate::session::WALLET_DB_FILE))
        .unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let changed = conn
        .execute(
            sql,
            rusqlite::params![&id.0[..], AsRef::<[u8]>::as_ref(&txid)],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

/// A half-done abandon whose mark's copy does not read back: the mark
/// still names the payment, so the load sweeps it and its change is not
/// credited.
#[test]
fn a_half_done_abandon_whose_mark_copy_does_not_read_back_is_swept() {
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    (session.live().unwrap().appdb)
        .set_setting(&id.to_string(), &format!("abandoned:{txid}"), Some("00"))
        .unwrap();

    let session = reopen(&engine, session);
    assert!(
        !record_stored(&session, id, txid),
        "the payment is not swept"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert!(held(&engine, &session, id).contains(&a), "A is credited");
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "its change is not credited",
    );
}

/// A half-done abandon whose payment has no stored record left (its
/// outputs stay) and whose mark's copy does not read back: the load
/// releases the coins its sent mark names.
#[test]
fn a_half_done_abandon_without_a_record_or_a_readable_copy_releases_its_coins() {
    let (_dir, engine, session, id, payment, a, _paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    (session.live().unwrap().appdb)
        .set_setting(&id.to_string(), &format!("abandoned:{txid}"), Some("00"))
        .unwrap();
    alter_record(
        &session,
        id,
        txid,
        "DELETE FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
    );
    assert_eq!(stored_spent(&session, id, a), Some(true));
    finish_now(&session, id).unwrap();
    assert_eq!(
        stored_spent(&session, id, a),
        Some(false),
        "A was not released"
    );
}

/// A half-done abandon whose coins only its sent mark names (no stored
/// record, no readable copy).
fn half_done_named_by_its_sent_mark() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    OutPoint,
) {
    let (dir, engine, session, id, payment, a, _paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    (session.live().unwrap().appdb)
        .set_setting(&id.to_string(), &format!("abandoned:{txid}"), Some("00"))
        .unwrap();
    alter_record(
        &session,
        id,
        txid,
        "DELETE FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
    );
    assert_eq!(stored_spent(&session, id, a), Some(true));
    (dir, engine, session, id, a)
}

/// A read of the sent marks that fails at the start fails the start and
/// changes nothing; the next start, with the read back, finishes the
/// abandon and releases A.
#[test]
fn a_failed_read_of_the_sent_marks_fails_the_start_until_it_reads() {
    let (_dir, engine, session, id, a) = half_done_named_by_its_sent_mark();
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    drop(session);
    assert!(
        engine
            .block_on(engine.close_network(crate::DashNetwork::Regtest))
            .unwrap()
    );
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, "settings.read_sent:", stage);
    let failed =
        engine.block_on(engine.open_network(crate::DashNetwork::Regtest, super::offline()));
    assert!(failed.is_err(), "the start swept with nothing released");
    dw_appdb::fault::disarm(&path);
    let wallet_db = path.with_file_name(crate::session::WALLET_DB_FILE);
    assert_eq!(
        stored_spent_at(&wallet_db, id, a),
        Some(true),
        "the failed start released A"
    );

    let session = super::open(&engine);
    assert_eq!(
        stored_spent(&session, id, a),
        Some(false),
        "A was not released"
    );
}

/// A sent mark row whose key isn't text, and another whose value doesn't
/// parse, fail neither the start nor the abandon it finishes: A is released
/// from the intact mark.
#[test]
fn a_bad_sent_row_does_not_fail_the_start() {
    let (_dir, engine, session, id, a) = half_done_named_by_its_sent_mark();
    let conn = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(
        "INSERT INTO settings_kv (scope, key, value) VALUES (?1, CAST(X'73656e743aff' AS TEXT), '')",
        [id.to_string()],
    )
    .unwrap();
    let other = Txid::from_byte_array([0x42; 32]);
    conn.execute(
        "INSERT INTO settings_kv (scope, key, value) VALUES (?1, ?2, 'not an outpoint')",
        [id.to_string(), format!("sent:{other}")],
    )
    .unwrap();
    drop(conn);

    let session = reopen(&engine, session);
    assert_eq!(
        stored_spent(&session, id, a),
        Some(false),
        "A was not released"
    );
}

/// An abandoned mark row whose key isn't text fails neither the start nor
/// the half-done abandon beside it, which the start finishes.
#[test]
fn a_bad_abandoned_row_does_not_fail_the_start() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, payment.txid()).is_err());
    let conn = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(
        "INSERT INTO settings_kv (scope, key, value) VALUES (?1, CAST(X'6162616e646f6e65643aff' AS TEXT), '')",
        [id.to_string()],
    )
    .unwrap();
    drop(conn);

    let session = reopen(&engine, session);
    assert!(
        !record_stored(&session, id, payment.txid()),
        "the abandon is not finished"
    );
}

/// The way out when a half-done Abandon's own mark has a damaged key: the
/// start skips it, so the payment is pending again with Abandon offered;
/// abandoning it again finishes it as a normal Abandon (A comes back once
/// the old SPV client has stopped and its funding is scanned, the change
/// goes), also after a restart.
#[test]
fn a_half_done_abandon_whose_own_mark_key_is_damaged_can_be_abandoned_again() {
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    let c = change_of(&payment, &own_scripts(&engine, &session, id));
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    let conn = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let key = format!("abandoned:{txid}");
    let damaged: Vec<u8> = (key.as_bytes()[..key.len() - 1].iter().copied())
        .chain([0xff])
        .collect();
    let changed = conn
        .execute(
            "UPDATE settings_kv SET key = CAST(?3 AS TEXT) WHERE scope = ?1 AND key = ?2",
            rusqlite::params![id.to_string(), key, damaged],
        )
        .unwrap();
    assert_eq!(changed, 1);
    drop(conn);

    let session = reopen(&engine, session);
    assert!(record_stored(&session, id, txid), "the start finished it");
    assert!(
        (session.hub.history.get(&id, &txid))
            .is_some_and(|e| e.context.block_info().is_none() && !e.is_abandoned()),
        "not listed pending"
    );
    let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
    assert!(extras.can_abandon, "Abandon is not offered: {extras:?}");
    start_offline_spv(&engine, &session);
    let run = session.manager().unwrap().spv().run_session();
    engine
        .block_on(session.abandon_transaction(id, txid))
        .unwrap();
    assert!(
        !record_stored(&session, id, txid),
        "the Abandon did not sweep it"
    );
    assert_eq!(
        stored_spent(&session, id, a),
        Some(false),
        "A is not released"
    );
    assert_eq!(
        stored_spent(&session, id, c),
        None,
        "the change stays stored"
    );
    eventually("the old SPV client stopped", || {
        session.manager().unwrap().spv().run_session() > run
    });
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "abandoned again, then scanned",
    );

    let session = reopen(&engine, session);
    assert!(!record_stored(&session, id, txid), "back after a restart");
    assert_eq!(
        stored_spent(&session, id, c),
        None,
        "the change is back after a restart"
    );
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "then a restart",
    );
}

/// The way out of a half-done abandon that releases nothing (no stored
/// record, no readable copy, no sent mark), its coin's funding already
/// mined: Tools ▸ Repair's rescan from the wallet's birth gives A back
/// once it passes A's funding block.
#[test]
fn a_rescan_from_the_birth_frees_a_coin_a_half_done_abandon_could_not_name() {
    use super::own_spend_disk_tests::{FUNDED_AT, spendable};
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    mined(&engine, &session, id, FUNDED_AT + 1, vec![paid.clone()]);
    let a = OutPoint::new(paid.txid(), 0);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    let txid = payment.txid();
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, txid).is_err());
    let scope = id.to_string();
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    appdb
        .set_setting(&scope, &format!("abandoned:{txid}"), Some("00"))
        .unwrap();
    for prefix in ["sent:", "senttx:", "sentin:"] {
        appdb
            .set_setting(&scope, &format!("{prefix}{txid}"), None)
            .unwrap();
    }
    drop(appdb);
    alter_record(
        &session,
        id,
        txid,
        "DELETE FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2",
    );

    let session = reopen(&engine, session);
    assert!(
        !record_stored(&session, id, txid),
        "the payment is not swept"
    );
    assert_eq!(stored_spent(&session, id, a), Some(true), "A is released");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    start_offline_spv(&engine, &session);
    engine.block_on(session.cancel_rescan()).unwrap();
    engine
        .block_on(session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    mined(&engine, &session, id, FUNDED_AT + 1, vec![paid.clone()]);
    assert!(
        held(&engine, &session, id).contains(&a),
        "A is not credited"
    );
    eventually("A stored unspent", || {
        stored_spent(&session, id, a) == Some(false)
    });
    assert!(spendable(&engine, &session, id, a), "A is not offered");
    let session = reopen(&engine, session);
    assert!(
        held(&engine, &session, id).contains(&a),
        "A is gone after a restart"
    );
    assert!(
        spendable(&engine, &session, id, a),
        "A is not offered after a restart"
    );
}

/// Open Wallet finishes the abandon too: a wallet closed with a half-done
/// abandon and opened again in the session does not credit its change.
#[test]
fn opening_a_wallet_finishes_its_half_done_abandon() {
    let (_dir, engine, session, id, payment, _a, paid) = pending_payment_of_one_coin();
    let c = change_of(&payment, &own_scripts(&engine, &session, id));
    fail_the_next_sweep(&session);
    assert!(try_abandon(&engine, &session, id, payment.txid()).is_err());
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(stored_spent(&session, id, c), None, "C stays stored");
    assert!(
        (session.hub.history.get(&id, &payment.txid())).is_some_and(|x| x.is_abandoned()),
        "abandoned once opened"
    );
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert_holds(
        &engine,
        &session,
        id,
        &paid_outputs(&paid),
        "opened, then scanned",
    );
}

/// One payment's damaged abandoned mark doesn't drop the claims of the
/// others: a healthy pending payment's coin stays out of coin selection
/// and the balance after a restart and a scan of its funding block.
#[test]
fn a_bad_abandoned_mark_leaves_a_healthy_payments_coin_out() {
    let (_dir, engine, session, id, payment, a, paid) = pending_payment_of_one_coin();
    let c = change_of(&payment, &own_scripts(&engine, &session, id));
    let conn = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn.execute(
        "INSERT INTO settings_kv (scope, key, value) VALUES (?1, CAST(X'6162616e646f6e65643aff' AS TEXT), '')",
        [id.to_string()],
    )
    .unwrap();
    drop(conn);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    assert!(!spendable(&engine, &session, id, a), "A is offered");
    let mut want = paid_outputs(&paid);
    want.remove(&a);
    want.insert(c);
    assert_holds(&engine, &session, id, &want, "A is counted");
}

/// Resend is never offered or done for a payment whose Abandon committed
/// its mark: one asked while the Abandon is between its mark and its sweep
/// waits for the Abandon (it holds the wallet manager through its sweep),
/// and is refused after a sweep that failed, also after a restart.
#[test]
fn a_payment_marked_abandoned_is_never_resent() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    let refused = |session: &Arc<NetworkSession>| {
        let extras = engine.block_on(session.tx_detail_extras(id, txid)).ok();
        assert!(extras.as_ref().is_none_or(|x| !x.can_resend), "{extras:?}");
        let resent = engine.block_on(session.resend_transaction(id, txid));
        assert!(
            matches!(
                resent,
                Err(crate::EngineError::TxActionRefused(
                    crate::tx_actions::TxActionRefusal::AlreadyAbandoned
                ))
            ),
            "{resent:?}"
        );
    };
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_abandon_sweep.lock().unwrap() = Some(Arc::clone(&pause));
    let abandoning = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        })
    };
    eventually("the abandon reached its sweep", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let resending = {
        let s = Arc::clone(&session);
        session
            .rt
            .spawn(async move { s.resend_transaction(id, txid).await })
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!resending.is_finished(), "a resend ran inside the abandon");
    fail_the_next_sweep(&session);
    pause.release.notify_one();
    assert!(
        engine.block_on(abandoning).unwrap().is_err(),
        "the sweep was stored"
    );
    let resent = engine.block_on(resending).unwrap();
    assert!(
        matches!(
            resent,
            Err(crate::EngineError::TxActionRefused(
                crate::tx_actions::TxActionRefusal::AlreadyAbandoned
            ))
        ),
        "{resent:?}"
    );
    refused(&session);

    let session = reopen(&engine, session);
    refused(&session);
}

#[test]
fn an_abandon_rebuilds_the_rebroadcaster_after_its_mark() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let abandoned = try_abandon(&engine, &session, id, txid).unwrap();
    assert!(abandoned.contains(&txid), "{abandoned:?}");
    let stopped = std::mem::take(&mut *session.hub.stopped_rebroadcasts.lock().unwrap());
    assert_eq!(
        stopped.iter().map(|(t, _)| *t).collect::<BTreeSet<_>>(),
        abandoned,
        "not every abandoned transaction was stopped"
    );
    assert!(
        stopped.iter().all(|(_, marked)| *marked),
        "stopped before the mark: {stopped:?}"
    );
    eventually("SPV rebuilt", || manager.spv().run_session() > run);
    assert_eq!(manager.spv().run_session(), run + 1);
    dash_spv::EventHandler::on_network_event(
        &*session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    assert!(matches!(
        engine.block_on(session.resend_transaction(id, txid)),
        Err(crate::EngineError::TxActionRefused(
            crate::tx_actions::TxActionRefusal::AlreadyAbandoned
        ))
    ));
    assert!(wire.lock().unwrap().is_empty());
}

#[test]
fn a_rebuilt_spv_retries_an_unrelated_pending_send() {
    let (_dir, engine, session, id, payment, _, paid) = pending_payment_of_one_coin();
    let other = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 1)]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &other);
    wait_stored(&session, id, &[other.txid()]);
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    try_abandon(&engine, &session, id, payment.txid()).unwrap();
    eventually("SPV rebuilt", || {
        manager.spv().run_session() > run && session.sync_snapshot().unwrap().running
    });
    dash_spv::EventHandler::on_network_event(
        &*session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    eventually("the unrelated payment is registered again", || {
        !wire.lock().unwrap().is_empty()
    });
    assert_eq!(*wire.lock().unwrap(), [other.txid()]);
}

#[test]
fn a_rebuilt_spv_skips_invoice_payment_and_retries_ordinary_send() {
    let (_dir, engine, session, id, payment, _, paid) = pending_payment_of_one_coin();
    let ordinary = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 1)]),
        COIN / 2,
        false,
    );
    let invoice_tx = send_invoice(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 2)]),
        COIN / 2,
        [0x42; 32],
    );
    mempool(&engine, &session, id, &ordinary);
    mempool(&engine, &session, id, &invoice_tx);
    wait_stored(&session, id, &[ordinary.txid(), invoice_tx.txid()]);
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    try_abandon(&engine, &session, id, payment.txid()).unwrap();
    eventually("SPV rebuilt", || {
        manager.spv().run_session() > run && session.sync_snapshot().unwrap().running
    });
    dash_spv::EventHandler::on_network_event(
        &*session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    eventually("the ordinary payment is registered again", || {
        !wire.lock().unwrap().is_empty()
    });
    // Drain any remaining replay pass synchronously before asserting invoice_tx never went out.
    engine.block_on(session.resume_rebroadcasts());
    assert_eq!(*wire.lock().unwrap(), [ordinary.txid()]);
}

fn ready_replay(
    engine: &Engine,
    session: &Arc<NetworkSession>,
) -> Arc<std::sync::Mutex<Vec<Txid>>> {
    start_offline_spv(engine, session);
    session
        .hub
        .tracker()
        .on_network_event(&dash_spv::network::NetworkEvent::PeerConnected(
            "127.0.0.1:9".parse().unwrap(),
        ));
    session.rebroadcast_replay.store(
        session.manager().unwrap().spv().run_session(),
        std::sync::atomic::Ordering::Release,
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    wire
}

#[test]
fn replay_after_a_failed_sent_mark_read_retries_without_another_peer() {
    let (_dir, engine, session, _, payment, _, _) = pending_payment_of_one_coin();
    let wire = ready_replay(&engine, &session);
    dw_appdb::fault::arm(
        &session.data_dir().join(dw_appdb::APP_DB_FILE),
        "settings.read_sent:",
        dw_appdb::fault::Stage::Before,
    );
    engine.block_on(session.resume_rebroadcasts());
    assert_eq!(*wire.lock().unwrap(), [payment.txid()]);
}

#[test]
fn replay_after_a_failed_wallet_record_read_keeps_the_generation_for_reconnect() {
    let (_dir, engine, session, _, payment, _, _) = pending_payment_of_one_coin();
    let wire = ready_replay(&engine, &session);
    let conn = rusqlite::Connection::open(session.data_dir().join(crate::session::WALLET_DB_FILE))
        .unwrap();
    conn.execute_batch("ALTER TABLE core_transactions RENAME TO offline_transactions")
        .unwrap();
    engine.block_on(session.resume_rebroadcasts());
    assert!(wire.lock().unwrap().is_empty());
    conn.execute_batch("ALTER TABLE offline_transactions RENAME TO core_transactions")
        .unwrap();
    engine.block_on(session.resume_rebroadcasts());
    assert_eq!(*wire.lock().unwrap(), [payment.txid()]);
}

#[test]
fn a_peer_up_during_rebroadcast_rearm_retries_the_saved_payment() {
    let (_dir, engine, session, _id, payment, _, _) = pending_payment_of_one_coin();
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    session.rebroadcast_replay.store(
        manager.spv().run_session(),
        std::sync::atomic::Ordering::Release,
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_rebroadcast_rearm.lock().unwrap() = Some(Arc::clone(&pause));

    let s = Arc::clone(&session);
    engine
        .block_on(session.on_runtime(async move {
            let first = Arc::clone(&s);
            let first = tokio::spawn(async move { first.resume_rebroadcasts().await });
            while !pause.reached.load(std::sync::atomic::Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
            let peer = "127.0.0.1:9".parse().unwrap();
            s.hub
                .tracker()
                .on_network_event(&dash_spv::network::NetworkEvent::PeerConnected(peer));
            let replay = s.resume_rebroadcasts();
            tokio::pin!(replay);
            let early = tokio::time::timeout(std::time::Duration::from_millis(50), &mut replay)
                .await
                .is_ok();
            pause.release.notify_one();
            first.await?;
            if !early {
                replay.await;
            }
            Ok(())
        }))
        .unwrap();
    assert_eq!(*wire.lock().unwrap(), [payment.txid()]);
}

#[test]
fn abandon_keeps_its_input_out_while_an_in_flight_send_delays_spv_stop() {
    use dashcore::Network;
    use dashcore::network::address::Address as NetAddress;
    use dashcore::network::constants::ServiceFlags;
    use dashcore::network::message::{NetworkMessage, RawNetworkMessage, RawNetworkMessageCodec};
    use dashcore::network::message_network::VersionMessage;
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_util::codec::Framed;

    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let peer = socket.local_addr().unwrap();
    let mut options = super::offline();
    options.spv_peers = vec![peer.to_string()];
    let (_dir, engine, session, id, _) = super::engine_wallet_recorded_with_options(options);
    let recipient = fresh_address(&engine, &session, id);
    let paid = funding(7, &[recipient], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let a = OutPoint::new(paid.txid(), 0);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    let (sent, sent_rx) = std::sync::mpsc::channel();
    let server = session.rt.spawn(async move {
        let socket = TcpListener::from_std(socket).unwrap();
        let (mut v2, _) = socket.accept().await.unwrap();
        v2.read_exact(&mut [0]).await.unwrap();
        v2.shutdown().await.unwrap();
        drop(v2);
        let (stream, _) = socket.accept().await.unwrap();
        let mut stream = Framed::new(stream, RawNetworkMessageCodec);
        let wrap = |payload| RawNetworkMessage {
            magic: Network::Regtest.magic(),
            payload,
        };
        while let Some(Ok(message)) = stream.next().await {
            match message.payload {
                NetworkMessage::Version(_) => {
                    let services =
                        ServiceFlags::NETWORK | ServiceFlags::COMPACT_FILTERS | ServiceFlags::BLOOM;
                    let address = NetAddress::new(&peer, services);
                    let version = VersionMessage::new(
                        services,
                        0,
                        address.clone(),
                        address,
                        7,
                        "/proof-fixture/".into(),
                        TIP as i32,
                        true,
                        [0; 32],
                    );
                    stream
                        .send(wrap(NetworkMessage::Version(version)))
                        .await
                        .unwrap();
                    stream.send(wrap(NetworkMessage::Verack)).await.unwrap();
                }
                NetworkMessage::Ping(nonce) => {
                    stream
                        .send(wrap(NetworkMessage::Pong(nonce)))
                        .await
                        .unwrap();
                }
                NetworkMessage::Tx(tx) => {
                    let _ = sent.send(tx.txid());
                }
                _ => {}
            }
        }
    });
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    eventually("the test peer connected", || {
        session.sync_snapshot().unwrap().connected_peers == 1
    });

    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    let send_on_wire = |tx: Transaction| {
        let txid = tx.txid();
        let wallet = Arc::clone(&wallet);
        let task = session
            .rt
            .spawn(async move { wallet.core().broadcast_transaction(&tx).await });
        assert_eq!(
            sent_rx
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap(),
            txid
        );
        task
    };
    let old = send_on_wire(payment.clone());
    old.abort();
    let _ = engine.block_on(old);
    let broadcast = send_on_wire(Transaction {
        lock_time: 1,
        ..foreign()
    });
    assert!(
        !broadcast.is_finished(),
        "the client read lock must still be held"
    );

    try_abandon(&engine, &session, id, payment.txid()).unwrap();
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let offered = spendable(&engine, &session, id, a);
    let max = || {
        engine.block_on(session.max_spendable(
            id,
            CoinSource::Outpoints(vec![a]),
            crate::send::FeeMode::Recommended { target_blocks: 6 },
        ))
    };
    let max_offered = max().is_ok_and(|value| value > 0);
    let listed = listed_coins(&engine, &session, id).contains(&a);
    let still_waiting = !broadcast.is_finished() && session.sync_snapshot().unwrap().running;
    broadcast.abort();
    let _ = engine.block_on(broadcast);
    assert!(still_waiting, "the old client had already stopped");
    assert!(
        !offered && !max_offered && !listed,
        "A came back while the old retry map still existed"
    );

    eventually("the old client stopped and A is spendable", || {
        manager.spv().run_session() > run && spendable(&engine, &session, id, a)
    });
    assert!(listed_coins(&engine, &session, id).contains(&a));
    assert_eq!(max().unwrap(), COIN);
    server.abort();
}

#[test]
fn a_key_wallet_sweep_keeps_the_given_back_coin_out_until_spv_stops() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let b = OutPoint::new(paid.txid(), 1);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &payment);
    wait_stored(&session, id, &[payment.txid()]);
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let lifecycle = engine.block_on(session.platform.lifecycle.lock());

    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined_under_its_chainlock(&engine, &session, id, TIP + 1, vec![winner]);
    eventually("key-wallet swept the payment", || {
        session
            .hub
            .history
            .read_wallet(&id, |h| h.swept.contains(&payment.txid()))
    });
    assert_eq!(manager.spv().run_session(), run);
    assert!(
        !spendable(&engine, &session, id, b),
        "B came back before stop"
    );
    assert!(!listed_coins(&engine, &session, id).contains(&b));

    drop(lifecycle);
    eventually("the old client stopped and B is spendable", || {
        manager.spv().run_session() > run && spendable(&engine, &session, id, b)
    });
    assert!(!spendable(&engine, &session, id, a));
}

#[test]
fn a_durable_abandon_stops_the_old_spv_before_the_batch_ends() {
    let (_dir, engine, session, id, payment, _, _) = pending_payment_of_one_coin();
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let batch = engine.block_on(session.wallet_lifecycle.hold());
    try_abandon(&engine, &session, id, payment.txid()).unwrap();
    eventually("the old client stopped while the batch is open", || {
        !session.sync_snapshot().unwrap().running
    });
    assert!(!manager.spv().is_started());
    assert_eq!(manager.spv().run_session(), run);
    drop(batch);
    eventually("a new client started after the batch", || {
        manager.spv().run_session() > run
    });
}

#[test]
fn remove_unconfirmed_stops_the_rebroadcast_of_what_it_abandons_after_its_mark() {
    let (_dir, engine, session, id, payment, _a, paid) = pending_payment_of_one_coin();
    let other = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 1)]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &other);
    wait_stored(&session, id, &[other.txid()]);
    start_offline_spv(&engine, &session);
    let manager = session.manager().unwrap();
    let run = manager.spv().run_session();
    let removed = engine.block_on(session.drop_unconfirmed(Some(id))).unwrap();
    assert!(removed >= 2);
    let stopped = std::mem::take(&mut *session.hub.stopped_rebroadcasts.lock().unwrap());
    assert!(
        stopped.iter().any(|(t, _)| *t == payment.txid()),
        "the payment was not stopped: {stopped:?}"
    );
    assert_eq!(stopped.len(), removed as usize, "{stopped:?}");
    assert!(
        stopped.iter().all(|(_, marked)| *marked),
        "stopped before the mark: {stopped:?}"
    );
    eventually("SPV rebuilt after Repair", || {
        manager.spv().run_session() > run
    });
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(manager.spv().run_session(), run + 1);
}

/// A payment between two loaded wallets abandoned as received, in Activity
/// or by the recipient's Remove unconfirmed transactions, leaves dash-spv's
/// rebroadcast of it: the sender's retries are the client's, which both
/// wallets share. The sender's own Abandon stops it.
#[test]
fn abandoning_a_receipt_leaves_the_senders_rebroadcast() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let pay = |vout: u32| {
        let coin = OutPoint::new(paid.txid(), vout);
        let source = CoinSource::Outpoints(vec![coin]);
        let p = super::own_spend_disk_tests::send_to(
            &engine,
            &session,
            id,
            source,
            &to,
            COIN / 2,
            false,
        );
        mempool(&engine, &session, id, &p);
        wait_stored(&session, id, &[p.txid()]);
        wait_stored(&session, other, &[p.txid()]);
        p
    };
    let (p, q) = (pay(0), pay(1));
    let stopped = || std::mem::take(&mut *session.hub.stopped_rebroadcasts.lock().unwrap());

    let abandoned = try_abandon(&engine, &session, other, p.txid()).unwrap();
    assert!(abandoned.contains(&p.txid()), "{abandoned:?}");
    assert_eq!(stopped(), [], "the receipt's abandon");
    start_offline_spv(&engine, &session);
    let removed = engine
        .block_on(session.drop_unconfirmed(Some(other)))
        .unwrap();
    assert_eq!(removed, 1, "the recipient's other receipt");
    assert_eq!(stopped(), [], "the recipient's removal");
    for t in [p.txid(), q.txid()] {
        assert!(
            (session.hub.history.get(&id, &t)).is_some_and(|e| !e.is_abandoned()),
            "the sender's payment stays pending"
        );
    }

    try_abandon(&engine, &session, id, p.txid()).unwrap();
    assert_eq!(stopped(), [(p.txid(), true)], "the sender's abandon");
}

/// A receipt whose funding the recipient's history also holds: that coin
/// pays the sender's address, not the recipient's, so abandoning the
/// receipt still leaves the sender's rebroadcast.
#[test]
fn abandoning_a_receipt_whose_funding_the_recipient_holds_leaves_the_senders_rebroadcast() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let source = CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
    let p =
        super::own_spend_disk_tests::send_to(&engine, &session, id, source, &to, COIN / 2, false);
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    wait_stored(&session, other, &[p.txid()]);
    let funding = session
        .hub
        .history
        .get(&id, &paid.txid())
        .expect("the sender's funding");
    (session.hub.history).with_wallet(other, |h| h.txs.insert(paid.txid(), funding));
    session.hub.stopped_rebroadcasts.lock().unwrap().clear();

    let abandoned = try_abandon(&engine, &session, other, p.txid()).unwrap();
    assert!(abandoned.contains(&p.txid()), "{abandoned:?}");
    assert_eq!(
        *session.hub.stopped_rebroadcasts.lock().unwrap(),
        [],
        "the receipt's abandon"
    );
    assert!(
        (session.hub.history.get(&id, &p.txid())).is_some_and(|e| !e.is_abandoned()),
        "the sender's payment stays pending"
    );
}

/// A pending payment the history holds that spends the wallet's coin,
/// with no input of it named and no sent mark (another device's payment,
/// read back after a restart with none of its inputs): Activity's Resend
/// sends it, as it counts an input whose funding entry pays the wallet, so
/// its Abandon stops dash-spv sending it again.
#[test]
fn abandoning_a_resent_payment_known_by_its_funding_stops_it() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let mut p = super::own_spend_disk_tests::foreign();
    p.input = vec![dashcore::TxIn {
        previous_output: OutPoint::new(paid.txid(), 0),
        ..Default::default()
    }];
    let entry = crate::history::TxEntry {
        tx: p.clone(),
        context: key_wallet::transaction_checking::TransactionContext::Mempool,
        instant_locked: false,
        first_seen: None,
        own_inputs: BTreeMap::new(),
        abandoned: false,
    };
    (session.hub.history).with_wallet(id, |h| h.txs.insert(p.txid(), entry));
    start_offline_spv(&engine, &session);
    dash_spv::EventHandler::on_network_event(
        &*session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    engine
        .block_on(session.resend_transaction(id, p.txid()))
        .unwrap();
    assert_eq!(*wire.lock().unwrap(), [p.txid()], "not resent");

    session.hub.stopped_rebroadcasts.lock().unwrap().clear();
    let abandoned = try_abandon(&engine, &session, id, p.txid()).unwrap();
    assert!(abandoned.contains(&p.txid()), "{abandoned:?}");
    let stopped: Vec<Txid> = (session.hub.stopped_rebroadcasts.lock().unwrap().iter())
        .map(|(t, _)| *t)
        .collect();
    assert_eq!(stopped, [p.txid()], "the resent payment keeps being sent");
}

/// An abandon whose sent-mark read fails stops nothing and marks nothing:
/// the transaction may be another loaded wallet's payment, whose retries
/// the client shares.
#[test]
fn an_unreadable_sent_mark_fails_the_abandon_before_any_stop() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let other = second_wallet(&engine, &session);
    let to = fresh_address(&engine, &session, other).to_string();
    let source = CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
    let p =
        super::own_spend_disk_tests::send_to(&engine, &session, id, source, &to, COIN / 2, false);
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    wait_stored(&session, other, &[p.txid()]);
    let stopped = || std::mem::take(&mut *session.hub.stopped_rebroadcasts.lock().unwrap());

    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, crate::tx_actions::SENT_MARK_READ_FAULT, stage);
    let refused = try_abandon(&engine, &session, other, p.txid());
    dw_appdb::fault::disarm(&path);
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(stopped(), [], "the failed abandon's stops");
    assert!(!abandon_marked(&session, other, p.txid()), "marked");
    for w in [id, other] {
        assert!(
            (session.hub.history.get(&w, &p.txid())).is_some_and(|e| !e.is_abandoned()),
            "the payment stays pending"
        );
    }

    try_abandon(&engine, &session, other, p.txid()).unwrap();
    assert_eq!(stopped(), [], "the receipt's abandon");
}

/// An Activity Resend that checked a payment just before an Abandon
/// committed its mark hands nothing off: it reads the mark again, held
/// against the Abandon, before its bytes go out.
#[test]
fn an_abandon_during_an_activity_resend_stops_its_hand_off() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    let txid = payment.txid();
    start_offline_spv(&engine, &session);
    dash_spv::EventHandler::on_network_event(
        &*session.hub,
        &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
    );
    let wire = Arc::new(std::sync::Mutex::new(Vec::new()));
    *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_resend.lock().unwrap() = Some(Arc::clone(&pause));
    let resending = {
        let s = Arc::clone(&session);
        session
            .rt
            .spawn(async move { s.resend_transaction(id, txid).await })
    };
    eventually("the resend checked the payment", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst) || resending.is_finished()
    });
    assert!(!resending.is_finished(), "{:?}", engine.block_on(resending));
    try_abandon(&engine, &session, id, txid).unwrap();
    assert!(
        abandon_marked(&session, id, txid),
        "the mark was not written"
    );
    pause.release.notify_one();
    let resent = engine.block_on(resending).unwrap();
    assert!(
        matches!(
            resent,
            Err(crate::EngineError::TxActionRefused(
                crate::tx_actions::TxActionRefusal::AlreadyAbandoned
            ))
        ),
        "{resent:?}"
    );
    assert!(wire.lock().unwrap().is_empty(), "handed off after the mark");
}

/// A restart ends dash-spv's rebroadcast of an abandoned payment: its
/// tracked broadcasts live in memory, and the wallet store hands
/// platform-wallet's load no sends to dispatch again, before or after the
/// Abandon.
#[test]
fn the_wallet_store_stages_no_sends_to_dispatch_again_at_load() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    let staged = |session: &Arc<NetworkSession>| {
        let state = session.live().unwrap().persister.load().unwrap();
        let wallet = state.wallets.get(&id.0).expect("the wallet loads");
        wallet.unconfirmed_outgoing_txs.len()
    };
    assert_eq!(staged(&session), 0, "a pending send is staged");
    try_abandon(&engine, &session, id, payment.txid()).unwrap();
    assert_eq!(staged(&session), 0, "an abandoned send is staged");
    let session = reopen(&engine, session);
    assert_eq!(
        staged(&session),
        0,
        "an abandoned send is staged after a restart"
    );
}

/// Remove unconfirmed transactions whose read of the sent marks fails says
/// so, rather than reporting nothing removed, and abandons nothing: also
/// across wallets, when a wallet read after the payment's fails.
#[test]
fn remove_unconfirmed_fails_when_the_sent_marks_do_not_read() {
    let (_dir, engine, session, id, payment, _a, _paid) = pending_payment_of_one_coin();
    start_offline_spv(&engine, &session);
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(&path, "settings.read_sent:", dw_appdb::fault::Stage::Before);
    let removed = engine.block_on(session.drop_unconfirmed(Some(id)));
    dw_appdb::fault::disarm(&path);
    assert!(removed.is_err(), "{removed:?}");
    assert!(
        (session.hub.history.get(&id, &payment.txid())).is_some_and(|e| !e.is_abandoned()),
        "the payment was abandoned"
    );
    assert!(
        !abandon_marked(&session, id, payment.txid()),
        "its mark was written"
    );

    let other = second_wallet(&engine, &session);
    let order: Vec<WalletId> = (session.manager().unwrap().list_wallet_ids_blocking())
        .into_iter()
        .map(WalletId)
        .collect();
    assert_eq!(order, [id, other], "the payment's wallet is read first");
    *session.hub.fail_sent_read.lock().unwrap() = Some(other);
    let removed = engine.block_on(session.drop_unconfirmed(None));
    assert!(removed.is_err(), "all wallets: {removed:?}");
    assert!(
        (session.hub.history.get(&id, &payment.txid())).is_some_and(|e| !e.is_abandoned()),
        "all wallets: the payment was abandoned"
    );
    assert!(
        !abandon_marked(&session, id, payment.txid()),
        "all wallets: its mark was written"
    );
}

/// Whether the app database holds `txid`'s abandoned mark, matched by key
/// as `tx_facts` does.
fn abandon_marked(session: &NetworkSession, id: WalletId, txid: Txid) -> bool {
    let key = format!("abandoned:{txid}");
    (session.live().unwrap().appdb)
        .settings_with_prefix_lossy(&id.to_string(), &key)
        .unwrap()
        .iter()
        .any(|(k, _)| *k == key)
}

/// Runs the wallet's reconcile to its end, as a block event starts it:
/// what can never confirm goes (#170 cases 3 and 4).
pub(super) fn reconciled(engine: &Engine, session: &NetworkSession, id: WalletId) {
    engine.block_on(session.reconcile_duplicate_coins(id));
}

/// Waits for every reconcile the session's events started.
pub(super) fn reconciles_done(engine: &Engine, session: &NetworkSession) {
    loop {
        let started = std::mem::take(&mut *session.hub.reconciles.lock().unwrap());
        if started.is_empty() {
            return;
        }
        for reconcile in started {
            engine.block_on(reconcile).unwrap();
        }
    }
}

/// Waits for every deferred-drop drain a close or removal started (#1216).
/// The drain takes the waiting drops out, then puts back any another wallet
/// still holds up; reading them in between sees an empty set.
fn drains_done(engine: &Engine, session: &NetworkSession) {
    loop {
        let started = std::mem::take(&mut *session.hub.drains.lock().unwrap());
        if started.is_empty() {
            return;
        }
        for drain in started {
            engine.block_on(drain).unwrap();
        }
    }
}

/// Whether the history shows `txid`, not abandoned.
pub(super) fn live_in_history(session: &NetworkSession, id: WalletId, txid: Txid) -> bool {
    (session.hub.history.get(&id, &txid)).is_some_and(|e| !e.is_abandoned())
}

/// Another device of the wallet spends `coins`, outputs of `paid`, paying
/// only someone else.
pub(super) fn foreign_winner(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &Transaction,
    coins: &[OutPoint],
) -> Transaction {
    let owners: Vec<Address> = (coins.iter())
        .map(|c| {
            let script = &paid.output[c.vout as usize].script_pubkey;
            Address::from_script(script, dashcore::Network::Regtest).unwrap()
        })
        .collect();
    let mut tx = super::spend_of(
        coins[0],
        vec![(super::elsewhere(), coins.len() as u64 * COIN - 1_000)],
    );
    tx.input = (coins.iter())
        .map(|c| dashcore::TxIn {
            previous_output: *c,
            ..Default::default()
        })
        .collect();
    super::signed_by_wallet_each(engine, session, id, &owners, tx)
}

/// The funding outputs but `spent`.
fn funding_but(paid: &Transaction, spent: &[OutPoint]) -> BTreeSet<OutPoint> {
    (0..paid.output.len() as u32)
        .map(|v| OutPoint::new(paid.txid(), v))
        .filter(|o| !spent.contains(o))
        .collect()
}

/// #170 case 3: a payment restored at load, of A and B with change, that a
/// rival mined after the restart beat on A. The rival paying the wallet
/// (`to_wallet`) or only someone else, its inputs are known (the history
/// holds it, or key-wallet observed its block): the payment goes, its
/// change no longer counts and cannot be selected, and B comes back with
/// the rescan of its block, also after a restart. A is the rival's.
fn a_restored_payment_beaten_by_a_mined_rival_drops_its_change(to_wallet: bool) {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid()]);

    let session = reopen(&engine, session);
    assert!(held(&engine, &session, id).contains(&change), "restored");
    let winner = match to_wallet {
        true => rival(&engine, &session, id, &paid, 0),
        false => foreign_winner(&engine, &session, id, &paid, &[a]),
    };
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert!(
        !held(&engine, &session, id).contains(&change),
        "the beaten payment's change goes"
    );
    assert!(!live_in_history(&session, id, p.txid()));
    assert!(!spendable(&engine, &session, id, change));

    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    let mut want = funding_but(&paid, &[a]);
    if to_wallet {
        want.insert(OutPoint::new(winner.txid(), 1));
    }
    assert_holds(&engine, &session, id, &want, "rescanned");
    assert!(spendable(&engine, &session, id, b), "B is free");
    assert!(!spendable(&engine, &session, id, a), "A is the rival's");

    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &want, "after a restart");
    assert!(!spendable(&engine, &session, id, change));
    assert!(!live_in_history(&session, id, p.txid()));
}

#[test]
fn a_restored_payment_a_mined_rival_paying_the_wallet_beat_drops_its_change() {
    a_restored_payment_beaten_by_a_mined_rival_drops_its_change(true);
}

#[test]
fn a_restored_payment_a_mined_rival_paying_elsewhere_beat_drops_its_change() {
    a_restored_payment_beaten_by_a_mined_rival_drops_its_change(false);
}

#[test]
fn a_drop_of_a_beaten_payment_stops_its_rebroadcast_after_its_mark() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);

    let session = reopen(&engine, session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "the payment goes");
    let stopped = session.hub.stopped_rebroadcasts.lock().unwrap().clone();
    assert!(
        stopped.contains(&(p.txid(), true)),
        "not stopped after its mark: {stopped:?}"
    );
}

/// How the history lists `txid`: each record's status kind and drop.
fn listed_as(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txid: Txid,
) -> Vec<(crate::history::TxStatusKind, Option<crate::history::TxDrop>)> {
    let query = crate::history::HistoryQuery {
        filter: crate::history::HistoryFilter::default(),
        sort: crate::history::HistorySort::NewestFirst,
        cursor: None,
        limit: 100,
    };
    let page = engine.block_on(session.history_page(id, query)).unwrap();
    let txid = txid.to_string();
    (page.records.into_iter())
        .filter(|r| r.txid == txid)
        .map(|r| (r.status.kind, r.status.dropped))
        .collect()
}

/// A payment a mined rival beat, dropped by the reconcile, lists as a plain
/// abandoned one: no drop status and no notice, also after a restart.
#[test]
fn a_beaten_payments_drop_lists_as_plain_abandoned_with_no_notice() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "dropped");
    let plain = vec![(crate::history::TxStatusKind::Abandoned, None)];
    assert_eq!(listed_as(&engine, &session, id, p.txid()), plain);
    let notices = engine.block_on(session.dropped_notices(id)).unwrap();
    assert!(notices.is_empty(), "no notice: {notices:?}");

    let session = reopen(&engine, session);
    assert_eq!(
        listed_as(&engine, &session, id, p.txid()),
        plain,
        "after a restart"
    );
    let notices = engine.block_on(session.dropped_notices(id)).unwrap();
    assert!(notices.is_empty(), "no notice after a restart: {notices:?}");
}

/// #170 case 3 against a resend: a drop of a beaten payment waits for the
/// wallet's abandon gate, which a resend holds for reading through its
/// hand-off, and writes no mark until it is released (MG-10 §1.10). The
/// hand-off starts before the block, so the reconcile its event starts
/// waits too.
#[test]
fn a_drop_of_a_beaten_payment_waits_for_a_resend_hand_off() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, b) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, b]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    let gate = session.abandon_gate(id);
    let resend = engine.block_on(Arc::clone(&gate).read_owned());
    mined(&engine, &session, id, TIP + 1, vec![winner]);

    let s = Arc::clone(&session);
    let rt = engine.block_on(async { tokio::runtime::Handle::current() });
    let task = rt.spawn(async move { s.reconcile_duplicate_coins(id).await });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while gate.try_read().is_ok() && !task.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        !task.is_finished(),
        "the drop ran through a resend's hand-off"
    );
    assert!(gate.try_read().is_err(), "the drop never reached the gate");
    assert!(live_in_history(&session, id, p.txid()));
    assert!(!abandon_marked(&session, id, p.txid()));

    drop(resend);
    engine.block_on(task).unwrap();
    assert!(!live_in_history(&session, id, p.txid()), "the payment goes");
    assert!(abandon_marked(&session, id, p.txid()));
}

/// Payment P of A with change and its child C of P's change and D, both
/// stored unmined, on twelve mined coins; restarted. Returns A, D, the
/// funding, P, C and C's change.
#[allow(clippy::type_complexity)]
fn payment_and_child_after_a_restart() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    (OutPoint, OutPoint),
    Transaction,
    (Transaction, Transaction, OutPoint),
) {
    let (dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let p_change = change_of(&p, &own_scripts(&engine, &session, id));
    let c = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![p_change, d]),
        COIN,
        false,
    );
    mempool(&engine, &session, id, &c);
    let c_change = change_of(&c, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid(), c.txid()]);

    let session = reopen(&engine, session);
    let held = held(&engine, &session, id);
    assert!(held.contains(&c_change) && !held.contains(&d), "{held:?}");
    (dir, engine, session, id, (a, d), paid, (p, c, c_change))
}

/// C is gone, its change neither counts nor can be selected, and D stays
/// out of both: the winner spent it.
fn assert_child_dropped(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    (c, c_change, d): (&Transaction, OutPoint, OutPoint),
    state: &str,
) {
    let held = held(engine, session, id);
    assert!(!held.contains(&c_change), "{state}: C's change: {held:?}");
    assert!(!held.contains(&d), "{state}: D: {held:?}");
    assert!(!live_in_history(session, id, c.txid()), "{state}: C");
    assert!(
        !spendable(engine, session, id, c_change),
        "{state}: C's change"
    );
    assert!(!spendable(engine, session, id, d), "{state}: D");
}

/// #170 case 4: P relayed again after the restart, then a winner paying
/// only someone else, mined, spends A and D: key-wallet sweeps P, and C,
/// which it holds no record of, goes too. D stays out, after a restart and
/// a rescan too.
#[test]
fn a_restored_child_of_a_swept_payment_goes_and_its_coin_the_winner_spent_stays_out() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "P is swept");
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "swept");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");
    assert_holds(
        &engine,
        &session,
        id,
        &funding_but(&paid, &[a, d]),
        "rescanned",
    );
}

#[test]
fn a_swept_child_keeps_a_coin_when_chainlock_catchup_pruned_the_spend() {
    swept_child_after_chainlock_catchup(true);
}

#[test]
fn a_swept_child_keeps_a_coin_when_a_noted_chainlock_pruned_the_spend() {
    swept_child_after_chainlock_catchup(false);
}

fn swept_child_after_chainlock_catchup(applied: bool) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    let block = super::block_with(vec![winner.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    let pause = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
    *session.hub.pause_drop_child.lock().unwrap() = Some(Arc::clone(&pause));
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
    if applied {
        chain_lock(&engine, &session, id, TIP + 1, block);
    } else {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
        let manager = session.manager().unwrap();
        engine.block_on(async {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let core = &mut wm.get_wallet_info_mut(&id.0).unwrap().core_wallet;
            core.note_chain_lock_height(TIP + 1);
            assert!(core.last_applied_chain_lock().is_none());
        });
    }
    assert!(!observed(&engine, &session, id).contains_key(&d));
    pause.release.notify_one();
    drops_done(&engine, &session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "catch-up");
    assert!(!session.hub.rescan_held(&id).contains(&d), "D was released");
}

#[test]
fn a_queued_sweep_child_is_kept_when_its_parent_is_mined_in_another_wallet() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    let other = second_wallet(&engine, &session);
    echo(&engine, &session, id, &p);
    let mut parent = session.hub.history.get(&id, &p.txid()).unwrap();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    let pause = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
    *session.hub.pause_drop_child.lock().unwrap() = Some(Arc::clone(&pause));
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    parent.context = TransactionContext::InBlock(BlockInfo::new(
        TIP + 1,
        super::block_with(vec![p.clone()]).block_hash(),
        0,
    ));
    session.hub.history.with_wallet(other, |h| {
        h.txs.insert(p.txid(), parent);
    });
    pause.release.notify_one();
    drops_done(&engine, &session);
    assert!(live_in_history(&session, id, c.txid()));
    assert!(!abandon_marked(&session, id, c.txid()));
    assert!(!session.hub.rescan_held(&id).contains(&d));
    assert!(!spendable(&engine, &session, id, d));
}

/// #170 case 4: as above, the winner spending only A. C goes with the
/// sweep's winner, mined, so its inputs are known: D, which nothing else
/// spends, comes back with the rescan of its block.
#[test]
fn a_restored_child_of_a_swept_payment_goes_and_its_other_coin_comes_back() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, c.txid()), "C goes");
    assert!(!held(&engine, &session, id).contains(&c_change));

    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    let want = funding_but(&paid, &[a]);
    assert_holds(&engine, &session, id, &want, "rescanned");
    assert!(spendable(&engine, &session, id, d), "D is free");
    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &want, "after a restart");
}

#[test]
fn an_interrupted_swept_child_drop_releases_only_its_approved_coin() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    assert_eq!(stored_spent(&session, id, d), Some(true));
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    session
        .hub
        .quit_before_sweep
        .store(true, std::sync::atomic::Ordering::SeqCst);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    eventually("the drop stopped before the sweep", || {
        !session
            .hub
            .quit_before_sweep
            .load(std::sync::atomic::Ordering::SeqCst)
    });
    drops_done(&engine, &session);
    assert!(abandon_marked(&session, id, c.txid()));
    assert!(record_stored(&session, id, c.txid()));
    assert_eq!(stored_spent(&session, id, d), Some(true));

    let session = reopen(&engine, session);
    assert!(!record_stored(&session, id, c.txid()));
    assert_eq!(stored_spent(&session, id, d), Some(false));
    assert_eq!(stored_spent(&session, id, a), Some(true));
    assert!(!spendable(&engine, &session, id, d));
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert!(spendable(&engine, &session, id, d));
    assert!(!spendable(&engine, &session, id, a));
}

/// #170 case 4, the safety rule: a sweep whose winner is only
/// InstantSend-locked and that the history does not hold frees nothing,
/// as its inputs are unknown: C goes, and D stays out even when its
/// block is scanned again, and after a restart.
#[test]
fn a_child_of_a_payment_an_unknown_locked_winner_swept_keeps_its_coin_out() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "swept");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned again");
}

/// #170 case 4, S1: key-wallet sweeps P while another wallet is part-way
/// through its open, so the drop of C waits for that open. C goes when the
/// open ends, with no other reconcile, and D stays out, also after a
/// restart.
#[test]
fn a_child_of_a_payment_swept_while_another_wallet_opens_goes_when_the_open_ends() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let (pause, opening) = another_wallet_opening(&engine, &session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert!(
        live_in_history(&session, id, c.txid()),
        "C waits for the other wallet's open"
    );
    eventually("the drop of C waits for the other wallet's open", || {
        session.hub.deferred_drop_wallets().contains(&id)
    });
    pause.release.notify_one();
    engine.block_on(opening).unwrap().unwrap();
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "the open ended");
    let notes = crate::tx_actions::drop_notes(&session.live().unwrap().appdb, id).unwrap();
    let origin = notes.drops.get(&c.txid()).unwrap().1.as_ref().unwrap();
    assert_eq!(origin.winner, Some(winner.txid()));
    assert!(origin.contested.is_superset(&BTreeSet::from([a, d])));
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
}

/// #170 case 4, S1: as above, but a fork the hub hears truncates the chain
/// while the drop of C waits: the sweep's winner may be gone, so C is not
/// dropped on it when the open ends.
#[test]
fn a_child_of_a_payment_swept_while_another_wallet_opens_stays_after_a_fork() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    let (pause, opening) = another_wallet_opening(&engine, &session);
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    eventually("the drop of C waits for the other wallet's open", || {
        session.hub.deferred_drop_wallets().contains(&id)
    });
    let heard = session.hub.truncations();
    super::deliver(&engine, &session, id, |wm| {
        Box::pin(async move {
            wm.truncate_above(TIP).unwrap();
        })
    });
    assert!(session.hub.truncations() > heard, "the hub heard the fork");
    pause.release.notify_one();
    engine.block_on(opening).unwrap().unwrap();
    assert!(
        live_in_history(&session, id, c.txid()),
        "C is not dropped on a sweep a fork may have undone"
    );
}

/// Key-wallet's sweep of P by `winner`, with no winner block.
fn swept(
    id: WalletId,
    p: &Transaction,
    winner: &Transaction,
) -> platform_wallet::events::WalletEvent {
    swept_by_block(id, p, winner, None)
}

/// [`swept`], by `winner` mined at `at` when it names a height.
fn swept_by_block(
    id: WalletId,
    p: &Transaction,
    winner: &Transaction,
    at: Option<u32>,
) -> platform_wallet::events::WalletEvent {
    use key_wallet::transaction_checking::BlockInfo;
    let block = super::block_with(vec![winner.clone()]).block_hash();
    platform_wallet::events::WalletEvent::TransactionsSwept {
        wallet_id: id.0,
        txids: vec![p.txid()],
        superseded_by: winner.txid(),
        winner_block: at.map(|h| BlockInfo::new(h, block, 0)),
        released_outpoints: Vec::new(),
        balance: Default::default(),
        account_balances: Default::default(),
    }
}

/// Applies the fork key-wallet makes above `TIP` and checks the hub counted
/// it.
fn fork_above_tip(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) {
    let heard = session.hub.truncations();
    super::deliver(engine, session, id, |wm| {
        Box::pin(async move {
            wm.truncate_above(TIP).unwrap();
        })
    });
    assert!(session.hub.truncations() > heard, "the hub heard the fork");
}

/// A transaction of no wallet's, `n` apart from the others.
fn unrelated(n: u8) -> Transaction {
    super::spend_of(
        OutPoint::new(Txid::from_byte_array([n; 32]), 0),
        vec![(super::elsewhere(), 1_000)],
    )
}

/// Answers the session's header lookups with the blocks of `chain`, by
/// height: a height it does not name has no header.
/// Blocks by height, each with its transactions.
type Chain = [(u32, Vec<Transaction>)];

fn headers(session: &NetworkSession, chain: &Chain) {
    let chain: std::collections::HashMap<u32, dashcore::BlockHash> = (chain.iter())
        .map(|(h, txs)| (*h, super::block_with(txs.clone()).block_hash()))
        .collect();
    session.hub.attach_headers(Arc::new(move |height| {
        let hash = chain.get(&height).copied();
        Box::pin(async move { hash })
    }));
}

/// #891: key-wallet sweeps P, and its drop takes C; before the drop takes
/// the write lock, `change` happens to the chain or to P. C may be valid
/// then: it stays, and so does its change.
fn swept_child_after_its_take(
    change: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, &Transaction),
) {
    swept_child_after_its_take_then(change, |_, _, _, _| {});
}

/// [`swept_child_after_its_take`], then `then` happens, and C and its
/// change stay still.
fn swept_child_after_its_take_then(
    change: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, &Transaction),
    then: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, &dyn Fn(&str)),
) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    headers(&session, &[(TIP + 1, vec![foreign()])]);
    reconciles_done(&engine, &session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_drop_child.lock().unwrap() = Some(Arc::clone(&pause));
    session.hub.apply_wallet_event(&swept(id, &p, &winner));
    eventually("the drop took C", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    change(&engine, &session, id, &p);
    pause.release.notify_one();
    drops_done(&engine, &session);
    let kept = |when: &str| {
        assert!(
            live_in_history(&session, id, c.txid()),
            "C is dropped{when}"
        );
        assert!(
            held(&engine, &session, id).contains(&c_change),
            "C's change is not held{when}"
        );
    };
    kept("");
    then(&engine, &session, id, &kept);
    drops_done(&engine, &session);
    kept(" at the end");
}

/// Waits for the reconciles the events started and for any drop under
/// way.
fn drops_done(engine: &Engine, session: &Arc<NetworkSession>) {
    reconciles_done(engine, session);
    engine.block_on({
        let session = Arc::clone(session);
        async move { drop(session.hub.drop_gate.lock().await) }
    });
}

/// #891: a fork the hub hears lands after the drop took C, and the new
/// chain mines P.
#[test]
fn a_swept_payments_child_stays_when_a_fork_after_its_take_mines_the_payment() {
    swept_child_after_its_take(|engine, session, id, p| {
        fork_above_tip(engine, session, id);
        mined(engine, session, id, TIP + 1, vec![p.clone()]);
    });
}

/// #891: with no fork the hub counts and no block, P is InstantSend-locked
/// after the drop took C: the history no longer abandons it, and C stays.
#[test]
fn a_swept_payments_child_stays_when_the_payment_is_locked_after_its_take() {
    swept_child_after_its_take(|engine, session, id, p| {
        let heard = session.hub.truncations();
        instant_lock(engine, session, id, p);
        assert!(
            (session.hub.history.get(&id, &p.txid())).is_some_and(|e| !e.is_abandoned()),
            "the history holds P again"
        );
        assert_eq!(session.hub.truncations(), heard, "no fork is counted");
    });
}

#[test]
fn a_swept_payments_child_stays_when_key_wallet_alone_has_the_parents_lock() {
    swept_child_after_its_take(|engine, session, id, p| {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

        let manager = session.manager().unwrap();
        let txid = p.txid();
        engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let core = &mut wm.get_wallet_info_mut(&id.0).unwrap().core_wallet;
            assert!(
                !core
                    .accounts
                    .all_accounts()
                    .iter()
                    .any(|a| a.has_transaction(&txid))
            );
            core.mark_instant_send_utxos(
                &txid,
                &dashcore::InstantLock {
                    txid,
                    ..Default::default()
                },
            );
            assert!(core.instant_send_locks().contains(&txid));
        });
        assert!(!live_in_history(session, id, txid));
    });
}

#[test]
fn a_swept_payments_child_stays_when_key_wallet_alone_has_a_pending_parent_again() {
    swept_child_after_its_take(|engine, session, id, p| {
        use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

        let manager = session.manager().unwrap();
        let p = p.clone();
        let txid = p.txid();
        engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            wm.process_mempool_transaction(&p, None).await;
            let core = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
            assert!(!core.is_dismissed(&txid));
            assert!(
                core.accounts
                    .all_accounts()
                    .iter()
                    .any(|a| a.has_transaction(&txid))
            );
        });
        assert!(!live_in_history(session, id, txid));
    });
}

/// #891: a fork the hub hears lands after the drop took C, and the new
/// chain is back at the old height without P: the counted fork alone keeps
/// C.
#[test]
fn a_swept_payments_child_stays_when_a_fork_after_its_take_leaves_the_payment_unmined() {
    swept_child_after_its_take(|engine, session, id, _| {
        fork_above_tip(engine, session, id);
        mined(engine, session, id, TIP + 1, vec![unrelated(9)]);
    });
}

/// #891: after the drop took C, key-wallet processes a fork the hub has
/// not heard of, whose new chain passes the hub's height, while P waits
/// unmined in its mempool. The hub counts no fork and holds no P, but
/// key-wallet's processed height moved, and the header chain holds
/// another block at the height C was taken at: C stays, for good, also
/// once the hub hears the fork.
#[test]
fn a_swept_payments_child_stays_when_a_fork_the_hub_has_not_heard_passes_its_height() {
    let lagging: Arc<std::sync::Mutex<Vec<platform_wallet::events::WalletEvent>>> = Arc::default();
    let pump = Arc::clone(&lagging);
    let change =
        move |engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, _: &Transaction| {
            let heard = session.hub.truncations();
            // Straight to key-wallet, not through `deliver`: the hub must not
            // hear this fork or these blocks yet.
            let manager = session.manager().unwrap();
            engine.block_on(async move {
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let mut rx = wm.subscribe_events();
                wm.truncate_above(TIP).unwrap();
                for (height, n) in [(TIP + 1, 9u8), (TIP + 2, 10)] {
                    let block = super::block_with(vec![unrelated(n)]);
                    (wm.process_block_for_wallets(
                        &block,
                        block.block_hash(),
                        height,
                        &BTreeSet::from([id.0]),
                    ))
                    .await;
                    wm.update_wallet_synced_height(&id.0, height);
                }
                pump.lock()
                    .unwrap()
                    .extend(std::iter::from_fn(|| rx.try_recv().ok()));
            });
            headers(
                session,
                &[
                    (TIP + 1, vec![unrelated(9)]),
                    (TIP + 2, vec![unrelated(10)]),
                ],
            );
            assert_eq!(session.hub.truncations(), heard, "the hub heard no fork");
        };
    // Neither a drop before the hub hears the fork nor one after it takes
    // C again.
    swept_child_after_its_take_then(change, |engine, session, id, kept| {
        use dash_spv::EventHandler;
        // The reconcile finds the fork from what key-wallet lost (#1200), or
        // the late event applies it.
        let heard = session.hub.truncations();
        reconciled(engine, session, id);
        kept(" by a drop before the hub heard the fork");
        for event in lagging.lock().unwrap().iter() {
            session.hub.on_wallet_event(event);
        }
        session.hub.settle_rereads();
        assert!(session.hub.truncations() > heard, "the hub heard the fork");
        reconciled(engine, session, id);
    });
}

/// #891: a fork the hub hears lands after the sweep queued C and before
/// the drop took it, and the new chain has not mined P: C stays.
#[test]
fn a_swept_payments_child_stays_when_a_fork_before_its_take_leaves_the_payment_unmined() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    let gate = Arc::new(crate::coins::TestPause::default());
    let holding = {
        let (s, gate) = (Arc::clone(&session), Arc::clone(&gate));
        session.rt.spawn(async move {
            let _held = s.hub.drop_gate.lock().await;
            gate.reached
                .store(true, std::sync::atomic::Ordering::SeqCst);
            gate.release.notified().await;
        })
    };
    eventually("the drop gate is held", || {
        gate.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    session.hub.apply_wallet_event(&swept(id, &p, &winner));
    fork_above_tip(&engine, &session, id);
    gate.release.notify_one();
    engine.block_on(holding).unwrap();
    reconciles_done(&engine, &session);
    engine.block_on({
        let session = Arc::clone(&session);
        async move { drop(session.hub.drop_gate.lock().await) }
    });
    assert!(live_in_history(&session, id, c.txid()), "C is dropped");
    assert!(
        held(&engine, &session, id).contains(&c_change),
        "C's change is not held"
    );
}

#[test]
fn a_swept_childs_buffered_lock_prevents_releasing_its_other_input() {
    use dash_spv::{EventHandler, SyncEvent};

    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    reconciles_done(&engine, &session);
    let _loading = session.hub.begin_lock_replay(id);
    session.hub.on_sync_event(&SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid: c.txid(),
            inputs: c.input.iter().map(|input| input.previous_output).collect(),
            ..Default::default()
        },
        validated: true,
    });
    session
        .hub
        .apply_wallet_event(&swept_by_block(id, &p, &winner, Some(TIP + 1)));
    drops_done(&engine, &session);
    assert!(
        !session
            .hub
            .history
            .read_wallet(&id, |h| h.rescan_holds.contains_key(&d)),
        "the drop released the locked child's other input for a rescan"
    );
    assert!(
        live_in_history(&session, id, c.txid()),
        "the locked child stays"
    );
    assert!(!spendable(&engine, &session, id, d));
}

/// #891, the control: nothing happens after the drop took C, and C goes
/// with P.
#[test]
fn a_swept_payments_child_goes_when_nothing_changes_after_its_take() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session.hub.apply_wallet_event(&swept(id, &p, &winner));
    eventually("C goes", || !live_in_history(&session, id, c.txid()));
}

/// #891: key-wallet sweeps P, by a winner mined at `winner_at` when it
/// names a height, and its drop takes C while the header chain holds
/// `before` and the winner's block; a block without P then lands at
/// `TIP + 2`, and the header chain holds `after`. Key-wallet's processed
/// height rose, so that drop puts C off. `check` runs once the drops the
/// block started are done.
fn block_after_its_take(
    winner_at: Option<u32>,
    (before, after): (&Chain, &Chain),
    check: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, (&Transaction, OutPoint, OutPoint)),
) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    reconciles_done(&engine, &session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    let winners = winner_at.map(|h| (h, vec![winner.clone()]));
    headers(&session, &[before, &Vec::from_iter(winners)].concat());
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_drop_child.lock().unwrap() = Some(Arc::clone(&pause));
    session
        .hub
        .apply_wallet_event(&swept_by_block(id, &p, &winner, winner_at));
    eventually("the drop took C", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let heard = session.hub.truncations();
    headers(&session, after);
    mined(&engine, &session, id, TIP + 2, vec![unrelated(11)]);
    assert_eq!(session.hub.truncations(), heard, "no fork is counted");
    pause.release.notify_one();
    drops_done(&engine, &session);
    check(&engine, &session, id, (&c, c_change, d));
}

/// #891: a block without P lands after the drop took C, on top of the
/// block it was taken at. The header chain still holds that block, so C
/// goes back to the queue, and the drop the block's reconcile runs drops
/// it.
#[test]
fn a_swept_payments_child_goes_when_a_block_after_its_take_leaves_the_payment_unmined() {
    let tip = [(TIP + 1, vec![foreign()])];
    let after = [(TIP + 1, vec![foreign()]), (TIP + 2, vec![unrelated(11)])];
    block_after_its_take(
        None,
        (&tip, &after),
        |engine, session, id, (c, c_change, d)| {
            eventually("C goes", || !live_in_history(session, id, c.txid()));
            drops_done(engine, session);
            assert_child_dropped(engine, session, id, (c, c_change, d), "after the block");
        },
    );
}

/// The drop that put C off, and every drop after it, kept C and its
/// change.
fn kept_after_the_block(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    (c, c_change, _): (&Transaction, OutPoint, OutPoint),
) {
    reconciled(engine, session, id);
    assert!(live_in_history(session, id, c.txid()), "C is dropped");
    assert!(
        held(engine, session, id).contains(&c_change),
        "C's change is not held"
    );
}

/// #891: as above, but the header chain holds no block at the height C
/// was taken at, before or after: nothing shows the winner stands, and C
/// stays.
#[test]
fn a_swept_payments_child_stays_when_a_block_after_its_take_has_no_header_to_stand_on() {
    block_after_its_take(None, (&[], &[]), kept_after_the_block);
}

/// #891: the winner is mined above the height key-wallet had processed at
/// the take (a wallet behind the chain), and after the take a fork
/// replaces the winner's block while the block at that height stands: the
/// winner may be undone, and C stays.
#[test]
fn a_swept_payments_child_stays_when_a_fork_replaces_its_winners_block_above_the_take() {
    let winner_at = TIP + 3;
    let tip = [(TIP + 1, vec![foreign()])];
    let after = [
        (TIP + 1, vec![foreign()]),
        (TIP + 2, vec![unrelated(11)]),
        (winner_at, vec![unrelated(12)]),
    ];
    block_after_its_take(Some(winner_at), (&tip, &after), kept_after_the_block);
}

/// #891: key-wallet sweeps P while another wallet is part-way through its
/// open, so the drop of C waits; then `meanwhile` happens to the chain
/// before the open ends. Returns once the drain and the reconciles are
/// done.
fn swept_while_another_wallet_opens(
    meanwhile: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId),
    check: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, (&Transaction, OutPoint, OutPoint)),
) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    headers(&session, &[(TIP + 1, vec![foreign()])]);
    reconciles_done(&engine, &session);
    let (pause, opening) = another_wallet_opening(&engine, &session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session.hub.apply_wallet_event(&swept(id, &p, &winner));
    reconciled(&engine, &session, id);
    eventually("the drop of C waits for the other wallet's open", || {
        session.hub.deferred_drop_wallets().contains(&id)
    });
    assert!(live_in_history(&session, id, c.txid()), "C waits");
    // No drop is part-way through its take when the chain changes.
    drops_done(&engine, &session);
    meanwhile(&engine, &session, id);
    pause.release.notify_one();
    engine.block_on(opening).unwrap().unwrap();
    drops_done(&engine, &session);
    check(&engine, &session, id, (&c, c_change, d));
}

/// #891 (#857's waiting drops): while the drop of C waits for another
/// wallet's open, key-wallet processes a fork the hub does not hear
/// (dash-spv truncates with its event monitor stopped), whose new chain
/// passes the hub's height and replaces the block C was taken on. The
/// hub counts no truncation, but the sweep's winner may be gone: when C's
/// drop is taken again, it is void, and C stays.
#[test]
fn a_waiting_swept_child_is_void_after_a_fork_the_hub_did_not_hear() {
    waiting_swept_child_after_an_unheard_fork(&[(TIP + 1, 21), (TIP + 2, 22)]);
}

/// #891: as above, but the fork's new chain ends at the height key-wallet
/// had processed when C was taken: only the block at it changed.
#[test]
fn a_waiting_swept_child_is_void_after_a_same_height_fork_the_hub_did_not_hear() {
    waiting_swept_child_after_an_unheard_fork(&[(TIP + 1, 25)]);
}

fn waiting_swept_child_after_an_unheard_fork(fork: &'static [(u32, u8)]) {
    swept_while_another_wallet_opens(
        |engine, session, id| {
            let heard = session.hub.truncations();
            let manager = session.manager().unwrap();
            // Straight to key-wallet, not through `deliver`: the hub hears
            // nothing.
            engine.block_on(async move {
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                wm.truncate_above(TIP).unwrap();
                for &(height, n) in fork {
                    let block = super::block_with(vec![unrelated(n)]);
                    let wallets = BTreeSet::from([id.0]);
                    (wm.process_block_for_wallets(&block, block.block_hash(), height, &wallets))
                        .await;
                    wm.update_wallet_synced_height(&id.0, height);
                }
            });
            let chain: Vec<_> = (fork.iter())
                .map(|&(h, n)| (h, vec![unrelated(n)]))
                .collect();
            headers(session, &chain);
            assert_eq!(session.hub.truncations(), heard, "the hub heard no fork");
        },
        |engine, session, id, (c, c_change, _)| {
            assert!(live_in_history(session, id, c.txid()), "C is dropped");
            assert!(
                held(engine, session, id).contains(&c_change),
                "C's change is not held"
            );
            assert!(
                !session.hub.deferred_drop_wallets().contains(&id),
                "the void drop still waits"
            );
        },
    );
}

/// #891 (#857's waiting drops): while the drop of C waits for another
/// wallet's open, a block without P lands on top of the block C was taken
/// on: the winner stands, and C goes when the open ends.
#[test]
fn a_waiting_swept_child_goes_after_a_block_on_top_of_its_take() {
    swept_while_another_wallet_opens(
        |engine, session, id| {
            headers(
                session,
                &[(TIP + 1, vec![foreign()]), (TIP + 2, vec![unrelated(23)])],
            );
            mined(engine, session, id, TIP + 2, vec![unrelated(23)]);
        },
        |engine, session, id, (c, c_change, d)| {
            eventually("C goes", || !live_in_history(session, id, c.txid()));
            drops_done(engine, session);
            assert_child_dropped(engine, session, id, (c, c_change, d), "after the open");
        },
    );
}

/// #891: with no fork the hub counts, a block after the drop took C mines
/// P.
#[test]
fn a_swept_payments_child_stays_when_a_block_after_its_take_mines_the_payment() {
    swept_child_after_its_take(|engine, session, id, p| {
        let heard = session.hub.truncations();
        mined(engine, session, id, TIP + 2, vec![p.clone()]);
        assert_eq!(session.hub.truncations(), heard, "no fork is counted");
    });
}

/// #170 case 4: the app stops after key-wallet's sweep of P is stored and
/// its marks dropped, before C goes. The next load finds C orphaned (P, which
/// made its coin, is dismissed) and drops it with its winner unknown:
/// D stays out, and so does C's change, also after another restart. The
/// held total counts D, and nothing of P's change, which never exists
/// (#749).
#[test]
fn a_child_orphaned_by_a_sweep_before_a_restart_goes_at_the_load() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                txids: vec![p.txid()],
                superseded_by: winner.txid(),
                winner_mined_height: Some(TIP + 1),
                released_outpoints: Vec::new(),
            }],
            dismissal_changes: vec![Dismissed(p.txid())],
            ..Default::default()
        },
    );
    crate::tx_actions::forget_sent(&session.live().unwrap().appdb, id, &[p.txid()]).unwrap();

    let x = paid.output[d.vout as usize].value;
    let only_d = |session: &NetworkSession, state: &str| {
        assert_eq!(held_total(session, id), (x, 0), "{state}: P's change");
    };

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    only_d(&session, "loaded");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");
    only_d(&session, "rescanned");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
    only_d(&session, "restarted");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned again");
    only_d(&session, "rescanned again");
}

/// What shows that P, whose row is missing, is gone: key-wallet dismissed it, the
/// app noted its sweep, has it abandoned, or found it never valid (where the claim
/// rule takes C). By each alone, C goes at the load.
#[test]
fn a_child_goes_by_each_proof_that_its_parent_is_gone() {
    for proof in ["dismissed", "sweep noted", "never valid", "abandoned"] {
        let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
            payment_and_child_after_a_restart();
        let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
        let dismissed = (proof == "dismissed").then(|| Dismissed(p.txid()));
        store_raw(
            &session,
            id,
            platform_wallet::changeset::CoreChangeSet {
                sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                    txids: vec![p.txid()],
                    superseded_by: winner.txid(),
                    winner_mined_height: Some(TIP + 1),
                    released_outpoints: Vec::new(),
                }],
                dismissal_changes: dismissed.into_iter().collect(),
                ..Default::default()
            },
        );
        crate::tx_actions::forget_sent(&session.live().unwrap().appdb, id, &[p.txid()]).unwrap();
        let copy = dashcore::consensus::encode::serialize_hex(&p);
        match proof {
            "sweep noted" => swept_before_a_restart(&session, id, &p, winner.txid()),
            "never valid" => {
                let verdict = r#"{"cause":"invalidSource"}"#;
                set_mark(&session, id, &format!("dropped:{}", p.txid()), verdict);
            }
            "abandoned" => set_mark(&session, id, &format!("abandoned:{}", p.txid()), &copy),
            _ => {}
        }
        let session = reopen(&engine, session);
        assert_child_dropped(&engine, &session, id, (&c, c_change, d), proof);
    }
}

/// Key-wallet's own sweep of P stores P's dismissal with it. Without a note or a
/// sent mark of the app's, C goes at the load by that alone.
#[test]
fn a_sweep_leaves_its_dismissal_in_the_store() {
    a_sweep_without_the_apps_note(false);
}

/// With the app's sent mark of P, both stay unconfirmed, and nothing of them or of
/// the coins the winner spent can be spent. An abandon of P ends both.
#[test]
fn a_sent_payment_without_the_note_of_its_sweep_can_be_abandoned() {
    a_sweep_without_the_apps_note(true);
}

fn a_sweep_without_the_apps_note(sent: bool) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    let manager = session.manager().unwrap();
    let mined_winner = winner.clone();
    // Straight to key-wallet: only the store's own adapter hears it.
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let block = super::block_with(vec![mined_winner]);
        let wallets = BTreeSet::from([id.0]);
        (wm.process_block_for_wallets(&block, block.block_hash(), TIP + 1, &wallets)).await;
        wm.update_wallet_synced_height(&id.0, TIP + 1);
    });
    let store = session.data_dir().join(crate::session::WALLET_DB_FILE);
    let count = |sql: &str| -> i64 {
        use rusqlite::{Connection, OpenFlags};
        let conn = Connection::open_with_flags(&store, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let txid = AsRef::<[u8]>::as_ref(&p.txid()).to_vec();
        conn.query_row(sql, [txid], |r| r.get(0)).unwrap()
    };
    let dismissed = "SELECT count(*) FROM core_dismissed_txids WHERE txid = ?1 AND abandoned = 0";
    let row = "SELECT count(*) FROM core_transactions WHERE txid = ?1";
    eventually("the sweep is stored", || count(row) == 0);
    assert_eq!(count(dismissed), 1, "without its dismissal");
    {
        let live = session.live().unwrap();
        let noted = crate::tx_actions::load_swept_by(&live.appdb, id).unwrap();
        assert!(noted.is_empty(), "the app noted it");
        if !sent {
            crate::tx_actions::forget_sent(&live.appdb, id, &[p.txid()]).unwrap();
        }
    }

    let session = reopen(&engine, session);
    if !sent {
        assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
        return;
    }
    let p_change = change_of(&p, &own_scripts(&engine, &session, id));
    let all = |session: &Arc<NetworkSession>, waits: bool, when: &str| {
        for tx in [&p, &c] {
            assert_eq!(live_in_history(session, id, tx.txid()), waits, "{when}");
            let extras = engine.block_on(session.tx_detail_extras(id, tx.txid()));
            assert_eq!(extras.unwrap().can_abandon, waits, "{when}");
        }
        for coin in [a, d, p_change, c_change] {
            assert!(!spendable(&engine, session, id, coin), "{when}: {coin}");
        }
    };
    all(&session, true, "loaded");
    mined(&engine, &session, id, TIP + 2, vec![unrelated(31)]);
    reconciled(&engine, &session, id);
    let session = reopen(&engine, session);
    all(&session, true, "a block and a start later");
    super::own_spend_disk_tests::abandon(&engine, &session, id, p.txid());
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    all(&session, false, "abandoned");
    let session = reopen(&engine, session);
    all(&session, false, "started again");
}

/// Nothing says what became of P, whose row is missing. C stays unconfirmed, and
/// nothing of its change or P's can be spent. An abandon of C gives D back, and only
/// D; where the winner spent D too, C goes by that and D stays out.
#[test]
fn a_child_of_a_payment_nothing_is_known_of_can_be_abandoned() {
    for spends_d in [false, true] {
        let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
            payment_and_child_after_a_restart();
        let coins = if spends_d { vec![a, d] } else { vec![a] };
        let winner = foreign_winner(&engine, &session, id, &paid, &coins);
        let p_change = change_of(&p, &own_scripts(&engine, &session, id));
        store_raw(
            &session,
            id,
            platform_wallet::changeset::CoreChangeSet {
                sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                    txids: vec![p.txid()],
                    superseded_by: winner.txid(),
                    winner_mined_height: Some(TIP + 1),
                    released_outpoints: Vec::new(),
                }],
                ..Default::default()
            },
        );
        crate::tx_actions::forget_sent(&session.live().unwrap().appdb, id, &[p.txid()]).unwrap();
        let only = |session: &Arc<NetworkSession>, free: &[OutPoint], state: &str| {
            for coin in [a, d, p_change, c_change] {
                let offered = spendable(&engine, session, id, coin);
                assert_eq!(offered, free.contains(&coin), "{spends_d}, {state}: {coin}");
            }
        };

        let session = reopen(&engine, session);
        assert!(live_in_history(&session, id, c.txid()), "{spends_d}: C");
        only(&session, &[], "loaded");
        let extras = session.tx_detail_extras(id, c.txid());
        assert!(
            engine.block_on(extras).unwrap().can_abandon,
            "{spends_d}: C"
        );
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
        reconciled(&engine, &session, id);
        assert_eq!(live_in_history(&session, id, c.txid()), !spends_d);
        only(&session, &[], "scanned");
        if spends_d {
            continue;
        }
        super::own_spend_disk_tests::abandon(&engine, &session, id, c.txid());
        reconciled(&engine, &session, id);
        let from = synced(&engine, &session, id);
        assert!(from < FUNDED_AT, "D's block is read again, not from {from}");
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
        reconciled(&engine, &session, id);
        only(&session, &[d], "abandoned");
        let session = reopen(&engine, session);
        assert!(!live_in_history(&session, id, c.txid()), "started again: C");
        only(&session, &[d], "started again");
    }
}

/// #891 (#857's waiting drops): as above, but the orphan pass of a load
/// meets another wallet whose history is not whole, and the drop of C
/// waits; a block lands on top of the chain before that wallet is closed.
/// The block leaves the drop's take standing: C goes at the close.
#[test]
fn a_child_orphaned_by_a_sweep_goes_after_a_block_while_another_wallets_history_is_not_whole() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                txids: vec![p.txid()],
                superseded_by: winner.txid(),
                winner_mined_height: Some(TIP + 1),
                released_outpoints: Vec::new(),
            }],
            dismissal_changes: vec![Dismissed(p.txid())],
            ..Default::default()
        },
    );
    crate::tx_actions::forget_sent(&session.live().unwrap().appdb, id, &[p.txid()]).unwrap();
    let chain: Vec<_> = (FUNDED_AT..=TIP + 2)
        .map(|h| (h, vec![unrelated(h as u8)]))
        .collect();
    headers(&session, &chain);
    let other = super::own_spend_disk_tests::second_wallet(&engine, &session);
    (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    eventually(
        "the orphan drop of C waits for the other wallet's history",
        || session.hub.deferred_drop_wallets().contains(&id),
    );
    assert!(live_in_history(&session, id, c.txid()), "C waits");
    mined(
        &engine,
        &session,
        id,
        TIP + 2,
        vec![unrelated((TIP + 2) as u8)],
    );
    engine.block_on(session.unload_wallet(other)).unwrap();
    eventually("C goes", || !live_in_history(&session, id, c.txid()));
    drops_done(&engine, &session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "after the close");
}

/// #891: as above, but key-wallet processes a block while the load's
/// orphan drop of C is between its take and the write lock. The drop is
/// put off with the block at its take's height, which the header chain
/// still holds at the load's next drop: C goes then.
#[test]
fn a_child_orphaned_by_a_sweep_goes_after_a_block_between_its_take_and_the_lock() {
    orphan_after_its_take(
        |_| vec![unrelated((TIP + 2) as u8)],
        |engine, session, id, (c, c_change, d)| {
            eventually("C goes", || !live_in_history(session, id, c.txid()));
            drops_done(engine, session);
            assert_child_dropped(engine, session, id, (c, c_change, d), "after the load");
        },
    );
}

/// #891: as above, but the block mines P, C's gone parent: C is valid,
/// and stays.
#[test]
fn a_child_orphaned_by_a_sweep_stays_when_a_block_between_its_take_and_the_lock_mines_its_parent() {
    orphan_after_its_take(
        |p| vec![p.clone()],
        |engine, session, id, (c, c_change, _)| {
            assert!(live_in_history(session, id, c.txid()), "C is dropped");
            assert!(
                held(engine, session, id).contains(&c_change),
                "C's change is not held"
            );
        },
    );
}

/// The app stopped after key-wallet's sweep of P was stored, before C
/// went; key-wallet then processes a block of `block(P)` while a load's
/// orphan drop of C is between its take and the write lock.
fn orphan_after_its_take(
    block: impl FnOnce(&Transaction) -> Vec<Transaction>,
    check: impl FnOnce(&Engine, &Arc<NetworkSession>, WalletId, (&Transaction, OutPoint, OutPoint)),
) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    store_raw(
        &session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                txids: vec![p.txid()],
                superseded_by: winner.txid(),
                winner_mined_height: Some(TIP + 1),
                released_outpoints: Vec::new(),
            }],
            dismissal_changes: vec![Dismissed(p.txid())],
            ..Default::default()
        },
    );
    crate::tx_actions::forget_sent(&session.live().unwrap().appdb, id, &[p.txid()]).unwrap();
    let txs = block(&p);
    let mut chain: Vec<_> = (FUNDED_AT..=TIP + 1)
        .map(|h| (h, vec![unrelated(h as u8)]))
        .collect();
    chain.push((TIP + 2, txs.clone()));
    headers(&session, &chain);
    engine.block_on(session.unload_wallet(id)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_drop_orphan.lock().unwrap() = Some(Arc::clone(&pause));
    let loading = {
        let session = Arc::clone(&session);
        (session.rt.clone()).spawn(async move { session.load_wallet(id).await })
    };
    eventually("the load's orphan drop took C", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let manager = session.manager().unwrap();
    // Straight to key-wallet: the load holds the drop gate.
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let block = super::block_with(txs);
        let wallets = BTreeSet::from([id.0]);
        (wm.process_block_for_wallets(&block, block.block_hash(), TIP + 2, &wallets)).await;
        wm.update_wallet_synced_height(&id.0, TIP + 2);
    });
    pause.release.notify_one();
    engine.block_on(loading).unwrap().unwrap();
    drops_done(&engine, &session);
    check(&engine, &session, id, (&c, c_change, d));
}

/// #170 case 4: C relayed between key-wallet's sweep of P and the
/// reconcile that drops C: key-wallet records C this session, and C goes
/// all the same.
#[test]
fn a_child_relayed_between_the_sweep_and_the_reconcile_goes() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    {
        let gate = engine.block_on(session.hub.drop_gate.lock());
        mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
        echo(&engine, &session, id, &c);
        drop(gate);
    }
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
}

/// What [`a_beaten_payments_child_after_the_funding_scan`] returns.
type BeatenChildAfterScan = (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    BTreeSet<OutPoint>,
    OutPoint,
    Vec<(u32, Vec<Transaction>)>,
);

/// #170 case 4 with no relay: P and C stored, a winner of A that pays the
/// wallet mined after a restart, after the funding. P and C go, and D,
/// which only C spent, counts once its funding block is scanned again.
/// Returns the session then, what the wallet holds, D, and the blocks of
/// the funding and the winner.
fn a_beaten_payments_child_after_the_funding_scan() -> BeatenChildAfterScan {
    let (dir, engine, session, id, paid) = wallet_funded_unmined();
    let (a, d) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let p_change = change_of(&p, &own_scripts(&engine, &session, id));
    let c = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![p_change, d]),
        COIN,
        false,
    );
    mempool(&engine, &session, id, &c);
    wait_stored(&session, id, &[p.txid(), c.txid()]);

    let session = reopen(&engine, session);
    let winner = rival(&engine, &session, id, &paid, a.vout);
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "P goes");
    assert!(!live_in_history(&session, id, c.txid()), "C goes");
    mined(&engine, &session, id, TIP, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    let mut want = funding_but(&paid, &[a]);
    want.insert(OutPoint::new(winner.txid(), 1));
    assert_holds(&engine, &session, id, &want, "funding scanned");
    assert!(spendable(&engine, &session, id, d), "D is free");
    let chain = vec![(TIP, vec![paid]), (TIP + 1, vec![winner])];
    (dir, engine, session, id, want, d, chain)
}

#[test]
fn a_child_of_a_beaten_payment_frees_its_other_coin_after_the_funding_scan() {
    a_beaten_payments_child_after_the_funding_scan();
}

/// The same, after another restart: D still counts.
#[test]
fn a_child_of_a_beaten_payment_frees_its_other_coin_through_a_restart() {
    let (_dir, engine, session, id, want, d, _) = a_beaten_payments_child_after_the_funding_scan();
    let session = reopen(&engine, session);
    assert_holds(&engine, &session, id, &want, "after a restart");
    assert!(
        spendable(&engine, &session, id, d),
        "D is free after a restart"
    );
    assert_eq!(stored_spent(&session, id, d), Some(false));
}

/// Tools ▸ Repair ▸ Rescan from birth, with SPV's client installed
/// without its run loop: the scan is [`filter_scan`].
fn rescan_from_birth(engine: &Engine, session: &Arc<NetworkSession>) {
    let s = Arc::clone(session);
    engine
        .block_on(session.on_runtime(async move {
            let config = s.spv_config()?;
            let dir = std::path::Path::new(crate::session::SPV_DIR);
            crate::fsutil::create_owned_dir(s.data_dir(), dir)?;
            s.manager()?.spv().start(config).await?;
            Ok(())
        }))
        .unwrap();
    engine
        .block_on(session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
}

/// dash-spv's filter scan over `chain`, the blocks that pay or spend the
/// wallet's coins: a block at or below key-wallet's checkpoint is skipped,
/// one above it is processed and the checkpoint moves to its height.
/// Returns the heights it fetched, once the rescan is back.
fn filter_scan(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    chain: &[(u32, Vec<Transaction>)],
) -> Vec<u32> {
    let mut fetched = Vec::new();
    for (height, txs) in chain {
        if *height > synced(engine, session, id) {
            mined(engine, session, id, *height, txs.clone());
            fetched.push(*height);
        }
    }
    eventually("the rescan is back", || {
        session.rescan_progress().unwrap().is_none()
    });
    fetched
}

/// A further rescan after a restart keeps a dropped child's released coin free.
#[test]
fn a_rescan_after_a_restart_keeps_the_coin_a_beaten_payments_child_freed() {
    let (_dir, engine, session, id, want, d, chain) =
        a_beaten_payments_child_after_the_funding_scan();
    let session = reopen(&engine, session);
    assert!(held(&engine, &session, id).contains(&d), "restarted: D");
    assert_eq!(stored_spent(&session, id, d), Some(false), "restarted");

    rescan_from_birth(&engine, &session);
    let fetched = filter_scan(&engine, &session, id, &chain);
    let back = |session: &Arc<NetworkSession>, state: &str| {
        assert_holds(&engine, session, id, &want, state);
        assert!(spendable(&engine, session, id, d), "{state}: D is not free");
        assert_eq!(stored_spent(session, id, d), Some(false), "{state}");
    };
    back(&session, "rescanned");
    assert_eq!(fetched, [TIP, TIP + 1], "the rescan fetched");
    let session = reopen(&engine, session);
    back(&session, "rescanned, a restart");
}

/// #957, never while D has a spender: the wallet holds `want` with D spent
/// by `q`, then restarts and rescans from birth over `chain`. D stays out,
/// also after another restart.
fn a_rescan_after_a_restart_keeps_d_spent(
    (engine, session, id): (&Engine, Arc<NetworkSession>, WalletId),
    want: &BTreeSet<OutPoint>,
    d: OutPoint,
    chain: &[(u32, Vec<Transaction>)],
    fetched: &[u32],
) {
    let kept = |session: &Arc<NetworkSession>, state: &str| {
        assert_holds(engine, session, id, want, state);
        assert!(!spendable(engine, session, id, d), "{state}: D is offered");
    };
    kept(&session, "spent");
    let session = reopen(engine, session);
    kept(&session, "restarted");
    rescan_from_birth(engine, &session);
    assert_eq!(filter_scan(engine, &session, id, chain), fetched);
    kept(&session, "rescanned");
    let session = reopen(engine, session);
    kept(&session, "rescanned, a restart");
}

/// A payment Q of D, the coin a beaten payment's child spent, mined after
/// the funding scan: the rescan fetches Q's block after the funding block.
#[test]
fn a_rescan_after_a_restart_keeps_out_the_coin_a_mined_payment_spent() {
    let (_dir, engine, session, id, mut want, d, mut chain) =
        a_beaten_payments_child_after_the_funding_scan();
    let q = send_when_free(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![d]),
        COIN / 2,
    );
    mempool(&engine, &session, id, &q);
    mined(&engine, &session, id, TIP + 2, vec![q.clone()]);
    want.remove(&d);
    want.insert(change_of(&q, &own_scripts(&engine, &session, id)));
    chain.push((TIP + 2, vec![q]));
    a_rescan_after_a_restart_keeps_d_spent(
        (&engine, session, id),
        &want,
        d,
        &chain,
        &[TIP, TIP + 1, TIP + 2],
    );
}

/// A payment Q of D, the coin a beaten payment's child spent, sent after
/// the funding scan and not mined: nothing beats it, so it keeps D.
#[test]
fn a_rescan_after_a_restart_keeps_out_the_coin_a_pending_payment_spends() {
    let (_dir, engine, session, id, mut want, d, chain) =
        a_beaten_payments_child_after_the_funding_scan();
    let q = send_when_free(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![d]),
        COIN / 2,
    );
    mempool(&engine, &session, id, &q);
    wait_stored(&session, id, &[q.txid()]);
    want.remove(&d);
    want.insert(change_of(&q, &own_scripts(&engine, &session, id)));
    a_rescan_after_a_restart_keeps_d_spent(
        (&engine, session, id),
        &want,
        d,
        &chain,
        &[TIP, TIP + 1],
    );
}

/// A payment without change mined after a restart: key-wallet may hold no
/// record of it, and its block is the spend it observed of its coin. It is
/// not taken for beaten: it stays in the history.
#[test]
fn a_mined_payment_without_change_stays_in_the_history() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN,
        true,
    );
    assert_eq!(p.output.len(), 1, "no change");
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);

    let session = reopen(&engine, session);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    reconciled(&engine, &session, id);
    assert!(live_in_history(&session, id, p.txid()), "the payment stays");
    assert!(!abandon_marked(&session, id, p.txid()));
}

/// How Activity shows `txid`, and whether Abandon and Resend are offered.
fn shown(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txid: Txid,
) -> (Option<TxStatusKind>, bool, bool) {
    session.hub.settle_rereads();
    let row = (super::rows(engine, session, id).into_iter()).find(|r| r.0 == txid.to_string());
    let extras = engine.block_on(session.tx_detail_extras(id, txid)).unwrap();
    (row.map(|r| r.1), extras.can_abandon, extras.can_resend)
}

/// Waits until `txid` is shown so: the store hears of a block through a task of its own.
fn becomes(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txid: Txid,
    (want, case): ((Option<TxStatusKind>, bool, bool), &str),
) {
    let what = format!("{case}: {want:?}");
    eventually(&what, || shown(engine, session, id, txid) == want);
}

/// Waits until the store has the block that spent `coin`.
fn spend_stored(
    session: &NetworkSession,
    id: WalletId,
    coin: OutPoint,
    block: dashcore::BlockHash,
) {
    let persister = Arc::clone(&session.live().unwrap().persister);
    eventually("the spend is stored", || {
        let spends = persister.block_spent_outpoints(&id.0).unwrap();
        (spends.get(&coin)).is_some_and(|s| s.block_hash == block)
    });
}

const CONFIRMED: (Option<TxStatusKind>, bool, bool) = (Some(TxStatusKind::Confirmed), false, false);

/// A payment of the wallet's first coin, without change if it is of the `whole`
/// coin, stored out of a block, and `reopened` if so.
fn payment_not_mined_yet(
    whole: bool,
    reopened: bool,
) -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let amount = if whole { COIN } else { COIN / 2 };
    let coin = CoinSource::Outpoints(vec![a]);
    let p = send(&engine, &session, id, coin, amount, whole);
    assert_eq!(p.output.len(), if whole { 1 } else { 2 });
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = match reopened {
        true => reopen(&engine, session),
        false => session,
    };
    let status = shown(&engine, &session, id, p.txid()).0;
    assert_eq!(status, Some(TxStatusKind::Unconfirmed));
    (dir, engine, session, id, paid, p)
}

/// The next start, with `headers` as the stored chain.
pub(super) fn next_start(
    engine: &Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    headers: &[(u32, dashcore::BlockHash)],
) -> Arc<NetworkSession> {
    let session = reopen(engine, session);
    header_chain(&session, headers);
    // As a start of dash-spv does.
    let manager = session.manager().unwrap();
    engine.block_on(session.follow_forks(&manager));
    drop(manager);
    engine.block_on(session.reread_balances(id));
    session
}

fn block_of(tx: &Transaction) -> dashcore::BlockHash {
    super::block_with(vec![tx.clone()]).block_hash()
}

/// The blocks above `height` are replaced. As dash-spv does on a fork, no event says so
/// unless `heard`: a later read of the wallet finds it.
fn replaced_above(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    (height, heard): (u32, bool),
) {
    if heard {
        super::deliver(engine, session, id, move |wm| {
            Box::pin(async move {
                wm.truncate_above(height).unwrap();
            })
        });
        return;
    }
    let manager = session.manager().unwrap();
    engine.block_on(async {
        let wm = manager.wallet_manager_arc();
        wm.write().await.truncate_above(height).unwrap();
    });
}

const UNCONFIRMED: (Option<TxStatusKind>, bool, bool) =
    (Some(TxStatusKind::Unconfirmed), true, true);
const IN_A_BLOCK: (Option<TxStatusKind>, bool, bool) =
    (Some(TxStatusKind::Confirming), false, false);

/// A payment shows as confirmed once a block has it, with change or without, sent in
/// this session or an earlier one, and at the next start too.
#[test]
fn a_mined_payment_is_confirmed() {
    for (whole, reopened) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("whole {whole}, reopened {reopened}");
        let (_dir, engine, mut session, id, _, p) = payment_not_mined_yet(whole, reopened);
        let chain = [(TIP + 1, block_of(&p))];
        header_chain(&session, &chain);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        for height in TIP + 2..=TIP + 8 {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        reconciled(&engine, &session, id);
        let paid_out = if whole { p.output[0].value } else { COIN / 2 };
        let left = 11 * COIN + p.output.iter().map(|o| o.value).sum::<u64>() - paid_out;
        let is = |session: &Arc<NetworkSession>, when: &str| {
            let case = format!("{case}, {when}");
            becomes(&engine, session, id, p.txid(), (CONFIRMED, &case));
            let b = balances(session, id);
            assert_eq!((b.confirmed, b.total), (left, left), "{case}, {when}");
        };
        is(&session, "mined");
        relay(&engine, &session, id, &p);
        is(&session, "heard from a peer again");
        for start in ["the next start", "one more"] {
            session = next_start(&engine, session, id, &chain);
            is(&session, start);
        }
        assert!(try_abandon(&engine, &session, id, p.txid()).is_err());
    }
}

/// As [`payment_not_mined_yet`], of the first `coins` and without change, in this
/// session.
pub(super) fn coins_not_mined_yet(
    coins: usize,
) -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id, paid) = funded_wallet_and_funding();
    let source = (0..coins as u32).map(|n| OutPoint::new(paid.txid(), n));
    let source = CoinSource::Outpoints(source.collect());
    let p = send(&engine, &session, id, source, coins as u64 * COIN, true);
    assert_eq!((p.input.len(), p.output.len()), (coins, 1));
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    (dir, engine, session, id, paid, p)
}

/// So does a payment of two coins, without change.
#[test]
fn a_mined_payment_of_two_coins_is_confirmed() {
    let (_dir, engine, session, id, _, p) = coins_not_mined_yet(2);
    let chain = [(TIP + 1, block_of(&p))];
    let session = next_start(&engine, session, id, &chain);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, ""));
    let session = next_start(&engine, session, id, &chain);
    becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, ""));
}

/// Another transaction that spends a payment's coin in a block does not confirm the
/// payment.
#[test]
fn another_spend_of_its_coin_does_not_confirm_a_payment() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let other = super::spend_of(
        OutPoint::new(paid.txid(), 0),
        vec![(super::elsewhere(), COIN / 2)],
    );
    let chain = [(TIP + 1, block_of(&other))];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![other]);
    mined(&engine, &session, id, TIP + 2, vec![foreign()]);
    spend_stored(&session, id, OutPoint::new(paid.txid(), 0), chain[0].1);
    session.hub.settle_rereads();
    let out_of_a_block = |session: &Arc<NetworkSession>| {
        let entry = session.hub.history.get(&id, &p.txid()).unwrap();
        entry.context.block_info().is_none()
    };
    assert!(out_of_a_block(&session));
    assert!(out_of_a_block(&next_start(&engine, session, id, &chain)));
}

/// A payment without change is out of a block again when the network replaced its
/// block, until another has it: whether it was in the first one in the session that
/// sent it or later, and whether an event says so.
#[test]
fn a_payment_without_change_is_unconfirmed_when_its_block_is_replaced() {
    let cases = [true, false].map(|sent_before| [true, false].map(|heard| (sent_before, heard)));
    for (sent_before, heard) in cases.into_iter().flatten() {
        let case = format!("sent before {sent_before}, heard {heard}");
        let (_dir, engine, mut session, id, paid, p) = payment_not_mined_yet(true, sent_before);
        let is = |session: &Arc<NetworkSession>, want, case: &str| {
            becomes(&engine, session, id, p.txid(), (want, case));
        };
        let first = [(TIP + 1, block_of(&p))];
        header_chain(&session, &first);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        mined(&engine, &session, id, TIP + 2, vec![foreign()]);
        is(&session, IN_A_BLOCK, &case);
        if !sent_before {
            // The payment is stored in the first block.
            session = next_start(&engine, session, id, &first);
            is(&session, IN_A_BLOCK, &case);
        }
        let other = super::block_with(vec![foreign(), p.clone()]).block_hash();
        let chain = [(TIP + 1, other)];
        if sent_before {
            replaced_above(&engine, &session, id, (TIP + 1, heard));
            engine.block_on(session.reread_balances(id));
            is(&session, IN_A_BLOCK, &format!("{case}, a later block"));
            header_chain(&session, &[]);
            replaced_above(&engine, &session, id, (TIP, heard));
            engine.block_on(session.reread_balances(id));
            is(&session, UNCONFIRMED, &format!("{case}, replaced"));
            let a = OutPoint::new(paid.txid(), 0);
            assert!(!spendable(&engine, &session, id, a), "{case}");
            assert_eq!(balances(&session, id).total, 11 * COIN, "{case}");
        } else {
            replaced_above(&engine, &session, id, (TIP, heard));
        }
        session = next_start(&engine, session, id, &chain);
        if sent_before {
            is(&session, UNCONFIRMED, &format!("{case}, the next start"));
        }
        mined(&engine, &session, id, TIP + 1, vec![foreign(), p.clone()]);
        is(&session, IN_A_BLOCK, &format!("{case}, mined again"));
        session = next_start(&engine, session, id, &chain);
        is(
            &session,
            IN_A_BLOCK,
            &format!("{case}, mined again, a start on"),
        );
        let entry = session.hub.history.get(&id, &p.txid()).unwrap();
        let block = entry.context.block_info().map(|b| b.block_hash());
        assert_eq!(block, Some(other), "{case}");
    }
}

/// The same in one session: the payment is known in the block that has it next, and its
/// coin stays out all the while.
#[test]
fn a_payment_without_change_is_known_when_the_next_block_has_it() {
    for heard in [false, true] {
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, false);
        let case = format!("heard {heard}");
        let a = OutPoint::new(paid.txid(), 0);
        let is_out = |session: &Arc<NetworkSession>| {
            assert!(!spendable(&engine, session, id, a), "{case}");
            assert_eq!(balances(session, id).total, 11 * COIN, "{case}");
        };
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        for round in 1..3 {
            replaced_above(&engine, &session, id, (TIP, heard));
            engine.block_on(session.reread_balances(id));
            let status = shown(&engine, &session, id, p.txid()).0;
            assert_eq!(status, Some(TxStatusKind::Unconfirmed), "{case}, {round}");
            is_out(&session);
            let block = vec![foreign(), p.clone()];
            mined(&engine, &session, id, TIP + 1, block);
            becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
            is_out(&session);
        }
        let block = super::block_with(vec![foreign(), p.clone()]).block_hash();
        let session = next_start(&engine, session, id, &[(TIP + 1, block)]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
        is_out(&session);
    }
}

/// And when an earlier session stored it in its block.
#[test]
fn a_stored_payment_without_change_is_known_when_the_next_block_has_it() {
    for heard in [false, true] {
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, false);
        let case = format!("heard {heard}");
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        let session = next_start(&engine, session, id, &[(TIP + 1, block_of(&p))]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
        header_chain(&session, &[]);
        replaced_above(&engine, &session, id, (TIP, heard));
        engine.block_on(session.reread_balances(id));
        eventually(&format!("{case}: out of its block"), || {
            shown(&engine, &session, id, p.txid()).0 == Some(TxStatusKind::Unconfirmed)
        });
        let block = super::block_with(vec![foreign(), p.clone()]).block_hash();
        header_chain(&session, &[(TIP + 1, block)]);
        mined(&engine, &session, id, TIP + 1, vec![foreign(), p.clone()]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
        let a = OutPoint::new(paid.txid(), 0);
        assert!(!spendable(&engine, &session, id, a), "{case}");
        assert_eq!(balances(&session, id).total, 11 * COIN, "{case}");
    }
}

/// So it is where the history learns from a second scan who spent its coin, also once a
/// ChainLock made that block final. A block with another spend of that coin does not confirm
/// it.
#[test]
fn a_stored_payment_without_change_is_known_after_a_second_scan() {
    for (its_own, final_block) in [(true, false), (false, false), (true, true)] {
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, false);
        let a = OutPoint::new(paid.txid(), 0);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        let session = next_start(&engine, session, id, &[(TIP + 1, block_of(&p))]);
        header_chain(&session, &[]);
        session.hub.settle_rereads();
        let pause = Arc::new(crate::coins::TestPause::default());
        let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
        *session.hub.pause_spend_claims.lock().unwrap() = Some(Arc::clone(&pause));
        replaced_above_unsettled(&engine, &session, id, TIP);
        assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
        let spend = match its_own {
            true => p.clone(),
            false => super::spend_of(a, vec![(super::elsewhere(), COIN / 2)]),
        };
        let txs = vec![foreign(), spend];
        let again = txs.clone();
        let next = super::block_with(txs.clone()).block_hash();
        header_chain(&session, &[(TIP + 1, next)]);
        unsettled(&engine, &session, id, move |wm| {
            Box::pin(async move {
                let block = super::block_with(txs);
                let ids = std::collections::BTreeSet::from([id.0]);
                wm.process_block_for_wallets(&block, block.block_hash(), TIP + 1, &ids)
                    .await;
                if final_block {
                    wm.apply_chain_lock(dashcore::ChainLock {
                        block_height: TIP + 1,
                        block_hash: block.block_hash(),
                        signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                    });
                }
                wm.update_wallet_synced_height(&id.0, TIP + 1);
            })
        });
        pause.release.notify_one();
        let synced = |session: &NetworkSession| {
            use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
            let manager = session.manager().unwrap();
            let wm = manager.wallet_manager_arc();
            let read = engine.block_on(async { wm.read().await });
            read.get_wallet_info(&id.0)
                .unwrap()
                .core_wallet
                .synced_height()
        };
        eventually("the block is scanned again", || synced(&session) == TIP);
        session.hub.settle_rereads();
        mined(&engine, &session, id, TIP + 1, again);
        session.hub.settle_rereads();
        let status = |session: &Arc<NetworkSession>| shown(&engine, session, id, p.txid()).0;
        let right = |session: &Arc<NetworkSession>, when: &str| {
            let is = |s| matches!(s, Some(TxStatusKind::Confirming | TxStatusKind::Confirmed));
            match its_own {
                true => eventually(when, || is(status(session))),
                false => assert_eq!(status(session), Some(TxStatusKind::Unconfirmed), "{when}"),
            }
        };
        right(&session, "in the session");
        assert!(!spendable(&engine, &session, id, a));
        let session = next_start(&engine, session, id, &[(TIP + 1, next)]);
        right(&session, "a restart");
        assert!(!spendable(&engine, &session, id, a));
    }
}

/// It is known whenever the wallet claims its coin: before the block is processed, before that
/// block counts as scanned, or after it, also where the app ends then. The block is scanned
/// again once at most.
#[test]
fn a_stored_payment_without_change_is_known_whenever_its_coin_is_claimed() {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    use platform_wallet::key_wallet_manager::WalletInterface;
    let when = ["before the block", "before it counts", "after it counts"];
    for (when, ends) in when.into_iter().flat_map(|w| [(w, false), (w, true)]) {
        let case = format!("{when}, the app ends {ends}");
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, false);
        let a = OutPoint::new(paid.txid(), 0);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        let session = next_start(&engine, session, id, &[(TIP + 1, block_of(&p))]);
        header_chain(&session, &[]);
        session.hub.settle_rereads();
        let state = |session: &NetworkSession| {
            let manager = session.manager().unwrap();
            let wm = manager.wallet_manager_arc();
            let wm = engine.block_on(async { wm.read().await });
            let info = wm.get_wallet_info(&id.0).unwrap();
            (
                info.core_wallet.synced_height(),
                wm.wallet_account_generation(&id.0),
            )
        };
        let pause = Arc::new(crate::coins::TestPause::default());
        let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
        *session.hub.pause_spend_claims.lock().unwrap() = Some(Arc::clone(&pause));
        replaced_above_unsettled(&engine, &session, id, TIP);
        assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
        let claims = |at: &str| {
            if at == when {
                pause.release.notify_one();
                session.hub.settle_rereads();
            }
        };
        let txs = vec![foreign(), p.clone()];
        let next = super::block_with(txs.clone()).block_hash();
        header_chain(&session, &[(TIP + 1, next)]);
        claims("before the block");
        // As dash-spv scans a batch: a wallet rewound meanwhile stays behind.
        let (_, scanned) = state(&session);
        let block = super::block_with(txs.clone());
        unsettled(&engine, &session, id, move |wm| {
            Box::pin(async move {
                let ids = std::collections::BTreeSet::from([id.0]);
                wm.process_block_for_wallets(&block, block.block_hash(), TIP + 1, &ids)
                    .await;
            })
        });
        claims("before it counts");
        if state(&session).1 == scanned {
            unsettled(&engine, &session, id, move |wm| {
                Box::pin(async move { wm.update_wallet_synced_height(&id.0, TIP + 1) })
            });
        }
        claims("after it counts");
        let session = match ends {
            true => next_start(&engine, session, id, &[(TIP + 1, next)]),
            false => session,
        };
        let mut scans = 0;
        while state(&session).0 < TIP + 1 {
            scans += 1;
            for height in state(&session).0 + 1..=TIP + 1 {
                let txs = match height == TIP + 1 {
                    true => txs.clone(),
                    false => vec![foreign()],
                };
                mined(&engine, &session, id, height, txs);
            }
            session.hub.settle_rereads();
            assert!(scans < 3, "{case}: it ends");
        }
        assert_eq!(scans, usize::from(when != "before the block"), "{case}");
        let status = |session: &Arc<NetworkSession>| shown(&engine, session, id, p.txid()).0;
        let is = |s| matches!(s, Some(TxStatusKind::Confirming | TxStatusKind::Confirmed));
        eventually(&case, || is(status(&session)));
        assert!(!spendable(&engine, &session, id, a), "{case}");
        let session = next_start(&engine, session, id, &[(TIP + 1, next)]);
        eventually(&format!("{case}: a start"), || is(status(&session)));
        assert_eq!(state(&session).0, TIP + 1, "{case}: a start");
    }
}

/// A payment that is in a block the wallet counted as scanned without it stays pending, also at
/// the next start. Abandoning it has the blocks read again from its coin's on, and shows it as
/// confirmed.
#[test]
fn abandoning_a_pending_payment_that_a_scanned_block_has_shows_it_as_confirmed() {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    for whole in [true, false] {
        let case = format!("without change {whole}");
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(whole, true);
        let a = OutPoint::new(paid.txid(), 0);
        let txs = vec![foreign(), p.clone()];
        let block = (TIP + 1, super::block_with(txs.clone()).block_hash());
        header_chain(&session, &[block]);
        let synced = |session: &NetworkSession| {
            let manager = session.manager().unwrap();
            let wm = manager.wallet_manager_arc();
            let read = engine.block_on(async { wm.read().await });
            let info = read.get_wallet_info(&id.0).unwrap();
            info.core_wallet.synced_height()
        };
        super::deliver(&engine, &session, id, move |wm| {
            Box::pin(async move { wm.update_wallet_synced_height(&id.0, TIP + 1) })
        });
        let status = |session: &Arc<NetworkSession>| shown(&engine, session, id, p.txid());
        assert_eq!(status(&session), UNCONFIRMED, "{case}");
        let session = next_start(&engine, session, id, &[block]);
        session.hub.settle_rereads();
        assert_eq!(synced(&session), TIP + 1, "{case}");
        assert_eq!(status(&session), UNCONFIRMED, "{case}: a start");

        abandon(&engine, &session, id, p.txid());
        assert!(
            synced(&session) < FUNDED_AT,
            "{case}: from its coin's block on"
        );
        assert!(
            !spendable(&engine, &session, id, a),
            "{case}: held meanwhile"
        );
        for height in synced(&session) + 1..=TIP + 1 {
            let txs = match height {
                FUNDED_AT => vec![paid.clone()],
                h if h == TIP + 1 => txs.clone(),
                _ => vec![foreign()],
            };
            mined(&engine, &session, id, height, txs);
            assert!(!spendable(&engine, &session, id, a), "{case}: at {height}");
        }
        session.hub.settle_rereads();
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
        assert!(!spendable(&engine, &session, id, a), "{case}");
        let session = next_start(&engine, session, id, &[block]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, &case));
        assert!(!spendable(&engine, &session, id, a), "{case}: a start");
    }
}

/// [`super::deliver`] that does not wait for what the events started.
fn unsettled<F>(engine: &Engine, session: &NetworkSession, id: WalletId, op: F)
where
    F: for<'a> FnOnce(
            &'a mut platform_wallet::key_wallet_manager::WalletManager<
                platform_wallet::PlatformWalletInfo,
            >,
        ) -> futures_util::future::BoxFuture<'a, ()>
        + Send
        + 'static,
{
    use dash_spv::EventHandler;
    use platform_wallet::changeset::PlatformWalletPersistence;
    let manager = session.manager().unwrap();
    let events: Vec<platform_wallet::events::WalletEvent> = engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let mut rx = wm.subscribe_events();
        op(&mut wm).await;
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    });
    for event in &events {
        session.hub.on_wallet_event(event);
    }
    session.live().unwrap().persister.flush(id.0).unwrap();
}

fn replaced_above_unsettled(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32) {
    unsettled(engine, session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(height).unwrap();
        })
    });
}

/// The new chain can be as long as the old one before the wallet is read again.
#[test]
fn a_payment_without_change_is_unconfirmed_when_a_chain_as_long_replaces_its_block() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let is = |session: &Arc<NetworkSession>, want, case: &str| {
        becomes(&engine, session, id, p.txid(), (want, case));
    };
    header_chain(&session, &[(TIP + 1, block_of(&p))]);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    is(&session, IN_A_BLOCK, "");
    replaced_above(&engine, &session, id, (TIP, false));
    header_chain(&session, &[(TIP + 1, block_of(&foreign()))]);
    mined(&engine, &session, id, TIP + 1, vec![foreign()]);
    is(&session, UNCONFIRMED, "");
    let a = OutPoint::new(paid.txid(), 0);
    assert!(!spendable(&engine, &session, id, a));
}

/// A payment the saved headers confirmed at a start keeps its coin, and is found in the
/// block that replaces its own.
#[test]
fn a_payment_confirmed_at_a_start_is_found_in_the_block_that_replaces_its_own() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let height = TIP - 1;
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |place| place == height);
    let block = (height, dashcore::BlockHash::from_byte_array([0xff; 32]));
    let a = OutPoint::new(paid.txid(), 0);
    store_spend(&session, id, a, block, p.txid());
    let session = reopen(&engine, session);
    let block = |session: &Arc<NetworkSession>| {
        let entry = session.hub.history.get(&id, &p.txid()).unwrap();
        entry.context.block_info().map(|b| b.block_hash())
    };
    assert_eq!(
        block(&session),
        Some(dashcore::BlockHash::from_byte_array([0xff; 32]))
    );
    replaced_above(&engine, &session, id, (FUNDED_AT - 1, false));
    engine.block_on(session.reread_balances(id));
    assert_eq!(block(&session), None);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    let stays_out = |session: &Arc<NetworkSession>| {
        assert!(!spendable(&engine, session, id, a));
        eventually("the other coins count", || {
            balances(session, id).total == 11 * COIN
        });
    };
    stays_out(&session);
    let chain = [(FUNDED_AT, block_of(&paid)), (TIP, block_of(&p))];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP, vec![p.clone()]);
    eventually("in the new block", || block(&session) == Some(block_of(&p)));
    stays_out(&session);
    let session = next_start(&engine, session, id, &chain);
    assert_eq!(block(&session), Some(block_of(&p)));
    stays_out(&session);
}

/// A start gives a payment without change the time in the saved header of its block, and
/// after that block is replaced the time of the one that has it then. Until a start it
/// has none, and without the header it is in no block.
#[test]
fn a_payment_without_change_has_the_time_of_its_block_after_a_start() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let a = OutPoint::new(paid.txid(), 0);
    let at = |session: &Arc<NetworkSession>| {
        let entry = session.hub.history.get(&id, &p.txid()).unwrap();
        let shown = crate::history::timestamp_of(&entry);
        let height = entry.context.block_info().map(|b| b.height());
        (height, entry.block_time(), shown, entry.first_seen)
    };
    let save = |session: &NetworkSession, block| {
        crate::chain_gaps::tests::write_headers_of(session.data_dir(), &[block]);
    };
    let (height, first) = (TIP + 1, block_of(&p));
    header_chain(&session, &[(height, first)]);
    mined(&engine, &session, id, height, vec![p.clone()]);
    becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, "mined"));
    assert_eq!((at(&session).0, at(&session).1), (Some(height), None));
    // Read again in the open session, before its header is saved: no block time, nor the
    // time it was first seen in its place.
    eventually("when it was first seen is stored", || {
        engine.block_on(session.load_history_for(vec![id])).unwrap();
        at(&session).3.is_some()
    });
    assert_eq!((at(&session).0, at(&session).1), (Some(height), None));

    let session = reopen(&engine, session);
    assert_eq!((at(&session).0, at(&session).1), (None, None), "no header");
    save(&session, (height, first, 1_000));
    let session = reopen(&engine, session);
    assert_eq!(at(&session).0, Some(height));
    assert_eq!((at(&session).1, at(&session).2), (Some(1_000), Some(1_000)));

    let there = (height, block_of(&foreign()));
    let next = super::block_with(vec![foreign(), p.clone()]).block_hash();
    let later = u32::MAX - 1;
    header_chain(&session, &[there, (height + 2, next)]);
    replaced_above(&engine, &session, id, (TIP, false));
    mined(&engine, &session, id, height + 1, vec![foreign()]);
    mined(
        &engine,
        &session,
        id,
        height + 2,
        vec![foreign(), p.clone()],
    );
    spend_stored(&session, id, a, next);
    eventually("in the next block", || at(&session).0 == Some(height + 2));
    assert_eq!(at(&session).1, None);
    save(&session, (height + 2, next, later));
    engine.block_on(session.load_history_for(vec![id])).unwrap();
    assert_eq!(at(&session).1, None, "its history read again");
    let session = reopen(&engine, session);
    let (there, time, shown, seen) = at(&session);
    assert_eq!((there, time), (Some(height + 2), Some(u64::from(later))));
    assert!(seen.is_some() && shown == seen, "the earlier of the two");
}

/// Two starts after a block had it, a payment without change is unconfirmed when that
/// block is replaced: still listed, with its coin out, until a block has it again.
#[test]
fn a_payment_without_change_stays_listed_when_its_block_is_replaced_two_starts_later() {
    for same_height in [true, false] {
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
        let a = OutPoint::new(paid.txid(), 0);
        let (first, height) = (super::block_with(vec![p.clone()]), TIP + 1);
        let chain = [(height, first.block_hash())];
        mined(&engine, &session, id, height, vec![p.clone()]);
        spend_stored(&session, id, a, chain[0].1);
        let header = (height, chain[0].1, first.header.time);
        crate::chain_gaps::tests::write_headers_of(session.data_dir(), &[header]);
        let mut session = session;
        for start in ["the first start", "the second"] {
            session = next_start(&engine, session, id, &chain);
            becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, start));
        }
        let coin_is_out = |session: &Arc<NetworkSession>| {
            assert!(!spendable(&engine, session, id, a));
            eventually("the other coins count", || {
                balances(session, id).total == 11 * COIN
            });
        };
        coin_is_out(&session);
        let next = super::block_with(vec![foreign(), p.clone()]).block_hash();
        // The chain has another block there.
        let there = (height, block_of(&foreign()));
        header_chain(&session, &[there]);
        replaced_above(&engine, &session, id, (TIP, false));
        engine.block_on(session.reread_balances(id));
        becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, "replaced"));
        coin_is_out(&session);
        let again = if same_height { height } else { height + 2 };
        if same_height {
            header_chain(&session, &[(again, next)]);
        } else {
            mined(&engine, &session, id, height, vec![foreign()]);
            mined(&engine, &session, id, height + 1, vec![foreign()]);
            becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, "without it"));
            header_chain(&session, &[there, (again, next)]);
        }
        mined(&engine, &session, id, again, vec![foreign(), p.clone()]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, "mined again"));
        coin_is_out(&session);
    }
}

/// A payment the store has no record of stays listed at every start once a block under
/// the ChainLock has it.
#[test]
fn a_payment_without_a_record_stays_listed_once_a_block_has_it() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let coin = CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
    let p = send(&engine, &session, id, coin, COIN, true);
    let mut session = reopen(&engine, session);
    let block = (TIP + 1, block_of(&p));
    header_chain(&session, &[block]);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    chain_lock(&engine, &session, id, TIP + 1, block.1);
    let confirmed = |session: &Arc<NetworkSession>| {
        shown(&engine, session, id, p.txid()).0 == Some(TxStatusKind::Confirmed)
    };
    eventually("confirmed", || confirmed(&session));
    for _ in 0..2 {
        reload_with_headers(&engine, &session, id, &[block]);
        assert!(confirmed(&session));
    }
    // Its history read again in an open session: its mark is all that keeps it.
    engine.block_on(session.load_history_for(vec![id])).unwrap();
    assert!(confirmed(&session));
    assert!(sent_marks(&session, id).contains(&p.txid()));
    session = next_start(&engine, session, id, &[block]);
    assert!(confirmed(&session));
}

/// Once its block is replaced, Abandon gives back the coin of a payment without change,
/// and it counts once: at once, or after a restart where Abandon asks for one, with the
/// rescan it asks for (`rescanned`) and without.
#[test]
fn an_abandoned_payment_whose_block_was_replaced_gives_its_coin_back_once() {
    let ways = [(false, false), (true, false), (true, true)];
    let cases = [true, false].map(|heard| ways.map(|(waited, scan)| (heard, waited, scan)));
    for (heard, waited, rescanned) in cases.into_iter().flatten() {
        let case = format!("heard {heard}, waited {waited}, rescanned {rescanned}");
        let (_dir, engine, mut session, id, paid, p) = payment_not_mined_yet(true, waited);
        let a = OutPoint::new(paid.txid(), 0);
        header_chain(&session, &[(TIP + 1, block_of(&p))]);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, "mined"));
        header_chain(&session, &[]);
        replaced_above(&engine, &session, id, (TIP, heard));
        engine.block_on(session.reread_balances(id));
        becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, "replaced"));
        if waited {
            let refused = try_abandon(&engine, &session, id, p.txid());
            let rescan_first = crate::tx_actions::TxActionRefusal::RescanFirst;
            assert!(
                matches!(refused, Err(crate::EngineError::TxActionRefused(r)) if r == rescan_first),
                "{case}: {refused:?}"
            );
            assert_eq!(balances(&session, id).total, 11 * COIN, "{case}");
            assert!(!spendable(&engine, &session, id, a), "{case}");
            session = next_start(&engine, session, id, &[]);
            becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, "a start"));
        }
        let scanned_again = |session: &Arc<NetworkSession>| {
            mined(&engine, session, id, FUNDED_AT, vec![paid.clone()]);
            for height in FUNDED_AT + 1..=TIP + 1 {
                mined(&engine, session, id, height, vec![foreign()]);
            }
            engine.block_on(session.reread_balances(id));
        };
        if rescanned {
            start_offline_spv(&engine, &session);
            let birth = crate::RescanFrom::WalletBirth;
            engine.block_on(session.rescan(birth)).unwrap();
            scanned_again(&session);
            becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, "a rescan"));
            assert_eq!(balances(&session, id).total, 11 * COIN, "{case}");
            assert!(!spendable(&engine, &session, id, a), "{case}");
        }
        abandon(&engine, &session, id, p.txid());
        let total = |session: &NetworkSession| balances(session, id).total / COIN;
        scanned_again(&session);
        eventually(&format!("{case}: back"), || total(&session) == 12);
        assert!(spendable(&engine, &session, id, a), "{case}");
        let session = reopen(&engine, session);
        eventually("at the next start too", || total(&session) == 12);
        assert!(spendable(&engine, &session, id, a), "{case}");
        scanned_again(&session);
        eventually("all count once", || total(&session) == 12);
        assert!(spendable(&engine, &session, id, a), "{case}");
    }
}

/// Only a block of the stored chain confirms a payment, and it does once its header is
/// known.
#[test]
fn a_payment_without_change_waits_for_the_header_of_its_block() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let is = |session: &Arc<NetworkSession>, want, case: &str| {
        becomes(&engine, session, id, p.txid(), (want, case));
    };
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    spend_stored(&session, id, OutPoint::new(paid.txid(), 0), block_of(&p));
    is(&session, UNCONFIRMED, "no header");
    let another = [(TIP + 1, block_of(&foreign()))];
    let session = next_start(&engine, session, id, &another);
    is(&session, UNCONFIRMED, "another block's");
    header_chain(&session, &[(TIP + 1, block_of(&p))]);
    let neither = (Some(TxStatusKind::Unconfirmed), false, false);
    is(&session, neither, "before Activity shows it");
    assert!(try_abandon(&engine, &session, id, p.txid()).is_err());
    let resent = engine.block_on(session.resend_transaction(id, p.txid()));
    let confirmed = crate::tx_actions::TxActionRefusal::Confirmed;
    assert!(matches!(resent, Err(crate::EngineError::TxActionRefused(r)) if r == confirmed));
    mined(&engine, &session, id, TIP + 2, vec![foreign()]);
    is(&session, IN_A_BLOCK, "the next block");
    header_chain(&session, &[]);
    engine.block_on(session.load_history_for(vec![id])).unwrap();
    is(&session, IN_A_BLOCK, "its history read again");
    header_chain(&session, &another);
    engine.block_on(session.reread_balances(id));
    is(&session, UNCONFIRMED, "another block is there");
}

/// Its block is replaced while its header is read: the payment stays out of the old
/// block, whether the wallet's read (`by_read`) or the store is told first, and in the
/// second case also while the old header is still there.
#[test]
fn a_payment_stays_out_of_a_block_replaced_while_its_header_is_read() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for by_read in [true, false] {
        let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
        let a = OutPoint::new(paid.txid(), 0);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        spend_stored(&session, id, a, block_of(&p));
        reconciles_done(&engine, &session);
        session.hub.settle_rereads();
        let (reached, release) = (Arc::new(tokio::sync::Notify::new()), Arc::default());
        let (first, block) = (Arc::new(AtomicBool::new(true)), block_of(&p));
        let (reached_, release_): (_, Arc<tokio::sync::Notify>) =
            (Arc::clone(&reached), Arc::clone(&release));
        session.hub.attach_headers(Arc::new(move |height| {
            let held = height == TIP + 1 && first.swap(false, Ordering::SeqCst);
            let (reached, release) = (Arc::clone(&reached_), Arc::clone(&release_));
            Box::pin(async move {
                if held {
                    reached.notify_one();
                    release.notified().await;
                }
                (height == TIP + 1 && (held || !by_read)).then_some(block)
            })
        }));
        let (done, read) = tokio::sync::oneshot::channel();
        let s = Arc::clone(&session);
        engine.block_on(async move {
            tokio::spawn(async move {
                s.reread_balances(id).await;
                let _ = done.send(());
            });
            reached.notified().await;
        });
        if by_read {
            let none = crate::history::ForkRestorations::Reported(&[]);
            (session.hub.history).truncate(id, TIP, &[], &[], &[], none);
        } else {
            replaced_above(&engine, &session, id, (TIP, false));
            let persister = Arc::clone(&session.live().unwrap().persister);
            eventually("the store dropped the spend", || {
                !persister
                    .block_spent_outpoints(&id.0)
                    .unwrap()
                    .contains_key(&a)
            });
            eventually("the history did too", || {
                (session.hub.history).read_wallet(&id, |h| h.replacements > 0)
            });
        }
        release.notify_one();
        engine.block_on(read).unwrap();
        session.hub.settle_rereads();
        let entry = session.hub.history.get(&id, &p.txid()).unwrap();
        assert!(entry.context.block_info().is_none(), "by_read {by_read}");
        assert_eq!(shown(&engine, &session, id, p.txid()), UNCONFIRMED);
    }
}

/// Stores that a block at `height` spent `coin` through `spender`.
pub(super) fn store_spend(
    session: &NetworkSession,
    id: WalletId,
    coin: OutPoint,
    (height, block_hash): (u32, dashcore::BlockHash),
    spender_txid: Txid,
) {
    use platform_wallet::changeset::{
        BlockSpend, CoreChangeSet, PlatformWalletChangeSet, PlatformWalletPersistence,
    };
    let core = CoreChangeSet {
        block_spends: vec![BlockSpend {
            outpoint: coin,
            height,
            block_hash,
            spender_txid,
        }],
        ..Default::default()
    };
    let changes = PlatformWalletChangeSet {
        core: Some(core),
        ..Default::default()
    };
    let live = session.live().unwrap();
    live.store.store(id.0, changes).unwrap();
    live.persister.flush(id.0).unwrap();
}

/// All coins of a payment have to be spent by it in one block.
#[test]
fn a_payment_whose_coins_do_not_agree_on_a_block_is_not_confirmed() {
    let (_dir, engine, session, id, paid, p) = coins_not_mined_yet(2);
    let [a, b] = [0, 1].map(|n| OutPoint::new(paid.txid(), n));
    let blocks = [(TIP - 1, block_of(&p)), (TIP, block_of(&foreign()))];
    let other = foreign().txid();
    let mut session = next_start(&engine, session, id, &blocks);
    let status = |session: &Arc<NetworkSession>| shown(&engine, session, id, p.txid()).0;
    let out = Some(TxStatusKind::Unconfirmed);
    store_spend(&session, id, a, blocks[0], p.txid());
    assert_eq!(status(&session), out, "nothing of the other coin");
    for (block, spender, case) in [
        (blocks[0], other, "spent by another"),
        (blocks[1], p.txid(), "in another block"),
    ] {
        store_spend(&session, id, b, block, spender);
        assert_eq!(status(&session), out, "{case}");
        session = next_start(&engine, session, id, &blocks);
        assert_eq!(status(&session), out, "{case}, the next start");
    }
    store_spend(&session, id, b, blocks[0], p.txid());
    assert_eq!(status(&session), Some(TxStatusKind::Confirming));
}

/// The block is known of one coin of a payment only: a start puts the payment in that
/// block, but not when another transaction spent one of its other coins.
#[test]
fn a_start_puts_a_payment_in_the_block_that_spent_one_of_its_coins() {
    for by_another in [false, true] {
        let (_dir, engine, session, id, paid, p) = coins_not_mined_yet(3);
        let coins = [0, 1, 2].map(|n| OutPoint::new(paid.txid(), n));
        let block = (TIP - 1, block_of(&p));
        crate::chain_gaps::tests::write_headers_of(session.data_dir(), &[(block.0, block.1, 1)]);
        store_spend(&session, id, coins[0], block, p.txid());
        if by_another {
            store_spend(&session, id, coins[1], block, foreign().txid());
        }
        let want = match by_another {
            true => TxStatusKind::Unconfirmed,
            false => TxStatusKind::Confirming,
        };
        let mut session = session;
        for start in ["the first start", "the second"] {
            session = next_start(&engine, session, id, &[block]);
            let status = shown(&engine, &session, id, p.txid()).0;
            assert_eq!(status, Some(want), "by another {by_another}: {start}");
            for coin in coins {
                assert!(!spendable(&engine, &session, id, coin), "{start}");
            }
        }
    }
}

/// The headers saved on the device confirm it at a start, before any connection.
#[test]
fn a_payment_without_change_is_confirmed_by_the_saved_headers() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let height = TIP - 1;
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |place| place == height);
    let block = (height, dashcore::BlockHash::from_byte_array([0xff; 32]));
    let coin = OutPoint::new(paid.txid(), 0);
    store_spend(&session, id, coin, (height, block_of(&p)), p.txid());
    let session = reopen(&engine, session);
    let entry = session.hub.history.get(&id, &p.txid()).unwrap();
    assert!(
        entry.context.block_info().is_none(),
        "another block's header"
    );
    store_spend(&session, id, coin, block, p.txid());
    let session = reopen(&engine, session);
    let entry = session.hub.history.get(&id, &p.txid()).unwrap();
    assert_eq!(entry.context.block_info().map(|b| b.height()), Some(height));
}

/// A payment without change that was abandoned after a block had it is confirmed at the
/// next start, and its coin stays spent.
#[test]
fn an_abandoned_payment_without_change_is_confirmed_when_a_block_has_it() {
    let (_dir, engine, session, id, paid, p) = payment_not_mined_yet(true, true);
    let a = OutPoint::new(paid.txid(), 0);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    spend_stored(&session, id, a, block_of(&p));
    becomes(&engine, &session, id, p.txid(), (UNCONFIRMED, ""));
    abandon(&engine, &session, id, p.txid());
    let status = shown(&engine, &session, id, p.txid()).0;
    assert_eq!(status, Some(TxStatusKind::Abandoned));
    let session = next_start(&engine, session, id, &[(TIP + 1, block_of(&p))]);
    becomes(&engine, &session, id, p.txid(), (IN_A_BLOCK, ""));
    assert!(!spendable(&engine, &session, id, a));
    assert_eq!(balances(&session, id).total, 11 * COIN);
}

/// #170 case 4 with the history's load incomplete: the sweep's winner is
/// mined and spends only A, yet nothing proves that no record the load
/// missed spends D, so C goes and D stays out, through a rescan too.
#[test]
fn a_child_dropped_while_the_history_load_is_incomplete_frees_nothing() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    (session.hub.history).with_wallet(id, |h| h.load_incomplete = true);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned again");
}

/// #170 case 4 with a lock key-wallet heard of for a transaction neither
/// it nor the history holds: the sweep's winner is mined and spends only
/// A, yet that lock may spend D, so C goes and D stays out, through a
/// restart and a rescan too.
#[test]
fn a_child_dropped_beside_an_unknown_lock_frees_nothing() {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    echo(&engine, &session, id, &p);
    let manager = session.manager().unwrap();
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        let unknown = dashcore::Txid::from_byte_array([42; 32]);
        info.core_wallet
            .mark_instant_send_utxos(&unknown, &dashcore::InstantLock::default());
    });
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");
}

/// #170 case 4: the holds of a drop cannot be read when the wallet opens.
/// The open fails, as for unreadable abandoned marks, rather than load
/// the wallet with D unclaimed; the next open holds D through a rescan.
#[test]
fn an_open_that_cannot_read_a_drops_holds_fails() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "swept");

    engine.block_on(session.unload_wallet(id)).unwrap();
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, crate::tx_actions::DROPPED_HOLDS_FAULT, stage);
    let loaded = engine.block_on(session.load_wallet(id));
    dw_appdb::fault::disarm(&path);
    if loaded.is_ok() {
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        assert!(
            !held(&engine, &session, id).contains(&d),
            "loaded without its holds: D"
        );
    }
    assert!(loaded.is_err(), "the open went ahead");

    engine.block_on(session.load_wallet(id)).unwrap();
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded again");
}

/// #170 case 4: the app stops after a drop of C wrote its marks, before
/// its sweep. The open finishes the sweep without storing D unspent, and
/// every load holds D as the drop did: a rescan of its block does not
/// credit it, after another restart too.
#[test]
fn a_drop_cut_after_its_marks_keeps_its_held_coin_out_across_restarts() {
    let (_dir, engine, session, id, (_, d), paid, (_, c, c_change)) =
        payment_and_child_after_a_restart();
    let scope = id.to_string();
    let rows = [
        (
            format!("abandoned:{}", c.txid()),
            dashcore::consensus::encode::serialize_hex(&c),
        ),
        (format!("drop_holds:{}", c.txid()), d.to_string()),
    ];
    let writes: Vec<(&str, Option<&str>)> = (rows.iter())
        .map(|(k, v)| (k.as_str(), Some(v.as_str())))
        .collect();
    (session.live().unwrap().appdb)
        .set_settings_durable(&scope, &writes)
        .unwrap();

    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "finished");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");
    let session = reopen(&engine, session);
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "restarted");
}

/// Two rivals of a restored payment P of A and D with change: another
/// device's spend of D, InstantSend-locked and unmined, then after a
/// restart a mined spend of A paying only someone else. P goes, and D,
/// which the locked spend may still take, stays out: in the session, after
/// a restart, and through a rescan of its block.
#[test]
fn a_payment_two_rivals_beat_keeps_the_coin_a_locked_rival_spends_out() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, d]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid()]);

    let session = reopen(&engine, session);
    let locked = rival(&engine, &session, id, &paid, d.vout);
    mempool(&engine, &session, id, &locked);
    instant_lock(&engine, &session, id, &locked);
    wait_stored(&session, id, &[locked.txid()]);

    let session = reopen(&engine, session);
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    mined(&engine, &session, id, TIP + 1, vec![winner.clone()]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "P goes");
    let held_now = held(&engine, &session, id);
    assert!(!held_now.contains(&change), "P's change: {held_now:?}");
    assert!(!held_now.contains(&d), "D: {held_now:?}");

    let session = reopen(&engine, session);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    let held_now = held(&engine, &session, id);
    assert!(!held_now.contains(&d), "rescanned: D: {held_now:?}");
    assert!(!spendable(&engine, &session, id, d), "D is not offered");
}

/// #749 (Q81b S2): R, a restored payment of A and D, beaten by W, a mined
/// spend of A paying only someone else, which a ChainLock then covers, and
/// W2, another device's spend of D, InstantSend-locked and out of a block.
/// R's drop is settled by W, yet D, held, awaits W2: so after a restart.
/// Once W2 is mined and ChainLocked, nothing is held or awaits.
#[test]
fn a_held_coin_awaits_a_locked_spender_though_the_drops_winner_is_final() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let r = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a, d]),
        COIN * 3 / 2,
        false,
    );
    mempool(&engine, &session, id, &r);
    wait_stored(&session, id, &[r.txid()]);
    let session = reopen(&engine, session);
    let w2 = rival(&engine, &session, id, &paid, d.vout);
    mempool(&engine, &session, id, &w2);
    instant_lock(&engine, &session, id, &w2);
    wait_stored(&session, id, &[w2.txid()]);

    let session = reopen(&engine, session);
    let w = foreign_winner(&engine, &session, id, &paid, &[a]);
    let w_block = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block)]);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, r.txid()), "R goes");
    let notes = crate::tx_actions::drop_notes(&session.live().unwrap().appdb, id).unwrap();
    let origin = crate::history::DropOrigin {
        winner: None,
        contested: BTreeSet::from([a, d]),
        gone: BTreeSet::new(),
    };
    assert_eq!(
        notes.drops.get(&r.txid()),
        Some(&(BTreeSet::from([d]), Some(origin))),
        "R's drop holds D, beaten through A's spend"
    );
    chain_lock(&engine, &session, id, TIP + 1, w_block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (COIN, 0, true), "W final");

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &[(TIP + 1, w_block)]);
    assert_eq!(held_report(&session, id), (COIN, 0, true), "restarted");

    let w2_block = super::block_with(vec![w2.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, w2_block)]);
    mined(&engine, &session, id, TIP + 2, vec![w2]);
    chain_lock(&engine, &session, id, TIP + 2, w2_block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "W2 final");
}

/// #749 (bot 4688236342): a restored payment P of A, beaten by W, another
/// device's InstantSend-locked spend of A paying the wallet, out of a
/// block. A, held, counts and awaits W, also after a restart; once W is
/// mined and ChainLocked, nothing is held or awaits.
#[test]
fn a_coin_an_outstanding_locked_winner_spends_awaits_it_until_chainlocked() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let w = rival(&engine, &session, id, &paid, a.vout);
    mempool(&engine, &session, id, &w);
    instant_lock(&engine, &session, id, &w);
    wait_stored(&session, id, &[w.txid()]);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "P goes");
    assert!(session.hub.dropped_holds(id).contains(&a), "A is held");
    assert_eq!(held_report(&session, id), (COIN, 0, true), "W locked");

    let session = reopen(&engine, session);
    assert_eq!(held_report(&session, id), (COIN, 0, true), "restarted");
    let block = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "W final");
}

/// #611: what another loaded wallet settled can descend from a payment of
/// this one, so nothing is dropped while another wallet's history loaded
/// incomplete: the beaten payment stays, with its change, until that
/// wallet's history is whole again.
#[test]
fn nothing_is_dropped_while_another_wallet_loaded_incomplete() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid()]);
    let other = second_wallet(&engine, &session);

    let session = reopen(&engine, session);
    (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
    let winner = rival(&engine, &session, id, &paid, 0);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    assert!(live_in_history(&session, id, p.txid()), "the payment stays");
    assert!(held(&engine, &session, id).contains(&change));

    (session.hub.history).with_wallet(other, |h| h.load_incomplete = false);
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "the payment goes");
    assert!(!held(&engine, &session, id).contains(&change));
}

/// #818, S1: a beaten payment's drop waits while another wallet's history
/// loaded incomplete; that wallet is then closed, or removed, and no block
/// follows. The drop goes with it: the payment and its change go, and A,
/// which the winner spent, is not freed.
#[test]
fn a_drop_waiting_for_another_wallet_goes_when_that_wallet_is_closed_or_removed() {
    for (removed, third_incomplete) in [(false, false), (true, false), (false, true)] {
        let case = if removed { "removed" } else { "closed" };
        let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
        let a = OutPoint::new(paid.txid(), 0);
        let p = send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(vec![a]),
            COIN / 2,
            false,
        );
        mempool(&engine, &session, id, &p);
        let change = change_of(&p, &own_scripts(&engine, &session, id));
        wait_stored(&session, id, &[p.txid()]);
        let other = super::own_spend_disk_tests::second_wallet(&engine, &session);
        let third = third_incomplete.then(|| third_wallet(&engine, &session));

        let session = reopen(&engine, session);
        (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
        if let Some(third) = third {
            session
                .hub
                .history
                .with_wallet(third, |h| h.load_incomplete = true);
        }
        let winner = rival(&engine, &session, id, &paid, 0);
        mined(&engine, &session, id, TIP + 1, vec![winner]);
        reconciled(&engine, &session, id);
        reconciles_done(&engine, &session);
        assert!(
            live_in_history(&session, id, p.txid()),
            "{case}: the payment stays"
        );
        assert!(
            session.hub.deferred_drop_wallets().contains(&id),
            "{case}: the drop waits for the other wallet"
        );
        if removed {
            let wipe = session
                .vault()
                .authorize(
                    dw_vault::GrantPurpose::Wipe,
                    Some(&other.0),
                    dw_vault::Credential::None,
                )
                .unwrap()
                .id;
            engine.block_on(session.remove_wallet(other, wipe)).unwrap();
        } else {
            engine.block_on(session.unload_wallet(other)).unwrap();
        }
        // The close's drain takes the waiting drop out and, while a third
        // wallet is still unread, puts it back. The set is empty in between
        // (#1216).
        drains_done(&engine, &session);
        if let Some(third) = third {
            reconciled(&engine, &session, id);
            assert!(live_in_history(&session, id, p.txid()));
            assert!(session.hub.deferred_drop_wallets().contains(&id));
            engine.block_on(session.unload_wallet(third)).unwrap();
            drains_done(&engine, &session);
        }
        eventually(&format!("{case}: the drop goes"), || {
            !live_in_history(&session, id, p.txid())
        });
        let held_now = held(&engine, &session, id);
        assert!(!held_now.contains(&change), "{case}: the change is held");
        assert!(!held_now.contains(&a), "{case}: A is freed");
        assert!(!spendable(&engine, &session, id, a), "{case}: A is offered");
    }
}

/// #864 item 7: a beaten payment's drop waits for another wallet whose
/// history loaded incomplete. That history is whole again, but nothing has
/// drained the waiting drop yet. A later registration of a third wallet then
/// ends without it: a load that fails at an early exit, or a seed import
/// whose registration is refused (`unadmit`). Each unloads that wallet,
/// which starts the drain: the payment and its change go, and A, which the
/// winner spent, is not freed.
#[test]
fn a_waiting_drop_goes_when_a_failed_load_or_a_refused_import_ends() {
    for failed_load in [true, false] {
        let case = if failed_load {
            "failed load"
        } else {
            "refused import"
        };
        // Seeds no other test of this binary loads: the load's failure is
        // keyed by wallet id.
        let phrase: &[u8] = if failed_load {
            b"letter advice cage absurd amount doctor acoustic avoid letter advice cage above"
        } else {
            b"ozone drill grab fiber curtain grace pudding thank cruise elder eight picnic"
        };
        let import = |engine: &Engine, session: &Arc<NetworkSession>| {
            engine.block_on(session.import_wallet(
                zeroize::Zeroizing::new(phrase.to_vec()),
                zeroize::Zeroizing::new(Vec::new()),
                crate::ImportOptions {
                    birth_height: Some(super::BIRTH),
                    ..Default::default()
                },
            ))
        };
        let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
        let a = OutPoint::new(paid.txid(), 0);
        let p = send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(vec![a]),
            COIN / 2,
            false,
        );
        mempool(&engine, &session, id, &p);
        let change = change_of(&p, &own_scripts(&engine, &session, id));
        wait_stored(&session, id, &[p.txid()]);
        let other = second_wallet(&engine, &session);
        let z = import(&engine, &session).unwrap();

        let session = reopen(&engine, session);
        if failed_load {
            engine.block_on(session.unload_wallet(z)).unwrap();
        } else {
            // Removed in this session, so importing its seed again
            // re-admits it (`was_unloaded`).
            let wipe = session
                .vault()
                .authorize(
                    dw_vault::GrantPurpose::Wipe,
                    Some(&z.0),
                    dw_vault::Credential::None,
                )
                .unwrap()
                .id;
            engine.block_on(session.remove_wallet(z, wipe)).unwrap();
        }
        drains_done(&engine, &session);
        (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
        let winner = rival(&engine, &session, id, &paid, 0);
        mined(&engine, &session, id, TIP + 1, vec![winner]);
        reconciled(&engine, &session, id);
        reconciles_done(&engine, &session);
        assert!(
            live_in_history(&session, id, p.txid()),
            "{case}: the payment stays"
        );
        assert!(
            session.hub.deferred_drop_wallets().contains(&id),
            "{case}: the drop waits for the other wallet"
        );
        (session.hub.history).with_wallet(other, |h| h.load_incomplete = false);
        assert!(
            session.hub.drains.lock().unwrap().is_empty(),
            "{case}: nothing drains yet"
        );

        let ended = if failed_load {
            let dir = session.data_dir().to_path_buf();
            crate::keys::FAIL_WIDE_SCAN_IO
                .lock()
                .unwrap()
                .push((dir.clone(), z.0));
            let loaded = engine.block_on(session.load_wallet(z));
            (crate::keys::FAIL_WIDE_SCAN_IO.lock().unwrap())
                .retain(|(d, w)| !(d == &dir && *w == z.0));
            loaded.map(drop)
        } else {
            (crate::keys::FAIL_REGISTRATION_IN.lock().unwrap())
                .push(session.data_dir().to_path_buf());
            import(&engine, &session).map(drop)
        };
        assert!(ended.is_err(), "{case}: {ended:?}");
        assert!(
            !session.hub.drains.lock().unwrap().is_empty(),
            "{case}: the unload starts the drain"
        );
        drains_done(&engine, &session);
        eventually(&format!("{case}: the drop goes"), || {
            !live_in_history(&session, id, p.txid())
        });
        let held_now = held(&engine, &session, id);
        assert!(!held_now.contains(&change), "{case}: the change is held");
        assert!(!held_now.contains(&a), "{case}: A is freed");
        assert!(!spendable(&engine, &session, id, a), "{case}: A is offered");
    }
}

/// #864 item 14: one drop pass takes C, a child of P that a winner the
/// history doesn't hold swept, and P2, beaten in a block. C drops first,
/// holding D. Another wallet's history is found incomplete while P2 is
/// rechecked, so P2's drop and the rest wait for it. The held report the
/// pass leaves already counts D, held by the drop that ran before the wait.
#[test]
fn a_drop_put_off_part_way_reports_the_coins_held_before_the_wait() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d, e) = (
        OutPoint::new(paid.txid(), 0),
        OutPoint::new(paid.txid(), 1),
        OutPoint::new(paid.txid(), 2),
    );
    let pay = |coins: Vec<OutPoint>, amount: u64| {
        let tx = send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(coins),
            amount,
            false,
        );
        mempool(&engine, &session, id, &tx);
        tx
    };
    let p = pay(vec![a], COIN / 2);
    let p_change = change_of(&p, &own_scripts(&engine, &session, id));
    let c = pay(vec![p_change, d], COIN);
    let c_change = change_of(&c, &own_scripts(&engine, &session, id));
    // Key-wallet holds no record of P, C or P2 after the restart.
    let p2 = pay(vec![e], COIN / 2);
    wait_stored(&session, id, &[p.txid(), c.txid(), p2.txid()]);
    let other = second_wallet(&engine, &session);
    let session = reopen(&engine, session);
    reconciles_done(&engine, &session);
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_total(&session, id), (0, 0), "nothing is held yet");

    // Both wait behind the drop gate, so one pass takes them.
    let gate = engine.block_on(session.hub.drop_gate.lock());
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_drop_recheck.lock().unwrap() = Some(Arc::clone(&pause));
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    session.hub.apply_wallet_event(&swept(id, &p, &winner));
    let beat = rival(&engine, &session, id, &paid, 2);
    mined(&engine, &session, id, TIP + 1, vec![beat]);
    drop(gate);
    assert!(
        pause.wait_reached(std::time::Duration::from_secs(20)),
        "the pass rechecks P2"
    );
    assert!(
        !live_in_history(&session, id, c.txid()),
        "C went before the recheck"
    );
    (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
    pause.release.notify_one();
    drops_done(&engine, &session);

    assert!(live_in_history(&session, id, p2.txid()), "P2 stays");
    assert!(
        session.hub.deferred_drop_wallets().contains(&id),
        "P2's drop waits for the other wallet"
    );
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "C");
    assert!(session.hub.dropped_holds(id).contains(&d), "D is held");
    assert_eq!(held_total(&session, id), (x, 0), "the held report counts D");
}

/// #818, S1: a beaten payment's drop waits for another wallet whose
/// history loaded incomplete, and a quit seals the session while that
/// wallet's close is in flight. The close lets the wallet go after the
/// seal, so the drain it starts is refused; the quit runs the drop before
/// the stores close.
#[test]
fn a_drop_another_wallet_held_up_goes_when_a_quit_meets_that_wallets_close() {
    quit_with_a_waiting_drop(false);
}

#[test]
fn a_drop_a_third_wallet_holds_up_stays_when_the_session_quits() {
    quit_with_a_waiting_drop(true);
}

fn quit_with_a_waiting_drop(third_incomplete: bool) {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid()]);
    let other = super::own_spend_disk_tests::second_wallet(&engine, &session);
    let third = third_incomplete.then(|| third_wallet(&engine, &session));

    let session = reopen(&engine, session);
    (session.hub.history).with_wallet(other, |h| h.load_incomplete = true);
    if let Some(third) = third {
        session
            .hub
            .history
            .with_wallet(third, |h| h.load_incomplete = true);
    }
    let winner = rival(&engine, &session, id, &paid, 0);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    reconciles_done(&engine, &session);
    assert!(
        session.hub.deferred_drop_wallets().contains(&id),
        "the drop waits for the other wallet"
    );
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_unload.lock().unwrap() = Some(Arc::clone(&pause));
    let unload = {
        let s = Arc::clone(&session);
        session
            .rt
            .spawn(async move { s.unload_wallet(other).await })
    };
    eventually("the close's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    std::thread::scope(|scope| {
        let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
        let read = engine.block_on(session.abandon_gate(id).read_owned());
        let resend = session.rt.spawn(async move {
            let _read = read;
            std::future::pending::<()>().await;
        });
        session.resends.lock().unwrap().push(resend.abort_handle());
        struct AbortOnDrop(tokio::task::AbortHandle);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _abort = AbortOnDrop(resend.abort_handle());
        let quit =
            scope.spawn(|| engine.block_on(engine.close_network(crate::DashNetwork::Regtest)));
        eventually("the quit seals the session", || session.gate.is_closed());
        pause.release.notify_one();
        eventually("quit aborts the resend before draining", || {
            quit.is_finished()
        });
        assert!(quit.join().unwrap().unwrap());
    });
    engine.block_on(unload).unwrap().unwrap();
    if third_incomplete {
        assert!(
            live_in_history(&session, id, p.txid()),
            "the third wallet keeps the drop waiting"
        );
        return;
    }
    assert!(
        !live_in_history(&session, id, p.txid()),
        "the drop goes before the stores close"
    );
    drop(session);
    let session = super::open(&engine);
    assert!(
        !live_in_history(&session, id, p.txid()),
        "the payment stays gone"
    );
    let held_now = held(&engine, &session, id);
    assert!(!held_now.contains(&change), "the change is held");
    assert!(
        !spendable(&engine, &session, id, change),
        "the change is offered"
    );
    assert!(!held_now.contains(&a), "A is freed");
    assert!(!spendable(&engine, &session, id, a), "A is offered");
}

fn third_wallet(engine: &Engine, session: &Arc<NetworkSession>) -> WalletId {
    engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(b"zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong".to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(super::BIRTH),
                ..Default::default()
            },
        ))
        .unwrap()
}

/// #611 with another wallet part-way through its open: its history is not
/// read yet, so what it settled is unknown and nothing is dropped until
/// the open is done.
#[test]
fn nothing_is_dropped_while_another_wallet_is_opening() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let a = OutPoint::new(paid.txid(), 0);
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    wait_stored(&session, id, &[p.txid()]);
    let other = second_wallet(&engine, &session);

    let session = reopen(&engine, session);
    engine.block_on(session.unload_wallet(other)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_load.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move { s.load_wallet(other).await })
    };
    eventually("the open's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let winner = rival(&engine, &session, id, &paid, 0);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    assert!(live_in_history(&session, id, p.txid()), "the payment stays");
    assert!(held(&engine, &session, id).contains(&change));

    pause.release.notify_one();
    engine.block_on(load).unwrap().unwrap();
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, p.txid()), "the payment goes");
    assert!(!held(&engine, &session, id).contains(&change));
}

/// An Abandon in one wallet while another wallet is part-way through its
/// open is not refused as unreadable: only a stored record that did not
/// read is (#611). The drop's own check counts the open (above).
#[test]
fn abandoning_while_another_wallet_is_opening_is_not_refused_as_unreadable() {
    let (_dir, engine, session, id, _paid) = funded_wallet_and_funding();
    let p = send(&engine, &session, id, CoinSource::Any, COIN / 2, false);
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let other = second_wallet(&engine, &session);

    let session = reopen(&engine, session);
    engine.block_on(session.unload_wallet(other)).unwrap();
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_load.lock().unwrap() = Some(Arc::clone(&pause));
    let load = {
        let s = Arc::clone(&session);
        session.rt.spawn(async move { s.load_wallet(other).await })
    };
    eventually("the open's pause", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    let (s, txid) = (Arc::clone(&session), p.txid());
    let abandoned = engine.block_on(session.on_runtime(async move {
        let manager = s.manager()?;
        s.abandon_inner(&manager, id, txid).await
    }));
    pause.release.notify_one();
    engine.block_on(load).unwrap().unwrap();
    assert!(
        abandoned.as_ref().is_ok_and(|a| a.contains(&txid)),
        "{abandoned:?}"
    );
}

/// A peer's claim T on a coin the scan hasn't found yet, whose input script
/// isn't push-only (its verdict may be wrong, #739), paying change to the
/// wallet; S pays from that change and the wallet's coin b. Returns b's
/// funding, T's funding, T and S.
fn payment_on_a_doubtful_claim(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    edit: impl FnOnce(&mut Transaction),
) -> (Transaction, Transaction, Transaction, Transaction) {
    let b_to = fresh_address(engine, session, id);
    let b_funding = funding(3, &[b_to], super::PAID);
    mined(
        engine,
        session,
        id,
        super::BIRTH - 40,
        vec![b_funding.clone()],
    );
    let (_, claim_funding, mut claim) = super::funding_and_spend(engine, session, id);
    claim.input[0].script_sig = dashcore::ScriptBuf::from_bytes(vec![0x61, 0x01, 0x01]);
    edit(&mut claim);
    mempool(engine, session, id, &claim);
    let b = OutPoint::new(b_funding.txid(), 0);
    let s = send(
        engine,
        session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(claim.txid(), 1), b]),
        super::CHANGE + super::PAID / 2,
        false,
    );
    assert_eq!(s.input.len(), 2, "S spends the change and b");
    mempool(engine, session, id, &s);
    wait_stored(session, id, &[claim.txid(), s.txid()]);
    (b_funding, claim_funding, claim, s)
}

/// S is kept, and b, which it spends, stays held.
fn assert_kept_with_b(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    s: &Transaction,
    b: OutPoint,
    state: &str,
) {
    assert!(live_in_history(session, id, s.txid()), "{state}: S is kept");
    assert!(!spendable(engine, session, id, b), "{state}: b stays held");
}

/// #739's T8 with the drops in: the doubtful claim T, relayed again after a
/// restart, is swept by key-wallet when the scan finds its coin. That
/// sweep's winner is T's funding; what is built on T is #739's to judge,
/// so no drop takes S, and b stays held.
#[test]
fn a_swept_doubtful_claims_payment_is_left_to_the_claim_rule() {
    let (_dir, engine, session, id) = engine_wallet();
    let (b_funding, claim_funding, claim, s) =
        payment_on_a_doubtful_claim(&engine, &session, id, |_| ());
    let b = OutPoint::new(b_funding.txid(), 0);
    let session = reopen(&engine, session);
    echo(&engine, &session, id, &claim);
    mined(
        &engine,
        &session,
        id,
        super::BIRTH - 20,
        vec![claim_funding],
    );
    reconciled(&engine, &session, id);
    assert_kept_with_b(&engine, &session, id, &s, b, "swept");
    let session = reopen(&engine, session);
    assert_kept_with_b(&engine, &session, id, &s, b, "restarted");
}

#[cfg(debug_assertions)]
#[test]
fn a_failed_claim_sweep_mark_is_retried_and_keeps_the_payment_across_a_restart() {
    use platform_wallet::changeset::{CoreChangeSet, changeset::SweepBatch};
    let (_dir, engine, session, id) = engine_wallet();
    let (b_funding, claim_funding, claim, child) =
        payment_on_a_doubtful_claim(&engine, &session, id, |_| ());
    let b = OutPoint::new(b_funding.txid(), 0);
    let session = reopen(&engine, session);
    store_raw(
        &session,
        id,
        CoreChangeSet {
            sweeps: vec![SweepBatch {
                txids: vec![claim.txid()],
                superseded_by: claim_funding.txid(),
                winner_mined_height: None,
                released_outpoints: Vec::new(),
            }],
            ..Default::default()
        },
    );
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(
        &path,
        crate::tx_actions::FORGET_SENT_FAULT,
        dw_appdb::fault::Stage::Before,
    );
    session
        .hub
        .apply_wallet_event(&swept(id, &claim, &claim_funding));
    assert!(
        crate::tx_actions::claims_swept(&session.live().unwrap().appdb, id)
            .unwrap()
            .contains(&claim.txid())
    );
    let session = reopen(&engine, session);
    assert_kept_with_b(
        &engine,
        &session,
        id,
        &child,
        b,
        "the claim sweep was retried",
    );
}

#[test]
fn a_load_prunes_a_claim_sweep_note_without_children() {
    let (_dir, engine, session, id) = engine_wallet();
    let txid = Txid::from_byte_array([43; 32]);
    crate::tx_actions::forget_swept(
        &session.live().unwrap().appdb,
        id,
        &[],
        &Default::default(),
        &[txid],
        &[],
        None,
    )
    .unwrap();
    let session = reopen(&engine, session);
    assert!(
        crate::tx_actions::claims_swept(&session.live().unwrap().appdb, id)
            .unwrap()
            .is_empty()
    );
}

/// The same claim at an open after its coin's block: the store's repair
/// keeps it, its input not push-only (S1), so S, built on it, is left to
/// #739 too, not dropped as orphaned. One the repair drops is proven
/// unsigned, and what is built on it goes with it (`dropped_claim_tests`).
#[test]
fn a_payment_on_a_claim_the_store_keeps_is_not_taken_as_orphaned() {
    let (_dir, engine, session, id) = engine_wallet();
    let (b_funding, claim_funding, claim, s) =
        payment_on_a_doubtful_claim(&engine, &session, id, |_| ());
    let b = OutPoint::new(b_funding.txid(), 0);
    let session = reopen(&engine, session);
    mined(
        &engine,
        &session,
        id,
        super::BIRTH - 20,
        vec![claim_funding],
    );
    let session = reopen(&engine, session);
    assert!(
        live_in_history(&session, id, claim.txid()),
        "the store keeps the claim"
    );
    assert_kept_with_b(&engine, &session, id, &s, b, "loaded");
    let session = reopen(&engine, session);
    assert_kept_with_b(&engine, &session, id, &s, b, "restarted");
}

/// The claim spending its coin twice: the store's repair drops it at an
/// open, as structural and doubtful (S4), so its row is gone. S, whose
/// parent then has no row, is left to #739, not dropped as orphaned, and
/// b stays held, through a restart too.
#[test]
fn a_payment_on_a_claim_the_store_dropped_as_doubtful_is_not_taken_as_orphaned() {
    let (_dir, engine, session, id) = engine_wallet();
    let (b_funding, claim_funding, claim, s) =
        payment_on_a_doubtful_claim(&engine, &session, id, |claim| {
            claim.input.push(claim.input[0].clone());
        });
    let b = OutPoint::new(b_funding.txid(), 0);
    let session = reopen(&engine, session);
    mined(
        &engine,
        &session,
        id,
        super::BIRTH - 20,
        vec![claim_funding],
    );
    let session = reopen(&engine, session);
    assert!(
        !live_in_history(&session, id, claim.txid()),
        "the store dropped the claim"
    );
    assert_kept_with_b(&engine, &session, id, &s, b, "loaded");
    let session = reopen(&engine, session);
    assert_kept_with_b(&engine, &session, id, &s, b, "restarted");
}

#[test]
fn a_dropped_record_alone_leaves_the_child_to_the_claim_rule() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    swept_before_a_restart(&session, id, &p, winner.txid());
    set_mark(&session, id, &format!("dropped:{}", p.txid()), "");
    assert!(
        crate::tx_actions::claims_swept(&session.live().unwrap().appdb, id)
            .unwrap()
            .is_empty()
    );
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(&format!(
        "CREATE TRIGGER refuse_claim_drop BEFORE INSERT ON settings_kv
         WHEN NEW.key = 'dropped:{}'
         BEGIN SELECT RAISE(ABORT, 'test: refuse only the claim rule'); END;",
        c.txid()
    ))
    .unwrap();
    drop(conn);

    let session = reopen(&engine, session);
    assert_kept_with_b(&engine, &session, id, &c, d, "only dropped:p protects C");
    assert!(!abandon_marked(&session, id, c.txid()));
}

/// C dropped with its winner unknown, so D is held through a note; then
/// the claim rule records C as dropped through its own writer, as a sweep
/// does. PR A's notes are its own: D stays held after a restart and a
/// rescan of its block.
#[test]
fn an_empty_dropped_key_does_not_erase_a_drops_holds() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");
    let dead =
        crate::tx_actions::Dead::from([(c.txid(), crate::history::DropCause::InvalidSource)]);
    crate::tx_actions::forget_swept(
        &session.live().unwrap().appdb,
        id,
        &[],
        &dead,
        &[],
        &[],
        None,
    )
    .unwrap();

    let session = reopen(&engine, session);
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "rescanned");
}

/// The phrase of a device that holds a watch-only wallet's secret.
const ELSEWHERE_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

/// #749: a watch-only wallet reaches the drop too. Its payment of A with
/// change, signed on another device and handed to the network (as Broadcast
/// Tx does with a PSBT), is stored; after a restart an InstantSend-locked
/// rival paying the wallet beats it. The payment is dropped and A is held
/// through a `drop_holds:` note, as for a wallet that holds its secret.
#[test]
fn a_watch_only_wallets_beaten_payment_is_dropped_and_its_coin_held() {
    use key_wallet::wallet::initialization::WalletAccountCreationOptions;
    let (_dir, engine, session, _) = engine_wallet();
    let xpub = {
        let device = key_wallet::Wallet::from_mnemonic(
            key_wallet::Mnemonic::from_phrase(ELSEWHERE_PHRASE).unwrap(),
            key_wallet::Network::Regtest,
            WalletAccountCreationOptions::Default,
        )
        .unwrap();
        let account = device.accounts.standard_bip44_accounts.get(&0).unwrap();
        account.account_xpub.to_string()
    };
    let options = crate::WatchOnlyOptions {
        birth_height: Some(super::BIRTH),
        ..Default::default()
    };
    let id = engine
        .block_on(session.import_watch_only(xpub, options))
        .unwrap();
    assert!(
        (session.wallet_infos().unwrap().iter()).any(|w| w.wallet_id == id && w.watch_only),
        "watch-only"
    );
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(
        &engine,
        &session,
        id,
        TIP,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let a = OutPoint::new(paid.txid(), 0);
    let change = fresh_address(&engine, &session, id);
    let p = super::signed_by_phrase_each(
        &engine,
        &session,
        id,
        ELSEWHERE_PHRASE,
        std::slice::from_ref(&to),
        super::spend_of(
            a,
            vec![
                (super::elsewhere(), COIN / 2),
                (change.script_pubkey(), COIN / 2 - 1_000),
            ],
        ),
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);

    let session = reopen(&engine, session);
    let back = fresh_address(&engine, &session, id);
    let rival = super::signed_by_phrase_each(
        &engine,
        &session,
        id,
        ELSEWHERE_PHRASE,
        std::slice::from_ref(&to),
        super::spend_of(a, vec![(back.script_pubkey(), COIN - 2_000)]),
    );
    mempool(&engine, &session, id, &rival);
    instant_lock(&engine, &session, id, &rival);
    reconciled(&engine, &session, id);
    assert!(
        !live_in_history(&session, id, p.txid()),
        "the payment is dropped"
    );
    let holds = crate::tx_actions::dropped_holds(&session.live().unwrap().appdb, id).unwrap();
    assert!(holds.contains(&a), "A is held: {holds:?}");
}

/// #749 (bot 4688236367): a pending payment to the wallet from someone
/// else's coin S, restored at load, is replaced by an InstantSend-locked
/// payment of S that also pays the wallet. The first is dropped and S held
/// for selection, but S, which no key of the wallet signs for, is neither
/// valued nor counted in the held total, also after a restart.
#[test]
fn a_replaced_incoming_payment_holds_none_of_the_senders_coins_in_the_total() {
    let (_dir, engine, session, id) = funded_wallet();
    let sender = {
        let secret = dashcore::ecdsa::EcdsaSecretKey::from_bytes(&[5; 32]).unwrap();
        dashcore::PublicKey::new(secret.public_key())
    };
    let s = OutPoint::new(Txid::from_byte_array([11; 32]), 0);
    let from_sender = |to: &Address| {
        let mut tx = super::spend_of(
            s,
            vec![
                (to.script_pubkey(), COIN / 2),
                (super::elsewhere(), COIN / 3),
            ],
        );
        tx.input[0].script_sig = dashcore::blockdata::script::Builder::new()
            .push_slice([0x30; 71])
            .push_key(&sender)
            .into_script();
        tx
    };
    let first = from_sender(&fresh_address(&engine, &session, id));
    mempool(&engine, &session, id, &first);
    wait_stored(&session, id, &[first.txid()]);

    let session = reopen(&engine, session);
    let second = from_sender(&fresh_address(&engine, &session, id));
    mempool(&engine, &session, id, &second);
    instant_lock(&engine, &session, id, &second);
    reconciled(&engine, &session, id);
    assert!(
        !live_in_history(&session, id, first.txid()),
        "the first payment is dropped"
    );
    assert!(session.hub.dropped_holds(id).contains(&s), "S is held");
    assert_eq!(held_total(&session, id), (0, 0), "dropped");

    let session = reopen(&engine, session);
    assert!(session.hub.dropped_holds(id).contains(&s), "S is held");
    assert_eq!(held_total(&session, id), (0, 0), "restarted");
}

/// C dropped with its winner unknown (an InstantSend-locked sweep the
/// history does not hold), so D, which nothing really spends, is held.
fn child_dropped_holding_d() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    OutPoint,
    Transaction,
) {
    let (dir, engine, session, id, d, paid, _) = child_dropped_holding_d_beside_its_winner();
    (dir, engine, session, id, d, paid)
}

/// [`child_dropped_holding_d`], and the sweep's winner, a spend of A.
#[allow(clippy::type_complexity)]
fn child_dropped_holding_d_beside_its_winner() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    OutPoint,
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");
    (dir, engine, session, id, d, paid, winner)
}

/// P swept by a winner of A the history doesn't hold (an InstantSend-locked
/// sweep), then reconciled: its child goes with nothing freed. Returns the
/// winner.
fn swept_by_an_unknown_winner(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &Transaction,
    a: OutPoint,
    p: &Transaction,
) -> Transaction {
    let winner = foreign_winner(engine, session, id, paid, &[a]);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: winner.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(engine, session, id);
    winner
}

/// The held total the balances report: the valued sum and the count of
/// coins of unknown value.
fn held_total(session: &NetworkSession, id: WalletId) -> (u64, u32) {
    let b = balances(session, id);
    (b.held_unfinished, b.held_unvalued)
}

/// [`held_total`], and whether a held coin awaits.
fn held_report(session: &NetworkSession, id: WalletId) -> (u64, u32, bool) {
    let b = balances(session, id);
    (b.held_unfinished, b.held_unvalued, b.held_awaiting)
}

/// The spends key-wallet observed in a block, with its height.
fn observed(engine: &Engine, session: &NetworkSession, id: WalletId) -> BTreeMap<OutPoint, u32> {
    let manager = session.manager().unwrap();
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = wm.get_wallet_info(&id.0).unwrap();
        info.core_wallet.observed_spent_outpoints().clone()
    })
}

/// The `drop_spent:` rows of wallet `id`, as stored, by key.
fn spend_rows(session: &NetworkSession, id: WalletId) -> BTreeMap<String, Option<String>> {
    (session.live().unwrap().appdb)
        .settings_with_prefix_lossy(&id.to_string(), "drop_spent:")
        .unwrap()
        .into_iter()
        .collect()
}

/// The spend note of `coin`, which must read.
fn spend_note(
    session: &NetworkSession,
    id: WalletId,
    coin: OutPoint,
) -> Option<crate::history::SpendNote> {
    let row = spend_rows(session, id).remove(&format!("drop_spent:{coin}"))?;
    let note = row.as_deref().and_then(crate::history::SpendNote::decode);
    assert!(note.is_some(), "a spend note that doesn't read: {row:?}");
    note
}

/// #749 (Q81 C1): a drop key-wallet refuses holds nothing: its marks go,
/// and D is neither in the session's holds nor in the held total.
#[test]
fn a_drop_key_wallet_refuses_holds_nothing() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    session
        .hub
        .refuse_drops
        .store(true, std::sync::atomic::Ordering::SeqCst);
    swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    let refused = (session.hub.drops_refused).load(std::sync::atomic::Ordering::SeqCst);
    assert!(refused > 0, "the drop of C reached key-wallet");
    assert!(live_in_history(&session, id, c.txid()), "C is kept");
    let appdb = session.live().unwrap().appdb;
    let noted = crate::tx_actions::dropped_holds(&appdb, id).unwrap();
    assert!(noted.is_empty(), "no hold noted: {noted:?}");
    let holds = session.hub.dropped_holds(id);
    assert!(!holds.contains(&d), "D is not held: {holds:?}");
    let b = balances(&session, id);
    assert_eq!((b.held_unfinished, b.held_unvalued), (0, 0), "{b:?}");
}

/// #749 (Q81 C1): a refused drop takes nothing from what an earlier drop
/// holds: D, held already by its note, stays held and counted.
#[test]
fn a_refused_drop_keeps_what_an_earlier_drop_holds() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, _)) = payment_and_child_after_a_restart();
    let earlier = Txid::from_byte_array([0x51; 32]);
    (session.live().unwrap().appdb)
        .set_settings_durable(
            &id.to_string(),
            &[(&format!("drop_holds:{earlier}"), Some(&d.to_string()))],
        )
        .unwrap();
    session.hub.add_dropped_holds(id, [d]);
    session
        .hub
        .refuse_drops
        .store(true, std::sync::atomic::Ordering::SeqCst);
    swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    let refused = (session.hub.drops_refused).load(std::sync::atomic::Ordering::SeqCst);
    assert!(refused > 0, "the drop of C reached key-wallet");
    assert!(live_in_history(&session, id, c.txid()), "C is kept");
    let holds = session.hub.dropped_holds(id);
    assert!(holds.contains(&d), "D is still held: {holds:?}");
    let x = paid.output[d.vout as usize].value;
    let b = balances(&session, id);
    assert_eq!((b.held_unfinished, b.held_unvalued), (x, 0), "{b:?}");
}

/// #749 (MG): a held coin of value X shows X in the held total, and never
/// in the balance's buckets; so after a restart.
#[test]
fn a_held_coin_counts_in_the_held_total_and_never_in_the_balance() {
    let (_dir, engine, session, id, d, paid) = child_dropped_holding_d();
    let x = paid.output[d.vout as usize].value;
    let check = |session: &NetworkSession, state: &str| {
        let b = balances(session, id);
        assert_eq!(
            (b.held_unfinished, b.held_unvalued),
            (x, 0),
            "{state}: {b:?}"
        );
        assert!(!held(&engine, session, id).contains(&d), "{state}");
        let counted: u64 = coins(&engine, session, id).iter().map(|c| c.1).sum();
        assert_eq!(b.total, counted, "{state}: D is in no bucket: {b:?}");
    };
    check(&session, "dropped");
    let session = reopen(&engine, session);
    check(&session, "restarted");
}

/// #749 (bot 4688236342): C dropped holding D, its parent P swept by W, an
/// InstantSend-locked spend of A the history doesn't hold. D, which
/// nothing spends, counts in the held total and awaits W, also after a
/// restart, and while W is mined above any ChainLock. Once W's block is
/// ChainLocked (which prunes key-wallet's observation of its spend of A),
/// D awaits nothing and still counts, after a restart too.
#[test]
fn an_unused_coin_held_beside_a_locked_winner_awaits_it_until_chainlocked() {
    let (_dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_report(&session, id), (x, 0, true), "W locked");
    let session = reopen(&engine, session);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");

    let block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [(TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined");
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "W ChainLocked, and not in the history: {:?}",
        crate::tx_actions::drop_notes(&session.live().unwrap().appdb, id).unwrap()
    );

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted again");
    assert!(
        session.hub.dropped_holds(id).contains(&d),
        "D is still held"
    );
}

/// #749: D, held beside a ChainLocked winner that does not spend it, after
/// the scan has passed D's block with no spend of it. C spent D across the
/// restart before its drop, so a lock on D may have been heard then and
/// lost: D stays held, as before the release, also after a restart.
#[test]
fn a_held_coin_spent_across_a_restart_stays_held_after_a_chainlocked_scan() {
    let (_dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let funding = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [funding, (TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    assert!(
        crate::tx_actions::dropped_holds(&session.live().unwrap().appdb, id)
            .unwrap()
            .contains(&d)
            && session.hub.dropped_holds(id).contains(&d),
        "the hold stays"
    );
    assert!(
        !held(&engine, &session, id).contains(&d),
        "D isn't credited"
    );
    assert!(!spendable(&engine, &session, id, d), "D isn't offered");
}

/// #938: C spends P's change and D. P is swept, then P itself is mined and
/// ChainLocked. C can still confirm, so D stays held and is not offered.
#[test]
fn a_held_coin_stays_held_while_its_swept_parent_is_mined() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let _w = swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");
    let funding = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let block = super::block_with(vec![p.clone()]).block_hash();
    let chain = [funding, (TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let in_session = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let restarted = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
    );
    assert!(
        in_session.0 && !in_session.1 && restarted.0 && !restarted.1,
        "{in_session:?} {restarted:?}"
    );
}

/// #749: a verified network lock of an unknown payment spending D, heard
/// before the lock is noted, keeps D held. The scan has passed D's block.
#[test]
fn a_network_lock_spending_a_held_coin_blocks_its_release() {
    use dash_spv::EventHandler;
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let funding = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let chain = [funding, (TIP + 1, w_block)];
    header_chain(&session, &chain);
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid: spend.txid(),
            inputs: vec![d],
            ..Default::default()
        },
        validated: true,
    });
    reconciled(&engine, &session, id);
    let in_session = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let restarted = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
    );
    assert!(
        in_session.0 && !in_session.1 && restarted.0 && !restarted.1,
        "{in_session:?} {restarted:?}"
    );
}

/// A verified lock of an unknown payment spends D while our child C still
/// spends it. C is then dropped. The lock was heard before D was held, and
/// D stays out of the balance, in the session and after a restart.
#[test]
fn a_lock_heard_before_the_hold_blocks_its_release() {
    use dash_spv::EventHandler;
    let (_dir, engine, session, id, (a, d), paid, (p, _c, _c_change)) =
        payment_and_child_after_a_restart();
    let x = foreign_winner(&engine, &session, id, &paid, &[d]);
    (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid: x.txid(),
            inputs: vec![d],
            ..Default::default()
        },
        validated: true,
    });
    reconciled(&engine, &session, id);
    let w = swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    let held_then = session.hub.dropped_holds(id).contains(&d);
    let fund = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [fund, (TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let in_session = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
        held(&engine, &session, id).contains(&d),
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let restarted = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
        held(&engine, &session, id).contains(&d),
    );
    assert!(
        !in_session.1 && !in_session.2 && !restarted.1 && !restarted.2,
        "held_then={held_then} in_session(held_by_drop, offered, credited)={in_session:?} restarted={restarted:?}"
    );
}

/// A dropped child that spends two outputs of its own funding, stored
/// across a restart, after its parent's winner is ChainLocked: the sibling
/// output is not a swept parent, but the child spent D before the restart,
/// so D stays held, as before the release.
#[test]
fn a_held_coin_beside_a_second_own_input_spent_across_a_restart_stays_held() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d, e) = (
        OutPoint::new(paid.txid(), 0),
        OutPoint::new(paid.txid(), 1),
        OutPoint::new(paid.txid(), 2),
    );
    let p = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&engine, &session, id, &p);
    let p_change = change_of(&p, &own_scripts(&engine, &session, id));
    let c = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![p_change, d, e]),
        2 * COIN,
        false,
    );
    mempool(&engine, &session, id, &c);
    wait_stored(&session, id, &[p.txid(), c.txid()]);
    let session = reopen(&engine, session);
    let w = swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    let held_before = session.hub.dropped_holds(id);
    let funding = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [funding, (TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let after = session.hub.dropped_holds(id);
    assert!(
        held_before.contains(&d) && after.contains(&d) && !spendable(&engine, &session, id, d),
        "held_before={held_before:?} after={after:?} d_offered={}",
        spendable(&engine, &session, id, d)
    );
}

/// An InstantSend payment to this wallet, mined below the ChainLock, beside
/// a coin a child spent across a restart: D stays held and reported held,
/// in the session and after a restart, as before the release.
#[test]
fn an_own_locked_payment_beside_a_coin_spent_across_a_restart_keeps_it_held() {
    let (_dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let fund = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let t = funding(77, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &t);
    instant_lock(&engine, &session, id, &t);
    let t_block = super::block_with(vec![t.clone()]).block_hash();
    let w_block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [fund, (TIP + 1, t_block), (TIP + 2, w_block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![t]);
    mined(&engine, &session, id, TIP + 2, vec![w]);
    chain_lock(&engine, &session, id, TIP + 2, w_block);
    reconciled(&engine, &session, id);
    let in_session = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
        held_report(&session, id),
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let restarted = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
    );
    assert!(
        in_session.0 && !in_session.1 && in_session.2.2 && restarted.0 && !restarted.1,
        "in_session(held, offered, report)={in_session:?} restarted(held, offered)={restarted:?}"
    );
}

/// #749 (Q81b S3, bot 4688236349): a block spends D, held, paying only
/// someone else; its reconcile notes the spend. The ChainLock of that
/// block prunes key-wallet's observation in the same session, with no
/// load: D stays out of the held total at the next refresh, and after a
/// restart. The note names no spender but the history's.
#[test]
fn a_held_coin_a_chainlocked_block_spent_stays_out_once_key_wallet_forgets_the_spend() {
    let (_dir, engine, session, id, d, paid) = child_dropped_holding_d();
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_total(&session, id), (x, 0), "held");
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    let chain = [(TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![spend.clone()]);
    reconciled(&engine, &session, id);
    assert_eq!(observed(&engine, &session, id).get(&d), Some(&(TIP + 1)));
    assert!(
        !live_in_history(&session, id, spend.txid()),
        "the spend is not the wallet's"
    );
    assert_eq!(held_total(&session, id), (0, 0), "observed");

    chain_lock(&engine, &session, id, TIP + 1, block);
    assert_eq!(
        observed(&engine, &session, id).get(&d),
        None,
        "the ChainLock prunes the observation"
    );
    reconciled(&engine, &session, id);
    assert_eq!(held_total(&session, id), (0, 0), "pruned");
    let note = spend_note(&session, id, d).expect("the spend is noted");
    assert_eq!((note.height, note.block), (TIP + 1, block));
    assert_eq!(note.spender, None, "no spender but the history's");

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    assert_eq!(held_total(&session, id), (0, 0), "restarted");
    assert_eq!(spend_note(&session, id, d), Some(note));
}

/// #749 (Q81b S3): a block above the ChainLock spends D, held, and its
/// reconcile notes the spend. The app closes; a reorg replaces that block.
/// The open finds the header chain naming another block at the note's
/// height, with no truncation heard: the note goes, and D is back in the
/// held total, and awaits.
#[test]
fn a_spend_note_a_reorg_replaced_while_closed_goes_at_the_open() {
    let (_dir, engine, session, id, d, paid) = child_dropped_holding_d();
    let x = paid.output[d.vout as usize].value;
    let tip = super::block_with(vec![foreign()]).block_hash();
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP, tip), (TIP + 1, block)]);
    chain_lock(&engine, &session, id, TIP, tip);
    mined(&engine, &session, id, TIP + 1, vec![spend]);
    reconciled(&engine, &session, id);
    let note = spend_note(&session, id, d).expect("the spend is noted");
    assert_eq!((note.height, note.block), (TIP + 1, block));
    assert_eq!(held_total(&session, id), (0, 0), "observed");

    let session = reopen(&engine, session);
    assert_eq!(
        spend_note(&session, id, d),
        Some(note),
        "no header chain yet"
    );
    let other = super::block_with(vec![foreign()]).block_hash();
    assert_ne!(other, block);
    let reorged = [(TIP, tip), (TIP + 1, other)];
    engine.block_on(session.unload_wallet(id)).unwrap();
    header_chain(&session, &reorged);
    engine.block_on(session.load_wallet(id)).unwrap();
    assert_eq!(spend_note(&session, id, d), None, "the note goes");
    assert_eq!(held_report(&session, id), (x, 0, true), "D is back");
}

/// #749 (Q81b S4): a proven final spend note of D, held, takes D out of
/// the held total only: every load still claims it, so a rescan of its
/// block credits nothing and no payment is offered it.
#[test]
fn a_spend_note_takes_a_held_coin_out_of_the_total_only() {
    let (_dir, engine, session, id, d, paid) = child_dropped_holding_d();
    let tip = super::block_with(vec![foreign()]).block_hash();
    let chain = [(TIP, tip)];
    header_chain(&session, &chain);
    chain_lock(&engine, &session, id, TIP, tip);
    let note = crate::history::SpendNote {
        height: TIP,
        block: tip,
        spender: None,
    };
    (session.live().unwrap().appdb)
        .set_settings_durable(
            &id.to_string(),
            &[(&format!("drop_spent:{d}"), Some(&note.encode()))],
        )
        .unwrap();
    reconciled(&engine, &session, id);
    assert_eq!(held_total(&session, id), (0, 0), "noted");

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    assert_eq!(spend_note(&session, id, d), Some(note));
    assert_eq!(held_total(&session, id), (0, 0), "loaded");
    assert!(session.hub.dropped_holds(id).contains(&d), "D is claimed");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    assert!(!held(&engine, &session, id).contains(&d), "D is credited");
    assert!(!spendable(&engine, &session, id, d), "D is offered");
    assert_eq!(held_total(&session, id), (0, 0), "rescanned");
}

/// #749: removing the wallet takes its drops' holds with its rows, and a
/// restore from its recovery phrase, scanned from the birth, credits D,
/// which nothing spends, and offers it.
#[test]
fn removing_and_restoring_the_wallet_drops_its_holds() {
    let (_dir, engine, session, id, d, paid) = child_dropped_holding_d();
    let wipe = (session.vault())
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    let appdb = session.live().unwrap().appdb;
    assert!(
        crate::tx_actions::dropped_holds(&appdb, id)
            .unwrap()
            .is_empty()
    );
    assert!(session.hub.dropped_holds(id).is_empty(), "held in memory");

    let restored = engine
        .block_on(session.import_wallet(
            zeroize::Zeroizing::new(super::PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(super::BIRTH),
                ..Default::default()
            },
        ))
        .unwrap();
    assert_eq!(restored, id, "the same wallet");
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(
        &engine,
        &session,
        id,
        TIP,
        vec![super::own_spend_disk_tests::foreign()],
    );
    assert!(held(&engine, &session, id).contains(&d), "D is credited");
    assert!(spendable(&engine, &session, id, d), "D is offered");
    let b = balances(&session, id);
    assert_eq!((b.held_unfinished, b.held_unvalued), (0, 0), "{b:?}");

    let session = reopen(&engine, session);
    assert!(held(&engine, &session, id).contains(&d), "after a restart");
    assert!(
        crate::tx_actions::dropped_holds(&session.live().unwrap().appdb, id)
            .unwrap()
            .is_empty()
    );
}

/// #749 (MG): a watch-only wallet holding a coin through a drop is removed
/// and imported again from its xpub with no birth height (the app passes
/// none; the engine scans from 0): its hold is gone, and the coin, which
/// nothing mined spends, comes back once its block is scanned again.
#[test]
fn removing_and_reimporting_a_watch_only_wallet_drops_its_holds() {
    use key_wallet::wallet::initialization::WalletAccountCreationOptions;
    let (_dir, engine, session, _) = engine_wallet();
    let xpub = {
        let device = key_wallet::Wallet::from_mnemonic(
            key_wallet::Mnemonic::from_phrase(ELSEWHERE_PHRASE).unwrap(),
            key_wallet::Network::Regtest,
            WalletAccountCreationOptions::Default,
        )
        .unwrap();
        let account = device.accounts.standard_bip44_accounts.get(&0).unwrap();
        account.account_xpub.to_string()
    };
    let options = crate::WatchOnlyOptions {
        birth_height: Some(super::BIRTH),
        ..Default::default()
    };
    let id = engine
        .block_on(session.import_watch_only(xpub.clone(), options))
        .unwrap();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(
        &engine,
        &session,
        id,
        TIP,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let a = OutPoint::new(paid.txid(), 0);
    let change = fresh_address(&engine, &session, id);
    let p = super::signed_by_phrase_each(
        &engine,
        &session,
        id,
        ELSEWHERE_PHRASE,
        std::slice::from_ref(&to),
        super::spend_of(
            a,
            vec![
                (super::elsewhere(), COIN / 2),
                (change.script_pubkey(), COIN / 2 - 1_000),
            ],
        ),
    );
    mempool(&engine, &session, id, &p);
    wait_stored(&session, id, &[p.txid()]);
    let session = reopen(&engine, session);
    let back = fresh_address(&engine, &session, id);
    let rival = super::signed_by_phrase_each(
        &engine,
        &session,
        id,
        ELSEWHERE_PHRASE,
        std::slice::from_ref(&to),
        super::spend_of(a, vec![(back.script_pubkey(), COIN - 2_000)]),
    );
    mempool(&engine, &session, id, &rival);
    instant_lock(&engine, &session, id, &rival);
    reconciled(&engine, &session, id);
    assert!(session.hub.dropped_holds(id).contains(&a), "A is held");

    let wipe = (session.vault())
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    let appdb = session.live().unwrap().appdb;
    assert!(
        crate::tx_actions::dropped_holds(&appdb, id)
            .unwrap()
            .is_empty()
    );
    assert!(session.hub.dropped_holds(id).is_empty(), "held in memory");
    let again = engine
        .block_on(session.import_watch_only(xpub, crate::WatchOnlyOptions::default()))
        .unwrap();
    assert_eq!(again, id, "the same wallet");
    mined(&engine, &session, id, FUNDED_AT, vec![paid]);
    mined(
        &engine,
        &session,
        id,
        TIP,
        vec![super::own_spend_disk_tests::foreign()],
    );
    assert!(held(&engine, &session, id).contains(&a), "A is credited");
    let b = balances(&session, id);
    assert_eq!((b.held_unfinished, b.held_unvalued), (0, 0), "{b:?}");
}

/// The `drop_locked:` rows of wallet `id`, as stored, by key.
fn lock_rows(session: &NetworkSession, id: WalletId) -> BTreeMap<String, Option<String>> {
    (session.live().unwrap().appdb)
        .settings_with_prefix_lossy(&id.to_string(), "drop_locked:")
        .unwrap()
        .into_iter()
        .collect()
}

/// The sweep note of `txid`, when one reads.
fn swept_by_note(
    session: &NetworkSession,
    id: WalletId,
    txid: Txid,
) -> Option<crate::history::SweptBy> {
    let value = (session.live().unwrap().appdb)
        .setting_lossy(&id.to_string(), &format!("swept_by:{txid}"))
        .unwrap()?;
    crate::history::SweptBy::decode(&txid, &value)
}

/// Writes `value` as wallet `id`'s setting `key`.
fn set_mark(session: &NetworkSession, id: WalletId, key: &str, value: &str) {
    (session.live().unwrap().appdb)
        .set_settings_durable(&id.to_string(), &[(key, Some(value))])
        .unwrap();
}

/// What key-wallet's sweep of `p` for `winner`, out of a block, stores
/// before the app stops, with the sweep's marks and notes: the next load
/// finds P's child orphaned.
fn swept_before_a_restart(session: &NetworkSession, id: WalletId, p: &Transaction, winner: Txid) {
    swept_as_before_a_restart(session, id, p, winner, false);
}

/// [`swept_before_a_restart`], its sweep's note of the `claim` kind or not.
fn swept_as_before_a_restart(
    session: &NetworkSession,
    id: WalletId,
    p: &Transaction,
    winner: Txid,
    claim: bool,
) {
    store_raw(
        session,
        id,
        platform_wallet::changeset::CoreChangeSet {
            sweeps: vec![platform_wallet::changeset::changeset::SweepBatch {
                txids: vec![p.txid()],
                superseded_by: winner,
                winner_mined_height: None,
                released_outpoints: Vec::new(),
            }],
            ..Default::default()
        },
    );
    let sweep = crate::tx_actions::Sweep {
        winner,
        block: None,
        claim,
        txs: std::slice::from_ref(p),
    };
    crate::tx_actions::forget_swept(
        &session.live().unwrap().appdb,
        id,
        &[p.txid()],
        &crate::tx_actions::Dead::new(),
        &[],
        &[],
        Some(&sweep),
    )
    .unwrap();
}

/// #749 (Q81c C1): D held, its drop's winner W ChainLocked, nothing
/// awaiting ([`settled_holding_d`]). key-wallet hears a lock of a transaction neither it nor the history
/// holds, which may spend D: D awaits, and its note keeps it awaiting after
/// a restart, which forgets the lock. Once a ChainLocked block spends D,
/// the note goes and nothing awaits.
#[test]
fn a_lock_of_an_unknown_transaction_keeps_a_held_coin_awaiting_after_a_restart() {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let unknown = Txid::from_byte_array([42; 32]);
    let manager = session.manager().unwrap();
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let info = wm.get_wallet_info_mut(&id.0).unwrap();
        info.core_wallet
            .mark_instant_send_utxos(&unknown, &dashcore::InstantLock::default());
    });
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "a lock heard");
    assert_eq!(
        lock_rows(&session, id),
        BTreeMap::from([(format!("drop_locked:{d}"), Some(unknown.to_string()))])
    );

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &[(TIP + 1, w_block)]);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");

    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, block)]);
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    reconciled(&engine, &session, id);
    chain_lock(&engine, &session, id, TIP + 2, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "D's spend final");
    assert!(lock_rows(&session, id).is_empty(), "the note goes");
}

/// #749 (Q81c §2 (b), Q81d S4): the app stops after key-wallet's sweep of
/// P for W, an InstantSend-locked spend of A out of a block that pays the
/// wallet too, before C goes. The load drops C as orphaned: D, held, awaits P's death, which
/// only W's final block proves: W mined above the ChainLock still awaits,
/// its block filled in P's sweep note from W's record; once ChainLocked, D
/// awaits nothing, after a restart too.
#[test]
fn an_orphans_coin_awaits_the_unmined_winner_of_its_parents_sweep_until_chainlocked() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = rival(&engine, &session, id, &paid, a.vout);
    swept_before_a_restart(&session, id, &p, winner.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_report(&session, id), (x, 0, true), "W unmined");

    let block = super::block_with(vec![winner.clone()]).block_hash();
    let chain = [(TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined");
    let note = swept_by_note(&session, id, p.txid()).expect("P's sweep is noted");
    assert_eq!(note.block, Some((TIP + 1, block)));
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "W ChainLocked");

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    assert_eq!(held_report(&session, id), (x, 0, false), "restarted");
}

/// #749 (Q81c §2 (a), Q81d): C dropped as orphaned at the load, P's winner
/// out of a block. P's abandoned copy and a claim-swept note of P prove
/// nothing, nor does a `dropped:` mark of P that isn't a verdict by its
/// bytes (a replaced payment's, or one that doesn't read): D awaits. A
/// never-valid verdict (an invalid source, as the claim rule marks a
/// payment built on a never-valid claim, or an empty value) settles it
/// with no ChainLock. The mark is read at each evaluation: once it is
/// gone, D awaits again. After a restart, whose walk of what the claim
/// rule dropped reads it too, D still awaits nothing.
#[test]
fn an_orphans_coin_settles_on_its_parents_never_valid_verdict_with_no_chainlock() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = foreign_winner(&engine, &session, id, &paid, &[a]);
    swept_before_a_restart(&session, id, &p, winner.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_report(&session, id), (x, 0, true), "loaded");

    let p_id = p.txid();
    let copy = dashcore::consensus::encode::serialize_hex(&p);
    set_mark(&session, id, &format!("abandoned:{p_id}"), &copy);
    set_mark(&session, id, &format!("claim_swept:{p_id}"), "");
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "copy and claim note"
    );
    let dropped = format!("dropped:{p_id}");
    for (value, awaits) in [
        (r#"{"cause":"replaced"}"#, true),
        ("x:0,y:1", true),
        (r#"{"cause":"invalidSource"}"#, false),
        ("garbage", true),
        ("", false),
        (r#"{"cause":"invalidClaim"}"#, false),
    ] {
        set_mark(&session, id, &dropped, value);
        reconciled(&engine, &session, id);
        assert_eq!(held_report(&session, id).2, awaits, "{value:?}");
    }
    (session.live().unwrap().appdb)
        .set_settings_durable(&id.to_string(), &[(&dropped, None)])
        .unwrap();
    reconciled(&engine, &session, id);
    assert!(held_report(&session, id).2, "a pruned mark is no verdict");
    set_mark(&session, id, &dropped, r#"{"cause":"invalidSource"}"#);
    let session = reopen(&engine, session);
    assert!(!held_report(&session, id).2, "restarted");
}

/// #749 (Q81c §2, Q81d (c)): as above, P's `dropped:` mark a replaced
/// payment's: D awaits until a transaction other than P, which the history
/// holds, spends A, P's input, in a ChainLocked block.
#[test]
fn an_orphans_coin_of_a_replaced_parent_awaits_a_final_spend_of_its_input() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let unseen = foreign_winner(&engine, &session, id, &paid, &[a, d]);
    swept_before_a_restart(&session, id, &p, unseen.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    set_mark(
        &session,
        id,
        &format!("dropped:{}", p.txid()),
        r#"{"cause":"replaced"}"#,
    );
    let x = paid.output[d.vout as usize].value;
    let spend = rival(&engine, &session, id, &paid, a.vout);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, vec![spend.clone()]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "A's spend mined");
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let note = spend_note(&session, id, a).expect("A's spend is noted");
    assert_eq!(note.spender, Some(spend.txid()));
    assert_eq!(held_report(&session, id), (x, 0, false), "A's spend final");
}

/// #749 (Q81c C2): C, dropped holding D when key-wallet swept its parent P
/// for W, a spend of A out of a block, loses its `drop_winner:` note, as an
/// older drop has none: its roots' inputs come from P's sweep note. D
/// awaits while W is mined above the ChainLock; once W's spend of A is
/// ChainLocked, D awaits nothing, after a restart too.
#[test]
fn an_older_drop_settles_on_its_root_inputs_final_spend() {
    let (_dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let x = paid.output[d.vout as usize].value;
    let c = (session.live().unwrap().appdb)
        .settings_with_prefix_lossy(&id.to_string(), "drop_winner:")
        .unwrap();
    assert_eq!(c.len(), 1, "C's drop alone: {c:?}");
    (session.live().unwrap().appdb)
        .set_settings_durable(&id.to_string(), &[(&c[0].0, None)])
        .unwrap();
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W locked");

    let w_block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [(TIP + 1, w_block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined");
    chain_lock(&engine, &session, id, TIP + 1, w_block);
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "W final, and not in the history"
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");
}

/// #907: C, dropped holding D when key-wallet swept its parent P for W,
/// another device's spend of A paying the wallet, out of a block. W is
/// mined at `TIP + 1` in block B above the ChainLock, and the history holds
/// it there: D awaits W. After a restart the header chain holds B' at
/// `TIP + 1`, a fork having replaced B, and the ChainLock is of `TIP + 2`
/// on that branch: W's stored record of B is no proof, so D awaits. Once W
/// is mined again on the new branch and ChainLocked, D awaits nothing.
#[test]
fn a_drops_winner_in_a_block_a_fork_replaced_keeps_the_wallet_awaiting_after_a_reopen() {
    winner_in_a_replaced_block(Again::Winner);
}

/// #907: as above, but on the new branch another spend of A, paying the
/// wallet, is mined and ChainLocked: P can never confirm, so D awaits
/// nothing, though W's record still names B.
#[test]
fn a_replacement_branch_spend_of_the_contested_input_settles_the_drop_beside_a_stale_winner() {
    winner_in_a_replaced_block(Again::Rival);
}

/// #907: as above, but on the new branch P itself is mined and ChainLocked:
/// C, built on P, can still confirm, so D awaits it, W's record naming B.
#[test]
fn a_drops_own_parent_mined_beside_a_stale_winner_keeps_the_wallet_awaiting() {
    winner_in_a_replaced_block(Again::Parent);
}

/// What the new branch mines and ChainLocks at `TIP + 3` in
/// [`winner_in_a_replaced_block`].
enum Again {
    Winner,
    Rival,
    Parent,
}

fn winner_in_a_replaced_block(mode: Again) {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let w = rival(&engine, &session, id, &paid, a.vout);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid()],
            superseded_by: w.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "dropped");
    let x = paid.output[d.vout as usize].value;
    let in_history = |session: &NetworkSession| {
        (session.hub.history).read_wallet(&id, |h| {
            (h.txs.get(&w.txid()))
                .and_then(|e| e.context.block_info())
                .map(|b| (b.height(), b.block_hash()))
        })
    };
    assert_eq!(held_report(&session, id), (x, 0, true), "W out of a block");

    let b = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, b)]);
    mined(&engine, &session, id, TIP + 1, vec![w.clone()]);
    reconciled(&engine, &session, id);
    assert_eq!(in_history(&session), Some((TIP + 1, b)), "W mined in B");
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined in B");

    let replaced = super::block_with(vec![foreign()]).block_hash();
    let next = super::block_with(vec![foreign(), foreign()]).block_hash();
    let session = reopen(&engine, session);
    reload_with_headers(
        &engine,
        &session,
        id,
        &[(TIP + 1, replaced), (TIP + 2, next)],
    );
    chain_lock(&engine, &session, id, TIP + 2, next);
    reconciled(&engine, &session, id);
    assert_eq!(
        in_history(&session),
        Some((TIP + 1, b)),
        "W's record of B comes back"
    );
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "B replaced, the ChainLock past it"
    );

    let (mined_again, state, awaits) = match mode {
        Again::Rival => (
            rival(&engine, &session, id, &paid, a.vout),
            "another spend of A final",
            false,
        ),
        Again::Parent => (p.clone(), "P mined and ChainLocked", true),
        Again::Winner => (w.clone(), "W mined again and ChainLocked", false),
    };
    let again = super::block_with(vec![mined_again.clone(), foreign()]).block_hash();
    header_chain(
        &session,
        &[(TIP + 1, replaced), (TIP + 2, next), (TIP + 3, again)],
    );
    mined(&engine, &session, id, TIP + 3, vec![mined_again, foreign()]);
    chain_lock(&engine, &session, id, TIP + 3, again);
    reconciled(&engine, &session, id);
    if !matches!(mode, Again::Winner) {
        assert_eq!(in_history(&session), Some((TIP + 1, b)), "W still names B");
    }
    assert!(
        session.hub.dropped_holds(id).contains(&d),
        "{state}: D is held"
    );
    assert_eq!(held_report(&session, id), (x, 0, awaits), "{state}");
}

/// #951: P of A with change, Q of P's change with change, and C of Q's
/// change and D, all stored unmined; restarted, then P and Q swept for W,
/// another device's spend of A paying the wallet, out of a block: C goes,
/// holding D. W is mined at `TIP + 1` in block B. After a reopen the header
/// chain holds B' at `TIP + 1` and the ChainLock is of `TIP + 2` on that
/// branch: W's stored record of B is no proof, so D awaits. Returns A, D,
/// the funding, P, Q, C and the value of D.
#[allow(clippy::type_complexity)]
fn grandchild_beside_a_stale_winner() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    (OutPoint, OutPoint),
    Transaction,
    (Transaction, Transaction, Transaction),
    u64,
) {
    let (dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (a, d) = (OutPoint::new(paid.txid(), 0), OutPoint::new(paid.txid(), 1));
    let spend = |coins: Vec<OutPoint>, value: u64| {
        let tx = send(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(coins),
            value,
            false,
        );
        mempool(&engine, &session, id, &tx);
        let change = change_of(&tx, &own_scripts(&engine, &session, id));
        (tx, change)
    };
    let (p, p_change) = spend(vec![a], COIN / 2);
    let (q, q_change) = spend(vec![p_change], COIN / 8);
    let (c, _) = spend(vec![q_change, d], COIN);
    wait_stored(&session, id, &[p.txid(), q.txid(), c.txid()]);
    let session = reopen(&engine, session);

    let w = rival(&engine, &session, id, &paid, a.vout);
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![p.txid(), q.txid()],
            superseded_by: w.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    reconciled(&engine, &session, id);
    assert!(!live_in_history(&session, id, c.txid()), "C dropped");
    assert!(session.hub.dropped_holds(id).contains(&d), "C holds D");
    let x = paid.output[d.vout as usize].value;
    let b = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, b)]);
    mined(&engine, &session, id, TIP + 1, vec![w.clone()]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined in B");

    let replaced = super::block_with(vec![foreign()]).block_hash();
    let next = super::block_with(vec![foreign(), foreign()]).block_hash();
    let session = reopen(&engine, session);
    reload_with_headers(
        &engine,
        &session,
        id,
        &[(TIP + 1, replaced), (TIP + 2, next)],
    );
    chain_lock(&engine, &session, id, TIP + 2, next);
    reconciled(&engine, &session, id);
    let w_block = (session.hub.history).read_wallet(&id, |h| {
        (h.txs.get(&w.txid()))
            .and_then(|e| e.context.block_info())
            .map(|b| b.block_hash())
    });
    assert_eq!(w_block, Some(b), "W's record of B comes back");
    assert_eq!(held_report(&session, id), (x, 0, true), "B replaced");
    (dir, engine, session, id, (a, d), paid, (p, q, c), x)
}

/// Mines `txs` at `TIP + 3` on the branch of
/// [`grandchild_beside_a_stale_winner`] and ChainLocks `TIP + 4`, strictly
/// above it, no other evidence naming that height.
fn mined_on_the_new_branch(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txs: Vec<Transaction>,
) {
    let replaced = super::block_with(vec![foreign()]).block_hash();
    let next = super::block_with(vec![foreign(), foreign()]).block_hash();
    let txs: Vec<Transaction> = txs.into_iter().chain([foreign()]).collect();
    let at_3 = super::block_with(txs.clone()).block_hash();
    let at_4 = super::block_with(vec![foreign(), foreign(), foreign()]).block_hash();
    header_chain(
        session,
        &[
            (TIP + 1, replaced),
            (TIP + 2, next),
            (TIP + 3, at_3),
            (TIP + 4, at_4),
        ],
    );
    mined(engine, session, id, TIP + 3, txs);
    chain_lock(engine, session, id, TIP + 4, at_4);
    reconciled(engine, session, id);
}

/// #951: on [`grandchild_beside_a_stale_winner`], the reopen keeps P's
/// sweep note, though only Q's note names P: C's walk reads C, Q, then P.
/// A rival's spend of A, P's input, mined on the new branch and
/// ChainLocked above it, kills P, so D awaits nothing, held still.
#[test]
fn a_grandparents_sweep_note_survives_a_reopen_and_settles_the_drop_beside_a_stale_winner() {
    let (_dir, engine, session, id, (a, d), paid, (p, q, _), x) =
        grandchild_beside_a_stale_winner();
    assert!(swept_by_note(&session, id, q.txid()).is_some(), "Q's note");
    assert!(swept_by_note(&session, id, p.txid()).is_some(), "P's note");
    let other = rival(&engine, &session, id, &paid, a.vout);
    mined_on_the_new_branch(&engine, &session, id, vec![other]);
    assert!(session.hub.dropped_holds(id).contains(&d), "D is held");
    assert_eq!(
        held_report(&session, id),
        (x, 0, false),
        "another spend of A final"
    );
}

/// #951: as above, but P itself is mined on the new branch and
/// ChainLocked: P spends its own input, so C, built on P through Q, can
/// still confirm, and D awaits it.
#[test]
fn a_grandchilds_root_mined_beside_a_stale_winner_keeps_the_wallet_awaiting() {
    let (_dir, engine, session, id, (_, d), _, (p, _, _), x) = grandchild_beside_a_stale_winner();
    mined_on_the_new_branch(&engine, &session, id, vec![p]);
    assert!(session.hub.dropped_holds(id).contains(&d), "D is held");
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "P mined and ChainLocked"
    );
}

/// D held, its drop's winner W ChainLocked: nothing awaits.
fn settled_holding_d() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    OutPoint,
    Transaction,
    dashcore::BlockHash,
) {
    let (dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let x = paid.output[d.vout as usize].value;
    let w_block = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block)]);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    reconciled(&engine, &session, id);
    chain_lock(&engine, &session, id, TIP + 1, w_block);
    reconciled(&engine, &session, id);
    // W pays no one here, so the history cannot prove its block. Stamp the
    // sweep note with that block: the same fact a winner the history holds
    // would write, so the drop is settled for the tests that follow.
    let rows = (session.live().unwrap().appdb)
        .settings_with_prefix_lossy(&id.to_string(), "swept_by:")
        .unwrap();
    for (key, value) in rows {
        let Some(value) = value else { continue };
        let Some(txid) = key
            .strip_prefix("swept_by:")
            .and_then(|t| Txid::from_str(t).ok())
        else {
            continue;
        };
        let Some(mut note) = crate::history::SweptBy::decode(&txid, &value) else {
            continue;
        };
        note.block = Some((TIP + 1, w_block));
        set_mark(&session, id, &key, &note.encode());
    }
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "W final");
    (dir, engine, session, id, d, paid, w_block)
}

/// #749 (Q81c C1, review M1 and H1): another loaded wallet's payment T is
/// InstantSend-locked. key-wallet adds the lock to this wallet's locks with
/// no event of its own; the lock's event refreshes this wallet's held
/// report at once, which notes T on D, held: D awaits, after a restart
/// too, while T is only locked or mined above the ChainLock. Once T's block
/// is ChainLocked, T is learned and final: its note goes and nothing
/// awaits.
#[test]
fn another_wallets_lock_is_noted_at_once_and_goes_once_its_block_is_final() {
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let other = second_wallet(&engine, &session);
    let t = funding(77, &[fresh_address(&engine, &session, other)], COIN);
    mempool(&engine, &session, other, &t);
    instant_lock(&engine, &session, other, &t);
    eventually("the lock is noted", || held_report(&session, id).2);
    assert_eq!(
        lock_rows(&session, id),
        BTreeMap::from([(format!("drop_locked:{d}"), Some(t.txid().to_string()))])
    );

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &[(TIP + 1, w_block)]);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");
    let t_block = super::block_with(vec![t.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, t_block)]);
    mined(&engine, &session, other, TIP + 2, vec![t]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "T mined");
    chain_lock(&engine, &session, id, TIP + 2, t_block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "T final");
    assert!(lock_rows(&session, id).is_empty(), "the note goes");
}

/// #749: a verified lock heard on the network of a payment no wallet
/// holds, which key-wallet never hears, spends D, held: the lock is noted
/// on D at once and D awaits, after a restart too. An unverified lock of
/// it, and a verified lock spending no held coin, note nothing. Once the
/// payment's block is ChainLocked, D's spend is final: its note goes and
/// nothing awaits.
#[test]
fn a_network_lock_of_an_unknown_payment_spending_a_held_coin_keeps_it_awaiting() {
    use dash_spv::EventHandler;
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let heard = |session: &NetworkSession, txid: Txid, inputs: Vec<OutPoint>, validated| {
        let instant_lock = dashcore::InstantLock {
            txid,
            inputs,
            ..dashcore::InstantLock::default()
        };
        (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
            instant_lock,
            validated,
        });
    };
    let elsewhere = OutPoint::new(Txid::from_byte_array([52; 32]), 0);
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let s = spend.txid();
    heard(
        &session,
        Txid::from_byte_array([51; 32]),
        vec![elsewhere],
        true,
    );
    heard(&session, s, vec![d], false);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "no lock spends D");
    assert!(lock_rows(&session, id).is_empty());

    heard(&session, s, vec![elsewhere, d], true);
    eventually("the lock is noted", || held_report(&session, id).2);
    assert_eq!(
        lock_rows(&session, id),
        BTreeMap::from([(format!("drop_locked:{d}"), Some(s.to_string()))])
    );

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &[(TIP + 1, w_block)]);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");
    assert_eq!(lock_rows(&session, id).len(), 1, "the note stays");

    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, block)]);
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, true), "mined, not final");
    chain_lock(&engine, &session, id, TIP + 2, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "final");
    assert!(lock_rows(&session, id).is_empty(), "the note goes");
}

/// #749: a block above the ChainLock spends D, held: D is out of the held
/// total, but the wallet awaits that block until it is final.
#[test]
fn a_held_coin_spent_in_a_block_not_yet_final_keeps_the_wallet_awaiting() {
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, block)]);
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    reconciles_done(&engine, &session);
    assert_eq!(observed(&engine, &session, id).get(&d), Some(&(TIP + 2)));
    assert_eq!(held_report(&session, id), (0, 0, true), "not final");

    chain_lock(&engine, &session, id, TIP + 2, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "final");
}

/// #749: the held report's read of the drops' notes fails: the held total
/// stays, and the wallet awaits until a read succeeds.
#[test]
fn a_failed_read_of_the_drops_notes_keeps_the_wallet_awaiting() {
    let (_dir, engine, session, id, d, paid, _w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, crate::tx_actions::HELD_REPORT_FAULT, stage);
    reconciled(&engine, &session, id);
    dw_appdb::fault::disarm(&path);
    assert_eq!(held_report(&session, id), (x, 0, true), "unread");
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "read again");
}

/// #749 (Q81c C1, review M2): a lock note of D, held, that doesn't read
/// (garbage, a list with one txid that doesn't read, an empty value) keeps
/// D awaiting, after a restart too, and so does a lock note naming no coin.
/// D's own final spend takes D's note away.
#[test]
fn a_lock_note_that_does_not_read_keeps_its_coin_awaiting() {
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let key = format!("drop_locked:{d}");
    let some = Txid::from_byte_array([43; 32]);
    for value in ["junk".to_owned(), format!("{some},junk"), String::new()] {
        set_mark(&session, id, &key, &value);
        reconciled(&engine, &session, id);
        assert_eq!(held_report(&session, id), (x, 0, true), "{value:?}");
        assert_eq!(
            lock_rows(&session, id).get(&key),
            Some(&Some(value.clone()))
        );
    }
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &[(TIP + 1, w_block)]);
    assert_eq!(held_report(&session, id), (x, 0, true), "restarted");

    let astray = "drop_locked:not-a-coin";
    let appdb = session.live().unwrap().appdb;
    appdb
        .set_settings_durable(&id.to_string(), &[(&key, None), (astray, Some("x"))])
        .unwrap();
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "a note naming no coin"
    );
    appdb
        .set_settings_durable(&id.to_string(), &[(astray, None), (&key, Some("junk"))])
        .unwrap();

    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let block = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, block)]);
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    reconciled(&engine, &session, id);
    assert!(
        lock_rows(&session, id).contains_key(&key),
        "D's spend not final"
    );
    chain_lock(&engine, &session, id, TIP + 2, block);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (0, 0, false), "D's spend final");
    assert!(lock_rows(&session, id).is_empty(), "D's note goes");
}

/// #749 (Q81d test 2): C dropped as orphaned, P's winner W, which pays the
/// wallet, mined in block X: P's sweep note takes X. The header chain then
/// names Y at that height, before any ChainLock: the note's block goes and
/// D awaits, also once a ChainLock names Y, whatever W's record says.
#[test]
fn an_orphans_coin_awaits_again_when_the_winners_block_is_replaced() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = rival(&engine, &session, id, &paid, a.vout);
    swept_before_a_restart(&session, id, &p, winner.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    let x = paid.output[d.vout as usize].value;
    let block = super::block_with(vec![winner.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    let note = swept_by_note(&session, id, p.txid()).expect("P's sweep is noted");
    assert_eq!(note.block, Some((TIP + 1, block)));

    let other = super::block_with(vec![foreign()]).block_hash();
    header_chain(&session, &[(TIP + 1, other)]);
    reconciled(&engine, &session, id);
    let note = swept_by_note(&session, id, p.txid()).expect("P's sweep is noted");
    assert_eq!(note.block, None, "the header chain names another block");
    assert_eq!(held_report(&session, id), (x, 0, true), "replaced");
    chain_lock(&engine, &session, id, TIP + 1, other);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "Y ChainLocked");
}

/// #749 (Q81d S3, test 3): C dropped as orphaned, P's sweep a claim's: W,
/// which pays the wallet and spends A, P's input, ChainLocked, and a
/// `dropped:` mark of P that doesn't read leave D awaiting; only a
/// never-valid verdict settles it.
#[test]
fn an_orphan_of_a_claim_sweep_waits_for_a_verdict_beside_a_final_winner() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = rival(&engine, &session, id, &paid, a.vout);
    swept_as_before_a_restart(&session, id, &p, winner.txid(), true);
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    let x = paid.output[d.vout as usize].value;
    set_mark(&session, id, &format!("dropped:{}", p.txid()), "x:0");
    let block = super::block_with(vec![winner.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, block)]);
    mined(&engine, &session, id, TIP + 1, vec![winner]);
    reconciled(&engine, &session, id);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let note = spend_note(&session, id, a).expect("A's spend is noted");
    assert!(note.spender.is_some(), "{note:?}");
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "W final, a claim's"
    );
    set_mark(&session, id, &format!("dropped:{}", p.txid()), "");
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, false), "a verdict");
}

/// #749 (Q81d S6): C dropped as orphaned; P relayed again is live in the
/// history: P's sweep note goes, and D awaits.
#[test]
fn a_sweep_note_goes_once_its_transaction_is_live_again() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = rival(&engine, &session, id, &paid, a.vout);
    swept_before_a_restart(&session, id, &p, winner.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    assert!(swept_by_note(&session, id, p.txid()).is_some(), "named");
    echo(&engine, &session, id, &p);
    assert!(live_in_history(&session, id, p.txid()), "P is live");
    reconciled(&engine, &session, id);
    assert_eq!(swept_by_note(&session, id, p.txid()), None, "the note goes");
    let x = paid.output[d.vout as usize].value;
    assert_eq!(held_report(&session, id), (x, 0, true));
}

/// #749 (Q81d S4, S6): the app stops after key-wallet's sweep of P for W
/// out of a block; the load drops C as orphaned. A later sweep for W names
/// W's block: P's note takes it, and once that block is ChainLocked D
/// awaits nothing, though no block of the history holds W (Q81c §2 (b)
/// alone). A load that finds no drop naming a swept transaction, nor
/// anything spending its outputs, deletes its note; P's, which C's drop
/// names, stays.
#[test]
fn a_later_sweep_fills_the_winners_block_and_a_load_prunes_unneeded_notes() {
    let (_dir, engine, session, id, (a, d), paid, (p, c, c_change)) =
        payment_and_child_after_a_restart();
    let winner = rival(&engine, &session, id, &paid, a.vout);
    swept_before_a_restart(&session, id, &p, winner.txid());
    let session = reopen(&engine, session);
    assert_child_dropped(&engine, &session, id, (&c, c_change, d), "loaded");
    assert_eq!(
        swept_by_note(&session, id, p.txid()).map(|n| n.block),
        Some(None)
    );
    let block = super::block_with(vec![winner.clone()]).block_hash();
    session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: id.0,
            txids: vec![Txid::from_byte_array([0x61; 32])],
            superseded_by: winner.txid(),
            winner_block: Some(key_wallet::transaction_checking::BlockInfo::new(
                TIP + 1,
                block,
                0,
            )),
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    let note = swept_by_note(&session, id, p.txid()).expect("P's sweep is noted");
    assert_eq!(note.block, Some((TIP + 1, block)), "filled");
    let x = paid.output[d.vout as usize].value;
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W not final");
    header_chain(&session, &[(TIP + 1, block)]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let w_mined = (session.hub.history.get(&id, &winner.txid()))
        .is_some_and(|e| e.context.block_info().is_some());
    assert!(!w_mined, "no block of the history holds W");
    assert_eq!(
        held_report(&session, id),
        (x, 0, false),
        "W's noted block final"
    );

    let lone = Transaction {
        output: foreign().output,
        ..funding(0x62, &[], 0)
    };
    let sweep = crate::tx_actions::Sweep {
        winner: winner.txid(),
        block: None,
        claim: false,
        txs: std::slice::from_ref(&lone),
    };
    crate::tx_actions::forget_swept(
        &session.live().unwrap().appdb,
        id,
        &[lone.txid()],
        &crate::tx_actions::Dead::new(),
        &[],
        &[],
        Some(&sweep),
    )
    .unwrap();
    assert!(swept_by_note(&session, id, lone.txid()).is_some());
    let session = reopen(&engine, session);
    assert_eq!(swept_by_note(&session, id, lone.txid()), None, "pruned");
    assert!(swept_by_note(&session, id, p.txid()).is_some(), "kept");
}

/// A transaction that is not the wallet's, spending an outpoint of its own.
fn foreign_spending(seed: u8) -> Transaction {
    Transaction {
        input: funding(seed, &[], 0).input,
        ..foreign()
    }
}

/// Key-wallet follows a fork to `TIP + 1` that the hub has not heard: the
/// blocks above go, and the new branch's `blocks` are processed after.
fn fork_unheard(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
    blocks: Vec<(u32, Vec<Transaction>)>,
) {
    let manager = session.manager().unwrap();
    engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        wm.truncate_above(TIP + 1).unwrap();
        for (height, txs) in blocks {
            let block = super::block_with(txs);
            wm.process_block_for_wallets(
                &block,
                block.block_hash(),
                height,
                &BTreeSet::from([id.0]),
            )
            .await;
            wm.update_wallet_synced_height(&id.0, height);
        }
    });
}

/// #907: D, held, is spent at `TIP + 2` in block B above the ChainLock. A
/// held report reads key-wallet's spends and pauses before the header
/// chain's: a fork the hub does not hear replaces B with B', which spends
/// nothing of the wallet's, and B' is ChainLocked. The paused report goes
/// on and reads B' at `TIP + 2`: it notes no spend of D in B', and neither
/// does the next refresh, nor the one after a reopen: D stays held.
#[test]
fn a_fork_between_a_held_reports_observation_and_its_header_read_writes_no_note_on_the_replacement_block()
 {
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let x = paid.output[d.vout as usize].value;
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let b = super::block_with(vec![spend.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, w_block), (TIP + 2, b)]);
    let pause = Arc::new(crate::coins::TestPause::default());
    *session.hub.pause_held_report.lock().unwrap() = Some(Arc::clone(&pause));
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    assert!(
        pause.wait_reached(std::time::Duration::from_secs(20)),
        "the block's reconcile reports what is held"
    );
    assert_eq!(observed(&engine, &session, id).get(&d), Some(&(TIP + 2)));

    let other = foreign_spending(0x72);
    let replacement = super::block_with(vec![other.clone()]).block_hash();
    let chain = [(TIP + 1, w_block), (TIP + 2, replacement)];
    fork_unheard(&engine, &session, id, vec![(TIP + 2, vec![other])]);
    header_chain(&session, &chain);
    chain_lock(&engine, &session, id, TIP + 2, replacement);
    pause.release.notify_one();
    reconciles_done(&engine, &session);
    reconciled(&engine, &session, id);

    let no_note_on_the_replacement = |session: &NetworkSession, state: &str| {
        let rows = spend_rows(session, id);
        assert!(
            (rows.values().flatten()).all(|row| {
                (crate::history::SpendNote::decode(row)).is_none_or(|n| n.block != replacement)
            }),
            "{state}: a note binds B': {rows:?}"
        );
        assert!(session.hub.dropped_holds(id).contains(&d), "{state}");
        assert_eq!(held_total(session, id), (x, 0), "{state}: D is held");
    };
    no_note_on_the_replacement(&session, "refreshed");
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    no_note_on_the_replacement(&session, "reopened");
}

/// #907: P, swept for W, a spend of A the history doesn't hold, holds D.
/// W is mined at `TIP + 1` in block B, above the ChainLock. SPV reports a
/// ChainLock of `TIP + 2` on another branch, whose header at `TIP + 1` is
/// B', before key-wallet follows the fork: its spend of A seen in B proves
/// nothing, before and after a reopen. W mined again on the new branch and
/// ChainLocked still is not a transaction the history holds, so the drop
/// stays awaiting (#938).
#[test]
fn a_contested_coins_spend_in_a_block_a_fork_replaced_keeps_the_wallet_awaiting_beside_another_branchs_chainlock()
 {
    let (_dir, engine, session, id, d, paid, w) = child_dropped_holding_d_beside_its_winner();
    let x = paid.output[d.vout as usize].value;
    let b = super::block_with(vec![w.clone()]).block_hash();
    header_chain(&session, &[(TIP + 1, b)]);
    mined(&engine, &session, id, TIP + 1, vec![w.clone()]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined in B");

    let other = foreign_spending(0x71);
    let replaced = super::block_with(vec![other.clone()]).block_hash();
    let next = foreign_spending(0x73);
    let next_block = super::block_with(vec![next.clone()]).block_hash();
    let chain = [(TIP + 1, replaced), (TIP + 2, next_block)];
    header_chain(&session, &chain);
    session.hub.note_chainlock(TIP + 2, next_block);
    session.hub.tracker().set_chainlock_height(TIP + 2);
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "B replaced, another branch's ChainLock past it"
    );

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    session.hub.note_chainlock(TIP + 2, next_block);
    session.hub.tracker().set_chainlock_height(TIP + 2);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "reopened");

    super::deliver(&engine, &session, id, |wm| {
        Box::pin(async move {
            wm.truncate_above(TIP).unwrap();
        })
    });
    mined(&engine, &session, id, TIP + 1, vec![other]);
    mined(&engine, &session, id, TIP + 2, vec![next]);
    let again = super::block_with(vec![w.clone()]).block_hash();
    header_chain(
        &session,
        &[(TIP + 1, replaced), (TIP + 2, next_block), (TIP + 3, again)],
    );
    mined(&engine, &session, id, TIP + 3, vec![w]);
    reconciled(&engine, &session, id);
    assert_eq!(held_report(&session, id), (x, 0, true), "W mined again");
    chain_lock(&engine, &session, id, TIP + 3, again);
    reconciled(&engine, &session, id);
    assert_eq!(
        held_report(&session, id),
        (x, 0, true),
        "W ChainLocked, and not in the history"
    );
}

/// #907: D, held, is spent at `TIP + 2` in block B above the ChainLock,
/// and the spend is noted. The app restarts before B's ChainLock: the
/// note, not final, keeps the wallet awaiting B, until B is ChainLocked.
#[test]
fn a_held_coins_unfinal_spend_note_keeps_the_wallet_awaiting_after_a_reopen() {
    let (_dir, engine, session, id, d, paid, w_block) = settled_holding_d();
    let spend = foreign_winner(&engine, &session, id, &paid, &[d]);
    let b = super::block_with(vec![spend.clone()]).block_hash();
    let chain = [(TIP + 1, w_block), (TIP + 2, b)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 2, vec![spend]);
    reconciled(&engine, &session, id);
    let note = spend_note(&session, id, d).expect("the spend is noted");
    assert_eq!((note.height, note.block), (TIP + 2, b));
    assert_eq!(held_report(&session, id), (0, 0, true), "not final");

    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    assert_eq!(spend_note(&session, id, d), Some(note));
    assert!(
        held_report(&session, id).2,
        "reopened, B not final: {:?}",
        held_report(&session, id)
    );

    chain_lock(&engine, &session, id, TIP + 2, b);
    reconciled(&engine, &session, id);
    assert!(!held_report(&session, id).2, "B ChainLocked");
}

/// A verified lock spending D is heard, the app restarts, and only then
/// does a drop hold D: the lock is gone with the first session, so D stays
/// held after its winner's ChainLock, in the session and after a restart.
#[test]
fn a_lock_heard_before_a_restart_keeps_a_later_hold() {
    use dash_spv::EventHandler;
    let (_dir, engine, session, id, (a, d), paid, (p, _c, _c_change)) =
        payment_and_child_after_a_restart();
    let x = foreign_winner(&engine, &session, id, &paid, &[d]);
    (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid: x.txid(),
            inputs: vec![d],
            ..Default::default()
        },
        validated: true,
    });
    reconciled(&engine, &session, id);
    let session = reopen(&engine, session);
    let w = swept_by_an_unknown_winner(&engine, &session, id, &paid, a, &p);
    let held_then = session.hub.dropped_holds(id).contains(&d);
    let fund = (session.hub.history.get(&id, &paid.txid()))
        .and_then(|e| e.context.block_info().map(|b| (b.height(), b.block_hash())))
        .expect("D's funding is mined");
    let block = super::block_with(vec![w.clone()]).block_hash();
    let chain = [fund, (TIP + 1, block)];
    header_chain(&session, &chain);
    mined(&engine, &session, id, TIP + 1, vec![w]);
    chain_lock(&engine, &session, id, TIP + 1, block);
    reconciled(&engine, &session, id);
    let in_session = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
        held(&engine, &session, id).contains(&d),
    );
    let session = reopen(&engine, session);
    reload_with_headers(&engine, &session, id, &chain);
    reconciled(&engine, &session, id);
    let restarted = (
        session.hub.dropped_holds(id).contains(&d),
        spendable(&engine, &session, id, d),
        held(&engine, &session, id).contains(&d),
    );
    assert!(held_then, "the drop holds D");
    assert!(
        !in_session.1 && !in_session.2 && !restarted.1 && !restarted.2,
        "in_session(held_by_drop, offered, credited)={in_session:?} restarted={restarted:?}"
    );
}

#[test]
fn opening_a_wallet_without_sent_marks_reads_stored_records_once() {
    let (_dir, engine, session, _default_id) = engine_wallet();
    // Fresh random wallet so its WalletId cannot collide with parallel tests.
    let id = engine
        .block_on(session.create_wallet(12))
        .unwrap()
        .wallet_id;
    engine
        .block_on(session.mark_coinjoin_handoffs_tracked(id))
        .unwrap();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(9, &[to], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    assert!(sent_marks(&session, id).is_empty());

    engine.block_on(session.store_scanned_block(id));
    engine.block_on(session.unload_wallet(id)).unwrap();
    crate::history_ops::RECORD_READ_PASSES
        .lock()
        .unwrap()
        .insert(id, 0);
    engine.block_on(session.load_wallet(id)).unwrap();
    let passes = crate::history_ops::RECORD_READ_PASSES
        .lock()
        .unwrap()
        .get(&id)
        .copied()
        .unwrap_or(0);
    assert_eq!(
        passes, 1,
        "wallet with no sent marks should read stored records once on load"
    );

    // A wallet with a sent mark still restores its spend claims on load.
    let coin = OutPoint::new(paid.txid(), 0);
    let payment = send(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![coin]),
        COIN / 2,
        true,
    );
    assert!(!sent_marks(&session, id).is_empty());
    engine.block_on(session.store_scanned_block(id));
    engine.block_on(session.unload_wallet(id)).unwrap();
    engine.block_on(session.load_wallet(id)).unwrap();
    assert!(
        !spendable(&engine, &session, id, coin),
        "spent coin must remain claimed after reload when sent mark exists ({})",
        payment.txid()
    );
}
