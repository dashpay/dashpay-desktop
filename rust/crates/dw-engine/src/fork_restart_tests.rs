//! #1219: a payment with change mined in a block a reorg then disconnects,
//! with the new chain not holding the payment. key-wallet drops the payment
//! and its change in memory, but the wallet store keeps the payment's record
//! in the replaced block and its change unspent. The engine's store marks
//! such records before it commits the truncation (`crate::fork_marks`), so
//! after a restart the payment loads out of a block and its change is
//! withheld, neither counted nor offered, until a block holds it again.

use std::collections::BTreeSet;
use std::sync::Arc;

use dashcore::{OutPoint, Transaction};

use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, change_of, eventually, foreign, fresh_address, funding, own_scripts,
    send, spendable_for, wait_stored,
};
use super::{balances, engine_wallet, mempool, mined, reopen, rows};
use crate::history::TxStatusKind;
use crate::send::CoinSource;
use crate::session::NetworkSession;
use crate::{Engine, WalletId};

struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    funded: Transaction,
    p: Transaction,
    change: OutPoint,
}

impl Fx {
    fn reopen(mut self) -> Self {
        self.session = reopen(&self.engine, self.session);
        self
    }

    fn offered(&self) -> bool {
        let half = self.change_value() / 2;
        spendable_for(&self.engine, &self.session, self.id, self.change, half)
    }

    fn total(&self) -> u64 {
        balances(&self.session, self.id).total
    }

    fn change_value(&self) -> u64 {
        self.p.output[self.change.vout as usize].value
    }

    fn status(&self) -> Option<TxStatusKind> {
        let txid = self.p.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter())
            .find(|r| r.0 == txid)
            .map(|r| r.1)
    }

    fn marked(&self) -> bool {
        let appdb = Arc::clone(&self.session.live().unwrap().appdb);
        crate::fork_marks::load(&appdb, self.id)
            .unwrap()
            .contains_key(&self.p.txid())
    }

    /// The block the history names for the payment.
    fn block(&self) -> Option<dashcore::BlockHash> {
        (self.session.hub.history).read_wallet(&self.id, |h| {
            (h.txs.get(&self.p.txid()))
                .and_then(|e| e.context.block_info())
                .map(|b| b.block_hash())
        })
    }

    /// The SPV header chain holds `block` at `TIP + 1`, and the balances
    /// are read again.
    fn header_at_payment(&self, block: dashcore::BlockHash) {
        super::own_spend_disk_tests::header_chain(&self.session, &[(TIP + 1, block)]);
        self.engine.block_on(self.session.reread_balances(self.id));
    }

    fn assert_change_counted(&self, state: &str) {
        assert_eq!(self.total(), self.change_value(), "{state}: counted");
        assert!(self.offered(), "{state}: offered");
        assert!(
            matches!(
                self.status(),
                Some(TxStatusKind::Confirming | TxStatusKind::Confirmed)
            ),
            "{state}: the payment lists in its block: {:?}",
            self.status()
        );
    }

    /// A fork truncated the chain to `height`, and the hub heard it.
    fn truncate(&self, height: u32) {
        super::deliver(&self.engine, &self.session, self.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(height).unwrap();
            })
        });
    }

    /// The blocks are scanned again, and none has the payment.
    fn scan_without_the_payment(&self) {
        let blocks = [
            (FUNDED_AT, self.funded.clone()),
            (TIP, foreign()),
            (TIP + 1, foreign()),
        ];
        for (height, tx) in blocks {
            mined(&self.engine, &self.session, self.id, height, vec![tx]);
        }
    }

    /// The change is not counted, not offered, and the payment lists out
    /// of a block.
    fn assert_change_withheld(&self, state: &str) {
        assert!(!self.offered(), "{state}: the change is offered");
        assert_eq!(self.total(), 0, "{state}: the change is counted");
        assert_eq!(
            self.status(),
            Some(TxStatusKind::Unconfirmed),
            "{state}: the payment lists out of a block"
        );
    }
}

/// The wallet's one coin A, funded at [`FUNDED_AT`]; a payment P from it
/// with change, mined at `TIP + 1` and stored; then a fork truncates the
/// chain to [`TIP`], and the new chain does not hold P.
fn forked_out() -> Fx {
    let (dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let funded = funding(9, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let p = send(&engine, &session, id, CoinSource::Any, COIN / 2, false);
    mempool(&engine, &session, id, &p);
    mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
    wait_stored(&session, id, &[p.txid()]);
    let change = change_of(&p, &own_scripts(&engine, &session, id));
    let fx = Fx {
        _dir: dir,
        engine,
        session,
        id,
        funded,
        p,
        change,
    };
    assert!(fx.offered(), "the mined payment's change is offered");
    assert_eq!(fx.total(), fx.change_value());
    fx
}

/// After the fork and a restart the change is neither counted nor offered,
/// and the payment lists out of a block; also after another restart.
#[test]
fn a_payments_change_a_fork_took_out_of_its_block_is_not_offered_after_a_restart() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    assert!(!fx.offered(), "in the session: the change is offered");
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
    fx.header_at_payment(dashcore::BlockHash::from_byte_array([0xee; 32]));
    fx.assert_change_withheld("the header chain holds another block there");
    let fx = fx.reopen();
    fx.assert_change_withheld("another restart");
}

/// A mark naming the block the active chain holds, as a batch folding the
/// fork with a block of the new chain that holds the payment writes: once
/// the header chain holds that block, the payment is back in it, its change
/// counts and is offered, and the mark goes.
#[test]
fn a_mark_whose_block_the_header_chain_holds_goes_and_the_change_counts() {
    let fx = forked_out();
    let block = fx.block().expect("the payment is mined");
    let key = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, fx.p.txid());
    let value = block.to_string();
    (fx.session.live().unwrap().appdb)
        .set_settings_durable(&fx.id.to_string(), &[(key.as_str(), Some(value.as_str()))])
        .unwrap();
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart, no header yet");
    fx.header_at_payment(block);
    fx.assert_change_counted("the header chain holds its block");
    eventually("the mark goes", || !fx.marked());
    let fx = fx.reopen();
    fx.assert_change_counted("a restart");
}

/// The balance is right at a start once the headers are synced, without another block.
#[test]
fn the_balance_is_right_once_the_headers_are_synced() {
    for waits in [true, false] {
        let fx = forked_out();
        let block = fx.block().expect("the payment is mined");
        let barriers = Arc::new((std::sync::Barrier::new(2), std::sync::Barrier::new(2)));
        if waits {
            let live = fx.session.live().unwrap();
            *live.store.hold_store.lock().unwrap() =
                Some((Box::new(|c| c.core.is_some()), Arc::clone(&barriers)));
            mined(&fx.engine, &fx.session, fx.id, TIP + 2, vec![foreign()]);
            barriers.0.wait();
        }
        fx.truncate(TIP);
        if !waits {
            eventually("the payment is marked", || fx.marked());
        }
        mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![fx.p.clone()]);
        assert_eq!(fx.block(), Some(block), "in a block");
        if waits {
            barriers.1.wait();
            eventually("the payment is marked", || fx.marked());
        } else {
            eventually("the mark goes", || !fx.marked());
        }
        let fx = fx.reopen();
        if waits {
            fx.assert_change_withheld("before the start of dash-spv");
        }
        super::own_spend_disk_tests::header_chain(&fx.session, &[(TIP + 1, block)]);
        super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
        fx.session.hub.settle_rereads();
        if waits {
            fx.assert_change_withheld("before");
        }
        super::scanned_block_tests::headers(&fx.session, dash_spv::SyncState::Synced);
        eventually("the change counts", || fx.total() == fx.change_value());
        eventually("the mark goes", || !fx.marked());
        // Sending waits until the wallet's scan has caught up.
        mined(&fx.engine, &fx.session, fx.id, TIP + 2, vec![foreign()]);
        fx.assert_change_counted("after");
    }
}

