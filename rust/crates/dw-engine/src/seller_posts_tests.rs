//! Abandon, beside a payment that is being handed to its seller.

use std::sync::Arc;
use std::time::Duration;

use dashcore::Transaction;
use dw_vault::{Credential, GrantPurpose};

use super::mempool;
use super::own_spend_disk_tests::{
    COIN, change_of, eventually, own_scripts, start_offline_spv, wait_stored,
};
use super::sent_again_tests::{Handed, Wallet, marks};
use crate::history::TxStatusKind::{Abandoned, Unconfirmed};
use crate::send::CoinSource;
use crate::tx_actions::TxActionRefusal;
use crate::{EngineError, SellerPost};

/// How the seller answers a payment.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    Confirms,
    Refuses,
    /// Never, as when the app stops waiting for it.
    None,
}

fn is_with_seller<T>(result: &Result<T, EngineError>) -> bool {
    matches!(
        result,
        Err(EngineError::TxActionRefused(TxActionRefusal::WithSeller(_)))
    )
}

impl Wallet {
    /// A payment of the coin `n` that waits, with a sync that runs.
    fn waiting(&self, n: usize) -> Transaction {
        let source = CoinSource::Outpoints(vec![self.coins[n]]);
        let (sent, seen) = self.send(source, COIN, true, Handed::Over, None);
        sent.unwrap();
        let tx = seen[0].0.clone();
        let session = self.session();
        mempool(&self.engine, &session, self.id, &tx);
        wait_stored(&session, self.id, &[tx.txid()]);
        tx
    }

    fn post(&self, tx: &Transaction) -> Option<SellerPost> {
        let (session, txid) = (self.session(), tx.txid().to_string());
        let post = session.hand_to_seller(self.id, &txid);
        self.engine.block_on(post).unwrap()
    }

    /// Hands `tx` over once the app has heard that the network has it.
    fn post_once_known(&self, tx: &Transaction) -> SellerPost {
        let mut post = None;
        eventually("its seller gets it", || {
            post = self.post(tx);
            post.is_some()
        });
        post.unwrap()
    }

    /// Abandons `tx` while `post` runs and ends as `answer` after a moment.
    fn abandon_beside(
        &self,
        tx: &Transaction,
        post: SellerPost,
        answer: Answer,
    ) -> Result<(), EngineError> {
        let session = self.session();
        let ends = async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            match answer {
                Answer::Confirms => post.end(true).await,
                Answer::Refuses => post.end(false).await,
                Answer::None => drop(post),
            }
            std::time::Instant::now()
        };
        let abandon = async {
            let done = session.abandon_transaction(self.id, tx.txid()).await;
            (done, std::time::Instant::now())
        };
        let ((done, at), ended) = self.engine.block_on(async { tokio::join!(abandon, ends) });
        assert!(
            at + Duration::from_millis(50) >= ended,
            "it waits for the answer"
        );
        done
    }
}

fn wallet() -> Wallet {
    let wallet = Wallet::new();
    start_offline_spv(&wallet.engine, &wallet.session());
    wallet
}

/// An abandon waits for the seller's answer: the payment stays where the seller confirmed it.
#[test]
fn an_abandon_waits_for_the_sellers_answer() {
    for answer in [Answer::Confirms, Answer::Refuses, Answer::None] {
        let wallet = wallet();
        let tx = wallet.waiting(0);
        let post = wallet.post(&tx).expect("it is handed over");
        let done = wallet.abandon_beside(&tx, post, answer);
        if answer == Answer::Confirms {
            assert!(is_with_seller(&done), "{done:?}");
            wallet.assert_waits(&tx, "confirmed");
            let session = wallet.session();
            let again = session.abandon_transaction(wallet.id, tx.txid());
            wallet.engine.block_on(again).unwrap();
        } else {
            done.unwrap();
        }
        assert_eq!(wallet.row(&tx), Some(Abandoned), "{answer:?}");
        assert!(wallet.post(&tx).is_none(), "{answer:?}: no more");
        wallet.restart();
        assert!(wallet.post(&tx).is_none(), "{answer:?}: after a start");
        wallet.assert_abandoned(&tx, &format!("{answer:?}: a start later"));
    }
}

