//! Asset locks in a block that a start sends again (`mined_records.rs`): they
//! keep their block, and those stored without it by an earlier version get it
//! back.

use std::sync::Arc;
use std::time::Duration;

use dashcore::blockdata::transaction::special_transaction::TransactionPayload;
use dashcore::blockdata::transaction::special_transaction::asset_lock::AssetLockPayload;
use dashcore::{Address, BlockHash, OutPoint, ScriptBuf, Transaction, TxIn, TxOut};
use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
use platform_wallet::AssetLockStatus;
use platform_wallet::changeset::PlatformWalletPersistence;

use super::own_spend_balance_tests::stored_unspent;
use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, chain_lock, coins, eventually, foreign, fresh_address, funding,
    header_chain, spendable_for, start_offline_spv, wait_stored,
};
use super::{balances, block_with, engine_wallet, mined, relay, reopen, rows, signed_by_wallet};
use crate::history::TxStatusKind;
use crate::mined_records::put_back;
use crate::platform::lease::mode_b::ResumedOnce;
use crate::session::NetworkSession;
use crate::tx_actions::{ActivityRefusal, TxActionRefusal};
use crate::{Engine, WalletId};

const LOCKED: u64 = COIN / 4;
const FEE: u64 = 1_000;

/// An address the wallet's Shield transfers pay their credit to.
fn credit_address(engine: &Engine, session: &NetworkSession, id: WalletId) -> Address {
    let manager = session.manager().unwrap();
    let wm = manager.wallet_manager_arc();
    let wm = engine.block_on(wm.read());
    let accounts = &wm.get_wallet_info(&id.0).unwrap().core_wallet.accounts;
    let account = accounts.asset_lock_shielded_address_topup.as_ref().unwrap();
    account.managed_account_type().all_addresses()[0].clone()
}

/// A Shield transfer of [`LOCKED`] to `credit` from the coin `spends` of
/// `holds`; output 1 is its change.
fn lock(spends: OutPoint, holds: u64, credit: &Address, change: &Address) -> Transaction {
    let output = |value, script_pubkey| TxOut {
        value,
        script_pubkey,
    };
    Transaction {
        version: 3,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: spends,
            ..Default::default()
        }],
        output: vec![
            output(LOCKED, ScriptBuf::new_op_return(&[])),
            output(holds - LOCKED - FEE, change.script_pubkey()),
        ],
        special_transaction_payload: Some(TransactionPayload::AssetLockPayloadType(
            AssetLockPayload {
                version: 1,
                credit_outputs: vec![output(LOCKED, credit.script_pubkey())],
            },
        )),
    }
}

/// The block at `height` holds `tx`, in a scan that is not there yet.
fn block(engine: &Engine, session: &NetworkSession, id: WalletId, height: u32, tx: &Transaction) {
    let tx = tx.clone();
    super::deliver(engine, session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            let block = block_with(vec![tx]);
            let wallets = std::collections::BTreeSet::from([id.0]);
            wm.process_block_for_wallets(&block, block.block_hash(), height, &wallets)
                .await;
        })
    });
}

/// A restored wallet after its first start: two Shield transfers in blocks,
/// the second one's coin the change of the first. No ChainLock came since the
/// scan, so the wallet tracks both as sent and without a proof.
struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    paid: Transaction,
    locks: [Transaction; 2],
    blocks: [(u32, BlockHash, u32); 2],
}

/// The heights of the two locks.
const HEIGHTS: [u32; 2] = [FUNDED_AT + 1, FUNDED_AT + 2];

impl Fx {
    /// `order`: that in which the scan brings the locks' blocks.
    fn new(order: [usize; 2]) -> Self {
        Self::with(order, false)
    }

    /// `pays`: the second is a payment to someone else instead.
    fn with(order: [usize; 2], pays: bool) -> Self {
        let (_dir, engine, session, id) = engine_wallet();
        let [to, first, second] = [(); 3].map(|()| fresh_address(&engine, &session, id));
        let credit = credit_address(&engine, &session, id);
        let paid = funding(9, std::slice::from_ref(&to), COIN);
        let signed = |owner: &Address, tx| signed_by_wallet(&engine, &session, id, owner, tx);
        let one = signed(
            &to,
            lock(OutPoint::new(paid.txid(), 0), COIN, &credit, &first),
        );
        let change = OutPoint::new(one.txid(), 1);
        let mut two = lock(change, one.output[1].value, &credit, &second);
        if pays {
            two.version = 2;
            two.special_transaction_payload = None;
            two.output[0].script_pubkey = foreign().output[0].script_pubkey.clone();
        }
        let two = signed(&first, two);
        let locks = [one, two];
        block(&engine, &session, id, FUNDED_AT, &paid);
        for i in order {
            block(&engine, &session, id, HEIGHTS[i], &locks[i]);
        }
        mined(&engine, &session, id, TIP, vec![foreign()]);
        wait_stored(&session, id, &[locks[0].txid(), locks[1].txid()]);
        let session = reopen(&engine, session);
        let mut fx = Self {
            _dir,
            engine,
            session,
            id,
            paid,
            locks,
            blocks: [(0, BlockHash::all_zeros(), 0); 2],
        };
        fx.blocks = fx.stored().map(|b| b.expect("in a block"));
        assert_eq!(fx.blocks.map(|b| b.0), HEIGHTS);
        fx.assert_in_their_blocks("before");
        fx.assert_tracked(AssetLockStatus::Broadcast);
        fx
    }

