//! Coins that are free again are back in the open wallet as a start has them, once and only if
//! nothing uses them.

#[path = "freed_coin_heights_tests.rs"]
mod freed_coin_heights_tests;
#[path = "freed_coins_tests.rs"]
mod freed_coins_tests;
#[path = "library_rules_tests.rs"]
mod library_rules_tests;

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use key_wallet::Utxo;
use key_wallet::wallet::managed_wallet_info::ManagedWalletInfo;
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

use super::super::own_spend_disk_tests::{rival, spendable_for};
use super::other_coins_tests::{DENOM, coinjoin_address, found_now};
use super::*;
use crate::returned_coins::{Returned, Watched};
use crate::send::SpendOwner;

/// A wallet that found its coins in this session, final since: no scan gives them again.
fn with_final_coins() -> Wallet {
    let wallet = found_now(COIN, |engine, session, id, _| {
        fresh_address(engine, session, id)
    });
    wallet.chain_locked();
    wallet.settled();
    wallet.another_block();
    wallet
}

impl Wallet {
    /// The blocks up to the tip are read in one go, the last of them final already or not.
    pub(super) fn reads_in_one_go(&self, is_final: bool) {
        let (session, to) = (self.session(), self.tip.get());
        let block = |height| (height, super::super::block_with(self.block(height)));
        let chain: Vec<_> = (FUNDED_AT..=to)
            .map(|height| (height, block(height).1.block_hash()))
            .collect();
        header_chain(&session, &chain);
        let from = synced(&self.engine, &session, self.id) + 1;
        let blocks: Vec<_> = (from..=to).map(block).collect();
        let id = self.id;
        super::super::deliver(&self.engine, &session, id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                let Some((height, last)) = blocks.last() else {
                    return;
                };
                if is_final {
                    wm.apply_chain_lock(dashcore::ChainLock {
                        block_height: *height,
                        block_hash: last.block_hash(),
                        signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                    });
                }
                for (height, block) in &blocks {
                    let wallets = std::collections::BTreeSet::from([id.0]);
                    wm.process_block_for_wallets(block, block.block_hash(), *height, &wallets)
                        .await;
                }
                wm.update_wallet_synced_height(&id.0, *height);
            })
        });
    }

    /// A payment of `coin`, one of the three, that leaves the wallet nothing.
    fn leaves_nothing(&self, coin: OutPoint) -> Transaction {
        let owner = &self.funded.output[coin.vout as usize].script_pubkey;
        let owner = dashcore::Address::from_script(owner, dashcore::Network::Regtest).unwrap();
        let outputs = vec![(super::super::elsewhere(), COIN - 1_000)];
        let tx = super::super::spend_of(coin, outputs);
        super::super::signed_by_wallet(&self.engine, &self.session(), self.id, &owner, tx)
    }

    /// The wallet opened anew from what is stored now.
    fn stored(&self) -> Self {
        let dir = tempfile::tempdir().unwrap();
        dw_testutil::copy_dir(&self._dir.path().join("data"), &dir.path().join("data"));
        let (engine, session) = super::super::scanned_block_tests::opened_again(dir.path());
        Self {
            _dir: dir,
            engine,
            session: RefCell::new(Some(session)),
            id: self.id,
            coins: self.coins,
            funded: self.funded.clone(),
            tip: self.tip.clone(),
            mined: self.mined.clone(),
        }
    }

    pub(super) fn with_core<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut ManagedWalletInfo) -> T + Send + 'static,
    ) -> T {
        let (session, id) = (self.session(), self.id);
        let manager = session.manager().unwrap();
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let core = &mut wm.get_wallet_info_mut(&id.0).unwrap().core_wallet;
            let out = f(core);
            core.update_balance();
            session.hub.publish_core_balance(id, core);
            out
        })
    }

    /// The open wallet is without `coins`, which its store has.
    fn lacks(&self, coins: &[OutPoint]) {
        let gone: BTreeSet<OutPoint> = coins.iter().copied().collect();
        self.with_core(move |core| {
            for account in core.accounts.all_funding_accounts_mut() {
                account.utxos.retain(|coin, _| !gone.contains(coin));
            }
        });
    }

    pub(super) fn held(&self, coin: OutPoint) -> Option<Utxo> {
        self.with_core(move |core| {
            (core.accounts.all_funding_accounts().into_iter())
                .find_map(|a| a.utxos.get(&coin).cloned())
        })
    }

    fn free_again(&self, coins: &[OutPoint]) {
        let coins = coins.iter().copied().collect();
        let returned = Returned::of(coins, BTreeSet::new(), Some(Watched::to(self.tip.get())));
        self.session().hub.note_returned(self.id, returned);
        self.settled();
    }

    fn another_block(&self) {
        self.tip.set(self.tip.get() + 1);
        self.scan();
        self.settled();
    }

    fn rescans_from(&self, from: u32) {
        let (session, id) = (self.session(), self.id);
        let s = Arc::clone(&session);
        let rescan =
            session.on_runtime(async move { s.start_rescan(vec![id], from, move |_| from).await });
        self.engine.block_on(rescan).unwrap();
    }

    fn rescan_runs(&self) -> bool {
        self.session().rescan_progress().unwrap().is_some()
    }

    fn total(&self) -> u64 {
        balances(&self.session(), self.id).total
    }
}

/// `coin` is back in `wallet` as it was and as a start has it.
fn back_as_at_a_start(wallet: &Wallet, coin: OutPoint) {
    let (before, figures) = (wallet.held(coin).unwrap(), wallet.figures());
    wallet.lacks(&[coin]);
    assert_eq!(wallet.held(coin), None);
    wallet.free_again(&[coin]);
    let back = wallet.held(coin).expect("the coin is back");
    assert_eq!(back, before, "its marks");
    assert_eq!(wallet.figures(), figures);
    wallet.restart();
    let started = wallet.held(coin).unwrap();
    assert_eq!(
        (started.is_locked, started.is_confirmed, started.height),
        (back.is_locked, back.is_confirmed, back.height)
    );
    assert_eq!(wallet.figures(), figures, "a start");
}

#[test]
fn a_coin_that_is_free_again_is_back() {
    let wallet = Wallet::new();
    back_as_at_a_start(&wallet, wallet.coins[0]);
}

#[test]
fn a_coin_the_person_locked_is_back_locked() {
    let wallet = Wallet::new();
    let session = wallet.session();
    let lock = session.lock_outpoints(wallet.id, vec![wallet.coins[0]]);
    wallet.engine.block_on(lock).unwrap();
    drop(session);
    back_as_at_a_start(&wallet, wallet.coins[0]);
    assert!(!spendable(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        wallet.coins[0]
    ));
}

/// A masternode's collateral.
#[test]
fn a_collateral_is_back_locked() {
    let wallet = Wallet::new();
    let coin = wallet.coins[0];
    wallet.with_core(move |core| core.lock_outpoint(coin));
    assert!(wallet.held(coin).unwrap().is_locked);
    wallet.lacks(&[coin]);
    wallet.free_again(&[coin]);
    assert!(wallet.held(coin).unwrap().is_locked);
    assert_eq!(wallet.figures().total, 3 * COIN);
    assert!(!spendable(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        coin
    ));
}

