//! This install's Core → Shielded locks whose apply Platform was not seen to
//! prove, once Platform's proved state shows them used (DEC-1045 as amended).
//!
//! Only the lock's one-time credit key can have used it, so this phrase did.
//! What that says depends on what the lock was for:
//!
//! - **A move into the wallet's own Shielded balance** is there, whichever
//!   device of the phrase applied it: it is settled.
//! - **A payment to someone** need not have reached them. The transition
//!   names the recipient, not the lock, so another device of the phrase,
//!   which knows nothing of the payment, finishes the lock to itself. It is
//!   settled only when the pool shows that the recipient was paid
//!   ([`Notes::paying`]); its note's row is then the payment's in the
//!   history. Otherwise it stays open, and lists `used` once a whole scan
//!   showed nothing. That is no sign that it failed.
//!
//! It settles under the wallet's shielded lock: before "Check again" signs,
//! after an apply with no proved answer, and in the background ([`start`]),
//! which reads Platform and scans before it takes that lock. Under
//! it, it reads again only a partly used lock: this one, or another payment's
//! like it. A used lock no step settles is marked of unknown consumption, so it
//! blocks no new shield.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dashcore::{OutPoint, Txid};
use dpp::balances::credits::CREDITS_PER_DUFF;
use platform_wallet::wallet::shielded::{
    ShieldedActivityEntry, ShieldedActivityKind as Kind, ShieldedActivityStatus as Status,
    ShieldedDirection as Direction, ShieldedNote, ShieldedOutgoingNote, compute_activity_id,
};

use super::earlier_payment::{Doubt, note_doubt};
use super::errors::PlatformError;
use super::registration_flow::LockInfo;
use super::shielded_pool::{self as pool, PassOutcome, Recipient, ShieldedLib};
use super::unfinished_auto::{KindChecks, PACE};
use super::unfinished_locks::{LockKindId, Mark, SpentRead, record, remaining_of};
use super::unfinished_shields::read_spent;
use crate::{NetworkSession, PlatformChange, WalletId};

/// How long a payment waits for the notes the wallet sent before it, which a
/// scan may hold.
const BEFORE_WAIT: Duration = Duration::from_secs(2);

/// How long a check waits for the wallet's notes.
const NOTES_WAIT: Duration = Duration::from_secs(5);

/// How long a check waits, in all, for what Platform says of the payments
/// like the one looked at.
pub(super) const RESTS_WAIT: Duration = match cfg!(test) {
    true => Duration::from_millis(500),
    false => Duration::from_secs(5),
};

/// The mark, in the wallet's shield dispatch scope, of a payment whose lock
/// Platform proved used and whose recipient is not known to be paid.
pub(super) fn used_key(txid: Txid) -> String {
    format!("used:{txid}")
}

/// The mark, beside a payment step's address, of the notes like its own that
/// the wallet had sent before it ([`sent_before`]).
pub(super) fn before_key(step: &str) -> String {
    format!("before:{step}")
}

/// Whether the wallet's notes were scanned for since the app started. The
/// library keeps them in memory only, so till then it has none to show.
pub(super) async fn scanned_yet(lib: &impl ShieldedLib) -> Result<bool, PlatformError> {
    Ok(lib
        .ledger()
        .await?
        .is_some_and(|l| l.synced_index.is_some()))
}

/// The notes to `to` the wallet knows it sent, as [`before_key`] keeps them,
/// before a new payment to it; `None` while its scan is not caught up, when
/// one found later may be older.
pub(super) async fn sent_before(lib: &impl ShieldedLib, to: &[u8; 43]) -> Option<String> {
    let state = lib.sync_state();
    let recent = state.last_sync_at.is_some() && !state.last_pass_failed;
    if !recent || state.syncing || state.scan.is_some() {
        return None;
    }
    let sent = tokio::time::timeout(BEFORE_WAIT, async {
        match scanned_yet(lib).await {
            Ok(true) => lib.sent_notes().await.ok(),
            _ => None,
        }
    });
    let sent = sent.await.ok()??;
    let like = sent.iter().filter(|note| note.recipient == to[..]);
    Some(
        like.map(|note| hex::encode(note.cmx))
            .collect::<Vec<_>>()
            .join(","),
    )
}