/// The marks do not read at a load: every record in a block above the
/// ChainLock is withheld until the header chain holds its block.
#[test]
fn marks_that_do_not_read_withhold_the_records_above_the_chainlock_until_their_headers() {
    let fx = forked_out().reopen();
    let block = fx.block().expect("the payment is mined");
    fx.assert_change_counted("a restart that reads the marks");
    (fx.session.hub.fail_forks_read).store(true, std::sync::atomic::Ordering::SeqCst);
    let (session, id) = (Arc::clone(&fx.session), fx.id);
    fx.engine
        .block_on(
            fx.session
                .on_runtime(async move { session.load_history_for(vec![id]).await }),
        )
        .unwrap();
    fx.assert_change_withheld("the marks do not read");
    fx.header_at_payment(block);
    fx.assert_change_counted("the header chain holds its block");
}

/// The payment mined again on the new chain, after a restart: its change
/// counts once and can be spent, and its mark goes; also after another
/// restart.
#[test]
fn a_payment_mined_again_on_the_new_chain_counts_its_change_once() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
    mined(
        &fx.engine,
        &fx.session,
        fx.id,
        TIP + 1,
        vec![foreign(), fx.p.clone()],
    );
    wait_stored(&fx.session, fx.id, &[fx.p.txid()]);
    eventually("the change counts", || fx.total() == fx.change_value());
    assert!(fx.offered(), "mined again: the change is offered");
    eventually("the mark goes", || !fx.marked());
    let fx = fx.reopen();
    assert_eq!(fx.total(), fx.change_value(), "a restart: counted once");
    assert!(fx.offered(), "a restart: the change is offered");
    assert!(
        matches!(
            fx.status(),
            Some(TxStatusKind::Confirming | TxStatusKind::Confirmed)
        ),
        "a restart: the payment lists in its new block: {:?}",
        fx.status()
    );
    let held: BTreeSet<OutPoint> =
        super::own_spend_disk_tests::coins(&fx.engine, &fx.session, fx.id)
            .into_iter()
            .map(|c| c.0)
            .collect();
    assert_eq!(held, BTreeSet::from([fx.change]), "the change is held once");
}

/// A crash once the marks are written but before the store commits the
/// truncation: the next start still withholds the change.
#[test]
fn a_crash_between_the_marks_and_the_truncations_store_still_withholds_the_change() {
    let fx = forked_out();
    let store = Arc::clone(&fx.session.live().unwrap().store);
    (store.forks.stop_after_marks).store(true, std::sync::atomic::Ordering::SeqCst);
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    eventually("the truncation's batch stopped after its marks", || {
        !(store.forks.stop_after_marks).load(std::sync::atomic::Ordering::SeqCst)
    });
    drop(store);
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart after the crash");
}

/// A record mined above a fork's height in a block the new chain holds is
/// not touched: a payment the scan stores after the fork counts its change.
#[test]
fn a_payment_mined_after_the_fork_is_not_withheld() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    mined(
        &fx.engine,
        &fx.session,
        fx.id,
        TIP + 1,
        vec![foreign(), fx.p.clone()],
    );
    wait_stored(&fx.session, fx.id, &[fx.p.txid()]);
    eventually("the mark goes", || !fx.marked());
    let fx = fx.reopen();
    assert_eq!(fx.total(), fx.change_value(), "a restart: counted");
    assert!(fx.offered(), "a restart: offered");
}

/// In the open session a payment out of its block is what a restart makes of it, one of
/// an earlier session too: Unconfirmed, its coin held, also through a scan, its change
/// left out, until a block has it.
#[test]
fn a_payment_out_of_its_block_stays_unconfirmed_in_the_open_session() {
    for earlier in [false, true] {
        let mut fx = forked_out();
        if earlier {
            fx = fx.reopen();
        }
        fx.truncate(TIP);
        let coin = fx.p.input[0].previous_output;
        let held = |state: &str| {
            fx.session.hub.settle_rereads();
            fx.assert_change_withheld(state);
            let offered = spendable_for(&fx.engine, &fx.session, fx.id, coin, COIN / 2);
            assert!(!offered, "{state}: its coin is offered");
        };
        held(&format!("earlier {earlier}"));
        mined(
            &fx.engine,
            &fx.session,
            fx.id,
            FUNDED_AT,
            vec![fx.funded.clone()],
        );
        held("its coin is scanned again");
        mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![foreign()]);
        held("a block without it");
        let again = vec![foreign(), fx.p.clone()];
        mined(&fx.engine, &fx.session, fx.id, TIP + 2, again);
        fx.session.hub.settle_rereads();
        fx.assert_change_counted("in a block again");
        let fx = fx.reopen();
        fx.assert_change_counted("a restart");
    }
}

/// A payment of an earlier session is out of its block in the open session once the
/// synced headers don't have that block and that is on disk.
#[test]
fn a_payment_in_a_block_the_headers_do_not_have_is_unconfirmed_in_the_open_session() {
    use super::scanned_block_tests::refuse_setting;
    let fx = forked_out().reopen();
    let compare = || {
        (fx.engine).block_on(fx.session.note_replaced_blocks());
        fx.session.hub.settle_rereads();
    };
    let coin = fx.p.input[0].previous_output;
    let coin_offered = || spendable_for(&fx.engine, &fx.session, fx.id, coin, COIN / 2);
    let mark = format!("{}{}", crate::fork_marks::FORK_MARK_PREFIX, fx.p.txid());
    fx.header_at_payment(dashcore::BlockHash::from_byte_array([7; 32]));
    refuse_setting(&fx.session, &mark, true);
    compare();
    fx.assert_change_counted("its mark is not stored");
    refuse_setting(&fx.session, &mark, false);
    compare();
    assert!(fx.marked());
    fx.assert_change_withheld("compared");
    assert!(!coin_offered());
    // A scan passes the block that paid the coin.
    mined(
        &fx.engine,
        &fx.session,
        fx.id,
        FUNDED_AT,
        vec![fx.funded.clone()],
    );
    fx.session.hub.settle_rereads();
    fx.assert_change_withheld("scanned again");
    assert!(!coin_offered());
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
}

