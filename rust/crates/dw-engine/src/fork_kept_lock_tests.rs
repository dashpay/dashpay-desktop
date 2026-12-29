//! #1047: a payment's verified InstantSend lock is heard before the payment
//! itself, which the wallet first sees in a block with no ChainLock. A fork
//! takes that block away, and key-wallet (which never recorded the lock)
//! removes the payment and gives its coin back. The payment stays pending
//! and locked in Activity, Abandon refuses it, and the coin it spends is
//! neither offered, nor counted, nor taken by Max until the payment is
//! mined again.

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::{InstantLock, OutPoint, Transaction, Txid};

use super::own_spend_disk_tests::{
    Accept, COIN, COINS, FUNDED_AT, TIP, coins, foreign, fresh_address, funding, prepare, rival,
    second_wallet, send, sent_marks, spendable, spendable_for, start_offline_spv, wait_stored,
};
use super::{balances, deliver, engine_wallet, mempool, mined, reopen, rows};
use crate::history::TxStatusKind;
use crate::send::CoinSource;
use crate::session::NetworkSession;
use crate::tx_actions::TxActionRefusal;
use crate::{CoinFilter, Engine, EngineError, WalletId};

/// The phrase of [`second_wallet`].
const RECIPIENT_PHRASE: &str =
    "legal winner thank year wave sausage worth useful legal winner thank yellow";

/// What P pays someone else.
const PAID_OUT: u64 = COIN * 2 / 5;
/// P's change.
const CHANGE: u64 = COIN / 2;

/// A wallet of twelve one-DASH coins, and P: a payment of coin `a` made
/// on another device, paying someone else and the wallet change.
struct Scenario {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    a: OutPoint,
    p: Transaction,
    a_owner: dashcore::Address,
}

fn scenario() -> Scenario {
    let (s, paid) = before_funding();
    s.fund(paid);
    s
}

fn before_funding() -> (Scenario, Transaction) {
    let (dir, engine, session, id) = engine_wallet();
    let addresses: Vec<_> = (0..COINS)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let paid = funding(7, &addresses, COIN);
    let a = OutPoint::new(paid.txid(), 0);
    let change = fresh_address(&engine, &session, id).script_pubkey();
    let p = super::spend_of(a, vec![(super::elsewhere(), PAID_OUT), (change, CHANGE)]);
    let s = Scenario {
        _dir: dir,
        engine,
        session,
        id,
        a,
        p,
        a_owner: addresses[0].clone(),
    };
    (s, paid)
}

impl Scenario {
    fn fund(&self, funding: Transaction) {
        mined(
            &self.engine,
            &self.session,
            self.id,
            FUNDED_AT,
            vec![funding],
        );
        mined(&self.engine, &self.session, self.id, TIP, vec![foreign()]);
    }

    fn lock(&self) -> InstantLock {
        InstantLock {
            txid: self.p.txid(),
            inputs: self.p.input.iter().map(|i| i.previous_output).collect(),
            ..InstantLock::default()
        }
    }

    /// SPV verifies P's lock without handing P to the wallet's mempool.
    fn hear_lock(&self) {
        self.hear_verified_lock(self.lock());
    }

    fn hear_verified_lock(&self, instant_lock: InstantLock) {
        use dash_spv::EventHandler;
        self.session
            .hub
            .on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
                instant_lock,
                validated: true,
            });
    }

    fn overflow_early_locks(&self) {
        use dash_spv::EventHandler;
        for n in 0..=crate::history::EARLY_LOCK_LIMIT {
            let mut id = [0xa5; 32];
            id[..4].copy_from_slice(&(n as u32).to_le_bytes());
            self.session
                .hub
                .on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
                    instant_lock: InstantLock {
                        txid: Txid::from_byte_array(id),
                        ..InstantLock::default()
                    },
                    validated: true,
                });
        }
    }

    /// P is mined at `TIP + 1`.
    fn mined(&self) {
        mined(
            &self.engine,
            &self.session,
            self.id,
            TIP + 1,
            vec![self.p.clone()],
        );
    }

    /// A fork takes the block at `TIP + 1` away, and the hub hears it.
    fn fork(&self) {
        self.fork_above(TIP);
    }

    /// A fork takes the blocks above `height` away, and the hub hears it.
    fn fork_above(&self, height: u32) {
        let heard = self.session.hub.truncations();
        deliver(&self.engine, &self.session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(height).unwrap();
            })
        });
        assert!(
            self.session.hub.truncations() > heard,
            "the hub heard the fork"
        );
    }

    fn truncate_silently(&self) -> Vec<platform_wallet::key_wallet_manager::WalletEvent> {
        self.truncate_silently_after(|| {})
    }

    fn truncate_silently_after(
        &self,
        before: impl FnOnce(),
    ) -> Vec<platform_wallet::key_wallet_manager::WalletEvent> {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let manager = self.session.manager().unwrap();
        let reconciles = std::mem::take(&mut *self.session.hub.reconciles.lock().unwrap());
        self.engine.block_on(async {
            for reconcile in reconciles {
                reconcile.await.unwrap();
            }
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            before();
            let mut events = wm.subscribe_events();
            wm.truncate_above(TIP).unwrap();
            std::iter::from_fn(|| events.try_recv().ok()).collect()
        })
    }

    fn detect_fork(&self) -> Vec<platform_wallet::key_wallet_manager::WalletEvent> {
        self.detect_fork_after(|| {})
    }

    fn detect_fork_after(
        &self,
        before: impl FnOnce(),
    ) -> Vec<platform_wallet::key_wallet_manager::WalletEvent> {
        let events = self.truncate_silently_after(before);
        let manager = self.session.manager().unwrap();
        self.engine
            .block_on(self.session.refresh_wallet_state(&manager, self.id));
        self.session.hub.settle_rereads();
        events
    }

    fn reopen(self) -> Self {
        let session = reopen(&self.engine, self.session);
        Self { session, ..self }
    }

    fn row(&self) -> Option<(TxStatusKind, bool, i64)> {
        let txid = self.p.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter())
            .find(|r| r.0 == txid)
            .map(|r| (r.1, r.2, r.3))
    }

    fn assert_abandon_refused(&self, refusal: TxActionRefusal) {
        start_offline_spv(&self.engine, &self.session);
        let result = self
            .engine
            .block_on(self.session.abandon_transaction(self.id, self.p.txid()));
        assert!(
            matches!(
                result,
                Err(EngineError::TxActionRefused(reason)) if reason == refusal
            ),
            "Abandon refuses P: {result:?}"
        );
    }

    /// Key-wallet holds `a` unspent.
    fn a_held(&self) -> bool {
        (coins(&self.engine, &self.session, self.id).iter()).any(|(o, _)| *o == self.a)
    }

    /// The coin list shows `a`, locked or not.
    fn a_listed(&self) -> bool {
        let filter = CoinFilter {
            include_locked: true,
            ..CoinFilter::default()
        };
        let rows = (self.engine)
            .block_on(self.session.utxos(self.id, filter))
            .unwrap();
        rows.iter().any(|r| r.outpoint == self.a)
    }

    /// Send's Max: the available amount and the coins a payment of it with
    /// the fee taken from it spends.
    fn max(&self) -> (u64, BTreeSet<OutPoint>) {
        let fee = crate::send::FeeMode::PerKb(1_000);
        let available = (self.engine)
            .block_on(self.session.max_spendable(self.id, CoinSource::Any, fee))
            .unwrap();
        let (_draft, prepared) = prepare(
            &self.engine,
            &self.session,
            self.id,
            CoinSource::Any,
            available,
            true,
            &Arc::new(Accept::default()),
        );
        let inputs = (prepared.unwrap().summary().inputs.iter())
            .map(|i| i.outpoint)
            .collect();
        (available, inputs)
    }

    /// After the fork: P shows pending and locked, Abandon refuses it, and
    /// `a`, which key-wallet gave back, is neither offered, listed,
    /// counted nor taken by Max.
    fn assert_kept(&self, locked: bool, refusal: TxActionRefusal) {
        assert!(self.a_held(), "key-wallet gave a back: {:?}", self.p.txid());
        self.assert_replaced(locked);
        self.assert_abandon_refused(refusal);
    }

    /// P shows pending, and `a` is neither offered, listed, counted nor taken by
    /// Max.
    fn assert_replaced(&self, locked: bool) {
        let b = balances(&self.session, self.id);
        let (available, inputs) = self.max();
        let spendable = spendable(&self.engine, &self.session, self.id, self.a);
        let listed = self.a_listed();
        assert_eq!(
            (
                self.row(),
                (b.total, b.confirmed, b.unconfirmed),
                (listed, spendable),
                (available, inputs.len(), inputs.contains(&self.a)),
            ),
            (
                Some((
                    TxStatusKind::Unconfirmed,
                    locked,
                    CHANGE as i64 - COIN as i64
                )),
                (11 * COIN, 11 * COIN, 0),
                (false, false),
                (11 * COIN, 11, false),
            ),
            "Activity, balance, coin control and Max after the fork"
        );
    }

    /// #1219: after a restart P, whose record the store kept in the block
    /// the fork took away, lists pending and locked as it did before the
    /// restart; Abandon refuses it, `a` is not offered, and P's change is
    /// withheld until a block holds P again.
    fn assert_restarted_out_of_the_replaced_block(&self) {
        let change = (self.p.output.iter())
            .rposition(|o| o.value != PAID_OUT)
            .unwrap();
        let change = OutPoint::new(self.p.txid(), change as u32);
        let b = balances(&self.session, self.id);
        assert!(
            matches!(self.row(), Some((TxStatusKind::Unconfirmed, true, _))),
            "{:?}",
            self.row()
        );
        assert_eq!(
            (b.total, b.confirmed, b.unconfirmed),
            (11 * COIN, 11 * COIN, 0)
        );
        assert!(!spendable(&self.engine, &self.session, self.id, self.a));
        assert!(!spendable_for(
            &self.engine,
            &self.session,
            self.id,
            change,
            1_000
        ));
        self.assert_abandon_refused(TxActionRefusal::InstantLocked);
    }

    /// SPV verifies the lock of a child that spends `coin` to someone else
    /// and that no wallet records.
    fn hear_child_lock(&self, coin: OutPoint) -> Txid {
        let child = super::spend_of(coin, vec![(super::elsewhere(), COIN / 8)]);
        self.hear_verified_lock(InstantLock {
            txid: child.txid(),
            inputs: vec![coin],
            ..InstantLock::default()
        });
        child.txid()
    }

    /// The wallet's own spend of `from`'s output `vout` to its fresh
    /// change address, signed by the wallet.
    fn own_spend(&self, from: &Transaction, vout: u32, value: u64) -> Transaction {
        let owner = dashcore::Address::from_script(
            &from.output[vout as usize].script_pubkey,
            dashcore::Network::Regtest,
        )
        .unwrap();
        let change = fresh_address(&self.engine, &self.session, self.id).script_pubkey();
        let tx = super::spend_of(OutPoint::new(from.txid(), vout), vec![(change, value)]);
        super::signed_by_wallet(&self.engine, &self.session, self.id, &owner, tx)
    }

    /// P signed by the wallet, as its other device signs it.
    fn signed_p(mut self) -> Self {
        let p = self.p.clone();
        self.p = super::signed_by_wallet(&self.engine, &self.session, self.id, &self.a_owner, p);
        self
    }

    fn assert_fork_holds_funding_coin(&self) {
        let b = balances(&self.session, self.id);
        let (max, inputs) = self.max();
        assert_eq!(
            (
                b.total,
                b.confirmed,
                b.withheld,
                max,
                inputs.len(),
                inputs.contains(&self.a),
                self.a_listed(),
                spendable(&self.engine, &self.session, self.id, self.a)
            ),
            (11 * COIN, 11 * COIN, 0, 11 * COIN, 11, false, false, false),
            "balance, Max, Send selection and coin control after the fork"
        );
        assert!(
            !self
                .session
                .hub
                .wallet_state(&self.id)
                .unwrap()
                .excluded
                .waiting()
                .contains(&self.a)
        );
    }
}

