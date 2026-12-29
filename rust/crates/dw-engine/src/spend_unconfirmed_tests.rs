//! Spending unconfirmed funds (owner ruling 2026-12-12, QT-065), as Dash
//! Core does: an ordinary payment's automatic selection spends confirmed,
//! InstantSend-locked and trusted coins first, then the wallet's own
//! unconfirmed coins (an asset unlock paying a move its journal records,
//! change of its own unconfirmed payments built on such coins). A coin
//! someone else sent, neither locked nor confirmed, is never selected
//! automatically; coin control may pick it. The "Spend unconfirmed funds"
//! setting off spends only confirmed or InstantSend-locked coins
//! automatically. Every hold stays, and a payment
//! whose unconfirmed ancestors exceed the mempool's chain limits is refused
//! before it is signed. Driven through the production wallet manager, store
//! and draft.

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::blockdata::transaction::special_transaction::asset_unlock::qualified_asset_unlock::AssetUnlockPayload;
use dashcore::blockdata::transaction::special_transaction::asset_unlock::request_info::AssetUnlockRequestInfo;
use dashcore::blockdata::transaction::special_transaction::asset_unlock::unqualified_asset_unlock::AssetUnlockBasePayload;
use dashcore::bls_sig_utils::BLSSignature;
use dashcore::{Address, OutPoint, QuorumHash, Transaction, TxOut, Txid};
use dw_vault::{Credential, GrantPurpose};

use super::own_spend_disk_tests::{
    Accept, COIN, FUNDED_AT, abandon, fresh_address, funding, prepare, wait_stored,
};
use super::{
    BIRTH, balances, engine_wallet, instant_lock, mempool, mined, reopen, rows, wait_stored_locked,
};
use crate::history::TxStatusKind;
use crate::send::{CoinSource, FeeMode, SendFailure};
use crate::session::NetworkSession;
use crate::{Engine, EngineError, WalletId};

/// What the unshield brings to the Dash wallet.
const UNLOCKED: u64 = 28_196_545;
/// The request height Platform signed the unlock at.
const REQUESTED: u32 = BIRTH + 5;
/// The owner's payment.
const PAY: u64 = 2_000_000;

/// A version 1 asset unlock of `value` to `to`: no inputs, so no
/// InstantSend lock settles it here and it reads unconfirmed until mined.
fn unlock(to: &Address, value: u64, index: u64) -> Transaction {
    Transaction {
        version: 3,
        lock_time: 0,
        input: Vec::new(),
        output: vec![TxOut {
            value,
            script_pubkey: to.script_pubkey(),
        }],
        special_transaction_payload: Some(TransactionPayload::AssetUnlockPayloadType(
            AssetUnlockPayload {
                base: AssetUnlockBasePayload {
                    version: 1,
                    index,
                    fee: 190,
                },
                request_info: AssetUnlockRequestInfo {
                    request_height: REQUESTED,
                    quorum_hash: QuorumHash::all_zeros(),
                },
                quorum_sig: BLSSignature::from([0; 96]),
            },
        )),
    }
}

/// The wallet's own Shielded withdrawal of `value` (and the unlock's Core
/// fee) to `to`, as the engine keeps it: what makes an unlock paying it the
/// wallet's own.
fn own_withdrawal(session: &NetworkSession, id: WalletId, n: u8, to: &Address, value: u64) {
    super::asset_unlock_status_tests::kept_withdrawal(
        session,
        id,
        n,
        to,
        value + 190,
        platform_wallet::wallet::shielded::ShieldedActivityStatus::Confirmed,
    );
}

/// A wallet past its birth whose only coin is an unlock of [`UNLOCKED`]
/// still in the mempool, which its own journal names (`own`) or not (one a
/// peer may have forged); returns the unlock.
fn wallet_with_unlock(
    own: bool,
) -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
) {
    let (dir, engine, session, id) = engine_wallet();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let to = fresh_address(&engine, &session, id);
    if own {
        own_withdrawal(&session, id, 1, &to, UNLOCKED);
    }
    let tx = unlock(&to, UNLOCKED, 42);
    mempool(&engine, &session, id, &tx);
    let b = balances(&session, id);
    assert_eq!((b.confirmed, b.unconfirmed), (0, UNLOCKED), "{b:?}");
    (dir, engine, session, id, tx)
}

/// [`wallet_with_unlock`] of the wallet's own unshield.
fn wallet_with_pending_unshield() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
) {
    wallet_with_unlock(true)
}

fn max(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId) -> u64 {
    engine
        .block_on(session.max_spendable(id, CoinSource::Any, FeeMode::PerKb(1000)))
        .unwrap()
}

fn set_spend_unconfirmed(engine: &Engine, session: &Arc<NetworkSession>, on: bool) {
    engine
        .block_on(session.set_spend_unconfirmed_change(on))
        .unwrap();
}

/// The inputs of a payment of `amount` prepared automatically, or the
/// refusal.
fn auto_inputs(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    amount: u64,
) -> Result<BTreeSet<OutPoint>, EngineError> {
    let (_draft, prepared) = prepare(
        engine,
        session,
        id,
        CoinSource::Any,
        amount,
        false,
        &Arc::new(Accept::default()),
    );
    prepared.map(|p| (p.summary().inputs.iter()).map(|i| i.outpoint).collect())
}

/// Prepares and broadcasts a payment of `amount` from `source`, then
/// relays it back as dash-spv would; returns it.
fn send_relayed(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    source: CoinSource,
    amount: u64,
) -> Transaction {
    let tx = super::own_spend_disk_tests::send(engine, session, id, source, amount, false);
    mempool(engine, session, id, &tx);
    wait_stored(session, id, &[tx.txid()]);
    tx
}

fn status(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    txid: Txid,
) -> TxStatusKind {
    let txid = txid.to_string();
    rows(engine, session, id)
        .into_iter()
        .find(|r| r.0 == txid)
        .map(|r| r.1)
        .expect("a history row")
}

fn is_balance_refusal(r: &Result<BTreeSet<OutPoint>, EngineError>) -> bool {
    matches!(
        r,
        Err(EngineError::Send(
            SendFailure::AmountExceedsBalance { .. }
                | SendFailure::AmountWithFeeExceedsBalance { .. }
        ))
    )
}

