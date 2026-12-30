//! Durable sent marks on `broadcast_psbt`: before handing a finalized PSBT to
//! peers, each owning wallet records `sent:`, `senttx:`, and `sentin:` under
//! its coin fence so a crash before key-wallet's mempool record commits never
//! re-offers or re-counts the spent inputs after restart. Marks written by the
//! call are dropped on `NoPeers` / `BroadcastRejected` and kept on success or
//! `BroadcastUnknown`.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dashcore::{OutPoint, Transaction, TxIn, TxOut, Txid};
use dw_psbt::PartiallySignedTransaction;
use dw_vault::{Credential, GrantPurpose};
use platform_wallet::broadcaster::BroadcastError;

use super::own_spend_balance_tests::{funded_wallet_and_funding, next_start};
use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, abandon, assert_holds, change_of, eventually, foreign, header_chain,
    own_scripts, send, spendable, wait_stored, wallet_funded_unmined,
};
use super::{balances, elsewhere, mempool, mined, reopen, rows, spend_of};
use crate::history::TxStatusKind;
use crate::send::SpendOwner;
use crate::send::psbt::PsbtBroadcaster;
use crate::session::NetworkSession;
use crate::{Engine, EngineError, PsbtFailure, WalletId};

struct ScriptedBroadcaster {
    seen_mark_before_broadcast: Arc<AtomicBool>,
    session: Weak<NetworkSession>,
    wallet: WalletId,
    outcome: Mutex<Option<Result<(), BroadcastError>>>,
}

impl PsbtBroadcaster for ScriptedBroadcaster {
    fn broadcast(
        &self,
        tx: &Transaction,
    ) -> Pin<Box<dyn Future<Output = Result<Txid, BroadcastError>> + Send>> {
        let txid = tx.txid();
        let session = self.session.upgrade().expect("session alive");
        let (sent, read_ok) =
            crate::tx_actions::load_sent(&session.live().unwrap().appdb, self.wallet);
        let has_mark = read_ok
            && sent.get(&txid).is_some_and(|m| {
                m.tx.as_ref() == Some(tx) && !m.coins.is_empty() && !m.inputs.is_empty()
            });
        self.seen_mark_before_broadcast
            .store(has_mark, Ordering::SeqCst);
        let next = self
            .outcome
            .lock()
            .unwrap()
            .take()
            .expect("scripted broadcast outcome");
        Box::pin(async move { next.map(|()| txid) })
    }
}

fn outputs(tx: &Transaction) -> BTreeSet<OutPoint> {
    (0..tx.output.len() as u32)
        .map(|v| OutPoint::new(tx.txid(), v))
        .collect()
}

fn sent_marks(session: &NetworkSession, id: WalletId) -> BTreeSet<Txid> {
    crate::tx_actions::load_sent(&session.live().unwrap().appdb, id)
        .0
        .into_keys()
        .collect()
}

fn assert_no_sent_keys(session: &NetworkSession, id: WalletId) {
    let appdb = &session.live().unwrap().appdb;
    let scope = id.to_string();
    for prefix in [
        crate::tx_actions::SENT_PREFIX,
        crate::tx_actions::SENT_TX_PREFIX,
        crate::tx_actions::SENT_IN_PREFIX,
    ] {
        let rows = appdb.settings_with_prefix(&scope, prefix).unwrap();
        assert!(
            rows.is_empty(),
            "expected no {prefix} keys remaining, got {rows:?}"
        );
    }
}

fn signed_psbt_spending(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &Transaction,
    vout: u32,
) -> (PartiallySignedTransaction, OutPoint) {
    signed_psbt_with_fee(engine, session, id, paid, vout, 1_000)
}

