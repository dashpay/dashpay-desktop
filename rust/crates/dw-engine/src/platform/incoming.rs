//! Money on its way between the wallet's own balances: what has left one
//! balance the engine reports and is not in another yet
//! (`DashPay::incoming_transfers`). Home adds it to its total, so a wallet
//! that has just moved everything does not read zero.
//!
//! Built at each read from the engine's own durable records of what this
//! wallet started; nothing here signs, selects, holds or sends, and all it
//! writes is display marks ([`LANDED_PREFIX`], [`FOR_PAYMENT_PREFIX`]) and,
//! from the dispatch hook, which payment a withdrawal is made for
//! ([`PURCHASE_PREFIX`]).
//!
//! **Routes.** Each entry is one record, by the id of the row that record
//! already gives the screens:
//! - Platform → Core: a "Move to Dash wallet" ([`MoveKind::ToCore`], an exit
//!   too), its `PlatformActivity.id`.
//! - Platform → Shielded: a shield from the Platform addresses
//!   ([`MoveKind::ToShielded`]), its `PlatformActivity.id`.
//! - Shielded → Platform: an unshield to the wallet's own Platform address
//!   ([`FromShieldedSource::Unshield`]), its `PlatformActivity.id`
//!   (`from-shielded-…`).
//! - Shielded → Core: a withdrawal of the wallet's notes to one of its own
//!   Core addresses (a kept row, `shielded_kept`), its shielded history
//!   row's id.
//!
//! Core → Shielded and Core → Platform are not here: their asset locks are
//! listed by `ShieldedStatus.pendingShields`, `pending_platform_funds` and
//! the unfinished transfers, which the screens already add.
//!
//! **When an entry appears.** As soon as the source the engine reports
//! may have dropped:
//! - from the Platform addresses: once the move is `done`, or while it may
//!   still execute (`pending`, or `failed` by height) once the cached
//!   balances `platform_addresses` reads show every input fallen by what the
//!   move takes from it ([`debited`]). Of the records signed at one set of
//!   inputs and nonces (a held record and its exit or retry) at most one
//!   executes, so one is listed: the `done` one, else the newest
//!   ([`one_per_key`]);
//! - from the shielded notes: from the record the spend writes before its
//!   first send (the library holds the notes out of `balance` from then).
//!
//! **When it leaves.** Once the destination the engine reports holds it:
//! - Core: an asset unlock output in the wallet's history pays the
//!   record's own address the expected amount, paired one payout to one
//!   record, the oldest first (`shielded_kept::paid`); Core's balance
//!   counts a transaction in its history, unconfirmed too;
//! - Platform: the record is `done`, a proved read has seen the rise
//!   (`unseen` 0), and the cached balance of its address is at least the
//!   baseline that read stored, so the cache has caught up with it;
//! - Shielded: the move is `done`, and a shielded pass that began after
//!   the engine first read it done has completed (only a pass finds the
//!   note).
//!
//! The last two are then marked durably ([`LANDED_PREFIX`]): what a later
//! move does to that balance, or a restart, never lists them again.
//!
//! A record that can never land leaves at once and the money shows where it
//! is: a move `failed` without `may_land` or `replaced`, an unshield
//! `failed` (its artifact read not executed), a withdrawal row `failed`,
//! settled not executed, or with no dispatch artifact (refused before one
//! was written, or released unsent). Nothing ages out by time: each entry
//! is bounded by its record's outcome (the payout on Core, the proved rise,
//! the shielded pass).
//!
//! **Overlaps and gaps.** Where the engine cannot tell whether the source
//! still counts it, or whether the destination does yet, it lists it, so
//! most windows are overlaps (counted twice): a move proved `done` before
//! the library's cache shows its inputs fallen; an unshield or shield
//! executed before its record or pass says so; a payout on Core before
//! the move reads `done`. Each ends with the next read of that balance.
//! The gaps it cannot close without a proof it does not have:
//! - a deposit to an input of a move still able to execute hides the
//!   drop from [`debited`] until a proved read settles the move `done`; so
//!   does a record from before `before` was kept (`before` 0);
//! - between the library holding an unshield's notes and the hook arming
//!   its record (the hook's own write), and between a Shielded
//!   withdrawal's spend and its dispatch artifact;
//! - a shield marked landed by a pass that read from a node behind the
//!   one that proved it, until the next pass;
//! - a move of a group whose proof does not say which member executed
//!   (`group`, `unattributed`) is not listed: what landed where is unknown.
//!
//! The screens read four calls, not one snapshot: a balance read before a
//! transfer leaves it and this list read after can still count it twice,
//! or the reverse can miss it, for the time between the two reads.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use dashcore::ScriptBuf;
use dashcore::address::NetworkUnchecked;
use dashcore::hashes::sha256;
use dpp::balances::credits::CREDITS_PER_DUFF;
use dw_appdb::dispatch::ShieldedArtifact;
use platform_wallet::PlatformWallet;
use serde::{Deserialize, Serialize};

use super::DashPay;
use super::errors::{CreditsError, PlatformError};
use super::platform_addresses::PlatformActivityState as State;
use super::platform_moves::{
    self, FromShieldedRecord, FromShieldedSource, MoveKind, MoveRecord, Snapshot,
};
use super::shielded_kept::{self, Awaited, OwnWithdrawal, Standing, Unlock};
use super::shielded_move::{self, ShieldedMoveTo};
use crate::events::unix_now;
use crate::session::Manager;
use crate::{NetworkSession, WalletId};

/// A durable mark, per record, that the destination the engine reports
/// holds it: a shielded pass found a move's note, the cache caught up with
/// an unshield's rise. Display only: once landed it is never listed again,
/// whatever later moves do to that balance or a restart forgets.
const LANDED_PREFIX: &str = "incoming.landed.";