/// The owner's case: the wallet's only Dash is an unshield the network has
/// not mined yet. "Max" and the From balance count it, and a payment from
/// it builds, signs and is counted once.
#[test]
fn a_wallet_whose_only_coin_is_an_unconfirmed_unshield_can_send() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let coin = OutPoint::new(unshield.txid(), 0);
    assert_eq!(
        max(&engine, &session, id),
        UNLOCKED,
        "Max counts the unshield"
    );
    let inputs = auto_inputs(&engine, &session, id, PAY);
    assert_eq!(
        inputs.as_ref().ok(),
        Some(&BTreeSet::from([coin])),
        "{inputs:?}"
    );

    let sent = send_relayed(&engine, &session, id, CoinSource::Any, PAY);
    let fee = UNLOCKED - sent.output.iter().map(|o| o.value).sum::<u64>();
    let b = balances(&session, id);
    assert_eq!(b.total, UNLOCKED - PAY - fee, "counted once: {b:?}");
    assert_eq!(
        status(&engine, &session, id, sent.txid()),
        TxStatusKind::Unconfirmed
    );

    // The parent mines, then the child: both confirm, nothing counts twice.
    mined(&engine, &session, id, REQUESTED + 1, vec![unshield]);
    mined(&engine, &session, id, REQUESTED + 2, vec![sent.clone()]);
    let b = balances(&session, id);
    assert_eq!((b.total, b.unconfirmed), (UNLOCKED - PAY - fee, 0), "{b:?}");
    assert_ne!(
        status(&engine, &session, id, sent.txid()),
        TxStatusKind::Unconfirmed
    );
}

/// "Spend unconfirmed funds" off: automatic selection spends confirmed or
/// InstantSend-locked coins only (today's behaviour with the setting off),
/// and coin control may still pick the coin by hand, as it always could.
#[test]
fn with_the_setting_off_an_unconfirmed_unshield_waits_for_its_block() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    set_spend_unconfirmed(&engine, &session, false);
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    let coin = OutPoint::new(unshield.txid(), 0);
    assert!(super::own_spend_disk_tests::spendable_for(
        &engine, &session, id, coin, PAY
    ));

    set_spend_unconfirmed(&engine, &session, true);
    assert_eq!(max(&engine, &session, id), UNLOCKED);
}

/// Trusted coins go first, then the wallet's own unconfirmed coins. A coin
/// someone else sent that is neither locked nor confirmed stays out of
/// automatic selection and Max, as in Dash Core (`AvailableCoins`
/// `only_safe`); coin control may still pick it (Core's `include_unsafe`),
/// and the payment then says it waits for that coin.
#[test]
fn automatic_selection_takes_trusted_then_own_and_leaves_received_to_coin_control() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let trusted = funding(11, &[fresh_address(&engine, &session, id)], COIN / 10);
    mempool(&engine, &session, id, &trusted);
    instant_lock(&engine, &session, id, &trusted);
    let received = funding(12, &[fresh_address(&engine, &session, id)], 10 * COIN);
    mempool(&engine, &session, id, &received);
    let (t, u, r) = (
        OutPoint::new(trusted.txid(), 0),
        OutPoint::new(unshield.txid(), 0),
        OutPoint::new(received.txid(), 0),
    );
    assert_eq!(max(&engine, &session, id), COIN / 10 + UNLOCKED);

    let small = auto_inputs(&engine, &session, id, PAY).unwrap();
    assert_eq!(small, BTreeSet::from([t]), "trusted alone covers it");
    let mid = auto_inputs(&engine, &session, id, COIN / 10 + PAY).unwrap();
    assert!(
        mid.contains(&u) && !mid.contains(&r),
        "then the unshield, never the payment received: {mid:?}"
    );
    let refused = auto_inputs(&engine, &session, id, 2 * COIN);
    assert!(is_balance_refusal(&refused), "{refused:?}");

    let waits = |source: CoinSource| {
        let (_draft, p) = prepare(
            &engine,
            &session,
            id,
            source,
            PAY,
            false,
            &Arc::new(Accept::default()),
        );
        p.unwrap().summary().waits_for_incoming
    };
    assert!(waits(CoinSource::Outpoints(vec![r])), "picked by hand");
    assert!(!waits(CoinSource::Outpoints(vec![u])), "the wallet's own");
    assert!(!waits(CoinSource::Any));

    set_spend_unconfirmed(&engine, &session, false);
    assert_eq!(max(&engine, &session, id), COIN / 10);
    let refused = auto_inputs(&engine, &session, id, COIN / 10 + PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    assert!(super::own_spend_disk_tests::spendable_for(
        &engine, &session, id, r, PAY
    ));
}

/// A gift card paid with the Shielded balance: the unshield brings the
/// payment and 200,000 duffs for its fee, and all of it goes to the seller or
/// the fee. A small trusted coin of an earlier purchase is offered first and
/// still not spent with it.
#[test]
fn a_payment_from_its_unshield_leaves_no_small_coin_and_spends_no_old_one() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let old = funding(11, &[fresh_address(&engine, &session, id)], 1_774);
    mempool(&engine, &session, id, &old);
    instant_lock(&engine, &session, id, &old);
    let amount = UNLOCKED - 200_000;
    let (draft, plain) = prepare(
        &engine,
        &session,
        id,
        CoinSource::Any,
        amount,
        false,
        &Arc::new(Accept::default()),
    );
    let plain = plain.unwrap();
    assert_eq!(plain.summary().outputs.len(), 2, "change of 177,400 duffs");
    engine.block_on(draft.abandon(plain)).unwrap();

    draft.small_change_to_fee();
    let grant = session
        .vault()
        .authorize(
            GrantPurpose::Spend {
                max_duffs: UNLOCKED,
            },
            Some(&id.0),
            Credential::None,
        )
        .unwrap();
    let paid = engine.block_on(draft.prepare(grant.id)).unwrap();
    let summary = paid.summary();
    let spent: Vec<OutPoint> = summary.inputs.iter().map(|i| i.outpoint).collect();
    assert_eq!(spent, vec![OutPoint::new(unshield.txid(), 0)]);
    assert_eq!(summary.outputs.len(), 1, "{summary:?}");
    assert_eq!((summary.total_sent, summary.fee), (amount, 200_000));
}

/// An asset unlock the wallet's journal names no move for (a peer can relay
/// a forged one: dash-spv checks no quorum signature) is a received coin of
/// either version: shown as pending, offered to coin control only.
#[test]
fn an_unlock_no_own_move_names_is_not_the_wallets_own() {
    let (_dir, engine, session, id, unlock_tx) = wallet_with_unlock(false);
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    assert_eq!(
        balances(&session, id).unconfirmed,
        UNLOCKED,
        "shown as pending"
    );
    let coin = OutPoint::new(unlock_tx.txid(), 0);
    assert!(super::own_spend_disk_tests::spendable_for(
        &engine, &session, id, coin, PAY
    ));

    let mut stable = unlock(&fresh_address(&engine, &session, id), UNLOCKED, 43);
    if let Some(TransactionPayload::AssetUnlockPayloadType(p)) =
        &mut stable.special_transaction_payload
    {
        p.base.version = AssetUnlockPayload::STABLE_TXID_VERSION;
    }
    mempool(&engine, &session, id, &stable);
    assert_eq!(max(&engine, &session, id), 0, "version 2 alike");

    // Its own move recorded, the same unlock is the wallet's own.
    let to = Address::from_script(
        &unlock_tx.output[0].script_pubkey,
        dashcore::Network::Regtest,
    )
    .unwrap();
    own_withdrawal(&session, id, 1, &to, UNLOCKED);
    assert_eq!(max(&engine, &session, id), UNLOCKED);
}