pub(super) fn signed_psbt_with_fee(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    paid: &Transaction,
    vout: u32,
    fee: u64,
) -> (PartiallySignedTransaction, OutPoint) {
    let outpoint = OutPoint::new(paid.txid(), vout);
    let unsigned = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: outpoint,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: paid.output[vout as usize].value - fee,
            script_pubkey: elsewhere(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(paid.clone());
    let grant = session
        .vault()
        .authorize(
            GrantPurpose::Spend {
                max_duffs: paid.output[vout as usize].value,
            },
            Some(&id.0),
            Credential::None,
        )
        .unwrap()
        .id;
    let signed = engine
        .block_on(session.sign_psbt(id, psbt, grant))
        .expect("sign PSBT");
    (signed, outpoint)
}

pub(super) fn install_broadcaster(
    session: &Arc<NetworkSession>,
    id: WalletId,
    outcome: Result<(), BroadcastError>,
) -> Arc<AtomicBool> {
    let seen = Arc::new(AtomicBool::new(false));
    *session.psbt_broadcaster.lock().unwrap() = Some(Arc::new(ScriptedBroadcaster {
        seen_mark_before_broadcast: Arc::clone(&seen),
        session: Arc::downgrade(session),
        wallet: id,
        outcome: Mutex::new(Some(outcome)),
    }));
    seen
}

#[test]
fn psbt_broadcast_keeps_input_out_across_restart_without_mempool_record() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (signed, a) = signed_psbt_spending(&engine, &session, id, &paid, 0);
    let seen = install_broadcaster(&session, id, Ok(()));

    let txid = engine
        .block_on(session.broadcast_psbt(signed))
        .expect("broadcast_psbt succeeds via broadcaster seam");
    assert!(
        seen.load(Ordering::SeqCst),
        "sent mark (sent:/senttx:/sentin:) must be durable before broadcast"
    );
    assert!(
        sent_marks(&session, id).contains(&txid),
        "sent mark must remain after successful broadcast"
    );

    // Simulate dying before key-wallet's mempool record commits: reopen
    // straight from disk without feeding `txid` through SPV.
    let session = reopen(&engine, session);
    let mut want = outputs(&paid);
    want.remove(&a);
    assert!(
        sent_marks(&session, id).contains(&txid),
        "sent mark must survive restart"
    );
    assert!(
        rows(&engine, &session, id)
            .iter()
            .any(|r| r.0 == txid.to_string()),
        "PSBT transaction must be listed pending after restart"
    );
    let b = assert_holds(&engine, &session, id, &want, "after PSBT restart");
    assert_eq!(
        b.total,
        (want.len() as u64) * COIN,
        "spent PSBT input must not be counted in available balance after restart"
    );
    assert!(
        !spendable(&engine, &session, id, a),
        "spent PSBT input must not be offered after restart"
    );
    let extras = engine
        .block_on(session.tx_detail_extras(id, txid))
        .expect("tx_detail_extras for restored PSBT send");
    assert!(
        extras.can_abandon && extras.can_resend,
        "restored PSBT send must offer Abandon and Resend: {extras:?}"
    );
}

#[test]
fn psbt_broadcast_drops_sent_mark_on_no_peers_and_rejected() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (signed, a) = signed_psbt_spending(&engine, &session, id, &paid, 0);

    // Case 1: NoPeers — mark is written before broadcast and dropped on NoPeers.
    let seen_no_peers = install_broadcaster(
        &session,
        id,
        Err(BroadcastError::Rejected {
            reason: "no peers connected".into(),
        }),
    );
    let err = engine
        .block_on(session.broadcast_psbt(signed.clone()))
        .expect_err("NoPeers must fail broadcast_psbt");
    assert!(
        matches!(err, EngineError::Psbt(PsbtFailure::NoPeers)),
        "expected PsbtFailure::NoPeers, got {err:?}"
    );
    assert!(
        seen_no_peers.load(Ordering::SeqCst),
        "sent mark must be written before calling broadcaster"
    );
    assert_no_sent_keys(&session, id);

    let session = reopen(&engine, session);
    let all = outputs(&paid);
    assert_no_sent_keys(&session, id);
    assert_holds(&engine, &session, id, &all, "after NoPeers restart");
    assert!(
        spendable(&engine, &session, id, a),
        "input must stay spendable after NoPeers"
    );
    // `spendable` drops the payment it prepared, whose signed copy key-wallet
    // abandons in a spawned task: until then `a` reads reserved, and the PSBT
    // broadcast would refuse it as held.
    released(&engine, &session, id, a);

    // Case 2: BroadcastRejected — mark is also written before broadcast and dropped.
    let seen_rejected = install_broadcaster(
        &session,
        id,
        Err(BroadcastError::Rejected {
            reason: "txn-mempool-conflict".into(),
        }),
    );
    let err = engine
        .block_on(session.broadcast_psbt(signed))
        .expect_err("Rejected must fail broadcast_psbt");
    assert!(
        matches!(
            err,
            EngineError::Psbt(PsbtFailure::BroadcastRejected { .. })
        ),
        "expected PsbtFailure::BroadcastRejected, got {err:?}"
    );
    assert!(
        seen_rejected.load(Ordering::SeqCst),
        "sent mark must be written before calling broadcaster"
    );
    assert_no_sent_keys(&session, id);

    let session = reopen(&engine, session);
    assert_no_sent_keys(&session, id);
    assert_holds(&engine, &session, id, &all, "after Rejected restart");
    assert!(
        spendable(&engine, &session, id, a),
        "input must stay spendable after BroadcastRejected"
    );
}

/// Waits until coin control lists `coin` unreserved.
fn released(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, coin: OutPoint) {
    let filter = crate::CoinFilter {
        include_locked: true,
        ..Default::default()
    };
    eventually("the dropped payment releases the coin", || {
        let listed = engine.block_on(session.utxos(id, filter)).unwrap();
        listed.iter().any(|c| c.outpoint == coin && !c.reserved)
    });
}