    /// The block each lock is stored in: its height, hash and time.
    fn stored(&self) -> [Option<(u32, BlockHash, u32)>; 2] {
        let persister = Arc::clone(&self.session.live().unwrap().persister);
        [0, 1].map(|i| {
            let record = persister.get_core_tx_record(self.id.0, &self.locks[i].txid());
            let context = record.unwrap().expect("stored").context;
            (context.block_info()).map(|b| (b.height(), b.block_hash(), b.timestamp()))
        })
    }

    fn kinds(&self) -> [TxStatusKind; 2] {
        let rows = rows(&self.engine, &self.session, self.id);
        [0, 1].map(|i| {
            let txid = self.locks[i].txid().to_string();
            rows.iter().find(|r| r.0 == txid).expect("listed").1
        })
    }

    /// Both are in the block they were in, and the change of the
    /// second is all the wallet has and can pay.
    fn assert_in_their_blocks(&self, when: &str) {
        assert_eq!(self.stored(), self.blocks.map(Some), "{when}");
        let kinds = self.kinds();
        assert!(
            !kinds.contains(&TxStatusKind::Unconfirmed),
            "{when}: {kinds:?}"
        );
        let left = COIN - 2 * (LOCKED + FEE);
        let balance = balances(&self.session, self.id);
        assert_eq!(
            (balance.confirmed, balance.unconfirmed, balance.total),
            (left, 0, left),
            "{when}"
        );
        let change = OutPoint::new(self.locks[1].txid(), 1);
        let held = coins(&self.engine, &self.session, self.id);
        assert_eq!(held, [(change, left)], "{when}");
        assert!(self.pays(change), "{when}");
    }

    fn pays(&self, coin: OutPoint) -> bool {
        spendable_for(&self.engine, &self.session, self.id, coin, LOCKED)
    }

    /// Both locks reach dash-spv again, as a resume sends them.
    fn send_again(&self) {
        for tx in &self.locks {
            relay(&self.engine, &self.session, self.id, tx);
        }
    }

    /// What an earlier version left: both sent again as unknown ones.
    fn lose_their_blocks(self) -> Self {
        self.send_again();
        let fx = self.reopen();
        assert_eq!(fx.stored(), [None; 2]);
        assert_eq!(fx.kinds(), [TxStatusKind::Unconfirmed; 2]);
        assert!(!fx.pays(OutPoint::new(fx.locks[1].txid(), 1)));
        fx
    }

    /// What it left where the scan brought the second first and a later start
    /// sent the first again alone: its change is stored unspent.
    fn with_the_change_back(pays: bool) -> Self {
        let fx = Self::with([1, 0], pays).lose_their_blocks();
        relay(&fx.engine, &fx.session, fx.id, &fx.locks[0]);
        let fx = fx.reopen();
        let change = OutPoint::new(fx.locks[0].txid(), 1);
        assert!(stored_unspent(&fx.session, fx.id, change));
        // The load keeps what an unfinished asset lock spends.
        assert_eq!(fx.holds_the_change(), pays);
        fx
    }

    /// Whether key-wallet holds the change of the first, which the second
    /// spends.
    fn holds_the_change(&self) -> bool {
        let change = OutPoint::new(self.locks[0].txid(), 1);
        let held = coins(&self.engine, &self.session, self.id);
        held.iter().any(|(coin, _)| *coin == change)
    }

    fn reopen(mut self) -> Self {
        self.session = reopen(&self.engine, self.session);
        self
    }

    /// Saves the header of the block of each lock.
    fn save_headers(&self) {
        crate::chain_gaps::tests::write_headers_of(self.session.data_dir(), &self.blocks);
    }

    /// The scan brings every block again.
    fn scan_again(&self) {
        let [first, second] = HEIGHTS;
        for (height, tx) in [
            (FUNDED_AT, &self.paid),
            (first, &self.locks[0]),
            (second, &self.locks[1]),
        ] {
            block(&self.engine, &self.session, self.id, height, tx);
        }
        mined(&self.engine, &self.session, self.id, TIP, vec![foreign()]);
    }

    fn put_back(&self) -> Result<usize, crate::EngineError> {
        let live = self.session.live().unwrap();
        put_back(
            &live.persister,
            &live.appdb,
            self.session.data_dir(),
            self.id,
        )
    }

    /// Sets the wallet's mark `prefix` of each lock, or removes it.
    fn mark_each(&self, prefix: &str, values: [Option<&str>; 2]) {
        for (tx, value) in self.locks.iter().zip(values) {
            let key = format!("{prefix}{}", tx.txid());
            (self.session.live().unwrap().appdb)
                .set_settings_durable(&self.id.to_string(), &[(key.as_str(), value)])
                .unwrap();
        }
    }

    /// Whether key-wallet knows each of the locks.
    fn known(&self) -> [bool; 2] {
        let manager = self.session.manager().unwrap();
        let wm = manager.wallet_manager_arc();
        let wm = self.engine.block_on(wm.read());
        let accounts = &wm.get_wallet_info(&self.id.0).unwrap().core_wallet.accounts;
        [0, 1].map(|i| {
            let txid = self.locks[i].txid();
            (accounts.all_accounts().into_iter()).any(|a| a.has_transaction(&txid))
        })
    }