/// A durable mark, per withdrawal's activity id, that it was made for a
/// payment though no link says so ([`made_for_payments`]). Display only.
const FOR_PAYMENT_PREFIX: &str = "incoming.for_payment.";

/// Settings key prefix, in the wallet's local scope, of the
/// payment a Shielded withdrawal was made for, by the order's hash and the
/// withdrawal's activity id: a [`PurchaseLink`].
const PURCHASE_PREFIX: &str = "shielded-purchase:";

/// The payment a move from Shielded to the Dash wallet is made for: the
/// order `order` of the gift card seller `provider`, and what its invoice
/// asks for. A payment with no order of its own (a swap's deposit, a
/// merchant's request) goes by one name for all of the wallet's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseIntent {
    pub provider: String,
    pub order: String,
    pub duffs: u64,
}

/// A move made for a payment that went, or still may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseMove {
    /// Its shielded history row's id.
    pub id: String,
    /// The wallet's own address it pays, which no other move does; a move of
    /// several transitions pays one with all of them.
    pub address: String,
    /// UNIX seconds it was recorded.
    pub at: u64,
    /// The payment it was made for ([`PurchaseIntent::duffs`]).
    pub duffs: u64,
    /// What it brings to the Dash wallet at least.
    pub brings: u64,
    /// The Dash wallet can't spend it yet.
    pub arriving: bool,
    /// The wallet sent as much as the payment to someone else since, or may
    /// have: it can't be said that the payment was not sent.
    pub maybe_paid: bool,
}

/// A transaction that spends the wallet's coins, for
/// [`PurchaseMove::maybe_paid`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outgoing {
    /// What it pays others in all; `None` for one whose copy does not read,
    /// which may be any payment.
    pub(crate) out: Option<u64>,
    pub(crate) outputs: Vec<u64>,
    /// The block it is in; `None` while it is in none the wallet knows.
    pub(crate) height: Option<u32>,
}

/// Whether a transaction in the block at `height` may be later than a move
/// recorded with the chain settled to `scanned`. By the chain, never by the
/// clock: this device's may be hours off a block's time. Where either is not
/// known, it may.
fn may_follow(height: Option<u32>, scanned: Option<u32>) -> bool {
    height.zip(scanned).is_none_or(|(h, s)| h > s)
}

/// The height no later payment can be mined at or below: how far the wallet
/// is scanned, but no further than the best ChainLock, as a reorg may mine
/// one in place of a block above it. `None` while either is not known.
fn settled_height(scanned: Option<u32>, chainlock: Option<u32>) -> Option<u32> {
    scanned.zip(chainlock).map(|(s, c)| s.min(c))
}

impl Outgoing {
    /// One that may be any payment.
    fn unread() -> Self {
        Self {
            out: None,
            outputs: Vec::new(),
            height: None,
        }
    }

    fn may_be(&self, duffs: u64, scanned: Option<u32>) -> bool {
        (self.out.is_none_or(|out| out == duffs) || self.outputs.contains(&duffs))
            && may_follow(self.height, scanned)
    }

    /// Those that a move recorded with the chain settled to `scanned` or
    /// further ([`may_follow`]) may have been made for:
    /// of `view`'s history, and of the payments `marked` as sent before they
    /// were handed to the network, which the history does not have yet.
    fn since(
        view: &crate::history::ChainView<'_>,
        scanned: Option<u32>,
        marked: &crate::tx_actions::Sent,
    ) -> Vec<Self> {
        let height = |e: &crate::history::TxEntry| e.context.block_info().map(|b| b.height());
        let of = |tx: &dashcore::Transaction, height| Self {
            out: Some(
                (tx.output.iter())
                    .filter(|o| !view.owned.contains_key(&o.script_pubkey))
                    .map(|o| o.value)
                    .sum(),
            ),
            outputs: tx.output.iter().map(|o| o.value).collect(),
            height,
        };
        let unheard = (marked.iter())
            .filter(|(txid, _)| !view.history.contains_key(*txid))
            .map(|(_, mark)| {
                mark.tx
                    .as_ref()
                    .map_or_else(Self::unread, |tx| of(tx, None))
            });
        (view.history.values())
            .filter(|e| !e.is_abandoned() && may_follow(height(e), scanned))
            .filter(|e| {
                (e.tx.input.iter().enumerate()).any(|(i, input)| {
                    crate::history::resolve_own_input(
                        e.own_inputs.get(&(i as u32)),
                        Some(&input.previous_output),
                        view.history,
                        view.owned,
                    )
                    .is_some()
                })
            })
            .map(|e| of(&e.tx, height(e)))
            .chain(unheard)
            .collect()
    }
}

/// [`PurchaseIntent`] as stored: the order by its hash, as the order's own
/// row is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MovePurchase {
    order: String,
    duffs: u64,
}

/// A withdrawal's payment, and what the withdrawal pays: enough to follow
/// it with no other record of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PurchaseLink {
    pub(super) purchase: MovePurchase,
    /// The output script it pays, hex.
    script: String,
    credits: u64,
    at: u64,
    /// The [`settled_height`] then: a payment made since is in a later
    /// block, or in none yet. An earlier version wrote none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scanned: Option<u32>,
}

impl PurchaseLink {
    /// `None` where its script is damaged: no address's.
    pub(super) fn withdrawal(&self, id: [u8; 32]) -> Option<OwnWithdrawal> {
        Some(OwnWithdrawal {
            id,
            script: shielded_kept::address_script(&self.script)?,
            credits: self.credits,
            duffs: self.credits / CREDITS_PER_DUFF,
            at: self.at,
        })
    }
}

impl MovePurchase {
    pub(super) fn is_for(&self, provider: &str, order: &str) -> bool {
        self.order == order_hash(provider, order)
    }