impl Scenario {
    /// A fork takes P's block away with no wallet event reaching the hub,
    /// key-wallet scans back past P's height, and a payment of one more
    /// coin in the next block sends the hub a balance snapshot. A balance read
    /// again or a reconcile, before that block or from its events, may have
    /// the hub find the fork itself, or not yet (#1355): the history shows P
    /// in its block or, when the engine has noticed the fork, back in the
    /// mempool, and `a` is held either way. Returns, for P back in the
    /// mempool, whether it is locked.
    fn silent_fork_caught_up(&self) -> Option<bool> {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let manager = self.session.manager().unwrap();
        self.engine.block_on(async {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            wm.truncate_above(TIP).unwrap();
            wm.update_wallet_last_processed_height(&self.id.0, TIP + 1);
        });
        assert!(self.a_held(), "key-wallet gave a back");
        let to = fresh_address(&self.engine, &self.session, self.id);
        let payment = funding(8, &[to], COIN);
        mined(&self.engine, &self.session, self.id, TIP + 2, vec![payment]);
        super::own_spend_balance_tests::reconciles_done(&self.engine, &self.session);
        self.session.hub.settle_rereads();
        let entry = (self.session.hub.history.get(&self.id, &self.p.txid())).unwrap();
        let back =
            (entry.context.block_info().is_none()).then(|| crate::history::instant_locked(&entry));
        eprintln!("silent fork caught up: P back in the mempool, locked: {back:?}");
        back
    }

    /// Key-wallet holds `a` unspent, and `coins` coins besides it count:
    /// `a` is neither counted, offered, listed nor taken by Max.
    fn assert_a_held_out(&self, coins: u64) {
        assert!(self.a_held(), "key-wallet holds a");
        self.session.hub.settle_rereads();
        let b = balances(&self.session, self.id);
        let (max, inputs) = self.max();
        assert_eq!(
            (
                (b.total, b.confirmed),
                (max, inputs.len() as u64, inputs.contains(&self.a)),
                self.a_listed(),
                spendable(&self.engine, &self.session, self.id, self.a)
            ),
            (
                (coins * COIN, coins * COIN),
                (coins * COIN, coins, false),
                false,
                false
            ),
            "balance, Max, coin control and Send"
        );
    }
}

/// #1186: P's verified lock comes before key-wallet processes P. Coin `a`
/// is held out until key-wallet records P, and then a send goes ahead.
#[test]
fn a_lock_before_its_payment_holds_the_coin_until_the_wallet_records_it() {
    let (mut s, paid) = before_funding();
    let owner =
        dashcore::Address::from_script(&paid.output[0].script_pubkey, dashcore::Network::Regtest)
            .unwrap();
    s.fund(paid);
    s.p = super::signed_by_wallet(&s.engine, &s.session, s.id, &owner, s.p.clone());
    s.hear_lock();
    assert!(s.session.hub.history.get(&s.id, &s.p.txid()).is_none());
    s.assert_a_held_out(11);

    mempool(&s.engine, &s.session, s.id, &s.p);
    s.session.hub.settle_rereads();
    assert!(!s.a_held(), "P spends a");
    let b = balances(&s.session, s.id);
    let excluded = s.session.hub.wallet_state(&s.id).unwrap().excluded;
    assert_eq!(
        (b.total, b.confirmed, excluded.total()),
        (11 * COIN + CHANGE, 11 * COIN, 0)
    );
    let sent = send(&s.engine, &s.session, s.id, CoinSource::Any, COIN, false);
    assert!(sent.input.iter().all(|i| i.previous_output != s.a));
}

/// #1186: a fork key-wallet scanned past without the hub hearing it
/// leaves P in its block in the history while key-wallet gives `a` back.
/// The next balance snapshot does not count it.
#[test]
fn a_locked_payment_still_mined_in_the_history_holds_its_restored_coin() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    let back = s.silent_fork_caught_up();
    assert_ne!(
        back,
        Some(false),
        "P back in the mempool keeps the lock heard"
    );
    s.assert_a_held_out(12);
}

/// #1186: the same with no lock heard for P once the lock buffer has
/// evicted evidence: P may have been locked.
#[test]
fn an_evicted_buffer_holds_a_restored_coin_of_a_payment_still_mined() {
    let (s, funding) = before_funding();
    for n in 0..=crate::history::EARLY_LOCK_LIMIT as u32 {
        let mut id = [0x5a; 32];
        id[..4].copy_from_slice(&n.to_le_bytes());
        s.hear_verified_lock(InstantLock {
            txid: Txid::from_byte_array(id),
            ..InstantLock::default()
        });
    }
    s.fund(funding);
    s.mined();
    s.silent_fork_caught_up();
    s.assert_a_held_out(12);
}

fn assert_forked_parent_protected(child_mined: bool) {
    let s = scenario();
    let change = OutPoint::new(s.p.txid(), 1);
    let child = super::spend_of(change, vec![(super::elsewhere(), CHANGE / 2)]);
    let child_id = child.txid();
    let mut payments = vec![s.p.clone()];
    if child_mined {
        payments.push(child);
    }
    mined(&s.engine, &s.session, s.id, TIP + 1, payments.clone());
    s.hear_verified_lock(InstantLock {
        txid: child_id,
        inputs: vec![change],
        ..InstantLock::default()
    });
    assert!(!s.a_held());
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the parent's funding coin");
    let history = &s.session.hub.history;
    match history.get(&s.id, &child_id) {
        Some(entry) => {
            assert!(child_mined && entry.context.block_info().is_none());
            assert!(crate::history::instant_locked(&entry));
        }
        None => assert!(!child_mined),
    }
    assert!(history.read_wallet(&s.id, |h| !h.session_locks.contains(&s.p.txid())));

    s.assert_fork_holds_funding_coin();

    mined(&s.engine, &s.session, s.id, TIP + 1, payments);
    assert!(!s.a_held(), "the parent spends its coin again");
    assert!(matches!(s.row(), Some((status, false, _)) if status != TxStatusKind::Unconfirmed));
}

#[test]
fn a_locked_child_keeps_its_forked_parents_funding_coin_unavailable() {
    assert_forked_parent_protected(true);
}

#[test]
fn a_lock_without_a_child_record_keeps_its_forked_parents_coin_unavailable() {
    assert_forked_parent_protected(false);
}

#[test]
fn a_child_lock_through_a_pending_parent_protects_its_forked_grandparent() {
    let s = scenario();
    s.mined();
    let owner =
        dashcore::Address::from_script(&s.p.output[1].script_pubkey, dashcore::Network::Regtest)
            .unwrap();
    let change = fresh_address(&s.engine, &s.session, s.id).script_pubkey();
    let parent = super::spend_of(OutPoint::new(s.p.txid(), 1), vec![(change, CHANGE / 2)]);
    let parent = super::signed_by_wallet(&s.engine, &s.session, s.id, &owner, parent);
    mempool(&s.engine, &s.session, s.id, &parent);
    let change = OutPoint::new(parent.txid(), 0);
    let child = super::spend_of(change, vec![(super::elsewhere(), CHANGE / 4)]);
    s.hear_verified_lock(InstantLock {
        txid: child.txid(),
        inputs: vec![change],
        ..InstantLock::default()
    });
    let history = &s.session.hub.history;
    assert!(history.get(&s.id, &child.txid()).is_none());
    assert!(!s.a_held());
    let before = balances(&s.session, s.id);
    let (max_before, inputs_before) = s.max();

    s.fork();
    s.session.hub.settle_rereads();
    assert!(
        s.a_held(),
        "key-wallet restored the grandparent's funding coin"
    );
    assert!(
        history
            .get(&s.id, &parent.txid())
            .is_some_and(|entry| { entry.context.block_info().is_none() && !entry.is_abandoned() })
    );
    let after = balances(&s.session, s.id);
    let (max, inputs) = s.max();
    assert_eq!(
        (
            after.confirmed,
            max,
            inputs,
            s.a_listed(),
            spendable(&s.engine, &s.session, s.id, s.a)
        ),
        (before.confirmed, max_before, inputs_before, false, false),
        "balance, Max, Send selection and coin control after the fork"
    );
}