    /// The wallet tracks its locks at `status`, without a proof only if sent.
    fn assert_tracked(&self, status: AssetLockStatus) {
        let manager = self.session.manager().unwrap();
        let locks = (self.locks.iter()).filter(|tx| tx.special_transaction_payload.is_some());
        let points: Vec<_> = locks.map(|tx| OutPoint::new(tx.txid(), 0)).collect();
        eventually("the locks are tracked", || {
            let wm = manager.wallet_manager_arc();
            let wm = self.engine.block_on(wm.read());
            let tracked = &wm.get_wallet_info(&self.id.0).unwrap().tracked_asset_locks;
            points.iter().all(|p| {
                (tracked.get(p)).is_some_and(|l| {
                    l.status == status
                        && l.proof.is_none() == (status == AssetLockStatus::Broadcast)
                })
            })
        });
    }

    /// What a resume of each lock does first.
    fn recall(&self) {
        let txids = self.locks.each_ref().map(|tx| tx.txid());
        let (s, id) = (Arc::clone(&self.session), self.id);
        let recalled = self.session.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            for txid in txids {
                s.recall(&wallet, txid).await?;
            }
            Ok(())
        });
        self.engine.block_on(recalled).unwrap();
    }

    /// A fork takes the blocks above `above`, and an event tells the hub.
    fn fork(&self, above: u32) {
        super::deliver(&self.engine, &self.session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(above).unwrap();
            })
        });
    }

    /// Waits until the marks of the locks at `which` are stored.
    fn wait_marked(&self, which: &[usize]) {
        let live = self.session.live().unwrap();
        eventually("the fork's marks are stored", || {
            let marks = crate::fork_marks::load(&live.appdb, self.id).unwrap();
            (which.iter()).all(|i| marks.contains_key(&self.locks[*i].txid()))
        });
    }

    /// A fork replaces the blocks above `above`, and the new chain, without the
    /// locks, reaches `tip`; no event tells the hub.
    fn fork_unnoticed(&self, above: u32, tip: u32) {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let id = self.id;
        let manager = self.session.manager().unwrap();
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            wm.truncate_above(above).unwrap();
            if tip > above {
                let block = block_with(vec![foreign()]);
                let wallets = std::collections::BTreeSet::from([id.0]);
                wm.process_block_for_wallets(&block, block.block_hash(), tip, &wallets)
                    .await;
                wm.update_wallet_synced_height(&id.0, tip);
            }
        });
    }

    /// Resumes both tracked locks in the way the start does, or in that of a
    /// registration.
    fn resume(&self, start: bool) {
        use crate::platform::lease::mode_b::SessionTracked;
        use crate::platform::lease::resume::{Resumed, Resumer};
        let points = self.locks.each_ref().map(|tx| OutPoint::new(tx.txid(), 0));
        let (s, id) = (Arc::clone(&self.session), self.id);
        let resumed = self.session.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            let tracked = SessionTracked {
                session: Arc::downgrade(&s),
            };
            if start {
                let [one, two] = points.map(|point| tracked.resume(id, point.txid));
                let (one, two) = tokio::join!(one, two);
                for ran in [one, two] {
                    assert!(
                        matches!(ran, Resumed::Ran | Resumed::PlatformSilent),
                        "{ran:?}"
                    );
                }
                return Ok(());
            }
            for point in points {
                let ran = s
                    .resume_asset_lock_once(Arc::clone(&wallet), point, Duration::ZERO)
                    .await?;
                assert!(matches!(ran, ResumedOnce::Ran(_)), "{ran:?}");
            }
            Ok(())
        });
        self.engine.block_on(resumed).unwrap();
    }
}

fn a_resumed_lock_keeps_its_block(start: bool) {
    let mut fx = Fx::new([0, 1]);
    fx.resume(start);
    fx.send_again();
    fx.assert_in_their_blocks("sent again");
    for n in 1..=2 {
        fx = fx.reopen();
        fx.assert_in_their_blocks(&format!("restart {n}"));
    }
}

#[test]
fn a_lock_in_a_block_that_the_start_resumes_keeps_it() {
    a_resumed_lock_keeps_its_block(true);
}

#[test]
fn a_lock_in_a_block_that_a_registration_resumes_keeps_it() {
    a_resumed_lock_keeps_its_block(false);
}

/// A start puts the locks an earlier version stored without their block back
/// into it, once the header of that block is saved.
#[test]
fn a_start_puts_locks_stored_without_their_block_back_into_it() {
    let fx = Fx::new([0, 1]).lose_their_blocks().reopen();
    assert_eq!(
        fx.kinds(),
        [TxStatusKind::Unconfirmed; 2],
        "no saved header"
    );
    fx.save_headers();
    let fx = fx.reopen();
    fx.assert_in_their_blocks("put back");
    fx.reopen().assert_in_their_blocks("a restart later");
}

/// The block `tx` is stored in: its height, hash and time.
fn stored_block(
    session: &NetworkSession,
    id: WalletId,
    tx: &Transaction,
) -> Option<(u32, BlockHash, u32)> {
    let persister = Arc::clone(&session.live().unwrap().persister);
    let record = persister.get_core_tx_record(id.0, &tx.txid());
    let context = record.unwrap().expect("stored").context;
    (context.block_info()).map(|b| (b.height(), b.block_hash(), b.timestamp()))
}