    /// It and the move `id` made for it as one settings key past its prefix.
    pub(super) fn key_of(&self, id: &str) -> String {
        format!("{}:{}:{id}", self.order, self.duffs)
    }

    /// The move id and the payment [`Self::key_of`] wrote.
    pub(super) fn of_key(key: &str) -> Option<(String, Self)> {
        let mut parts = key.splitn(3, ':');
        let (order, duffs, id) = (parts.next()?, parts.next()?, parts.next()?);
        let purchase = Self {
            order: order.to_owned(),
            duffs: duffs.parse().ok()?,
        };
        Some((id.to_owned(), purchase))
    }
}

impl PurchaseIntent {
    /// Refuses a move to `to` that could not be found by this payment again:
    /// only one to Core is linked, and by an order and an amount.
    pub(super) fn check(&self, to: ShieldedMoveTo) -> Result<(), PlatformError> {
        let detail = if to != ShieldedMoveTo::Core {
            "a purchase is paid from the Dash wallet"
        } else if self.provider.is_empty() || self.order.is_empty() || self.duffs == 0 {
            "a purchase names its seller, its order and its amount"
        } else {
            return Ok(());
        };
        Err(PlatformError::InvalidArgument {
            detail: detail.into(),
        })
    }
}

impl From<PurchaseIntent> for MovePurchase {
    fn from(p: PurchaseIntent) -> Self {
        Self {
            order: order_hash(&p.provider, &p.order),
            duffs: p.duffs,
        }
    }
}

fn order_hash(provider: &str, order: &str) -> String {
    sha256::Hash::hash(format!("{provider}\n{order}").as_bytes()).to_string()
}

/// One of the wallet's balances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pool {
    /// The Dash (Core) wallet.
    Core,
    /// The shielded notes.
    Shielded,
    /// The Platform addresses.
    Platform,
}

/// Money on its way from one of the wallet's balances to another: out of
/// `from` as the engine reports it, not yet in `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingTransfer {
    /// The id of the source record's own row: a move's or an unshield's
    /// `PlatformActivity.id`, a withdrawal's shielded history row id.
    pub id: String,
    pub from: Pool,
    pub to: Pool,
    /// What `to` is expected to gain, in credits (a fee taken on arrival
    /// aside: an asset unlock may pay up to its Core fee less).
    pub credits: u64,
    /// `credits` in whole duffs, rounded down.
    pub duffs: u64,
    /// UNIX seconds the engine recorded the transfer.
    pub since: u64,
}

impl IncomingTransfer {
    fn new(id: String, (from, to): (Pool, Pool), credits: u64, since: u64) -> Self {
        Self {
            id,
            from,
            to,
            credits,
            duffs: credits / CREDITS_PER_DUFF,
            since,
        }
    }
}

/// Where the shielded passes stand for one wallet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pass {
    /// A pass runs now.
    pub(crate) running: bool,
    /// When the last completed pass was stamped (UNIX seconds); `None`
    /// before one, while the wallet's ledger is not established (its notes
    /// are not scanned), or while its last pass failed.
    pub(crate) last: Option<u64>,
}

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// When this process first read each move to Shielded done with no
/// shielded pass running: a pass completed after it found the note.
#[derive(Default)]
pub(crate) struct Handovers {
    since: Mutex<HashMap<(WalletId, String), u64>>,
}

impl Handovers {
    /// Whether a shielded pass that began after `id` was first read done
    /// has completed. The first read with no pass running starts the
    /// watch: a pass running then may have scanned before the move
    /// executed.
    fn passed(&self, wallet: WalletId, id: &str, pass: Pass, now: u64) -> bool {
        let mut since = guard(&self.since);
        let key = (wallet, id.to_owned());
        match since.get(&key) {
            Some(&at) => pass.last.is_some_and(|last| last > at),
            None => {
                if !pass.running {
                    since.insert(key, now);
                }
                false
            }
        }
    }

    /// Keeps only `wallet`'s watches of `ids`.
    fn keep(&self, wallet: WalletId, ids: &HashSet<&str>) {
        guard(&self.since).retain(|(w, id), _| *w != wallet || ids.contains(id.as_str()));
    }

    pub(crate) fn forget(&self, wallet: &WalletId) {
        guard(&self.since).retain(|(w, _), _| w != wallet);
    }
}

/// What [`incoming`] reads.
pub(crate) struct Records<'a> {
    pub(crate) moves: &'a [MoveRecord],
    pub(crate) from_shielded: &'a [FromShieldedRecord],
    /// The wallet's own Shielded withdrawals to its own Core addresses.
    pub(crate) withdrawals: &'a [OwnWithdrawal],
    /// Those of them made for a payment ([`PurchaseLink`]).
    pub(crate) linked: &'a HashSet<[u8; 32]>,
    /// The asset unlock outputs paying the wallet.
    pub(crate) unlocks: Vec<Unlock>,
    /// The cached Platform balances `platform_addresses` reads.
    pub(crate) cache: &'a Snapshot,
    /// The balances of the engine's last proved read of the addresses.
    pub(crate) baseline: Option<&'a Snapshot>,
}

/// One whose own payout or note the history names: not one of a group
/// whose proof does not say which member executed.
fn attributed(m: &MoveRecord) -> bool {
    m.group.is_none() && !m.unattributed
}

/// The cached balances show every input of `m` fallen by what it takes.
fn debited(m: &MoveRecord, cache: &Snapshot) -> bool {
    !m.inputs.is_empty()
        && (m.inputs.iter()).all(|i| {
            let now = cache.get(&i.address).copied().unwrap_or(0);
            now.saturating_add(i.credits) <= i.before
        })
}

/// It may still execute or has: `done`, `pending`, or `failed` by height.
fn may_execute(m: &MoveRecord) -> bool {
    match m.state {
        State::Done | State::Pending => true,
        State::Failed => m.can_land,
        State::Replaced => false,
    }
}

