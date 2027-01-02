//! An unconfirmed payment stays one until the network has it or the person
//! abandons it.

use std::collections::{BTreeSet, HashSet};

use zeroize::Zeroizing;

use super::super::own_spend_disk_tests::{Accept, prepare};
use super::super::{BIRTH, PHRASE};
use super::abandoned_payment_tests::new;
use super::*;

#[derive(Clone, Copy, Debug)]
enum Back {
    File,
    Phrase,
}

/// A wallet with an unconfirmed payment of its first coin.
fn added_again(back: Back) -> (Wallet, Transaction) {
    let wallet = Wallet::new();
    let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
    wallet.comes(back);
    wallet.hears(&tx);
    (wallet, tx)
}

impl Wallet {
    fn comes(&self, back: Back) {
        self.is_gone(back);
        self.is_back(back).unwrap();
    }

    /// The wallet is gone, its backup saved before or the app's rows of it left.
    fn is_gone(&self, back: Back) {
        let (wallet, engine, id) = (self, &self.engine, self.id);
        match back {
            Back::File => {
                let session = wallet.session();
                let saved = session.backup_wallet(id, self.backup(), Self::secret());
                engine.block_on(saved).unwrap();
                let wipe = (session.vault())
                    .authorize(GrantPurpose::Wipe, Some(&id.0), Credential::None)
                    .unwrap();
                engine.block_on(session.remove_wallet(id, wipe.id)).unwrap();
            }
            Back::Phrase => {
                let session = wallet.session.take().unwrap();
                let persister = Arc::clone(&session.live().unwrap().persister);
                persister.delete_wallet(id.0).unwrap();
                drop(persister);
                *wallet.session.borrow_mut() = Some(reopen(engine, session));
            }
        }
    }

    fn is_back(&self, back: Back) -> Result<(), crate::EngineError> {
        let (engine, session) = (&self.engine, self.session());
        if matches!(back, Back::File) {
            let restored = session.restore_backup(self.backup(), Self::secret());
            return engine.block_on(restored).map(drop);
        }
        let options = crate::ImportOptions {
            birth_height: Some(BIRTH),
            ..Default::default()
        };
        let phrase = Zeroizing::new(PHRASE.to_vec());
        let imported = session.import_wallet(phrase, Default::default(), options);
        engine.block_on(imported).map(drop)
    }

    fn backup(&self) -> std::path::PathBuf {
        self._dir.path().join("w.dwbackup")
    }

    fn secret() -> Option<Zeroizing<Vec<u8>>> {
        Some(Zeroizing::new(b"bk".to_vec()))
    }

    fn hears(&self, tx: &Transaction) {
        let session = self.session();
        mempool(&self.engine, &session, self.id, tx);
        wait_stored(&session, self.id, &[tx.txid()]);
    }

    /// The app ends and starts.
    fn start_again(&self) {
        let session = self.session.take().unwrap();
        *self.session.borrow_mut() = Some(reopen(&self.engine, session));
    }

    fn assert_not_dropped(&self, tx: &Transaction, when: &str) {
        let session = self.session();
        session.hub.settle_rereads();
        assert_eq!(self.row(tx), Some(Unconfirmed), "{when}");
        let dropped =
            (session.hub.history).read_wallet(&self.id, |h| h.drops.contains_key(&tx.txid()));
        assert!(!dropped && !marks(&session, self.id, tx.txid()).1, "{when}");
        let coin = self.coins[0];
        assert!(
            !spendable(&self.engine, &session, self.id, coin),
            "{when}: its coin"
        );
    }
}

/// What a wallet has in all, and of that what is not pending.
fn figures(wallet: &Wallet) -> (u64, u64) {
    let session = wallet.session();
    session.hub.settle_rereads();
    let b = session.balances(&wallet.id).unwrap().unwrap();
    (b.confirmed + b.unconfirmed + b.withheld, b.confirmed)
}