#[test]
fn a_child_lock_in_another_wallet_protects_the_senders_forked_input() {
    let s = scenario();
    let recipient = second_wallet(&s.engine, &s.session);
    let script = fresh_address(&s.engine, &s.session, recipient).script_pubkey();
    let payment = super::spend_of(s.a, vec![(script, PAID_OUT)]);
    let sent = OutPoint::new(payment.txid(), 0);
    mined(&s.engine, &s.session, s.id, TIP + 1, vec![payment.clone()]);
    mined(&s.engine, &s.session, recipient, TIP + 1, vec![payment]);
    assert!(!s.a_held());

    let child = super::spend_of(sent, vec![(super::elsewhere(), PAID_OUT / 2)]);
    s.hear_verified_lock(InstantLock {
        txid: child.txid(),
        inputs: vec![sent],
        ..InstantLock::default()
    });
    let history = &s.session.hub.history;
    // The sender holds the payment whose output the lock names.
    for id in [recipient, s.id] {
        assert!(history.read_wallet(&id, |h| h.session_locks.contains(&child.txid())));
    }

    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the sender's funding coin");
    s.assert_fork_holds_funding_coin();
}

/// P and C, its child spending P's change, are mined and forked out before
/// any lock is heard; C's lock verifies afterward.
fn forked_parent_and_late_locked_child(s: &Scenario) -> Transaction {
    let change = OutPoint::new(s.p.txid(), 1);
    let child = super::spend_of(change, vec![(super::elsewhere(), CHANGE / 2)]);
    let payments = vec![s.p.clone(), child.clone()];
    mined(&s.engine, &s.session, s.id, TIP + 1, payments);
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the parent's funding coin");
    assert!(!s.max().1.contains(&s.a));
    s.hear_verified_lock(InstantLock {
        txid: child.txid(),
        inputs: vec![change],
        ..InstantLock::default()
    });
    s.session.hub.settle_rereads();
    child
}

fn child_row(s: &Scenario, child: &Transaction) -> Option<(TxStatusKind, bool)> {
    let txid = child.txid().to_string();
    (rows(&s.engine, &s.session, s.id).into_iter())
        .find(|r| r.0 == txid)
        .map(|r| (r.1, r.2))
}

#[test]
fn a_child_recovered_by_a_late_lock_keeps_its_forked_parents_funding_coin_unavailable() {
    let s = scenario();
    let child = forked_parent_and_late_locked_child(&s);
    assert_eq!(
        child_row(&s, &child),
        Some((TxStatusKind::Unconfirmed, true))
    );
    s.assert_fork_holds_funding_coin();
}

#[test]
fn a_child_recovered_by_a_late_lock_stays_locked_across_a_later_fork() {
    let s = scenario();
    let child = forked_parent_and_late_locked_child(&s);
    s.overflow_early_locks();
    mined(
        &s.engine,
        &s.session,
        s.id,
        TIP + 1,
        vec![s.p.clone(), child.clone()],
    );
    assert!(!s.a_held(), "the parent spends its coin again");
    s.fork();
    assert_eq!(
        child_row(&s, &child),
        Some((TxStatusKind::Unconfirmed, true))
    );
    s.assert_fork_holds_funding_coin();
}

fn assert_recordless_child_protects_pending_parent(buffered: bool) {
    let (mut s, funding) = before_funding();
    s.fund(funding.clone());
    s.p = rival(&s.engine, &s.session, s.id, &funding, 0);
    let change = OutPoint::new(s.p.txid(), 1);
    let child_id = super::spend_of(change, vec![(super::elsewhere(), CHANGE / 2)]).txid();
    let lock = InstantLock {
        txid: child_id,
        inputs: vec![change],
        ..InstantLock::default()
    };
    if buffered {
        s.hear_verified_lock(lock.clone());
    }
    mempool(&s.engine, &s.session, s.id, &s.p);
    if !buffered {
        s.hear_verified_lock(lock);
    }
    assert!(s.session.hub.history.get(&s.id, &child_id).is_none());
    assert!(matches!(
        s.row(),
        Some((TxStatusKind::Unconfirmed, false, _))
    ));
    let (max_before, inputs_before) = s.max();
    start_offline_spv(&s.engine, &s.session);

    let abandon = || {
        s.engine
            .block_on(s.session.abandon_transaction(s.id, s.p.txid()))
    };
    let remove = || s.engine.block_on(s.session.drop_unconfirmed(Some(s.id)));
    let (abandoned, removed) = if buffered {
        let removed = remove();
        (abandon(), removed)
    } else {
        (abandon(), remove())
    };
    assert!(
        matches!(
            abandoned,
            Err(EngineError::TxActionRefused(
                TxActionRefusal::SettledDescendant
            ))
        ) && matches!(removed, Ok(0)),
        "recordless child lock protects P: Abandon {abandoned:?}, Remove Unconfirmed {removed:?}"
    );
    assert!(matches!(
        s.row(),
        Some((TxStatusKind::Unconfirmed, false, _))
    ));
    let (max, inputs) = s.max();
    assert_eq!(balances(&s.session, s.id).confirmed, 11 * COIN);
    assert_eq!((max, &inputs), (max_before, &inputs_before));
    assert!(!inputs.contains(&s.a));
    assert!(!s.a_listed());
    assert!(!spendable(&s.engine, &s.session, s.id, s.a));
}

#[test]
fn a_live_lock_without_a_child_record_protects_its_pending_parent() {
    assert_recordless_child_protects_pending_parent(false);
}

#[test]
fn a_buffered_lock_without_a_child_record_protects_its_pending_parent() {
    assert_recordless_child_protects_pending_parent(true);
}

/// The issue's Desktop test: lock first, then the payment in a block
/// without a ChainLock, then a fork below that block. Once the payment is
/// mined again the hold ends and its change counts.
#[test]
fn a_locked_payment_a_fork_removed_stays_pending_and_keeps_its_coin_spent() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    assert!(!s.a_held(), "P spends a");
    s.fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);

    s.mined();
    assert!(!s.a_held(), "mined again, P spends a");
    assert!(matches!(s.row(), Some((k, _, _)) if k != TxStatusKind::Unconfirmed));
    let b = balances(&s.session, s.id);
    assert_eq!(b.total, 11 * COIN + CHANGE, "P's change counts: {b:?}");
    let change = OutPoint::new(s.p.txid(), 1);
    assert!(spendable_for(
        &s.engine,
        &s.session,
        s.id,
        change,
        CHANGE / 2
    ));
}

