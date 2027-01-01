//! The Dash of a payment that was still on its way stays held after a restart.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, MutexGuard};

use dashcore::{OutPoint, Transaction, Txid};
use platform_wallet::changeset::BlockSpend;

use super::dismissed_spend_disk_tests::{remove, restore};
use super::own_spend_balance_tests::{foreign_winner, reconciles_done};
use super::own_spend_disk_tests::{
    COIN, FUNDED_AT, TIP, abandon, coins, eventually, header_chain, spendable, start_offline_spv,
    wait_stored,
};
use super::psbt_sent_mark_tests::{install_broadcaster, signed_psbt_with_fee};
use super::sent_again_tests::{Handed, Wallet, payments};
use super::withheld_coin_tests::assert_nothing_takes;
use super::{PHRASE, balances, mined};
use crate::WalletId;
use crate::events::HeldSend;
use crate::history::TxStatusKind::{Abandoned, Confirmed, Confirming, Unconfirmed};
use crate::history_ops::{FAULT_GATE, FORCE_UNREADABLE};
use crate::send::CoinSource;
use crate::session::NetworkSession;

/// The starts from now on do not list a payment that is on its way, until this goes.
pub(super) struct Unlisted(#[expect(dead_code)] MutexGuard<'static, ()>);

impl Unlisted {
    fn from_now_on(wallet: &Wallet) -> Self {
        Self::without(wallet, wallet.funded.txid())
    }

    pub(super) fn without(wallet: &Wallet, txid: Txid) -> Self {
        let gate = FAULT_GATE.lock().unwrap_or_else(|p| p.into_inner());
        let store = (wallet.session().data_dir()).join(crate::session::WALLET_DB_FILE);
        *FORCE_UNREADABLE.lock().unwrap() = Some((store, txid));
        Self(gate)
    }
}

impl Drop for Unlisted {
    fn drop(&mut self) {
        *FORCE_UNREADABLE.lock().unwrap() = None;
    }
}

/// When Activity begins to show a payment: never, or before or after a start.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Never,
    Before,
    After,
}

impl Wallet {
    /// A payment of two of the coins that is on its way.
    fn on_its_way(&self) -> Transaction {
        let (source, amount, whole) = payments(self)[0].clone();
        let (sent, seen) = self.send(source, amount, whole, Handed::Over, None);
        sent.unwrap();
        seen[0].0.clone()
    }

    fn its_coins_block_again(&self) {
        let session = self.session();
        let block = self.block(FUNDED_AT);
        mined(&self.engine, &session, self.id, FUNDED_AT, block);
        session.hub.settle_rereads();
    }

    /// The scan goes over all blocks again.
    fn its_blocks_again(&self) {
        let session = self.session();
        for height in FUNDED_AT..=self.tip.get() {
            mined(&self.engine, &session, self.id, height, self.block(height));
        }
        session.hub.settle_rereads();
    }

    fn shown_as_held(&self) -> u64 {
        let session = self.session();
        session.hub.settle_rereads();
        balances(&session, self.id).withheld
    }

    /// Nothing counts or takes the coins of `tx`, and they show as held.
    fn assert_held(&self, tx: &Transaction, when: &str) {
        let session = self.session();
        assert_eq!(self.row(tx), None, "{when}");
        self.assert_free_but(&[tx], 0, when);
        let its: BTreeSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
        for coin in &its {
            assert_nothing_takes(&self.engine, &session, self.id, *coin, &its, when);
        }
        assert_eq!(self.shown_as_held(), its.len() as u64 * COIN, "{when}");
        let funding = {
            let (session, id) = (Arc::clone(&session), self.id);
            self.engine.block_on(async move {
                let fence = session.coin_fence(id).await.unwrap();
                let wallet = session.wallet(&id).await.unwrap();
                (session
                    .protx_candidates(&fence, &wallet, &HashSet::new(), None)
                    .await)
                    .unwrap()
            })
        };
        let funding: Vec<OutPoint> = funding.iter().map(|(coin, _)| coin.outpoint).collect();
        assert_eq!(funding, [self.coins[2]], "{when}: a masternode's funding");
    }
}