/// What [`sent_before`] kept for the payment by lock `txid`; `None` when it
/// kept nothing (a payment an earlier version made, one before the scan).
async fn kept_before(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<Option<HashSet<[u8; 32]>>, PlatformError> {
    let step =
        (session.leases.shield_payment_step(wallet, txid)?).ok_or(PlatformError::Unavailable)?;
    let kept = session
        .appdb_op(move |db| db.setting(&format!("shield-dispatch:{wallet}"), &before_key(&step)))
        .await
        .map_err(PlatformError::from)?;
    Ok(kept.map(|kept| {
        (kept.split(','))
            .filter_map(|cmx| hex::decode(cmx).ok()?.try_into().ok())
            .collect()
    }))
}

/// Whether the payment by lock `txid` has that mark.
pub(super) async fn is_used(session: &NetworkSession, wallet: WalletId, txid: Txid) -> bool {
    let read = session
        .appdb_op(move |db| db.setting(&format!("shield-dispatch:{wallet}"), &used_key(txid)))
        .await;
    read.unwrap_or_else(|error| {
        tracing::warn!(%txid, %error, "a payment's mark could not be read");
        None
    })
    .is_some()
}

/// The scan of the pool that began once a lock was used, which what a check
/// says of a payment needs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scan {
    /// Not run yet: the check runs it.
    Now,
    Done,
    /// Not run: a later check does.
    Later,
}

/// Reads Platform's proved state of the lock at `at`, one of this install's,
/// and settles it when it was used and that says enough (module doc).
pub(super) async fn check(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    at: OutPoint,
    scan: Scan,
) -> (SpentRead, bool) {
    let read = read_spent(session, wallet, lib, at).await;
    let settled =
        read == SpentRead::Consumed && settle(session, wallet, lib, at, scan).await == Settled::Yes;
    (read, settled)
}

/// Whom the lock at `at` paid; `None` for the wallet itself.
async fn payee(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    at: OutPoint,
) -> Result<Option<[u8; 43]>, PlatformError> {
    let Some(to) = pool::payment_recipient(session, wallet, at.txid).await? else {
        return Ok(None);
    };
    let to = to.to_raw_bytes();
    match lib.owns_address(to).await {
        Some(true) => Ok(None),
        Some(false) => Ok(Some(to)),
        None => Err(PlatformError::Unavailable),
    }
}

/// Whether a used lock is settled now ([`settle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Settled {
    Yes,
    /// A whole scan since shows no arrival of its payment.
    No,
    /// The wallet has no record of the lock, so of what amount its payment's
    /// note is: nothing it has can show the arrival.
    NoRecord,
    /// That could not be told now.
    Unread,
}

/// Settles the lock at `at`, which Platform proved used.
pub(super) async fn settle(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    at: OutPoint,
    scan: Scan,
) -> Settled {
    let settled = settled(session, wallet, lib, at, scan).await;
    if settled != Settled::Yes {
        lib.mark_unknown(at.txid).await;
    }
    settled
}