/// It has left the Platform balance the engine reports, or may have: done,
/// or still able to execute with the cached balances showing its inputs
/// fallen.
fn left_platform(m: &MoveRecord, cache: &Snapshot) -> bool {
    attributed(m) && (m.state == State::Done || (may_execute(m) && debited(m, cache)))
}

/// Of the records signed at one set of inputs and nonces (a held record,
/// its exit, its cancel, its retry), at most one executes: the one settled
/// `done`, else one that is listed if it executes (a move to Core or
/// Shielded beats a cancel or a top-up beside it: an overlap if the other
/// executed, never a gap), else the newest.
fn one_per_key(moves: &[MoveRecord]) -> Vec<&MoveRecord> {
    let mut by_key: HashMap<Vec<(String, u32)>, &MoveRecord> = HashMap::new();
    for m in moves.iter().filter(|m| may_execute(m)) {
        let listable = |m: &MoveRecord| matches!(m.kind, MoveKind::ToCore | MoveKind::ToShielded);
        let rank = |m: &MoveRecord| (m.state == State::Done, listable(m), m.at, m.id.clone());
        by_key
            .entry(m.key())
            .and_modify(|kept| {
                if rank(m) > rank(kept) {
                    *kept = m;
                }
            })
            .or_insert(m);
    }
    let mut kept: Vec<&MoveRecord> = by_key.into_values().collect();
    kept.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    kept
}

/// What the shield's note holds: what its inputs give (the fee is kept on
/// input 0 on top of its claim).
fn note_value(m: &MoveRecord) -> u64 {
    m.given()
}

fn core_script(address: &str) -> Option<ScriptBuf> {
    let address = address
        .parse::<dashcore::Address<NetworkUnchecked>>()
        .ok()?;
    Some(address.assume_checked().script_pubkey())
}

/// The moves to Core among `moves`, each with the payout it awaits.
fn to_core<'a>(moves: &[&'a MoveRecord]) -> Vec<(&'a MoveRecord, Awaited)> {
    (moves.iter())
        .filter(|m| m.kind == MoveKind::ToCore)
        .filter_map(|m| {
            let awaited = Awaited {
                script: core_script(&m.to)?,
                duffs: m.expected_duffs,
                withdrawn: false,
                at: Some(m.at),
            };
            Some((*m, awaited))
        })
        .collect()
}

/// The cached balance of `to` holds the rise a proved read saw: it is at
/// least what that read stored for it.
fn cache_caught_up(to: &str, cache: &Snapshot, baseline: Option<&Snapshot>) -> bool {
    let read = baseline.and_then(|b| b.get(to)).copied().unwrap_or(0);
    cache.get(to).copied().unwrap_or(0) >= read
}

/// `withdrawals`, the oldest first, and what each awaits. One made for a
/// payment (`linked`) pays an address issued for its move, so its payout is
/// known by that, whatever this device's clock said; of equal parts paying one
/// address the oldest is paid first, and before any other withdrawal to it.
pub(super) fn oldest_first(
    withdrawals: &[OwnWithdrawal],
    linked: impl Fn(&[u8; 32]) -> bool,
) -> (Vec<&OwnWithdrawal>, Vec<Awaited>) {
    let mut sorted: Vec<&OwnWithdrawal> = withdrawals.iter().collect();
    sorted.sort_by_key(|w| (w.at, w.id));
    let awaited = (sorted.iter())
        .map(|w| {
            let awaited = w.awaited();
            let at = awaited.at.filter(|_| !linked(&w.id));
            Awaited { at, ..awaited }
        })
        .collect();
    (sorted, awaited)
}

/// [`incoming`]'s answer: the list, and the records seen landing in this
/// read, to mark ([`LANDED_PREFIX`]) so a later read does not ask again.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) list: Vec<IncomingTransfer>,
    pub(crate) landed: Vec<String>,
}

/// What is on its way between the wallet's balances (module doc), the
/// oldest first. `marked`: the records a read already saw land. `arrived`
/// says whether a move to Shielded, read `done` and not marked, has reached
/// the shielded balance; it is asked of no other.
pub(crate) fn incoming(
    r: Records<'_>,
    marked: &HashSet<String>,
    mut arrived: impl FnMut(&MoveRecord) -> bool,
) -> Reading {
    let moves: Vec<&MoveRecord> = (one_per_key(r.moves).into_iter())
        .filter(|m| attributed(m))
        .collect();
    let to_core = to_core(&moves);
    let mut awaited: Vec<Awaited> = to_core.iter().map(|(_, a)| a.clone()).collect();
    let (withdrawals, payouts) = oldest_first(r.withdrawals, |id| r.linked.contains(id));
    awaited.extend(payouts);
    let paid = shielded_kept::paid(&awaited, r.unlocks);
    let (moves_paid, withdrawals_paid) = paid.split_at(to_core.len());

    let mut out = Reading::default();
    for ((m, _), paid) in to_core.iter().zip(moves_paid) {
        if !paid && left_platform(m, r.cache) {
            let credits = m.expected_duffs.saturating_mul(CREDITS_PER_DUFF);
            let route = (Pool::Platform, Pool::Core);
            out.list
                .push(IncomingTransfer::new(m.id.clone(), route, credits, m.at));
        }
    }
    for (w, paid) in withdrawals.into_iter().zip(withdrawals_paid) {
        if !paid {
            let route = (Pool::Shielded, Pool::Core);
            let id = hex::encode(w.id);
            out.list
                .push(IncomingTransfer::new(id, route, w.credits, w.at));
        }
    }
    for m in moves.iter().filter(|m| m.kind == MoveKind::ToShielded) {
        if !left_platform(m, r.cache) || marked.contains(&m.id) {
            continue;
        }
        if m.state == State::Done && arrived(m) {
            out.landed.push(m.id.clone());
            continue;
        }
        let route = (Pool::Platform, Pool::Shielded);
        out.list.push(IncomingTransfer::new(
            m.id.clone(),
            route,
            note_value(m),
            m.at,
        ));
    }
    for f in (r.from_shielded.iter())
        .filter(|f| f.armed && matches!(f.source, FromShieldedSource::Unshield))
        .filter(|f| matches!(f.state, State::Pending | State::Done))
    {
        let id = f.id();
        if marked.contains(&id) {
            continue;
        }
        if f.state == State::Done && f.unseen == 0 && cache_caught_up(&f.to, r.cache, r.baseline) {
            out.landed.push(id);
            continue;
        }
        let route = (Pool::Shielded, Pool::Platform);
        out.list
            .push(IncomingTransfer::new(id, route, f.credits, f.at));
    }
    out.list
        .sort_by(|a, b| (a.since, &a.id).cmp(&(b.since, &b.id)));
    out
}