#[test]
fn a_mixed_coin_is_back_in_its_account() {
    let wallet = found_now(DENOM, coinjoin_address);
    wallet.restart();
    back_as_at_a_start(&wallet, wallet.coins[0]);
}

/// A mining reward that is not ripe. Not compared with a start, which doesn't know yet that it
/// is one.
#[test]
fn a_reward_is_back_and_waits() {
    let wallet = Wallet::new();
    let to = fresh_address(&wallet.engine, &wallet.session(), wallet.id);
    let mut reward = funding(9, std::slice::from_ref(&to), COIN);
    reward.input[0].previous_output = OutPoint::null();
    wallet.in_the_next_block(&reward);
    wallet.scan();
    wallet.settled();
    let coin = OutPoint::new(reward.txid(), 0);
    let (before, figures) = (wallet.held(coin).unwrap(), wallet.figures());
    assert!(before.is_coinbase);
    wallet.lacks(&[coin]);
    wallet.free_again(&[coin]);
    assert_eq!(wallet.held(coin), Some(before));
    assert_eq!(wallet.figures(), figures);
}

/// Each coin is back once, however often it is named, and one the wallet has stays as it is.
#[test]
fn a_coin_is_back_once() {
    let wallet = Wallet::new();
    let figures = wallet.figures();
    wallet.lacks(&wallet.coins[..1]);
    wallet.free_again(&wallet.coins);
    assert_eq!(wallet.figures(), figures);
    wallet.free_again(&wallet.coins);
    wallet.another_block();
    wallet.chain_locked();
    wallet.settled();
    assert_eq!(wallet.figures(), figures);
    assert_eq!(wallet.session().hub.returned_coins(&wallet.id), None);
}

/// Another payment of it is in a later block.
#[test]
fn a_coin_that_is_back_goes_with_the_block_that_spends_it() {
    let wallet = Wallet::new();
    wallet.lacks(&wallet.coins[..1]);
    wallet.free_again(&wallet.coins[..1]);
    assert_eq!(wallet.total(), 3 * COIN);
    let other = rival(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        &wallet.funded,
        0,
    );
    wallet.in_the_next_block(&other);
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.held(wallet.coins[0]), None);
    assert_eq!(wallet.total(), 2 * COIN + COIN / 2 - 1_000);
}

/// What uses a coin keeps it out, and lets it back in once it is over.
#[test]
fn a_coin_in_use_stays_out() {
    let wallet = Wallet::new();
    let (session, id, coin) = (wallet.session(), wallet.id, wallet.coins[0]);
    let out = |what: &str| {
        let returned = Returned::of(
            BTreeSet::from([coin]),
            BTreeSet::new(),
            Some(Watched::to(u32::MAX)),
        );
        session.hub.note_returned(id, returned);
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        assert!(session.hub.returned_coins(&id).is_some(), "{what}");
        assert_eq!(wallet.held(coin), None, "{what}");
    };
    let back = |what: &str| {
        wallet.another_block();
        assert!(wallet.held(coin).is_some(), "{what} is over");
        assert_eq!(wallet.total(), 3 * COIN, "{what} is over");
    };
    let txid = wallet.funded.txid();
    for owner in [
        SpendOwner::Device(txid),
        SpendOwner::Tx(txid),
        SpendOwner::mixing_session(),
    ] {
        wallet.lacks(&[coin]);
        session.spends.reserve(id, owner, [coin]);
        out(&format!("{owner:?}"));
        session.spends.release(&id, owner);
        back(&format!("{owner:?}"));
    }

    wallet.lacks(&[coin]);
    let scope = id.to_string();
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let row = dw_appdb::MasternodeOpRow {
        id: "op-1".into(),
        kind: "registration".into(),
        terms: "{}".into(),
        request: "{}".into(),
        unsigned_tx: Some(vec![1]),
        sign_address: None,
        sign_message: None,
        fee_inputs: format!("[\"{coin}\"]"),
        signed_tx: None,
        txid: None,
        pro_tx_hash: None,
        locked_collateral: false,
        fee: 7,
        created_at: 1,
        signed_at: None,
        sent_at: None,
        last_error: None,
    };
    appdb
        .insert_masternode_op_durable(&scope, &row, &[], 1)
        .unwrap();
    out("a masternode's transaction");
    assert!(appdb.delete_unsent_masternode_op(&scope, &row.id).unwrap());
    back("a masternode's transaction");

    wallet.lacks(&[coin]);
    let other = rival(&wallet.engine, &session, id, &wallet.funded, 0);
    let sweep = crate::coinjoin::SweepOut { tx: other.clone() };
    let local = dw_appdb::local_scope(&scope);
    appdb
        .set_setting(&local, &sweep.key(), Some(&sweep.value()))
        .unwrap();
    out("a payment to another balance");
    appdb.set_setting(&local, &sweep.key(), None).unwrap();
    back("a payment to another balance");

    wallet.lacks(&[coin]);
    mempool(&wallet.engine, &session, id, &other);
    out("another payment that is heard of");
}

/// A review that is open keeps its coins and figures, and is sent as it was approved.
#[test]
fn an_open_review_stays_as_it_is() {
    let wallet = Wallet::new();
    wallet.lacks(&wallet.coins[..1]);
    let net = Arc::new(Net {
        ends: Handed::Over,
        locks: false,
        unread: false,
        session: Arc::downgrade(&wallet.session()),
        wallet: wallet.id,
        seen: Mutex::default(),
    });
    let (draft, prepared) = wallet.prepared(&net, CoinSource::Any, COIN / 2, false, None);
    let shown = format!("{:?}", prepared.summary());
    wallet.free_again(&wallet.coins[..1]);
    assert!(wallet.held(wallet.coins[0]).is_some());
    assert_eq!(format!("{:?}", prepared.summary()), shown);
    let sent = wallet
        .engine
        .block_on(draft.broadcast(Arc::clone(&prepared)));
    assert_eq!(sent.unwrap().txid, prepared.summary().txid);
    assert!(
        prepared
            .summary()
            .inputs
            .iter()
            .all(|i| i.outpoint != wallet.coins[0])
    );
}