/// A payment from the wallet's own unshield, spent before the unshield
/// mines: its change is the wallet's own too (its parent is), so the next
/// payment takes it automatically. The same payment from an unlock no own
/// move names leaves change built on a coin someone else may have sent:
/// coin control's alone.
#[test]
fn change_of_a_payment_from_an_unconfirmed_unlock_follows_the_unlock() {
    for own in [true, false] {
        let (_dir, engine, session, id, unlock_tx) = wallet_with_unlock(own);
        let coin = OutPoint::new(unlock_tx.txid(), 0);
        let sent = send_relayed(
            &engine,
            &session,
            id,
            CoinSource::Outpoints(vec![coin]),
            PAY,
        );
        let scripts = super::own_spend_disk_tests::own_scripts(&engine, &session, id);
        let change = super::own_spend_disk_tests::change_of(&sent, &scripts);
        if own {
            assert!(max(&engine, &session, id) > 0, "the change is offered");
            let next = auto_inputs(&engine, &session, id, PAY).unwrap();
            assert_eq!(next, BTreeSet::from([change]));
        } else {
            assert_eq!(max(&engine, &session, id), 0);
            let refused = auto_inputs(&engine, &session, id, PAY);
            assert!(is_balance_refusal(&refused), "{refused:?}");
        }
    }
}