/// However a payment out of its block ends, the wallet counts and offers what one
/// restored from its phrase does on the same blocks: nothing stays held.
#[test]
fn nothing_stays_held_once_a_payment_out_of_its_block_has_ended() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ends {
        InABlock,
        WholeInABlock,
        Abandoned,
        WholeAbandoned,
        Beaten,
        BeatenBesideACoin,
        WholeBeatenBesideACoin,
        /// With a restart before the other payment is in a block.
        WholeBeatenAfterAStart,
    }
    use Ends::*;
    for ends in [
        InABlock,
        WholeInABlock,
        Abandoned,
        WholeAbandoned,
        Beaten,
        BeatenBesideACoin,
        WholeBeatenBesideACoin,
        WholeBeatenAfterAStart,
    ] {
        // Without change.
        let whole = matches!(
            ends,
            WholeInABlock | WholeAbandoned | WholeBeatenBesideACoin | WholeBeatenAfterAStart
        );
        let (_dir, engine, session, id) = engine_wallet();
        let to = [0, 1].map(|_| fresh_address(&engine, &session, id));
        let funded = funding(9, &to, COIN);
        let coins = [0, 1].map(|n| OutPoint::new(funded.txid(), n));
        let deliver_all = |session: &Arc<NetworkSession>, blocks: &[(u32, Vec<Transaction>)]| {
            for (height, txs) in blocks {
                mined(&engine, session, id, *height, txs.clone());
            }
        };
        let mut chain = vec![(FUNDED_AT, vec![funded.clone()]), (TIP, vec![foreign()])];
        deliver_all(&session, &chain);
        wait_stored(&session, id, &[funded.txid()]);
        let session = reopen(&engine, session);
        let (spent, amount) = match ends {
            BeatenBesideACoin => (coins.to_vec(), COIN * 3 / 2),
            WholeBeatenBesideACoin | WholeBeatenAfterAStart => (coins.to_vec(), COIN * 2),
            _ if whole => (coins[..1].to_vec(), COIN),
            _ => (coins[..1].to_vec(), COIN / 2),
        };
        let source = CoinSource::Outpoints(spent);
        let p = send(&engine, &session, id, source, amount, whole);
        mempool(&engine, &session, id, &p);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        super::deliver(&engine, &session, id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(TIP).unwrap();
            })
        });
        session.hub.settle_rereads();
        let back = fresh_address(&engine, &session, id).script_pubkey();
        chain.push(match ends {
            InABlock | WholeInABlock => (TIP + 1, vec![foreign(), p.clone()]),
            Abandoned | WholeAbandoned => (TIP + 1, vec![foreign()]),
            Beaten | BeatenBesideACoin | WholeBeatenBesideACoin | WholeBeatenAfterAStart => (
                TIP + 1,
                vec![super::spend_of(coins[0], vec![(back, COIN / 4)])],
            ),
        });
        let abandoned = matches!(ends, Abandoned | WholeAbandoned);
        if abandoned {
            super::own_spend_disk_tests::abandon(&engine, &session, id, p.txid());
        }
        let session = match ends {
            WholeBeatenAfterAStart => reopen(&engine, session),
            _ => session,
        };
        let from = if abandoned { 0 } else { 2 };
        deliver_all(&session, &chain[from..]);
        let figures = |engine: &Engine, session: &Arc<NetworkSession>, id| {
            session.hub.settle_rereads();
            let fee = crate::send::FeeMode::PerKb(1_000);
            let max = engine.block_on(session.max_spendable(id, CoinSource::Any, fee));
            (balances(session, id).total, max.ok())
        };
        let expected = {
            let (_dir, engine, session, id) = engine_wallet();
            for _ in 0..3 {
                fresh_address(&engine, &session, id);
            }
            for (height, txs) in &chain {
                mined(&engine, &session, id, *height, txs.clone());
            }
            figures(&engine, &session, id)
        };
        if ends == BeatenBesideACoin {
            // Its other coin comes back through a scan, as an abandoned one's.
            let txid = p.txid().to_string();
            eventually("it is dropped", || {
                (rows(&engine, &session, id).iter())
                    .all(|r| r.0 != txid || r.1 == TxStatusKind::Abandoned)
            });
            deliver_all(&session, &chain);
        }
        if matches!(ends, WholeBeatenBesideACoin | WholeBeatenAfterAStart) {
            // Nothing drops it: Abandon gives its other coin back.
            super::own_spend_disk_tests::abandon(&engine, &session, id, p.txid());
            deliver_all(&session, &chain);
        }
        for after in 2..12 {
            mined(&engine, &session, id, TIP + after, vec![foreign()]);
        }
        let shows = |session: &Arc<NetworkSession>| {
            let txid = p.txid().to_string();
            let row = (rows(&engine, session, id).into_iter()).find(|r| r.0 == txid);
            let status = row.map(|r| r.1);
            match ends {
                InABlock | WholeInABlock => status == Some(TxStatusKind::Confirmed),
                _ => matches!(status, None | Some(TxStatusKind::Abandoned)),
            }
        };
        let same = |session: &Arc<NetworkSession>, when: &str| {
            eventually(&format!("{ends:?}, {when}: {expected:?}"), || {
                figures(&engine, session, id) == expected && shows(session)
            });
        };
        same(&session, "in the session");
        let (height, txs) = chain.last().unwrap();
        let block = super::block_with(txs.clone()).block_hash();
        let marks = crate::fork_marks::load(&session.live().unwrap().appdb, id).unwrap();
        let waits = marks.values().any(|m| m.block == Some(block));
        let session = reopen(&engine, session);
        // What waits for the header of its block is right once the headers are there,
        // anything else at once.
        if waits {
            super::own_spend_disk_tests::header_chain(&session, &[(*height, block)]);
            engine.block_on(session.reread_balances(id));
        }
        same(&session, "a restart");
    }
}

/// Out of a block twice in one session, a payment is abandoned there, and its coin
/// counts once a scan has seen it, also after a restart.
#[test]
fn a_payment_out_of_a_block_twice_in_a_session_is_abandoned() {
    let fx = forked_out();
    fx.truncate(TIP);
    fx.session.hub.settle_rereads();
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![fx.p.clone()]);
    fx.session.hub.settle_rereads();
    fx.assert_change_counted("in a block again");
    fx.truncate(TIP);
    fx.session.hub.settle_rereads();
    fx.assert_change_withheld("out of it again");
    super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
    (fx.engine)
        .block_on(fx.session.abandon_transaction(fx.id, fx.p.txid()))
        .unwrap();
    fx.scan_without_the_payment();
    eventually("the coin counts", || fx.total() == COIN);
    let fx = fx.reopen();
    eventually("the coin counts once", || fx.total() == COIN);
}

/// Key-wallet gives the coin of a payment claimed at a start, that a block had since,
/// back only to a new start: Abandon says so, and works then.
#[test]
fn a_payment_of_an_earlier_session_is_abandoned_after_a_restart() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    let fx = fx.reopen();
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![fx.p.clone()]);
    fx.session.hub.settle_rereads();
    fx.assert_change_counted("in a block again");
    fx.truncate(TIP);
    fx.session.hub.settle_rereads();
    fx.assert_change_withheld("out of it again");
    super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
    let abandoned = (fx.engine).block_on(fx.session.abandon_transaction(fx.id, fx.p.txid()));
    assert!(
        matches!(
            abandoned,
            Err(crate::EngineError::TxActionRefused(
                crate::tx_actions::TxActionRefusal::RescanFirst
            ))
        ),
        "{abandoned:?}"
    );
    eventually("the payment is marked", || fx.marked());
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
    super::own_spend_disk_tests::abandon(&fx.engine, &fx.session, fx.id, fx.p.txid());
    fx.scan_without_the_payment();
    eventually("the coin counts", || fx.total() == COIN);
}

/// What `id` noted of the block of `txid` does not read from now on.
fn note_does_not_read(session: &NetworkSession, id: WalletId, txid: dashcore::Txid) {
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let key = format!("{}{txid}", crate::fork_marks::FORK_MARK_PREFIX);
    (appdb.set_setting(&id.to_string(), &key, Some("?"))).unwrap();
}

