//! A payment to someone's Shielded address while an earlier one to them from
//! the Dash wallet has no result: the new one could pay them twice.
//!
//! [`admit`] decides under the wallet's shielded lock, before the approval of
//! the new payment is used, from either balance. The same person is the same
//! address, or the same username's identity. Only a payment of this install
//! that is not settled asks for more than one read of `app.sqlite`:
//!
//! - **It may still go through** (Platform proves its lock unused): a payment
//!   to an address goes once the user was warned of it; one to a username
//!   waits, where the user can finish the earlier one ([`State::Finish`]).
//! - **Its lock is used and nothing shows that it arrived**
//!   (`shield_used.rs`): the user says whether it did ([`answer`]). Either
//!   answer frees the person for good and settles nothing: the payment goes
//!   on needing a note of its own, and settles once it is found.
//! - **No proved answer** within [`LOOK`]: refused, nothing kept.
//!
//! One never sent asks Platform for nothing and warns nobody of an address. An
//! earlier version did not keep which those are, so each of its payments counts
//! as sent ([`marked_key`]).
//!
//! An answer is one more entry of the payment's list ([`said_key`]), never a
//! change of an earlier one, and is taken only after a look of its own that
//! proves the lock used. Nothing is asked about an answered payment itself;
//! Platform may still be asked about others like it that were partly used
//! (`shield_used.rs`). If it shows as arrived after "It didn't arrive", whoever
//! found that, the next payment to the person is refused and says so, until the
//! answer is corrected ([`answer`], once the user saw that), so that nobody is
//! paid twice on a wrong word.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use dashcore::{OutPoint, Txid};
use dpp::address_funds::OrchardAddress;
use dpp::balances::credits::CREDITS_PER_DUFF;
use platform_wallet::wallet::shielded::{
    ShieldedActivityKind as Kind, ShieldedActivityStatus as Status, ShieldedDirection as Direction,
};
use tokio::time::Instant;

use super::errors::{PlatformError, ShieldedError};
use super::payments::Counterparty;
use super::registration_flow::{LockInfo, LockStatus, wallet_synced};
use super::shield_used::{self, Scan};
use super::shielded::{
    EarlierPayment, EarlierState as State, PaymentAnswer, PaymentArrival, ShieldPayee,
};
use super::shielded_pool::{self as pool, PassOutcome, ShieldedLib};
use super::unfinished_locks::{LockKindId, SpentRead, remaining_of};
use super::unfinished_shields::read_spent;
use crate::{NetworkSession, PlatformChange, WalletId};

/// How long a look may take in all: the wallet's own records, every payment's
/// read and the scan.
pub(super) const LOOK: Duration = match cfg!(test) {
    true => Duration::from_millis(600),
    false => Duration::from_secs(30),
};

fn scope(wallet: WalletId) -> String {
    format!("shield-dispatch:{wallet}")
}

/// The mark, in the wallet's shield dispatch scope, of what the user said of
/// the payment by lock `txid`: a JSON list of [`PaymentAnswer`], the last one
/// standing.
fn said_key(txid: Txid) -> String {
    format!("said:{txid}")
}

/// The mark, in that scope, of a payment handed to the library to send: its
/// result is not known while it stands.
fn sending_key(txid: Txid) -> String {
    format!("sending:{txid}")
}

/// The mark, in that scope, of a payment by its `step`, written with its
/// recipient: it is made by a version that keeps [`sending_key`], so without
/// that one nothing of it was sent. A payment of an earlier version has none,
/// and nothing says whether it was sent.
pub(super) fn marked_key(step: &str) -> String {
    format!("marked:{step}")
}

