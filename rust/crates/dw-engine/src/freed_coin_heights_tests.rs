//! The height from which on a coin that is free again is checked: no higher than where the wallet
//! stopped watching it, and no lower.

use super::*;

/// A payment of two coins is under way, and the store isn't asked yet whether the second is free.
/// Returns that wallet, another payment of the first coin, and one of the second that leaves the
/// wallet nothing.
fn two_coins_under_way() -> (Wallet, Transaction, Transaction) {
    let wallet = with_final_coins();
    wallet.restart();
    sends_two_coins(wallet)
}

fn sends_two_coins(wallet: Wallet) -> (Wallet, Transaction, Transaction) {
    let two = CoinSource::Outpoints(wallet.coins[..2].to_vec());
    wallet.out_again(two, 2 * COIN - COIN / 4, false, false);
    let other = rival(
        &wallet.engine,
        &wallet.session(),
        wallet.id,
        &wallet.funded,
        0,
    );
    let gone = wallet.leaves_nothing(wallet.coins[1]);
    (wallet, other, gone)
}

/// What comes together with the lock of the other payment.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Moment {
    /// The lock is heard, then the next block is read.
    LockFirst,
    /// The same, and the next block was there before the lock, but not read yet.
    BlockIsThere,
    /// The wallet has both, and the app hears of the lock after it knows the new height.
    Together,
    /// The next block is read, then the lock is heard.
    BlockFirst,
}

impl Wallet {
    /// The wallet hears the lock of `locked` and reads the next block with `mined` in it.
    fn hears_and_reads(&self, locked: &Transaction, mined: &Transaction, moment: Moment) {
        let (engine, session, id) = (&self.engine, self.session(), self.id);
        let read = || {
            self.in_the_next_block(mined);
            self.scan();
        };
        match moment {
            Moment::LockFirst | Moment::BlockIsThere => {
                if moment == Moment::BlockIsThere {
                    let next = self.tip.get() + 1;
                    let chain: Vec<_> = (FUNDED_AT..next)
                        .map(|h| (h, self.block(h)))
                        .chain([(next, [self.block(next), vec![mined.clone()]].concat())])
                        .map(|(h, txs)| (h, super::super::super::block_with(txs).block_hash()))
                        .collect();
                    header_chain(&session, &chain);
                    super::super::super::scanned_block_tests::headers_up_to(
                        &session,
                        SyncState::Syncing,
                        next,
                    );
                }
                mempool(engine, &session, id, locked);
                self.hear_a_lock(locked);
                read();
            }
            Moment::BlockFirst => {
                read();
                relay(engine, &session, id, locked);
                self.hear_a_lock(locked);
            }
            Moment::Together => {
                mempool(engine, &session, id, locked);
                self.in_the_next_block(mined);
                let height = self.tip.get();
                let block = super::super::super::block_with(self.block(height));
                let chain: Vec<_> = (FUNDED_AT..=height)
                    .map(|h| {
                        (
                            h,
                            super::super::super::block_with(self.block(h)).block_hash(),
                        )
                    })
                    .collect();
                header_chain(&session, &chain);
                let lock = dashcore::InstantLock {
                    txid: locked.txid(),
                    inputs: locked.input.iter().map(|i| i.previous_output).collect(),
                    ..Default::default()
                };
                let manager = session.manager().unwrap();
                let (tx, hub) = (locked.clone(), Arc::clone(&session.hub));
                let events = engine.block_on(async move {
                    use platform_wallet::key_wallet_manager::WalletInterface;
                    let wm = manager.wallet_manager_arc();
                    let mut wm = wm.write().await;
                    let mut heard = wm.subscribe_events();
                    wm.process_mempool_instant_send_lock(&tx, lock).await;
                    let wallets = BTreeSet::from([id.0]);
                    wm.process_block_for_wallets(&block, block.block_hash(), height, &wallets)
                        .await;
                    wm.update_wallet_synced_height(&id.0, height);
                    hub.take_core(id, &wm.get_wallet_info(&id.0).unwrap().core_wallet);
                    std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
                });
                use dash_spv::EventHandler;
                for event in &events {
                    session.hub.on_wallet_event(event);
                }
                lock_heard(&session, locked);
                session.hub.settle_rereads();
            }
        }
        super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
    }

