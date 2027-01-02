//! An earlier payment that an asset lock spends from can't be abandoned while the
//! lock may still go out. Once Repair took the lock back, and the payment that did
//! so is settled, it can.

use super::*;
use crate::tx_actions::{ActivityRefusal, TxActionRefusal};

/// What the way back spends of the lock's two coins.
#[derive(Clone, Copy, PartialEq)]
enum Spends {
    /// The one of the wallet's settled payment.
    Settled,
    /// The one of the earlier payment.
    Earlier,
}

struct Fx {
    _dir: tempfile::TempDir,
    engine: Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    /// The unconfirmed payment the lock spends from.
    earlier: Transaction,
    /// The payment of one of the lock's coins back to the wallet, not seen yet.
    back: Transaction,
}

impl Fx {
    /// Repair stopped the lock.
    fn stopped(spends: Spends) -> Self {
        let (_dir, engine, session, id, paid) = wallet_funded_unmined();
        let (funded, _) = final_at_tip(&engine, &session, id, vec![paid]);
        let coin = |vout| OutPoint::new(funded[0].txid(), vout);
        let own = own_scripts(&engine, &session, id);
        let from = CoinSource::Outpoints(vec![coin(0), coin(1)]);
        let earlier = send(&engine, &session, id, from, COIN / 2, false);
        mempool(&engine, &session, id, &earlier);
        let change = super::super::own_spend_disk_tests::change_of(&earlier, &own);
        let kind = platform_wallet::AssetLockFundingType::AssetLockAddressTopUp;
        // Signed as an older version did: the library takes only final coins now.
        let from = CoinSource::Outpoints(vec![change, coin(2)]);
        let lock = send(&engine, &session, id, from, COIN, false);
        mempool(&engine, &session, id, &lock);
        wait_stored(&session, id, &[earlier.txid(), lock.txid()]);
        start_spv(&engine, &session);
        track(&engine, &session, id, &lock, kind);
        let coin = match spends {
            Spends::Settled => coin(2),
            Spends::Earlier => change,
        };
        let script = own.iter().next().unwrap().clone();
        let back = super::super::spend_of(coin, vec![(script, COIN / 4)]);
        let fx = Self {
            _dir,
            engine,
            session,
            id,
            earlier,
            back,
        };
        fx.assert_kept("the lock is pending");
        let (s, own) = (Arc::clone(&fx.session), BTreeSet::from([lock.txid()]));
        let spv = fx.session.manager().unwrap().spv_arc();
        let run = spv.run_session();
        let stopped = fx.session.on_runtime(async move {
            let manager = s.manager()?;
            (s.abandon_inner_funding(&manager, id, lock.txid(), &own, None, None)).await
        });
        assert_eq!(fx.engine.block_on(stopped).unwrap().len(), 1);
        eventually("a new client runs", || {
            spv.run_session() > run && spv.is_started()
        });
        drop(spv);
        rescanned(&fx.engine, &fx.session, id, vec![funded]);
        fx.assert_kept("only stopped");
        fx
    }

    fn refusal(&self) -> Option<ActivityRefusal> {
        let exits = self
            .session
            .activity_exits(self.id, self.earlier.txid(), true, 1);
        self.engine.block_on(exits).unwrap().unwrap().abandon
    }

    fn abandon(&self) -> Result<(), EngineError> {
        let pressed = self
            .session
            .abandon_transaction(self.id, self.earlier.txid());
        self.engine.block_on(pressed).map(drop)
    }

    /// The earlier payment is neither offered nor taken for Abandon.
    #[track_caller]
    fn assert_kept(&self, when: &str) {
        let funding = TxActionRefusal::PlatformFunding;
        assert_eq!(self.refusal(), Some(ActivityRefusal::Tx(funding)), "{when}");
        let pressed = self.abandon();
        assert!(
            matches!(pressed, Err(EngineError::TxActionRefused(r)) if r == funding),
            "{when}: {pressed:?}"
        );
    }

    /// The way back is in a block, which the headers have where `in_chain`.
    fn mine_back(&self, in_chain: bool) -> dashcore::BlockHash {
        let hash = block_with(vec![self.back.clone()]).block_hash();
        let other = block_with(vec![foreign()]).block_hash();
        let at = if in_chain { hash } else { other };
        header_chain(&self.session, &[(TIP + 1, at)]);
        let txs = vec![self.back.clone()];
        mined(&self.engine, &self.session, self.id, TIP + 1, txs);
        hash
    }
}

#[test]
fn an_earlier_payment_can_be_abandoned_once_the_way_back_is_settled() {
    let fx = Fx::stopped(Spends::Settled);
    mempool(&fx.engine, &fx.session, fx.id, &fx.back);
    fx.assert_kept("sent");
    let hash = fx.mine_back(true);
    fx.assert_kept("in a block");
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, hash);
    assert_eq!(fx.refusal(), None);
    fx.abandon().unwrap();
    let listed = fx.session.hub.history.get(&fx.id, &fx.earlier.txid());
    assert!(listed.unwrap().is_abandoned());
}

/// The way back needs the earlier payment then.
#[test]
fn an_earlier_payment_whose_coin_came_back_is_kept() {
    let fx = Fx::stopped(Spends::Earlier);
    mempool(&fx.engine, &fx.session, fx.id, &fx.back);
    fx.assert_kept("sent");
    super::super::sent_again_tests::lock_heard(&fx.session, &fx.back);
    super::super::instant_lock(&fx.engine, &fx.session, fx.id, &fx.back);
    assert!(fx.refusal().is_some());
    assert!(fx.abandon().is_err());
    let listed = fx.session.hub.history.get(&fx.id, &fx.earlier.txid());
    assert!(!listed.unwrap().is_abandoned());
}

/// The headers have another block in the place of the way back's.
#[test]
fn a_way_back_in_a_replaced_block_settles_nothing() {
    let fx = Fx::stopped(Spends::Settled);
    let hash = fx.mine_back(false);
    chain_lock(&fx.engine, &fx.session, fx.id, TIP + 1, hash);
    fx.assert_kept("its block is replaced");
}

/// A stored InstantSend lock of the way back counts only while it reads.
#[test]
fn a_way_back_whose_lock_does_not_read_settles_nothing() {
    let fx = Fx::stopped(Spends::Settled);
    mempool(&fx.engine, &fx.session, fx.id, &fx.back);
    wait_stored(&fx.session, fx.id, &[fx.back.txid()]);
    let db = fx.session.data_dir().join(crate::session::WALLET_DB_FILE);
    let db = rusqlite::Connection::open(db).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    let txid = dashcore::hashes::Hash::to_byte_array(fx.back.txid());
    let sql = "INSERT OR REPLACE INTO core_instant_locks \
               (wallet_id, txid, islock_blob, verified) VALUES (?1, ?2, ?3, 1)";
    let row = rusqlite::params![&fx.id.0[..], &txid[..], [0u8]];
    assert_eq!(db.execute(sql, row).unwrap(), 1);
    fx.assert_kept("its lock does not read");
}