/// Neither counted nor offered anywhere, whenever its coins' block is processed again, up to
/// the first start that lists the payment.
fn stays_held(listed_first: bool) {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let other = signed_psbt_with_fee(engine, &wallet.session(), id, &wallet.funded, 0, 2_000);
    let tx = wallet.on_its_way();
    if listed_first {
        wallet.restart();
        wallet.assert_waits(&tx, "a start that lists it");
    }
    let unlisted = Unlisted::from_now_on(&wallet);
    for start in ["a start", "another start"] {
        let case = format!("listed first {listed_first}, {start}");
        wallet.restart();
        // A start that lists the payment stores its coins as spent.
        let spent = listed_first && start == "a start";
        let of_wallet = coins(engine, &wallet.session(), id).len();
        assert_eq!(of_wallet, if spent { 1 } else { 3 }, "{case}");
        match spent {
            true => wallet.assert_free_but(&[&tx], 0, &case),
            false => wallet.assert_held(&tx, &case),
        }
        wallet.its_coins_block_again();
        assert_eq!(coins(engine, &wallet.session(), id).len(), 3, "{case}");
        wallet.assert_held(&tx, &format!("{case}, its coins' block again"));
        let session = wallet.session();
        install_broadcaster(&session, id, Ok(()));
        let taken = engine.block_on(session.broadcast_psbt(other.0.clone()));
        assert!(taken.is_err(), "{case}: another payment of its coin");
    }
    drop(unlisted);
    wallet.restart();
    wallet.assert_waits(&tx, "the first start that lists it");
    assert_eq!(wallet.shown_as_held(), 0);
}

#[test]
fn dash_of_a_payment_on_its_way_stays_held_after_a_restart() {
    stays_held(false);
}

#[test]
fn dash_of_a_payment_on_its_way_stays_held_after_a_second_restart() {
    stays_held(true);
}

/// A payment that isn't confirmed any more shows as Pending, and its Dash stays held after each
/// start.
#[test]
fn dash_of_a_payment_not_confirmed_any_more_stays_held_after_a_restart() {
    for closed in [false, true] {
        let wallet = Wallet::new();
        let tx = wallet.on_its_way();
        wallet.in_the_next_block(&tx);
        wallet.scan();
        eventually("it is in a block", || {
            matches!(wallet.row(&tx), Some(Confirming | Confirmed))
        });
        if closed {
            wallet.mined.borrow_mut().pop().unwrap();
            wallet.restart();
        } else {
            wallet.replaces_the_last_block();
        }
        let waits = |when: &str| {
            let case = format!("while closed {closed}, {when}");
            eventually(&case, || wallet.row(&tx) == Some(Unconfirmed));
            wallet.assert_waits(&tx, &case);
        };
        waits("at once");
        wallet.restart();
        waits("a start");
        let unread = Unlisted::from_now_on(&wallet);
        for start in ["a start that does not list it", "another"] {
            wallet.restart();
            assert_eq!(wallet.row(&tx), Some(Unconfirmed), "{start}");
            wallet.assert_free_but(&[&tx], 0, start);
        }
        drop(unread);
        wallet.restart();
        waits("a start that lists it");
        let _unread = Unlisted::without(&wallet, tx.txid());
        for start in ["a start without it", "another"] {
            wallet.restart();
            wallet.assert_free_but(&[&tx], 0, start);
        }
    }
}

/// The payment itself can be sent once more, and its Dash stays held.
#[test]
fn a_payment_on_its_way_can_be_sent_once_more_after_a_restart() {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let (psbt, _) = signed_psbt_with_fee(engine, &wallet.session(), id, &wallet.funded, 0, 1_000);
    let send = || {
        let session = wallet.session();
        install_broadcaster(&session, id, Ok(()));
        engine.block_on(session.broadcast_psbt(psbt.clone()))
    };
    let txid = send().unwrap();
    let _unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    let tx = psbt.clone().extract_tx();
    assert_eq!(wallet.row(&tx), None);
    assert_eq!(send().unwrap(), txid);
    wallet.assert_free_but(&[&tx], 0, "sent once more");
}