/// The store is behind, or does not read: the coin is out, and comes at a later event. Home's
/// Dash has it once that takes longer, and Send doesn't.
#[test]
fn a_coin_waits_for_the_store() {
    let wallet = Wallet::new();
    let (session, coin) = (wallet.session(), wallet.coins[0]);
    let most = || {
        let most = session.max_spendable(wallet.id, CoinSource::Any, FeeMode::PerKb(1_000));
        wallet.engine.block_on(most).unwrap()
    };
    let (sent, seen) = wallet.send(
        CoinSource::Outpoints(vec![coin]),
        COIN,
        true,
        Handed::Over,
        None,
    );
    sent.unwrap();
    let paid = seen[0].0.clone();
    mempool(&wallet.engine, &session, wallet.id, &paid);
    wait_stored(&session, wallet.id, &[paid.txid()]);
    abandon(&wallet.engine, &session, wallet.id, paid.txid());
    wallet.scan();
    wallet.settled();
    wallet.lacks(&[coin]);
    session.hub.returned_unread.store(true, Ordering::SeqCst);
    wallet.free_again(&[coin]);
    assert_eq!(wallet.held(coin), None);
    assert_eq!((wallet.total(), most()), (3 * COIN, 2 * COIN));
    for _ in 0..12 {
        session.hub.look_for_returned(wallet.id);
        wallet.settled();
    }
    assert_eq!(wallet.held(coin), None);
    assert_eq!((wallet.total(), most()), (3 * COIN, 2 * COIN));
    wallet.another_block();
    assert_eq!(wallet.held(coin), None);
    assert_eq!(
        (wallet.total(), most()),
        (2 * COIN, 2 * COIN),
        "not for sure"
    );
    session.hub.returned_unread.store(false, Ordering::SeqCst);
    wallet.another_block();
    assert!(wallet.held(coin).is_some());
    assert_eq!((wallet.total(), most()), (3 * COIN, 3 * COIN));
}

#[test]
fn a_start_has_the_coin_when_the_store_never_told() {
    let wallet = Wallet::new();
    wallet.lacks(&wallet.coins[..1]);
    let session = wallet.session();
    session.hub.returned_unread.store(true, Ordering::SeqCst);
    drop(session);
    wallet.free_again(&wallet.coins[..1]);
    assert_eq!(wallet.held(wallet.coins[0]), None);
    wallet.restart();
    assert_eq!(wallet.figures().total, 3 * COIN);
}

/// The store of what frees the coin comes late: nothing is taken from it before.
#[test]
fn a_coin_waits_until_what_frees_it_is_stored() {
    let wallet = Wallet::new();
    let source = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    let (sent, seen) = wallet.send(source, COIN + COIN / 2, false, Handed::Over, None);
    sent.unwrap();
    let session = wallet.session();
    mempool(&wallet.engine, &session, wallet.id, &seen[0].0);
    wait_stored(&session, wallet.id, &[seen[0].0.txid()]);
    let taken = seen[0].0.input[0].previous_output.vout;
    let other = rival(&wallet.engine, &session, wallet.id, &wallet.funded, taken);
    let free = (wallet.coins[..2].iter())
        .find(|c| c.vout != taken)
        .copied();
    let barriers = Arc::new((std::sync::Barrier::new(2), std::sync::Barrier::new(2)));
    *session.live().unwrap().store.hold_store.lock().unwrap() = Some((
        Box::new(|c| c.core.as_ref().is_some_and(|c| !c.sweeps.is_empty())),
        Arc::clone(&barriers),
    ));
    wallet.in_the_next_block(&other);
    wallet.scan();
    barriers.0.wait();
    super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
    assert!(session.hub.returned_coins(&wallet.id).is_some());
    assert_eq!(wallet.held(free.unwrap()), None);
    barriers.1.wait();
    wallet.settled();
    assert!(wallet.held(free.unwrap()).is_some());
    assert_eq!(wallet.total(), 2 * COIN + COIN / 2 - 1_000);
}

/// A rescan from the first block brings what the store has and the wallet lacks, and sending
/// waits until then.
#[test]
fn a_rescan_brings_the_coins_back() {
    for restarted in [false, true] {
        let wallet = with_final_coins();
        let figures = wallet.figures();
        wallet.lacks(&wallet.coins);
        wallet.rescans_from(FUNDED_AT);
        if restarted {
            wallet.restart();
        }
        wallet.scan();
        wallet.settled();
        assert!(!wallet.rescan_runs(), "restarted {restarted}");
        assert_eq!(wallet.figures(), figures, "restarted {restarted}");
    }
}

/// Older coins are not touched by a rescan from a later block.
#[test]
fn a_rescan_from_a_later_block_leaves_older_coins() {
    let wallet = with_final_coins();
    wallet.lacks(&wallet.coins[..1]);
    wallet.rescans_from(FUNDED_AT + 2);
    wallet.scan();
    wallet.settled();
    assert!(!wallet.rescan_runs());
    assert_eq!(wallet.total(), 2 * COIN);
    wallet.rescans_from(FUNDED_AT);
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.total(), 3 * COIN);
}

/// Nor does it show one, or let any be sent, until a rescan is through.
#[test]
fn a_cancelled_rescan_brings_nothing() {
    let wallet = with_final_coins();
    wallet.lacks(&wallet.coins[..1]);
    wallet.rescans_from(FUNDED_AT);
    let session = wallet.session();
    assert!(wallet.engine.block_on(session.cancel_rescan()).unwrap());
    wallet.another_block();
    assert_eq!(wallet.total(), 2 * COIN);
    for coin in &wallet.coins[..2] {
        assert!(!spendable(&wallet.engine, &session, wallet.id, *coin));
    }
    wallet.rescans_from(FUNDED_AT);
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.total(), 3 * COIN);
}

/// The store does not read when the rescan starts: that runs all the same, and the next one
/// brings the coins.
#[test]
fn a_rescan_runs_without_the_store() {
    let wallet = with_final_coins();
    wallet.lacks(&wallet.coins[..1]);
    let session = wallet.session();
    for (unread, total) in [(true, 2 * COIN), (false, 3 * COIN)] {
        session.hub.returned_unread.store(unread, Ordering::SeqCst);
        wallet.rescans_from(FUNDED_AT);
        assert!(wallet.rescan_runs());
        wallet.scan();
        wallet.settled();
        assert!(!wallet.rescan_runs());
        assert_eq!(wallet.total(), total);
        assert!(spendable(
            &wallet.engine,
            &session,
            wallet.id,
            wallet.coins[1]
        ));
    }
}

/// How the wallet gets a coin of a payment again.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// Another payment of its first coin is in a block, or only locked.
    Mined,
    Locked,
    Abandoned,
    SentAgain,
}

const WAYS: [Way; 4] = [Way::Mined, Way::Locked, Way::Abandoned, Way::SentAgain];

/// A payment of two coins, `way`, and another one of its second coin that leaves the wallet
/// nothing. Returns that one, in no block yet.
fn second_coin_goes(way: Way) -> (Wallet, Transaction) {
    let wallet = with_final_coins();
    let (engine, id) = (&wallet.engine, wallet.id);
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    if way == Way::Mined || way == Way::Locked {
        wallet.restart();
    }
    if way == Way::SentAgain {
        wallet.abandoned(two.clone(), 2 * COIN, true, None);
        wallet.restart();
    }
    let paid = wallet.out_again(two, 2 * COIN, true, way == Way::SentAgain);
    let gone = wallet.leaves_nothing(wallet.coins[1]);
    let other = rival(engine, &wallet.session(), id, &wallet.funded, 0);
    match way {
        Way::Mined => wallet.in_the_next_block(&other),
        Way::Locked => {
            mempool(engine, &wallet.session(), id, &other);
            wallet.hear_a_lock(&other);
        }
        Way::Abandoned | Way::SentAgain => {
            if way == Way::Abandoned {
                wait_stored(&wallet.session(), id, &[paid.txid()]);
            }
            abandon(engine, &wallet.session(), id, paid.txid());
        }
    }
    (wallet, gone)
}

