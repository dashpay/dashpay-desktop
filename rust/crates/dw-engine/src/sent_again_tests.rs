//! A payment that is abandoned and then sent again waits as any other.

#[path = "unanswered_payment_tests.rs"]
mod unanswered_payment_tests;

#[path = "abandoned_payment_tests.rs"]
mod abandoned_payment_tests;
#[path = "any_order_tests.rs"]
mod any_order_tests;
#[path = "contact_lock_tests.rs"]
mod contact_lock_tests;
#[path = "other_coins_tests.rs"]
mod other_coins_tests;
#[path = "returned_coins_tests.rs"]
mod returned_coins_tests;
#[path = "unconfirmed_payment_tests.rs"]
mod unconfirmed_payment_tests;
#[path = "unfinished_rescan_tests.rs"]
mod unfinished_rescan_tests;

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dash_spv::SyncState;
use dashcore::{OutPoint, Transaction, Txid};
use dw_vault::{Credential, GrantPurpose};
use platform_wallet::PlatformWalletError;

use super::own_spend_disk_tests::{
    COIN, FOREIGN, FUNDED_AT, TIP, abandon, eventually, eventually_within, foreign, fresh_address,
    funding, header_chain, own_scripts, spendable, start_offline_spv, synced, wait_stored,
};
use super::{balances, engine_wallet, instant_lock, mempool, mined, relay, reopen, rows};
use crate::history::TxStatusKind::{Abandoned, Confirmed, Confirming, Unconfirmed};
use crate::send::{CoinSource, FeeMode, PreparedTx, Recipient, TestBroadcaster, TxDraft};
use crate::session::NetworkSession;
use crate::{Engine, EngineError, WalletId};

/// How handing a payment to the network ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Handed {
    Over,
    /// It never left.
    Not,
    /// It may have left.
    Maybe,
}

/// A payment handed over, and whether it was stored as sent and as abandoned then.
pub(super) type Seen = (Transaction, bool, bool);

/// Hands payments over as told, and keeps them with the marks they had then.
struct Net {
    ends: Handed,
    /// The network locks the payment before the hand-over returns.
    locks: bool,
    /// The app's database does not read the sent marks once, right after the hand-over.
    unread: bool,
    session: std::sync::Weak<NetworkSession>,
    wallet: WalletId,
    seen: Mutex<Vec<Seen>>,
}

impl TestBroadcaster for Net {
    fn before_entry(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn broadcast(
        &self,
        tx: &Transaction,
        _first: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Txid, PlatformWalletError>> + Send>> {
        let session = self.session.upgrade().unwrap();
        let (sent, abandoned) = marks(&session, self.wallet, tx.txid());
        self.seen
            .lock()
            .unwrap()
            .push((tx.clone(), sent, abandoned));
        let answer = match self.ends {
            Handed::Over => Ok(tx.txid()),
            Handed::Not => Err(PlatformWalletError::TransactionBroadcast("refused".into())),
            Handed::Maybe => Err(PlatformWalletError::TransactionBroadcastUnconfirmed(
                "no answer".into(),
            )),
        };
        if self.locks {
            lock_heard(&session, tx);
        }
        if self.unread {
            let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
            let stage = dw_appdb::fault::Stage::Before;
            dw_appdb::fault::arm(&path, "settings.read_sent:", stage);
        }
        let heard = match self.locks {
            true => std::time::Duration::from_millis(300),
            false => std::time::Duration::ZERO,
        };
        Box::pin(async move {
            tokio::time::sleep(heard).await;
            answer
        })
    }
}

/// dash-spv hears that the network locks `tx`.
pub(super) fn lock_heard(session: &NetworkSession, tx: &Transaction) {
    use dash_spv::EventHandler;
    let lock = dashcore::InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..Default::default()
    };
    (session.hub).on_sync_event(&dash_spv::SyncEvent::InstantLockReceived {
        instant_lock: lock,
        validated: true,
    });
}

/// Whether the app has `txid` stored as sent, and as abandoned.
pub(super) fn marks(session: &NetworkSession, id: WalletId, txid: Txid) -> (bool, bool) {
    let appdb = &session.live().unwrap().appdb;
    let sent = crate::tx_actions::load_sent(appdb, id)
        .0
        .contains_key(&txid);
    let abandoned = crate::tx_actions::abandoned_txids(appdb, id).unwrap();
    (sent, abandoned.contains(&txid))
}

/// A wallet with three coins of one Dash.
pub(super) struct Wallet {
    _dir: tempfile::TempDir,
    pub(super) engine: Engine,
    session: RefCell<Option<Arc<NetworkSession>>>,
    pub(super) id: WalletId,
    pub(super) coins: [OutPoint; 3],
    pub(super) funded: Transaction,
    pub(super) tip: Cell<u32>,
    pub(super) mined: RefCell<Vec<(u32, Transaction)>>,
}

impl Wallet {
    pub(super) fn new() -> Self {
        let (dir, engine, session, id) = engine_wallet();
        let to = [(); 3].map(|()| fresh_address(&engine, &session, id));
        let funded = funding(7, &to, COIN);
        let wallet = Self {
            _dir: dir,
            engine,
            session: RefCell::new(Some(session)),
            id,
            coins: [0, 1, 2].map(|n| OutPoint::new(funded.txid(), n)),
            funded,
            tip: Cell::new(TIP),
            mined: RefCell::default(),
        };
        wallet.scan();
        // With its history read, as an open wallet has it.
        wallet.restart();
        wallet
    }