/// A payment the wallet got that is out of its block stays in Activity, as after a restart,
/// and doesn't count until a block has it: one of an earlier session, whether
/// its note reads or not, and one of this.
#[test]
fn a_received_payment_out_of_its_block_stays_and_does_not_count() {
    for (earlier, note_reads) in [(true, true), (true, false), (false, true)] {
        let (_dir, engine, mut session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let got = funding(9, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        mined(&engine, &session, id, TIP + 1, vec![got.clone()]);
        wait_stored(&session, id, &[got.txid()]);
        if earlier {
            session = reopen(&engine, session);
        }
        let state = |session: &Arc<NetworkSession>| {
            session.hub.settle_rereads();
            let row = (rows(&engine, session, id).into_iter())
                .find(|r| r.0 == got.txid().to_string())
                .map(|r| r.1);
            (row, balances(session, id).total)
        };
        assert_eq!(state(&session).1, COIN);
        super::deliver(&engine, &session, id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(TIP).unwrap();
            })
        });
        let out = (Some(TxStatusKind::Unconfirmed), 0);
        assert_eq!(state(&session), out, "earlier {earlier}");
        if !note_reads {
            note_does_not_read(&session, id, got.txid());
        }
        if earlier {
            session = reopen(&engine, session);
            assert_eq!(state(&session), out, "a restart, note {note_reads}");
        }
        mined(&engine, &session, id, TIP + 1, vec![foreign(), got.clone()]);
        let (row, total) = state(&session);
        assert!(!matches!(row, None | Some(TxStatusKind::Unconfirmed)));
        assert_eq!(total, COIN, "earlier {earlier}");
        let session = reopen(&engine, session);
        assert_eq!(state(&session).1, COIN, "earlier {earlier}, a restart");
    }
}

/// A payment of an earlier session, sent or received, is in its block while the synced
/// headers have that block. Once the wallet took the block back, a scan says so.
#[test]
fn a_payment_is_in_its_block_while_the_headers_have_it() {
    for (sent, taken_back) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("sent {sent}, taken back {taken_back}");
        let mut fx = forked_out();
        if !sent {
            // The wallet got the coin its payment spends in that block.
            fx.p = funding(
                8,
                &[fresh_address(&fx.engine, &fx.session, fx.id)],
                COIN / 2,
            );
            fx.change = OutPoint::new(fx.p.txid(), 0);
            mined(&fx.engine, &fx.session, fx.id, TIP + 2, vec![fx.p.clone()]);
            wait_stored(&fx.session, fx.id, &[fx.p.txid()]);
        }
        let fx = fx.reopen();
        let at = if sent { TIP + 1 } else { TIP + 2 };
        let first = fx.block().unwrap();
        let headers = |block: dashcore::BlockHash| {
            super::own_spend_disk_tests::header_chain(&fx.session, &[(at, block)]);
            (fx.engine).block_on(fx.session.note_replaced_blocks());
            fx.session.hub.settle_rereads();
        };
        let counted = fx.total();
        headers(dashcore::BlockHash::from_byte_array([7; 32]));
        assert_eq!(fx.status(), Some(TxStatusKind::Unconfirmed), "{case}");
        let left = counted - fx.change_value();
        assert_eq!(fx.total(), left, "{case}");
        if taken_back {
            fx.truncate(at - 1);
            fx.session.hub.settle_rereads();
        }
        headers(first);
        if taken_back {
            assert_eq!(fx.status(), Some(TxStatusKind::Unconfirmed), "{case}");
            assert_eq!(fx.total(), left, "{case}");
            mined(&fx.engine, &fx.session, fx.id, at, vec![fx.p.clone()]);
        }
        eventually(&format!("{case}: in its block again"), || {
            fx.session.hub.settle_rereads();
            !matches!(fx.status(), None | Some(TxStatusKind::Unconfirmed))
        });
        assert_eq!((fx.total(), fx.block()), (counted, Some(first)), "{case}");
        eventually("its mark is gone", || taken_back || !fx.marked());
        if !taken_back {
            headers(dashcore::BlockHash::from_byte_array([8; 32]));
            assert_eq!(
                fx.status(),
                Some(TxStatusKind::Unconfirmed),
                "{case}: twice"
            );
            assert_eq!(fx.total(), left, "{case}: twice");
            headers(first);
            eventually(&format!("{case}: in it once more"), || {
                fx.session.hub.settle_rereads();
                fx.block() == Some(first)
            });
        }
        let fx = fx.reopen();
        super::own_spend_disk_tests::header_chain(&fx.session, &[(at, first)]);
        fx.engine.block_on(fx.session.reread_balances(fx.id));
        assert_eq!(fx.total(), counted, "{case}: a restart");
    }
}

/// A reward the wallet got in this session is not accepted once it is out of its block: it
/// does not count, and there is nothing to abandon. It counts again in a block.
#[test]
fn a_reward_out_of_its_block_is_not_accepted() {
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let mut reward = funding(9, std::slice::from_ref(&to), COIN);
    reward.input[0].previous_output = OutPoint::null();
    assert!(reward.is_coin_base());
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let state = || {
        session.hub.settle_rereads();
        let row = (rows(&engine, &session, id).into_iter())
            .find(|r| r.0 == reward.txid().to_string())
            .map(|r| r.1);
        (row, balances(&session, id).total)
    };
    mined(&engine, &session, id, TIP + 1, vec![reward.clone()]);
    wait_stored(&session, id, &[reward.txid()]);
    let in_a_block = state();
    assert_eq!(in_a_block.0, Some(TxStatusKind::Immature));
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(TIP).unwrap();
        })
    });
    assert_eq!(state(), (Some(TxStatusKind::NotAccepted), 0));
    let extras = engine.block_on(session.tx_detail_extras(id, reward.txid()));
    let extras = extras.unwrap();
    assert!(!extras.can_abandon && !extras.can_resend, "{extras:?}");
    mined(&engine, &session, id, TIP + 1, vec![reward.clone()]);
    assert_eq!(state(), in_a_block);
}

/// A signed payment with a coin the wallet got in this session is not sent once that coin's
/// payment is out of its block.
#[test]
fn a_signed_payment_with_a_received_coin_out_of_its_block_is_not_sent() {
    use super::own_spend_disk_tests::{Accept, prepare};
    let (_dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let got = funding(9, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    mined(&engine, &session, id, TIP + 1, vec![got.clone()]);
    let sent = Arc::new(Accept::default());
    let source = CoinSource::Outpoints(vec![OutPoint::new(got.txid(), 0)]);
    let (draft, signed) = prepare(&engine, &session, id, source, COIN, true, &sent);
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(TIP).unwrap();
        })
    });
    session.hub.settle_rereads();
    let refused = engine.block_on(draft.broadcast(signed.unwrap()));
    let spent = crate::SendFailure::PreparedTxSpent;
    assert!(
        matches!(&refused, Err(crate::EngineError::Send(e)) if *e == spent),
        "{refused:?}"
    );
    assert!(sent.0.lock().unwrap().is_empty());
}

/// A payment sent with a received coin that is out of its block is Unconfirmed, holds
/// its coins, also after a restart, and can be abandoned: then each coin counts once a
/// block has it.
#[test]
fn a_payment_sent_with_a_received_coin_out_of_its_block_can_be_abandoned() {
    use super::own_spend_disk_tests::{Accept, abandon, prepare};
    for restarted in [false, true] {
        let (_dir, engine, mut session, id) = engine_wallet();
        let [first, second] = [(); 2].map(|()| fresh_address(&engine, &session, id));
        let kept = funding(8, std::slice::from_ref(&first), COIN);
        let got = funding(9, std::slice::from_ref(&second), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![kept.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        mined(&engine, &session, id, TIP + 1, vec![got.clone()]);
        let coins = [&kept, &got].map(|tx| OutPoint::new(tx.txid(), 0));
        let source = CoinSource::Outpoints(coins.to_vec());
        let sent = Arc::new(Accept::default());
        let (draft, signed) = prepare(&engine, &session, id, source, 2 * COIN, true, &sent);
        engine.block_on(draft.broadcast(signed.unwrap())).unwrap();
        let p = sent.0.lock().unwrap()[0].clone();
        mempool(&engine, &session, id, &p);
        wait_stored(&session, id, &[p.txid()]);
        super::deliver(&engine, &session, id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(TIP).unwrap();
            })
        });
        if restarted {
            session = reopen(&engine, session);
        }
        let status = || {
            session.hub.settle_rereads();
            (rows(&engine, &session, id).into_iter())
                .find(|r| r.0 == p.txid().to_string())
                .map(|r| r.1)
        };
        let case = format!("restarted {restarted}");
        assert_eq!(status(), Some(TxStatusKind::Unconfirmed), "{case}");
        assert_eq!(
            balances(&session, id).total,
            0,
            "{case}: its coins are held"
        );
        for coin in coins {
            assert!(
                !spendable_for(&engine, &session, id, coin, COIN / 2),
                "{case}"
            );
        }
        let extras = engine.block_on(session.tx_detail_extras(id, p.txid()));
        assert!(extras.unwrap().can_abandon, "{case}");
        abandon(&engine, &session, id, p.txid());
        assert_eq!(status(), Some(TxStatusKind::Abandoned), "{case}");
        for (height, tx) in [(FUNDED_AT, &kept), (TIP, &foreign())] {
            mined(&engine, &session, id, height, vec![tx.clone()]);
        }
        mined(&engine, &session, id, TIP + 1, vec![foreign()]);
        eventually("the coin counts", || balances(&session, id).total == COIN);
        mined(&engine, &session, id, TIP + 2, vec![got.clone()]);
        eventually("both count", || balances(&session, id).total == 2 * COIN);
    }
}