async fn settled(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    at: OutPoint,
    scan: Scan,
) -> Settled {
    let shown = match pool::lock_recipient(session, wallet, at.txid).await {
        // Only the user can say whether it arrived.
        Ok(Recipient::Lost) => payment(session, wallet, lib, at, None, scan).await,
        _ => match payee(session, wallet, lib, at).await {
            Ok(None) => Ok(Shown::Arrived),
            Ok(to) => payment(session, wallet, lib, at, to, scan).await,
            Err(e) => Err(e),
        },
    };
    let shown = shown.unwrap_or_else(|error| {
        tracing::warn!(%at, %error, "whether a used lock's payment arrived could not be checked");
        Shown::Unscanned
    });
    if shown == Shown::Unscanned {
        return Settled::Unread;
    }
    if shown == Shown::NoRecord {
        return Settled::NoRecord;
    }
    if shown == Shown::Nothing {
        tracing::warn!(%at, "a payment's lock is used, and nothing shows its recipient was paid");
        let mark = session
            .appdb_op(move |db| {
                let scope = format!("shield-dispatch:{wallet}");
                db.set_setting_durable(&scope, &used_key(at.txid), Some("1"))
            })
            .await;
        if let Err(error) = mark {
            tracing::warn!(%at, %error, "a payment's used lock could not be marked");
        }
        // From here on the app says that it isn't confirmed, whatever comes of
        // this.
        note_doubt(session, wallet, at.txid, Doubt::Unconfirmed).await;
        return Settled::No;
    }
    if let Err(error) = lib.settle(at.txid).await {
        tracing::warn!(%at, %error, "could not record a used shield lock settled");
        return Settled::Unread;
    }
    record(session, wallet, LockKindId::Shielded, Mark::Settled, at).await;
    tracing::info!(%at, "a shield lock Platform proved used is settled");
    Settled::Yes
}

/// What a scan of the pool shows of a used lock's payment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// It reached whom it was for.
    Arrived,
    /// A whole scan after the use has no sign that it did.
    Nothing,
    /// [`Settled::NoRecord`].
    NoRecord,
    /// The pool could not be scanned or read: nothing can be told.
    Unscanned,
}

/// What the payment by a lock of `duffs` delivers, in duffs: the lock less the
/// pool's fee, which was on top of the amount. `None` where that fee is not
/// known.
pub(super) fn delivers(lib: &impl ShieldedLib, duffs: u64) -> Option<u64> {
    let note = (duffs.saturating_mul(CREDITS_PER_DUFF)).checked_sub(lib.shield_fee().ok()?)?;
    Some(note / CREDITS_PER_DUFF)
}

/// What the pool shows of the payment to `to`, where that is known, by the lock
/// at `at`, used: read after a pass that began once the lock was used. Links the note that
/// paid it, first, so a stop before the lock is settled loses nothing.
async fn payment(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    at: OutPoint,
    to: Option<[u8; 43]>,
    scan: Scan,
) -> Result<Shown, PlatformError> {
    let linked = lib.linked_payments().await?;
    if linked.iter().any(|(txid, _)| *txid == at.txid) {
        return Ok(Shown::Arrived);
    }
    let scanned = match scan {
        Scan::Now => lib.sync_now().await == PassOutcome::Ran,
        Scan::Done => true,
        Scan::Later => false,
    };
    if !scanned {
        return Ok(Shown::Unscanned);
    }
    let Some(to) = to else {
        return Ok(Shown::Nothing);
    };
    let settled = lib.recorded_settled().await?;
    let order = (session.leases.shield_payment_order(wallet)).ok_or(PlatformError::Unavailable)?;
    let locks = lib.shield_locks().await;
    let Some(own) = locks.iter().find(|l| l.outpoint == at) else {
        return Ok(Shown::NoRecord);
    };
    let amount = own.amount;
    // Whether something that counts could not be read: then a note that is
    // not found may still be there.
    let mut unread = false;
    let left = remaining_of(session, wallet, LockKindId::Shielded).await;
    let left = left.unwrap_or_else(|error| {
        tracing::warn!(%wallet, %error, "what is left of partly used locks could not be read");
        unread = true;
        HashMap::new()
    });
    // Its lock is used up now, and had a rest before: it made no note, and any
    // there is another's.
    if had_rest(own, &left) {
        return Ok(Shown::Nothing);
    }
    let named: HashSet<Txid> = linked.iter().map(|(txid, _)| *txid).collect();
    let before = kept_before(session, wallet, at.txid).await?;
    let mut like = Vec::new();
    for lock in &locks {
        let txid = lock.outpoint.txid;
        if lock.amount != amount || !order.contains_key(&txid) || named.contains(&txid) {
            continue;
        }
        // One whose recipient is no longer known may have been theirs. It
        // counts as theirs, but where only the number of notes can decide,
        // nothing can.
        let theirs = match pool::lock_recipient(session, wallet, txid).await {
            Ok(Recipient::Own) => false,
            Ok(Recipient::Other(other)) => other.to_raw_bytes() == to,
            Ok(Recipient::Lost) if before.is_none() => return Ok(Shown::Nothing),
            Ok(Recipient::Lost) => true,
            Err(error) if before.is_none() => return Err(error),
            Err(_) => {
                unread = true;
                true
            }
        };
        if theirs {
            like.push(lock);
        }
    }
    let without = match before {
        Some(_) => made_no_note(lib, &like, &left).await,
        None => Some(HashSet::new()),
    };
    unread |= without.is_none();
    let without = without.unwrap_or_default();
    let mut alike = Alike::default();
    for lock in like {
        let txid = lock.outpoint.txid;
        if without.contains(&lock.outpoint) {
            continue;
        }
        if !settled.contains(&txid) {
            alike.open += 1;
        } else if before.is_none() || signed_after(&order, txid, at.txid) {
            alike.later += 1;
        } else {
            let before = kept_before(session, wallet, txid).await?;
            alike.settled.push(before.unwrap_or_default());
        }
    }
    let read = tokio::time::timeout(NOTES_WAIT, async {
        if !scanned_yet(lib).await? {
            return Ok(None);
        }
        // First: a pass may end between two reads, and a payment it found
        // must not count without a note that came back with it.
        let sent = lib.sent_notes().await?;
        let (rows, spends) = lib.known_history().await?;
        let outputs = spends.into_iter().flat_map(|(_, (outputs, _))| outputs);
        Ok::<_, PlatformError>(Some(Notes {
            rows,
            spent: outputs.collect(),
            linked: linked.into_iter().map(|(_, row)| row).collect(),
            own: lib.all_notes().await?,
            sent,
            before,
        }))
    });
    let Some(notes) = read.await.unwrap_or(Ok(None))? else {
        return Ok(Shown::Unscanned);
    };
    let lock = amount.saturating_mul(CREDITS_PER_DUFF);
    let Some(row) = notes.paying(&to, lock, lib.shield_fee()?, alike) else {
        return Ok(match unread {
            true => Shown::Unscanned,
            false => Shown::Nothing,
        });
    };
    lib.link_payment(at.txid, row).await?;
    Ok(Shown::Arrived)
}