/// A payment is handed to its seller once at a time, so an abandon chosen meanwhile waits for all
/// of it. The next can begin once the first has ended, however that did.
#[test]
fn a_payment_is_handed_over_once_at_a_time() {
    for answer in [Answer::Refuses, Answer::None] {
        let wallet = wallet();
        let tx = wallet.waiting(0);
        let post = wallet.post(&tx).unwrap();
        assert!(wallet.post(&tx).is_none(), "{answer:?}: one at a time");
        match answer {
            Answer::None => drop(post),
            _ => wallet.engine.block_on(post.end(false)),
        }
        let post = wallet.post(&tx).expect("the first has ended");
        wallet.abandon_beside(&tx, post, answer).unwrap();
        assert_eq!(wallet.row(&tx), Some(Abandoned), "{answer:?}");
    }
}

/// A payment the network has after its abandon is abandoned no longer: its seller gets it.
#[test]
fn an_abandoned_payment_the_network_has_is_handed_over() {
    for in_a_block in [false, true] {
        let wallet = wallet();
        let tx = wallet.waiting(0);
        let session = wallet.session();
        let abandon = session.abandon_transaction(wallet.id, tx.txid());
        wallet.engine.block_on(abandon).unwrap();
        let abandoned = || {
            let session = wallet.session();
            let all = session.abandoned_payments(wallet.id);
            let all = wallet.engine.block_on(all).unwrap();
            all.into_values().filter(|network_has| !network_has).count()
        };
        assert_eq!(abandoned(), 1);
        assert!(wallet.post(&tx).is_none());
        if in_a_block {
            wallet.in_the_next_block(&tx);
            wallet.scan();
        } else {
            wallet.hear_a_lock(&tx);
        }
        drop(session);
        for when in ["at once", "a start later"] {
            let case = format!("in a block {in_a_block}, {when}");
            eventually(&case, || abandoned() == 0);
            let post = wallet.post(&tx).expect(&case);
            wallet.engine.block_on(post.end(false));
            wallet.restart();
        }
    }
}

/// A lock that only an unverified row has, or that a ChainLocked payment beat, does not hand an
/// abandoned payment to its seller.
#[test]
fn an_abandoned_payment_with_a_doubted_lock_is_not_handed_over() {
    let wallet = wallet();
    let tx = wallet.waiting(0);
    let session = wallet.session();
    let abandon = session.abandon_transaction(wallet.id, tx.txid());
    wallet.engine.block_on(abandon).unwrap();
    wallet.hear_a_lock(&tx);
    drop(wallet.post_once_known(&tx));
    let history = &session.hub.history;
    let beaten = crate::history::Defeat {
        winner: dashcore::Txid::all_zeros(),
        height: 1,
        hash: dashcore::BlockHash::all_zeros(),
    };
    for unverified in [true, false] {
        history.with_wallet(wallet.id, |h| {
            if unverified {
                h.fork_unverified.insert(tx.txid());
            } else {
                h.defeats.insert(tx.txid(), beaten);
            }
        });
        assert!(wallet.post(&tx).is_none(), "unverified {unverified}");
        history.with_wallet(wallet.id, |h| {
            h.fork_unverified.remove(&tx.txid());
            h.defeats.remove(&tx.txid());
        });
        assert!(wallet.post(&tx).is_some(), "a verified lock");
    }
}

/// An abandoned payment goes to its seller only while the network has it.
#[test]
fn an_abandoned_payment_goes_to_its_seller_only_while_the_network_has_it() {
    let wallet = wallet();
    let tx = wallet.waiting(0);
    let session = wallet.session();
    let abandon = session.abandon_transaction(wallet.id, tx.txid());
    wallet.engine.block_on(abandon).unwrap();
    drop(session);
    wallet.in_the_next_block(&tx);
    wallet.scan();
    drop(wallet.post_once_known(&tx));
    wallet.replaces_the_last_block();
    for when in ["at once", "a start later"] {
        assert!(wallet.post(&tx).is_none(), "{when}");
        wallet.restart();
    }
    wallet.in_the_next_block(&tx);
    wallet.scan();
    drop(wallet.post_once_known(&tx));
}