/// Once a block has the payment nothing is held for it any more.
#[test]
fn a_block_with_the_payment_ends_the_hold() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    wallet.assert_held(&tx, "a start");
    wallet.in_the_next_block(&tx);
    wallet.scan();
    eventually("its block is heard of", || wallet.row(&tx).is_some());
    for when in ["in a block", "a start later", "another start later"] {
        let row = wallet.row(&tx);
        assert!(
            matches!(row, Some(Confirming | Confirmed)),
            "{when}: {row:?}"
        );
        wallet.assert_free_but(&[&tx], 0, when);
        assert_eq!(wallet.shown_as_held(), 0, "{when}");
        wallet.restart();
    }
    drop(unlisted);
    wallet.restart();
    wallet.assert_free_but(&[&tx], 0, "a start that lists all");
}

/// Nothing is held at a start that lists the payment, nor for one that is in a block, was
/// abandoned, or can never confirm.
#[test]
fn nothing_is_held_for_a_payment_that_is_listed_or_over() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    wallet.restart();
    wallet.assert_waits(&tx, "a start that lists it");
    assert_eq!(wallet.shown_as_held(), 0);

    wallet.in_the_next_block(&tx);
    wallet.scan();
    eventually("its block is heard of", || {
        wallet.row(&tx) != Some(Unconfirmed)
    });
    let unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    assert_eq!(wallet.shown_as_held(), 0, "in a block");
    wallet.assert_free_but(&[&tx], 0, "in a block");
    wallet.its_coins_block_again();
    wallet.assert_free_but(&[&tx], 0, "in a block, its coins' block again");
    wallet.its_blocks_again();
    wallet.assert_free_but(&[&tx], 0, "in a block, all blocks again");
    assert_eq!(wallet.shown_as_held(), 0, "in a block, all blocks again");
    drop(unlisted);

    let wallet = Wallet::new();
    let (source, amount, whole) = payments(&wallet)[0].clone();
    let tx = wallet.abandoned(source, amount, whole, None);
    let unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    wallet.its_coins_block_again();
    assert_eq!(wallet.row(&tx), Some(Abandoned));
    wallet.assert_free_but(&[], 0, "abandoned");
    assert_eq!(wallet.shown_as_held(), 0, "abandoned");
    drop(unlisted);

    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let _unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    let (engine, session) = (&wallet.engine, wallet.session());
    let other = foreign_winner(
        engine,
        &session,
        wallet.id,
        &wallet.funded,
        &[wallet.coins[0]],
    );
    drop(session);
    wallet.in_the_next_block(&other);
    wallet.scan();
    wallet.restart();
    wallet.its_blocks_again();
    assert_eq!(wallet.row(&tx), None);
    wallet.assert_free_but(&[&other], 0, "another payment of its coin is in a block");
    assert_eq!(wallet.shown_as_held(), 0);
}