/// A coin that goes in a later block stays out, when the wallet reads that block with the others
/// in one go, and after a start.
#[test]
fn a_coin_that_goes_in_a_later_block_stays_out() {
    for way in WAYS {
        for (later, is_final) in [(0, true), (2, true), (0, false), (2, false)] {
            let (wallet, gone) = second_coin_goes(way);
            for _ in 0..later {
                wallet.tip.set(wallet.tip.get() + 1);
            }
            wallet.in_the_next_block(&gone);
            wallet.tip.set(wallet.tip.get() + 1);
            wallet.reads_in_one_go(is_final);
            wallet.settled();
            let case = format!("{way:?}, {later} blocks later, final {is_final}");
            let coins = [wallet.figures(), {
                wallet.restart();
                wallet.figures()
            }];
            for (figures, open) in coins.into_iter().zip([true, false]) {
                assert!(!figures.coins.contains(&wallet.coins[1]), "{case}");
                let first = match way {
                    Way::Mined => COIN / 2 - 1_000,
                    Way::Locked => COIN / 2 - 1_000,
                    // The one sent again goes with a final block only, or a start.
                    Way::SentAgain if open && !is_final => 0,
                    Way::Abandoned | Way::SentAgain => COIN,
                };
                assert_eq!(figures.total, COIN + first, "{case}: {figures:?}");
            }
        }
    }
}

/// The wallet reads another block before it looks: that counts as read.
#[test]
fn a_coin_that_goes_before_the_wallet_looks_stays_out() {
    let (wallet, gone) = second_coin_goes(Way::Mined);
    let session = wallet.session();
    session.hub.returned_unread.store(true, Ordering::SeqCst);
    wallet.scan();
    super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
    wallet.in_the_next_block(&gone);
    wallet.scan();
    wallet.chain_locked();
    super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
    session.hub.returned_unread.store(false, Ordering::SeqCst);
    wallet.another_block();
    assert!(!wallet.figures().coins.contains(&wallet.coins[1]));
    assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000);
}

/// The store does not read: a coin that may be gone by now is in no figure and not offered.
#[test]
fn a_coin_that_may_be_gone_counts_nowhere() {
    for goes in [true, false] {
        let (wallet, gone) = second_coin_goes(Way::Mined);
        let session = wallet.session();
        session.hub.returned_unread.store(true, Ordering::SeqCst);
        if goes {
            wallet.in_the_next_block(&gone);
        }
        wallet.tip.set(wallet.tip.get() + 1);
        wallet.reads_in_one_go(true);
        let coin = wallet.coins[1];
        for _ in 0..6 {
            wallet.another_block();
            let figures = wallet.figures();
            assert_eq!(figures.total, COIN + COIN / 2 - 1_000, "{figures:?}");
            assert_eq!(figures.most, figures.total, "{figures:?}");
            assert!(!figures.coins.contains(&coin));
            let picked = Draft::of(&wallet, CoinSource::Outpoints(vec![coin]), COIN / 2);
            assert!(picked.prepared(&wallet).is_err());
        }
        session.hub.returned_unread.store(false, Ordering::SeqCst);
        wallet.another_block();
        let back = if goes { 0 } else { COIN };
        assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000 + back);
    }
}

/// Other blocks come for the last ones while a coin waits or is held.
#[test]
fn a_coin_that_goes_while_it_waits_stays_out() {
    for (held, anew) in [(false, false), (true, false), (true, true)] {
        let case = format!("held {held}, anew {anew}");
        let (wallet, gone) = second_coin_goes(Way::Mined);
        let session = wallet.session();
        let (tip, fork) = (wallet.tip.get(), wallet.tip.get() - 2);
        if held {
            wallet.tip.set(tip + 1);
            holds_the_second_coin(&wallet, true, false);
        } else {
            session.hub.returned_unread.store(true, Ordering::SeqCst);
            wallet.scan();
            super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        }
        wallet.mined.borrow_mut().insert(0, (fork + 1, gone));
        super::super::deliver(&wallet.engine, &session, wallet.id, move |wm| {
            Box::pin(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                wm.truncate_above(fork).unwrap();
            })
        });
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        let wallet = if anew { wallet.stored() } else { wallet };
        wallet.scan();
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &wallet.session());
        let hub = &wallet.session().hub;
        hub.returned_unread.store(false, Ordering::SeqCst);
        hub.returned_stays.store(false, Ordering::SeqCst);
        wallet.until_stored();
        wallet.another_block();
        for when in ["open", "after a start"] {
            let figures = wallet.figures();
            assert!(
                !figures.coins.contains(&wallet.coins[1]),
                "{case}, {when}: {figures:?}"
            );
            assert_eq!(figures.total, COIN + COIN / 2 - 1_000, "{case}, {when}");
            wallet.restart();
        }
    }
}

/// The store lists a coin that no account of the wallet's own takes: it is not in the balance,
/// and sending goes on.
#[test]
fn a_coin_of_no_account_stays_out() {
    for contact in [false, true] {
        for way in ["a rescan", "free again", "free again, and blocks since"] {
            let case = format!("contact {contact}, {way}");
            let wallet = with_final_coins();
            let (session, id, coin) = (wallet.session(), wallet.id, wallet.coins[0]);
            let to = if contact {
                super::super::own_spend_disk_tests::add_contact_account(
                    &wallet.engine,
                    &session,
                    id,
                );
                super::super::own_spend_disk_tests::contact_address(0)
            } else {
                crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap()
            };
            wallet.lacks(&[coin]);
            let db = session.data_dir().join(crate::session::WALLET_DB_FILE);
            let db = rusqlite::Connection::open(db).unwrap();
            db.busy_timeout(Duration::from_secs(5)).unwrap();
            let key: Vec<u8> = (std::iter::once(32))
                .chain(coin.txid.to_byte_array())
                .chain([coin.vout as u8])
                .collect();
            let changed = db.execute(
                "UPDATE core_utxos SET script = ?1 WHERE wallet_id = ?2 AND outpoint = ?3",
                rusqlite::params![to.script_pubkey().as_bytes(), &id.0[..], key],
            );
            assert_eq!(changed.unwrap(), 1);
            match way {
                "a rescan" => {
                    wallet.rescans_from(FUNDED_AT);
                    wallet.scan();
                }
                "free again" => wallet.free_again(&[coin]),
                _ => {
                    let free = BTreeSet::from([coin]);
                    let returned = Returned::of(free, BTreeSet::new(), None);
                    session.hub.note_returned(id, returned);
                }
            }
            wallet.settled();
            for _ in 0..3 {
                wallet.another_block();
                assert_eq!(
                    synced(&wallet.engine, &session, id),
                    wallet.tip.get(),
                    "{case}"
                );
            }
            assert!(session.hub.returned_coins(&id).is_none(), "{case}");
            assert_eq!(wallet.total(), 2 * COIN, "{case}");
            let sends = Draft::of(&wallet, CoinSource::Any, COIN / 2);
            assert!(sends.prepared(&wallet).is_ok(), "{case}");
        }
    }
}