type Whole = (
    tempfile::TempDir,
    Engine,
    Arc<NetworkSession>,
    WalletId,
    Transaction,
    (u32, BlockHash, u32),
);

/// A Shield transfer of the whole balance, without change, which an earlier version
/// stored without its block; that block's header is saved.
fn whole_lock() -> Whole {
    let (dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let credit = credit_address(&engine, &session, id);
    let paid = funding(9, std::slice::from_ref(&to), COIN);
    let mut whole = lock(OutPoint::new(paid.txid(), 0), COIN, &credit, &to);
    whole.output.truncate(1);
    whole.output[0].value = COIN - FEE;
    let Some(TransactionPayload::AssetLockPayloadType(payload)) =
        &mut whole.special_transaction_payload
    else {
        unreachable!("an asset lock");
    };
    payload.credit_outputs[0].value = COIN - FEE;
    let whole = signed_by_wallet(&engine, &session, id, &to, whole);
    let [height, _] = HEIGHTS;
    block(&engine, &session, id, FUNDED_AT, &paid);
    block(&engine, &session, id, height, &whole);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[whole.txid()]);
    let session = reopen(&engine, session);
    let there = stored_block(&session, id, &whole).expect("in a block");
    relay(&engine, &session, id, &whole);
    let session = reopen(&engine, session);
    assert_eq!(
        stored_block(&session, id, &whole),
        None,
        "what an earlier version left"
    );
    crate::chain_gaps::tests::write_headers_of(session.data_dir(), &[there]);
    (dir, engine, session, id, whole, there)
}

/// One of the whole balance, without change, too: it shows in its block at every start,
/// and is known before a resume, so that nothing sends it again.
#[test]
fn a_start_puts_a_lock_without_change_back_into_its_block() {
    let (_dir, engine, mut session, id, whole, there) = whole_lock();
    for start in 1..=2 {
        session = reopen(&engine, session);
        assert_eq!(
            stored_block(&session, id, &whole),
            Some(there),
            "start {start}"
        );
        let rows = rows(&engine, &session, id);
        let kind = rows.iter().find(|r| r.0 == whole.txid().to_string());
        assert_ne!(kind.expect("listed").1, TxStatusKind::Unconfirmed);
        let extras = engine.block_on(session.tx_detail_extras(id, whole.txid()));
        assert!(!extras.unwrap().can_resend, "start {start}");
        assert_eq!(balances(&session, id).total, 0, "start {start}");
        let (s, txid) = (Arc::clone(&session), whole.txid());
        let known = engine.block_on(session.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            s.recall(&wallet, txid).await?;
            let wm = wallet.wallet_manager().read().await;
            let accounts = &wm.get_wallet_info(&id.0).unwrap().core_wallet.accounts;
            Ok((accounts.all_accounts().into_iter()).any(|a| a.has_transaction(&txid)))
        }));
        assert!(known.unwrap(), "start {start}");
    }
}

/// Out of its block after a start it stays listed, unconfirmed and with its coin out,
/// until a block has it.
#[test]
fn a_lock_without_change_out_of_its_block_stays_listed() {
    let (_dir, engine, session, id, whole, there) = whole_lock();
    let session = reopen(&engine, session);
    let kind = |session: &Arc<NetworkSession>| {
        let rows = rows(&engine, session, id);
        let row = rows.iter().find(|r| r.0 == whole.txid().to_string());
        row.map(|r| r.1)
    };
    assert_ne!(kind(&session).expect("listed"), TxStatusKind::Unconfirmed);
    let manager = session.manager().unwrap();
    engine.block_on(async {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wm = manager.wallet_manager_arc();
        wm.write().await.truncate_above(there.0 - 1).unwrap();
    });
    drop(manager);
    engine.block_on(session.reread_balances(id));
    eventually("out of its block", || {
        kind(&session) == Some(TxStatusKind::Unconfirmed)
    });
    assert_eq!(balances(&session, id).total, 0, "its coin is out");
    let block = block_with(vec![foreign(), whole.clone()]).block_hash();
    header_chain(&session, &[(there.0, block)]);
    mined(
        &engine,
        &session,
        id,
        there.0,
        vec![foreign(), whole.clone()],
    );
    eventually("in the next block", || {
        kind(&session).is_some_and(|k| k != TxStatusKind::Unconfirmed)
    });
    assert_eq!(balances(&session, id).total, 0, "mined again");
}

/// So does the opening of a wallet the start left closed.
#[test]
fn opening_a_wallet_puts_its_locks_back_into_their_block() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    fx.engine.block_on(fx.session.unload_wallet(fx.id)).unwrap();
    fx.engine.block_on(fx.session.load_wallet(fx.id)).unwrap();
    assert_eq!(fx.stored(), fx.blocks.map(Some));
    // Closed with no block stored that it was scanned to, it is scanned again
    // before it sends (`crate::off_chain`).
    assert!(fx.session.rescan_running());
    fx.scan_again();
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![foreign()]);
    eventually("it is scanned again", || !fx.session.rescan_running());
    fx.assert_in_their_blocks("opened again");
}