/// The same, with the lock heard only after the payment's block: the
/// history then holds the payment in a block, so it marks nothing, yet
/// keeps the lock for a fork.
#[test]
fn a_lock_heard_after_the_block_keeps_the_payment_across_a_fork() {
    let s = scenario();
    s.mined();
    s.hear_lock();
    s.fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn a_lock_heard_before_scanning_its_funding_parent_keeps_the_payment_across_a_fork() {
    let (s, funding) = before_funding();
    s.hear_lock();
    s.fund(funding);
    s.mined();
    s.fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn a_wallet_that_learns_an_input_after_the_lock_match_still_keeps_the_lock() {
    let (s, funding) = before_funding();
    let history = &s.session.hub.history;
    let lock = s.lock();
    let (reached, matched) = std::sync::mpsc::channel();
    let (resume, release) = std::sync::mpsc::channel();
    *history.pause_after_lock_match.lock().unwrap() = Some((reached, release));
    std::thread::scope(|scope| {
        let hearing = scope.spawn(|| {
            history.note_instant_lock(&lock.txid, Some(&lock.inputs), |_| false, |_| false)
        });
        let signal = resume;
        matched
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        s.fund(funding);
        assert!(history.read_wallet(&s.id, |h| h.session_locks.contains(&lock.txid)));
        signal.send(()).unwrap();
        assert!(hearing.join().unwrap().0.is_empty());
    });
    s.mined();
    s.fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn a_lock_match_racing_with_a_fork_keeps_the_payment_across_the_fork() {
    let s = scenario();
    s.mined();
    let history = &s.session.hub.history;
    let lock = s.lock();
    let (reached, matched) = std::sync::mpsc::channel();
    let (resume, release) = std::sync::mpsc::channel();
    *history.pause_after_lock_match.lock().unwrap() = Some((reached, release));
    std::thread::scope(|scope| {
        let hearing = scope.spawn(|| {
            history.note_instant_lock(&lock.txid, Some(&lock.inputs), |_| false, |_| false)
        });
        matched
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        s.fork();
        resume.send(()).unwrap();
        hearing.join().unwrap();
    });
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn an_evicted_lock_still_holds_its_input_when_the_wallet_later_forks() {
    let (s, funding) = before_funding();
    s.hear_lock();
    s.overflow_early_locks();
    s.fund(funding);
    s.mined();
    s.fork();
    s.assert_kept(false, TxActionRefusal::RescanFirst);
}

#[test]
fn a_buffered_lock_is_matched_only_to_the_wallet_that_owns_its_input() {
    let (s, funding) = before_funding();
    let other = second_wallet(&s.engine, &s.session);
    s.hear_lock();
    let holds_lock = |id| {
        s.session
            .hub
            .history
            .read_wallet(&id, |h| h.session_locks.contains(&s.p.txid()))
    };
    assert!(!holds_lock(s.id));
    assert!(!holds_lock(other));
    s.fund(funding);
    assert!(holds_lock(s.id));
    assert!(!holds_lock(other));
}

#[test]
fn loading_a_wallet_matches_buffered_locks_to_its_stored_outputs() {
    let (s, funding) = before_funding();
    let parent = funding.txid();
    s.fund(funding);
    wait_stored(&s.session, s.id, &[parent]);
    s.engine.block_on(s.session.unload_wallet(s.id)).unwrap();
    s.hear_lock();
    s.engine.block_on(s.session.load_wallet(s.id)).unwrap();
    assert!(
        s.session
            .hub
            .history
            .read_wallet(&s.id, |h| h.session_locks.contains(&s.p.txid()))
    );
}

fn unrecorded_spender(hear_lock: bool) -> Scenario {
    let (mut s, funding) = before_funding();
    s.p.output.truncate(1);
    if hear_lock {
        s.hear_lock();
    }
    s.mined();
    s.fund(funding);
    // The spend was observed before funding, and its block never replayed.
    assert_eq!(s.row(), None);
    assert!(!s.a_held());
    assert_eq!(balances(&s.session, s.id).confirmed, 11 * COIN);
    s
}

fn assert_restored_input(s: &Scenario, held: bool) {
    assert_eq!(s.row(), None);
    assert_input_restored(s, held);
}

fn assert_input_restored(s: &Scenario, held: bool) {
    assert!(s.a_held(), "key-wallet restored the input");
    let (available, inputs) = s.max();
    let expected = if held { 11 * COIN } else { 12 * COIN };
    assert_eq!(
        (
            balances(&s.session, s.id).confirmed,
            available,
            inputs.contains(&s.a),
            s.a_listed(),
            spendable(&s.engine, &s.session, s.id, s.a),
        ),
        (expected, expected, !held, !held, !held),
    );
}

#[test]
fn a_fork_holds_the_coin_restored_for_an_unrecorded_locked_spender() {
    let s = unrecorded_spender(true);
    s.fork();
    assert_restored_input(&s, true);
}

#[test]
fn a_fork_detected_without_an_event_holds_the_unrecorded_locked_spenders_input() {
    let s = unrecorded_spender(true);
    s.detect_fork();
    assert_restored_input(&s, true);
}

#[test]
fn max_reconciles_a_silent_fork_before_offering_coins() {
    let s = unrecorded_spender(true);
    s.truncate_silently();
    let count = s.session.hub.truncations();
    let max = s
        .engine
        .block_on(s.session.max_spendable(
            s.id,
            CoinSource::Any,
            crate::send::FeeMode::PerKb(1_000),
        ))
        .unwrap();
    assert_eq!(max, 11 * COIN);
    assert!(s.session.hub.truncations() > count);
}

#[test]
fn coin_control_reconciles_a_silent_fork_before_listing_coins() {
    let s = unrecorded_spender(true);
    s.truncate_silently();
    let count = s.session.hub.truncations();
    assert!(!s.a_listed());
    assert!(s.session.hub.truncations() > count);
}

#[test]
fn a_verified_lock_during_detection_holds_an_unrecorded_spenders_input() {
    use std::sync::Barrier;

    let s = unrecorded_spender(false);
    let reached = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    *s.session.hub.pause_truncation.lock().unwrap() =
        Some((Arc::clone(&reached), Arc::clone(&release)));

    std::thread::scope(|scope| {
        let detecting = scope.spawn(|| s.detect_fork());
        reached.wait();
        s.hear_lock();
        release.wait();
        detecting.join().unwrap();
    });

    assert_restored_input(&s, true);
}

#[test]
fn a_verified_lock_after_detection_holds_an_unrecorded_spenders_input() {
    let s = unrecorded_spender(false);
    s.detect_fork();
    assert_restored_input(&s, false);

    s.hear_lock();
    s.session.hub.settle_rereads();
    assert_restored_input(&s, true);
}

#[test]
fn a_verified_lock_after_a_truncation_event_holds_an_unrecorded_spenders_input() {
    let s = unrecorded_spender(false);
    s.fork();
    assert_restored_input(&s, false);

    s.hear_lock();
    s.session.hub.settle_rereads();
    assert_restored_input(&s, true);
}

/// P, a spend of `a`, and its funding reach key-wallet, but Desktop has
/// processed neither record when the fork comes.
fn unrecorded_spender_before_funding_history(hear_lock: bool) -> Scenario {
    let (mut s, funding) = before_funding();
    s.p.output.truncate(1);
    if hear_lock {
        s.hear_lock();
    }
    let manager = s.session.manager().unwrap();
    let (id, p) = (s.id, s.p.clone());
    s.engine.block_on(async move {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        for (height, txs) in [
            (FUNDED_AT, vec![funding]),
            (TIP, vec![foreign()]),
            (TIP + 1, vec![p]),
        ] {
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
    // The hub has processed past the fork height, without the funding record.
    mined(&s.engine, &s.session, s.id, TIP + 2, vec![foreign()]);
    assert!(!s.a_held());
    s
}

#[test]
fn a_silent_fork_before_the_funding_record_holds_a_buffered_locks_input() {
    let s = unrecorded_spender_before_funding_history(true);
    s.detect_fork();
    assert_restored_input(&s, true);
}

#[test]
fn a_fork_event_before_the_funding_record_holds_a_buffered_locks_input() {
    let s = unrecorded_spender_before_funding_history(true);
    s.fork();
    assert_restored_input(&s, true);
}

#[test]
fn a_lock_after_a_silent_fork_before_the_funding_record_holds_its_input() {
    let s = unrecorded_spender_before_funding_history(false);
    s.detect_fork();
    s.hear_lock();
    s.session.hub.settle_rereads();
    assert_restored_input(&s, true);
}

#[test]
fn a_truncation_event_after_detection_holds_the_restored_input_after_overflow() {
    let s = unrecorded_spender(false);
    assert_eq!(s.max().0, 11 * COIN);
    s.overflow_early_locks();
    let events = s.detect_fork();
    let seen = s.session.hub.truncations();
    for event in &events {
        s.session.hub.apply_wallet_event(event);
    }
    s.session.hub.settle_rereads();
    assert_eq!(s.session.hub.truncations(), seen);
    assert_restored_input(&s, true);
}

#[test]
fn a_fork_restores_an_unrecorded_spenders_input_without_a_lock_or_overflow() {
    let s = unrecorded_spender(false);
    s.fork();
    assert_restored_input(&s, false);
}

#[test]
fn a_truncation_without_a_wallet_event_keeps_the_locked_payment() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    s.detect_fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

/// P is mined at `TIP + 1` and the hub applies the block's events, which
/// are returned so a test can deliver one again as a stale copy.
fn mined_with_events(s: &Scenario) -> Vec<platform_wallet::key_wallet_manager::WalletEvent> {
    use platform_wallet::key_wallet_manager::WalletInterface;
    let manager = s.session.manager().unwrap();
    let (id, p) = (s.id, s.p.clone());
    let events: Vec<_> = s.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let mut rx = wm.subscribe_events();
        let block = super::block_with(vec![p]);
        wm.process_block_for_wallets(&block, block.block_hash(), TIP + 1, &BTreeSet::from([id.0]))
            .await;
        wm.update_wallet_synced_height(&id.0, TIP + 1);
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    });
    for event in &events {
        s.session.hub.apply_wallet_event(event);
    }
    s.session.hub.settle_rereads();
    events
}

#[test]
fn a_block_event_still_queued_at_a_silent_fork_keeps_the_locked_payment() {
    use platform_wallet::key_wallet_manager::WalletEvent;
    let s = scenario();
    s.hear_lock();
    let events = mined_with_events(&s);
    s.detect_fork();
    s.assert_kept(true, TxActionRefusal::InstantLocked);

    let stale: Vec<_> = (events.iter())
        .filter(|e| matches!(e, WalletEvent::BlockProcessed { .. }))
        .collect();
    assert!(!stale.is_empty());
    for event in stale {
        s.session.hub.apply_wallet_event(event);
    }
    s.session.hub.settle_rereads();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

/// A payment made on another device that no verified lock named stays too: it is
/// Unconfirmed and its coin is held. Abandon is the way out.
#[test]
fn a_payment_without_a_lock_a_fork_removed_stays_unconfirmed_and_holds_its_coin() {
    let s = scenario();
    s.mined();
    s.fork();
    s.session.hub.settle_rereads();
    s.assert_replaced(false);
    start_offline_spv(&s.engine, &s.session);
    (s.engine
        .block_on(s.session.abandon_transaction(s.id, s.p.txid())))
    .unwrap();
    assert!(matches!(s.row(), Some((TxStatusKind::Abandoned, ..))));
}

/// One with a coin that is not there any more is not sent, and nothing is kept of it;
/// one planned anew is sent.
#[test]
fn a_signed_payment_is_checked_again_before_it_is_sent() {
    let cases = [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ];
    for (heard, restarted, built_on) in cases {
        let mut s = scenario();
        s.mined();
        if restarted {
            wait_stored(&s.session, s.id, &[s.p.txid()]);
            s = s.reopen();
        }
        let sent = Arc::new(Accept::default());
        let plans = |source| {
            let (engine, amount) = (&s.engine, CHANGE / 4);
            prepare(engine, &s.session, s.id, source, amount, false, &sent)
        };
        let mut change = OutPoint::new(s.p.txid(), 1);
        if built_on {
            let spend = s.own_spend(&s.p, 1, CHANGE / 2);
            mempool(&s.engine, &s.session, s.id, &spend);
            change = OutPoint::new(spend.txid(), 0);
        }
        let (draft, signed) = plans(CoinSource::Outpoints(vec![change]));
        if heard {
            s.fork();
        } else {
            s.truncate_silently();
        }
        let refused = s.engine.block_on(draft.broadcast(signed.unwrap()));
        assert!(matches!(
            refused,
            Err(EngineError::Send(crate::SendFailure::PreparedTxSpent))
        ));
        assert!(sent.0.lock().unwrap().is_empty());
        assert!(sent_marks(&s.session, s.id).is_empty());
        s.session.hub.settle_rereads();
        s.assert_replaced(false);

        let (draft, signed) = plans(CoinSource::Any);
        (s.engine.block_on(draft.broadcast(signed.unwrap()))).unwrap();
        let sent = sent.0.lock().unwrap();
        assert!(sent.len() == 1 && sent[0].input.iter().all(|i| i.previous_output != change));
    }
}

/// Nor is one with a coin of a locked payment, until the wallet has that payment again.
#[test]
fn a_signed_payment_of_a_locked_payments_change_waits_for_that_payment() {
    for (early, back) in [(true, true), (false, true), (true, false), (false, false)] {
        let case = format!("locked early {early}, back in a block {back}");
        let s = scenario().signed_p();
        s.mined();
        let sent = Arc::new(Accept::default());
        let change = OutPoint::new(s.p.txid(), 1);
        let plan = || {
            let source = CoinSource::Outpoints(vec![change]);
            prepare(
                &s.engine,
                &s.session,
                s.id,
                source,
                CHANGE / 4,
                false,
                &sent,
            )
        };
        let (draft, signed) = plan();
        if early {
            s.hear_lock();
        }
        s.fork();
        s.hear_lock();
        s.session.hub.settle_rereads();
        let row = s.row().map(|r| (r.0, r.1));
        assert_eq!(row, Some((TxStatusKind::Unconfirmed, true)), "{case}");
        let refused = s.engine.block_on(draft.broadcast(signed.unwrap()));
        assert!(
            matches!(
                refused,
                Err(EngineError::Send(crate::SendFailure::PreparedTxSpent))
            ),
            "{case}: {refused:?}"
        );
        assert!(sent.0.lock().unwrap().is_empty(), "{case}");
        if back {
            s.mined();
        } else {
            mempool(&s.engine, &s.session, s.id, &s.p);
            instant_lock_of(&s);
        }
        s.session.hub.settle_rereads();
        assert_eq!(
            balances(&s.session, s.id).total,
            11 * COIN + CHANGE,
            "{case}"
        );
        let (draft, signed) = plan();
        s.engine.block_on(draft.broadcast(signed.unwrap())).unwrap();
        assert_eq!(sent.0.lock().unwrap().len(), 1, "{case}");
    }
}

/// Key-wallet hears the lock of P.
fn instant_lock_of(s: &Scenario) {
    let (p, lock) = (s.p.clone(), s.lock());
    deliver(&s.engine, &s.session, s.id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.process_mempool_instant_send_lock(&p, lock).await;
        })
    });
}

#[test]
fn a_signed_psbt_is_checked_again_before_it_is_sent() {
    for (full, silent, again) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (false, true, true),
        (true, true, true),
        (true, false, true),
    ] {
        let case = format!("full {full}, silent {silent}, sent again {again}");
        let s = scenario().signed_p();
        s.mined();
        let change = OutPoint::new(s.p.txid(), 1);
        let spend = super::spend_of(change, vec![(super::elsewhere(), CHANGE - 1_000)]);
        let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(spend).unwrap();
        psbt.inputs[0].non_witness_utxo = Some(s.p.clone());
        let grant = s.session.vault().authorize(
            dw_vault::GrantPurpose::Spend { max_duffs: COIN },
            Some(&s.id.0),
            dw_vault::Credential::None,
        );
        let signed = s.session.sign_psbt(s.id, psbt, grant.unwrap().id);
        let signed = s.engine.block_on(signed).unwrap();
        if full {
            s.overflow_early_locks();
        }
        if silent {
            s.truncate_silently();
        } else {
            s.fork();
        }
        let manager = s.session.manager().unwrap();
        if again {
            use platform_wallet::key_wallet_manager::WalletInterface;
            s.engine.block_on(async {
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let heard = wm.process_mempool_transaction(&s.p, None).await;
                assert!(heard.is_relevant, "{case}");
            });
        }
        (s.engine).block_on(s.session.refresh_wallet_state(&manager, s.id));
        drop(manager);
        s.session.hub.settle_rereads();
        let row = s.row().map(|r| (r.0, r.1));
        assert_eq!(row, Some((TxStatusKind::Unconfirmed, false)), "{case}");
        assert_eq!(balances(&s.session, s.id).total, 11 * COIN, "{case}");
        let refused = s.engine.block_on(s.session.broadcast_psbt(signed.clone()));
        assert!(
            matches!(
                refused,
                Err(EngineError::Send(crate::SendFailure::OutpointUnavailable(coin))) if coin == change
            ),
            "{case}: {refused:?}"
        );
    }
}

#[test]
fn a_lock_verified_after_the_fork_recovers_the_payment_and_holds_its_input() {
    let s = scenario();
    s.mined();
    s.fork();
    s.session.hub.settle_rereads();
    s.assert_replaced(false);

    s.hear_lock();
    s.session.hub.settle_rereads();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn a_restart_keeps_a_forked_out_locked_payment_from_another_device_pending_and_locked() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    wait_stored(&s.session, s.id, &[s.p.txid()]);
    s.fork();
    wait_stored(&s.session, s.id, &[s.p.txid()]);
    s.reopen().assert_restarted_out_of_the_replaced_block();
}

#[test]
fn a_restart_keeps_a_forked_out_locked_local_payment_pending_and_its_sent_mark() {
    let mut s = scenario();
    s.p = send(
        &s.engine,
        &s.session,
        s.id,
        CoinSource::Outpoints(vec![s.a]),
        PAID_OUT,
        false,
    );
    s.hear_lock();
    s.mined();
    wait_stored(&s.session, s.id, &[s.p.txid()]);
    s.fork();
    wait_stored(&s.session, s.id, &[s.p.txid()]);

    let s = s.reopen();
    s.assert_restarted_out_of_the_replaced_block();
    assert!(sent_marks(&s.session, s.id).contains(&s.p.txid()));
}

fn with_stored_payment_copied(s: &Scenario, while_paused: impl FnOnce()) {
    use std::sync::atomic::Ordering;

    wait_stored(&s.session, s.id, &[s.p.txid()]);
    let copied = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&copied));
    *s.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&copied));
    let (session, id) = (Arc::clone(&s.session), s.id);
    let load = s
        .session
        .rt
        .spawn(async move { session.load_history_for(vec![id]).await });
    super::own_spend_disk_tests::eventually("the history copy", || {
        copied.reached.load(Ordering::SeqCst)
    });
    while_paused();
    copied.release.notify_one();
    s.engine.block_on(load).unwrap().unwrap();
    s.session.hub.settle_rereads();
}