/// After a start it is as it was: stored, unconfirmed, its coins kept and its
/// change pending. The network gets it again on a press, and a contact who waited
/// for its outcome waits on.
#[test]
fn an_unconfirmed_payment_stays_as_it_is_after_a_start() {
    for back in [Back::File, Back::Phrase] {
        for ends in [Handed::Over, Handed::Maybe] {
            let case = format!("{back:?}, {ends:?}");
            let wallet = Wallet::new();
            let tx = wallet.pay(&new(&[FOREIGN], 0), ends);
            // Without an answer, the contact it was to waits for it.
            let unanswered = ends == Handed::Maybe;
            if unanswered {
                wallet.lock_contact(&tx);
            }
            wallet.comes(back);
            wallet.hears(&tx);
            let change = wallet.own_change(&tx);
            for scanned in [false, true] {
                let when = format!("{case}, scanned {scanned}");
                if scanned {
                    wallet.scan();
                }
                let all = if scanned { 2 * COIN } else { 0 };
                assert_eq!(figures(&wallet), (all + change, all), "{when}: before");
                if unanswered {
                    assert_eq!(wallet.lock_row().txid, tx.txid().to_string(), "{when}");
                }
                wallet.start_again();
                wallet.assert_not_dropped(&tx, &when);
                wait_stored(&wallet.session(), wallet.id, &[tx.txid()]);
                assert_eq!(figures(&wallet), (all + change, all), "{when}: after");
                let change_coin = OutPoint::new(
                    tx.txid(),
                    (tx.output.iter()).position(|o| o.value == change).unwrap() as u32,
                );
                let session = wallet.session();
                assert!(!spendable(&wallet.engine, &session, wallet.id, change_coin));
                assert_eq!(wallet.waits(), unanswered, "{when}: a contact, after");
                let extras = (wallet.engine)
                    .block_on(session.tx_detail_extras(wallet.id, tx.txid()))
                    .unwrap();
                assert!(
                    extras.can_abandon && extras.can_resend,
                    "{when}: {extras:?}"
                );
                start_offline_spv(&wallet.engine, &session);
                dash_spv::EventHandler::on_network_event(
                    &*session.hub,
                    &dash_spv::network::NetworkEvent::PeerConnected("127.0.0.1:9".parse().unwrap()),
                );
                let wire = Arc::new(Mutex::new(Vec::new()));
                *session.hub.resend_wire.lock().unwrap() = Some(Arc::clone(&wire));
                let pressed = session.resend_transaction(wallet.id, tx.txid());
                wallet.engine.block_on(pressed).unwrap();
                assert_eq!(*wire.lock().unwrap(), [tx.txid()], "{when}: sent again");
                drop(session);
                wallet.start_again();
            }
            wallet.scan();
            wallet.abandon(&tx);
            wallet.assert_abandoned(&tx, &case);
        }
    }
}

/// One that is shown as "Abandoned" stays so, and nothing sends it, until a lock or
/// a block has it. Then its change is the wallet's.
#[test]
fn a_payment_shown_as_abandoned_stays_so_until_the_network_has_it() {
    use platform_wallet::changeset::{CoreChangeSet, DismissalChange};
    for locked in [false, true] {
        let (wallet, tx) = added_again(Back::File);
        let funding = wallet.funded.txid();
        let store = |change| {
            super::super::own_spend_disk_tests::store_raw(
                &wallet.session(),
                wallet.id,
                CoreChangeSet {
                    dismissal_changes: vec![change],
                    ..Default::default()
                },
            );
        };
        store(DismissalChange::Dismissed(funding));
        wallet.start_again();
        store(DismissalChange::Forgotten(funding));
        let change = wallet.own_change(&tx);
        for when in ["dropped", "started", "scanned", "started again"] {
            match when {
                "scanned" => wallet.scan(),
                "dropped" => {}
                _ => wallet.start_again(),
            }
            let session = wallet.session();
            relay(&wallet.engine, &session, wallet.id, &tx);
            session.hub.settle_rereads();
            assert_eq!(wallet.row(&tx), Some(Abandoned), "{when}");
            let (sent, abandoned) = marks(&session, wallet.id, tx.txid());
            assert!(!sent && abandoned, "{when}");
            let free = if ["dropped", "started"].contains(&when) {
                0
            } else {
                2 * COIN
            };
            assert_eq!(figures(&wallet), (free, free), "{when}");
            assert!(!spendable(
                &wallet.engine,
                &session,
                wallet.id,
                wallet.coins[0]
            ));
        }
        if locked {
            instant_lock(&wallet.engine, &wallet.session(), wallet.id, &tx);
            wallet.session().hub.settle_rereads();
            assert_eq!(wallet.row(&tx), Some(Unconfirmed));
        } else {
            wallet.in_the_next_block(&tx);
            wallet.scan();
            assert_eq!(wallet.row(&tx), Some(Confirming));
        }
        wallet.assert_free_but(&[&tx], change, &format!("locked {locked}"));
        wallet.restart();
        wallet.assert_free_but(&[&tx], change, &format!("locked {locked}, started"));
    }
}

