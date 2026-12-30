//! #268: a payment P of the wallet's coin A, unconfirmed and without change
//! (one with change goes when W's block is scanned, #170 case 3), and W, a
//! foreign spend of A paying only someone else, mined and ChainLocked. After a
//! restart between P and W, key-wallet holds no record of P, so W's block
//! does not sweep it; it only notes W's spend of A, and the ChainLock prunes
//! that note. P's claim on A is restored through platform-wallet's claim
//! mirror, so W's block is also stored as a durable block spend of A.
//! Removing or abandoning P then keeps A spent: neither counted, listed in
//! coin control nor offered, after a restart too, whether the ChainLock came
//! in the remove's session or a restart before it. The remove's rescan,
//! Reset chain data and a restore from the recovery phrase keep it so. A coin
//! whose only spender was the removed payment still comes back. Blocks reach
//! the wallet as dash-spv's filter scan hands them: only above its
//! checkpoint, and only when the block's BIP158 filter matches its scan
//! scripts. W's block matches through A's spent script alone.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use dashcore::bip158::{BlockFilter, FilterQuery};
use dashcore::{Address, Block, OutPoint, ScriptBuf, Transaction, TxIn, TxOut, Txid};
use platform_wallet::key_wallet_manager::WalletInterface;

use super::own_spend_disk_tests::{
    Accept, COIN, COINS, FUNDED_AT, TIP, chain_lock, coins, eventually, foreign, fresh_address,
    funding, prepare, send, spendable, wait_stored,
};
use super::{BIRTH, balances, block_with, elsewhere, engine_wallet, mempool, reopen};
use crate::send::{CoinSource, SendFailure};
use crate::session::NetworkSession;
use crate::{EngineError, WalletId};

/// The coinbase of the block at `height`, paying someone else.
fn coinbase(height: u32) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::null(),
            script_sig: ScriptBuf::from(height.to_le_bytes().to_vec()),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 500 * COIN,
            script_pubkey: elsewhere(),
        }],
        special_transaction_payload: None,
    }
}

/// The block at `height`: its coinbase, then `txs`.
fn block_at(height: u32, txs: &[Transaction]) -> Block {
    let mut all = vec![coinbase(height)];
    all.extend_from_slice(txs);
    block_with(all)
}

/// Installs the SPV client Remove unconfirmed, Abandon and a rescan need,
/// without its run loop.
fn start_spv(fx: &Fx) {
    let s = Arc::clone(&fx.session);
    (fx.engine)
        .block_on(fx.session.on_runtime(async move {
            let config = s.spv_config()?;
            let dir = std::path::Path::new(crate::session::SPV_DIR);
            crate::fsutil::create_owned_dir(s.data_dir(), dir)?;
            s.manager()?.spv().start(config).await?;
            Ok(())
        }))
        .unwrap();
}

/// The wallet's coins as the wallet store holds them.
fn stored_coins(session: &NetworkSession, id: WalletId) -> BTreeSet<OutPoint> {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let store = Arc::clone(&session.live().unwrap().store);
    let stored = store.load().unwrap();
    (stored.wallets.get(&id.0).into_iter())
        .flat_map(|w| w.wallet_info.accounts.all_funding_accounts())
        .flat_map(|a| a.utxos.keys().copied().collect::<Vec<_>>())
        .collect()
}

/// Whether the wallet store holds `txid`'s record.
fn records(session: &NetworkSession, id: WalletId, txid: Txid) -> bool {
    use platform_wallet::changeset::PlatformWalletPersistence;
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister
        .get_core_tx_record(id.0, &txid)
        .expect("read the core transaction record")
        .is_some()
}

#[derive(Clone, Copy, Debug)]
enum Removal {
    /// Tools ▸ Repair ▸ Remove unconfirmed transactions.
    Remove,
    Abandon,
}