    /// What can be sent is `most`, and the second coin is not among it.
    fn has_only(&self, most: u64, when: &str) {
        for start in ["open", "a start"] {
            let figures = self.figures();
            let gone = figures.coins.contains(&self.coins[1]);
            assert_eq!(
                (figures.most, gone),
                (most, false),
                "{when}, {start}: {figures:?}"
            );
            self.restart();
        }
    }

    /// Waits until the second coin is held and that is stored.
    fn holds_the_second(&self) {
        let session = self.session();
        eventually("the coin is held", || {
            super::super::super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
            session.hub.look_for_returned(self.id);
            (session.hub.rescan_held(&self.id)).contains(&self.coins[1])
        });
        super::super::super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
    }
}

/// The next block spends the coin in the moment in which a lock frees it: it is gone, whichever
/// the app hears of first.
#[test]
fn a_coin_that_goes_with_the_next_block_after_a_lock_stays_out() {
    for moment in [
        Moment::LockFirst,
        Moment::BlockIsThere,
        Moment::Together,
        Moment::BlockFirst,
    ] {
        for unread in [false, true] {
            let (wallet, other, gone) = two_coins_under_way();
            let session = wallet.session();
            session.hub.returned_unread.store(unread, Ordering::SeqCst);
            wallet.hears_and_reads(&other, &gone, moment);
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            session.hub.look_for_returned(wallet.id);
            wallet.another_block();
            wallet.chain_locked();
            wallet.another_block();
            drop(session);
            let case = format!("{moment:?}, the store is asked later {unread}");
            wallet.has_only(COIN + COIN / 2 - 1_000, &case);
        }
    }
}

/// Several blocks are replaced while the coin waits, from below where the wallet stopped watching
/// it, and a new one of them spends it.
#[test]
fn a_coin_that_goes_in_one_of_several_new_blocks_stays_out() {
    for at in [1, 2, 3] {
        for ends in [false, true] {
            let (wallet, other, gone) = two_coins_under_way();
            let fork = wallet.tip.get();
            wallet.tip.set(fork + 2);
            wallet.scan();
            let session = wallet.session();
            session.hub.returned_unread.store(true, Ordering::SeqCst);
            mempool(&wallet.engine, &session, wallet.id, &other);
            wallet.hear_a_lock(&other);
            super::super::super::deliver(&wallet.engine, &session, wallet.id, move |wm| {
                Box::pin(async move {
                    use platform_wallet::key_wallet_manager::WalletInterface;
                    wm.truncate_above(fork).unwrap();
                })
            });
            wallet.mined.borrow_mut().push((fork + at, gone));
            wallet.tip.set(fork + 3);
            wallet.scan();
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            session.hub.returned_stays.store(ends, Ordering::SeqCst);
            drop(session);
            wallet.until_stored();
            let wallet = if ends {
                wallet.holds_the_second();
                wallet.stored()
            } else {
                wallet
            };
            wallet.scan();
            wallet.another_block();
            wallet.chain_locked();
            wallet.another_block();
            let case = format!("block {at} of the new ones, opened anew {ends}");
            wallet.has_only(COIN + COIN / 2 - 1_000, &case);
        }
    }
}

/// The wallet is opened anew while the coin is held.
#[test]
fn a_coin_is_right_after_a_start_too() {
    for goes in [true, false] {
        let (wallet, other, gone) = two_coins_under_way();
        let session = wallet.session();
        session.hub.returned_unread.store(true, Ordering::SeqCst);
        mempool(&wallet.engine, &session, wallet.id, &other);
        wallet.hear_a_lock(&other);
        if goes {
            wallet.in_the_next_block(&gone);
            wallet.scan();
        }
        wallet.another_block();
        session.hub.returned_stays.store(true, Ordering::SeqCst);
        session.hub.returned_unread.store(false, Ordering::SeqCst);
        wallet.holds_the_second();
        let anew = wallet.stored();
        assert_eq!(anew.total(), COIN + COIN / 2 - 1_000, "goes {goes}");
        anew.scan();
        anew.settled();
        anew.another_block();
        let back = if goes { 0 } else { COIN };
        assert_eq!(anew.total(), COIN + COIN / 2 - 1_000 + back, "goes {goes}");
    }
}

