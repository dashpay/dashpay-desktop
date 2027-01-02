//! Abandoned payments that a new one to the same recipient has to do with: an
//! abandoned payment may still confirm, and the recipient could then get both.
//! So may a payment of this app's that the network has not answered
//! ([`unanswered`]); it is asked about the same way.
//!
//! [`admit`] refuses a new payment until the user was asked about each one to
//! its recipient that can still confirm. The same recipient is the same
//! address, contact or username. One ends once a coin that it spends, or that
//! an unconfirmed payment it builds on spends, went into a ChainLocked block
//! with another payment (`NetworkSession::finally_spent`). Where that isn't
//! known, it counts as open. Nothing is asked where the new payment spends
//! such a coin itself: only one of the two can confirm.
//!
//! The history holds the abandoned payments with their transactions, also
//! after a restart (`tx_actions.rs`). Two rows of the wallet's settings go with
//! each: what is still to be said of it ([`ask_key`]), and whom it was to where
//! its address alone doesn't say that ([`keep_recipient`]). One of a version
//! without them is asked about like any other.
//!
//! [`NetworkSession::paying`] makes the check and what it lets go one step for
//! an Abandon.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use dashcore::{Address, BlockHash, OutPoint, ScriptBuf, Transaction, Txid};
use dpp::address_funds::OrchardAddress;
use dpp::platform_value::string_encoding::Encoding;
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

use super::attribution::Payees;
use super::errors::{PlatformError, ShieldedError};
use super::open_sends;
use super::shielded::PaidFrom;
use super::shielded_metadata;
use super::shielded_pool as pool;
use crate::fork_marks::{ForkMark, mark_of};
use crate::gate::Lifecycle;
use crate::history::{TxEntry, WalletHistory};
use crate::tx_actions::{has_sent_mark, invoice_tx_key};
use crate::{EngineError, NetworkSession, WalletId};

pub(crate) const ASK_PREFIX: &str = "abandoned-ask:";
const RECIPIENT_PREFIX: &str = "paid-to:";
/// The mark of a payment whose answer came ([`NetworkSession::note_answered`]).
/// Without it nobody is known to have taken the payment.
pub(crate) const ANSWERED_PREFIX: &str = "answered:";

/// Kept in place of a [`Recipient`]: one of the contacts or usernames.
const SOMEBODY: &str = "?";

/// The mark of what is still to be said of the abandoned payment `txid`
/// ([`Said`]).
pub(crate) fn ask_key(txid: Txid) -> String {
    format!("{ASK_PREFIX}{txid}")
}

/// The mark of whom the payment `txid` is to ([`keep_recipient`]).
pub(crate) fn recipient_key(txid: &str) -> String {
    format!("{RECIPIENT_PREFIX}{txid}")
}

/// What [`ANSWERED_PREFIX`] keeps: with [`ANSWER_OVER`] after it, and the block, where the
/// answer came once the network had replaced that.
const ANSWERED_FORMAT: &str = "1";
/// In its place, with the block the network replaced: no answer from before that counts.
const ANSWER_OVER: &str = "0";

/// What a note says, where it is one of those.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    Taken,
    /// The network took it after it had replaced this block.
    TakenSince(BlockHash),
    Over(BlockHash),
}

impl Note {
    fn read(kept: &str) -> Option<Self> {
        if kept == ANSWERED_FORMAT {
            return Some(Self::Taken);
        }
        let (says, block) = kept.split_once(':')?;
        let block = BlockHash::from_str(block).ok()?;
        match says {
            ANSWERED_FORMAT => Some(Self::TakenSince(block)),
            ANSWER_OVER => Some(Self::Over(block)),
            _ => None,
        }
    }

    /// Whether it is an answer that counts beside the `mark` of a replaced block: one that
    /// names that block. A mark that a version without these notes made is so known, too.
    fn counts(self, mark: Option<&ForkMark>) -> bool {
        match (self, mark) {
            (Self::Over(_), _) => false,
            (Self::Taken, mark) => mark.is_none(),
            (Self::TakenSince(block), mark) => {
                mark.is_none_or(|mark| block == replaced_block(mark))
            }
        }
    }
}

/// The value that ends an answer once the network replaced `block`; `None`: whether it
/// replaced one isn't known.
pub(crate) fn answer_over(block: Option<BlockHash>) -> String {
    let block = block.unwrap_or(BlockHash::all_zeros());
    format!("{ANSWER_OVER}:{block}")
}

/// The block that `mark` says the network replaced, as a note names it.
fn replaced_block(mark: &ForkMark) -> BlockHash {
    mark.block.unwrap_or(BlockHash::all_zeros())
}

pub(crate) fn answered_key(txid: Txid) -> String {
    format!("{ANSWERED_PREFIX}{txid}")
}

/// The mark of a payment that was the second step of a two-step payment whose record
/// is gone, written as that goes: by its binding alone it would read as an order's.
/// It stays as long as the sent mark, and says so whatever its value.
pub(crate) const STEP_PREFIX: &str = "second-step:";

pub(crate) fn step_key(txid: Txid) -> String {
    format!("{STEP_PREFIX}{txid}")
}

/// When the answers to payments ended in this session ([`answers_over`]), however a replaced
/// block was noticed. Kept until it is over, also while a wallet is closed: one entry for each
/// payment that was in such a block.
#[derive(Default)]
pub(crate) struct Answers {
    /// How often any did.
    times: AtomicU64,
    of: Mutex<HashMap<Txid, u64>>,
}