/// Once its seller confirmed it, a payment is no longer abandoned. It can be abandoned again,
/// at once or after a start, as the app says then; until then its coins are held.
#[test]
fn an_abandoned_payment_its_seller_confirmed_is_open_again() {
    for claimed in [false, true] {
        let wallet = wallet();
        let tx = wallet.waiting(0);
        let abandon = || {
            let session = wallet.session();
            let abandon = session.abandon_transaction(wallet.id, tx.txid());
            wallet.engine.block_on(abandon)
        };
        abandon().unwrap();
        wallet.in_the_next_block(&tx);
        wallet.scan();
        let post = wallet.post_once_known(&tx);
        wallet.engine.block_on(post.end(true));
        assert!(!marks(&wallet.session(), wallet.id, tx.txid()).1);
        if claimed {
            wallet.session().hub.settle_rereads();
        }
        wallet.replaces_the_last_block();
        wallet.assert_waits(&tx, "confirmed by its seller");
        match abandon() {
            Ok(()) => {}
            Err(EngineError::TxActionRefused(TxActionRefusal::RescanFirst)) => {
                wallet.assert_waits(&tx, "a start first");
                wallet.restart();
                start_offline_spv(&wallet.engine, &wallet.session());
                wallet.assert_waits(&tx, "a start later");
                abandon().unwrap();
            }
            Err(other) => panic!("{other:?}"),
        }
        assert_eq!(wallet.row(&tx), Some(Abandoned));
        assert!(wallet.post(&tx).is_none());
        wallet.restart();
        wallet.assert_abandoned(&tx, "a start after the abandon");
        assert!(wallet.post(&tx).is_none());
    }
}

/// A seller that takes longer than the app waits holds no abandon up; where it confirms the
/// payment after all, that one waits again.
#[test]
fn a_late_confirmation_ends_the_abandon() {
    let wallet = wallet();
    let tx = wallet.waiting(0);
    let post = wallet.post(&tx).unwrap();
    let session = wallet.session();
    let abandon = session.abandon_transaction(wallet.id, tx.txid());
    wallet.engine.block_on(abandon).unwrap();
    wallet.scan();
    assert_eq!(wallet.row(&tx), Some(Abandoned));
    wallet.engine.block_on(post.end(true));
    drop(session);
    for when in ["confirmed", "a start", "another start"] {
        wallet.assert_waits(&tx, when);
        wallet.restart();
    }
}

/// An abandon chosen while a late confirmation is being stored comes after it, and stays.
#[test]
fn an_abandon_beside_a_late_confirmation_comes_after_it() {
    let wallet = wallet();
    let (engine, id) = (&wallet.engine, wallet.id);
    let tx = wallet.waiting(0);
    let post = wallet.post(&tx).unwrap();
    let session = wallet.session();
    // The app waits for this seller no longer.
    engine.block_on(session.sellers_answer([(id, tx.txid())].iter()));
    let pause = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
    let confirmed =
        (session.rt).spawn(crate::coins::HOLD_APPDB_JOB.scope(Arc::clone(&pause), post.end(true)));
    assert!(pause.wait_reached(Duration::from_secs(20)));
    let waits = session.abandon_gate(id).try_read_owned().is_err();
    let (s, txid) = (Arc::clone(&session), tx.txid());
    let mut abandon = (session.rt).spawn(async move { s.abandon_transaction(id, txid).await });
    if !waits {
        let done = engine.block_on(&mut abandon).unwrap();
        assert!(done.is_ok(), "{done:?}");
    }
    pause.release.notify_one();
    engine.block_on(confirmed).unwrap();
    if waits {
        let done = engine.block_on(&mut abandon).unwrap();
        assert!(done.is_ok(), "{done:?}");
    }
    assert!(marks(&session, id, txid).1, "stored as abandoned");
    drop(session);
    wallet.scan();
    wallet.assert_abandoned(&tx, "after the confirmation");
    wallet.restart();
    wallet.assert_abandoned(&tx, "a start later");
}

