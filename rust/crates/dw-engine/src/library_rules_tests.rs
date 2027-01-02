//! What putting coins back relies on in the library. A test here that fails on a newer library
//! means that `crate::returned_coins` has to be looked at again.

use platform_wallet::PlatformWalletInfo;
use platform_wallet::changeset::BlockSpend;
use platform_wallet::key_wallet_manager::WalletEvent;

use super::*;

impl Wallet {
    fn with_both<T: Send + 'static>(
        &self,
        f: impl FnOnce(&key_wallet::Wallet, &mut PlatformWalletInfo) -> T + Send + 'static,
    ) -> T {
        let (session, id) = (self.session(), self.id);
        let manager = session.manager().unwrap();
        self.engine.block_on(async move {
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
            f(wallet, info)
        })
    }

    /// Whether the store has a block that spends `coin`.
    fn stored_as_spent(&self, coin: OutPoint) -> bool {
        self.settled();
        let persister = Arc::clone(&self.session().live().unwrap().persister);
        let spends = persister.block_spent_outpoints(&self.id.0).unwrap();
        spends.contains_key(&coin)
    }

    fn goes_back_to(&self, height: u32) {
        let (session, id) = (self.session(), self.id);
        let s = Arc::clone(&session);
        let back = session.on_runtime(async move {
            let manager = s.manager()?;
            s.rewind_recorded(&manager, id, height).await
        });
        self.engine.block_on(back).unwrap();
    }
}

/// `restore_utxos` puts a coin in the account of its address, claimed or not, once. It doesn't
/// put in one that a block it remembers spends, gives back one of no account, and leaves the
/// balance to `update_balance`.
#[test]
fn library_a_coin_is_put_in_the_account_of_its_address() {
    let wallet = with_final_coins();
    let coin = wallet.coins[0];
    let utxo = wallet.held(coin).unwrap();
    wallet.lacks(&[coin]);
    let to = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    wallet.with_both(move |wallet, info| {
        let total = info.core_wallet.balance().total();
        crate::history_ops::restore_spent_claims(info, &[(coin, None)]);
        let core = &mut info.core_wallet;
        for _ in 0..2 {
            let left = core.restore_utxos(wallet, [utxo.clone()]).unwrap();
            assert!(left.is_empty());
            let accounts = core.accounts.all_funding_accounts();
            let has = accounts.iter().filter(|a| a.utxos.contains_key(&coin));
            assert_eq!(has.count(), 1);
        }
        assert_eq!(core.balance().total(), total);
        core.update_balance();
        assert_eq!(core.balance().total(), total + COIN);
        let mut foreign = utxo.clone();
        foreign.outpoint.vout += 50;
        foreign.txout.script_pubkey = to.script_pubkey();
        foreign.address = to;
        let left = core.restore_utxos(wallet, [foreign.clone()]).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].outpoint, foreign.outpoint);
    });
    let gone = wallet.coins[1];
    let utxo = wallet.held(gone).unwrap();
    wallet.lacks(&[gone]);
    wallet.in_the_next_block(&wallet.leaves_nothing(gone));
    wallet.scan();
    wallet.with_both(move |wallet, info| {
        let core = &mut info.core_wallet;
        assert!(core.observed_spent_outpoints().contains_key(&gone));
        core.restore_utxos(wallet, [utxo]).unwrap();
        let accounts = core.accounts.all_funding_accounts();
        assert!(!accounts.iter().any(|a| a.utxos.contains_key(&gone)));
    });
}

/// A block that spends a coin is stored if the wallet has the coin, claims it, or has a payment
/// of it that is in no block. Else it isn't.
#[test]
fn library_a_blocks_spend_is_stored_for_a_coin_it_has_or_claims() {
    for (case, stored) in [
        ("it has the coin", true),
        ("it lacks the coin", false),
        ("it claims the coin", true),
        ("it has a payment of the coin", true),
    ] {
        let wallet = with_final_coins();
        let coin = wallet.coins[0];
        let gone = wallet.leaves_nothing(coin);
        match case {
            "it has the coin" => {}
            "it has a payment of the coin" => {
                let source = CoinSource::Outpoints(vec![coin]);
                wallet.out_again(source, COIN, true, false);
            }
            _ => wallet.lacks(&[coin]),
        }
        if case == "it claims the coin" {
            wallet.with_both(move |_, info| {
                crate::history_ops::restore_spent_claims(info, &[(coin, None)]);
            });
        }
        wallet.in_the_next_block(&gone);
        wallet.scan();
        if stored {
            eventually(case, || wallet.stored_as_spent(coin));
        } else {
            assert!(wallet.is_stored(), "{case}");
            assert!(!wallet.stored_as_spent(coin), "{case}");
        }
    }
}