#[test]
fn stale_history_after_a_fork_keeps_the_payment_out_of_its_block() {
    let s = scenario();
    s.mined();
    with_stored_payment_copied(&s, || {
        s.fork();
        s.session.hub.settle_rereads();
        s.assert_replaced(false);
    });
    s.assert_replaced(false);

    s.hear_lock();
    s.session.hub.settle_rereads();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

/// #1318: the wallet is loaded again, so its history starts empty, and a
/// fork takes P's block away before the stored records are merged. P's
/// stored row is pending, as when the history held P at the fork, with A not
/// offered, and a lock heard later lists it locked.
#[test]
fn a_fork_during_an_empty_history_load_keeps_the_payment_out_of_its_block() {
    use std::sync::atomic::Ordering;
    let s = scenario();
    s.mined();
    wait_stored(&s.session, s.id, &[s.p.txid()]);
    s.engine.block_on(s.session.unload_wallet(s.id)).unwrap();
    let copied = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&copied));
    *s.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&copied));
    let (session, id) = (Arc::clone(&s.session), s.id);
    let load = s
        .session
        .rt
        .spawn(async move { session.load_wallet(id).await });
    super::own_spend_disk_tests::eventually("the history copy", || {
        copied.reached.load(Ordering::SeqCst)
    });
    s.fork();
    copied.release.notify_one();
    s.engine.block_on(load).unwrap().unwrap();
    s.session.hub.settle_rereads();
    let (row, offered) = (s.row(), spendable(&s.engine, &s.session, s.id, s.a));
    eprintln!("#1318 fork during an empty history load: row {row:?}, A offered {offered}");
    let amount = CHANGE as i64 - COIN as i64;
    assert_eq!(
        (row, offered),
        (Some((TxStatusKind::Unconfirmed, false, amount)), false),
        "the copied row belongs to the removed block"
    );

    s.hear_lock();
    s.session.hub.settle_rereads();
    let (row, offered) = (s.row(), spendable(&s.engine, &s.session, s.id, s.a));
    eprintln!("#1318 then P's lock: row {row:?}, A offered {offered}");
    assert_eq!(
        (row, offered),
        (
            Some((TxStatusKind::Unconfirmed, true, CHANGE as i64 - COIN as i64)),
            false
        ),
        "P is pending and locked again, and A is not offered"
    );
    s.assert_abandon_refused(TxActionRefusal::InstantLocked);
}

#[test]
fn stale_history_after_a_fork_keeps_a_local_payments_sent_mark() {
    let mut s = scenario();
    s.p = send(
        &s.engine,
        &s.session,
        s.id,
        CoinSource::Outpoints(vec![s.a]),
        PAID_OUT,
        false,
    );
    s.mined();
    let out = Some((TxStatusKind::Unconfirmed, false));
    with_stored_payment_copied(&s, || {
        s.fork();
        assert_eq!(s.row().map(|r| (r.0, r.1)), out);
    });
    assert_eq!(s.row().map(|r| (r.0, r.1)), out, "after the load");
    assert!(sent_marks(&s.session, s.id).contains(&s.p.txid()));
}

#[test]
fn stale_history_after_a_fork_keeps_the_input_held_after_lock_overflow() {
    let s = scenario();
    s.overflow_early_locks();
    s.mined();
    with_stored_payment_copied(&s, || {
        s.fork();
        assert_eq!(
            s.row().map(|r| (r.0, r.1)),
            Some((TxStatusKind::Unconfirmed, false))
        );
    });
    s.assert_kept(false, TxActionRefusal::RescanFirst);
}

