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
//! user saw that ([`answer`]: "It arrived"), so that nobody is paid twice on a
//! wrong word. For that, the doubt is noted ([`tell_key`]) once the app says
//! that one may still go through or isn't confirmed, and before the look their
//! word brings.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dashcore::{OutPoint, Txid};
use dpp::address_funds::OrchardAddress;
use dpp::balances::credits::CREDITS_PER_DUFF;
use dw_appdb::dispatch::{ArtifactKind, ArtifactStatus};
use platform_wallet::wallet::shielded::{
    ShieldedActivityKind as Kind, ShieldedActivityStatus as Status, ShieldedDirection as Direction,
};
use tokio::time::Instant;

use super::errors::{PlatformError, ShieldedError};
use super::lease::ShieldPaymentLock;
use super::payments::Counterparty;
use super::registration_flow::{LockInfo, LockStatus, wallet_synced};
use super::shield_used::{self, Scan, Settled};
use super::shielded::{
    EarlierPayment, EarlierState as State, LaterPayment, PaidSince, PaymentAnswer, PaymentArrival,
    ShieldPayee,
};
use super::shielded_pool::{self as pool, PassOutcome, ShieldedLib};
use super::unfinished_locks::{LockKindId, SpentRead, remaining_of};
use super::unfinished_shields::read_spent;
use crate::{NetworkSession, PlatformChange, WalletId};

/// How long a look may take in all: the wallet's own records, every payment's
/// read and the scan.
pub(super) const LOOK: Duration = match cfg!(test) {
    true => Duration::from_millis(1_000),
    false => Duration::from_secs(30),
};

/// How long a status waits for what was paid after a payment.
pub(super) const GLANCE: Duration = match cfg!(test) {
    true => Duration::from_millis(400),
    false => Duration::from_secs(2),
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

/// The mark, in that scope, of the payment by lock `txid` that the app said may
/// still go through or isn't confirmed, or that the user said is missing, from
/// before that word is looked into: if it arrived, they are to be told
/// ([`TELL`]), whatever becomes of the question and the look. It answers
/// nothing. It ends with an answer that is kept, and once they saw that it
/// arrived. Past "Send anyway" it reads [`TOLD`]: only "Not confirmed" and a
/// Finish that failed or has no result ask for it again.
fn tell_key(txid: Txid) -> String {
    format!("tell:{txid}")
}

const TELL: &str = "1";
const TOLD: &str = "0";
/// They saw that it arrived: nothing asks for it again.
const SEEN: &str = "2";

/// What the app says of a payment that it lists as an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Doubt {
    /// It may still go through, or could not be looked up.
    Open,
    /// "Not confirmed": its Dash was used and nothing shows its arrival. Or it
    /// was sent just now, with no result.
    Unconfirmed,
}

/// A change of the mark of [`tell_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// It is noted, unless what stands says otherwise ([`Change::after`]).
    Doubt(Doubt),
    /// It reads this from now on.
    Set(Option<&'static str>),
}

impl Change {
    /// What the mark reads after this, where it read `tell` and `said` is what
    /// the user said of the payment.
    fn after(self, tell: Option<&str>, said: Option<&str>) -> Option<String> {
        let noted = match (self, tell) {
            (Change::Set(Some(_)), Some(SEEN)) => true,
            (Change::Set(tell), _) => return tell.map(str::to_owned),
            (Change::Doubt(_), None) => false,
            (Change::Doubt(doubt), Some(TOLD)) => doubt == Doubt::Open,
            (Change::Doubt(_), Some(_)) => true,
        };
        match noted || !read_said(said).is_empty() {
            true => tell.map(str::to_owned),
            false => Some(TELL.to_owned()),
        }
    }

    /// This one and `next` as one.
    fn then(self, next: Change) -> Change {
        match (self, next) {
            (Change::Doubt(first), Change::Doubt(next)) => Change::Doubt(first.max(next)),
            (Change::Set(Some(TOLD)), Change::Doubt(Doubt::Unconfirmed))
            | (Change::Set(None), Change::Doubt(_)) => Change::Set(Some(TELL)),
            (Change::Set(tell), Change::Doubt(_)) => Change::Set(tell),
            (Change::Set(Some(SEEN)), Change::Set(Some(_))) => self,
            (_, set) => set,
        }
    }
}

/// The changes of one wallet's marks that could not be stored, by the lock.
/// Until they are, they stand as if they were.
type Unstored = HashMap<Txid, Change>;

/// [`Unstored`], of each wallet in each network's directory: a lock, a closed
/// wallet and another network leave it, the end of the app doesn't. Held for
/// each write of a mark and the reads before it, one after the other.
static UNSTORED: LazyLock<Mutex<HashMap<(PathBuf, WalletId), Unstored>>> =
    LazyLock::new(Mutex::default);

fn unstored() -> MutexGuard<'static, HashMap<(PathBuf, WalletId), Unstored>> {
    UNSTORED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The wallet was removed.
pub(crate) fn forget_wallet(session: &NetworkSession, wallet: WalletId) {
    unstored().remove(&(session.data_dir().to_owned(), wallet));
}

/// Whether something of the wallet's is still to be stored.
#[cfg(test)]
pub(super) fn stands(session: &NetworkSession, wallet: WalletId) -> bool {
    unstored().contains_key(&(session.data_dir().to_owned(), wallet))
}