/// A gift card's invoice is paid only when InstantSend locks the payment
/// inside its window: a coin picked by hand that waits for an incoming
/// payment is refused with the reason.
#[test]
fn a_gift_card_payment_refuses_a_coin_waiting_for_an_incoming_payment() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let received = funding(12, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &received);
    let draft = session.new_tx_draft(id).unwrap();
    draft
        .set_recipients(vec![crate::send::Recipient {
            address: super::own_spend_disk_tests::FOREIGN.into(),
            amount: COIN / 2,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
    draft
        .set_source(CoinSource::Outpoints(vec![OutPoint::new(
            received.txid(),
            0,
        )]))
        .unwrap();
    let grant = session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::Spend { max_duffs: COIN },
            Some(&id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    let invoice = (
        super::own_spend_disk_tests::FOREIGN.to_string(),
        COIN / 2,
        tokio::time::Instant::now() + std::time::Duration::from_secs(600),
    );
    let refused = engine.block_on(draft.prepare_checked(grant, Some(invoice)));
    assert!(
        matches!(&refused, Err(EngineError::InvalidArgument(m)) if m == crate::send::WAITS_FOR_INCOMING),
        "{:?}",
        refused.err()
    );
}

/// A swap deposit must arrive within the provider's window: a coin picked
/// by hand that waits for an incoming payment is refused with the reason.
#[test]
fn a_swap_deposit_refuses_a_coin_waiting_for_an_incoming_payment() {
    let (_dir, engine, session, id) = engine_wallet();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let received = funding(12, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &received);
    let draft = session.new_tx_draft(id).unwrap();
    draft
        .set_recipients(vec![crate::send::Recipient {
            address: super::own_spend_disk_tests::FOREIGN.into(),
            amount: COIN / 2,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
    draft
        .set_source(CoinSource::Outpoints(vec![OutPoint::new(
            received.txid(),
            0,
        )]))
        .unwrap();
    draft
        .set_swap_memo(Some(b"=:ETH.ETH:0x0".to_vec()))
        .unwrap();
    let refused = engine.block_on(draft.estimate());
    assert!(
        matches!(&refused, Err(EngineError::InvalidArgument(m)) if m == crate::send::WAITS_FOR_INCOMING),
        "{refused:?}"
    );
}

/// A held coin stays held: a user lock and a pending payment's reservation
/// keep the unconfirmed unshield out of automatic selection and Max.
#[test]
fn a_locked_or_reserved_unconfirmed_coin_is_not_spent() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let coin = OutPoint::new(unshield.txid(), 0);
    engine
        .block_on(session.lock_outpoints(id, vec![coin]))
        .unwrap();
    assert_eq!(max(&engine, &session, id), 0, "user-locked");
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    engine
        .block_on(session.unlock_outpoints(id, vec![coin]))
        .unwrap();

    let (_held_draft, held) = prepare(
        &engine,
        &session,
        id,
        CoinSource::Any,
        PAY,
        false,
        &Arc::new(Accept::default()),
    );
    let held = held.unwrap();
    assert_eq!(
        max(&engine, &session, id),
        0,
        "reserved by a prepared payment"
    );
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    drop(held);
}

/// The parent never mines: once its expiry window passes, a version 1
/// unlock can be abandoned, and its abandon takes the payment built on it
/// along. The payment's other coin comes back (after its rescan), the
/// history says Abandoned, and no balance counts the unlock or the
/// payment's change.
#[test]
fn a_payment_on_an_expired_unshield_is_abandoned_with_it_and_frees_its_other_coin() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let trusted = funding(11, &[fresh_address(&engine, &session, id)], COIN / 10);
    mempool(&engine, &session, id, &trusted);
    instant_lock(&engine, &session, id, &trusted);
    let other = OutPoint::new(trusted.txid(), 0);
    let child = send_relayed(&engine, &session, id, CoinSource::Any, UNLOCKED + PAY);
    let spent: BTreeSet<OutPoint> = child.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(
        spent,
        BTreeSet::from([other, OutPoint::new(unshield.txid(), 0)])
    );

    mined(
        &engine,
        &session,
        id,
        REQUESTED + 48,
        vec![super::own_spend_disk_tests::foreign()],
    );
    abandon(&engine, &session, id, unshield.txid());
    assert_eq!(
        status(&engine, &session, id, child.txid()),
        TxStatusKind::Abandoned
    );
    let b = balances(&session, id);
    assert_eq!(b.unconfirmed, 0, "neither the unlock nor the change: {b:?}");
    let held: BTreeSet<OutPoint> = super::own_spend_disk_tests::coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        held.contains(&other) || session.hub.rescan_held(&id).contains(&other),
        "the payment's other coin is back or waiting for its rescan: {held:?}"
    );
    assert!(!held.contains(&OutPoint::new(unshield.txid(), 0)));
}

/// A restart between the payment and its parent's block: the payment stays
/// pending and the unshield stays spent (never offered twice). The change
/// is withheld after the restart (#818's insurance: no evidence holds the
/// unshield spent until a block or a lock does), shown as pending, and
/// offered once the parent and the payment mine.
#[test]
fn a_restart_before_the_unshield_mines_keeps_the_payment_and_its_coin_spent() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let sent = send_relayed(&engine, &session, id, CoinSource::Any, PAY);
    let change = max(&engine, &session, id);
    assert!(
        change > 0 && change < UNLOCKED - PAY,
        "the change: {change}"
    );
    let session = reopen(&engine, session);
    assert_eq!(
        status(&engine, &session, id, sent.txid()),
        TxStatusKind::Unconfirmed
    );
    let b = balances(&session, id);
    assert_eq!(
        (b.total, b.withheld),
        (0, change),
        "withheld, shown as pending: {b:?}"
    );
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(
        is_balance_refusal(&refused),
        "the unshield is not offered again: {refused:?}"
    );

    mined(&engine, &session, id, REQUESTED + 1, vec![unshield, sent]);
    assert_eq!(max(&engine, &session, id), change);
    assert_eq!(balances(&session, id).total, change);
}

/// A rescan from the birth between the payment and its parent's block: the
/// scan finds the blocks again and peers relay both transactions again;
/// the payment stays pending, the unshield is never offered twice and
/// nothing counts twice. Then both mine.
#[test]
fn a_rescan_before_the_unshield_mines_keeps_the_payment_and_its_coin_spent() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let sent = send_relayed(&engine, &session, id, CoinSource::Any, PAY);
    let change = max(&engine, &session, id);
    let s = Arc::clone(&session);
    engine
        .block_on(
            session.on_runtime(async move { s.start_rescan(vec![id], BIRTH, |_| BIRTH).await }),
        )
        .unwrap();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    super::relay(&engine, &session, id, &unshield);
    super::relay(&engine, &session, id, &sent);
    let b = balances(&session, id);
    assert!(b.total <= change, "never more than the change: {b:?}");
    assert_eq!(
        status(&engine, &session, id, sent.txid()),
        TxStatusKind::Unconfirmed
    );
    let refused = auto_inputs(&engine, &session, id, UNLOCKED - PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");

    mined(&engine, &session, id, REQUESTED + 1, vec![unshield, sent]);
    assert_eq!(balances(&session, id).total, change);
    assert_eq!(max(&engine, &session, id), change);
}

/// Past its expiry window no block can mine a version 1 unlock: its coin
/// is no longer offered (it could only fund a payment that never
/// confirms), and Abandon is offered for it. A version 2 unlock keeps its
/// txid when Platform signs it again, so its coin stays offered.
#[test]
fn an_unshield_past_its_expiry_window_is_no_longer_offered() {
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    mined(
        &engine,
        &session,
        id,
        REQUESTED + 47,
        vec![super::own_spend_disk_tests::foreign()],
    );
    assert_eq!(
        max(&engine, &session, id),
        UNLOCKED,
        "the last block that may mine it"
    );
    mined(
        &engine,
        &session,
        id,
        REQUESTED + 48,
        vec![super::own_spend_disk_tests::foreign()],
    );
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    assert!(
        engine
            .block_on(session.tx_detail_extras(id, unshield.txid()))
            .unwrap()
            .can_abandon
    );

    let to = fresh_address(&engine, &session, id);
    own_withdrawal(&session, id, 2, &to, UNLOCKED);
    let mut stable = unlock(&to, UNLOCKED, 43);
    if let Some(TransactionPayload::AssetUnlockPayloadType(p)) =
        &mut stable.special_transaction_payload
    {
        p.base.version = AssetUnlockPayload::STABLE_TXID_VERSION;
    }
    mempool(&engine, &session, id, &stable);
    assert_eq!(
        max(&engine, &session, id),
        UNLOCKED,
        "a version 2 unlock still may mine"
    );
}

/// A payment received from someone else, spent before it mined, whose
/// sender's rival spend of the same coin mines instead and pays the wallet
/// too, so the wallet sees it: the received payment and the wallet's
/// payment built on it can never confirm, and both rows go, as every spend
/// a mined rival beats does (`a_conflicting_spend_seen_mid_sync_is_dropped_
/// when_its_rival_is_mined`). The other coin the wallet's payment spent is
/// back and offered, and the balance counts exactly the rival's payment and
/// that coin.
#[test]
fn a_payment_on_a_received_coin_its_sender_replaced_frees_its_other_coin() {
    let (_dir, engine, session, id, trusted, received, child) = received_then_spent();
    let other = OutPoint::new(trusted.txid(), 0);

    // The sender spends the same coin again, paying the wallet half.
    let rival = funding(12, &[fresh_address(&engine, &session, id)], COIN / 2);
    assert_ne!(rival.txid(), received.txid());
    mined(&engine, &session, id, FUNDED_AT + 1, vec![rival.clone()]);

    let ids: Vec<String> = rows(&engine, &session, id)
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert!(!ids.contains(&child.txid().to_string()), "{ids:?}");
    assert!(!ids.contains(&received.txid().to_string()), "{ids:?}");
    let held: BTreeSet<OutPoint> = super::own_spend_disk_tests::coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert_eq!(
        held,
        BTreeSet::from([other, OutPoint::new(rival.txid(), 0)])
    );
    assert_eq!(balances(&session, id).total, COIN / 10 + COIN / 2);
    assert_eq!(max(&engine, &session, id), COIN / 10 + COIN / 2);
}

/// The same, but the sender's rival pays only the sender: the wallet never
/// sees it (its filters match the wallet's scripts only), so the received
/// payment and the payment built on it stay pending, and the other coin the
/// payment spent stays spent, until the user abandons the payment. Then the
/// coin comes back (after its rescan) and the payment's change goes.
#[test]
fn a_payment_on_a_received_coin_replaced_out_of_sight_waits_for_an_abandon() {
    let (_dir, engine, session, id, trusted, received, child) = received_then_spent();
    let other = OutPoint::new(trusted.txid(), 0);
    // The sender's rival pays only the sender: its block matches none of
    // the wallet's filters, so the wallet is never handed it. Blocks go by.
    for h in 1..=6u8 {
        let unrelated = Transaction {
            output: vec![TxOut {
                value: COIN,
                script_pubkey: super::elsewhere(),
            }],
            ..funding(100 + h, &[], 0)
        };
        mined(
            &engine,
            &session,
            id,
            FUNDED_AT + u32::from(h),
            vec![unrelated],
        );
    }
    for tx in [&received, &child] {
        assert_eq!(
            status(&engine, &session, id, tx.txid()),
            TxStatusKind::Unconfirmed
        );
    }
    // Its change rests on a coin someone else sent: like that coin, it is
    // not offered automatically (Dash Core's `CachedTxIsTrusted`).
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");

    abandon(&engine, &session, id, child.txid());
    assert_eq!(
        status(&engine, &session, id, child.txid()),
        TxStatusKind::Abandoned
    );
    let held: BTreeSet<OutPoint> = super::own_spend_disk_tests::coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        held.contains(&other) || session.hub.rescan_held(&id).contains(&other),
        "the payment's other coin is back or waiting for its rescan: {held:?}"
    );
    assert!(
        !held.iter().any(|o| o.txid == child.txid()),
        "its change is gone"
    );
}

/// A wallet with a trusted coin of 0.1 DASH and an unconfirmed payment of 1
/// DASH received from someone else, then its own payment of 1.02 DASH
/// spending both; returns them.
#[allow(clippy::type_complexity)]
fn received_then_spent() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    Transaction,
    Transaction,
) {
    let (dir, engine, session, id) = engine_wallet();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let trusted = funding(11, &[fresh_address(&engine, &session, id)], COIN / 10);
    mempool(&engine, &session, id, &trusted);
    instant_lock(&engine, &session, id, &trusted);
    let received = funding(12, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &received);
    // Picked by hand: automatic selection never takes the received coin.
    let picked = vec![
        OutPoint::new(trusted.txid(), 0),
        OutPoint::new(received.txid(), 0),
    ];
    let child = send_relayed(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(picked.clone()),
        COIN + PAY,
    );
    let spent: BTreeSet<OutPoint> = child.input.iter().map(|i| i.previous_output).collect();
    assert_eq!(spent, picked.into_iter().collect());
    (dir, engine, session, id, trusted, received, child)
}