/// No replay is due when no block was read since.
#[test]
fn a_coin_that_is_free_again_is_back_at_once() {
    for way in [Way::Mined, Way::Locked] {
        let (wallet, _) = second_coin_goes(way);
        let reads = || wallet.with_core(|core| core.account_generation());
        let before = reads();
        if way == Way::Mined {
            wallet.scan();
        }
        wallet.settled();
        assert_eq!(reads(), before, "{way:?}: no replay");
        assert_eq!(wallet.total(), 2 * COIN + COIN / 2 - 1_000, "{way:?}");
        assert!(spendable(
            &wallet.engine,
            &wallet.session(),
            wallet.id,
            wallet.coins[1]
        ));
    }
}

/// A payment that was reviewed before a replay is sent as it was approved: it
/// has its own coins. Another one can be prepared once that is done.
#[test]
fn a_signed_payment_is_sent_as_it_was_approved() {
    let (wallet, gone) = second_coin_goes(Way::Mined);
    let net = Arc::new(Net {
        ends: Handed::Over,
        locks: false,
        unread: false,
        session: Arc::downgrade(&wallet.session()),
        wallet: wallet.id,
        seen: Mutex::default(),
    });
    let source = CoinSource::Outpoints(vec![wallet.coins[2]]);
    let (draft, prepared) = wallet.prepared(&net, source.clone(), COIN / 4, false, None);
    wallet.in_the_next_block(&gone);
    wallet.reads_in_one_go(true);
    let session = wallet.session();
    eventually("the replay runs", || {
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        synced(&wallet.engine, &session, wallet.id) < wallet.tip.get()
    });
    let another = || {
        let (_draft, prepared) = super::super::own_spend_disk_tests::prepare(
            &wallet.engine,
            &session,
            wallet.id,
            CoinSource::Any,
            COIN / 8,
            false,
            &Arc::new(super::super::own_spend_disk_tests::Accept::default()),
        );
        prepared.map(|_| ())
    };
    let refused = another();
    assert!(
        matches!(refused, Err(EngineError::RescanInProgress)),
        "{refused:?}"
    );
    assert!(
        net.seen.lock().unwrap().is_empty(),
        "nothing goes by itself"
    );
    let sent = wallet
        .engine
        .block_on(draft.broadcast(Arc::clone(&prepared)));
    assert_eq!(sent.unwrap().txid, prepared.summary().txid);
    wallet.scan();
    wallet.settled();
    assert_eq!(net.seen.lock().unwrap().len(), 1);
    let change = wallet.mined.borrow()[0].1.txid();
    assert!(spendable_for(
        &wallet.engine,
        &session,
        wallet.id,
        OutPoint::new(change, 1),
        COIN / 8
    ));
}

/// Sends `amount` of any coins, and can be asked for more than once.
struct Draft {
    draft: Arc<TxDraft>,
    grant: String,
    net: Arc<Net>,
}

impl Draft {
    fn of(wallet: &Wallet, source: CoinSource, amount: u64) -> Self {
        Self::that_ends(wallet, source, amount, Handed::Over)
    }

    fn that_ends(wallet: &Wallet, source: CoinSource, amount: u64, ends: Handed) -> Self {
        let session = wallet.session();
        let net = Arc::new(Net {
            ends,
            locks: false,
            unread: false,
            session: Arc::downgrade(&session),
            wallet: wallet.id,
            seen: Mutex::default(),
        });
        let draft = session.new_tx_draft(wallet.id).unwrap();
        *draft.broadcaster.lock().unwrap() = Some(Arc::clone(&net) as _);
        let recipient = Recipient {
            address: FOREIGN.into(),
            amount,
            subtract_fee_from_amount: false,
            label: None,
            message: None,
        };
        draft.set_recipients(vec![recipient]).unwrap();
        draft.set_source(source).unwrap();
        let purpose = GrantPurpose::Spend {
            max_duffs: amount + COIN,
        };
        let grant = (session.vault())
            .authorize(purpose, Some(&wallet.id.0), Credential::None)
            .unwrap()
            .id;
        Self { draft, grant, net }
    }

    fn prepared(&self, wallet: &Wallet) -> Result<Arc<PreparedTx>, EngineError> {
        let (draft, grant) = (Arc::clone(&self.draft), self.grant.clone());
        wallet.engine.block_on(draft.prepare(grant))
    }
}

/// Has the wallet read the blocks up to the tip with the second coin free again, and waits until
/// it is held. Then the replay starts, unless `stays`.
fn holds_the_second_coin(wallet: &Wallet, stays: bool, is_final: bool) {
    let session = wallet.session();
    session.hub.returned_stays.store(stays, Ordering::SeqCst);
    wallet.reads_in_one_go(is_final);
    eventually("the coin is held", || {
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        (session.hub.rescan_held(&wallet.id)).contains(&wallet.coins[1])
    });
    if !stays {
        eventually("the replay runs", || {
            super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
            synced(&wallet.engine, &session, wallet.id) < wallet.tip.get()
        });
    }
}

/// A payment that isn't signed when a scan goes back is refused, with its approval unused: the
/// same one is sent afterwards. One that is signed has only coins that count.
#[test]
fn a_payment_has_only_coins_that_count() {
    for signed_first in [false, true] {
        let (wallet, gone) = second_coin_goes(Way::Mined);
        wallet.in_the_next_block(&gone);
        wallet.tip.set(wallet.tip.get() + 1);
        let session = wallet.session();
        let sends = if signed_first {
            holds_the_second_coin(&wallet, true, true);
            let more = Draft::of(&wallet, CoinSource::Any, 2 * COIN).prepared(&wallet);
            assert!(
                matches!(more, Err(EngineError::Send(_))),
                "it is not offered"
            );
            let sends = Draft::of(&wallet, CoinSource::Any, COIN + COIN / 4);
            let prepared = sends.prepared(&wallet).unwrap();
            session.hub.returned_stays.store(false, Ordering::SeqCst);
            wallet.another_block();
            (sends, prepared)
        } else {
            let sends = Draft::of(&wallet, CoinSource::Any, COIN / 2);
            let pause = Arc::new(crate::coins::TestPause::default());
            *session.coin_fences.pause_approval.lock().unwrap() = Some(Arc::clone(&pause));
            let (draft, grant) = (Arc::clone(&sends.draft), sends.grant.clone());
            let prepare = (session.rt).spawn(async move { draft.prepare(grant).await });
            eventually("the payment has its coins", || {
                pause.reached.load(Ordering::SeqCst)
            });
            holds_the_second_coin(&wallet, false, true);
            pause.release.notify_one();
            let refused = wallet.engine.block_on(prepare).unwrap();
            assert!(
                matches!(refused, Err(EngineError::RescanInProgress)),
                "{:?}",
                refused.map(|_| ())
            );
            wallet.scan();
            wallet.settled();
            assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000);
            let prepared = sends.prepared(&wallet).unwrap();
            (sends, prepared)
        };
        let (sends, prepared) = sends;
        let inputs = &prepared.summary().inputs;
        assert!(inputs.iter().all(|i| i.outpoint != wallet.coins[1]));
        assert!(sends.net.seen.lock().unwrap().is_empty());
        let sent = (wallet.engine).block_on(sends.draft.broadcast(Arc::clone(&prepared)));
        assert_eq!(sent.unwrap().txid, prepared.summary().txid);
        assert_eq!(sends.net.seen.lock().unwrap().len(), 1);
    }
}