/// A payment that shows as Pending holds its Dash after any start. Where the app does not offer
/// Abandon yet, it goes on being held. Once it is abandoned, its Dash is back, and is not offered
/// again if the payment goes through after all.
#[test]
fn dash_of_a_pending_payment_is_held_until_it_is_abandoned() {
    for (listed, locked) in [(true, false), (false, true)] {
        let wallet = Wallet::new();
        let tx = wallet.on_its_way();
        let relayed = || {
            let session = wallet.session();
            super::mempool(&wallet.engine, &session, wallet.id, &tx);
            wait_stored(&session, wallet.id, &[tx.txid()]);
        };
        if listed {
            relayed();
        }
        let unread = Unlisted::from_now_on(&wallet);
        wallet.restart();
        if !listed {
            wallet.assert_held(&tx, "a start");
            relayed();
        }
        let case = format!("listed {listed}");
        assert_eq!(wallet.row(&tx), Some(Unconfirmed), "{case}");
        wallet.assert_free_but(&[&tx], 0, &case);
        wallet.its_coins_block_again();
        wallet.assert_free_but(&[&tx], 0, &format!("{case}, its coins' block again"));
        let refused = {
            let session = wallet.session();
            start_offline_spv(&wallet.engine, &session);
            let abandon = session.abandon_transaction(wallet.id, tx.txid());
            wallet.engine.block_on(abandon)
        };
        assert!(refused.is_err(), "{case}");
        wallet.assert_free_but(&[&tx], 0, &format!("{case}, not abandoned"));

        drop(unread);
        wallet.restart();
        wallet.assert_waits(&tx, &case);
        abandon(&wallet.engine, &wallet.session(), wallet.id, tx.txid());
        wallet.its_blocks_again();
        assert_eq!(wallet.row(&tx), Some(Abandoned), "{case}");
        wallet.assert_free_but(&[], 0, &format!("{case}, abandoned"));
        if locked {
            wallet.hear_a_lock(&tx);
        } else {
            wallet.in_the_next_block(&tx);
            wallet.scan();
        }
        eventually("it goes through after all", || {
            wallet.row(&tx) != Some(Abandoned)
        });
        for when in ["after all", "a start later"] {
            wallet.assert_free_but(&[&tx], 0, &format!("{case}, {when}"));
            wallet.restart();
        }
    }
}

/// Once another payment of one of its coins is in a block, the others are back, at once and after
/// a start.
#[test]
fn dash_of_a_payment_that_can_not_go_through_is_back() {
    for listed in [false, true] {
        let wallet = Wallet::new();
        let tx = wallet.on_its_way();
        let (engine, id) = (&wallet.engine, wallet.id);
        if listed {
            super::mempool(engine, &wallet.session(), id, &tx);
            wait_stored(&wallet.session(), id, &[tx.txid()]);
        }
        let _unread = Unlisted::from_now_on(&wallet);
        wallet.restart();
        wallet.assert_free_but(&[&tx], 0, &format!("listed {listed}, a start"));
        let coin = [wallet.coins[0]];
        let other = foreign_winner(engine, &wallet.session(), id, &wallet.funded, &coin);
        wallet.in_the_next_block(&other);
        wallet.scan();
        for when in ["at once", "a start later"] {
            let case = format!("listed {listed}, another payment is in a block, {when}");
            wallet.its_blocks_again();
            eventually(&case, || wallet.shown_as_held() == 0);
            wallet.assert_free_but(&[&other], 0, &case);
            wallet.restart();
        }
    }
}

/// Where that other payment is not in a block any more, the Dash of the first is held again, also
/// after a start in between.
#[test]
fn dash_is_held_again_once_a_payment_can_go_through_again() {
    for (shown, started) in [
        (Shown::Never, false),
        (Shown::Never, true),
        (Shown::Before, false),
        (Shown::Before, true),
        (Shown::After, false),
    ] {
        let case = format!("shown {shown:?}, started {started}");
        let wallet = Wallet::new();
        let tx = wallet.on_its_way();
        let (engine, id) = (&wallet.engine, wallet.id);
        let relayed = || {
            super::mempool(engine, &wallet.session(), id, &tx);
            wait_stored(&wallet.session(), id, &[tx.txid()]);
        };
        if shown == Shown::Before {
            relayed();
        }
        let _unread = Unlisted::from_now_on(&wallet);
        wallet.restart();
        if shown == Shown::After {
            relayed();
        }
        let coin = [wallet.coins[0]];
        let other = foreign_winner(engine, &wallet.session(), id, &wallet.funded, &coin);
        wallet.in_the_next_block(&other);
        wallet.scan();
        if started {
            wallet.restart();
        }
        wallet.its_blocks_again();
        let offered = || {
            let session = wallet.session();
            wallet
                .coins
                .map(|coin| spendable(engine, &session, id, coin))
        };
        eventually(&format!("{case}: back"), || {
            offered() == [false, true, true]
        });
        wallet.replaces_the_last_block();
        eventually(&format!("{case}: held again"), || {
            offered() == [false, false, true]
        });
        wallet.its_coins_block_again();
        assert_eq!(offered(), [false, false, true], "{case}");
        let total = balances(&wallet.session(), id).total;
        assert_eq!(total, COIN, "{case}");
    }
}