/// An abandon of the payment before it, chosen meanwhile, finds the confirmed one waiting
/// again, and takes both.
#[test]
fn an_abandon_of_the_payment_before_a_late_confirmed_one_takes_both() {
    let wallet = wallet();
    let (engine, id) = (&wallet.engine, wallet.id);
    let (first, later) = with_a_later_payment(&wallet);
    let later = later();
    let post = wallet.post(&later).unwrap();
    let session = wallet.session();
    // It waits as long as the app does for this seller, and goes through.
    let abandon = session.abandon_transaction(id, later.txid());
    engine.block_on(abandon).unwrap();
    assert_eq!(wallet.row(&first), Some(Unconfirmed));
    let pause = Arc::new(crate::coins::TestPause::default());
    let _release = crate::held_writes::ReleaseOnDrop(Arc::clone(&pause));
    let confirmed =
        (session.rt).spawn(crate::coins::HOLD_APPDB_JOB.scope(Arc::clone(&pause), post.end(true)));
    assert!(pause.wait_reached(Duration::from_secs(20)));
    let gate = session.abandon_gate(id);
    let before = Arc::strong_count(&gate);
    let (s, txid) = (Arc::clone(&session), first.txid());
    let abandon = (session.rt).spawn(async move { s.abandon_transaction(id, txid).await });
    eventually("the abandon waits for the gate", || {
        Arc::strong_count(&gate) > before
    });
    pause.release.notify_one();
    engine.block_on(confirmed).unwrap();
    engine.block_on(abandon).unwrap().unwrap();
    drop(session);
    wallet.scan();
    for when in ["now", "a start later"] {
        for tx in [&first, &later] {
            assert_eq!(wallet.row(tx), Some(Abandoned), "{when}");
            assert!(marks(&wallet.session(), id, tx.txid()).1, "{when}: stored");
        }
        wallet.assert_free_but(&[], 0, when);
        wallet.restart();
    }
}

/// Only the abandon of that payment waits; Remove unconfirmed drops the others meanwhile.
#[test]
fn only_that_payments_abandon_waits() {
    for answer in [Answer::Confirms, Answer::Refuses] {
        let wallet = wallet();
        let [posted, other, third] = [0, 1, 2].map(|n| wallet.waiting(n));
        let post = wallet.post(&posted).unwrap();
        let session = wallet.session();
        let abandon = session.abandon_transaction(wallet.id, other.txid());
        let limit = Duration::from_millis(900);
        let done = wallet
            .engine
            .block_on(async { tokio::time::timeout(limit, abandon).await });
        done.expect("another payment's abandon does not wait")
            .unwrap();
        let (removed, dropped_first) = wallet.engine.block_on(async {
            let ends = async {
                tokio::time::sleep(Duration::from_millis(1_000)).await;
                let gone = (session.hub.history.get(&wallet.id, &third.txid()))
                    .is_some_and(|e| e.is_abandoned());
                post.end(answer == Answer::Confirms).await;
                gone
            };
            tokio::join!(session.drop_unconfirmed(Some(wallet.id)), ends)
        });
        assert!(dropped_first, "{answer:?}: the others don't wait");
        let (count, stays) = match answer {
            Answer::Confirms => (1, Unconfirmed),
            _ => (2, Abandoned),
        };
        assert_eq!(removed.unwrap(), count, "{answer:?}");
        assert_eq!(wallet.row(&posted), Some(stays), "{answer:?}");
    }
}

/// A payment made while Remove unconfirmed waits stays.
#[test]
fn a_payment_made_while_remove_unconfirmed_waits_stays() {
    let wallet = wallet();
    let posted = wallet.waiting(0);
    let post = wallet.post(&posted).unwrap();
    let session = wallet.session();
    let (s, id) = (Arc::clone(&session), wallet.id);
    let removing = (session.rt).spawn(async move { s.drop_unconfirmed(Some(id)).await });
    std::thread::sleep(Duration::from_millis(400));
    let later = wallet.waiting(1);
    wallet.engine.block_on(post.end(false));
    let removed = wallet.engine.block_on(removing).unwrap();
    assert_eq!(removed.unwrap(), 1);
    assert_eq!(wallet.row(&posted), Some(Abandoned));
    assert_eq!(wallet.row(&later), Some(Unconfirmed));
}

/// A payment of the coin 0 whose change a later one spends.
fn with_a_later_payment(wallet: &Wallet) -> (Transaction, impl Fn() -> Transaction + '_) {
    let heard = |source, amount| {
        let (sent, seen) = wallet.send(source, amount, false, Handed::Over, None);
        sent.unwrap();
        let tx = seen[0].0.clone();
        let session = wallet.session();
        mempool(&wallet.engine, &session, wallet.id, &tx);
        wait_stored(&session, wallet.id, &[tx.txid()]);
        tx
    };
    let first = heard(CoinSource::Outpoints(vec![wallet.coins[0]]), COIN / 2);
    let change = change_of(
        &first,
        &own_scripts(&wallet.engine, &wallet.session(), wallet.id),
    );
    let later = move || heard(CoinSource::Outpoints(vec![change]), COIN / 10);
    (first, later)
}