/// #1283: a rejected broadcast whose fresh sent mark cannot be dropped was
/// never sent. It says so (`send.held_until_restart`), not that the outcome is
/// unknown. The kept mark holds the input from the next start, where the
/// payment is listed pending, to be abandoned in Activity.
#[test]
fn psbt_rejected_broadcast_whose_sent_mark_cannot_be_dropped_is_held_until_restart() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (signed, a) = signed_psbt_spending(&engine, &session, id, &paid, 0);
    let db = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_sent_drop BEFORE DELETE ON settings_kv \
         WHEN OLD.key LIKE 'sent%' BEGIN SELECT RAISE(ABORT, 'sent mark drop failed'); END;",
    )
    .unwrap();
    install_broadcaster(
        &session,
        id,
        Err(BroadcastError::Rejected {
            reason: "txn-mempool-conflict".into(),
        }),
    );
    let err = engine
        .block_on(session.broadcast_psbt(signed))
        .expect_err("a rejected broadcast fails");
    assert!(
        matches!(
            err,
            EngineError::Send(crate::send::SendFailure::HeldUntilRestart)
        ),
        "expected send.held_until_restart, got {err:?}"
    );
    assert_eq!(
        err.to_string(),
        "send: not sent. After restart, abandon the pending transaction in Activity to release its coins."
    );
    let marks = sent_marks(&session, id);
    assert_eq!(
        marks.len(),
        1,
        "the sent mark the drop could not remove stays"
    );
    let txid = *marks.first().unwrap();
    assert!(
        spendable(&engine, &session, id, a),
        "the input stays spendable in the same session"
    );

    db.execute_batch("DROP TRIGGER fail_sent_drop;").unwrap();
    let session = reopen(&engine, session);
    assert!(
        rows(&engine, &session, id)
            .iter()
            .any(|r| r.0 == txid.to_string()),
        "the kept mark lists the payment pending after a restart"
    );
    assert!(!spendable(&engine, &session, id, a));
}

#[test]
fn psbt_broadcast_unknown_keeps_sent_mark_across_restart_and_retry_no_peers() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (signed, a) = signed_psbt_spending(&engine, &session, id, &paid, 0);
    let mut finalized = signed.clone();
    assert!(dw_psbt::finalize(&mut finalized));
    let txid = dw_psbt::extract(&finalized).unwrap().txid();

    let seen_unknown = install_broadcaster(
        &session,
        id,
        Err(BroadcastError::MaybeSent {
            reason: "timed out waiting for peer acceptance".into(),
        }),
    );
    let err = engine
        .block_on(session.broadcast_psbt(signed.clone()))
        .expect_err("MaybeSent must return BroadcastUnknown");
    assert!(
        matches!(err, EngineError::Psbt(PsbtFailure::BroadcastUnknown { .. })),
        "expected PsbtFailure::BroadcastUnknown, got {err:?}"
    );
    assert!(seen_unknown.load(Ordering::SeqCst));
    assert!(
        sent_marks(&session, id).contains(&txid),
        "BroadcastUnknown must keep the sent mark"
    );

    // A later retry that hits NoPeers must NOT erase the pre-existing mark
    // from the earlier MaybeSent attempt.
    let _seen_retry = install_broadcaster(
        &session,
        id,
        Err(BroadcastError::Rejected {
            reason: "no peers connected".into(),
        }),
    );
    let err = engine
        .block_on(session.broadcast_psbt(signed))
        .expect_err("retry with NoPeers must return NoPeers");
    assert!(matches!(err, EngineError::Psbt(PsbtFailure::NoPeers)));
    assert!(
        sent_marks(&session, id).contains(&txid),
        "later NoPeers retry must not drop an existing sent mark"
    );

    let session = reopen(&engine, session);
    let mut want = outputs(&paid);
    want.remove(&a);
    assert!(sent_marks(&session, id).contains(&txid));
    assert_holds(
        &engine,
        &session,
        id,
        &want,
        "after BroadcastUnknown restart",
    );
    assert!(
        !spendable(&engine, &session, id, a),
        "input must remain held after BroadcastUnknown restart"
    );
}

/// A PSBT of the first coins of `paid`, one for each of `wallets`, signed by each, and its
/// transaction; its one output is worth `value`.
fn signed_by(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    wallets: &[(WalletId, &Transaction, u32)],
    value: u64,
) -> (PartiallySignedTransaction, Transaction) {
    let mut unsigned = spend_of(OutPoint::null(), vec![(elsewhere(), value)]);
    unsigned.input = (wallets.iter())
        .map(|(_, paid, vout)| TxIn {
            previous_output: OutPoint::new(paid.txid(), *vout),
            ..Default::default()
        })
        .collect();
    let mut psbt = PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
    for (input, (_, paid, _)) in psbt.inputs.iter_mut().zip(wallets) {
        input.non_witness_utxo = Some((*paid).clone());
    }
    let ids: BTreeSet<WalletId> = wallets.iter().map(|w| w.0).collect();
    for id in ids {
        let spend = GrantPurpose::Spend {
            max_duffs: 9 * COIN,
        };
        let grant = (session.vault()).authorize(spend, Some(&id.0), Credential::None);
        psbt = engine
            .block_on(session.sign_psbt(id, psbt, grant.unwrap().id))
            .unwrap();
    }
    let mut whole = psbt.clone();
    assert!(dw_psbt::finalize(&mut whole));
    (psbt, dw_psbt::extract(&whole).unwrap())
}

