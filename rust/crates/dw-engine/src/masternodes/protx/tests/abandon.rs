//! MG-10 §1.10's D49 way out of a ProTx that never mines: once Activity
//! (or Remove unconfirmed) abandons a `sent` registration's or key change's
//! transaction, the operation reads `abandoned` and holds none of its coins
//! (they unlock and are selectable again), also after a restart, and is
//! never resent. Core may still mine it, so a key change keeps its
//! payout-change barrier (MG-13 P16) and holds the signing of another
//! update until it is `conflicted`. Before the abandon nothing changes, and
//! a confirmed operation settles as it did.

use key_wallet::transaction_checking::WalletTransactionChecker;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

use super::*;

/// `unlock_outpoints`' refusal of a coin a masternode row holds.
const RESERVED: &str = "the coin is reserved by a masternode transaction";

/// `state`'s snake-case name, as `OperationState{state}` carries it.
fn kind(state: ProTxOperationState) -> String {
    serde_json::to_value(state).unwrap()["kind"]
        .as_str()
        .unwrap()
        .to_owned()
}

impl Fx {
    /// The wallet records `tx` in the mempool, as dash-spv records a local
    /// broadcast: key-wallet's record, then the history's entry.
    fn seen_in_mempool(&self, tx: &Transaction) {
        self.seen_with(tx, TransactionContext::Mempool);
    }

    /// [`Self::seen_in_mempool`] in `context`.
    fn seen_with(&self, tx: &Transaction, context: TransactionContext) {
        let (manager, id, t) = (
            Arc::clone(&self.session.live().unwrap().manager),
            self.wallet,
            tx.clone(),
        );
        let record = self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            let mut wallet = wallet.clone();
            info.core_wallet
                .check_core_transaction(&t, context, &mut wallet, true, true)
                .await;
            (info.core_wallet.transaction_history().into_iter())
                .find(|r| r.txid == t.txid())
                .cloned()
        });
        let record = record.expect("key-wallet records the transaction");
        (self.session.hub.history).with_wallet(self.wallet, |h| h.upsert(&record, None));
    }

    /// Activity's abandon of `txid` (its checks pass: SPV isn't running
    /// here).
    fn abandon(&self, txid: Txid) {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let manager = s.manager()?;
                s.abandon_inner(&manager, id, txid).await
            }))
            .unwrap();
    }

    fn unlock(&self, coin: OutPoint) -> Result<(), crate::EngineError> {
        self.engine
            .block_on(self.session.unlock_outpoints(self.wallet, vec![coin]))
    }

    fn resend(&self, op: &ProTxOperation) -> Result<ProTxOperation, MasternodesError> {
        self.engine.block_on(self.mn().resend_operation(
            self.wallet,
            op.id.clone(),
            self.grant(COIN),
        ))
    }

    fn state(&self, op: &ProTxOperation) -> ProTxOperationState {
        let ops = self.operations();
        ops.into_iter().find(|o| o.id == op.id).unwrap().state
    }

    /// A sent `FundNew` registration the wallet recorded in the mempool:
    /// the operation, its transaction and its funding coin (seed 1).
    fn sent_registration(&self) -> (ProTxOperation, Transaction, OutPoint) {
        let funding = self.credit(1, MASTERNODE_COLLATERAL + COIN);
        let op = self
            .register(request(CollateralChoice::FundNew), self.grant(COIN))
            .unwrap();
        assert_eq!(op.state, ProTxOperationState::Sent);
        let tx = self.lib.sent().pop().unwrap();
        assert_eq!(tx.input[0].previous_output, funding);
        self.seen_in_mempool(&tx);
        (op, tx, funding)
    }

    /// The coin is offered to a build: neither locked nor reserved.
    fn selectable(&self, coin: OutPoint) -> bool {
        self.held().contains(&(coin, false, false))
    }

    /// Unlock refuses `coin` as held by a masternode row, and it stays
    /// locked.
    fn assert_unlock_refused(&self, coin: OutPoint) {
        match self.unlock(coin) {
            Err(crate::EngineError::InvalidArgument(m)) => assert_eq!(m, RESERVED),
            other => panic!("{other:?}"),
        }
        assert!(self.locked().contains(&coin), "unlocked");
    }

    /// A resend of `op` is refused as `abandoned`, and nothing is handed
    /// off.
    fn assert_resend_refused(&self, op: &ProTxOperation) {
        let handed = self.lib.sent().len();
        match self.resend(op) {
            Err(MasternodesError::OperationState { state }) => assert_eq!(state, "abandoned"),
            other => panic!("{other:?}"),
        }
        assert_eq!(self.lib.sent().len(), handed, "handed off again");
    }
}

/// Before Activity's abandon, the sent registration keeps its coins: Unlock
/// refuses its funding coin and the follower releases nothing.
#[test]
fn mg10_before_its_abandon_a_sent_registration_keeps_its_coins() {
    let f = fx(Library::Accept);
    let (op, _, funding) = f.sent_registration();
    f.credit(1, MASTERNODE_COLLATERAL + COIN);
    f.follow();
    assert_eq!(f.state(&op), ProTxOperationState::Sent);
    f.assert_unlock_refused(funding);
    assert!(!f.selectable(funding));
    assert_eq!(f.rows()[0].fee_inputs, format!("[\"{funding}\"]"));
}

/// D49: Activity abandons the sent registration's transaction, and the
/// operation reads `abandoned`. Its funding coin (the collateral's) is no
/// longer held: once the rescan returns it, Unlock succeeds and a build
/// may select it.
#[test]
fn mg10_an_abandoned_registration_frees_its_coins() {
    let f = fx(Library::Accept);
    let (op, tx, funding) = f.sent_registration();
    f.abandon(tx.txid());
    f.assert_released_by_the_abandon(&op, funding);
    assert_eq!(kind(f.state(&op)), "abandoned");
    f.credit(1, MASTERNODE_COLLATERAL + COIN);
    f.unlock(funding).unwrap();
    assert!(!f.locked().contains(&funding));
    assert!(f.selectable(funding), "{:?}", f.held());
    // Core may still mine it: its service stays claimed (D51).
    let e = f
        .register(request(CollateralChoice::FundNew), f.grant(COIN))
        .unwrap_err();
    assert!(protx_dup(&e, &op.id), "{e:?}");
}

/// D49's last step: a spend of the abandoned registration's released coin,
/// buried in a block, makes it `conflicted` (a block outranks the abandon),
/// and its service is free again.
#[test]
fn mg10_a_spend_of_an_abandoned_registrations_coin_makes_it_conflicted() {
    let f = fx(Library::Accept);
    let (op, tx, funding) = f.sent_registration();
    f.abandon(tx.txid());
    let rival = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: funding,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    };
    f.confirm(rival, 60);
    f.spend(funding);
    f.tip(66);
    assert_eq!(f.state(&op), ProTxOperationState::Conflicted);
    f.credit(2, MASTERNODE_COLLATERAL + COIN);
    let next = f
        .register(request(CollateralChoice::FundNew), f.grant(COIN))
        .unwrap();
    assert_eq!(next.state, ProTxOperationState::Sent);
}