/// Which of the three blocks (funding, empty, W's) a scan fetched.
const FUNDING_AND_W: [bool; 3] = [true, false, true];

struct Fx {
    _dir: tempfile::TempDir,
    engine: crate::Engine,
    session: Arc<NetworkSession>,
    id: WalletId,
    a: OutPoint,
    funded: Transaction,
    p: Transaction,
    w: Transaction,
}

impl Fx {
    fn reopen(mut self) -> Self {
        self.session = reopen(&self.engine, self.session);
        self
    }

    /// The chain: the funding block, a block of someone else's payment, and
    /// W's block.
    fn chain(&self) -> [(u32, Vec<Transaction>); 3] {
        [
            (FUNDED_AT, vec![self.funded.clone()]),
            (TIP, vec![foreign()]),
            (TIP + 1, vec![self.w.clone()]),
        ]
    }

    /// The BIP158 basic filter of `block`, with the scripts of the funding
    /// coins it spends (`spent_known`) or a foreign script in their place.
    fn filter(&self, block: &Block, spent_known: bool) -> BlockFilter {
        let prevouts: HashMap<OutPoint, ScriptBuf> = (self.funded.output.iter().enumerate())
            .map(|(v, o)| {
                (
                    OutPoint::new(self.funded.txid(), v as u32),
                    o.script_pubkey.clone(),
                )
            })
            .filter(|_| spent_known)
            .collect();
        BlockFilter::new_script_filter(block, |o| {
            Ok::<_, dashcore::bip158::Error>(prevouts.get(o).cloned().unwrap_or_else(elsewhere))
        })
        .unwrap()
    }