impl Answers {
    fn ended(&self) -> MutexGuard<'_, HashMap<Txid, u64>> {
        self.of.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The moment an answer comes, for [`Self::unless_ended`]. Waits for nothing.
    pub(crate) fn now(&self) -> u64 {
        self.times.load(Ordering::SeqCst)
    }

    pub(crate) fn end(&self, txids: impl Iterator<Item = Txid>) {
        let mut ended = self.ended();
        let now = self.times.fetch_add(1, Ordering::SeqCst) + 1;
        ended.extend(txids.map(|txid| (txid, now)));
    }

    /// Runs `note` unless the answer to `txid` that came at `came` ended since, and lets
    /// none end meanwhile: one that ends after it finds what it stored. `note` ends none
    /// itself, and may write to app.sqlite or lock the hand-overs of second steps, not both
    /// at once. Nobody who holds either of those waits for this. [`Self::end`] waits for a
    /// write, a few milliseconds.
    pub(crate) fn unless_ended<T>(
        &self,
        txid: Txid,
        came: u64,
        note: impl FnOnce() -> T,
    ) -> Option<T> {
        let ended = self.ended();
        let over = ended.get(&txid).is_some_and(|at| *at > came);
        (!over).then(note)
    }
}

/// The settings that end the answers to those of `replaced` that `wallet` sent, each with the
/// block the network replaced. One that came since counts, when that block is looked at
/// another time, unless the payment was in it `again`. An answer that came before and is not
/// noted yet won't be (`answers`).
pub(crate) fn answers_over(
    db: &dw_appdb::AppDb,
    answers: &Answers,
    wallet: WalletId,
    replaced: impl IntoIterator<Item = (Txid, BlockHash)>,
    again: bool,
) -> dw_appdb::Result<Vec<(String, Option<String>)>> {
    let replaced: Vec<_> = replaced.into_iter().collect();
    answers.end(replaced.iter().map(|(txid, _)| *txid));
    let scope = wallet.to_string();
    let mut over = Vec::new();
    for (txid, block) in replaced {
        let key = answered_key(txid);
        let kept = db.setting_lossy(&scope, &key)?;
        let known = kept.is_some_and(|kept| kept.ends_with(&format!(":{block}")));
        if (again || !known) && has_sent_mark(db, wallet, txid)? {
            over.push((key, Some(answer_over(Some(block)))));
        }
    }
    Ok(over)
}

/// Whether `kept`, a payment's [`ask_key`], says only that others went past it: it
/// was not abandoned, and goes with its sent mark.
pub(crate) fn says_only_past(kept: &str) -> bool {
    let said = Said::read(Some(kept));
    !said.tells && !said.seen && !said.received
}

/// What an Abandon writes under [`ask_key`], with its own marks.
pub(crate) const TELL: &str = "tell";
/// The same for one the wallet didn't send: a new payment has nothing to do
/// with whom else it pays.
pub(crate) const RECEIVED: &str = "received";
const SEEN: &str = "seen";

/// What was said of an abandoned payment, as [`ask_key`] keeps it: words, and
/// the numbers of outputs.
#[derive(Debug, Default)]
struct Said {
    /// Its arrival is told.
    tells: bool,
    /// The user saw that it arrived.
    seen: bool,
    /// The wallet didn't send it ([`RECEIVED`]).
    received: bool,
    /// The outputs whose recipient another payment went out to, past the
    /// question: nothing more is said to those.
    past: BTreeSet<u32>,
}

impl Said {
    fn read(kept: Option<&str>) -> Self {
        let mut said = Self::default();
        for word in kept.unwrap_or_default().split(' ') {
            match word {
                TELL => said.tells = true,
                SEEN => said.seen = true,
                RECEIVED => said.received = true,
                "" => {}
                vout => match vout.parse() {
                    Ok(vout) => drop(said.past.insert(vout)),
                    // It does not read: the arrival is told rather than not.
                    Err(_) => said.tells = true,
                },
            }
        }
        said
    }

    fn kept(&self) -> String {
        let mut words = Vec::new();
        if self.tells {
            words.push(TELL.to_owned());
        }
        if self.seen {
            words.push(SEEN.to_owned());
        }
        if self.received {
            words.push(RECEIVED.to_owned());
        }
        words.extend(self.past.iter().map(ToString::to_string));
        words.join(" ")
    }
}

/// Tests: a mark isn't stored.
#[cfg(all(test, debug_assertions))]
pub(crate) const MARK_FAULT: &str = "abandoned.mark";

/// Tests: whom a payment is to isn't stored.
#[cfg(all(test, debug_assertions))]
pub(crate) const RECIPIENT_FAULT: &str = "abandoned.recipient";

/// The payments `accept_earlier` names, by txid.
pub(crate) fn accepted(txids: &[String]) -> Result<Vec<Txid>, PlatformError> {
    (txids.iter().map(|txid| txid.trim().parse()))
        .collect::<Result<_, _>>()
        .map_err(|_| pool::invalid("accept_earlier holds a txid that is not hex"))
}

/// The recipient of a new payment, as far as the app knows them.
#[derive(Debug, Clone, Default)]
pub(crate) struct To {
    /// The Dash addresses it pays, or that they publish.
    pub(crate) addresses: Vec<Address>,
    /// The identity of the contact or username it pays (base58).
    pub(crate) identity: Option<String>,
    /// The Shielded address it pays, or that they publish.
    pub(crate) shielded: Option<OrchardAddress>,
}