/// The scan brought the second lock first, and only the first one lost its
/// block: its change, which the second spent, is not the wallet's again.
#[test]
fn a_coin_spent_in_a_block_is_not_back_with_the_lock_that_paid_it() {
    let fx = Fx::new([1, 0]);
    relay(&fx.engine, &fx.session, fx.id, &fx.locks[0]);
    let fx = fx.reopen();
    assert_eq!(
        fx.kinds(),
        [TxStatusKind::Unconfirmed, TxStatusKind::Confirming]
    );
    fx.save_headers();
    let fx = fx.reopen();
    fx.assert_in_their_blocks("put back");
    fx.reopen().assert_in_their_blocks("a restart later");
}

/// A lock a fork took out of its block, one that is abandoned, and one whose
/// block is not on the saved chain, or on a damaged one, stay as they are. A
/// mark that names another block, left from an earlier fork, is no obstacle.
#[test]
fn a_lock_no_longer_in_its_block_is_not_put_back() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    let back = || fx.put_back().unwrap();
    let other = [0, 1].map(|i| (HEIGHTS[i], BlockHash::from_byte_array([0xee; 32]), 1));
    crate::chain_gaps::tests::write_headers_of(fx.session.data_dir(), &other);
    assert_eq!(back(), 0, "another block is there");
    fx.save_headers();
    crate::chain_gaps::tests::damage_header(fx.session.data_dir(), HEIGHTS[0]);
    assert_eq!(back(), 0, "the time of a header is damaged");
    fx.save_headers();
    let mark = crate::fork_marks::FORK_MARK_PREFIX;
    for prefix in [mark, "abandoned:"] {
        fx.mark_each(prefix, [Some(""); 2]);
        assert_eq!(back(), 0, "{prefix}");
        fx.mark_each(prefix, [None; 2]);
    }
    // The two blocks differ, so each lock's mark names that of the other.
    let own = fx.blocks.map(|b| b.1.to_string());
    fx.mark_each(mark, [Some(&own[1]), Some(&own[0])]);
    assert_eq!(back(), 2);
    assert_eq!(back(), 0, "nothing is left to do");
}

/// While the store is busy the repairs wait in it, so the wallet must not load
/// yet.
#[test]
fn a_repair_a_busy_store_keeps_is_an_error() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    let db = fx.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let other = rusqlite::Connection::open(db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(fx.put_back().is_err());
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        fx.put_back().unwrap(),
        2,
        "a refused write left nothing behind"
    );
    fx.reopen().assert_in_their_blocks("put back");
}

/// One whose block is not known otherwise is back in it when a rescan passes
/// that block.
#[test]
fn a_rescan_puts_locks_back_into_their_block() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    for (height, tx) in HEIGHTS.into_iter().zip(&fx.locks) {
        block(&fx.engine, &fx.session, fx.id, height, tx);
    }
    let fx = fx.reopen();
    fx.assert_in_their_blocks("scanned again");
}

/// A resume does not take a lock a fork took out of its block for one in a
/// block, which would count and offer its change. A mark that names another
/// block, left from an earlier fork, does not stand in the way.
#[test]
fn a_resumed_lock_a_fork_took_out_of_its_block_stays_out() {
    let fx = Fx::new([0, 1]);
    let change = OutPoint::new(fx.locks[1].txid(), 1);
    let mark = crate::fork_marks::FORK_MARK_PREFIX;
    let own = fx.blocks.map(|b| b.1.to_string());
    fx.mark_each(mark, [Some(&own[0]), Some(&own[1])]);
    let fx = fx.reopen();
    assert!(!fx.pays(change), "marked");
    fx.resume(false);
    assert_eq!(fx.known(), [false; 2]);
    assert!(!fx.pays(change), "resumed");

    fx.mark_each(mark, [Some(&own[1]), Some(&own[0])]);
    let fx = fx.reopen();
    fx.resume(false);
    assert_eq!(fx.known(), [true; 2]);
}

/// One whose block the saved chain holds again, after a fork that did not last,
/// is in it.
#[test]
fn a_resumed_lock_back_on_the_chain_is_recalled() {
    let fx = Fx::new([0, 1]);
    let own = fx.blocks.map(|b| b.1.to_string());
    let mark = crate::fork_marks::FORK_MARK_PREFIX;
    fx.mark_each(mark, [Some(&own[0]), Some(&own[1])]);
    let fx = fx.reopen();
    header_chain(&fx.session, &fx.blocks.map(|b| (b.0, b.1)));
    fx.recall();
    assert_eq!(fx.known(), [true; 2]);
}

/// The history still shows a lock in its old block after a fork that took the
/// block, where key-wallet had no record of it: its mark, and once that is not
/// there the saved chain, keep it out.
#[test]
fn a_lock_first_resumed_after_a_fork_stays_out() {
    let mark = crate::fork_marks::FORK_MARK_PREFIX;
    let other = HEIGHTS.map(|h| (h, BlockHash::from_byte_array([0xee; 32])));
    let fx = Fx::new([0, 1]);
    fx.fork(FUNDED_AT);
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![foreign()]);
    fx.wait_marked(&[0, 1]);
    fx.recall();
    assert_eq!(fx.known(), [false; 2], "marked");
    fx.mark_each(mark, [None; 2]);
    header_chain(&fx.session, &other);
    fx.recall();
    assert_eq!(fx.known(), [false; 2], "another block is there");

    let fx = Fx::new([0, 1]);
    fx.fork_unnoticed(FUNDED_AT, TIP + 1);
    header_chain(&fx.session, &other);
    fx.recall();
    assert_eq!(fx.known(), [false; 2], "a fork nothing told of");
}