/// The block at `TIP + 1` with `txs` is gone again for the wallets `ids`.
fn out_of_their_block(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    ids: &[WalletId],
    txs: &[Transaction],
) {
    for id in ids {
        mined(engine, session, *id, TIP + 1, txs.to_vec());
        let txids: Vec<Txid> = txs.iter().map(|tx| tx.txid()).collect();
        wait_stored(session, *id, &txids);
    }
    super::deliver(engine, session, ids[0], move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(TIP).unwrap();
        })
    });
}

fn listed(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    tx: &Transaction,
) -> Vec<TxStatusKind> {
    session.hub.settle_rereads();
    let txid = tx.txid().to_string();
    let rows = rows(engine, session, id).into_iter();
    rows.filter(|r| r.0 == txid).map(|r| r.1).collect()
}

/// Whether the PSBT goes out.
fn goes(engine: &Engine, session: &Arc<NetworkSession>, psbt: &PartiallySignedTransaction) -> bool {
    let live = session.live().unwrap();
    let id = live.manager.list_wallet_ids_blocking()[0];
    drop(live);
    install_broadcaster(session, WalletId(id), Ok(()));
    engine
        .block_on(session.broadcast_psbt(psbt.clone()))
        .is_ok()
}

/// A payment out of its block can be sent again from the same PSBT: it stays one payment,
/// with its coin held. Another PSBT of that coin is refused, and so is this one while
/// another payment or a mixing session holds the coin.
#[test]
fn a_payment_out_of_its_block_goes_out_again_from_the_same_psbt() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let coin = OutPoint::new(paid.txid(), 0);
    let (psbt, p) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 1_000);
    let (other, other_tx) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 2_000);
    out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
    let as_before = |when: &str| {
        assert_eq!(
            listed(&engine, &session, id, &p),
            [TxStatusKind::Unconfirmed],
            "{when}"
        );
        assert_eq!(balances(&session, id).total, 11 * COIN, "{when}");
        assert!(!spendable(&engine, &session, id, coin), "{when}");
    };
    as_before("out of its block");
    assert!(
        !goes(&engine, &session, &other),
        "another payment of its coin"
    );
    for owner in [
        SpendOwner::Tx(other_tx.txid()),
        SpendOwner::mixing_session(),
        SpendOwner::LegacyRepair,
    ] {
        session.spends.reserve(id, owner, [coin]);
        assert!(!goes(&engine, &session, &psbt), "held by {owner:?}");
        session.spends.release(&id, owner);
    }
    let sweep = crate::coinjoin::SweepOut {
        tx: other_tx.clone(),
    };
    let scope = dw_appdb::local_scope(&id.to_string());
    let holds: [(&str, &dyn Fn(bool)); 3] = [
        ("a pending sweep", &|on| {
            let appdb = Arc::clone(&session.live().unwrap().appdb);
            let value = sweep.value();
            (appdb.set_setting(&scope, &sweep.key(), on.then_some(&value))).unwrap();
        }),
        ("a restore", &|on| {
            (session.hub.history).with_wallet(id, |h| match on {
                true => h.restore_holds.insert(other_tx.txid(), [coin].into()),
                false => h.restore_holds.remove(&other_tx.txid()),
            });
        }),
        ("a record that did not read", &|on| {
            (session.hub.history).with_wallet(id, |h| match on {
                true => h.unread_holds.insert(coin),
                false => h.unread_holds.remove(&coin),
            });
        }),
    ];
    for (what, hold) in holds {
        hold(true);
        assert!(!goes(&engine, &session, &psbt), "held by {what}");
        hold(false);
    }
    session.spends.reserve(id, SpendOwner::Tx(p.txid()), [coin]);
    assert!(goes(&engine, &session, &psbt));
    as_before("sent again");
    mempool(&engine, &session, id, &p);
    as_before("heard again");
}

