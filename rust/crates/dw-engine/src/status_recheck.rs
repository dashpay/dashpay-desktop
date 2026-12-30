//! The open's re-check of the statuses an earlier version stored as final
//! from an InstantSend lock it never verified.
//!
//! The store reads a transaction or a coin as InstantSend-locked only on a
//! lock row stored as verified, but two statuses platform-wallet keeps in
//! its own blobs were written from such locks and nothing reads them again:
//! a tracked asset lock `InstantSendLocked` with its cached proof (a resume
//! returns that proof, so the identity funding reads as ready) and a sent
//! DashPay payment `Confirmed` (reconciliation reads only `Pending` ones).
//!
//! Once per wallet, after the persister has upgraded `wallet.sqlite` and
//! before any wallet loads, each unconsumed asset lock in that status whose
//! funding transaction the wallet's store holds neither mined nor with a
//! lock row stored as verified (naming it, and the lock its proof carries)
//! goes back to `Broadcast` with no proof: a resume then waits for a verified lock or a ChainLock, and its
//! inputs stay out of coin selection as a pending lock's do. Each sent
//! payment stored `Confirmed` whose transaction is the same goes back to
//! `Pending`, which reconciliation settles once the store holds it mined or
//! verified-locked. A consumed lock, and anything mined or verified-locked,
//! keeps its status. The locks are read through the persister's own load,
//! only when a wallet to check has a lock stored in that status; both
//! writes go through the persister. The wallet's marker is written once
//! they are committed, in the wallet's metadata in `wallet.sqlite`, so a
//! store put back from a backup is checked again; a wallet this build
//! registers is marked then. A wallet whose pass
//! fails is left as it was and checked at the next open.

use std::collections::BTreeMap;
use std::path::Path;

use dashcore::{InstantLock, OutPoint, Txid};
use dpp::prelude::{AssetLockProof, Identifier};
use platform_wallet::changeset::{
    AssetLockChangeSet, AssetLockEntry, ClientStartState, PlatformWalletChangeSet,
    PlatformWalletPersistence,
};
use platform_wallet::wallet::identity::{PaymentDirection, PaymentEntry, PaymentStatus};
use platform_wallet::{AssetLockStatus, TrackedAssetLock};
use platform_wallet_storage::{KvStore, ObjectId, SqlitePersister};
use rusqlite::OptionalExtension;

use crate::WalletId;

/// The wallet's metadata key, set once its pass has committed.
pub(crate) const MARKER: &str = "dw_engine.stored_status_recheck";

/// One identity's payments, by txid.
type Payments = BTreeMap<String, PaymentEntry>;

/// What one wallet's pass put back.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Asset locks set back to `Broadcast`.
    pub(crate) locks: Vec<OutPoint>,
    /// Sent payments set back to `Pending`, by owner identity and txid.
    pub(crate) payments: Vec<(Identifier, String)>,
}

/// Runs the pass for each of `wallets` not yet marked; returns what each
/// wallet that ran put back. A wallet whose pass fails is logged and left
/// unmarked.
pub(crate) fn recheck(
    persister: &SqlitePersister,
    db_path: &Path,
    wallets: &[WalletId],
) -> BTreeMap<WalletId, Outcome> {
    let mut done = BTreeMap::new();
    if wallets.is_empty() {
        return done;
    }
    let conn = match open(db_path) {
        Ok(conn) => conn,
        Err(e) => {
            tracing::warn!(error = %e, "stored status re-check: the store does not open; nothing checked");
            return done;
        }
    };
    let mut loaded = None;
    for &wallet in wallets {
        match recheck_wallet(persister, &conn, wallet, &mut loaded) {
            Ok(Some(outcome)) => {
                if !outcome.locks.is_empty() || !outcome.payments.is_empty() {
                    tracing::warn!(wallet_id = %wallet, locks = ?outcome.locks, payments = ?outcome.payments,
                        "stored status re-check: put back statuses an earlier version stored from an unverified lock");
                }
                done.insert(wallet, outcome);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(wallet_id = %wallet, error = %e, "stored status re-check: stopped; checked again at the next open")
            }
        }
    }
    done
}