/// Whether the payment by `lock` was signed after the one by `other`, as far
/// as their `order` is known
/// ([`shield_payment_order`](super::lease::LeaseTable::shield_payment_order)).
pub(super) fn signed_after(order: &HashMap<Txid, u64>, lock: Txid, other: Txid) -> bool {
    matches!((order.get(&lock), order.get(&other)), (Some(lock), Some(other)) if lock > other)
}

/// Whether Platform proved a rest of `lock` (`left`).
fn had_rest(lock: &LockInfo, left: &HashMap<OutPoint, u64>) -> bool {
    let whole = lock.amount.saturating_mul(CREDITS_PER_DUFF);
    (left.get(&lock.outpoint)).is_some_and(|left| (1..whole).contains(left))
}

/// Those of `locks` whose payment made no note of what it was to deliver:
/// Platform proved a rest of the lock (`left`), and proves it used up now,
/// within [`RESTS_WAIT`] for all of them together. In Platform at 5ababe452b,
/// rs-drive's `action_convert_to_operations/shielded/
/// shield_from_asset_lock_transition.rs`, versions 0 (`:43`) and 1 (`:109`), a
/// shield that executes leaves no rest and adds its note in the same batch. So
/// none had executed when a rest was proved, and one of that rest delivers
/// less, at that version's fees. `None` where it gave no proved answer about
/// one of them.
async fn made_no_note(
    lib: &impl ShieldedLib,
    locks: &[&LockInfo],
    left: &HashMap<OutPoint, u64>,
) -> Option<HashSet<OutPoint>> {
    let until = tokio::time::Instant::now() + RESTS_WAIT;
    let reads = (locks.iter().filter(|lock| had_rest(lock, left))).map(|lock| async {
        let read = tokio::time::timeout_at(until, lib.spent(lock.outpoint)).await;
        (lock.outpoint, read.unwrap_or(SpentRead::Unread))
    });
    let reads = futures_util::future::join_all(reads).await;
    if reads.iter().any(|(_, read)| *read == SpentRead::Unread) {
        return None;
    }
    let made_none = (reads.into_iter()).filter(|(_, read)| *read == SpentRead::Consumed);
    Some(made_none.map(|(at, _)| at).collect())
}