    /// Whether the loaded wallet's scan scripts match `filter` of `block`.
    fn matches(&self, block: &Block, filter: &BlockFilter) -> bool {
        let manager = self.session.manager().unwrap();
        let id = self.id;
        let (scripts, elements) = self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (
                wm.scan_script_pubkeys_for(&id.0),
                wm.monitored_filter_elements_for(&id.0),
            )
        });
        let mut query: FilterQuery = scripts.iter().map(|s| s.as_bytes()).collect();
        for element in &elements {
            query.push(element);
        }
        filter.match_any(&block.block_hash(), &query).unwrap()
    }

    /// key-wallet's filter checkpoint for the wallet.
    fn synced(&self) -> u32 {
        super::own_spend_disk_tests::synced(&self.engine, &self.session, self.id)
    }

    /// The outpoints key-wallet noted spent in a block, with its height.
    fn noted_spends(&self) -> std::collections::BTreeMap<OutPoint, u32> {
        let manager = self.session.manager().unwrap();
        let id = self.id;
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            let info = wm.get_wallet_info(&id.0).unwrap();
            info.core_wallet.observed_spent_outpoints().clone()
        })
    }

    /// The filter scan passes the block at `height` holding `txs`, as
    /// dash-spv does: a block at or below the checkpoint is skipped; above
    /// it, the block is fetched and processed only when its filter matches
    /// the wallet's scan scripts, and the checkpoint moves to `height`
    /// either way. Returns whether it was fetched.
    fn scan(&self, height: u32, txs: &[Transaction]) -> bool {
        if height <= self.synced() {
            return false;
        }
        let block = block_at(height, txs);
        let fetched = self.matches(&block, &self.filter(&block, true));
        let id = self.id;
        super::deliver(&self.engine, &self.session, id, move |wm| {
            Box::pin(async move {
                if fetched {
                    wm.process_block_for_wallets(
                        &block,
                        block.block_hash(),
                        height,
                        &BTreeSet::from([id.0]),
                    )
                    .await;
                }
                wm.update_wallet_synced_height(&id.0, height);
            })
        });
        fetched
    }

    /// [`Self::scan`] with no wallet event reaching the hub: the hub's
    /// scan state stays where it was.
    fn scan_unheard(&self, height: u32, txs: &[Transaction]) {
        let block = block_at(height, txs);
        let fetched = self.matches(&block, &self.filter(&block, true));
        let (id, manager) = (self.id, self.session.manager().unwrap());
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            if fetched {
                wm.process_block_for_wallets(
                    &block,
                    block.block_hash(),
                    height,
                    &BTreeSet::from([id.0]),
                )
                .await;
            }
            wm.update_wallet_synced_height(&id.0, height);
        });
    }

    /// The filter scan over [`Self::chain`]; which blocks it fetched.
    fn replay(&self) -> [bool; 3] {
        self.chain().map(|(height, txs)| self.scan(height, &txs))
    }

    fn held(&self) -> bool {
        coins(&self.engine, &self.session, self.id)
            .iter()
            .any(|(o, _)| *o == self.a)
    }

    fn listed(&self) -> bool {
        let filter = crate::CoinFilter {
            include_locked: true,
            ..Default::default()
        };
        (self.engine.block_on(self.session.utxos(self.id, filter)))
            .unwrap()
            .iter()
            .any(|c| c.outpoint == self.a)
    }

    fn total(&self) -> u64 {
        balances(&self.session, self.id).total
    }

    /// Prepares a payment of `amount` from `source`; its inputs.
    fn prepare(
        &self,
        source: CoinSource,
        amount: u64,
        subtract_fee: bool,
    ) -> Result<BTreeSet<OutPoint>, EngineError> {
        let (_draft, prepared) = prepare(
            &self.engine,
            &self.session,
            self.id,
            source,
            amount,
            subtract_fee,
            &Arc::new(Accept::default()),
        );
        prepared.map(|p| (p.summary().inputs.iter()).map(|i| i.outpoint).collect())
    }

    fn prepare_from_a(&self) -> Result<BTreeSet<OutPoint>, EngineError> {
        self.prepare(CoinSource::Outpoints(vec![self.a]), COIN / 2, false)
    }

    /// The funding coins other than A.
    fn others(&self) -> BTreeSet<OutPoint> {
        (1..COINS as u32)
            .map(|v| OutPoint::new(self.funded.txid(), v))
            .collect()
    }

    /// A stays spent after the remove: key-wallet does not hold it, the
    /// store neither holds it unspent nor forgets W's block spend of it, and
    /// it is not listed in coin control, counted or offered. The store keeps
    /// no record of W, which pays only someone else.
    fn assert_kept_spent(&self, state: &str) {
        assert!(!self.held(), "{state}: key-wallet holds A");
        assert!(
            !stored_coins(&self.session, self.id).contains(&self.a),
            "{state}: A is stored unspent"
        );
        assert_eq!(
            self.block_spender(),
            Some(self.w.txid()),
            "{state}: the store keeps W's block spend of A"
        );
        assert!(!self.listed(), "{state}: coin control lists A");
        assert_eq!(
            self.total(),
            (COINS as u64 - 1) * COIN,
            "{state}: A is counted"
        );
        assert!(
            !spendable(&self.engine, &self.session, self.id, self.a),
            "{state}: A is offered"
        );
        assert!(self.prepare_from_a().is_err(), "{state}: a payment from A");
        assert!(!records(&self.session, self.id, self.w.txid()));
    }

    /// The spender of A in a block the wallet store keeps.
    fn block_spender(&self) -> Option<Txid> {
        let persister = Arc::clone(&self.session.live().unwrap().persister);
        let spends = persister.block_spent_outpoints(&self.id.0).unwrap();
        spends.get(&self.a).map(|s| s.spender_txid)
    }

    /// A is spent by W, whose record the store holds: A is not held, not
    /// stored, not listed and not counted. A payment from A alone is refused
    /// as unavailable; automatic selection sees exactly the other coins, and
    /// a payment of all of them uses each of them and never A.
    fn assert_gone(&self, state: &str) {
        assert!(!self.held(), "{state}: A is held");
        wait_stored(&self.session, self.id, &[self.w.txid()]);
        eventually(&format!("{state}: A leaves the store"), || {
            !stored_coins(&self.session, self.id).contains(&self.a)
        });
        assert!(!self.listed(), "{state}: coin control lists A");
        let rest = (COINS as u64 - 1) * COIN;
        assert_eq!(self.total(), rest, "{state}: A is counted");
        assert!(
            !spendable(&self.engine, &self.session, self.id, self.a),
            "{state}: A is offered"
        );
        let from_a = self.prepare_from_a();
        assert!(
            matches!(
                from_a,
                Err(EngineError::Send(SendFailure::OutpointUnavailable(o))) if o == self.a
            ),
            "{state}: a payment from A alone: {from_a:?}"
        );
        let over = self.prepare(CoinSource::Any, rest + COIN / 2, false);
        assert!(
            matches!(
                over,
                Err(EngineError::Send(
                    SendFailure::AmountExceedsBalance { available }
                        | SendFailure::AmountWithFeeExceedsBalance { available, .. }
                )) if available == rest
            ),
            "{state}: a payment above the other coins: {over:?}"
        );
        let all = self.prepare(CoinSource::Any, rest, true);
        assert_eq!(
            all.as_ref().ok(),
            Some(&self.others()),
            "{state}: a payment of everything: {all:?}"
        );
    }
}