/// It waits through every start. Once the person abandons it, all three coins are
/// back for good.
#[test]
fn an_unconfirmed_payment_can_be_abandoned_after_any_start() {
    for back in [Back::File, Back::Phrase] {
        let (wallet, tx) = added_again(back);
        wallet.assert_not_dropped(&tx, &format!("{back:?}, heard"));
        for start in 1..=2 {
            wallet.start_again();
            wallet.assert_not_dropped(&tx, &format!("{back:?}, start {start}"));
        }
        for height in FUNDED_AT - 2..=wallet.tip.get() {
            let block = wallet.block(height);
            mined(&wallet.engine, &wallet.session(), wallet.id, height, block);
            wallet.assert_not_dropped(&tx, &format!("{back:?}, block {height}"));
            wallet.start_again();
            wallet.assert_not_dropped(&tx, &format!("{back:?}, started after {height}"));
        }
        wallet.scan();
        wallet.assert_waits(&tx, &format!("{back:?}, scanned"));
        wallet.abandon(&tx);
        wallet.assert_abandoned(&tx, &format!("{back:?}, abandoned"));
        wallet.restart();
        wallet.assert_abandoned(&tx, &format!("{back:?}, started again"));
    }
}

/// Once the network mines it, its change is the wallet's.
#[test]
fn an_unconfirmed_payment_is_mined_after_a_start() {
    for back in [Back::File, Back::Phrase] {
        let (wallet, tx) = added_again(back);
        wallet.start_again();
        wallet.in_the_next_block(&tx);
        wallet.scan();
        assert_eq!(wallet.row(&tx), Some(Confirming), "{back:?}");
        let change = wallet.own_change(&tx);
        wallet.assert_free_but(&[&tx], change, &format!("{back:?}, mined"));
    }
}

/// A lock that is only feared is neither a lock nor a reason to drop it.
#[test]
fn a_payment_that_may_be_locked_is_not_dropped() {
    let (wallet, tx) = added_again(Back::File);
    wallet.start_again();
    let (session, id, txid) = (wallet.session(), wallet.id, tx.txid());
    session.hub.history.with_wallet(id, |h| {
        h.uncertain_fork_spends
            .insert(txid, BTreeSet::from([wallet.coins[0]]))
    });
    let (stored, exempt) = (HashSet::from([txid]), HashSet::new());
    let manager = session.manager().unwrap();
    let pass = session.drop_dead(&manager, id, Some((&stored, &exempt)));
    wallet.engine.block_on(pass);
    wallet.assert_not_dropped(&tx, "may be locked");
    let entry = session.hub.history.get(&id, &txid).unwrap();
    assert!(!crate::history::instant_locked(&entry));
}

/// In the session its wallet came back in, before the network says a word of it, a
/// payment is as an open wallet has it: listed, its coin held and counted once. A
/// contact who waited for it waits on, until a block has it.
#[test]
fn a_payment_is_known_at_once_when_its_wallet_comes_back() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.lock_contact(&tx);
        wallet.comes(back);
        assert_eq!(wallet.row(&tx), Some(Unconfirmed), "{back:?}: at once");
        assert!(wallet.waits(), "{back:?}: at once");
        wallet.scan();
        wallet.assert_waits(&tx, &format!("{back:?}, scanned"));
        assert!(wallet.waits(), "{back:?}, scanned");
        wallet.in_the_next_block(&tx);
        wallet.scan();
        assert_eq!(wallet.row(&tx), Some(Confirming), "{back:?}");
        assert!(!wallet.waits(), "{back:?}: a block has it");
        let change = wallet.own_change(&tx);
        wallet.assert_free_but(&[&tx], change, &format!("{back:?}, mined"));
    }
}