impl To {
    /// Whether both are, or may be, to the same person.
    pub(super) fn meets(&self, other: &Self) -> bool {
        (self.identity.is_some() && self.identity == other.identity)
            || (self.shielded.is_some() && self.shielded == other.shielded)
            || self.addresses.iter().any(|a| other.addresses.contains(a))
    }
}

/// An abandoned payment that a new one to its recipient has to do with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbandonedPayment {
    pub txid: String,
    /// What it pays them; `None` where the wallet can't tell.
    pub duffs: Option<u64>,
    /// Which of the asked addresses it pays; `None` where only the contact or
    /// username says that it is to them.
    pub to: Option<String>,
    /// It confirmed after all, or can no longer fail, and the user is still to
    /// be told. Else it may still go through.
    pub arrived: bool,
    pub from: PaidFrom,
    /// The wallet's records don't say that it was to them.
    pub unsure: bool,
    /// The records of the open payments from the Shielded balance can't be read:
    /// this stands for whatever they say.
    pub unread: bool,
}

/// Whom a payment to a contact or username was to.
#[derive(Serialize, Deserialize)]
struct Recipient {
    identity: String,
    address: String,
}

/// An [`AbandonedPayment`], and the coins only one of the two can spend.
struct Found {
    txid: Txid,
    /// The network has not answered, and nobody abandoned it.
    unanswered: bool,
    /// Its outputs to them that something is still to be said of.
    vouts: Vec<u32>,
    duffs: Option<u64>,
    to: Option<Address>,
    /// [`AbandonedPayment::unsure`].
    unsure: bool,
    arrived: bool,
    line: HashSet<Txid>,
    coins: HashSet<OutPoint>,
}

/// What the records say of outputs that may be to the recipient of a new payment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Known {
    /// They paid them.
    Paid,
    /// The payment was to them, but not which of the outputs.
    Them,
    /// It was to somebody.
    Nobody,
}

/// An abandoned payment of the history's, or an `unanswered` one; `open`: it is in
/// no block, and not InstantSend-locked.
struct Abandoned {
    txid: Txid,
    unanswered: bool,
    tx: Transaction,
    open: bool,
    /// [`line_of`].
    line: HashSet<Txid>,
    coins: HashSet<OutPoint>,
}

/// Whether the payment `e` of `h` may still go through: in no block, and not locked
/// but by a lock that is not certain.
fn may_go_through(h: &WalletHistory, txid: &Txid, e: &TxEntry) -> bool {
    e.context.block_info().is_none() && !h.lock_refuses_abandon(txid, e)
}

/// Those of `h`, oldest first where that is known.
fn abandoned(h: &WalletHistory) -> Vec<Abandoned> {
    let is = |txid: &&Txid| h.was_abandoned(txid) && !h.drops.contains_key(*txid);
    listed(h, false, h.txs.keys().filter(is))
}

/// The payments `txids` of `h`'s, oldest first where that is known.
fn listed<'a>(
    h: &WalletHistory,
    unanswered: bool,
    txids: impl Iterator<Item = &'a Txid>,
) -> Vec<Abandoned> {
    let mut found: Vec<_> = txids
        .filter_map(|txid| {
            let e = h.txs.get(txid)?;
            let (line, coins) = line_of(h, *txid);
            let abandoned = Abandoned {
                txid: *txid,
                unanswered,
                tx: e.tx.clone(),
                open: may_go_through(h, txid, e),
                line,
                coins,
            };
            Some((e.first_seen, abandoned))
        })
        .collect();
    found.sort_by_key(|(at, a)| (*at, a.txid));
    found.into_iter().map(|(_, a)| a).collect()
}

/// A payment this app sent of which no note of its own says that the network took
/// it, with the copy it was sent with where that reads. `step`: it is the second
/// step of a two-step payment, which keeps an answer of its own beside that note.
struct Sent {
    txid: Txid,
    tx: Option<Transaction>,
    /// The coins of one sent with a copy, which doesn't read where `tx` is none, as far
    /// as they are known.
    coins: Option<HashSet<OutPoint>>,
    step: Option<Option<crate::send::StepAnswer>>,
}

/// The coins of each payment of which nothing says what it paid.
type Unread = HashMap<Txid, HashSet<OutPoint>>;