/// A block that is read while a signed payment waits spends one of its coins: it ends as any
/// payment that lost a coin, sent before that block is read or after, and its other coin is free
/// again. One whose end isn't known keeps it until it is abandoned.
#[test]
fn the_other_coin_of_a_signed_payment_is_free_again() {
    for (sent_first, ends) in [
        (true, Handed::Over),
        (false, Handed::Not),
        (false, Handed::Maybe),
    ] {
        let case = format!("sent first {sent_first}, {ends:?}");
        let (wallet, gone) = second_coin_goes(Way::Mined);
        let other = wallet.mined.borrow()[0].1.clone();
        wallet.in_the_next_block(&gone);
        wallet.tip.set(wallet.tip.get() + 1);
        holds_the_second_coin(&wallet, true, true);
        let change = OutPoint::new(other.txid(), 1);
        let source = CoinSource::Outpoints(vec![wallet.coins[2], change]);
        let sends = Draft::that_ends(&wallet, source, COIN + COIN / 4, ends);
        let prepared = sends.prepared(&wallet).unwrap();
        let session = wallet.session();
        session.hub.returned_stays.store(false, Ordering::SeqCst);
        let send = || (wallet.engine).block_on(sends.draft.broadcast(Arc::clone(&prepared)));
        let elsewhere = wallet.leaves_nothing(wallet.coins[2]);
        let sent = if sent_first {
            session.hub.look_for_returned(wallet.id);
            eventually("the replay runs", || {
                super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
                synced(&wallet.engine, &session, wallet.id) < wallet.tip.get()
            });
            let sent = send();
            wallet.in_the_next_block(&elsewhere);
            wallet.scan();
            sent.map(|o| o.txid)
        } else {
            wallet.in_the_next_block(&elsewhere);
            wallet.scan();
            wallet.settled();
            send().map(|o| o.txid)
        };
        assert_eq!(sent.is_ok(), sent_first, "{case}: {sent:?}");
        wallet.chain_locked();
        wallet.settled();
        wallet.another_block();
        wallet.settled();
        if ends == Handed::Maybe {
            assert_eq!(wallet.figures().most, 0, "{case}");
            let txid = prepared.summary().txid.parse().unwrap();
            abandon(&wallet.engine, &wallet.session(), wallet.id, txid);
            wallet.settled();
        }
        let figures = wallet.figures();
        assert_eq!(figures.total, COIN / 2 - 1_000, "{case}: {figures:?}");
        assert_eq!(figures.most, figures.total, "{case}: {figures:?}");
        assert!(figures.coins.contains(&change), "{case}");
        wallet.restart();
        assert_eq!(wallet.figures(), figures, "{case}");
    }
}

/// Until the replay is done the coin is in no figure and in no list, and nothing takes it;
/// also in a wallet that is opened anew, without a network.
#[test]
fn a_coin_counts_once_the_wallet_is_up_to_date() {
    for stops in [false, true] {
        for goes in [true, false] {
            let case = format!("stops {stops}, goes {goes}");
            let (wallet, gone) = second_coin_goes(Way::Mined);
            if goes {
                wallet.in_the_next_block(&gone);
            }
            wallet.tip.set(wallet.tip.get() + 2);
            let session = wallet.session();
            session.hub.returned_stays.store(stops, Ordering::SeqCst);
            wallet.reads_in_one_go(true);
            let back = |wallet: &Wallet| {
                let session = wallet.session();
                synced(&wallet.engine, &session, wallet.id) < wallet.tip.get()
            };
            for _ in 0..200 {
                super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
                if session
                    .hub
                    .rescan_held(&wallet.id)
                    .contains(&wallet.coins[1])
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(back(&wallet), !stops, "{case}");
            let held = |wallet: &Wallet, when: &str| {
                let case = format!("{case}, {when}");
                let (session, coin) = (wallet.session(), wallet.coins[1]);
                assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000, "{case}");
                let listed = super::super::own_spend_balance_tests::listed_coins(
                    &wallet.engine,
                    &session,
                    wallet.id,
                );
                assert!(!listed.contains(&coin), "{case}");
                // What a hardware wallet's signature held ends, and changes nothing.
                let device = SpendOwner::Device(wallet.funded.txid());
                session.spends.reserve(wallet.id, device, [coin]);
                session.spends.release(&wallet.id, device);
                let free = wallet.engine.block_on(async {
                    let fence = session.coin_fence(wallet.id).await.unwrap();
                    session.fenced_coins(&fence).await.unwrap().free_outpoints()
                });
                assert!(!free.contains(&coin), "{case}");
            };
            held(&wallet, "open");
            let stored = wallet.stored();
            held(&stored, "after a start");
            for wallet in [&stored, &wallet] {
                if stops && std::ptr::eq(wallet, &stored) || !stops {
                    wallet.scan();
                    wallet.settled();
                    wallet.another_block();
                    let coin = if goes { 0 } else { COIN };
                    assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000 + coin, "{case}");
                }
            }
        }
    }
}

/// The change of a payment that is locked and in no block yet is back once what spent it is
/// abandoned.
#[test]
fn locked_change_is_back_after_an_abandon() {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let first = wallet.out_again(
        CoinSource::Outpoints(vec![wallet.coins[0]]),
        COIN / 2,
        false,
        false,
    );
    wallet.hear_a_lock(&first);
    wait_stored(&wallet.session(), id, &[first.txid()]);
    wallet.restart();
    let own = own_scripts(engine, &wallet.session(), id);
    let change = super::super::own_spend_disk_tests::change_of(&first, &own);
    let figures = wallet.figures();
    assert!(figures.coins.contains(&change));
    let second = wallet.out_again(CoinSource::Outpoints(vec![change]), COIN / 4, false, false);
    wait_stored(&wallet.session(), id, &[second.txid()]);
    abandon(engine, &wallet.session(), id, second.txid());
    wallet.settled();
    assert_eq!(wallet.figures(), figures);
    wallet.restart();
    assert_eq!(wallet.figures(), figures);
}

