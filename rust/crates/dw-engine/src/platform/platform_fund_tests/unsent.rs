//! "Add from Dash wallet" whose lock was signed and never sent: refused by
//! the library for want of a peer, or left by an earlier process. Its coins
//! come back only on evidence that nothing is out (`lease/unsent.rs`).

use dashcore::TxOut;
use key_wallet::Utxo;
use key_wallet::transaction_checking::{BlockInfo, TransactionContext};

use super::super::flows::DispatchState;
use super::*;
use crate::history::TxEntry;

const STEP: &str = "paddr/0/funding";
pub(in crate::platform) const DAY: u64 = 24 * 60 * 60;

fn status(fx: &Fixture) -> Option<DispatchState> {
    fx.s.leases.funding_status(fx.wallet, STEP)
}

fn held(fx: &Fixture) -> HashSet<OutPoint> {
    fx.s.leases.unresolved_lock_inputs(fx.wallet)
}

fn unknown(r: Result<PlatformFundOutcome, CreditsError>) -> String {
    match r {
        Err(CreditsError::Platform(PlatformError::BroadcastUnknown { artifact })) => artifact,
        other => panic!("not broadcast_unknown: {other:?}"),
    }
}

/// `f` on BIP44 account 0 of the wallet.
fn on_account<T: Send + 'static>(
    fx: &Fixture,
    f: impl FnOnce(&mut key_wallet::managed_account::ManagedCoreFundsAccount) -> T + Send + 'static,
) -> T {
    let (s, id) = (Arc::clone(&fx.s), fx.wallet);
    (fx.engine)
        .block_on(fx.s.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            let mut state = wallet.state_mut().await;
            let accounts = &mut state.core_wallet.accounts.standard_bip44_accounts;
            Ok(f(accounts
                .get_mut(&key_wallet::ChildIndex::ZERO)
                .expect("BIP44 account 0")))
        }))
        .unwrap()
}

/// A confirmed coin of the wallet.
fn credit(fx: &Fixture, coin: OutPoint) {
    let (s, id) = (Arc::clone(&fx.s), fx.wallet);
    let address = (fx.engine)
        .block_on(fx.s.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            Ok(wallet.core().next_receive_address_for_account(0).await?)
        }))
        .unwrap();
    let txout = TxOut {
        value: 1_000_000_000,
        script_pubkey: address.script_pubkey(),
    };
    let mut utxo = Utxo::new(coin, txout, address, 1, false);
    utxo.is_confirmed = true;
    on_account(fx, move |a| a.utxos.insert(coin, utxo));
}

/// SPV and the wallet's scan synced to a block of `time`.
pub(in crate::platform) fn synced_to(fx: &Fixture, time: u64) {
    scanned_to(fx, 1000);
    let mut tracker = fx.s.hub.tracker();
    tracker.set_tip_height(1000);
    tracker.set_tip_time(1000, Some(time));
}

/// The wallet's scan at `height`, with no replay under way.
fn scanned_to(fx: &Fixture, height: u32) {
    let (s, id) = (Arc::clone(&fx.s), fx.wallet);
    (fx.engine)
        .block_on(fx.s.on_runtime(async move {
            let wallet = s.wallet(&id).await?;
            crate::events::set_checkpoint(&mut wallet.state_mut().await.core_wallet, height);
            Ok(())
        }))
        .unwrap();
    (fx.s.hub).update_wallet_state(fx.wallet, |s| {
        (s.synced_height, s.scan_target) = (height, height);
    });
}

pub(in crate::platform) fn settle(fx: &Fixture) {
    (fx.engine).block_on(fx.s.settle_unsent_fundings(fx.wallet));
}

/// The coin the fake library's first lock spends.
fn first_coin(lib: &FakeFund) -> OutPoint {
    lib.lock(0x70, 1, AssetLockStatus::Built, false)
        .transaction
        .input[0]
        .previous_output
}