impl DashPay {
    /// Money on its way between the wallet's own balances: out of the one
    /// the engine reports it left, not yet in the one it goes to (module
    /// doc), the oldest first. Reads only.
    pub async fn incoming_transfers(&self) -> Result<Vec<IncomingTransfer>, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, wallet| async move {
            read(&session, &manager, &wallet, wallet_id).await
        })
        .await
    }

    /// The moves from Shielded made for the payment `order` of
    /// `provider`, the oldest first, and which of them the Dash wallet can't
    /// spend yet: what a restart in the middle of one goes on with. One that
    /// can never land is not listed. Reads only.
    pub async fn purchase_moves(
        &self,
        provider: String,
        order: String,
    ) -> Result<Vec<PurchaseMove>, CreditsError> {
        let wallet_id = self.wallet_id;
        self.on_wallet(move |session, manager, _| async move {
            read_purchase(
                &session,
                &manager,
                wallet_id,
                &order_hash(&provider, &order),
            )
            .await
        })
        .await
    }
}

/// The payment of the wallet's withdrawal about to sign, standing
/// while this lives: `send_armed` sets it under the wallet's shielded lock,
/// so the wallet's next accepted withdrawal is the one made for it. A second
/// one is refused while it stands.
pub(super) struct PurchaseSlot<'a> {
    session: &'a NetworkSession,
    wallet: WalletId,
}

impl<'a> PurchaseSlot<'a> {
    pub(super) fn set(
        session: &'a NetworkSession,
        wallet: WalletId,
        purchase: &MovePurchase,
        (to, credits): (&dashcore::Address, u64),
    ) -> Result<Self, PlatformError> {
        let link = PurchaseLink {
            purchase: purchase.clone(),
            script: hex::encode(to.script_pubkey().as_bytes()),
            credits,
            at: unix_now(),
            scanned: settled_height(
                session.wallet_scan_height(&wallet),
                session.hub.best_chainlock().map(|(height, _)| height),
            ),
        };
        match guard(&session.platform.purchase_intents).entry(wallet) {
            Entry::Occupied(_) => Err(PlatformError::Internal {
                detail: "another withdrawal's purchase stands".into(),
            }),
            Entry::Vacant(slot) => {
                slot.insert(link);
                Ok(Self { session, wallet })
            }
        }
    }
}

impl Drop for PurchaseSlot<'_> {
    fn drop(&mut self) {
        guard(&self.session.platform.purchase_intents).remove(&self.wallet);
    }
}

/// Links the withdrawal `activity` to the payment [`PurchaseSlot`] names,
/// durably; nothing with none. From the dispatch hook's accept, before the
/// spend's artifact: a link without one is of a spend that never went, and
/// lists nothing.
pub(super) async fn note_purchase(
    session: &NetworkSession,
    wallet: WalletId,
    activity: [u8; 32],
) -> Result<(), crate::EngineError> {
    let Some(link) = guard(&session.platform.purchase_intents)
        .get(&wallet)
        .cloned()
    else {
        return Ok(());
    };
    let value =
        serde_json::to_string(&link).map_err(|e| crate::EngineError::Internal(e.to_string()))?;
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let order = &link.purchase.order;
    let key = format!("{PURCHASE_PREFIX}{order}:{}", hex::encode(activity));
    session
        .appdb_op(move |db| db.set_setting_durable(&scope, &key, Some(&value)))
        .await
}

pub(super) type Links = HashMap<[u8; 32], PurchaseLink>;

/// The stored links, and the withdrawals of `order` whose link does not
/// read (`None`: which one it is does not either).
fn links_of(rows: Vec<(String, Option<String>)>, order: &str) -> (Links, Vec<Option<[u8; 32]>>) {
    let (mut links, mut damaged) = (Links::new(), Vec::new());
    for (key, value) in rows {
        let key = key.strip_prefix(PURCHASE_PREFIX).unwrap_or_default();
        let (of, id) = key.split_once(':').unwrap_or((key, ""));
        let id: Option<[u8; 32]> = hex::decode(id).ok().and_then(|id| id.try_into().ok());
        let link = value
            .and_then(|v| serde_json::from_str::<PurchaseLink>(&v).ok())
            .filter(|l| l.purchase.order == of);
        match (id, link) {
            (Some(id), Some(link)) => {
                links.insert(id, link);
            }
            (id, _) if of == order => damaged.push(id),
            _ => {}
        }
    }
    (links, damaged)
}

/// The links of `wallet`'s withdrawals made for a payment, by withdrawal.
pub(super) async fn links(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<Links, crate::EngineError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let rows = (session.appdb_op(move |db| db.settings_with_prefix_lossy(&scope, PURCHASE_PREFIX)))
        .await?;
    Ok(links_of(rows, "").0)
}