/// Changes marks of [`tell_key`], and stores with them what could not be
/// stored before: all of it or none. What can't be stored stands all the same
/// ([`UNSTORED`]).
async fn change(
    session: &NetworkSession,
    wallet: WalletId,
    changes: Vec<(Txid, Change)>,
) -> Result<(), PlatformError> {
    let of = (session.data_dir().to_owned(), wallet);
    if changes.is_empty() && !unstored().contains_key(&of) {
        return Ok(());
    }
    let (key, next) = (of.clone(), changes.clone());
    let began = Arc::new(AtomicBool::new(false));
    let begins = Arc::clone(&began);
    let stored = session
        .appdb_op(move |db| {
            let mut all = unstored();
            begins.store(true, Ordering::SeqCst);
            let kept = stand(&mut all, &key, &next);
            let scope = scope(wallet);
            let mut marks = Vec::new();
            for (txid, change) in kept.iter() {
                let key = tell_key(*txid);
                let tell = db.setting(&scope, &key)?;
                let said = db.setting(&scope, &said_key(*txid))?;
                let after = change.after(tell.as_deref(), said.as_deref());
                if after != tell {
                    marks.push((key, after));
                }
            }
            let marks: Vec<_> = (marks.iter())
                .map(|(key, tell)| (&*scope, &**key, tell.as_deref()))
                .collect();
            if !marks.is_empty() {
                db.set_scoped_settings_durable(&marks)?;
            }
            all.remove(&key);
            Ok(())
        })
        .await;
    if !began.load(Ordering::SeqCst) {
        stand(&mut unstored(), &of, &changes);
    }
    stored.map_err(PlatformError::from)
}

/// `changes` stand for the wallet `of`, after what stood; all that does.
fn stand<'a>(
    all: &'a mut HashMap<(PathBuf, WalletId), Unstored>,
    of: &(PathBuf, WalletId),
    changes: &[(Txid, Change)],
) -> &'a Unstored {
    let kept = all.entry(of.clone()).or_default();
    for (txid, next) in changes {
        let change = kept.get(txid).map_or(*next, |first| first.then(*next));
        kept.insert(*txid, change);
    }
    kept
}