/// This install's payments of one amount to one recipient whose note is not
/// known, but for those that made none ([`made_no_note`]); all of them where
/// the notes from before the one looked at were not kept, as their number then
/// has to match.
#[derive(Default)]
pub(super) struct Alike {
    pub(super) open: usize,
    /// The settled ones that made none of the notes from before the one
    /// looked at, as they were signed after it; every settled one where those
    /// notes were not kept.
    pub(super) later: usize,
    /// For each other settled one, the notes to the recipient known to be
    /// from before it: none where they were not kept ([`kept_before`]).
    pub(super) settled: Vec<HashSet<[u8; 32]>>,
}

impl Alike {
    /// How many settled ones must have made a note that is not among `old`,
    /// those from before another payment: the ones signed after it, and those
    /// that no note there can be matched to, one each. A note known to be from
    /// before a settled one is not its own.
    fn newer(&self, mut old: Vec<[u8; 32]>) -> usize {
        let mut settled: Vec<_> = self.settled.iter().collect();
        // The more notes came before one, the fewer can be its own: it
        // chooses first.
        settled.sort_by_key(|before| std::cmp::Reverse(before.len()));
        settled.retain(|before| {
            let own = old.iter().position(|cmx| !before.contains(cmx));
            if let Some(at) = own {
                old.swap_remove(at);
            }
            own.is_none()
        });
        self.later + settled.len()
    }
}

/// The nullifier of the action that made a note, from its stored bytes: the
/// recipient (43), the value (8), this (32) and the seed (32).
fn made_by(note: &ShieldedNote) -> Option<[u8; 32]> {
    match note.note_data.len() {
        115 => note.note_data[51..83].try_into().ok(),
        _ => None,
    }
}

/// What the wallet's scan of the pool found.
pub(super) struct Notes {
    pub(super) rows: Vec<ShieldedActivityEntry>,
    /// The notes of the spends from the Shielded balance this install made.
    pub(super) spent: HashSet<[u8; 32]>,
    /// The rows of payments already settled, by their id.
    pub(super) linked: HashSet<[u8; 32]>,
    pub(super) own: Vec<ShieldedNote>,
    /// The notes this phrase sent, which its viewing key recovers.
    pub(super) sent: Vec<ShieldedOutgoingNote>,
    /// Those to the recipient that were there before the payment, if kept.
    pub(super) before: Option<HashSet<[u8; 32]>>,
}

