//! An InstantSend lock the network told is in the store at once, whatever the
//! wallet library still has to write before it: the app can end at any time.

use std::sync::Barrier;

use dash_spv::EventHandler;
use dash_spv::SyncEvent;
use platform_wallet::changeset::PlatformWalletChangeSet;

use super::own_spend_disk_tests::eventually;
use super::*;
use crate::store::StoreHold;

/// What the library was still writing as the lock came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// A block, the payment being stored.
    ABlock,
    /// The payment itself.
    ThePayment,
}

/// Who passes the lock on first. The library tells the app of locks and of its
/// wallets' payments on two tasks, so either can be ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    TheNetwork,
    TheWallet,
    /// The network, even before the wallet tells of the payment.
    BeforeThePayment,
}

/// The network told the lock of `tx`.
fn told(session: &NetworkSession, tx: &Transaction) {
    let lock = InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..InstantLock::default()
    };
    session.hub.on_sync_event(&SyncEvent::InstantLockReceived {
        instant_lock: lock,
        validated: true,
    });
}

fn rows(session: &NetworkSession, table: &str, txid: Txid) -> i64 {
    let store = session.data_dir().join(crate::session::WALLET_DB_FILE);
    let conn = rusqlite::Connection::open(store).unwrap();
    let count = format!("SELECT count(*) FROM {table} WHERE txid = ?1");
    let txid: &[u8] = txid.as_ref();
    conn.query_row(&count, [txid], |row| row.get(0)).unwrap()
}

/// `data` as a kill leaves it on the disk now, opened by the next start.
fn killed_now(data: &std::path::Path) -> (tempfile::TempDir, Engine, Arc<NetworkSession>) {
    use dw_vault::{KdfParams, KdfPolicy, MemoryOsStore, VaultConfig};
    let dir = dw_testutil::private_tempdir();
    dw_testutil::copy_dir(data, &dir.path().join("data"));
    let config = crate::EngineConfig {
        data_root: dir.path().join("data"),
        worker_threads: Some(2),
        vault: VaultConfig {
            kdf: KdfPolicy::Fixed(KdfParams::TEST),
            os_store: Arc::new(MemoryOsStore::new()),
            ..Default::default()
        },
    };
    let engine = Engine::new(config, Arc::new(Recorder::default())).unwrap();
    let session = open(&engine);
    (dir, engine, session)
}

fn a_kill_right_after_the_lock_keeps_it(new_wallet: bool, behind: Behind, first: First) {
    let (dir, engine, mut session, id) = engine_wallet();
    if !new_wallet {
        session = reopen(&engine, session);
    }
    let data = dir.path().join("data");
    let tx = payment(&receive_address(&engine, &session, id));
    let txid = tx.txid();
    let writing = Arc::new((Barrier::new(2), Barrier::new(2)));
    let holds = |what: fn(&PlatformWalletChangeSet) -> bool| {
        let hold: StoreHold = (Box::new(what), Arc::clone(&writing));
        *session.live().unwrap().store.hold_store.lock().unwrap() = Some(hold);
    };
    let core = |c: &PlatformWalletChangeSet| c.core.is_some();
    match behind {
        Behind::ABlock => {
            mempool(&engine, &session, id, &tx);
            eventually("the payment is stored", || {
                rows(&session, "core_transactions", txid) == 1
            });
            holds(core);
            let mut unrelated = payment(&receive_address(&engine, &session, id));
            unrelated.input[0].previous_output.vout = 1;
            unrelated.output[0].script_pubkey = dashcore::ScriptBuf::new_op_return(&[1]);
            mined(&engine, &session, id, BIRTH + 1, vec![unrelated]);
        }
        Behind::ThePayment => {
            holds(core);
            if first == First::BeforeThePayment {
                told(&session, &tx);
            }
            mempool(&engine, &session, id, &tx);
        }
    }
    writing.0.wait();

    if first == First::TheNetwork {
        told(&session, &tx);
    }
    instant_lock(&engine, &session, id, &tx);
    if first == First::TheWallet {
        told(&session, &tx);
    }
    let saved = |session: &NetworkSession| {
        let appdb = &session.live().unwrap().appdb;
        let saved = crate::tx_actions::saved_pending_locks(appdb, id);
        saved.iter().filter(|(lock, _)| lock.txid == txid).count() as i64
    };
    eventually("the lock is stored", || match behind {
        Behind::ABlock => rows(&session, "core_instant_locks", txid) == 1,
        Behind::ThePayment => saved(&session) == 1,
    });
    let (_dir, engine, killed) = killed_now(&data);
    writing.1.wait();
    drop(session);

    if behind == Behind::ABlock {
        return assert_locked(&killed, id, txid);
    }
    assert_eq!(rows(&killed, "core_transactions", txid), 0);
    // The network tells the payment again, but not its lock.
    mempool(&engine, &killed, id, &tx);
    assert_locked(&killed, id, txid);
    eventually("the payment is stored", || {
        rows(&killed, "core_transactions", txid) == 1
    });
    let again = reopen(&engine, killed);
    assert_eq!(rows(&again, "core_instant_locks", txid), 1);
    assert_eq!(saved(&again), 0, "the copy is no longer needed");
    assert_locked(&again, id, txid);
}

fn assert_locked(session: &NetworkSession, id: WalletId, txid: Txid) {
    let entry = session.hub.history.get(&id, &txid).unwrap();
    assert!(
        crate::history::instant_locked(&entry),
        "{:?}",
        entry.context
    );
}

#[test]
fn a_lock_heard_while_a_block_is_written_survives_a_kill() {
    a_kill_right_after_the_lock_keeps_it(false, Behind::ABlock, First::TheWallet);
}

#[test]
fn a_lock_of_a_wallet_added_now_survives_a_kill_while_a_block_is_written() {
    a_kill_right_after_the_lock_keeps_it(true, Behind::ABlock, First::TheNetwork);
}

#[test]
fn a_lock_heard_before_its_payment_is_written_survives_a_kill() {
    a_kill_right_after_the_lock_keeps_it(false, Behind::ThePayment, First::TheNetwork);
}

#[test]
fn a_lock_of_a_wallet_added_now_survives_a_kill_before_its_payment_is_written() {
    a_kill_right_after_the_lock_keeps_it(true, Behind::ThePayment, First::TheWallet);
}

#[test]
fn a_lock_heard_before_its_payment_survives_a_kill() {
    a_kill_right_after_the_lock_keeps_it(false, Behind::ThePayment, First::BeforeThePayment);
}

#[test]
fn a_lock_heard_before_the_payment_of_a_wallet_added_now_survives_a_kill() {
    a_kill_right_after_the_lock_keeps_it(true, Behind::ThePayment, First::BeforeThePayment);
}

/// A copy kept for a payment that is gone would hold the payment's coins at
/// every start.
#[test]
fn the_copy_of_a_lock_goes_with_its_payment() {
    use crate::tx_actions::{forget_sent, save_pending_lock, saved_pending_locks};
    let (_dir, engine, session, id) = engine_wallet();
    let tx = payment(&receive_address(&engine, &session, id));
    let appdb = &session.live().unwrap().appdb;
    let lock = InstantLock {
        txid: tx.txid(),
        ..InstantLock::default()
    };
    save_pending_lock(appdb, id, &lock, false).unwrap();
    assert_eq!(saved_pending_locks(appdb, id).len(), 1);
    forget_sent(appdb, id, &[tx.txid()]).unwrap();
    assert!(saved_pending_locks(appdb, id).is_empty());
}