/// Sets the marks of [`tell_key`] of those of `txids` that are payments of
/// the wallet's, all of them or none.
async fn mark_to_tell(
    session: &NetworkSession,
    wallet: WalletId,
    txids: &[Txid],
    to: &'static str,
) -> Result<(), PlatformError> {
    let mut changes = Vec::new();
    for txid in txids {
        if (session.leases.shield_payment_step(wallet, *txid)?).is_some() {
            changes.push((*txid, Change::Set(Some(to))));
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    change(session, wallet, changes).await
}

/// The app says `doubt` of the payment by lock `txid`. That is noted once
/// ([`tell_key`]), and not over an answer. Where it can't be stored, the app
/// says it all the same, and it stands until it is ([`UNSTORED`]).
pub(super) async fn note_doubt(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    doubt: Doubt,
) {
    let noted = change(session, wallet, vec![(txid, Change::Doubt(doubt))]).await;
    if let Err(error) = noted {
        tracing::warn!(%txid, ?doubt, %error, "a doubt about a payment could not be stored yet");
    }
}

/// The payment by lock `txid` was refused, so there is no arrival to tell of.
pub(super) async fn forget(session: &NetworkSession, wallet: WalletId, txid: Txid) {
    if let Err(error) = change(session, wallet, vec![(txid, Change::Set(None))]).await {
        tracing::warn!(%txid, %error, "the mark of a refused payment could not be taken away yet");
    }
}

/// The user saw that the payment by lock `txid` arrived, or their Finish of it
/// end as sent once that is recorded.
pub(super) async fn seen(session: &NetworkSession, wallet: WalletId, txid: Txid) {
    if let Err(error) = mark_to_tell(session, wallet, &[txid], SEEN).await {
        tracing::warn!(%txid, %error, "that a payment was seen to arrive could not be stored yet");
    }
}

/// A payment went past the warning of the payments `accepted`, and that is
/// known: whoever chose that needs no word of their arrival.
pub(super) async fn went(session: &NetworkSession, wallet: WalletId, accepted: &[Txid]) {
    if let Err(error) = mark_to_tell(session, wallet, accepted, TOLD).await {
        tracing::warn!(%wallet, %error, "the marks of payments warned of could not be taken away yet");
    }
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

/// Whether a try of the payment by lock `txid` may have been sent, whose result
/// is not known ([`note_sending`]); true where that does not read.
pub(super) async fn was_sent(session: &NetworkSession, wallet: WalletId, txid: Txid) -> bool {
    let mark = session
        .appdb_op(move |db| db.setting(&scope(wallet), &sending_key(txid)))
        .await;
    !matches!(mark, Ok(None))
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
    let read = try_said(kept);
    if let Err(error) = &read {
        tracing::warn!(%error, "what the user said of a payment does not read");
    }
    read.unwrap_or_default()
}

fn try_said(kept: Option<&str>) -> Result<Vec<PaymentAnswer>, serde_json::Error> {
    Ok((kept.map(serde_json::from_str).transpose()?).unwrap_or_default())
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

    /// Whether a payment to some username, whose record of which is lost, may
    /// have been to them: an address alone is known by the address only.
    fn may_be_lost(&self, payee_lost: bool) -> bool {
        payee_lost && self.identity.is_some()
    }
}

/// A payment to the person that is not settled, or whose arrival the user is
/// still to be told of.
struct Earlier {
    at: OutPoint,
    /// It is to the address the new one is to, not to an older one of the
    /// username's.
    same_address: bool,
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
    /// The user may think that it didn't arrive ([`tell_key`], or their
    /// answer).
    doubted: bool,
    /// Another payment to the person was made after it, or may have been.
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
    until: Instant,
) -> Result<Vec<Earlier>, ShieldedError> {
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    let payments = session.leases.shield_payments(wallet);
    if payments.is_empty() {
        return Ok(Vec::new());
    }
    if let Err(error) = change(session, wallet, Vec::new()).await {
        tracing::warn!(%wallet, %error, "what was noted of payments could not be stored yet");
    }
    let marks = marks(session, wallet).await?;
    let to_person = to_person(session, &marks, &payments, person);
    if to_person.is_empty() {
        return Ok(Vec::new());
    }
    let settled = lib.recorded_settled().await?;
    let unknown = lib.unknown_locks().await;
    let rows = lib.shield_locks().await;
    let stuck: HashSet<String> = (session.leases.stuck_shield_steps(wallet))
        .map_err(|_| PlatformError::Unavailable)?
        .into_iter()
        .map(|(step, _)| step)
        .collect();
    let left = remaining_of(session, wallet, LockKindId::Shielded).await?;
    let refused = |p: &ShieldPaymentLock| refused(p, &rows, &left, &marks);
    let done = |txid: &Txid| arrived(txid, &settled, &marks);
    // One that lost its recipient may have been to them.
    let newest = (payments.iter())
        .filter(|p| !refused(p))
        .filter(|p| {
            let (address, payee) = recipient(session, &marks, p);
            person.is(address.as_ref(), payee.as_ref()) || (address.is_none() && payee.is_none())
        })
        .map(|p| p.seq)
        .max();
    let mut found = Vec::new();
    for (p, same_address) in &to_person {
        let done = done(&p.txid);
        let said = read_said(marks.get(&said_key(p.txid)).map(String::as_str));
        let tell = marks.get(&tell_key(p.txid)).map(String::as_str);
        let seen = tell == Some(SEEN);
        let doubted = match tell {
            Some(SEEN) => false,
            Some(TELL) => true,
            _ => said.last().is_some_and(|said| !said.arrived),
        };
        if refused(p) && marks.contains_key(&tell_key(p.txid)) {
            forget(session, wallet, p.txid).await;
        }
        // Its rest was recovered, if it was refused: it did not arrive. One to
        // the wallet itself asks nothing, and nothing proved that it did. One
        // that was seen is told no more, also if a page still names it.
        let own = marks.contains_key(&own_key(&p.txid));
        if done && (refused(p) || own || seen || !doubted && !accepted.contains(&p.txid)) {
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
        let there_before = marks.get(&shield_used::before_key(&p.step));
        let earlier = Earlier {
            at,
            same_address: *same_address,
            refused: refused(p),
            lock,
            sent,
            used,
            done,
            said,
            doubted,
            paid_since: newest > Some(p.seq),
        };
        found.push((earlier, *p, there_before.map_or("", String::as_str)));
    }
    // One never sent holds no address and a refused one nobody, whatever the
    // notes say.
    let asks = |e: &Earlier| !e.done && !e.refused && (e.sent || person.identity.is_some());
    if let Some((open, ..)) = found.iter().rfind(|(e, ..)| asks(e)) {
        let (txid, sent) = (open.at.txid, open.sent);
        let paid = async {
            // Without a scan since the app started, no note says anything.
            if !shield_used::scanned_yet(lib).await? {
                let left = until.saturating_duration_since(Instant::now());
                lib.sync_within(left.saturating_sub(GLANCE)).await;
                if !shield_used::scanned_yet(lib).await? {
                    return Ok(None);
                }
            }
            let history = history(session, wallet, lib).await?;
            let sends = sends(session, wallet, &history).await?;
            let shown = shown_sends(lib, &history, person).await?;
            Ok::<_, ShieldedError>(Some((sends, shown)))
        };
        // A scan can keep what these read to itself. They end before the look
        // does, so that what the page or a refusal says then is still noted.
        let paid = tokio::time::timeout_at(until - GLANCE / 2, paid).await;
        let (mut sends, shown) = match paid.unwrap_or(Ok(None)) {
            Ok(Some(paid)) => paid,
            unread => {
                if sent {
                    note_doubt(session, wallet, txid, Doubt::Open).await;
                }
                let txid = txid.to_string();
                return Err(unread
                    .err()
                    .unwrap_or(ShieldedError::EarlierUnchecked { txid }));
            }
        };
        sends.retain(|later| {
            later.is_to(person) || later.is_nameless() || person.may_be_lost(later.payee_lost)
        });
        for (e, p, there_before) in &mut found {
            e.paid_since |= (sends.iter()).any(|later| later.is_after(p.seq, p.at))
                || shown.since(p.at, there_before);
        }
    }
    Ok(found.into_iter().map(|(e, ..)| e).collect())
}

/// Whether the payment by lock `txid` is recorded as arrived.
fn arrived(txid: &Txid, settled: &HashSet<Txid>, marks: &HashMap<String, String>) -> bool {
    settled.contains(txid)
        || marks.contains_key(&format!("activity:{txid}"))
        || marks.contains_key(&own_key(txid))
}

/// The mark of a payment to one of the wallet's own Shielded addresses.
fn own_key(txid: &Txid) -> String {
    format!("own:{txid}")
}

/// Whether Platform proved the lock of `p` partly used (`left`, by lock): its
/// payment was refused after a penalty and delivered nothing, also once what
/// was left is recovered. `marks` keep that of a recover
/// (`unfinished_remainder.rs`) when the wallet is removed, `left` doesn't.
fn refused(
    p: &ShieldPaymentLock,
    rows: &[LockInfo],
    left: &HashMap<OutPoint, u64>,
    marks: &HashMap<String, String>,
) -> bool {
    if marks.contains_key(&format!("remainder:{}", p.txid)) {
        return true;
    }
    let lock = rows.iter().find(|l| l.outpoint.txid == p.txid);
    let at = lock.map_or(OutPoint::new(p.txid, 0), |l| l.outpoint);
    let whole = lock.map_or(u64::MAX, |l| l.amount.saturating_mul(CREDITS_PER_DUFF));
    left.get(&at).is_some_and(|left| (1..whole).contains(left))
}

/// [`refused`], for the payment by lock `txid`; not for one that is none.
async fn was_refused(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    txid: Txid,
) -> Result<bool, ShieldedError> {
    let payments = session.leases.shield_payments(wallet);
    let Some(payment) = payments.iter().find(|p| p.txid == txid) else {
        return Ok(false);
    };
    let left = remaining_of(session, wallet, LockKindId::Shielded).await?;
    let marks = marks(session, wallet).await?;
    Ok(refused(payment, &lib.shield_locks().await, &left, &marks))
}

/// What the wallet's history shows of sends to a person from the Shielded
/// balance, beside what the journal says of this install's own ([`sends`]). A
/// send known to have failed is none.
#[derive(Default)]
struct Shown {
    /// When the last one with a date was made (UNIX seconds).
    last: Option<u64>,
    /// The notes to the person of those that have no date: only a scan found
    /// them.
    undated: Vec<[u8; 32]>,
    /// There may be one of those whose notes are not known.
    unnoted: bool,
}

impl Shown {
    /// Whether one may be newer than a payment made `at` (UNIX seconds) whose
    /// kept notes from before it are `there_before`
    /// ([`shield_used::before_key`]).
    fn since(&self, at: u64, there_before: &str) -> bool {
        let known = |cmx: &[u8; 32]| there_before.split(',').any(|b| b == hex::encode(cmx));
        self.last.is_some_and(|last| may_follow(last, at))
            || self.unnoted
            || !self.undated.iter().all(known)
    }
}

async fn shown_sends(
    lib: &impl ShieldedLib,
    history: &History,
    person: &Person,
) -> Result<Shown, PlatformError> {
    let (rows, _) = &history.known;
    let mut noted = None;
    let mut shown = Shown::default();
    for row in rows {
        if row.kind != Kind::Sent || row.direction != Direction::Out || row.status == Status::Failed
        {
            continue;
        }
        let to = row.counterparty.as_deref().and_then(address);
        let id = hex::encode(row.id);
        let payee = history.payees.named.get(&id);
        let theirs = person.is(to.as_ref(), payee);
        let named = to.is_some() || payee.is_some();
        let at = (row.created_at_ms != 0).then_some(row.created_at_ms / 1_000);
        if named && at.is_some() {
            if theirs {
                shown.last = shown.last.max(at);
            }
            continue;
        }
        // A scan makes one row of all the sends it finds together, their
        // change with it, and names the first one's recipient. Only the notes
        // the phrase sent say whom it paid.
        let noted: &HashMap<_, _> = match &mut noted {
            Some(noted) => noted,
            none => none.insert(recipients(lib).await?),
        };
        let sent: Vec<_> = (row.note_cmxs.iter())
            .filter_map(|cmx| Some((*cmx, noted.get(cmx)?.as_ref())))
            .collect();
        let unnoted = sent.is_empty() && (theirs || !named);
        let paid_them = (sent.into_iter())
            .filter(|(_, to)| person.is(*to, payee))
            .map(|(cmx, _)| cmx);
        if at.is_none() {
            shown.unnoted |= unnoted;
            shown.undated.extend(paid_them);
        } else if unnoted || paid_them.count() > 0 {
            shown.last = shown.last.max(at);
        }
    }
    Ok(shown)
}

/// Whom each note this phrase sent went to.
async fn recipients(
    lib: &impl ShieldedLib,
) -> Result<HashMap<[u8; 32], Option<OrchardAddress>>, PlatformError> {
    let sent = lib.sent_notes().await?;
    Ok((sent.iter())
        .map(|note| (note.cmx, address(&note.recipient)))
        .collect())
}

fn address(raw: &[u8]) -> Option<OrchardAddress> {
    OrchardAddress::from_raw_bytes(raw.try_into().ok()?).ok()
}

/// What the wallet knows of its sends from the Shielded balance, read once.
struct History {
    /// Whom they paid by username, by activity id ([`pool::kept_payees`]).
    payees: pool::KeptPayees,
    known: pool::KnownHistory,
}

/// The wallet's [`History`]; an error unless every kept username reads.
async fn history(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
) -> Result<History, PlatformError> {
    let payees = pool::kept_payees(session, wallet).await?;
    if !payees.all_opened {
        return Err(PlatformError::Unavailable);
    }
    let known = lib.known_history().await?;
    Ok(History { payees, known })
}

/// The wallet's shield dispatch marks, read at once.
async fn marks(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<HashMap<String, String>, PlatformError> {
    let of = (session.data_dir().to_owned(), wallet);
    let marks = session
        .appdb_op(move |db| {
            let all = unstored();
            let marks = db.settings_with_prefix(&scope(wallet), "")?;
            let mut marks: HashMap<_, _> = marks.into_iter().collect();
            for (txid, change) in all.get(&of).into_iter().flatten() {
                let said = marks.get(&said_key(*txid)).map(String::as_str);
                let tell = marks.get(&tell_key(*txid)).map(String::as_str);
                match change.after(tell, said) {
                    Some(tell) => marks.insert(tell_key(*txid), tell),
                    None => marks.remove(&tell_key(*txid)),
                };
            }
            Ok(marks)
        })
        .await?;
    Ok(marks)
}

/// Whom the payment `p` of the Dash wallet paid, as far as its records still
/// say.
fn recipient(
    session: &NetworkSession,
    marks: &HashMap<String, String>,
    p: &ShieldPaymentLock,
) -> (Option<OrchardAddress>, Option<Counterparty>) {
    let address = (marks.get(&p.step))
        .and_then(|value| value.split_once(':'))
        .and_then(|(_, address)| pool::shielded_address(session.vault.network(), address).ok());
    let payee = marks.get(&pool::payee_key(&p.step));
    (address, payee.and_then(|value| pool::read_payee(value)))
}

/// Those of `payments` to `person`, and whether each is to that address.
fn to_person<'a>(
    session: &NetworkSession,
    marks: &HashMap<String, String>,
    payments: &'a [ShieldPaymentLock],
    person: &Person,
) -> Vec<(&'a ShieldPaymentLock, bool)> {
    (payments.iter())
        .filter_map(|p| {
            let (address, payee) = recipient(session, marks, p);
            let same_address = address.as_ref() == Some(&person.address);
            (person.is(address.as_ref(), payee.as_ref())).then_some((p, same_address))
        })
        .collect()
}

/// The margin, in seconds, with which a send that has no place in the journal
/// is compared by its time.
const MARGIN: u64 = 10;

/// Whether a send made at `other` counts as made after a payment made `at`
/// (UNIX seconds).
fn may_follow(other: u64, at: u64) -> bool {
    other.saturating_add(MARGIN) >= at
}

/// A payment of this install's to a Shielded address, from either balance and
/// whatever became of it, but for a send known to have failed.
struct Paid {
    /// The lock's txid, or the activity id of the send from the Shielded
    /// balance.
    id: String,
    /// The lock's place among the wallet's; `None` for a send.
    seq: Option<u64>,
    /// Whom it paid, as far as this install's records still say.
    address: Option<OrchardAddress>,
    payee: Option<Counterparty>,
    /// It paid a username, and the record of which is lost.
    payee_lost: bool,
    /// What its recipient gets; `None` where that is not known.
    duffs: Option<u64>,
    /// When it was made (UNIX seconds).
    at: u64,
    /// Platform proved that it delivered nothing ([`refused`]).
    refused: bool,
}

impl Paid {
    fn is_to(&self, person: &Person) -> bool {
        person.is(self.address.as_ref(), self.payee.as_ref())
    }

    /// A send whose recipient no record says, as a scan still may.
    fn is_nameless(&self) -> bool {
        self.seq.is_none() && self.address.is_none() && self.payee.is_none()
    }

    /// Whether it was made after the payment by the wallet's lock `seq`, `at`
    /// UNIX seconds; for a send, whether it may have been ([`may_follow`]).
    fn is_after(&self, seq: u64, at: u64) -> bool {
        match self.seq {
            Some(own) => own > seq,
            None => may_follow(self.at, at),
        }
    }
}

/// The wallet's `payments` from the Dash wallet, `rows` the library's of their
/// locks and `left` what Platform proved left of them.
fn locks(
    session: &NetworkSession,
    lib: &impl ShieldedLib,
    marks: &HashMap<String, String>,
    payments: &[ShieldPaymentLock],
    rows: &[LockInfo],
    left: &HashMap<OutPoint, u64>,
) -> Vec<Paid> {
    (payments.iter())
        .map(|p| {
            let (address, payee) = recipient(session, marks, p);
            let lock = rows.iter().find(|l| l.outpoint.txid == p.txid);
            Paid {
                id: p.txid.to_string(),
                seq: Some(p.seq),
                address,
                payee,
                payee_lost: false,
                duffs: lock.and_then(|l| shield_used::delivers(lib, l.amount)),
                at: p.at,
                refused: refused(p, rows, left, marks),
            }
        })
        .collect()
}

/// The wallet's sends from the Shielded balance: every one the journal let go
/// that can have paid a Shielded address. No other can be later than a payment
/// from the Dash wallet: the journal is older than those.
///
/// Whom each paid is what its own note says once a scan found it, else what
/// its recorded row does. A row a scan made says neither: it stands for every
/// send of a batch of blocks.
async fn sends(
    session: &NetworkSession,
    wallet: WalletId,
    history: &History,
) -> Result<Vec<Paid>, PlatformError> {
    let unread = |detail| PlatformError::Storage { detail };
    let artifacts = (session.leases.shielded_artifacts(wallet).await).map_err(unread)?;
    let marks = (session.leases.unrecorded_spends(wallet).await).map_err(unread)?;
    let (rows, spends) = &history.known;
    let duffs = |credits: u64| (credits != 0).then_some(credits / CREDITS_PER_DUFF);
    let send = |id: [u8; 32], at| {
        let name = hex::encode(id);
        let paid = Paid {
            seq: None,
            address: None,
            payee: history.payees.named.get(&name).cloned(),
            payee_lost: history.payees.lost.contains(&name),
            duffs: None,
            at,
            id: name,
            refused: false,
        };
        (id, paid)
    };
    let mut executed = super::shielded_kept::executed(&artifacts);
    executed.extend(spends.iter().map(|(id, _)| *id));
    let mut sent: BTreeMap<_, _> = (artifacts.iter())
        .filter(|a| {
            matches!(a.kind, None | Some(ArtifactKind::Transfer))
                && (a.status != ArtifactStatus::NotExecuted || executed.contains(&a.activity))
        })
        .map(|a| (a.activity, a.at))
        .chain(marks.iter().map(|m| (m.activity, m.at)))
        .map(|(id, at)| send(id, at))
        .collect();
    for row in rows.iter().filter(|row| row.created_at_ms != 0) {
        let Some(known) = sent.get_mut(&row.id) else {
            continue;
        };
        match row.kind {
            Kind::Sent if row.status != Status::Failed => {
                known.at = row.created_at_ms / 1_000;
                known.address = row.counterparty.as_deref().and_then(address);
                known.duffs = duffs(row.amount);
            }
            // The chain or the journal says that it went.
            Kind::Sent if executed.contains(&row.id) => {}
            // Its outputs do not say whom it paid.
            Kind::ShieldedSpend => {}
            // It failed, or paid nobody Dash.
            _ => {
                sent.remove(&row.id);
            }
        }
    }
    for (id, (_, note)) in spends {
        match (sent.get_mut(id), note) {
            (Some(known), Some(note)) => {
                known.address = address(&note.recipient);
                known.duffs = duffs(note.value);
            }
            // All its outputs are known, and none paid anyone.
            _ => {
                sent.remove(id);
            }
        }
    }
    Ok(sent.into_values().collect())
}

/// Everything this install paid to Shielded addresses ([`Paid`]), read once.
pub(super) struct Payments {
    paid: Vec<Paid>,
    /// A scan of this session has said what it could of them.
    scanned: bool,
}

/// What was paid to a payment's recipient after it.
pub(super) struct Since {
    pub(super) shown: PaidSince,
    /// All of it, for the approval to finish the first one: each payment, sure
    /// to be theirs or not, with its amount and time.
    pub(super) review: String,
}

/// The wallet's [`Payments`]; `None` where they can't be read within `limit`.
/// Read under the wallet's shielded lock they can't change until that is
/// released: every payment to a Shielded address holds it from before its
/// first record until it was handed over.
pub(super) async fn payments(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    limit: Duration,
) -> Option<Payments> {
    let read = async {
        let payments = session.leases.shield_payments(wallet);
        if payments.is_empty() {
            return Ok((Vec::new(), true));
        }
        let marks = marks(session, wallet).await?;
        let history = history(session, wallet, lib).await?;
        let mut paid = sends(session, wallet, &history).await?;
        // Only a proof says that one was refused: unread, all count.
        let left = remaining_of(session, wallet, LockKindId::Shielded).await;
        let left = left.unwrap_or_else(|error| {
            tracing::warn!(%wallet, %error, "what is left of partly used locks could not be read");
            HashMap::new()
        });
        let rows = lib.shield_locks().await;
        paid.extend(locks(session, lib, &marks, &payments, &rows, &left));
        paid.sort_by_key(|p| p.at);
        let scanned = !paid.iter().any(Paid::is_nameless) || lib.ledger().await?.is_some();
        Ok::<_, PlatformError>((paid, scanned))
    };
    match tokio::time::timeout(limit, read).await {
        Ok(Ok((paid, scanned))) => Some(Payments { paid, scanned }),
        Ok(Err(error)) => {
            tracing::warn!(%error, "the payments to Shielded addresses could not be read");
            None
        }
        Err(_) => None,
    }
}

impl Payments {
    /// What was paid to the recipient of the payment by lock `txid` after it
    /// ([`PaidSince`]): `Some(None)` for nothing, `None` where the payment's
    /// own record does not read, or nothing says yet whom a later one paid.
    pub(super) fn since(&self, txid: Txid) -> Option<Option<Since>> {
        let id = txid.to_string();
        let open = self.paid.iter().find(|p| p.id == id)?;
        let person = Person {
            address: open.address?,
            identity: open.payee.as_ref().map(|p| p.identity.clone()),
        };
        let seq = open.seq?;
        let later = || (self.paid.iter()).filter(|p| !p.refused && p.is_after(seq, open.at));
        if !self.scanned && later().any(Paid::is_nameless) {
            return None;
        }
        let (paid, others): (Vec<_>, Vec<_>) = later().partition(|p| p.is_to(&person));
        // One that lost its details may have gone to them too: to an address
        // alone whatever username is known, to a username where none is.
        let unnamed: Vec<_> = (others.into_iter())
            .filter(|p| {
                (p.address.is_none() && (person.identity.is_none() || p.payee.is_none()))
                    || person.may_be_lost(p.payee_lost)
            })
            .collect();
        let shown = PaidSince {
            made_at: open.at,
            count: paid.len() as u64,
            last: paid.last().map(|p| LaterPayment {
                duffs: p.duffs,
                at: p.at,
            }),
            unnamed: !unnamed.is_empty(),
        };
        let told = |p: &&Paid, theirs: bool| format!("{}:{theirs}:{:?}:{}", p.id, p.duffs, p.at);
        let mut each: Vec<_> = (paid.iter().map(|p| told(p, true)))
            .chain(unnamed.iter().map(|p| told(p, false)))
            .collect();
        each.sort_unstable();
        let review = format!("{shown:?}:{}", each.join(","));
        Some((!each.is_empty()).then_some(Since { shown, review }))
    }
}

impl Earlier {
    fn answer(&self) -> Option<PaymentAnswer> {
        self.said.last().copied()
    }

    /// Whether the user can finish it: the wallet can still pay it, it goes to
    /// the address the new one is to, and nothing was paid to the person since.
    fn can_finish(&self, lib: &impl ShieldedLib) -> bool {
        let pays = |lock: &LockInfo| {
            lock.status != LockStatus::Consumed
                && lib
                    .shield_fee()
                    .is_ok_and(|fee| lock.amount.saturating_mul(CREDITS_PER_DUFF) > fee)
        };
        self.same_address && !self.paid_since && self.lock.as_ref().is_some_and(pays)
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
        if e.refused {
            return SpentRead::Remaining { credits: 1 };
        }
        if e.done {
            return SpentRead::Consumed;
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
                // Cut off between its writes, it is finished later.
                match tokio::time::timeout_at(until, settled).await {
                    Ok(Settled::Yes) => Found::Arrived,
                    Ok(Settled::No) => Found::Used,
                    // Its record may still come back.
                    Ok(Settled::NoRecord) if wallet_synced(session, wallet) => Found::Used,
                    Ok(Settled::NoRecord | Settled::Unread) | Err(_) => Found::Unchecked,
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
    } else if e.same_address && e.lock.is_none() && !wallet_synced(session, wallet) {
        State::Syncing
    } else {
        State::Warn
    }
}

/// What stands between the user and a payment to `to` by [`admit`]'s rule,
/// oldest first; settles what the look finds arrived. One that arrived is
/// listed for as long as they are to be told of it.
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
    let states: Vec<_> = (found.iter())
        .filter_map(|(e, found)| {
            let state = match found {
                Found::Arrived if e.doubted => State::Arrived,
                Found::Arrived | Found::Refused => return None,
                Found::Used if e.answer().is_some() => return None,
                Found::Used => State::Unconfirmed,
                Found::Unchecked => State::Unchecked,
                Found::Unused => hold(session, wallet, lib, e, person.identity.is_some()),
            };
            Some((e, state))
        })
        .collect();
    // The one that Send says it of at once: it warns of a `Warn` one only at
    // Review ([`warned`]), and [`admit`] tells of an arrival. One that was
    // never sent can't arrive.
    let says = |state: &State| !matches!(state, State::Warn | State::Arrived);
    if let Some((e, state)) = states.iter().find(|(_, state)| says(state))
        && e.sent
    {
        let doubt = match state {
            State::Unconfirmed => Doubt::Unconfirmed,
            _ => Doubt::Open,
        };
        note_doubt(session, wallet, e.at.txid, doubt).await;
    }
    Ok((states.into_iter())
        .map(|(e, state)| EarlierPayment {
            txid: e.at.txid.to_string(),
            duffs: (e.lock.as_ref()).and_then(|l| shield_used::delivers(lib, l.amount)),
            state,
        })
        .collect())
}

/// Send warned the user that the payments by locks `txids` to `person` may
/// still go through. That is noted ([`tell_key`]), whatever they choose then,
/// also of one that arrived since it was listed; not of one that was refused,
/// that has an answer, or that a new payment went past or a Finish sent.
pub(super) async fn warned(
    session: &NetworkSession,
    wallet: WalletId,
    lib: &impl ShieldedLib,
    to: &str,
    payee: Option<&ShieldPayee>,
    txids: &[String],
) -> Result<(), ShieldedError> {
    let person = person(lib, to, payee)?;
    // Whoever records an arrival, a refusal or an answer holds it too.
    let held = pool::wallet_lock(session, wallet);
    let _held = held.lock().await;
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    let payments = session.leases.shield_payments(wallet);
    let marks = marks(session, wallet).await?;
    let rows = lib.shield_locks().await;
    let left = remaining_of(session, wallet, LockKindId::Shielded).await?;
    let open: Vec<Txid> = (to_person(session, &marks, &payments, &person).into_iter())
        .map(|(p, _)| p)
        .filter(|p| txids.contains(&p.txid.to_string()))
        .filter(|p| !refused(p, &rows, &left, &marks))
        .filter(|p| marks.get(&tell_key(p.txid)).is_none_or(|tell| tell == TELL))
        .filter(|p| read_said(marks.get(&said_key(p.txid)).map(String::as_str)).is_empty())
        .map(|p| p.txid)
        .collect();
    mark_to_tell(session, wallet, &open, TELL).await?;
    Ok(())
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
    let mut open = in_time(until, "", {
        earlier(session, wallet, lib, person, accepted, until)
    })
    .await?;
    open.retain(|e| e.sent || person.identity.is_some());
    let found = look(session, wallet, lib, &open, false, until).await;
    Ok(open.into_iter().zip(found).collect())
}

/// `read` of the wallet's own records, which a scan may hold, no longer than
/// `until`. Which payment it was about is not known then, but for `txid`.
async fn in_time<T>(
    until: Instant,
    txid: &str,
    read: impl Future<Output = Result<T, ShieldedError>>,
) -> Result<T, ShieldedError> {
    (tokio::time::timeout_at(until, read).await).unwrap_or_else(|_| {
        let txid = txid.to_owned();
        Err(ShieldedError::EarlierUnchecked { txid })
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
/// still go through; should one arrive, they are to be told ([`tell_key`]),
/// until this one [`went`]. `core`: the Dash wallet pays, which waits for an
/// open payment from the Shielded balance once an earlier one was answered for.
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
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    // Before the look; without it nothing goes.
    mark_to_tell(session, wallet, accepted, TELL).await?;
    let open = looked(session, wallet, lib, &person, accepted).await?;
    let warned = |e: &Earlier| accepted.contains(&e.at.txid);
    let refused = (open.iter()).filter_map(|(e, found)| {
        let txid = e.at.txid.to_string();
        let answer = e.answer();
        let refusal = match found {
            // The user was told that it hadn't, or might not.
            Found::Arrived => {
                (e.doubted || warned(e)).then_some((0, ShieldedError::EarlierArrived { txid }))
            }
            Found::Unchecked => Some((1, ShieldedError::EarlierUnchecked { txid })),
            Found::Used => {
                (answer.is_none()).then_some((2, ShieldedError::EarlierUnconfirmed { txid }))
            }
            Found::Unused => {
                let warned = warned(e)
                    && hold(session, wallet, lib, e, person.identity.is_some()) == State::Warn;
                (!warned).then_some((3, ShieldedError::EarlierOpen { txid }))
            }
            Found::Refused => None,
        };
        refusal.map(|(order, refusal)| (order, e, refusal))
    });
    if let Some((_, e, refusal)) = refused.min_by_key(|(order, ..)| *order) {
        // What the refusal says. One that was never sent can't arrive.
        let doubt = match refusal {
            ShieldedError::EarlierUnconfirmed { .. } => Some(Doubt::Unconfirmed),
            ShieldedError::EarlierArrived { .. } => None,
            _ => Some(Doubt::Open),
        };
        if let Some(doubt) = doubt.filter(|_| e.sent) {
            note_doubt(session, wallet, e.at.txid, doubt).await;
        }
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
/// it arrived, "It arrived" is kept over an earlier "It didn't", as the user
/// knows; after "It didn't arrive" they are still to be told ([`tell_key`]).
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
    if !session.leases.journal_ready() {
        return Err(pool::journal_unread(session));
    }
    // Before anything is waited for; without it the word is not taken.
    if !arrived {
        mark_to_tell(session, wallet, &[txid], TELL).await?;
    }
    let held = pool::wallet_lock(session, wallet);
    let _held = held.lock().await;
    if was_refused(session, wallet, lib, txid).await? {
        return Err(ShieldedError::EarlierOpen {
            txid: txid.to_string(),
        });
    }
    if lib.recorded_settled().await?.contains(&txid) {
        return Ok(shown(session, wallet, txid, arrived).await);
    }
    let address = pool::payment_recipient(session, wallet, txid)
        .await?
        .ok_or_else(|| pool::invalid("no payment of the wallet has that txid"))?;
    let person = Person {
        address,
        identity: None,
    };
    let until = Instant::now() + LOOK;
    let open: Vec<_> = in_time(until, &txid.to_string(), {
        earlier(session, wallet, lib, &person, &[], until)
    })
    .await?
    .into_iter()
    .filter(|e| e.at.txid == txid)
    .collect();
    match look(session, wallet, lib, &open, true, until).await.first() {
        // Without one: its note was linked, and only the settling is missing.
        Some(Found::Arrived) | None => return Ok(shown(session, wallet, txid, arrived).await),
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

/// The payment by lock `txid` arrived, and that is proved: it is always told.
/// Where the user `knows`, an answer that it didn't is corrected, and one that
/// can't be read is written over, and it is not told again ([`SEEN`]). Else
/// they are to be told ([`tell_key`]).
async fn shown(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    knows: bool,
) -> PaymentArrival {
    if !knows {
        // Noted once more, now that the wallet's lock is held.
        if let Err(error) = mark_to_tell(session, wallet, &[txid], TELL).await {
            tracing::warn!(%txid, %error, "that a payment is to be told of could not be stored yet");
        }
        return PaymentArrival::Shown;
    }
    seen(session, wallet, txid).await;
    let said = session
        .appdb_op(move |db| db.setting(&scope(wallet), &said_key(txid)))
        .await;
    let said = said.ok().and_then(|said| try_said(said.as_deref()).ok());
    let stands = said.is_some_and(|said| said.last().is_none_or(|said| said.arrived));
    if !stands && let Err(error) = keep(session, wallet, txid, true).await {
        tracing::warn!(%txid, %error, "that a payment arrived could not be kept");
    }
    PaymentArrival::Shown
}

/// Adds an answer to those kept of the payment by lock `txid`.
async fn keep(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    arrived: bool,
) -> Result<(), PlatformError> {
    let at = session.leases.release_time();
    let of = (session.data_dir().to_owned(), wallet);
    session
        .appdb_op(move |db| {
            let mut all = unstored();
            let (scope, key) = (scope(wallet), said_key(txid));
            let mut said = read_said(db.setting(&scope, &key)?.as_deref());
            said.push(PaymentAnswer { arrived, at });
            let said = serde_json::to_string(&said).unwrap_or_default();
            // `used` with it: an answer stands only of a payment proved used.
            db.set_scoped_settings_durable(&[
                (&scope, &key, Some(&said)),
                (&scope, &shield_used::used_key(txid), Some("1")),
                (&scope, &tell_key(txid), None),
            ])?;
            if let Some(kept) = all.get_mut(&of) {
                kept.remove(&txid);
            }
            Ok(())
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