#[test]
fn only_a_verified_lock_relevant_to_the_wallet_is_kept() {
    use dash_spv::EventHandler;
    use platform_wallet::key_wallet_manager::WalletEvent;
    let s = scenario();
    let other = super::spend_of(
        OutPoint::new(Txid::from_byte_array([4; 32]), 0),
        vec![(super::elsewhere(), COIN)],
    );
    let hub = &s.session.hub;
    hub.on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: InstantLock {
            txid: other.txid(),
            inputs: vec![other.input[0].previous_output],
            ..InstantLock::default()
        },
        validated: true,
    });
    hub.on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: s.lock(),
        validated: false,
    });
    hub.on_wallet_event(&WalletEvent::TransactionInstantLocked {
        wallet_id: s.id.0,
        txid: s.p.txid(),
        instant_lock: s.lock(),
        balance: Default::default(),
        account_balances: Default::default(),
    });
    assert!(
        hub.history
            .read_wallet(&s.id, |h| h.session_locks.is_empty())
    );

    s.hear_lock();
    let kept = hub.history.read_wallet(&s.id, |h| h.session_locks.clone());
    assert_eq!(kept, [s.p.txid()].into_iter().collect());
}

fn public_rescan(s: &Scenario, from: u32) {
    s.engine
        .block_on(s.session.rescan(crate::RescanFrom::Height(from)))
        .unwrap();
}

fn finish_rescan(s: &Scenario, height: u32) {
    mined(&s.engine, &s.session, s.id, height, vec![foreign()]);
    let manager = s.session.manager().unwrap();
    s.engine
        .block_on(s.session.refresh_wallet_state(&manager, s.id));
    s.session.hub.settle_rereads();
}

#[test]
fn an_overflow_fork_event_after_detection_keeps_the_input_held_after_a_deep_rescan() {
    let s = unrecorded_spender(true);
    s.overflow_early_locks();
    let events = s.detect_fork();
    for event in &events {
        s.session.hub.apply_wallet_event(event);
    }
    s.session.hub.settle_rereads();
    assert_restored_input(&s, true);

    start_offline_spv(&s.engine, &s.session);
    public_rescan(&s, FUNDED_AT);
    finish_rescan(&s, TIP);
    assert_restored_input(&s, true);
}

#[test]
fn a_reported_fork_during_an_unknown_hold_keeps_its_input_held_after_a_deep_rescan() {
    use platform_wallet::key_wallet_manager::WalletInterface;

    let s = unrecorded_spender(true);
    s.overflow_early_locks();
    mined(&s.engine, &s.session, s.id, TIP + 2, vec![foreign()]);
    let manager = s.session.manager().unwrap();
    let reconciles = std::mem::take(&mut *s.session.hub.reconciles.lock().unwrap());
    s.engine.block_on(async {
        for reconcile in reconciles {
            reconcile.await.unwrap();
        }
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        (s.session.hub.history).with_wallet(s.id, |h| h.fork_restores = Default::default());
        wm.truncate_above(TIP + 1).unwrap();
    });
    s.engine
        .block_on(s.session.refresh_wallet_state(&manager, s.id));
    s.session.hub.settle_rereads();
    assert!(matches!(
        s.engine.block_on(s.session.max_spendable(
            s.id,
            CoinSource::Any,
            crate::send::FeeMode::PerKb(1_000)
        )),
        Err(EngineError::RescanFirst(_))
    ));

    s.fork();
    assert!(s.a_held(), "the second fork restored a");
    start_offline_spv(&s.engine, &s.session);
    s.engine
        .block_on(s.session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    finish_rescan(&s, TIP + 1);
    assert_restored_input(&s, true);
}

#[test]
fn an_overflow_fork_holds_the_input_of_a_payment_known_only_by_its_change() {
    let (s, funding) = before_funding();
    let s = s.signed_p();
    s.overflow_early_locks();
    s.mined();
    assert!(s.row().is_some(), "P is recorded through its change");
    s.fork();
    let status = || s.row().map(|r| (r.0, r.1));
    assert_eq!(status(), Some((TxStatusKind::Unconfirmed, false)));
    s.fund(funding);
    assert_eq!(status(), Some((TxStatusKind::Unconfirmed, false)));
    assert_input_restored(&s, true);
}

#[test]
fn an_eventless_fork_after_overflow_holds_the_unrecorded_spenders_input() {
    let s = unrecorded_spender(true);
    assert_eq!(s.max().0, 11 * COIN);
    s.overflow_early_locks();
    s.detect_fork();
    assert_restored_input(&s, true);

    start_offline_spv(&s.engine, &s.session);
    public_rescan(&s, TIP);
    finish_rescan(&s, TIP);
    assert_restored_input(&s, true);

    public_rescan(&s, FUNDED_AT);
    assert_eq!(balances(&s.session, s.id).confirmed, 11 * COIN);
    finish_rescan(&s, TIP);
    assert_restored_input(&s, false);
}

#[test]
fn an_eventless_fork_found_after_replay_still_requires_a_rescan_below_the_spend() {
    use platform_wallet::key_wallet_manager::WalletInterface;

    let s = unrecorded_spender(true);
    mined(&s.engine, &s.session, s.id, TIP + 2, vec![foreign()]);
    assert_eq!(s.max().0, 11 * COIN);
    s.overflow_early_locks();
    s.truncate_silently();

    let manager = s.session.manager().unwrap();
    s.engine.block_on(async {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let block = super::block_with(vec![foreign()]);
        wm.process_block_for_wallets(
            &block,
            block.block_hash(),
            TIP + 1,
            &BTreeSet::from([s.id.0]),
        )
        .await;
        wm.update_wallet_synced_height(&s.id.0, TIP + 1);
    });
    s.engine
        .block_on(s.session.refresh_wallet_state(&manager, s.id));
    s.session.hub.settle_rereads();
    assert_restored_input(&s, true);

    start_offline_spv(&s.engine, &s.session);
    public_rescan(&s, TIP);
    finish_rescan(&s, TIP + 1);
    assert_restored_input(&s, true);

    public_rescan(&s, FUNDED_AT);
    finish_rescan(&s, TIP + 1);
    assert_restored_input(&s, false);
}

#[test]
fn an_eventless_fork_without_a_coin_read_waits_for_a_deep_rescan() {
    let s = unrecorded_spender(true);
    s.overflow_early_locks();
    s.detect_fork_after(|| {
        s.session
            .hub
            .history
            .with_wallet(s.id, |h| h.fork_restores = Default::default());
    });
    let birth = s.session.hub.wallet_state(&s.id).unwrap().birth_height;
    assert!(birth < TIP);
    let balance = balances(&s.session, s.id);
    assert_eq!((balance.confirmed, balance.withheld), (0, 12 * COIN));
    assert!(matches!(
        s.engine.block_on(s.session.max_spendable(
            s.id,
            CoinSource::Any,
            crate::send::FeeMode::PerKb(1_000)
        )),
        Err(EngineError::RescanFirst(from)) if from == birth
    ));
    assert!(matches!(
        s.engine
            .block_on(s.session.utxos(s.id, CoinFilter::default())),
        Err(EngineError::RescanFirst(from)) if from == birth
    ));
    let (_, prepared) = prepare(
        &s.engine,
        &s.session,
        s.id,
        CoinSource::Outpoints(vec![s.a]),
        COIN / 2,
        false,
        &Arc::new(Accept::default()),
    );
    assert!(matches!(prepared, Err(EngineError::RescanFirst(from)) if from == birth));

    start_offline_spv(&s.engine, &s.session);
    s.engine
        .block_on(s.session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    assert!(s.engine.block_on(s.session.cancel_rescan()).unwrap());
    let manager = s.session.manager().unwrap();
    s.engine
        .block_on(s.session.refresh_wallet_state(&manager, s.id));
    assert_eq!(balances(&s.session, s.id).confirmed, 0);

    s.engine
        .block_on(s.session.rescan(crate::RescanFrom::WalletBirth))
        .unwrap();
    finish_rescan(&s, TIP);
    assert_restored_input(&s, false);
}

/// A locked child the wallet records keeps its lock across a restart: its
/// parent, sent from another device, reaches the wallet only after the
/// restart (the scan had not reached its block), and a fork of that block
/// still holds the coin the parent spent, though no lock is heard again.
#[test]
fn a_recorded_locked_child_protects_its_forked_parent_after_a_restart() {
    let s = scenario().signed_p();
    let change = OutPoint::new(s.p.txid(), 1);
    let owner =
        dashcore::Address::from_script(&s.p.output[1].script_pubkey, dashcore::Network::Regtest)
            .unwrap();
    let back = fresh_address(&s.engine, &s.session, s.id).script_pubkey();
    let child = super::spend_of(
        change,
        vec![(super::elsewhere(), CHANGE / 4), (back, CHANGE / 4)],
    );
    let child = super::signed_by_wallet(&s.engine, &s.session, s.id, &owner, child);
    mempool(&s.engine, &s.session, s.id, &child);
    let lock = InstantLock {
        txid: child.txid(),
        inputs: vec![change],
        ..InstantLock::default()
    };
    let locked = child.clone();
    let wallet_lock = lock.clone();
    deliver(&s.engine, &s.session, s.id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.process_mempool_instant_send_lock(&locked, wallet_lock)
                .await;
        })
    });
    s.hear_verified_lock(lock);
    wait_stored(&s.session, s.id, &[child.txid()]);

    let s = s.reopen();
    let entry = s.session.hub.history.get(&s.id, &child.txid()).unwrap();
    assert!(crate::history::instant_locked(&entry) && entry.context.block_info().is_none());
    s.mined();
    assert!(!s.a_held(), "P spends a");
    let (max_before, inputs_before) = s.max();
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the parent's funding coin");
    // P's change goes with P; the child's output to the wallet stays.
    let after = balances(&s.session, s.id);
    let (max, inputs) = s.max();
    assert_eq!(
        (
            (after.total, after.confirmed),
            max,
            inputs,
            s.a_listed(),
            spendable(&s.engine, &s.session, s.id, s.a)
        ),
        (
            (11 * COIN + CHANGE / 4, 11 * COIN + CHANGE / 4),
            max_before,
            inputs_before,
            false,
            false
        ),
        "balance, Max, Send selection and coin control after the fork"
    );
}