/// An add an earlier process left with a signature and no lock, killed in
/// between, at `released_at`.
fn left_signing(released_at: u64) -> (Fixture, Arc<FakeFund>) {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::LostUntracked;
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    drop(lib);
    reopen(&mut fx);
    fx.s.leases.set_release_at(fx.wallet, STEP, released_at);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
    let lib = Arc::new(FakeFund::new(&fx));
    (fx, lib)
}

/// An add an earlier process left possibly sent, its lock untracked and
/// signed at `released_at`, over a coin the wallet still holds.
fn left_unknown(released_at: u64) -> (Fixture, Arc<FakeFund>, OutPoint) {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    let coin = first_coin(&lib);
    *lib.funding.lock().unwrap() = Script::LostRecorded;
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    drop(lib);
    reopen(&mut fx);
    fx.s.leases.set_release_at(fx.wallet, STEP, released_at);
    credit(&fx, coin);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
    assert_eq!(held(&fx), HashSet::from([coin]));
    let lib = Arc::new(FakeFund::new(&fx));
    // The first process's lock was the library's number 0x70.
    lib.funds.store(1, Ordering::SeqCst);
    (fx, lib, coin)
}

/// The library refuses to send a signed lock while no peer is connected,
/// and forgets it: the add ends as not sent, its coins are free at once,
/// nothing is left to repair, and the next add goes through. So it stays
/// after a restart.
#[test]
fn an_add_refused_for_want_of_a_peer_frees_its_coins() {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::NoPeers;
    assert_eq!(code(fund_of(&fx, &lib)), "platform.context_unavailable");
    assert!(held(&fx).is_empty(), "no coin is held");
    assert_ne!(status(&fx), Some(DispatchState::MaybeSent));
    assert!(pending_of(&fx, &lib).is_empty());
    assert!(fx.s.leases.stuck_fund_steps(fx.wallet).unwrap().is_empty());

    *lib.funding.lock().unwrap() = Script::Proved;
    lib.answer(Answer::Done(Some(1)));
    let state = fund_of(&fx, &lib).unwrap().state;
    assert!(
        matches!(state, PlatformFundState::Applied { .. }),
        "{state:?}"
    );
    assert_eq!(lib.funds.load(Ordering::SeqCst), 2);

    drop(lib);
    reopen(&mut fx);
    assert!(held(&fx).is_empty());
    assert!(fx.s.leases.stuck_fund_steps(fx.wallet).unwrap().is_empty());
}

/// The next add may well sign the very same transaction (the same coins, the
/// same key): it is the new call's own.
#[test]
fn a_refused_add_can_sign_the_same_lock_again() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::NoPeers;
    assert_eq!(code(fund_of(&fx, &lib)), "platform.context_unavailable");
    lib.funds.store(0, Ordering::SeqCst);
    *lib.funding.lock().unwrap() = Script::Proved;
    lib.answer(Answer::Done(Some(1)));
    assert!(fund_of(&fx, &lib).is_ok());
    assert_eq!(status(&fx), Some(DispatchState::Sent));
}

/// The same refusal survives a restart on its own.
#[test]
fn a_refused_add_reads_unsent_after_a_restart() {
    let mut fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::NoPeers;
    assert_eq!(code(fund_of(&fx, &lib)), "platform.context_unavailable");
    drop(lib);
    reopen(&mut fx);
    assert!(held(&fx).is_empty());
    assert_ne!(status(&fx), Some(DispatchState::MaybeSent));
    assert_eq!(fund::next_step(&fx.s, fx.wallet).unwrap(), STEP);
}

/// The refusal alone frees nothing: while the wallet still tracks the lock,
/// in memory or on disk, a later start may send it.
#[test]
fn a_refusal_that_leaves_the_lock_tracked_holds_its_coins() {
    for on_disk_only in [false, true] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        *lib.funding.lock().unwrap() = Script::NoPeersKept { on_disk_only };
        assert_eq!(unknown(fund_of(&fx, &lib)), STEP, "{on_disk_only}");
        assert_eq!(held(&fx), HashSet::from([first_coin(&lib)]));
        *lib.funding.lock().unwrap() = Script::Proved;
        assert!(fund_of(&fx, &lib).is_err());
        assert_eq!(lib.funds.load(Ordering::SeqCst), 1, "funded once");
    }
}

