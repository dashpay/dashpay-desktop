//! What Home shows of freed coins that take longer: only those whose own payment stands.

use super::*;

/// The payment that made a freed coin left its block: the coin is not on Home's list of what
/// takes longer, at no reading.
#[test]
fn a_freed_coin_whose_payment_left_its_block_does_not_count() {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let first = rival(engine, &wallet.session(), id, &wallet.funded, 0);
    wallet.in_the_next_block(&first);
    wallet.scan();
    let coins = vec![OutPoint::new(first.txid(), 1), wallet.coins[1]];
    let source = CoinSource::Outpoints(coins);
    let paid = wallet.out_again(source.clone(), COIN, false, false);
    wait_stored(&wallet.session(), id, &[paid.txid()]);
    abandon(engine, &wallet.session(), id, paid.txid());
    wallet.scan();
    wallet.settled();
    wallet.out_again(source, COIN + COIN / 4, false, false);
    wallet.replaces_the_last_block();
    wallet.another_block();
    wallet.in_the_next_block(&wallet.leaves_nothing(wallet.coins[1]));
    wallet.scan();
    for n in 0..8 {
        wallet.settled();
        assert_eq!(wallet.total(), COIN, "{n}: {:?}", wallet.figures());
        wallet.session().hub.look_for_returned(id);
    }
    wallet.another_block();
    assert_eq!(wallet.total(), COIN);
    wallet.restart();
    assert_eq!(wallet.figures().total, COIN);
}

/// Home's amount of freed coins: only those whose own payment is in a block or locked. Without
/// a record of it a coin does not count, and comes with the store.
#[test]
fn a_freed_coin_without_a_record_does_not_count() {
    let wallet = with_final_coins();
    let (session, id) = (wallet.session(), wallet.id);
    let unknown = OutPoint::new(Txid::from_byte_array([7; 32]), 0);
    let known = wallet.coins[0];
    wallet.lacks(&[known]);
    session.hub.returned_unread.store(true, Ordering::SeqCst);
    let from = fresh_address(&wallet.engine, &session, id);
    session.hub.history.with_wallet(id, |h| {
        let mut entry = h.txs[&wallet.funded.txid()].clone();
        entry.tx.input[0].previous_output = unknown;
        let mut second = entry.tx.input[0].clone();
        second.previous_output = known;
        entry.tx.input.push(second);
        entry.own_inputs = [0, 1].map(|n| (n, (COIN, from.clone()))).into();
        entry.context = key_wallet::transaction_checking::TransactionContext::Mempool;
        h.txs.insert(entry.tx.txid(), entry);
    });
    let free = BTreeSet::from([unknown, known]);
    let returned = Returned::of(free, BTreeSet::new(), Some(Watched::to(wallet.tip.get())));
    session.hub.note_returned(id, returned);
    for _ in 0..6 {
        wallet.settled();
        session.hub.look_for_returned(id);
    }
    assert_eq!(wallet.total(), 3 * COIN, "the known one only");
}

/// A freed coin is on Home's list as long as its own payment is in a block: once that block is
/// replaced the amount goes, with no further look at the store.
#[test]
fn the_amount_goes_with_the_block_of_its_payment() {
    let wallet = Wallet::new();
    let (engine, id) = (&wallet.engine, wallet.id);
    let first = rival(engine, &wallet.session(), id, &wallet.funded, 0);
    wallet.in_the_next_block(&first);
    wallet.scan();
    let coin = OutPoint::new(first.txid(), 1);
    wallet.lacks(&[coin]);
    let session = wallet.session();
    session.hub.returned_unread.store(true, Ordering::SeqCst);
    let from = fresh_address(engine, &session, id);
    session.hub.history.with_wallet(id, |h| {
        let mut entry = h.txs[&wallet.funded.txid()].clone();
        entry.tx.input[0].previous_output = coin;
        entry.own_inputs = [(0, (COIN / 2 - 1_000, from.clone()))].into();
        entry.context = key_wallet::transaction_checking::TransactionContext::Mempool;
        h.txs.insert(entry.tx.txid(), entry);
    });
    let free = BTreeSet::from([coin]);
    let returned = Returned::of(free, BTreeSet::new(), Some(Watched::to(wallet.tip.get())));
    session.hub.note_returned(id, returned);
    for _ in 0..6 {
        wallet.settled();
        session.hub.look_for_returned(id);
    }
    super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
    let late = || session.hub.wallet_state(&id).unwrap().late;
    assert_eq!(late(), COIN / 2 - 1_000);
    let fork = wallet.tip.get() - 1;
    let manager = session.manager().unwrap().wallet_manager_arc();
    // No look comes in between: each needs the wallets, which are held.
    let (held, events) = engine.block_on(async move {
        use platform_wallet::key_wallet_manager::WalletInterface;
        let mut wm = manager.write_owned().await;
        let mut heard = wm.subscribe_events();
        wm.truncate_above(fork).unwrap();
        let events: Vec<_> = std::iter::from_fn(|| heard.try_recv().ok()).collect();
        (wm, events)
    });
    use dash_spv::EventHandler;
    for event in &events {
        session.hub.on_wallet_event(event);
    }
    assert_eq!(late(), 0);
    drop(held);
    super::super::super::own_spend_balance_tests::reconciles_done(engine, &session);
    assert_eq!(late(), 0);
}