impl Notes {
    /// The row of the note that paid `to` from a used lock of `lock` credits,
    /// `alike` being this install's payments to `to` of that amount.
    ///
    /// `None` unless every open one has a note to `to` of what a payment
    /// delivers, the lock less the pool's `fee`, that no other payment
    /// accounts for: a settled one, which may have made its own since
    /// ([`Alike::newer`]), or one this install made from the Shielded
    /// balance. Notes from before the payment do not count; where they are
    /// not known, there must be no note more than payments, as one may be
    /// older. And none while the wallet itself holds a note this lock
    /// could have made, with up to twice today's fee taken: a device of this
    /// phrase may have finished the lock to itself.
    ///
    /// A row of the scan's says nothing of one note: it holds whatever one
    /// batch found, a returned note beside another spend's change. So a note
    /// to `to` in a row with a spend may be that spend's: it counts only where
    /// it is known to be newer than the payment.
    pub(super) fn paying(
        mut self,
        to: &[u8; 43],
        lock: u64,
        fee: u64,
        alike: Alike,
    ) -> Option<ShieldedActivityEntry> {
        let recorded = |row: &ShieldedActivityEntry| row.created_at_ms != 0;
        let from_a_lock = |row: &ShieldedActivityEntry| row.kind == Kind::ShieldFromAssetLock;
        let notes_of = |keep: &dyn Fn(&ShieldedActivityEntry) -> bool| -> HashSet<[u8; 32]> {
            (self.rows.iter().filter(|row| keep(row)))
                .flat_map(|row| row.note_cmxs.iter().copied())
                .collect()
        };
        let mut accounted = notes_of(&|row| {
            self.linked.contains(&row.id)
                || (recorded(row) && !from_a_lock(row))
                || (self.before.is_none() && !row.spent_nullifiers.is_empty())
        });
        let mut explained = notes_of(&recorded);
        accounted.extend(&self.spent);
        explained.extend(&self.spent);
        let nullifiers: HashSet<[u8; 32]> = self.own.iter().map(|note| note.nullifier).collect();
        let change = |note: &ShieldedNote| {
            made_by(note).is_some_and(|by| by != note.nullifier && nullifiers.contains(&by))
        };
        let came_back = (self.own.iter()).any(|note| {
            !explained.contains(&note.cmx)
                && !change(note)
                && note.value < lock
                && note.value >= lock.saturating_sub(fee.saturating_mul(2))
        });
        if came_back {
            return None;
        }
        let amount = lock.checked_sub(fee)?;
        self.sent.retain(|note| {
            note.recipient == to[..]
                && note.value == amount
                && !accounted.contains(&note.cmx)
                // Its row may be unreadable; its id is the note's.
                && !self.linked.contains(&compute_activity_id(&[note.cmx]))
        });
        self.sent.sort_by_key(|note| (note.block_height, note.cmx));
        self.sent.dedup_by_key(|note| note.cmx);
        let enough = match &self.before {
            Some(before) => {
                let (old, new): (Vec<_>, Vec<_>) =
                    (self.sent.into_iter()).partition(|note| before.contains(&note.cmx));
                self.sent = new;
                let old = old.iter().map(|note| note.cmx).collect();
                self.sent.len() >= alike.open + alike.newer(old)
            }
            None => self.sent.len() == alike.open + alike.newer(Vec::new()),
        };
        if alike.open == 0 || !enough {
            return None;
        }
        let note = self.sent.into_iter().next()?;
        let known = (self.rows.into_iter()).find(|row| row.note_cmxs == [note.cmx]);
        let row = known.unwrap_or_else(|| ShieldedActivityEntry {
            id: compute_activity_id(&[note.cmx]),
            kind: Kind::Sent,
            direction: Direction::Out,
            amount,
            fee: None,
            counterparty: None,
            memo: note.memo.iter().any(|b| *b != 0).then_some(note.memo),
            block_height: None,
            status: Status::Confirmed,
            created_at_ms: 0,
            min_note_position: None,
            note_cmxs: vec![note.cmx],
            spent_nullifiers: Vec::new(),
        });
        Some(ShieldedActivityEntry {
            kind: Kind::Sent,
            direction: Direction::Out,
            amount,
            counterparty: Some(to.to_vec()),
            ..row
        })
    }
}