/// The withdrawals of `wallet` made for a payment.
async fn linked(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<HashSet<[u8; 32]>, crate::EngineError> {
    Ok(links(session, wallet).await?.into_keys().collect())
}

/// The withdrawals of `order` whose damaged link is all there is to follow
/// them by: a `kept` row has the script itself.
fn unfollowed(links: &Links, order: &str, kept: &HashSet<[u8; 32]>) -> Vec<Option<[u8; 32]>> {
    (links.iter())
        .filter(|(id, l)| l.purchase.order == order && !kept.contains(*id))
        .filter(|(id, l)| l.withdrawal(**id).is_none())
        .map(|(id, _)| Some(*id))
        .collect()
}

/// A transition of a move made for a payment that was handed to
/// the library, as the move's own record has it.
pub(super) struct HandedStep {
    pub(super) link: PurchaseLink,
    /// The nullifiers of the notes it spends, sorted.
    pub(super) notes: Vec<[u8; 32]>,
    /// Its activity row, once the record names it.
    pub(super) activity: Option<[u8; 32]>,
    /// Its outcome was noted: it went, or may have.
    pub(super) sent: bool,
}

impl HandedStep {
    /// The spends of `artifacts` that took exactly its notes.
    fn spends<'a>(
        &self,
        artifacts: &'a [ShieldedArtifact],
    ) -> impl Iterator<Item = &'a ShieldedArtifact> {
        artifacts.iter().filter(|a| {
            let mut took: Vec<[u8; 32]> = a.selected.iter().map(|(n, _)| *n).collect();
            took.sort_unstable();
            took == self.notes
        })
    }
}

impl PurchaseLink {
    pub(super) fn of_step(
        purchase: MovePurchase,
        script: &ScriptBuf,
        credits: u64,
        at: u64,
    ) -> Self {
        Self {
            purchase,
            script: hex::encode(script.as_bytes()),
            credits,
            at,
            scanned: None,
        }
    }
}

/// The links of `steps`, by the activity of the spend that took each one's
/// notes: an older app that finishes a move writes none (#2688). One that
/// went, or may have, and that nothing names fails the read; one with no
/// noted outcome never went where the journal, written before a send, has
/// none of its notes.
fn handed_links(
    steps: Vec<HandedStep>,
    artifacts: Option<&[ShieldedArtifact]>,
) -> Result<Links, PlatformError> {
    let mut links = Links::new();
    for step in steps {
        let (mut found, at) = (false, step.link.at);
        for a in step.spends(artifacts.unwrap_or_default()) {
            found = true;
            let link = PurchaseLink {
                at: a.at,
                ..step.link.clone()
            };
            links.insert(a.activity, link);
        }
        if let Some(id) = step.activity {
            found = true;
            links.entry(id).or_insert(step.link);
        }
        let stops = still_stops(at, unix_now());
        if !found && stops && (step.sent || artifacts.is_none()) {
            return Err(PlatformError::Storage {
                detail: "a transition of a payment's move has no record".into(),
            });
        }
    }
    Ok(links)
}

/// How long a move whose record does not read stops the payments it may be
/// for: by then its Dash is in, or is not waited for.
const DAMAGED_STOPS_SECS: u64 = 24 * 3_600;

/// Whether a damaged record of a move recorded at `at` still stops them. One
/// whose date does not read either (0) stops them for good.
pub(super) fn still_stops(at: u64, now: u64) -> bool {
    at == 0 || now < at.saturating_add(DAMAGED_STOPS_SECS)
}

/// The height a payment made for any of the moves recorded at `heights` is
/// mined above: the least, and none where one of them has none. `None` with no
/// move.
fn payments_above(heights: impl Iterator<Item = Option<u32>>) -> Option<Option<u32>> {
    heights.min()
}