    pub(super) fn session(&self) -> Arc<NetworkSession> {
        Arc::clone(self.session.borrow().as_ref().unwrap())
    }

    /// The last block and those before it are final.
    fn chain_locked(&self) {
        let height = self.tip.get();
        let block = super::block_with(self.block(height)).block_hash();
        super::own_spend_disk_tests::chain_lock(
            &self.engine,
            &self.session(),
            self.id,
            height,
            block,
        );
        self.session().hub.settle_rereads();
    }

    pub(super) fn block(&self, height: u32) -> Vec<Transaction> {
        let mut first = foreign();
        first.lock_time = height;
        let mut txs = vec![first];
        if height == FUNDED_AT {
            txs.push(self.funded.clone());
        }
        let mined_in = self.mined.borrow();
        txs.extend((mined_in.iter().filter(|(at, _)| *at == height)).map(|(_, tx)| tx.clone()));
        txs
    }

    /// The scan goes on to the tip, with the headers up to there.
    pub(super) fn scan(&self) {
        let session = self.session();
        if let Ok(live) = session.live() {
            self.engine.block_on(async {
                live.replay.scan_starts(&live.manager).await;
                session.follow_forks(&live.manager).await;
            });
        }
        let chain: Vec<_> = (FUNDED_AT..=self.tip.get())
            .map(|height| (height, super::block_with(self.block(height)).block_hash()))
            .collect();
        header_chain(&session, &chain);
        super::scanned_block_tests::headers_up_to(&session, SyncState::Synced, self.tip.get());
        for height in (synced(&self.engine, &session, self.id) + 1).max(FUNDED_AT)..=self.tip.get()
        {
            mined(&self.engine, &session, self.id, height, self.block(height));
        }
        session.hub.settle_rereads();
    }