/// What has the balances read.
#[derive(Debug, Clone, Copy)]
enum Reader {
    AfterASend,
    AfterABlock,
}

impl Reader {
    async fn read(self, session: &Arc<NetworkSession>, id: WalletId) {
        match self {
            Self::AfterASend => {
                let manager = session.manager().unwrap();
                session.refresh_wallet_state(&manager, id).await;
            }
            Self::AfterABlock => session.reconcile_duplicate_coins(id).await,
        }
    }
}

/// A coin of a payment that is on its way: held, but while a block has another one of it.
struct HeldCoin {
    wallet: Wallet,
    coin: OutPoint,
}

impl HeldCoin {
    fn new() -> Self {
        let wallet = Wallet::new();
        let coin = wallet.coins[0];
        let held = HeldSend {
            coins: [coin].into(),
            ..Default::default()
        };
        let session = wallet.session();
        session.hub.hold_sent(wallet.id, txid(1), held);
        (wallet.engine).block_on(session.reread_balances(wallet.id));
        let its = Self { wallet, coin };
        its.assert_total(true, "at first");
        its
    }

    /// As the store tells once it has the block, or has dropped it.
    fn is_held(&self, held: bool) {
        let hub = &self.wallet.session().hub;
        let spend = BlockSpend {
            outpoint: self.coin,
            height: 9,
            block_hash: dashcore::BlockHash::from_byte_array([9; 32]),
            spender_txid: txid(2),
        };
        match held {
            true => hub.note_block_spends(self.wallet.id, Some(8), &[]),
            false => hub.note_block_spends(self.wallet.id, None, &[spend]),
        }
    }

    fn assert_total(&self, held: bool, when: &str) {
        let session = self.wallet.session();
        session.hub.settle_rereads();
        let total = balances(&session, self.wallet.id).total;
        assert_eq!(total, if held { 2 } else { 3 } * COIN, "{when}");
        assert_eq!(
            spendable(&self.wallet.engine, &session, self.wallet.id, self.coin),
            !held,
            "{when}"
        );
    }
}

fn txid(n: u8) -> Txid {
    Txid::from_byte_array([n; 32])
}

/// The total leaves held Dash out, and counts it again once it is free, at once.
#[test]
fn the_total_leaves_out_held_dash() {
    for reader in [Reader::AfterASend, Reader::AfterABlock] {
        for held in [true, false] {
            let case = format!("{reader:?}, held {held}");
            let its = HeldCoin::new();
            let (session, id) = (its.wallet.session(), its.wallet.id);
            if held {
                its.is_held(false);
                its.assert_total(false, &case);
            }
            reconciles_done(&its.wallet.engine, &session);
            let stop = [(); 2].map(|()| Arc::new(std::sync::Barrier::new(2)));
            let [reached, release] = stop.clone();
            *session.hub.pause_balance_write.lock().unwrap() = Some((reached, release));
            let reads = session.rt.spawn({
                let session = Arc::clone(&session);
                async move { reader.read(&session, id).await }
            });
            stop[0].wait();
            its.is_held(held);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let on_its_way = || session.hub.rereads_running() > 0 && !session.hub.reread_waits();
            while on_its_way() && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let late = on_its_way();
            stop[1].wait();
            its.wallet.engine.block_on(reads).unwrap();
            assert!(!late, "{case}: the reread neither waits nor ends");
            its.assert_total(held, &case);
        }
    }
}

