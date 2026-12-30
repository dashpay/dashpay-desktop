//! #1258: statuses an earlier version stored from an InstantSend lock it
//! never verified. A tracked asset lock stored `InstantSendLocked` with its
//! proof, and a sent DashPay payment stored `Confirmed`, are written to the
//! network's `wallet.sqlite` through the SQLite persister's own write API,
//! as the builds before 0.3 left them after the store upgrade: their lock
//! row reads unverified (`verified = 0`, what V023 gave every lock stored
//! before it), or there is none. The network is reopened through the
//! engine's real open, as the first start of this version after the
//! upgrade; what the loaded wallet holds is then read.

use std::collections::BTreeMap;
use std::sync::Arc;

use dashcore::{InstantLock, OutPoint, Transaction, TxIn, TxOut, Txid};
use dpp::identity::Identity;
use dpp::identity::state_transition::asset_lock_proof::InstantAssetLockProof;
use dpp::identity::v0::IdentityV0;
use dpp::prelude::{AssetLockProof, Identifier};
use key_wallet::account::{AccountType, StandardAccountType};
use key_wallet::managed_account::transaction_record::{TransactionDirection, TransactionRecord};
use key_wallet::transaction_checking::{BlockInfo, TransactionContext, TransactionType};
use platform_wallet::changeset::{
    AssetLockChangeSet, AssetLockEntry, CoreChangeSet, PlatformWalletChangeSet,
    PlatformWalletPersistence,
};
use platform_wallet::wallet::identity::{PaymentDirection, PaymentEntry, PaymentStatus};
use platform_wallet::{AssetLockFundingType, AssetLockStatus, TrackedAssetLock};
use platform_wallet_storage::{KvStore, ObjectId};

use super::{engine_wallet, reopen};
use crate::session::{NetworkSession, WALLET_DB_FILE};
use crate::{Engine, WalletId};

/// The wallet metadata key the pass sets once it has committed.
const MARKER: &str = "dw_engine.stored_status_recheck";
/// Below the wallet's birth: a block the store already holds.
const MINED_AT: u32 = 400;
const ME: Identifier = Identifier::new([0x11; 32]);
const BOB: Identifier = Identifier::new([0x22; 32]);

fn tx(seed: u8) -> Transaction {
    Transaction {
        version: 3,
        lock_time: 0,
        input: vec![TxIn {
            previous_output: OutPoint::new(Txid::from_byte_array([seed; 32]), 0),
            ..Default::default()
        }],
        output: vec![TxOut {
            value: 1_000_000,
            script_pubkey: dashcore::ScriptBuf::new(),
        }],
        special_transaction_payload: None,
    }
}

fn lock_of(tx: &Transaction) -> InstantLock {
    InstantLock {
        txid: tx.txid(),
        inputs: tx.input.iter().map(|i| i.previous_output).collect(),
        ..InstantLock::default()
    }
}

/// Each test lock's own identity index: the seed of its funding.
fn identity_index(tx: &Transaction) -> u32 {
    u32::from(tx.input[0].previous_output.txid.as_byte_array()[0])
}

/// `tx`'s asset lock in `status`, with the InstantSend proof a pre-0.3
/// build built from its lock.
fn asset_lock(tx: &Transaction, status: AssetLockStatus) -> AssetLockEntry {
    let lock = TrackedAssetLock {
        operation_id: None,
        shielded_recipient: None,
        identity_recipient: None,
        minimum_recipient_credits: None,
        platform_address_recipients: None,
        out_point: OutPoint::new(tx.txid(), 0),
        transaction: tx.clone(),
        account_index: 0,
        funding_type: AssetLockFundingType::IdentityRegistration,
        identity_index: identity_index(tx),
        amount: tx.output[0].value,
        status,
        proof: Some(AssetLockProof::Instant(InstantAssetLockProof::new(
            lock_of(tx),
            tx.clone(),
            0,
        ))),
    };
    (&lock).into()
}

fn store(session: &NetworkSession, id: WalletId, changeset: PlatformWalletChangeSet) {
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.store(id.0, changeset).unwrap();
}