    /// Whether the store counts as up to date. It is a moment behind each block.
    pub(super) fn is_stored(&self) -> bool {
        let (session, id) = (self.session(), self.id);
        let is_stored = || {
            session.hub.settle_rereads();
            let live = session.live().unwrap();
            self.engine.block_on(async {
                live.replay.settled().await;
                let wm = live.manager.wallet_manager_arc();
                let wm = wm.read().await;
                let core = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
                live.replay.is_through(id, core).await.unwrap()
            })
        };
        (0..40).any(|_| {
            let is_stored = is_stored();
            if !is_stored {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            is_stored
        })
    }

    /// Goes on for the blocks it takes until the store counts as up to date, which is a few once
    /// some were replaced. Coins that are free wait for that.
    pub(super) fn until_stored(&self) {
        let (session, id) = (self.session(), self.id);
        for _ in 0..6 {
            if self.is_stored() || !session.hub.rescan_held(&id).is_empty() {
                session.hub.look_for_returned(id);
                super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
                return;
            }
            self.tip.set(self.tip.get() + 1);
            self.scan();
            super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
        }
        panic!("the store is not up to date");
    }

    pub(super) fn restart(&self) {
        let session = self.session.take().unwrap();
        *self.session.borrow_mut() = Some(reopen(&self.engine, session));
        self.scan();
    }

    pub(super) fn in_the_next_block(&self, tx: &Transaction) {
        self.tip.set(self.tip.get() + 1);
        self.mined.borrow_mut().push((self.tip.get(), tx.clone()));
    }

    /// The network replaces the last block with one that lacks what [`Self::in_the_next_block`]
    /// put in it.
    pub(super) fn replaces_the_last_block(&self) {
        self.mined.borrow_mut().pop().unwrap();
        let (session, fork) = (self.session(), self.tip.get() - 1);
        super::deliver(&self.engine, &session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(fork).unwrap();
            })
        });
        self.scan();
    }

    /// A payment of `amount` from `source`, ready to be handed to `net`.
    fn prepared(
        &self,
        net: &Arc<Net>,
        source: CoinSource,
        amount: u64,
        whole: bool,
        message: Option<&str>,
    ) -> (Arc<TxDraft>, Arc<PreparedTx>) {
        let session = self.session();
        let draft = session.new_tx_draft(self.id).unwrap();
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(net) as _);
        let recipient = Recipient {
            address: FOREIGN.into(),
            amount,
            subtract_fee_from_amount: whole,
            label: message.map(Into::into),
            message: message.map(Into::into),
        };
        draft.set_recipients(vec![recipient]).unwrap();
        draft.set_source(source).unwrap();
        let purpose = GrantPurpose::Spend {
            max_duffs: amount + COIN,
        };
        let grant = (session.vault())
            .authorize(purpose, Some(&self.id.0), Credential::None)
            .unwrap()
            .id;
        let prepared = self.engine.block_on(draft.prepare(grant)).unwrap();
        (draft, prepared)
    }

    /// Sends `amount` from `source`; what was handed over, with its marks then.
    pub(super) fn send(
        &self,
        source: CoinSource,
        amount: u64,
        whole: bool,
        ends: Handed,
        message: Option<&str>,
    ) -> (Result<String, EngineError>, Vec<Seen>) {
        let session = self.session();
        let net = Arc::new(Net {
            ends,
            locks: false,
            unread: false,
            session: Arc::downgrade(&session),
            wallet: self.id,
            seen: Mutex::default(),
        });
        let (draft, prepared) = self.prepared(&net, source, amount, whole, message);
        let mut sent = self.engine.block_on(draft.broadcast(Arc::clone(&prepared)));
        if ends == Handed::Maybe {
            // Without an answer the same payment can be handed over once more.
            sent = self.engine.block_on(draft.broadcast(prepared));
            assert_eq!(net.seen.lock().unwrap().len(), 2, "{sent:?}");
        }
        session.hub.settle_rereads();
        let seen = std::mem::take(&mut *net.seen.lock().unwrap());
        (sent.map(|o| o.txid), seen)
    }

    /// Sends a payment that the wallet hears of from the network, and abandons it.
    pub(super) fn abandoned(
        &self,
        source: CoinSource,
        amount: u64,
        whole: bool,
        message: Option<&str>,
    ) -> Transaction {
        let (sent, seen) = self.send(source, amount, whole, Handed::Over, message);
        sent.unwrap();
        let tx = seen[0].0.clone();
        let session = self.session();
        mempool(&self.engine, &session, self.id, &tx);
        wait_stored(&session, self.id, &[tx.txid()]);
        abandon(&self.engine, &session, self.id, tx.txid());
        self.scan();
        self.assert_abandoned(&tx, "abandoned");
        tx
    }

    /// The network locks `tx`: dash-spv hears it, and key-wallet of what it still knows.
    pub(super) fn hear_a_lock(&self, tx: &Transaction) {
        let session = self.session();
        lock_heard(&session, tx);
        instant_lock(&self.engine, &session, self.id, tx);
        self.lock_is_kept(&session);
    }

    /// Waits for what a lock started.
    fn lock_is_kept(&self, session: &NetworkSession) {
        let reruns = session.hub.take_lock_reruns();
        self.engine.block_on(async {
            for run in reruns {
                run.await.unwrap();
            }
        });
        session.hub.settle_rereads();
    }

    fn can_abandon(&self, tx: &Transaction) -> bool {
        let session = self.session();
        let extras = session.tx_detail_extras(self.id, tx.txid());
        self.engine.block_on(extras).unwrap().can_abandon
    }

    /// Another payment is sent again until it is dropped.
    fn resending(&self) -> tokio::sync::OwnedRwLockReadGuard<()> {
        let gate = self.session().abandon_gate(self.id);
        self.engine.block_on(gate.read_owned())
    }

    /// Hands the payment of `amount` from `source` over while another is being sent again.
    fn send_beside(&self, source: CoinSource, amount: u64, locks: bool) -> String {
        let session = self.session();
        let net = Arc::new(Net {
            ends: Handed::Over,
            locks,
            unread: false,
            session: Arc::downgrade(&session),
            wallet: self.id,
            seen: Mutex::default(),
        });
        let (draft, prepared) = self.prepared(&net, source, amount, true, None);
        let sent = self.engine.block_on(async {
            let limit = std::time::Duration::from_secs(20);
            tokio::time::timeout(limit, draft.broadcast(prepared)).await
        });
        let sent = sent.expect("the send ends while the other waits");
        sent.unwrap().txid
    }

    pub(super) fn row(&self, tx: &Transaction) -> Option<crate::history::TxStatusKind> {
        let rows = rows(&self.engine, &self.session(), self.id);
        rows.into_iter()
            .find(|r| r.0 == tx.txid().to_string())
            .map(|r| r.1)
    }

    fn uses(&self, tx: &Transaction, coin: OutPoint) -> bool {
        tx.input.iter().any(|i| i.previous_output == coin)
    }

    /// Waits up to `limit` until `coin`, which an abandon gave back, is held no more: its scan
    /// is over, and the client that still sent the payment has stopped. [`Self::scan`] does not
    /// wait for the client.
    fn given_back(&self, coin: OutPoint, limit: std::time::Duration, when: &str) {
        let session = self.session();
        let free =
            || (session.hub.history).read_wallet(&self.id, |h| !h.rescan_holds.contains_key(&coin));
        eventually_within(&format!("{when}: {coin} is given back"), limit, free);
    }

    /// The coins but those of `spent` are offered and counted, with `more` Dash.
    pub(super) fn assert_free_but(&self, spent: &[&Transaction], more: u64, when: &str) {
        let session = self.session();
        let is_free = |coin| !spent.iter().any(|tx| self.uses(tx, coin));
        for coin in self.coins.into_iter().filter(|c| is_free(*c)) {
            self.given_back(coin, std::time::Duration::from_secs(60), when);
        }
        session.hub.settle_rereads();
        let mut free = 0;
        for coin in self.coins {
            let is_free = is_free(coin);
            free += u64::from(is_free) * COIN;
            let offered = spendable(&self.engine, &session, self.id, coin);
            assert_eq!(offered, is_free, "{when}: {coin}");
        }
        assert_eq!(balances(&session, self.id).total, free + more, "{when}");
        let most = session.max_spendable(self.id, CoinSource::Any, FeeMode::PerKb(1_000));
        let most = self.engine.block_on(most).unwrap_or_default();
        let all = free + more;
        assert!(
            most <= all && most + 10_000 >= all,
            "{when}: {most} of {all}"
        );
    }

    pub(super) fn assert_abandoned(&self, tx: &Transaction, when: &str) {
        assert_eq!(self.row(tx), Some(Abandoned), "{when}");
        self.assert_free_but(&[], 0, when);
        let session = self.session();
        let extras = (self.engine)
            .block_on(session.tx_detail_extras(self.id, tx.txid()))
            .unwrap();
        assert!(!extras.checking_spent_coins, "{when}: {extras:?}");
    }

    pub(super) fn assert_waits(&self, tx: &Transaction, when: &str) {
        assert_eq!(self.row(tx), Some(Unconfirmed), "{when}");
        self.assert_free_but(&[tx], 0, when);
        let session = self.session();
        let extras = (self.engine)
            .block_on(session.tx_detail_extras(self.id, tx.txid()))
            .unwrap();
        assert!(
            extras.can_abandon && !extras.abandoned,
            "{when}: {extras:?}"
        );
    }

    fn own_change(&self, tx: &Transaction) -> u64 {
        let own = own_scripts(&self.engine, &self.session(), self.id);
        (tx.output
            .iter()
            .filter(|o| own.contains(&o.script_pubkey))
            .map(|o| o.value))
        .sum()
    }
}