/// `DashPay::purchase_moves`: the withdrawals linked to `order` that went or
/// still may ([`shielded_kept::may_still_pay`]). One of them whose link does
/// not read fails the call, for a day ([`still_stops`]).
async fn read_purchase(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    wallet_id: WalletId,
    order: &str,
) -> Result<Vec<PurchaseMove>, CreditsError> {
    let scope = dw_appdb::local_scope(&wallet_id.to_string());
    let rows = (session.appdb_op(move |db| db.settings_with_prefix_lossy(&scope, PURCHASE_PREFIX)))
        .await
        .map_err(PlatformError::from)?;
    let (mut links, mut damaged) = links_of(rows, order);
    let handed = shielded_move::made_for(session, wallet_id, order).await?;
    if damaged.is_empty() && handed.is_empty() && !links.values().any(|l| l.purchase.order == order)
    {
        return Ok(Vec::new());
    }
    let moves = platform_moves::records(session, wallet_id).await?;
    let mut withdrawals =
        (shielded_kept::own_withdrawals(session, wallet_id).await).map_err(PlatformError::from)?;
    // A withdrawal whose kept row does not read is followed by its link.
    let kept: HashSet<[u8; 32]> = withdrawals.iter().map(|w| w.id).collect();
    let artifacts = shielded_kept::artifacts(session, &wallet_id.to_string()).await;
    for (id, link) in handed_links(handed, artifacts.as_deref())? {
        if (links.get(&id)).is_none_or(|l| l.withdrawal(id).is_none()) {
            links.insert(id, link);
        }
    }
    damaged.extend(unfollowed(&links, order, &kept));
    let went = |id: &[u8; 32]| {
        kept.contains(id) || shielded_kept::may_still_pay(false, id, artifacts.as_deref())
    };
    let recorded = |id: &[u8; 32]| {
        let row = withdrawals.iter().find(|w| w.id == *id);
        (row.map(|w| w.at).filter(|at| *at != 0)).or_else(|| {
            let of = artifacts.as_deref()?.iter().find(|a| a.activity == *id)?;
            Some(of.at)
        })
    };
    let stops =
        |id: &[u8; 32]| went(id) && recorded(id).is_none_or(|at| still_stops(at, unix_now()));
    if damaged.iter().any(|id| id.as_ref().is_none_or(stops)) {
        return Err(PlatformError::Storage {
            detail: "an unreadable link of a payment's move".into(),
        }
        .into());
    }
    withdrawals.extend(
        (links.iter())
            .filter(|(id, _)| !kept.contains(*id))
            .filter(|(id, _)| shielded_kept::may_still_pay(false, id, artifacts.as_deref()))
            .filter_map(|(id, link)| link.withdrawal(*id)),
    );
    let of_order = (withdrawals.iter())
        .filter_map(|w| links.get(&w.id).filter(|l| l.purchase.order == order))
        .map(|l| l.scanned);
    let Some(scanned) = payments_above(of_order) else {
        return Ok(Vec::new());
    };
    // Before the history: a mark goes only once the history has its payment.
    let (marked, marks_read) = (session)
        .appdb_op(move |db| Ok(crate::tx_actions::load_sent(db, wallet_id)))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(wallet_id = %wallet_id, error = %e, "the payments marked as sent could not be read");
            Default::default()
        });
    let (unlocks, mut sent) = (session.with_view(manager, wallet_id, |view| {
        let unlocks = (crate::history::unlocks_of(view).into_iter())
            .map(|u| {
                let entry = view.history.get(&u.outpoint.txid);
                let standing = entry.map_or(Standing::Dead, |e| {
                    crate::coins::unlock_standing(e, view.tip)
                });
                (u, standing)
            })
            .collect::<Vec<_>>();
        (unlocks, Outgoing::since(view, scanned, &marked))
    }))
    .await
    .map_err(PlatformError::from)?;
    // Off, the wallet's own unlock is not spent before its block either.
    let own = if (session.spends_unconfirmed().await).map_err(PlatformError::from)? {
        let own: Vec<Awaited> = (shielded_kept::own_payouts(session, wallet_id).await)
            .into_iter()
            .map(|(awaited, _)| awaited)
            .collect();
        shielded_kept::own_unlocks(&own, unlocks.clone())
    } else {
        HashSet::new()
    };
    // Unread, any payment may have been sent.
    sent.extend((!marks_read).then(Outgoing::unread));
    let network = session.vault.network();
    let sent = (network, &*sent);
    let mut made = purchase_moves(&moves, &withdrawals, (unlocks, &own), &links, sent);
    made.retain(|(link, _)| link.order == order);
    Ok(made.into_iter().map(|(_, made)| made).collect())
}

/// Each of `withdrawals` a link names, the oldest first, with its payment.
/// One is arriving until the coin list may spend its payout:
/// an unlock paired to it ([`shielded_kept::pairs`]) is settled, or one of
/// `own`, the unmined unlocks spent as the wallet's own (none with "Spend
/// unconfirmed funds" off).
pub(crate) fn purchase_moves<'a>(
    moves: &[MoveRecord],
    withdrawals: &[OwnWithdrawal],
    (unlocks, own): (Vec<(Unlock, Standing)>, &HashSet<dashcore::Txid>),
    links: &'a Links,
    (network, sent): (dashcore::Network, &[Outgoing]),
) -> Vec<(&'a MovePurchase, PurchaseMove)> {
    let moves: Vec<&MoveRecord> = (one_per_key(moves).into_iter())
        .filter(|m| attributed(m))
        .collect();
    let to_core = to_core(&moves);
    let (withdrawals, payouts) = oldest_first(withdrawals, |id| links.contains_key(id));
    let mut awaited: Vec<Awaited> = to_core.iter().map(|(_, a)| a.clone()).collect();
    awaited.extend(payouts);
    let spendable: HashSet<dashcore::OutPoint> = (unlocks.iter())
        .filter(|(u, s)| *s == Standing::Settled || own.contains(&u.outpoint.txid))
        .map(|(u, _)| u.outpoint)
        .collect();
    let arrived: HashSet<usize> =
        shielded_kept::pairs(&awaited, unlocks.into_iter().map(|(u, _)| u).collect())
            .into_iter()
            .filter(|(_, outs)| outs.iter().any(|o| spendable.contains(o)))
            .map(|(i, _)| i)
            .collect();
    (withdrawals.into_iter().enumerate())
        .filter_map(|(i, w)| {
            let PurchaseLink {
                purchase: link,
                scanned,
                ..
            } = links.get(&w.id)?;
            let made = PurchaseMove {
                id: hex::encode(w.id),
                address: dashcore::Address::from_script(&w.script, network)
                    .map(|a| a.to_string())
                    .unwrap_or_default(),
                at: w.at,
                duffs: link.duffs,
                brings: w.duffs.saturating_sub(shielded_kept::UNLOCK_FEE),
                arriving: !arrived.contains(&(to_core.len() + i)),
                maybe_paid: sent.iter().any(|s| s.may_be(link.duffs, *scanned)),
            };
            Some((link, made))
        })
        .collect()
}

/// [`linked`], and those of `withdrawals` an older app made to finish a
/// payment's move, which it links to nothing: named by the move's record while
/// that is kept ([`named_by_records`]), and by a mark ([`FOR_PAYMENT_PREFIX`])
/// from then on.
async fn made_for_payments(
    session: &NetworkSession,
    wallet: WalletId,
    withdrawals: &[OwnWithdrawal],
) -> Result<HashSet<[u8; 32]>, CreditsError> {
    let mut known = (linked(session, wallet).await).map_err(PlatformError::from)?;
    let marked = marks(session, wallet, FOR_PAYMENT_PREFIX).await?;
    known.extend((withdrawals.iter().map(|w| w.id)).filter(|id| marked.contains(&hex::encode(id))));
    if withdrawals.iter().all(|w| known.contains(&w.id)) {
        return Ok(known);
    }
    let named = named_by_records(session, wallet).await?;
    let found: Vec<[u8; 32]> = (withdrawals.iter().map(|w| w.id))
        .filter(|id| !known.contains(id) && named.contains(id))
        .collect();
    let ids = found.iter().map(hex::encode).collect();
    mark(session, wallet, FOR_PAYMENT_PREFIX, ids).await;
    known.extend(found);
    Ok(known)
}

