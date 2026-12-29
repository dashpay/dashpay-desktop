//! A move to Platform whose coins were final before the last start, one of them
//! then spent by the same phrase on another device, with change back
//! (`platform/lease/unsent.rs`). The store gets no spend of such a coin: the
//! library notes one only for a coin it holds, a payment it holds, or a claim.

use platform_wallet::AssetLockFundingType;

use super::*;

/// A kind of move: its step, flow and funding type.
type Kind = (&'static str, FlowKind, AssetLockFundingType);
const ADD: Kind = (
    "paddr/0/funding",
    FlowKind::PlatformAddressFund,
    AssetLockFundingType::AssetLockAddressTopUp,
);
const SHIELD: Kind = (
    "shield/0/funding",
    FlowKind::Shield,
    AssetLockFundingType::AssetLockShieldedAddressTopUp,
);
const TOP_UP: Kind = (
    "topup/0-0/funding",
    FlowKind::TopUp,
    AssetLockFundingType::IdentityTopUp,
);

struct Move {
    _dir: Option<tempfile::TempDir>,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    paid: Transaction,
    funded: dashcore::BlockHash,
    lock: Transaction,
    step: &'static str,
    a: OutPoint,
    b: OutPoint,
    /// The last block the wallet scanned.
    tip: std::cell::Cell<u32>,
}

impl Move {
    /// Its payment of `a` and `b` is recorded, `row`: with its lock tracked.
    /// Started again since.
    fn new(row: bool, kind: Kind) -> Self {
        let (dir, engine, session, id, paid) = wallet_funded_unmined();
        let mut made = Self::of(engine, session, (id, paid), row, kind);
        made._dir = Some(dir);
        made
    }

    /// [`Self::new`] of the wallet `id`, which `paid` funded.
    fn of(
        engine: Engine,
        session: Arc<NetworkSession>,
        (id, paid): (WalletId, Transaction),
        row: bool,
        kind: Kind,
    ) -> Self {
        let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
        let funded = final_at_tip(&engine, &session, id, vec![paid.clone()]).1;
        let session = reopened(&engine, session);
        let (step, _, funding_type) = kind;
        let lock = asset_lock(&engine, &session, id, &[a, b], ADD.2);
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[lock.txid()]);
        if !step.is_empty() {
            signed_by(&engine, &session, id, &lock, kind);
        }
        if row {
            track(&engine, &session, id, &lock, funding_type);
        }
        let moved = Self {
            _dir: None,
            engine,
            session,
            id,
            paid,
            funded,
            lock,
            step,
            a,
            b,
            tip: TIP.into(),
        };
        moved.started_again()
    }

    fn started_again(mut self) -> Self {
        self.session = reopened(&self.engine, self.session);
        start_spv(&self.engine, &self.session);
        refresh(&self.engine, &self.session, self.id);
        self.headers(&[]);
        self
    }

    /// The headers: `paid`'s block, then `above`.
    fn headers(&self, above: &[(u32, dashcore::BlockHash)]) {
        let mut chain = vec![(TIP, self.funded)];
        chain.extend_from_slice(above);
        header_chain(&self.session, &chain);
    }

    /// The other device's payment of `coin`, with change to the wallet.
    fn rival(&self, coin: OutPoint) -> Transaction {
        Transaction {
            input: vec![dashcore::TxIn {
                previous_output: coin,
                ..Default::default()
            }],
            output: vec![dashcore::TxOut {
                value: COIN - 1_000,
                script_pubkey: fresh_address(&self.engine, &self.session, self.id).script_pubkey(),
            }],
            ..foreign()
        }
    }

    fn mined(&self, height: u32, txs: Vec<Transaction>) -> (u32, dashcore::BlockHash) {
        let block = block_with(txs.clone()).block_hash();
        mined(&self.engine, &self.session, self.id, height, txs);
        self.tip.set(height);
        (height, block)
    }

    fn chain_lock(&self, (height, block): (u32, dashcore::BlockHash)) {
        chain_lock(&self.engine, &self.session, self.id, height, block);
    }

    fn look(&self) {
        settle_at_tip(&self.engine, &self.session, self.id, self.tip.get());
        self.engine.block_on(self.session.settle_every_unsent());
    }

    /// The rescan an abandon starts comes to its end.
    fn scanned_again(&self, above: Vec<Vec<Transaction>>) {
        let mut last = vec![vec![self.paid.clone()]];
        last.extend(above);
        rescanned(&self.engine, &self.session, self.id, last);
    }

    /// Its lock is tracked, and its payment given up.
    fn state(&self) -> (bool, bool) {
        let lock = self.lock.txid();
        let entry = self.session.hub.history.get(&self.id, &lock);
        let tracked = tracked(&self.engine, &self.session, self.id, lock);
        (tracked, entry.is_some_and(|e| e.is_abandoned()))
    }

    fn status(&self) -> Option<DispatchState> {
        status(&self.session, self.id, self.step)
    }

    fn spendable(&self, coin: OutPoint) -> bool {
        spendable(&self.engine, &self.session, self.id, coin)
    }
}