/// Marks the payment by lock `txid` as being sent, before anything of it can
/// be; whether an earlier try had left the mark.
pub(super) async fn note_sending(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<bool, PlatformError> {
    session
        .appdb_op(move |db| {
            let (scope, key) = (scope(wallet), sending_key(txid));
            if db.setting(&scope, &key)?.is_some() {
                return Ok(true);
            }
            db.set_setting_durable(&scope, &key, Some("1"))?;
            Ok(false)
        })
        .await
        .map_err(PlatformError::from)
}

/// Its result is known, or nothing of it was sent.
pub(super) async fn note_sent(session: &NetworkSession, wallet: WalletId, txid: Txid) {
    let cleared = session
        .appdb_op(move |db| db.set_setting_durable(&scope(wallet), &sending_key(txid), None))
        .await;
    if let Err(error) = cleared {
        tracing::warn!(%txid, %error, "a payment's mark could not be taken away");
    }
}

/// The answers `kept` under a [`said_key`]; none where that does not read.
fn read_said(kept: Option<&str>) -> Vec<PaymentAnswer> {
    kept.and_then(|kept| serde_json::from_str(kept).ok())
        .unwrap_or_default()
}

/// Whom a payment is to.
struct Person {
    address: OrchardAddress,
    identity: Option<String>,
}

impl Person {
    fn is(&self, address: Option<&OrchardAddress>, payee: Option<&Counterparty>) -> bool {
        address == Some(&self.address)
            || (self.identity.as_deref()).is_some_and(|id| payee.is_some_and(|p| p.identity == id))
    }
}

/// A payment to the person that is not settled, or whose arrival the user is
/// still to be told of.
struct Earlier {
    at: OutPoint,
    /// The library's row of its lock, if it has one.
    lock: Option<LockInfo>,
    /// Its transition may have reached Platform.
    sent: bool,
    /// Platform proved its lock partly used: it was refused after a penalty,
    /// and what is left delivers less (`shield_used.rs`).
    refused: bool,
    /// Platform proved its lock used, and a scan since showed no arrival.
    used: bool,
    /// It arrived.
    done: bool,
    said: Vec<PaymentAnswer>,
    /// Another payment to the person was made after it.
    paid_since: bool,
}

/// What a look found of an [`Earlier`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Arrived,
    /// Used, with no sign that it arrived.
    Used,
    Unused,
    /// [`Earlier::refused`].
    Refused,
    Unchecked,
}

/// The payments to `person` a new one has to do with ([`Earlier`]), oldest
/// first. `accepted`: those the user was warned of, listed also once they
/// arrived.
async fn earlier(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    person: &Person,
    accepted: &[Txid],
) -> Result<Vec<Earlier>, ShieldedError> {
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    let payments = session.leases.shield_payments(wallet);
    if payments.is_empty() {
        return Ok(Vec::new());
    }
    // The wallet's shield dispatch marks, read at once.
    let marks: HashMap<String, String> = session
        .appdb_op(move |db| db.settings_with_prefix(&scope(wallet), ""))
        .await
        .map_err(PlatformError::from)?
        .into_iter()
        .collect();
    let network = session.vault.network();
    let to_person: Vec<_> = (payments.into_iter())
        .filter(|p| {
            // A payment whose recipient's record is gone names nobody.
            let address = (marks.get(&p.step))
                .and_then(|value| value.split_once(':'))
                .and_then(|(_, address)| pool::shielded_address(network, address).ok());
            let payee = marks.get(&pool::payee_key(&p.step));
            let payee = payee.and_then(|value| pool::read_payee(value));
            person.is(address.as_ref(), payee.as_ref())
        })
        .collect();
    if to_person.is_empty() {
        return Ok(Vec::new());
    }
    let settled = lib.settled_locks().await;
    let unknown = lib.unknown_locks().await;
    let rows = lib.shield_locks().await;
    let stuck: HashSet<String> = (session.leases.stuck_shield_steps(wallet))
        .map_err(|_| PlatformError::Unavailable)?
        .into_iter()
        .map(|(step, _)| step)
        .collect();
    let left = remaining_of(session, wallet, LockKindId::Shielded).await?;
    let done = |txid: &Txid| {
        settled.contains(txid)
            || marks.contains_key(&format!("activity:{txid}"))
            || marks.contains_key(&format!("own:{txid}"))
    };
    let newest = to_person.iter().map(|p| p.seq).max();
    let last_send = match to_person.iter().all(|p| done(&p.txid)) {
        true => None,
        false => last_send(session, wallet, lib, person).await?,
    };
    let mut found = Vec::new();
    for p in &to_person {
        let done = done(&p.txid);
        let said = read_said(marks.get(&said_key(p.txid)).map(String::as_str));
        let doubted = said.last().is_some_and(|said| !said.arrived) || accepted.contains(&p.txid);
        if done && !doubted {
            continue;
        }
        let lock = rows.iter().find(|l| l.outpoint.txid == p.txid).cloned();
        let used = marks.contains_key(&shield_used::used_key(p.txid));
        let sent = used
            || marks.contains_key(&sending_key(p.txid))
            || unknown.contains(&p.txid)
            || match &lock {
                Some(lock) => {
                    !marks.contains_key(&marked_key(&p.step))
                        || matches!(
                            lock.status,
                            LockStatus::Consumed | LockStatus::RecoveredFromChain
                        )
                }
                // Its funding never got to a payment, or its row is gone.
                None => !stuck.contains(&p.step),
            };
        let at = (lock.as_ref()).map_or(OutPoint::new(p.txid, 0), |l| l.outpoint);
        let whole = (lock.as_ref()).map_or(u64::MAX, |l| l.amount.saturating_mul(CREDITS_PER_DUFF));
        found.push(Earlier {
            at,
            refused: (left.get(&at)).is_some_and(|left| (1..whole).contains(left)),
            lock,
            sent,
            used,
            done,
            said,
            paid_since: newest > Some(p.seq) || last_send >= Some(p.at),
        });
    }
    Ok(found)
}