/// The payments the tests send: of two coins, or with change, picked by the app.
pub(super) fn payments(wallet: &Wallet) -> [(CoinSource, u64, bool); 2] {
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    [(two, 2 * COIN, true), (CoinSource::Any, COIN / 2, false)]
}

/// The payment `n` of [`payments`] sent again waits and holds its Dash until a block has it.
fn sent_again_waits(n: usize) {
    for restarted in [false, true] {
        for (closed, locked) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("{n}, restarted {restarted}, closed {closed}, locked {locked}");
            let wallet = Wallet::new();
            let (source, amount, whole) = payments(&wallet)[n].clone();
            let first = wallet.abandoned(source.clone(), amount, whole, None);
            // With change it is the same payment only after a restart.
            if restarted || !whole {
                wallet.restart();
            }
            let (sent, seen) = wallet.send(source, amount, whole, Handed::Over, None);
            assert_eq!(
                sent.unwrap(),
                first.txid().to_string(),
                "{case}: the same payment"
            );
            assert_eq!(
                (seen[0].1, seen[0].2),
                (true, false),
                "{case}: before it is handed over"
            );
            wallet.assert_waits(&first, &format!("{case}: sent again"));
            let session = wallet.session();
            relay(&wallet.engine, &session, wallet.id, &first);
            wallet.assert_waits(&first, &format!("{case}: a peer has it"));
            drop(session);
            for start in ["a start", "another start"] {
                wallet.restart();
                wallet.assert_waits(&first, &format!("{case}: {start}"));
            }
            if locked {
                let session = wallet.session();
                wallet.hear_a_lock(&first);
                session.hub.settle_rereads();
                drop(session);
                assert_eq!(wallet.row(&first), Some(Unconfirmed), "{case}: locked");
                let change = wallet.own_change(&first);
                wallet.assert_free_but(&[&first], change, &format!("{case}: locked"));
            }
            wallet.in_the_next_block(&first);
            match closed {
                true => wallet.restart(),
                false => wallet.scan(),
            }
            let change = wallet.own_change(&first);
            assert_eq!(change > 0, !whole, "{case}");
            // The app hears of the block of a payment without change from the store.
            eventually("its block is heard of", || {
                wallet.row(&first) != Some(Unconfirmed)
            });
            for when in ["in a block", "a start later"] {
                let row = wallet.row(&first);
                assert!(
                    matches!(row, Some(Confirming | Confirmed)),
                    "{case}: {when}: {row:?}"
                );
                wallet.assert_free_but(&[&first], change, &format!("{case}: {when}"));
                wallet.restart();
            }
        }
    }
}

#[test]
fn a_payment_sent_again_after_an_abandon_waits_and_holds_its_dash() {
    sent_again_waits(0);
}

#[test]
fn a_payment_with_change_sent_again_after_an_abandon_and_a_restart_waits_and_holds_its_dash() {
    sent_again_waits(1);
}

/// Abandoned once more, its Dash is nowhere counted or offered before the next start, and is
/// back then.
#[test]
fn a_payment_sent_again_can_be_abandoned_once_more() {
    let all = [false, true];
    // With change it is the same payment only after a restart.
    let ways = [(0, false), (0, true), (1, true)];
    for (n, restarted) in ways {
        for later in all {
            let case = format!("{n}, restarted {restarted}, after a start {later}");
            let wallet = Wallet::new();
            let (source, amount, whole) = payments(&wallet)[n].clone();
            let first = wallet.abandoned(source.clone(), amount, whole, None);
            if restarted {
                wallet.restart();
            }
            for round in ["once", "twice"] {
                let (sent, _) = wallet.send(source.clone(), amount, whole, Handed::Over, None);
                assert_eq!(sent.unwrap(), first.txid().to_string(), "{case}: {round}");
                wallet.assert_waits(&first, &format!("{case}: {round}"));
                if later {
                    wallet.restart();
                }
                let session = wallet.session();
                abandon(&wallet.engine, &session, wallet.id, first.txid());
                wallet.scan();
                assert_eq!(wallet.row(&first), Some(Abandoned), "{case}: {round}");
                if !later {
                    wallet.assert_free_but(&[&first], 0, &format!("{case}: abandoned {round}"));
                    let extras = session.tx_detail_extras(wallet.id, first.txid());
                    let extras = wallet.engine.block_on(extras).unwrap();
                    assert!(extras.checking_spent_coins, "{case}: {round}: {extras:?}");
                }
                drop(session);
                for start in ["a start", "another start"] {
                    wallet.restart();
                    wallet.assert_abandoned(&first, &format!("{case}: {round}, {start}"));
                }
            }
        }
    }
}