/// Nor one above the chain a fork left.
#[test]
fn a_resumed_lock_above_the_chain_of_a_fork_stays_out() {
    let fx = Fx::new([0, 1]);
    fx.fork_unnoticed(HEIGHTS[0], HEIGHTS[0]);
    fx.recall();
    assert_eq!(fx.known(), [true, false]);

    let fx = Fx::new([0, 1]);
    fx.fork(HEIGHTS[0]);
    fx.wait_marked(&[1]);
    // As if the marks were read right before the fork.
    fx.mark_each(crate::fork_marks::FORK_MARK_PREFIX, [None; 2]);
    fx.recall();
    assert_eq!(fx.known(), [true, false], "told of");
}

/// A fork nothing told of takes a recalled lock out of its block too, once the
/// new chain is as high as the old one, and a later resume does not take it for
/// one in a block again, though neither the fork's mark nor the header at its
/// height is there yet.
#[test]
fn a_recalled_lock_leaves_its_block_with_a_fork_noticed_late() {
    let fx = Fx::new([0, 1]);
    fx.recall();
    assert_eq!(fx.known(), [true; 2]);
    fx.fork_unnoticed(FUNDED_AT, TIP + 1);
    fx.wait_marked(&[0, 1]);
    fx.mark_each(crate::fork_marks::FORK_MARK_PREFIX, [None; 2]);
    fx.recall();
    assert_eq!(fx.known(), [false; 2]);
    let in_a_block = fx.locks.each_ref().map(|tx| {
        let entry = fx.session.hub.history.get(&fx.id, &tx.txid());
        entry.is_some_and(|e| e.context.block_info().is_some())
    });
    assert_eq!(in_a_block, [false; 2]);
}

/// The app is synced, both locks are used up, and a rescan passes their blocks
/// again, so that the wallet tracks them anew.
fn rescanned(chain_locked: bool) -> Fx {
    let mut fx = Fx::new([0, 1]);
    if chain_locked {
        let hash = BlockHash::from_byte_array([0x5a; 32]);
        chain_lock(&fx.engine, &fx.session, fx.id, TIP, hash);
        fx = fx.reopen();
    }
    let (s, id) = (Arc::clone(&fx.session), fx.id);
    let rescan = fx.session.on_runtime(async move {
        let wallet = s.wallet(&id).await?;
        wallet.state_mut().await.tracked_asset_locks.clear();
        s.start_rescan(vec![id], FUNDED_AT - 1, |_| FUNDED_AT - 1)
            .await
    });
    fx.engine.block_on(rescan).unwrap();
    fx.scan_again();
    fx
}

/// A rescan before the wallet's first ChainLock leaves the locks as a restore
/// into a synced app does, and they keep their block at the next start too.
#[test]
fn a_lock_a_rescan_tracks_as_sent_keeps_its_block_at_the_next_start() {
    let fx = rescanned(false);
    fx.assert_tracked(AssetLockStatus::Broadcast);
    let fx = fx.reopen();
    fx.resume(true);
    fx.send_again();
    fx.assert_in_their_blocks("sent again");
    fx.reopen().assert_in_their_blocks("a restart later");
}

/// With a ChainLock above them a rescan tracks them with a proof, which no
/// start sends again.
#[test]
fn a_lock_a_rescan_finds_below_the_chainlock_is_not_sent_again() {
    let fx = rescanned(true);
    fx.assert_tracked(AssetLockStatus::RecoveredFromChain);
    let fx = fx.reopen();
    fx.assert_tracked(AssetLockStatus::RecoveredFromChain);
    fx.assert_in_their_blocks("a restart later");
}

/// A wallet closed meanwhile is left to the resume, which finds it gone.
#[test]
fn a_resume_of_a_closed_wallet_recalls_nothing() {
    let fx = Fx::new([0, 1]);
    let (s, id, txid) = (Arc::clone(&fx.session), fx.id, fx.locks[0].txid());
    let wallet = fx.session.on_runtime(async move { s.wallet(&id).await });
    let wallet = fx.engine.block_on(wallet).unwrap();
    fx.engine.block_on(fx.session.unload_wallet(id)).unwrap();
    let s = Arc::clone(&fx.session);
    let recalled = fx
        .session
        .on_runtime(async move { s.recall(&wallet, txid).await });
    fx.engine.block_on(recalled).unwrap();
}

/// Where the scan brought the second lock first, nothing tells its block. The
/// first one is back in its own, and its change, which the second spent, is not
/// counted meanwhile. A rescan brings the second back too.
#[test]
fn a_coin_spent_by_a_lock_still_without_its_block_is_not_counted() {
    let fx = Fx::with_the_change_back(false);
    fx.save_headers();
    let fx = fx.reopen();
    assert_eq!(fx.stored(), [Some(fx.blocks[0]), None]);
    let balance = balances(&fx.session, fx.id);
    assert_eq!((balance.confirmed, balance.total), (0, 0));
    assert!(!fx.holds_the_change());
    block(&fx.engine, &fx.session, fx.id, HEIGHTS[1], &fx.locks[1]);
    fx.reopen().assert_in_their_blocks("scanned again");
}