/// A start again, with the vault of the `kill -9` rows opened.
fn reopened(engine: &Engine, session: Arc<NetworkSession>) -> Arc<NetworkSession> {
    let session = super::super::reopen(engine, session);
    if session.vault.lock_state() == dw_vault::LockState::Locked {
        let unlocked = session.vault_op(|v| v.unlock(PASS, dw_vault::UnlockScope::Full));
        engine.block_on(unlocked).unwrap();
    }
    session
}

/// Once the other payment is ChainLocked the move ends, its payment is given up
/// and its other coin comes back with nothing asked of the user, whether its
/// lock is tracked or not, after two starts in a row, and with one between the
/// giving up and the rescan.
#[test]
fn it_ends_and_brings_its_other_coin_back() {
    let rows = [
        (true, 0, ADD),
        (false, 0, ADD),
        (true, 1, ADD),
        (true, 2, ADD),
        (true, 0, SHIELD),
        (true, 0, TOP_UP),
    ];
    for (row, starts, kind) in rows {
        let mut m = Move::new(row, kind);
        if starts > 0 {
            m = m.started_again();
        }
        let open = m.status();
        assert!(matches!(
            open,
            Some(DispatchState::WillBeSent | DispatchState::MaybeSent)
        ));
        let rival = m.rival(m.a);
        let at = m.mined(TIP + 1, vec![rival.clone()]);
        m.headers(&[at]);
        m.look();
        assert_eq!(
            (m.state(), m.status()),
            ((row, false), open),
            "not ChainLocked"
        );
        assert!(!m.spendable(m.b));
        m.chain_lock(at);
        m.look();
        assert_eq!(m.state(), (false, true), "{row} {starts} {}", m.step);
        assert_eq!(m.status(), Some(DispatchState::NotSent));
        if starts > 1 {
            m = m.started_again();
            m.headers(&[at]);
            m.look();
        }
        m.scanned_again(vec![vec![rival.clone()]]);
        assert!(m.spendable(m.b), "{row} {starts}: B is missing");
        assert!(!m.spendable(m.a), "{row} {starts}: A was spent");
        assert!(m.spendable(OutPoint::new(rival.txid(), 0)), "the change");
    }
}

/// A payment that spends none of its coins ends nothing, nor does one no block
/// holds.
#[test]
fn only_a_mined_spend_of_its_coins_ends_it() {
    let m = Move::new(true, ADD);
    let other = m.rival(OutPoint::new(m.paid.txid(), 2));
    let pending = m.rival(m.a);
    mempool(&m.engine, &m.session, m.id, &pending);
    let at = m.mined(TIP + 1, vec![other]);
    m.headers(&[at]);
    m.chain_lock(at);
    m.look();
    assert_eq!(m.state(), (true, false));
    assert!(m.status().is_some_and(|s| s != DispatchState::NotSent));
}

/// Its own payment, confirmed, is no other's: nothing is given up, and the lock
/// stays for its credits, also one Platform already used.
#[test]
fn its_own_confirmed_payment_ends_nothing() {
    for used in [false, true] {
        let m = Move::new(true, ADD);
        if used {
            let (s, id) = (Arc::clone(&m.session), m.id);
            let consumed = m.session.on_runtime(async move {
                let w = s.wallet(&id).await?;
                for lock in w.state_mut().await.tracked_asset_locks.values_mut() {
                    lock.status = platform_wallet::AssetLockStatus::Consumed;
                }
                Ok(())
            });
            m.engine.block_on(consumed).unwrap();
        }
        let at = m.mined(TIP + 1, vec![m.lock.clone()]);
        m.headers(&[at]);
        m.chain_lock(at);
        m.look();
        assert_eq!(m.state(), (true, false), "{used}");
        assert_ne!(m.status(), Some(DispatchState::NotSent), "{used}");
    }
}