/// A coin from before the start that another payment uses stays as it is when a later one is free
/// again.
#[test]
fn older_coins_stay_as_they_are() {
    for locked in [true, false] {
        for first in [true, false] {
            let wallet = Wallet::new();
            let (engine, id) = (&wallet.engine, wallet.id);
            let to = fresh_address(engine, &wallet.session(), id);
            let more = funding(50, &[to], COIN);
            wallet.in_the_next_block(&more);
            wallet.scan();
            let coin = OutPoint::new(more.txid(), 0);
            let half = COIN / 2 - 1_000;
            let most = if locked {
                let other = rival(engine, &wallet.session(), id, &more, 0);
                mempool(engine, &wallet.session(), id, &other);
                wallet.hear_a_lock(&other);
                wait_stored(&wallet.session(), id, &[other.txid()]);
                2 * COIN + 2 * half
            } else {
                wallet.out_again(CoinSource::Outpoints(vec![coin]), COIN, true, false);
                let owner = &more.output[0].script_pubkey;
                let owner =
                    dashcore::Address::from_script(owner, dashcore::Network::Regtest).unwrap();
                let outputs = vec![(super::super::super::elsewhere(), COIN - 1_000)];
                let gone = super::super::super::spend_of(coin, outputs);
                let session = wallet.session();
                let gone =
                    super::super::super::signed_by_wallet(engine, &session, id, &owner, gone);
                wallet.in_the_next_block(&gone);
                wallet.scan();
                2 * COIN + half
            };
            wallet.restart();
            let source = CoinSource::Outpoints(wallet.coins[..2].to_vec());
            wallet.out_again(source, COIN, false, false);
            let session = wallet.session();
            session.hub.returned_unread.store(true, Ordering::SeqCst);
            let beats = rival(engine, &session, id, &wallet.funded, 0);
            let lock = || {
                mempool(engine, &session, id, &beats);
                wallet.hear_a_lock(&beats);
            };
            if first {
                lock();
            }
            if !locked {
                let fork = wallet.tip.get() - 1;
                wallet.mined.borrow_mut().pop().unwrap();
                super::super::super::deliver(engine, &session, id, move |wm| {
                    Box::pin(async move {
                        use platform_wallet::key_wallet_manager::WalletInterface;
                        wm.truncate_above(fork).unwrap();
                    })
                });
            }
            if !first {
                lock();
            }
            wallet.scan();
            wallet.another_block();
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            session.hub.look_for_returned(id);
            drop(session);
            if !locked {
                wallet.until_stored();
            }
            let case = format!("locked {locked}, the lock first {first}");
            for start in ["open", "a start"] {
                let figures = wallet.figures();
                assert!(
                    !figures.coins.contains(&coin),
                    "{case}, {start}: {figures:?}"
                );
                assert_eq!(figures.most, most, "{case}, {start}: {figures:?}");
                wallet.restart();
            }
        }
    }
}