/// The change only an abandoned payment spent stays the wallet's.
#[test]
fn a_coin_an_abandoned_payment_spent_stays_unspent() {
    let fx = Fx::with_the_change_back(true);
    fx.save_headers();
    fx.mark_each("abandoned:", [None, Some("")]);
    assert_eq!(fx.put_back().unwrap(), 1);
    fx.mark_each("abandoned:", [None; 2]);
    assert!(fx.reopen().holds_the_change());
}

/// One that waits for its block and is abandoned after all gives that change
/// back.
#[test]
fn abandoning_the_payment_that_spent_the_change_gives_it_back() {
    let fx = Fx::with_the_change_back(true);
    fx.save_headers();
    let fx = fx.reopen();
    assert!(!fx.holds_the_change(), "spent");
    // SPV does not start on headers that are no chain.
    let headers = fx.session.data_dir().join(crate::session::SPV_DIR);
    std::fs::remove_dir_all(headers).unwrap();
    start_offline_spv(&fx.engine, &fx.session);
    let payment = fx.locks[1].txid();
    fx.engine
        .block_on(fx.session.abandon_transaction(fx.id, payment))
        .unwrap();
    fx.engine.block_on(fx.session.stop_spv()).unwrap();
    assert!(fx.reopen().holds_the_change(), "abandoned");
}

/// The network replaced both blocks while the wallet was closed, and the saved
/// headers still show the old ones: the opening puts the locks back into them, and
/// then takes them out as it does every other payment.
#[test]
fn a_lock_put_back_into_a_replaced_block_is_taken_out_again() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    let [first, second] = fx.blocks.map(|b| (b.0, b.1));
    header_chain(
        &fx.session,
        &[first, second, (TIP, BlockHash::from_byte_array([0x11; 32]))],
    );
    super::scanned_block_tests::headers(&fx.session, dash_spv::SyncState::Synced);
    fx.engine.block_on(fx.session.unload_wallet(fx.id)).unwrap();
    let other = [first.0, second.0, TIP].map(|h| (h, BlockHash::from_byte_array([0xee; 32])));
    header_chain(&fx.session, &other);
    fx.engine.block_on(fx.session.load_wallet(fx.id)).unwrap();
    assert_eq!(fx.stored(), fx.blocks.map(Some), "put back");
    fx.wait_marked(&[0, 1]);
    assert_eq!(fx.kinds(), [TxStatusKind::Unconfirmed; 2]);
    assert!(!fx.pays(OutPoint::new(fx.locks[1].txid(), 1)));
}

/// A store that does not write is no base to send from: the wallet does not
/// load. What it holds is as before, and the next load repairs it.
#[test]
fn a_repair_that_fails_for_good_is_an_error() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    fx.engine.block_on(fx.session.unload_wallet(fx.id)).unwrap();
    let db = fx.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let other = rusqlite::Connection::open(db).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE UPDATE ON core_transactions \
                  BEGIN SELECT RAISE(ABORT, 'refused'); END";
    other.execute_batch(refuse).unwrap();
    assert!(fx.engine.block_on(fx.session.load_wallet(fx.id)).is_err());
    assert_eq!(fx.stored(), [None; 2]);
    other.execute_batch("DROP TRIGGER refuse").unwrap();
    fx.engine.block_on(fx.session.load_wallet(fx.id)).unwrap();
    assert_eq!(fx.stored(), fx.blocks.map(Some));
}

/// Saved headers that do not read do not keep the wallet closed.
#[test]
fn saved_headers_that_do_not_read_leave_the_wallet_open() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    let headers = fx.session.data_dir().join("spv/block_headers");
    std::fs::create_dir_all(headers.parent().unwrap()).unwrap();
    std::fs::write(&headers, b"no folder").unwrap();
    let fx = fx.reopen();
    assert_eq!(fx.stored(), [None; 2]);
    assert_eq!(fx.kinds(), [TxStatusKind::Unconfirmed; 2]);
    std::fs::remove_file(&headers).unwrap();
    fx.save_headers();
    fx.reopen().assert_in_their_blocks("put back");
}

/// One record that does not read does not keep the other lock out of its block.
#[test]
fn a_record_that_does_not_read_is_left_out_of_the_repair() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    let db = fx.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let other = rusqlite::Connection::open(db).unwrap();
    let txid = fx.locks[0].txid();
    let blob = |value: &[u8]| {
        let set = "UPDATE core_transactions SET record_blob = ?1 WHERE txid = ?2";
        let row = rusqlite::params![value, AsRef::<[u8]>::as_ref(&txid)];
        assert_eq!(other.execute(set, row).unwrap(), 1);
    };
    let whole: Vec<u8> = other
        .query_row(
            "SELECT record_blob FROM core_transactions WHERE txid = ?1",
            [AsRef::<[u8]>::as_ref(&txid)],
            |r| r.get(0),
        )
        .unwrap();
    blob(b"damaged");
    assert_eq!(fx.put_back().unwrap(), 1);
    blob(&whole);
    assert_eq!(fx.stored(), [None, Some(fx.blocks[1])]);
    assert_eq!(fx.put_back().unwrap(), 1);
    assert_eq!(fx.stored(), fx.blocks.map(Some));
}