/// A block a reorg replaced proves nothing, whether the wallet heard of the fork
/// or a ChainLock above only reaches its height: the move stays until the other
/// payment is in a block of the chain the ChainLock is on.
#[test]
fn a_replaced_block_ends_nothing() {
    for heard in [true, false] {
        let m = Move::new(true, ADD);
        let rival = m.rival(m.a);
        let at = m.mined(TIP + 1, vec![rival.clone()]);
        let new = block_with(vec![foreign(), foreign()]).block_hash();
        let next = (TIP + 2, block_with(vec![foreign()]).block_hash());
        m.headers(&[(TIP + 1, new), next]);
        if heard {
            super::super::deliver(&m.engine, &m.session, m.id, |wm| {
                Box::pin(async move { wm.truncate_above(TIP).unwrap() })
            });
            m.mined(TIP + 1, vec![foreign(), foreign()]);
        }
        m.mined(TIP + 2, vec![foreign()]);
        m.chain_lock(next);
        m.look();
        assert_eq!(m.state(), (true, false), "{heard}: a replaced block");
        assert!(m.status().is_some_and(|s| s != DispatchState::NotSent));
        if !heard {
            m.headers(&[at, next]);
            m.look();
            assert_eq!(m.state(), (false, true), "its block is on the chain");
        }
    }
}

/// A registration's or an invitation's lock stays, and with it its payment: its
/// own flow settles it, as an identity may stand for it on Platform
/// (`drop_overtaken_locks` names the types it drops).
#[test]
fn a_registration_or_an_invitation_keeps_its_lock() {
    for funding_type in [
        AssetLockFundingType::IdentityRegistration,
        AssetLockFundingType::IdentityInvitation,
    ] {
        let m = Move::new(true, ("", FlowKind::Registration, funding_type));
        let at = m.mined(TIP + 1, vec![m.rival(m.a)]);
        m.headers(&[at]);
        m.chain_lock(at);
        m.look();
        assert_eq!(m.state(), (true, false), "{funding_type:?}");
    }
}

/// While a coin it would free is one the wallet counts only at the next start
/// (its own payment became final in this session), the payment stays; that start
/// gives it up, also once a new ChainLock is in, and the coin comes back.
#[test]
fn it_waits_for_the_start_that_counts_its_other_coin() {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let lock = asset_lock(&engine, &session, id, &[a, b], ADD.2);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let session = super::super::reopen(&engine, session);
    start_spv(&engine, &session);
    let rival = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        ..foreign()
    };
    let txs = vec![paid, rival];
    let block = (TIP + 1, block_with(txs.clone()).block_hash());
    let next = (TIP + 2, block_with(vec![foreign()]).block_hash());
    let first = (TIP, dashcore::BlockHash::from_byte_array([1; 32]));
    let chain = [first, block, next];
    header_chain(&session, &chain);
    chain_lock(&engine, &session, id, first.0, first.1);
    mined(&engine, &session, id, block.0, txs.clone());
    wait_spend_stored(&session, id, a);
    chain_lock(&engine, &session, id, block.0, block.1);
    uncount(&engine, &session, id, b);
    let given_up = |session: &Arc<NetworkSession>, tip: u32| {
        settle_at_tip(&engine, session, id, tip);
        engine.block_on(session.settle_every_unsent());
        (session.hub.history.get(&id, &lock.txid())).is_some_and(|e| e.is_abandoned())
    };
    assert!(!given_up(&session, block.0));
    assert!(!spendable(&engine, &session, id, b));

    let session = super::super::reopen(&engine, session);
    start_spv(&engine, &session);
    header_chain(&session, &chain);
    mined(&engine, &session, id, next.0, vec![foreign()]);
    chain_lock(&engine, &session, id, next.0, next.1);
    assert!(given_up(&session, next.0), "kept");
    rescanned(
        &engine,
        &session,
        id,
        vec![vec![foreign()], txs, vec![foreign()]],
    );
    assert!(spendable(&engine, &session, id, b), "B is missing");
    assert!(!spendable(&engine, &session, id, a), "A was spent");
}