/// The total is right, and in time, after a coin was held and free again many times.
#[test]
fn the_total_is_right_after_many_changes() {
    let (done, ends) = std::sync::mpsc::channel();
    let changes = std::thread::spawn(move || {
        held_and_free_many_times();
        done.send(()).unwrap();
    });
    let ended = ends.recv_timeout(std::time::Duration::from_secs(120));
    assert_ne!(ended, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
    changes.join().unwrap();
}

fn held_and_free_many_times() {
    let its = HeldCoin::new();
    let (session, id) = (its.wallet.session(), its.wallet.id);
    let readers = [Reader::AfterASend, Reader::AfterABlock].map(|reader| {
        session.rt.spawn({
            let session = Arc::clone(&session);
            async move {
                for _ in 0..200 {
                    reader.read(&session, id).await;
                }
            }
        })
    });
    for turn in 0..200 {
        its.is_held(turn % 2 == 0);
        if turn % 20 == 0 {
            its.wallet.its_coins_block_again();
        }
    }
    its.is_held(true);
    for reads in readers {
        its.wallet.engine.block_on(reads).unwrap();
    }
    its.assert_total(true, "at the end");
}

/// A payment of two coins that is on its way beside another one of the first, and the app is
/// started again if `started_again`.
fn two_on_their_way(started_again: bool) -> (Wallet, Transaction, Transaction) {
    let (wallet, tx, other) = one_beside_another();
    wallet.replaces_the_last_block();
    if started_again {
        wallet.restart();
        wallet.assert_free_but(&[&tx, &other], 0, "the next start");
    }
    wallet.its_blocks_again();
    assert_eq!(wallet.row(&tx), Some(Unconfirmed));
    (wallet, tx, other)
}

fn one_beside_another() -> (Wallet, Transaction, Transaction) {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let (engine, id) = (&wallet.engine, wallet.id);
    let coin = [wallet.coins[0]];
    let other = foreign_winner(engine, &wallet.session(), id, &wallet.funded, &coin);
    wallet.in_the_next_block(&other);
    wallet.scan();
    wallet.restart();
    assert_eq!(wallet.row(&tx), Some(Unconfirmed));
    wallet.its_coins_block_again();
    wallet.assert_free_but(&[&other], 0, "in a block");
    assert_eq!(wallet.shown_as_held(), 0, "in a block");
    (wallet, tx, other)
}

/// The Dash of such a payment is held until it is abandoned, also after a start.
fn held_until_it_is_abandoned(started_again: bool) {
    let (wallet, tx, other) = two_on_their_way(started_again);
    let (engine, id, session) = (&wallet.engine, wallet.id, wallet.session());
    let offered = (wallet.coins).map(|coin| spendable(engine, &session, id, coin));
    assert_eq!(offered, [false, false, true]);
    let rate = crate::send::FeeMode::PerKb(1_000);
    let available = session.max_spendable(id, crate::send::CoinSource::Any, rate);
    assert_eq!(engine.block_on(available).unwrap(), COIN);
    drop(session);
    wallet.assert_free_but(&[&tx, &other], 0, "both are on their way");
    abandon(engine, &wallet.session(), id, tx.txid());
    wallet.its_blocks_again();
    assert_eq!(wallet.row(&tx), Some(Abandoned));
    wallet.assert_free_but(&[&other], 0, "abandoned");
}

/// The balance doesn't count it once the headers are compared either.
#[test]
fn dash_of_a_payment_on_its_way_is_not_counted_once_the_headers_are_compared() {
    let (wallet, tx, other) = one_beside_another();
    let session = wallet.session();
    wallet.mined.borrow_mut().pop().unwrap();
    let chain: Vec<_> = (FUNDED_AT..=wallet.tip.get())
        .map(|height| (height, super::block_with(wallet.block(height)).block_hash()))
        .collect();
    header_chain(&session, &chain);
    (wallet.engine).block_on(session.note_replaced_blocks());
    eventually("both are on their way", || {
        wallet.row(&other) == Some(Unconfirmed)
    });
    drop(session);
    wallet.assert_free_but(&[&tx, &other], 0, "compared");
}

/// An amount goes to Shielded and to Platform with the Dash that is free, and spends no coin
/// that a payment on its way uses.
#[test]
fn an_amount_of_the_free_dash_moves_to_shielded_and_platform() {
    use crate::platform::shielded_tests::core_max_lib_tests::{Route, amount_spends};
    for route in [Route::Shield, Route::Fund] {
        for started_again in [false, true] {
            let (wallet, ..) = two_on_their_way(started_again);
            let (engine, session) = (&wallet.engine, wallet.session());
            let spent = amount_spends(engine, &session, wallet.id, route, COIN / 2);
            let case = format!("{route:?}, started again {started_again}");
            assert!(!spent.contains(&wallet.coins[1]), "{case}: {spent:?}");
            assert_eq!(spent, [wallet.coins[2]], "{case}");
        }
    }
}

/// Max goes there with the Dash that is free too, and spends no coin that a payment on its way
/// uses.
#[test]
fn max_of_the_free_dash_moves_to_shielded_and_platform() {
    use crate::platform::shielded_tests::core_max_lib_tests::{Route, max_spends};
    for route in [Route::Shield, Route::Fund] {
        for started_again in [false, true] {
            let (wallet, ..) = two_on_their_way(started_again);
            let spent = max_spends(&wallet.engine, &wallet.session(), wallet.id, route);
            let case = format!("{route:?}, started again {started_again}");
            assert_eq!(spent, Ok(vec![wallet.coins[2]]), "{case}");
        }
    }
}

#[test]
fn dash_of_a_payment_on_its_way_is_never_counted() {
    held_until_it_is_abandoned(false);
}

#[test]
fn dash_of_a_payment_on_its_way_is_never_counted_after_a_start() {
    held_until_it_is_abandoned(true);
}

/// A locked payment's Dash is not counted after any start, whatever else that did not read.
#[test]
fn dash_of_a_locked_payment_stays_held() {
    for beside in [false, true] {
        let wallet = Wallet::new();
        let tx = wallet.on_its_way();
        super::mempool(&wallet.engine, &wallet.session(), wallet.id, &tx);
        wait_stored(&wallet.session(), wallet.id, &[tx.txid()]);
        wallet.hear_a_lock(&tx);
        let other = beside.then(|| {
            let source = CoinSource::Outpoints(vec![wallet.coins[2]]);
            let (sent, seen) = wallet.send(source, COIN, true, Handed::Over, None);
            sent.unwrap();
            let other = seen[0].0.clone();
            super::mempool(&wallet.engine, &wallet.session(), wallet.id, &other);
            wait_stored(&wallet.session(), wallet.id, &[other.txid()]);
            other
        });
        let _unread = match &other {
            Some(other) => Unlisted::without(&wallet, other.txid()),
            None => Unlisted::from_now_on(&wallet),
        };
        let spent: Vec<&Transaction> = [&tx].into_iter().chain(&other).collect();
        for start in ["a start", "another start"] {
            let case = format!("another payment {beside}, {start}");
            wallet.restart();
            let its = (wallet.session().hub.history).get(&wallet.id, &tx.txid());
            assert!(its.unwrap().instant_locked, "{case}");
            wallet.assert_free_but(&spent, 0, &case);
            wallet.its_coins_block_again();
            wallet.assert_free_but(&spent, 0, &format!("{case}, its coins' block again"));
        }
    }
}

/// A payment is held but while the chain has a block with another one of its coins.
#[test]
fn dash_is_held_but_while_a_block_has_another_payment_of_it() {
    let wallet = Wallet::new();
    wallet.on_its_way();
    let _unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    let session = wallet.session();
    let another = |height: u32| BlockSpend {
        outpoint: wallet.coins[0],
        height,
        block_hash: dashcore::BlockHash::all_zeros(),
        spender_txid: Txid::all_zeros(),
    };
    let held = 2 * COIN;
    assert_eq!(wallet.shown_as_held(), held);
    let steps = [
        (None, vec![another(TIP + 5)], 0),
        (None, vec![another(TIP + 3)], 0),
        (Some(TIP + 4), vec![], 0),
        (Some(TIP + 2), vec![], held),
        (Some(TIP + 1), vec![another(TIP + 2)], 0),
        (Some(TIP + 1), vec![], held),
    ];
    for (step, (cut, spends, left)) in steps.into_iter().enumerate() {
        session.hub.note_block_spends(wallet.id, cut, &spends);
        assert_eq!(wallet.shown_as_held(), left, "step {step}");
    }
}

/// A payment that can't go through any more gives back only what no other one on its way uses.
#[test]
fn dash_another_payment_uses_stays_held() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let _unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    let session = wallet.session();
    let shared = HeldSend {
        coins: BTreeSet::from([wallet.coins[1]]),
        ..Default::default()
    };
    (session.hub).hold_sent(wallet.id, Txid::all_zeros(), shared);
    drop(session);
    let coin = [wallet.coins[0]];
    let (engine, id) = (&wallet.engine, wallet.id);
    let other = foreign_winner(engine, &wallet.session(), id, &wallet.funded, &coin);
    wallet.in_the_next_block(&other);
    wallet.scan();
    wallet.its_blocks_again();
    eventually("only the shared one is held", || {
        wallet.shown_as_held() == COIN
    });
    let session = wallet.session();
    let offered = wallet
        .coins
        .map(|coin| spendable(engine, &session, id, coin));
    assert_eq!(offered, [false, false, true]);
    assert_eq!(wallet.row(&tx), None);
}