/// The wallet holds [`COINS`] coins of one DASH, A among them; it sends P
/// from A, unconfirmed, and Dash Wallet restarts. W, a foreign spend of A
/// paying only someone else, is mined and ChainLocked; with
/// `restart_after_lock` Dash Wallet restarts again. The user then removes
/// P `how`, and Dash Wallet restarts before the remove's rescan passes W's
/// block again. Returns that session.
fn removed_and_restarted(restart_after_lock: bool, how: Removal) -> Fx {
    let (dir, engine, session, id) = engine_wallet();
    let to: Vec<Address> = (0..COINS)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let funded = funding(7, &to, COIN);
    let a = OutPoint::new(funded.txid(), 0);
    let w = super::signed_by_wallet(
        &engine,
        &session,
        id,
        &to[0],
        super::spend_of(a, vec![(elsewhere(), COIN - 1_000)]),
    );
    let mut fx = Fx {
        _dir: dir,
        engine,
        session,
        id,
        a,
        funded,
        p: foreign(),
        w,
    };
    let [funding_block, other_block, w_block] = fx.chain();
    assert!(fx.scan(funding_block.0, &funding_block.1));
    assert!(!fx.scan(other_block.0, &other_block.1));
    fx.p = send(
        &fx.engine,
        &fx.session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN,
        true,
    );
    mempool(&fx.engine, &fx.session, id, &fx.p);
    wait_stored(&fx.session, id, &[fx.p.txid()]);
    let fx = fx.reopen();

    let block = block_at(w_block.0, &w_block.1);
    assert!(
        !fx.matches(&block, &fx.filter(&block, false)),
        "W's block matches only through A's spent script"
    );
    assert!(fx.scan(w_block.0, &w_block.1), "the scan fetches W's block");
    assert_eq!(
        fx.noted_spends().get(&a),
        Some(&(TIP + 1)),
        "key-wallet notes W's spend of A"
    );
    assert!(!fx.held(), "W's block spends A");
    assert!(
        (fx.session.hub.history.get(&id, &fx.p.txid())).is_some_and(|e| !e.abandoned),
        "P stays: key-wallet held no record of it to sweep"
    );
    chain_lock(&fx.engine, &fx.session, id, TIP + 1, block.block_hash());
    assert_eq!(
        fx.noted_spends().get(&a),
        None,
        "the ChainLock prunes the note"
    );
    let fx = if restart_after_lock { fx.reopen() } else { fx };
    start_spv(&fx);
    match how {
        Removal::Remove => assert_eq!(
            (fx.engine)
                .block_on(fx.session.drop_unconfirmed(Some(id)))
                .unwrap(),
            1
        ),
        Removal::Abandon => (fx.engine)
            .block_on(fx.session.abandon_transaction(id, fx.p.txid()))
            .unwrap(),
    }
    assert!(!fx.held(), "{how:?}: A stays out until the restart");
    let fx = fx.reopen();
    assert_eq!(
        fx.synced(),
        FUNDED_AT - 1,
        "the remove's rescan is owed from A's funding block"
    );
    fx
}