/// Its change waits for a block or a lock, also once the payment was sent again.
#[test]
fn the_change_of_a_payment_that_was_sent_again_waits_for_a_block() {
    let fx = forked_out();
    fx.truncate(TIP);
    fx.session.hub.settle_rereads();
    mempool(&fx.engine, &fx.session, fx.id, &fx.p);
    fx.session.hub.settle_rereads();
    fx.assert_change_withheld("sent again");
    mined(&fx.engine, &fx.session, fx.id, TIP + 1, vec![fx.p.clone()]);
    fx.session.hub.settle_rereads();
    fx.assert_change_counted("in a block again");
}

/// A block ends an abandon: a payment out of that block is Unconfirmed like any other. Its
/// coin is held, its change does not count, and it can be abandoned again, after a restart too.
#[test]
fn an_abandoned_payment_that_a_block_had_can_be_abandoned_again() {
    use super::own_spend_disk_tests::abandon;
    for (earlier, by_headers) in [(false, false), (true, false), (true, true)] {
        let (_dir, engine, mut session, id) = engine_wallet();
        let to = fresh_address(&engine, &session, id);
        let funded = funding(9, std::slice::from_ref(&to), COIN);
        mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        let coin = OutPoint::new(funded.txid(), 0);
        let source = CoinSource::Outpoints(vec![coin]);
        let p = send(&engine, &session, id, source, COIN / 2, false);
        mempool(&engine, &session, id, &p);
        let own = own_scripts(&engine, &session, id);
        let change = change_of(&p, &own);
        let left = p.output[change.vout as usize].value;
        abandon(&engine, &session, id, p.txid());
        mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
        mined(&engine, &session, id, TIP, vec![foreign()]);
        mined(&engine, &session, id, TIP + 1, vec![p.clone()]);
        wait_stored(&session, id, &[p.txid()]);
        let status = |session: &Arc<NetworkSession>| {
            session.hub.settle_rereads();
            (rows(&engine, session, id).into_iter())
                .find(|r| r.0 == p.txid().to_string())
                .map(|r| r.1)
        };
        let case = format!("earlier {earlier}, by headers {by_headers}");
        eventually(&format!("{case}: in a block"), || {
            !matches!(
                status(&session),
                None | Some(TxStatusKind::Abandoned | TxStatusKind::Unconfirmed)
            )
        });
        assert_eq!(balances(&session, id).total, left, "{case}: in a block");
        if earlier {
            session = reopen(&engine, session);
            assert_eq!(balances(&session, id).total, left, "{case}: opened again");
        }
        if by_headers {
            let other = dashcore::BlockHash::from_byte_array([7; 32]);
            super::own_spend_disk_tests::header_chain(&session, &[(TIP + 1, other)]);
            engine.block_on(session.note_replaced_blocks());
            session.hub.settle_rereads();
        } else {
            super::deliver(&engine, &session, id, move |wm| {
                Box::pin(async move {
                    use platform_wallet::key_wallet_manager::WalletInterface;
                    wm.truncate_above(TIP).unwrap();
                })
            });
        }
        let held = |session: &Arc<NetworkSession>, when: &str| {
            assert_eq!(
                status(session),
                Some(TxStatusKind::Unconfirmed),
                "{case}, {when}"
            );
            assert_eq!(balances(session, id).total, 0, "{case}, {when}");
            for held in [coin, change] {
                assert!(
                    !spendable_for(&engine, session, id, held, COIN / 4),
                    "{case}, {when}"
                );
            }
            let extras = engine.block_on(session.tx_detail_extras(id, p.txid()));
            assert!(extras.unwrap().can_abandon, "{case}, {when}");
        };
        held(&session, "out of its block");
        let session = reopen(&engine, session);
        held(&session, "a restart");
        abandon(&engine, &session, id, p.txid());
        assert_eq!(status(&session), Some(TxStatusKind::Abandoned), "{case}");
        let session = reopen(&engine, session);
        let again = status(&session);
        assert_eq!(again, Some(TxStatusKind::Abandoned), "{case}, a restart");
    }
}

/// Two payments alike, both out of their block: each keeps its coin, a signed payment is
/// checked against both, and one can be abandoned while the other is mined again.
#[test]
fn two_payments_alike_out_of_their_block_are_each_kept() {
    use super::own_spend_disk_tests::{Accept, abandon, prepare};
    let (_dir, engine, session, id) = engine_wallet();
    let to = [(); 3].map(|()| fresh_address(&engine, &session, id));
    let funded = funding(9, &to, COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    let coins = [0, 1, 2].map(|n| OutPoint::new(funded.txid(), n));
    let payments = [coins[0], coins[1]].map(|coin| {
        let source = CoinSource::Outpoints(vec![coin]);
        let p = send(&engine, &session, id, source, COIN / 2, false);
        mempool(&engine, &session, id, &p);
        p
    });
    mined(&engine, &session, id, TIP + 1, payments.to_vec());
    wait_stored(&session, id, &payments.each_ref().map(|p| p.txid()));
    let own = own_scripts(&engine, &session, id);
    let sent = Arc::new(Accept::default());
    let sign = |coin| {
        let source = CoinSource::Outpoints(vec![coin]);
        prepare(&engine, &session, id, source, COIN / 4, false, &sent)
    };
    let of_change = payments.each_ref().map(|p| sign(change_of(p, &own)));
    let beside = sign(coins[2]);
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(TIP).unwrap();
        })
    });
    let status = |p: &Transaction| {
        session.hub.settle_rereads();
        (rows(&engine, &session, id).into_iter())
            .find(|r| r.0 == p.txid().to_string())
            .map(|r| r.1)
    };
    for (p, coin) in payments.iter().zip(coins) {
        assert_eq!(status(p), Some(TxStatusKind::Unconfirmed));
        assert!(!spendable_for(&engine, &session, id, coin, COIN / 4));
    }
    assert_eq!(balances(&session, id).total, COIN, "the third coin");
    for (draft, signed) in of_change {
        assert!(engine.block_on(draft.broadcast(signed.unwrap())).is_err());
    }
    assert!(sent.0.lock().unwrap().is_empty());
    let (draft, signed) = beside;
    engine.block_on(draft.broadcast(signed.unwrap())).unwrap();
    drop(draft);

    abandon(&engine, &session, id, payments[0].txid());
    assert_eq!(status(&payments[0]), Some(TxStatusKind::Abandoned));
    assert_eq!(status(&payments[1]), Some(TxStatusKind::Unconfirmed));
    mined(&engine, &session, id, FUNDED_AT, vec![funded.clone()]);
    mined(&engine, &session, id, TIP, vec![foreign()]);
    mined(&engine, &session, id, TIP + 1, vec![payments[1].clone()]);
    eventually("the other is in a block again", || {
        !matches!(status(&payments[1]), None | Some(TxStatusKind::Unconfirmed))
    });
    assert!(!spendable_for(&engine, &session, id, coins[1], COIN / 4));
    eventually("the first coin counts", || {
        spendable_for(&engine, &session, id, coins[0], COIN / 4)
    });
}