/// With an InstantSend lock it can't be abandoned: its Dash stays spent.
#[test]
fn a_locked_payment_sent_again_can_not_be_abandoned() {
    // With change it is the same payment only after a restart.
    for (n, restarted) in [(0, false), (0, true), (1, true)] {
        for later in [false, true] {
            let case = format!("{n}, restarted {restarted}, after a start {later}");
            let wallet = Wallet::new();
            let (source, amount, whole) = payments(&wallet)[n].clone();
            let first = wallet.abandoned(source.clone(), amount, whole, None);
            if restarted {
                wallet.restart();
            }
            let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
            assert_eq!(sent.unwrap(), first.txid().to_string(), "{case}");
            if later {
                wallet.restart();
            }
            wallet.hear_a_lock(&first);
            let change = wallet.own_change(&first);
            for when in ["locked", "a start later"] {
                let (session, id, txid) = (wallet.session(), wallet.id, first.txid());
                session.hub.settle_rereads();
                let extras = wallet
                    .engine
                    .block_on(session.tx_detail_extras(id, txid))
                    .unwrap();
                assert!(!extras.can_abandon, "{case}: {when}: {extras:?}");
                let s = Arc::clone(&session);
                let refused = wallet.engine.block_on(session.on_runtime(async move {
                    let manager = s.manager()?;
                    s.abandon_inner(&manager, id, txid).await
                }));
                assert!(refused.is_err(), "{case}: {when}: {refused:?}");
                drop(session);
                wallet.assert_free_but(&[&first], change, &format!("{case}: {when}"));
                wallet.restart();
            }
        }
    }
}

#[test]
fn a_payment_that_never_left_again_stays_abandoned_and_one_with_no_answer_waits() {
    for ends in [Handed::Not, Handed::Maybe] {
        for n in [0, 1] {
            for restarted in [false, true] {
                let case = format!("{ends:?}, {n}, restarted {restarted}");
                let wallet = Wallet::new();
                let (source, amount, whole) = payments(&wallet)[n].clone();
                let first = wallet.abandoned(source.clone(), amount, whole, None);
                if restarted || !whole {
                    wallet.restart();
                }
                let (sent, seen) = wallet.send(source, amount, whole, ends, None);
                assert!(sent.is_err(), "{case}");
                assert_eq!(seen[0].0.txid(), first.txid(), "{case}");
                for when in ["failed", "a start", "another start"] {
                    let when = format!("{case}: {when}");
                    match ends {
                        Handed::Maybe => wallet.assert_waits(&first, &when),
                        _ => {
                            assert_eq!(
                                marks(&wallet.session(), wallet.id, first.txid()),
                                (true, true),
                                "{when}"
                            );
                            wallet.assert_abandoned(&first, &when);
                        }
                    }
                    wallet.restart();
                }
            }
        }
    }
}

/// A payment that can't be stored as sent does not leave, and stays abandoned.
#[test]
fn a_payment_not_stored_as_sent_again_stays_abandoned() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let path = wallet.session().data_dir().join(dw_appdb::APP_DB_FILE);
    dw_appdb::fault::arm(
        &path,
        crate::send::SENT_MARK_FAULT,
        dw_appdb::fault::Stage::Before,
    );
    let (sent, seen) = wallet.send(source.clone(), amount, whole, Handed::Over, None);
    dw_appdb::fault::disarm(&path);
    assert!(sent.is_err() && seen.is_empty(), "{sent:?}");
    for when in ["not stored", "a start", "another start"] {
        assert_eq!(wallet.row(&first), Some(Abandoned), "{when}");
        assert_eq!(
            balances(&wallet.session(), wallet.id).total,
            3 * COIN,
            "{when}"
        );
        wallet.restart();
    }
    wallet.assert_abandoned(&first, "free after a start");
    let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
    assert_eq!(sent.unwrap(), first.txid().to_string());
    wallet.assert_waits(&first, "sent again");
}

/// One whose abandon's copy does not read, so that Activity does not list it, waits as well.
#[test]
fn a_payment_sent_again_waits_where_its_copy_does_not_read() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let key = format!("abandoned:{}", first.txid());
    let session = wallet.session();
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    (appdb.set_setting(&wallet.id.to_string(), &key, Some("not a transaction"))).unwrap();
    drop((session, appdb));
    wallet.restart();
    assert_eq!(wallet.row(&first), None);
    wallet.assert_free_but(&[], 0, "not listed");
    let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
    assert_eq!(sent.unwrap(), first.txid().to_string());
    for when in ["sent again", "a start", "another start"] {
        wallet.assert_waits(&first, when);
        wallet.restart();
    }
}

/// The app's database does not read just after the hand-over: a lock heard later is kept.
#[test]
fn a_lock_is_kept_where_nothing_reads_after_the_hand_over() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let session = wallet.session();
    let net = Arc::new(Net {
        ends: Handed::Over,
        locks: false,
        unread: true,
        session: Arc::downgrade(&session),
        wallet: wallet.id,
        seen: Mutex::default(),
    });
    let (draft, prepared) = wallet.prepared(&net, source, amount, whole, None);
    let sent = wallet.engine.block_on(draft.broadcast(prepared)).unwrap();
    dw_appdb::fault::disarm(&session.data_dir().join(dw_appdb::APP_DB_FILE));
    drop((draft, session));
    assert_eq!(sent.txid, first.txid().to_string());
    wallet.assert_waits(&first, "sent again");
    wallet.hear_a_lock(&first);
    for when in ["locked", "a start", "another start"] {
        assert!(!wallet.can_abandon(&first), "{when}");
        wallet.assert_free_but(&[&first], 0, when);
        wallet.restart();
    }
}