/// Two payments of one coin, both unconfirmed: the coin is held while one of them waits, and
/// counts again once both are abandoned, in the same session and after a restart. The one
/// that waits can be sent again.
#[test]
fn a_coin_two_payments_share_comes_back_once_both_are_abandoned() {
    for (replaced, restarted, first) in [
        (true, false, 0),
        (true, true, 0),
        (false, true, 0),
        (true, true, 1),
        (false, true, 1),
    ] {
        let case = format!("replaced {replaced}, restarted {restarted}, first {first}");
        let (_dir, engine, mut session, id, paid) = funded_wallet_and_funding();
        let coin = OutPoint::new(paid.txid(), 0);
        let mut signed =
            [1_000, 2_000].map(|fee| signed_by(&engine, &session, &[(id, &paid, 0)], COIN - fee));
        signed.sort_by_key(|(_, p)| p.txid());
        for (psbt, p) in &signed {
            match replaced {
                true => out_of_their_block(&engine, &session, &[id], std::slice::from_ref(p)),
                false => assert!(goes(&engine, &session, psbt), "{case}"),
            }
            session.hub.settle_rereads();
        }
        let last = signed[1 - first].0.clone();
        let payments = signed.map(|s| s.1);
        if restarted {
            session = reopen(&engine, session);
        }
        let shows = |session: &Arc<NetworkSession>| {
            payments.each_ref().map(|p| listed(&engine, session, id, p))
        };
        let scan = |session: &Arc<NetworkSession>| {
            mined(&engine, session, id, FUNDED_AT, vec![paid.clone()]);
            for height in FUNDED_AT + 1..=TIP + 2 {
                mined(&engine, session, id, height, vec![foreign()]);
            }
            session.hub.settle_rereads();
        };
        use TxStatusKind::{Abandoned, Unconfirmed};
        assert_eq!(shows(&session), [[Unconfirmed], [Unconfirmed]], "{case}");
        for (n, other) in [(first, [Unconfirmed]), (1 - first, [Abandoned])] {
            let p = &payments[n];
            assert_eq!(balances(&session, id).total, 11 * COIN, "{case}");
            assert!(!spendable(&engine, &session, id, coin), "{case}");
            abandon(&engine, &session, id, p.txid());
            scan(&session);
            let mut shown = shows(&session);
            shown.swap(0, first);
            assert_eq!(shown, [[Abandoned], other], "{case}");
            if other == [Unconfirmed] {
                assert!(goes(&engine, &session, &last), "{case}: sent again");
            }
        }
        assert_eq!(balances(&session, id).total, 12 * COIN, "{case}");
        assert!(spendable(&engine, &session, id, coin), "{case}");
    }
}

/// Two payments of one coin, both out of their block, after a start: one claims the coin.
/// The first is the one that does.
fn two_that_share(
    engine: &Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    paid: &Transaction,
) -> (Arc<NetworkSession>, [Transaction; 2]) {
    let mut payments =
        [1_000, 2_000].map(|fee| signed_by(engine, &session, &[(id, paid, 0)], COIN - fee).1);
    payments.sort_by_key(|p| p.txid());
    for p in &payments {
        out_of_their_block(engine, &session, &[id], std::slice::from_ref(p));
        session.hub.settle_rereads();
    }
    (reopen(engine, session), payments)
}

/// Once a block has one of the two, the coin is spent and no amount counts it.
#[test]
fn a_coin_two_payments_share_is_spent_once_a_block_has_one() {
    for which in [0, 1] {
        let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
        let coin = OutPoint::new(paid.txid(), 0);
        let (session, payments) = two_that_share(&engine, session, id, &paid);
        session.hub.settle_rereads();
        assert_eq!(balances(&session, id).total, 11 * COIN, "payment {which}");
        let txs = vec![payments[which].clone()];
        let headers = [(TIP + 1, super::block_with(txs.clone()).block_hash())];
        header_chain(&session, &headers);
        mined(&engine, &session, id, TIP + 1, txs);
        let right = |session: &Arc<NetworkSession>| {
            eventually("it is in its block", || {
                listed(&engine, session, id, &payments[which]) == [TxStatusKind::Confirming]
            });
            assert_eq!(balances(session, id).total, 11 * COIN, "payment {which}");
            assert!(!spendable(&engine, session, id, coin), "payment {which}");
        };
        right(&session);
        right(&next_start(&engine, session, id, &headers));
    }
}