/// This install's open shield locks an apply could have used.
async fn open(lib: &impl ShieldedLib) -> Vec<OutPoint> {
    match pool::open_shields(lib).await {
        Ok(open) => (open.into_iter())
            .filter(|o| o.lock.status.has_proof())
            .map(|o| o.lock.outpoint)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Checks the first of this install's open shield locks no recent check
/// answered; `false` when none is due. A payment already known used is not
/// read or scanned for again: the wallet's own passes find what comes.
pub(super) async fn check_next(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    checks: &KindChecks,
) -> bool {
    if pool::gate(lib).await.is_err() || !lib.bind().await.is_ok_and(|a| a.is_bound()) {
        return false;
    }
    let Some(at) = checks.first_due(&open(lib).await) else {
        return false;
    };
    let known = is_used(session, wallet, at.txid).await;
    let read = match known {
        true => SpentRead::Consumed,
        false => lib.spent(at).await,
    };
    let to_someone = !matches!(payee(session, wallet, lib, at).await, Ok(None));
    let scan = match read == SpentRead::Consumed && !known && to_someone {
        true if lib.sync_yielding().await != PassOutcome::Ran => Scan::Later,
        _ => Scan::Done,
    };
    let lock = pool::wallet_lock(session, wallet);
    let _held = lock.lock().await;
    // A finish may have settled it meanwhile.
    let due = open(lib).await;
    if due.contains(&at) {
        let settled = match read {
            SpentRead::Consumed => settle(session, wallet, lib, at, scan).await == Settled::Yes,
            // Read again to be kept: under the lock, as its recover runs.
            SpentRead::Remaining { .. } => check(session, wallet, lib, at, Scan::Later).await.1,
            SpentRead::Unspent | SpentRead::Unread => false,
        };
        tracing::info!(%at, ?read, settled, "an open shield was checked");
        // It left the moves on their way: the balance is to show it now.
        if settled && !to_someone {
            lib.refresh_later();
        }
        if scan == Scan::Later {
            checks.note_put_off(at);
        } else if checks.note(at, read) {
            checks.hold_due(&due);
        }
    }
    true
}

/// Starts the background check of the wallet's open shields, unless one runs
/// or waits. It takes no lease and signs nothing. While one stays open it
/// looks again after [`super::unfinished_auto::RECHECK_AFTER`], and sooner
/// where its scan could not run ([`super::unfinished_auto::PUT_OFF`]).
pub(super) fn start(session: &Arc<NetworkSession>, wallet: WalletId) {
    let own = &session.platform.own_shield_checks;
    let checks = own.checks.of(wallet, LockKindId::Shielded);
    let Some(running) = checks.begin() else {
        return;
    };
    let weak = Arc::downgrade(session);
    session.rt.spawn(async move {
        let _running = running;
        let mut looked = false;
        let more = loop {
            let Some(session) = weak.upgrade() else {
                return;
            };
            let step = Arc::clone(&checks);
            let looks = pool::on_pool(&session, wallet, move |s, lib| async move {
                Ok(check_next(&s, wallet, &lib, &step).await)
            })
            .await;
            match looks {
                Ok(true) => looked = true,
                Ok(false) => break checks.remembers(),
                // The wallet or the session left.
                Err(e) => {
                    tracing::debug!(%wallet, code = e.code(), "the check of open shields ended");
                    break false;
                }
            }
            drop(session);
            tokio::time::sleep(PACE).await;
        };
        let Some(session) = weak.upgrade() else {
            return;
        };
        if looked {
            (session.hub.pump).mark_platform(wallet, [PlatformChange::Shielded]);
        }
        let delay = checks.next_wakeup();
        let at = Instant::now() + delay;
        if more && session.platform.own_shield_checks.wakes_at(wallet, at) {
            let weak = Arc::downgrade(&session);
            session.rt.spawn(async move {
                tokio::time::sleep(delay).await;
                if let Some(session) = weak.upgrade()
                    && session.platform.own_shield_checks.woke(wallet, at)
                {
                    start(&session, wallet);
                }
            });
        }
    });
}

/// The wallets' checks of their open shields in this session.
#[derive(Default)]
pub(crate) struct OwnChecks {
    checks: super::unfinished_auto::AutoChecks,
    /// When each wallet's next look is due.
    wakes: Mutex<HashMap<WalletId, Instant>>,
}

impl OwnChecks {
    /// The next look is due `at`; `false` where one no later is waited for.
    pub(super) fn wakes_at(&self, wallet: WalletId, at: Instant) -> bool {
        let mut wakes = super::runtime::guard(&self.wakes);
        let sooner = wakes.get(&wallet).is_none_or(|due| at < *due);
        if sooner {
            wakes.insert(wallet, at);
        }
        sooner
    }

    /// The wait until `at` is over; `false` where a sooner one took its place.
    pub(super) fn woke(&self, wallet: WalletId, at: Instant) -> bool {
        let mut wakes = super::runtime::guard(&self.wakes);
        let current = wakes.get(&wallet) == Some(&at);
        if current {
            wakes.remove(&wallet);
        }
        current
    }
}