/// The way out of the hold when the new chain never holds the payment:
/// Abandon. The payment lists abandoned, its change stays out, and its
/// coin comes back once the abandon's rescan has passed the blocks the scan
/// had reached, after another restart too.
#[test]
fn abandoning_a_payment_a_fork_took_out_gives_its_coin_back() {
    abandoned_after_a_fork(false, true);
}

#[test]
fn abandoning_a_payment_a_fork_took_out_in_this_session_gives_its_coin_back() {
    abandoned_after_a_fork(false, false);
}

/// So does one of an `earlier` session, in this one.
#[test]
fn abandoning_a_payment_of_an_earlier_session_gives_its_coin_back() {
    abandoned_after_a_fork(true, false);
}

fn abandoned_after_a_fork(earlier: bool, restarted: bool) {
    let mut fx = forked_out();
    if earlier {
        fx = fx.reopen();
    }
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    if restarted {
        fx = fx.reopen();
    }
    fx.assert_change_withheld("before the abandon");
    super::own_spend_disk_tests::abandon(&fx.engine, &fx.session, fx.id, fx.p.txid());
    assert_eq!(fx.status(), Some(TxStatusKind::Abandoned));
    for (height, txs) in [
        (FUNDED_AT, vec![fx.funded.clone()]),
        (TIP, vec![foreign()]),
        (TIP + 1, vec![foreign()]),
    ] {
        mined(&fx.engine, &fx.session, fx.id, height, txs);
    }
    eventually("the coin counts", || fx.total() == COIN);
    assert!(!fx.offered(), "the change is offered");
    let fx = fx.reopen();
    assert_eq!(fx.total(), COIN, "a restart: only the coin counts");
    assert!(!fx.offered(), "a restart: the change is offered");
}

impl Fx {
    /// Stores a lock row for the payment in the wallet store, `verified`
    /// or not.
    fn store_lock_row(&self, verified: bool) {
        self.store_row(self.lock_of(self.p.txid()), verified);
    }

    /// A lock of `txid` as the store keeps it.
    fn lock_of(&self, txid: dashcore::Txid) -> Vec<u8> {
        let lock = dashcore::InstantLock {
            txid,
            inputs: self.p.input.iter().map(|i| i.previous_output).collect(),
            ..Default::default()
        };
        bincode::serde::encode_to_vec(&lock, bincode::config::standard()).unwrap()
    }

    fn store_row(&self, blob: Vec<u8>, verified: bool) {
        use platform_wallet::changeset::PlatformWalletPersistence;
        self.session
            .live()
            .unwrap()
            .persister
            .flush(self.id.0)
            .unwrap();
        let db = self.session.data_dir().join(crate::session::WALLET_DB_FILE);
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO core_instant_locks (wallet_id, txid, islock_blob, verified) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                &self.id.0[..],
                AsRef::<[u8]>::as_ref(&self.p.txid()),
                blob,
                verified
            ],
        )
        .unwrap();
    }

    /// Whether the next payment to its recipient asks about it.
    fn is_asked_about(&self) -> bool {
        let own = own_scripts(&self.engine, &self.session, self.id);
        let theirs = (self.p.output.iter()).find(|o| !own.contains(&o.script_pubkey));
        let regtest = dashcore::Network::Regtest;
        let to = dashcore::Address::from_script(&theirs.unwrap().script_pubkey, regtest).unwrap();
        let to = crate::platform::abandoned_payment::To {
            addresses: vec![to],
            ..Default::default()
        };
        let (session, wallet) = (Arc::clone(&self.session), self.id);
        let asked = self.engine.block_on(async move {
            let none = Default::default();
            crate::platform::abandoned_payment::standing(&session, wallet, &to, &none).await
        });
        (asked.unwrap().iter()).any(|a| a.txid == self.p.txid().to_string())
    }

    /// Whether Activity lists the payment InstantSend-locked.
    fn listed_locked(&self) -> bool {
        let txid = self.p.txid().to_string();
        (rows(&self.engine, &self.session, self.id).into_iter()).any(|r| r.0 == txid && r.2)
    }

    fn can_abandon(&self) -> bool {
        self.detail().can_abandon
    }

    fn can_resend(&self) -> bool {
        self.detail().can_resend
    }

    fn detail(&self) -> crate::TxDetailExtras {
        (self.engine)
            .block_on(self.session.tx_detail_extras(self.id, self.p.txid()))
            .unwrap()
    }

    fn try_abandon(&self) -> Result<BTreeSet<dashcore::Txid>, crate::EngineError> {
        let (s, id, txid) = (Arc::clone(&self.session), self.id, self.p.txid());
        self.engine.block_on(self.session.on_runtime(async move {
            let manager = s.manager()?;
            s.abandon_inner(&manager, id, txid).await
        }))
    }
}

/// #1311: the payment's only stored lock row is unverified, so the network
/// may never have locked it. After a restart its change stays withheld and
/// its coin spent, but it lists out of a block without a lock and Abandon
/// is the way out, as for an unverified lock on the sweep path (#859).
#[test]
fn a_payment_a_fork_took_out_with_only_an_unverified_lock_can_be_abandoned() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    fx.store_lock_row(false);
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
    assert!(!fx.listed_locked(), "listed InstantSend-locked");
    assert!(fx.can_abandon(), "Abandon is not offered");
    fx.try_abandon().expect("Abandon goes ahead");
    assert_eq!(fx.status(), Some(TxStatusKind::Abandoned));
    for (height, txs) in [
        (FUNDED_AT, vec![fx.funded.clone()]),
        (TIP, vec![foreign()]),
        (TIP + 1, vec![foreign()]),
    ] {
        mined(&fx.engine, &fx.session, fx.id, height, txs);
    }
    eventually("the coin counts", || fx.total() == COIN);
    assert!(!fx.offered(), "the change is offered");
    let fx = fx.reopen();
    assert_eq!(fx.status(), Some(TxStatusKind::Abandoned), "a restart");
    assert_eq!(fx.total(), COIN, "a restart: only the coin counts");
    assert!(!fx.offered(), "a restart: the change is offered");
    assert!(!fx.listed_locked(), "a restart: listed InstantSend-locked");
}

/// The next payment to the same address asks about one that only such a lock holds,
/// and not about one that a verified lock does.
#[test]
fn a_payment_with_only_an_unverified_lock_is_asked_about() {
    for verified in [false, true] {
        let fx = forked_out();
        fx.truncate(TIP);
        eventually("the payment is marked", || fx.marked());
        fx.store_lock_row(verified);
        let key = crate::platform::abandoned_payment::answered_key(fx.p.txid());
        let forgets = fx.session.write_settings(fx.id, vec![(key, None)]);
        fx.engine.block_on(forgets).unwrap();
        let fx = fx.reopen();
        assert_eq!(fx.is_asked_about(), !verified, "verified {verified}");
    }
}