/// So it does where the coin becomes such a one between the look and the abandon:
/// nothing is stored, no later look of the session gets as far as an abandon, and
/// the next start gives it up and counts the coin.
#[test]
fn it_waits_where_the_coin_becomes_final_just_before_the_abandon() {
    for heard in [true, false] {
        a_coin_final_just_before_the_abandon(heard);
    }
}

/// `heard`: the history knows already that the coin's own payment is final.
fn a_coin_final_just_before_the_abandon(heard: bool) {
    let (_dir, engine, session, id, paid) = wallet_funded_unmined();
    let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
    let lock = asset_lock(&engine, &session, id, &[a, b], ADD.2);
    mempool(&engine, &session, id, &lock);
    wait_stored(&session, id, &[lock.txid()]);
    let session = super::super::reopen(&engine, session);
    start_spv(&engine, &session);
    let rival = Transaction {
        input: vec![dashcore::TxIn {
            previous_output: a,
            ..Default::default()
        }],
        ..foreign()
    };
    let funding = paid.txid();
    let txs = vec![paid, rival];
    let block = (TIP + 1, block_with(txs.clone()).block_hash());
    let next = (TIP + 2, block_with(vec![foreign()]).block_hash());
    let first = (TIP, dashcore::BlockHash::from_byte_array([1; 32]));
    let chain = [first, block, next];
    header_chain(&session, &chain);
    chain_lock(&engine, &session, id, first.0, first.1);
    mined(&engine, &session, id, block.0, txs.clone());
    wait_spend_stored(&session, id, a);
    chain_lock(&engine, &session, id, block.0, block.1);
    settle_at_tip(&engine, &session, id, block.0);
    let given_up = |session: &Arc<NetworkSession>| {
        (session.hub.history.get(&id, &lock.txid())).is_some_and(|e| e.is_abandoned())
    };
    let stored = || {
        let rows = move |db: &dw_appdb::AppDb| db.settings_with_prefix_lossy(&id.to_string(), "");
        engine.block_on(session.appdb_op(rows)).unwrap()
    };
    let arm = || {
        let pause = Arc::new(crate::coins::TestPause::default());
        *session.hub.pause_abandon.lock().unwrap() = Some(Arc::clone(&pause));
        pause
    };
    let (pause, before) = (arm(), stored());
    let looks = Arc::clone(&session);
    let task = (session.rt).spawn(async move { looks.settle_every_unsent().await });
    eventually("the abandon", || {
        pause.reached.load(std::sync::atomic::Ordering::SeqCst)
    });
    uncount(&engine, &session, id, b);
    if !heard {
        session.hub.history.with_wallet(id, |h| {
            let entry = h.txs.get_mut(&funding).unwrap();
            entry.context = key_wallet::transaction_checking::TransactionContext::Mempool;
            entry.instant_locked = false;
        });
    }
    pause.release.notify_one();
    engine.block_on(task).unwrap();
    assert!(
        !given_up(&session),
        "B would be missing until the next start: {heard}"
    );
    assert_eq!(stored(), before, "it stored something: {heard}");
    assert!(session.hub.rescan_held(&id).is_empty());
    assert!(!session.hub.abandon_batch_pending(&id));
    let refused = session
        .hub
        .refused_abandons
        .lock()
        .unwrap()
        .get(&id)
        .cloned();
    assert!(refused.is_some_and(|(_, stays)| stays.contains(&lock.txid())));
    let pause = arm();
    pause.release.notify_one();
    for tip in [block, next] {
        chain_lock(&engine, &session, id, tip.0, tip.1);
        engine.block_on(session.settle_every_unsent());
    }
    let reached = pause.reached.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        !reached && !given_up(&session),
        "tried again in the session: {heard}"
    );

    let session = super::super::reopen(&engine, session);
    start_spv(&engine, &session);
    header_chain(&session, &chain);
    mined(&engine, &session, id, next.0, vec![foreign()]);
    chain_lock(&engine, &session, id, next.0, next.1);
    settle_at_tip(&engine, &session, id, next.0);
    engine.block_on(session.settle_every_unsent());
    assert!(given_up(&session), "the next start: {heard}");
    rescanned(
        &engine,
        &session,
        id,
        vec![vec![foreign()], txs, vec![foreign()]],
    );
    assert!(spendable(&engine, &session, id, b), "B is back: {heard}");
}