/// Of two payments of one coin the network locks one, whichever claims the coin and whichever
/// was sent first: it stays locked after a start and is not abandoned. The other one can be.
#[test]
fn a_locked_payment_of_a_shared_coin_stays_locked_after_a_start() {
    use dash_spv::EventHandler;
    for (which, sent_first, loading) in [0, 1]
        .into_iter()
        .flat_map(|w| [(w, 0), (w, 1)])
        .flat_map(|(w, f)| [(w, f, false), (w, f, true)])
    {
        let case = format!("locked {which}, sent first {sent_first}, while loading {loading}");
        let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
        let coin = OutPoint::new(paid.txid(), 0);
        let mut signed =
            [1_000, 2_000].map(|fee| signed_by(&engine, &session, &[(id, &paid, 0)], COIN - fee));
        signed.sort_by_key(|(_, p)| p.txid());
        for n in [sent_first, 1 - sent_first] {
            assert!(goes(&engine, &session, &signed[n].0), "{case}");
        }
        let session = reopen(&engine, session);
        let [locked, other] = [which, 1 - which].map(|n| signed[n].1.clone());
        let lock = || {
            (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
                instant_lock: dashcore::InstantLock {
                    txid: locked.txid(),
                    inputs: vec![coin],
                    ..Default::default()
                },
                validated: true,
            });
        };
        if loading {
            engine.block_on(session.unload_wallet(id)).unwrap();
            let pause = Arc::new(crate::coins::TestPause::default());
            let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
            *session.hub.pause_spend_claims.lock().unwrap() = Some(Arc::clone(&pause));
            std::thread::scope(|threads| {
                let load = threads.spawn(|| engine.block_on(session.load_wallet(id)));
                let reached = pause.wait_reached(std::time::Duration::from_secs(20));
                lock();
                pause.release.notify_one();
                assert!(reached, "{case}");
                load.join().unwrap().unwrap();
            });
        } else {
            lock();
        }
        engine.block_on(async {
            for run in session.hub.take_lock_reruns() {
                run.await.unwrap();
            }
        });
        session.hub.settle_rereads();
        let session = reopen(&engine, session);
        session.hub.settle_rereads();
        let entry = session.hub.history.get(&id, &locked.txid()).unwrap();
        assert!(entry.instant_locked, "{case}");
        let can_abandon = |p: &Transaction| {
            let extras = engine.block_on(session.tx_detail_extras(id, p.txid()));
            extras.unwrap().can_abandon
        };
        assert!(!can_abandon(&locked), "{case}");
        assert!(can_abandon(&other), "{case}");
        assert!(!spendable(&engine, &session, id, coin), "{case}");
    }
}

/// A payment the wallet forgets holds no shared coin any more.
#[test]
fn a_forgotten_payment_holds_no_shared_coin() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let coin = OutPoint::new(paid.txid(), 0);
    let (session, [first, other]) = two_that_share(&engine, session, id, &paid);
    let shares = |h: &crate::history::WalletHistory| h.shared_coins.contains(&(coin, other.txid()));
    assert!(session.hub.history.read_wallet(&id, shares));
    (session.hub.history).with_wallet(id, |h| h.forget(&other.txid()));
    abandon(&engine, &session, id, first.txid());
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    for height in FUNDED_AT + 1..=TIP + 2 {
        mined(&engine, &session, id, height, vec![foreign()]);
    }
    session.hub.settle_rereads();
    assert_eq!(balances(&session, id).total, 12 * COIN);
    assert!(spendable(&engine, &session, id, coin));
}

/// Nor once the network locked another payment of its coin.
#[test]
fn a_payment_out_of_its_block_does_not_go_out_again_beside_a_locked_one() {
    use dash_spv::EventHandler;
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (psbt, p) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 1_000);
    let (_, other) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 2_000);
    out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
    session.hub.settle_rereads();
    (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: dashcore::InstantLock {
            txid: other.txid(),
            inputs: vec![OutPoint::new(paid.txid(), 0)],
            ..Default::default()
        },
        validated: true,
    });
    assert!(!goes(&engine, &session, &psbt));
}

/// The payment goes out again, another one of its coin does not, after a restart too, until
/// the payment is abandoned and a scan gave the coin back.
#[test]
fn another_psbt_of_a_coin_of_a_payment_out_of_its_block_is_refused() {
    for (change, restarted) in [(false, true), (true, true), (false, false), (true, false)] {
        let (_dir, engine, mut session, id, paid) = funded_wallet_and_funding();
        let coin = OutPoint::new(paid.txid(), 0);
        let (other, _) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 2_000);
        let (same, p) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 1_000);
        let (same, p) = match change {
            false => (Some(same), p),
            true => {
                let source = crate::send::CoinSource::Outpoints(vec![coin]);
                let p = send(&engine, &session, id, source, COIN / 2, false);
                mempool(&engine, &session, id, &p);
                (None, p)
            }
        };
        out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
        if restarted {
            session = reopen(&engine, session);
        }
        session.hub.settle_rereads();
        let refused = |session: &Arc<NetworkSession>, when: &str| {
            install_broadcaster(session, id, Ok(()));
            let sent = engine.block_on(session.broadcast_psbt(other.clone()));
            assert!(
                matches!(
                    sent,
                    Err(EngineError::Send(crate::SendFailure::OutpointUnavailable(o))) if o == coin
                ),
                "change {change}, restarted {restarted}, {when}: {sent:?}"
            );
            assert_eq!(
                listed(&engine, session, id, &p),
                [TxStatusKind::Unconfirmed]
            );
        };
        refused(&session, "out of its block");
        if let Some(same) = same {
            assert!(goes(&engine, &session, &same), "the same payment");
            refused(&session, "sent again");
        }
        abandon(&engine, &session, id, p.txid());
        mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
        for height in [TIP, TIP + 1] {
            mined(&engine, &session, id, height, vec![foreign()]);
        }
        eventually("the coin is back", || {
            spendable(&engine, &session, id, coin)
        });
        assert!(goes(&engine, &session, &other), "abandoned");
    }
}