/// Two payments of two coins each are beaten, one block apart. The lower height counts for both,
/// and a coin that becomes free later doesn't raise it.
#[test]
fn the_lowest_height_counts_for_several_coins() {
    for later in [false, true] {
        let wallet = with_final_coins();
        let (engine, id) = (&wallet.engine, wallet.id);
        let to = [(); 2].map(|()| fresh_address(engine, &wallet.session(), id));
        let more = funding(50, &to, COIN);
        wallet.in_the_next_block(&more);
        wallet.scan();
        wallet.restart();
        let pays = |coins: Vec<OutPoint>| {
            wallet.out_again(CoinSource::Outpoints(coins), COIN + COIN / 2, false, false)
        };
        pays(wallet.coins[..2].to_vec());
        pays([0, 1].map(|n| OutPoint::new(more.txid(), n)).to_vec());
        let gone = wallet.leaves_nothing(wallet.coins[1]);
        let session = wallet.session();
        session.hub.returned_unread.store(true, Ordering::SeqCst);
        let beats = |paid: &Transaction| {
            let other = rival(engine, &session, id, paid, 0);
            mempool(engine, &session, id, &other);
            wallet.hear_a_lock(&other);
        };
        beats(&wallet.funded);
        wallet.in_the_next_block(&gone);
        wallet.scan();
        if later {
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            session.hub.returned_stays.store(true, Ordering::SeqCst);
            session.hub.look_for_returned(id);
            super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
        }
        beats(&more);
        wallet.another_block();
        session.hub.returned_unread.store(false, Ordering::SeqCst);
        session.hub.returned_stays.store(false, Ordering::SeqCst);
        session.hub.look_for_returned(id);
        wallet.another_block();
        wallet.chain_locked();
        wallet.another_block();
        drop(session);
        let total = 2 * COIN + 2 * (COIN / 2 - 1_000);
        wallet.has_only(total, &format!("the second one later {later}"));
    }
}

/// A height that isn't known counts as a lower one.
#[test]
fn an_unknown_height_counts_as_lower() {
    let read = |heard_height, synced_height| {
        crate::events::WalletState {
            heard_height,
            synced_height,
            processed_height: 120,
            ..Default::default()
        }
        .heard_to()
    };
    assert_eq!(read(None, 110), 109);
    assert_eq!(
        read(Some(108), 110),
        108,
        "the wallet is ahead of what was told"
    );
    assert_eq!(read(Some(110), 90), 90, "a replay runs");
    let in_block = Watched::in_block(111, 110);
    assert_eq!((in_block.to, in_block.from), (111, 110));
    let with_a_gap = Watched::in_block(115, 110);
    assert_eq!((with_a_gap.to, with_a_gap.from), (110, 110));
    let coin = OutPoint::null();
    let noted = |watched| Returned::of(BTreeSet::from([coin]), BTreeSet::new(), watched);
    let mut waiting = noted(Some(Watched::to(100)));
    waiting.add(noted(Some(Watched::to(130))));
    assert_eq!(waiting.watched[&coin], Watched::to(100));
    waiting.replaced_above(90);
    assert_eq!(waiting.watched[&coin], Watched::to(90));
    waiting.add(noted(None));
    assert!(waiting.watched.is_empty(), "from its own block on");
    waiting.add(noted(Some(Watched::to(130))));
    assert!(waiting.watched.is_empty(), "and that stays so");
}

/// A locked payment of a coin, a start and a Rescan: once that payment is in a block the balance
/// is right, without another start.
#[test]
fn the_balance_is_right_once_the_payment_is_in_a_block() {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let other = rival(engine, &wallet.session(), id, &wallet.funded, 0);
    mempool(engine, &wallet.session(), id, &other);
    wallet.hear_a_lock(&other);
    wait_stored(&wallet.session(), id, &[other.txid()]);
    wallet.restart();
    wallet.rescans_from(FUNDED_AT);
    wallet.scan();
    wallet.settled();
    wallet.in_the_next_block(&other);
    wallet.scan();
    let right = 2 * COIN + COIN / 2 - 1_000;
    for start in ["open", "a start"] {
        let figures = wallet.figures();
        assert_eq!(
            (figures.total, figures.most),
            (right, right),
            "{start}: {figures:?}"
        );
        wallet.restart();
    }
}