/// So it does while such a coin was spent by a payment built on its change, which
/// goes with it.
#[test]
fn it_waits_for_the_other_coin_of_what_is_built_on_its_change() {
    let m = Move::new(false, ADD);
    let to = fresh_address(&m.engine, &m.session, m.id);
    let late = super::super::own_spend_disk_tests::funding(8, std::slice::from_ref(&to), COIN);
    mempool(&m.engine, &m.session, m.id, &late);
    super::super::instant_lock(&m.engine, &m.session, m.id, &late);
    let own = own_scripts(&m.engine, &m.session, m.id);
    let change = (m.lock.output.iter()).position(|o| own.contains(&o.script_pubkey));
    let change = change.unwrap();
    let from = &m.lock.output[change].script_pubkey;
    let from = dashcore::Address::from_script(from, dashcore::Network::Regtest).unwrap();
    let change = OutPoint::new(m.lock.txid(), change as u32);
    let c = OutPoint::new(late.txid(), 0);
    let child = Transaction {
        input: [change, c]
            .map(|previous_output| dashcore::TxIn {
                previous_output,
                ..Default::default()
            })
            .to_vec(),
        ..foreign()
    };
    let owners = [from, to];
    let child = super::super::signed_by_wallet_each(&m.engine, &m.session, m.id, &owners, child);
    mempool(&m.engine, &m.session, m.id, &child);
    wait_stored(&m.session, m.id, &[child.txid()]);
    let m = m.started_again();
    let txs = vec![late, m.rival(m.a)];
    let at = m.mined(TIP + 1, txs.clone());
    m.headers(&[at]);
    m.chain_lock(at);
    uncount(&m.engine, &m.session, m.id, c);
    m.look();
    assert_eq!(m.state(), (false, false));
    let m = m.started_again();
    m.headers(&[at]);
    m.look();
    assert_eq!(m.state(), (false, true));
    m.scanned_again(vec![txs]);
    assert!(m.spendable(c) && m.spendable(m.b));
}

/// Takes `coin` out of the balance, as a claim restored at the start would.
fn uncount(engine: &Engine, session: &Arc<NetworkSession>, id: WalletId, coin: OutPoint) {
    let s = Arc::clone(session);
    let uncounted = session.on_runtime(async move {
        let w = s.wallet(&id).await?;
        let mut state = w.state_mut().await;
        for account in state.core_wallet.accounts.all_funding_accounts_mut() {
            account.utxos.remove(&coin);
        }
        Ok(())
    });
    engine.block_on(uncounted).unwrap();
}

/// A refused Abandon is not asked for again at the same tip.
#[test]
fn a_refused_abandon_waits_for_the_next_tip() {
    let m = Move::new(true, ADD);
    let at = m.mined(TIP + 1, vec![m.rival(m.a)]);
    m.headers(&[at]);
    m.chain_lock(at);
    let marks = (m.session.data_dir()).join(dw_store_upgrade::UPGRADE_BACKUPS_DIR);
    let mark = marks.join(dw_store_upgrade::RESTORED_MARK);
    std::fs::create_dir_all(marks).unwrap();
    std::fs::write(&mark, "").unwrap();
    m.look();
    assert_eq!(m.state(), (false, false), "refused while restored");
    std::fs::remove_file(mark).unwrap();
    m.look();
    assert_eq!(m.state(), (false, false), "asked again at the same tip");
    let next = m.mined(TIP + 2, vec![foreign()]);
    m.headers(&[at, next]);
    m.look();
    assert_eq!(m.state(), (false, true));
}

/// Encrypted: an unencrypted vault's key is in an OS store the relaunch would
/// not have.
pub(super) const PASS: &[u8] = b"kill9 overtaken move";
const ROW: &str = "overtaken_move";
const CHILD: &str = "mempool_sync_tests::stuck_lock_repair_tests::older_coins::overtaken_child";