/// A verified lock row still keeps the payment locked: Abandon is refused
/// and it lists InstantSend-locked, with its change withheld.
#[test]
fn a_payment_a_fork_took_out_with_a_verified_lock_stays_locked() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    fx.store_lock_row(true);
    let fx = fx.reopen();
    fx.assert_change_withheld("a restart");
    assert!(fx.listed_locked(), "not listed InstantSend-locked");
    assert!(!fx.can_abandon(), "Abandon is offered");
    assert!(matches!(
        fx.try_abandon(),
        Err(crate::EngineError::TxActionRefused(
            crate::tx_actions::TxActionRefusal::InstantLocked
        ))
    ));
}

/// A wallet with one payment, scanned to [`SCANNED`], in a session opened since.
fn scanned_and_opened_again() -> (tempfile::TempDir, Engine, Arc<NetworkSession>, WalletId) {
    let (dir, engine, session, id) = engine_wallet();
    let to = fresh_address(&engine, &session, id);
    let paid = funding(7, std::slice::from_ref(&to), COIN);
    mined(&engine, &session, id, FUNDED_AT, vec![paid.clone()]);
    wait_stored(&session, id, &[paid.txid()]);
    super::deliver(&engine, &session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.update_wallet_synced_height(&id.0, SCANNED);
        })
    });
    let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
    eventually("the scan's height is stored", || {
        crate::store::stored_heights(&db, &id.0).unwrap().0 == Some(SCANNED)
    });
    let session = reopen(&engine, session);
    assert_eq!(heights(&engine, &session, id), (FUNDED_AT, SCANNED));
    (dir, engine, session, id)
}

const SCANNED: u32 = FUNDED_AT + 150;

/// The wallet's processed height and its scan's.
fn heights(engine: &Engine, session: &NetworkSession, id: WalletId) -> (u32, u32) {
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    let manager = session.manager().unwrap();
    let wm = manager.wallet_manager_arc();
    let wm = engine.block_on(wm.read());
    let core = &wm.get_wallet_info(&id.0).unwrap().core_wallet;
    (core.last_processed_height(), core.synced_height())
}

/// A close finds a fork that no event told of, and the next open scans from it.
#[test]
fn a_close_after_a_fork_without_an_event_keeps_the_way_back() {
    let (_dir, engine, session, id) = scanned_and_opened_again();
    super::own_spend_disk_tests::start_offline_spv(&engine, &session);
    assert_eq!(heights(&engine, &session, id), (SCANNED, SCANNED));
    engine.block_on(session.stop_spv()).unwrap();
    let fork = SCANNED - 5;
    engine.block_on(async {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let wm = session.manager().unwrap().wallet_manager_arc();
        wm.write().await.truncate_above(fork).unwrap();
    });
    assert_eq!(heights(&engine, &session, id), (fork, fork));
    // The saved headers reach the wallet's height: only the record takes it back.
    crate::chain_gaps::tests::write_headers(session.data_dir(), 0, |_| true);
    let session = reopen(&engine, session);
    let record = engine.block_on(session.live().unwrap().replay.get(id));
    assert_eq!(record.unwrap().map(|r| r.reached), Some(fork));
    assert_eq!(heights(&engine, &session, id).1, fork);
}

/// One store batch holds the fork and the new chain's block with the payment,
/// so the mark names that block. Then the app is opened again.
fn mined_again_in_the_forks_batch() -> (Fx, dashcore::BlockHash) {
    let fx = forked_out();
    let old = fx.block().expect("the payment is mined");
    let (id, p) = (fx.id, fx.p.clone());
    super::deliver(&fx.engine, &fx.session, id, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.truncate_above(TIP).unwrap();
            let block = super::block_with(vec![foreign(), p]);
            let (hash, wallets) = (block.block_hash(), BTreeSet::from([id.0]));
            wm.process_block_for_wallets(&block, hash, TIP + 1, &wallets)
                .await;
            wm.update_wallet_synced_height(&id.0, TIP + 1);
        })
    });
    let new = fx.block().expect("the payment is mined again");
    assert_ne!(old, new);
    let named = || {
        let appdb = Arc::clone(&fx.session.live().unwrap().appdb);
        let marks = crate::fork_marks::load(&appdb, fx.id).unwrap();
        marks.get(&fx.p.txid()).and_then(|m| m.block)
    };
    eventually("the mark names the new block", || named() == Some(new));
    fx.assert_change_counted("in the session of the fork");
    (fx.reopen(), new)
}

/// Started offline, the wallet holds such a payment's change and says so, until the headers
/// are synced. Then the amount is right, without a restart and after one.
#[test]
fn a_held_amount_is_right_once_the_headers_are_synced_after_an_offline_start() {
    let (fx, block) = mined_again_in_the_forks_batch();
    let header = (TIP + 1, block, 1_793_598_712);
    crate::chain_gaps::tests::write_headers_of(fx.session.data_dir(), &[header]);
    super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
    eventually("the saved header reads", || {
        let hub = &fx.session.hub;
        fx.engine.block_on(hub.header_hash(TIP + 1)) == Some(block)
    });
    fx.session.hub.settle_rereads();
    fx.assert_change_withheld("offline");
    assert_eq!(balances(&fx.session, fx.id).withheld, fx.change_value());
    assert!(!fx.session.sync_snapshot().unwrap().caught_up);

    let synced = dash_spv::SyncState::Synced;
    super::scanned_block_tests::headers_up_to(&fx.session, synced, TIP + 1);
    eventually("the amount counts", || fx.total() == fx.change_value());
    assert_eq!(balances(&fx.session, fx.id).withheld, 0);
    eventually("nothing waits", || !fx.marked());
    fx.engine.block_on(fx.session.stop_spv()).unwrap();
    fx.reopen().assert_change_counted("a restart");
}

/// A payment marked with the block it is in is not abandoned or resent, while the stored
/// chain holds that block and nothing has put the payment back. A ChainLock
/// does.
#[test]
fn a_payment_in_its_marked_block_is_not_abandoned_or_resent() {
    use crate::tx_actions::TxActionRefusal;
    let (fx, block) = mined_again_in_the_forks_batch();
    super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
    assert!(fx.can_resend(), "its header is not known");
    super::own_spend_disk_tests::header_chain(&fx.session, &[(TIP + 1, block)]);
    fx.assert_change_withheld("no ChainLock yet");
    assert!(!fx.can_resend(), "Resend is offered");
    let resent = (fx.engine).block_on(fx.session.resend_transaction(fx.id, fx.p.txid()));
    assert!(matches!(
        resent,
        Err(crate::EngineError::TxActionRefused(
            TxActionRefusal::Confirmed
        ))
    ));
    assert!(!fx.can_abandon(), "Abandon is offered");
    let abandoned = (fx.engine).block_on(fx.session.abandon_transaction(fx.id, fx.p.txid()));
    assert!(matches!(
        abandoned,
        Err(crate::EngineError::TxActionRefused(
            TxActionRefusal::Confirmed
        ))
    ));
    let dropped = fx.engine.block_on(fx.session.drop_unconfirmed(Some(fx.id)));
    assert_eq!(dropped.unwrap(), 0);
    fx.assert_change_withheld("nothing abandoned it");

    super::deliver(&fx.engine, &fx.session, fx.id, |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: TIP + 2,
                block_hash: dashcore::BlockHash::from_byte_array([0x5a; 32]),
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
        })
    });
    fx.assert_change_counted("a ChainLock");
    eventually("the mark goes", || !fx.marked());
    fx.engine.block_on(fx.session.stop_spv()).unwrap();
    fx.reopen().assert_change_counted("a restart");
}