/// One that never left, and whose abandon can't be stored again, is held as one that is sent,
/// and can be abandoned after a start.
#[test]
fn a_payment_whose_abandon_can_not_be_put_back_waits() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let path = wallet.session().data_dir().join(dw_appdb::APP_DB_FILE);
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_abandon BEFORE INSERT ON settings_kv \
         WHEN NEW.key LIKE 'abandoned:%' BEGIN SELECT RAISE(ABORT, 'not stored'); END;",
    )
    .unwrap();
    let (sent, _) = wallet.send(source, amount, whole, Handed::Not, None);
    assert!(
        matches!(
            sent,
            Err(EngineError::Send(
                crate::send::SendFailure::HeldUntilRestart
            ))
        ),
        "{sent:?}"
    );
    db.execute_batch("DROP TRIGGER no_abandon;").unwrap();
    for when in ["not sent", "a start", "another start"] {
        wallet.assert_waits(&first, when);
        wallet.restart();
    }
    abandon(&wallet.engine, &wallet.session(), wallet.id, first.txid());
    wallet.scan();
    wallet.assert_abandoned(&first, "abandoned once more");
}

/// Where that was stored after all, it is abandoned and its Dash is back after the next start.
#[test]
fn a_payment_whose_abandon_was_put_back_after_all_is_free_after_a_start() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let session = wallet.session();
    let (appdb, scope) = (
        Arc::clone(&session.live().unwrap().appdb),
        wallet.id.to_string(),
    );
    let before = appdb.settings_with_prefix_lossy(&scope, "").unwrap();
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_abandon BEFORE INSERT ON settings_kv \
         WHEN NEW.key LIKE 'abandoned:%' BEGIN SELECT RAISE(ABORT, 'not stored'); END;",
    )
    .unwrap();
    let (sent, _) = wallet.send(source, amount, whole, Handed::Not, None);
    assert!(sent.is_err());
    db.execute_batch("DROP TRIGGER no_abandon;").unwrap();
    wallet.assert_waits(&first, "not sent");
    let txid = first.txid().to_string();
    let its = before.iter().filter(|(key, _)| key.ends_with(&txid));
    let writes: Vec<_> = its.map(|(k, v)| (k.as_str(), v.as_deref())).collect();
    appdb.set_settings_durable(&scope, &writes).unwrap();
    drop((session, appdb));
    for when in ["a start", "another start"] {
        wallet.restart();
        wallet.assert_abandoned(&first, when);
    }
}

/// One that can't be stored as sent, nor as it was before, is held until the next start.
#[test]
fn a_payment_that_nothing_can_be_stored_of_is_held() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let path = wallet.session().data_dir().join(dw_appdb::APP_DB_FILE);
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_mark BEFORE INSERT ON settings_kv \
         WHEN NEW.key LIKE 'sent:%' BEGIN SELECT RAISE(ABORT, 'not stored'); END;",
    )
    .unwrap();
    let (sent, seen) = wallet.send(source, amount, whole, Handed::Over, None);
    db.execute_batch("DROP TRIGGER no_mark;").unwrap();
    assert!(sent.is_err() && seen.is_empty(), "{sent:?}");
    wallet.assert_free_but(&[&first], 0, "not stored");
    for when in ["a start", "another start"] {
        wallet.restart();
        wallet.assert_abandoned(&first, when);
    }
}

/// Abandoned once more, its Dash is back as soon as the wallet is closed and opened.
#[test]
fn a_payment_abandoned_once_more_is_free_once_the_wallet_is_opened_again() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
    assert_eq!(sent.unwrap(), first.txid().to_string());
    let session = wallet.session();
    abandon(&wallet.engine, &session, wallet.id, first.txid());
    wallet.scan();
    wallet.assert_free_but(&[&first], 0, "abandoned once more");
    (wallet.engine.block_on(session.unload_wallet(wallet.id))).unwrap();
    (wallet.engine.block_on(session.load_wallet(wallet.id))).unwrap();
    wallet.scan();
    wallet.assert_abandoned(&first, "opened again");
}

/// Abandoned after a try without an answer, and tried again: a write that failed and was stored
/// all the same does not leave it abandoned once it goes on.
#[test]
fn a_repeat_after_a_write_that_only_seemed_to_fail_waits() {
    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let first = wallet.abandoned(source.clone(), amount, whole, None);
    let session = wallet.session();
    let net = Arc::new(Net {
        ends: Handed::Maybe,
        locks: false,
        unread: false,
        session: Arc::downgrade(&session),
        wallet: wallet.id,
        seen: Mutex::default(),
    });
    let (draft, prepared) = wallet.prepared(&net, source, amount, whole, None);
    let send = || {
        wallet
            .engine
            .block_on(draft.broadcast(Arc::clone(&prepared)))
    };
    assert!(send().is_err());
    wallet.assert_waits(&first, "no answer");
    abandon(&wallet.engine, &session, wallet.id, first.txid());
    wallet.scan();
    assert_eq!(wallet.row(&first), Some(Abandoned));
    let path = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::After;
    dw_appdb::fault::arm(&path, crate::send::SENT_MARK_FAULT, stage);
    let failed = send();
    dw_appdb::fault::disarm(&path);
    assert!(matches!(failed, Err(EngineError::Storage(_))), "{failed:?}");
    assert_eq!(marks(&session, wallet.id, first.txid()), (true, false));
    wallet.assert_free_but(&[&first], 0, "not known how it is stored");
    let _ = send();
    wallet.assert_waits(&first, "tried again");
    drop((draft, prepared, session));
    for when in ["a start", "another start"] {
        wallet.restart();
        wallet.assert_waits(&first, when);
    }
}