/// Marks a wallet this build has just registered: what it stores is this
/// build's. One that already stores a status the pass re-checks (rows kept
/// from before the open whose pass did not finish) is left to the next
/// open's pass.
pub(crate) fn mark_registered(persister: &SqlitePersister, db_path: &Path, wallet: WalletId) {
    let scope = ObjectId::Wallet(wallet.0);
    let marked = (|| {
        if (persister.get(&scope, MARKER).map_err(err)?).is_some() {
            return Ok(());
        }
        let conn = open(db_path).map_err(err)?;
        if has_locked(&conn, wallet).map_err(err)? || !confirmed_sent(&conn, wallet)?.is_empty() {
            return Ok(());
        }
        persister.put(&scope, MARKER, &[1]).map_err(err)
    })();
    if let Err(e) = marked {
        tracing::warn!(wallet_id = %wallet, error = %e, "stored status re-check: a new wallet was not marked; checked at the next open");
    }
}

fn open(db_path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `None` when the wallet is already marked. `loaded` is the persister's
/// load, read the first time a wallet needs it.
fn recheck_wallet(
    persister: &SqlitePersister,
    conn: &rusqlite::Connection,
    wallet: WalletId,
    loaded: &mut Option<ClientStartState>,
) -> Result<Option<Outcome>, String> {
    let scope = ObjectId::Wallet(wallet.0);
    if (persister.get(&scope, MARKER).map_err(err)?).is_some() {
        return Ok(None);
    }
    let mut outcome = Outcome::default();
    let mut locks = AssetLockChangeSet::default();
    if has_locked(conn, wallet).map_err(err)? {
        let state = match loaded.take() {
            Some(state) => state,
            None => persister.load().map_err(err)?,
        };
        let judged = judge_locks(conn, wallet, &state, &mut locks, &mut outcome);
        *loaded = Some(state);
        judged?;
    }
    let mut payments: BTreeMap<Identifier, Payments> = BTreeMap::new();
    for (identity, stored) in confirmed_sent(conn, wallet)? {
        for (txid, mut payment) in stored {
            let Ok(parsed) = txid.parse::<Txid>() else {
                continue;
            };
            if settled(conn, wallet, &parsed).map_err(err)? {
                continue;
            }
            payment.status = PaymentStatus::Pending;
            outcome.payments.push((identity, txid.clone()));
            payments.entry(identity).or_default().insert(txid, payment);
        }
    }
    if !locks.asset_locks.is_empty() || !payments.is_empty() {
        let changeset = PlatformWalletChangeSet {
            asset_locks: (!locks.asset_locks.is_empty()).then_some(locks),
            dashpay_payments_overlay: (!payments.is_empty()).then_some(payments),
            ..Default::default()
        };
        (persister.store(wallet.0, changeset)).map_err(err)?;
    }
    (persister.put(&scope, MARKER, &[1])).map_err(err)?;
    Ok(Some(outcome))
}

/// Puts each of the wallet's loaded locks in `InstantSendLocked` that the
/// store does not hold settled back to `Broadcast` with no proof.
fn judge_locks(
    conn: &rusqlite::Connection,
    wallet: WalletId,
    state: &ClientStartState,
    locks: &mut AssetLockChangeSet,
    outcome: &mut Outcome,
) -> Result<(), String> {
    let stored = (state.wallets.get(&wallet.0)).ok_or("the wallet did not load")?;
    for (&outpoint, lock) in stored.unused_asset_locks.values().flatten() {
        if lock.status != AssetLockStatus::InstantSendLocked
            || lock_settled(conn, wallet, lock).map_err(err)?
        {
            continue;
        }
        let mut entry: AssetLockEntry = lock.into();
        entry.status = AssetLockStatus::Broadcast;
        entry.proof = None;
        locks.asset_locks.insert(outpoint, entry);
        outcome.locks.push(outpoint);
    }
    Ok(())
}

/// The wallet stores an asset lock as InstantSend-locked.
fn has_locked(conn: &rusqlite::Connection, wallet: WalletId) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM asset_locks WHERE wallet_id = ?1 AND status = 'is_locked')",
        [wallet.0.as_slice()],
        |r| r.get(0),
    )
}