/// A payment stored with its coins alone holds them after any start, also once their block is
/// scanned again.
#[test]
fn dash_of_a_payment_without_its_copy_stays_held() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let session = wallet.session();
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    let copy = format!("senttx:{}", tx.txid());
    (appdb.set_setting(&wallet.id.to_string(), &copy, Some(""))).unwrap();
    drop((appdb, session));
    for start in ["a start", "another start"] {
        wallet.restart();
        assert_eq!(wallet.row(&tx), None, "{start}");
        wallet.assert_free_but(&[&tx], 0, start);
        wallet.its_coins_block_again();
        wallet.assert_free_but(&[&tx], 0, &format!("{start}, its coins' block again"));
    }
}

/// Remove unconfirmed brings back the Dash of a payment that no row shows.
#[test]
fn dash_of_a_removed_payment_is_back() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let (engine, id) = (&wallet.engine, wallet.id);
    let session = wallet.session();
    let copy = format!("senttx:{}", tx.txid());
    let appdb = Arc::clone(&session.live().unwrap().appdb);
    (appdb.set_setting(&id.to_string(), &copy, Some("zz"))).unwrap();
    drop((appdb, session));
    wallet.restart();
    assert_eq!(wallet.row(&tx), None);
    wallet.assert_free_but(&[&tx], 0, "a start");
    let session = wallet.session();
    start_offline_spv(engine, &session);
    let removed = engine.block_on(session.drop_unconfirmed(Some(id))).unwrap();
    assert_eq!(removed, 1);
    drop(session);
    wallet.its_blocks_again();
    wallet.assert_free_but(&[], 0, "removed");
    assert_eq!(wallet.shown_as_held(), 0, "removed");
}

/// Where no start lists the payment, removing the wallet and restoring it from its recovery
/// phrase brings the Dash back.
#[test]
fn a_wallet_restored_from_its_phrase_holds_nothing() {
    let wallet = Wallet::new();
    let tx = wallet.on_its_way();
    let unlisted = Unlisted::from_now_on(&wallet);
    wallet.restart();
    wallet.assert_held(&tx, "a start");
    let session = wallet.session();
    remove(&wallet.engine, &session, wallet.id);
    assert_eq!(restore(&wallet.engine, &session, PHRASE), wallet.id);
    drop(session);
    wallet.scan();
    wallet.assert_free_but(&[], 0, "restored");
    assert_eq!(wallet.shown_as_held(), 0, "restored");
    drop(unlisted);
    wallet.restart();
    wallet.assert_free_but(&[], 0, "a start later");
}