impl Fx {
    /// A sent key change of the registered masternode that changes its
    /// payout (so it has a payout-change barrier), recorded in the mempool:
    /// the operation, its transaction and its fee coin (seed 2).
    fn sent_key_change(&self, hash: &str) -> (ProTxOperation, Transaction, OutPoint) {
        let op = self.update(key_change(hash, 5), self.grant(COIN)).unwrap();
        assert_eq!(op.state, ProTxOperationState::Sent);
        let tx = self.lib.sent().pop().unwrap();
        self.seen_in_mempool(&tx);
        let fee_coin = tx.input[0].previous_output;
        (op, tx, fee_coin)
    }

    fn barrier_ops(&self) -> Vec<String> {
        let barriers = self.db().payout_barriers().unwrap();
        barriers.into_iter().map(|b| b.barrier.op_id).collect()
    }

    /// The state P16 clears `op`'s barrier by.
    fn op_barrier_state(&self, op: &ProTxOperation) -> Option<ProTxOperationState> {
        let row = self.rows().into_iter().find(|r| r.id == op.id).unwrap();
        (self.engine)
            .block_on(self.session.barrier_operation_state(self.wallet, &row))
            .unwrap()
    }

    /// The abandon itself released `op`'s fee inputs: read from the
    /// database, before anything that settles again.
    fn assert_released_by_the_abandon(&self, op: &ProTxOperation, coin: OutPoint) {
        let row = self.rows().into_iter().find(|r| r.id == op.id).unwrap();
        assert_eq!(row.fee_inputs, "[]", "not released by the abandon");
        assert!(
            !self.locked().contains(&coin),
            "not unlocked by the abandon"
        );
    }

    /// A block holds a payment of `coin` to elsewhere at `height`.
    fn spent_in_a_block(&self, coin: OutPoint, height: u32) {
        let rival = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: coin,
                ..Default::default()
            }],
            output: vec![TxOut {
                value: COIN / 2,
                script_pubkey: dashcore::ScriptBuf::new(),
            }],
            special_transaction_payload: None,
        };
        self.confirm(rival, height);
        self.spend(coin);
    }

    fn assert_abandoned_pending(&self, e: &MasternodesError, op: &ProTxOperation) {
        assert!(
            matches!(e, MasternodesError::UpdateAbandonedPending { operation } if *operation == op.id),
            "{e:?}"
        );
        assert_eq!(e.code(), "masternodes.update_abandoned_pending");
    }
}

/// A key change setting voting key `index`, paid to a new address.
fn key_change(hash: &str, index: u32) -> UpdateRegistrarRequest {
    UpdateRegistrarRequest {
        voting: KeepOr::Set(VotingChoice::Keychain { index }),
        ..keep(hash)
    }
}

/// #438: a key change (ProUpRegTx) that changes the payout. Before the
/// abandon its fee coin is held and the next update of the masternode waits
/// on it. Activity's abandon releases the fee coin: it is selectable and
/// unlocks, and the next preview goes through. Core may still mine it, so
/// its payout-change barrier stays (MG-13 P16), and signing another update
/// is refused, even paid from another coin, until one of its coins is
/// spent in a block (it is `conflicted`).
#[test]
fn mg10_an_abandoned_key_change_frees_its_coins_and_holds_the_next_update_until_conflicted() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, fee_coin) = f.sent_key_change(&hash);
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));
    f.assert_unlock_refused(fee_coin);
    let e = f.preview_update(key_change(&hash, 6)).unwrap_err();
    assert_eq!(e.code(), "masternodes.update_pending");
    let e = f.update(key_change(&hash, 6), f.grant(COIN)).unwrap_err();
    assert!(
        matches!(&e, MasternodesError::UpdatePending { operation } if *operation == op.id),
        "{e:?}"
    );

    f.abandon(tx.txid());
    f.assert_released_by_the_abandon(&op, fee_coin);
    assert_eq!(kind(f.state(&op)), "abandoned");
    assert_eq!(
        f.barrier_ops(),
        std::slice::from_ref(&op.id),
        "the barrier went"
    );
    assert_eq!(
        f.op_barrier_state(&op),
        Some(ProTxOperationState::Abandoned)
    );
    f.credit(2, COIN);
    assert!(f.selectable(fee_coin), "{:?}", f.held());
    f.unlock(fee_coin).unwrap();
    f.assert_resend_refused(&op);
    f.preview_update(key_change(&hash, 6)).unwrap();
    // Paid from another coin, it would share no input with the abandoned one.
    // Refused before its grant is redeemed, a coin locked or anything signed.
    f.credit(3, COIN);
    let handed = f.lib.sent().len();
    let locked = f.locked();
    let grant = f.grant(COIN);
    let e = f.update(key_change(&hash, 6), grant.clone()).unwrap_err();
    f.assert_abandoned_pending(&e, &op);
    assert_eq!(f.lib.sent().len(), handed, "handed off");
    assert_eq!(f.locked(), locked);

    f.spent_in_a_block(fee_coin, 60);
    assert_eq!(f.state(&op), ProTxOperationState::Conflicted);
    assert_eq!(
        f.op_barrier_state(&op),
        Some(ProTxOperationState::Conflicted)
    );
    let next = f.update(key_change(&hash, 6), grant).unwrap();
    assert_eq!(next.state, ProTxOperationState::Sent);
}

/// The abandoned key change is mined anyway: it reads `confirmed`, and with
/// the synced list past its block the next update is sent.
#[test]
fn mg10_an_abandoned_key_change_mined_anyway_lifts_its_hold() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, fee_coin) = f.sent_key_change(&hash);
    f.abandon(tx.txid());
    f.credit(3, COIN);
    let e = f.update(key_change(&hash, 6), f.grant(COIN)).unwrap_err();
    f.assert_abandoned_pending(&e, &op);

    f.spend(fee_coin);
    f.confirm(tx.clone(), 60);
    assert_eq!(f.state(&op), ProTxOperationState::Confirmed { height: 60 });
    let next = f.update(key_change(&hash, 6), f.grant(COIN)).unwrap();
    assert_eq!(next.state, ProTxOperationState::Sent);
}