/// When this install last sent `person` something from the Shielded balance
/// (UNIX seconds). A payment known to have failed is none.
async fn last_send(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    person: &Person,
) -> Result<Option<u64>, PlatformError> {
    let paid = pool::kept_payees(session, wallet).await?;
    let (rows, _) = lib.known_history().await?;
    let sent = rows.iter().filter(|row| {
        let to = (row.counterparty.as_deref())
            .and_then(|raw| raw.try_into().ok())
            .and_then(|raw: [u8; 43]| OrchardAddress::from_raw_bytes(&raw).ok());
        row.kind == Kind::Sent
            && row.direction == Direction::Out
            && row.status != Status::Failed
            && row.created_at_ms != 0
            && person.is(to.as_ref(), paid.get(&hex::encode(row.id)))
    });
    Ok(sent.map(|row| row.created_at_ms / 1_000).max())
}

impl Earlier {
    fn answer(&self) -> Option<PaymentAnswer> {
        self.said.last().copied()
    }

    /// Whether the user can finish it: the wallet can still pay it, and
    /// nothing was paid to the person since.
    fn can_finish(&self, lib: &impl ShieldedLib) -> bool {
        let pays = |lock: &LockInfo| {
            lock.status != LockStatus::Consumed
                && lib
                    .shield_fee()
                    .is_ok_and(|fee| lock.amount.saturating_mul(CREDITS_PER_DUFF) > fee)
        };
        !self.paid_since && self.lock.as_ref().is_some_and(pays)
    }
}

/// Reads Platform's proved state of each of `open` not known used, all at
/// once, then scans once for those it finds used, all of it before `until`.
/// `held`: the wallet's shielded lock, which settling one that arrived needs.
async fn look(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    open: &[Earlier],
    fresh: bool,
    until: Instant,
) -> Vec<Found> {
    let reads = open.iter().map(|e| async {
        if e.done {
            return SpentRead::Consumed;
        }
        if e.refused {
            return SpentRead::Remaining { credits: 1 };
        }
        if !e.sent {
            return SpentRead::Unspent;
        }
        if e.used && !fresh {
            return SpentRead::Consumed;
        }
        tokio::time::timeout_at(until, read_spent(session, wallet, lib, e.at))
            .await
            .unwrap_or(SpentRead::Unread)
    });
    let reads = futures_util::future::join_all(reads).await;
    let refused = |(e, read): (&Earlier, &SpentRead)| {
        !e.refused && matches!(read, SpentRead::Remaining { .. })
    };
    // Its rest is kept now: it is no open payment any more.
    if open.iter().zip(&reads).any(refused) {
        (session.hub.pump).mark_platform(wallet, [PlatformChange::Shielded]);
    }
    let asks = |e: &Earlier| !e.done && (fresh || !e.used);
    let new = (open.iter().zip(&reads)).any(|(e, read)| *read == SpentRead::Consumed && asks(e));
    let scanned = !new
        || lib
            .sync_within(until.saturating_duration_since(Instant::now()))
            .await
            == PassOutcome::Ran;
    let mut found = Vec::with_capacity(open.len());
    for (e, read) in open.iter().zip(reads) {
        found.push(match read {
            SpentRead::Unspent => Found::Unused,
            SpentRead::Remaining { .. } => Found::Refused,
            SpentRead::Unread => Found::Unchecked,
            SpentRead::Consumed if e.done => Found::Arrived,
            SpentRead::Consumed if !scanned && asks(e) => Found::Unchecked,
            SpentRead::Consumed => {
                let settled = shield_used::settle(session, wallet, lib, e.at, Scan::Done);
                match (tokio::time::timeout_at(until, settled).await).unwrap_or(None) {
                    Some(true) => Found::Arrived,
                    Some(false) => Found::Used,
                    // With no record of its amount no note can be told its.
                    None if e.lock.is_none() => Found::Used,
                    None => Found::Unchecked,
                }
            }
        });
    }
    found
}