/// As [`removed_and_restarted`] with no W: P is the only spender of A.
fn removed_alone(how: Removal) -> Fx {
    let (dir, engine, session, id) = engine_wallet();
    let to: Vec<Address> = (0..COINS)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let funded = funding(7, &to, COIN);
    let a = OutPoint::new(funded.txid(), 0);
    let mut fx = Fx {
        _dir: dir,
        engine,
        session,
        id,
        a,
        funded,
        p: foreign(),
        w: foreign(),
    };
    let [funding_block, other_block, _] = fx.chain();
    assert!(fx.scan(funding_block.0, &funding_block.1));
    assert!(!fx.scan(other_block.0, &other_block.1));
    fx.p = send(
        &fx.engine,
        &fx.session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN,
        true,
    );
    mempool(&fx.engine, &fx.session, id, &fx.p);
    wait_stored(&fx.session, id, &[fx.p.txid()]);
    let fx = fx.reopen();
    start_spv(&fx);
    match how {
        Removal::Remove => assert_eq!(
            (fx.engine)
                .block_on(fx.session.drop_unconfirmed(Some(id)))
                .unwrap(),
            1
        ),
        Removal::Abandon => (fx.engine)
            .block_on(fx.session.abandon_transaction(id, fx.p.txid()))
            .unwrap(),
    }
    fx.reopen()
}

/// Every order of the story: the ChainLock in the remove's session or
/// before a restart, removed by Remove unconfirmed or Abandon.
fn each_story(check: impl Fn(Fx, &str)) {
    for restart_after_lock in [false, true] {
        for how in [Removal::Remove, Removal::Abandon] {
            let state = format!("{how:?}, restart after the lock: {restart_after_lock}");
            check(removed_and_restarted(restart_after_lock, how), &state);
        }
    }
}

/// After the restart A stays spent: the store kept W's block spend of A
/// past the ChainLock's prune, and the remove did not set A unspent. The
/// remove's rescan is still owed and resumes.
#[test]
fn a_removed_payment_keeps_a_coin_a_chain_locked_block_spent_spent_after_a_restart() {
    each_story(|fx, state| {
        fx.assert_kept_spent(state);
        assert!(
            fx.session.rescan_progress().unwrap().is_some(),
            "{state}: the remove's rescan resumes after the restart"
        );
    });
}

/// The remove's own rescan, resumed after the restart, fetches W's block
/// again; key-wallet then records W's spend of A, which the store keeps,
/// after another restart too. The user's Rescan from birth is refused
/// while it runs.
#[test]
fn the_removes_rescan_passing_the_spends_block_keeps_the_coin_spent() {
    each_story(|fx, state| {
        start_spv(&fx);
        assert!(
            matches!(
                (fx.engine).block_on(fx.session.rescan(crate::RescanFrom::WalletBirth)),
                Err(EngineError::RescanInProgress)
            ),
            "{state}: Rescan from birth is refused"
        );
        assert_eq!(fx.replay(), FUNDING_AND_W, "{state}");
        fx.assert_gone(&format!("{state}, the rescan done"));
        let fx = fx.reopen();
        fx.assert_gone(&format!("{state}, the rescan done, a restart"));
    });
}