/// The same when it can't be told any more which blocks the store has: with the next block.
#[test]
fn locked_change_is_back_with_the_next_block_at_the_latest() {
    for unsure in [false, true] {
        let wallet = Wallet::new();
        let (engine, id) = (&wallet.engine, wallet.id);
        let source = CoinSource::Outpoints(vec![wallet.coins[0]]);
        let first = wallet.out_again(source, COIN / 2, false, false);
        wallet.hear_a_lock(&first);
        wait_stored(&wallet.session(), id, &[first.txid()]);
        wallet.restart();
        let own = own_scripts(engine, &wallet.session(), id);
        let change = super::super::own_spend_disk_tests::change_of(&first, &own);
        let before = wallet.figures();
        let source = CoinSource::Outpoints(vec![change]);
        let second = wallet.out_again(source, COIN / 4, false, false);
        wait_stored(&wallet.session(), id, &[second.txid()]);
        if unsure {
            wallet.session().live().unwrap().replay.lose_scan(id);
        }
        abandon(engine, &wallet.session(), id, second.txid());
        wallet.settled();
        if !wallet.figures().coins.contains(&change) {
            assert!(unsure);
            wallet.another_block();
        }
        assert_eq!(wallet.figures(), before, "unsure {unsure}");
    }
}

/// The coin of a payment that was sent again is held once that is abandoned, until a start. With
/// a start in between it is offered at once.
#[test]
fn a_coin_of_one_sent_again_is_held_until_a_start() {
    for locked_change in [false, true] {
        for started in [false, true] {
            let case = format!("locked change {locked_change}, started {started}");
            let wallet = Wallet::new();
            let (engine, id) = (&wallet.engine, wallet.id);
            let (coin, amount) = if locked_change {
                let source = CoinSource::Outpoints(vec![wallet.coins[0]]);
                let first = wallet.out_again(source, COIN / 2, false, false);
                wallet.hear_a_lock(&first);
                wait_stored(&wallet.session(), id, &[first.txid()]);
                let own = own_scripts(engine, &wallet.session(), id);
                wallet.restart();
                let change = super::super::own_spend_disk_tests::change_of(&first, &own);
                (change, COIN / 4)
            } else {
                (wallet.coins[0], COIN)
            };
            let source = CoinSource::Outpoints(vec![coin]);
            let offered = |want: bool, when: &str| {
                wallet.settled();
                let session = wallet.session();
                let most = session.max_spendable(id, source.clone(), FeeMode::PerKb(1_000));
                assert_eq!(engine.block_on(most).is_ok(), want, "{case}, {when}");
            };
            let first = wallet.out_again(source.clone(), amount, !locked_change, false);
            wait_stored(&wallet.session(), id, &[first.txid()]);
            abandon(engine, &wallet.session(), id, first.txid());
            wallet.scan();
            offered(true, "abandoned once");
            if locked_change {
                // With change it is the same payment only after a start.
                wallet.restart();
            }
            let again = wallet.out_again(source.clone(), amount, !locked_change, true);
            assert_eq!(again.txid(), first.txid(), "{case}");
            offered(false, "sent again");
            if started {
                wallet.restart();
                offered(false, "sent again, after a start");
            }
            abandon(engine, &wallet.session(), id, again.txid());
            wallet.scan();
            offered(started, "abandoned twice");
            wallet.restart();
            offered(true, "at the next start");
        }
    }
}

/// The same with a coin in a block beside it: one scan is enough for both.
#[test]
fn locked_change_is_back_with_another_coin() {
    let wallet = with_final_coins();
    let (engine, id) = (&wallet.engine, wallet.id);
    let source = CoinSource::Outpoints(vec![wallet.coins[0]]);
    let first = wallet.out_again(source, COIN / 2, false, false);
    wallet.hear_a_lock(&first);
    wait_stored(&wallet.session(), id, &[first.txid()]);
    let own = own_scripts(engine, &wallet.session(), id);
    let change = super::super::own_spend_disk_tests::change_of(&first, &own);
    let figures = wallet.figures();
    let source = CoinSource::Outpoints(vec![change, wallet.coins[1]]);
    let second = wallet.out_again(source, COIN, false, false);
    wait_stored(&wallet.session(), id, &[second.txid()]);
    abandon(engine, &wallet.session(), id, second.txid());
    wallet.scan();
    for _ in 0..20 {
        super::super::own_spend_balance_tests::reconciles_done(engine, &wallet.session());
        wallet.session().hub.look_for_returned(id);
        assert_eq!(
            synced(engine, &wallet.session(), id),
            wallet.tip.get(),
            "no second scan"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(wallet.figures(), figures);
    wallet.restart();
    assert_eq!(wallet.figures(), figures);
}

/// Coins of several payments share one scan, from the lowest block.
#[test]
fn coins_of_several_payments_are_back_together() {
    let wallet = with_final_coins();
    wallet.restart();
    let (engine, id) = (&wallet.engine, wallet.id);
    let to = [(); 2].map(|()| fresh_address(engine, &wallet.session(), id));
    let more = funding(50, &to, COIN);
    wallet.in_the_next_block(&more);
    wallet.scan();
    wallet.restart();
    let more_coins = [0, 1].map(|n| OutPoint::new(more.txid(), n));
    wallet.out_again(
        CoinSource::Outpoints(wallet.coins[..2].to_vec()),
        2 * COIN,
        true,
        false,
    );
    wallet.out_again(
        CoinSource::Outpoints(more_coins.to_vec()),
        2 * COIN,
        true,
        false,
    );
    let first = wallet.tip.get() + 1;
    for paid in [&wallet.funded, &more] {
        let other = rival(engine, &wallet.session(), id, paid, 0);
        wallet.in_the_next_block(&other);
    }
    wallet.tip.set(wallet.tip.get() + 1);
    wallet.reads_in_one_go(true);
    super::super::own_spend_balance_tests::reconciles_done(engine, &wallet.session());
    eventually("the replay runs", || {
        synced(engine, &wallet.session(), id) < wallet.tip.get()
    });
    assert_eq!(synced(engine, &wallet.session(), id), first - 1);
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.total(), 3 * COIN + 2 * (COIN / 2 - 1_000));
}

/// A rescan of two wallets that can't start for the second one leaves that one as it is, and
/// brings the first one's coin.
#[test]
fn a_rescan_that_fails_for_one_wallet_leaves_it_as_it_is() {
    let wallet = with_final_coins();
    let (session, id) = (wallet.session(), wallet.id);
    let other = super::super::own_spend_disk_tests::second_wallet(&wallet.engine, &session);
    let tip = wallet.tip.get();
    super::super::deliver(&wallet.engine, &session, other, move |wm| {
        Box::pin(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            wm.update_wallet_synced_height(&other.0, tip);
        })
    });
    super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
    wallet.lacks(&wallet.coins[..1]);
    let db = rusqlite::Connection::open(session.data_dir().join(dw_appdb::APP_DB_FILE)).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER refuses BEFORE INSERT ON settings_kv \
         WHEN NEW.scope = '{other}' AND NEW.key = 'replay' \
         BEGIN SELECT RAISE(ABORT, 'test: not stored'); END;"
    ))
    .unwrap();
    let s = Arc::clone(&session);
    let rescan = session.on_runtime(async move {
        let from = move |wallet: &WalletId| if *wallet == other { 1 } else { FUNDED_AT };
        s.start_rescan(vec![id, other], 1, from).await
    });
    assert!(wallet.engine.block_on(rescan).is_err());
    db.execute_batch("DROP TRIGGER refuses;").unwrap();
    assert!(session.hub.returned_coins(&other).is_none());
    super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
    assert_eq!(synced(&wallet.engine, &session, other), tip);
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.total(), 3 * COIN);
}