/// Any other failure after the signature is an unclear outcome: its coins
/// stay held, and Repair lists the add.
#[test]
fn an_add_of_unknown_outcome_holds_its_coins_and_is_listed() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    *lib.funding.lock().unwrap() = Script::LostRecorded;
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    assert_eq!(held(&fx), HashSet::from([first_coin(&lib)]));
    let listed = (fx.engine)
        .block_on(fx.s.dashpay(fx.wallet).stuck_shield_fundings())
        .unwrap();
    let steps: Vec<_> = listed.iter().map(|s| (s.step.as_str(), s.state)).collect();
    assert_eq!(steps, [(STEP, DispatchState::MaybeSent)]);
    // This process's call may have outlived its permit: time shows nothing.
    fx.s.leases.set_release_at(fx.wallet, STEP, 0);
    credit(&fx, first_coin(&lib));
    synced_to(&fx, crate::events::unix_now());
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
}

/// Nothing is signed while no peer is connected.
#[test]
fn an_add_checks_for_a_peer_right_before_it_signs() {
    let fx = Fixture::new(0);
    let lib = Arc::new(FakeFund::new(&fx));
    lib.no_peers.store(true, Ordering::SeqCst);
    assert_eq!(code(fund_of(&fx, &lib)), "platform.context_unavailable");
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0);
    assert_eq!(status(&fx), None);
    lib.no_peers.store(false, Ordering::SeqCst);
    lib.answer(Answer::Done(Some(1)));
    assert!(fund_of(&fx, &lib).is_ok());
}

/// An add an earlier version left holding its coins, though nothing was
/// sent, is freed once the synced chain is a day past its signature, and
/// the next add goes through.
#[test]
fn an_add_left_unknown_is_freed_once_the_chain_shows_it_never_went_out() {
    let now = crate::events::unix_now();
    let (mut fx, lib, _) = left_unknown(now - 2 * DAY);
    // Not synced, or not past the day yet.
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
    synced_to(&fx, now - 2 * DAY + 60);
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));

    synced_to(&fx, now);
    settle(&fx);
    assert!(held(&fx).is_empty());
    assert_eq!(status(&fx), Some(DispatchState::NotSent));
    lib.answer(Answer::Done(Some(1)));
    assert!(fund_of(&fx, &lib).is_ok());
    drop(lib);
    reopen(&mut fx);
    assert!(held(&fx).is_empty());
}

/// The session looks for such an add on its own, on every loaded wallet,
/// until none is left.
#[test]
fn an_add_left_unknown_is_freed_with_nothing_asked() {
    let now = crate::events::unix_now();
    let (fx, ..) = left_unknown(now - 2 * DAY);
    assert!(!fx.engine.block_on(fx.s.settle_every_unsent()));
    synced_to(&fx, now);
    assert!(fx.engine.block_on(fx.s.settle_every_unsent()));
    assert!(held(&fx).is_empty());
}

/// A device clock that is days off is not when the lock was signed: the
/// chain's own time bounds it.
#[test]
fn the_signing_time_is_bounded_by_the_chains() {
    let now = crate::events::unix_now();
    for (tip, signed) in [(now - 600, now), (now + 3 * DAY, now + 3 * DAY)] {
        let fx = Fixture::new(0);
        synced_to(&fx, tip);
        let at = fx.s.leases.release_time();
        assert!((signed..signed + 60).contains(&at), "{tip}: {at}");
    }
    let fx = Fixture::new(0);
    synced_to(&fx, now - 30 * DAY);
    let at = fx.s.leases.release_time();
    assert!(at < now - 20 * DAY, "a clock a month ahead: {at}");
}

/// The next add asks the chain itself.
#[test]
fn the_next_add_frees_an_earlier_one_that_never_went_out() {
    let now = crate::events::unix_now();
    let (fx, lib, _) = left_unknown(now - 2 * DAY);
    synced_to(&fx, now);
    lib.answer(Answer::Done(Some(1)));
    assert!(fund_of(&fx, &lib).is_ok());
    assert!(held(&fx).is_empty());
}