/// The abandoned key change is mined above the synced list while an edit
/// that keeps the voting key is being checked: the list still shows the old
/// key, so the edit would restore it. One read of the masternode's
/// operations judges both holds, and the edit is refused; the next one
/// waits for the list to reach the block.
#[test]
fn mg10_an_abandoned_key_change_mined_during_an_edits_checks_still_holds_it() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, fee_coin) = f.sent_key_change(&hash);
    f.abandon(tx.txid());
    f.credit(3, COIN);
    let (handed, rows) = (f.lib.sent().len(), f.rows().len());
    let read = Arc::new(crate::coins::TestPause::default());
    let _read = crate::held_writes::ReleaseOnDrop(Arc::clone(&read));
    *f.session.hub.pause_ops_read.lock().unwrap() = Some(Arc::clone(&read));
    let edit = {
        let (mn, id, req, grant) = (f.mn(), f.wallet, keep(&hash), f.grant(COIN));
        (f.session.rt).spawn(async move { mn.update_registrar(id, req, grant).await })
    };
    assert!(
        read.wait_reached(std::time::Duration::from_secs(60)),
        "the edit never read the operations"
    );
    f.spend(fee_coin);
    f.confirm(tx.clone(), 150);
    read.release.notify_one();
    let e = f.engine.block_on(edit).unwrap().unwrap_err();
    f.assert_abandoned_pending(&e, &op);
    assert_eq!(f.lib.sent().len(), handed, "handed off");
    assert_eq!(f.rows().len(), rows, "signed and saved");

    assert_eq!(f.state(&op), ProTxOperationState::Confirmed { height: 150 });
    let e = f.update(keep(&hash), f.grant(COIN)).unwrap_err();
    assert!(
        matches!(&e, MasternodesError::UpdatePending { operation } if *operation == op.id),
        "{e:?}"
    );
}

/// A replacement signed and not sent before the change it replaces was
/// abandoned (an earlier version signed one): its resend is refused while
/// the abandoned change may still be mined, and nothing reaches the
/// broadcaster.
#[test]
fn mg10_a_signed_replacements_resend_waits_for_the_abandoned_change() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, _) = f.sent_key_change(&hash);
    f.abandon(tx.txid());
    let mut replacement = f.rows().into_iter().find(|r| r.id == op.id).unwrap();
    replacement.id = "e".repeat(32);
    replacement.txid = Some("cd".repeat(32));
    replacement.created_at += 1;
    replacement.sent_at = None;
    replacement.last_error = Some("send.no_peers".into());
    replacement.fee_inputs = "[]".into();
    (f.db())
        .insert_masternode_op_durable(&f.wallet.to_string(), &replacement, &[], 1)
        .unwrap();
    let replacement = (f.operations().into_iter())
        .find(|o| o.id == "e".repeat(32))
        .unwrap();
    assert_eq!(replacement.state, ProTxOperationState::NotSent);
    let handed = f.lib.sent().len();
    let e = f.resend(&replacement).unwrap_err();
    f.assert_abandoned_pending(&e, &op);
    assert_eq!(f.lib.sent().len(), handed, "handed off");
}

/// The release is one transaction: when it fails before its commit, the
/// fee coin stays locked and `fee_inputs` stays. Unlock then settles again:
/// while that fails too it refuses with the failure, not as reserved; once
/// it succeeds it releases both. The barrier stays throughout (P16).
#[test]
fn mg10_an_abandoned_key_changes_release_is_one_transaction() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, fee_coin) = f.sent_key_change(&hash);
    let path = f.session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm(&path, dw_appdb::fault::MN_OP_ABANDON, stage);
    f.abandon(tx.txid());
    assert!(f.locked().contains(&fee_coin));
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));
    let row = f.rows().into_iter().find(|r| r.id == op.id).unwrap();
    assert_eq!(row.fee_inputs, format!("[\"{fee_coin}\"]"));

    f.credit(2, COIN);
    dw_appdb::fault::arm(&path, dw_appdb::fault::MN_OP_ABANDON, stage);
    match f.unlock(fee_coin) {
        Err(crate::EngineError::Storage(m)) => assert!(m.contains("mn_op.before_abandon"), "{m}"),
        other => panic!("{other:?}"),
    }
    dw_appdb::fault::disarm(&path);
    f.unlock(fee_coin).unwrap();
    assert!(f.selectable(fee_coin), "{:?}", f.held());
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));
}

/// Once its coins are released, the abandoned registration is terminal:
/// Send again is refused with `operation_state{state: "abandoned"}` and
/// nothing goes out, though its coin is back and unlocked; Discard still
/// refuses it.
#[test]
fn mg10_an_abandoned_registration_is_never_resent() {
    let f = fx(Library::Accept);
    let (op, tx, funding) = f.sent_registration();
    f.abandon(tx.txid());
    f.credit(1, MASTERNODE_COLLATERAL + COIN);
    f.assert_resend_refused(&op);
    f.unlock(funding).unwrap();
    f.assert_resend_refused(&op);
    let discard = f
        .engine
        .block_on(f.mn().discard_operation(f.wallet, op.id.clone()));
    match discard {
        Err(MasternodesError::OperationState { state }) => assert_eq!(state, "abandoned"),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.rows().len(), 1, "the row went");
    assert!(f.selectable(funding));
}

/// The abandon's release fails (the follower's settling step), the app
/// restarts, and the coins are free all the same: the abandoned mark is
/// durable, so after the restart the operation reads `abandoned`, Unlock
/// succeeds, the coin is selectable and a resend is refused.
#[test]
fn mg10_an_abandon_frees_the_coins_after_a_restart() {
    let mut f = fx(Library::Accept);
    let (op, tx, funding) = f.sent_registration();
    f.crash_at(Some(CrashPoint::Settle));
    f.abandon(tx.txid());
    assert!(f.locked().contains(&funding), "released before the restart");

    f.restart(&[(1, MASTERNODE_COLLATERAL + COIN)]);
    f.unlock(funding).unwrap();
    assert!(f.selectable(funding), "{:?}", f.held());
    assert_eq!(kind(f.state(&op)), "abandoned");
    assert_eq!(f.rows()[0].fee_inputs, "[]");
    f.assert_resend_refused(&op);
}

/// A confirmed registration settles as it did: its inputs released, its new
/// collateral kept locked; also one Activity abandoned before it was mined
/// anyway (a block outranks the abandon).
#[test]
fn mg10_a_confirmed_registration_settles_as_before() {
    for abandoned in [false, true] {
        let f = fx(Library::Accept);
        let (op, tx, funding) = f.sent_registration();
        let vout = payload(&tx).collateral_outpoint.vout;
        let collateral = OutPoint::new(tx.txid(), vout);
        if abandoned {
            f.abandon(tx.txid());
        }
        f.spend(funding);
        f.hold(collateral, tx.output[vout as usize].clone());
        f.confirm(tx.clone(), 7);
        assert_eq!(
            f.state(&op),
            ProTxOperationState::Confirmed { height: 7 },
            "{abandoned}"
        );
        assert_eq!(f.locked(), HashSet::from([collateral]), "{abandoned}");
        assert_eq!(f.rows()[0].fee_inputs, "[]", "{abandoned}");
        let resent = f.resend(&op).unwrap_err();
        assert!(
            matches!(&resent, MasternodesError::OperationState { state } if state == "confirmed"),
            "{abandoned}: {resent:?}"
        );
    }
}