/// Each identity of `wallet` with its sent payments stored `Confirmed`.
fn confirmed_sent(
    conn: &rusqlite::Connection,
    wallet: WalletId,
) -> Result<Vec<(Identifier, Payments)>, String> {
    let mut stmt = (conn.prepare(
        "SELECT identity_id, entry_blob, entry_format FROM identities WHERE wallet_id = ?1",
    ))
    .map_err(err)?;
    let rows = stmt
        .query_map([wallet.0.as_slice()], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(err)?;
    let mut out = Vec::new();
    for row in rows {
        let (id, blob, format) = row.map_err(err)?;
        let id = <[u8; 32]>::try_from(id).map_err(|_| "an identity key of the wrong size")?;
        let entry = platform_wallet_storage::sqlite::decode_identity(&blob, format).map_err(err)?;
        let confirmed: Payments = (entry.dashpay_payments.into_iter())
            .filter(|(_, p)| {
                p.direction == PaymentDirection::Sent && p.status == PaymentStatus::Confirmed
            })
            .collect();
        if !confirmed.is_empty() {
            out.push((Identifier::from(id), confirmed));
        }
    }
    Ok(out)
}

/// The wallet's store holds `txid` mined, or with a lock row stored as
/// verified that names it, as the store reads one.
fn settled(conn: &rusqlite::Connection, wallet: WalletId, txid: &Txid) -> rusqlite::Result<bool> {
    Ok(mined(conn, wallet, txid)? || verified_lock(conn, wallet, txid)?.is_some())
}

fn mined(conn: &rusqlite::Connection, wallet: WalletId, txid: &Txid) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM core_transactions WHERE wallet_id = ?1 AND txid = ?2 \
         AND (height IS NOT NULL OR finalized <> 0))",
        rusqlite::params![wallet.0.as_slice(), AsRef::<[u8]>::as_ref(txid)],
        |r| r.get(0),
    )
}

/// `txid`'s lock row stored as verified, when it names `txid`.
fn verified_lock(
    conn: &rusqlite::Connection,
    wallet: WalletId,
    txid: &Txid,
) -> rusqlite::Result<Option<InstantLock>> {
    let blob: Option<Vec<u8>> = conn
        .query_row(
            "SELECT islock_blob FROM core_instant_locks \
             WHERE wallet_id = ?1 AND txid = ?2 AND verified = 1",
            rusqlite::params![wallet.0.as_slice(), AsRef::<[u8]>::as_ref(txid)],
            |r| r.get(0),
        )
        .optional()?;
    Ok((blob.as_deref())
        .and_then(crate::history_ops::decode_lock)
        .filter(|lock| lock.txid == *txid))
}

/// An InstantSend-locked asset lock stays as it is when its funding is
/// mined, or when the store's verified lock for it is the one its proof
/// carries.
fn lock_settled(
    conn: &rusqlite::Connection,
    wallet: WalletId,
    lock: &TrackedAssetLock,
) -> rusqlite::Result<bool> {
    let txid = &lock.out_point.txid;
    if mined(conn, wallet, txid)? {
        return Ok(true);
    }
    let Some(verified) = verified_lock(conn, wallet, txid)? else {
        return Ok(false);
    };
    Ok(match &lock.proof {
        Some(AssetLockProof::Instant(proof)) => *proof.instant_lock() == verified,
        _ => true,
    })
}