/// What a payment that may still go through asks of a new one, `by_name` a
/// username's.
fn hold(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    e: &Earlier,
    by_name: bool,
) -> State {
    if !by_name {
        State::Warn
    } else if e.can_finish(lib) {
        State::Finish
    } else if e.lock.is_none() && !wallet_synced(session, wallet) {
        State::Syncing
    } else {
        State::Warn
    }
}

/// What stands between the user and a payment to `to` by [`admit`]'s rule,
/// oldest first; settles what the look finds arrived.
pub(super) async fn standing(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    to: &str,
    payee: Option<&ShieldPayee>,
) -> Result<Vec<EarlierPayment>, ShieldedError> {
    let person = person(lib, to, payee)?;
    let held = pool::wallet_lock(session, wallet);
    let _held = held.lock().await;
    let found = looked(session, wallet, lib, &person, &[]).await?;
    if found.iter().any(|(_, found)| *found == Found::Arrived) {
        (session.hub.pump).mark_platform(wallet, [PlatformChange::Shielded]);
    }
    Ok((found.iter())
        .filter_map(|(e, found)| {
            let state = match found {
                Found::Arrived | Found::Refused => return None,
                Found::Used if e.answer().is_some() => return None,
                Found::Used => State::Unconfirmed,
                Found::Unchecked => State::Unchecked,
                Found::Unused => hold(session, wallet, lib, e, person.identity.is_some()),
            };
            Some(EarlierPayment {
                txid: e.at.txid.to_string(),
                duffs: e.lock.as_ref().map(|l| l.amount),
                state,
            })
        })
        .collect())
}

/// The unsettled payments to `person` that concern a new one, and what a look
/// finds of each: one never sent holds only a username, as only the user's
/// Finish sends it.
async fn looked(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    person: &Person,
    accepted: &[Txid],
) -> Result<Vec<(Earlier, Found)>, ShieldedError> {
    let until = Instant::now() + LOOK;
    let mut open = in_time(until, session, wallet, {
        earlier(session, wallet, lib, person, accepted)
    })
    .await?;
    open.retain(|e| e.sent || person.identity.is_some());
    let found = look(session, wallet, lib, &open, false, until).await;
    Ok(open.into_iter().zip(found).collect())
}

/// `read` of the wallet's own records, which a scan may hold, no longer than
/// `until`.
async fn in_time<T>(
    until: Instant,
    session: &NetworkSession,
    wallet: WalletId,
    read: impl Future<Output = Result<T, ShieldedError>>,
) -> Result<T, ShieldedError> {
    tokio::time::timeout_at(until, read)
        .await
        .unwrap_or_else(|_| {
            let last = session.leases.shield_payments(wallet).pop();
            Err(ShieldedError::EarlierUnchecked {
                txid: last.map_or_else(String::new, |p| p.txid.to_string()),
            })
        })
}

fn person(
    lib: &impl ShieldedLib,
    to: &str,
    payee: Option<&ShieldPayee>,
) -> Result<Person, ShieldedError> {
    Ok(Person {
        address: pool::shielded_address(lib.network(), to)?,
        identity: payee.map(|p| p.identity.clone()),
    })
}