/// Another abandoned payment of one of its coins stays abandoned.
#[test]
fn only_the_payment_sent_again_waits() {
    let wallet = Wallet::new();
    let one = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.abandoned(one.clone(), COIN, true, Some("first"));
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    let other = wallet.abandoned(two, 2 * COIN, true, Some("other"));
    let (sent, _) = wallet.send(one, COIN, true, Handed::Over, Some("again"));
    assert_eq!(sent.unwrap(), first.txid().to_string());
    for when in ["sent again", "a start", "another start"] {
        wallet.assert_waits(&first, when);
        assert_eq!(wallet.row(&other), Some(Abandoned), "{when}");
        let session = wallet.session();
        let detail = |tx: &Transaction| {
            let detail = wallet
                .engine
                .block_on(session.tx_detail(wallet.id, tx.txid().to_string()));
            detail.unwrap().message
        };
        let own = detail(&first);
        assert!(
            own.as_deref().is_some_and(|m| m.contains("again")),
            "{when}: {own:?}"
        );
        assert_eq!(detail(&other).as_deref(), Some("other"), "{when}");
        wallet.restart();
    }
}

/// The client that still sent an abandoned payment stops only after the scan: its Dash waits
/// until then, and is free without another scan.
#[test]
fn a_client_that_stops_after_the_scan_frees_the_dash() {
    let wallet = Wallet::new();
    let session = wallet.session();
    start_offline_spv(&wallet.engine, &session);
    let source = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let (sent, seen) = wallet.send(source, COIN, true, Handed::Over, None);
    sent.unwrap();
    let tx = seen[0].0.clone();
    mempool(&wallet.engine, &session, wallet.id, &tx);
    wait_stored(&session, wallet.id, &[tx.txid()]);
    let manager = session.manager().unwrap();
    let first = manager.spv().run_session();
    abandon(&wallet.engine, &session, wallet.id, tx.txid());
    eventually("the client has restarted", || {
        manager.spv().run_session() > first
            && session.spv_state().unwrap() == crate::SpvState::Running
    });
    session.hub.begin_rebroadcast_holds();
    session
        .hub
        .hold_rebroadcast_coins(wallet.id, &wallet.coins[..1]);
    wallet.scan();
    wallet.assert_free_but(&[&tx], 0, "the client still runs");
    session.hub.end_rebroadcast_holds();
    wallet.assert_abandoned(&tx, "the client has stopped");
}

/// What an ordinary abandon gives back beside it is free at once, whichever comes first.
#[test]
fn an_ordinary_abandon_beside_it_frees_its_dash_at_once() {
    for ordinary_first in [true, false] {
        let case = format!("ordinary first {ordinary_first}");
        let wallet = Wallet::new();
        let one = |n: usize| CoinSource::Outpoints(vec![wallet.coins[n]]);
        let first = wallet.abandoned(one(0), COIN, true, None);
        let (sent, _) = wallet.send(one(0), COIN, true, Handed::Over, None);
        assert_eq!(sent.unwrap(), first.txid().to_string(), "{case}");
        let (sent, seen) = wallet.send(one(2), COIN, true, Handed::Over, None);
        sent.unwrap();
        let ordinary = seen[0].0.clone();
        let session = wallet.session();
        mempool(&wallet.engine, &session, wallet.id, &ordinary);
        wait_stored(&session, wallet.id, &[ordinary.txid()]);
        wallet.assert_free_but(&[&first, &ordinary], 0, &format!("{case}: both wait"));
        let mut both = [&ordinary, &first];
        if !ordinary_first {
            both.reverse();
        }
        for (n, tx) in both.into_iter().enumerate() {
            abandon(&wallet.engine, &session, wallet.id, tx.txid());
            wallet.scan();
            assert_eq!(wallet.row(tx), Some(Abandoned), "{case}: {n}");
            let waits = n == 0 && !ordinary_first;
            let spent = [&first, &ordinary];
            let spent = if waits { &spent[..] } else { &spent[..1] };
            wallet.assert_free_but(spent, 0, &format!("{case}: abandoned {n}"));
        }
        drop(session);
        wallet.restart();
        wallet.assert_free_but(&[], 0, &format!("{case}: a start"));
    }
}