/// A fork takes a payment G and its spend P, under P's locked child, and G
/// alone returns: Abandon refuses G and Remove Unconfirmed drops nothing,
/// and the coins they would free stay out of spending.
#[test]
fn a_returning_payment_under_a_forked_spend_with_a_locked_child_is_kept() {
    let s = scenario().signed_p();
    let spend = s.own_spend(&s.p, 1, CHANGE / 2);
    mined(
        &s.engine,
        &s.session,
        s.id,
        TIP + 1,
        vec![s.p.clone(), spend.clone()],
    );
    s.hear_child_lock(OutPoint::new(spend.txid(), 0));
    s.fork();
    s.session.hub.settle_rereads();
    let history = &s.session.hub.history;
    let out = history.get(&s.id, &spend.txid()).unwrap();
    assert!(out.context.block_info().is_none());

    mempool(&s.engine, &s.session, s.id, &s.p);
    assert!(!s.a_held(), "G spends a again");
    let g_change = OutPoint::new(s.p.txid(), 1);
    let before = balances(&s.session, s.id);
    let (max_before, inputs_before) = s.max();
    assert!(!inputs_before.contains(&g_change));
    start_offline_spv(&s.engine, &s.session);
    let abandoned = s
        .engine
        .block_on(s.session.abandon_transaction(s.id, s.p.txid()));
    let removed = s.engine.block_on(s.session.drop_unconfirmed(Some(s.id)));
    assert!(
        matches!(
            abandoned,
            Err(EngineError::TxActionRefused(
                TxActionRefusal::SettledDescendant | TxActionRefusal::RescanFirst
            ))
        ) && matches!(removed, Ok(0)),
        "G is kept: Abandon {abandoned:?}, Remove Unconfirmed {removed:?}"
    );
    assert!(matches!(
        s.row(),
        Some((TxStatusKind::Unconfirmed, false, _))
    ));
    let after = balances(&s.session, s.id);
    let (max, inputs) = s.max();
    assert_eq!(
        (
            (after.total, after.confirmed),
            max,
            inputs,
            s.a_listed(),
            spendable(&s.engine, &s.session, s.id, s.a),
            spendable(&s.engine, &s.session, s.id, g_change),
        ),
        (
            (before.total, before.confirmed),
            max_before,
            inputs_before,
            false,
            false,
            false
        ),
        "balance, Max, Send selection and coin control after Abandon and Remove Unconfirmed"
    );
}

/// The intermediary between a forked payment and a locked child was
/// abandoned before the child's lock arrived: its inputs still link the
/// lock to the payment, whose coin stays out of spending.
#[test]
fn an_abandoned_intermediary_still_links_a_locked_child_to_its_forked_parent() {
    let s = scenario();
    s.mined();
    let spend = s.own_spend(&s.p, 1, CHANGE / 2);
    mempool(&s.engine, &s.session, s.id, &spend);
    super::own_spend_disk_tests::abandon(&s.engine, &s.session, s.id, spend.txid());
    s.hear_child_lock(OutPoint::new(spend.txid(), 0));
    assert!(!s.a_held());
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the payment's funding coin");
    s.assert_fork_holds_funding_coin();
}

/// The recipient still shows the transaction that links a locked child to
/// the sender's forked payment in a block at or below the fork's height
/// (as when the sender hears the fork first): the link holds.
#[test]
fn an_intermediary_the_recipient_still_shows_mined_links_the_lock_to_the_forked_payment() {
    let s = scenario();
    let recipient = second_wallet(&s.engine, &s.session);
    let to = |value| {
        (
            fresh_address(&s.engine, &s.session, recipient).script_pubkey(),
            value,
        )
    };
    let payment = super::spend_of(s.a, vec![to(PAID_OUT)]);
    let onward = super::spend_of(OutPoint::new(payment.txid(), 0), vec![to(PAID_OUT / 2)]);
    mined(&s.engine, &s.session, recipient, TIP, vec![onward.clone()]);
    mined(&s.engine, &s.session, s.id, TIP + 1, vec![payment]);
    let child = s.hear_child_lock(OutPoint::new(onward.txid(), 0));
    let history = &s.session.hub.history;
    assert!(history.read_wallet(&recipient, |h| h.session_locks.contains(&child)));
    assert!(!s.a_held());
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the sender's funding coin");
    s.assert_fork_holds_funding_coin();
}

/// A verified lock of a child that spends the output a payment pays to
/// someone else (no wallet of the app) holds the payment's coin across a
/// fork, and shows the child nowhere.
fn assert_external_child_lock_protects(buffered: bool) {
    let s = scenario();
    let paid_out = OutPoint::new(s.p.txid(), 0);
    let child = if buffered {
        let child = s.hear_child_lock(paid_out);
        s.mined();
        child
    } else {
        s.mined();
        s.hear_child_lock(paid_out)
    };
    assert!(!s.a_held());
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the payment's funding coin");
    s.assert_fork_holds_funding_coin();
    let child = child.to_string();
    assert!(
        rows(&s.engine, &s.session, s.id)
            .iter()
            .all(|r| r.0 != child)
    );
}

#[test]
fn an_external_recipients_child_lock_protects_the_senders_forked_input() {
    assert_external_child_lock_protects(false);
}

#[test]
fn a_buffered_external_recipients_child_lock_protects_the_senders_forked_input() {
    assert_external_child_lock_protects(true);
}

/// The first fork takes a payment to another wallet, whose onward spend
/// has a locked child, and keeps the payment's input held; that wallet
/// closes, and a deeper fork takes the payment's own parent: its coin
/// stays held too.
#[test]
fn a_deeper_fork_after_the_recipient_closes_keeps_the_ancestry_held() {
    let s = scenario();
    let recipient = second_wallet(&s.engine, &s.session);
    let to = |value| {
        (
            fresh_address(&s.engine, &s.session, recipient).script_pubkey(),
            value,
        )
    };
    s.mined();
    let g_change = OutPoint::new(s.p.txid(), 1);
    let owner =
        dashcore::Address::from_script(&s.p.output[1].script_pubkey, dashcore::Network::Regtest)
            .unwrap();
    let payment = super::spend_of(g_change, vec![to(CHANGE / 2)]);
    let payment = super::signed_by_wallet(&s.engine, &s.session, s.id, &owner, payment);
    let onward = super::spend_of(OutPoint::new(payment.txid(), 0), vec![to(CHANGE / 4)]);
    let recipient_owner = dashcore::Address::from_script(
        &payment.output[0].script_pubkey,
        dashcore::Network::Regtest,
    )
    .unwrap();
    let onward = super::signed_by_phrase_each(
        &s.engine,
        &s.session,
        recipient,
        RECIPIENT_PHRASE,
        &[recipient_owner],
        onward,
    );
    for id in [s.id, recipient] {
        mined(&s.engine, &s.session, id, TIP + 2, vec![payment.clone()]);
    }
    mempool(&s.engine, &s.session, recipient, &onward);
    s.hear_child_lock(OutPoint::new(onward.txid(), 0));

    s.fork_above(TIP + 1);
    assert!(!spendable(&s.engine, &s.session, s.id, g_change));
    s.engine
        .block_on(s.session.unload_wallet(recipient))
        .unwrap();
    s.fork();
    s.session.hub.settle_rereads();
    assert!(s.a_held(), "key-wallet restored the parent's funding coin");
    s.assert_fork_holds_funding_coin();
}

#[test]
fn a_stored_row_read_before_the_fork_cannot_replace_the_kept_payment() {
    use std::sync::atomic::Ordering;
    let s = scenario();
    s.hear_lock();
    s.mined();
    wait_stored(&s.session, s.id, &[s.p.txid()]);
    let copied = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&copied));
    *s.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&copied));
    let (session, id) = (Arc::clone(&s.session), s.id);
    let load = s
        .session
        .rt
        .spawn(async move { session.load_history_for(vec![id]).await });
    super::own_spend_disk_tests::eventually("the history copy", || {
        copied.reached.load(Ordering::SeqCst)
    });
    s.fork();
    assert_eq!(
        s.row().map(|r| (r.0, r.1)),
        Some((TxStatusKind::Unconfirmed, true))
    );
    copied.release.notify_one();
    s.engine.block_on(load).unwrap().unwrap();
    s.session.hub.settle_rereads();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

#[test]
fn an_evicted_lock_holds_a_second_input_funded_after_the_fork_until_mined_again() {
    let (mut s, first) = before_funding();
    let second = funding(9, &[fresh_address(&s.engine, &s.session, s.id)], COIN);
    let b = OutPoint::new(second.txid(), 0);
    s.p.input.push(dashcore::TxIn {
        previous_output: b,
        ..Default::default()
    });
    s.hear_lock();
    s.overflow_early_locks();
    s.fund(first);
    s.mined();
    s.fork();
    s.fund(second);
    assert!(
        coins(&s.engine, &s.session, s.id)
            .iter()
            .any(|(o, _)| *o == b)
    );
    let (available, inputs) = s.max();
    // Only the balance failed before the hold: Max and its inputs already
    // left `b` out, and are kept here as guards.
    assert_eq!(
        (
            balances(&s.session, s.id).confirmed,
            available,
            inputs.contains(&b)
        ),
        (11 * COIN, 11 * COIN, false)
    );

    s.mined();
    let (available, inputs) = s.max();
    assert_eq!(
        (
            coins(&s.engine, &s.session, s.id)
                .iter()
                .any(|(o, _)| *o == b || *o == s.a),
            balances(&s.session, s.id).confirmed,
            balances(&s.session, s.id).withheld,
            available,
            inputs.contains(&b)
        ),
        (false, 11 * COIN + CHANGE, 0, 11 * COIN + CHANGE, false),
        "the payment mined again spends both inputs and ends the hold"
    );
}