impl Fx {
    fn try_abandon(&self, txid: Txid) -> Result<BTreeSet<Txid>, crate::EngineError> {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine.block_on(self.session.on_runtime(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        }))
    }
}

/// The abandon stores its marks and its wallet sweep fails, and the app
/// restarts: the load finishes the abandon from the marks, and the key
/// change reads `abandoned`, its fee coin unlocks and is selectable, a
/// resend is refused, and its barrier stays (P16).
#[test]
fn mg10_an_abandon_whose_sweep_failed_frees_the_coins_after_a_restart() {
    let mut f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (op, tx, fee_coin) = f.sent_key_change(&hash);
    (f.session.hub.fail_abandon_sweep).store(true, std::sync::atomic::Ordering::SeqCst);
    let failed = f.try_abandon(tx.txid());
    assert!(
        matches!(failed, Err(crate::EngineError::Storage(_))),
        "{failed:?}"
    );
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));

    f.restart(&[(2, COIN)]);
    assert_eq!(kind(f.state(&op)), "abandoned");
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));
    f.unlock(fee_coin).unwrap();
    assert!(f.selectable(fee_coin), "{:?}", f.held());
    f.assert_resend_refused(&op);
}

/// An InstantSend lock seen after the abandon outranks it, as the key change
/// will be mined: it reads `sent` again, holds the next update of its
/// masternode, and a withdrawal waits on it through the history as well as
/// its barrier. A resend is still refused: the abandon's mark stands.
#[test]
fn mg10_an_instantsend_lock_after_the_abandon_makes_the_key_change_sent_again() {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (op, tx, _) = f.sent_key_change(&hash);
    f.abandon(tx.txid());
    assert_eq!(kind(f.state(&op)), "abandoned");
    assert!(
        f.engine
            .block_on(f.session.withdrawal_payout_changes(&pro_tx_hash))
            .is_empty()
    );

    let instant = TransactionContext::InstantSend(Default::default());
    f.block_event(vec![tx_record(tx.clone(), instant)]);
    assert_eq!(f.state(&op), ProTxOperationState::Sent);
    let e = f.preview_update(key_change(&hash, 6)).unwrap_err();
    assert_eq!(e.code(), "masternodes.update_pending");
    let e = f.update(key_change(&hash, 6), f.grant(COIN)).unwrap_err();
    assert!(
        matches!(&e, MasternodesError::UpdatePending { operation } if *operation == op.id),
        "{e:?}"
    );
    assert_eq!(
        f.engine
            .block_on(f.session.withdrawal_payout_changes(&pro_tx_hash)),
        vec![None]
    );
    assert_eq!(f.barrier_ops(), std::slice::from_ref(&op.id));
    f.assert_resend_refused(&op);
}

/// A key change whose one hand-off definitely failed (`not_sent`) and that
/// reached the wallet's history anyway, abandoned in Activity: its resend is
/// refused and nothing reaches the broadcaster; Discard, for bytes the
/// wallet never sent, still ends it.
#[test]
fn mg10_an_abandoned_not_sent_operation_is_never_resent_but_discards() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    *f.lib.mode.lock().unwrap() = Library::NoPeers;
    let op = f.update(key_change(&hash, 5), f.grant(COIN)).unwrap();
    assert_eq!(op.state, ProTxOperationState::NotSent);
    *f.lib.mode.lock().unwrap() = Library::Accept;
    let tx = f.lib.sent().pop().unwrap();
    f.seen_in_mempool(&tx);
    f.abandon(tx.txid());
    assert_eq!(f.state(&op), ProTxOperationState::NotSent);
    f.assert_resend_refused(&op);
    (f.engine)
        .block_on(f.mn().discard_operation(f.wallet, op.id.clone()))
        .unwrap();
    assert!(f.rows().iter().all(|r| r.id != op.id), "the row stays");
}

/// Tools ▸ Repair ▸ Remove unconfirmed transactions abandons through the
/// same finishing step: the sent registration's coins are released by it.
#[test]
fn mg10_remove_unconfirmed_frees_a_sent_registrations_coins() {
    let f = fx(Library::Accept);
    let (op, _, funding) = f.sent_registration();
    f.run_spv();
    let removed = (f.engine)
        .block_on(f.session.drop_unconfirmed(Some(f.wallet)))
        .unwrap();
    assert!(removed >= 1, "{removed}");
    f.assert_released_by_the_abandon(&op, funding);
    assert_eq!(kind(f.state(&op)), "abandoned");
    f.assert_resend_refused(&op);
}

/// Remove unconfirmed keeps what is InstantSend-locked, as its confirmation
/// says (`abandon_refusal`): a locked registration is not abandoned, reads
/// `sent` and keeps its coins.
#[test]
fn mg10_remove_unconfirmed_keeps_an_instantsend_locked_registration() {
    let f = fx(Library::Accept);
    let (op, tx, funding) = f.sent_registration();
    f.seen_with(&tx, TransactionContext::InstantSend(Default::default()));
    f.run_spv();
    (f.engine)
        .block_on(f.session.drop_unconfirmed(Some(f.wallet)))
        .unwrap();
    let marks = f
        .engine
        .block_on(f.session.abandoned_txids(f.wallet))
        .unwrap();
    assert!(!marks.contains(&tx.txid()), "abandoned");
    assert_eq!(f.state(&op), ProTxOperationState::Sent);
    f.assert_unlock_refused(funding);
    assert!(!f.selectable(funding), "{:?}", f.held());
}