/// Those of `wallet`, without those of an order or a payment request, which ask for
/// themselves. None where the sent payments can't all be read.
fn sent_without_note(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
) -> Result<Option<Vec<Sent>>, dw_appdb::AppDbError> {
    let scope = wallet.to_string();
    let (marks, read) = crate::tx_actions::read_sent(db, wallet);
    if read != crate::tx_actions::SentRead::Complete {
        return Ok(None);
    }
    let left_out = crate::tx_actions::sent_without_coins(db, wallet, &marks)?;
    let left_out = (left_out.into_iter()).map(|txid| (txid, None, Some(HashSet::new())));
    let marks = marks.into_iter().map(|(txid, mark)| {
        let coins = mark.kept.then(|| mark.coins.into_iter().collect());
        (txid, mark.tx, coins)
    });
    let mut steps = None;
    let mut sent = Vec::new();
    for (txid, tx, coins) in marks.chain(left_out) {
        // Where there is a note it alone decides.
        let noted = db.setting_kept(&scope, &answered_key(txid))?;
        let mark = mark_of(db, wallet, txid)?;
        let note = noted.as_ref().and_then(|kept| Note::read(kept.as_deref()?));
        if note.is_some_and(|note| note.counts(mark.as_ref())) {
            continue;
        }
        let of = db.setting_kept(&scope, &invoice_tx_key(&txid.to_string()))?;
        let step = match of.flatten() {
            Some(of) => {
                let steps = match &mut steps {
                    Some(steps) => steps,
                    none => none.insert(crate::send::step_keys(db, wallet)?),
                };
                match steps.get(&of) {
                    // What it says is from before the network replaced its block.
                    Some(_) if noted.is_some() || mark.is_some() => Some(None),
                    Some(id) => Some(crate::send::step_answer(db, wallet, id, txid)?),
                    None if db.setting_kept(&scope, &step_key(txid))?.is_some() => Some(None),
                    None => continue,
                }
            }
            None => None,
        };
        sent.push(Sent {
            txid,
            tx,
            coins,
            step,
        });
    }
    Ok(Some(sent))
}