/// A rescan takes a coin out that a block had spent and the store has unspent.
#[test]
fn a_rescan_takes_out_a_coin_that_is_gone() {
    let wallet = with_final_coins();
    wallet.restart();
    let gone = wallet.leaves_nothing(wallet.coins[1]);
    wallet.lacks(&wallet.coins[1..2]);
    wallet.in_the_next_block(&gone);
    wallet.scan();
    wallet.chain_locked();
    wallet.restart();
    assert!(wallet.figures().coins.contains(&wallet.coins[1]));
    wallet.rescans_from(FUNDED_AT);
    wallet.scan();
    wallet.settled();
    assert!(!wallet.figures().coins.contains(&wallet.coins[1]));
    wallet.restart();
    assert!(!wallet.figures().coins.contains(&wallet.coins[1]));
}

/// A lower height that is asked for meanwhile isn't forgotten.
#[test]
fn the_lowest_height_counts() {
    let wallet = Wallet::new();
    let (session, id) = (wallet.session(), wallet.id);
    let again = || session.hub.returned_coins(&id).and_then(|r| r.again);
    session.hub.reads_again(&id, 950);
    session.hub.reads_again(&id, 900);
    session.hub.reads_again(&id, 930);
    assert!(!session.hub.went_back(&id, 950));
    assert_eq!(again(), Some(900));
    assert!(session.hub.went_back(&id, 900));
    assert_eq!(again(), None);
    assert!(session.hub.returned_coins(&id).is_none());
}

/// The replay can't start at first: the coin stays held, and that is tried again.
#[test]
fn a_coin_counts_at_the_next_try() {
    let (wallet, _) = second_coin_goes(Way::Mined);
    wallet.tip.set(wallet.tip.get() + 2);
    let session = wallet.session();
    session.hub.returned_stays.store(true, Ordering::SeqCst);
    wallet.reads_in_one_go(true);
    eventually("the coin is held", || {
        super::super::own_spend_balance_tests::reconciles_done(&wallet.engine, &session);
        session
            .hub
            .rescan_held(&wallet.id)
            .contains(&wallet.coins[1])
    });
    assert_eq!(wallet.total(), COIN + COIN / 2 - 1_000);
    session.hub.returned_stays.store(false, Ordering::SeqCst);
    wallet.another_block();
    wallet.scan();
    wallet.settled();
    assert_eq!(wallet.total(), 2 * COIN + COIN / 2 - 1_000);
}

/// At most 50 ms in the app; much slower here, where nothing is optimised and tests share the
/// machine.
fn assert_locked_shortly(locked: Duration) {
    assert!(!locked.is_zero(), "the coins are put back");
    assert!(locked < Duration::from_secs(2), "{locked:?}");
}

/// The wallet is locked for a short time, and sending waits until all coins are there. Its
/// history has `listed` other payments. They come with a rescan, or are free again.
fn many(count: usize, listed: u32, rescan: bool) {
    let wallet = Wallet::new();
    wallet.session().hub.history.with_wallet(wallet.id, |h| {
        let like = h.txs[&wallet.funded.txid()].clone();
        for n in 0..listed {
            let mut entry = like.clone();
            entry.tx.lock_time = n + 1;
            h.txs.insert(entry.tx.txid(), entry);
        }
    });
    let to = fresh_address(&wallet.engine, &wallet.session(), wallet.id);
    let mut coins = Vec::new();
    for seed in 0..count.div_ceil(1_000) {
        let to = vec![to.clone(); 1_000];
        let tx = funding(20 + seed as u8, &to, COIN / 1_000);
        coins.extend((0..1_000).map(|n| OutPoint::new(tx.txid(), n)));
        wallet.in_the_next_block(&tx);
    }
    wallet.scan();
    wallet.settled();
    wallet.chain_locked();
    wallet.settled();
    let total = wallet.total();
    wallet.lacks(&coins);
    assert_eq!(wallet.total(), 3 * COIN);
    if rescan {
        wallet.rescans_from(FUNDED_AT);
        wallet.scan();
    } else {
        let free = coins.iter().copied().collect();
        let returned = Returned::of(free, BTreeSet::new(), None);
        wallet.session().hub.note_returned(wallet.id, returned);
    }
    let since = Instant::now();
    eventually_within("the coins are back", Duration::from_secs(60), || {
        if !rescan {
            wallet.scan();
        }
        wallet.total() == total
    });
    let took = since.elapsed();
    let locked = *wallet.session().hub.returned_locked_for.lock().unwrap();
    println!("{count} coins: {took:?}, locked for {locked:?} at a time");
    assert_locked_shortly(locked);
    assert_eq!(wallet.total(), total);
    assert!(!wallet.rescan_runs());
}

#[test]
fn five_thousand_coins_are_back() {
    many(5_000, 0, true);
}

#[test]
#[ignore = "takes long"]
fn five_thousand_free_coins_are_back() {
    many(5_000, 0, false);
}

#[test]
#[ignore = "takes long"]
fn twenty_thousand_coins_are_back() {
    many(20_000, 0, true);
}

#[test]
#[ignore = "takes long"]
fn the_coins_of_a_long_history_are_back() {
    many(5_000, 50_000, true);
}

/// A chain of payments that can't go through any more, about as long as the network takes one:
/// each but the first pays with the change of the one before it and a coin of its own.
#[test]
fn the_coins_of_a_long_chain_are_back() {
    const LINKS: u32 = 20;
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let to = vec![fresh_address(engine, &wallet.session(), id); LINKS as usize];
    let tx = funding(40, &to, COIN);
    wallet.in_the_next_block(&tx);
    wallet.scan();
    wallet.settled();
    wallet.restart();
    let before = wallet.total();
    let mut last = wallet.coins[0];
    for n in 0..LINKS {
        let source = CoinSource::Outpoints(vec![last, OutPoint::new(tx.txid(), n)]);
        let paid = wallet.out_again(source, COIN / 2, false, false);
        let own = own_scripts(engine, &wallet.session(), id);
        last = super::super::own_spend_disk_tests::change_of(&paid, &own);
    }
    let other = rival(engine, &wallet.session(), id, &wallet.funded, 0);
    wallet.in_the_next_block(&other);
    *wallet.session().hub.returned_locked_for.lock().unwrap() = Duration::ZERO;
    let since = Instant::now();
    wallet.scan();
    wallet.settled();
    let took = since.elapsed();
    let locked = *wallet.session().hub.returned_locked_for.lock().unwrap();
    println!("{LINKS} payments: {took:?}, locked for {locked:?} at a time");
    assert_locked_shortly(locked);
    assert_eq!(wallet.total(), before - COIN / 2 - 1_000);
    let figures = wallet.figures();
    wallet.restart();
    assert_eq!(wallet.figures(), figures);
}
