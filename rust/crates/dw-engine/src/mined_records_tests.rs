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

use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, chain_lock, coins, eventually, foreign, fresh_address, funding,
    spendable_for, start_offline_spv, wait_stored,
};
use super::{balances, block_with, engine_wallet, mined, relay, reopen, rows, signed_by_wallet};
use crate::history::TxStatusKind;
use crate::mined_records::put_back;
use crate::session::NetworkSession;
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
        persister.flush(self.id.0).unwrap();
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
        assert!(fx.holds_the_change());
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

    fn put_back(&self) -> usize {
        let live = self.session.live().unwrap();
        put_back(
            &live.persister,
            &live.appdb,
            self.session.data_dir(),
            self.id,
        )
        .unwrap()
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
                assert_eq!(tokio::join!(one, two), (Resumed::Ran, Resumed::Ran));
                return Ok(());
            }
            for point in points {
                let ran = s
                    .resume_asset_lock_once(Arc::clone(&wallet), point, Duration::ZERO)
                    .await?;
                assert!(ran.is_some());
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

/// So does the opening of a wallet the start left closed.
#[test]
fn opening_a_wallet_puts_its_locks_back_into_their_block() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    fx.save_headers();
    fx.engine.block_on(fx.session.unload_wallet(fx.id)).unwrap();
    fx.engine.block_on(fx.session.load_wallet(fx.id)).unwrap();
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
/// block is not on the saved chain stay as they are.
#[test]
fn a_lock_no_longer_in_its_block_is_not_put_back() {
    let fx = Fx::new([0, 1]).lose_their_blocks();
    let other = [0, 1].map(|i| (HEIGHTS[i], BlockHash::from_byte_array([0xee; 32]), 1));
    crate::chain_gaps::tests::write_headers_of(fx.session.data_dir(), &other);
    assert_eq!(fx.put_back(), 0, "another block is there");
    fx.save_headers();
    for prefix in [crate::fork_marks::FORK_MARK_PREFIX, "abandoned:"] {
        fx.mark_each(prefix, [Some(""); 2]);
        assert_eq!(fx.put_back(), 0, "{prefix}");
        fx.mark_each(prefix, [None; 2]);
    }
    assert_eq!(fx.put_back(), 2);
    assert_eq!(fx.put_back(), 0, "nothing is left to do");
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
    // The two blocks differ, so each lock's mark names its own.
    let own = fx.blocks.map(|b| b.1.to_string());
    fx.mark_each(mark, [Some(&own[0]), Some(&own[1])]);
    let fx = fx.reopen();
    assert!(!fx.pays(change), "marked");
    fx.resume(false);
    assert_eq!(fx.known(), [false; 2]);
    assert!(!fx.pays(change), "resumed");

    fx.mark_each(mark, [Some(&own[1]), Some(&own[0])]);
    fx.resume(false);
    assert_eq!(fx.known(), [true; 2]);
}

/// Nor one above the chain a fork left while its mark was not read.
#[test]
fn a_resumed_lock_above_the_chain_of_a_fork_stays_out() {
    let fx = Fx::new([0, 1]);
    fx.engine.block_on(async {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wm = fx.session.manager().unwrap().wallet_manager_arc();
        wm.write().await.truncate_above(HEIGHTS[0]).unwrap();
    });
    let live = fx.session.live().unwrap();
    let marks = || crate::fork_marks::load(&live.appdb, fx.id).unwrap();
    let second = fx.locks[1].txid();
    eventually("the fork's mark is stored", || {
        marks().contains_key(&second)
    });
    // As if the marks were read right before the fork.
    fx.mark_each(crate::fork_marks::FORK_MARK_PREFIX, [None; 2]);
    fx.resume(false);
    assert_eq!(fx.known(), [true, false]);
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
    let [first, second] = HEIGHTS;
    for (height, tx) in [
        (FUNDED_AT, &fx.paid),
        (first, &fx.locks[0]),
        (second, &fx.locks[1]),
    ] {
        block(&fx.engine, &fx.session, id, height, tx);
    }
    mined(&fx.engine, &fx.session, id, TIP, vec![foreign()]);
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
    assert_eq!(fx.put_back(), 1);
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