/// So does a Shielded quote, which may otherwise find every coin held.
#[test]
fn a_shielded_quote_frees_an_add_that_never_went_out() {
    let now = crate::events::unix_now();
    for quote in 0..3 {
        let (fx, ..) = left_unknown(now - 2 * DAY);
        synced_to(&fx, now);
        let dashpay = fx.s.dashpay(fx.wallet);
        // Whatever it answers on a session with no network.
        let refusal = match quote {
            0 => {
                let amount = FundAmount::Duffs { duffs: 1_000_000 };
                (fx.engine.block_on(dashpay.shield_quote(amount))).err()
            }
            1 => {
                let to = "tdash1".to_owned();
                (fx.engine
                    .block_on(dashpay.shield_payment_quote(to, 1, None)))
                .err()
            }
            _ => (fx.engine.block_on(dashpay.shield_mixed_quote())).err(),
        };
        let status = status(&fx);
        assert_eq!(status, Some(DispatchState::NotSent), "{quote}: {refusal:?}");
    }
}

/// Each sign that the lock may be out keeps its coins held: signed less
/// than a day ago, a coin of it no longer unspent, or its row on disk.
#[test]
fn an_add_that_may_be_out_stays_held() {
    let now = crate::events::unix_now();
    let still = |fx: &Fixture, why: &str| {
        synced_to(fx, now);
        settle(fx);
        assert_eq!(status(fx), Some(DispatchState::MaybeSent), "{why}");
        assert!(!held(fx).is_empty(), "{why}");
    };
    let (fx, ..) = left_unknown(now - DAY + 600);
    still(&fx, "signed today");

    let (fx, _, coin) = left_unknown(now - 2 * DAY);
    on_account(&fx, move |a| a.utxos.remove(&coin));
    still(&fx, "a coin is gone");

    let (fx, lib, _) = left_unknown(now - 2 * DAY);
    let row = lib.lock(0x70, 1_000_000, AssetLockStatus::Consumed, false);
    fx.engine.block_on(on_disk(&fx.s, fx.wallet, row));
    still(&fx, "its row is on disk");
}

/// The headers run ahead of the wallet's scan after a sleep: the coins it
/// holds then say nothing about the blocks in between.
#[test]
fn an_add_stays_held_until_the_wallet_has_scanned_to_the_tip() {
    let now = crate::events::unix_now();
    let (fx, ..) = left_unknown(now - 2 * DAY);
    synced_to(&fx, now);
    scanned_to(&fx, 999);
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
    scanned_to(&fx, 1000);
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::NotSent));
}

/// The signing time is bounded by the tip's block: a device clock that is
/// days behind is not used, nor while a new tip's time is still unread, and
/// an old block's time makes a signature of now no older.
#[test]
fn a_wrong_device_clock_does_not_shorten_the_wait() {
    let now = crate::events::unix_now();
    let fx = Fixture::new(0);
    let release = || fx.s.leases.release_time();
    synced_to(&fx, now + 3 * DAY);
    assert_eq!(release(), now + 3 * DAY);
    fx.s.hub.tracker().set_tip_height(1001);
    assert_eq!(release(), now + 3 * DAY, "the last one read");
    synced_to(&fx, now - 3 * DAY);
    assert!(release() >= now, "nor by a chain view that is behind");
    synced_to(&fx, now - 30 * DAY);
    assert_eq!(release(), now - 23 * DAY, "a clock far ahead");
    fx.s.hub.tracker().set_tip_height(1001);
    assert!(release() >= now, "an older block bounds it from below only");
}

/// Repair may be writing its self-spend of the step: nothing is settled
/// while a journal write runs.
#[test]
fn an_add_is_not_freed_while_the_journal_writes() {
    let now = crate::events::unix_now();
    let (fx, ..) = left_unknown(now - 2 * DAY);
    synced_to(&fx, now);
    fx.s.leases.hold_write(true);
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::MaybeSent));
    fx.s.leases.hold_write(false);
    settle(&fx);
    assert_eq!(status(&fx), Some(DispatchState::NotSent));
}