/// Cancelling the remove's rescan puts the checkpoint back above W's
/// block, keeps sends refused as interrupted, and keeps A spent.
/// Rescan from birth then goes through: once its scan fetches W's block,
/// A is spent by W's record, after another restart too.
#[test]
fn rescan_from_birth_after_cancelling_the_removes_rescan_keeps_the_coin_spent() {
    each_story(|fx, state| {
        start_spv(&fx);
        assert!(fx.engine.block_on(fx.session.cancel_rescan()).unwrap());
        assert_eq!(fx.synced(), TIP + 1, "{state}: the cancel's checkpoint");
        assert_eq!(fx.replay(), [false; 3], "{state}, cancelled");
        fx.assert_kept_spent(&format!("{state}, cancelled"));
        (fx.engine)
            .block_on(fx.session.rescan(crate::RescanFrom::WalletBirth))
            .unwrap();
        assert_eq!(fx.synced(), BIRTH - 1, "{state}: the rescan's checkpoint");
        assert_eq!(fx.replay(), FUNDING_AND_W, "{state}");
        fx.assert_gone(&format!("{state}, rescanned from birth"));
        let fx = fx.reopen();
        fx.assert_gone(&format!("{state}, rescanned from birth, a restart"));
    });
}

/// Remove unconfirmed again finds nothing to remove and keeps A spent,
/// after another restart too, with the scan still below W's block.
#[test]
fn remove_unconfirmed_again_keeps_the_coin_spent() {
    let fx = removed_and_restarted(false, Removal::Remove);
    start_spv(&fx);
    assert_eq!(
        (fx.engine)
            .block_on(fx.session.drop_unconfirmed(Some(fx.id)))
            .unwrap(),
        0
    );
    assert_eq!(fx.synced(), FUNDED_AT - 1);
    fx.assert_kept_spent("removed again");
    let fx = fx.reopen();
    assert_eq!(fx.synced(), FUNDED_AT - 1);
    fx.assert_kept_spent("removed again, a restart");
}

/// Reset chain data on its own: the remove's rescan is cancelled first,
/// which puts the checkpoint back above W's block with A still spent;
/// Reset then lowers it below the wallet's birth, and once the scan it owes
/// fetches W's block, A is spent by W's record, after another restart too.
#[test]
fn reset_chain_data_keeps_the_coin_spent() {
    let fx = removed_and_restarted(false, Removal::Remove);
    assert!(fx.engine.block_on(fx.session.cancel_rescan()).unwrap());
    assert_eq!(fx.synced(), TIP + 1, "the cancel's checkpoint");
    assert_eq!(fx.replay(), [false; 3], "cancelled");
    fx.assert_kept_spent("cancelled");
    fx.engine.block_on(fx.session.reset_chain_data()).unwrap();
    assert_eq!(fx.synced(), BIRTH - 1, "Reset rewinds below the birth");
    assert!(!fx.held(), "reset, not scanned yet: key-wallet holds A");
    assert!(!fx.listed(), "reset, not scanned yet: coin control lists A");
    assert_eq!(fx.replay(), FUNDING_AND_W);
    fx.assert_gone("reset");
    let fx = fx.reopen();
    fx.assert_gone("reset, a restart");
}

/// Removing the wallet and restoring it from its recovery phrase: the
/// restore's scan fetches W's block, and A is spent, after a restart too.
#[test]
fn restoring_the_wallet_keeps_the_coin_spent() {
    let fx = removed_and_restarted(false, Removal::Remove);
    let wipe = (fx.session.vault())
        .authorize(
            dw_vault::GrantPurpose::Wipe,
            Some(&fx.id.0),
            dw_vault::Credential::None,
        )
        .unwrap()
        .id;
    (fx.engine)
        .block_on(fx.session.remove_wallet(fx.id, wipe))
        .unwrap();
    let mut fx = fx.reopen();
    fx.id = (fx.engine)
        .block_on(fx.session.import_wallet(
            zeroize::Zeroizing::new(super::PHRASE.to_vec()),
            zeroize::Zeroizing::new(Vec::new()),
            crate::ImportOptions {
                birth_height: Some(BIRTH),
                ..Default::default()
            },
        ))
        .unwrap();
    assert_eq!(fx.synced(), BIRTH - 1);
    assert_eq!(fx.replay(), FUNDING_AND_W);
    fx.assert_gone("restored");
    let fx = fx.reopen();
    fx.assert_gone("restored, a restart");
}