/// The payments of `wallet` to somebody else that may still go through, were not
/// abandoned, and have no answer: this app sent them, and nothing says that a peer
/// took them. Also those that the history does not have, as right after they were
/// sent, and beside them the coins of those whose copy doesn't read: nothing says what
/// they paid. An error where the sent payments can't be read.
async fn unanswered(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<(Vec<Abandoned>, Unread), EngineError> {
    let sent = session.appdb_op(move |db| sent_without_note(db, wallet));
    let Some(mut sent) = sent.await? else {
        return Err(EngineError::Storage("the sent payments do not read".into()));
    };
    let mut steps = Vec::new();
    for s in &sent {
        if let Some(answer) = s.step
            && session.step_is_answered(answer).await
        {
            steps.push(s.txid);
        }
    }
    sent.retain(|s| !steps.contains(&s.txid));
    let (mut open, missing, mut unread) = (session.hub.history).read_wallet(&wallet, |h| {
        let asks = |s: &&Sent| {
            !h.was_abandoned(&s.txid)
                && !h.drops.contains_key(&s.txid)
                && (h.txs.get(&s.txid)).is_some_and(|e| {
                    may_go_through(h, &s.txid, e)
                        && !e.is_abandoned()
                        && e.tx.special_transaction_payload.is_none()
                })
        };
        let open = listed(h, true, sent.iter().filter(asks).map(|s| &s.txid));
        let missing: Vec<_> = (sent.iter())
            .filter(|s| !h.txs.contains_key(&s.txid) && !h.swept.contains(&s.txid))
            .filter(|s| !h.session_locks.contains(&s.txid) && !h.drops.contains_key(&s.txid))
            .filter(|s| !h.was_abandoned(&s.txid) && !h.abandoned_uncopied.contains(&s.txid))
            .collect();
        let unread: Unread = (missing.iter().filter(|s| s.tx.is_none()))
            .filter_map(|s| Some((s.txid, s.coins.clone()?)))
            .collect();
        let missing = (missing.into_iter())
            .filter_map(|s| {
                let tx = s.tx.clone()?;
                let (mut line, mut coins) = (HashSet::from([s.txid]), HashSet::new());
                for input in &tx.input {
                    let (theirs, spent) = line_of(h, input.previous_output.txid);
                    line.extend(theirs);
                    coins.extend(spent);
                    coins.insert(input.previous_output);
                }
                Some(Abandoned {
                    txid: s.txid,
                    unanswered: true,
                    tx,
                    open: true,
                    line,
                    coins,
                })
            })
            .filter(|a| a.tx.special_transaction_payload.is_none())
            .collect::<Vec<_>>();
        (open, missing, unread)
    });
    if !missing.is_empty() || !unread.is_empty() {
        let coins = |a: &Abandoned| -> HashSet<OutPoint> {
            a.tx.input
                .iter()
                .map(|input| input.previous_output)
                .collect()
        };
        let asked = missing.iter().flat_map(coins);
        let asked = asked.chain(unread.values().flatten().copied()).collect();
        // One that a block has. Another one with its coin has to be final
        // ([`found`]).
        let spent = session.spent_by_the_chain(wallet, &asked).await;
        let mined = |txid: &Txid, coins: &HashSet<OutPoint>| {
            coins.iter().any(|coin| spent.get(coin) == Some(txid))
        };
        open.extend((missing.into_iter()).filter(|a| !mined(&a.txid, &coins(a))));
        unread.retain(|txid, coins| !mined(txid, coins));
    }
    Ok((open, unread))
}

/// Whether a payment to `address` that the user was not warned of has no answer,
/// and nothing else stands between them and a new one to it.
pub(crate) async fn awaits_answer(
    session: &NetworkSession,
    wallet: WalletId,
    address: Address,
    accepted: &[Txid],
) -> Result<bool, EngineError> {
    let to = To {
        addresses: vec![address],
        ..To::default()
    };
    let mut found = found(session, wallet, &to, accepted).await?;
    found.retain(|f| !accepted.contains(&f.txid));
    Ok(!found.is_empty() && found.iter().all(|f| f.unanswered))
}

/// `txid` with the payments in no block that it builds on, and every coin they
/// spend.
fn line_of(h: &WalletHistory, txid: Txid) -> (HashSet<Txid>, HashSet<OutPoint>) {
    let (mut line, mut coins) = (HashSet::new(), HashSet::new());
    let mut next = vec![txid];
    while let Some(txid) = next.pop() {
        let Some(e) = h.txs.get(&txid) else { continue };
        if e.context.block_info().is_some() || !line.insert(txid) {
            continue;
        }
        for input in &e.tx.input {
            coins.insert(input.previous_output);
            next.push(input.previous_output.txid);
        }
    }
    (line, coins)
}

/// Reads which payments of `wallet` were abandoned, where its history was
/// loaded without them: until then nothing says that there is none.
async fn read_marks(session: &NetworkSession, wallet: WalletId) -> Result<(), EngineError> {
    if (session.hub.history).read_wallet(&wallet, |h| h.loaded && !h.abandoned_unread) {
        return Ok(());
    }
    let (marks, read) = session
        .appdb_op(move |db| Ok(crate::tx_actions::load_abandoned(db, wallet)))
        .await?;
    #[cfg(test)]
    let read = read && !(session.hub.fail_abandoned_read).load(std::sync::atomic::Ordering::SeqCst);
    if !read {
        let unread = "the abandoned payments could not be read";
        return Err(EngineError::Storage(unread.into()));
    }
    (session.hub.history).with_wallet(wallet, |h| {
        h.mark_abandoned(&marks.copies);
        h.abandoned_unread = false;
        h.abandoned_uncopied = marks.unread;
    });
    Ok(())
}

/// The abandoned payments to `to` that are still to be asked about or told,
/// `accepted` those the user was warned of.
async fn found(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
    accepted: &[Txid],
) -> Result<Vec<Found>, EngineError> {
    if to.addresses.is_empty() && to.identity.is_none() {
        return Ok(Vec::new());
    }
    read_marks(session, wallet).await?;
    // `lone`: those of which the wallet knows no more than whom they were to.
    let (mut all, mut lone) = (session.hub.history).read_wallet(&wallet, |h| {
        let lone = h.abandoned_uncopied.iter();
        let lone = lone.filter(|txid| !h.txs.contains_key(*txid) && !h.drops.contains_key(*txid));
        (abandoned(h), lone.copied().collect::<Vec<_>>())
    });
    let (sent, mut unread) = unanswered(session, wallet).await?;
    all.extend(sent);
    lone.extend(unread.keys().copied());
    if all.is_empty() && lone.is_empty() {
        return Ok(Vec::new());
    }
    let network = session.network.core_network();
    let (own, contacts) = {
        let manager = session.manager()?;
        let wm = manager.wallet_manager_arc();
        let wm = wm.read().await;
        let info = (wm.get_wallet_info(&wallet.0))
            .ok_or_else(|| EngineError::WalletNotFound(wallet.to_string()))?;
        let own: HashSet<ScriptBuf> = (all.iter())
            .flat_map(|a| a.tx.output.iter().map(|o| &o.script_pubkey))
            .filter(|script| {
                Address::from_script(script, network)
                    .is_ok_and(|a| crate::coins::wallet_funds_address(&info.core_wallet, &a))
            })
            .cloned()
            .collect();
        let contacts = to.identity.as_ref().map(|_| Payees::of(info, &wallet));
        (own, contacts)
    };
    let txids: Vec<Txid> = (all.iter().map(|a| a.txid)).chain(lone.clone()).collect();
    let kept = session.appdb_op(move |db| {
        let scope = wallet.to_string();
        // One that is no text is there all the same.
        let read = |key: &str| -> Result<Option<String>, dw_appdb::AppDbError> {
            let kept = db.setting_kept(&scope, key)?;
            Ok(kept.map(|value| value.unwrap_or_else(|| SOMEBODY.into())))
        };
        (txids.into_iter())
            .map(|txid| {
                Ok((
                    read(&ask_key(txid))?,
                    read(&recipient_key(&txid.to_string()))?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()
    });
    let mut kept = kept.await?;
    let of_lone = kept.split_off(all.len());
    let mut found = Vec::new();
    for (a, (ask, recipient)) in all.into_iter().zip(kept) {
        let said = Said::read(ask.as_deref());
        if said.received && recipient.is_none() {
            continue;
        }
        let tells = !said.seen && (said.tells || accepted.contains(&a.txid));
        if !a.open && !tells {
            continue;
        }
        let paid = |is: &dyn Fn(&ScriptBuf) -> bool| -> Vec<u32> {
            let outputs = (0..).zip(&a.tx.output);
            let theirs = outputs.filter(|(vout, o)| {
                let script = &o.script_pubkey;
                !own.contains(script) && !said.past.contains(vout) && is(script)
            });
            theirs.map(|(vout, _)| vout).collect()
        };
        let mut push = |vouts: Vec<u32>, to: Option<&Address>, known: Known| {
            if vouts.is_empty() {
                return;
            }
            let duffs = (vouts.iter()).fold(0u64, |sum, vout| {
                sum.saturating_add(a.tx.output[*vout as usize].value)
            });
            found.push(Found {
                txid: a.txid,
                unanswered: a.unanswered,
                vouts,
                duffs: (known == Known::Paid).then_some(duffs),
                to: to.cloned(),
                unsure: known == Known::Nobody,
                arrived: !a.open,
                line: a.line.clone(),
                coins: a.coins.clone(),
            });
        };
        // A username's published address is often the one that is paid.
        let mut asked = HashSet::new();
        for address in &to.addresses {
            let script = address.script_pubkey();
            let vouts = paid(&|s| *s == script);
            if asked.insert(script) {
                push(vouts, Some(address), Known::Paid);
            }
        }
        let Some(identity) = to.identity.as_deref() else {
            continue;
        };
        let theirs = |script: &ScriptBuf| {
            (contacts.as_ref())
                .and_then(|c| c.sent_to(script))
                .is_some_and(|id| id.to_string(Encoding::Base58) == identity)
        };
        let elsewhere =
            |is: &dyn Fn(&ScriptBuf) -> bool| paid(&|script| !asked.contains(script) && is(script));
        let Some(sealed) = recipient else {
            push(elsewhere(&theirs), None, Known::Paid);
            continue;
        };
        match open(session, wallet, a.txid, &sealed) {
            Some(kept) if kept.identity == identity => {
                let script = Address::from_str(&kept.address)
                    .map(|address| address.assume_checked().script_pubkey());
                let read = script.is_ok();
                let paid = |s: &ScriptBuf| script.as_ref().map_or(true, |script| script == s);
                let known = if read { Known::Paid } else { Known::Them };
                push(elsewhere(&paid), None, known);
            }
            Some(_) => {}
            // It was to some contact or username: it may be them.
            None => push(elsewhere(&|_| true), None, Known::Nobody),
        }
    }
    for (txid, (_, recipient)) in lone.into_iter().zip(of_lone) {
        let unread = unread.remove(&txid);
        let kept = match recipient {
            Some(sealed) => open(session, wallet, txid, &sealed),
            None if unread.is_none() => continue,
            None => None,
        };
        let (paid, theirs, unsure) = match kept {
            Some(kept) => {
                let paid = to.addresses.iter().find(|a| a.to_string() == kept.address);
                let theirs = to.identity.as_ref() == Some(&kept.identity);
                (paid.cloned(), theirs, false)
            }
            None => (None, to.identity.is_some() || unread.is_some(), true),
        };
        if paid.is_some() || theirs {
            found.push(Found {
                txid,
                unanswered: unread.is_some(),
                vouts: Vec::new(),
                duffs: None,
                to: paid,
                unsure,
                arrived: false,
                line: HashSet::from([txid]),
                coins: unread.unwrap_or_default(),
            });
        }
    }
    let open = (found.iter()).filter(|f| !f.arrived);
    let coins: HashSet<_> = open.flat_map(|f| f.coins.iter().copied()).collect();
    if !coins.is_empty() {
        let handle = session.wallet(&wallet).await?;
        let spent = session.finally_spent(wallet, &handle, &coins).await.by;
        // The store can know its own block before the history does.
        let beaten = |f: &Found| {
            let mut by = f.coins.iter().filter_map(|coin| spent.get(coin));
            by.any(|by| !f.line.contains(by))
        };
        found.retain(|f| f.arrived || !beaten(f));
    }
    Ok(found)
}

fn open(session: &NetworkSession, wallet: WalletId, txid: Txid, sealed: &str) -> Option<Recipient> {
    let key = recipient_key(&txid.to_string());
    shielded_metadata::open(session.vault(), &wallet.to_string(), &key, sealed)
}

/// The outputs of abandoned payments that a new one goes past, as the user
/// `accepted`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Past {
    outputs: Vec<(Txid, Vec<u32>)>,
    /// Payments from the Shielded balance whose warning ends with this.
    sends: Vec<Txid>,
}

/// Refuses a new payment to `to` that spends `coins`, as far as those are
/// known, unless the user `accepted` each abandoned one to them that may still
/// go through; one that arrived is told first. The caller holds
/// [`NetworkSession::paying`] from before this until the new one is on record,
/// and keeps what it went past once that is out ([`went`]).
pub(crate) async fn admit(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
    accepted: &[Txid],
    coins: &HashSet<OutPoint>,
) -> Result<Past, ShieldedError> {
    let found = (found(session, wallet, to, accepted).await).map_err(PlatformError::from)?;
    let txid = |f: &Found| f.txid.to_string();
    if let Some(f) = found.iter().find(|f| f.arrived) {
        return Err(ShieldedError::EarlierArrived { txid: txid(f) });
    }
    let asks = |f: &&Found| !accepted.contains(&f.txid) && f.coins.is_disjoint(coins);
    if let Some(f) = found.iter().find(asks) {
        return Err(ShieldedError::EarlierOpen { txid: txid(f) });
    }
    let sends = open_sends::to_them(session, wallet, to).await;
    let sends = sends.map_err(|error| {
        tracing::warn!(%wallet, %error, "the open payments could not be read");
        let txid = String::new();
        ShieldedError::EarlierUnchecked { txid }
    })?;
    if let Some(open) = sends.iter().find(|open| !accepted.contains(&open.id)) {
        let txid = open.id.to_string();
        return Err(match open.is_unread() {
            true => ShieldedError::EarlierUnchecked { txid },
            false => ShieldedError::EarlierOpen { txid },
        });
    }
    // Not one that wasn't asked about, as they share a coin. Nor one that may
    // have been to somebody else, who is still to be asked about it.
    let past = (found.into_iter()).filter(|f| accepted.contains(&f.txid) && f.duffs.is_some());
    Ok(Past {
        outputs: past.map(|f| (f.txid, f.vouts)).collect(),
        sends: (sends.into_iter())
            .filter(|open| open.ends)
            .map(|open| open.id)
            .collect(),
    })
}

/// What [`admit`] would ask or tell before a payment to `to` that spends
/// `coins`.
pub(crate) async fn standing(
    session: &NetworkSession,
    wallet: WalletId,
    to: &To,
    coins: &HashSet<OutPoint>,
) -> Result<Vec<AbandonedPayment>, EngineError> {
    let found = found(session, wallet, to, &[]).await?;
    let sends = open_sends::to_them(session, wallet, to).await?;
    Ok((found.into_iter())
        .filter(|f| f.arrived || f.coins.is_disjoint(coins))
        .map(|f| AbandonedPayment {
            txid: f.txid.to_string(),
            unsure: f.unsure,
            duffs: f.duffs,
            to: f.to.map(|a| a.to_string()),
            arrived: f.arrived,
            from: PaidFrom::Dash,
            unread: false,
        })
        .chain(sends.into_iter().map(|open| AbandonedPayment {
            unread: open.is_unread(),
            txid: open.id.to_string(),
            duffs: open.duffs,
            to: open.to.map(|a| a.to_string()),
            arrived: false,
            from: PaidFrom::Shielded,
            unsure: !open.sure,
        }))
        .collect())
}

/// A new payment went out past the question about `past`: nothing more is said
/// of those to its recipients. Not stored, they are asked about again.
pub(crate) async fn went(session: &NetworkSession, wallet: WalletId, past: &Past) {
    for (txid, vouts) in &past.outputs {
        let vouts = vouts.clone();
        let said = say(session, wallet, *txid, move |said| said.past.extend(vouts));
        if let Err(error) = said.await {
            tracing::warn!(%txid, %error, "that a payment went past the question could not be stored");
        }
    }
    for id in &past.sends {
        let said = keep_said(session, wallet, *id, |said| said.past.extend([0]));
        if let Err(error) = said.await {
            tracing::warn!(%id, %error, "that a payment went past the warning could not be stored");
        }
    }
}

/// Whether the warning of the open payment `id` from the Shielded balance ended
/// ([`went`]).
pub(super) fn is_past(
    db: &dw_appdb::AppDb,
    wallet: WalletId,
    id: Txid,
) -> Result<bool, dw_appdb::AppDbError> {
    let kept = db.setting_lossy(&wallet.to_string(), &ask_key(id))?;
    Ok(!Said::read(kept.as_deref()).past.is_empty())
}

/// The user saw that the abandoned payment `txid` arrived, whichever of its
/// recipients they were about to pay. False where it is none that did.
pub(crate) async fn seen(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
) -> Result<bool, EngineError> {
    let arrived = (session.hub.history).read_wallet(&wallet, |h| {
        h.was_abandoned(&txid) && (h.txs.get(&txid)).is_some_and(|e| !may_go_through(h, &txid, e))
    });
    if arrived {
        say(session, wallet, txid, |said| said.seen = true).await?;
    }
    Ok(arrived)
}

/// Changes what was said of the payment `txid`, unless it is abandoned no more and
/// may not go through any more either.
async fn say(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    change: impl FnOnce(&mut Said) + Send + 'static,
) -> Result<(), EngineError> {
    let stays = (session.hub.history).read_wallet(&wallet, |h| match h.txs.get(&txid) {
        _ if h.was_abandoned(&txid) => Some(true),
        Some(e) => Some(may_go_through(h, &txid, e)),
        None => None,
    });
    let stays = match stays {
        Some(stays) => stays,
        None => (session.appdb_op(move |db| has_sent_mark(db, wallet, txid))).await?,
    };
    if !stays {
        return Ok(());
    }
    keep_said(session, wallet, txid, change).await
}

async fn keep_said(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    change: impl FnOnce(&mut Said) + Send + 'static,
) -> Result<(), EngineError> {
    session
        .appdb_op(move |db| {
            #[cfg(all(test, debug_assertions))]
            db.fault_point(MARK_FAULT, dw_appdb::fault::Stage::Before)?;
            let (scope, key) = (wallet.to_string(), ask_key(txid));
            let mut said = Said::read(db.setting_lossy(&scope, &key)?.as_deref());
            change(&mut said);
            db.set_setting_durable(&scope, &key, Some(&said.kept()))
        })
        .await
}

/// Keeps whom the payment `txid` to `address` is to, before it is sent, sealed
/// as the wallet's other private details are, or else that it is to one of the
/// contacts or usernames ([`SOMEBODY`]). An error where no note is stored: it
/// must not be sent then.
pub(crate) async fn keep_recipient(
    session: &NetworkSession,
    wallet: WalletId,
    txid: Txid,
    identity: &str,
    address: &str,
) -> Result<(), EngineError> {
    let vault = session.vault().clone();
    let recipient = Recipient {
        identity: identity.to_owned(),
        address: address.to_owned(),
    };
    session
        .appdb_op(move |db| {
            let (scope, key) = (wallet.to_string(), recipient_key(&txid.to_string()));
            let store = |value: &str| {
                #[cfg(all(test, debug_assertions))]
                db.fault_point(RECIPIENT_FAULT, dw_appdb::fault::Stage::Before)?;
                db.set_setting_durable(&scope, &key, Some(value))
            };
            let sealed = shielded_metadata::seal(&vault, &scope, &key, &recipient);
            sealed.and_then(|sealed| store(&sealed)).or_else(|error| {
                tracing::warn!(%txid, %error, "whom a payment is to was not kept");
                // A note from an earlier try of it says more.
                match db.setting_kept(&scope, &key)? {
                    Some(_) => Ok(()),
                    None => store(SOMEBODY),
                }
            })
        })
        .await
}

impl NetworkSession {
    /// The network took `txid`, as dash-spv tells: a peer that it was not handed to
    /// in this run has it, or it was locked or mined. Kept with its sent mark, so
    /// that the next payment to the same recipient doesn't ask about it, also after
    /// a start. `wallets`: those that sent it. `came`: when that was ([`Answers::now`]),
    /// or earlier. Where a block of the payment was replaced since, it says nothing.
    pub(crate) async fn note_answered(&self, txid: Txid, wallets: Vec<WalletId>, came: u64) {
        #[cfg(test)]
        let held = crate::coins::pause_at(&self.hub.pause_answer).await;
        for wallet in wallets {
            let answers = Arc::clone(&self.hub.answers);
            let note = move |db: &dw_appdb::AppDb| {
                let (scope, key) = (wallet.to_string(), answered_key(txid));
                let kept = db.setting_lossy(&scope, &key)?;
                let note = kept.as_deref().and_then(Note::read);
                let mark = mark_of(db, wallet, txid)?;
                let is_new = has_sent_mark(db, wallet, txid)?
                    && !note.is_some_and(|note| note.counts(mark.as_ref()));
                if is_new {
                    let since = match (&mark, note) {
                        (Some(mark), _) => Some(replaced_block(mark)),
                        (None, Some(Note::Over(block))) => Some(block),
                        (None, _) => None,
                    };
                    let value = match since {
                        Some(block) => format!("{ANSWERED_FORMAT}:{block}"),
                        None => ANSWERED_FORMAT.to_owned(),
                    };
                    db.set_setting(&scope, &key, Some(&value))?;
                }
                Ok(is_new)
            };
            let noted = self.appdb_op(move |db| {
                (answers.unless_ended(txid, came, || note(db))).unwrap_or(Ok(false))
            });
            match noted.await {
                Ok(true) => self.hub.pump.mark_history(wallet, Some(&[txid])),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%wallet, %txid, %error, "that the network took a payment could not be stored");
                }
            }
        }
        #[cfg(test)]
        if let Some(held) = held {
            held.done.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn pay_gate(&self, wallet: WalletId) -> Arc<RwLock<()>> {
        let mut gates = self.pay_gates.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(gates.entry(wallet).or_default())
    }

    /// Held by a payment from [`admit`] until it is on record or handed over,
    /// so that no Abandon of the wallet's comes between. It is taken after the
    /// wallets' lifecycle and the wallet's shielded lock, before its coin fence.
    pub(crate) async fn paying(&self, wallet: WalletId) -> OwnedRwLockReadGuard<()> {
        self.pay_gate(wallet).read_owned().await
    }

    /// What an Abandon the user asked for holds in `wallets`, and the wallets'
    /// lifecycle: it waits for neither while it holds the other.
    pub(crate) async fn abandoning(
        &self,
        mut wallets: Vec<WalletId>,
    ) -> (Vec<OwnedRwLockWriteGuard<()>>, Lifecycle<'_>) {
        wallets.sort_unstable();
        wallets.dedup();
        loop {
            let mut held = Vec::with_capacity(wallets.len());
            for wallet in &wallets {
                held.push(self.pay_gate(*wallet).write_owned().await);
            }
            if let Some(lifecycle) = self.wallet_lifecycle.try_hold() {
                return (held, lifecycle);
            }
            drop(held);
            drop(self.wallet_lifecycle.hold().await);
        }
    }
}

/// Tests: an abandoned payment of `duffs` to `identity` at `to`.
#[cfg(test)]
pub(crate) async fn left(
    session: &NetworkSession,
    wallet: WalletId,
    identity: &str,
    to: &Address,
    duffs: u64,
) -> Txid {
    let tx = paying(to, duffs);
    let txid = tx.txid();
    (session.hub.history).with_wallet(wallet, |h| h.mark_abandoned(&[(txid, tx)]));
    let to = to.to_string();
    let kept = keep_recipient(session, wallet, txid, identity, &to);
    kept.await.unwrap();
    txid
}

/// Tests: a payment of `duffs` to `to` that was sent and has no answer.
#[cfg(test)]
pub(crate) async fn sent(
    session: &NetworkSession,
    wallet: WalletId,
    to: &Address,
    duffs: u64,
) -> Txid {
    let tx = paying(to, duffs);
    let txid = tx.txid();
    (session.hub.history).with_wallet(wallet, |h| {
        h.mark_abandoned(&[(txid, tx)]);
        h.txs.get_mut(&txid).unwrap().abandoned = false;
    });
    let sent = (
        format!("{}{txid}", crate::tx_actions::SENT_PREFIX),
        Some(String::new()),
    );
    (session.write_settings(wallet, vec![sent]).await).unwrap();
    txid
}

#[cfg(test)]
fn paying(to: &Address, duffs: u64) -> Transaction {
    Transaction {
        version: 2,
        lock_time: 0,
        input: vec![dashcore::TxIn {
            previous_output: OutPoint::new(Txid::from_str(&"ab".repeat(32)).unwrap(), 0),
            ..Default::default()
        }],
        output: vec![dashcore::TxOut {
            value: duffs,
            script_pubkey: to.script_pubkey(),
        }],
        special_transaction_payload: None,
    }
}