/// The spends that ran the transitions of the moves made for a payment, as the
/// moves' records name them: by the notes each took or by its activity row
/// ([`HandedStep::spends`]), never by the address, which another withdrawal may
/// pay too.
pub(super) async fn named_by_records(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<HashSet<[u8; 32]>, CreditsError> {
    let steps = shielded_move::made_for_any(session, wallet).await?;
    if steps.is_empty() {
        return Ok(HashSet::new());
    }
    let artifacts = shielded_kept::artifacts(session, &wallet.to_string()).await;
    let artifacts = artifacts.unwrap_or_default();
    let by_notes = (steps.iter().filter(|s| !s.notes.is_empty()))
        .flat_map(|s| s.spends(&artifacts).map(|a| a.activity));
    Ok((steps.iter().filter_map(|s| s.activity))
        .chain(by_notes)
        .collect())
}

/// `DashPay::incoming_transfers`: [`incoming`] over the stored records, the
/// wallet's history, the cached Platform balances and the shielded passes.
pub(crate) async fn read(
    session: &Arc<NetworkSession>,
    manager: &Manager,
    wallet: &PlatformWallet,
    wallet_id: WalletId,
) -> Result<Vec<IncomingTransfer>, CreditsError> {
    let network = session.vault.network();
    let (moves, from_shielded, baseline) =
        platform_moves::incoming_records(session, wallet_id).await?;
    let withdrawals =
        (shielded_kept::own_withdrawals(session, wallet_id).await).map_err(PlatformError::from)?;
    let scripts: BTreeSet<ScriptBuf> = withdrawals.iter().map(|w| w.script.clone()).collect();
    let (unlocks, owned) = (session.with_view(manager, wallet_id, move |view| {
        let owned: HashSet<ScriptBuf> = (scripts.into_iter())
            .filter(|s| view.owned.contains_key(s))
            .collect();
        (crate::history::unlocks_of(view), owned)
    }))
    .await
    .map_err(PlatformError::from)?;
    let withdrawals: Vec<OwnWithdrawal> = (withdrawals.into_iter())
        .filter(|w| owned.contains(&w.script))
        .collect();
    let linked = made_for_payments(session, wallet_id, &withdrawals).await?;
    let cache = platform_moves::cached_balances(wallet, network).await;
    let done_shields: Vec<String> = (moves.iter())
        .filter(|m| m.kind == MoveKind::ToShielded && m.state == State::Done)
        .map(|m| m.id.clone())
        .collect();
    let marked = landed_marks(session, wallet_id).await?;
    let sync = manager.shielded_sync();
    let pass = Pass {
        running: sync.is_syncing(),
        // Only a ledger a pass or a status read established scans for this
        // wallet's notes.
        last: (session.hub.shielded_established(wallet_id)
            && !session.hub.shielded_pass_failed(wallet_id))
        .then(|| sync.last_sync_unix_seconds())
        .flatten(),
    };
    let now = unix_now();
    let handovers = &session.platform.incoming;
    let reading = incoming(
        Records {
            moves: &moves,
            from_shielded: &from_shielded,
            withdrawals: &withdrawals,
            linked: &linked,
            unlocks,
            cache: &cache,
            baseline: baseline.as_ref(),
        },
        &marked,
        |m| handovers.passed(wallet_id, &m.id, pass, now),
    );
    let watched: HashSet<&str> = (done_shields.iter())
        .filter(|id| !marked.contains(*id))
        .map(String::as_str)
        .collect();
    handovers.keep(wallet_id, &watched);
    mark_landed(session, wallet_id, reading.landed).await;
    Ok(reading.list)
}

/// The records marked landed.
pub(super) async fn landed_marks(
    session: &NetworkSession,
    wallet: WalletId,
) -> Result<HashSet<String>, PlatformError> {
    marks(session, wallet, LANDED_PREFIX).await
}

/// The ids marked under `prefix`.
async fn marks(
    session: &NetworkSession,
    wallet: WalletId,
    prefix: &'static str,
) -> Result<HashSet<String>, PlatformError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let marks = (session.appdb_op(move |db| db.settings_with_prefix_lossy(&scope, prefix)))
        .await
        .map_err(PlatformError::from)?;
    Ok((marks.into_iter())
        .filter_map(|(key, _)| Some(key.strip_prefix(prefix)?.to_owned()))
        .collect())
}

/// Marks `ids` landed; one not written is decided again by the next read
/// (a move to Shielded: after a restart, by a pass again, a brief overlap).
pub(super) async fn mark_landed(session: &NetworkSession, wallet: WalletId, ids: Vec<String>) {
    mark(session, wallet, LANDED_PREFIX, ids).await;
}

/// Marks `ids` under `prefix`; a failed write is only logged.
async fn mark(session: &NetworkSession, wallet: WalletId, prefix: &'static str, ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let written = session
        .appdb_op(move |db| {
            let keys: Vec<String> = ids.iter().map(|id| format!("{prefix}{id}")).collect();
            let writes: Vec<(&str, Option<&str>)> =
                keys.iter().map(|k| (k.as_str(), Some("1"))).collect();
            db.set_settings_durable(&scope, &writes)
        })
        .await;
    if let Err(e) = written {
        tracing::warn!(wallet_id = %wallet, error = %e, prefix, "an incoming transfer's mark was not kept");
    }
}

#[cfg(test)]
#[path = "incoming_tests.rs"]
mod tests;