/// Admits a payment to `to` before its approval is used, under the wallet's
/// shielded lock: `accepted` are the earlier payments the user was warned may
/// still go through. `core`: the Dash wallet pays, which waits for an open
/// payment from the Shielded balance once an earlier one was answered for.
pub(super) async fn admit(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    to: &str,
    payee: Option<&ShieldPayee>,
    accepted: &[Txid],
    core: bool,
) -> Result<(), ShieldedError> {
    let person = person(lib, to, payee)?;
    let open = looked(session, wallet, lib, &person, accepted).await?;
    let refused = (open.iter()).filter_map(|(e, found)| {
        let txid = e.at.txid.to_string();
        let answer = e.answer();
        match found {
            // The user was told that it hadn't, or might not.
            Found::Arrived => {
                let doubted = answer.is_some_and(|a| !a.arrived) || accepted.contains(&e.at.txid);
                doubted.then_some((0, ShieldedError::EarlierArrived { txid }))
            }
            Found::Unchecked => Some((1, ShieldedError::EarlierUnchecked { txid })),
            Found::Used => {
                (answer.is_none()).then_some((2, ShieldedError::EarlierUnconfirmed { txid }))
            }
            Found::Unused => {
                let warned = accepted.contains(&e.at.txid)
                    && hold(session, wallet, lib, e, person.identity.is_some()) == State::Warn;
                (!warned).then_some((3, ShieldedError::EarlierOpen { txid }))
            }
            Found::Refused => None,
        }
    });
    if let Some((_, refusal)) = refused.min_by_key(|(order, _)| *order) {
        return Err(refusal);
    }
    if core
        && (open.iter()).any(|(e, found)| *found == Found::Used && e.answer().is_some())
        && pool::spend_pending(session, wallet, lib).await?
    {
        return Err(ShieldedError::SpendPending);
    }
    Ok(())
}

/// Keeps what the user says of the payment by lock `txid`: after a look of
/// its own that proves the lock used and finds no sign of its arrival. Where
/// it arrived, that is kept over an earlier "It didn't arrive", whatever is
/// said now.
pub(super) async fn answer(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    txid: &str,
    arrived: bool,
) -> Result<PaymentArrival, ShieldedError> {
    let txid: Txid = txid
        .parse()
        .map_err(|_| pool::invalid("txid is not a hex txid"))?;
    let held = pool::wallet_lock(session, wallet);
    let _held = held.lock().await;
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    if lib.settled_locks().await.contains(&txid) {
        return shown(session, wallet, txid).await;
    }
    let address = pool::payment_recipient(session, wallet, txid)
        .await?
        .ok_or_else(|| pool::invalid("no payment of the wallet has that txid"))?;
    let person = Person {
        address,
        identity: None,
    };
    let until = Instant::now() + LOOK;
    let open: Vec<_> = in_time(until, session, wallet, {
        earlier(session, wallet, lib, &person, &[])
    })
    .await?
    .into_iter()
    .filter(|e| e.at.txid == txid)
    .collect();
    match look(session, wallet, lib, &open, true, until).await.first() {
        // Without one: its note was linked, and only the settling is missing.
        Some(Found::Arrived) | None => return shown(session, wallet, txid).await,
        Some(Found::Used) => {}
        Some(Found::Unused | Found::Refused) => {
            return Err(ShieldedError::EarlierOpen {
                txid: txid.to_string(),
            });
        }
        Some(Found::Unchecked) => {
            return Err(ShieldedError::EarlierUnchecked {
                txid: txid.to_string(),
            });
        }
    }
    keep(session, wallet, txid, arrived).await?;
    tracing::info!(%txid, arrived, "the user said whether a payment arrived");
    Ok(PaymentArrival::Said)
}

/// The payment by lock `txid` arrived: an answer that it didn't is corrected.
async fn shown(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<PaymentArrival, ShieldedError> {
    if (said_of(session, wallet, txid).await).is_some_and(|said| !said.arrived) {
        keep(session, wallet, txid, true).await?;
    }
    Ok(PaymentArrival::Shown)
}

/// Adds an answer to those kept of the payment by lock `txid`.
async fn keep(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    arrived: bool,
) -> Result<(), PlatformError> {
    let at = session.leases.release_time();
    session
        .appdb_op(move |db| {
            let (scope, key) = (scope(wallet), said_key(txid));
            let mut said = read_said(db.setting(&scope, &key)?.as_deref());
            said.push(PaymentAnswer { arrived, at });
            let said = serde_json::to_string(&said).unwrap_or_default();
            // `used` with it: an answer stands only of a payment proved used.
            db.set_scoped_settings_durable(&[
                (&scope, &key, Some(&said)),
                (&scope, &shield_used::used_key(txid), Some("1")),
            ])
        })
        .await
        .map_err(PlatformError::from)
}

/// The last answer of the payment by lock `txid`, for its status.
pub(super) async fn said_of(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Option<PaymentAnswer> {
    let kept = session
        .appdb_op(move |db| db.setting(&scope(wallet), &said_key(txid)))
        .await;
    match kept {
        Ok(kept) => read_said(kept.as_deref()).pop(),
        Err(error) => {
            tracing::warn!(%txid, %error, "what was said of a payment could not be read");
            None
        }
    }
}