/// One the person abandoned stays so, and holds nothing.
#[test]
fn an_abandoned_payment_stays_so_when_its_wallet_comes_back() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.hears(&tx);
        wallet.abandon(&tx);
        wallet.comes(back);
        wallet.scan();
        wallet.assert_abandoned(&tx, &format!("{back:?}"));
        wallet.restart();
        wallet.assert_abandoned(&tx, &format!("{back:?}, started again"));
    }
}

/// While the payments the app has of a wallet can't be read, it doesn't come back.
/// It does once they can.
#[test]
fn a_wallet_whose_payments_can_not_be_read_does_not_come_back() {
    for back in [Back::File, Back::Phrase] {
        // Each read of them before the wallet is registered.
        for (read, before) in [
            ("sent:", 0),
            ("sent:", 1),
            ("senttx:", 0),
            ("abandoned:", 0),
            ("abandoned:", 1),
            ("dropped:", 0),
            ("drop_holds:", 0),
        ] {
            let case = format!("{back:?}, {read} after {before}");
            let wallet = Wallet::new();
            let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
            wallet.is_gone(back);
            let session = wallet.session();
            let db = session.data_dir().join(dw_appdb::APP_DB_FILE);
            let stage = dw_appdb::fault::Stage::Before;
            dw_appdb::fault::arm_after(&db, &format!("settings.read_{read}"), stage, before);
            let refused = wallet.is_back(back).map_err(|e| e.code());
            assert_eq!(refused, Err("storage"), "{case}");
            assert!(session.wallet_infos().unwrap().is_empty(), "{case}");
            wallet.is_back(back).unwrap();
            wallet.scan();
            wallet.assert_waits(&tx, &format!("{case}, tried again"));
        }
    }
}

/// A damaged row keeps no wallet away. The coins are known by another one, as
/// after a start.
#[test]
fn a_wallet_with_a_damaged_payment_row_comes_back() {
    for back in [Back::File, Back::Phrase] {
        for row in ["sent:", "senttx:", "sentin:"] {
            let case = format!("{back:?}, {row}");
            let wallet = Wallet::new();
            let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
            let appdb = Arc::clone(&wallet.session().live().unwrap().appdb);
            let (scope, key) = (wallet.id.to_string(), format!("{row}{}", tx.txid()));
            assert!(appdb.setting(&scope, &key).unwrap().is_some(), "{case}");
            appdb.set_setting(&scope, &key, Some("damaged")).unwrap();
            drop(appdb);
            wallet.comes(back);
            wallet.scan();
            for coin in wallet.coins {
                let offered = spendable(&wallet.engine, &wallet.session(), wallet.id, coin);
                assert_eq!(offered, !wallet.uses(&tx, coin), "{case}: {coin}");
            }
        }
    }
}

/// Stores a payment of a coin of wallet `id` as sent, and returns what funded the
/// coin, and the payment.
fn paid_from(
    engine: &Engine,
    session: &Arc<NetworkSession>,
    id: WalletId,
) -> (Transaction, Transaction) {
    use super::super::own_spend_disk_tests::{fresh_address, funding};
    let address = fresh_address(engine, session, id);
    let funded = funding(9, std::slice::from_ref(&address), COIN);
    let coin = OutPoint::new(funded.txid(), 0);
    let paid = crate::send::l1_address(FOREIGN, dashcore::Network::Regtest).unwrap();
    let tx = super::super::spend_of(coin, vec![(paid.script_pubkey(), COIN / 2)]);
    let own = vec![(coin, Some((COIN, address.to_string())))];
    let sent = engine.block_on(session.store_sent(id, tx.clone(), own, false));
    sent.unwrap().2.unwrap();
    (funded, tx)
}