/// Where the coins blocks spent do not read, a lock and a payment with change go back into
/// their block all the same. One without change waits: whether another transaction spent
/// one of its coins is not known.
#[test]
fn records_are_put_back_where_the_spends_do_not_read() {
    use super::own_spend_balance_tests::{coins_not_mined_yet, store_spend};
    let change = |session: &NetworkSession, id: WalletId, sql: &str, damaged: bool| {
        let live = session.live().unwrap();
        let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
        let conn = rusqlite::Connection::open(db).unwrap();
        assert_eq!(conn.execute(sql, [&id.0[..]]).unwrap(), 1);
        let spends = live.persister.block_spent_outpoints(&id.0);
        assert_eq!(spends.is_err(), damaged);
    };
    let damage = "INSERT INTO core_block_spends \
                  (wallet_id, outpoint, height, block_hash, spender_txid) \
                  VALUES (?1, x'01', 1, x'02', x'03')";
    let mend = "DELETE FROM core_block_spends WHERE wallet_id = ?1 AND outpoint = x'01'";

    let fx = Fx::with([0, 1], true).lose_their_blocks();
    fx.save_headers();
    change(&fx.session, fx.id, damage, true);
    assert_eq!(fx.put_back().unwrap(), 2);
    assert_eq!(fx.stored(), fx.blocks.map(Some));

    let (_dir, engine, session, id, paid, p) = coins_not_mined_yet(2);
    let there = (TIP - 1, block_with(vec![p.clone()]).block_hash(), 1);
    crate::chain_gaps::tests::write_headers_of(session.data_dir(), &[there]);
    let coin = OutPoint::new(paid.txid(), 0);
    store_spend(&session, id, coin, (there.0, there.1), p.txid());
    change(&session, id, damage, true);
    let session = reopen(&engine, session);
    assert_eq!(
        stored_block(&session, id, &p),
        None,
        "the spends do not read"
    );
    change(&session, id, mend, false);
    let session = reopen(&engine, session);
    assert_eq!(stored_block(&session, id, &p), Some(there), "a later start");
}

/// A transfer to Shielded the app signed and was closed before it could send.
/// Offline after the next start, its coin is spent and the total lower by the
/// amount and its fee; Activity says why, and offers to send it again.
#[test]
fn a_lock_signed_and_never_sent_is_listed_and_holds_its_coin() {
    let (_dir, engine, session, id) = engine_wallet();
    let [to, change] = [(); 2].map(|()| fresh_address(&engine, &session, id));
    let credit = credit_address(&engine, &session, id);
    let paid = funding(9, std::slice::from_ref(&to), COIN);
    let coin = OutPoint::new(paid.txid(), 0);
    let unsent = lock(coin, COIN, &credit, &change);
    let unsent = signed_by_wallet(&engine, &session, id, &to, unsent);
    block(&engine, &session, id, FUNDED_AT, &paid);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    wait_stored(&session, id, &[paid.txid()]);
    let row = platform_wallet::TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        identity_recipient: None,
        minimum_recipient_credits: None,
        platform_address_recipients: None,
        out_point: OutPoint::new(unsent.txid(), 0),
        transaction: unsent.clone(),
        account_index: 0,
        funding_type: platform_wallet::AssetLockFundingType::AssetLockShieldedAddressTopUp,
        identity_index: 0,
        amount: LOCKED,
        status: AssetLockStatus::Built,
        proof: None,
    };
    let changes = platform_wallet::changeset::PlatformWalletChangeSet {
        asset_locks: Some(platform_wallet::changeset::AssetLockChangeSet {
            asset_locks: [(row.out_point, (&row).into())].into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    (session.live().unwrap().store)
        .store(id.0, changes)
        .unwrap();

    let session = reopen(&engine, session);
    let page = engine
        .block_on(session.history_page(
            id,
            crate::history::HistoryQuery {
                filter: Default::default(),
                sort: crate::history::HistorySort::NewestFirst,
                cursor: None,
                limit: 100,
            },
        ))
        .unwrap();
    let row = (page.records.iter())
        .find(|r| r.txid == unsent.txid().to_string())
        .expect("listed");
    assert_eq!(row.status.kind, TxStatusKind::Unconfirmed);
    assert_eq!(row.amount, -i64::try_from(LOCKED + FEE).unwrap());
    assert_eq!(row.purpose, Some(crate::history::TxPurpose::Shield));
    let left = COIN - LOCKED - FEE;
    assert_eq!(balances(&session, id).total, left);
    let change = OutPoint::new(unsent.txid(), 1);
    assert_eq!(coins(&engine, &session, id), [(change, left)]);

    let exits = engine.block_on(session.activity_exits(id, unsent.txid(), true, 1));
    let exits = exits.unwrap().unwrap();
    assert_eq!(
        exits.abandon,
        Some(ActivityRefusal::Tx(TxActionRefusal::PlatformFunding))
    );
    assert_eq!(exits.resend, None, "Resend is offered");
    let unfinished = engine.block_on(session.dashpay(id).unfinished_transfers());
    let listed: Vec<_> = (unfinished.unwrap().locks.into_iter())
        .map(|l| (l.txid, l.duffs))
        .collect();
    assert_eq!(listed, [(unsent.txid().to_string(), LOCKED)]);
}