#[test]
fn psbt_sign_and_broadcast_refuse_fork_held_input() {
    let (s, paid) = before_funding();
    s.fund(paid.clone());

    let unsigned = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: s.a,
            ..Default::default()
        }],
        output: vec![dashcore::TxOut {
            value: COIN - 1_000,
            script_pubkey: super::elsewhere(),
        }],
        special_transaction_payload: None,
    };
    let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(paid);

    let spend_grant = || {
        s.session
            .vault()
            .authorize(
                dw_vault::GrantPurpose::Spend { max_duffs: COIN },
                Some(&s.id.0),
                dw_vault::Credential::None,
            )
            .unwrap()
            .id
    };

    // Free before the fork: signing succeeds.
    let pre_signed = s
        .engine
        .block_on(s.session.sign_psbt(s.id, psbt.clone(), spend_grant()))
        .expect("free coin signs before fork hold");

    // Hearing the verified lock, mining P, and forking puts `s.a` under ForkKeptLock.
    s.hear_lock();
    s.mined();
    s.fork();
    assert!(s.a_held(), "fork must hold coin a under ForkKeptLock");

    // Exported PSBT (`create_unsigned`) must not offer the fork-held coin.
    let draft = s.session.new_tx_draft(s.id).unwrap();
    draft
        .set_recipients(vec![crate::send::Recipient {
            address: "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n".into(),
            amount: COIN / 2,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        }])
        .unwrap();
    draft.set_source(CoinSource::Outpoints(vec![s.a])).unwrap();
    assert!(
        matches!(
            s.engine.block_on(draft.create_unsigned()),
            Err(EngineError::Send(crate::SendFailure::OutpointUnavailable(o))) if o == s.a
        ),
        "create_unsigned must refuse fork-held coin"
    );

    fn assert_fork_refused<T: std::fmt::Debug>(r: Result<T, EngineError>, outpoint: OutPoint) {
        match r {
            Err(EngineError::Psbt(crate::PsbtFailure::Invalid(d))) => {
                assert!(
                    d.contains(&outpoint.to_string()) && d.contains("held") && d.contains("fork"),
                    "expected fork-held refusal naming coin and way out, got: {d}"
                );
            }
            other => panic!("expected PsbtFailure::Invalid for fork-held coin, got: {other:?}"),
        }
    }

    assert_fork_refused(
        s.engine
            .block_on(s.session.sign_psbt(s.id, psbt, spend_grant())),
        s.a,
    );
    let refused = s.engine.block_on(s.session.broadcast_psbt(pre_signed));
    assert!(
        matches!(
            refused,
            Err(EngineError::Send(crate::SendFailure::OutpointUnavailable(o))) if o == s.a
        ),
        "{refused:?}"
    );
}

/// A transaction that is not the wallet's, spending an outpoint of its own.
fn foreign_spending(seed: u8) -> Transaction {
    Transaction {
        input: funding(seed, &[], 0).input,
        ..foreign()
    }
}

impl Scenario {
    /// After a fork the hub did not hear, the new chain reaches `TIP + 1`
    /// with a block that leaves P out, and the hub hears that block: the
    /// wallet's processed height is back where the hub had it. The next
    /// read of the wallet's state comes after.
    fn regain_then_read(&self) {
        let replacement = foreign_spending(0x61);
        mined(
            &self.engine,
            &self.session,
            self.id,
            TIP + 1,
            vec![replacement],
        );
        let manager = self.session.manager().unwrap();
        self.engine
            .block_on(self.session.refresh_wallet_state(&manager, self.id));
        self.session.hub.settle_rereads();
    }
}

/// #1200: the fork leaves key-wallet's processed height where the hub had
/// it, and the payment the fork removed, which the history holds mined,
/// shows the fork.
#[test]
fn a_fork_whose_new_chain_regains_the_height_before_a_read_keeps_the_locked_payment() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    s.truncate_silently();
    s.regain_then_read();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

/// #1200: the fork's own event, heard after the fork was found from what
/// it removed, keeps the payment pending and its coin out.
#[test]
fn a_late_event_of_a_fork_found_after_its_new_chain_regained_the_height_keeps_the_payment() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    let events = s.truncate_silently();
    s.regain_then_read();
    for event in &events {
        s.session.hub.apply_wallet_event(event);
    }
    s.session.hub.settle_rereads();
    s.assert_kept(true, TxActionRefusal::InstantLocked);
}

/// #1200: as above for a payment the history never recorded: the spend of
/// `a` key-wallet observed in the removed block, and no longer observes,
/// shows the fork.
#[test]
fn a_fork_whose_new_chain_regains_the_height_before_a_read_holds_the_unrecorded_spenders_input() {
    let s = unrecorded_spender(true);
    assert_eq!(s.max().0, 11 * COIN, "a coin read before the fork");
    s.truncate_silently();
    s.regain_then_read();
    assert_restored_input(&s, true);
}

/// #1200: blocks and reads with no fork apply no truncation.
#[test]
fn reads_between_blocks_without_a_fork_apply_no_truncation() {
    let s = unrecorded_spender(true);
    assert_eq!(s.max().0, 11 * COIN);
    let truncations = s.session.hub.truncations();
    let manager = s.session.manager().unwrap();
    for (height, seed) in [(TIP + 2, 0x62), (TIP + 3, 0x63)] {
        mined(
            &s.engine,
            &s.session,
            s.id,
            height,
            vec![foreign_spending(seed)],
        );
        s.engine
            .block_on(s.session.refresh_wallet_state(&manager, s.id));
        assert_eq!(s.max().0, 11 * COIN);
    }
    assert!(!s.a_listed());
    assert_eq!(s.session.hub.truncations(), truncations);
}

/// #1180 item 1: after the lock buffer overflowed, a fork removes P, known
/// to the history only by its change, so none of its inputs is known as
/// the wallet's. `a`'s funding is scanned after the fork: `a` is held, and
/// the hold ends when P is mined again.
#[test]
fn an_overflow_fork_holds_every_input_of_a_payment_known_only_by_its_change_until_mined_again() {
    let (s, funding) = before_funding();
    let s = s.signed_p();
    s.overflow_early_locks();
    s.mined();
    assert!(s.row().is_some(), "P is recorded through its change");
    s.fork();
    let status = || s.row().map(|r| (r.0, r.1));
    assert_eq!(status(), Some((TxStatusKind::Unconfirmed, false)));
    s.fund(funding);
    assert_eq!(status(), Some((TxStatusKind::Unconfirmed, false)));
    assert_input_restored(&s, true);

    mined(&s.engine, &s.session, s.id, TIP + 1, vec![s.p.clone()]);
    assert!(!s.a_held(), "P spends a again");
    let (available, inputs) = s.max();
    assert_eq!(
        (
            balances(&s.session, s.id).confirmed,
            available,
            inputs.contains(&s.a)
        ),
        (11 * COIN + CHANGE, 11 * COIN + CHANGE, false),
        "the hold ends with P's block, and its change counts"
    );
}

#[test]
fn an_asset_lock_funding_fence_locks_fork_kept_lock_coins() {
    let s = scenario();
    s.hear_lock();
    s.mined();
    s.fork();
    assert!(s.a_held(), "fork must hold coin a under ForkKeptLock");

    let grant = s
        .session
        .vault()
        .authorize(
            dw_vault::GrantPurpose::PlatformOp {
                max_duffs: 12 * COIN,
                max_credits: 0,
            },
            Some(&s.id.0),
            dw_vault::Credential::None,
        )
        .unwrap();
    let token = s
        .session
        .vault()
        .redeem_grant(&grant.id, dw_vault::GrantKind::PlatformOp, Some(&s.id.0))
        .unwrap();
    let signer = s
        .session
        .vault()
        .platform_signer(
            &s.id.0,
            &token,
            dw_vault::SignerScope::PlatformFunding {
                max_duffs: 12 * COIN,
            },
        )
        .unwrap();
    let session = Arc::clone(&s.session);
    let (id, a) = (s.id, s.a);
    let (needs_held, smaller_inputs) = s
        .engine
        .block_on(s.session.on_runtime(async move {
            let fence = session.coin_fence(id).await?;
            let snapshot = session.fenced_coins(&fence).await?;
            assert_eq!(
                snapshot.excluded.get(&a),
                Some(&crate::ExclusionReason::ForkKeptLock)
            );
            assert!(!snapshot.coins.iter().any(|c| c.utxo.outpoint == a));
            session
                .exclude_denominations_under_fence(&fence, &snapshot)
                .await?;

            let wallet = session.wallet(&id).await?;
            let needs_held = wallet
                .asset_locks()
                .build_asset_lock_transaction(
                    11 * COIN + COIN / 2,
                    0,
                    platform_wallet::AssetLockFundingType::IdentityRegistration,
                    0,
                    &signer,
                )
                .await
                .is_ok();
            let (tx, _) = wallet
                .asset_locks()
                .build_asset_lock_transaction(
                    COIN / 2,
                    0,
                    platform_wallet::AssetLockFundingType::IdentityRegistration,
                    0,
                    &signer,
                )
                .await
                .expect("free coins still fund a smaller asset lock");
            let smaller_inputs: Vec<OutPoint> =
                tx.input.iter().map(|i| i.previous_output).collect();
            drop(fence);
            Ok((needs_held, smaller_inputs))
        }))
        .unwrap();

    assert!(
        !needs_held,
        "asset-lock funding must not select the ForkKeptLock coin"
    );
    assert!(
        !smaller_inputs.contains(&a),
        "smaller asset lock must not spend the ForkKeptLock coin: {smaller_inputs:?}"
    );
}