fn store_locks(session: &NetworkSession, id: WalletId, locks: &[AssetLockEntry]) {
    let mut changes = AssetLockChangeSet::default();
    for lock in locks {
        changes.asset_locks.insert(lock.out_point, lock.clone());
    }
    store(
        session,
        id,
        PlatformWalletChangeSet {
            asset_locks: Some(changes),
            ..Default::default()
        },
    );
}

/// `tx`'s lock row; the persister stores every lock it is handed as
/// verified, `verified = false` sets it as a pre-V023 row reads.
fn store_lock_row(session: &NetworkSession, id: WalletId, tx: &Transaction, verified: bool) {
    store_this_lock_row(session, id, tx, lock_of(tx), verified);
}

fn store_this_lock_row(
    session: &NetworkSession,
    id: WalletId,
    tx: &Transaction,
    lock: InstantLock,
    verified: bool,
) {
    store(
        session,
        id,
        PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                instant_locks_for_non_final_records: [(tx.txid(), lock)].into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    if verified {
        return;
    }
    let conn = rusqlite::Connection::open(session_dir(session).join(WALLET_DB_FILE)).unwrap();
    let txid = tx.txid();
    let changed = conn
        .execute(
            "UPDATE core_instant_locks SET verified = 0 WHERE wallet_id = ?1 AND txid = ?2",
            rusqlite::params![id.0.as_slice(), AsRef::<[u8]>::as_ref(&txid)],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

fn record(tx: &Transaction, context: TransactionContext) -> TransactionRecord {
    TransactionRecord::new(
        tx.clone(),
        AccountType::Standard {
            index: key_wallet::ChildIndex::ZERO,
            standard_account_type: StandardAccountType::BIP44Account,
        },
        context,
        TransactionType::Standard,
        TransactionDirection::Outgoing,
        Vec::new(),
        Vec::new(),
        -(tx.output[0].value as i64),
    )
}

fn store_record(session: &NetworkSession, id: WalletId, record: TransactionRecord) {
    store(
        session,
        id,
        PlatformWalletChangeSet {
            core: Some(CoreChangeSet {
                records: vec![record],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
}

fn store_mined(session: &NetworkSession, id: WalletId, tx: &Transaction) {
    let block = BlockInfo::new(MINED_AT, dashcore::BlockHash::from_byte_array([7; 32]), 0);
    store_record(session, id, record(tx, TransactionContext::InBlock(block)));
}

fn session_dir(session: &NetworkSession) -> std::path::PathBuf {
    session.data_dir().to_path_buf()
}

fn tracked(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> BTreeMap<Txid, TrackedAssetLock> {
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    (engine
        .block_on(wallet.asset_locks().list_tracked_locks())
        .into_iter())
    .map(|l| (l.out_point.txid, l))
    .collect()
}

/// The stored `status` column of `tx`'s lock.
fn stored_status(session: &NetworkSession, id: WalletId, tx: &Transaction) -> String {
    let conn = rusqlite::Connection::open(session_dir(session).join(WALLET_DB_FILE)).unwrap();
    conn.query_row(
        "SELECT status FROM asset_locks WHERE wallet_id = ?1 AND identity_index = ?2",
        rusqlite::params![id.0.as_slice(), identity_index(tx)],
        |r| r.get(0),
    )
    .unwrap()
}

fn assert_ready(locks: &BTreeMap<Txid, TrackedAssetLock>, tx: &Transaction, what: &str) {
    let lock = &locks[&tx.txid()];
    assert_eq!(lock.status, AssetLockStatus::InstantSendLocked, "{what}");
    assert!(lock.proof.is_some(), "{what}: its proof");
}

fn assert_waits(locks: &BTreeMap<Txid, TrackedAssetLock>, tx: &Transaction, what: &str) {
    let lock = &locks[&tx.txid()];
    assert_eq!(lock.status, AssetLockStatus::Broadcast, "{what}");
    assert!(lock.proof.is_none(), "{what}: its proof is dropped");
}

fn give_me(engine: &Engine, session: &NetworkSession, id: WalletId) {
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    engine.block_on(async move {
        let identity = Identity::V0(IdentityV0 {
            id: ME,
            public_keys: Default::default(),
            balance: 0,
            revision: 0,
        });
        (wallet.state_mut().await.identity_manager)
            .add_identity(identity, 0, id.0, wallet.persister())
            .unwrap();
    });
}

fn payment(direction: PaymentDirection, status: PaymentStatus) -> PaymentEntry {
    PaymentEntry {
        counterparty_id: BOB,
        amount_duffs: 1_000_000,
        memo: None,
        direction,
        status,
    }
}

fn store_payments(
    session: &NetworkSession,
    id: WalletId,
    payments: &[(&Transaction, PaymentEntry)],
) {
    let by_txid = (payments.iter())
        .map(|(tx, p)| (tx.txid().to_string(), p.clone()))
        .collect();
    store(
        session,
        id,
        PlatformWalletChangeSet {
            dashpay_payments_overlay: Some(BTreeMap::from([(ME, by_txid)])),
            ..Default::default()
        },
    );
}

fn payments(
    engine: &Engine,
    session: &NetworkSession,
    id: WalletId,
) -> BTreeMap<String, PaymentStatus> {
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    engine.block_on(async move {
        let state = wallet.state().await;
        let me = state.identity_manager.managed_identity(&ME).unwrap();
        (me.dashpay().payments.iter())
            .map(|(txid, p)| (txid.clone(), p.status))
            .collect()
    })
}

/// The wallet as an earlier version left it: this build marks a wallet it
/// registers, and no earlier version wrote the mark.
fn from_an_earlier_version(session: &NetworkSession, id: WalletId) {
    let persister = Arc::clone(&session.live().unwrap().persister);
    persister.delete(&ObjectId::Wallet(id.0), MARKER).unwrap();
}

#[test]
fn an_is_locked_asset_lock_without_a_verified_lock_or_block_waits_after_the_upgrade() {
    let (_dir, engine, session, id) = engine_wallet();
    from_an_earlier_version(&session, id);
    let [unverified, bare, verified, mined, consumed, other] = [1, 2, 3, 4, 5, 6].map(tx);
    store_locks(
        &session,
        id,
        &[
            asset_lock(&unverified, AssetLockStatus::InstantSendLocked),
            asset_lock(&bare, AssetLockStatus::InstantSendLocked),
            asset_lock(&verified, AssetLockStatus::InstantSendLocked),
            asset_lock(&mined, AssetLockStatus::InstantSendLocked),
            asset_lock(&consumed, AssetLockStatus::Consumed),
            asset_lock(&other, AssetLockStatus::InstantSendLocked),
        ],
    );
    store_lock_row(&session, id, &unverified, false);
    store_lock_row(&session, id, &verified, true);
    // A later build stored a verified lock for it that its proof does not carry.
    let relocked = InstantLock {
        version: lock_of(&other).version.wrapping_add(1),
        ..lock_of(&other)
    };
    store_this_lock_row(&session, id, &other, relocked, true);
    store_mined(&session, id, &mined);

    let session = reopen(&engine, session);
    let locks = tracked(&engine, &session, id);
    assert_waits(&locks, &unverified, "a lock whose lock row is unverified");
    assert_waits(&locks, &bare, "a lock with no lock row");
    assert_ready(&locks, &verified, "a lock with a verified lock row");
    assert_waits(&locks, &other, "a proof without the verified lock");
    assert_ready(&locks, &mined, "a lock whose funding is mined");
    assert_eq!(stored_status(&session, id, &unverified), "broadcast");
    assert_eq!(stored_status(&session, id, &consumed), "consumed");
    assert!(
        crate::coins::pending_lock_inputs(locks.values())
            .contains(&unverified.input[0].previous_output),
        "its inputs stay out of coin selection"
    );
}

#[test]
fn a_confirmed_sent_payment_without_a_verified_lock_or_block_is_pending_after_the_upgrade() {
    let (_dir, engine, session, id) = engine_wallet();
    from_an_earlier_version(&session, id);
    give_me(&engine, &session, id);
    let [unverified, bare, verified, mined, received] = [11, 12, 13, 14, 15].map(tx);
    let sent = payment(PaymentDirection::Sent, PaymentStatus::Confirmed);
    store_payments(
        &session,
        id,
        &[
            (&unverified, sent.clone()),
            (&bare, sent.clone()),
            (&verified, sent.clone()),
            (&mined, sent.clone()),
            (
                &received,
                payment(PaymentDirection::Received, PaymentStatus::Confirmed),
            ),
        ],
    );
    store_record(
        &session,
        id,
        record(
            &unverified,
            TransactionContext::InstantSend(lock_of(&unverified)),
        ),
    );
    store_lock_row(&session, id, &unverified, false);
    store_lock_row(&session, id, &verified, true);
    store_mined(&session, id, &mined);

    let session = reopen(&engine, session);
    let status = payments(&engine, &session, id);
    let of = |t: &Transaction| status[&t.txid().to_string()];
    assert_eq!(
        of(&unverified),
        PaymentStatus::Pending,
        "an unverified lock"
    );
    assert_eq!(of(&bare), PaymentStatus::Pending, "no lock or block");
    assert_eq!(of(&verified), PaymentStatus::Confirmed, "a verified lock");
    assert_eq!(of(&mined), PaymentStatus::Confirmed, "mined");
    assert_eq!(
        of(&received),
        PaymentStatus::Confirmed,
        "a received payment"
    );

    // The library's reconciliation settles it once its block is stored, and
    // not before.
    let wallet = engine.block_on(session.wallet(&id)).unwrap();
    let w = Arc::clone(&wallet);
    let settled =
        engine.block_on(async move { w.identity().dashpay().reconcile_sent_payments().await });
    assert_eq!(settled.unwrap(), 0, "an unverified lock settles nothing");
    store_mined(&session, id, &unverified);
    let settled =
        engine.block_on(async move { wallet.identity().dashpay().reconcile_sent_payments().await });
    assert_eq!(settled.unwrap(), 1);
    assert_eq!(
        payments(&engine, &session, id)[&unverified.txid().to_string()],
        PaymentStatus::Confirmed
    );
}

#[test]
fn the_recheck_runs_once_per_wallet() {
    let (_dir, engine, session, id) = engine_wallet();
    from_an_earlier_version(&session, id);
    give_me(&engine, &session, id);
    let [first, later] = [21, 22].map(tx);
    store_locks(
        &session,
        id,
        &[asset_lock(&first, AssetLockStatus::InstantSendLocked)],
    );
    let session = reopen(&engine, session);
    assert_waits(
        &tracked(&engine, &session, id),
        &first,
        "the first open's pass",
    );
    let marked = (session.live().unwrap().persister)
        .get(&ObjectId::Wallet(id.0), MARKER)
        .unwrap();
    assert!(marked.is_some(), "the wallet is marked");

    store_locks(
        &session,
        id,
        &[asset_lock(&later, AssetLockStatus::InstantSendLocked)],
    );
    store_payments(
        &session,
        id,
        &[(
            &later,
            payment(PaymentDirection::Sent, PaymentStatus::Confirmed),
        )],
    );
    let session = reopen(&engine, session);
    assert_ready(
        &tracked(&engine, &session, id),
        &later,
        "a lock stored after the pass",
    );
    assert_eq!(
        payments(&engine, &session, id)[&later.txid().to_string()],
        PaymentStatus::Confirmed,
        "a payment stored after the pass"
    );
}

/// A wallet this build registered stores only what this build wrote: its
/// lock is not re-checked at the next open.
#[test]
fn a_wallet_this_build_registers_is_not_rechecked() {
    let (_dir, engine, session, id) = engine_wallet();
    let marked = (session.live().unwrap().persister)
        .get(&ObjectId::Wallet(id.0), MARKER)
        .unwrap();
    assert!(marked.is_some(), "a wallet this build registers is marked");
    let lock = tx(31);
    store_locks(
        &session,
        id,
        &[asset_lock(&lock, AssetLockStatus::InstantSendLocked)],
    );
    let session = reopen(&engine, session);
    assert_ready(&tracked(&engine, &session, id), &lock, "this build's lock");
}