/// A payment whose later one a seller confirms meanwhile stays, and so does that one.
#[test]
fn a_payment_stays_where_the_later_one_was_confirmed() {
    for remove_unconfirmed in [false, true] {
        let wallet = wallet();
        let (first, later) = with_a_later_payment(&wallet);
        let later = later();
        let post = wallet.post(&later).unwrap();
        let session = wallet.session();
        let ends = async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            post.end(true).await;
        };
        let abandon = async {
            if remove_unconfirmed {
                let removed = session.drop_unconfirmed(Some(wallet.id)).await;
                assert_eq!(removed.unwrap(), 0);
            } else {
                let done = session.abandon_transaction(wallet.id, first.txid()).await;
                assert!(is_with_seller(&done), "{done:?}");
            }
        };
        wallet
            .engine
            .block_on(async { tokio::join!(abandon, ends) });
        for tx in [&first, &later] {
            assert_eq!(wallet.row(tx), Some(Unconfirmed), "{remove_unconfirmed}");
        }
    }
}

/// An abandon that waited takes no later payment along that was made meanwhile.
#[test]
fn an_abandon_takes_no_payment_made_while_it_waited() {
    let wallet = wallet();
    let (first, later) = with_a_later_payment(&wallet);
    let post = wallet.post(&first).unwrap();
    let session = wallet.session();
    let (s, id, txid) = (Arc::clone(&session), wallet.id, first.txid());
    let abandoning = (session.rt).spawn(async move { s.abandon_transaction(id, txid).await });
    std::thread::sleep(Duration::from_millis(400));
    let later = later();
    wallet.engine.block_on(post.end(false));
    let done = wallet.engine.block_on(abandoning).unwrap();
    assert!(
        matches!(
            done,
            Err(EngineError::TxActionRefused(TxActionRefusal::Changed))
        ),
        "{done:?}"
    );
    for tx in [&first, &later] {
        assert_eq!(wallet.row(tx), Some(Unconfirmed));
    }
    let again = session.abandon_transaction(wallet.id, first.txid());
    wallet.engine.block_on(again).unwrap();
    for tx in [&first, &later] {
        assert_eq!(wallet.row(tx), Some(Abandoned));
    }
}

/// The app closes the network while an abandon waits: the payment is as it was.
#[test]
fn a_close_while_an_abandon_waits_leaves_the_payment() {
    let wallet = wallet();
    let tx = wallet.waiting(0);
    let post = wallet.post(&tx).unwrap();
    let session = wallet.session();
    let (s, id, txid) = (Arc::clone(&session), wallet.id, tx.txid());
    let abandon = (session.rt).spawn(async move { s.abandon_transaction(id, txid).await.is_ok() });
    std::thread::sleep(Duration::from_millis(400));
    assert!(!abandon.is_finished());
    drop(session);
    wallet.restart();
    drop(post);
    assert!(!wallet.engine.block_on(abandon).unwrap(), "not abandoned");
    wallet.assert_waits(&tx, "a start later");
}

/// The person locks the wallet while an abandon waits: the payment is as it was.
#[test]
fn a_lock_while_an_abandon_waits_leaves_the_payment() {
    let wallet = wallet();
    let tx = wallet.waiting(0);
    let session = wallet.session();
    let purpose = GrantPurpose::ChangeCredential;
    let grant = (session.vault())
        .authorize(purpose, None, Credential::None)
        .unwrap();
    let encrypted = session.encrypt_vault(zeroize::Zeroizing::new(b"typed".to_vec()), grant.id);
    wallet.engine.block_on(encrypted).unwrap();
    let post = wallet.post(&tx).unwrap();
    let locks = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        session.lock_vault().await.unwrap();
        post.end(false).await;
    };
    let abandon = session.abandon_transaction(wallet.id, tx.txid());
    let (done, ()) = (wallet.engine).block_on(async { tokio::join!(abandon, locks) });
    assert!(
        matches!(done, Err(EngineError::Vault(dw_vault::VaultError::Locked))),
        "{done:?}"
    );
    assert_eq!(wallet.row(&tx), Some(Unconfirmed));
}