/// The wallet's own payments, each spending the last one's change while
/// the unshield they all descend from waits for its block: 24 of them make
/// 25 unmined transactions, the mempool's limit. The next payment would
/// make a 26th: automatic selection, Max and coin control all refuse it
/// before it is signed. Once the unshield mines, it builds.
#[test]
fn a_payment_past_the_mempool_chain_limit_is_refused_until_a_block() {
    const SMALL: u64 = 100_000;
    let (_dir, engine, session, id, unshield) = wallet_with_pending_unshield();
    let own = super::own_spend_disk_tests::own_scripts(&engine, &session, id);
    let mut last = unshield.clone();
    for _ in 0..crate::send::chain::ANCESTOR_LIMIT - 1 {
        last = send_relayed(&engine, &session, id, CoinSource::Any, SMALL);
    }
    let change = super::own_spend_disk_tests::change_of(&last, &own);

    assert_eq!(max(&engine, &session, id), 0, "Max leaves the change out");
    let refused = auto_inputs(&engine, &session, id, SMALL);
    assert!(
        matches!(
            refused,
            Err(EngineError::Send(SendFailure::TooLongMempoolChain))
        ),
        "{refused:?}"
    );
    let (_draft, chosen) = prepare(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![change]),
        SMALL,
        false,
        &Arc::new(Accept::default()),
    );
    assert!(
        matches!(
            chosen.as_ref().err(),
            Some(EngineError::Send(SendFailure::TooLongMempoolChain))
        ),
        "coin control: {:?}",
        chosen.err()
    );

    mined(&engine, &session, id, REQUESTED + 1, vec![unshield]);
    assert!(max(&engine, &session, id) > 0);
    let inputs = auto_inputs(&engine, &session, id, SMALL).unwrap();
    assert_eq!(inputs, BTreeSet::from([change]));
}

/// [`unlock`] of version 2: a block may mine it whatever the height.
fn stable_unlock(to: &Address, value: u64, index: u64) -> Transaction {
    let mut tx = unlock(to, value, index);
    if let Some(TransactionPayload::AssetUnlockPayloadType(p)) = &mut tx.special_transaction_payload
    {
        p.base.version = AssetUnlockPayload::STABLE_TXID_VERSION;
    }
    tx
}

/// Review F2 SF1: key-wallet trusts an unmined output paying one of the
/// wallet's change addresses when every input of its transaction is the
/// wallet's and final, which an asset unlock (no inputs) satisfies
/// vacuously, and dash-spv relays one without checking its quorum
/// signature. Such a coin is pending, not confirmed, in no automatic round
/// and not in Max: no move of the wallet's journal names it.
#[test]
fn a_forged_unlock_paying_a_change_address_is_neither_confirmed_nor_offered() {
    let (_dir, engine, session, id) = engine_wallet();
    let funded = funding(11, &[fresh_address(&engine, &session, id)], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded]);
    let sent = send_relayed(&engine, &session, id, CoinSource::Any, PAY);
    mined(&engine, &session, id, FUNDED_AT + 1, vec![sent.clone()]);
    let own = super::own_spend_disk_tests::own_scripts(&engine, &session, id);
    let change = super::own_spend_disk_tests::change_of(&sent, &own);
    let to = Address::from_script(
        &sent.output[change.vout as usize].script_pubkey,
        dashcore::Network::Regtest,
    )
    .unwrap();
    let before = balances(&session, id);
    let spendable = max(&engine, &session, id);
    assert!(spendable > 0);

    let forged = stable_unlock(&to, UNLOCKED, 77);
    mempool(&engine, &session, id, &forged);
    let coin = OutPoint::new(forged.txid(), 0);
    assert!(
        super::own_spend_disk_tests::utxo(&engine, &session, id, coin).is_trusted,
        "key-wallet trusts it"
    );
    let b = balances(&session, id);
    assert_eq!(
        (b.confirmed, b.unconfirmed),
        (before.confirmed, before.unconfirmed + UNLOCKED),
        "pending, not confirmed: {b:?}"
    );
    assert_eq!(max(&engine, &session, id), spendable, "not in Max");
    let refused = auto_inputs(&engine, &session, id, spendable + PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
    assert!(super::own_spend_disk_tests::spendable_for(
        &engine, &session, id, coin, PAY
    ));
}

/// The same forged unlock, spent by hand in coin control: key-wallet trusts
/// the payment's change because it trusts its parent. That change is
/// pending too and in no automatic round: its trust rests on the unlock.
/// Once the unlock is mined (were it real), what it pays counts as
/// confirmed at once: the correction does not outlive it.
#[test]
fn what_a_forged_change_address_unlock_pays_for_stays_pending_until_it_settles() {
    let (_dir, engine, session, id) = engine_wallet();
    let funded = funding(11, &[fresh_address(&engine, &session, id)], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded]);
    let sent = send_relayed(&engine, &session, id, CoinSource::Any, PAY);
    mined(&engine, &session, id, FUNDED_AT + 1, vec![sent.clone()]);
    let own = super::own_spend_disk_tests::own_scripts(&engine, &session, id);
    let to = Address::from_script(
        &sent.output[super::own_spend_disk_tests::change_of(&sent, &own).vout as usize]
            .script_pubkey,
        dashcore::Network::Regtest,
    )
    .unwrap();
    let before = balances(&session, id);
    let spendable = max(&engine, &session, id);

    let forged = stable_unlock(&to, UNLOCKED, 77);
    mempool(&engine, &session, id, &forged);
    let paid = send_relayed(
        &engine,
        &session,
        id,
        CoinSource::Outpoints(vec![OutPoint::new(forged.txid(), 0)]),
        PAY,
    );
    let change = super::own_spend_disk_tests::change_of(&paid, &own);
    assert!(
        super::own_spend_disk_tests::utxo(&engine, &session, id, change).is_trusted,
        "key-wallet trusts the change"
    );
    let b = balances(&session, id);
    assert_eq!(b.confirmed, before.confirmed, "nothing confirmed: {b:?}");
    assert_eq!(max(&engine, &session, id), spendable, "not in Max");
    let refused = auto_inputs(&engine, &session, id, spendable + PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");

    mined(
        &engine,
        &session,
        id,
        FUNDED_AT + 2,
        vec![forged, paid.clone()],
    );
    let b = balances(&session, id);
    let change_value = paid.output[change.vout as usize].value;
    assert_eq!(
        (b.confirmed, b.unconfirmed),
        (before.confirmed + change_value, before.unconfirmed),
        "mined, it is confirmed: {b:?}"
    );
}