/// Another payment spends `coin` in the wallet's sight.
pub(in crate::platform) fn paid_elsewhere(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    coin: OutPoint,
    chain_locked: bool,
) {
    let s = Arc::clone(session);
    let address = engine.block_on(session.on_runtime(async move {
        let wallet = s.wallet(&id).await?;
        Ok(wallet.core().next_receive_address_for_account(0).await?)
    }));
    let payment = dashcore::Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: coin,
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 999_000_000,
            script_pubkey: address.unwrap().script_pubkey(),
        }],
        special_transaction_payload: None,
    };
    mined(engine, session, id, payment, chain_locked);
}

/// `tx` reaches the wallet in a block as a scan hands it over, through
/// key-wallet's own checker, which drops its record once it is ChainLocked. The
/// block is on the headers, and `chain_locked` the wallet's ChainLock.
fn mined(
    engine: &crate::Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
    tx: dashcore::Transaction,
    chain_locked: bool,
) {
    use key_wallet::transaction_checking::WalletTransactionChecker;
    use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
    let hash = dashcore::BlockHash::from_byte_array([9; 32]);
    (session.hub).attach_headers(Arc::new(move |height| {
        Box::pin(async move { (height == 900).then_some(hash) })
    }));
    let block = BlockInfo::new(900, hash, 0);
    let context = match chain_locked {
        true => TransactionContext::InChainLockedBlock(block),
        false => TransactionContext::InBlock(block),
    };
    let s = Arc::clone(session);
    let relevant = engine.block_on(session.on_runtime(async move {
        let wm = s.live()?.manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let (wallet, info) = wm.get_wallet_and_info_mut(&id.0).unwrap();
        let mut wallet = wallet.clone();
        let checked = (info.core_wallet)
            .check_core_transaction(&tx, context.clone(), &mut wallet, true, true)
            .await;
        if chain_locked {
            info.core_wallet.apply_chain_lock(dashcore::ChainLock {
                block_height: 900,
                block_hash: hash,
                signature: dashcore::bls_sig_utils::BLSSignature::from([0; 96]),
            });
        }
        recorded(&s, id, tx, context);
        Ok(checked.is_relevant)
    }));
    assert!(relevant.unwrap());
}

/// The wallet's history holds `tx`.
fn recorded(
    session: &NetworkSession,
    id: WalletId,
    tx: dashcore::Transaction,
    context: TransactionContext,
) {
    session.hub.history.with_wallet(id, |h| {
        let entry = TxEntry {
            tx: tx.clone(),
            context,
            instant_locked: false,
            first_seen: None,
            own_inputs: Default::default(),
            abandoned: false,
        };
        h.txs.insert(tx.txid(), entry);
    });
}

/// A ChainLocked payment that took one of the lock's coins ends it, however
/// recent, and though the wallet recorded the lock as sent: it can never
/// confirm.
#[test]
fn an_add_whose_coin_another_payment_took_is_freed() {
    let now = crate::events::unix_now();
    for sent in [false, true] {
        let (fx, lib, coin) = left_unknown(now);
        if sent {
            let lock = lib.lock(0x70, 1_000_000, AssetLockStatus::Built, false);
            recorded(
                &fx.s,
                fx.wallet,
                lock.transaction,
                TransactionContext::Mempool,
            );
        }
        synced_to(&fx, now);
        paid_elsewhere(&fx.engine, &fx.s, fx.wallet, coin, false);
        settle(&fx);
        let unknown = Some(DispatchState::MaybeSent);
        assert_eq!(status(&fx), unknown, "not final yet, sent {sent}");
        paid_elsewhere(&fx.engine, &fx.s, fx.wallet, coin, true);
        settle(&fx);
        assert_eq!(status(&fx), Some(DispatchState::NotSent), "sent {sent}");
        assert!(held(&fx).is_empty());
    }
}