/// Two wallets restored in one session have their own payments each.
#[test]
fn each_restored_wallet_has_its_own_payments() {
    let wallet = Wallet::new();
    let (engine, session) = (&wallet.engine, wallet.session());
    let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
    let other = super::super::own_spend_disk_tests::second_wallet(engine, &session);
    let (_, others) = paid_from(engine, &session, other);
    let file = wallet._dir.path().join("other.dwbackup");
    let saved = session.backup_wallet(other, file.clone(), Wallet::secret());
    engine.block_on(saved).unwrap();
    wallet.is_gone(Back::File);
    let wipe = (session.vault())
        .authorize(GrantPurpose::Wipe, Some(&other.0), Credential::None)
        .unwrap();
    engine
        .block_on(session.remove_wallet(other, wipe.id))
        .unwrap();
    wallet.is_back(Back::File).unwrap();
    engine
        .block_on(session.restore_backup(file, Wallet::secret()))
        .unwrap();
    for (id, own) in [(wallet.id, &tx), (other, &others)] {
        let listed: Vec<_> = (rows(engine, &session, id).into_iter())
            .map(|row| row.0)
            .collect();
        assert_eq!(listed, [own.txid().to_string()]);
    }
}

/// So it is for an account of a hardware wallet, which has no keys here: its key is
/// added again while the app has a payment of it.
#[test]
fn a_payment_is_known_at_once_when_a_wallet_without_keys_comes_back() {
    use key_wallet::bip32::{DerivationPath, ExtendedPrivKey, ExtendedPubKey};
    let wallet = Wallet::new();
    let engine = &wallet.engine;
    let master = ExtendedPrivKey::new_master(dashcore::Network::Regtest, &[15; 64]).unwrap();
    let path: DerivationPath = "m/44'/1'/0'".parse().unwrap();
    let key = ExtendedPubKey::from_priv(&master.derive_priv(&path).unwrap()).to_string();
    let add = || {
        let session = wallet.session();
        let added = session.import_watch_only(key.clone(), Default::default());
        engine.block_on(added)
    };
    let id = add().unwrap();
    let (funded, tx) = paid_from(engine, &wallet.session(), id);

    let session = wallet.session.take().unwrap();
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.delete_wallet(id.0).unwrap();
    drop(persister);
    *wallet.session.borrow_mut() = Some(reopen(engine, session));
    let session = wallet.session();
    let db = session.data_dir().join(dw_appdb::APP_DB_FILE);
    let stage = dw_appdb::fault::Stage::Before;
    dw_appdb::fault::arm_after(&db, "settings.read_sent:", stage, 0);
    assert_eq!(add().unwrap_err().code(), "storage", "not read");
    let fails = &crate::keys::FAIL_REGISTRATION_IN;
    (fails.lock().unwrap()).push(session.data_dir().to_path_buf());
    add().unwrap_err();
    assert!(session.hub.wallet_state(&id).is_none(), "not registered");
    assert_eq!(add().unwrap(), id);
    let listed = || {
        let listed = rows(engine, &session, id);
        listed.iter().any(|row| row.0 == tx.txid().to_string())
    };
    assert!(listed(), "at once");
    mined(engine, &session, id, FUNDED_AT, vec![funded]);
    session.hub.settle_rereads();
    assert!(listed(), "scanned");
    assert_eq!(balances(&session, id).total, 0, "its coin is spent");
}