/// Without a restart between P and W, key-wallet still holds P's record,
/// and W's block sweeps it at once: nothing is left to remove, and A stays
/// spent after a restart.
#[test]
fn a_payment_beaten_in_its_own_session_goes_with_the_block_and_its_coin_stays_spent() {
    let (dir, engine, session, id) = engine_wallet();
    let to: Vec<Address> = (0..COINS)
        .map(|_| fresh_address(&engine, &session, id))
        .collect();
    let funded = funding(7, &to, COIN);
    let a = OutPoint::new(funded.txid(), 0);
    let w = super::signed_by_wallet(
        &engine,
        &session,
        id,
        &to[0],
        super::spend_of(a, vec![(elsewhere(), COIN - 1_000)]),
    );
    let mut fx = Fx {
        _dir: dir,
        engine,
        session,
        id,
        a,
        funded,
        p: foreign(),
        w,
    };
    let [funding_block, other_block, w_block] = fx.chain();
    assert!(fx.scan(funding_block.0, &funding_block.1));
    assert!(!fx.scan(other_block.0, &other_block.1));
    fx.p = send(
        &fx.engine,
        &fx.session,
        id,
        CoinSource::Outpoints(vec![a]),
        COIN / 2,
        false,
    );
    mempool(&fx.engine, &fx.session, id, &fx.p);
    wait_stored(&fx.session, id, &[fx.p.txid()]);
    assert!(fx.scan(w_block.0, &w_block.1));
    assert!(fx.session.hub.history.get(&id, &fx.p.txid()).is_none());
    let hash = block_at(w_block.0, &w_block.1).block_hash();
    chain_lock(&fx.engine, &fx.session, id, TIP + 1, hash);
    start_spv(&fx);
    assert_eq!(
        (fx.engine)
            .block_on(fx.session.drop_unconfirmed(Some(id)))
            .unwrap(),
        0
    );
    let fx = fx.reopen();
    assert!(!fx.held(), "A stays spent");
    assert!(!fx.listed());
    assert_eq!(fx.total(), (COINS as u64 - 1) * COIN);
}