/// An abandon that lands while a resend waits for the coin fence, past its
/// state check: the resend reads the state again under the fence, is
/// refused as `abandoned`, and hands nothing off.
#[test]
fn mg10_an_abandon_during_a_resend_stops_its_hand_off() {
    let f = fx(Library::Accept);
    let (op, tx, _) = f.sent_registration();
    let handed = f.lib.sent().len();
    let fence = f.engine.block_on(f.session.coin_fence(f.wallet)).unwrap();
    let resend = {
        let (mn, id, operation, grant) = (f.mn(), f.wallet, op.id.clone(), f.grant(COIN));
        f.session
            .rt
            .spawn(async move { mn.resend_operation(id, operation, grant).await })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while f.session.coin_fences.waiting(f.wallet) == 0 {
        assert!(
            !resend.is_finished(),
            "the resend never waited for the fence"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "the resend never waited for the fence"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    f.abandon(tx.txid());
    drop(fence);
    match f.engine.block_on(resend).unwrap() {
        Err(MasternodesError::OperationState { state }) => assert_eq!(state, "abandoned"),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.lib.sent().len(), handed, "handed off again");
}

impl Fx {
    /// A fresh BIP44 receive address of the wallet.
    fn receive_address(&self) -> dashcore::Address {
        let (s, id) = (Arc::clone(&self.session), self.wallet);
        self.engine
            .block_on(self.session.on_runtime(async move {
                let wallet = s.wallet(&id).await?;
                Ok(wallet.core().next_receive_address_for_account(0).await?)
            }))
            .unwrap()
    }

    /// #740's payment P, signed by the wallet and recorded in the mempool:
    /// it spends a confirmed coin of the wallet, pays half a coin elsewhere
    /// and two change outputs back to the wallet, and the update fee coin of
    /// [`Self::registered`] is gone, so the next operations are paid from
    /// P's change. Returns P, its input and its change coins.
    fn pending_payment(&self) -> (Transaction, OutPoint, [OutPoint; 2]) {
        use std::str::FromStr;
        let to = |address: dashcore::Address, value| TxOut {
            value,
            script_pubkey: address.script_pubkey(),
        };
        let prev = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([9; 32]), 0),
                ..Default::default()
            }],
            output: vec![to(self.receive_address(), COIN)],
            special_transaction_payload: None,
        };
        let input = OutPoint::new(prev.txid(), 0);
        self.hold(input, prev.output[0].clone());
        self.confirm(prev.clone(), 2);
        self.spend(OutPoint::new(Txid::from_byte_array([2; 32]), 0));
        let elsewhere = dashcore::Address::from_str(crate::send::test_support::FOREIGN)
            .unwrap()
            .assume_checked();
        let unsigned = Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: input,
                sequence: u32::MAX,
                ..Default::default()
            }],
            output: vec![
                to(elsewhere, COIN / 2),
                to(self.receive_address(), COIN / 5),
                to(self.receive_address(), COIN / 5 + 1_000),
            ],
            special_transaction_payload: None,
        };
        let mut psbt = dw_psbt::PartiallySignedTransaction::from_unsigned_tx(unsigned).unwrap();
        psbt.inputs[0].non_witness_utxo = Some(prev);
        let mut signed = (self.engine)
            .block_on(
                self.session
                    .sign_psbt(self.wallet, psbt, self.spend_grant(COIN)),
            )
            .unwrap();
        assert!(dw_psbt::finalize(&mut signed));
        let p = dw_psbt::extract(&signed).unwrap();
        self.seen_in_mempool(&p);
        let change = [1, 2].map(|vout| OutPoint::new(p.txid(), vout));
        for o in change {
            self.hold(o, p.output[o.vout as usize].clone());
        }
        (p, input, change)
    }

    /// A transaction paying `input` elsewhere: a rival of the payment that
    /// spent it.
    fn rival_of(input: OutPoint) -> Transaction {
        Transaction {
            version: 2,
            lock_time: 0,
            input: vec![dashcore::TxIn {
                previous_output: input,
                ..Default::default()
            }],
            output: vec![TxOut {
                value: COIN / 3,
                script_pubkey: dashcore::ScriptBuf::new(),
            }],
            special_transaction_payload: None,
        }
    }

    /// #740's operations, both paid from P's change: a payout-changing key
    /// change of the registered masternode `hash`, and a registration of an
    /// existing collateral paid from P's change or the key change's, each
    /// recorded in the mempool. Returns the key change, the registration and
    /// the collateral.
    fn operations_on_change(
        &self,
        hash: &str,
        change: [OutPoint; 2],
    ) -> (ProTxOperation, ProTxOperation, OutPoint) {
        let (key_change_op, k, _) = self.sent_key_change(hash);
        assert!(change.contains(&k.input[0].previous_output), "{k:?}");
        let collateral = self.credit(3, MASTERNODE_COLLATERAL);
        let req = RegistrationRequest {
            service: "1.2.3.5".into(),
            ..request(CollateralChoice::ExistingUtxo {
                outpoint: format!("{}-0", collateral.txid),
            })
        };
        let registration = self.register(req, self.grant(COIN)).unwrap();
        assert_eq!(registration.state, ProTxOperationState::Sent);
        let tx = self.lib.sent().pop().unwrap();
        let fee = tx.input[0].previous_output;
        assert!(change.contains(&fee) || fee.txid == k.txid(), "{tx:?}");
        self.seen_in_mempool(&tx);
        assert!(self.locked().contains(&collateral), "D9");
        (key_change_op, registration, collateral)
    }

    /// The operations funded from a conflicted payment's change are
    /// `conflicted`, and nothing holds on them: the barrier's operation
    /// reads `conflicted`, the follower unlocks the collateral and a later
    /// update of the masternode is signed.
    fn assert_released(
        &self,
        hash: &str,
        key_change_op: &ProTxOperation,
        registration: &ProTxOperation,
        collateral: OutPoint,
    ) {
        assert_eq!(self.state(key_change_op), ProTxOperationState::Conflicted);
        assert_eq!(self.state(registration), ProTxOperationState::Conflicted);
        assert_eq!(
            self.op_barrier_state(key_change_op),
            Some(ProTxOperationState::Conflicted)
        );
        self.follow();
        assert!(!self.locked().contains(&collateral), "D54");
        self.credit(4, COIN);
        let next = self.update(key_change(hash, 6), self.grant(COIN)).unwrap();
        assert_eq!(next.state, ProTxOperationState::Sent);
    }
}