/// After the synced height is lowered, a block that spends a coin which the wallet has by now takes
/// it out. A coin whose own transaction is final isn't given again. `account_generation` counts that.
#[test]
fn library_a_lower_height_takes_a_used_coin_out() {
    let wallet = with_final_coins();
    let [kept, gone, _] = wallet.coins;
    let utxo = wallet.held(gone).unwrap();
    wallet.lacks(&[kept, gone]);
    wallet.in_the_next_block(&wallet.leaves_nothing(gone));
    wallet.scan();
    wallet.chain_locked();
    assert!(!wallet.stored_as_spent(gone));
    wallet.with_both(move |wallet, info| {
        let core = &mut info.core_wallet;
        core.restore_utxos(wallet, [utxo]).unwrap();
    });
    assert!(wallet.held(gone).is_some());
    let reads = || wallet.with_core(|core| core.account_generation());
    let before = reads();
    wallet.goes_back_to(FUNDED_AT - 1);
    assert!(reads() > before);
    assert_eq!(
        synced(&wallet.engine, &wallet.session(), wallet.id),
        FUNDED_AT - 1
    );
    wallet.scan();
    assert!(wallet.held(gone).is_none());
    assert!(wallet.stored_as_spent(gone));
    assert!(wallet.held(kept).is_none());
}

/// One event names all coins that a beaten payment and those built on it give back, and the block
/// of the other payment if it is in one.
#[test]
fn library_one_event_names_the_coins_of_a_beaten_chain() {
    for locked in [false, true] {
        let wallet = with_final_coins();
        wallet.restart();
        let (engine, id) = (&wallet.engine, wallet.id);
        let source = CoinSource::Outpoints(wallet.coins[..2].to_vec());
        let first = wallet.out_again(source, COIN, false, false);
        let own = own_scripts(engine, &wallet.session(), id);
        let change = super::super::super::own_spend_disk_tests::change_of(&first, &own);
        let source = CoinSource::Outpoints(vec![change, wallet.coins[2]]);
        let second = wallet.out_again(source, COIN, false, false);
        let other = rival(engine, &wallet.session(), id, &wallet.funded, 0);
        if locked {
            mempool(engine, &wallet.session(), id, &other);
        }
        let mut events =
            super::super::super::own_spend_disk_tests::events_from(engine, &wallet.session());
        if locked {
            wallet.hear_a_lock(&other);
        } else {
            wallet.in_the_next_block(&other);
            wallet.scan();
        }
        let mut swept = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let WalletEvent::TransactionsSwept {
                txids,
                superseded_by,
                winner_block,
                released_outpoints,
                ..
            } = event
            {
                let txids: BTreeSet<Txid> = txids.into_iter().collect();
                let coins: BTreeSet<OutPoint> = (released_outpoints.into_iter())
                    .filter(|coin| !txids.contains(&coin.txid))
                    .collect();
                swept.push((
                    txids,
                    superseded_by,
                    winner_block.map(|b| b.height()),
                    coins,
                ));
            }
        }
        let block = (!locked).then(|| wallet.tip.get());
        let txids = BTreeSet::from([first.txid(), second.txid()]);
        let coins = BTreeSet::from([wallet.coins[1], wallet.coins[2]]);
        assert_eq!(swept, [(txids, other.txid(), block, coins)], "{locked}");
    }
}

/// Which payments can't go through any more is asked at every block: only blocks with another
/// payment of an open one's coin are looked up, however many payments were confirmed.
#[test]
fn only_blocks_with_another_payment_are_looked_up() {
    use key_wallet::transaction_checking::{BlockInfo, TransactionContext};
    const CONFIRMED: u32 = 500;
    let wallet = with_final_coins();
    let session = wallet.session();
    let hash = super::super::super::block_with(wallet.block(FUNDED_AT)).block_hash();
    let other = Txid::from_byte_array([9; 32]);
    let open = session.hub.history.with_wallet(wallet.id, |h| {
        let like = h.txs[&wallet.funded.txid()].clone();
        let mut spends = Vec::new();
        let mut last = None;
        for n in 0..=CONFIRMED {
            let mut entry = like.clone();
            entry.context = TransactionContext::Mempool;
            entry.tx.lock_time = n + 1;
            entry.tx.input[0].previous_output = OutPoint::new(Txid::from_byte_array([8; 32]), n);
            let (txid, outpoint) = (entry.tx.txid(), entry.tx.input[0].previous_output);
            h.txs.insert(txid, entry);
            last = Some(txid);
            spends.push(BlockSpend {
                outpoint,
                height: if n == CONFIRMED { FUNDED_AT } else { n },
                block_hash: hash,
                spender_txid: if n == CONFIRMED { other } else { txid },
            });
        }
        h.note_block_spends(&spends);
        for spend in &spends[..CONFIRMED as usize] {
            let block = BlockInfo::new(spend.height, hash, 1);
            h.txs.get_mut(&spend.spender_txid).unwrap().context =
                TransactionContext::InBlock(block);
        }
        assert_eq!(h.rival_blocks(), BTreeSet::from([FUNDED_AT]));
        last.unwrap()
    });
    let since = Instant::now();
    for _ in 0..20 {
        let lost = wallet.engine.block_on(session.lost_for_good(wallet.id));
        assert_eq!(lost, BTreeSet::from([open]));
    }
    println!("{CONFIRMED} confirmed: {:?} each", since.elapsed() / 20);
}