/// From its registration until its payments are loaded the wallet sends nothing,
/// though a block with its coins comes in between.
#[test]
fn nothing_is_sent_before_the_payments_of_a_wallet_that_came_back_are_known() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.is_gone(back);
        let session = wallet.session();
        let pause = Arc::new(crate::coins::TestPause::default());
        *session.hub.pause_claims.lock().unwrap() = Some(Arc::clone(&pause));
        let file = wallet.backup();
        let (s, id) = (wallet.session(), wallet.id);
        let coming = session.rt.spawn(async move {
            match back {
                Back::File => s.restore_backup(file, Wallet::secret()).await.map(drop),
                Back::Phrase => {
                    let options = crate::ImportOptions {
                        birth_height: Some(BIRTH),
                        ..Default::default()
                    };
                    let phrase = Zeroizing::new(PHRASE.to_vec());
                    let imported = s.import_wallet(phrase, Default::default(), options);
                    imported.await.map(drop)
                }
            }
        });
        eventually("the registration", || {
            pause.reached.load(std::sync::atomic::Ordering::SeqCst)
        });
        wallet.scan();
        let guard = wallet.engine.block_on(session.replay_guard(id, 0));
        assert!(
            matches!(guard, Err(crate::EngineError::RescanInProgress)),
            "{back:?}: {guard:?}"
        );
        let most = session.max_spendable(id, CoinSource::Any, FeeMode::PerKb(1_000));
        let most = wallet.engine.block_on(most).unwrap();
        for (source, amount, whole) in [
            (CoinSource::Any, most, true),
            (CoinSource::Any, COIN / 2, false),
            (CoinSource::Outpoints(wallet.coins.to_vec()), COIN, false),
            (
                CoinSource::Outpoints(vec![tx.input[0].previous_output]),
                COIN / 2,
                false,
            ),
        ] {
            let handed = Arc::new(Accept::default());
            let (_, paid) = prepare(&wallet.engine, &session, id, source, amount, whole, &handed);
            assert!(
                matches!(paid, Err(crate::EngineError::RescanInProgress)),
                "{back:?}, {amount}: {:?}",
                paid.err()
            );
        }
        pause.release.notify_one();
        wallet.engine.block_on(coming).unwrap().unwrap();
        // Its registration goes over those blocks again.
        wallet.scan();
        wallet.assert_waits(&tx, &format!("{back:?}, once they are known"));
    }
}

/// A payment that a block took meanwhile is confirmed by the scan, and holds
/// nothing and nobody.
#[test]
fn a_payment_mined_before_its_wallet_comes_back_is_confirmed_by_the_scan() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.lock_contact(&tx);
        wallet.is_gone(back);
        wallet.in_the_next_block(&tx);
        wallet.tip.set(wallet.tip.get() + 3);
        wallet.is_back(back).unwrap();
        assert_eq!(wallet.row(&tx), Some(Unconfirmed), "{back:?}: not scanned");
        for started in [false, true] {
            let case = format!("{back:?}, started again {started}");
            if started {
                wallet.restart();
            } else {
                wallet.scan();
            }
            assert_eq!(wallet.row(&tx), Some(Confirming), "{case}");
            assert!(!wallet.waits(), "{case}");
            let change = wallet.own_change(&tx);
            wallet.assert_free_but(&[&tx], change, &case);
        }
    }
}

/// Once the network repeats the payment its change is pending, as after a start.
#[test]
fn the_change_of_a_payment_is_pending_when_its_wallet_comes_back() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.comes(back);
        wallet.scan();
        wallet.hears(&tx);
        let expected = (2 * COIN + wallet.own_change(&tx), 2 * COIN);
        assert_eq!(figures(&wallet), expected, "{back:?}: heard");
        wallet.start_again();
        assert_eq!(figures(&wallet), expected, "{back:?}: started again");
    }
}

/// A registration that fails leaves nothing of the wallet open, and the wallet can
/// come back after that.
#[test]
fn a_wallet_with_a_payment_comes_back_after_a_failed_registration() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.is_gone(back);
        let session = wallet.session();
        let fails = &crate::keys::FAIL_REGISTRATION_IN;
        (fails.lock().unwrap()).push(session.data_dir().to_path_buf());
        wallet.is_back(back).unwrap_err();
        assert!(session.hub.wallet_state(&wallet.id).is_none(), "{back:?}");
        wallet.is_back(back).unwrap();
        wallet.scan();
        wallet.assert_waits(&tx, &format!("{back:?}"));
    }
}

/// Its coin is held from the registration on, before its history is read.
#[test]
fn a_payments_coin_is_held_as_soon_as_its_wallet_is_registered() {
    for back in [Back::File, Back::Phrase] {
        let wallet = Wallet::new();
        let tx = wallet.pay(&new(&[FOREIGN], 0), Handed::Maybe);
        wallet.is_gone(back);
        let session = wallet.session();
        let stops = &crate::came_back::STOP_BEFORE_HISTORY_IN;
        (stops.lock().unwrap()).push(session.data_dir().to_path_buf());
        wallet.is_back(back).unwrap();
        wallet.scan();
        for coin in wallet.coins {
            let offered = spendable(&wallet.engine, &session, wallet.id, coin);
            assert_eq!(offered, !wallet.uses(&tx, coin), "{back:?}: {coin}");
        }
    }
}