/// The add's own payment, final on the chain, took its coins itself: it was
/// sent, whatever else the wallet lost of it.
#[test]
fn an_add_that_is_final_itself_is_never_read_as_not_sent() {
    let now = crate::events::unix_now();
    let (fx, lib, _) = left_unknown(now - 2 * DAY);
    synced_to(&fx, now);
    let lock = lib.lock(0x70, 1_000_000, AssetLockStatus::Built, false);
    let txid = lock.transaction.txid();
    mined(&fx.engine, &fx.s, fx.wallet, lock.transaction, true);
    let handle = fx.engine.block_on(fx.s.wallet(&fx.wallet)).unwrap();
    let state = (fx.engine).block_on(crate::wallet_read::info_of(&handle));
    let state = state.unwrap();
    assert!(crate::coins::tx_chain_locked(&state.core_wallet, &txid));
    drop(state);
    settle(&fx);
    assert_ne!(status(&fx), Some(DispatchState::NotSent));
}

/// While an earlier add may have been sent, its coins are what the next one
/// lacks: it is told of that add, which Repair settles, not to add funds or
/// to stop mixing.
#[test]
fn an_add_short_of_coins_an_earlier_one_holds_names_that_one() {
    let short = |lib: &mut FakeFund, protected: bool| match protected {
        true => lib.spendable.protected = 1,
        false => lib.spendable.duffs = 0,
    };
    for protected in [false, true] {
        let (fx, ..) = left_unknown(crate::events::unix_now());
        let mut lib = FakeFund::new(&fx);
        short(&mut lib, protected);
        let lib = Arc::new(lib);
        assert_eq!(
            code(quote_of(&fx, &lib, 1_000_000)),
            "platform.broadcast_unknown"
        );
        assert_eq!(unknown(fund_of(&fx, &lib)), STEP);

        let fx = Fixture::new(0);
        let mut lib = FakeFund::new(&fx);
        short(&mut lib, protected);
        let alone = code(quote_of(&fx, &Arc::new(lib), 1_000_000));
        assert_ne!(alone, "platform.broadcast_unknown");
    }

    let (fx, ..) = left_unknown(crate::events::unix_now());
    let refused = CreditsError::MaxHeld {
        reason: crate::platform::MaxHeldReason::Reserved,
    };
    let named = fx
        .engine
        .block_on(fund::or_stuck(&fx.s, fx.wallet, refused));
    assert_eq!(named.code(), "platform.broadcast_unknown");
}

/// An add killed between its first signature and its lock's record stops
/// blocking the next one once the synced chain is an hour past it.
#[test]
fn an_add_killed_while_signing_lets_the_next_one_through_after_an_hour() {
    let now = crate::events::unix_now();
    let (mut fx, lib) = left_signing(now - 50 * 60);
    synced_to(&fx, now);
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP);
    assert_eq!(lib.funds.load(Ordering::SeqCst), 0);

    fx.s.leases.set_release_at(fx.wallet, STEP, now - 61 * 60);
    synced_to(&fx, now - 5 * 60);
    assert_eq!(unknown(fund_of(&fx, &lib)), STEP, "the chain is behind");

    synced_to(&fx, now);
    lib.answer(Answer::Done(Some(1)));
    assert!(fund_of(&fx, &lib).is_ok());
    drop(lib);
    reopen(&mut fx);
    assert!(fund::next_step(&fx.s, fx.wallet).is_ok());
}

/// A wallet that locks partway through signing, at an input or at the lock's
/// credit key, leaves no lock: the add ends as not sent, and the next one
/// goes through, though it signs the very same transaction.
#[test]
fn an_add_the_wallet_locked_under_ends_as_not_sent() {
    for input in [true, false] {
        let fx = Fixture::new(0);
        let lib = Arc::new(FakeFund::new(&fx));
        *lib.funding.lock().unwrap() = Script::RefusedMidway { input };
        assert!(fund_of(&fx, &lib).is_err());
        assert_eq!(status(&fx), Some(DispatchState::NotSent), "{input}");
        assert!(fx.s.leases.stuck_fund_steps(fx.wallet).unwrap().is_empty());
        lib.funds.store(0, Ordering::SeqCst);
        *lib.funding.lock().unwrap() = Script::Proved;
        lib.answer(Answer::Done(Some(1)));
        assert!(fund_of(&fx, &lib).is_ok(), "{input}");
    }
}