/// Not when another such payment holds one of its coins, nor when one of its coins comes
/// from a payment out of its block.
#[test]
fn a_payment_out_of_its_block_does_not_go_out_again_with_a_coin_not_its_own() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let two = [(id, &paid, 0), (id, &paid, 1)];
    let (psbt, p) = signed_by(&engine, &session, &two, 2 * COIN - 1_000);
    let beside = spend_of(OutPoint::new(paid.txid(), 1), vec![(elsewhere(), COIN / 2)]);
    out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
    session.hub.settle_rereads();
    let hold = |on: bool| {
        (session.hub.history).with_wallet(id, |h| {
            let (mut entry, mark) = (h.txs[&p.txid()].clone(), h.fork_replaced[&p.txid()]);
            entry.tx = beside.clone();
            entry.own_inputs.retain(|n, _| *n == 0);
            if on {
                h.txs.insert(beside.txid(), entry);
                h.fork_replaced.insert(beside.txid(), mark);
            } else {
                h.txs.remove(&beside.txid());
                h.fork_replaced.remove(&beside.txid());
            }
        });
    };
    hold(true);
    assert!(!goes(&engine, &session, &psbt), "another holds a coin");
    hold(false);
    assert!(goes(&engine, &session, &psbt), "none does");

    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let source = crate::send::CoinSource::Outpoints(vec![OutPoint::new(paid.txid(), 0)]);
    let first = send(&engine, &session, id, source, COIN / 2, false);
    mempool(&engine, &session, id, &first);
    let change = change_of(&first, &own_scripts(&engine, &session, id)).vout;
    let value = first.output[change as usize].value - 1_000;
    let (psbt, second) = signed_by(&engine, &session, &[(id, &first, change)], value);
    out_of_their_block(&engine, &session, &[id], &[first, second]);
    session.hub.settle_rereads();
    assert!(!goes(&engine, &session, &psbt), "its coin is not there");
}

/// Of two wallets that pay together only one lists the payment.
#[test]
fn a_payment_of_two_wallets_goes_out_again_where_one_lists_it() {
    let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
    let (second, theirs) = super::scanned_block_tests::second_wallet(&engine, &session);
    let both = [(id, &paid, 0), (second, &theirs, 0)];
    let (psbt, p) = signed_by(&engine, &session, &both, 2 * COIN - 1_000);
    out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
    assert_eq!(
        listed(&engine, &session, id, &p),
        [TxStatusKind::Unconfirmed]
    );
    assert_eq!(listed(&engine, &session, second, &p), []);
    assert!(goes(&engine, &session, &psbt));
}

/// Once the payment is abandoned its coin waits for the rescan, for the same PSBT too.
#[test]
fn an_abandoned_payment_out_of_its_block_does_not_go_out_again() {
    for restarted in [false, true] {
        let (_dir, engine, mut session, id, paid) = funded_wallet_and_funding();
        let (psbt, p) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 1_000);
        out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
        if restarted {
            session = reopen(&engine, session);
        }
        session.hub.settle_rereads();
        abandon(&engine, &session, id, p.txid());
        assert_eq!(
            listed(&engine, &session, id, &p),
            [TxStatusKind::Abandoned],
            "restarted {restarted}"
        );
        assert!(!goes(&engine, &session, &psbt), "restarted {restarted}");
    }
}

/// A PSBT of a coin a block spent with another payment is handed on once. Where the
/// network refuses it, it does not show as sent, and a payment out of its block stays as
/// it was.
#[test]
fn a_psbt_of_a_spent_coin_the_network_refuses_does_not_show_as_sent() {
    for listed_before in [false, true] {
        let (_dir, engine, session, id, paid) = funded_wallet_and_funding();
        let coin = OutPoint::new(paid.txid(), 0);
        let (psbt, p) = signed_by(&engine, &session, &[(id, &paid, 0)], COIN - 1_000);
        if listed_before {
            out_of_their_block(&engine, &session, &[id], std::slice::from_ref(&p));
        }
        let other = spend_of(coin, vec![(elsewhere(), COIN / 2)]);
        mined(&engine, &session, id, TIP + 1, vec![other]);
        let before = listed(&engine, &session, id, &p);
        let refusal = BroadcastError::Rejected {
            reason: "bad-txns-inputs-missingorspent".into(),
        };
        install_broadcaster(&session, id, Err(refusal));
        let refused = engine.block_on(session.broadcast_psbt(psbt));
        assert!(
            matches!(
                refused,
                Err(EngineError::Psbt(PsbtFailure::BroadcastRejected { .. }))
            ),
            "{refused:?}"
        );
        assert_eq!(listed(&engine, &session, id, &p), before);
        assert!(!sent_marks(&session, id).contains(&p.txid()));
        assert_eq!(balances(&session, id).total, 11 * COIN);
        assert!(!spendable(&engine, &session, id, coin));
    }
}