/// #1307: the remove's rescan, resumed on the wallet's load, scans its
/// blocks back past the height it had reached before the load shows it as
/// a rescan. A counts and is offered then, with no later block.
#[test]
fn a_coin_only_the_removed_payment_spent_comes_back_at_the_end_of_its_rescan() {
    for how in [Removal::Remove, Removal::Abandon] {
        let fx = removed_alone(how);
        start_spv(&fx);
        eventually(&format!("{how:?}: the remove's batch is done"), || {
            !fx.session.hub.abandon_batch_pending(&fx.id)
        });
        (fx.engine)
            .block_on(fx.session.unload_wallet(fx.id))
            .unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        *fx.session.hub.pause_publish.lock().unwrap() = Some(Arc::clone(&pause));
        let load = {
            let (s, id) = (Arc::clone(&fx.session), fx.id);
            fx.session.rt.spawn(async move { s.load_wallet(id).await })
        };
        eventually(&format!("{how:?}: the resume's pause"), || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        assert!(fx.synced() < FUNDED_AT, "{how:?}: the resume rewound");
        assert_eq!(fx.replay(), [true, false, false], "{how:?}");
        pause.release.notify_one();
        fx.engine.block_on(load).unwrap().unwrap();
        let all = COINS as u64 * COIN;
        eventually(&format!("{how:?}: A counts with no later block"), || {
            fx.total() == all
        });
        assert!(fx.listed(), "{how:?}: coin control lists A");
        assert!(
            spendable(&fx.engine, &fx.session, fx.id, fx.a),
            "{how:?}: A is offered"
        );
    }
}

/// #1351: the resumed replay's scan reaches its target before the replay
/// is published, and the hub hears none of its heights, so the resume
/// itself settles nothing. The refresh that follows every resume (the
/// load's here, the open's alike) reads key-wallet's synced height into
/// the hub and settles the hold: A counts once the load is done, with no
/// later event.
#[test]
fn a_resumed_replay_already_back_unheard_is_settled_by_the_refresh_after_the_resume() {
    for how in [Removal::Remove, Removal::Abandon] {
        let fx = removed_alone(how);
        start_spv(&fx);
        eventually(&format!("{how:?}: the remove's batch is done"), || {
            !fx.session.hub.abandon_batch_pending(&fx.id)
        });
        (fx.engine)
            .block_on(fx.session.unload_wallet(fx.id))
            .unwrap();
        let pause = Arc::new(crate::coins::TestPause::default());
        *fx.session.hub.pause_publish.lock().unwrap() = Some(Arc::clone(&pause));
        let load = {
            let (s, id) = (Arc::clone(&fx.session), fx.id);
            fx.session.rt.spawn(async move { s.load_wallet(id).await })
        };
        eventually(&format!("{how:?}: the resume's pause"), || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        assert!(fx.synced() < FUNDED_AT, "{how:?}: the resume rewound");
        for (height, txs) in fx.chain() {
            fx.scan_unheard(height, &txs);
        }
        pause.release.notify_one();
        fx.engine.block_on(load).unwrap().unwrap();
        let all = COINS as u64 * COIN;
        eventually(&format!("{how:?}: A counts with no event"), || {
            fx.total() == all
        });
        assert!(fx.listed(), "{how:?}: coin control lists A");
        assert!(
            spendable(&fx.engine, &fx.session, fx.id, fx.a),
            "{how:?}: A is offered"
        );
    }
}

/// A coin whose only spender was the removed payment still comes back: no
/// block spent A, so nothing keeps it spent. Once the remove's rescan has
/// passed the blocks the scan had reached, A counts and a payment can use
/// it, after another restart too.
#[test]
fn a_coin_only_the_removed_payment_spent_comes_back() {
    for how in [Removal::Remove, Removal::Abandon] {
        let fx = removed_alone(how);
        start_spv(&fx);
        assert_eq!(fx.block_spender(), None, "{how:?}: no block spent A");
        eventually(&format!("{how:?}: the remove's batch is done"), || {
            !fx.session.hub.abandon_batch_pending(&fx.id)
        });
        eventually(&format!("{how:?}: the remove's rescan is resumed"), || {
            fx.synced() < FUNDED_AT
        });
        assert_eq!(fx.replay(), [true, false, false], "{how:?}");
        let all = COINS as u64 * COIN;
        // Each block the scan reaches settles the hold again, as the
        // network's next blocks do.
        let mut next = TIP + 2;
        eventually(
            &format!("{how:?}: A counts once its rescan is back"),
            || {
                if fx.total() == all {
                    return true;
                }
                fx.scan(next, &[foreign()]);
                next += 1;
                false
            },
        );
        assert!(fx.held(), "{how:?}: key-wallet holds A");
        assert!(fx.listed(), "{how:?}: coin control lists A");
        assert!(
            spendable(&fx.engine, &fx.session, fx.id, fx.a),
            "{how:?}: A is offered"
        );
        let fx = fx.reopen();
        assert_eq!(fx.total(), all, "{how:?}, a restart: A counts");
        assert!(
            spendable(&fx.engine, &fx.session, fx.id, fx.a),
            "{how:?}, a restart: A is offered"
        );
    }
}