/// #740: a key change and a registration paid from P's unconfirmed change.
/// The user abandons P, and a rival spend of P's input is mined. They can
/// never confirm (Core's `MarkConflicted` reaches them through P), so they
/// read `conflicted`: the next update is signed, the payout-change
/// barrier's operation is `conflicted` and the registration's collateral
/// unlocks.
#[test]
fn mg740_operations_on_an_abandoned_payments_change_are_conflicted_once_a_rival_is_mined() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    f.abandon(p.txid());
    assert_ne!(f.state(&key_change_op), ProTxOperationState::Conflicted);

    f.confirm(Fx::rival_of(input), 60);
    f.tip(66);
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #740 after a restart: the user abandoned P, and the rival is mined after
/// the app restarts. P's evidence is its abandoned copy, which the load
/// puts back into the history, so the operations read `conflicted` all the
/// same and nothing holds on them.
#[test]
fn mg740_operations_on_an_abandoned_payments_change_are_conflicted_after_a_restart() {
    let mut f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    f.abandon(p.txid());

    f.restart(&[(3, MASTERNODE_COLLATERAL)]);
    let vout = payload(&reg_tx).collateral_outpoint.vout;
    f.hold(
        OutPoint::new(reg_tx.txid(), vout),
        reg_tx.output[vout as usize].clone(),
    );
    f.confirm(reg_tx.clone(), 7);
    *f.seam.list.lock().unwrap() = Some(vec![entry_of(&reg_tx)]);
    assert!(
        (f.session.hub.history.get(&f.wallet, &p.txid())).is_some_and(|e| e.is_abandoned()),
        "the load restores P's abandoned copy"
    );
    assert_ne!(f.state(&key_change_op), ProTxOperationState::Conflicted);

    f.confirm(Fx::rival_of(input), 60);
    f.tip(66);
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #740: P abandoned, with its rival only in the mempool. P may still
/// confirm, so the operations read `abandoned` as the abandon left them
/// (D49), never `conflicted`: the next update waits on the key change, the
/// barrier's operation is `abandoned` and the collateral stays locked.
#[test]
fn mg740_an_abandoned_payments_rival_only_in_the_mempool_keeps_every_hold() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    f.abandon(p.txid());

    f.record(Fx::rival_of(input), TransactionContext::Mempool);
    f.tip(66);
    assert_eq!(f.state(&key_change_op), ProTxOperationState::Abandoned);
    assert_eq!(f.state(&registration), ProTxOperationState::Abandoned);
    assert_eq!(
        f.op_barrier_state(&key_change_op),
        Some(ProTxOperationState::Abandoned)
    );
    f.follow();
    assert!(f.locked().contains(&collateral), "unlocked");
    f.credit(4, COIN);
    let e = f.update(key_change(&hash, 6), f.grant(COIN)).unwrap_err();
    assert!(
        matches!(&e, MasternodesError::UpdateAbandonedPending { operation } if *operation == key_change_op.id),
        "{e:?}"
    );
}

/// #740 with P never abandoned (the history still holds it): the
/// operations paid from its change read `conflicted` once a rival of P's
/// input is mined final, and their fee inputs settle once that block is
/// buried, as a direct conflict's do: under SPV's ChainLock, at once.
#[test]
fn mg740_fee_inputs_of_operations_on_a_beaten_payments_change_settle_once_buried() {
    let f = fx(Library::Accept);
    let (_, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let (_, input, change) = f.pending_payment();
    let (key_change_op, registration, _) = f.operations_on_change(&hash, change);
    let ops = [&key_change_op.id, &registration.id];
    let fee_inputs = || -> Vec<String> {
        let rows = f.rows().into_iter().filter(|r| ops.contains(&&r.id));
        rows.map(|r| r.fee_inputs).collect()
    };
    assert_eq!(fee_inputs().len(), 2);
    assert!(fee_inputs().iter().all(|i| i != "[]"));

    f.confirm(Fx::rival_of(input), 60);
    f.tip(60);
    assert_eq!(f.state(&key_change_op), ProTxOperationState::Conflicted);
    assert_eq!(f.state(&registration), ProTxOperationState::Conflicted);
    f.follow();
    assert!(fee_inputs().iter().all(|i| i == "[]"), "{:?}", fee_inputs());
}

impl Fx {
    /// Runs `op` on the wallet's manager as dash-spv does, then hands the
    /// hub its events and flushes the wallet store.
    fn deliver<F>(&self, op: F)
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
        let manager = self.session.manager().unwrap();
        let events: Vec<platform_wallet::key_wallet_manager::WalletEvent> =
            self.engine.block_on(async move {
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let mut rx = wm.subscribe_events();
                op(&mut wm).await;
                std::iter::from_fn(|| rx.try_recv().ok()).collect()
            });
        for event in &events {
            self.session.hub.on_wallet_event(event);
        }
        self.session.hub.settle_rereads();
    }

    /// The scan reaches `height`, whose block holds `txs`: key-wallet
    /// records and stores them in that block. Returns its hash.
    fn mined(&self, height: u32, txs: Vec<Transaction>) -> dashcore::BlockHash {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let mut block = dashcore::Block {
            header: dashcore::blockdata::block::Header {
                version: dashcore::blockdata::block::Version::from_consensus(1),
                prev_blockhash: dashcore::BlockHash::all_zeros(),
                merkle_root: dashcore::TxMerkleNode::all_zeros(),
                time: 1_793_598_712,
                bits: dashcore::CompactTarget::from_consensus(0x207f_ffff),
                nonce: height,
            },
            txdata: txs,
        };
        block.header.merkle_root = block.compute_merkle_root().unwrap();
        let hash = block.block_hash();
        let id = self.wallet;
        self.deliver(move |wm| {
            Box::pin(async move {
                let wallets = BTreeSet::from([id.0]);
                wm.process_block_for_wallets(&block, hash, height, &wallets)
                    .await;
                wm.update_wallet_synced_height(&id.0, height);
            })
        });
        self.tip(height);
        hash
    }

    /// key-wallet applies a ChainLock of the block `hash` at `height`,
    /// which the wallet store keeps.
    fn chain_lock_applied(&self, height: u32, hash: dashcore::BlockHash) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        self.deliver(move |wm| {
            Box::pin(async move {
                wm.apply_chain_lock(dashcore::ChainLock {
                    block_height: height,
                    block_hash: hash,
                    signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                });
            })
        });
    }

    /// A quote's look at the masternode `pro_tx_hash`'s payout-change
    /// barriers, which deletes those it clears.
    fn quote_barriers(&self, pro_tx_hash: &[u8; 32]) {
        (self.engine).block_on(self.session.withdrawal_clear_barriers(pro_tx_hash));
    }

    /// #740's operations still hold: they read `state`, a quote keeps the
    /// key change's barrier, the follower keeps the collateral locked and a
    /// later update of the masternode is refused.
    fn assert_held(
        &self,
        what: &str,
        hash: &str,
        pro_tx_hash: &[u8; 32],
        (key_change_op, registration): (&ProTxOperation, &ProTxOperation),
        collateral: OutPoint,
        state: ProTxOperationState,
    ) {
        assert_eq!(self.state(key_change_op), state, "{what}");
        assert_eq!(self.state(registration), state, "{what}");
        self.quote_barriers(pro_tx_hash);
        assert!(
            self.barrier_ops().contains(&key_change_op.id),
            "{what}: the barrier"
        );
        self.follow();
        assert!(
            self.locked().contains(&collateral),
            "{what}: the collateral"
        );
        self.credit(4, COIN);
        let e = self.update(key_change(hash, 6), self.grant(COIN));
        assert!(e.is_err(), "{what}: a later update {e:?}");
    }
}

/// A block of the header chain [`ops::flat_headers`] answers, at `height`.
fn on_chain(height: u32) -> TransactionContext {
    use key_wallet::transaction_checking::BlockInfo;
    TransactionContext::InBlock(BlockInfo::new(height, dashcore::BlockHash::all_zeros(), 0))
}