/// Abandon stays the way out of a payment the stored chain does not hold in its
/// block, with no peer to sync from: another block is there, or none is stored.
#[test]
fn a_payment_not_in_a_stored_block_can_be_abandoned_offline() {
    let other = dashcore::BlockHash::from_byte_array([0xee; 32]);
    for chain in [&[(TIP + 1, other)][..], &[]] {
        let fx = forked_out();
        fx.truncate(TIP);
        eventually("the payment is marked", || fx.marked());
        let fx = fx.reopen();
        super::own_spend_disk_tests::start_offline_spv(&fx.engine, &fx.session);
        super::own_spend_disk_tests::header_chain(&fx.session, chain);
        assert!(fx.can_abandon(), "Abandon is not offered");
        assert!(fx.can_resend(), "Resend is not offered");
        (fx.engine)
            .block_on(fx.session.abandon_transaction(fx.id, fx.p.txid()))
            .unwrap();
        assert_eq!(fx.status(), Some(TxStatusKind::Abandoned));
        fx.engine.block_on(fx.session.stop_spv()).unwrap();
    }
}

impl Fx {
    /// [`note_does_not_read`] of the payment.
    fn note_does_not_read(&self) {
        note_does_not_read(&self.session, self.id, self.p.txid());
    }

    /// dash-spv hears the network's lock of the payment, and what it has the app
    /// store is stored.
    fn lock_heard(&self) {
        super::sent_again_tests::lock_heard(&self.session, &self.p);
        let reruns = self.session.hub.take_lock_reruns();
        self.engine.block_on(async {
            for run in reruns {
                run.await.unwrap();
            }
        });
    }

    /// Whether the store holds a verified lock of the payment.
    fn lock_is_stored(&self) -> bool {
        let db = self.session.data_dir().join(crate::session::WALLET_DB_FILE);
        crate::history_ops::verified_lock(&db, self.id, &self.p.txid()).unwrap()
    }

    fn assert_stays_locked(&self, when: &str) {
        self.assert_change_withheld(when);
        assert!(self.listed_locked(), "{when}: listed without its lock");
        assert!(!self.can_abandon(), "{when}: Abandon is offered");
        assert!(self.try_abandon().is_err(), "{when}: abandoned");
    }
}

/// A lock that is heard once the payment is in its block is stored as an earlier one is,
/// and known after a start, also where the payment's note does not read.
#[test]
fn a_lock_heard_in_the_payments_block_is_known_after_a_start() {
    for note_reads in [true, false] {
        let fx = forked_out();
        assert!(!fx.lock_is_stored());
        fx.lock_heard();
        assert!(fx.lock_is_stored());
        fx.assert_change_counted("with its lock");
        let fx = fx.reopen();
        fx.assert_change_counted("a start");
        fx.truncate(TIP);
        eventually("the payment is marked", || fx.marked());
        if !note_reads {
            fx.note_does_not_read();
        }
        let fx = fx.reopen();
        fx.assert_stays_locked("out of its block");
    }
}

/// So is one that is heard while the wallet is being opened, if it is verified.
#[test]
fn a_lock_heard_while_the_payments_wallet_opens_is_stored_if_verified() {
    use dash_spv::EventHandler;
    for validated in [true, false] {
        let fx = forked_out();
        (fx.engine.block_on(fx.session.unload_wallet(fx.id))).unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        let _released = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
        *fx.session.hub.pause_history.lock().unwrap() = Some(Arc::clone(&pause));
        let (session, id) = (Arc::clone(&fx.session), fx.id);
        let opens = (fx.session.rt).spawn(async move { session.load_wallet(id).await });
        assert!(pause.wait_reached(std::time::Duration::from_secs(20)));
        let instant_lock = dashcore::InstantLock {
            txid: fx.p.txid(),
            inputs: fx.p.input.iter().map(|i| i.previous_output).collect(),
            ..Default::default()
        };
        let heard = dash_spv::SyncEvent::InstantLockReceived {
            instant_lock,
            validated,
        };
        fx.session.hub.on_sync_event(&heard);
        assert!(!fx.lock_is_stored(), "before the wallet is open");
        pause.release.notify_one();
        fx.engine.block_on(opens).unwrap().unwrap();
        assert_eq!(fx.lock_is_stored(), validated);
        assert_eq!(fx.total(), fx.change_value(), "verified {validated}");
        let fx = fx.reopen();
        assert_eq!(fx.lock_is_stored(), validated, "a start");
        assert_eq!(fx.total(), fx.change_value(), "a start");
    }
}

/// Under a ChainLock its lock says nothing more, and is not stored.
#[test]
fn a_lock_heard_after_the_payments_chain_lock_is_not_stored() {
    let fx = forked_out();
    let block = fx.block().expect("the payment is mined");
    super::own_spend_disk_tests::chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, block);
    fx.session.hub.settle_rereads();
    fx.lock_heard();
    assert!(!fx.lock_is_stored());
    fx.assert_change_counted("with both");
}

/// Where its note does not read, a payment out of its block goes by the lock that is
/// stored of it: only a verified one keeps Abandon from it.
#[test]
fn a_payment_whose_note_does_not_read_goes_by_its_stored_lock() {
    for stored in [None, Some(false), Some(true)] {
        let fx = forked_out();
        fx.truncate(TIP);
        eventually("the payment is marked", || fx.marked());
        if let Some(verified) = stored {
            fx.store_lock_row(verified);
        }
        fx.note_does_not_read();
        let fx = fx.reopen();
        if stored == Some(true) {
            fx.assert_stays_locked("a start");
            continue;
        }
        fx.assert_change_withheld("a start");
        assert!(!fx.listed_locked(), "{stored:?}: listed with a lock");
        assert!(fx.can_abandon(), "{stored:?}: Abandon is not offered");
        fx.try_abandon().expect("Abandon goes ahead");
        assert_eq!(fx.status(), Some(TxStatusKind::Abandoned));
        fx.scan_without_the_payment();
        eventually("the coin counts", || fx.total() == COIN);
        assert!(!fx.offered(), "{stored:?}: the change is offered");
        let fx = fx.reopen();
        assert_eq!(fx.status(), Some(TxStatusKind::Abandoned), "another start");
        assert_eq!(fx.total(), COIN, "another start: only the coin counts");
    }
}

/// A verified row whose lock names another payment says nothing of this one, and counts as
/// its lock all the same, whether the note reads or not.
#[test]
fn a_stored_lock_that_names_another_payment_keeps_the_payment_locked() {
    for note_reads in [true, false] {
        let fx = forked_out();
        fx.truncate(TIP);
        eventually("the payment is marked", || fx.marked());
        fx.store_row(fx.lock_of(fx.funded.txid()), true);
        if !note_reads {
            fx.note_does_not_read();
        }
        let fx = fx.reopen();
        fx.assert_stays_locked("a start");
    }
}

/// A block takes it after all: it counts once, as any payment, also after a start.
#[test]
fn a_payment_abandoned_out_of_its_block_counts_once_a_later_block_has_it() {
    let fx = forked_out();
    fx.truncate(TIP);
    eventually("the payment is marked", || fx.marked());
    fx.note_does_not_read();
    let fx = fx.reopen();
    fx.try_abandon().expect("Abandon goes ahead");
    fx.scan_without_the_payment();
    eventually("the coin counts", || fx.total() == COIN);
    mined(&fx.engine, &fx.session, fx.id, TIP + 2, vec![fx.p.clone()]);
    fx.session.hub.settle_rereads();
    eventually("it counts as sent", || fx.total() == fx.change_value());
    fx.assert_change_counted("in its block");
    wait_stored(&fx.session, fx.id, &[fx.p.txid()]);
    let fx = fx.reopen();
    fx.assert_change_counted("a start");
}