/// A PSBT that was abandoned and is sent once more waits, unless it never left again.
#[test]
fn a_psbt_sent_again_after_an_abandon_waits_unless_it_never_left() {
    let maybe = || BroadcastError::MaybeSent {
        reason: "no answer".into(),
    };
    let never = || BroadcastError::Rejected {
        reason: "txn-mempool-conflict".into(),
    };
    for (outcome, waits) in [(Ok(()), true), (Err(maybe()), true), (Err(never()), false)] {
        let case = format!("{outcome:?}");
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let (signed, coin) = signed_psbt_spending(&engine, &session, id, &paid, 0);
        install_broadcaster(&session, id, Ok(()));
        let txid = (engine.block_on(session.broadcast_psbt(signed.clone()))).unwrap();
        let session = reopen(&engine, session);
        abandon(&engine, &session, id, txid);
        for height in FUNDED_AT..=TIP {
            let txs = match height {
                FUNDED_AT => vec![foreign(), paid.clone()],
                _ => vec![foreign()],
            };
            mined(&engine, &session, id, height, txs);
        }
        let mut session = reopen(&engine, session);
        let status = |session: &Arc<NetworkSession>| {
            let rows = rows(&engine, session, id);
            rows.into_iter()
                .find(|r| r.0 == txid.to_string())
                .map(|r| r.1)
        };
        assert_eq!(status(&session), Some(TxStatusKind::Abandoned), "{case}");
        assert!(spendable(&engine, &session, id, coin), "{case}");
        released(&engine, &session, id, coin);
        let all = balances(&session, id).total;
        install_broadcaster(&session, id, outcome);
        let sent = engine.block_on(session.broadcast_psbt(signed));
        assert_eq!(sent.is_ok(), case == "Ok(())", "{case}: {sent:?}");
        for when in ["sent again", "a start", "another start"] {
            session.hub.settle_rereads();
            let (row, held) = match waits {
                true => (TxStatusKind::Unconfirmed, COIN),
                false => (TxStatusKind::Abandoned, 0),
            };
            assert_eq!(status(&session), Some(row), "{case}: {when}");
            assert_eq!(balances(&session, id).total, all - held, "{case}: {when}");
            assert_eq!(
                spendable(&engine, &session, id, coin),
                !waits,
                "{case}: {when}"
            );
            session = reopen(&engine, session);
        }
    }
}

/// Sent again after an abandon with no answer, the same PSBT can be sent once more. Another one
/// of its coin can't, nor can it once it was abandoned again.
#[test]
fn a_psbt_with_no_answer_can_be_sent_once_more() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let (signed, coin) = signed_psbt_spending(&engine, &session, id, &paid, 0);
    let (other, _) = signed_psbt_with_fee(&engine, &session, id, &paid, 0, 2_000);
    install_broadcaster(&session, id, Ok(()));
    let txid = (engine.block_on(session.broadcast_psbt(signed.clone()))).unwrap();
    let session = reopen(&engine, session);
    abandon(&engine, &session, id, txid);
    for height in FUNDED_AT..=TIP {
        let txs = match height {
            FUNDED_AT => vec![foreign(), paid.clone()],
            _ => vec![foreign()],
        };
        mined(&engine, &session, id, height, txs);
    }
    let session = reopen(&engine, session);
    released(&engine, &session, id, coin);
    let send = |psbt: &PartiallySignedTransaction, answer: bool| {
        let unknown = BroadcastError::MaybeSent {
            reason: "no answer".into(),
        };
        install_broadcaster(&session, id, answer.then_some(()).ok_or(unknown));
        let sent = engine.block_on(session.broadcast_psbt(psbt.clone()));
        session.hub.settle_rereads();
        sent
    };
    let unknown = |sent: &Result<Txid, EngineError>| {
        matches!(
            sent,
            Err(EngineError::Psbt(PsbtFailure::BroadcastUnknown { .. }))
        )
    };
    assert!(unknown(&send(&signed, false)));
    let refused = send(&other, true);
    assert!(refused.is_err() && !unknown(&refused), "{refused:?}");
    assert!(unknown(&send(&signed, false)));
    assert_eq!(send(&signed, true).unwrap(), txid);
    abandon(&engine, &session, id, txid);
    let refused = send(&signed, true);
    assert!(refused.is_err() && !unknown(&refused), "{refused:?}");
}