/// The app finds that blocks were cut off before it is told, and hears of the height from before
/// that in between: what is read after the cut counts as read since. A new block spends the coin.
#[test]
fn a_cut_found_first_lowers_the_height() {
    for (lock_is_told, at) in [
        ("after the cut", 1),
        ("before the cut", 1),
        ("after the cut", 2),
    ] {
        let (wallet, other, gone) = two_coins_under_way();
        let (engine, session, id) = (&wallet.engine, wallet.session(), wallet.id);
        session.hub.returned_unread.store(true, Ordering::SeqCst);
        mempool(engine, &session, id, &other);
        let fork = wallet.tip.get();
        wallet.tip.set(fork + 1);
        wallet.scan();
        let read: Vec<_> = (fork + 2..=fork + 3)
            .map(|height| {
                (
                    height,
                    super::super::super::block_with(wallet.block(height)),
                )
            })
            .collect();
        wallet.mined.borrow_mut().push((fork + at, gone));
        let new: Vec<_> = (fork + 1..=fork + 3)
            .map(|height| {
                let mut txs = wallet.block(height);
                txs[0].lock_time += 1_000;
                (height, super::super::super::block_with(txs))
            })
            .collect();
        let lock = dashcore::InstantLock {
            txid: other.txid(),
            inputs: other.input.iter().map(|i| i.previous_output).collect(),
            ..Default::default()
        };
        let (manager, hub, tx) = (
            session.manager().unwrap(),
            Arc::clone(&session.hub),
            other.clone(),
        );
        let before = lock_is_told == "before the cut";
        let events = engine.block_on(async move {
            use platform_wallet::key_wallet_manager::WalletInterface;
            let wm = manager.wallet_manager_arc();
            let mut wm = wm.write().await;
            let mut heard = wm.subscribe_events();
            let wallets = BTreeSet::from([id.0]);
            for (height, block) in &read {
                wm.process_block_for_wallets(block, block.block_hash(), *height, &wallets)
                    .await;
                wm.update_wallet_synced_height(&id.0, *height);
            }
            if before {
                wm.process_mempool_instant_send_lock(&tx, lock.clone())
                    .await;
            }
            wm.truncate_above(fork).unwrap();
            if !before {
                wm.process_mempool_instant_send_lock(&tx, lock).await;
            }
            hub.detect_truncation(id, &wm.get_wallet_info(&id.0).unwrap().core_wallet);
            let found = hub.wallet_state(&id).unwrap().heard_to();
            assert_eq!(found, fork, "the cut is found first");
            let (height, last) = new.last().unwrap();
            wm.apply_chain_lock(dashcore::ChainLock {
                block_height: *height,
                block_hash: last.block_hash(),
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
            for (height, block) in &new {
                wm.process_block_for_wallets(block, block.block_hash(), *height, &wallets)
                    .await;
                wm.update_wallet_synced_height(&id.0, *height);
            }
            std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
        });
        use dash_spv::EventHandler;
        for event in &events {
            session.hub.on_wallet_event(event);
        }
        lock_heard(&session, &other);
        session.hub.settle_rereads();
        wallet.tip.set(fork + 3);
        session.hub.returned_unread.store(false, Ordering::SeqCst);
        drop(session);
        wallet.until_stored();
        wallet.another_block();
        let case = format!("the lock is told {lock_is_told}, block {at}");
        wallet.has_only(COIN + COIN / 2 - 1_000, &case);
    }
}

/// Blocks are replaced and others read up to the same height, and the app has heard of none of
/// it yet. One of the new ones spends a coin that waits since before.
#[test]
fn a_cut_not_heard_of_yet_lowers_the_height() {
    for store in [
        "tells",
        "is lost",
        "tells late",
        "told nothing yet",
        "is lost, and tells late",
        "fails",
    ] {
        for (freed, at) in [("before", 1), ("before", 3), ("after", 1)] {
            let wallet = with_final_coins();
            let fork = wallet.tip.get();
            let opened_just_now = store == "told nothing yet";
            let (wallet, other, gone) = if opened_just_now {
                wallet.tip.set(fork + 3);
                wallet.scan();
                let session = wallet.session.take().unwrap();
                *wallet.session.borrow_mut() =
                    Some(super::super::super::reopen(&wallet.engine, session));
                // As after a wallet is opened while the others are read.
                let session = wallet.session();
                let manager = Arc::clone(&session.live().unwrap().manager);
                wallet.engine.block_on(session.follow_forks(&manager));
                drop((session, manager));
                sends_two_coins(wallet)
            } else {
                wallet.restart();
                let (wallet, other, gone) = sends_two_coins(wallet);
                wallet.tip.set(fork + 3);
                wallet.scan();
                (wallet, other, gone)
            };
            assert_eq!(
                synced(&wallet.engine, &wallet.session(), wallet.id),
                fork + 3,
                "{store}"
            );
            let (engine, session, id) = (&wallet.engine, wallet.session(), wallet.id);
            let held = store.ends_with("tells late") || opened_just_now;
            let cut = |c: &platform_wallet::changeset::PlatformWalletChangeSet| {
                (c.core.as_ref()).is_some_and(|core| core.block_spends_truncated_above.is_some())
            };
            let live = session.live().unwrap();
            let untold = live.replay.is_lost_or_untold(id).1;
            assert_eq!(untold, opened_just_now, "{store}");
            let gates = Arc::new((std::sync::Barrier::new(2), std::sync::Barrier::new(2)));
            if store.starts_with("is lost") {
                live.replay.lose_scan(id);
            }
            match store {
                _ if held => {
                    *live.store.hold_store.lock().unwrap() =
                        Some((Box::new(cut) as _, Arc::clone(&gates)));
                }
                "fails" => *live.store.fail_store.lock().unwrap() = Some(Box::new(cut) as _),
                _ => {}
            }
            session.hub.returned_unread.store(true, Ordering::SeqCst);
            mempool(engine, &session, id, &other);
            if freed == "before" {
                wallet.hear_a_lock(&other);
                super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
            }
            wallet.mined.borrow_mut().push((fork + at, gone));
            let read: Vec<_> = (fork + 1..=fork + 3)
                .map(|height| {
                    let mut txs = wallet.block(height);
                    txs[0].lock_time += 1_000;
                    (height, super::super::super::block_with(txs))
                })
                .collect();
            let lock = dashcore::InstantLock {
                txid: other.txid(),
                inputs: other.input.iter().map(|i| i.previous_output).collect(),
                ..Default::default()
            };
            let (manager, tx, after) =
                (session.manager().unwrap(), other.clone(), freed == "after");
            let events = engine.block_on(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let mut heard = wm.subscribe_events();
                let wallets = BTreeSet::from([id.0]);
                if after {
                    wm.process_mempool_instant_send_lock(&tx, lock).await;
                }
                wm.truncate_above(fork).unwrap();
                for (height, block) in &read {
                    if *height == fork + 3 {
                        wm.apply_chain_lock(dashcore::ChainLock {
                            block_height: *height,
                            block_hash: block.block_hash(),
                            signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
                        });
                    }
                    wm.process_block_for_wallets(block, block.block_hash(), *height, &wallets)
                        .await;
                    wm.update_wallet_synced_height(&id.0, *height);
                }
                std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
            });
            use dash_spv::EventHandler;
            use platform_wallet::events::WalletEvent;
            let is_cut = |event: &_| matches!(event, WalletEvent::ChainTruncated { .. });
            let cut_at = events.iter().position(is_cut).expect(store);
            let (first, rest) = events.split_at(cut_at);
            for event in first {
                session.hub.on_wallet_event(event);
            }
            let replay = session.live().unwrap().replay;
            let waits = session.hub.returned_coins(&id);
            assert!(
                waits.is_some_and(|w| w.coins.contains(&wallet.coins[1])),
                "{store}"
            );
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            if held {
                gates.0.wait();
                for _ in 0..10 {
                    session.hub.look_for_returned(id);
                    super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
                }
                let coin = wallet.coins[1];
                assert!(
                    wallet.held(coin).is_none() || session.hub.rescan_held(&id).contains(&coin),
                    "{store}: before it is stored"
                );
                gates.1.wait();
            }
            for _ in 0..40 {
                engine.block_on(replay.settled());
                session.hub.look_for_returned(id);
                super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
                std::thread::sleep(Duration::from_millis(10));
            }
            for event in rest {
                session.hub.on_wallet_event(event);
            }
            session.hub.settle_rereads();
            drop((session, live, replay));
            if store == "fails" {
                // Nothing more is stored until the next start, so the coin stays out until then.
                (0..3).for_each(|_| wallet.another_block());
                assert!(!wallet.is_stored());
            } else {
                wallet.until_stored();
            }
            wallet.another_block();
            if store == "fails" {
                wallet.restart();
                let figures = wallet.figures();
                assert!(!figures.coins.contains(&wallet.coins[1]), "{figures:?}");
                assert!(figures.most < 2 * COIN, "{figures:?}");
                continue;
            }
            let case = format!("the store {store}, the coin is free {freed}, block {at}");
            wallet.has_only(COIN + COIN / 2 - 1_000, &case);
        }
    }
}

/// The block that frees a coin has a later payment of it too: it is gone, and no replay is needed.
#[test]
fn a_coin_that_goes_in_the_block_that_frees_it_stays_out() {
    for is_final in [false, true] {
        let (wallet, other, gone) = two_coins_under_way();
        let reads = || wallet.with_core(|core| core.account_generation());
        let before = reads();
        wallet.in_the_next_block(&other);
        let height = wallet.tip.get();
        wallet.mined.borrow_mut().push((height, gone));
        wallet.reads_in_one_go(is_final);
        wallet.settled();
        assert_eq!(reads(), before, "final {is_final}: no replay");
        wallet.has_only(COIN + COIN / 2 - 1_000, &format!("final {is_final}"));
    }
}

/// A second cut before the first is heard of: the lower height counts, until a block above all
/// that was read before is told of.
#[test]
fn a_cut_counts_until_a_higher_block_is_told() {
    let wallet = Wallet::new();
    let (hub, id) = (Arc::clone(&wallet.session().hub), wallet.id);
    let heard = || hub.wallet_state(&id).unwrap().heard_to();
    let tip = heard();
    hub.cut_in_store(id, tip - 2, tip);
    assert_eq!(heard(), tip - 2);
    hub.cut_in_store(id, tip - 1, tip + 1);
    assert_eq!(heard(), tip - 2);
    let coin = BTreeSet::from([wallet.coins[0]]);
    let in_a_block = |read| Watched::in_block(read + 1, read);
    hub.returned_unread.store(true, Ordering::SeqCst);
    hub.note_free(id, coin.clone(), BTreeSet::new(), in_a_block);
    let noted = hub.returned_coins(&id).unwrap().watched[&wallet.coins[0]];
    assert_eq!(noted, Watched::to(tip - 2));
    hub.settle_returned(&id, &coin);
    wallet.tip.set(tip + 1);
    wallet.scan();
    assert_eq!(heard(), tip - 2, "not above what was read before");
    wallet.tip.set(tip + 2);
    wallet.scan();
    assert_eq!(heard(), tip + 2);
    hub.cut_in_store(id, tip, tip);
    let cut = hub.wallet_state(&id).unwrap().cut;
    assert_eq!(cut, Some((tip, tip + 2)), "what it had read counts as well");
}

/// It counts for that wallet only, and not for one that is added again from the same phrase.
#[test]
fn a_cut_does_not_count_for_a_wallet_that_is_added_again() {
    use super::super::super::dismissed_spend_disk_tests::{remove, restore};
    let wallet = Wallet::new();
    let (session, id) = (wallet.session(), wallet.id);
    let other = super::super::super::own_spend_disk_tests::second_wallet(&wallet.engine, &session);
    session.hub.cut_in_store(id, 501, 900);
    let cut = |id: &WalletId| session.hub.wallet_state(id).and_then(|s| s.cut);
    assert_eq!((cut(&id), cut(&other)), (Some((501, 900)), None));
    remove(&wallet.engine, &session, id);
    assert_eq!(
        restore(&wallet.engine, &session, super::super::super::PHRASE),
        id
    );
    assert_eq!(cut(&id), None);
}

/// After blocks were replaced a free coin is back with one of the next few, and nothing else has
/// to happen for that. It can be sent then.
#[test]
fn a_free_coin_is_back_a_few_blocks_after_some_were_replaced() {
    for twice in [false, true] {
        let (wallet, other, _) = two_coins_under_way();
        let (engine, session, id) = (&wallet.engine, wallet.session(), wallet.id);
        let coin = wallet.coins[1];
        wallet.tip.set(wallet.tip.get() + 2);
        wallet.scan();
        session.hub.returned_unread.store(true, Ordering::SeqCst);
        mempool(engine, &session, id, &other);
        wallet.hear_a_lock(&other);
        let replaced = |blocks: u32| {
            let fork = wallet.tip.get() - blocks;
            super::super::super::deliver(engine, &session, id, move |wm| {
                Box::pin(async move {
                    use platform_wallet::key_wallet_manager::WalletInterface;
                    wm.truncate_above(fork).unwrap();
                })
            });
        };
        replaced(2);
        let next = || {
            wallet.another_block();
            wallet.figures()
        };
        if twice {
            let figures = next();
            assert!(!figures.coins.contains(&coin), "still waits: {figures:?}");
            assert_eq!(figures.total, COIN + COIN / 2 - 1_000);
            replaced(1);
        }
        session.hub.returned_unread.store(false, Ordering::SeqCst);
        let took = (1..=5).find(|_| next().coins.contains(&coin));
        println!("replaced twice {twice}: back with block {took:?}");
        assert!(took.is_some_and(|n| n <= 4), "twice {twice}: {took:?}");
        let figures = wallet.figures();
        let all = 2 * COIN + COIN / 2 - 1_000;
        assert_eq!((figures.total, figures.most), (all, all), "{figures:?}");
        let source = CoinSource::Outpoints(vec![coin]);
        let (sent, _) = wallet.send(source, COIN, true, Handed::Over, None);
        sent.unwrap();
    }
}

/// Blocks are replaced of which the wallet had read none, by itself or beside another wallet that
/// had: there is no cut to wait for, and the next block counts.
#[test]
fn a_wallet_that_read_no_replaced_block_waits_for_nothing() {
    use platform_wallet::events::WalletEvent;
    for beside in [false, true] {
        for goes in [false, true] {
            let case = format!("beside another wallet {beside}, the coin goes {goes}");
            let (wallet, other, gone) = two_coins_under_way();
            let (engine, session, id) = (&wallet.engine, wallet.session(), wallet.id);
            let coin = wallet.coins[1];
            let second = beside.then(|| {
                super::super::super::own_spend_disk_tests::second_wallet(engine, &session)
            });
            session.hub.returned_unread.store(true, Ordering::SeqCst);
            mempool(engine, &session, id, &other);
            wallet.hear_a_lock(&other);
            let fork = wallet.tip.get();
            let blocks: Vec<_> = (fork + 1..=fork + 2)
                .map(|height| {
                    (
                        height,
                        super::super::super::block_with(wallet.block(height)),
                    )
                })
                .collect();
            let manager = session.manager().unwrap();
            let events = engine.block_on(async move {
                use platform_wallet::key_wallet_manager::WalletInterface;
                let wm = manager.wallet_manager_arc();
                let mut wm = wm.write().await;
                let mut heard = wm.subscribe_events();
                if let Some(id) = second {
                    for (height, block) in &blocks {
                        let wallets = BTreeSet::from([id.0]);
                        wm.process_block_for_wallets(block, block.block_hash(), *height, &wallets)
                            .await;
                        wm.update_wallet_synced_height(&id.0, *height);
                    }
                }
                wm.truncate_above(fork).unwrap();
                std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
            });
            let cut: Vec<WalletId> = (events.iter())
                .filter_map(|event| match event {
                    WalletEvent::ChainTruncated { wallet_id, .. } => Some(WalletId(*wallet_id)),
                    _ => None,
                })
                .collect();
            assert_eq!(cut, Vec::from_iter(second), "{case}");
            use dash_spv::EventHandler;
            for event in &events {
                session.hub.on_wallet_event(event);
            }
            session.hub.returned_unread.store(false, Ordering::SeqCst);
            if goes {
                wallet.in_the_next_block(&gone);
            } else {
                wallet.tip.set(fork + 1);
            }
            wallet.scan();
            wallet.settled();
            assert_eq!(wallet.tip.get(), fork + 1, "no further block");
            let figures = wallet.figures();
            let all = COIN + COIN / 2 - 1_000 + if goes { 0 } else { COIN };
            assert_eq!(figures.coins.contains(&coin), !goes, "{case}: {figures:?}");
            assert_eq!((figures.total, figures.most), (all, all), "{case}");
        }
    }
}