/// While another payment is sent again and the network has not answered yet, it is sent and
/// waits as well, and can be abandoned: at once, after the answer, or after a start.
#[test]
fn a_payment_sent_again_beside_a_resend_waits_at_once() {
    for abandoned in ["at once", "after the answer", "after a start"] {
        let wallet = Wallet::new();
        let (source, amount, whole) = payments(&wallet)[0].clone();
        let first = wallet.abandoned(source.clone(), amount, whole, None);
        let resend = wallet.resending();
        let txid = wallet.send_beside(source, amount, false);
        assert_eq!(txid, first.txid().to_string(), "{abandoned}");
        assert_eq!(wallet.row(&first), Some(Unconfirmed), "{abandoned}");
        let session = wallet.session();
        for (n, coin) in wallet.coins.into_iter().enumerate() {
            let offered = spendable(&wallet.engine, &session, wallet.id, coin);
            assert_eq!(offered, n == 2, "{abandoned}: {coin}");
        }
        assert_eq!(balances(&session, wallet.id).total, COIN, "{abandoned}");
        if abandoned == "at once" {
            let (s, id, txid) = (Arc::clone(&session), wallet.id, first.txid());
            let abandon = session.on_runtime(async move {
                let manager = s.manager()?;
                s.abandon_inner(&manager, id, txid).await
            });
            let answered = async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                drop(resend);
            };
            let (gone, ()) = (wallet.engine).block_on(async { tokio::join!(abandon, answered) });
            assert!(gone.unwrap().contains(&txid));
        } else {
            drop(resend);
            wallet.assert_waits(&first, "the other is answered");
        }
        drop(session);
        if abandoned == "after a start" {
            wallet.restart();
            wallet.assert_waits(&first, "a start later");
        }
        if abandoned != "at once" {
            abandon(&wallet.engine, &wallet.session(), wallet.id, first.txid());
        }
        wallet.scan();
        assert_eq!(wallet.row(&first), Some(Abandoned), "{abandoned}");
        if abandoned != "after a start" {
            wallet.assert_free_but(&[&first], 0, &format!("abandoned {abandoned}"));
        }
        wallet.restart();
        wallet.assert_abandoned(&first, &format!("abandoned {abandoned}, a start after it"));
    }
}

/// A lock heard before the hand-over returns is kept, also beside another payment that is
/// being sent again.
#[test]
fn a_lock_heard_while_a_payment_is_sent_again_is_kept() {
    for beside in [false, true] {
        let wallet = Wallet::new();
        let (source, amount, whole) = payments(&wallet)[0].clone();
        let first = wallet.abandoned(source.clone(), amount, whole, None);
        let resend = beside.then(|| wallet.resending());
        let txid = wallet.send_beside(source, amount, true);
        assert_eq!(txid, first.txid().to_string(), "beside {beside}");
        drop(resend);
        wallet.lock_is_kept(&wallet.session());
        for when in ["locked", "a start", "another start"] {
            let when = format!("beside {beside}: {when}");
            assert_eq!(wallet.row(&first), Some(Unconfirmed), "{when}");
            assert!(!wallet.can_abandon(&first), "{when}");
            wallet.assert_free_but(&[&first], 0, &when);
            wallet.restart();
        }
    }
}

#[test]
fn a_payment_sent_again_after_remove_unconfirmed_waits() {
    for n in [0, 1] {
        let wallet = Wallet::new();
        let (source, amount, whole) = payments(&wallet)[n].clone();
        let (sent, seen) = wallet.send(source.clone(), amount, whole, Handed::Over, None);
        sent.unwrap();
        let first = seen[0].0.clone();
        let session = wallet.session();
        mempool(&wallet.engine, &session, wallet.id, &first);
        wait_stored(&session, wallet.id, &[first.txid()]);
        start_offline_spv(&wallet.engine, &session);
        let removed = wallet
            .engine
            .block_on(session.drop_unconfirmed(Some(wallet.id)));
        assert_eq!(removed.unwrap(), 1, "{n}");
        drop(session);
        wallet.restart();
        wallet.assert_abandoned(&first, "removed");
        let (sent, _) = wallet.send(source, amount, whole, Handed::Over, None);
        assert_eq!(sent.unwrap(), first.txid().to_string(), "{n}");
        for when in ["sent again", "a start", "another start"] {
            wallet.assert_waits(&first, &format!("{n}: {when}"));
            wallet.restart();
        }
    }
}

/// `maybe_paid` of a payment that is sent again: true, also after a start, unless it was not
/// handed over.
#[test]
fn a_payment_sent_again_may_have_been_sent() {
    use super::spend_unconfirmed_tests::{keep_payments_move, payments_moves};
    for ends in [Handed::Over, Handed::Maybe, Handed::Not] {
        let wallet = Wallet::new();
        let to = fresh_address(&wallet.engine, &wallet.session(), wallet.id);
        keep_payments_move(&wallet.session(), wallet.id, &to, COIN / 2);
        let read = |when: &str, waits: Option<&Transaction>| {
            let session = wallet.session();
            session.hub.settle_rereads();
            let made = payments_moves(&wallet.engine, &session, wallet.id);
            assert_eq!(made.len(), 1, "{ends:?}: {when}");
            assert_eq!(made[0].maybe_paid, waits.is_some(), "{ends:?}: {when}");
            for coin in wallet.coins {
                let free = !waits.is_some_and(|tx| wallet.uses(tx, coin));
                let offered = spendable(&wallet.engine, &session, wallet.id, coin);
                assert_eq!(offered, free, "{ends:?}: {when}: {coin}");
            }
        };
        read("nothing sent", None);
        let first = wallet.abandoned(CoinSource::Any, COIN / 2, false, None);
        read("abandoned", None);
        wallet.restart();
        read("abandoned, after a start", None);
        let (_, seen) = wallet.send(CoinSource::Any, COIN / 2, false, ends, None);
        assert_eq!(seen[0].0.txid(), first.txid(), "{ends:?}: the same payment");
        let waits = (ends != Handed::Not).then_some(&first);
        read("sent again", waits);
        wallet.restart();
        read("sent again, after a start", waits);
    }
}
