//! An unconfirmed payment stays one until the network has it or the person
//! abandons it.

use std::collections::{BTreeSet, HashSet};

use zeroize::Zeroizing;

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
        let (wallet, engine, id) = (self, &self.engine, self.id);
        match back {
            Back::File => {
                let passphrase = || Some(Zeroizing::new(b"bk".to_vec()));
                let (session, file) = (wallet.session(), wallet._dir.path().join("w.dwbackup"));
                let saved = session.backup_wallet(id, file.clone(), passphrase());
                engine.block_on(saved).unwrap();
                let wipe = (session.vault())
                    .authorize(GrantPurpose::Wipe, Some(&id.0), Credential::None)
                    .unwrap();
                engine.block_on(session.remove_wallet(id, wipe.id)).unwrap();
                let restored = session.restore_backup(file, passphrase());
                engine.block_on(restored).unwrap();
            }
            Back::Phrase => {
                let session = wallet.session.take().unwrap();
                let persister = Arc::clone(&session.live().unwrap().persister);
                persister.delete_wallet(id.0).unwrap();
                drop(persister);
                let session = reopen(engine, session);
                let options = crate::ImportOptions {
                    birth_height: Some(BIRTH),
                    ..Default::default()
                };
                let phrase = Zeroizing::new(PHRASE.to_vec());
                let imported = session.import_wallet(phrase, Default::default(), options);
                engine.block_on(imported).unwrap();
                *wallet.session.borrow_mut() = Some(session);
            }
        }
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