/// Review F2 PE1: a peer that knows one of the wallet's coins may relay a
/// spend of it whose script no node accepts (key-wallet verifies only a
/// push-only scriptSig). This app never sent it: what it pays the wallet
/// is not the wallet's own, so no payment spends it before a lock or a
/// block. A payment of the wallet's sent by another install of the same
/// seed reads the same way.
#[test]
fn a_spend_of_the_wallets_coin_this_app_never_sent_is_not_its_own() {
    use dashcore::blockdata::script::Builder;
    use dashcore::opcodes::all::OP_DUP;
    let (_dir, engine, session, id) = engine_wallet();
    let funded = funding(11, &[fresh_address(&engine, &session, id)], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    let forged = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(funded.txid(), 0),
            script_sig: Builder::new().push_opcode(OP_DUP).into_script(),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN - 10_000,
            script_pubkey: fresh_address(&engine, &session, id).script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    mempool(&engine, &session, id, &forged);
    let coin = OutPoint::new(forged.txid(), 0);
    let held: BTreeSet<OutPoint> = super::own_spend_disk_tests::coins(&engine, &session, id)
        .into_iter()
        .map(|c| c.0)
        .collect();
    assert!(
        held.contains(&coin),
        "the wallet holds its output: {held:?}"
    );
    assert_eq!(max(&engine, &session, id), 0);
    let refused = auto_inputs(&engine, &session, id, PAY);
    assert!(is_balance_refusal(&refused), "{refused:?}");
}

/// Review F2 PR1: a BIP70 payment request has to be InstantSend-locked
/// inside the merchant's window, as a gift card or a swap deposit: its
/// draft refuses a coin picked by hand that waits for an incoming payment,
/// and takes any other.
#[test]
fn a_payment_request_refuses_a_coin_waiting_for_an_incoming_payment() {
    let (_dir, engine, session, id) = engine_wallet();
    let funded = funding(11, &[fresh_address(&engine, &session, id)], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    let received = funding(12, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &received);
    let draft_from = |coin: OutPoint| {
        let draft = session.new_tx_draft(id).unwrap();
        draft.require_instant_send();
        draft
            .set_recipients(vec![crate::send::Recipient {
                address: super::own_spend_disk_tests::FOREIGN.into(),
                amount: COIN / 2,
                subtract_fee_from_amount: false,
                label: None,
                message: None,
            }])
            .unwrap();
        draft.set_source(CoinSource::Outpoints(vec![coin])).unwrap();
        engine.block_on(draft.estimate())
    };
    let refused = draft_from(OutPoint::new(received.txid(), 0));
    assert!(
        matches!(&refused, Err(EngineError::InvalidArgument(m)) if m == crate::send::WAITS_FOR_INCOMING),
        "{refused:?}"
    );
    let taken = draft_from(OutPoint::new(funded.txid(), 0)).unwrap();
    assert!(!taken.waits_for_incoming);
}

/// Review F2 SF3: the estimate the review shows before the user authorises
/// says the payment waits for an incoming one, as the prepared summary
/// says after.
#[test]
fn the_estimate_says_a_payment_waits_for_an_incoming_one() {
    let (_dir, engine, session, id) = engine_wallet();
    let funded = funding(11, &[fresh_address(&engine, &session, id)], COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    let received = funding(12, &[fresh_address(&engine, &session, id)], COIN);
    mempool(&engine, &session, id, &received);
    let estimate = |source: CoinSource| {
        let draft = session.new_tx_draft(id).unwrap();
        draft
            .set_recipients(vec![crate::send::Recipient {
                address: super::own_spend_disk_tests::FOREIGN.into(),
                amount: PAY,
                subtract_fee_from_amount: false,
                label: None,
                message: None,
            }])
            .unwrap();
        draft.set_source(source).unwrap();
        engine
            .block_on(draft.estimate())
            .unwrap()
            .waits_for_incoming
    };
    assert!(estimate(CoinSource::Outpoints(vec![OutPoint::new(
        received.txid(),
        0
    )])));
    assert!(!estimate(CoinSource::Outpoints(vec![OutPoint::new(
        funded.txid(),
        0
    )])));
    assert!(!estimate(CoinSource::Any));
}

/// Keeps a withdrawal from Shielded of [`UNLOCKED`] to `to`, made for a payment
/// of `duffs` of order `7`: its link is written here as the engine stores it.
pub(super) fn keep_payments_move(session: &NetworkSession, id: WalletId, to: &Address, duffs: u64) {
    use dashcore::hashes::sha256;
    own_withdrawal(session, id, 1, to, UNLOCKED);
    let order = sha256::Hash::hash(b"piggy\n7").to_string();
    let link = serde_json::json!({
        "purchase": {
            "order": order,
            "duffs": duffs,
        },
        "script": hex::encode(to.script_pubkey().as_bytes()),
        "credits": (UNLOCKED + 190) * 1_000,
        "at": 1_796_400_000,
        "scanned": session.wallet_scan_height(&id).unwrap(),
    })
    .to_string();
    let scope = dw_appdb::local_scope(&id.to_string());
    let key = format!("shielded-purchase:{order}:{}", hex::encode([1u8; 32]));
    (session.live().unwrap().appdb)
        .set_setting_durable(&scope, &key, Some(&link))
        .unwrap();
}

/// The moves [`keep_payments_move`] kept.
pub(super) fn payments_moves(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> Vec<crate::platform::PurchaseMove> {
    let dashpay = session.dashpay(id);
    (engine.block_on(dashpay.purchase_moves("piggy".into(), "7".into()))).unwrap()
}

/// The Dash wallet with one foreign coin, and a move on its way to the address
/// returned for a payment of [`PAY`].
fn wallet_with_a_payments_move() -> (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Address,
) {
    let (dir, engine, session, id) = engine_wallet();
    mined(
        &engine,
        &session,
        id,
        FUNDED_AT,
        vec![super::own_spend_disk_tests::foreign()],
    );
    let to = fresh_address(&engine, &session, id);
    keep_payments_move(&session, id, &to, PAY);
    (dir, engine, session, id, to)
}

/// What the wallet's coin list offers of `to`'s, in duffs.
fn at_address(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, to: &Address) -> u64 {
    let filter = crate::CoinFilter {
        include_locked: true,
        fully_mixed_only: false,
        min_confirmations: None,
    };
    (engine.block_on(session.utxos(id, filter)).unwrap().iter())
        .filter(|c| c.address == to.to_string() && c.spendable)
        .map(|c| c.amount)
        .sum()
}

/// After the Dash moved and before the payment is sent, a restart finds the
/// move, its address and its Dash, and no payment. A payment the app marked as
/// sent, whether or not it left, is one that may have been sent: the move says
/// so and its coin is not offered, across a restart that lost its record.
#[test]
fn a_restart_tells_a_payment_not_sent_from_one_that_may_have_been() {
    let (_dir, engine, mut session, id, to) = wallet_with_a_payments_move();
    let read = |engine: &Engine, session: &Arc<NetworkSession>| {
        let made = payments_moves(engine, session, id);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].address, to.to_string());
        assert_eq!(made[0].id, hex::encode([1u8; 32]));
        (made[0].arriving, made[0].maybe_paid)
    };
    let paid = unlock(&to, UNLOCKED, 42);
    mempool(&engine, &session, id, &paid);
    instant_lock(&engine, &session, id, &paid);
    wait_stored_locked(&session, id, paid.txid());
    assert_eq!(read(&engine, &session), (false, false));
    session = reopen(&engine, session);
    assert_eq!(read(&engine, &session), (false, false));
    assert_eq!(at_address(&engine, &session, id, &to), UNLOCKED);

    let coin = CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
    let sent = super::own_spend_disk_tests::send(&engine, &session, id, coin, PAY, false);
    // The wallet has not recorded it yet: its sent mark says so.
    assert!(session.hub.history.get(&id, &sent.txid()).is_none());
    assert_eq!(read(&engine, &session), (false, true));
    session = reopen(&engine, session);
    assert_eq!(
        read(&engine, &session),
        (false, true),
        "its record was lost"
    );
    assert_eq!(at_address(&engine, &session, id, &to), 0);

    // Abandoned, it was not sent, and the Dash is there again.
    abandon(&engine, &session, id, sent.txid());
    assert!(!read(&engine, &session).1, "abandoned");
}

/// Another amount paid to someone is not the payment.
#[test]
fn another_payment_is_not_the_one_a_move_was_made_for() {
    let (_dir, engine, session, id, to) = wallet_with_a_payments_move();
    let own = unlock(&to, UNLOCKED, 42);
    mined(&engine, &session, id, REQUESTED + 1, vec![own.clone()]);
    let coin = CoinSource::Outpoints(vec![OutPoint::new(own.txid(), 0)]);
    super::own_spend_disk_tests::send(&engine, &session, id, coin, PAY + 1, false);
    assert!(!payments_moves(&engine, &session, id)[0].maybe_paid);
}

/// A payment mined after its move stays one that may have been sent, whatever
/// this device's clock said when the move was recorded: here it was years ahead
/// of the block's.
#[test]
fn a_mined_payment_is_not_older_than_its_move_by_a_wrong_clock() {
    let (_dir, engine, mut session, id, to) = wallet_with_a_payments_move();
    let own = unlock(&to, UNLOCKED, 42);
    mined(&engine, &session, id, REQUESTED + 1, vec![own.clone()]);
    let coin = CoinSource::Outpoints(vec![OutPoint::new(own.txid(), 0)]);
    let payment = super::own_spend_disk_tests::send(&engine, &session, id, coin, PAY, false);
    mined(&engine, &session, id, REQUESTED + 2, vec![payment.clone()]);
    let dated = |session: &NetworkSession| {
        let entry = session.hub.history.get(&id, &payment.txid()).unwrap();
        crate::history::timestamp_of(&entry).unwrap()
    };
    let read = |session: &Arc<NetworkSession>| payments_moves(&engine, session, id).remove(0);
    let made = read(&session);
    assert!(!made.arriving, "its Dash is in");
    assert!(dated(&session) + 7_200 < made.at, "the clock was ahead");
    assert!(made.maybe_paid);
    session = reopen(&engine, session);
    let made = read(&session);
    assert!(made.maybe_paid && !made.arriving, "after a restart");
}

/// A payment's move whose kept row names no address: by its link, its unmined
/// payout is the wallet's own in the coin list and in history. With a second
/// payout that fits too, which a peer may have forged, neither is until a block
/// has one.
#[test]
fn a_damaged_rows_unmined_payout_is_the_wallets_own_by_its_link() {
    let (_dir, engine, session, id, to) = wallet_with_a_payments_move();
    let appdb = &session.live().unwrap().appdb;
    let scope = dw_appdb::local_scope(&id.to_string());
    let (_, key, whole) = (appdb.local_settings_with_prefix("shielded.history_row."))
        .unwrap()
        .remove(0);
    let row = |field: &str, value: serde_json::Value| {
        let mut row: serde_json::Value = serde_json::from_str(&whole).unwrap();
        row["counterparty"] = "6a".into();
        row[field] = value;
        (appdb.set_setting_durable(&scope, &key, Some(&row.to_string()))).unwrap();
    };
    let own = unlock(&to, UNLOCKED, 42);
    mempool(&engine, &session, id, &own);
    assert_eq!(max(&engine, &session, id), UNLOCKED, "a whole row");
    row("status", 2.into());
    assert_eq!(max(&engine, &session, id), 0, "a failed withdrawal");
    row("status", 0.into());
    assert_eq!(max(&engine, &session, id), 0, "a spend no journal has");
    row("status", 1.into());
    assert_eq!(max(&engine, &session, id), UNLOCKED);
    let payouts = engine.block_on(crate::platform::shielded_kept::own_payouts(&session, id));
    let shielded = crate::history::TxPurpose::FromShielded;
    let [(awaited, purpose)] = &payouts[..] else {
        panic!("one payout: {payouts:?}")
    };
    assert_eq!((awaited.at, purpose), (None, &shielded));
    assert_eq!(awaited.script, to.script_pubkey());

    let forged = unlock(&to, UNLOCKED, 43);
    mempool(&engine, &session, id, &forged);
    assert_eq!(max(&engine, &session, id), 0, "two payouts fit");
    mined(&engine, &session, id, REQUESTED + 1, vec![own]);
    assert_eq!(max(&engine, &session, id), UNLOCKED, "its block has one");
}

/// A payment's move recorded while this device's clock was a day ahead: with the
/// clock put right since, its unmined payout is still the wallet's own, so the
/// payment spends it before its block, and history calls it a move from
/// Shielded.
#[test]
fn a_moves_unmined_payout_is_the_wallets_own_by_a_wrong_clock() {
    let (_dir, engine, session, id, to) = wallet_with_a_payments_move();
    let appdb = &session.live().unwrap().appdb;
    let (_, key, row) = (appdb.local_settings_with_prefix("shielded.history_row."))
        .unwrap()
        .remove(0);
    let ahead = (crate::events::unix_now() + 86_400) * 1_000;
    let mut row: serde_json::Value = serde_json::from_str(&row).unwrap();
    row["created_at_ms"] = ahead.into();
    let scope = dw_appdb::local_scope(&id.to_string());
    (appdb.set_setting_durable(&scope, &key, Some(&row.to_string()))).unwrap();

    let paid = unlock(&to, UNLOCKED, 42);
    mempool(&engine, &session, id, &paid);
    assert_eq!(max(&engine, &session, id), UNLOCKED);
    assert!(!payments_moves(&engine, &session, id)[0].arriving);
    let payouts = engine.block_on(crate::platform::shielded_kept::own_payouts(&session, id));
    let shielded = crate::history::TxPurpose::FromShielded;
    let [(awaited, purpose)] = &payouts[..] else {
        panic!("one payout: {payouts:?}")
    };
    assert_eq!((awaited.at, purpose), (None, &shielded));
}

/// An older app finished a payment's move and wrote no link, with the clock a
/// day ahead or right. Home knows the part whose Dash is in by the move's
/// record, at every read and once that record is gone, and lists the equal part
/// on its way until that is in too. A withdrawal of the same amount to the same
/// address that the record doesn't name stays the clock's, though it is older.
#[test]
fn a_landed_part_an_older_app_moved_is_not_listed_whatever_the_clock_said() {
    use crate::platform::shielded_move::{RECORD_V, plan_tests::write_raw};
    for ahead in [86_400, 0] {
        let (_dir, engine, session, id) = engine_wallet();
        let foreign = super::own_spend_disk_tests::foreign();
        mined(&engine, &session, id, FUNDED_AT, vec![foreign]);
        let to = fresh_address(&engine, &session, id);
        let scope = dw_appdb::local_scope(&id.to_string());
        let appdb = &session.live().unwrap().appdb;
        let set = |key: &str, value: Option<&str>| {
            appdb.set_setting_durable(&scope, key, value).unwrap();
        };
        for part in [1, 2, 3] {
            own_withdrawal(&session, id, part, &to, UNLOCKED);
        }
        let rows = (appdb.settings_with_prefix(&scope, "shielded.history_row.")).unwrap();
        assert_eq!(rows.len(), 3);
        let at = (crate::events::unix_now() + ahead) * 1_000;
        for (n, (key, row)) in [2, 3, 1].into_iter().zip(rows) {
            let mut row: serde_json::Value = serde_json::from_str(&row).unwrap();
            row["created_at_ms"] = (at + n * 1_000).into();
            set(&key, Some(&row.to_string()));
        }
        let listed = || {
            let list = engine.block_on(session.dashpay(id).incoming_transfers());
            (list.unwrap().into_iter().map(|t| t.id)).collect::<Vec<_>>()
        };
        let part = |n: u8| hex::encode([n; 32]);
        let by_clock = match ahead {
            0 => vec![part(1), part(2)],
            _ => vec![part(3), part(1), part(2)],
        };
        mempool(&engine, &session, id, &unlock(&to, UNLOCKED, 42));
        assert_eq!(listed(), by_clock, "nothing but the clock");

        let step = |n: u8| {
            serde_json::json!({
                "credits": 1,
                "fee": 1,
                "notes": [part(0x10 + n)],
                "noted": {"kind": "done"},
                "activity": part(n),
            })
        };
        let record = serde_json::json!({
            "v": RECORD_V,
            "id": "feed",
            "to": "core",
            "address": to.to_string(),
            "createdAt": 1_796_400_000,
            "steps": [step(1), step(2)],
            "tag": "00",
        });
        let s = Arc::clone(&session);
        engine.block_on(async move { write_raw(&s, id, "feed", &record.to_string()).await });
        assert_eq!(listed(), by_clock, "a move made for no payment");
        let purchase = "shielded-move-purchase:0a:2000000:feed";
        set(purchase, Some("1"));
        for read in 1..=3 {
            assert_eq!(listed(), [part(3), part(2)], "read {read}, {ahead} ahead");
        }
        set(purchase, None);
        set("shielded-move:feed", None);
        for read in 1..=2 {
            let list = listed();
            assert_eq!(list, [part(3), part(2)], "its record is gone, read {read}");
        }
        mempool(&engine, &session, id, &unlock(&to, UNLOCKED, 43));
        assert_eq!(listed(), [part(3)], "both are in");
    }
}

/// A removed wallet's moves go with it, also when it is added again.
#[test]
fn a_removed_wallets_moves_are_forgotten() {
    let (_dir, engine, session, id, _) = wallet_with_a_payments_move();
    let kept = |of: &str| {
        (session.live().unwrap().appdb)
            .settings_with_prefix(&dw_appdb::local_scope(&id.to_string()), of)
            .unwrap()
            .len()
    };
    assert_eq!(kept("shielded-purchase:"), 1);
    let wipe = (session.vault())
        .authorize(GrantPurpose::Wipe, Some(&id.0), Credential::None)
        .unwrap()
        .id;
    engine.block_on(session.remove_wallet(id, wipe)).unwrap();
    assert_eq!(kept("shielded-purchase:"), 0);
}

/// #2688: the Dash a payment moved from Shielded is arriving until the payment
/// can spend it, across a restart either side of its arrival.
#[test]
fn a_purchases_move_is_arriving_until_the_dash_wallet_can_spend_it() {
    let (_dir, engine, mut session, id, to) = wallet_with_a_payments_move();
    let read = |engine: &Engine, session: &Arc<NetworkSession>| {
        (payments_moves(engine, session, id).into_iter())
            .map(|m| (m.duffs, m.brings, m.arriving))
            .collect::<Vec<_>>()
    };
    assert_eq!(read(&engine, &session), [(PAY, UNLOCKED, true)]);
    session = reopen(&engine, session);
    assert_eq!(read(&engine, &session), [(PAY, UNLOCKED, true)]);
    assert_eq!(max(&engine, &session, id), 0);

    let paid = unlock(&to, UNLOCKED, 42);
    mempool(&engine, &session, id, &paid);
    assert_eq!(max(&engine, &session, id), UNLOCKED);
    assert_eq!(read(&engine, &session), [(PAY, UNLOCKED, false)]);

    // With "Spend unconfirmed funds" off it waits for its block or lock.
    set_spend_unconfirmed(&engine, &session, false);
    assert_eq!(max(&engine, &session, id), 0);
    assert_eq!(read(&engine, &session), [(PAY, UNLOCKED, true)]);
    instant_lock(&engine, &session, id, &paid);
    assert_eq!(max(&engine, &session, id), UNLOCKED);
    assert_eq!(read(&engine, &session), [(PAY, UNLOCKED, false)]);
}