/// #954 (M-1): the rival of P comes back from the wallet store after a
/// restart in a block a fork replaced, and the ChainLock the wallet applied
/// is at a greater height on the new branch. The header chain doesn't hold
/// the rival's block, so it beats nothing: the operations stay
/// `abandoned`, a quote keeps the barrier, the collateral stays locked and
/// a later update waits. Once the chain holds that block under the
/// ChainLock, all of it goes.
#[test]
fn mg954_a_rival_reloaded_from_a_replaced_block_after_a_restart_releases_nothing() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let mut f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    f.abandon(p.txid());
    // A re-send of P's input that pays the wallet change, as key-wallet
    // records a spend of its coin.
    let mut rival = Fx::rival_of(input);
    rival.output.push(TxOut {
        value: COIN / 4,
        script_pubkey: f.receive_address().script_pubkey(),
    });
    let stale = f.mined(60, vec![rival.clone()]);
    let replaced = dashcore::BlockHash::from_byte_array([0x60; 32]);
    let lock = dashcore::BlockHash::from_byte_array([0x61; 32]);
    f.forks.lock().unwrap().extend([(60, replaced), (61, lock)]);
    f.chain_lock_applied(61, lock);
    {
        let live = f.session.live().unwrap();
        crate::kill9::eventually("the store keeps the rival's block", || {
            let stored = (live.persister)
                .get_core_tx_record(f.wallet.0, &rival.txid())
                .unwrap();
            stored.and_then(|r| r.context.block_info().map(|b| b.block_hash())) == Some(stale)
        });
        crate::kill9::eventually("the store keeps the ChainLock", || {
            let stored = live.store.load().unwrap();
            let applied = (stored.wallets.get(&f.wallet.0))
                .and_then(|w| w.wallet_info.metadata.last_applied_chain_lock.clone());
            applied.is_some_and(|cl| (cl.block_height, cl.block_hash) == (61, lock))
        });
    }

    f.restart(&[(3, MASTERNODE_COLLATERAL)]);
    let vout = payload(&reg_tx).collateral_outpoint.vout;
    f.hold(
        OutPoint::new(reg_tx.txid(), vout),
        reg_tx.output[vout as usize].clone(),
    );
    f.record(reg_tx.clone(), on_chain(7));
    *f.seam.list.lock().unwrap() = Some(vec![entry_of(&reg_tx)]);
    let reloaded = f.session.hub.history.get(&f.wallet, &rival.txid());
    assert_eq!(
        reloaded.and_then(|e| e.context.block_info().map(|b| b.block_hash())),
        Some(stale),
        "the load restores the rival in its old block"
    );
    f.tip(66);
    let ops = (&key_change_op, &registration);
    let abandoned = ProTxOperationState::Abandoned;
    f.assert_held(
        "a replaced block",
        &hash,
        &pro_tx_hash,
        ops,
        collateral,
        abandoned,
    );

    f.forks.lock().unwrap().insert(60, stale);
    f.assert_released(&hash, &key_change_op, &registration, collateral);
    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
}

/// #954 (M-1): a rival of P in one block no ChainLock covers releases
/// nothing, as a reorg can undo it: a quote keeps the barrier, the
/// collateral stays locked and a later update waits. The block is orphaned
/// (the rival back in the mempool): all of it still holds. Once a ChainLock
/// covers the rival's block on the chain, the barrier clears and the
/// collateral unlocks.
#[test]
fn mg954_a_rival_in_a_block_no_chainlock_covers_releases_nothing_until_one_does() {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    f.abandon(p.txid());
    let ops = (&key_change_op, &registration);
    let abandoned = ProTxOperationState::Abandoned;
    let rival = Fx::rival_of(input);

    f.record(rival.clone(), on_chain(60));
    f.tip(60);
    f.assert_held("one block", &hash, &pro_tx_hash, ops, collateral, abandoned);
    f.record(rival.clone(), TransactionContext::Mempool);
    f.tip(61);
    f.assert_held("orphaned", &hash, &pro_tx_hash, ops, collateral, abandoned);

    f.record(rival, on_chain(61));
    f.chainlock(61);
    f.tip(66);
    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #954: an InstantSend-locked key change whose own fee input a plain
/// block spends (M-2), and a registration, not locked, whose fee input a
/// plain block spends (M-1's direct term). The lock outranks that block
/// (DIP-10), and the block is not final, so both stay `sent`: a quote
/// keeps the key change's barrier, a later update waits and the
/// registration's collateral stays locked. Once a ChainLock covers the
/// block they are `conflicted` and release.
#[test]
fn mg954_operations_hold_against_a_plain_block_rival_until_a_chainlock_locked_or_not() {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (key_change_op, k, k_fee) = f.sent_key_change(&hash);
    f.seen_with(&k, TransactionContext::InstantSend(Default::default()));
    let collateral = f.credit(3, MASTERNODE_COLLATERAL);
    let req = RegistrationRequest {
        service: "1.2.3.5".into(),
        ..request(CollateralChoice::ExistingUtxo {
            outpoint: format!("{}-0", collateral.txid),
        })
    };
    let registration = f.register(req, f.grant(COIN)).unwrap();
    let r_fee = f.lib.sent().pop().unwrap().input[0].previous_output;
    for (fee, nonce) in [(k_fee, 1), (r_fee, 2)] {
        let mut rival = Fx::rival_of(fee);
        rival.lock_time = nonce;
        f.record(rival, on_chain(60));
    }
    f.tip(66);
    let ops = (&key_change_op, &registration);
    let sent = ProTxOperationState::Sent;
    f.assert_held("a plain block", &hash, &pro_tx_hash, ops, collateral, sent);

    f.chainlock(60);
    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #953: P is never abandoned. A key change and a registration are paid from
/// P's unconfirmed change. A rival spend of P's input is mined through
/// key-wallet (the sweep path), so P and its descendants leave the history
/// without an abandoned mark. Once a ChainLock covers the rival's block,
/// both operations read `conflicted`: a later update is admitted, the payout
/// barrier clears and the collateral unlocks.
#[test]
fn mg953_operations_on_a_swept_payments_change_settle_once_a_rival_is_mined() {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);

    // Rival spends P's input to an external address (never abandoned here),
    // mined through key-wallet so `TransactionsSwept` sweeps P and its children.
    let rival = Fx::rival_of(input);
    let block_hash = f.mined(60, vec![rival]);
    assert!(
        f.session.hub.history.get(&f.wallet, &p.txid()).is_none(),
        "key-wallet swept P out of history"
    );
    f.forks.lock().unwrap().insert(60, block_hash);
    f.chain_lock_applied(60, block_hash);
    f.session.hub.note_chainlock(60, block_hash);
    f.tip(66);

    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #953 after a restart: P is never abandoned and is swept when a rival of
/// its input is mined through key-wallet. After restarting the wallet (which
/// runs `prune_sweep_notes`), evidence of P's sweep survives, so the
/// operations still read `conflicted`, a later update is admitted, the
/// barrier clears and the collateral unlocks.
#[test]
fn mg953_operations_on_a_swept_payments_change_stay_conflicted_after_a_restart() {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let mut f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);

    let rival = Fx::rival_of(input);
    let block_hash = f.mined(60, vec![rival]);
    assert!(
        f.session.hub.history.get(&f.wallet, &p.txid()).is_none(),
        "key-wallet swept P out of history"
    );
    f.forks.lock().unwrap().insert(60, block_hash);
    f.chain_lock_applied(60, block_hash);
    {
        let live = f.session.live().unwrap();
        crate::kill9::eventually("the store keeps the ChainLock", || {
            let stored = live.store.load().unwrap();
            let applied = (stored.wallets.get(&f.wallet.0))
                .and_then(|w| w.wallet_info.metadata.last_applied_chain_lock.clone());
            applied.is_some_and(|cl| (cl.block_height, cl.block_hash) == (60, block_hash))
        });
    }

    f.restart(&[(3, MASTERNODE_COLLATERAL)]);
    let vout = payload(&reg_tx).collateral_outpoint.vout;
    f.hold(
        OutPoint::new(reg_tx.txid(), vout),
        reg_tx.output[vout as usize].clone(),
    );
    f.record(reg_tx.clone(), on_chain(7));
    *f.seam.list.lock().unwrap() = Some(vec![entry_of(&reg_tx)]);
    f.forks.lock().unwrap().insert(60, block_hash);
    f.session.hub.note_chainlock(60, block_hash);
    f.tip(66);

    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}

/// #953: P is never abandoned, and a rival of P's input is only in the
/// mempool (including a sweep with no winning block, e.g. an unmined rival).
/// Every hold stays: the operations remain `sent`, the barrier stays, the
/// collateral stays locked and a later update is refused.
#[test]
fn mg953_a_swept_payments_rival_only_in_the_mempool_keeps_every_hold() {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);

    let rival = Fx::rival_of(input);
    f.record(rival.clone(), TransactionContext::Mempool);
    f.session
        .hub
        .apply_wallet_event(&platform_wallet::events::WalletEvent::TransactionsSwept {
            wallet_id: f.wallet.0,
            txids: vec![p.txid()],
            superseded_by: rival.txid(),
            winner_block: None,
            released_outpoints: Vec::new(),
            balance: Default::default(),
            account_balances: Default::default(),
        });
    f.tip(66);
    let ops = (&key_change_op, &registration);
    f.assert_held(
        "mempool rival",
        &hash,
        &pro_tx_hash,
        ops,
        collateral,
        ProTxOperationState::Sent,
    );
}