/// Run by the row in a child process: the move is overtaken, and held once its
/// lock is dropped (`dropped`), once it ended (`ended`), or once its payment is
/// given up and before the rescan (`given_up`). Reports the transactions.
#[test]
#[ignore = "a child process of the H-03 kill -9 matrix"]
fn overtaken_child() {
    let Some(child) = crate::kill9::child(ROW) else {
        return;
    };
    let (engine, session) = crate::kill9::engine_at(&child.root, PASS, true);
    let options = crate::ImportOptions {
        birth_height: Some(FUNDED_AT - 1),
        ..Default::default()
    };
    let phrase = zeroize::Zeroizing::new(super::super::PHRASE.to_vec());
    let none = zeroize::Zeroizing::new(Vec::new());
    let id = (engine.block_on(session.import_wallet(phrase, none, options))).unwrap();
    let paid = super::super::own_spend_disk_tests::funded_unmined(&engine, &session, id);
    let m = Move::of(engine, session, (id, paid), true, ADD);
    let rival = m.rival(m.a);
    let at = m.mined(TIP + 1, vec![rival.clone()]);
    m.headers(&[at]);
    m.chain_lock(at);
    let pause = Arc::new(crate::coins::TestPause::default());
    let _task = match child.point.as_str() {
        "dropped" => {
            let dropped = m.session.drop_overtaken_locks(m.id);
            m.engine.block_on(dropped).unwrap();
            None
        }
        "ended" => {
            settle_at_tip(&m.engine, &m.session, m.id, TIP + 1);
            None
        }
        "given_up" => {
            settle_at_tip(&m.engine, &m.session, m.id, TIP + 1);
            *m.session.hub.pause_before_rescan.lock().unwrap() = Some(Arc::clone(&pause));
            let session = Arc::clone(&m.session);
            let look = async move { session.settle_every_unsent().await };
            let task = m.session.rt.spawn(look);
            assert!(pause.wait_reached(crate::kill9::WAIT), "it is given up");
            Some(task)
        }
        other => panic!("no point {other:?}"),
    };
    assert!(!m.state().0, "its lock is dropped");
    let hex = |tx: &Transaction| dashcore::consensus::encode::serialize_hex(tx);
    let report = [hex(&m.paid), hex(&m.lock), hex(&rival)];
    crate::kill9::reached(&child, &serde_json::to_string(&report).unwrap());
}

/// Killed between the drop of its lock, the end of the move, the giving up of its
/// payment and the rescan that frees its other coin: the next start does the
/// rest, once.
#[test]
#[ignore = "H-03 kill -9 matrix (nightly): cargo test -p dw-engine --lib kill9 -- --ignored --skip kill9_finding"]
fn kill9_an_overtaken_move_killed_on_its_way_brings_its_coin_back() {
    for point in ["dropped", "ended", "given_up"] {
        let (dir, report) = crate::kill9::killed_at(CHILD, ROW, point);
        let txs: [String; 3] = serde_json::from_str(&report).unwrap();
        let [paid, lock, rival] = txs.map(|hex| -> Transaction {
            dashcore::consensus::deserialize(&hex::decode(hex).unwrap()).unwrap()
        });
        let (engine, session) = crate::kill9::engine_at(dir.path(), PASS, true);
        let id = session.wallet_infos().unwrap()[0].wallet_id;
        let [a, b] = [0, 1].map(|vout| OutPoint::new(paid.txid(), vout));
        let m = Move {
            _dir: None,
            funded: block_with(vec![paid.clone()]).block_hash(),
            engine,
            session,
            id,
            paid,
            lock,
            step: ADD.0,
            a,
            b,
            tip: (TIP + 1).into(),
        };
        start_spv(&m.engine, &m.session);
        refresh(&m.engine, &m.session, m.id);
        let block = block_with(vec![rival.clone()]).block_hash();
        m.headers(&[(TIP + 1, block)]);
        m.look();
        assert_eq!(m.state(), (false, true), "{point}");
        let ended = matches!(m.status(), None | Some(DispatchState::NotSent));
        assert!(ended, "{point}: {:?}", m.status());
        m.scanned_again(vec![vec![rival.clone()]]);
        assert!(m.session.hub.rescan_held(&m.id).is_empty(), "{point}");
        let (s, id) = (Arc::clone(&m.session), m.id);
        let coins = m.session.on_runtime(async move {
            let w = s.wallet(&id).await?;
            let state = w.state().await;
            let accounts = state.core_wallet.accounts.all_funding_accounts();
            Ok((accounts.iter())
                .flat_map(|a| a.utxos.keys().copied())
                .collect::<Vec<_>>())
        });
        let coins = m.engine.block_on(coins).unwrap();
        assert!(coins.contains(&m.b), "{point}: B is missing");
        assert!(!coins.contains(&m.a), "{point}: A was spent");
        let Move {
            engine, session, ..
        } = m;
        drop(session);
        crate::kill9::close(engine);
    }
}