impl Fx {
    /// #1297's operations still hold, without spending anything to check it:
    /// both read `sent`, a quote keeps the key change's barrier and the
    /// follower keeps the collateral locked.
    fn assert_still_held(
        &self,
        what: &str,
        pro_tx_hash: &[u8; 32],
        (key_change_op, registration): (&ProTxOperation, &ProTxOperation),
        collateral: OutPoint,
    ) {
        assert_eq!(
            self.state(key_change_op),
            ProTxOperationState::Sent,
            "{what}"
        );
        assert_eq!(
            self.state(registration),
            ProTxOperationState::Sent,
            "{what}"
        );
        self.quote_barriers(pro_tx_hash);
        assert!(
            self.barrier_ops().contains(&key_change_op.id),
            "{what}: the barrier"
        );
        self.follow();
        assert!(
            self.locked().contains(&collateral),
            "{what}: the collateral"
        );
    }
}

/// #1297: P's input pays `COIN / 4` elsewhere, another spend than
/// [`Fx::rival_of`]'s.
fn spend_again(input: OutPoint) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: input,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: COIN / 4,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    }
}

/// #1297: a rival of P's input is mined, so key-wallet sweeps P and the
/// operations built on its change; a fork then replaces the rival's block,
/// and the user drops the rival in Activity. Its coin, P's input, is free
/// again, and the operations on P's change keep every hold: P may still be
/// mined. The way out is a spend of that coin. While the spend is only in
/// the mempool, or in a block no ChainLock covers, everything stays held;
/// once its block is final, P can never confirm, so the operations read
/// `conflicted` and nothing holds.
#[test]
fn mg1297_operations_on_a_swept_payments_change_settle_once_the_dropped_rivals_coin_is_spent_in_a_final_block()
 {
    let f = fx(Library::Accept);
    let (reg_tx, reg) = f.registered();
    let hash = reg.pro_tx_hash.clone().unwrap();
    let pro_tx_hash = reg_tx.txid().to_byte_array();
    let (p, input, change) = f.pending_payment();
    let (key_change_op, registration, collateral) = f.operations_on_change(&hash, change);
    let ops = (&key_change_op, &registration);

    let rival = Fx::rival_of(input);
    f.mined(60, vec![rival.clone()]);
    assert!(
        f.session.hub.history.get(&f.wallet, &p.txid()).is_none(),
        "key-wallet swept P out of history"
    );
    f.deliver(|wm| {
        use platform_wallet::key_wallet_manager::WalletInterface;
        Box::pin(async move { wm.truncate_above(59).unwrap() })
    });
    let elsewhere = OutPoint::new(Txid::from_byte_array([0x60; 32]), 0);
    let replaced = f.mined(60, vec![spend_again(elsewhere)]);
    f.forks.lock().unwrap().insert(60, replaced);
    f.abandon(rival.txid());
    f.tip(66);
    f.assert_still_held("the rival dropped", &pro_tx_hash, ops, collateral);

    let again = spend_again(input);
    f.record(again.clone(), TransactionContext::Mempool);
    f.tip(67);
    f.assert_still_held(
        "the coin spent in the mempool",
        &pro_tx_hash,
        ops,
        collateral,
    );

    let block_hash = f.mined(70, vec![again.clone()]);
    f.forks.lock().unwrap().insert(70, block_hash);
    let in_block = key_wallet::transaction_checking::BlockInfo::new(70, block_hash, 0);
    f.record(again, TransactionContext::InBlock(in_block));
    f.tip(72);
    f.assert_still_held(
        "the spend in a block no ChainLock covers",
        &pro_tx_hash,
        ops,
        collateral,
    );

    f.chain_lock_applied(70, block_hash);
    f.session.hub.note_chainlock(70, block_hash);
    f.tip(76);
    f.quote_barriers(&pro_tx_hash);
    assert!(!f.barrier_ops().contains(&key_change_op.id), "cleared");
    f.assert_released(&hash, &key_change_op, &registration, collateral);
}
